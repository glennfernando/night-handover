DGP1.eyJ2IjoxLCJyIjoiMjMyMDQ5IiwibiI6IkdsZW5uIEZlcm5hbmRvIiwicyI6MTc5NzIyNzU4NjgyOCwiYSI6eyJhMSI6IjI3MywzODAiLCJhMiI6IjcwMjIzLjU1IiwiYTMiOiIxNyIsImE0IjoiMzQiLCJhNSI6Ik1INDQwNi0zLCBNSDcxMDAtMywgTUg1MDI3LTEsIE1IMzkxOS0xIiwiYTYiOiI3MDIyMy41NSIsImE3IjoiMTQifSwidCI6eyJhMSI6Wzg5MjA3OTcsOTgwMzIxNF0sImEyIjpbODk0Mzc4Nyw5ODU3MjkxXSwiYTMiOls4OTY0NTc5LDk4MjAwMzZdLCJhNSI6Wzg5ODY2NDYsODk4ODk1N10sImE2IjpbODk5OTg4Myw5ODQwNDAwXSwiYTciOls5MDA0NDMxLDkwMTAzNTddLCJhNCI6Wzk4MjQ0NjIsOTgyNDYzN119LCJjciI6MzY2OTcyNSwiZyI6MTAzNzQ2MjZ9.1t70831

# Night Handover Console

Streaming multi-worker telecom KPI pipeline (**Rust + Axum**) and real-time operations console (**React + TypeScript + Material UI + MUI X Charts**). Opens directly into the core handover console (no landing page, no login page), with **zero hardcoded dataset paths or fixed timestamps** — all `.csv` inputs (`kpi_5min.csv`, `cells.csv`, `maintenance.csv`, and `kpi_late.csv`) are uploaded at runtime.

## Architecture

- **`backend/` (Rust / Tokio / Axum):**
  - Starts in idle runtime-upload mode (no hardcoded input directory or pre-loaded CSVs).
  - Streams uploaded `.csv` files directly to disk chunk-by-chunk (`POST /api/upload/{kind}`) without buffering entire files in RAM.
  - Streams `kpi_5min.csv` row-by-row via `BufReader` (auto-detecting `,` or `\t` delimiters) across `N` sharded worker tasks over bounded `tokio::sync::mpsc` channels.
  - Deduplicates per `(cell_id, ts)` keeping the highest numeric `ingest_seq` (**R1**) and finalizes intervals once the watermark passes `ts + 2h` (**R2**), flushing all remaining buffered intervals on EOF.
  - Infers `TimeBounds` (`start_epoch`, `end_epoch`, `total_slots`, `day1_slots`) dynamically from the observed data timestamps.
  - Computes running counter traffic deltas (**R3**), down-runs & site-merged incidents (**R4/R5**), IST-to-UTC maintenance matching (**R6**), PRB averages (**R7**), and Day-2 sleeping-cell suspects.
  - Persists a clean snapshot (`baseline_snapshot`) for **Section 14** incremental updates (`POST /api/apply-late` with `kpi_late.csv` and `min_down_intervals = 3`), computing the 4-scenario matrix and generating a downloadable receipt (`GET /api/receipt`).
- **`frontend/` (React / Vite / Material UI / `@mui/x-charts`):**
  - **Runtime CSV Uploads:** Upload `kpi_5min.csv`, `cells.csv`, `maintenance.csv`, and `kpi_late.csv` directly in the console and trigger streaming ingestion.
  - **Overview & Answers (A1–A7):** KPI cards, MUI X `LineChart` (hourly network traffic & mean PRB), MUI X `BarChart` (vendor breakdown), editable Answers Log locking first-entry ISO + elapsed timestamps, and an in-page console log mirrored to `console.log`.
  - **Incidents (R4–R6):** Filterable table, MUI X `BarChart` duration view, details drawer, and click-through to the Cell Map.
  - **Cell Map:** Virtualized `<canvas>` heatmap with sticky cell Y-axis gutter, row zoom modes (`16px/cell`, `24px/cell`, `Fit All`), site dividers, quick scope chips, Status/Volume/PRB modes, shaded maintenance bands, brush-zoom, UTC/IST toggle, and click-to-pin 3-cell tower MUI X `LineChart`.
  - **Sleeping Suspects:** Ranked suspects with `SparkLineChart` previews and MUI X `LineChart` Day-2 vs Day-1 baseline vs peer median evidence.
  - **Uploads, Replay & Audit:** Runtime CSV uploader, Section 14 `kpi_late.csv` + 4-scenario comparison matrix, downloadable receipt JSON, full `RuleSet` replay (`POST /api/replay`), and Data Audit profile.

## Running Locally

### 1. Start the Rust Backend

```bash
cd backend
cargo run --release -- --bind 127.0.0.1:8080 --workers 4
```

_(Optional CLI-only mode for offline verification against a local folder: `cargo run --release -- --cli-only --data-dir /path/to/csvs`)_

### 2. Start the React Frontend

```bash
cd frontend
npm run dev
```

Open `http://localhost:5173`, upload `kpi_5min.csv`, `cells.csv`, and `maintenance.csv`, and click **Stream & Analyze Uploaded CSVs**.

### 3. Section 14 Change Request (`kpi_late.csv` + 3-Interval Rule)

1. Upload `kpi_late.csv` in the console (or via `POST /api/upload/kpi_late`).
2. Set `New min_down_intervals` to `3` and click **Apply Late Rows (A6/A7)** (`POST /api/apply-late`).
3. Review all 4 scenarios (`Baseline`, `Late rows only`, `Rule only`, `Change Request`) and click **Download Receipt** (`GET /api/receipt`).

## Verification

```bash
cd backend && cargo test
cd frontend && npm run build
```
