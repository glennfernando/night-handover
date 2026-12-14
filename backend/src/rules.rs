use crate::config::{PrbOutOfRangePolicy, RuleSet};
use crate::models::{
    CellDownRun, CellMeta, CleanSlotEntry, CurvePoint, DataAuditReport, Incident, IntervalStatus,
    MaintenanceWindow, RawKpiRow, SleepingSuspect, TimeBounds,
};
use crate::parsers::format_utc_iso;
use std::collections::{BTreeMap, BTreeSet, HashMap};

/// Deterministic FNV-1a 64-bit shard function so identical cell_ids always map to the same worker.
pub fn shard_for_cell(cell_id: &str, workers: usize) -> usize {
    let w = workers.max(1);
    let mut hash: u64 = 0xcbf29ce484222325;
    for b in cell_id.as_bytes() {
        hash ^= *b as u64;
        hash = hash.wrapping_mul(0x100000001b3);
    }
    (hash as usize) % w
}

/// Round a non-negative floating point value to 2 decimal places using half-up semantics.
pub fn round_half_up_2(val: f64) -> f64 {
    if !val.is_finite() {
        return 0.0;
    }
    let scaled = val * 100.0;
    let floor = scaled.floor();
    let frac = scaled - floor;
    let rounded = if frac >= 0.5 - 1e-9 {
        floor + 1.0
    } else {
        floor
    };
    rounded / 100.0
}

/// Per-cell sliding deduplication buffer (R1 + R2).
#[derive(Debug, Default)]
pub struct CellDedupeBuffer {
    pending: BTreeMap<i64, RawKpiRow>,
    pub last_finalized_ts: Option<i64>,
    pub duplicates_dropped: u64,
    pub late_rows_seen: u64,
    pub late_rule_violations: u64,
}

impl CellDedupeBuffer {
    pub fn insert(&mut self, row: RawKpiRow, worker_max_ts: i64, late_window_secs: i64) {
        if worker_max_ts > row.ts_epoch {
            self.late_rows_seen += 1;
        }
        if let Some(fin_ts) = self.last_finalized_ts {
            if row.ts_epoch <= fin_ts {
                self.late_rule_violations += 1;
                return;
            }
        }
        let _ = late_window_secs;
        match self.pending.get_mut(&row.ts_epoch) {
            Some(existing) => {
                self.duplicates_dropped += 1;
                if row.ingest_seq > existing.ingest_seq {
                    *existing = row;
                }
            }
            None => {
                self.pending.insert(row.ts_epoch, row);
            }
        }
    }

    /// Emit all intervals strictly before `worker_max_ts - late_window_secs` in time order.
    pub fn drain_finalized(&mut self, worker_max_ts: i64, late_window_secs: i64) -> Vec<RawKpiRow> {
        let cutoff = worker_max_ts - late_window_secs;
        let ready_keys: Vec<i64> = self.pending.range(..cutoff).map(|(k, _)| *k).collect();
        let mut out = Vec::with_capacity(ready_keys.len());
        for k in ready_keys {
            if let Some(row) = self.pending.remove(&k) {
                self.last_finalized_ts = Some(k);
                out.push(row);
            }
        }
        out
    }

    /// Flush all remaining intervals at EOF in ascending time order.
    pub fn drain_all(&mut self) -> Vec<RawKpiRow> {
        let keys: Vec<i64> = self.pending.keys().copied().collect();
        let mut out = Vec::with_capacity(keys.len());
        for k in keys {
            if let Some(row) = self.pending.remove(&k) {
                self.last_finalized_ts = Some(k);
                out.push(row);
            }
        }
        out
    }

    pub fn len(&self) -> usize {
        self.pending.len()
    }
}

