use crate::config::RuleSet;
use crate::models::{
    ApplyLateResponse, HandoverReceipt, LateApplyStats, PipelinePhase, PipelineProgress,
    ReplayDiff, ScenarioMatrixEntry, UploadedFileInfo, UploadedFilesStatus,
};
use crate::parsers::format_utc_iso;
use crate::pipeline::{
    apply_late_csv_to_snapshot, run_pipeline, PipelineError, PipelineResult,
};
use crate::rules::round_half_up_2;
use std::collections::HashMap;
use std::fs::File;
use std::io::{BufReader, Read};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::Arc;
use tokio::sync::{broadcast, RwLock};

pub struct AppState {
    pub data_dir: RwLock<PathBuf>,
    pub rules: RwLock<RuleSet>,
    pub latest_result: RwLock<Option<Arc<PipelineResult>>>,
    pub baseline_snapshot: RwLock<Option<Arc<PipelineResult>>>,
    pub latest_progress: RwLock<PipelineProgress>,
    pub baseline: RwLock<Option<(f64, usize)>>,
    pub progress_tx: broadcast::Sender<PipelineProgress>,
    pub run_counter: AtomicU64,
    pub active_cancel: RwLock<Option<Arc<AtomicBool>>>,
    pub upload_timestamps: RwLock<HashMap<String, String>>,
    pub last_late_stats: RwLock<Option<LateApplyStats>>,
    pub last_scenarios: RwLock<Vec<ScenarioMatrixEntry>>,
}

impl AppState {
    pub fn new(data_dir: PathBuf, rules: RuleSet) -> Arc<Self> {
        let _ = std::fs::create_dir_all(&data_dir);
        let (progress_tx, _) = broadcast::channel(256);
        let initial_progress = PipelineProgress {
            run_id: 0,
            phase: PipelinePhase::Idle,
            workers: rules.workers,
            rows_read: 0,
            rows_finalised: 0,
            duplicates_dropped: 0,
            malformed_rows: 0,
            watermark_iso: None,
            backpressure_events: 0,
            elapsed_ms: 0,
            answers: None,
            message: "Awaiting runtime CSV uploads (kpi_5min.csv, cells.csv, maintenance.csv)".to_string(),
        };

        let state = Arc::new(Self {
            data_dir: RwLock::new(data_dir),
            rules: RwLock::new(rules),
            latest_result: RwLock::new(None),
            baseline_snapshot: RwLock::new(None),
            latest_progress: RwLock::new(initial_progress),
            baseline: RwLock::new(None),
            progress_tx: progress_tx.clone(),
            run_counter: AtomicU64::new(0),
            active_cancel: RwLock::new(None),
            upload_timestamps: RwLock::new(HashMap::new()),
            last_late_stats: RwLock::new(None),
            last_scenarios: RwLock::new(Vec::new()),
        });

        let state_bg = Arc::clone(&state);
        let mut rx = progress_tx.subscribe();
        tokio::spawn(async move {
            while let Ok(ev) = rx.recv().await {
                let mut guard = state_bg.latest_progress.write().await;
                if ev.run_id >= guard.run_id {
                    *guard = ev;
                }
            }
        });

        state
    }

    pub async fn files_status(&self) -> UploadedFilesStatus {
        let dir = self.data_dir.read().await.clone();
        let timestamps = self.upload_timestamps.read().await;

        let inspect = |kind: &str, fname: &str| -> UploadedFileInfo {
            let p = dir.join(fname);
            if p.exists() {
                let meta = std::fs::metadata(&p).ok();
                let size_bytes = meta.map(|m| m.len()).unwrap_or(0);
                let checksum_fnv64 = compute_file_fnv64(&p).ok();
                UploadedFileInfo {
                    kind: kind.to_string(),
                    filename: fname.to_string(),
                    present: true,
                    size_bytes,
                    checksum_fnv64,
                    uploaded_at_iso: timestamps.get(kind).cloned(),
                }
            } else {
                UploadedFileInfo {
                    kind: kind.to_string(),
                    filename: fname.to_string(),
                    present: false,
                    size_bytes: 0,
                    checksum_fnv64: None,
                    uploaded_at_iso: None,
                }
            }
        };

        let kpi_5min = inspect("kpi_5min", "kpi_5min.csv");
        let cells = inspect("cells", "cells.csv");
        let maintenance = inspect("maintenance", "maintenance.csv");
        let kpi_late = inspect("kpi_late", "kpi_late.csv");
        let ready_to_run = kpi_5min.present;

        UploadedFilesStatus {
            session_dir: dir.display().to_string(),
            kpi_5min,
            cells,
            maintenance,
            kpi_late,
            ready_to_run,
        }
    }

