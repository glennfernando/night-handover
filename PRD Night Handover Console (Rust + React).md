# PRD: Night Handover Console

**Stack:** Rust (backend, multi-worker pipeline) + React (frontend)\
**Status:** Draft v1 | **Dataset:** 480 cells, 48 hours, 5-minute intervals (480 cells × 576 intervals = 276,480 expected readings; the file holds about 278,000 rows including duplicates)

---

## Constraints from the brief

Everything below is given and fixed. The rest of this PRD must satisfy it.

### Data and scale

- 480 cells, each sending one row every 5 minutes.
- 48 hours of rows (576 intervals per cell), in the order they arrived; about 278,000 rows in the file.
- Rows can be late or sent twice.
- A site is one tower with 3 cells (`MH4471-2` is cell 2 of site `MH4471`).
- Vendors are ALPHA, BRAVO or CHARLIE.
- Decommissioned means switched off for good; silence after that is expected.
- One line in the data dictionary is wrong. If the page and the data disagree, the data wins; note what you find in the README.
- 1 GB = 1,000,000,000 bytes.

### Pipeline

- Read `kpi_5min.csv` row by row as a live feed.
- Do not load the whole file into memory.
- Use more than one worker.

### Rules

- **R1 Duplicates:** one reading per cell per interval; the highest `ingest_seq` wins.
- **R2 Late rows:** a row arrives at most 2 hours after its interval.
- **R3 Traffic:** `dl_bytes_total` is a running counter. Volume = this reading minus the cell's previous reading in time order. If this reading is lower, the cell restarted and the volume is this reading. A cell's first reading counts as zero.
- **R4 Down:** a cell is down only when `avail_sec` is 0. A missing row is not down.
- **R5 Incident:** 2 or more down intervals in a row for a cell. Incidents on the same site that overlap in time count as one.
- **R6 Planned:** an incident fully inside a maintenance window for its site is planned; all others are unplanned.
- **R7 PRB:** a percentage from 0 to 100. Leave empty values out of the average.

### Detection

- Incidents follow R4 to R6.
- Sleeping cells use our own method: available, but no traffic when there normally is. A few are planted on day 2.
- Wrong sleeping-cell guesses cost marks.

### Console

- Show the incidents, a map of all cells over time, and the sleeping-cell suspects with evidence.
- Show the answers in the console logs. The time each answer is first entered is recorded.

### Answers

- **A1:** clean readings, the count after R1. Aim to have it by 0:45.
- **A2:** total traffic in GB, all cells, 48 hours, by R3, two decimals.
- **A3:** unplanned incidents, by R4, R5 and R6.
- **A4:** mean PRB in % over all clean readings, by R7, two decimals.
- **A5:** sleeping cells, as cell ids separated by commas.
- **A6:** total traffic in GB after the change request.
- **A7:** unplanned incidents after the change request.

### Stack and input formats

- Backend in Rust, frontend in React, with routing across multiple workers.
- `kpi_5min.csv`: `ingest_seq, ts, cell_id, dl_bytes_total, prb_util, rrc_conn, drop_calls, call_attempts, avail_sec`.
- `cells.csv`: `cell_id, site_id, cluster, vendor, band_mhz, status, decommissioned_at`.
- `maintenance.csv`: `ticket, site_id, activity, start_ist, end_ist` (times in IST).

---

## 1. Summary

The Night Handover Console tells the morning shift three things: **what broke last night**, **how much traffic the network carried**, and **which cells look healthy but carry nothing**. It ingests `kpi_5min.csv` as a live row-by-row feed (never fully in memory), cleans it with a sharded multi-worker pipeline, detects incidents by fixed rules (R1–R7), finds "sleeping cells" with a custom method, and shows everything in a web console with a logged answer panel (A1–A7).

**Guiding principle: the data wins.** One line in the data dictionary is wrong. Every assumption about units, ranges, time zones and column meaning must be verified against the actual data, and any disagreement recorded in the README.

### The job in pictures

No telecom knowledge is needed: think of 480 sensors that each send one reading every 5 minutes.

