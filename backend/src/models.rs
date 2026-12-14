use serde::{Deserialize, Serialize};

/// Dynamic dataset time boundaries derived from actual uploaded data.
#[derive(Debug, Clone, Copy, Serialize, Deserialize)]
pub struct TimeBounds {
    pub start_epoch: i64,
    pub end_epoch: i64,
    pub interval_secs: i64,
    pub total_slots: usize,
    pub day1_slots: usize,
}

impl TimeBounds {
    pub fn from_min_max(min_ts: i64, max_ts: i64, interval_secs: i64) -> Self {
        let step = interval_secs.max(1);
        let span_slots = if max_ts >= min_ts {
            ((max_ts - min_ts) / step + 1) as usize
        } else {
            1
        };
        let total_slots = span_slots.max(1);
        // Day 1 boundary is 24h from start_epoch (or half the dataset if shorter than 48h)
        let one_day_slots = (86_400 / step) as usize;
        let day1_slots = if total_slots >= one_day_slots * 2 {
            one_day_slots
        } else {
            total_slots / 2
        };
        Self {
            start_epoch: min_ts,
            end_epoch: max_ts + step,
            interval_secs: step,
            total_slots,
            day1_slots,
        }
    }

    pub fn ts_to_slot(&self, ts_epoch: i64) -> Option<usize> {
        if ts_epoch < self.start_epoch {
            return None;
        }
        let idx = ((ts_epoch - self.start_epoch) / self.interval_secs) as usize;
        if idx < self.total_slots {
            Some(idx)
        } else {
            None
        }
    }

    pub fn slot_to_ts(&self, slot: usize) -> i64 {
        self.start_epoch + (slot as i64) * self.interval_secs
    }
}

/// Metadata for a cell loaded from cells.csv.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CellMeta {
    pub cell_id: String,
    pub site_id: String,
    pub cluster: String,
    pub vendor: String,
    pub band_mhz: u32,
    pub status: String,
    pub decommissioned_at: Option<i64>,
}

/// Maintenance window loaded from maintenance.csv with IST converted to UTC epoch seconds.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct MaintenanceWindow {
    pub ticket: String,
    pub site_id: String,
    pub activity: String,
    pub start_utc: i64,
    pub end_utc: i64,
    pub start_utc_iso: String,
    pub end_utc_iso: String,
    pub start_ist_raw: String,
    pub end_ist_raw: String,
}

/// Parsed raw row from kpi_5min.csv or kpi_late.csv.
#[derive(Debug, Clone)]
pub struct RawKpiRow {
    pub ingest_seq: i64,
    pub ts_epoch: i64,
    pub cell_id: String,
    pub dl_bytes_total: u64,
    pub prb_util: Option<f64>,
    pub rrc_conn: u32,
    pub drop_calls: u32,
    pub call_attempts: u32,
    pub avail_sec: u32,
    pub non_aligned_ts: bool,
    pub scientific_notation_counter: bool,
}

/// Tri-state status for each interval (R4).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[repr(u8)]
pub enum IntervalStatus {
    Missing = 0,
    Up = 1,
    Down = 2,
}

/// Clean per-interval record stored for heatmap, sleeping cells, and Section 14 incremental updates.
#[derive(Debug, Clone, Copy, Serialize, Deserialize)]
pub struct CleanSlotEntry {
    pub ts_epoch: i64,
    pub ingest_seq: i64,
    pub dl_bytes_total: u64,
    pub volume_bytes: u64,
    pub prb_util: Option<f64>,
    pub prb_included: bool,
    pub rrc_conn: u32,
    pub drop_calls: u32,
    pub call_attempts: u32,
    pub avail_sec: u32,
    pub status: IntervalStatus,
    pub scientific_notation: bool,
}

/// Single cell's continuous down-run before site-level merging.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CellDownRun {
    pub cell_id: String,
    pub site_id: String,
    pub start_utc: i64,
    pub end_utc: i64,
    pub start_iso: String,
    pub end_iso: String,
    pub intervals: usize,
}

