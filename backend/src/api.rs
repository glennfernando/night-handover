use crate::config::RuleSet;
use crate::models::{
    AnswersSnapshot, ApplyLateResponse, DataAuditReport, HandoverReceipt, HeatmapResponse,
    Incident, MaintenanceWindow, OverviewResponse, ReplayDiff, ReplayResponse, SleepingSuspect,
    UploadedFilesStatus,
};
use crate::parsers::format_utc_iso;
use crate::pipeline::PipelineError;
use crate::state::AppState;
use axum::body::Body;
use axum::extract::{DefaultBodyLimit, Path as AxumPath, Query, State};
use axum::http::StatusCode;
use axum::response::sse::{Event, KeepAlive, Sse};
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post};
use axum::{Json, Router};
use futures::stream::Stream;
use serde::{Deserialize, Serialize};
use std::convert::Infallible;
use std::path::PathBuf;
use std::sync::Arc;
use tokio::io::AsyncWriteExt;
use tokio_stream::wrappers::BroadcastStream;
use tokio_stream::StreamExt;
use tower_http::cors::CorsLayer;

pub fn build_router(state: Arc<AppState>) -> Router {
    Router::new()
        .route("/api/health", get(get_health))
        .route("/api/files", get(get_files))
        .route(
            "/api/upload/{kind}",
            post(post_stream_upload).layer(DefaultBodyLimit::disable()),
        )
        .route("/api/run", post(post_run))
        .route("/api/apply-late", post(post_apply_late))
        .route("/api/receipt", get(get_receipt))
        .route("/api/answers", get(get_answers))
        .route("/api/overview", get(get_overview))
        .route("/api/incidents", get(get_incidents))
        .route("/api/heatmap", get(get_heatmap))
        .route("/api/sleeping", get(get_sleeping))
        .route("/api/audit", get(get_audit))
        .route("/api/rules", get(get_rules))
        .route("/api/maintenance", get(get_maintenance))
        .route("/api/stream", get(sse_stream))
        .route("/api/replay", post(post_replay))
        .layer(CorsLayer::permissive())
        .with_state(state)
}

#[derive(Debug)]
pub struct ApiError(StatusCode, String);

impl IntoResponse for ApiError {
    fn into_response(self) -> Response {
        #[derive(Serialize)]
        struct ErrBody {
            error: String,
        }
        (self.0, Json(ErrBody { error: self.1 })).into_response()
    }
}

impl From<PipelineError> for ApiError {
    fn from(err: PipelineError) -> Self {
        let code = match err {
            PipelineError::Cancelled => StatusCode::CONFLICT,
            PipelineError::MissingInput(_) => StatusCode::BAD_REQUEST,
            _ => StatusCode::INTERNAL_SERVER_ERROR,
        };
        ApiError(code, err.to_string())
    }
}

#[derive(Serialize)]
struct HealthResponse {
    status: &'static str,
    phase: crate::models::PipelinePhase,
    run_id: u64,
    data_dir: String,
    rules: RuleSet,
    files: UploadedFilesStatus,
}

async fn get_health(State(state): State<Arc<AppState>>) -> Json<HealthResponse> {
    let prog = state.latest_progress.read().await.clone();
    let data_dir = state.data_dir.read().await.display().to_string();
    let rules = state.rules.read().await.clone();
    let files = state.files_status().await;
    Json(HealthResponse {
        status: "ok",
        phase: prog.phase,
        run_id: prog.run_id,
        data_dir,
        rules,
        files,
    })
}

async fn get_files(State(state): State<Arc<AppState>>) -> Json<UploadedFilesStatus> {
    Json(state.files_status().await)
}

