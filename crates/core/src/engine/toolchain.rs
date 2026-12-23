use std::path::{Path, PathBuf};

/// The JavaScript runtime yt-dlp uses to solve YouTube's player challenges.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum JsRuntime {
    Deno(PathBuf),
    QuickJs(PathBuf),
}

impl JsRuntime {
    pub(crate) fn argument(&self) -> String {
        match self {
            JsRuntime::Deno(p) => format!("deno:{}", p.display()),
            JsRuntime::QuickJs(p) => format!("quickjs:{}", p.display()),
        }
    }

    pub fn name(&self) -> &'static str {
        match self {
            JsRuntime::Deno(_) => "deno",
            JsRuntime::QuickJs(_) => "quickjs",
        }
    }
}

/// Where the external programs live. Each platform fills this in; nothing else
/// in the core knows where they come from.
#[derive(Debug, Clone, Default)]
pub struct Toolchain {
    /// yt-dlp itself, or a Python launcher (Android).
    pub ytdlp: PathBuf,
    /// Arguments before yt-dlp's own, e.g. the zipapp for the launcher.
    pub ytdlp_prefix: Vec<String>,
    /// FFmpeg binary or its folder; `None` uses the one on `PATH`.
    pub ffmpeg: Option<PathBuf>,
    pub js_runtime: Option<JsRuntime>,
    pub cookies: Option<PathBuf>,
    pub cache_dir: Option<PathBuf>,
    pub env: Vec<(String, String)>,
}

const EXE: &str = std::env::consts::EXE_SUFFIX;

impl Toolchain {
    /// Finds bundled tools in `dir`, falling back to `PATH` for yt-dlp.
    pub fn from_dir(dir: &Path) -> Self {
        let find = |name: &str| Some(dir.join(format!("{name}{EXE}"))).filter(|p| p.is_file());
        Self {
            ytdlp: find("yt-dlp").unwrap_or_else(|| PathBuf::from(format!("yt-dlp{EXE}"))),
            ffmpeg: find("ffmpeg"),
            js_runtime: find("deno").map(JsRuntime::Deno).or_else(|| find("qjs").map(JsRuntime::QuickJs)),
            ..Self::default()
        }
    }

    /// `true` if yt-dlp can be started at all.
    pub fn engine_present(&self) -> bool {
        if self.ytdlp.components().count() > 1 {
            return self.ytdlp.is_file();
        }
        std::env::var_os("PATH").is_some_and(|p| std::env::split_paths(&p).any(|d| d.join(&self.ytdlp).is_file()))
    }
}
