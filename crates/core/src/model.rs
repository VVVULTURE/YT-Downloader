use serde::{Deserialize, Serialize};

pub const AUDIO_KBPS_CHOICES: [u16; 5] = [128, 160, 192, 256, 320];
pub const DEFAULT_AUDIO_KBPS: u16 = 320;
/// Video bitrate caps in Mbit/s; "no cap" is `None`.
pub const VIDEO_MBPS_CHOICES: [u16; 7] = [2, 4, 6, 8, 12, 16, 20];
/// Resolution ceilings; "Best available" is `None`.
pub const HEIGHT_CHOICES: [u16; 6] = [2160, 1440, 1080, 720, 480, 360];
pub const DEFAULT_MAX_HEIGHT: u16 = 1080;

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Mode {
    #[default]
    Music,
    Video,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum MediaFormat {
    #[default]
    Mp3,
    Mp4,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct DownloadRequest {
    pub mode: Mode,
    /// Only meaningful in music mode; video mode always produces MP4.
    pub format: MediaFormat,
    /// A video URL, or free search text.
    pub link: String,
    /// Artist (music) or creator (video).
    pub name: String,
    /// Song (music) or title (video).
    pub title: String,
    pub max_height: Option<u16>,
    pub max_mbps: Option<u16>,
    pub audio_kbps: u16,
    /// Download the whole playlist when the link belongs to one.
    pub playlist: bool,
}

impl Default for DownloadRequest {
    fn default() -> Self {
        Self {
            mode: Mode::Music,
            format: MediaFormat::Mp3,
            link: String::new(),
            name: String::new(),
            title: String::new(),
            max_height: Some(DEFAULT_MAX_HEIGHT),
            max_mbps: None,
            audio_kbps: DEFAULT_AUDIO_KBPS,
            playlist: false,
        }
    }
}

impl DownloadRequest {
    /// Trims text and forces every option to one of the offered choices.
    pub fn normalized(mut self) -> Self {
        for s in [&mut self.link, &mut self.name, &mut self.title] {
            *s = s.trim().to_string();
        }
        if !AUDIO_KBPS_CHOICES.contains(&self.audio_kbps) {
            self.audio_kbps = DEFAULT_AUDIO_KBPS;
        }
        if self.max_height.is_some_and(|h| !HEIGHT_CHOICES.contains(&h)) {
            self.max_height = Some(DEFAULT_MAX_HEIGHT);
        }
        if self.max_mbps.is_some_and(|m| !VIDEO_MBPS_CHOICES.contains(&m)) {
            self.max_mbps = None;
        }
        if self.mode == Mode::Video {
            self.format = MediaFormat::Mp4;
        }
        self
    }

    pub fn wants_video(&self) -> bool {
        self.mode == Mode::Video || self.format == MediaFormat::Mp4
    }

    /// Resolution/bitrate limits belong to the Video tab. A music video (MP4
    /// from the Music tab) takes the best available, as the original app did.
    pub fn video_limits(&self) -> (Option<u16>, Option<u16>) {
        match self.mode {
            Mode::Video => (self.max_height, self.max_mbps),
            Mode::Music => (None, None),
        }
    }
}
