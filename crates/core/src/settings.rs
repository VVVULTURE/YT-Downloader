//! Preferences remembered between launches.
//! The playlist checkbox is deliberately not one of them: it starts unchecked.

use crate::model::{DEFAULT_AUDIO_KBPS, DEFAULT_MAX_HEIGHT, MediaFormat};
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Settings {
    /// Chosen output folders; `None` means the platform default.
    pub music_folder: Option<String>,
    pub video_folder: Option<String>,
    pub audio_kbps: u16,
    pub max_height: Option<u16>,
    pub max_mbps: Option<u16>,
    pub music_format: MediaFormat,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            music_folder: None,
            video_folder: None,
            audio_kbps: DEFAULT_AUDIO_KBPS,
            max_height: Some(DEFAULT_MAX_HEIGHT),
            max_mbps: None,
            music_format: MediaFormat::Mp3,
        }
    }
}

impl Settings {
    fn read(path: &Path) -> Option<Self> {
        serde_json::from_slice(&std::fs::read(path).ok()?).ok()
    }

    /// Loads `path`, else the Python app's file (same folder keys), else defaults.
    pub fn load(path: &Path, legacy: Option<PathBuf>) -> Self {
        Self::read(path).or_else(|| Self::read(&legacy?)).unwrap_or_default()
    }

    /// Writes through a temporary file so a crash can't leave half a file.
    pub fn save(&self, path: &Path) -> std::io::Result<()> {
        if let Some(dir) = path.parent() {
            std::fs::create_dir_all(dir)?;
        }
        let tmp = path.with_extension("tmp");
        std::fs::write(&tmp, serde_json::to_vec_pretty(self)?)?;
        std::fs::rename(tmp, path)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn round_trip_legacy_and_corrupt() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("sub/settings.json");
        let legacy = dir.path().join("old.json");
        assert_eq!(Settings::load(&path, None), Settings::default());

        std::fs::write(&legacy, r#"{"music_folder":"M","video_folder":"V"}"#).unwrap();
        let loaded = Settings::load(&path, Some(legacy.clone()));
        assert_eq!((loaded.music_folder.as_deref(), loaded.audio_kbps), (Some("M"), 320));

        let changed = Settings { audio_kbps: 128, max_height: None, ..loaded };
        changed.save(&path).unwrap();
        assert_eq!(Settings::load(&path, Some(legacy)), changed);

        std::fs::write(&path, "{broken").unwrap();
        assert_eq!(Settings::load(&path, None), Settings::default());
    }
}
