use crate::config::RuleSet;
use crate::models::{
    AnswersSnapshot, CellDownRun, CellMeta, CleanSlotEntry, DataAuditReport, HeatmapCellMeta,
    HeatmapMaintenanceBand, HeatmapResponse, HourlyNetworkPoint, Incident, IntervalStatus,
    LateApplyStats, MaintenanceWindow, OverviewResponse, PipelinePhase, PipelineProgress,
    RawKpiRow, ScenarioMatrixEntry, SleepingSuspect, TimeBounds, VendorBreakdown,
};
use crate::parsers::{
    detect_delimiter, format_utc_iso, infer_site_id, load_cells_csv, load_maintenance_csv,
    parse_kpi_fields_with_map, read_line_lossy, split_csv_line_with_delim, KpiHeaderMap,
    ParseError,
};
use crate::rules::{
    build_dictionary_findings, build_incidents, detect_sleeping_cells, round_half_up_2,
    shard_for_cell, CellAccumulator, CellDedupeBuffer,
};
use std::collections::{BTreeMap, HashMap, HashSet};
use std::fs::File;
use std::io::BufReader;
use std::path::Path;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::Arc;
use std::time::Instant;
use thiserror::Error;
use tokio::sync::{broadcast, mpsc};

#[derive(Debug, Error)]
pub enum PipelineError {
    #[error("Parse error: {0}")]
    Parse(#[from] ParseError),
    #[error("I/O error: {0}")]
    Io(#[from] std::io::Error),
    #[error("Missing required file: {0}")]
    MissingInput(String),
    #[error("Pipeline cancelled due to newer replay request")]
    Cancelled,
    #[error("Worker failure: {0}")]
    WorkerFailed(String),
}

/// Complete immutable output of a finished pipeline run (also serves as Section 14 clean store).
#[derive(Debug, Clone)]
pub struct PipelineResult {
    pub run_id: u64,
    pub rules: RuleSet,
    pub time_bounds: TimeBounds,
    pub cells_meta: HashMap<String, CellMeta>,
    pub maint_windows: Vec<MaintenanceWindow>,
    pub cell_accs: BTreeMap<String, CellAccumulator>,
    pub incidents: Vec<Incident>,
    pub sleeping_suspects: Vec<SleepingSuspect>,
    pub audit: DataAuditReport,
    pub answers: AnswersSnapshot,
    pub hourly_series: Vec<HourlyNetworkPoint>,
    pub vendor_breakdown: Vec<VendorBreakdown>,
    pub run_duration_ms: u64,
}

impl PipelineResult {
    pub fn to_overview(&self) -> OverviewResponse {
        OverviewResponse {
            answers: self.answers.clone(),
            audit: self.audit.clone(),
            time_bounds: self.time_bounds,
            hourly_series: self.hourly_series.clone(),
            vendor_breakdown: self.vendor_breakdown.clone(),
            run_duration_ms: self.run_duration_ms,
            workers_used: self.rules.workers,
            run_id: self.run_id,
        }
    }

    pub fn build_heatmap(&self, from_slot: usize, to_slot: usize, metric: &str) -> HeatmapResponse {
        let total = self.time_bounds.total_slots;
        let from = from_slot.min(total);
        let to = to_slot.clamp(from, total);
        let span = to - from;

        let mut cells = Vec::with_capacity(self.cell_accs.len());
        let mut values = Vec::with_capacity(self.cell_accs.len() * span);
        let mut included_sites = HashSet::new();

        for (cid, acc) in &self.cell_accs {
            let meta = self.cells_meta.get(cid);
            let site_id = meta
                .map(|m| m.site_id.clone())
                .unwrap_or_else(|| acc.site_id.clone());
            included_sites.insert(site_id.clone());

            cells.push(HeatmapCellMeta {
                cell_id: cid.clone(),
                site_id,
                cluster: meta.map(|m| m.cluster.clone()).unwrap_or_default(),
                vendor: meta.map(|m| m.vendor.clone()).unwrap_or_default(),
                band_mhz: meta.map(|m| m.band_mhz).unwrap_or(0),
                status: meta
                    .map(|m| m.status.clone())
                    .unwrap_or_else(|| "unknown".to_string()),
            });

            for slot in from..to {
                let ts = self.time_bounds.slot_to_ts(slot);
                let val = match acc.clean_slots.get(&ts) {
                    None => match metric {
                        "status" => IntervalStatus::Missing as u8 as f32,
                        _ => -1.0,
                    },
                    Some(sm) => match metric {
                        "volume" => (sm.volume_bytes as f32) / 1_000_000.0,
                        "prb" => sm.prb_util.map(|p| p as f32).unwrap_or(-1.0),
                        _ => sm.status as u8 as f32,
                    },
                };
                values.push(val);
            }
        }

        let maintenance_bands = self
            .maint_windows
            .iter()
            .filter(|mw| included_sites.contains(&mw.site_id))
            .filter_map(|mw| {
                let s_slot = ((mw.start_utc - self.time_bounds.start_epoch)
                    / self.time_bounds.interval_secs)
                    .clamp(0, total as i64) as usize;
                let e_slot = ((mw.end_utc - self.time_bounds.start_epoch)
                    / self.time_bounds.interval_secs)
                    .clamp(0, total as i64) as usize;
                if e_slot <= from || s_slot >= to {
                    return None;
                }
                Some(HeatmapMaintenanceBand {
                    site_id: mw.site_id.clone(),
                    ticket: mw.ticket.clone(),
                    activity: mw.activity.clone(),
                    start_slot: s_slot.max(from),
                    end_slot: e_slot.min(to),
                })
            })
            .collect();

        HeatmapResponse {
            from_slot: from,
            to_slot: to,
            total_slots: total,
            start_epoch: self.time_bounds.start_epoch,
            interval_secs: self.time_bounds.interval_secs,
            metric: metric.to_string(),
            cells,
            values,
            maintenance_bands,
        }
    }
}

struct WorkerPartial {
    cell_accs: BTreeMap<String, CellAccumulator>,
    duplicates_dropped: u64,
    late_rows_seen: u64,
    late_rule_violations: u64,
}

struct SharedCounters {
    rows_read: AtomicU64,
    rows_finalised: AtomicU64,
    duplicates_dropped: AtomicU64,
    malformed_rows: AtomicU64,
    backpressure_events: AtomicU64,
    max_watermark_ts: AtomicU64,
}

impl SharedCounters {
    fn new() -> Self {
        Self {
            rows_read: AtomicU64::new(0),
            rows_finalised: AtomicU64::new(0),
            duplicates_dropped: AtomicU64::new(0),
            malformed_rows: AtomicU64::new(0),
            backpressure_events: AtomicU64::new(0),
            max_watermark_ts: AtomicU64::new(0),
        }
    }
}

/// Execute the full streaming multi-worker pipeline for a given data directory and RuleSet.
pub async fn run_pipeline(
    data_dir: &Path,
    rules: RuleSet,
    run_id: u64,
    progress_tx: Option<broadcast::Sender<PipelineProgress>>,
    cancel_flag: Arc<AtomicBool>,
    baseline: Option<(f64, usize)>,
    is_replay: bool,
) -> Result<PipelineResult, PipelineError> {
    let started = Instant::now();
    let workers_count = rules.workers.max(1);
    let channel_cap = rules.channel_cap.max(4);
    let step_secs = rules.interval_secs.max(1);

    let cells_path = data_dir.join("cells.csv");
    let maint_path = data_dir.join("maintenance.csv");
    let kpi_path = data_dir.join("kpi_5min.csv");

    if !kpi_path.exists() {
        return Err(PipelineError::MissingInput(
            "kpi_5min.csv has not been uploaded yet".to_string(),
        ));
    }

    let cells_meta = Arc::new(if cells_path.exists() {
        load_cells_csv(&cells_path)?
    } else {
        HashMap::new()
    });
    let maint_windows = if maint_path.exists() {
        load_maintenance_csv(&maint_path)?
    } else {
        Vec::new()
    };

    let counters = Arc::new(SharedCounters::new());

    if let Some(tx) = &progress_tx {
        let _ = tx.send(PipelineProgress {
            run_id,
            phase: PipelinePhase::Streaming,
            workers: workers_count,
            rows_read: 0,
            rows_finalised: 0,
            duplicates_dropped: 0,
            malformed_rows: 0,
            watermark_iso: None,
            backpressure_events: 0,
            elapsed_ms: 0,
            answers: None,
            message: format!("Started streaming kpi_5min.csv with {} worker(s)", workers_count),
        });
    }

    let mut worker_txs: Vec<mpsc::Sender<RawKpiRow>> = Vec::with_capacity(workers_count);
    let mut worker_handles = Vec::with_capacity(workers_count);

    for _worker_idx in 0..workers_count {
        let (tx, mut rx) = mpsc::channel(channel_cap);
        worker_txs.push(tx);

        let meta_ref = Arc::clone(&cells_meta);
        let rules_clone = rules.clone();
        let counters_ref = Arc::clone(&counters);
        let cancel_ref = Arc::clone(&cancel_flag);

        let handle = tokio::spawn(async move {
            let mut dedupe_map: HashMap<String, CellDedupeBuffer> = HashMap::new();
            let mut acc_map: BTreeMap<String, CellAccumulator> = BTreeMap::new();
            let mut worker_max_ts: i64 = i64::MIN;
            let mut last_sweep_ts: Option<i64> = None;

            while let Some(row) = rx.recv().await {
                if cancel_ref.load(Ordering::Relaxed) {
                    return Err(PipelineError::Cancelled);
                }

                if rules_clone.debug_worker_delay_us > 0 {
                    tokio::time::sleep(std::time::Duration::from_micros(
                        rules_clone.debug_worker_delay_us,
                    ))
                    .await;
                }

                if row.ts_epoch > worker_max_ts {
                    worker_max_ts = row.ts_epoch;
                    let wm = (worker_max_ts - rules_clone.late_window_secs).max(0) as u64;
                    counters_ref.max_watermark_ts.fetch_max(wm, Ordering::Relaxed);
                }

                let buf = dedupe_map.entry(row.cell_id.clone()).or_default();
                let before_dup = buf.duplicates_dropped;
                buf.insert(row, worker_max_ts, rules_clone.late_window_secs);
                let delta_dup = buf.duplicates_dropped - before_dup;
                if delta_dup > 0 {
                    counters_ref
                        .duplicates_dropped
                        .fetch_add(delta_dup, Ordering::Relaxed);
                }

                let should_sweep = match last_sweep_ts {
                    None => true,
                    Some(prev) => worker_max_ts.saturating_sub(prev) >= step_secs,
                };
                if should_sweep {
                    last_sweep_ts = Some(worker_max_ts);
                    let mut finalized_now = 0u64;
                    for (cid, cell_buf) in dedupe_map.iter_mut() {
                        let ready =
                            cell_buf.drain_finalized(worker_max_ts, rules_clone.late_window_secs);
                        if !ready.is_empty() {
                            let meta = meta_ref.get(cid);
                            let site_id = meta
                                .map(|m| m.site_id.clone())
                                .unwrap_or_else(|| infer_site_id(cid));
                            let acc = acc_map
                                .entry(cid.clone())
                                .or_insert_with(|| CellAccumulator::new(cid.clone(), site_id));
                            for r in &ready {
                                acc.push_finalized(r, meta, &rules_clone);
                                finalized_now += 1;
                            }
                        }
                    }
                    if finalized_now > 0 {
                        counters_ref
                            .rows_finalised
                            .fetch_add(finalized_now, Ordering::Relaxed);
                    }
                }
            }

            if cancel_ref.load(Ordering::Relaxed) {
                return Err(PipelineError::Cancelled);
            }

            let mut duplicates_dropped = 0u64;
            let mut late_rows_seen = 0u64;
            let mut late_rule_violations = 0u64;
            let mut flushed = 0u64;

            for (cid, cell_buf) in dedupe_map.iter_mut() {
                duplicates_dropped += cell_buf.duplicates_dropped;
                late_rows_seen += cell_buf.late_rows_seen;
                late_rule_violations += cell_buf.late_rule_violations;

                let remaining = cell_buf.drain_all();
                if !remaining.is_empty() {
                    let meta = meta_ref.get(cid);
                    let site_id = meta
                        .map(|m| m.site_id.clone())
                        .unwrap_or_else(|| infer_site_id(cid));
                    let acc = acc_map
                        .entry(cid.clone())
                        .or_insert_with(|| CellAccumulator::new(cid.clone(), site_id));
                    for r in &remaining {
                        acc.push_finalized(r, meta, &rules_clone);
                        flushed += 1;
                    }
                }
            }

            if flushed > 0 {
                counters_ref
                    .rows_finalised
                    .fetch_add(flushed, Ordering::Relaxed);
            }

            for acc in acc_map.values_mut() {
                acc.finish(&rules_clone);
            }

            Ok(WorkerPartial {
                cell_accs: acc_map,
                duplicates_dropped,
                late_rows_seen,
                late_rule_violations,
            })
        });

        worker_handles.push(handle);
    }

    let reporter_done = Arc::new(AtomicBool::new(false));
    let reporter_handle = if let Some(tx) = progress_tx.clone() {
        let counters_ref = Arc::clone(&counters);
        let done_ref = Arc::clone(&reporter_done);
        Some(tokio::spawn(async move {
            while !done_ref.load(Ordering::Relaxed) {
                tokio::time::sleep(std::time::Duration::from_millis(120)).await;
                if done_ref.load(Ordering::Relaxed) {
                    break;
                }
                let wm = counters_ref.max_watermark_ts.load(Ordering::Relaxed);
                let _ = tx.send(PipelineProgress {
                    run_id,
                    phase: PipelinePhase::Streaming,
                    workers: workers_count,
                    rows_read: counters_ref.rows_read.load(Ordering::Relaxed),
                    rows_finalised: counters_ref.rows_finalised.load(Ordering::Relaxed),
                    duplicates_dropped: counters_ref.duplicates_dropped.load(Ordering::Relaxed),
                    malformed_rows: counters_ref.malformed_rows.load(Ordering::Relaxed),
                    watermark_iso: if wm > 0 {
                        Some(format_utc_iso(wm as i64))
                    } else {
                        None
                    },
                    backpressure_events: counters_ref.backpressure_events.load(Ordering::Relaxed),
                    elapsed_ms: started.elapsed().as_millis() as u64,
                    answers: None,
                    message: "Streaming and deduplicating rows...".to_string(),
                });
            }
        }))
    } else {
        None
    };

    let counters_reader = Arc::clone(&counters);
    let cancel_reader = Arc::clone(&cancel_flag);
    let kpi_path_owned = kpi_path.clone();
    let first_err: Arc<std::sync::Mutex<Option<String>>> = Arc::new(std::sync::Mutex::new(None));
    let first_err_reader = Arc::clone(&first_err);

    let reader_res = tokio::task::spawn_blocking(move || -> Result<(), PipelineError> {
        let file = File::open(&kpi_path_owned)?;
        let mut reader = BufReader::with_capacity(64 * 1024, file);
        let mut raw_buf = Vec::with_capacity(512);

        let header_line = match read_line_lossy(&mut reader, &mut raw_buf)? {
            Some(h) => h,
            None => return Ok(()),
        };
        let delim = detect_delimiter(&header_line);
        let headers = split_csv_line_with_delim(&header_line, delim);
        let col_map = KpiHeaderMap::from_headers(&headers);

        while let Some(line) = read_line_lossy(&mut reader, &mut raw_buf)? {
            if line.trim().is_empty() {
                continue;
            }
            if cancel_reader.load(Ordering::Relaxed) {
                return Err(PipelineError::Cancelled);
            }
            counters_reader.rows_read.fetch_add(1, Ordering::Relaxed);

            let fields = split_csv_line_with_delim(&line, delim);
            match parse_kpi_fields_with_map(&fields, step_secs, &col_map) {
                Ok(row) => {
                    let shard = shard_for_cell(&row.cell_id, workers_count);
                    let tx = &worker_txs[shard];
                    match tx.try_send(row) {
                        Ok(()) => {}
                        Err(mpsc::error::TrySendError::Full(r)) => {
                            counters_reader
                                .backpressure_events
                                .fetch_add(1, Ordering::Relaxed);
                            tx.blocking_send(r).map_err(|_| {
                                PipelineError::WorkerFailed(format!(
                                    "Worker {shard} channel closed unexpectedly"
                                ))
                            })?;
                        }
                        Err(mpsc::error::TrySendError::Closed(_)) => {
                            return Err(PipelineError::WorkerFailed(format!(
                                "Worker {shard} channel closed unexpectedly"
                            )));
                        }
                    }
                }
                Err(err_msg) => {
                    counters_reader
                        .malformed_rows
                        .fetch_add(1, Ordering::Relaxed);
                    if let Ok(mut guard) = first_err_reader.lock() {
                        if guard.is_none() {
                            *guard = Some(err_msg);
                        }
                    }
                }
            }
        }

        drop(worker_txs);
        Ok(())
    })
    .await
    .map_err(|e| PipelineError::WorkerFailed(format!("Reader panicked: {e}")))?;

    let mut merged_accs: BTreeMap<String, CellAccumulator> = BTreeMap::new();
    let mut total_dups = 0u64;
    let mut total_late_seen = 0u64;
    let mut total_late_violations = 0u64;

    for (idx, handle) in worker_handles.into_iter().enumerate() {
        let partial = handle
            .await
            .map_err(|e| PipelineError::WorkerFailed(format!("Worker {idx} panicked: {e}")))??;
        total_dups += partial.duplicates_dropped;
        total_late_seen += partial.late_rows_seen;
        total_late_violations += partial.late_rule_violations;
        for (cid, acc) in partial.cell_accs {
            merged_accs.insert(cid, acc);
        }
    }

    reporter_done.store(true, Ordering::Relaxed);
    if let Some(rh) = reporter_handle {
        let _ = rh.await;
    }

    reader_res?;

    if cancel_flag.load(Ordering::Relaxed) {
        return Err(PipelineError::Cancelled);
    }

    if let Some(tx) = &progress_tx {
        let _ = tx.send(PipelineProgress {
            run_id,
            phase: PipelinePhase::Finalizing,
            workers: workers_count,
            rows_read: counters.rows_read.load(Ordering::Relaxed),
            rows_finalised: counters.rows_finalised.load(Ordering::Relaxed),
            duplicates_dropped: total_dups,
            malformed_rows: counters.malformed_rows.load(Ordering::Relaxed),
            watermark_iso: None,
            backpressure_events: counters.backpressure_events.load(Ordering::Relaxed),
            elapsed_ms: started.elapsed().as_millis() as u64,
            answers: None,
            message: "Finalizing dynamic time bounds, incidents, and sleeping-cell analysis..."
                .to_string(),
        });
    }

    let rows_read_total = counters.rows_read.load(Ordering::Relaxed);
    let malformed_total = counters.malformed_rows.load(Ordering::Relaxed);
    let finalized_total = counters.rows_finalised.load(Ordering::Relaxed);

    if rows_read_total > 0 && finalized_total == 0 {
        let sample = first_err
            .lock()
            .ok()
            .and_then(|g| g.clone())
            .unwrap_or_else(|| "unknown format mismatch".to_string());
        return Err(PipelineError::MissingInput(format!(
            "All {rows_read_total} KPI rows failed to parse ({malformed_total} malformed). First error: {sample}"
        )));
    }

    let result = assemble_pipeline_result(
        run_id,
        rules,
        (*cells_meta).clone(),
        maint_windows,
        merged_accs,
        counters.rows_read.load(Ordering::Relaxed),
        counters.malformed_rows.load(Ordering::Relaxed),
        total_dups,
        total_late_seen,
        total_late_violations,
        baseline,
        is_replay,
        started.elapsed().as_millis() as u64,
    );

    if let Some(tx) = &progress_tx {
        let _ = tx.send(PipelineProgress {
            run_id,
            phase: PipelinePhase::Done,
            workers: workers_count,
            rows_read: result.audit.rows_read,
            rows_finalised: result.answers.a1_clean_readings,
            duplicates_dropped: total_dups,
            malformed_rows: result.audit.malformed_rows,
            watermark_iso: result.audit.max_ts_iso.clone(),
            backpressure_events: counters.backpressure_events.load(Ordering::Relaxed),
            elapsed_ms: result.run_duration_ms,
            answers: Some(result.answers.clone()),
            message: format!(
                "Completed run #{run_id} in {}ms — A1={}, A2={:.2} GB, A3={}, A4={:.2}%, A5=[{}]",
                result.run_duration_ms,
                result.answers.a1_clean_readings,
                result.answers.a2_total_traffic_gb,
                result.answers.a3_unplanned_incidents,
                result.answers.a4_mean_prb_pct.unwrap_or(0.0),
                result.answers.a5_sleeping_cells
            ),
        });
    }

    Ok(result)
}

#[allow(clippy::too_many_arguments)]
pub fn assemble_pipeline_result(
    run_id: u64,
    rules: RuleSet,
    cells_meta: HashMap<String, CellMeta>,
    maint_windows: Vec<MaintenanceWindow>,
    merged_accs: BTreeMap<String, CellAccumulator>,
    rows_read: u64,
    malformed_rows: u64,
    total_dups: u64,
    total_late_seen: u64,
    total_late_violations: u64,
    baseline: Option<(f64, usize)>,
    is_replay: bool,
    run_duration_ms: u64,
) -> PipelineResult {
    let mut clean_readings = 0u64;
    let mut total_bytes: u128 = 0;
    let mut prb_sum = 0.0f64;
    let mut prb_count = 0u64;
    let mut prb_non_empty_count = 0u64;
    let mut prb_out_of_range_count = 0u64;
    let mut prb_min: Option<f64> = None;
    let mut prb_max: Option<f64> = None;
    let mut avail_min: Option<u32> = None;
    let mut avail_max: Option<u32> = None;
    let mut min_ts: Option<i64> = None;
    let mut max_ts: Option<i64> = None;
    let mut non_5min_aligned_rows = 0u64;
    let mut unknown_cell_rows = 0u64;
    let mut post_decomm_rows = 0u64;
    let mut counter_restarts = 0u64;
    let mut scientific_notation_rows = 0u64;
    let mut all_down_runs: Vec<CellDownRun> = Vec::new();

    for acc in merged_accs.values() {
        clean_readings += acc.clean_readings;
        total_bytes += acc.total_bytes;
        prb_sum += acc.prb_sum;
        prb_count += acc.prb_count;
        prb_non_empty_count += acc.prb_non_empty_count;
        prb_out_of_range_count += acc.prb_out_of_range_count;
        if let Some(v) = acc.prb_min {
            prb_min = Some(prb_min.map_or(v, |m| m.min(v)));
        }
        if let Some(v) = acc.prb_max {
            prb_max = Some(prb_max.map_or(v, |m| m.max(v)));
        }
        if let Some(v) = acc.avail_min {
            avail_min = Some(avail_min.map_or(v, |m| m.min(v)));
        }
        if let Some(v) = acc.avail_max {
            avail_max = Some(avail_max.map_or(v, |m| m.max(v)));
        }
        if let Some(v) = acc.min_ts {
            min_ts = Some(min_ts.map_or(v, |m| m.min(v)));
        }
        if let Some(v) = acc.max_ts {
            max_ts = Some(max_ts.map_or(v, |m| m.max(v)));
        }
        non_5min_aligned_rows += acc.non_5min_aligned_rows;
        unknown_cell_rows += acc.unknown_cell_rows;
        post_decomm_rows += acc.post_decomm_rows;
        counter_restarts += acc.counter_restarts;
        scientific_notation_rows += acc.scientific_notation_rows;
        all_down_runs.extend(acc.down_runs.iter().cloned());
    }

    let step = rules.interval_secs.max(1);
    let time_bounds = match (min_ts, max_ts) {
        (Some(lo), Some(hi)) => TimeBounds::from_min_max(lo, hi, step),
        _ => TimeBounds::from_min_max(0, 0, step),
    };

    let incidents = build_incidents(
        &all_down_runs,
        &cells_meta,
        &maint_windows,
        &rules,
        time_bounds,
    );
    let planned_incidents = incidents.iter().filter(|i| i.planned).count();
    let unplanned_incidents = incidents.len() - planned_incidents;

    let sleeping_suspects =
        detect_sleeping_cells(&merged_accs, &cells_meta, &maint_windows, &rules, time_bounds);

    let a2_total_traffic_gb = round_half_up_2((total_bytes as f64) / 1_000_000_000.0);
    let a4_mean_prb_pct = if prb_count > 0 {
        Some(round_half_up_2(prb_sum / (prb_count as f64)))
    } else {
        None
    };
    let a5_sleeping_cells = sleeping_suspects
        .iter()
        .filter(|s| s.is_sleeping)
        .map(|s| s.cell_id.as_str())
        .collect::<Vec<_>>()
        .join(", ");

    let (baseline_gb, baseline_unplanned, a6_gb, a7_unplanned) = match (baseline, is_replay) {
        (Some((bgb, bunp)), true) => (
            Some(bgb),
            Some(bunp),
            Some(a2_total_traffic_gb),
            Some(unplanned_incidents),
        ),
        _ => (
            Some(a2_total_traffic_gb),
            Some(unplanned_incidents),
            None,
            None,
        ),
    };

    let answers = AnswersSnapshot {
        a1_clean_readings: clean_readings,
        a2_total_traffic_gb,
        a3_unplanned_incidents: unplanned_incidents,
        a4_mean_prb_pct,
        a5_sleeping_cells,
        a6_replay_traffic_gb: a6_gb,
        a7_replay_unplanned_incidents: a7_unplanned,
        baseline_traffic_gb: baseline_gb,
        baseline_unplanned_incidents: baseline_unplanned,
        total_incidents: incidents.len(),
        planned_incidents,
        rule_version: rules.version.clone(),
    };

    let mut audit = DataAuditReport {
        rows_read,
        malformed_rows,
        clean_readings,
        duplicates_dropped: total_dups,
        late_rows_seen: total_late_seen,
        late_rule_violations: total_late_violations,
        non_5min_aligned_rows,
        unknown_cell_rows,
        post_decomm_rows,
        counter_restarts,
        scientific_notation_rows,
        prb_non_empty_count,
        prb_out_of_range_count,
        prb_min,
        prb_max,
        avail_min,
        avail_max,
        min_ts_iso: min_ts.map(format_utc_iso),
        max_ts_iso: max_ts.map(format_utc_iso),
        dictionary_findings: Vec::new(),
    };
    audit.dictionary_findings = build_dictionary_findings(&audit);

    // Dynamic hourly series covering [time_bounds.start_epoch, time_bounds.end_epoch)
    let span_secs = (time_bounds.end_epoch - time_bounds.start_epoch).max(3600);
    let num_hours = (((span_secs + 3599) / 3600) as usize).min(24 * 365);
    let mut hr_buckets: Vec<(u128, f64, u64, u64)> = vec![(0, 0.0, 0, 0); num_hours];

    for acc in merged_accs.values() {
        for (&ts, sm) in &acc.clean_slots {
            if ts < time_bounds.start_epoch || ts >= time_bounds.end_epoch {
                continue;
            }
            let hr = ((ts - time_bounds.start_epoch) / 3600) as usize;
            if hr < num_hours {
                hr_buckets[hr].0 += sm.volume_bytes as u128;
                if sm.prb_included {
                    if let Some(p) = sm.prb_util {
                        hr_buckets[hr].1 += p;
                        hr_buckets[hr].2 += 1;
                    }
                }
                if sm.status == IntervalStatus::Down {
                    hr_buckets[hr].3 += 1;
                }
            }
        }
    }

    let hourly_series = hr_buckets
        .into_iter()
        .enumerate()
        .map(|(hr, (bytes, p_sum, p_cnt, downs))| {
            let ts = time_bounds.start_epoch + (hr as i64) * 3600;
            let ts_iso = format_utc_iso(ts);
            let label = format!("D{} {}", (hr / 24) + 1, &ts_iso[11..16]);
            HourlyNetworkPoint {
                hour_index: hr,
                label,
                ts_iso,
                traffic_gb: round_half_up_2((bytes as f64) / 1_000_000_000.0),
                mean_prb: if p_cnt > 0 {
                    Some(round_half_up_2(p_sum / p_cnt as f64))
                } else {
                    None
                },
                down_intervals: downs,
            }
        })
        .collect();

    let mut vendor_map: BTreeMap<String, (usize, u128, usize, usize)> = BTreeMap::new();
    for (cid, acc) in &merged_accs {
        let vendor = cells_meta
            .get(cid)
            .map(|m| m.vendor.clone())
            .unwrap_or_else(|| "UNKNOWN".to_string());
        let entry = vendor_map.entry(vendor).or_insert((0, 0, 0, 0));
        entry.0 += 1;
        entry.1 += acc.total_bytes;
    }
    for inc in &incidents {
        let entry = vendor_map
            .entry(inc.vendor.clone())
            .or_insert((0, 0, 0, 0));
        if inc.planned {
            entry.3 += 1;
        } else {
            entry.2 += 1;
        }
    }
    let vendor_breakdown = vendor_map
        .into_iter()
        .map(|(vendor, (cell_count, bytes, unp, pln))| VendorBreakdown {
            vendor,
            cell_count,
            traffic_gb: round_half_up_2((bytes as f64) / 1_000_000_000.0),
            unplanned_incidents: unp,
            planned_incidents: pln,
        })
        .collect();

    PipelineResult {
        run_id,
        rules,
        time_bounds,
        cells_meta,
        maint_windows,
        cell_accs: merged_accs,
        incidents,
        sleeping_suspects,
        audit,
        answers,
        hourly_series,
        vendor_breakdown,
        run_duration_ms,
    }
}

/// Section 14 incremental late-row application + 4-scenario matrix evaluation on the clean snapshot.
pub fn apply_late_csv_to_snapshot(
    base_snapshot: &PipelineResult,
    late_csv_path: &Path,
    target_min_down_intervals: usize,
    baseline_min_down_intervals: usize,
    run_id: u64,
) -> Result<(LateApplyStats, Vec<ScenarioMatrixEntry>, PipelineResult), PipelineError> {
    let started = Instant::now();
    if !late_csv_path.exists() {
        return Err(PipelineError::MissingInput(
            "kpi_late.csv has not been uploaded yet".to_string(),
        ));
    }

    let file = File::open(late_csv_path)?;
    let mut reader = BufReader::with_capacity(64 * 1024, file);
    let mut raw_buf = Vec::with_capacity(512);
    let header_line = match read_line_lossy(&mut reader, &mut raw_buf)? {
        Some(h) => h,
        None => return Err(PipelineError::MissingInput("kpi_late.csv is empty".to_string())),
    };
    let delim = detect_delimiter(&header_line);
    let headers = split_csv_line_with_delim(&header_line, delim);
    let col_map = KpiHeaderMap::from_headers(&headers);
    let mut stats = LateApplyStats {
        delimiter_detected: if delim == '\t' {
            "TAB".to_string()
        } else {
            "COMMA".to_string()
        },
        ..Default::default()
    };

    // 1. Stream kpi_late.csv and apply R1 within the late file first (Section 14.3 row 8).
    let mut late_dedup: BTreeMap<(String, i64), RawKpiRow> = BTreeMap::new();
    let step_secs = base_snapshot.rules.interval_secs.max(1);
    let bounds = base_snapshot.time_bounds;
    let has_cells_inventory = !base_snapshot.cells_meta.is_empty();

    while let Some(line) = read_line_lossy(&mut reader, &mut raw_buf)? {
        if line.trim().is_empty() {
            continue;
        }
        stats.rows_read += 1;
        let fields = split_csv_line_with_delim(&line, delim);
        match parse_kpi_fields_with_map(&fields, step_secs, &col_map) {
            Ok(row) => {
                if row.scientific_notation_counter {
                    stats.scientific_notation_rows += 1;
                }
                // Check bounds & known cells (Section 14.3 row 9)
                if row.ts_epoch < bounds.start_epoch || row.ts_epoch >= bounds.end_epoch {
                    stats.rejected_outside_window += 1;
                    continue;
                }
                if has_cells_inventory
                    && !base_snapshot.cells_meta.contains_key(&row.cell_id)
                    && !base_snapshot.rules.include_unknown_cells
                {
                    stats.rejected_unknown_cells += 1;
                    continue;
                }
                let key = (row.cell_id.clone(), row.ts_epoch);
                match late_dedup.get_mut(&key) {
                    Some(existing) => {
                        if row.ingest_seq > existing.ingest_seq {
                            *existing = row;
                        } else {
                            stats.discarded_lower_seq += 1;
                        }
                    }
                    None => {
                        late_dedup.insert(key, row);
                    }
                }
            }
            Err(_) => {
                stats.malformed_rows += 1;
            }
        }
    }

    // 2. Apply deduplicated late rows against a clone of the clean snapshot.
    let mut late_accs = base_snapshot.cell_accs.clone();
    let mut dirty_cells: HashSet<String> = HashSet::new();

    for ((cid, ts), row) in late_dedup {
        let meta = base_snapshot.cells_meta.get(&cid);
        let site_id = meta
            .map(|m| m.site_id.clone())
            .unwrap_or_else(|| infer_site_id(&cid));
        let acc = late_accs
            .entry(cid.clone())
            .or_insert_with(|| CellAccumulator::new(cid.clone(), site_id));

        if let Some(existing) = acc.clean_slots.get(&ts) {
            if row.ingest_seq > existing.ingest_seq {
                stats.replaced_slots += 1;
                let (slot_prb, prb_inc) = eval_prb_pure(row.prb_util, &base_snapshot.rules);
                acc.clean_slots.insert(
                    ts,
                    CleanSlotEntry {
                        ts_epoch: ts,
                        ingest_seq: row.ingest_seq,
                        dl_bytes_total: row.dl_bytes_total,
                        volume_bytes: 0,
                        prb_util: slot_prb,
                        prb_included: prb_inc,
                        rrc_conn: row.rrc_conn,
                        drop_calls: row.drop_calls,
                        call_attempts: row.call_attempts,
                        avail_sec: row.avail_sec,
                        status: if row.avail_sec <= base_snapshot.rules.down_avail_threshold {
                            IntervalStatus::Down
                        } else {
                            IntervalStatus::Up
                        },
                        scientific_notation: row.scientific_notation_counter,
                    },
                );
                dirty_cells.insert(cid);
            } else {
                stats.discarded_lower_seq += 1;
            }
        } else {
            stats.filled_slots += 1;
            let (slot_prb, prb_inc) = eval_prb_pure(row.prb_util, &base_snapshot.rules);
            acc.clean_slots.insert(
                ts,
                CleanSlotEntry {
                    ts_epoch: ts,
                    ingest_seq: row.ingest_seq,
                    dl_bytes_total: row.dl_bytes_total,
                    volume_bytes: 0,
                    prb_util: slot_prb,
                    prb_included: prb_inc,
                    rrc_conn: row.rrc_conn,
                    drop_calls: row.drop_calls,
                    call_attempts: row.call_attempts,
                    avail_sec: row.avail_sec,
                    status: if row.avail_sec <= base_snapshot.rules.down_avail_threshold {
                        IntervalStatus::Down
                    } else {
                        IntervalStatus::Up
                    },
                    scientific_notation: row.scientific_notation_counter,
                },
            );
            dirty_cells.insert(cid);
        }
    }

    stats.dirty_cells_count = dirty_cells.len();

    // 3. Recompute R3 volumes & metrics for dirty cells (with baseline min_down first, then target min_down).
    let mut rules_base_thresh = base_snapshot.rules.clone();
    rules_base_thresh.min_down_intervals = baseline_min_down_intervals;

    for cid in &dirty_cells {
        if let Some(acc) = late_accs.get_mut(cid) {
            acc.recompute_from_clean_slots(&rules_base_thresh);
        }
    }

    // Build Scenario 1: Baseline (no late, baseline threshold)
    let mut base_rules = base_snapshot.rules.clone();
    base_rules.min_down_intervals = baseline_min_down_intervals;
    let base_eval = eval_snapshot_scenario(
        "Baseline (no late, threshold=2)",
        false,
        &base_snapshot.cell_accs,
        &base_snapshot.cells_meta,
        &base_snapshot.maint_windows,
        &base_rules,
        bounds,
    );

    // Scenario 2: Late rows only (late=true, baseline threshold)
    let late_only_eval = eval_snapshot_scenario(
        "Late rows only (threshold=2)",
        true,
        &late_accs,
        &base_snapshot.cells_meta,
        &base_snapshot.maint_windows,
        &rules_base_thresh,
        bounds,
    );

    // Scenario 3: Rule only (no late, target threshold across ALL cells)
    let mut rule_only_accs = base_snapshot.cell_accs.clone();
    let mut target_rules = base_snapshot.rules.clone();
    target_rules.min_down_intervals = target_min_down_intervals;
    target_rules.version = format!("v2-late-min{}", target_min_down_intervals);
    for acc in rule_only_accs.values_mut() {
        acc.recompute_down_runs_only(&target_rules);
    }
    let rule_only_eval = eval_snapshot_scenario(
        &format!("Rule only (no late, threshold={})", target_min_down_intervals),
        false,
        &rule_only_accs,
        &base_snapshot.cells_meta,
        &base_snapshot.maint_windows,
        &target_rules,
        bounds,
    );

    // Scenario 4: Both (late=true, target threshold across ALL cells) -> A6 / A7!
    for acc in late_accs.values_mut() {
        acc.recompute_down_runs_only(&target_rules);
    }
    let both_eval = eval_snapshot_scenario(
        &format!("Change Request (late + threshold={})", target_min_down_intervals),
        true,
        &late_accs,
        &base_snapshot.cells_meta,
        &base_snapshot.maint_windows,
        &target_rules,
        bounds,
    );

    let scenarios = vec![base_eval, late_only_eval, rule_only_eval, both_eval];

    let final_result = assemble_pipeline_result(
        run_id,
        target_rules,
        base_snapshot.cells_meta.clone(),
        base_snapshot.maint_windows.clone(),
        late_accs,
        base_snapshot.audit.rows_read + stats.rows_read,
        base_snapshot.audit.malformed_rows + stats.malformed_rows,
        base_snapshot.audit.duplicates_dropped + stats.discarded_lower_seq,
        base_snapshot.audit.late_rows_seen + stats.filled_slots + stats.replaced_slots,
        base_snapshot.audit.late_rule_violations,
        Some((
            base_snapshot.answers.a2_total_traffic_gb,
            base_snapshot.answers.a3_unplanned_incidents,
        )),
        true,
        started.elapsed().as_millis() as u64,
    );

    Ok((stats, scenarios, final_result))
}

fn eval_prb_pure(raw_opt: Option<f64>, rules: &RuleSet) -> (Option<f64>, bool) {
    match raw_opt {
        None => (None, false),
        Some(raw_prb) => {
            let scaled = raw_prb * rules.prb_scale;
            if scaled < 0.0 || scaled > 100.0 {
                match rules.prb_out_of_range {
                    crate::config::PrbOutOfRangePolicy::Drop => (Some(scaled), false),
                    crate::config::PrbOutOfRangePolicy::Clamp => (Some(scaled.clamp(0.0, 100.0)), true),
                    crate::config::PrbOutOfRangePolicy::Keep => (Some(scaled), true),
                }
            } else {
                (Some(scaled), true)
            }
        }
    }
}

fn eval_snapshot_scenario(
    name: &str,
    late_rows_applied: bool,
    accs: &BTreeMap<String, CellAccumulator>,
    cells_meta: &HashMap<String, CellMeta>,
    maint_windows: &[MaintenanceWindow],
    rules: &RuleSet,
    bounds: TimeBounds,
) -> ScenarioMatrixEntry {
    let mut clean = 0u64;
    let mut bytes: u128 = 0;
    let mut p_sum = 0.0f64;
    let mut p_cnt = 0u64;
    let mut runs = Vec::new();
    for acc in accs.values() {
        clean += acc.clean_readings;
        bytes += acc.total_bytes;
        p_sum += acc.prb_sum;
        p_cnt += acc.prb_count;
        runs.extend(acc.down_runs.iter().cloned());
    }
    let incs = build_incidents(&runs, cells_meta, maint_windows, rules, bounds);
    let planned = incs.iter().filter(|i| i.planned).count();
    let unplanned = incs.len() - planned;
    ScenarioMatrixEntry {
        scenario: name.to_string(),
        late_rows_applied,
        min_down_intervals: rules.min_down_intervals,
        clean_readings: clean,
        traffic_gb: round_half_up_2((bytes as f64) / 1_000_000_000.0),
        unplanned_incidents: unplanned,
        planned_incidents: planned,
        mean_prb_pct: if p_cnt > 0 {
            Some(round_half_up_2(p_sum / p_cnt as f64))
        } else {
            None
        },
    }
}
