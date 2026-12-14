use axum::body::Body;
use axum::http::{Request, StatusCode};
use night_handover_backend::api::build_router;
use night_handover_backend::config::{PrbOutOfRangePolicy, RuleSet};
use night_handover_backend::models::{
    CellMeta, MaintenanceWindow, RawKpiRow, TimeBounds,
};
use night_handover_backend::parsers::{
    detect_delimiter, format_utc_iso, load_cells_csv, load_maintenance_csv, parse_ist_to_utc,
    parse_kpi_fields, split_csv_line, split_csv_line_with_delim,
};
use night_handover_backend::pipeline::{run_pipeline, PipelineError};
use night_handover_backend::rules::{
    build_incidents, detect_sleeping_cells, detect_sleeping_cells_in_range, round_half_up_2,
    shard_for_cell, CellAccumulator, CellDedupeBuffer,
};
use night_handover_backend::state::AppState;
use std::collections::{BTreeMap, HashMap};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::Arc;
use tower::ServiceExt;

struct TestDir(PathBuf);
impl TestDir {
    fn new() -> Self {
        static SEQ: AtomicU64 = AtomicU64::new(1);
        let dir = std::env::temp_dir().join(format!(
            "nh-test-{}-{}",
            std::process::id(),
            SEQ.fetch_add(1, Ordering::Relaxed)
        ));
        std::fs::create_dir_all(&dir).unwrap();
        Self(dir)
    }
    fn path(&self) -> &Path {
        &self.0
    }
}
impl Drop for TestDir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

const TEST_BASE_EPOCH: i64 = 1_796_601_600; // 2026-12-07T00:00:00Z used only within test fixtures

fn make_row(seq: i64, ts: i64, cell: &str, bytes: u64, prb: Option<f64>, avail: u32) -> RawKpiRow {
    RawKpiRow {
        ingest_seq: seq,
        ts_epoch: ts,
        cell_id: cell.to_string(),
        dl_bytes_total: bytes,
        prb_util: prb,
        rrc_conn: 10,
        drop_calls: 0,
        call_attempts: 12,
        avail_sec: avail,
        non_aligned_ts: ts % 300 != 0,
        scientific_notation_counter: false,
    }
}

#[test]
fn test_r1_duplicates_and_numeric_seq() {
    let mut buf = CellDedupeBuffer::default();
    let ts = TEST_BASE_EPOCH;

    buf.insert(make_row(1000, ts, "C1-1", 500, Some(20.0), 300), ts, 7200);
    buf.insert(make_row(999, ts, "C1-1", 9999, Some(80.0), 0), ts, 7200);
    buf.insert(make_row(200, ts, "C1-1", 123, Some(10.0), 300), ts, 7200);

    let out = buf.drain_all();
    assert_eq!(out.len(), 1);
    assert_eq!(out[0].ingest_seq, 1000);
    assert_eq!(out[0].dl_bytes_total, 500);
    assert_eq!(buf.duplicates_dropped, 2);
}

#[test]
fn test_r2_watermark_and_bounded_buffer() {
    let mut buf = CellDedupeBuffer::default();
    let t0 = TEST_BASE_EPOCH;

    for i in 0..30 {
        let ts = t0 + i * 300;
        buf.insert(make_row(i + 1, ts, "C1-1", 100 + i as u64 * 10, Some(10.0), 300), ts, 7200);
    }
    let max_ts = t0 + 29 * 300;
    let ready = buf.drain_finalized(max_ts, 7200);
    assert_eq!(ready.len(), 5);
    assert_eq!(buf.len(), 25);

    buf.insert(make_row(9999, t0, "C1-1", 50, None, 300), max_ts, 7200);
    assert_eq!(buf.late_rule_violations, 1);

    let rest = buf.drain_all();
    assert_eq!(rest.len(), 25);
    for w in rest.windows(2) {
        assert!(w[0].ts_epoch < w[1].ts_epoch);
    }
}

