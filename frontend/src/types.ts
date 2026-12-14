export type PipelinePhase = 'idle' | 'streaming' | 'finalizing' | 'done' | 'error';

export type PrbOutOfRangePolicy = 'keep' | 'drop' | 'clamp';

export interface TimeBounds {
  start_epoch: number;
  end_epoch: number;
  interval_secs: number;
  total_slots: number;
  day1_slots: number;
}

export interface RuleSet {
  version: string;
  workers: number;
  channel_cap: number;
  interval_secs: number;
  late_window_secs: number;
  min_down_intervals: number;
  down_avail_threshold: number;
  merge_adjacent_incidents: boolean;
  maintenance_boundary_inclusive: boolean;
  dl_bytes_multiplier: number;
  prb_scale: number;
  prb_out_of_range: PrbOutOfRangePolicy;
  include_unknown_cells: boolean;
  include_post_decommission: boolean;
  sleeping_min_intervals: number;
  sleeping_min_avail_sec: number;
  sleeping_min_baseline_bytes: number;
  sleeping_silence_ratio: number;
  sleeping_min_peer_bytes: number;
  sleeping_min_confidence: number;
  debug_worker_delay_us: number;
}

export interface AnswersSnapshot {
  a1_clean_readings: number;
  a2_total_traffic_gb: number;
  a3_unplanned_incidents: number;
  a4_mean_prb_pct: number | null;
  a5_sleeping_cells: string;
  a6_replay_traffic_gb: number | null;
  a7_replay_unplanned_incidents: number | null;
  baseline_traffic_gb: number | null;
  baseline_unplanned_incidents: number | null;
  total_incidents: number;
  planned_incidents: number;
  rule_version: string;
}

export interface DataAuditReport {
  rows_read: number;
  malformed_rows: number;
  clean_readings: number;
  duplicates_dropped: number;
  late_rows_seen: number;
  late_rule_violations: number;
  non_5min_aligned_rows: number;
  unknown_cell_rows: number;
  post_decomm_rows: number;
  counter_restarts: number;
  scientific_notation_rows: number;
  prb_non_empty_count: number;
  prb_out_of_range_count: number;
  prb_min: number | null;
  prb_max: number | null;
  avail_min: number | null;
  avail_max: number | null;
  min_ts_iso: string | null;
  max_ts_iso: string | null;
  dictionary_findings: string[];
}

export interface HourlyNetworkPoint {
  hour_index: number;
  label: string;
  ts_iso: string;
  traffic_gb: number;
  mean_prb: number | null;
  down_intervals: number;
}

export interface VendorBreakdown {
  vendor: string;
  cell_count: number;
  traffic_gb: number;
  unplanned_incidents: number;
  planned_incidents: number;
}

export interface OverviewResponse {
  answers: AnswersSnapshot;
  audit: DataAuditReport;
  time_bounds: TimeBounds;
  hourly_series: HourlyNetworkPoint[];
  vendor_breakdown: VendorBreakdown[];
  run_duration_ms: number;
  workers_used: number;
  run_id: number;
}

export interface CellDownRun {
  cell_id: string;
  site_id: string;
  start_utc: number;
  end_utc: number;
  start_iso: string;
  end_iso: string;
  intervals: number;
}

export interface Incident {
  id: string;
  site_id: string;
  vendor: string;
  cluster: string;
  affected_cells: string[];
  start_utc: number;
  end_utc: number;
  start_iso: string;
  end_iso: string;
  start_slot: number;
  end_slot: number;
  duration_mins: number;
  planned: boolean;
  ticket: string | null;
  activity: string | null;
  cell_runs: CellDownRun[];
}

export interface CurvePoint {
  slot: number;
  time_label: string;
  baseline_mb: number;
  actual_mb: number;
  peer_median_mb: number;
}

export interface SleepingSuspect {
  cell_id: string;
  site_id: string;
  cluster: string;
  vendor: string;
  band_mhz: number;
  start_utc: number;
  end_utc: number;
  start_iso: string;
  end_iso: string;
  start_slot: number;
  end_slot: number;
  duration_mins: number;
  confidence: number;
  is_sleeping: boolean;
  confidence_tier: string;
  expected_lost_mb: number;
  avg_avail_sec: number;
  avg_rrc_conn: number;
  avg_call_attempts: number;
  avg_prb_util: number | null;
  curve: CurvePoint[];
}