1. **Flow:** 480 cells (antennas on towers) → Collector (passes rows on, sometimes late, sometimes twice) → `kpi_5min.csv` (about 278,000 rows, in arrival order) → **our pipeline** (cleans rows, adds up traffic, finds problems) → **our console** (tells the next shift what happened).
2. **Traffic is an odometer.** Traffic in 5 minutes = this reading − the previous one. After a restart the counter starts again, so the reading itself is the traffic.
3. **Incidents are runs of red squares.** Each square is one 5-minute interval of one cell. A single red square is not an incident. Reds that overlap on one site are one incident. An incident inside an approved maintenance window is planned.
4. **A sleeping cell says it is on but serves nobody** at a time it is normally busy. A cell that is quiet at the same time every day is not asleep.

| Square      | Meaning                                 |
| ----------- | --------------------------------------- |
| Green       | Row present, `avail_sec` > 0 (up)       |
| Red         | Row present, `avail_sec` = 0 (down)     |
| Grey        | Missing row: unknown, not an outage     |
| Shaded band | Planned maintenance window for the site |

## 2. Goals and non-goals

**Goals**

- Correct numbers for A1–A7 under rules R1–R7.
- Streaming, bounded-memory ingestion with more than one worker.
- Re-runnable pipeline so the post-change answers (A6, A7) come from a config change plus replay, not a rewrite.
- Console with incidents, a 480-cell × time map, sleeping-cell suspects with evidence, and an answers panel/log.

**Non-goals**

- Auth, multi-tenancy, persistent databases, alerting integrations.
- Real-time production scale beyond this dataset (but design must not rely on loading the file).

## 3. Users and use cases

| User                 | Need                                                             |
| -------------------- | ---------------------------------------------------------------- |
| Night-shift engineer | Hand over a clear list of unplanned incidents and suspects       |
| NOC lead             | Network-wide traffic and PRB at a glance, drill into a site/cell |
| Reviewer / assessor  | Seven verifiable answers, with timestamps of first entry         |

## 4. Inputs

**kpi_5min.csv** (arrival order): `ingest_seq, ts (UTC, ISO-8601 Z), cell_id, dl_bytes_total, prb_util, rrc_conn, drop_calls, call_attempts, avail_sec`

**cells.csv**: `cell_id, site_id, cluster, vendor, band_mhz, status, decommissioned_at`. Note the example has stray spaces around fields; trim everything. `decommissioned_at` may be empty.

**maintenance.csv**: `ticket, site_id, activity, start_ist, end_ist`. Times are **IST (UTC+05:30)** in `dd/mm/yyyy h:mm:ss AM/PM` format with irregular spacing, and the example shows a trailing `|`. Parse defensively.

> Worked conversion: `08/12/2026 2:00:00 AM IST` = `2026-12-07T20:30:00Z`. KPI data is UTC, maintenance is IST. Mixing them silently shifts every planned/unplanned decision by 5.5 hours.

## 5. Business rules (authoritative)

| ID  | Rule                                                                                                                                                                        | Implementation note                                                                                                                            |
| --- | --------------------------------------------------------------------------------------------------------------------------------------------------------------------------- | ---------------------------------------------------------------------------------------------------------------------------------------------- |
| R1  | One reading per (cell, interval); highest `ingest_seq` wins                                                                                                                 | Dedupe key = (cell_id, ts). Compare `ingest_seq` numerically, not as text                                                                      |
| R2  | A row arrives at most 2 h after its interval                                                                                                                                | Finalise an interval only after the watermark passes ts + 2 h (24 intervals)                                                                   |
| R3  | `dl_bytes_total` is a running counter. Volume = reading − previous reading in **time order**. If lower, restart: volume = this reading. First reading = 0. 1 GB = 10⁹ bytes | Computed on the deduped series, in timestamp order, not arrival order. After a restart the reading itself is the traffic                       |
| R4  | Down only when `avail_sec == 0`. Missing row ≠ down                                                                                                                         | Absence is "unknown", never down; drawn grey on the map, not red                                                                               |
| R5  | Incident = ≥ 2 consecutive down intervals for a cell. Same-site incidents that overlap in time merge into one                                                               | Merge per site over time intervals. A single red square is not an incident; overlapping reds from different cells on one site are one incident |
| R6  | Incident fully inside a maintenance window for its site = planned; else unplanned                                                                                           | Windows converted IST → UTC. Partial overlap = unplanned                                                                                       |
| R7  | PRB is 0–100; empty values excluded from the mean                                                                                                                           | Mean over clean readings with non-empty PRB. Verify range against data                                                                         |

### Assumptions to confirm in the data (and document in README)

