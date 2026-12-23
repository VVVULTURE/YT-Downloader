//! User-facing errors, and the reading of yt-dlp's error output.

use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ErrorKind {
    InvalidInput,
    NoResults,
    ResolutionUnavailable,
    /// Private, removed, region locked: no retry can help.
    Unavailable,
    /// DRM, payment or membership: deliberately not worked around.
    Restricted,
    BotCheck,
    Blocked,
    Network,
    Storage,
    ToolMissing,
    Cancelled,
    TimedOut,
    Busy,
    Other,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, thiserror::Error)]
#[error("{message}")]
pub struct Error {
    pub kind: ErrorKind,
    pub message: String,
    /// Raw output from the download engine, for troubleshooting.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub details: String,
}

impl Error {
    pub fn new(kind: ErrorKind, message: impl Into<String>) -> Self {
        Self { kind, message: message.into(), details: String::new() }
    }

    pub fn with_details(mut self, details: impl Into<String>) -> Self {
        self.details = details.into();
        self
    }

    pub fn cancelled() -> Self {
        Self::new(ErrorKind::Cancelled, "Download cancelled.")
    }

    /// Whether trying another YouTube player client could change the outcome.
    pub fn is_retryable(&self) -> bool {
        matches!(self.kind, ErrorKind::BotCheck | ErrorKind::Blocked | ErrorKind::Network | ErrorKind::Other)
    }

    /// Classifies the engine's stderr.
    pub fn from_engine_output(stderr: &str) -> Self {
        use ErrorKind::*;
        let text = stderr.to_ascii_lowercase();
        let has = |needles: &[&str]| needles.iter().any(|n| text.contains(n));
        let (kind, message) = if has(&[
            "drm protected",
            "drm-protected",
            "requires payment",
            "members-only",
            "members only",
            "join this channel",
            "premium members",
        ]) {
            (Restricted, "This content is protected or paid, so it can't be downloaded.")
        } else if has(&[
            "private video",
            "this video is private",
            "has been removed",
            "has been terminated",
            "removed for violating",
            "video unavailable",
            "who has blocked it",
            "not available in your country",
            "inappropriate for some users",
            "confirm your age",
        ]) {
            (
                Unavailable,
                "This video is unavailable: it may be private, removed, age-restricted or blocked in this region.",
            )
        } else if has(&["sign in to confirm", "not a bot"]) {
            (BotCheck, "YouTube is asking to confirm this isn't a bot. Try again later.")
        } else if has(&[
            "no space left",
            "not enough space",
            "permission denied",
            "access is denied",
            "read-only file system",
        ]) {
            (Storage, "The file couldn't be written. Check free space and folder permissions.")
        } else if has(&[
            "http error 403",
            "page needs to be reloaded",
            "only images are available",
            "sabr",
            "requested format is not available",
            "nsig extraction failed",
            "unable to extract",
            "player response",
        ]) {
            (
                Blocked,
                "YouTube blocked this download attempt. Try again in a minute; if it keeps happening the downloader core may need an update.",
            )
        } else if has(&[
            "timed out",
            "temporary failure in name resolution",
            "getaddrinfo failed",
            "connection reset",
            "connection refused",
            "network is unreachable",
            "unable to download webpage",
            "failed to resolve",
        ]) {
            (Network, "Couldn't reach YouTube. Check the internet connection and try again.")
        } else if has(&["unsupported url", "is not a valid url"]) {
            (InvalidInput, "That link isn't supported. Paste a full video URL, or use the search fields.")
        } else if has(&["ffmpeg not found", "ffprobe not found", "ffmpeg is not installed"]) {
            (ToolMissing, "FFmpeg is missing, so the file can't be converted.")
        } else {
            (Other, "The download failed.")
        };
        // The interesting part of the output is its ERROR lines, else its tail.
        let errors: Vec<&str> = stderr.lines().filter(|l| l.starts_with("ERROR")).collect();
        let lines: Vec<&str> = if errors.is_empty() { stderr.lines().collect() } else { errors };
        let tail = lines[lines.len().saturating_sub(6)..].join("\n");
        Self::new(kind, message).with_details(tail)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn classifies_engine_output() {
        for (out, kind, retry) in [
            ("ERROR: [youtube] x: Private video. Sign in", ErrorKind::Unavailable, false),
            ("ERROR: Join this channel to get access", ErrorKind::Restricted, false),
            ("ERROR: Sign in to confirm you're not a bot", ErrorKind::BotCheck, true),
            ("ERROR: unable to download video data: HTTP Error 403: Forbidden", ErrorKind::Blocked, true),
            ("ERROR: [Errno 28] No space left on device", ErrorKind::Storage, false),
            ("something odd", ErrorKind::Other, true),
        ] {
            let e = Error::from_engine_output(out);
            assert_eq!((e.kind, e.is_retryable()), (kind, retry), "{out}");
        }
    }
}
