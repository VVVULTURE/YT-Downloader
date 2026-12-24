//! Proves that the bundled tools actually work where they are installed. Used
//! by the apps' self-check mode and by CI against the built packages.

use super::{CancellationToken, JobOptions, JsRuntime, Toolchain, run};
use crate::DownloadRequest;
use std::path::Path;
use tokio::process::Command;

async fn output(mut command: Command) -> Result<String, String> {
    #[cfg(windows)]
    command.creation_flags(0x0800_0000); // no console window
    let out = command.output().await.map_err(|e| e.to_string())?;
    if !out.status.success() {
        return Err(format!("{}: {}", out.status, String::from_utf8_lossy(&out.stderr).trim()));
    }
    let text = String::from_utf8_lossy(&out.stdout);
    Ok(text.lines().next().unwrap_or("").to_string())
}

fn command(program: &Path, tools: &Toolchain) -> Command {
    let mut c = Command::new(program);
    c.envs(tools.env.iter().map(|(k, v)| (k, v)));
    c
}

/// A 16-bit mono WAV file holding half a second of a 440 Hz tone.
fn tone() -> Vec<u8> {
    const RATE: u32 = 22_050;
    let samples = RATE / 2;
    let mut wav = Vec::with_capacity(44 + samples as usize * 2);
    wav.extend(b"RIFF");
    wav.extend((36 + samples * 2).to_le_bytes());
    wav.extend(b"WAVEfmt ");
    for field in [16u32, 0x0001_0001, RATE, RATE * 2, 0x0010_0002] {
        wav.extend(field.to_le_bytes());
    }
    wav.extend(b"data");
    wav.extend((samples * 2).to_le_bytes());
    for i in 0..samples {
        let angle = i as f32 * 440.0 * std::f32::consts::TAU / RATE as f32;
        wav.extend(((angle.sin() * 12_000.0) as i16).to_le_bytes());
    }
    wav
}

/// Starts every tool, converts a generated sound to MP3 and AAC, and, when a
/// direct media `url` is given, downloads and converts it through the engine.
pub async fn self_check(tools: &Toolchain, work: &Path, url: Option<&str>) -> Result<String, String> {
    let mut report = Vec::new();
    std::fs::create_dir_all(work).map_err(|e| e.to_string())?;

    let mut engine = command(&tools.ytdlp, tools);
    engine.args(&tools.ytdlp_prefix).arg("--version");
    report.push(format!("yt-dlp {}", output(engine).await.map_err(|e| format!("yt-dlp: {e}"))?));

    let js = tools.js_runtime.as_ref().ok_or("no JavaScript runtime")?;
    let (path, args): (&Path, &[&str]) = match js {
        JsRuntime::Deno(p) => (p, &["eval", "console.log(6*7)"]),
        JsRuntime::QuickJs(p) => (p, &["-e", "console.log(6*7)"]),
    };
    let mut run_js = command(path, tools);
    run_js.args(args);
    let answer = output(run_js).await.map_err(|e| format!("{}: {e}", js.name()))?;
    if answer != "42" {
        return Err(format!("{} answered {answer:?}", js.name()));
    }
    report.push(format!("{} ok", js.name()));

    let ffmpeg = tools.ffmpeg.clone().unwrap_or_else(|| "ffmpeg".into());
    let input = work.join("tone.wav");
    std::fs::write(&input, tone()).map_err(|e| e.to_string())?;
    for (file, codec) in [("tone.mp3", "libmp3lame"), ("tone.m4a", "aac")] {
        let out = work.join(file);
        let mut convert = command(&ffmpeg, tools);
        convert.args(["-v", "error", "-y", "-i"]).arg(&input).args(["-c:a", codec]).arg(&out);
        output(convert).await.map_err(|e| format!("ffmpeg {codec}: {e}"))?;
        if std::fs::metadata(&out).map_or(0, |m| m.len()) < 1000 {
            return Err(format!("ffmpeg wrote no {file}"));
        }
    }
    report.push("ffmpeg mp3+aac ok".into());

    if let Some(url) = url {
        let request = DownloadRequest { link: url.into(), audio_kbps: 128, ..Default::default() };
        let options = JobOptions::new(work.join("out"), work.join("tmp"));
        let outcome = run(tools, request, &options, &CancellationToken::new(), |_| {})
            .await
            .map_err(|e| format!("download: {} {}", e.message, e.details))?;
        let file = outcome.files.first().ok_or("download produced nothing")?;
        if file.extension().is_none_or(|e| e != "mp3") {
            return Err(format!("expected an MP3, got {}", file.display()));
        }
        report.push("download+convert ok".into());
    }
    Ok(report.join("; "))
}
