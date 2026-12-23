//! Connects the interface to the engine.

use crate::platform::Platform;
use crate::{AppWindow, Status, Tone};
use slint::{ComponentHandle, Weak};
use std::cell::RefCell;
use std::path::PathBuf;
use std::rc::Rc;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use tokio::runtime::Runtime;
use ytdl_core::engine::{self, CancellationToken, JobOptions};
use ytdl_core::model::{AUDIO_KBPS_CHOICES, HEIGHT_CHOICES, VIDEO_MBPS_CHOICES};
use ytdl_core::protocol::Event;
use ytdl_core::settings::Settings;
use ytdl_core::{DownloadRequest, Error, ErrorKind, MediaFormat, Mode};

const MODES: [Mode; 2] = [Mode::Music, Mode::Video];

/// Running downloads, one per tab. Shared so that a notification button or a
/// closing window can cancel them.
#[derive(Clone, Default)]
pub struct Running(Arc<Mutex<[Option<CancellationToken>; 2]>>);

impl Running {
    fn lock(&self) -> MutexGuard<'_, [Option<CancellationToken>; 2]> {
        self.0.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn tab(mode: Mode) -> usize {
        usize::from(mode == Mode::Video)
    }

    pub fn any(&self) -> bool {
        self.lock().iter().any(Option::is_some)
    }

    pub fn cancel_all(&self) {
        self.lock().iter().flatten().for_each(CancellationToken::cancel);
    }
}

fn status(text: impl Into<slint::SharedString>, tone: Tone, progress: Option<f32>) -> Status {
    Status { text: text.into(), tone, progress: progress.unwrap_or(-1.0), busy: tone == Tone::Busy }
}

fn set_status(ui: &AppWindow, mode: Mode, value: Status) {
    match mode {
        Mode::Music => ui.set_m_status(value),
        Mode::Video => ui.set_v_status(value),
    }
}

fn show_error(ui: &AppWindow, error: &Error) {
    let title = match error.kind {
        ErrorKind::ResolutionUnavailable => "Resolution Unavailable",
        ErrorKind::Storage => "Folder Problem",
        ErrorKind::ToolMissing => "Component Missing",
        _ => "Download Error",
    };
    let mut text = error.message.clone();
    if !error.details.is_empty() {
        text += &format!("\n\nDetails:\n{}", error.details);
    }
    ui.set_error_title(title.into());
    ui.set_error_text(text.into());
}

/// What the form for `mode` currently asks for.
fn read_form(ui: &AppWindow, mode: Mode) -> DownloadRequest {
    let (link, name, title, playlist) = match mode {
        Mode::Music => (ui.get_m_link(), ui.get_m_name(), ui.get_m_title(), ui.get_m_playlist()),
        Mode::Video => (ui.get_v_link(), ui.get_v_name(), ui.get_v_title(), ui.get_v_playlist()),
    };
    let preferences = read_preferences(ui);
    DownloadRequest {
        mode,
        format: preferences.music_format,
        link: link.into(),
        name: name.into(),
        title: title.into(),
        max_height: preferences.max_height,
        max_mbps: preferences.max_mbps,
        audio_kbps: preferences.audio_kbps,
        playlist,
    }
    .normalized()
}

fn pick<T: Copy>(choices: &[T], index: i32) -> Option<T> {
    choices.get(usize::try_from(index).ok()?).copied()
}

/// The quality choices as settings. Folders are filled in by the caller.
fn read_preferences(ui: &AppWindow) -> Settings {
    Settings {
        music_folder: None,
        video_folder: None,
        audio_kbps: pick(&AUDIO_KBPS_CHOICES, ui.get_m_bitrate()).unwrap_or(320),
        // Index 0 is "Best"; the last bitrate position is "Max".
        max_height: pick(&HEIGHT_CHOICES, ui.get_v_resolution() - 1),
        max_mbps: pick(&VIDEO_MBPS_CHOICES, ui.get_v_bitrate()),
        music_format: if ui.get_m_format() == 1 { MediaFormat::Mp4 } else { MediaFormat::Mp3 },
    }
}

fn index_of<T: PartialEq>(choices: &[T], value: &T) -> Option<i32> {
    choices.iter().position(|c| c == value).map(|i| i as i32)
}