1. **Which dictionary line is wrong.** Candidates to test: units of `dl_bytes_total` (bytes vs. KB), whether `prb_util` is 0–1 or 0–100, whether `avail_sec` max is 300, `ts` meaning (interval start vs. end), time zone labelling. Plot distributions and compare to the dictionary.
2. Consecutive means consecutive 5-minute timestamps **with rows present**. A missing row between two down rows breaks the run (state this explicitly and test it).
3. "Previous reading" in R3 is the previous _existing_ clean reading for that cell, even if intervals were skipped.
4. Rows for cells absent from `cells.csv`, and rows after `decommissioned_at`: decide, count, and report (default: keep for traffic per "trust the data" unless the data shows they are junk; flag in README).
5. The 48-hour window is `2026-12-07T00:00Z` to `2026-12-08T23:55Z` (576 intervals per cell).

## 6. Functional requirements

### 6.1 Pipeline (Rust)

- **FR-P1** Read `kpi_5min.csv` as a stream (buffered reader, one row at a time). Peak memory must not scale with file size.
- **FR-P2** Reader task parses rows and routes each to one of N workers by `hash(cell_id) % N`. Because a cell always lands on the same worker, per-cell state (dedupe buffer, previous counter, down-run) needs no locks.
- **FR-P3** Bounded channels give backpressure. A slow worker slows the reader instead of growing memory.
- **FR-P4** Each worker keeps, per cell, a small buffer of the last ≥ 24 intervals keyed by ts, holding the max-`ingest_seq` row. When the worker's max-seen ts advances past T + 2 h, interval T is _final_: emit it downstream and drop it from the buffer. (Rows arrive no later than 2 h after their interval, and arrival ≥ ts, so no later row can belong to T.)
- **FR-P5** On EOF, flush all remaining intervals in time order.
- **FR-P6** Finalised readings flow in time order per cell into the metrics stage: counter volume (R3), PRB sum/count (R7), down-run tracking (R4/R5), per-interval heatmap value.
- **FR-P7** An aggregator merges per-worker partials (clean count, bytes, PRB sum/count, down intervals) into global totals. Merge must be order-independent so results are identical for any N ≥ 1.
- **FR-P8** Config-driven: worker count, late window, rule parameters. The change request (A6/A7) should be a config/rule change plus replay. Keep the rule logic in one module.
- **FR-P9** Progress events (rows read, rows finalised, watermark) streamed to the UI.

### 6.2 Detection

**Incidents**

- Per cell, find runs of ≥ 2 consecutive down intervals (R4/R5). Incident span = first down interval start to last down interval end.
- Merge per site where spans overlap in time (decide and test whether touching/adjacent spans merge; document it).
- Classify planned/unplanned (R6) against site maintenance windows in UTC.
- Output: site, affected cells, start, end, duration, planned flag, matching ticket if any.

**Sleeping cells (own method)**: _available but silent when traffic is normally expected._

Definition from the brief: the cell reports itself available all day, but nobody is served at a time when it is normally busy. Compare today's curve with yesterday's at the same time of day; a cell that is quiet at the same time every day is not asleep. A few cells are planted on day 2.

1. Candidate pool: `status = active`, not decommissioned, not in a maintenance window.
2. Availability: `avail_sec` near full (e.g. ≥ 295) during the suspect span, so the cell looks healthy and is not an incident.
3. Baseline: each cell's own volume profile per time-of-day from day 1 (and the first part of day 2 before the fault), plus cluster/band peers as a cross-check.
4. Signal: volume ≈ 0 (and typically `rrc_conn`, `call_attempts`, maybe `prb_util` ≈ 0) for a sustained run (e.g. ≥ 6 intervals) where baseline says expected traffic is material.
5. Score = expected volume lost vs. baseline, with a minimum-baseline guard so naturally quiet night cells are not flagged.
6. Precision first ("wrong guesses cost marks"): require sustained silence plus baseline strength plus peer contrast; show a confidence value and tune thresholds on the day-1 data, where there should be no plants.

- Evidence per suspect: baseline vs. actual sparkline, run start/end, avail_sec values, rrc/call_attempt values, peer comparison.

### 6.3 Console (React)

