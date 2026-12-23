use super::Platform;
use std::path::{Path, PathBuf};
use std::time::Duration;
use ytdl_core::engine::Toolchain;
use ytdl_core::settings::Settings;
use ytdl_core::{Error, ErrorKind, Mode, updater};

const APP_DIR: &str = "yt-downloader";

pub struct Desktop {
    tools_dir: PathBuf,
    data_dir: PathBuf,
}

fn home() -> PathBuf {
    dirs::home_dir().unwrap_or_else(|| PathBuf::from("."))
}

/// Looks next to the program, then where the Linux and macOS packages put it.
fn find_tools_dir() -> PathBuf {
    if let Some(dir) = std::env::var_os("YTDL_TOOLS_DIR") {
        return dir.into();
    }
    let exe_dir = std::env::current_exe().ok().and_then(|p| p.parent().map(Path::to_path_buf)).unwrap_or_default();
    ["tools", "../lib/yt-downloader/tools", "../Resources/tools"]
        .iter()
        .map(|p| exe_dir.join(p))
        .find(|p| p.is_dir())
        .unwrap_or_else(|| exe_dir.join("tools"))
}

fn storage(dir: &Path, e: &dyn std::fmt::Display) -> Error {
    Error::new(ErrorKind::Storage, "That folder can't be used.").with_details(format!("{}: {e}", dir.display()))
}

impl Desktop {
    pub fn new() -> Self {
        let data_dir = dirs::data_local_dir().unwrap_or_else(home).join(APP_DIR);
        Self { tools_dir: find_tools_dir(), data_dir }
    }

    fn managed_engine(&self) -> PathBuf {
        self.data_dir.join("engine").join(updater::asset_name())
    }

    fn folder(&self, settings: &Settings, mode: Mode) -> PathBuf {
        let (chosen, default) = match mode {
            Mode::Music => {
                (&settings.music_folder, dirs::audio_dir().unwrap_or_else(|| home().join("Music")).join("YT-Music"))
            }
            Mode::Video => {
                (&settings.video_folder, dirs::video_dir().unwrap_or_else(|| home().join("Videos")).join("YT-Videos"))
            }
        };
        chosen.as_ref().filter(|s| !s.is_empty()).map_or(default, PathBuf::from)
    }
}

/// Removes scratch folders a crashed run left behind.
fn remove_stale_partials(dir: &Path) {
    let Ok(entries) = std::fs::read_dir(dir) else { return };
    for entry in entries.flatten() {
        let ours = entry.file_name().to_string_lossy().starts_with(".ytdl-partial-");
        let old = entry
            .metadata()
            .and_then(|m| m.modified())
            .ok()
            .and_then(|t| t.elapsed().ok())
            .is_some_and(|age| age > Duration::from_secs(24 * 3600));
        if ours && old {
            let _ = std::fs::remove_dir_all(entry.path());
        }
    }
}

impl Platform for Desktop {
    fn toolchain(&self) -> Toolchain {
        let mut tools = Toolchain::from_dir(&self.tools_dir);
        let managed = self.managed_engine();
        if managed.is_file() {
            tools.ytdlp = managed;
        }
        tools.cache_dir = Some(self.data_dir.join("cache"));
        tools
    }

    fn settings_files(&self) -> (PathBuf, Option<PathBuf>) {
        let dir = dirs::config_dir().unwrap_or_else(home).join(APP_DIR);
        (dir.join("settings.json"), Some(home().join(".ytdl_app_settings.json")))
    }

    fn folder_label(&self, settings: &Settings, mode: Mode) -> String {
        self.folder(settings, mode).display().to_string()
    }

    fn job_dirs(&self, settings: &Settings, mode: Mode) -> Result<(PathBuf, PathBuf), Error> {
        let dir = self.folder(settings, mode);
        std::fs::create_dir_all(&dir).map_err(|e| storage(&dir, &e))?;
        remove_stale_partials(&dir);
        // Scratch files sit on the same disk, so finishing is a rename.
        Ok((dir.clone(), dir))
    }

    fn pick_folder(&self, current: &Settings, mode: Mode, done: Box<dyn FnOnce(String)>) {
        let dialog = rfd::AsyncFileDialog::new().set_directory(self.folder(current, mode));
        // Runs on the UI thread's own loop, as macOS requires.
        let _ = slint::spawn_local(async move {
            if let Some(folder) = dialog.pick_folder().await {
                done(folder.path().display().to_string());
            }
        });
    }

    fn open_folder(&self, settings: &Settings, mode: Mode) -> Result<(), Error> {
        let dir = self.folder(settings, mode);
        std::fs::create_dir_all(&dir).map_err(|e| storage(&dir, &e))?;
        open::that_detached(&dir).map_err(|e| storage(&dir, &e))
    }

    fn update_engine(&self) -> Result<Option<String>, String> {
        updater::update(&self.managed_engine(), false)
    }
}
