//! Build tasks, run with `cargo xtask <command>`.

mod android;
mod fetch;
mod package;

use std::path::{Path, PathBuf};
use std::process::Command;

type Result<T = ()> = std::result::Result<T, Box<dyn std::error::Error>>;

fn root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).parent().expect("workspace root").to_path_buf()
}

fn run(command: &mut Command) -> Result {
    let status = command.status().map_err(|e| format!("{command:?}: {e}"))?;
    if status.success() { Ok(()) } else { Err(format!("{command:?} failed: {status}").into()) }
}

fn cargo() -> Command {
    Command::new(std::env::var("CARGO").unwrap_or_else(|_| "cargo".into()))
}

fn target_dir() -> PathBuf {
    std::env::var_os("CARGO_TARGET_DIR").map(PathBuf::from).unwrap_or_else(|| root().join("target"))
}

/// Stamps the release version into the workspace before building.
fn set_version(version: &str) -> Result {
    let mut parts = version.split_once('-').map_or(version, |(core, _)| core).split('.');
    if parts.clone().count() != 3 || !parts.all(|p| p.parse::<u32>().is_ok()) {
        return Err(format!("{version} is not a version like 1.2.3").into());
    }
    let path = root().join("Cargo.toml");
    let manifest = std::fs::read_to_string(&path)?;
    let mut done = false;
    let lines: Vec<String> = manifest
        .lines()
        .map(|line| {
            if !done && line.starts_with("version = ") {
                done = true;
                format!("version = \"{version}\"")
            } else {
                line.to_string()
            }
        })
        .collect();
    Ok(std::fs::write(path, lines.join("\n") + "\n")?)
}

/// Builds the browser frontend into `dist/web`.
fn web() -> Result {
    let root = root();
    run(cargo().current_dir(&root).args([
        "build",
        "--package",
        "ytdl-web",
        "--target",
        "wasm32-unknown-unknown",
        "--profile",
        "web",
    ]))?;
    let out = root.join("dist/web");
    let _ = std::fs::remove_dir_all(&out);
    std::fs::create_dir_all(&out)?;
    let bindgen = std::env::var_os("WASM_BINDGEN").map(PathBuf::from).unwrap_or_else(|| "wasm-bindgen".into());
    run(Command::new(bindgen)
        .args(["--target", "web", "--no-typescript", "--out-dir"])
        .arg(&out)
        .arg(target_dir().join("wasm32-unknown-unknown/web/ytdl_web.wasm")))?;
    for entry in std::fs::read_dir(root.join("crates/web/static"))? {
        let entry = entry?;
        std::fs::copy(entry.path(), out.join(entry.file_name()))?;
    }
    println!("web frontend built in {}", out.display());
    Ok(())
}

const USAGE: &str = "usage: cargo xtask <command>
  set-version <x.y.z>                              stamp the release version
  web                                              build the browser frontend
  tools <target> <dir> [ffmpeg-dir]                fetch bundled programs
  package windows <tools> <version> <out>          Windows installer
  package linux <tools> <version> <x64|arm64> <out>    .deb and AppImage
  package macos <tools> <version> <x64|arm64> <out>    .dmg
  package web <tools> <version> <x64|arm64> <out>      server bundle
  android <native-dir> <version> <out> [abi]       APKs
  appimagetool                                     fetch the AppImage packer
  checksums <dir>                                  write SHA256SUMS.txt";

fn main() -> Result {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let args: Vec<&str> = args.iter().map(String::as_str).collect();
    let p = Path::new;
    match args.as_slice() {
        ["set-version", version] => set_version(version),
        ["web"] => web(),
        ["tools", target, dir] => fetch::tools(target, p(dir), None),
        ["tools", target, dir, ffmpeg] => fetch::tools(target, p(dir), Some(p(ffmpeg))),
        ["package", "windows", tools, version, out] => package::windows(p(tools), version, p(out)),
        ["package", "linux", tools, version, arch, out] => package::linux(p(tools), version, arch, p(out)),
        ["package", "macos", tools, version, arch, out] => package::macos(p(tools), version, arch, p(out)),
        ["package", "web", tools, version, arch, out] => package::web(p(tools), version, arch, p(out)),
        ["android", native, version, out] => android::build(p(native), version, None, p(out)),
        ["android", native, version, out, abi] => android::build(p(native), version, Some(abi), p(out)),
        ["appimagetool"] => {
            println!("{}", package::appimagetool()?.display());
            Ok(())
        }
        ["checksums", dir] => package::checksums(p(dir)),
        _ => Err(USAGE.into()),
    }
}
