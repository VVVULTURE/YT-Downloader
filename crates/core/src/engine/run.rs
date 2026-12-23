use super::Toolchain;
use super::output::{self, Line};
use super::process::run_lines;
use crate::input::{Target, parse_link};
use crate::protocol::Event;
use crate::score::{self, Candidate};
use crate::{DownloadRequest, Error, ErrorKind, format};
use serde::Deserialize;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use tokio_util::sync::CancellationToken;

/// Player-client sets tried in order: YouTube regularly breaks one or another.
/// `None` is yt-dlp's own choice.
const CLIENTS: [Option<&str>; 8] = [
    None,
    Some("default,-tv"),
    Some("tv_simply"),
    Some("mweb"),
    Some("web_safari,mweb"),
    Some("default,web_embedded"),
    Some("ios"),
    Some("android"),
];
/// Extra passes over a playlist for entries that failed.
const PLAYLIST_PASSES: usize = 3;

#[derive(Debug, Clone)]
pub struct JobOptions {
    /// Finished files are moved here.
    pub out_dir: PathBuf,
    /// Partial files are kept under here and removed when the job ends.
    pub temp_dir: PathBuf,
    /// Refuse links to anything but YouTube.
    pub youtube_only: bool,
    pub max_playlist_items: Option<u32>,
    /// Per-file download limit in bytes.
    pub max_file_bytes: Option<u64>,
    /// Skip live streams, which never finish.
    pub skip_live: bool,
    /// Also offer formats that lack a PO token (helps on datacenter addresses).
    pub missing_pot: bool,
}

impl JobOptions {
    pub fn new(out_dir: impl Into<PathBuf>, temp_dir: impl Into<PathBuf>) -> Self {
        Self {
            out_dir: out_dir.into(),
            temp_dir: temp_dir.into(),
            youtube_only: false,
            max_playlist_items: None,
            max_file_bytes: None,
            skip_live: false,
            missing_pot: false,
        }
    }
}

#[derive(Debug, Clone, Default)]
pub struct Outcome {
    pub files: Vec<PathBuf>,
    /// Playlist entries that could not be downloaded.
    pub failed: u32,
}

/// A scratch folder that is removed on every exit path.
struct Scratch(PathBuf);

impl Scratch {
    fn new(root: &Path) -> Result<Self, Error> {
        static NEXT: AtomicU64 = AtomicU64::new(0);
        let n = NEXT.fetch_add(1, Ordering::Relaxed);
        let dir = root.join(format!(".ytdl-partial-{}-{n}", std::process::id()));
        std::fs::create_dir_all(&dir).map_err(|e| storage(&dir, e))?;
        Ok(Self(dir))
    }
}

impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn storage(path: &Path, e: std::io::Error) -> Error {
    Error::new(ErrorKind::Storage, "The download folder can't be used.")
        .with_details(format!("{}: {e}", path.display()))
}

fn utf8(path: &Path) -> String {
    path.to_string_lossy().into_owned()
}

/// Arguments every invocation shares.
fn base_args(tools: &Toolchain, client: Option<&str>, missing_pot: bool) -> Vec<String> {
    let mut args: Vec<String> =
        ["--ignore-config", "--encoding", "utf-8", "--no-warnings", "--color", "never", "--socket-timeout", "30"]
            .map(String::from)
            .into();
    let mut add = |flag: &str, value: String| args.extend([flag.to_string(), value]);
    if let Some(js) = &tools.js_runtime {
        add("--js-runtimes", js.argument());
    }
    if let Some(cookies) = &tools.cookies {
        add("--cookies", utf8(cookies));
    }
    match &tools.cache_dir {
        Some(dir) => add("--cache-dir", utf8(dir)),
        None => args.push("--no-cache-dir".into()),
    }
    let mut extractor = Vec::new();
    if let Some(c) = client {
        extractor.push(format!("player_client={c}"));
    }
    if missing_pot {
        extractor.push("formats=missing_pot".into());
    }
    if !extractor.is_empty() {
        args.extend(["--extractor-args".into(), format!("youtube:{}", extractor.join(";"))]);
    }
    args
}

/// Runs yt-dlp with `-J` and returns the JSON document it prints.
async fn dump_json(tools: &Toolchain, args: Vec<String>, cancel: &CancellationToken) -> Result<String, Error> {
    let mut json = String::new();
    let done = run_lines(tools, &args, cancel, |line| {
        if line.starts_with('{') {
            json = line.to_string();
        }
    })
    .await?;
    if !done.success || json.is_empty() {
        return Err(Error::from_engine_output(&done.stderr));
    }
    Ok(json)
}