/// Stream raw CSV upload directly to disk chunk-by-chunk (zero full-file buffering in RAM).
async fn post_stream_upload(
    State(state): State<Arc<AppState>>,
    AxumPath(kind): AxumPath<String>,
    body: Body,
) -> Result<Json<UploadedFilesStatus>, ApiError> {
    let target_name = match kind.as_str() {
        "kpi_5min" | "kpi_5min.csv" => "kpi_5min.csv",
        "cells" | "cells.csv" => "cells.csv",
        "maintenance" | "maintenance.csv" => "maintenance.csv",
        "kpi_late" | "kpi_late.csv" => "kpi_late.csv",
        _ => {
            return Err(ApiError(
                StatusCode::BAD_REQUEST,
                format!("Unsupported CSV kind '{kind}'. Expected kpi_5min, cells, maintenance, or kpi_late"),
            ));
        }
    };

    let dir = state.data_dir.read().await.clone();
    tokio::fs::create_dir_all(&dir)
        .await
        .map_err(|e| ApiError(StatusCode::INTERNAL_SERVER_ERROR, e.to_string()))?;

    let target_path = dir.join(target_name);
    let tmp_path = dir.join(format!(".{target_name}.part"));
    let mut file = tokio::fs::File::create(&tmp_path)
        .await
        .map_err(|e| ApiError(StatusCode::INTERNAL_SERVER_ERROR, e.to_string()))?;

    let mut stream = body.into_data_stream();
    let mut total_bytes = 0u64;
    while let Some(chunk_res) = stream.next().await {
        let chunk = chunk_res
            .map_err(|e| ApiError(StatusCode::BAD_REQUEST, format!("Upload stream error: {e}")))?;
        total_bytes += chunk.len() as u64;
        file.write_all(&chunk)
            .await
            .map_err(|e| ApiError(StatusCode::INTERNAL_SERVER_ERROR, e.to_string()))?;
    }
    file.flush()
        .await
        .map_err(|e| ApiError(StatusCode::INTERNAL_SERVER_ERROR, e.to_string()))?;
    drop(file);

    if total_bytes == 0 {
        let _ = tokio::fs::remove_file(&tmp_path).await;
        return Err(ApiError(
            StatusCode::BAD_REQUEST,
            format!("Uploaded {target_name} is empty"),
        ));
    }

    tokio::fs::rename(&tmp_path, &target_path)
        .await
        .map_err(|e| ApiError(StatusCode::INTERNAL_SERVER_ERROR, e.to_string()))?;

    let norm_kind = target_name.trim_end_matches(".csv").to_string();
    state
        .upload_timestamps
        .write()
        .await
        .insert(norm_kind, format_utc_iso(chrono::Utc::now().timestamp()));

    Ok(Json(state.files_status().await))
}

#[derive(Deserialize)]
struct RunRequest {
    rules: Option<RuleSet>,
    workers: Option<usize>,
}

async fn post_run(
    State(state): State<Arc<AppState>>,
    body: Option<Json<RunRequest>>,
) -> Result<Json<OverviewResponse>, ApiError> {
    let (mut next_rules, workers_opt) = match body {
        Some(Json(req)) => (req.rules, req.workers),
        None => (None, None),
    };
    if let Some(w) = workers_opt {
        let mut base = next_rules.unwrap_or(state.rules.read().await.clone());
        base.workers = w.max(1);
        next_rules = Some(base);
    }

    let res = state.execute_run(next_rules, None, false).await?;
    Ok(Json(res.to_overview()))
}

#[derive(Deserialize)]
struct ApplyLateRequest {
    #[serde(default = "default_min_down_3")]
    min_down_intervals: usize,
}

fn default_min_down_3() -> usize {
    3
}

async fn post_apply_late(
    State(state): State<Arc<AppState>>,
    body: Option<Json<ApplyLateRequest>>,
) -> Result<Json<ApplyLateResponse>, ApiError> {
    let min_down = body.map(|Json(r)| r.min_down_intervals).unwrap_or(3);
    let resp = state.apply_late_change_request(min_down).await?;
    Ok(Json(resp))
}

async fn get_receipt(
    State(state): State<Arc<AppState>>,
) -> Result<Json<HandoverReceipt>, ApiError> {
    let receipt = state.build_receipt().await?;
    Ok(Json(receipt))
}

async fn require_result(state: &AppState) -> Result<Arc<crate::pipeline::PipelineResult>, ApiError> {
    state.latest_result.read().await.clone().ok_or_else(|| {
        ApiError(
            StatusCode::NOT_FOUND,
            "No pipeline run yet. Upload CSV files and start the stream.".to_string(),
        )
    })
}

async fn get_answers(State(state): State<Arc<AppState>>) -> Result<Json<AnswersSnapshot>, ApiError> {
    let res = require_result(&state).await?;
    Ok(Json(res.answers.clone()))
}

async fn get_overview(
    State(state): State<Arc<AppState>>,
) -> Result<Json<OverviewResponse>, ApiError> {
    let res = require_result(&state).await?;
    Ok(Json(res.to_overview()))
}

#[derive(Deserialize)]
struct IncidentsQuery {
    planned: Option<bool>,
    site: Option<String>,
    vendor: Option<String>,
}

async fn get_incidents(
    State(state): State<Arc<AppState>>,
    Query(q): Query<IncidentsQuery>,
) -> Result<Json<Vec<Incident>>, ApiError> {
    let res = require_result(&state).await?;
    let filtered = res
        .incidents
        .iter()
        .filter(|inc| {
            if let Some(p) = q.planned {
                if inc.planned != p {
                    return false;
                }
            }
            if let Some(ref s) = q.site {
                if !s.is_empty()
                    && !inc.site_id.to_lowercase().contains(&s.to_lowercase())
                    && !inc
                        .affected_cells
                        .iter()
                        .any(|c| c.to_lowercase().contains(&s.to_lowercase()))
                {
                    return false;
                }
            }
            if let Some(ref v) = q.vendor {
                if !v.is_empty() && !inc.vendor.eq_ignore_ascii_case(v) {
                    return false;
                }
            }
            true
        })
        .cloned()
        .collect();
    Ok(Json(filtered))
}