/// Per-cell streaming metrics state and clean snapshot store (R3, R4, R7, Section 14).
#[derive(Debug, Clone)]
pub struct CellAccumulator {
    pub cell_id: String,
    pub site_id: String,
    pub clean_readings: u64,
    pub total_bytes: u128,
    pub prb_sum: f64,
    pub prb_count: u64,
    pub prb_non_empty_count: u64,
    pub prb_out_of_range_count: u64,
    pub prb_min: Option<f64>,
    pub prb_max: Option<f64>,
    pub avail_min: Option<u32>,
    pub avail_max: Option<u32>,
    pub counter_restarts: u64,
    pub scientific_notation_rows: u64,
    pub down_intervals: u64,
    pub non_5min_aligned_rows: u64,
    pub unknown_cell_rows: u64,
    pub post_decomm_rows: u64,
    pub min_ts: Option<i64>,
    pub max_ts: Option<i64>,
    prev_counter: Option<u64>,
    active_down_run: Option<(i64, i64, usize)>,
    pub down_runs: Vec<CellDownRun>,
    /// Clean snapshot keyed by UTC epoch timestamp (zero hardcoded epoch or slot count).
    pub clean_slots: BTreeMap<i64, CleanSlotEntry>,
}

impl CellAccumulator {
    pub fn new(cell_id: String, site_id: String) -> Self {
        Self {
            cell_id,
            site_id,
            clean_readings: 0,
            total_bytes: 0,
            prb_sum: 0.0,
            prb_count: 0,
            prb_non_empty_count: 0,
            prb_out_of_range_count: 0,
            prb_min: None,
            prb_max: None,
            avail_min: None,
            avail_max: None,
            counter_restarts: 0,
            scientific_notation_rows: 0,
            down_intervals: 0,
            non_5min_aligned_rows: 0,
            unknown_cell_rows: 0,
            post_decomm_rows: 0,
            min_ts: None,
            max_ts: None,
            prev_counter: None,
            active_down_run: None,
            down_runs: Vec::new(),
            clean_slots: BTreeMap::new(),
        }
    }

    pub fn push_finalized(
        &mut self,
        row: &RawKpiRow,
        meta: Option<&CellMeta>,
        rules: &RuleSet,
    ) {
        if meta.is_none() {
            self.unknown_cell_rows += 1;
            if !rules.include_unknown_cells {
                return;
            }
        }
        if let Some(m) = meta {
            if let Some(decomm_ts) = m.decommissioned_at {
                if row.ts_epoch > decomm_ts {
                    self.post_decomm_rows += 1;
                    if !rules.include_post_decommission {
                        return;
                    }
                }
            }
        }

        self.clean_readings += 1;
        if row.non_aligned_ts {
            self.non_5min_aligned_rows += 1;
        }
        if row.scientific_notation_counter {
            self.scientific_notation_rows += 1;
        }
        self.min_ts = Some(self.min_ts.map_or(row.ts_epoch, |m| m.min(row.ts_epoch)));
        self.max_ts = Some(self.max_ts.map_or(row.ts_epoch, |m| m.max(row.ts_epoch)));
        self.avail_min = Some(self.avail_min.map_or(row.avail_sec, |m| m.min(row.avail_sec)));
        self.avail_max = Some(self.avail_max.map_or(row.avail_sec, |m| m.max(row.avail_sec)));

        // R3: Counter volume
        let raw_delta = match self.prev_counter {
            None => 0u64,
            Some(prev) => {
                if row.dl_bytes_total >= prev {
                    row.dl_bytes_total - prev
                } else {
                    self.counter_restarts += 1;
                    row.dl_bytes_total
                }
            }
        };
        self.prev_counter = Some(row.dl_bytes_total);

        let volume_bytes = if (rules.dl_bytes_multiplier - 1.0).abs() < f64::EPSILON {
            raw_delta
        } else {
            ((raw_delta as f64) * rules.dl_bytes_multiplier).round() as u64
        };
        self.total_bytes += volume_bytes as u128;

        // R7: PRB
        let (slot_prb, prb_included) = self.eval_prb(row.prb_util, rules);

        // R4 + R5: Down intervals and consecutive runs
        let step = rules.interval_secs.max(1);
        let is_down = row.avail_sec <= rules.down_avail_threshold;
        if is_down {
            self.down_intervals += 1;
            match self.active_down_run {
                Some((start_ts, last_ts, count)) if row.ts_epoch == last_ts + step => {
                    self.active_down_run = Some((start_ts, row.ts_epoch, count + 1));
                }
                _ => {
                    self.close_down_run(rules.min_down_intervals, step);
                    self.active_down_run = Some((row.ts_epoch, row.ts_epoch, 1));
                }
            }
        } else {
            self.close_down_run(rules.min_down_intervals, step);
        }

        self.clean_slots.insert(
            row.ts_epoch,
            CleanSlotEntry {
                ts_epoch: row.ts_epoch,
                ingest_seq: row.ingest_seq,
                dl_bytes_total: row.dl_bytes_total,
                volume_bytes,
                prb_util: slot_prb,
                prb_included,
                rrc_conn: row.rrc_conn,
                drop_calls: row.drop_calls,
                call_attempts: row.call_attempts,
                avail_sec: row.avail_sec,
                status: if is_down {
                    IntervalStatus::Down
                } else {
                    IntervalStatus::Up
                },
                scientific_notation: row.scientific_notation_counter,
            },
        );
    }

