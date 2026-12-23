//! The HTTP API end to end, with this binary standing in for yt-dlp.

use axum::Router;
use axum::body::{Body, to_bytes};
use axum::http::{Request, StatusCode, header};
use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;
use tower::ServiceExt;
use ytdl_core::protocol::{JobCreated, JobState};
use ytdl_server::api::{App, router};
use ytdl_server::config::Config;
use ytdl_server::jobs::Jobs;

fn fake(args: &[String]) {
    let link = args.last().cloned().unwrap_or_default();
    if link.ends_with("v=slow") {
        std::thread::sleep(Duration::from_secs(60));
    }
    let home = args.iter().find_map(|a| a.strip_prefix("home:")).map(PathBuf::from).unwrap();
    for name in ["Ünïcode song-1.mp3", "Second-2.mp3"] {
        let path = home.join(name);
        std::fs::write(&path, name).unwrap();
        println!("@@F|{}", path.display());
        if !args.iter().any(|a| a == "--yes-playlist") {
            break;
        }
    }
}

struct Server {
    router: Router,
    jobs: Arc<Jobs>,
    _dir: tempfile::TempDir,
}

fn server(edit: impl FnOnce(&mut Config)) -> Server {
    let dir = tempfile::tempdir().unwrap();
    let mut config = Config::from_env();
    config.data_dir = dir.path().join("data");
    config.web_dir = dir.path().join("web");
    config.ytdlp = Some(std::env::current_exe().unwrap());
    config.password = None;
    config.cookies = None;
    config.youtube_only = true;
    std::fs::create_dir_all(&config.web_dir).unwrap();
    std::fs::write(config.web_dir.join("index.html"), "<h1>hi</h1>").unwrap();
    edit(&mut config);
    let config = Arc::new(config);
    let jobs = Jobs::new(config.clone());
    Server { router: router(App { config, jobs: jobs.clone() }), jobs, _dir: dir }
}

impl Server {
    async fn call(&self, method: &str, uri: &str, body: Option<&str>) -> (StatusCode, header::HeaderMap, Vec<u8>) {
        let mut request = Request::builder().method(method).uri(uri);
        if body.is_some() {
            request = request.header(header::CONTENT_TYPE, "application/json");
        }
        let request = request.body(body.map_or_else(Body::empty, |b| Body::from(b.to_string()))).unwrap();
        let response = self.router.clone().oneshot(request).await.unwrap();
        let (parts, body) = response.into_parts();
        (parts.status, parts.headers, to_bytes(body, usize::MAX).await.unwrap().to_vec())
    }

    async fn start(&self, body: &str) -> String {
        let (status, _, body) = self.call("POST", "/api/jobs", Some(body)).await;
        assert_eq!(status, StatusCode::CREATED, "{}", String::from_utf8_lossy(&body));
        serde_json::from_slice::<JobCreated>(&body).unwrap().id
    }

    /// Reads the event stream, which closes after the final state.
    async fn finish(&self, id: &str) -> JobState {
        let (status, _, body) = self.call("GET", &format!("/api/jobs/{id}/events"), None).await;
        assert_eq!(status, StatusCode::OK);
        let text = String::from_utf8(body).unwrap();
        let last = text.lines().filter_map(|l| l.strip_prefix("data: ")).next_back().unwrap();
        serde_json::from_str(last).unwrap()
    }
}

const ONE: &str = r#"{"link":"https://youtu.be/x?v=one"}"#;
const SLOW: &str = r#"{"link":"https://www.youtube.com/watch?v=slow"}"#;

async fn serves_the_frontend_with_security_headers() {
    let s = server(|_| {});
    let (status, headers, body) = s.call("GET", "/", None).await;
    assert_eq!((status, body.as_slice()), (StatusCode::OK, b"<h1>hi</h1>".as_slice()));
    assert!(headers[header::CONTENT_SECURITY_POLICY].to_str().unwrap().contains("default-src 'self'"));
    assert_eq!(s.call("GET", "/healthz", None).await.2, b"ok");
    assert_eq!(s.call("GET", "/../Cargo.toml", None).await.0, StatusCode::NOT_FOUND);
}