#[test]
fn test_r3_traffic_volume_and_restarts() {
    let rules = RuleSet::default();
    let mut acc = CellAccumulator::new("C1-1".into(), "C1".into());
    let readings = [
        (0, 100u64),
        (300, 150),
        (600, 20),
        (900, 50),
        (1500, 120),
        (1800, 0),
    ];
    for (offset, bytes) in readings {
        acc.push_finalized(
            &make_row(1, TEST_BASE_EPOCH + offset, "C1-1", bytes, None, 300),
            None,
            &rules,
        );
    }
    acc.finish(&rules);
    assert_eq!(acc.total_bytes, 170);
    assert_eq!(acc.counter_restarts, 2);
    assert_eq!(round_half_up_2(1_000_000_000.0 / 1_000_000_000.0), 1.00);
}

#[test]
fn test_r4_r5_down_runs_and_picture_case() {
    let rules = RuleSet::default();
    let bounds = TimeBounds::from_min_max(TEST_BASE_EPOCH, TEST_BASE_EPOCH + 1500, 300);
    let mut c1 = CellAccumulator::new("S1-1".into(), "S1".into());
    let mut c2 = CellAccumulator::new("S1-2".into(), "S1".into());
    let mut c3 = CellAccumulator::new("S1-3".into(), "S1".into());

    c1.push_finalized(&make_row(1, TEST_BASE_EPOCH, "S1-1", 0, None, 0), None, &rules);
    c1.push_finalized(&make_row(2, TEST_BASE_EPOCH + 300, "S1-1", 0, None, 0), None, &rules);
    c1.finish(&rules);

    c2.push_finalized(&make_row(3, TEST_BASE_EPOCH + 300, "S1-2", 0, None, 0), None, &rules);
    c2.push_finalized(&make_row(4, TEST_BASE_EPOCH + 600, "S1-2", 0, None, 0), None, &rules);
    c2.push_finalized(&make_row(5, TEST_BASE_EPOCH + 1200, "S1-2", 0, None, 0), None, &rules);
    c2.finish(&rules);

    c3.push_finalized(&make_row(6, TEST_BASE_EPOCH + 300, "S1-3", 0, None, 0), None, &rules);
    c3.finish(&rules);

    let mut runs = Vec::new();
    runs.extend(c1.down_runs);
    runs.extend(c2.down_runs);
    runs.extend(c3.down_runs);

    let incidents = build_incidents(&runs, &HashMap::new(), &[], &rules, bounds);
    assert_eq!(incidents.len(), 1);
    assert_eq!(incidents[0].affected_cells, vec!["S1-1", "S1-2"]);
    assert_eq!(incidents[0].duration_mins, 15);

    let adj_runs = vec![
        night_handover_backend::models::CellDownRun {
            cell_id: "S2-1".into(),
            site_id: "S2".into(),
            start_utc: TEST_BASE_EPOCH,
            end_utc: TEST_BASE_EPOCH + 600,
            start_iso: format_utc_iso(TEST_BASE_EPOCH),
            end_iso: format_utc_iso(TEST_BASE_EPOCH + 600),
            intervals: 2,
        },
        night_handover_backend::models::CellDownRun {
            cell_id: "S2-2".into(),
            site_id: "S2".into(),
            start_utc: TEST_BASE_EPOCH + 600,
            end_utc: TEST_BASE_EPOCH + 1200,
            start_iso: format_utc_iso(TEST_BASE_EPOCH + 600),
            end_iso: format_utc_iso(TEST_BASE_EPOCH + 1200),
            intervals: 2,
        },
    ];
    let inc_split = build_incidents(&adj_runs, &HashMap::new(), &[], &rules, bounds);
    assert_eq!(inc_split.len(), 2);

    let mut merge_rules = RuleSet::default();
    merge_rules.merge_adjacent_incidents = true;
    let inc_merged = build_incidents(&adj_runs, &HashMap::new(), &[], &merge_rules, bounds);
    assert_eq!(inc_merged.len(), 1);
}