- **Incidents view**: table (filter planned/unplanned, site, time), details drawer, click-through to the map.
- **Cell map over time**: 480 cells × 576 intervals as a canvas heatmap. Colour modes: traffic volume, down/missing/ok state, PRB. Time scrubber and brushing. Hover shows cell, site, values. Colours follow the brief: green = up, red = down, grey = missing row (not an outage); maintenance windows are shaded.
- **Sleeping suspects view**: ranked list with evidence charts.
- **Pipeline status bar**: rows read, workers, watermark, backpressure, done/running.
- **Answers panel + console log**: A1–A7 with input fields and a log. Computed values appear in a styled in-page console and in the browser console. The time of first entry for each answer is logged (ISO timestamp + elapsed since page load). A1 is expected \~0:45 into the session, so A1 must be available quickly after streaming starts.

### 6.4 Answers

| ID  | Answer                               | Definition                                            |
| --- | ------------------------------------ | ----------------------------------------------------- |
| A1  | Clean readings                       | Count after R1                                        |
| A2  | Total traffic (GB)                   | Sum of R3 volumes, all cells, 48 h, 2 decimals, ÷ 10⁹ |
| A3  | Unplanned incidents                  | R4 + R5 + R6                                          |
| A4  | Mean PRB (%)                         | Over clean readings, empty excluded, 2 decimals       |
| A5  | Sleeping cells                       | Comma-separated cell ids                              |
| A6  | Traffic after the change (GB)        | Re-run with the change request                        |
| A7  | Unplanned incidents after the change | Re-run with the change request                        |

The **change request** is unknown now. The system must make A6/A7 cheap: a versioned `RuleSet` (e.g. window, thresholds, filters, unit change) and a `POST /api/replay` that re-streams the file and returns a diff vs. baseline.

## 7. Architecture

```
kpi_5min.csv ──► Reader (1 task, streaming) ──hash(cell)──► Worker 0..N-1
                                                             │ dedupe (R1) + watermark (R2)
                                                             │ counter volume (R3), PRB (R7), down-runs (R4)
                                                             ▼
                                                       Aggregator ──► Incident builder (R5/R6)
                                                             │            Sleeping-cell detector
                                                             ▼
                                                   axum API + SSE/WebSocket ──► React console
```

- **Rust crates (suggested):** tokio, axum, csv, serde, chrono (or time), crossbeam-channel or tokio mpsc, tracing, clap, thiserror, proptest (tests).
- **API:** `GET /api/answers`, `GET /api/incidents`, `GET /api/heatmap?from&to&metric`, `GET /api/sleeping`, `GET /api/stream` (SSE progress/answers), `POST /api/replay`, `GET /api/health`.
- **Heatmap data:** pre-aggregated per cell per interval into a compact typed array (480 × 576 × 1–2 bytes). That is small enough to serve whole, even though raw rows are never retained.
- **Frontend:** React + TypeScript, Vite, canvas for the heatmap, a light charting library for sparklines, TanStack Query + EventSource.
- **Memory budget:** reader and channels bounded, per-cell buffer ≈ 24 rows, so about 480 × 24 rows live at once.

## 8. Non-functional requirements

- **Correctness:** deterministic; same answers for any worker count and any chunking.
- **Performance:** full file processed in seconds on a laptop; A1 visible in the UI within seconds of start.
- **Memory:** bounded; verified by test (process RSS stays flat when the input is multiplied).
- **Robustness:** malformed rows are counted and skipped (not panics); parse errors reported in the UI.
- **Observability:** structured logs, counters per worker, rows rejected by reason.
- **Accessibility:** colour-blind-safe palette, keyboard navigable tables.

## 9. Milestones

| #   | Milestone                         | Exit criterion                                                          |
| --- | --------------------------------- | ----------------------------------------------------------------------- |
| M1  | Data audit                        | Profile of the data; the wrong dictionary line identified; README notes |
| M2  | Single-worker streaming core      | A1, A2, A4 correct                                                      |
| M3  | Multi-worker sharding + watermark | Identical results for N = 1, 2, 8                                       |
| M4  | Incidents (R4–R6)                 | A3 correct; timezone tests green                                        |
| M5  | Sleeping-cell detector            | Day-1 false positives = 0; suspects with evidence                       |
| M6  | Console                           | Incidents, heatmap, suspects, answers log                               |
| M7  | Replay for change request         | A6/A7 produced via config                                               |
| M8  | README + hardening                | Findings, assumptions, how to run                                       |

## 10. README must contain