fn show_preferences(ui: &AppWindow, s: &Settings) {
    ui.set_m_format(i32::from(s.music_format == MediaFormat::Mp4));
    ui.set_m_bitrate(index_of(&AUDIO_KBPS_CHOICES, &s.audio_kbps).unwrap_or(4));
    ui.set_v_resolution(s.max_height.and_then(|h| index_of(&HEIGHT_CHOICES, &h)).map_or(0, |i| i + 1));
    ui.set_v_bitrate(
        s.max_mbps.and_then(|m| index_of(&VIDEO_MBPS_CHOICES, &m)).unwrap_or(VIDEO_MBPS_CHOICES.len() as i32),
    );
}

struct State {
    platform: Arc<dyn Platform>,
    runtime: Runtime,
    settings: RefCell<Settings>,
    settings_file: PathBuf,
    running: Running,
}

impl State {
    fn show_folders(&self, ui: &AppWindow) {
        let settings = self.settings.borrow();
        ui.set_music_folder(self.platform.folder_label(&settings, Mode::Music).into());
        ui.set_video_folder(self.platform.folder_label(&settings, Mode::Video).into());
    }

    fn save(&self, ui: &AppWindow) {
        let _ = self.settings.borrow().save(&self.settings_file).map_err(|e| {
            show_error(
                ui,
                &Error::new(ErrorKind::Storage, "Your preferences couldn't be saved.").with_details(e.to_string()),
            );
        });
    }

    fn start(self: &Rc<Self>, ui: &AppWindow, mode: Mode) {
        let request = read_form(ui, mode);
        if request.link.is_empty() && request.name.is_empty() && request.title.is_empty() {
            return set_status(ui, mode, status("Please provide at least a URL or search terms.", Tone::Bad, None));
        }
        let cancel = CancellationToken::new();
        {
            let mut running = self.running.lock();
            let slot = &mut running[Running::tab(mode)];
            if slot.is_some() {
                return;
            }
            *slot = Some(cancel.clone());
        }
        let first = if request.link.is_empty() { "Searching YouTube…" } else { "Starting…" };
        set_status(ui, mode, status(first, Tone::Busy, None));
        self.platform.background(Some((first, None)));

        let platform = self.platform.clone();
        let settings = self.settings.borrow().clone();
        let running = self.running.clone();
        let window = ui.as_weak();
        self.runtime.spawn(async move {
            let result = download(&*platform, &settings, request, &cancel, &window, mode).await;
            running.lock()[Running::tab(mode)] = None;
            if !running.any() {
                platform.background(None);
            }
            let _ = window.upgrade_in_event_loop(move |ui| finish(&ui, mode, result));
        });
    }
}

/// Runs one job off the UI thread. Returns the files saved and failures.
async fn download(
    platform: &dyn Platform,
    settings: &Settings,
    request: DownloadRequest,
    cancel: &CancellationToken,
    window: &Weak<AppWindow>,
    mode: Mode,
) -> Result<(usize, u32), Error> {
    let tools = platform.toolchain();
    let (out_dir, temp_dir) = platform.job_dirs(settings, mode)?;
    let options = JobOptions::new(out_dir.clone(), temp_dir);
    let mut publish_error = None;
    let mut percent = None;
    let outcome = engine::run(&tools, request, &options, cancel, |event| {
        if let Event::FileDone { name } = &event
            && let Err(e) = platform.publish(&out_dir.join(name), settings, mode)
        {
            publish_error = Some(e);
        }
        let (text, fraction) = (event.describe(), event.fraction());
        // Notifications are rate limited by the system: send whole percents.
        let now = fraction.map(|f| (f * 100.0) as u32);
        if now != percent || fraction.is_none() {
            percent = now;
            platform.background(Some((&text, fraction)));
        }
        let _ = window.upgrade_in_event_loop(move |ui| set_status(&ui, mode, status(text, Tone::Busy, fraction)));
    })
    .await?;
    match publish_error {
        Some(error) => Err(error),
        None => Ok((outcome.files.len(), outcome.failed)),
    }
}

fn finish(ui: &AppWindow, mode: Mode, result: Result<(usize, u32), Error>) {
    match result {
        Ok((files, failed)) => {
            let mut text = String::from("Finished");
            if files > 1 || failed > 0 {
                text += &format!(": {files} files saved");
            }
            if failed > 0 {
                text += &format!(", {failed} failed");
            }
            set_status(ui, mode, status(text, Tone::Good, None));
        }
        Err(e) if e.kind == ErrorKind::Cancelled => set_status(ui, mode, status("Cancelled", Tone::Idle, None)),
        Err(e) => {
            set_status(ui, mode, status(format!("ERROR: {}", e.message), Tone::Bad, None));
            show_error(ui, &e);
        }
    }
}