#[test]
fn test_r6_ist_timezone_and_planned_classification() {
    let start_utc = parse_ist_to_utc("08/12/2026  2:00:00  AM |").unwrap();
    let end_utc = parse_ist_to_utc("08/12/2026 4:00:00 AM|").unwrap();
    assert_eq!(format_utc_iso(start_utc), "2026-12-07T20:30:00Z");
    assert_eq!(format_utc_iso(end_utc), "2026-12-07T22:30:00Z");

    let bounds = TimeBounds::from_min_max(start_utc, end_utc + 600, 300);
    let mw = MaintenanceWindow {
        ticket: "CRQ-1".into(),
        site_id: "MH1001".into(),
        activity: "Test".into(),
        start_utc,
        end_utc,
        start_utc_iso: format_utc_iso(start_utc),
        end_utc_iso: format_utc_iso(end_utc),
        start_ist_raw: "".into(),
        end_ist_raw: "".into(),
    };

    let run_inside = vec![night_handover_backend::models::CellDownRun {
        cell_id: "MH1001-1".into(),
        site_id: "MH1001".into(),
        start_utc,
        end_utc,
        start_iso: format_utc_iso(start_utc),
        end_iso: format_utc_iso(end_utc),
        intervals: 24,
    }];
    let rules = RuleSet::default();
    let res = build_incidents(&run_inside, &HashMap::new(), &[mw.clone()], &rules, bounds);
    assert!(res[0].planned);

    let run_spill = vec![night_handover_backend::models::CellDownRun {
        cell_id: "MH1001-1".into(),
        site_id: "MH1001".into(),
        start_utc,
        end_utc: end_utc + 300,
        start_iso: format_utc_iso(start_utc),
        end_iso: format_utc_iso(end_utc + 300),
        intervals: 25,
    }];
    let res_spill = build_incidents(&run_spill, &HashMap::new(), &[mw], &rules, bounds);
    assert!(!res_spill[0].planned);
}

#[test]
fn test_r7_prb_and_parsing_robustness_including_tab_and_scientific() {
    let mut rules = RuleSet::default();
    rules.prb_out_of_range = PrbOutOfRangePolicy::Drop;
    let mut acc = CellAccumulator::new("C1-1".into(), "C1".into());
    acc.push_finalized(&make_row(1, TEST_BASE_EPOCH, "C1-1", 0, Some(10.0), 300), None, &rules);
    acc.push_finalized(&make_row(2, TEST_BASE_EPOCH + 300, "C1-1", 0, Some(20.0), 300), None, &rules);
    acc.push_finalized(&make_row(3, TEST_BASE_EPOCH + 600, "C1-1", 0, None, 300), None, &rules);
    acc.push_finalized(&make_row(4, TEST_BASE_EPOCH + 900, "C1-1", 0, Some(150.0), 300), None, &rules);
    acc.finish(&rules);
    assert_eq!(acc.prb_count, 2);
    assert_eq!(round_half_up_2(acc.prb_sum / acc.prb_count as f64), 15.00);
    assert_eq!(acc.prb_out_of_range_count, 1);
    assert_eq!(round_half_up_2(1.005), 1.01);

    // Tab-delimited + scientific notation counter (Section 14.5)
    let tab_hdr = "ingest_seq\tts\tcell_id\tdl_bytes_total\tprb_util\trrc_conn\tdrop_calls\tcall_attempts\tavail_sec";
    assert_eq!(detect_delimiter(tab_hdr), '\t');
    let tab_row = "42\t2026-12-08T23:55:00Z\tMH1001-1\t3.18716E+11\t25.5\t10\t0\t12\t300";
    let fields = split_csv_line_with_delim(tab_row, '\t');
    let parsed = parse_kpi_fields(&fields).unwrap();
    assert!(parsed.scientific_notation_counter);
    assert_eq!(parsed.dl_bytes_total, 318_716_000_000);

    let line = "\u{feff} 123 , 2026-12-07T00:00:00Z , MH1001-1 , 5000 ,  , 10 , 0 , 12 , 300 \r\n";
    let parsed2 = parse_kpi_fields(&split_csv_line(line)).unwrap();
    assert!(!parsed2.scientific_notation_counter);
    assert_eq!(parsed2.prb_util, None);

    let tmp = TestDir::new();
    let cells_file = tmp.path().join("cells.csv");
    std::fs::write(
        &cells_file,
        "\u{feff}cell_id , site_id , cluster , vendor , band_mhz , status , decommissioned_at\r\n MH3818-1 , MH3818 , CL-1 , ALPHA , 1800 , active , \r\n",
    )
    .unwrap();
    let cells = load_cells_csv(&cells_file).unwrap();
    assert_eq!(cells.get("MH3818-1").unwrap().site_id, "MH3818");

    let maint_file = tmp.path().join("maintenance.csv");
    std::fs::write(
        &maint_file,
        "ticket,site_id,activity,start_ist,end_ist|\n CRQ-1 , MH3818 , Test , 07/12/2026  12:00:00  AM , 07/12/2026  12:00:00  PM |\n",
    )
    .unwrap();
    assert_eq!(load_maintenance_csv(&maint_file).unwrap().len(), 1);
}