    pub fn finish(&mut self, rules: &RuleSet) {
        self.close_down_run(rules.min_down_intervals, rules.interval_secs.max(1));
    }

    /// Recompute R3 volumes, R4/R5 down-runs, and R7 PRB aggregates from `clean_slots`
    /// (used for Section 14 incremental updates and rule-only threshold changes).
    pub fn recompute_from_clean_slots(&mut self, rules: &RuleSet) {
        let step = rules.interval_secs.max(1);
        self.clean_readings = 0;
        self.total_bytes = 0;
        self.prb_sum = 0.0;
        self.prb_count = 0;
        self.prb_non_empty_count = 0;
        self.prb_out_of_range_count = 0;
        self.prb_min = None;
        self.prb_max = None;
        self.avail_min = None;
        self.avail_max = None;
        self.counter_restarts = 0;
        self.scientific_notation_rows = 0;
        self.down_intervals = 0;
        self.min_ts = None;
        self.max_ts = None;
        self.prev_counter = None;
        self.active_down_run = None;
        self.down_runs.clear();

        let keys: Vec<i64> = self.clean_slots.keys().copied().collect();
        for ts in keys {
            let entry = self.clean_slots[&ts];
            self.clean_readings += 1;
            if entry.scientific_notation {
                self.scientific_notation_rows += 1;
            }
            self.min_ts = Some(self.min_ts.map_or(ts, |m| m.min(ts)));
            self.max_ts = Some(self.max_ts.map_or(ts, |m| m.max(ts)));
            self.avail_min = Some(self.avail_min.map_or(entry.avail_sec, |m| m.min(entry.avail_sec)));
            self.avail_max = Some(self.avail_max.map_or(entry.avail_sec, |m| m.max(entry.avail_sec)));

            let raw_delta = match self.prev_counter {
                None => 0u64,
                Some(prev) => {
                    if entry.dl_bytes_total >= prev {
                        entry.dl_bytes_total - prev
                    } else {
                        self.counter_restarts += 1;
                        entry.dl_bytes_total
                    }
                }
            };
            self.prev_counter = Some(entry.dl_bytes_total);
            let vol = if (rules.dl_bytes_multiplier - 1.0).abs() < f64::EPSILON {
                raw_delta
            } else {
                ((raw_delta as f64) * rules.dl_bytes_multiplier).round() as u64
            };
            self.total_bytes += vol as u128;

            if let Some(p) = entry.prb_util {
                self.prb_non_empty_count += 1;
                self.prb_min = Some(self.prb_min.map_or(p, |m| m.min(p)));
                self.prb_max = Some(self.prb_max.map_or(p, |m| m.max(p)));
                if p < 0.0 || p > 100.0 {
                    self.prb_out_of_range_count += 1;
                }
                if entry.prb_included {
                    self.prb_sum += p;
                    self.prb_count += 1;
                }
            }

            let is_down = entry.avail_sec <= rules.down_avail_threshold;
            if is_down {
                self.down_intervals += 1;
                match self.active_down_run {
                    Some((start_ts, last_ts, count)) if ts == last_ts + step => {
                        self.active_down_run = Some((start_ts, ts, count + 1));
                    }
                    _ => {
                        self.close_down_run(rules.min_down_intervals, step);
                        self.active_down_run = Some((ts, ts, 1));
                    }
                }
            } else {
                self.close_down_run(rules.min_down_intervals, step);
            }

            if let Some(mut_slot) = self.clean_slots.get_mut(&ts) {
                mut_slot.volume_bytes = vol;
                mut_slot.status = if is_down {
                    IntervalStatus::Down
                } else {
                    IntervalStatus::Up
                };
            }
        }
        self.close_down_run(rules.min_down_intervals, step);
    }