/// Builds the window, wires it up and returns what keeps it working.
pub struct Controller {
    pub window: AppWindow,
    pub running: Running,
    state: Rc<State>,
}

impl Controller {
    pub fn new(platform: Arc<dyn Platform>) -> Result<Self, Box<dyn std::error::Error>> {
        let window = AppWindow::new()?;
        window.set_version(env!("CARGO_PKG_VERSION").into());
        window.set_mobile(cfg!(target_os = "android"));

        let (settings_file, legacy) = platform.settings_files();
        let settings = Settings::load(&settings_file, legacy);
        show_preferences(&window, &settings);

        let runtime = tokio::runtime::Builder::new_multi_thread().worker_threads(2).enable_all().build()?;
        let state = Rc::new(State {
            platform,
            runtime,
            settings: RefCell::new(settings),
            settings_file,
            running: Running::default(),
        });
        state.show_folders(&window);
        wire(&window, &state);

        // Keep the engine current without holding up the window.
        let platform = state.platform.clone();
        let weak = window.as_weak();
        state.runtime.spawn_blocking(move || {
            if let Ok(Some(version)) = platform.update_engine() {
                let _ = weak.upgrade_in_event_loop(move |ui| {
                    for (mode, current) in [(Mode::Music, ui.get_m_status()), (Mode::Video, ui.get_v_status())] {
                        if !current.busy {
                            let text = format!("Downloader core updated to {version}.");
                            set_status(&ui, mode, status(text, Tone::Idle, None));
                        }
                    }
                });
            }
        });
        Ok(Self { window, running: state.running.clone(), state })
    }

    pub fn runtime(&self) -> &Runtime {
        &self.state.runtime
    }
}

fn wire(window: &AppWindow, state: &Rc<State>) {
    // Each callback holds the window weakly, or it would never be freed.
    macro_rules! on {
        ($setter:ident, |$ui:ident, $state:ident $(, $arg:ident)?| $body:block) => {{
            let weak = window.as_weak();
            let $state = state.clone();
            window.$setter(move |$($arg)?| {
                if let Some($ui) = weak.upgrade() $body
            });
        }};
    }
    let mode_of = |tab: i32| MODES[usize::from(tab == 1)];

    on!(on_download, |ui, state, tab| { state.start(&ui, mode_of(tab)) });
    on!(on_cancel, |ui, state, tab| {
        if let Some(token) = &state.running.lock()[Running::tab(mode_of(tab))] {
            token.cancel();
            set_status(&ui, mode_of(tab), status("Cancelling…", Tone::Busy, None));
        }
    });
    on!(on_paste, |ui, state, tab| {
        if let Some(text) = state.platform.paste() {
            match mode_of(tab) {
                Mode::Music => ui.set_m_link(text.into()),
                Mode::Video => ui.set_v_link(text.into()),
            }
        }
    });
    on!(on_preferences_changed, |ui, state| {
        {
            let mut settings = state.settings.borrow_mut();
            *settings = Settings {
                music_folder: settings.music_folder.take(),
                video_folder: settings.video_folder.take(),
                ..read_preferences(&ui)
            };
        }
        state.save(&ui);
    });
    on!(on_browse, |ui, state, tab| {
        let mode = mode_of(tab);
        let current = state.settings.borrow().clone();
        let (weak, st) = (ui.as_weak(), state.clone());
        state.platform.pick_folder(
            &current,
            mode,
            Box::new(move |folder| {
                let Some(ui) = weak.upgrade() else { return };
                {
                    let mut settings = st.settings.borrow_mut();
                    match mode {
                        Mode::Music => settings.music_folder = Some(folder),
                        Mode::Video => settings.video_folder = Some(folder),
                    }
                }
                st.save(&ui);
                st.show_folders(&ui);
            }),
        );
    });
    on!(on_open_folder, |ui, state, tab| {
        let settings = state.settings.borrow().clone();
        if let Err(e) = state.platform.open_folder(&settings, mode_of(tab)) {
            show_error(&ui, &e);
        }
    });
}
