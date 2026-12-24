//! Settings from environment variables.

use std::path::PathBuf;
use std::time::Duration;

#[derive(Debug, Clone)]
pub struct Config {
    pub port: u16,
    /// Built frontend (index.html, wasm, css).
    pub web_dir: PathBuf,
    /// Bundled yt-dlp, FFmpeg and Deno.
    pub tools_dir: PathBuf,
    /// Downloads in progress, the updated engine and caches.
    pub data_dir: PathBuf,
    pub ytdlp: Option<PathBuf>,
    pub cookies: Option<PathBuf>,
    /// When set, starting a download needs this password.
    pub password: Option<String>,
    pub max_active: usize,
    pub max_queued: usize,
    pub max_per_client: usize,
    pub max_playlist_items: u32,
    pub max_file_bytes: u64,
    /// How long finished files wait to be collected.
    pub keep_finished: Duration,
    /// A job nobody is watching for this long is cancelled.
    pub abandon_after: Duration,
    /// Trust `X-Forwarded-For` (behind a hosting provider's proxy).
    pub trust_proxy: bool,
    pub youtube_only: bool,
    pub auto_update: bool,
    pub keepalive_url: Option<String>,
    pub keepalive_every: Duration,
}

fn var(name: &str) -> Option<String> {
    std::env::var(name).ok().map(|v| v.trim().to_string()).filter(|v| !v.is_empty())
}

fn number<T: std::str::FromStr>(name: &str, default: T) -> T {
    var(name).and_then(|v| v.parse().ok()).unwrap_or(default)
}

fn flag(name: &str, default: bool) -> bool {
    var(name).map_or(default, |v| !matches!(v.to_ascii_lowercase().as_str(), "0" | "false" | "no" | "off"))
}

impl Config {
    pub fn from_env() -> Self {
        let exe_dir = std::env::current_exe()
            .ok()
            .and_then(|p| p.parent().map(PathBuf::from))
            .unwrap_or_else(|| PathBuf::from("."));
        let dir = |name: &str, default: PathBuf| var(name).map(PathBuf::from).unwrap_or(default);
        let cookies = var("COOKIES_FILE")
            .map(PathBuf::from)
            .into_iter()
            .chain([
                PathBuf::from("cookies.txt"),
                exe_dir.join("cookies.txt"),
                PathBuf::from("/etc/secrets/cookies.txt"),
            ])
            .find(|p| p.is_file());
        Self {
            port: number("PORT", 3000),
            web_dir: dir("WEB_DIR", exe_dir.join("web")),
            tools_dir: dir("TOOLS_DIR", exe_dir.join("tools")),
            data_dir: dir("DATA_DIR", std::env::temp_dir().join("yt-downloader")),
            ytdlp: var("YTDLP_PATH").map(PathBuf::from),
            cookies,
            password: var("ACCESS_PASSWORD"),
            max_active: number("MAX_ACTIVE_JOBS", 2).max(1),
            max_queued: number("MAX_QUEUED_JOBS", 10),
            max_per_client: number("MAX_JOBS_PER_CLIENT", 3).max(1),
            max_playlist_items: number("MAX_PLAYLIST_ITEMS", 50),
            max_file_bytes: number::<u64>("MAX_FILE_MB", 4096) * 1024 * 1024,
            keep_finished: Duration::from_secs(number::<u64>("JOB_TTL_MINUTES", 30) * 60),
            abandon_after: Duration::from_secs(number("ABANDON_SECONDS", 180)),
            trust_proxy: flag("TRUST_PROXY", var("RENDER").is_some()),
            youtube_only: !flag("ALLOW_ANY_SITE", false),
            auto_update: flag("ENGINE_AUTO_UPDATE", true),
            keepalive_url: var("KEEPALIVE_URL")
                .or_else(|| var("RENDER_EXTERNAL_URL"))
                .map(|u| u.trim_end_matches('/').to_string()),
            keepalive_every: Duration::from_secs(number::<u64>("KEEPALIVE_MINUTES", 13).max(1) * 60),
        }
    }
}