async fn search(
    tools: &Toolchain,
    query: &str,
    limit: u32,
    cancel: &CancellationToken,
) -> Result<Vec<Candidate>, Error> {
    #[derive(Deserialize)]
    struct Results {
        #[serde(default)]
        entries: Vec<Candidate>,
    }
    let mut args = base_args(tools, None, false);
    args.extend(["--flat-playlist", "-J", "--"].map(String::from));
    args.push(format!("ytsearch{limit}:{query}"));
    let json = dump_json(tools, args, cancel).await?;
    let results: Results = serde_json::from_str(&json).map_err(|e| {
        Error::new(ErrorKind::Other, "The search results couldn't be read.").with_details(e.to_string())
    })?;
    Ok(results.entries)
}

/// Video heights YouTube serves for `url`, ascending, with the client that
/// listed them and the full information JSON.
struct Probe {
    client: usize,
    heights: Vec<u16>,
    info: String,
}

fn heights_of(info: &str) -> Vec<u16> {
    #[derive(Deserialize)]
    struct Info {
        #[serde(default)]
        formats: Vec<Format>,
    }
    #[derive(Deserialize)]
    struct Format {
        height: Option<f64>,
        vcodec: Option<String>,
    }
    let Ok(info) = serde_json::from_str::<Info>(info) else { return Vec::new() };
    let mut heights: Vec<u16> = info
        .formats
        .iter()
        .filter(|f| f.vcodec.as_deref() != Some("none"))
        .filter_map(|f| f.height.map(|h| h as u16))
        .filter(|h| *h > 0)
        .collect();
    heights.sort_unstable();
    heights.dedup();
    heights
}

fn is_list(info: &str) -> bool {
    #[derive(Deserialize)]
    struct Info {
        #[serde(rename = "_type")]
        kind: Option<String>,
    }
    serde_json::from_str::<Info>(info).is_ok_and(|i| i.kind.as_deref() == Some("playlist"))
}

/// Asks clients in turn until one lists video formats. `None` if none did.
async fn probe(
    tools: &Toolchain,
    url: &str,
    missing_pot: bool,
    cancel: &CancellationToken,
) -> Result<Option<Probe>, Error> {
    let mut best: Option<Probe> = None;
    for (client, set) in CLIENTS.iter().enumerate() {
        let mut args = base_args(tools, *set, missing_pot);
        let flags = ["--no-playlist", "--flat-playlist", "--ignore-no-formats-error", "-J", "--"];
        args.extend(flags.map(String::from));
        args.push(url.into());
        let info = match dump_json(tools, args, cancel).await {
            Ok(info) => info,
            Err(e) if e.is_retryable() => continue,
            Err(e) => return Err(e),
        };
        // A link to a list has no formats of its own, whichever client asks.
        if is_list(&info) {
            return Ok(None);
        }
        let heights = heights_of(&info);
        let Some(&max) = heights.last() else { continue };
        if best.as_ref().is_none_or(|b| b.heights.last() < Some(&max)) {
            best = Some(Probe { client, heights, info });
        }
        // The default client reports the full ladder; others often a subset.
        if set.is_none_or(|s| s.starts_with("default")) || max >= 1080 {
            break;
        }
    }
    Ok(best)
}

/// Live check used by the web server's health endpoint.
pub async fn probe_heights(tools: &Toolchain, url: &str, cancel: &CancellationToken) -> Result<Vec<u16>, Error> {
    probe(tools, url, true, cancel)
        .await?
        .map(|p| p.heights)
        .ok_or_else(|| Error::new(ErrorKind::Blocked, "No player client returned any video format."))
}

