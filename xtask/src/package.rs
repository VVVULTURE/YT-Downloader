//! Turns built programs and fetched tools into the files people download.

use crate::fetch::{executable, get, sha256};
use crate::{Result, root, run, target_dir};
use std::path::{Path, PathBuf};
use std::process::Command;

fn copy_dir(from: &Path, to: &Path) -> Result {
    std::fs::create_dir_all(to)?;
    for entry in std::fs::read_dir(from)? {
        let entry = entry?;
        let dest = to.join(entry.file_name());
        if entry.file_type()?.is_dir() {
            copy_dir(&entry.path(), &dest)?;
        } else {
            std::fs::copy(entry.path(), dest)?;
        }
    }
    Ok(())
}

fn fresh(dir: &Path) -> Result {
    let _ = std::fs::remove_dir_all(dir);
    Ok(std::fs::create_dir_all(dir)?)
}

fn write(path: PathBuf, text: &str) -> Result {
    std::fs::create_dir_all(path.parent().ok_or("no parent")?)?;
    Ok(std::fs::write(path, text)?)
}

fn template(name: &str, version: &str) -> Result<String> {
    Ok(std::fs::read_to_string(root().join("packaging").join(name))?.replace("@VERSION@", version))
}

fn release_binary(name: &str) -> PathBuf {
    target_dir().join("release").join(format!("{name}{}", std::env::consts::EXE_SUFFIX))
}

/// Inno Setup installer. `ISCC` overrides where the compiler is.
pub fn windows(tools: &Path, version: &str, out: &Path) -> Result {
    let stage = target_dir().join("package/windows");
    fresh(&stage)?;
    std::fs::copy(release_binary("yt-downloader"), stage.join("YT-Downloader.exe"))?;
    copy_dir(tools, &stage.join("tools"))?;
    std::fs::copy(root().join("assets/YT-Downloader.ico"), stage.join("YT-Downloader.ico"))?;
    std::fs::copy(root().join("THIRD_PARTY_NOTICES.md"), stage.join("THIRD_PARTY_NOTICES.md"))?;
    let iscc = std::env::var("ISCC").unwrap_or_else(|_| r"C:\Program Files (x86)\Inno Setup 6\ISCC.exe".into());
    std::fs::create_dir_all(out)?;
    run(Command::new(iscc)
        .arg(format!("/DMyAppVersion={version}"))
        .arg(format!("/DStage={}", stage.display()))
        .arg(format!("/O{}", std::path::absolute(out)?.display()))
        .arg(format!("/FYT-Downloader-{version}-windows-x64-setup"))
        .arg(root().join("packaging/windows/installer.iss")))
}

/// The files of a Linux installation, under `root_dir/usr`.
fn linux_tree(tools: &Path, root_dir: &Path, version: &str) -> Result {
    let usr = root_dir.join("usr");
    std::fs::create_dir_all(usr.join("bin"))?;
    std::fs::copy(release_binary("yt-downloader"), usr.join("bin/yt-downloader"))?;
    executable(&usr.join("bin/yt-downloader"))?;
    copy_dir(tools, &usr.join("lib/yt-downloader/tools"))?;
    write(usr.join("share/applications/yt-downloader.desktop"), &template("linux/yt-downloader.desktop", version)?)?;
    let icons = usr.join("share/icons/hicolor/256x256/apps");
    std::fs::create_dir_all(&icons)?;
    std::fs::copy(root().join("assets/YT-Downloader.png"), icons.join("yt-downloader.png"))?;
    let docs = usr.join("share/doc/yt-downloader");
    std::fs::create_dir_all(&docs)?;
    Ok(std::fs::copy(root().join("THIRD_PARTY_NOTICES.md"), docs.join("copyright")).map(drop)?)
}

/// A `.deb` and, with `appimagetool` (`APPIMAGETOOL`), an AppImage.
pub fn linux(tools: &Path, version: &str, arch: &str, out: &Path) -> Result {
    let (deb_arch, image_arch) = match arch {
        "x64" => ("amd64", "x86_64"),
        "arm64" => ("arm64", "aarch64"),
        _ => return Err("arch is x64 or arm64".into()),
    };
    let out = std::path::absolute(out)?;
    std::fs::create_dir_all(&out)?;

    let deb = target_dir().join("package/deb");
    fresh(&deb)?;
    linux_tree(tools, &deb, version)?;
    // `~` makes 3.0.0~rc.1 sort before 3.0.0.
    let control = template("linux/control", &version.replace('-', "~"))?.replace("@ARCH@", deb_arch);
    write(deb.join("DEBIAN/control"), &control)?;
    run(Command::new("dpkg-deb")
        .args(["--root-owner-group", "--build"])
        .arg(&deb)
        .arg(out.join(format!("YT-Downloader-{version}-linux-{arch}.deb"))))?;

    let app = target_dir().join("package/AppDir");
    fresh(&app)?;
    linux_tree(tools, &app, version)?;
    std::fs::copy(app.join("usr/share/applications/yt-downloader.desktop"), app.join("yt-downloader.desktop"))?;
    std::fs::copy(root().join("assets/YT-Downloader.png"), app.join("yt-downloader.png"))?;
    write(
        app.join("AppRun"),
        "#!/bin/sh\nexec \"$(dirname \"$(readlink -f \"$0\")\")/usr/bin/yt-downloader\" \"$@\"\n",
    )?;
    executable(&app.join("AppRun"))?;
    let tool = std::env::var("APPIMAGETOOL").unwrap_or_else(|_| "appimagetool".into());
    run(Command::new(tool)
        .env("ARCH", image_arch)
        // CI containers have no FUSE to mount the tool itself.
        .env("APPIMAGE_EXTRACT_AND_RUN", "1")
        .arg("--no-appstream")
        .arg(&app)
        .arg(out.join(format!("YT-Downloader-{version}-linux-{arch}.AppImage"))))
}