/// Merged site-level incident (R5 + R6).
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Incident {
    pub id: String,
    pub site_id: String,
    pub vendor: String,
    pub cluster: String,
    pub affected_cells: Vec<String>,
    pub start_utc: i64,
    pub end_utc: i64,
    pub start_iso: String,
    pub end_iso: String,
    pub start_slot: usize,
    pub end_slot: usize,
    pub duration_mins: i64,
    pub planned: bool,
    pub ticket: Option<String>,
    pub activity: Option<String>,
    pub cell_runs: Vec<CellDownRun>,
}

/// Point on a sleeping-cell comparison chart.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CurvePoint {
    pub slot: usize,
    pub time_label: String,
    pub baseline_mb: f64,
    pub actual_mb: f64,
    pub peer_median_mb: f64,
}

/// Detected sleeping-cell suspect with evidence.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SleepingSuspect {
    pub cell_id: String,
    pub site_id: String,
    pub cluster: String,
    pub vendor: String,
    pub band_mhz: u32,
    pub start_utc: i64,
    pub end_utc: i64,
    pub start_iso: String,
    pub end_iso: String,
    pub start_slot: usize,
    pub end_slot: usize,
    pub duration_mins: i64,
    pub confidence: f64,
    pub is_sleeping: bool,
    pub confidence_tier: String,
    pub expected_lost_mb: f64,
    pub avg_avail_sec: f64,
    pub avg_rrc_conn: f64,
    pub avg_call_attempts: f64,
    pub avg_prb_util: Option<f64>,
    pub curve: Vec<CurvePoint>,
}

/// Answers A1-A7 summary.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct AnswersSnapshot {
    pub a1_clean_readings: u64,
    pub a2_total_traffic_gb: f64,
    pub a3_unplanned_incidents: usize,
    pub a4_mean_prb_pct: Option<f64>,
    pub a5_sleeping_cells: String,
    pub a6_replay_traffic_gb: Option<f64>,
    pub a7_replay_unplanned_incidents: Option<usize>,
    pub baseline_traffic_gb: Option<f64>,
    pub baseline_unplanned_incidents: Option<usize>,
    pub total_incidents: usize,
    pub planned_incidents: usize,
    pub rule_version: String,
}

/// Audit metrics checking assumptions and data quality against the dictionary.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct DataAuditReport {
    pub rows_read: u64,
    pub malformed_rows: u64,
    pub clean_readings: u64,
    pub duplicates_dropped: u64,
    pub late_rows_seen: u64,
    pub late_rule_violations: u64,
    pub non_5min_aligned_rows: u64,
    pub unknown_cell_rows: u64,
    pub post_decomm_rows: u64,
    pub counter_restarts: u64,
    pub scientific_notation_rows: u64,
    pub prb_non_empty_count: u64,
    pub prb_out_of_range_count: u64,
    pub prb_min: Option<f64>,
    pub prb_max: Option<f64>,
    pub avail_min: Option<u32>,
    pub avail_max: Option<u32>,
    pub min_ts_iso: Option<String>,
    pub max_ts_iso: Option<String>,
    pub dictionary_findings: Vec<String>,
}

