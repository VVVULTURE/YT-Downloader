//! HTTP routes.

use crate::config::Config;
use crate::jobs::{Job, Jobs, toolchain};
use axum::body::Body;
use axum::extract::{ConnectInfo, Path, Query, State};
use axum::http::{HeaderMap, HeaderName, HeaderValue, StatusCode, header};
use axum::response::sse::{Event as SseEvent, KeepAlive, Sse};
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post};
use axum::{Extension, Json, Router};
use futures_util::StreamExt;
use std::collections::HashMap;
use std::io::Write;
use std::net::SocketAddr;
use std::path::PathBuf;
use std::sync::Arc;
use tokio_stream::wrappers::ReceiverStream;
use tokio_util::io::ReaderStream;
use tower_http::compression::CompressionLayer;
use tower_http::compression::predicate::{NotForContentType, Predicate, SizeAbove};
use tower_http::services::ServeDir;
use tower_http::set_header::SetResponseHeaderLayer;
use ytdl_core::engine::CancellationToken;
use ytdl_core::protocol::{Health, JobCreated, JobState};
use ytdl_core::{DownloadRequest, Error, ErrorKind};

#[derive(Clone)]
pub struct App {
    pub config: Arc<Config>,
    pub jobs: Arc<Jobs>,
}

struct Failure(Error);

impl IntoResponse for Failure {
    fn into_response(self) -> Response {
        let status = match self.0.kind {
            ErrorKind::InvalidInput => StatusCode::BAD_REQUEST,
            ErrorKind::Restricted => StatusCode::UNAUTHORIZED,
            ErrorKind::NoResults => StatusCode::NOT_FOUND,
            ErrorKind::Busy => StatusCode::TOO_MANY_REQUESTS,
            _ => StatusCode::INTERNAL_SERVER_ERROR,
        };
        (status, Json(self.0)).into_response()
    }
}

fn not_found() -> Response {
    (StatusCode::NOT_FOUND, Json(Error::new(ErrorKind::NoResults, "That download has expired. Please start it again.")))
        .into_response()
}

/// Compares without leaking, through timing, how much of the password matched.
fn same_secret(a: &str, b: &str) -> bool {
    a.len() == b.len() && a.bytes().zip(b.bytes()).fold(0, |d, (x, y)| d | (x ^ y)) == 0
}

fn client_address(config: &Config, headers: &HeaderMap, peer: Option<SocketAddr>) -> String {
    let forwarded = config
        .trust_proxy
        .then(|| headers.get("x-forwarded-for")?.to_str().ok()?.rsplit(',').next().map(|s| s.trim().to_string()))
        .flatten();
    forwarded.or_else(|| peer.map(|p| p.ip().to_string())).unwrap_or_default()
}

async fn create(
    State(app): State<App>,
    peer: Option<Extension<ConnectInfo<SocketAddr>>>,
    headers: HeaderMap,
    Json(request): Json<DownloadRequest>,
) -> Result<impl IntoResponse, Failure> {
    if let Some(password) = &app.config.password {
        let given = headers.get("x-access-password").and_then(|v| v.to_str().ok()).unwrap_or("");
        if !same_secret(given, password) {
            return Err(Failure(Error::new(ErrorKind::Restricted, "Wrong or missing access password.")));
        }
    }
    let request = request.normalized();
    // Reject what can't work before it takes a place in the queue.
    if request.link.is_empty() && request.name.is_empty() && request.title.is_empty() {
        return Err(Failure(Error::new(ErrorKind::InvalidInput, "Please provide a URL or search terms.")));
    }
    if !request.link.is_empty() {
        ytdl_core::input::parse_link(&request.link, app.config.youtube_only).map_err(Failure)?;
    }
    let client = client_address(&app.config, &headers, peer.map(|p| p.0.0));
    let id = app.jobs.start(request, client).map_err(Failure)?;
    Ok((StatusCode::CREATED, Json(JobCreated { id })))
}