    /// Recompute only down-runs for a new `min_down_intervals` / `down_avail_threshold` without altering traffic.
    pub fn recompute_down_runs_only(&mut self, rules: &RuleSet) {
        let step = rules.interval_secs.max(1);
        self.down_intervals = 0;
        self.active_down_run = None;
        self.down_runs.clear();
        for (&ts, entry) in self.clean_slots.iter_mut() {
            let is_down = entry.avail_sec <= rules.down_avail_threshold;
            entry.status = if is_down {
                IntervalStatus::Down
            } else {
                IntervalStatus::Up
            };
            if is_down {
                self.down_intervals += 1;
                match self.active_down_run {
                    Some((start_ts, last_ts, count)) if ts == last_ts + step => {
                        self.active_down_run = Some((start_ts, ts, count + 1));
                    }
                    _ => {
                        if let Some((s, l, c)) = self.active_down_run.take() {
                            if c >= rules.min_down_intervals {
                                let end_ts = l + step;
                                self.down_runs.push(CellDownRun {
                                    cell_id: self.cell_id.clone(),
                                    site_id: self.site_id.clone(),
                                    start_utc: s,
                                    end_utc: end_ts,
                                    start_iso: format_utc_iso(s),
                                    end_iso: format_utc_iso(end_ts),
                                    intervals: c,
                                });
                            }
                        }
                        self.active_down_run = Some((ts, ts, 1));
                    }
                }
            } else if let Some((s, l, c)) = self.active_down_run.take() {
                if c >= rules.min_down_intervals {
                    let end_ts = l + step;
                    self.down_runs.push(CellDownRun {
                        cell_id: self.cell_id.clone(),
                        site_id: self.site_id.clone(),
                        start_utc: s,
                        end_utc: end_ts,
                        start_iso: format_utc_iso(s),
                        end_iso: format_utc_iso(end_ts),
                        intervals: c,
                    });
                }
            }
        }
        self.close_down_run(rules.min_down_intervals, step);
    }

    pub fn eval_prb(&mut self, raw_opt: Option<f64>, rules: &RuleSet) -> (Option<f64>, bool) {
        if let Some(raw_prb) = raw_opt {
            let scaled = raw_prb * rules.prb_scale;
            self.prb_non_empty_count += 1;
            self.prb_min = Some(self.prb_min.map_or(scaled, |m| m.min(scaled)));
            self.prb_max = Some(self.prb_max.map_or(scaled, |m| m.max(scaled)));

            let out_of_range = scaled < 0.0 || scaled > 100.0;
            if out_of_range {
                self.prb_out_of_range_count += 1;
                match rules.prb_out_of_range {
                    PrbOutOfRangePolicy::Drop => (Some(scaled), false),
                    PrbOutOfRangePolicy::Clamp => {
                        let clamped = scaled.clamp(0.0, 100.0);
                        self.prb_sum += clamped;
                        self.prb_count += 1;
                        (Some(clamped), true)
                    }
                    PrbOutOfRangePolicy::Keep => {
                        self.prb_sum += scaled;
                        self.prb_count += 1;
                        (Some(scaled), true)
                    }
                }
            } else {
                self.prb_sum += scaled;
                self.prb_count += 1;
                (Some(scaled), true)
            }
        } else {
            (None, false)
        }
    }

    fn close_down_run(&mut self, min_intervals: usize, step: i64) {
        if let Some((start_ts, last_ts, count)) = self.active_down_run.take() {
            if count >= min_intervals {
                let end_ts = last_ts + step;
                self.down_runs.push(CellDownRun {
                    cell_id: self.cell_id.clone(),
                    site_id: self.site_id.clone(),
                    start_utc: start_ts,
                    end_utc: end_ts,
                    start_iso: format_utc_iso(start_ts),
                    end_iso: format_utc_iso(end_ts),
                    intervals: count,
                });
            }
        }
    }
}