/// Compact per-cell heatmap summary returned to the UI.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct HeatmapCellMeta {
    pub cell_id: String,
    pub site_id: String,
    pub cluster: String,
    pub vendor: String,
    pub band_mhz: u32,
    pub status: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct HeatmapMaintenanceBand {
    pub site_id: String,
    pub ticket: String,
    pub activity: String,
    pub start_slot: usize,
    pub end_slot: usize,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct HeatmapResponse {
    pub from_slot: usize,
    pub to_slot: usize,
    pub total_slots: usize,
    pub start_epoch: i64,
    pub interval_secs: i64,
    pub metric: String,
    pub cells: Vec<HeatmapCellMeta>,
    pub values: Vec<f32>,
    pub maintenance_bands: Vec<HeatmapMaintenanceBand>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct HourlyNetworkPoint {
    pub hour_index: usize,
    pub label: String,
    pub ts_iso: String,
    pub traffic_gb: f64,
    pub mean_prb: Option<f64>,
    pub down_intervals: u64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct VendorBreakdown {
    pub vendor: String,
    pub cell_count: usize,
    pub traffic_gb: f64,
    pub unplanned_incidents: usize,
    pub planned_incidents: usize,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct OverviewResponse {
    pub answers: AnswersSnapshot,
    pub audit: DataAuditReport,
    pub time_bounds: TimeBounds,
    pub hourly_series: Vec<HourlyNetworkPoint>,
    pub vendor_breakdown: Vec<VendorBreakdown>,
    pub run_duration_ms: u64,
    pub workers_used: usize,
    pub run_id: u64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum PipelinePhase {
    Idle,
    Streaming,
    Finalizing,
    Done,
    Error,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PipelineProgress {
    pub run_id: u64,
    pub phase: PipelinePhase,
    pub workers: usize,
    pub rows_read: u64,
    pub rows_finalised: u64,
    pub duplicates_dropped: u64,
    pub malformed_rows: u64,
    pub watermark_iso: Option<String>,
    pub backpressure_events: u64,
    pub elapsed_ms: u64,
    pub answers: Option<AnswersSnapshot>,
    pub message: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ReplayDiff {
    pub baseline_a2_gb: Option<f64>,
    pub replay_a6_gb: f64,
    pub delta_traffic_gb: Option<f64>,
    pub baseline_a3_unplanned: Option<usize>,
    pub replay_a7_unplanned: usize,
    pub delta_unplanned: Option<isize>,
    pub rule_version: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ReplayResponse {
    pub status: String,
    pub overview: OverviewResponse,
    pub diff: ReplayDiff,
}

/// Uploaded runtime CSV file metadata.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct UploadedFileInfo {
    pub kind: String,
    pub filename: String,
    pub present: bool,
    pub size_bytes: u64,
    pub checksum_fnv64: Option<String>,
    pub uploaded_at_iso: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct UploadedFilesStatus {
    pub session_dir: String,
    pub kpi_5min: UploadedFileInfo,
    pub cells: UploadedFileInfo,
    pub maintenance: UploadedFileInfo,
    pub kpi_late: UploadedFileInfo,
    pub ready_to_run: bool,
}

/// Section 14 incremental late-row stats.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct LateApplyStats {
    pub rows_read: u64,
    pub malformed_rows: u64,
    pub filled_slots: u64,
    pub replaced_slots: u64,
    pub discarded_lower_seq: u64,
    pub rejected_outside_window: u64,
    pub rejected_unknown_cells: u64,
    pub scientific_notation_rows: u64,
    pub dirty_cells_count: usize,
    pub delimiter_detected: String,
}

/// Section 14.4 4-scenario matrix entry.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ScenarioMatrixEntry {
    pub scenario: String,
    pub late_rows_applied: bool,
    pub min_down_intervals: usize,
    pub clean_readings: u64,
    pub traffic_gb: f64,
    pub unplanned_incidents: usize,
    pub planned_incidents: usize,
    pub mean_prb_pct: Option<f64>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ApplyLateResponse {
    pub status: String,
    pub late_stats: LateApplyStats,
    pub scenarios: Vec<ScenarioMatrixEntry>,
    pub overview: OverviewResponse,
    pub diff: ReplayDiff,
}

/// Section 14.7 Handover receipt.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct HandoverReceipt {
    pub generated_at_iso: String,
    pub run_id: u64,
    pub rule_set: crate::config::RuleSet,
    pub files: UploadedFilesStatus,
    pub late_stats: Option<LateApplyStats>,
    pub scenarios: Vec<ScenarioMatrixEntry>,
    pub answers: AnswersSnapshot,
    pub audit: DataAuditReport,
}
