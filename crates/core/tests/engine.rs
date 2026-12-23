//! Engine behaviour against a scripted stand-in for yt-dlp: this test binary
//! runs itself as the "downloader" when `FAKE_YTDLP` names a scenario.

use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};
use ytdl_core::engine::{CancellationToken, JobOptions, Toolchain, run};
use ytdl_core::protocol::Event;
use ytdl_core::{DownloadRequest, ErrorKind, Mode};

// ── the fake ───────────────────────────────────────────────────

fn value<'a>(args: &'a [String], flag: &str) -> Option<&'a str> {
    args.iter().position(|a| a == flag).and_then(|i| args.get(i + 1)).map(String::as_str)
}

fn home_dir(args: &[String]) -> PathBuf {
    args.iter().find_map(|a| a.strip_prefix("home:")).map(PathBuf::from).expect("home path")
}

fn produce(args: &[String], name: &str) {
    let path = home_dir(args).join(name);
    println!("@@P|downloading|5|10|NA|100|1|NA|NA");
    println!("@@C|started|ExtractAudio");
    std::fs::write(&path, name).unwrap();
    println!("@@F|{}", path.display());
}

fn fail(message: &str) -> ! {
    eprintln!("ERROR: {message}");
    std::process::exit(1);
}

fn fake(scenario: &str, args: &[String]) {
    let probing = args.iter().any(|a| a == "--ignore-no-formats-error");
    let rotated = value(args, "--extractor-args").is_some_and(|v| v.contains("player_client"));
    // Every invocation is logged so tests can count attempts.
    if let Ok(log) = std::env::var("FAKE_LOG") {
        use std::io::Write;
        let mut f = std::fs::OpenOptions::new().create(true).append(true).open(log).unwrap();
        writeln!(f, "{}", args.join(" ")).unwrap();
    }
    match scenario {
        "ok" => produce(args, "Song-abc.mp3"),
        "search" => {
            if args.iter().any(|a| a == "--flat-playlist") {
                println!(
                    r#"{{"entries":[{{"id":"liveid","title":"Adele - Hello (Live)","channel":"Adele"}},{{"id":"goodid","title":"Adele - Hello (Official Music Video)","channel":"AdeleVEVO"}}]}}"#
                );
            } else {
                assert!(args.last().unwrap().ends_with("v=goodid"), "{args:?}");
                produce(args, "Hello-goodid.mp3");
            }
        }
        "blocked-then-ok" => {
            if rotated {
                produce(args, "Song-abc.mp3");
            } else {
                fail("unable to download video data: HTTP Error 403: Forbidden");
            }
        }
        "private" => fail("[youtube] abc: Private video"),
        "heights" => {
            if probing {
                println!(r#"{{"formats":[{{"height":720,"vcodec":"avc1"}},{{"height":1080,"vcodec":"vp9"}}]}}"#);
            } else {
                assert!(value(args, "--load-info-json").is_some(), "probe result not reused: {args:?}");
                produce(args, "Clip-abc.mp4");
            }
        }
        "list-link" => {
            if probing {
                println!(r#"{{"_type":"playlist","entries":[]}}"#);
            } else {
                produce(args, "First-abc.mp4");
            }
        }
        "playlist-partial" => {
            // The download archive means only the first pass produces files.
            let archive = PathBuf::from(value(args, "--download-archive").expect("archive"));
            if !archive.exists() {
                std::fs::write(&archive, "done").unwrap();
                produce(args, "One-1.mp3");
                produce(args, "Two-2.mp3");
            }
            fail("[youtube] zzz: Video unavailable");
        }
        "hang" => {
            // A grandchild, as FFmpeg would be: cancelling must kill it too.
            let marker = std::env::var("FAKE_MARKER").unwrap();
            let mut child = std::process::Command::new(std::env::current_exe().unwrap())
                .env("FAKE_YTDLP", "grandchild")
                .env("FAKE_MARKER", marker)
                .spawn()
                .unwrap();
            println!("@@P|downloading|1|10|NA|NA|NA|NA|NA");
            child.wait().unwrap();
        }
        "grandchild" => {
            std::thread::sleep(Duration::from_secs(3));
            std::fs::write(std::env::var("FAKE_MARKER").unwrap(), "survived").unwrap();
        }
        other => panic!("unknown scenario {other}"),
    }
}

// ── the tests ──────────────────────────────────────────────────

struct Fixture {
    dir: tempfile::TempDir,
    tools: Toolchain,
    options: JobOptions,
}

impl Fixture {
    fn new(scenario: &str) -> Self {
        let dir = tempfile::tempdir().unwrap();
        let log = dir.path().join("calls.log").display().to_string();
        let marker = dir.path().join("marker").display().to_string();
        let tools = Toolchain {
            ytdlp: std::env::current_exe().unwrap(),
            env: vec![("FAKE_YTDLP".into(), scenario.into()), ("FAKE_LOG".into(), log), ("FAKE_MARKER".into(), marker)],
            ..Toolchain::default()
        };
        let options = JobOptions::new(dir.path().join("out"), dir.path().join("tmp"));
        Self { dir, tools, options }
    }

    fn calls(&self) -> usize {
        std::fs::read_to_string(self.dir.path().join("calls.log")).map_or(0, |s| s.lines().count())
    }

    fn scratch_is_empty(&self) -> bool {
        std::fs::read_dir(&self.options.temp_dir).map_or(true, |mut d| d.next().is_none())
    }
}

fn link() -> DownloadRequest {
    DownloadRequest { link: "https://www.youtube.com/watch?v=abc".into(), ..Default::default() }
}

fn names(files: &[PathBuf]) -> Vec<String> {
    files.iter().map(|p: &PathBuf| Path::new(p).file_name().unwrap().to_string_lossy().into_owned()).collect()
}

async fn downloads_a_file_and_cleans_up() {
    let f = Fixture::new("ok");
    let mut events = Vec::new();
    let out = run(&f.tools, link(), &f.options, &CancellationToken::new(), |e| events.push(e)).await.unwrap();
    assert_eq!(names(&out.files), ["Song-abc.mp3"]);
    assert!(events.contains(&Event::Converting));
    assert!(events.iter().any(|e| e.fraction() == Some(0.5)));
    assert!(f.scratch_is_empty());
}

async fn searches_then_downloads_the_official_video() {
    let f = Fixture::new("search");
    let request = DownloadRequest { name: "Adele".into(), title: "Hello".into(), ..Default::default() };
    let out = run(&f.tools, request, &f.options, &CancellationToken::new(), |_| {}).await.unwrap();
    assert_eq!(names(&out.files), ["Hello-goodid.mp3"]);
}

async fn rotates_clients_after_a_block() {
    let f = Fixture::new("blocked-then-ok");
    let out = run(&f.tools, link(), &f.options, &CancellationToken::new(), |_| {}).await.unwrap();
    assert_eq!((out.files.len(), out.failed, f.calls()), (1, 0, 2));
}

async fn does_not_retry_a_private_video() {
    let f = Fixture::new("private");
    let e = run(&f.tools, link(), &f.options, &CancellationToken::new(), |_| {}).await.unwrap_err();
    assert_eq!((e.kind, f.calls()), (ErrorKind::Unavailable, 1));
    assert!(e.details.contains("Private video"));
    assert!(f.scratch_is_empty());
}

async fn reports_an_unavailable_resolution_without_downloading() {
    let f = Fixture::new("heights");
    let request = DownloadRequest { mode: Mode::Video, max_height: Some(480), ..link() };
    let e = run(&f.tools, request, &f.options, &CancellationToken::new(), |_| {}).await.unwrap_err();
    assert_eq!((e.kind, f.calls()), (ErrorKind::ResolutionUnavailable, 1));
    assert!(e.message.contains("720p"), "{}", e.message);
}

async fn reuses_the_probe_for_the_download() {
    let f = Fixture::new("heights");
    let request = DownloadRequest { mode: Mode::Video, ..link() };
    let out = run(&f.tools, request, &f.options, &CancellationToken::new(), |_| {}).await.unwrap();
    assert_eq!((names(&out.files), f.calls()), (vec!["Clip-abc.mp4".to_string()], 2));
}

async fn a_list_link_is_probed_only_once() {
    let f = Fixture::new("list-link");
    let request = DownloadRequest { mode: Mode::Video, ..link() };
    let out = run(&f.tools, request, &f.options, &CancellationToken::new(), |_| {}).await.unwrap();
    assert_eq!((out.files.len(), f.calls()), (1, 2));
}

async fn keeps_the_good_entries_of_a_playlist() {
    let f = Fixture::new("playlist-partial");
    let request = DownloadRequest { playlist: true, ..link() };
    let out = run(&f.tools, request, &f.options, &CancellationToken::new(), |_| {}).await.unwrap();
    assert_eq!((out.files.len(), out.failed, f.calls()), (2, 1, 3));
}

async fn cancel_kills_the_whole_process_tree() {
    let f = Fixture::new("hang");
    let cancel = CancellationToken::new();
    let trigger = cancel.clone();
    let start = Instant::now();
    let e = run(&f.tools, link(), &f.options, &cancel, |_| trigger.cancel()).await.unwrap_err();
    assert_eq!(e.kind, ErrorKind::Cancelled);
    assert!(start.elapsed() < Duration::from_secs(3), "cancel was slow");
    tokio::time::sleep(Duration::from_secs(4)).await;
    assert!(!f.dir.path().join("marker").exists(), "grandchild survived cancellation");
    assert!(f.scratch_is_empty());
}

async fn rejects_foreign_links_when_youtube_only() {
    let mut f = Fixture::new("ok");
    f.options.youtube_only = true;
    let request = DownloadRequest { link: "http://169.254.169.254/latest".into(), ..Default::default() };
    let e = run(&f.tools, request, &f.options, &CancellationToken::new(), |_| {}).await.unwrap_err();
    assert_eq!((e.kind, f.calls()), (ErrorKind::InvalidInput, 0));
}

async fn missing_engine_is_reported() {
    let mut f = Fixture::new("ok");
    f.tools.ytdlp = f.dir.path().join("nope");
    let e = run(&f.tools, link(), &f.options, &CancellationToken::new(), |_| {}).await.unwrap_err();
    assert_eq!(e.kind, ErrorKind::ToolMissing);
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
    if let Ok(scenario) = std::env::var("FAKE_YTDLP") {
        let args: Vec<String> = std::env::args().skip(1).collect();
        return fake(&scenario, &args);
    }
    suite!(
        downloads_a_file_and_cleans_up,
        searches_then_downloads_the_official_video,
        rotates_clients_after_a_block,
        does_not_retry_a_private_video,
        reports_an_unavailable_resolution_without_downloading,
        reuses_the_probe_for_the_download,
        a_list_link_is_probed_only_once,
        keeps_the_good_entries_of_a_playlist,
        cancel_kills_the_whole_process_tree,
        rejects_foreign_links_when_youtube_only,
        missing_engine_is_reported,
    );
}
