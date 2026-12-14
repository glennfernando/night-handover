use clap::Parser;
use night_handover_backend::api::build_router;
use night_handover_backend::config::{AppConfig, RuleSet};
use night_handover_backend::state::AppState;
use std::sync::Arc;
use tracing::{error, info};

#[tokio::main]
async fn main() -> Result<(), Box<dyn std::error::Error>> {
    tracing_subscriber::fmt()
        .with_max_level(tracing::Level::INFO)
        .init();

    let cfg = AppConfig::parse();
    let mut rules = RuleSet::default();
    rules.workers = cfg.workers.max(1);
    rules.channel_cap = cfg.channel_cap.max(4);

    // No hardcoded dataset path at runtime: use an isolated runtime upload session directory
    // unless --data-dir was explicitly provided on CLI.
    let active_dir = cfg.data_dir.clone().unwrap_or_else(|| {
        cfg.upload_dir.clone().unwrap_or_else(|| {
            std::env::temp_dir().join(format!("night-handover-session-{}", std::process::id()))
        })
    });

    let state = AppState::new(active_dir.clone(), rules);

    if cfg.cli_only {
        if cfg.data_dir.is_none() {
            return Err("CLI mode requires --data-dir <PATH>".into());
        }
        let res = state.execute_run(None, None, false).await?;
        println!("{}", serde_json::to_string_pretty(&res.to_overview())?);
        return Ok(());
    }

    if cfg.auto_start && cfg.data_dir.is_some() {
        let st = Arc::clone(&state);
        tokio::spawn(async move {
            info!("Auto-starting streaming pipeline on {:?}", st.data_dir.read().await);
            if let Err(e) = st.execute_run(None, None, false).await {
                error!("Initial pipeline run error: {e}");
            }
        });
    } else {
        info!(
            "Runtime upload mode active (session dir: {:?}). Waiting for CSV uploads via web console.",
            active_dir
        );
    }

    let app = build_router(state);
    let listener = tokio::net::TcpListener::bind(&cfg.bind).await?;
    info!("Night Handover Console backend listening on http://{}", cfg.bind);
    axum::serve(listener, app).await?;
    Ok(())
}
