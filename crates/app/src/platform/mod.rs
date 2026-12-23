//! What differs between a desktop and a phone, behind one trait.

use std::path::{Path, PathBuf};
use ytdl_core::engine::Toolchain;
use ytdl_core::settings::Settings;
use ytdl_core::{Error, Mode};

#[cfg(target_os = "android")]
pub mod android;
#[cfg(not(target_os = "android"))]
pub mod desktop;

pub trait Platform: Send + Sync + 'static {
    fn toolchain(&self) -> Toolchain;

    /// Where preferences are kept, and the Python app's file to import once.
    fn settings_files(&self) -> (PathBuf, Option<PathBuf>);

    /// What to show as the output folder for `mode`.
    fn folder_label(&self, settings: &Settings, mode: Mode) -> String;

    /// The folder the engine writes finished files to and its scratch root.
    fn job_dirs(&self, settings: &Settings, mode: Mode) -> Result<(PathBuf, PathBuf), Error>;

    /// Called for each finished file; a phone moves it into shared storage.
    fn publish(&self, _file: &Path, _settings: &Settings, _mode: Mode) -> Result<(), Error> {
        Ok(())
    }

    /// Lets the user choose a folder; `done` runs on the UI thread.
    fn pick_folder(&self, current: &Settings, mode: Mode, done: Box<dyn FnOnce(String)>);

    fn open_folder(&self, settings: &Settings, mode: Mode) -> Result<(), Error>;

    /// Clipboard text, where the platform needs a paste button.
    fn paste(&self) -> Option<String> {
        None
    }

    /// Keeps work alive while the app is in the background (`None`: idle).
    fn background(&self, _status: Option<(&str, Option<f32>)>) {}

    /// Looks for a newer download engine. Blocking.
    fn update_engine(&self) -> Result<Option<String>, String>;
}
