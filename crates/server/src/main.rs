use std::net::SocketAddr;
use std::sync::Arc;
use std::time::Duration;
use ytdl_server::api::{App, router};
use ytdl_server::config::Config;
use ytdl_server::jobs::{Jobs, toolchain};

/// Keeps the engine current: once at start, then every few hours.
async fn update_engine_forever(config: Arc<Config>) {
    let dest = config.data_dir.join("engine").join(ytdl_core::updater::asset_name());
    loop {
        let path = dest.clone();
        match tokio::task::spawn_blocking(move || ytdl_core::updater::update(&path, false)).await {
            Ok(Ok(Some(version))) => tracing::info!(%version, "download engine updated"),
            Ok(Err(error)) => tracing::warn!(%error, "engine update check failed"),
            _ => {}
        }
        tokio::time::sleep(Duration::from_secs(6 * 3600 + 60)).await;
    }
}

/// Free hosting tiers put an idle service to sleep; a request to ourselves
/// through the public address keeps it awake.
async fn keep_alive_forever(url: String, every: Duration) {
    let target = format!("{url}/healthz");
    loop {
        tokio::time::sleep(every).await;
        let address = target.clone();
        let result = tokio::task::spawn_blocking(move || {
            ureq::get(address).header("User-Agent", "yt-downloader-keepalive").call().map(drop)
        })
        .await;
        if let Ok(Err(error)) = result {
            tracing::warn!(%error, %target, "keep-alive ping failed");
        }
    }
}

async fn shutdown_signal() {
    let interrupt = async {
        let _ = tokio::signal::ctrl_c().await;
    };
    #[cfg(unix)]
    let terminate = async {
        use tokio::signal::unix::{SignalKind, signal};
        match signal(SignalKind::terminate()) {
            Ok(mut s) => {
                s.recv().await;
            }
            Err(_) => std::future::pending().await,
        }
    };
    #[cfg(not(unix))]
    let terminate = std::future::pending::<()>();
    tokio::select! { () = interrupt => {}, () = terminate => {} }
}

#[tokio::main]
async fn main() -> Result<(), Box<dyn std::error::Error>> {
    // `ytdl-server --healthcheck` lets a container check itself without curl.
    let config = Arc::new(Config::from_env());
    if std::env::args().any(|a| a == "--healthcheck") {
        ureq::get(format!("http://127.0.0.1:{}/healthz", config.port)).call()?;
        return Ok(());
    }
    tracing_subscriber::fmt().with_target(false).init();

    let jobs = Jobs::new(config.clone());
    tokio::spawn(jobs.clone().sweep_forever());
    if config.auto_update && config.ytdlp.is_none() {
        tokio::spawn(update_engine_forever(config.clone()));
    }
    if let Some(url) = config.keepalive_url.clone() {
        tokio::spawn(keep_alive_forever(url, config.keepalive_every));
    }

    let tools = toolchain(&config);
    tracing::info!(
        engine = %tools.ytdlp.display(),
        present = tools.engine_present(),
        ffmpeg = tools.ffmpeg.is_some(),
        js = tools.js_runtime.as_ref().map_or("none", |j| j.name()),
        cookies = tools.cookies.is_some(),
        web = %config.web_dir.display(),
        "starting"
    );

    let listener = tokio::net::TcpListener::bind(("0.0.0.0", config.port)).await?;
    tracing::info!("listening on port {}", config.port);
    let app = router(App { config, jobs: jobs.clone() }).into_make_service_with_connect_info::<SocketAddr>();
    let shutdown = async move {
        shutdown_signal().await;
        // Stops running downloads and ends open event streams.
        jobs.cancel_all();
    };
    axum::serve(listener, app).with_graceful_shutdown(shutdown).await?;
    Ok(())
}
