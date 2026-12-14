use clap::Parser;
use serde::{Deserialize, Serialize};
use std::path::PathBuf;

/// Command-line and environment configuration for the Night Handover Console backend.
#[derive(Debug, Clone, Parser)]
#[command(name = "night-handover-backend", about = "Streaming KPI pipeline and console API")]
pub struct AppConfig {
    /// Optional directory containing kpi_5min.csv, cells.csv, and maintenance.csv (none by default; uploaded at runtime)
    #[arg(long, env = "DATA_DIR")]
    pub data_dir: Option<PathBuf>,

    /// Runtime session directory where uploaded CSV files and clean snapshots are stored
    #[arg(long, env = "UPLOAD_DIR")]
    pub upload_dir: Option<PathBuf>,

    /// Address to bind the HTTP/SSE API server
    #[arg(long, env = "BIND_ADDR", default_value = "127.0.0.1:8080")]
    pub bind: String,

    /// Default number of sharded worker tasks
    #[arg(long, env = "WORKERS", default_value_t = 4)]
    pub workers: usize,

    /// Bounded channel capacity per worker for backpressure
    #[arg(long, env = "CHANNEL_CAP", default_value_t = 256)]
    pub channel_cap: usize,

    /// Whether to run automatically on startup (only applies when --data-dir is explicitly supplied)
    #[arg(long, env = "AUTO_START", default_value_t = false)]
    pub auto_start: bool,

    /// Run once in CLI mode (requires --data-dir)
    #[arg(long, default_value_t = false)]
    pub cli_only: bool,
}

/// Strategy for out-of-range PRB values (< 0 or > 100).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PrbOutOfRangePolicy {
    Keep,
    Drop,
    Clamp,
}

impl Default for PrbOutOfRangePolicy {
    fn default() -> Self {
        Self::Drop
    }
}

/// Versioned rule configuration allowing replay and Section 14 change-request evaluation.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct RuleSet {
    pub version: String,
    pub workers: usize,
    pub channel_cap: usize,
    /// Interval granularity in seconds (auto-detected if 0, defaults to 300s).
    pub interval_secs: i64,
    /// R2 late arrival window in seconds (default 7200 = 2 hours).
    pub late_window_secs: i64,
    /// R5 minimum consecutive down intervals for an incident (default 2; change request = 3).
    pub min_down_intervals: usize,
    /// R4 availability threshold at or below which a cell is considered down (default 0).
    pub down_avail_threshold: u32,
    /// R5 whether touching/adjacent spans on the same site merge into one incident.
    pub merge_adjacent_incidents: bool,
    /// R6 whether maintenance window boundary matching is inclusive.
    pub maintenance_boundary_inclusive: bool,
    /// Optional multiplier for dl_bytes_total.
    pub dl_bytes_multiplier: f64,
    /// Optional scale for prb_util.
    pub prb_scale: f64,
    /// R7 policy for PRB values outside [0, 100].
    pub prb_out_of_range: PrbOutOfRangePolicy,
    /// Whether rows for cells absent from cells.csv are included in totals.
    pub include_unknown_cells: bool,
    /// Whether rows sent after a cell's decommissioned_at timestamp are included in totals.
    pub include_post_decommission: bool,
    /// Sleeping-cell minimum consecutive silent intervals.
    pub sleeping_min_intervals: usize,
    /// Sleeping-cell minimum avail_sec to consider cell "healthy/available".
    pub sleeping_min_avail_sec: u32,
    /// Sleeping-cell minimum expected baseline volume per interval in bytes.
    pub sleeping_min_baseline_bytes: u64,
    /// Sleeping-cell silence threshold as fraction of baseline.
    pub sleeping_silence_ratio: f64,
    /// Sleeping-cell minimum peer median traffic in bytes.
    pub sleeping_min_peer_bytes: u64,
    /// Minimum confidence strictly above which a suspect is classified as a sleeping cell (default 0.90 = 90%).
    pub sleeping_min_confidence: f64,
    /// Artificial per-row sleep in microseconds for testing backpressure.
    pub debug_worker_delay_us: u64,
}

impl Default for RuleSet {
    fn default() -> Self {
        Self {
            version: "v1-baseline".to_string(),
            workers: 4,
            channel_cap: 256,
            interval_secs: 300,
            late_window_secs: 7200,
            min_down_intervals: 2,
            down_avail_threshold: 0,
            merge_adjacent_incidents: false,
            maintenance_boundary_inclusive: true,
            dl_bytes_multiplier: 1.0,
            prb_scale: 1.0,
            prb_out_of_range: PrbOutOfRangePolicy::Drop,
            include_unknown_cells: true,
            include_post_decommission: true,
            sleeping_min_intervals: 6,
            sleeping_min_avail_sec: 295,
            sleeping_min_baseline_bytes: 500_000,
            sleeping_silence_ratio: 0.05,
            sleeping_min_peer_bytes: 300_000,
            sleeping_min_confidence: 0.90,
            debug_worker_delay_us: 0,
        }
    }
}