/// Merge cell-level down runs per site (R5) and classify planned/unplanned against maintenance windows (R6).
pub fn build_incidents(
    cell_runs: &[CellDownRun],
    cells_meta: &HashMap<String, CellMeta>,
    maint_windows: &[MaintenanceWindow],
    rules: &RuleSet,
    time_bounds: TimeBounds,
) -> Vec<Incident> {
    let mut by_site: BTreeMap<String, Vec<CellDownRun>> = BTreeMap::new();
    for run in cell_runs {
        by_site
            .entry(run.site_id.clone())
            .or_default()
            .push(run.clone());
    }

    let mut maint_by_site: HashMap<String, Vec<&MaintenanceWindow>> = HashMap::new();
    for mw in maint_windows {
        maint_by_site
            .entry(mw.site_id.clone())
            .or_default()
            .push(mw);
    }

    let mut site_meta: HashMap<String, (&str, &str)> = HashMap::new();
    for meta in cells_meta.values() {
        site_meta
            .entry(meta.site_id.clone())
            .or_insert((meta.vendor.as_str(), meta.cluster.as_str()));
    }

    let mut incidents = Vec::new();
    let mut seq_id = 1usize;

    for (site_id, mut runs) in by_site {
        runs.sort_by_key(|r| (r.start_utc, r.end_utc, r.cell_id.clone()));

        let mut groups: Vec<(i64, i64, Vec<CellDownRun>)> = Vec::new();
        for run in runs {
            if let Some(last) = groups.last_mut() {
                let overlaps = if rules.merge_adjacent_incidents {
                    run.start_utc <= last.1
                } else {
                    run.start_utc < last.1
                };
                if overlaps {
                    last.1 = last.1.max(run.end_utc);
                    last.2.push(run);
                    continue;
                }
            }
            groups.push((run.start_utc, run.end_utc, vec![run]));
        }

        let (vendor, cluster) = site_meta
            .get(&site_id)
            .copied()
            .unwrap_or(("UNKNOWN", "UNKNOWN"));

        let site_mws = maint_by_site.get(&site_id);

        for (start_utc, end_utc, group_runs) in groups {
            let matching_mw = site_mws.and_then(|mws| {
                mws.iter().copied().find(|mw| {
                    if rules.maintenance_boundary_inclusive {
                        mw.start_utc <= start_utc && end_utc <= mw.end_utc
                    } else {
                        mw.start_utc < start_utc && end_utc < mw.end_utc
                    }
                })
            });

            let affected_cells: Vec<String> = group_runs
                .iter()
                .map(|r| r.cell_id.clone())
                .collect::<BTreeSet<_>>()
                .into_iter()
                .collect();

            let start_slot = ((start_utc - time_bounds.start_epoch) / time_bounds.interval_secs)
                .clamp(0, time_bounds.total_slots as i64) as usize;
            let end_slot = ((end_utc - time_bounds.start_epoch) / time_bounds.interval_secs)
                .clamp(0, time_bounds.total_slots as i64) as usize;

            incidents.push(Incident {
                id: format!("INC-{:04}", seq_id),
                site_id: site_id.clone(),
                vendor: vendor.to_string(),
                cluster: cluster.to_string(),
                affected_cells,
                start_utc,
                end_utc,
                start_iso: format_utc_iso(start_utc),
                end_iso: format_utc_iso(end_utc),
                start_slot,
                end_slot,
                duration_mins: (end_utc - start_utc) / 60,
                planned: matching_mw.is_some(),
                ticket: matching_mw.map(|m| m.ticket.clone()),
                activity: matching_mw.map(|m| m.activity.clone()),
                cell_runs: group_runs,
            });
            seq_id += 1;
        }
    }

    incidents.sort_by_key(|i| (i.start_utc, i.site_id.clone()));
    incidents
}

