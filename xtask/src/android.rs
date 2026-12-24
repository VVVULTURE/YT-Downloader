//! Assembles the APK: Rust libraries, CPython, FFmpeg and QuickJS into the
//! Gradle project, then Gradle packages it (one APK per processor type).

use crate::fetch::{PYTHON_VERSION, android_python, get, listed, sha256, verified};
use crate::{Result, cargo, root, run, target_dir};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::Command;
use zip::write::SimpleFileOptions;

struct Abi {
    name: &'static str,
    python: &'static str,
    rust: &'static str,
}

const ABIS: [Abi; 2] = [
    Abi { name: "arm64-v8a", python: "aarch64", rust: "aarch64-linux-android" },
    Abi { name: "x86_64", python: "x86_64", rust: "x86_64-linux-android" },
];

/// Parts of the standard library yt-dlp never uses.
const UNUSED: [&str; 7] = ["test", "idlelib", "tkinter", "turtledemo", "ensurepip", "__pycache__", "site-packages"];

fn zip_tree(zip: &mut zip::ZipWriter<std::fs::File>, base: &Path, dir: &Path, keep: &dyn Fn(&str) -> bool) -> Result {
    let mut entries: Vec<_> = std::fs::read_dir(dir)?.collect::<std::io::Result<_>>()?;
    entries.sort_by_key(|e| e.file_name());
    for entry in entries {
        let name = entry.file_name().to_string_lossy().into_owned();
        if !keep(&name) {
            continue;
        }
        let path = entry.path();
        if entry.file_type()?.is_dir() {
            zip_tree(zip, base, &path, keep)?;
        } else {
            let relative = path.strip_prefix(base)?.to_string_lossy().replace('\\', "/");
            zip.start_file(
                relative,
                SimpleFileOptions::default().compression_method(zip::CompressionMethod::Deflated),
            )?;
            zip.write_all(&std::fs::read(&path)?)?;
        }
    }
    Ok(())
}

/// `python.zip`, laid out as PYTHONHOME: the standard library and this
/// processor's extension modules.
fn python_zip(prefix: &Path, dest: &Path) -> Result {
    let mut zip = zip::ZipWriter::new(std::fs::File::create(dest)?);
    let stdlib = prefix.join("lib/python3.14");
    zip_tree(&mut zip, prefix, &stdlib, &|name| !UNUSED.contains(&name))?;
    zip.finish()?;
    Ok(())
}

/// The newest yt-dlp zipimport build and Mozilla's certificate list, cached so
/// that both APKs of one build carry the same files.
fn shared_assets() -> Result<(Vec<u8>, Vec<u8>)> {
    let cache = target_dir().join("android-assets");
    std::fs::create_dir_all(&cache)?;
    let cached = |name: &str, fetch: &dyn Fn() -> Result<Vec<u8>>| -> Result<Vec<u8>> {
        if let Ok(data) = std::fs::read(cache.join(name)) {
            return Ok(data);
        }
        let data = fetch()?;
        std::fs::write(cache.join(name), &data)?;
        Ok(data)
    };
    let base = "https://github.com/yt-dlp/yt-dlp/releases/latest/download";
    let engine = cached("yt-dlp", &|| {
        let sums = String::from_utf8(get(&format!("{base}/SHA2-256SUMS"))?)?;
        verified(&format!("{base}/yt-dlp"), listed(&sums, "yt-dlp")?)
    })?;
    let certificates = cached("cacert.pem", &|| {
        let sum = String::from_utf8(get("https://curl.se/ca/cacert.pem.sha256")?)?;
        let expected = sum.split_whitespace().next().ok_or("unreadable certificate checksum")?;
        verified("https://curl.se/ca/cacert.pem", expected)
    })?;
    Ok((engine, certificates))
}

fn clean(dir: &Path) -> Result {
    let _ = std::fs::remove_dir_all(dir);
    Ok(std::fs::create_dir_all(dir)?)
}

/// The platform Slint's Java helper is compiled against. It has to be named:
/// `cargo ndk --platform` would otherwise make it look for the minimum API's.
fn android_jar() -> Result<PathBuf> {
    let sdk = std::env::var_os("ANDROID_HOME").ok_or("set ANDROID_HOME to the Android SDK")?;
    let jar = PathBuf::from(sdk).join("platforms/android-36/android.jar");
    jar.is_file().then_some(jar).ok_or_else(|| "install the Android SDK platform 36".into())
}

/// `native` holds `<abi>/{ffmpeg,ffprobe,qjs}` from `scripts/build-native.sh`.
pub fn build(native: &Path, version: &str, only: Option<&str>, out: &Path) -> Result {
    let project = root().join("android");
    let main = project.join("app/src/main");
    std::fs::create_dir_all(out)?;
    let (engine, certificates) = shared_assets()?;
    let jar = android_jar()?;
    for abi in ABIS.iter().filter(|a| only.is_none_or(|o| o == a.name)) {
        let prefix = android_python(abi.python)?;
        let libs_root = main.join("jniLibs");
        clean(&libs_root)?;
        let libs = libs_root.join(abi.name);
        let assets = main.join("assets");
        clean(&assets)?;

        run(cargo()
            .current_dir(root())
            .args(["ndk", "--target", abi.name, "--platform", "24", "--output-dir"])
            .arg(&libs_root)
            .args(["build", "--release", "--package", "ytdl-app", "--lib"])
            .env("ANDROID_JAR", &jar))?;
        run(cargo().current_dir(root()).args(["ndk", "--target", abi.name, "--platform", "24"]).args([
            "build",
            "--release",
            "--package",
            "ytdl-pylauncher",
        ]))?;
        std::fs::copy(target_dir().join(abi.rust).join("release/ytdl-pylauncher"), libs.join("libpython_exe.so"))?;

        for entry in std::fs::read_dir(prefix.join("lib"))? {
            let entry = entry?;
            let name = entry.file_name().to_string_lossy().into_owned();
            if name == "libpython3.14.so" || name.ends_with("_python.so") {
                std::fs::copy(entry.path(), libs.join(name))?;
            }
        }
        for program in ["ffmpeg", "ffprobe", "qjs"] {
            let from: PathBuf = native.join(abi.name).join(program);
            std::fs::copy(&from, libs.join(format!("lib{program}.so")))
                .map_err(|e| format!("{}: {e} (build it with scripts/build-native.sh)", from.display()))?;
        }

        python_zip(&prefix, &assets.join("python.zip"))?;
        std::fs::write(assets.join("yt-dlp"), &engine)?;
        std::fs::write(assets.join("cacert.pem"), &certificates)?;
        // Changes whenever the unpacked files must be replaced.
        std::fs::write(assets.join("stamp"), format!("{version} {PYTHON_VERSION} {}", sha256(&engine)))?;

        let gradle = std::env::var("GRADLE").unwrap_or_else(|_| "gradle".into());
        let mut command = if cfg!(windows) {
            let mut c = Command::new("cmd");
            c.args(["/c", &gradle]);
            c
        } else {
            Command::new(gradle)
        };
        run(command.current_dir(&project).args([
            "--no-daemon",
            "--quiet",
            ":app:assembleRelease",
            &format!("-PappVersion={version}"),
        ]))?;
        let apk = out.join(format!("YT-Downloader-{version}-android-{}.apk", abi.name));
        std::fs::copy(project.join("app/build/outputs/apk/release/app-release.apk"), &apk)?;
        println!("built {}", apk.display());
    }
    Ok(())
}