    /// Cancel any in-flight pipeline run and start a fresh one.
    pub async fn execute_run(
        &self,
        new_rules: Option<RuleSet>,
        new_data_dir: Option<PathBuf>,
        is_replay: bool,
    ) -> Result<Arc<PipelineResult>, PipelineError> {
        if let Some(prev_cancel) = self.active_cancel.write().await.take() {
            prev_cancel.store(true, Ordering::Relaxed);
        }

        if let Some(dir) = new_data_dir {
            *self.data_dir.write().await = dir;
            if !is_replay {
                *self.baseline.write().await = None;
                *self.baseline_snapshot.write().await = None;
                *self.last_late_stats.write().await = None;
                self.last_scenarios.write().await.clear();
            }
        }
        if let Some(r) = new_rules {
            *self.rules.write().await = r;
        }

        let cancel_flag = Arc::new(AtomicBool::new(false));
        *self.active_cancel.write().await = Some(Arc::clone(&cancel_flag));

        let run_id = self.run_counter.fetch_add(1, Ordering::SeqCst) + 1;
        let data_dir = self.data_dir.read().await.clone();
        let rules = self.rules.read().await.clone();
        let baseline = *self.baseline.read().await;

        let res = run_pipeline(
            &data_dir,
            rules,
            run_id,
            Some(self.progress_tx.clone()),
            cancel_flag,
            baseline,
            is_replay,
        )
        .await;

        match res {
            Ok(result) => {
                let arc_res = Arc::new(result);
                if !is_replay || self.baseline.read().await.is_none() {
                    *self.baseline.write().await = Some((
                        arc_res.answers.a2_total_traffic_gb,
                        arc_res.answers.a3_unplanned_incidents,
                    ));
                    *self.baseline_snapshot.write().await = Some(Arc::clone(&arc_res));
                    *self.last_late_stats.write().await = None;
                    self.last_scenarios.write().await.clear();
                }
                *self.latest_result.write().await = Some(Arc::clone(&arc_res));
                Ok(arc_res)
            }
            Err(e) => {
                if !matches!(e, PipelineError::Cancelled) {
                    let _ = self.progress_tx.send(PipelineProgress {
                        run_id,
                        phase: PipelinePhase::Error,
                        workers: self.rules.read().await.workers,
                        rows_read: 0,
                        rows_finalised: 0,
                        duplicates_dropped: 0,
                        malformed_rows: 0,
                        watermark_iso: None,
                        backpressure_events: 0,
                        elapsed_ms: 0,
                        answers: None,
                        message: format!("Pipeline failed: {e}"),
                    });
                }
                Err(e)
            }
        }
    }