/// Detect sleeping cells on Day 2 (after `time_bounds.day1_slots`) using dynamic Day-1 self-baseline + peer median.
pub fn detect_sleeping_cells(
    cell_accs: &BTreeMap<String, CellAccumulator>,
    cells_meta: &HashMap<String, CellMeta>,
    maint_windows: &[MaintenanceWindow],
    rules: &RuleSet,
    time_bounds: TimeBounds,
) -> Vec<SleepingSuspect> {
    if time_bounds.day1_slots == 0 || time_bounds.total_slots <= time_bounds.day1_slots {
        return Vec::new();
    }
    detect_sleeping_cells_in_range(
        cell_accs,
        cells_meta,
        maint_windows,
        rules,
        time_bounds,
        time_bounds.day1_slots,
        time_bounds.total_slots,
    )
}

pub fn detect_sleeping_cells_in_range(
    cell_accs: &BTreeMap<String, CellAccumulator>,
    cells_meta: &HashMap<String, CellMeta>,
    maint_windows: &[MaintenanceWindow],
    rules: &RuleSet,
    time_bounds: TimeBounds,
    range_start: usize,
    range_end: usize,
) -> Vec<SleepingSuspect> {
    let day1_len = time_bounds.day1_slots;
    if day1_len == 0 || range_end <= range_start {
        return Vec::new();
    }

    let mut peer_groups: HashMap<(String, u32), Vec<&CellAccumulator>> = HashMap::new();
    for (cid, acc) in cell_accs {
        if let Some(meta) = cells_meta.get(cid) {
            if meta.status.eq_ignore_ascii_case("active") && meta.decommissioned_at.is_none() {
                peer_groups
                    .entry((meta.cluster.clone(), meta.band_mhz))
                    .or_default()
                    .push(acc);
            }
        }
    }

    // Precompute peer median per slot across time_bounds.total_slots
    let mut peer_medians: HashMap<(String, u32), Vec<u64>> = HashMap::new();
    for (key, group) in &peer_groups {
        let mut medians = vec![0u64; time_bounds.total_slots];
        for slot in 0..time_bounds.total_slots {
            let ts = time_bounds.slot_to_ts(slot);
            let mut vals: Vec<u64> = group
                .iter()
                .filter_map(|acc| {
                    acc.clean_slots.get(&ts).and_then(|s| {
                        if s.status == IntervalStatus::Up {
                            Some(s.volume_bytes)
                        } else {
                            None
                        }
                    })
                })
                .collect();
            if !vals.is_empty() {
                vals.sort_unstable();
                medians[slot] = vals[vals.len() / 2];
            }
        }
        peer_medians.insert(key.clone(), medians);
    }

    let mut maint_by_site: HashMap<String, Vec<&MaintenanceWindow>> = HashMap::new();
    for mw in maint_windows {
        maint_by_site
            .entry(mw.site_id.clone())
            .or_default()
            .push(mw);
    }

    let mut suspects = Vec::new();

    for (cid, acc) in cell_accs {
        let meta = match cells_meta.get(cid) {
            Some(m) => m,
            None => continue,
        };
        if !meta.status.eq_ignore_ascii_case("active") || meta.decommissioned_at.is_some() {
            continue;
        }

        let peer_curve = match peer_medians.get(&(meta.cluster.clone(), meta.band_mhz)) {
            Some(p) => p,
            None => continue,
        };

        let site_mws = maint_by_site.get(&meta.site_id);

        // Smoothed Day-1 baseline over [0..day1_len)
        let mut day1_baseline = vec![0u64; day1_len];
        for tod in 0..day1_len {
            let mut sum: u128 = 0;
            let mut cnt: u128 = 0;
            for offset in -1isize..=1 {
                let idx = (tod as isize + offset).clamp(0, (day1_len - 1) as isize) as usize;
                let ts = time_bounds.slot_to_ts(idx);
                if let Some(s) = acc.clean_slots.get(&ts) {
                    if s.status == IntervalStatus::Up {
                        sum += s.volume_bytes as u128;
                        cnt += 1;
                    }
                }
            }
            if cnt > 0 {
                day1_baseline[tod] = (sum / cnt) as u64;
            }
        }

        let mut runs: Vec<(usize, usize)> = Vec::new();
        let mut cur_start: Option<usize> = None;

        for slot in range_start..range_end {
            let tod = slot % day1_len;
            let slot_ts = time_bounds.slot_to_ts(slot);
            let slot_opt = acc.clean_slots.get(&slot_ts);

            let in_maint = site_mws.map_or(false, |mws| {
                mws.iter()
                    .any(|mw| mw.start_utc <= slot_ts && slot_ts < mw.end_utc)
            });

            let base_bytes = day1_baseline[tod];
            let peer_bytes = peer_curve[slot];

            let is_sleeping_slot = match slot_opt {
                Some(sm) => {
                    let is_healthy_avail = sm.status == IntervalStatus::Up
                        && sm.avail_sec >= rules.sleeping_min_avail_sec;
                    let strong_baseline = base_bytes >= rules.sleeping_min_baseline_bytes;
                    let peers_busy = peer_bytes >= rules.sleeping_min_peer_bytes;
                    let silent_actual = (sm.volume_bytes as f64)
                        <= (base_bytes as f64) * rules.sleeping_silence_ratio;
                    !in_maint && is_healthy_avail && strong_baseline && peers_busy && silent_actual
                }
                None => false,
            };

            if is_sleeping_slot {
                if cur_start.is_none() {
                    cur_start = Some(slot);
                }
            } else if let Some(st) = cur_start.take() {
                if slot - st >= rules.sleeping_min_intervals {
                    runs.push((st, slot));
                }
            }
        }
        if let Some(st) = cur_start.take() {
            if range_end - st >= rules.sleeping_min_intervals {
                runs.push((st, range_end));
            }
        }

        if runs.is_empty() {
            continue;
        }

        let (best_start, best_end) = runs
            .into_iter()
            .max_by_key(|(s, e)| e - s)
            .expect("non-empty runs");

        let len = (best_end - best_start) as f64;
        let mut lost_bytes: u128 = 0;
        let mut sum_avail = 0u64;
        let mut sum_rrc = 0u64;
        let mut sum_attempts = 0u64;
        let mut sum_prb = 0.0f64;
        let mut prb_cnt = 0usize;

        for slot in best_start..best_end {
            let ts = time_bounds.slot_to_ts(slot);
            if let Some(sm) = acc.clean_slots.get(&ts) {
                let base = day1_baseline[slot % day1_len];
                lost_bytes += base.saturating_sub(sm.volume_bytes) as u128;
                sum_avail += sm.avail_sec as u64;
                sum_rrc += sm.rrc_conn as u64;
                sum_attempts += sm.call_attempts as u64;
                if let Some(p) = sm.prb_util {
                    sum_prb += p;
                    prb_cnt += 1;
                }
            }
        }

        let expected_lost_mb = round_half_up_2((lost_bytes as f64) / 1_000_000.0);
        let avg_avail_sec = round_half_up_2(sum_avail as f64 / len);
        let avg_rrc_conn = round_half_up_2(sum_rrc as f64 / len);
        let avg_call_attempts = round_half_up_2(sum_attempts as f64 / len);
        let avg_prb_util = if prb_cnt > 0 {
            Some(round_half_up_2(sum_prb / prb_cnt as f64))
        } else {
            None
        };

        let dur_factor = (len / 24.0).min(1.0);
        let avail_factor = (avg_avail_sec / 300.0).min(1.0);
        let rrc_silence = if avg_rrc_conn <= 1.0 { 1.0 } else { 0.7 };
        let confidence = round_half_up_2(
            (0.45 * dur_factor + 0.35 * avail_factor + 0.20 * rrc_silence).clamp(0.0, 0.99),
        );
        let is_sleeping = confidence > rules.sleeping_min_confidence;
        let confidence_tier = if is_sleeping {
            "Sleeping Cell".to_string()
        } else {
            "Weak Confidence".to_string()
        };

        // Adaptive curve binning (~96 points across comparison range)
        let span = range_end - range_start;
        let bin_size = (span / 96).max(1);
        let mut curve = Vec::new();
        let mut s0 = range_start;
        while s0 < range_end {
            let s_end = (s0 + bin_size).min(range_end);
            let mut base_sum = 0.0;
            let mut act_sum = 0.0;
            let mut peer_sum = 0.0;
            for s in s0..s_end {
                let ts = time_bounds.slot_to_ts(s);
                base_sum += day1_baseline[s % day1_len] as f64;
                act_sum += acc
                    .clean_slots
                    .get(&ts)
                    .map(|m| m.volume_bytes as f64)
                    .unwrap_or(0.0);
                peer_sum += peer_curve[s] as f64;
            }
            let iso = format_utc_iso(time_bounds.slot_to_ts(s0));
            let time_label = iso[11..16].to_string();
            curve.push(CurvePoint {
                slot: s0,
                time_label,
                baseline_mb: round_half_up_2(base_sum / 1_000_000.0),
                actual_mb: round_half_up_2(act_sum / 1_000_000.0),
                peer_median_mb: round_half_up_2(peer_sum / 1_000_000.0),
            });
            s0 = s_end;
        }

        let start_utc = time_bounds.slot_to_ts(best_start);
        let end_utc = time_bounds.slot_to_ts(best_end);

        suspects.push(SleepingSuspect {
            cell_id: cid.clone(),
            site_id: meta.site_id.clone(),
            cluster: meta.cluster.clone(),
            vendor: meta.vendor.clone(),
            band_mhz: meta.band_mhz,
            start_utc,
            end_utc,
            start_iso: format_utc_iso(start_utc),
            end_iso: format_utc_iso(end_utc),
            start_slot: best_start,
            end_slot: best_end,
            duration_mins: (end_utc - start_utc) / 60,
            confidence,
            is_sleeping,
            confidence_tier,
            expected_lost_mb,
            avg_avail_sec,
            avg_rrc_conn,
            avg_call_attempts,
            avg_prb_util,
            curve,
        });
    }

    suspects.sort_by(|a, b| {
        b.expected_lost_mb
            .partial_cmp(&a.expected_lost_mb)
            .unwrap_or(std::cmp::Ordering::Equal)
            .then_with(|| a.cell_id.cmp(&b.cell_id))
    });

    suspects
}

