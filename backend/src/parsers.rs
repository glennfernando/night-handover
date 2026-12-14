use crate::models::{CellMeta, MaintenanceWindow, RawKpiRow};
use chrono::{DateTime, FixedOffset, NaiveDateTime, TimeZone, Utc};
use std::collections::HashMap;
use std::fs::File;
use std::io::{BufRead, BufReader};
use std::path::Path;
use thiserror::Error;

#[derive(Debug, Error)]
pub enum ParseError {
    #[error("I/O error reading {0}: {1}")]
    Io(String, #[source] std::io::Error),
    #[error("Empty or missing CSV header in {0}")]
    MissingHeader(String),
    #[error("Invalid timestamp '{0}': {1}")]
    Timestamp(String, String),
}

/// IST offset: UTC+05:30 (19,800 seconds).
pub fn ist_offset() -> FixedOffset {
    FixedOffset::east_opt(5 * 3600 + 30 * 60).expect("valid IST offset")
}

/// Read a single line as UTF-8 lossily so Latin-1 / Windows-1252 bytes never abort the stream.
pub fn read_line_lossy<R: BufRead>(reader: &mut R, buf: &mut Vec<u8>) -> std::io::Result<Option<String>> {
    buf.clear();
    let n = reader.read_until(b'\n', buf)?;
    if n == 0 {
        return Ok(None);
    }
    Ok(Some(String::from_utf8_lossy(buf).into_owned()))
}

/// Format UTC epoch seconds as ISO-8601 `YYYY-MM-DDTHH:MM:SSZ`.
pub fn format_utc_iso(epoch: i64) -> String {
    DateTime::<Utc>::from_timestamp(epoch, 0)
        .map(|dt| dt.format("%Y-%m-%dT%H:%M:%SZ").to_string())
        .unwrap_or_else(|| format!("{}", epoch))
}

/// Detect field delimiter from a header line (comma, tab, semicolon, or pipe).
pub fn detect_delimiter(header_line: &str) -> char {
    let tabs = header_line.matches('\t').count();
    let commas = header_line.matches(',').count();
    let semis = header_line.matches(';').count();
    let pipes = header_line.matches('|').count();

    if tabs > commas && tabs >= 3 {
        '\t'
    } else if semis > commas && semis >= 3 {
        ';'
    } else if commas == 0 && tabs == 0 && pipes >= 3 {
        '|'
    } else {
        ','
    }
}

pub fn split_csv_line(line: &str) -> Vec<String> {
    split_csv_line_with_delim(line, ',')
}

/// Parse a single delimited line (handles quoted fields, escaped quotes, CRLF, and BOM).
pub fn split_csv_line_with_delim(line: &str, delim: char) -> Vec<String> {
    let trimmed_line = line
        .trim_end_matches(['\r', '\n'])
        .trim_start_matches('\u{feff}');
    let mut fields = Vec::with_capacity(10);
    let mut cur = String::new();
    let mut in_quotes = false;
    let mut chars = trimmed_line.chars().peekable();

    while let Some(c) = chars.next() {
        if in_quotes {
            if c == '"' {
                if chars.peek() == Some(&'"') {
                    chars.next();
                    cur.push('"');
                } else {
                    in_quotes = false;
                }
            } else {
                cur.push(c);
            }
        } else if c == '"' && cur.trim().is_empty() {
            cur.clear();
            in_quotes = true;
        } else if c == delim {
            fields.push(cur.trim().to_string());
            cur.clear();
        } else {
            cur.push(c);
        }
    }
    fields.push(cur.trim().to_string());
    fields
}

/// Parse an ISO-8601 UTC timestamp string (flexible seconds/Z/space/fractional) into UTC epoch seconds.
pub fn parse_utc_iso(raw: &str) -> Result<i64, ParseError> {
    let trimmed = raw.trim().trim_start_matches('\u{feff}');
    if let Ok(dt) = DateTime::parse_from_rfc3339(trimmed) {
        return Ok(dt.with_timezone(&Utc).timestamp());
    }
    let formats = [
        "%Y-%m-%dT%H:%M:%SZ",
        "%Y-%m-%dT%H:%M:%S%.fZ",
        "%Y-%m-%dT%H:%MZ",
        "%Y-%m-%d %H:%M:%SZ",
        "%Y-%m-%d %H:%MZ",
        "%Y-%m-%dT%H:%M:%S",
        "%Y-%m-%d %H:%M:%S",
        "%Y-%m-%d %H:%M",
        "%d/%m/%Y %H:%M:%S",
        "%d/%m/%Y %H:%M",
    ];
    for fmt in formats {
        if let Ok(naive) = NaiveDateTime::parse_from_str(trimmed, fmt) {
            return Ok(Utc.from_utc_datetime(&naive).timestamp());
        }
    }
    Err(ParseError::Timestamp(
        trimmed.to_string(),
        "expected ISO-8601 UTC timestamp".to_string(),
    ))
}

/// Parse IST timestamp (`dd/mm/yyyy h:mm:ss AM/PM`, resilient to irregular whitespace, trailing '|',
/// optional 'IST' suffix, 24h fallback, or ISO-8601) and convert explicitly to UTC epoch seconds.
pub fn parse_ist_to_utc(raw: &str) -> Result<i64, ParseError> {
    let mut cleaned = raw
        .trim()
        .trim_end_matches('|')
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ");

    // Strip optional trailing "IST"
    if cleaned.to_uppercase().ends_with(" IST") {
        cleaned.truncate(cleaned.len() - 4);
        cleaned = cleaned.trim().to_string();
    }

    // Normalize am/pm casing for chrono %p
    if cleaned.ends_with(" am") {
        let len = cleaned.len();
        cleaned.replace_range(len - 2.., "AM");
    } else if cleaned.ends_with(" pm") {
        let len = cleaned.len();
        cleaned.replace_range(len - 2.., "PM");
    }

    if let Ok(dt) = DateTime::parse_from_rfc3339(&cleaned) {
        return Ok(dt.with_timezone(&Utc).timestamp());
    }

    let formats = [
        "%d/%m/%Y %I:%M:%S %p",
        "%d/%m/%Y %I:%M %p",
        "%d-%m-%Y %I:%M:%S %p",
        "%d-%m-%Y %I:%M %p",
        "%d/%m/%Y %H:%M:%S",
        "%d/%m/%Y %H:%M",
        "%Y-%m-%d %H:%M:%S",
        "%Y-%m-%d %H:%M",
        "%Y-%m-%dT%H:%M:%S",
    ];
    let offset = ist_offset();
    for fmt in formats {
        if let Ok(naive) = NaiveDateTime::parse_from_str(&cleaned, fmt) {
            if let Some(dt_ist) = offset.from_local_datetime(&naive).single() {
                return Ok(dt_ist.with_timezone(&Utc).timestamp());
            }
        }
    }
    Err(ParseError::Timestamp(
        raw.to_string(),
        "expected IST dd/mm/yyyy h:mm:ss AM/PM".to_string(),
    ))
}

/// Load and defensively trim cells.csv (BOM, stray whitespace, non-UTF8 safe, optional decommissioned_at).
pub fn load_cells_csv(path: &Path) -> Result<HashMap<String, CellMeta>, ParseError> {
    let file = File::open(path).map_err(|e| ParseError::Io(path.display().to_string(), e))?;
    let mut reader = BufReader::new(file);
    let mut buf = Vec::with_capacity(512);

    let header_line = match read_line_lossy(&mut reader, &mut buf)
        .map_err(|e| ParseError::Io(path.display().to_string(), e))?
    {
        Some(h) => h,
        None => return Ok(HashMap::new()),
    };

    let delim = detect_delimiter(&header_line);
    let headers = split_csv_line_with_delim(&header_line, delim);
    let header_idx = build_header_index(&headers);

    let mut map = HashMap::new();
    while let Some(line) = read_line_lossy(&mut reader, &mut buf)
        .map_err(|e| ParseError::Io(path.display().to_string(), e))?
    {
        if line.trim().is_empty() {
            continue;
        }
        let rec = split_csv_line_with_delim(&line, delim);
        let get_col = |name: &str, fallback: usize| -> String {
            let idx = header_idx.get(name).copied().unwrap_or(fallback);
            rec.get(idx).map(|s| s.trim()).unwrap_or("").to_string()
        };

        let cell_id = get_col("cell_id", 0);
        if cell_id.is_empty() {
            continue;
        }
        let site_id = {
            let s = get_col("site_id", 1);
            if s.is_empty() {
                infer_site_id(&cell_id)
            } else {
                s
            }
        };
        let cluster = get_col("cluster", 2);
        let vendor = get_col("vendor", 3);
        let band_mhz = get_col("band_mhz", 4).parse::<u32>().unwrap_or(0);
        let status = {
            let st = get_col("status", 5);
            if st.is_empty() {
                "active".to_string()
            } else {
                st.to_lowercase()
            }
        };
        let decomm_raw = get_col("decommissioned_at", 6);
        let decommissioned_at = if decomm_raw.is_empty() {
            None
        } else {
            parse_utc_iso(&decomm_raw).ok()
        };

        map.insert(
            cell_id.clone(),
            CellMeta {
                cell_id,
                site_id,
                cluster,
                vendor,
                band_mhz,
                status,
                decommissioned_at,
            },
        );
    }

    Ok(map)
}

/// Load maintenance.csv, stripping trailing pipes and converting IST to UTC.
/// Skips malformed rows defensively with a warning rather than failing the whole pipeline.
pub fn load_maintenance_csv(path: &Path) -> Result<Vec<MaintenanceWindow>, ParseError> {
    let file = File::open(path).map_err(|e| ParseError::Io(path.display().to_string(), e))?;
    let mut reader = BufReader::new(file);
    let mut buf = Vec::with_capacity(512);

    let header_line = match read_line_lossy(&mut reader, &mut buf)
        .map_err(|e| ParseError::Io(path.display().to_string(), e))?
    {
        Some(h) => h,
        None => return Ok(Vec::new()),
    };

    let delim = detect_delimiter(&header_line);
    let headers = split_csv_line_with_delim(&header_line, delim);
    let header_idx = build_header_index(&headers);

    let mut windows = Vec::new();
    while let Some(line) = read_line_lossy(&mut reader, &mut buf)
        .map_err(|e| ParseError::Io(path.display().to_string(), e))?
    {
        if line.trim().is_empty() {
            continue;
        }
        let rec = split_csv_line_with_delim(&line, delim);
        let get_col = |name: &str, fallback: usize| -> String {
            let idx = header_idx.get(name).copied().unwrap_or(fallback);
            rec.get(idx)
                .map(|s| s.trim().trim_end_matches('|').trim())
                .unwrap_or("")
                .to_string()
        };

        let ticket = get_col("ticket", 0);
        let site_id = get_col("site_id", 1);
        let activity = get_col("activity", 2);
        let start_ist_raw = get_col("start_ist", 3);
        let end_ist_raw = get_col("end_ist", 4);

        if ticket.is_empty() || site_id.is_empty() || start_ist_raw.is_empty() || end_ist_raw.is_empty() {
            continue;
        }

        match (parse_ist_to_utc(&start_ist_raw), parse_ist_to_utc(&end_ist_raw)) {
            (Ok(start_utc), Ok(end_utc)) => {
                windows.push(MaintenanceWindow {
                    ticket,
                    site_id,
                    activity,
                    start_utc,
                    end_utc,
                    start_utc_iso: format_utc_iso(start_utc),
                    end_utc_iso: format_utc_iso(end_utc),
                    start_ist_raw,
                    end_ist_raw,
                });
            }
            (Err(e), _) | (_, Err(e)) => {
                tracing::warn!("Skipping malformed maintenance row ({ticket}, {site_id}): {e}");
            }
        }
    }

    Ok(windows)
}

/// Column index mapping for KPI CSV headers.
#[derive(Debug, Clone)]
pub struct KpiHeaderMap {
    pub ingest_seq: usize,
    pub ts: usize,
    pub cell_id: usize,
    pub dl_bytes_total: usize,
    pub prb_util: usize,
    pub rrc_conn: usize,
    pub drop_calls: usize,
    pub call_attempts: usize,
    pub avail_sec: usize,
}

impl Default for KpiHeaderMap {
    fn default() -> Self {
        Self {
            ingest_seq: 0,
            ts: 1,
            cell_id: 2,
            dl_bytes_total: 3,
            prb_util: 4,
            rrc_conn: 5,
            drop_calls: 6,
            call_attempts: 7,
            avail_sec: 8,
        }
    }
}

impl KpiHeaderMap {
    pub fn from_headers(headers: &[String]) -> Self {
        let idx = build_header_index(headers);
        let d = Self::default();
        Self {
            ingest_seq: idx.get("ingest_seq").copied().unwrap_or(d.ingest_seq),
            ts: idx.get("ts").copied().unwrap_or(d.ts),
            cell_id: idx.get("cell_id").copied().unwrap_or(d.cell_id),
            dl_bytes_total: idx.get("dl_bytes_total").copied().unwrap_or(d.dl_bytes_total),
            prb_util: idx.get("prb_util").copied().unwrap_or(d.prb_util),
            rrc_conn: idx.get("rrc_conn").copied().unwrap_or(d.rrc_conn),
            drop_calls: idx.get("drop_calls").copied().unwrap_or(d.drop_calls),
            call_attempts: idx.get("call_attempts").copied().unwrap_or(d.call_attempts),
            avail_sec: idx.get("avail_sec").copied().unwrap_or(d.avail_sec),
        }
    }
}

/// Parse `dl_bytes_total` as exact u64, falling back to decimal/scientific notation while flagging precision loss (Section 14.5).
fn parse_counter_bytes(raw: &str) -> Result<(u64, bool), String> {
    let trimmed = raw.trim();
    if let Ok(v) = trimmed.parse::<u64>() {
        return Ok((v, false));
    }
    if trimmed.contains('.') || trimmed.contains('e') || trimmed.contains('E') {
        let f = trimmed
            .parse::<f64>()
            .map_err(|e| format!("invalid dl_bytes_total: {e}"))?;
        if !f.is_finite() || f < 0.0 {
            return Err("negative or non-finite dl_bytes_total".to_string());
        }
        return Ok((f.round() as u64, true));
    }
    Err(format!("invalid dl_bytes_total: '{trimmed}'"))
}

fn parse_u32_lenient(raw: &str, field_name: &str, default_if_empty: Option<u32>) -> Result<u32, String> {
    let t = raw.trim();
    if t.is_empty() || t.eq_ignore_ascii_case("na") || t.eq_ignore_ascii_case("null") {
        if let Some(def) = default_if_empty {
            return Ok(def);
        }
        return Err(format!("empty {field_name}"));
    }
    if let Ok(v) = t.parse::<u32>() {
        return Ok(v);
    }
    if let Ok(f) = t.parse::<f64>() {
        if f.is_finite() && f >= 0.0 {
            return Ok(f.round() as u32);
        }
    }
    Err(format!("invalid {field_name}: '{t}'"))
}

fn parse_i64_lenient(raw: &str, field_name: &str) -> Result<i64, String> {
    let t = raw.trim().trim_start_matches('\u{feff}');
    if let Ok(v) = t.parse::<i64>() {
        return Ok(v);
    }
    if let Ok(f) = t.parse::<f64>() {
        if f.is_finite() {
            return Ok(f.round() as i64);
        }
    }
    Err(format!("invalid {field_name}: '{t}'"))
}

/// Parse a single KPI CSV record defensively without panicking.
pub fn parse_kpi_fields(rec: &[String]) -> Result<RawKpiRow, String> {
    parse_kpi_fields_with_map(rec, 300, &KpiHeaderMap::default())
}

pub fn parse_kpi_fields_with_interval(rec: &[String], interval_secs: i64) -> Result<RawKpiRow, String> {
    parse_kpi_fields_with_map(rec, interval_secs, &KpiHeaderMap::default())
}

pub fn parse_kpi_fields_with_map(
    rec: &[String],
    interval_secs: i64,
    cols: &KpiHeaderMap,
) -> Result<RawKpiRow, String> {
    if rec.len() < 9 {
        return Err(format!("expected >= 9 columns, got {}", rec.len()));
    }

    let get = |idx: usize| -> &str { rec.get(idx).map(|s| s.as_str()).unwrap_or("") };

    let ingest_seq = parse_i64_lenient(get(cols.ingest_seq), "ingest_seq")?;
    let ts_epoch = parse_utc_iso(get(cols.ts)).map_err(|e| e.to_string())?;
    let step = interval_secs.max(1);
    let non_aligned_ts = ts_epoch % step != 0;

    let cell_id = get(cols.cell_id).trim().to_string();
    if cell_id.is_empty() {
        return Err("empty cell_id".to_string());
    }

    let (dl_bytes_total, scientific_notation_counter) =
        parse_counter_bytes(get(cols.dl_bytes_total))?;

    let prb_raw = get(cols.prb_util).trim();
    let prb_util = if prb_raw.is_empty()
        || prb_raw.eq_ignore_ascii_case("na")
        || prb_raw.eq_ignore_ascii_case("null")
        || prb_raw == "-"
    {
        None
    } else {
        Some(
            prb_raw
                .parse::<f64>()
                .map_err(|e| format!("invalid prb_util '{prb_raw}': {e}"))?,
        )
    };

    let rrc_conn = parse_u32_lenient(get(cols.rrc_conn), "rrc_conn", Some(0))?;
    let drop_calls = parse_u32_lenient(get(cols.drop_calls), "drop_calls", Some(0))?;
    let call_attempts = parse_u32_lenient(get(cols.call_attempts), "call_attempts", Some(0))?;
    let avail_sec = parse_u32_lenient(get(cols.avail_sec), "avail_sec", None)?;

    Ok(RawKpiRow {
        ingest_seq,
        ts_epoch,
        cell_id,
        dl_bytes_total,
        prb_util,
        rrc_conn,
        drop_calls,
        call_attempts,
        avail_sec,
        non_aligned_ts,
        scientific_notation_counter,
    })
}

pub fn infer_site_id(cell_id: &str) -> String {
    cell_id
        .rsplit_once('-')
        .map(|(site, _)| site.to_string())
        .unwrap_or_else(|| cell_id.to_string())
}

pub fn build_header_index(headers: &[String]) -> HashMap<String, usize> {
    let mut map = HashMap::new();
    for (idx, h) in headers.iter().enumerate() {
        let clean = h
            .trim()
            .trim_start_matches('\u{feff}')
            .trim_end_matches('|')
            .trim()
            .to_lowercase();
        map.insert(clean, idx);
    }
    map
}