    /// Apply Section 14 incremental kpi_late.csv + rule threshold change without re-reading kpi_5min.csv.
    pub async fn apply_late_change_request(
        &self,
        target_min_down_intervals: usize,
    ) -> Result<ApplyLateResponse, PipelineError> {
        let base_snap = self
            .baseline_snapshot
            .read()
            .await
            .clone()
            .ok_or_else(|| {
                PipelineError::MissingInput(
                    "Run baseline pipeline on kpi_5min.csv before applying kpi_late.csv".to_string(),
                )
            })?;

        let data_dir = self.data_dir.read().await.clone();
        let late_path = data_dir.join("kpi_late.csv");
        let run_id = self.run_counter.fetch_add(1, Ordering::SeqCst) + 1;
        let baseline_min_down = base_snap.rules.min_down_intervals;

        let (late_stats, scenarios, updated_result) = apply_late_csv_to_snapshot(
            &base_snap,
            &late_path,
            target_min_down_intervals.max(1),
            baseline_min_down,
            run_id,
        )?;

        let arc_res = Arc::new(updated_result);
        *self.latest_result.write().await = Some(Arc::clone(&arc_res));
        *self.rules.write().await = arc_res.rules.clone();
        *self.last_late_stats.write().await = Some(late_stats.clone());
        *self.last_scenarios.write().await = scenarios.clone();

        let _ = self.progress_tx.send(PipelineProgress {
            run_id,
            phase: PipelinePhase::Done,
            workers: arc_res.rules.workers,
            rows_read: arc_res.audit.rows_read,
            rows_finalised: arc_res.answers.a1_clean_readings,
            duplicates_dropped: arc_res.audit.duplicates_dropped,
            malformed_rows: arc_res.audit.malformed_rows,
            watermark_iso: arc_res.audit.max_ts_iso.clone(),
            backpressure_events: 0,
            elapsed_ms: arc_res.run_duration_ms,
            answers: Some(arc_res.answers.clone()),
            message: format!(
                "Applied kpi_late.csv (filled={}, replaced={}, discarded={}) + min_down={}: A6={:.2} GB, A7={}",
                late_stats.filled_slots,
                late_stats.replaced_slots,
                late_stats.discarded_lower_seq,
                target_min_down_intervals,
                arc_res.answers.a2_total_traffic_gb,
                arc_res.answers.a3_unplanned_incidents
            ),
        });

        let baseline_a2 = base_snap.answers.a2_total_traffic_gb;
        let baseline_a3 = base_snap.answers.a3_unplanned_incidents;

        Ok(ApplyLateResponse {
            status: "completed".to_string(),
            late_stats,
            scenarios,
            overview: arc_res.to_overview(),
            diff: ReplayDiff {
                baseline_a2_gb: Some(baseline_a2),
                replay_a6_gb: arc_res.answers.a2_total_traffic_gb,
                delta_traffic_gb: Some(round_half_up_2(
                    arc_res.answers.a2_total_traffic_gb - baseline_a2,
                )),
                baseline_a3_unplanned: Some(baseline_a3),
                replay_a7_unplanned: arc_res.answers.a3_unplanned_incidents,
                delta_unplanned: Some(
                    (arc_res.answers.a3_unplanned_incidents as isize) - (baseline_a3 as isize),
                ),
                rule_version: arc_res.rules.version.clone(),
            },
        })
    }

    pub async fn build_receipt(&self) -> Result<HandoverReceipt, PipelineError> {
        let res = self
            .latest_result
            .read()
            .await
            .clone()
            .ok_or_else(|| PipelineError::MissingInput("No completed pipeline run".to_string()))?;
        let files = self.files_status().await;
        let late_stats = self.last_late_stats.read().await.clone();
        let scenarios = self.last_scenarios.read().await.clone();
        let now_epoch = chrono::Utc::now().timestamp();

        Ok(HandoverReceipt {
            generated_at_iso: format_utc_iso(now_epoch),
            run_id: res.run_id,
            rule_set: res.rules.clone(),
            files,
            late_stats,
            scenarios,
            answers: res.answers.clone(),
            audit: res.audit.clone(),
        })
    }
}

fn compute_file_fnv64(path: &Path) -> std::io::Result<String> {
    let file = File::open(path)?;
    let mut reader = BufReader::with_capacity(64 * 1024, file);
    let mut buf = [0u8; 32 * 1024];
    let mut hash: u64 = 0xcbf29ce484222325;
    loop {
        let n = reader.read(&mut buf)?;
        if n == 0 {
            break;
        }
        for &b in &buf[..n] {
            hash ^= b as u64;
            hash = hash.wrapping_mul(0x100000001b3);
        }
    }
    Ok(format!("{hash:016x}"))
}