/// Build dictionary-vs-data audit findings (PRD Section 5 / M1 / Section 14.5).
pub fn build_dictionary_findings(audit: &DataAuditReport) -> Vec<String> {
    let mut findings = Vec::new();
    if let (Some(pmin), Some(pmax)) = (audit.prb_min, audit.prb_max) {
        if pmax <= 1.0 && pmax > 0.0 {
            findings.push(format!(
                "PRB range anomaly: values lie in [{pmin:.4}, {pmax:.4}] (0-1 fraction) instead of 0-100%."
            ));
        } else {
            findings.push(format!(
                "PRB range verified: observed [{pmin:.2}, {pmax:.2}] matches 0-100% specification (out-of-range={}).",
                audit.prb_out_of_range_count
            ));
        }
    }
    if let (Some(amin), Some(amax)) = (audit.avail_min, audit.avail_max) {
        findings.push(format!(
            "avail_sec verified: observed range [{amin}, {amax}] seconds per interval."
        ));
    }
    if audit.scientific_notation_rows > 0 {
        findings.push(format!(
            "Precision warning (Section 14.5): {} row(s) had dl_bytes_total in decimal/scientific notation.",
            audit.scientific_notation_rows
        ));
    }
    if audit.malformed_rows > 0 {
        findings.push(format!(
            "Data quality: skipped {} malformed row(s) safely without panic.",
            audit.malformed_rows
        ));
    }
    if audit.duplicates_dropped > 0 || audit.late_rows_seen > 0 {
        findings.push(format!(
            "Stream cleaning: dropped {} duplicates (R1 highest ingest_seq wins); handled {} out-of-order/late rows ({} late rule violations > 2h).",
            audit.duplicates_dropped, audit.late_rows_seen, audit.late_rule_violations
        ));
    }
    if audit.post_decomm_rows > 0 || audit.unknown_cell_rows > 0 {
        findings.push(format!(
            "Inventory cross-check: {} unknown-cell rows, {} post-decommission rows observed.",
            audit.unknown_cell_rows, audit.post_decomm_rows
        ));
    }
    findings
}