#[test]
fn test_sleeping_detector_precision_and_day1_control() {
    let rules = RuleSet::default();
    let mut cells_meta = HashMap::new();
    let mut accs = BTreeMap::new();
    let bounds = TimeBounds::from_min_max(TEST_BASE_EPOCH, TEST_BASE_EPOCH + 575 * 300, 300);

    for cid in ["C-SLEEP", "C-PEER1", "C-PEER2", "C-QUIET", "C-DOWN"] {
        cells_meta.insert(
            cid.to_string(),
            CellMeta {
                cell_id: cid.to_string(),
                site_id: cid.to_string(),
                cluster: "CL-1".to_string(),
                vendor: "ALPHA".to_string(),
                band_mhz: 1800,
                status: "active".to_string(),
                decommissioned_at: None,
            },
        );
        let mut acc = CellAccumulator::new(cid.to_string(), cid.to_string());
        for slot in 0..576 {
            let ts = bounds.slot_to_ts(slot);
            let vol = if cid == "C-QUIET" { 50_000 } else { 4_000_000 };
            let mut row = make_row((slot + 1) as i64, ts, cid, (slot as u64 + 1) * vol, Some(45.0), 300);
            if cid == "C-SLEEP" && (350..370).contains(&slot) {
                row.rrc_conn = 0;
                row.call_attempts = 0;
            }
            if cid == "C-DOWN" && (350..370).contains(&slot) {
                row.avail_sec = 0;
            }
            acc.push_finalized(&row, cells_meta.get(cid), &rules);
            // Force exact per-slot volume for sleeping test clarity
            if let Some(entry) = acc.clean_slots.get_mut(&ts) {
                if cid == "C-SLEEP" && (350..370).contains(&slot) {
                    entry.volume_bytes = 0;
                } else if cid == "C-DOWN" && (350..370).contains(&slot) {
                    entry.volume_bytes = 0;
                } else {
                    entry.volume_bytes = vol;
                }
            }
        }
        acc.finish(&rules);
        accs.insert(cid.to_string(), acc);
    }

    // Also plant a short 6-interval dip on C-WEAK (slots 400..406) -> <=90% confidence -> Weak Confidence
    cells_meta.insert(
        "C-WEAK".to_string(),
        CellMeta {
            cell_id: "C-WEAK".to_string(),
            site_id: "C-WEAK".to_string(),
            cluster: "CL-1".to_string(),
            vendor: "ALPHA".to_string(),
            band_mhz: 1800,
            status: "active".to_string(),
            decommissioned_at: None,
        },
    );
    let mut weak_acc = CellAccumulator::new("C-WEAK".to_string(), "C-WEAK".to_string());
    for slot in 0..576 {
        let ts = bounds.slot_to_ts(slot);
        let mut row = make_row((slot + 1) as i64, ts, "C-WEAK", (slot as u64 + 1) * 4_000_000, Some(45.0), 300);
        if (400..406).contains(&slot) {
            row.rrc_conn = 0;
            row.call_attempts = 0;
        }
        weak_acc.push_finalized(&row, cells_meta.get("C-WEAK"), &rules);
        if let Some(entry) = weak_acc.clean_slots.get_mut(&ts) {
            entry.volume_bytes = if (400..406).contains(&slot) { 0 } else { 4_000_000 };
        }
    }
    weak_acc.finish(&rules);
    accs.insert("C-WEAK".to_string(), weak_acc);

    let day1 = detect_sleeping_cells_in_range(
        &accs,
        &cells_meta,
        &[],
        &rules,
        bounds,
        0,
        bounds.day1_slots,
    );
    assert!(day1.is_empty());

    let day2 = detect_sleeping_cells(&accs, &cells_meta, &[], &rules, bounds);
    let confirmed: Vec<_> = day2.iter().filter(|s| s.is_sleeping).collect();
    let weak: Vec<_> = day2.iter().filter(|s| !s.is_sleeping).collect();
    assert_eq!(confirmed.len(), 1);
    assert_eq!(confirmed[0].cell_id, "C-SLEEP");
    assert!(confirmed[0].confidence > 0.90);
    assert_eq!(confirmed[0].confidence_tier, "Sleeping Cell");
    assert_eq!(weak.len(), 1);
    assert_eq!(weak[0].cell_id, "C-WEAK");
    assert!(weak[0].confidence <= 0.90);
    assert_eq!(weak[0].confidence_tier, "Weak Confidence");
}