#[derive(Deserialize)]
struct HeatmapQuery {
    from: Option<usize>,
    to: Option<usize>,
    metric: Option<String>,
}

async fn get_heatmap(
    State(state): State<Arc<AppState>>,
    Query(q): Query<HeatmapQuery>,
) -> Result<Json<HeatmapResponse>, ApiError> {
    let res = require_result(&state).await?;
    let from = q.from.unwrap_or(0);
    let to = q.to.unwrap_or(res.time_bounds.total_slots);
    let metric = q.metric.as_deref().unwrap_or("status");
    Ok(Json(res.build_heatmap(from, to, metric)))
}

async fn get_sleeping(
    State(state): State<Arc<AppState>>,
) -> Result<Json<Vec<SleepingSuspect>>, ApiError> {
    let res = require_result(&state).await?;
    Ok(Json(res.sleeping_suspects.clone()))
}

async fn get_audit(State(state): State<Arc<AppState>>) -> Result<Json<DataAuditReport>, ApiError> {
    let res = require_result(&state).await?;
    Ok(Json(res.audit.clone()))
}

async fn get_rules(State(state): State<Arc<AppState>>) -> Json<RuleSet> {
    Json(state.rules.read().await.clone())
}

async fn get_maintenance(
    State(state): State<Arc<AppState>>,
) -> Result<Json<Vec<MaintenanceWindow>>, ApiError> {
    let res = require_result(&state).await?;
    Ok(Json(res.maint_windows.clone()))
}

async fn sse_stream(
    State(state): State<Arc<AppState>>,
) -> Sse<impl Stream<Item = Result<Event, Infallible>>> {
    let initial = state.latest_progress.read().await.clone();
    let rx = state.progress_tx.subscribe();

    let init_stream = futures::stream::iter(
        serde_json::to_string(&initial)
            .ok()
            .map(|json| Ok(Event::default().id("1").event("progress").data(json))),
    );

    let seq = Arc::new(std::sync::atomic::AtomicU64::new(2));
    let updates_stream = BroadcastStream::new(rx).filter_map(move |item| {
        let seq = Arc::clone(&seq);
        match item {
            Ok(ev) => match serde_json::to_string(&ev) {
                Ok(json) => {
                    let id = seq.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                    Some(Ok(Event::default()
                        .id(id.to_string())
                        .event("progress")
                        .data(json)))
                }
                Err(_) => None,
            },
            Err(_) => None,
        }
    });

    let stream = init_stream.chain(updates_stream);
    Sse::new(stream).keep_alive(KeepAlive::default())
}

#[derive(Deserialize)]
struct ReplayRequest {
    rules: Option<RuleSet>,
    data_dir: Option<String>,
    #[serde(default = "default_is_replay")]
    is_replay: bool,
}

fn default_is_replay() -> bool {
    true
}

async fn post_replay(
    State(state): State<Arc<AppState>>,
    body: Option<Json<ReplayRequest>>,
) -> Result<Json<ReplayResponse>, ApiError> {
    let (new_rules, new_dir, is_replay) = match body {
        Some(Json(req)) => (
            req.rules,
            req.data_dir.map(PathBuf::from),
            req.is_replay,
        ),
        None => (None, None, true),
    };

    let baseline_before = *state.baseline.read().await;
    let res = state.execute_run(new_rules, new_dir, is_replay).await?;

    let (baseline_a2_gb, baseline_a3_unplanned) = match baseline_before {
        Some((gb, unp)) => (Some(gb), Some(unp)),
        None => (
            res.answers.baseline_traffic_gb,
            res.answers.baseline_unplanned_incidents,
        ),
    };

    let delta_traffic_gb = baseline_a2_gb
        .map(|b| crate::rules::round_half_up_2(res.answers.a2_total_traffic_gb - b));
    let delta_unplanned =
        baseline_a3_unplanned.map(|b| (res.answers.a3_unplanned_incidents as isize) - (b as isize));

    Ok(Json(ReplayResponse {
        status: "completed".to_string(),
        overview: res.to_overview(),
        diff: ReplayDiff {
            baseline_a2_gb,
            replay_a6_gb: res.answers.a2_total_traffic_gb,
            delta_traffic_gb,
            baseline_a3_unplanned,
            replay_a7_unplanned: res.answers.a3_unplanned_incidents,
            delta_unplanned,
            rule_version: res.rules.version.clone(),
        },
    }))
}
