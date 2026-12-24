//! What the web server and the browser frontend say to each other, and the
//! progress events shared with the native apps.

use crate::Error;
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum Event {
    Searching,
    Selected {
        title: String,
    },
    Checking,
    Downloading {
        /// 0.0 to 1.0 for the current file, if its size is known.
        fraction: Option<f32>,
        /// Bytes per second.
        speed: Option<f64>,
        /// Seconds left.
        eta: Option<u64>,
        /// Position in a playlist, starting at 1.
        item: Option<u32>,
        items: Option<u32>,
    },
    Converting,
    FileDone {
        name: String,
    },
    Retrying {
        attempt: u32,
    },
}

impl Event {
    /// The status line every frontend shows.
    pub fn describe(&self) -> String {
        match self {
            Event::Searching => "Searching YouTube…".into(),
            Event::Selected { title } => format!("Found: {title}"),
            Event::Checking => "Checking available qualities…".into(),
            Event::Downloading { fraction, speed, eta, item, items } => {
                let mut s = String::from("Downloading");
                if let (Some(i), Some(n)) = (item, items) {
                    s += &format!(" {i}/{n}");
                }
                if let Some(f) = fraction {
                    s += &format!(": {:.0}%", f * 100.0);
                }
                if let Some(v) = speed.filter(|v| *v > 0.0) {
                    s += &format!(" · {:.1} MB/s", v / 1_000_000.0);
                }
                if let Some(t) = eta {
                    s += &format!(" · {}:{:02} left", t / 60, t % 60);
                }
                s
            }
            Event::Converting => "Converting…".into(),
            Event::FileDone { name } => format!("Saved {name}"),
            Event::Retrying { attempt } => format!("YouTube refused, retrying (attempt {attempt})…"),
        }
    }

    pub fn fraction(&self) -> Option<f32> {
        match self {
            Event::Downloading { fraction, .. } => *fraction,
            _ => None,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct JobCreated {
    pub id: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct FileInfo {
    pub name: String,
    pub size: u64,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "state", rename_all = "snake_case")]
pub enum JobState {
    Queued,
    Running {
        event: Option<Event>,
    },
    Done {
        files: Vec<FileInfo>,
        /// Playlist entries that could not be downloaded.
        failed: u32,
    },
    Failed {
        error: Error,
    },
}

impl JobState {
    pub fn is_final(&self) -> bool {
        matches!(self, JobState::Done { .. } | JobState::Failed { .. })
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Health {
    pub version: String,
    pub engine: Option<String>,
    pub ready: bool,
    pub ffmpeg: bool,
    pub js_runtime: Option<String>,
    pub cookies: bool,
    pub password_required: bool,
    /// Result of the opt-in live extraction test (`?probe=1`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub probe: Option<Result<Vec<u16>, Error>>,
}