async fn status(State(app): State<App>, Path(id): Path<String>) -> Response {
    app.jobs.get(&id).map_or_else(not_found, |job| Json(job.state()).into_response())
}

async fn events(State(app): State<App>, Path(id): Path<String>) -> Response {
    let Some(job) = app.jobs.get(&id) else { return not_found() };
    // The stream holds a receiver, which is what marks the job as watched. It
    // ends right after the final state.
    let stream = futures_util::stream::unfold(Some((job.subscribe(), true)), async |next| {
        let (mut updates, first) = next?;
        if !first {
            updates.changed().await.ok()?;
        }
        let state: JobState = updates.borrow_and_update().clone();
        let next = (!state.is_final()).then_some((updates, false));
        Some((SseEvent::default().json_data(&state), next))
    });
    Sse::new(stream).keep_alive(KeepAlive::default()).into_response()
}

async fn delete(State(app): State<App>, Path(id): Path<String>) -> StatusCode {
    if app.jobs.remove(&id) { StatusCode::NO_CONTENT } else { StatusCode::NOT_FOUND }
}

fn percent_encode(s: &str) -> String {
    s.bytes()
        .map(|b| {
            if b.is_ascii_alphanumeric() || b"-._~".contains(&b) {
                char::from(b).to_string()
            } else {
                format!("%{b:02X}")
            }
        })
        .collect()
}

fn attachment(name: &str) -> String {
    let ascii: String = name
        .chars()
        .map(|c| if c == ' ' || (c.is_ascii_graphic() && c != '"' && c != '\\') { c } else { '_' })
        .collect();
    format!("attachment; filename=\"{ascii}\"; filename*=UTF-8''{}", percent_encode(name))
}

fn finished_files(job: &Arc<Job>) -> Option<Vec<PathBuf>> {
    matches!(job.state(), JobState::Done { .. }).then(|| job.files())
}

async fn file(State(app): State<App>, Path((id, index)): Path<(String, usize)>) -> Response {
    let Some(job) = app.jobs.get(&id) else { return not_found() };
    let Some(path) = finished_files(&job).and_then(|f| f.get(index).cloned()) else { return not_found() };
    let Ok(open) = tokio::fs::File::open(&path).await else { return not_found() };
    let Ok(length) = open.metadata().await.map(|m| m.len()) else { return not_found() };
    let name = path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
    let mime = match path.extension().and_then(|e| e.to_str()) {
        Some("mp3") => "audio/mpeg",
        Some("mp4") => "video/mp4",
        _ => "application/octet-stream",
    };
    // Holding the job keeps its files until the response has been sent.
    let stream = ReaderStream::with_capacity(open, 128 * 1024).map(move |chunk| {
        job.touch();
        chunk
    });
    let headers = [
        (header::CONTENT_TYPE, mime.to_string()),
        (header::CONTENT_LENGTH, length.to_string()),
        (header::CONTENT_DISPOSITION, attachment(&name)),
    ];
    (headers, Body::from_stream(stream)).into_response()
}

/// Feeds a blocking writer into an async response body, in bounded chunks.
struct ChannelWriter(tokio::sync::mpsc::Sender<std::io::Result<Vec<u8>>>);

impl Write for ChannelWriter {
    fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
        self.0.blocking_send(Ok(buf.to_vec())).map_err(|_| std::io::ErrorKind::BrokenPipe)?;
        Ok(buf.len())
    }
    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

/// Media is already compressed, so entries are stored: no CPU and no extra disk.
fn write_zip(out: impl Write, files: &[PathBuf]) -> std::io::Result<()> {
    let mut zip = zip::ZipWriter::new_stream(out);
    let options =
        zip::write::SimpleFileOptions::default().compression_method(zip::CompressionMethod::Stored).large_file(true);
    let mut buffer = vec![0; 128 * 1024];
    for path in files {
        let name = path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
        zip.start_file(name, options)?;
        let mut file = std::fs::File::open(path)?;
        loop {
            let n = std::io::Read::read(&mut file, &mut buffer)?;
            if n == 0 {
                break;
            }
            zip.write_all(&buffer[..n])?;
        }
    }
    zip.finish()?.flush()
}

