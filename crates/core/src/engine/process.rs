//! Child processes that die, with everything they started, when cancelled.

use super::Toolchain;
use crate::{Error, ErrorKind};
use process_wrap::tokio::{ChildWrapper, CommandWrap, KillOnDrop};
use std::process::Stdio;
use std::time::Duration;
use tokio::io::{AsyncBufReadExt, AsyncRead, AsyncReadExt, BufReader};
use tokio::sync::mpsc;
use tokio_util::sync::CancellationToken;

/// No output at all for this long means the engine is hung. Long because a
/// conversion prints nothing while FFmpeg works.
const STALL_LIMIT: Duration = Duration::from_secs(20 * 60);
/// Kept stderr is bounded so a noisy run can't grow memory.
const STDERR_LIMIT: usize = 16 * 1024;

pub(super) struct Finished {
    pub success: bool,
    pub stderr: String,
}

fn spawn(tools: &Toolchain, args: &[String]) -> Result<Box<dyn ChildWrapper>, Error> {
    let mut command = CommandWrap::with_new(&tools.ytdlp, |c| {
        c.args(&tools.ytdlp_prefix)
            .args(args)
            .envs(tools.env.iter().map(|(k, v)| (k, v)))
            .env("PYTHONIOENCODING", "utf-8")
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
    });
    command.wrap(KillOnDrop);
    #[cfg(unix)]
    command.wrap(process_wrap::tokio::ProcessGroup::leader());
    #[cfg(windows)]
    {
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        command.wrap(process_wrap::tokio::CreationFlags(CREATE_NO_WINDOW));
        command.wrap(process_wrap::tokio::JobObject);
    }
    command.spawn().map_err(|e| {
        Error::new(ErrorKind::ToolMissing, "The download engine (yt-dlp) couldn't be started.")
            .with_details(format!("{}: {e}", tools.ytdlp.display()))
    })
}

/// Lines of `stream`, tolerating invalid UTF-8.
async fn forward_lines(stream: impl AsyncRead + Unpin, tx: mpsc::Sender<String>) {
    let mut reader = BufReader::new(stream);
    let mut buf = Vec::new();
    while let Ok(n) = reader.read_until(b'\n', &mut buf).await {
        if n == 0 {
            break;
        }
        let line = String::from_utf8_lossy(&buf).trim_end().to_string();
        buf.clear();
        if tx.send(line).await.is_err() {
            break;
        }
    }
}

async fn tail(mut stream: impl AsyncRead + Unpin) -> String {
    let mut kept = Vec::new();
    let mut chunk = [0u8; 4096];
    while let Ok(n) = stream.read(&mut chunk).await {
        if n == 0 {
            break;
        }
        kept.extend_from_slice(&chunk[..n]);
        if kept.len() > 2 * STDERR_LIMIT {
            kept.drain(..kept.len() - STDERR_LIMIT);
        }
    }
    String::from_utf8_lossy(&kept).into_owned()
}

/// Runs yt-dlp, handing each stdout line to `on_line`.
pub(super) async fn run_lines(
    tools: &Toolchain,
    args: &[String],
    cancel: &CancellationToken,
    mut on_line: impl FnMut(&str),
) -> Result<Finished, Error> {
    if cancel.is_cancelled() {
        return Err(Error::cancelled());
    }
    let mut child = spawn(tools, args)?;
    let stdout = child.stdout().take().expect("stdout is piped");
    let stderr = child.stderr().take().expect("stderr is piped");
    let (tx, mut rx) = mpsc::channel(64);
    let reader = tokio::spawn(forward_lines(stdout, tx));
    let errors = tokio::spawn(tail(stderr));

    let stopped = loop {
        tokio::select! {
            biased;
            () = cancel.cancelled() => break Some(Error::cancelled()),
            line = tokio::time::timeout(STALL_LIMIT, rx.recv()) => match line {
                Ok(Some(line)) => on_line(&line),
                Ok(None) => break None,
                Err(_) => break Some(Error::new(ErrorKind::TimedOut, "The download stopped responding.")),
            },
        }
    };
    let status = match stopped {
        Some(error) => {
            // Kills the whole tree: yt-dlp, FFmpeg and the JS runtime.
            let _ = child.start_kill();
            let _ = child.wait().await;
            reader.abort();
            errors.abort();
            return Err(error);
        }
        None => tokio::select! {
            () = cancel.cancelled() => {
                let _ = child.start_kill();
                let _ = child.wait().await;
                return Err(Error::cancelled());
            }
            status = child.wait() => status,
        },
    };
    let status =
        status.map_err(|e| Error::new(ErrorKind::Other, "The download engine crashed.").with_details(e.to_string()))?;
    Ok(Finished { success: status.success(), stderr: errors.await.unwrap_or_default() })
}