- The wrong dictionary line, how you found it, and what the data actually shows.
- Every assumption in section 5, with the decision taken.
- Counts: rows read, malformed, duplicates dropped, late rows seen, unknown cells.
- Sleeping-cell method, thresholds, and how they were tuned.
- How to run (backend, frontend), and how to replay with a changed rule set.

## 11. Risks

| Risk                               | Mitigation                                                  |
| ---------------------------------- | ----------------------------------------------------------- |
| IST/UTC mix-up                     | Single `to_utc()` boundary; tests with the worked example   |
| R3 computed in arrival order       | Compute only on deduped, time-ordered stream                |
| Early finalisation drops late rows | Watermark = max ts + 2 h; late-arrival tests                |
| Missing rows treated as down       | Tri-state per interval: up / down / missing                 |
| Sleeping-cell false positives      | Baseline guard, sustained-run requirement, day-1 control    |
| Unknown change request             | Rules isolated and parameterised; replay endpoint           |
| Float rounding in GB               | Accumulate integer bytes (u128/u64), divide once at the end |

## 12. Test case catalogue

Use tiny hand-made CSV fixtures (in `tests/fixtures/`) for each case so expected values can be computed by hand.

### 12.1 R1: Duplicates

| ID   | Scenario                                                              | Expected                                                    |
| ---- | --------------------------------------------------------------------- | ----------------------------------------------------------- |
| T1.1 | Two rows same (cell, ts), seq 100 and 200                             | Keep 200                                                    |
| T1.2 | Duplicate arrives _before_ the original (seq order reversed vs. time) | Keep highest seq, not last-read                             |
| T1.3 | Seq 999 vs 1000                                                       | Numeric compare picks 1000 (string compare would fail)      |
| T1.4 | Triplicate with different `dl_bytes_total` values                     | Counter of winner only is used for R3                       |
| T1.5 | Same ts, different cells                                              | Both kept                                                   |
| T1.6 | Duplicate in different workers? (cannot happen)                       | Property test: shard function is a pure function of cell_id |

### 12.2 R2: Late rows

| ID   | Scenario                                                | Expected                                                    |
| ---- | ------------------------------------------------------- | ----------------------------------------------------------- |
| T2.1 | Row for T arrives exactly 2 h later                     | Accepted and counted                                        |
| T2.2 | Late row fills a gap that created a "missing" interval  | Interval is not down/missing after finalisation             |
| T2.3 | Late duplicate with higher seq arriving 1 h 55 min late | Replaces the earlier row                                    |
| T2.4 | Interval T finalised as soon as watermark > T + 2 h     | Memory buffer never holds more than \~25 intervals per cell |
| T2.5 | Row older than 2 h (violates the rule)                  | Counted in "rule-violation" metric; decision documented     |
| T2.6 | EOF flush                                               | All pending intervals emitted in time order                 |

### 12.3 R3: Traffic volume

| ID    | Readings (time order)                                          | Volumes                                  | Total              |
| ----- | -------------------------------------------------------------- | ---------------------------------------- | ------------------ |
| T3.1  | 100, 150, 220                                                  | 0, 50, 70                                | 120                |
| T3.2  | 100, 150, 20, 50                                               | 0, 50, 20, 30                            | 100                |
| T3.3  | 500 only                                                       | 0                                        | 0                  |
| T3.4  | 100, 100, 100                                                  | 0, 0, 0                                  | 0                  |
| T3.5  | Arrival order differs from time order (200 arrives before 150) | Volumes by time order                    | Uses sorted series |
| T3.6  | Gap of missing intervals between readings                      | Diff against previous _existing_ reading | per assumption     |
| T3.7  | Restart reading = 0 exactly                                    | 0 < previous, so volume = 0              | 0                  |
| T3.8  | Huge counters near 2⁶³                                         | No overflow (use u64/u128)               | exact              |
| T3.9  | Sum of 10⁹ bytes                                               | = 1.00 GB, not 1.07 (GiB)                | 1.00               |
| T3.10 | Duplicate with a lower counter loses on seq                    | Winner's counter is used                 | per R1             |

### 12.4 R4/R5: Down and incidents