async fn archive(State(app): State<App>, Path(id): Path<String>) -> Response {
    let Some(job) = app.jobs.get(&id) else { return not_found() };
    let Some(files) = finished_files(&job).filter(|f| !f.is_empty()) else { return not_found() };
    let (tx, rx) = tokio::sync::mpsc::channel(4);
    tokio::task::spawn_blocking(move || {
        let out = std::io::BufWriter::with_capacity(128 * 1024, ChannelWriter(tx.clone()));
        if let Err(e) = write_zip(out, &files) {
            // Ends the body with an error so a short archive isn't taken as whole.
            let _ = tx.blocking_send(Err(e));
        }
        drop(job);
    });
    let headers = [
        (header::CONTENT_TYPE, "application/zip".to_string()),
        (header::CONTENT_DISPOSITION, attachment("YT-Downloader playlist.zip")),
    ];
    (headers, Body::from_stream(ReceiverStream::new(rx))).into_response()
}

async fn health(State(app): State<App>, Query(query): Query<HashMap<String, String>>) -> Json<Health> {
    let config = app.config.clone();
    let tools = toolchain(&config);
    let engine = tokio::process::Command::new(&tools.ytdlp).arg("--version").output().await.ok();
    let engine = engine.filter(|o| o.status.success()).map(|o| String::from_utf8_lossy(&o.stdout).trim().to_string());
    let ffmpeg = tools.ffmpeg.clone().unwrap_or_else(|| "ffmpeg".into());
    let ffmpeg = tokio::process::Command::new(ffmpeg).arg("-version").output().await.is_ok_and(|o| o.status.success());
    // A live extraction costs real work, so it needs the password if one is set.
    let probe = if query.get("probe").is_some_and(|v| v == "1" || v == "true") && config.password.is_none() {
        let test = "https://www.youtube.com/watch?v=aqz-KE-bpKQ"; // Big Buck Bunny
        Some(ytdl_core::engine::probe_heights(&tools, test, &CancellationToken::new()).await)
    } else {
        None
    };
    Json(Health {
        version: env!("CARGO_PKG_VERSION").into(),
        ready: engine.is_some(),
        engine,
        ffmpeg,
        js_runtime: tools.js_runtime.as_ref().map(|j| j.name().into()),
        cookies: tools.cookies.is_some(),
        password_required: config.password.is_some(),
        probe,
    })
}

fn set(name: HeaderName, value: &'static str) -> SetResponseHeaderLayer<HeaderValue> {
    SetResponseHeaderLayer::if_not_present(name, HeaderValue::from_static(value))
}

pub fn router(app: App) -> Router {
    let static_files = ServeDir::new(&app.config.web_dir).precompressed_gzip();
    let compress = SizeAbove::new(1024)
        .and(NotForContentType::new("audio/"))
        .and(NotForContentType::new("video/"))
        .and(NotForContentType::new("application/zip"))
        .and(NotForContentType::SSE);
    Router::new()
        .route("/healthz", get(async || "ok"))
        .route("/api/health", get(health))
        .route("/api/jobs", post(create))
        .route("/api/jobs/{id}", get(status).delete(delete))
        .route("/api/jobs/{id}/events", get(events))
        .route("/api/jobs/{id}/files/{index}", get(file))
        .route("/api/jobs/{id}/zip", get(archive))
        .fallback_service(static_files)
        .layer(CompressionLayer::new().compress_when(compress))
        .layer(set(
            header::CONTENT_SECURITY_POLICY,
            "default-src 'self'; script-src 'self' 'wasm-unsafe-eval'; frame-ancestors 'none'; base-uri 'none'",
        ))
        .layer(set(header::X_CONTENT_TYPE_OPTIONS, "nosniff"))
        .layer(set(header::REFERRER_POLICY, "no-referrer"))
        .layer(set(header::CACHE_CONTROL, "no-cache"))
        .with_state(app)
}