export interface HeatmapCellMeta {
  cell_id: string;
  site_id: string;
  cluster: string;
  vendor: string;
  band_mhz: number;
  status: string;
}

export interface HeatmapMaintenanceBand {
  site_id: string;
  ticket: string;
  activity: string;
  start_slot: number;
  end_slot: number;
}

export interface HeatmapResponse {
  from_slot: number;
  to_slot: number;
  total_slots: number;
  start_epoch: number;
  interval_secs: number;
  metric: string;
  cells: HeatmapCellMeta[];
  values: number[];
  maintenance_bands: HeatmapMaintenanceBand[];
}

export interface PipelineProgress {
  run_id: number;
  phase: PipelinePhase;
  workers: number;
  rows_read: number;
  rows_finalised: number;
  duplicates_dropped: number;
  malformed_rows: number;
  watermark_iso: string | null;
  backpressure_events: number;
  elapsed_ms: number;
  answers: AnswersSnapshot | null;
  message: string;
}

export interface ReplayDiff {
  baseline_a2_gb: number | null;
  replay_a6_gb: number;
  delta_traffic_gb: number | null;
  baseline_a3_unplanned: number | null;
  replay_a7_unplanned: number;
  delta_unplanned: number | null;
  rule_version: string;
}

export interface ReplayResponse {
  status: string;
  overview: OverviewResponse;
  diff: ReplayDiff;
}

export interface UploadedFileInfo {
  kind: string;
  filename: string;
  present: boolean;
  size_bytes: number;
  checksum_fnv64: string | null;
  uploaded_at_iso: string | null;
}

export interface UploadedFilesStatus {
  session_dir: string;
  kpi_5min: UploadedFileInfo;
  cells: UploadedFileInfo;
  maintenance: UploadedFileInfo;
  kpi_late: UploadedFileInfo;
  ready_to_run: boolean;
}

export interface LateApplyStats {
  rows_read: number;
  malformed_rows: number;
  filled_slots: number;
  replaced_slots: number;
  discarded_lower_seq: number;
  rejected_outside_window: number;
  rejected_unknown_cells: number;
  scientific_notation_rows: number;
  dirty_cells_count: number;
  delimiter_detected: string;
}

export interface ScenarioMatrixEntry {
  scenario: string;
  late_rows_applied: boolean;
  min_down_intervals: number;
  clean_readings: number;
  traffic_gb: number;
  unplanned_incidents: number;
  planned_incidents: number;
  mean_prb_pct: number | null;
}

export interface ApplyLateResponse {
  status: string;
  late_stats: LateApplyStats;
  scenarios: ScenarioMatrixEntry[];
  overview: OverviewResponse;
  diff: ReplayDiff;
}

export interface HandoverReceipt {
  generated_at_iso: string;
  run_id: number;
  rule_set: RuleSet;
  files: UploadedFilesStatus;
  late_stats: LateApplyStats | null;
  scenarios: ScenarioMatrixEntry[];
  answers: AnswersSnapshot;
  audit: DataAuditReport;
}

export interface MaintenanceWindow {
  ticket: string;
  site_id: string;
  activity: string;
  start_utc: number;
  end_utc: number;
  start_utc_iso: string;
  end_utc_iso: string;
  start_ist_raw: string;
  end_ist_raw: string;
}

export interface ConsoleLogEntry {
  id: string;
  isoTime: string;
  elapsedMs: number;
  source: 'PIPELINE' | 'ANSWER' | 'REPLAY' | 'SYSTEM';
  message: string;
}

export type AnswerKey = 'A1' | 'A2' | 'A3' | 'A4' | 'A5' | 'A6' | 'A7';

export interface AnswerEntry {
  key: AnswerKey;
  label: string;
  value: string;
  firstEnteredIso: string | null;
  firstEnteredElapsedMs: number | null;
  autoFilled: boolean;
}