#[tokio::test]
async fn test_runtime_upload_section14_differential_idempotence_and_receipt() {
    // End-to-end test using runtime CSV uploads (zero hardcoded files!) + Section 14 verification
    let tmp = TestDir::new();
    let state = AppState::new(tmp.path().to_path_buf(), RuleSet::default());
    let app = build_router(state);

    let cells_csv = "cell_id,site_id,cluster,vendor,band_mhz,status,decommissioned_at\n\
                     S1-1,S1,CL-A,ALPHA,1800,active,\n\
                     S1-2,S1,CL-A,ALPHA,1800,active,\n\
                     S2-1,S2,CL-A,BRAVO,2100,active,\n";

    // Baseline KPI:
    // S1-1 has 2 down intervals at 00:05, 00:10 (incident under threshold=2, NOT under threshold=3)
    // S2-1 has 2 down intervals at 00:00, 00:10 with a GAP at 00:05!
    let kpi_csv = "ingest_seq,ts,cell_id,dl_bytes_total,prb_util,rrc_conn,drop_calls,call_attempts,avail_sec\n\
                   10,2026-12-07T00:00:00Z,S1-1,1000,10,5,0,5,300\n\
                   11,2026-12-07T00:05:00Z,S1-1,1000,0,0,0,0,0\n\
                   12,2026-12-07T00:10:00Z,S1-1,1000,0,0,0,0,0\n\
                   13,2026-12-07T00:15:00Z,S1-1,2500,20,8,0,9,300\n\
                   20,2026-12-07T00:00:00Z,S2-1,500,0,0,0,0,0\n\
                   22,2026-12-07T00:10:00Z,S2-1,500,0,0,0,0,0\n\
                   23,2026-12-07T00:15:00Z,S2-1,1500,30,10,0,10,300\n";

    // Upload cells.csv and kpi_5min.csv via streaming upload endpoints
    let r1 = app
        .clone()
        .oneshot(
            Request::builder()
                .method("POST")
                .uri("/api/upload/cells")
                .body(Body::from(cells_csv))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(r1.status(), StatusCode::OK);

    let r2 = app
        .clone()
        .oneshot(
            Request::builder()
                .method("POST")
                .uri("/api/upload/kpi_5min")
                .body(Body::from(kpi_csv))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(r2.status(), StatusCode::OK);

    // Run baseline pipeline
    let run_resp = app
        .clone()
        .oneshot(
            Request::builder()
                .method("POST")
                .uri("/api/run")
                .header("content-type", "application/json")
                .body(Body::from("{}"))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(run_resp.status(), StatusCode::OK);
    let run_json: serde_json::Value = serde_json::from_slice(
        &axum::body::to_bytes(run_resp.into_body(), usize::MAX).await.unwrap(),
    )
    .unwrap();
    assert_eq!(run_json["answers"]["a1_clean_readings"], 7);
    // S1-1 is an unplanned incident under threshold=2; S2-1 gap breaks run
    assert_eq!(run_json["answers"]["a3_unplanned_incidents"], 1);

    // Now upload kpi_late.csv that fills S2-1's gap at 00:05 with avail_sec=0 (making S2-1 a 3-interval run!)
    // AND replaces S1-1 00:15 with higher counter 4000
    let kpi_late_csv = "ingest_seq,ts,cell_id,dl_bytes_total,prb_util,rrc_conn,drop_calls,call_attempts,avail_sec\n\
                        50,2026-12-07T00:05:00Z,S2-1,500,0,0,0,0,0\n\
                        51,2026-12-07T00:15:00Z,S1-1,4000,40,12,0,12,300\n\
                        5,2026-12-07T00:10:00Z,S1-1,9999,99,0,0,0,300\n";
    let r3 = app
        .clone()
        .oneshot(
            Request::builder()
                .method("POST")
                .uri("/api/upload/kpi_late")
                .body(Body::from(kpi_late_csv))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(r3.status(), StatusCode::OK);

    // Apply Section 14 incremental late rows + threshold 3
    let late_resp = app
        .clone()
        .oneshot(
            Request::builder()
                .method("POST")
                .uri("/api/apply-late")
                .header("content-type", "application/json")
                .body(Body::from(r#"{"min_down_intervals":3}"#))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(late_resp.status(), StatusCode::OK);
    let late_json: serde_json::Value = serde_json::from_slice(
        &axum::body::to_bytes(late_resp.into_body(), usize::MAX).await.unwrap(),
    )
    .unwrap();
    assert_eq!(late_json["late_stats"]["filled_slots"], 1);
    assert_eq!(late_json["late_stats"]["replaced_slots"], 1);
    assert_eq!(late_json["late_stats"]["discarded_lower_seq"], 1);
    assert_eq!(late_json["scenarios"].as_array().unwrap().len(), 4);
    // Under threshold=3: S1-1 (2 down) disappears, S2-1 (filled to 3 down) becomes 1 unplanned incident!
    assert_eq!(late_json["overview"]["answers"]["a1_clean_readings"], 8);
    assert_eq!(late_json["overview"]["answers"]["a7_replay_unplanned_incidents"], 1);

    // Idempotence (Section 14.6): applying kpi_late.csv a second time produces identical results!
    let late_resp2 = app
        .clone()
        .oneshot(
            Request::builder()
                .method("POST")
                .uri("/api/apply-late")
                .header("content-type", "application/json")
                .body(Body::from(r#"{"min_down_intervals":3}"#))
                .unwrap(),
        )
        .await
        .unwrap();
    let late_json2: serde_json::Value = serde_json::from_slice(
        &axum::body::to_bytes(late_resp2.into_body(), usize::MAX).await.unwrap(),
    )
    .unwrap();
    assert_eq!(
        late_json["overview"]["answers"]["a1_clean_readings"],
        late_json2["overview"]["answers"]["a1_clean_readings"]
    );
    assert_eq!(
        late_json["overview"]["answers"]["a6_replay_traffic_gb"],
        late_json2["overview"]["answers"]["a6_replay_traffic_gb"]
    );

    // Differential verification (Section 14.6): full rebuild from combined kpi + kpi_late with threshold 3
    let combined_dir = TestDir::new();
    std::fs::write(combined_dir.path().join("cells.csv"), cells_csv).unwrap();
    let combined_kpi = format!(
        "{}{}",
        kpi_csv,
        "50,2026-12-07T00:05:00Z,S2-1,500,0,0,0,0,0\n51,2026-12-07T00:15:00Z,S1-1,4000,40,12,0,12,300\n5,2026-12-07T00:10:00Z,S1-1,9999,99,0,0,0,300\n"
    );
    std::fs::write(combined_dir.path().join("kpi_5min.csv"), combined_kpi).unwrap();
    let mut rules_diff = RuleSet::default();
    rules_diff.min_down_intervals = 3;
    let full_res = run_pipeline(
        combined_dir.path(),
        rules_diff,
        99,
        None,
        Arc::new(AtomicBool::new(false)),
        None,
        false,
    )
    .await
    .unwrap();
    assert_eq!(
        full_res.answers.a1_clean_readings,
        late_json["overview"]["answers"]["a1_clean_readings"].as_u64().unwrap()
    );
    assert_eq!(
        full_res.answers.a2_total_traffic_gb,
        late_json["overview"]["answers"]["a6_replay_traffic_gb"].as_f64().unwrap()
    );
    assert_eq!(
        full_res.answers.a3_unplanned_incidents as u64,
        late_json["overview"]["answers"]["a7_replay_unplanned_incidents"].as_u64().unwrap()
    );
    assert_eq!(
        full_res.answers.a4_mean_prb_pct.unwrap(),
        late_json["overview"]["answers"]["a4_mean_prb_pct"].as_f64().unwrap()
    );

    // Receipt endpoint (Section 14.7)
    let rcpt_resp = app
        .oneshot(Request::builder().uri("/api/receipt").body(Body::empty()).unwrap())
        .await
        .unwrap();
    assert_eq!(rcpt_resp.status(), StatusCode::OK);
}

#[tokio::test]
async fn test_full_18mb_upload_and_lenient_formats() {
    // Verify 18MB kpi_5min.csv upload + non-UTF8 maintenance.csv + POST /api/run works cleanly
    let data_dir = Path::new("../data");
    if !data_dir.join("kpi_5min.csv").exists() {
        return;
    }
    let tmp = TestDir::new();
    let state = AppState::new(tmp.path().to_path_buf(), RuleSet::default());
    let app = build_router(state);

    let cells_bytes = std::fs::read(data_dir.join("cells.csv")).unwrap();
    let kpi_bytes = std::fs::read(data_dir.join("kpi_5min.csv")).unwrap();
    // Maintenance with non-UTF-8 en-dash byte (0x96), "IST" suffix, lowercase am/pm, and one bad row
    let maint_bytes = b"ticket,site_id,activity,start_ist,end_ist|\n\
                        CRQ-9001,MH1005,Upgrade \x96 RRU,08/12/2026 2:00:00 am IST,08/12/2026 4:00:00 am IST|\n\
                        CRQ-BAD,MH1006,Malformed,not-a-date,also-bad|\n"
        .to_vec();

    for (uri, payload) in [
        ("/api/upload/cells", cells_bytes),
        ("/api/upload/maintenance", maint_bytes),
        ("/api/upload/kpi_5min", kpi_bytes),
    ] {
        let resp = app
            .clone()
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri(uri)
                    .body(Body::from(payload))
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(resp.status(), StatusCode::OK);
    }

    let run_resp = app
        .oneshot(
            Request::builder()
                .method("POST")
                .uri("/api/run")
                .header("content-type", "application/json")
                .body(Body::from(r#"{"workers":4}"#))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(run_resp.status(), StatusCode::OK);
}

#[tokio::test]
async fn test_worker_invariance_and_cancellation_on_synthetic_data() {
    let data_dir = Path::new("../data");
    if !data_dir.join("kpi_5min.csv").exists() {
        return;
    }

    let mut rules_w1 = RuleSet::default();
    rules_w1.workers = 1;
    let res1 = run_pipeline(
        data_dir,
        rules_w1,
        1,
        None,
        Arc::new(AtomicBool::new(false)),
        None,
        false,
    )
    .await
    .unwrap();

    let mut rules_w8 = RuleSet::default();
    rules_w8.workers = 8;
    let res8 = run_pipeline(
        data_dir,
        rules_w8,
        2,
        None,
        Arc::new(AtomicBool::new(false)),
        None,
        false,
    )
    .await
    .unwrap();

    assert_eq!(res1.answers.a1_clean_readings, res8.answers.a1_clean_readings);
    assert_eq!(res1.answers.a2_total_traffic_gb, res8.answers.a2_total_traffic_gb);
    assert_eq!(res1.answers.a3_unplanned_incidents, res8.answers.a3_unplanned_incidents);
    assert_eq!(res1.answers.a4_mean_prb_pct, res8.answers.a4_mean_prb_pct);
    assert_eq!(res1.answers.a5_sleeping_cells, res8.answers.a5_sleeping_cells);

    assert_eq!(shard_for_cell("MH1001-1", 8), shard_for_cell("MH1001-1", 8));

    let cancel = Arc::new(AtomicBool::new(true));
    let cancelled = run_pipeline(
        data_dir,
        RuleSet::default(),
        3,
        None,
        cancel,
        None,
        false,
    )
    .await;
    assert!(matches!(cancelled, Err(PipelineError::Cancelled)));
}