| ID    | Per-interval sequence for one cell (U = up, D = down, M = missing)                                                                 | Expected                                                              |
| ----- | ---------------------------------------------------------------------------------------------------------------------------------- | --------------------------------------------------------------------- |
| T4.1  | U D U                                                                                                                              | No incident (single down)                                             |
| T4.2  | D D                                                                                                                                | Incident (2)                                                          |
| T4.3  | D M D                                                                                                                              | No incident (missing breaks run) per assumption 2                     |
| T4.4  | D D D D                                                                                                                            | One incident, 4 intervals                                             |
| T4.5  | avail_sec = 1                                                                                                                      | Not down                                                              |
| T4.6  | avail_sec = 0 with other counters non-zero                                                                                         | Still down                                                            |
| T4.7  | Two cells, same site, overlapping D D                                                                                              | One merged incident                                                   |
| T4.8  | Two cells, same site, non-overlapping                                                                                              | Two incidents                                                         |
| T4.9  | Two cells, different sites, overlapping                                                                                            | Two incidents                                                         |
| T4.10 | Adjacent-but-not-overlapping spans on one site                                                                                     | Documented behaviour; both outcomes asserted for chosen rule          |
| T4.11 | Down run crossing midnight UTC and the end of the dataset                                                                          | Run closed at EOF correctly                                           |
| T4.12 | Incident begins before the first interval                                                                                          | Not possible; guard against off-by-one at 00:00                       |
| T4.13 | Picture case: cell 1 and cell 2 on one site both D D at overlapping times; cell 3 has one isolated D; cell 2 has one M between ups | One merged incident; the isolated D is not an incident; M is not down |

### 12.5 R6: Planned vs. unplanned

| ID    | Scenario                                                                                | Expected                                                                |
| ----- | --------------------------------------------------------------------------------------- | ----------------------------------------------------------------------- |
| T6.1  | Incident fully inside the site's window                                                 | Planned                                                                 |
| T6.2  | Starts 1 interval before the window                                                     | Unplanned                                                               |
| T6.3  | Ends 1 interval after the window                                                        | Unplanned                                                               |
| T6.4  | Exactly equals window bounds                                                            | Planned (boundary inclusive, document it)                               |
| T6.5  | Window for a _different_ site                                                           | Unplanned                                                               |
| T6.6  | Merged site incident where one cell's down-run sticks out of the window                 | Unplanned (merged span used)                                            |
| T6.7  | Timezone: window `08/12/2026 2:00 AM–4:00 AM IST` vs. incident 2026-12-07T20:30Z–22:30Z | Planned                                                                 |
| T6.8  | Same incident vs. wrongly treating the window as UTC                                    | Would be unplanned, so the test fails if the conversion is missing      |
| T6.9  | Two windows on the same site that together cover an incident                            | Decision documented (default: each window must individually contain it) |
| T6.10 | Maintenance row with trailing `\|`, double spaces, 12 AM/12 PM                          | Parsed correctly                                                        |

### 12.6 R7: PRB

| ID   | Scenario                                         | Expected                               |
| ---- | ------------------------------------------------ | -------------------------------------- |
| T7.1 | Values 10, 20, empty                             | Mean 15.00 (empty excluded)            |
| T7.2 | All empty                                        | No division by zero; null              |
| T7.3 | Value 0 vs. empty                                | 0 is included, empty is not            |
| T7.4 | Value > 100 or negative                          | Counted, flagged; decide drop vs. keep |
| T7.5 | Fractions in the 0–1 range (dictionary trap)     | Detected during audit                  |
| T7.6 | Mean computed over clean (deduped) readings only | Duplicates do not skew it              |
| T7.7 | Rounding .005 boundaries                         | Round once, at the end, half-up        |

### 12.7 Parsing and data quality

- T8.1 Whitespace in `cells.csv` fields and header (`MH3818-1 , MH3818`) is trimmed.
- T8.2 Empty `decommissioned_at` parsed as `None`.
- T8.3 Malformed row (wrong column count, non-numeric) is counted and skipped without a panic.
- T8.4 Row for a cell not in `cells.csv` is handled per the documented decision.
- T8.5 Row after `decommissioned_at` is handled per the documented decision.
- T8.6 CRLF line endings, BOM at file start, quoted fields.
- T8.7 Timestamp not on a 5-minute boundary is flagged.
- T8.8 Negative or non-monotonic `ingest_seq` is handled.

### 12.8 Concurrency and streaming