/// `YT Downloader.app` in a `.dmg`. Signs with `MACOS_SIGNING_IDENTITY` when
/// set, otherwise ad hoc.
pub fn macos(tools: &Path, version: &str, arch: &str, out: &Path) -> Result {
    let stage = target_dir().join("package/macos");
    fresh(&stage)?;
    let app = stage.join("YT Downloader.app/Contents");
    write(app.join("Info.plist"), &template("macos/Info.plist", version)?)?;
    std::fs::create_dir_all(app.join("MacOS"))?;
    std::fs::copy(release_binary("yt-downloader"), app.join("MacOS/yt-downloader"))?;
    executable(&app.join("MacOS/yt-downloader"))?;
    copy_dir(tools, &app.join("Resources/tools"))?;
    std::fs::copy(root().join("THIRD_PARTY_NOTICES.md"), app.join("Resources/THIRD_PARTY_NOTICES.md"))?;
    let png = root().join("assets/YT-Downloader.png");
    run(Command::new("sips")
        .args(["-s", "format", "icns", "-z", "512", "512"])
        .arg(&png)
        .arg("--out")
        .arg(app.join("Resources/icon.icns")))?;

    let identity = std::env::var("MACOS_SIGNING_IDENTITY").ok().filter(|s| !s.is_empty());
    let sign = |path: &Path| {
        let mut c = Command::new("codesign");
        c.args(["--force", "--sign", identity.as_deref().unwrap_or("-")]);
        if identity.is_some() {
            c.args(["--timestamp", "--options", "runtime", "--entitlements"])
                .arg(root().join("packaging/macos/entitlements.plist"));
        }
        run(c.arg(path))
    };
    // Nested programs first, the bundle last.
    for name in ["yt-dlp", "deno", "ffmpeg", "ffprobe"] {
        sign(&app.join("Resources/tools").join(name))?;
    }
    sign(&stage.join("YT Downloader.app"))?;

    // The usual drag-to-install target.
    run(Command::new("ln").args(["-s", "/Applications"]).arg(stage.join("Applications")))?;
    std::fs::create_dir_all(out)?;
    let dmg = out.join(format!("YT-Downloader-{version}-macos-{arch}.dmg"));
    run(Command::new("hdiutil")
        .args(["create", "-volname", "YT Downloader", "-fs", "HFS+", "-format", "UDZO", "-ov", "-srcfolder"])
        .arg(&stage)
        .arg(&dmg))
}

/// Server, frontend and tools, ready to run or to build into a container.
pub fn web(tools: &Path, version: &str, arch: &str, out: &Path) -> Result {
    let name = format!("YT-Downloader-{version}-web-linux-{arch}");
    let stage = target_dir().join("package/web");
    fresh(&stage)?;
    let dir = stage.join(&name);
    std::fs::create_dir_all(&dir)?;
    std::fs::copy(release_binary("ytdl-server"), dir.join("ytdl-server"))?;
    executable(&dir.join("ytdl-server"))?;
    copy_dir(&root().join("dist/web"), &dir.join("web"))?;
    copy_dir(tools, &dir.join("tools"))?;
    for file in ["Dockerfile", "docker-compose.yml", "README.md", "yt-downloader.service"] {
        write(dir.join(file), &template(&format!("web/{file}"), version)?)?;
    }
    std::fs::copy(root().join("THIRD_PARTY_NOTICES.md"), dir.join("THIRD_PARTY_NOTICES.md"))?;
    let out = std::path::absolute(out)?;
    std::fs::create_dir_all(&out)?;
    run(Command::new("tar").current_dir(&stage).arg("-czf").arg(out.join(format!("{name}.tar.gz"))).arg(&name))
}

/// `SHA256SUMS.txt` for everything in `dir`.
pub fn checksums(dir: &Path) -> Result {
    let mut names: Vec<_> = std::fs::read_dir(dir)?
        .filter_map(|e| e.ok())
        .filter(|e| e.path().is_file())
        .map(|e| e.file_name().to_string_lossy().into_owned())
        .filter(|n| n != "SHA256SUMS.txt")
        .collect();
    names.sort();
    let mut text = String::new();
    for name in &names {
        text += &format!("{}  {name}\n", sha256(&std::fs::read(dir.join(name))?));
    }
    print!("{text}");
    Ok(std::fs::write(dir.join("SHA256SUMS.txt"), text)?)
}

/// Fetches appimagetool for this machine into `target/`.
pub fn appimagetool() -> Result<PathBuf> {
    let arch = std::env::consts::ARCH;
    let path = target_dir().join(format!("appimagetool-{arch}.AppImage"));
    std::fs::create_dir_all(target_dir())?;
    let url = format!("https://github.com/AppImage/appimagetool/releases/download/1.9.1/appimagetool-{arch}.AppImage");
    std::fs::write(&path, get(&url)?)?;
    executable(&path)?;
    Ok(path)
}
