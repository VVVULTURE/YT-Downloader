//! Downloads the prebuilt programs the packages bundle, verifying each against
//! the checksum its publisher lists (or the pinned one).

use crate::{Result, root, run};
use sha2::{Digest, Sha256};
use std::io::Read;
use std::path::{Path, PathBuf};
use std::process::Command;

pub const PYTHON_VERSION: &str = "3.14.11";
/// SHA-256 of python.org's Android packages for `PYTHON_VERSION`.
pub const PYTHON_SHA256: [(&str, &str); 2] = [
    ("aarch64", "7d4ee7897a964d7045a4f0938d19491583a5e747165d69ad25dfa038189e8ab4"),
    ("x86_64", "01b813a6500a0408a5294883dec293ccd8aff1c8a906e4701aa097176c4b0cd0"),
];

const YTDLP: &str = "https://github.com/yt-dlp/yt-dlp/releases/latest/download";
const DENO: &str = "https://github.com/denoland/deno/releases/latest/download";
const BTBN: &str = "https://github.com/BtbN/FFmpeg-Builds/releases/download/latest";
const BTBN_WINDOWS: &str = "ffmpeg-n9.1-latest-win64-lgpl-shared-9.1.zip";

pub fn get(url: &str) -> Result<Vec<u8>> {
    let mut body = Vec::new();
    ureq::get(url)
        .header("User-Agent", "YT-Downloader-build")
        .call()
        .map_err(|e| format!("{url}: {e}"))?
        .into_body()
        .into_reader()
        .take(1 << 30)
        .read_to_end(&mut body)?;
    Ok(body)
}

pub fn sha256(data: &[u8]) -> String {
    Sha256::digest(data).iter().map(|b| format!("{b:02x}")).collect()
}

fn is_hash(s: &str) -> bool {
    s.len() == 64 && s.bytes().all(|b| b.is_ascii_hexdigit())
}

/// The hash for `name` in a `<hash>  <name>` list.
pub fn listed<'a>(sums: &'a str, name: &str) -> Result<&'a str> {
    sums.lines()
        .find_map(|l| {
            let (hash, file) = l.split_once(char::is_whitespace)?;
            (file.trim_start().trim_start_matches('*') == name && is_hash(hash)).then_some(hash)
        })
        .ok_or_else(|| format!("no checksum listed for {name}").into())
}

pub fn verified(url: &str, expected: &str) -> Result<Vec<u8>> {
    let data = get(url)?;
    let actual = sha256(&data);
    if !actual.eq_ignore_ascii_case(expected) {
        return Err(format!("{url}: checksum is {actual}, expected {expected}").into());
    }
    Ok(data)
}

pub fn executable(path: &Path) -> Result {
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o755))?;
    }
    let _ = path;
    Ok(())
}

fn ytdlp(asset: &str, dest: &Path) -> Result {
    let sums = String::from_utf8(get(&format!("{YTDLP}/SHA2-256SUMS"))?)?;
    std::fs::write(dest, verified(&format!("{YTDLP}/{asset}"), listed(&sums, asset)?)?)?;
    executable(dest)
}

/// Extracts the entries of a zip for which `target` names a destination.
fn unzip(data: Vec<u8>, target: impl Fn(&str) -> Option<PathBuf>) -> Result {
    let mut archive = zip::ZipArchive::new(std::io::Cursor::new(data))?;
    for i in 0..archive.len() {
        let mut entry = archive.by_index(i)?;
        let name = entry.name()?.into_owned();
        if let Some(dest) = target(&name)
            && entry.is_file()
        {
            std::io::copy(&mut entry, &mut std::fs::File::create(&dest)?)?;
        }
    }
    Ok(())
}