/// What one attempt downloads from.
enum Source<'a> {
    Url(&'a str),
    /// Information already extracted by the probe, so it isn't fetched twice.
    Info(&'a Path),
}

fn download_args(
    tools: &Toolchain,
    request: &DownloadRequest,
    options: &JobOptions,
    scratch: &Path,
    client: Option<&str>,
    source: &Source<'_>,
) -> Vec<String> {
    let mut args = base_args(tools, client, options.missing_pot);
    let mut add = |items: &[&str]| args.extend(items.iter().map(|s| s.to_string()));
    add(&["--retries", "5", "--fragment-retries", "10", "--concurrent-fragments", "4", "--windows-filenames"]);
    add(&["--newline", "--progress", "--progress-delta", "0.25"]);
    add(&["--progress-template", output::DOWNLOAD_TEMPLATE]);
    add(&["--progress-template", output::POSTPROCESS_TEMPLATE]);
    add(&["--print", output::FILE_TEMPLATE]);
    add(&["-P", &format!("home:{}", utf8(&options.out_dir))]);
    add(&["-P", &format!("temp:{}", utf8(scratch))]);
    // 150 bytes of title keeps names within every filesystem's limit.
    add(&["-o", "%(title).150B-%(id)s.%(ext)s"]);
    if let Some(ffmpeg) = &tools.ffmpeg {
        add(&["--ffmpeg-location", &utf8(ffmpeg)]);
    }
    if let Some(bytes) = options.max_file_bytes {
        add(&["--max-filesize", &bytes.to_string()]);
    }
    if options.skip_live {
        add(&["--match-filters", "!is_live"]);
    }
    if request.playlist {
        add(&["--yes-playlist", "--download-archive", &utf8(&scratch.join("done.txt"))]);
        if let Some(n) = options.max_playlist_items {
            add(&["--playlist-end", &n.to_string()]);
        }
    } else {
        // `--no-playlist` only covers links naming both a video and a list;
        // a bare playlist or channel link gives its first entry.
        add(&["--no-playlist", "--playlist-items", "1"]);
    }
    if request.wants_video() {
        let (height, mbps) = request.video_limits();
        add(&["-f", &format::video_format(height, mbps), "--merge-output-format", "mp4", "--remux-video", "mp4"]);
    } else {
        add(&[
            "-f",
            "bestaudio/best",
            "--extract-audio",
            "--audio-format",
            "mp3",
            "--audio-quality",
            &format!("{}K", request.audio_kbps),
        ]);
    }
    match source {
        Source::Url(url) => add(&["--", url]),
        Source::Info(path) => add(&["--load-info-json", &utf8(path)]),
    }
    args
}

/// Turns the request into the URL to download, searching if needed.
async fn resolve(
    tools: &Toolchain,
    request: &DownloadRequest,
    options: &JobOptions,
    cancel: &CancellationToken,
    on_event: &mut (impl FnMut(Event) + Send),
) -> Result<String, Error> {
    let (name, title, query) = if request.link.is_empty() {
        let query = score::search_query(request.mode, &request.name, &request.title)
            .ok_or_else(|| Error::new(ErrorKind::InvalidInput, "Please provide a URL or search terms."))?;
        (request.name.as_str(), request.title.as_str(), query)
    } else {
        match parse_link(&request.link, options.youtube_only)? {
            Target::Url(url) => return Ok(url),
            Target::Search(text) => ("", request.link.as_str(), text),
        }
    };
    on_event(Event::Searching);
    let results = search(tools, &query, score::search_limit(request.mode), cancel).await?;
    let best = score::best_match(request.mode, &results, name, title)
        .ok_or_else(|| Error::new(ErrorKind::NoResults, "No matching videos found via search."))?;
    let chosen = &results[best];
    on_event(Event::Selected { title: chosen.title.clone().unwrap_or_else(|| chosen.id.clone()) });
    Ok(format!("https://www.youtube.com/watch?v={}", chosen.id))
}

/// Downloads what `request` asks for.
pub async fn run(
    tools: &Toolchain,
    request: DownloadRequest,
    options: &JobOptions,
    cancel: &CancellationToken,
    mut on_event: impl FnMut(Event) + Send,
) -> Result<Outcome, Error> {
    let request = request.normalized();
    std::fs::create_dir_all(&options.out_dir).map_err(|e| storage(&options.out_dir, e))?;
    let url = resolve(tools, &request, options, cancel, &mut on_event).await?;
    let scratch = Scratch::new(&options.temp_dir)?;

    // With a resolution ceiling on a single video, look at the real formats
    // first: it tells "that quality doesn't exist" apart from a failed download.
    let mut info_file = None;
    let mut first_client = 0;
    let mut probed = false;
    if let (true, false, Some(max)) = (request.wants_video(), request.playlist, request.video_limits().0) {
        on_event(Event::Checking);
        if let Some(found) = probe(tools, &url, options.missing_pot, cancel).await? {
            if found.heights.iter().all(|h| *h > max) {
                let lowest = found.heights[0];
                return Err(Error::new(
                    ErrorKind::ResolutionUnavailable,
                    format!(
                        "{max}p isn't available for this video; the lowest it offers is {lowest}p. Pick \"Best\" or {lowest}p or higher."
                    ),
                ));
            }
            let path = scratch.0.join("info.json");
            std::fs::write(&path, &found.info).map_err(|e| storage(&path, e))?;
            info_file = Some(path);
            first_client = found.client;
            probed = true;
        }
    }

    let mut order: Vec<usize> = (0..CLIENTS.len()).collect();
    order.remove(first_client);
    order.insert(0, first_client);

    let mut outcome = Outcome::default();
    let mut last_error = None;
    let mut passes = 0;
    for (attempt, client) in order.into_iter().enumerate() {
        if attempt > 0 {
            on_event(Event::Retrying { attempt: attempt as u32 + 1 });
        }
        let source = match (&info_file, attempt) {
            (Some(path), 0) => Source::Info(path),
            _ => Source::Url(&url),
        };
        let args = download_args(tools, &request, options, &scratch.0, CLIENTS[client], &source);
        let files = &mut outcome.files;
        let done = run_lines(tools, &args, cancel, |line| match output::parse(line) {
            Line::Progress(event) => on_event(event),
            Line::File(path) => {
                if !files.contains(&path) {
                    let name = path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
                    files.push(path);
                    on_event(Event::FileDone { name });
                }
            }
            Line::Ignore => {}
        })
        .await?;

        if done.success {
            outcome.failed = 0;
            last_error = None;
            break;
        }
        outcome.failed = done.stderr.lines().filter(|l| l.starts_with("ERROR")).count().max(1) as u32;
        let error = Error::from_engine_output(&done.stderr);
        let retry = error.is_retryable() || (error.kind == ErrorKind::Unavailable && request.playlist);
        last_error = Some(error);
        passes += 1;
        if !retry || (request.playlist && !outcome.files.is_empty() && passes >= PLAYLIST_PASSES) {
            break;
        }
    }

    match last_error {
        // A playlist with some good entries is a success with a count of bad ones.
        Some(_) if request.playlist && !outcome.files.is_empty() => Ok(outcome),
        Some(mut error) => {
            if probed && error.kind == ErrorKind::Blocked {
                error.message =
                    "YouTube listed the video but refused every attempt to download it. Try again in a minute or two."
                        .into();
            }
            Err(error)
        }
        None if outcome.files.is_empty() => Err(Error::new(
            ErrorKind::Other,
            "Nothing was downloaded. The video may be a live stream or larger than the size limit.",
        )),
        None => Ok(outcome),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{MediaFormat, Mode};

    fn args(request: DownloadRequest) -> Vec<String> {
        let tools = Toolchain::default();
        let options = JobOptions::new("out", "tmp");
        download_args(
            &tools,
            &request.normalized(),
            &options,
            Path::new("tmp"),
            None,
            &Source::Url("https://youtu.be/x"),
        )
    }

    fn pair(a: &[String], flag: &str) -> Option<String> {
        a.iter().position(|s| s == flag).map(|i| a[i + 1].clone())
    }

    #[test]
    fn mp3_request() {
        let a = args(DownloadRequest { audio_kbps: 192, ..Default::default() });
        assert_eq!(pair(&a, "--audio-quality").as_deref(), Some("192K"));
        assert!(a.contains(&"--no-playlist".into()));
        assert_eq!(a[a.len() - 2..], ["--".to_string(), "https://youtu.be/x".to_string()]);
    }

    #[test]
    fn music_video_takes_the_best_and_video_tab_honours_limits() {
        let music = args(DownloadRequest { format: MediaFormat::Mp4, ..Default::default() });
        assert_eq!(pair(&music, "-f").as_deref(), Some("bestvideo+bestaudio/best"));
        let video = args(DownloadRequest { mode: Mode::Video, max_height: Some(480), ..Default::default() });
        assert!(pair(&video, "-f").unwrap().starts_with("bestvideo[height<=480]"));
    }

    #[test]
    fn playlist_only_when_asked() {
        let a = args(DownloadRequest { playlist: true, ..Default::default() });
        assert!(a.contains(&"--yes-playlist".into()) && !a.contains(&"--no-playlist".into()));
        assert_eq!(pair(&args(DownloadRequest::default()), "--playlist-items").as_deref(), Some("1"));
    }

    #[test]
    fn heights_ignore_audio_and_storyboards() {
        let info = r#"{"formats":[{"height":720,"vcodec":"avc1"},{"vcodec":"none"},{"height":360.0},{"height":720,"vcodec":"vp9"}]}"#;
        assert_eq!(heights_of(info), [360, 720]);
    }
}
