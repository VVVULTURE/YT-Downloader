//! Keeps a private copy of yt-dlp current. YouTube breaks old builds within
//! weeks, so the copy shipped with an app is only the starting point.

use sha2::{Digest, Sha256};
use std::io::Read;
use std::path::Path;
use std::time::{Duration, SystemTime};
use ureq::ResponseExt;

const RELEASES: &str = "https://github.com/yt-dlp/yt-dlp/releases";
const RECHECK: Duration = Duration::from_secs(6 * 3600);
const MAX_BYTES: u64 = 200 * 1024 * 1024;

/// Name of the release file for this platform. Android runs the zipimport
/// build with its own Python.
pub fn asset_name() -> &'static str {
    if cfg!(target_os = "android") {
        "yt-dlp"
    } else if cfg!(windows) {
        "yt-dlp.exe"
    } else if cfg!(target_os = "macos") {
        "yt-dlp_macos"
    } else if cfg!(target_arch = "aarch64") {
        "yt-dlp_linux_aarch64"
    } else {
        "yt-dlp_linux"
    }
}

fn agent() -> ureq::Agent {
    ureq::Agent::config_builder()
        .timeout_global(Some(Duration::from_secs(300)))
        .https_only(true)
        .user_agent("YT-Downloader")
        .build()
        .into()
}

fn latest_tag(agent: &ureq::Agent) -> Result<String, String> {
    // The redirect target names the version, with no API rate limit.
    let response = agent.get(format!("{RELEASES}/latest")).call().map_err(|e| e.to_string())?;
    let uri = response.get_uri().to_string();
    uri.rsplit_once("/tag/")
        .map(|(_, tag)| tag.to_string())
        .filter(|t| !t.is_empty() && t.chars().all(|c| c.is_ascii_digit() || c == '.'))
        .ok_or_else(|| format!("unexpected release address {uri}"))
}

/// The hash listed for `asset` in a `SHA2-256SUMS` file.
fn listed_hash<'a>(sums: &'a str, asset: &str) -> Option<&'a str> {
    sums.lines().find_map(|line| {
        let (hash, name) = line.split_once(char::is_whitespace)?;
        (name.trim_start().trim_start_matches('*') == asset).then_some(hash)
    })
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

/// Updates the copy at `dest` if it is missing or out of date; returns the new
/// version if one was installed. Checks at most every six hours unless forced.
/// Blocking: call from a worker thread.
pub fn update(dest: &Path, force: bool) -> Result<Option<String>, String> {
    let version_file = dest.with_extension("version");
    let checked = std::fs::metadata(&version_file).and_then(|m| m.modified()).ok();
    let fresh = checked.is_some_and(|t| SystemTime::now().duration_since(t).is_ok_and(|age| age < RECHECK));
    if !force && dest.is_file() && fresh {
        return Ok(None);
    }
    let agent = agent();
    let tag = latest_tag(&agent)?;
    let current = std::fs::read_to_string(&version_file).unwrap_or_default();
    if dest.is_file() && current.trim() == tag {
        std::fs::write(&version_file, &tag).map_err(|e| e.to_string())?; // remember the check
        return Ok(None);
    }

    let asset = asset_name();
    let fetch = |name: &str| -> Result<Vec<u8>, String> {
        let mut body = Vec::new();
        agent
            .get(format!("{RELEASES}/download/{tag}/{name}"))
            .call()
            .map_err(|e| e.to_string())?
            .into_body()
            .into_reader()
            .take(MAX_BYTES)
            .read_to_end(&mut body)
            .map_err(|e| e.to_string())?;
        Ok(body)
    };
    let sums = String::from_utf8_lossy(&fetch("SHA2-256SUMS")?).into_owned();
    let expected = listed_hash(&sums, asset).ok_or_else(|| format!("no checksum for {asset}"))?;
    let data = fetch(asset)?;
    if !hex(&Sha256::digest(&data)).eq_ignore_ascii_case(expected) {
        return Err("the downloaded engine failed its checksum".into());
    }
    install(dest, &data).map_err(|e| e.to_string())?;
    std::fs::write(&version_file, &tag).map_err(|e| e.to_string())?;
    Ok(Some(tag))
}

fn install(dest: &Path, data: &[u8]) -> std::io::Result<()> {
    if let Some(dir) = dest.parent() {
        std::fs::create_dir_all(dir)?;
    }
    let new = dest.with_extension("new");
    std::fs::write(&new, data)?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(&new, std::fs::Permissions::from_mode(0o755))?;
    }
    // A running .exe can be renamed but not overwritten.
    #[cfg(windows)]
    if dest.exists() {
        let old = dest.with_extension("old");
        let _ = std::fs::remove_file(&old);
        std::fs::rename(dest, &old)?;
    }
    std::fs::rename(new, dest)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_checksum_list() {
        let sums = "aa  yt-dlp\nbb *yt-dlp.exe\n";
        assert_eq!(listed_hash(sums, "yt-dlp"), Some("aa"));
        assert_eq!(listed_hash(sums, "yt-dlp.exe"), Some("bb"));
        assert_eq!(listed_hash(sums, "other"), None);
    }

    #[test]
    fn installs_over_an_existing_copy() {
        let dir = tempfile::tempdir().unwrap();
        let dest = dir.path().join("yt-dlp.exe");
        install(&dest, b"one").unwrap();
        install(&dest, b"two").unwrap();
        install(&dest, b"three").unwrap();
        assert_eq!(std::fs::read(dest).unwrap(), b"three");
    }
}