async fn downloads_one_file_then_deletes_it() {
    let s = server(|_| {});
    let id = s.start(ONE).await;
    let JobState::Done { files, failed } = s.finish(&id).await else { panic!("not done") };
    assert_eq!((files.len(), failed, files[0].name.as_str()), (1, 0, "Ünïcode song-1.mp3"));
    let (status, headers, body) = s.call("GET", &format!("/api/jobs/{id}/files/0"), None).await;
    assert_eq!((status, body), (StatusCode::OK, "Ünïcode song-1.mp3".as_bytes().to_vec()));
    assert_eq!(headers[header::CONTENT_TYPE], "audio/mpeg");
    assert!(headers[header::CONTENT_DISPOSITION].to_str().unwrap().contains("filename*=UTF-8''%C3%9C"));
    assert_eq!(s.call("GET", &format!("/api/jobs/{id}/files/9"), None).await.0, StatusCode::NOT_FOUND);
    assert_eq!(s.call("DELETE", &format!("/api/jobs/{id}"), None).await.0, StatusCode::NO_CONTENT);
    assert_eq!(s.call("GET", &format!("/api/jobs/{id}"), None).await.0, StatusCode::NOT_FOUND);
}

async fn zips_a_playlist() {
    let s = server(|_| {});
    let id = s.start(r#"{"link":"https://youtu.be/x?v=list","playlist":true}"#).await;
    let JobState::Done { files, .. } = s.finish(&id).await else { panic!("not done") };
    assert_eq!(files.len(), 2);
    let (status, _, body) = s.call("GET", &format!("/api/jobs/{id}/zip"), None).await;
    assert_eq!(status, StatusCode::OK);
    let mut zip = zip::ZipArchive::new(std::io::Cursor::new(body)).unwrap();
    assert_eq!(zip.len(), 2);
    let mut text = String::new();
    std::io::Read::read_to_string(&mut zip.by_name("Second-2.mp3").unwrap(), &mut text).unwrap();
    assert_eq!(text, "Second-2.mp3");
}

async fn rejects_bad_requests() {
    let s = server(|_| {});
    for body in [r#"{}"#, r#"{"link":"http://127.0.0.1/"}"#, r#"{"link":"file:///etc/passwd"}"#] {
        assert_eq!(s.call("POST", "/api/jobs", Some(body)).await.0, StatusCode::BAD_REQUEST, "{body}");
    }
}

async fn asks_for_the_password() {
    let s = server(|c| c.password = Some("secret".into()));
    assert_eq!(s.call("POST", "/api/jobs", Some(ONE)).await.0, StatusCode::UNAUTHORIZED);
    let request = Request::post("/api/jobs")
        .header(header::CONTENT_TYPE, "application/json")
        .header("x-access-password", "secret")
        .body(Body::from(ONE))
        .unwrap();
    assert_eq!(s.router.clone().oneshot(request).await.unwrap().status(), StatusCode::CREATED);
}

async fn limits_jobs_and_cancels_them() {
    let s = server(|c| c.max_per_client = 2);
    let first = s.start(SLOW).await;
    let second = s.start(SLOW).await;
    assert_eq!(s.call("POST", "/api/jobs", Some(SLOW)).await.0, StatusCode::TOO_MANY_REQUESTS);
    for id in [first, second] {
        assert_eq!(s.call("DELETE", &format!("/api/jobs/{id}"), None).await.0, StatusCode::NO_CONTENT);
    }
    s.start(SLOW).await;
    s.jobs.cancel_all();
}

async fn cancels_abandoned_jobs() {
    let s = server(|c| c.abandon_after = Duration::from_millis(200));
    let id = s.start(SLOW).await;
    tokio::time::sleep(Duration::from_millis(400)).await;
    s.jobs.sweep();
    assert!(s.jobs.get(&id).is_none());
}

macro_rules! suite {
    ($($test:ident),* $(,)?) => {{
        let runtime = tokio::runtime::Runtime::new().unwrap();
        $(
            runtime.block_on($test());
            println!("test {} ... ok", stringify!($test));
        )*
    }};
}

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    if args.iter().any(|a| a == "--ignore-config") {
        return fake(&args);
    }
    suite!(
        serves_the_frontend_with_security_headers,
        downloads_one_file_then_deletes_it,
        zips_a_playlist,
        rejects_bad_requests,
        asks_for_the_password,
        limits_jobs_and_cancels_them,
        cancels_abandoned_jobs,
    );
}