- T9.1 **Worker invariance:** results identical for N = 1, 2, 4, 8, 16 (property test with random fixtures).
- T9.2 **Shuffle invariance within rules:** shuffling arrival order within the 2 h window leaves A1–A4 unchanged.
- T9.3 **Bounded memory:** run on a 20× repeated file; RSS stays within a small multiple of the baseline.
- T9.4 **Backpressure:** artificially slow one worker; reader blocks, no unbounded queue growth.
- T9.5 **Worker panic or channel closure:** error surfaced; no silent partial answers.
- T9.6 **Cancellation / replay mid-run:** old run stops, new run starts cleanly, no mixed state.
- T9.7 **Skewed sharding:** all rows from one cell still correct.
- T9.8 **Merge order independence:** aggregator merge is commutative and associative.

### 12.9 Sleeping-cell detector

- T10.1 Synthetic: cell with normal day-1 profile, then avail 300 and volume 0 for 3 h on day 2 → flagged.
- T10.2 Same, but avail 0 → _not_ sleeping (it is an incident).
- T10.3 Naturally quiet cell (low baseline at night) with low traffic → not flagged.
- T10.4 Short 2-interval dip → not flagged (sustained-run rule).
- T10.5 Silent only while in a maintenance window → not flagged.
- T10.6 Cluster-wide quiet period (all peers also low) → not flagged (peer contrast).
- T10.7 Decommissioned or non-active status → excluded.
- T10.8 Day-1 control: detector over day 1 alone returns an empty set.
- T10.9 Sensitivity sweep: vary thresholds ±20%; suspect list should be stable. If it is not, the thresholds are fragile.
- T10.10 Partial silence (traffic 5% of baseline) → documented threshold behaviour.

### 12.10 API and console

- T11.1 `GET /api/answers` matches the CLI output; A2 and A4 show two decimals.
- T11.2 SSE reconnect resumes without duplicating log entries.
- T11.3 Answer panel records the time of _first_ entry per answer and does not overwrite it on edit.
- T11.4 Heatmap shows missing, down and up as three distinguishable states.
- T11.5 Time scrubber range maps to the correct UTC window; IST toggle, if present, is labelled.
- T11.6 Incident filter planned/unplanned counts match A3.
- T11.7 Console log lines are present in both the UI panel and `console.log`.
- T11.8 Empty/loading/error states for every view; large heatmap stays responsive (≥ 30 fps scrubbing).
- T11.9 Accessibility: keyboard focus order, colour contrast.

### 12.11 End-to-end acceptance checks

1. Run the full file with N = 1 and N = 8; A1–A4 identical byte for byte. Sanity: A1 ≤ 276,480, and A1 = rows read (about 278,000) minus duplicates dropped.
2. Cross-check A1–A4 with an independent script (pandas/SQL/DuckDB) computed from the full file. This is your oracle only; the product itself must stream.
3. Spot-check three random incidents manually against raw rows (including one planned).
4. Manually inspect every suspect's raw rows around the silent period.
5. Replay with a no-op change: answers unchanged. Replay with the change request: A6/A7 change as expected and the diff is shown.

## 13. Open questions

1. What is the exact content of the change request (affects A6/A7 design margin)?
2. Merge rule for adjacent (touching) incidents on one site.
3. Treatment of rows from unknown or decommissioned cells in traffic totals.
4. Boundary inclusivity for maintenance windows.
5. Out-of-range PRB values: drop or clamp.

## 14. Change request: late rows and the 3-interval rule

The change request has two parts, and both can be applied to a saved clean store without re-reading `kpi_5min.csv`.

1. **Late rows.** A collector was offline and has now sent what it held in `kpi_late.csv` (same columns as `kpi_5min.csv`). These rows are more than 2 hours late. Some fill gaps, some replace readings already held, and R1 still applies (highest `ingest_seq` wins).
2. **New rule.** An incident now needs 3 down intervals in a row, not 2.

Outputs: **A6** (total traffic in GB after the change), **A7** (unplanned incidents after the change) and a new receipt.

### 14.1 Persist a clean store

At the end of the first run, write a snapshot of the cleaned data: for each of the 480 cells and 576 intervals, one slot holding `ingest_seq`, `dl_bytes_total`, `prb_util`, `avail_sec` (and the other counters if the console shows them), plus empty-slot markers. That is about 276,000 slots, roughly 10 MB. Also keep the running totals (clean count, bytes, PRB sum and count) and the per-slot volume. The snapshot is what the change request reads; the original feed is not touched again.

### 14.2 Apply the late rows