fn deno(triple: &str, dir: &Path) -> Result {
    let name = format!("deno-{triple}.zip");
    let sum = String::from_utf8_lossy(&get(&format!("{DENO}/{name}.sha256sum"))?).into_owned();
    let expected = sum.split_whitespace().find(|w| is_hash(w)).ok_or("unreadable Deno checksum")?;
    let data = verified(&format!("{DENO}/{name}"), expected)?;
    unzip(data, |n| Some(dir.join(n)))?;
    executable(&dir.join(if triple.contains("windows") { "deno.exe" } else { "deno" }))
}

fn windows_ffmpeg(dir: &Path) -> Result {
    let sums = String::from_utf8(get(&format!("{BTBN}/checksums.sha256"))?)?;
    let data = verified(&format!("{BTBN}/{BTBN_WINDOWS}"), listed(&sums, BTBN_WINDOWS)?)?;
    unzip(data, |name| {
        let (folder, file) = name.rsplit_once('/')?;
        if folder.ends_with("/bin") {
            // ffplay is a player; nothing here uses it.
            (file != "ffplay.exe").then(|| dir.join(file))
        } else {
            (file == "LICENSE.txt").then(|| dir.join("FFmpeg-LICENSE.txt"))
        }
    })
}

/// Fills `dir` with yt-dlp, Deno and FFmpeg for `target`. Other than on
/// Windows, FFmpeg is our own build, copied from `ffmpeg_from`, or `system` to
/// rely on the one already installed.
pub fn tools(target: &str, dir: &Path, ffmpeg_from: Option<&Path>) -> Result {
    let (engine, triple) = match target {
        "windows-x64" => ("yt-dlp.exe", "x86_64-pc-windows-msvc"),
        "linux-x64" => ("yt-dlp_linux", "x86_64-unknown-linux-gnu"),
        "linux-arm64" => ("yt-dlp_linux_aarch64", "aarch64-unknown-linux-gnu"),
        "macos-x64" => ("yt-dlp_macos", "x86_64-apple-darwin"),
        "macos-arm64" => ("yt-dlp_macos", "aarch64-apple-darwin"),
        _ => return Err(format!("unknown target {target}").into()),
    };
    std::fs::create_dir_all(dir)?;
    let windows = target.starts_with("windows");
    ytdlp(engine, &dir.join(if windows { "yt-dlp.exe" } else { "yt-dlp" }))?;
    deno(triple, dir)?;
    match ffmpeg_from {
        Some(from) if from == Path::new("system") => {}
        Some(from) => {
            for entry in std::fs::read_dir(from)? {
                let entry = entry?;
                std::fs::copy(entry.path(), dir.join(entry.file_name()))?;
            }
            executable(&dir.join("ffmpeg"))?;
            executable(&dir.join("ffprobe"))?;
        }
        None if windows => windows_ffmpeg(dir)?,
        None => return Err("pass the folder made by scripts/build-native.sh".into()),
    }
    println!("tools for {target} are in {}", dir.display());
    Ok(())
}

/// Downloads and unpacks python.org's Android package; returns its `prefix`.
pub fn android_python(arch: &str) -> Result<PathBuf> {
    let base = root().join("target/python-android").join(PYTHON_VERSION).join(arch);
    let prefix = base.join("prefix");
    if prefix.join("lib/libpython3.14.so").is_file() {
        return Ok(prefix);
    }
    let name = format!("python-{PYTHON_VERSION}-{arch}-linux-android.tar.gz");
    let hash = PYTHON_SHA256.iter().find(|(a, _)| *a == arch).ok_or("unknown Python architecture")?.1;
    std::fs::create_dir_all(&base)?;
    std::fs::write(
        base.join(&name),
        verified(&format!("https://www.python.org/ftp/python/{PYTHON_VERSION}/{name}"), hash)?,
    )?;
    // The package has a few convenience symlinks, which Windows can't create
    // and nothing here needs.
    run(Command::new("tar").current_dir(&base).args([
        "-xzf",
        &name,
        "--exclude=*.so.*",
        "--exclude=*.pc",
        "./prefix",
    ]))?;
    Ok(prefix)
}
