//! Real downloads from YouTube. Ignored by default:
//! `YTDL_TOOLS_DIR=<folder with yt-dlp, ffmpeg, deno> cargo test -p ytdl-core
//! --features engine --test live -- --ignored --nocapture`
//! The clips are Blender Foundation films (Creative Commons).

#![cfg(feature = "engine")]

use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};
use ytdl_core::engine::{CancellationToken, JobOptions, Outcome, Toolchain, run};
use ytdl_core::{DownloadRequest, Error, ErrorKind, Mode};

/// Big Buck Bunny.
const VIDEO: &str = "https://www.youtube.com/watch?v=aqz-KE-bpKQ";

fn tools() -> Toolchain {
    let dir = std::env::var_os("YTDL_TOOLS_DIR").expect("set YTDL_TOOLS_DIR");
    Toolchain::from_dir(Path::new(&dir))
}

async fn get(request: DownloadRequest, dir: &Path) -> Result<Outcome, Error> {
    let options = JobOptions::new(dir.join("out"), dir.join("tmp"));
    let start = Instant::now();
    let mut last = String::new();
    let result = run(&tools(), request, &options, &CancellationToken::new(), |e| {
        if e.fraction().is_none() {
            last = e.describe();
            println!("  {last}");
        }
    })
    .await;
    println!("  took {:.1?}", start.elapsed());
    if let Ok(o) = &result {
        for f in &o.files {
            println!("  {} ({} bytes)", f.display(), std::fs::metadata(f).unwrap().len());
        }
    }
    result
}

fn probe(file: &Path) -> String {
    let dir = PathBuf::from(std::env::var_os("YTDL_TOOLS_DIR").unwrap());
    let out = std::process::Command::new(dir.join("ffprobe"))
        .args(["-v", "error", "-show_entries", "stream=codec_name,height,bit_rate", "-of", "compact"])
        .arg(file)
        .output()
        .unwrap();
    let text = String::from_utf8_lossy(&out.stdout).into_owned();
    println!("  {}", text.replace('\n', " "));
    text
}

fn link() -> DownloadRequest {
    DownloadRequest { link: VIDEO.into(), ..Default::default() }
}

#[tokio::test]
#[ignore]
async fn mp3_at_chosen_bitrate_and_again_when_it_exists() {
    let dir = tempfile::tempdir().unwrap();
    let request = DownloadRequest { audio_kbps: 128, ..link() };
    let first = get(request.clone(), dir.path()).await.unwrap();
    assert_eq!(first.files.len(), 1);
    assert!(probe(&first.files[0]).contains("codec_name=mp3|bit_rate=128000"));
    let again = get(request, dir.path()).await.unwrap();
    assert_eq!(again.files, first.files);
}

#[tokio::test]
#[ignore]
async fn mp4_under_a_resolution_ceiling() {
    let dir = tempfile::tempdir().unwrap();
    let request = DownloadRequest { mode: Mode::Video, max_height: Some(360), ..link() };
    let out = get(request, dir.path()).await.unwrap();
    let info = probe(&out.files[0]);
    assert!(out.files[0].extension().unwrap() == "mp4" && info.contains("height=360"), "{info}");
}

#[tokio::test]
#[ignore]
async fn search_picks_an_official_video() {
    let dir = tempfile::tempdir().unwrap();
    let request =
        DownloadRequest { name: "Rick Astley".into(), title: "Never Gonna Give You Up".into(), ..Default::default() };
    let out = get(request, dir.path()).await.unwrap();
    let name = out.files[0].file_name().unwrap().to_string_lossy().to_lowercase();
    assert!(name.contains("never gonna give you up") && !name.contains("live"), "{name}");
}

#[tokio::test]
#[ignore]
async fn cancel_stops_a_real_download_and_leaves_nothing() {
    let dir = tempfile::tempdir().unwrap();
    let options = JobOptions::new(dir.path().join("out"), dir.path().join("tmp"));
    let cancel = CancellationToken::new();
    let trigger = cancel.clone();
    let e = run(&tools(), DownloadRequest { mode: Mode::Video, max_height: None, ..link() }, &options, &cancel, |e| {
        if e.fraction().is_some() {
            trigger.cancel();
        }
    })
    .await
    .unwrap_err();
    assert_eq!(e.kind, ErrorKind::Cancelled);
    tokio::time::sleep(Duration::from_secs(2)).await;
    // The scratch folder could only be removed because no process holds it.
    assert_eq!(std::fs::read_dir(&options.temp_dir).unwrap().count(), 0);
    assert_eq!(std::fs::read_dir(&options.out_dir).unwrap().count(), 0);
}