1. Stream `kpi_late.csv` row by row. Key each row by (cell, interval); arrival order does not matter because the slot is addressed directly.
2. R1: if the slot is empty, fill it. If it is occupied, keep the row with the higher `ingest_seq` and discard the other. Record every slot that changed as dirty.
3. For each dirty slot, recompute the volume of that slot and of the next existing reading of the same cell (R3: a volume depends only on the previous reading). Adjust the traffic total by subtracting the old volumes and adding the new ones.
4. Adjust A1 (new slots filled) and the PRB sum and count (subtract a replaced value, add the new one, skip empty values).
5. Recompute incident runs for dirty cells only, with the threshold set to 3. Re-merge per site for the sites of dirty cells only, and reclassify planned or unplanned against the site windows.
6. Patch the heatmap cells that changed and emit the new answers.

The work is proportional to the number of late rows, not to the 278,000 rows of the feed.

### 14.3 Cases the incremental update must handle

| Case                                                                    | Effect                                                                                                              |
| ----------------------------------------------------------------------- | ------------------------------------------------------------------------------------------------------------------- |
| Late row fills an empty slot                                            | A1 +1; volume of the slot and of the next reading change; a missing square becomes up or down                       |
| Late row replaces a reading and has the higher `ingest_seq`             | Replaced values leave A1 unchanged, change volumes of the slot and the next reading, may change PRB and `avail_sec` |
| Late row replaces a reading but has the lower `ingest_seq`              | Discarded; nothing changes                                                                                          |
| Late row is earlier than the cell's current first reading               | The old first reading was counted as zero and now has a real volume; the new first reading counts as zero           |
| Late row fills a gap inside a run of down readings                      | Two short runs can join into one run that now passes the 3-interval threshold                                       |
| Late row turns a down reading into up (replacement)                     | A run can split or disappear                                                                                        |
| Late row makes the counter fall below the previous reading              | Treated as a restart: the volume is the reading itself                                                              |
| Duplicate rows inside `kpi_late.csv`                                    | R1 inside the file first, then against the store                                                                    |
| Late row for a cell or interval outside the 48 hours or an unknown cell | Counted and reported, not applied silently                                                                          |

### 14.4 Apply the new rule

The incident threshold is a rule-set parameter (`min_down_intervals`: 2 before, 3 after). It is applied after the late rows are in, so that A7 reflects both changes. Report all four combinations so the effect of each part is visible:

| Scenario                  | Late rows | Threshold | Reports                                  |
| ------------------------- | --------- | --------- | ---------------------------------------- |
| Baseline                  | no        | 2         | A2, A3                                   |
| Late rows only            | yes       | 2         | traffic and incidents change due to data |
| Rule only                 | no        | 3         | incidents change due to the rule         |
| Both (the change request) | yes       | 3         | **A6, A7**                               |

### 14.5 Data hazards in `kpi_late.csv`

- The sample row shows `dl_bytes_total` as `3.18716E+11`. That is scientific notation with 6 significant digits, which looks like a spreadsheet export. If the real file holds it like this, exact bytes are lost and A6 cannot be exact. Check the raw file: if the digits are truncated, say so in the README; if only the display was converted, read the original text. Never open the file in a spreadsheet and save it.
- Parse the counter as an exact integer, and if a value has a decimal point or exponent, parse it as a decimal and flag the row.
- The sample timestamp is the last interval of the 48 hours (`2026-12-08T23:55:00Z`), which is a good boundary test.
- Fields may be tab-separated in some exports; detect the delimiter from the header.

### 14.6 Verification

- **Differential test (the only place the full feed is re-read):** rebuild from scratch from `kpi_5min.csv` plus `kpi_late.csv`, with threshold 3, and compare with the incremental result. A1, A2, A3, A4 and A7 must match exactly.
- **Idempotence:** applying `kpi_late.csv` a second time must change nothing (every row is either equal or a lower or equal `ingest_seq`).
- **Order invariance:** shuffling the rows of `kpi_late.csv` gives the same result.
- **Replay equivalence:** applying the rule change alone to the snapshot must equal a full replay with threshold 3.

### 14.7 Receipt

The receipt format is not specified in the brief. Until it is, generate one file per run that lists: run time, input files with row counts and checksums, rule set (threshold and window), the applied late-row counts (filled, replaced, discarded, rejected), and A1 to A7 with the time each was first entered. Confirm the format expected before the change request starts.
