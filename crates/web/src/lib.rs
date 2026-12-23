//! The browser frontend: reads the form, runs a job on the server, shows its
//! progress and hands the finished file to the browser's own downloader, so
//! media never has to be held in page memory.
#![cfg(target_arch = "wasm32")]

use std::cell::RefCell;
use std::rc::Rc;
use wasm_bindgen::JsCast;
use wasm_bindgen::prelude::*;
use wasm_bindgen_futures::{JsFuture, spawn_local};
use web_sys::{
    Document, Element, EventSource, HtmlElement, HtmlInputElement, HtmlSelectElement, MessageEvent, Request,
    RequestInit, Response, Window,
};
use ytdl_core::model::{AUDIO_KBPS_CHOICES, VIDEO_MBPS_CHOICES};
use ytdl_core::protocol::{Health, JobCreated, JobState};
use ytdl_core::{DownloadRequest, Error, ErrorKind, MediaFormat, Mode};

/// Preferences key in `localStorage`.
const PREFERENCES: &str = "ytdl.preferences";

fn window() -> Window {
    web_sys::window().expect("runs in a page")
}

fn document() -> Document {
    window().document().expect("has a document")
}

fn element<T: JsCast>(id: &str) -> T {
    document()
        .get_element_by_id(id)
        .and_then(|e| e.dyn_into().ok())
        .unwrap_or_else(|| panic!("index.html is missing #{id}"))
}

fn input(id: &str) -> HtmlInputElement {
    element(id)
}

fn select(id: &str) -> HtmlSelectElement {
    element(id)
}

fn on(target: &web_sys::EventTarget, event: &str, handler: impl FnMut() + 'static) {
    let mut handler = handler;
    let closure = Closure::<dyn FnMut(web_sys::Event)>::new(move |_| handler());
    target.add_event_listener_with_callback(event, closure.as_ref().unchecked_ref()).expect("listener");
    closure.forget(); // lives as long as the page
}

fn storage(session: bool) -> Option<web_sys::Storage> {
    let w = window();
    if session { w.session_storage() } else { w.local_storage() }.ok().flatten()
}

fn choice<T: Copy>(id: &str, choices: &[T]) -> Option<T> {
    choices.get(input(id).value().parse::<usize>().ok()?).copied()
}

fn kbps() -> u16 {
    choice("m-bitrate", &AUDIO_KBPS_CHOICES).unwrap_or(320)
}

/// The slider's position past the last cap means "no cap".
fn mbps() -> Option<u16> {
    choice("v-bitrate", &VIDEO_MBPS_CHOICES)
}

fn render_sliders() {
    element::<Element>("m-bitrate-val").set_text_content(Some(&format!("{} kbps", kbps())));
    let video = mbps().map_or_else(|| "Max".to_string(), |m| format!("≤ {m} Mbps"));
    element::<Element>("v-bitrate-val").set_text_content(Some(&video));
    let mp4 = select("m-format").value() == "mp4";
    input("m-bitrate").set_disabled(mp4);
}

fn read_form(mode: Mode) -> DownloadRequest {
    let p = if mode == Mode::Music { "m" } else { "v" };
    let format = if select("m-format").value() == "mp4" { MediaFormat::Mp4 } else { MediaFormat::Mp3 };
    DownloadRequest {
        mode,
        format,
        link: input(&format!("{p}-link")).value(),
        name: input(&format!("{p}-name")).value(),
        title: input(&format!("{p}-title")).value(),
        max_height: select("v-resolution").value().parse().ok(),
        max_mbps: mbps(),
        audio_kbps: kbps(),
        playlist: input(&format!("{p}-playlist")).checked(),
    }
    .normalized()
}

/// Remembers the quality choices (never the playlist checkbox).
fn save_preferences() {
    let mut request = read_form(Mode::Video);
    request.format = if select("m-format").value() == "mp4" { MediaFormat::Mp4 } else { MediaFormat::Mp3 };
    let preferences =
        DownloadRequest { link: String::new(), name: String::new(), title: String::new(), playlist: false, ..request };
    if let (Some(s), Ok(json)) = (storage(false), serde_json::to_string(&preferences)) {
        let _ = s.set_item(PREFERENCES, &json);
    }
}

fn load_preferences() {
    let Some(json) = storage(false).and_then(|s| s.get_item(PREFERENCES).ok().flatten()) else { return };
    let Ok(p) = serde_json::from_str::<DownloadRequest>(&json) else { return };
    select("m-format").set_value(if p.format == MediaFormat::Mp4 { "mp4" } else { "mp3" });
    if let Some(i) = AUDIO_KBPS_CHOICES.iter().position(|v| *v == p.audio_kbps) {
        input("m-bitrate").set_value(&i.to_string());
    }
    select("v-resolution").set_value(&p.max_height.map_or_else(|| "best".into(), |h| h.to_string()));
    let i = p.max_mbps.and_then(|m| VIDEO_MBPS_CHOICES.iter().position(|v| *v == m));
    input("v-bitrate").set_value(&i.unwrap_or(VIDEO_MBPS_CHOICES.len()).to_string());
}

/// One tab's controls and the job it is following.
struct Panel {
    prefix: &'static str,
    mode: Mode,
    job: RefCell<Option<Follow>>,
}

struct Follow {
    id: String,
    source: EventSource,
    _on_message: Closure<dyn FnMut(MessageEvent)>,
    _on_error: Closure<dyn FnMut(web_sys::Event)>,
}

impl Panel {
    fn id(&self, part: &str) -> String {
        format!("{}-{part}", self.prefix)
    }

    fn status(&self, text: &str, color: &str) {
        let e: HtmlElement = element(&self.id("status"));
        e.set_text_content(Some(text));
        let _ = e.style().set_property("color", &format!("var(--{color})"));
    }

    fn progress(&self, fraction: Option<f32>) {
        let bar: HtmlElement = element(&self.id("progress"));
        bar.set_hidden(fraction.is_none());
        if let Some(f) = fraction
            && let Some(fill) = bar.first_element_child().and_then(|c| c.dyn_into::<HtmlElement>().ok())
        {
            let _ = fill.style().set_property("width", &format!("{:.1}%", f * 100.0));
        }
    }

    fn busy(&self, busy: bool) {
        element::<web_sys::HtmlButtonElement>(&self.id("download")).set_disabled(busy);
        element::<HtmlElement>(&self.id("cancel")).set_hidden(!busy);
    }

    fn session_key(&self) -> String {
        format!("ytdl.job.{}", self.prefix)
    }

    /// Stops listening; the job itself is untouched.
    fn unfollow(&self) -> Option<String> {
        let follow = self.job.borrow_mut().take()?;
        follow.source.close();
        follow.source.set_onmessage(None);
        follow.source.set_onerror(None);
        if let Some(s) = storage(true) {
            let _ = s.remove_item(&self.session_key());
        }
        // Dropping a closure while it runs is not allowed, so drop it later.
        let id = follow.id.clone();
        spawn_local(async move { drop(follow) });
        Some(id)
    }

    fn fail(&self, error: &Error) {
        self.unfollow();
        self.busy(false);
        self.progress(None);
        self.status(&format!("ERROR: {}", error.message), "red");
        if !error.details.is_empty() {
            web_sys::console::error_1(&error.details.as_str().into());
        }
    }

    fn follow(self: &Rc<Self>, id: String) {
        let Ok(source) = EventSource::new(&format!("/api/jobs/{id}/events")) else {
            return self.fail(&Error::new(ErrorKind::Other, "This browser can't follow the download."));
        };
        let panel = self.clone();
        let job_id = id.clone();
        let on_message = Closure::<dyn FnMut(MessageEvent)>::new(move |e: MessageEvent| {
            let state = e.data().as_string().and_then(|s| serde_json::from_str::<JobState>(&s).ok());
            if let Some(state) = state {
                panel.show(&job_id, state);
            }
        });
        let panel = self.clone();
        let on_error = Closure::<dyn FnMut(web_sys::Event)>::new(move |_| {
            let closed = panel.job.borrow().as_ref().is_some_and(|f| f.source.ready_state() == EventSource::CLOSED);
            if closed {
                panel.check_expired();
            } else {
                panel.status("Connection lost, reconnecting…", "yellow");
            }
        });
        source.set_onmessage(Some(on_message.as_ref().unchecked_ref()));
        source.set_onerror(Some(on_error.as_ref().unchecked_ref()));
        if let Some(s) = storage(true) {
            let _ = s.set_item(&self.session_key(), &id);
        }
        *self.job.borrow_mut() = Some(Follow { id, source, _on_message: on_message, _on_error: on_error });
        self.busy(true);
    }

    /// The event stream closed for good. Browsers also report that while a page
    /// is being left, so the job is only forgotten once the server says so.
    fn check_expired(self: &Rc<Self>) {
        let Some(id) = self.job.borrow().as_ref().map(|f| f.id.clone()) else { return };
        let panel = self.clone();
        spawn_local(async move {
            match send("GET", &format!("/api/jobs/{id}"), None).await {
                Ok((404, _)) => {
                    panel.fail(&Error::new(ErrorKind::Other, "That download has expired. Please start it again."))
                }
                Ok((200, _)) => {
                    // Still there: listen again (the stored id is kept).
                    // Taken first: `follow` borrows the slot again.
                    let old = panel.job.borrow_mut().take();
                    if let Some(follow) = old {
                        follow.source.close();
                        spawn_local(async move { drop(follow) });
                        panel.follow(id);
                    }
                }
                _ => panel.status("Connection lost. Reload the page to check on the download.", "red"),
            }
        });
    }

    fn show(&self, id: &str, state: JobState) {
        match state {
            JobState::Queued => self.status("Waiting for a free slot…", "yellow"),
            JobState::Running { event } => {
                if let Some(event) = event {
                    self.status(&event.describe(), "yellow");
                    self.progress(event.fraction());
                } else {
                    self.status("Starting…", "yellow");
                }
            }
            JobState::Failed { error } => self.fail(&error),
            JobState::Done { files, failed } => {
                self.unfollow();
                self.busy(false);
                self.progress(None);
                let failures = if failed > 0 { format!(" ({failed} could not be downloaded)") } else { String::new() };
                self.status(&format!("Finished{failures}"), "green");
                let single = files.len() == 1;
                let list: Element = element(&self.id("files"));
                let add = |href: String, label: &str, click: bool| {
                    let doc = document();
                    let (Ok(item), Ok(anchor)) = (doc.create_element("li"), doc.create_element("a")) else { return };
                    let anchor: web_sys::HtmlAnchorElement = anchor.unchecked_into();
                    anchor.set_href(&href);
                    anchor.set_text_content(Some(label));
                    let _ = anchor.set_attribute("download", "");
                    let _ = item.append_child(&anchor);
                    let _ = list.append_child(&item);
                    if click {
                        anchor.click();
                    }
                };
                if !single {
                    add(format!("/api/jobs/{id}/zip"), "Save everything as .zip", true);
                }
                for (i, f) in files.iter().enumerate() {
                    add(format!("/api/jobs/{id}/files/{i}"), &f.name, single);
                }
            }
        }
    }
}

/// `fetch`, returning the status and body text.
async fn send(method: &str, url: &str, body: Option<String>) -> Result<(u16, String), JsValue> {
    let init = RequestInit::new();
    init.set_method(method);
    if let Some(body) = &body {
        init.set_body(&JsValue::from_str(body));
    }
    let request = Request::new_with_str_and_init(url, &init)?;
    if body.is_some() {
        request.headers().set("content-type", "application/json")?;
        let password = input("password").value();
        if !password.is_empty() {
            request.headers().set("x-access-password", &password)?;
        }
    }
    let response: Response = JsFuture::from(window().fetch_with_request(&request)).await?.dyn_into()?;
    let text = JsFuture::from(response.text()?).await?.as_string().unwrap_or_default();
    Ok((response.status(), text))
}

fn start(panel: Rc<Panel>) {
    let request = read_form(panel.mode);
    if request.link.is_empty() && request.name.is_empty() && request.title.is_empty() {
        return panel.status("Please provide at least a URL or search terms.", "red");
    }
    element::<Element>(&panel.id("files")).set_text_content(None);
    panel.busy(true);
    element::<HtmlElement>(&panel.id("cancel")).set_hidden(true); // nothing to cancel yet
    panel.status("Sending request…", "yellow");
    spawn_local(async move {
        let body = serde_json::to_string(&request).unwrap_or_default();
        match send("POST", "/api/jobs", Some(body)).await {
            Ok((201, text)) => match serde_json::from_str::<JobCreated>(&text) {
                Ok(job) => panel.follow(job.id),
                Err(_) => panel.fail(&Error::new(ErrorKind::Other, "The server sent an unreadable reply.")),
            },
            Ok((status, text)) => panel.fail(
                &serde_json::from_str::<Error>(&text)
                    .unwrap_or_else(|_| Error::new(ErrorKind::Other, format!("Request failed ({status})."))),
            ),
            Err(_) => panel.fail(&Error::new(ErrorKind::Network, "Could not reach the server.")),
        }
    });
}

fn cancel(panel: &Panel) {
    let Some(id) = panel.unfollow() else { return };
    panel.busy(false);
    panel.progress(None);
    panel.status("Cancelled", "muted");
    spawn_local(async move {
        let _ = send("DELETE", &format!("/api/jobs/{id}"), None).await;
    });
}

fn show_health() {
    spawn_local(async {
        let line: HtmlElement = element("health-line");
        let health = match send("GET", "/api/health", None).await {
            Ok((200, text)) => serde_json::from_str::<Health>(&text).ok(),
            _ => None,
        };
        let text = match health {
            Some(h) if h.ready => {
                element::<HtmlElement>("password-row").set_hidden(!h.password_required);
                format!("Server ready — v{} · yt-dlp {}", h.version, h.engine.unwrap_or_default())
            }
            Some(_) => {
                let _ = line.style().set_property("color", "var(--red)");
                "Server is missing yt-dlp — downloads will fail. Check server logs.".into()
            }
            None => "Could not reach the server.".into(),
        };
        line.set_text_content(Some(&text));
    });
}

fn tabs() {
    let Ok(buttons) = document().query_selector_all(".tab-btn") else { return };
    for i in 0..buttons.length() {
        let Some(button) = buttons.item(i).and_then(|n| n.dyn_into::<HtmlElement>().ok()) else { continue };
        let tab = button.get_attribute("data-tab").unwrap_or_default();
        let this = button.clone();
        let all = buttons.clone();
        on(&button, "click", move || {
            for j in 0..all.length() {
                if let Some(b) = all.item(j).and_then(|n| n.dyn_into::<Element>().ok()) {
                    let _ = b.class_list().toggle_with_force("active", b == *this.as_ref());
                }
            }
            for name in ["music", "video"] {
                let panel: Element = element(&format!("panel-{name}"));
                let _ = panel.class_list().toggle_with_force("hidden", name != tab);
            }
        });
    }
}

#[wasm_bindgen(start)]
fn main() {
    tabs();
    load_preferences();
    render_sliders();
    for id in ["m-bitrate", "v-bitrate", "m-format", "v-resolution"] {
        let control: Element = element(id);
        on(&control, "input", || {
            render_sliders();
            save_preferences();
        });
    }
    for (prefix, mode) in [("m", Mode::Music), ("v", Mode::Video)] {
        let panel = Rc::new(Panel { prefix, mode, job: RefCell::new(None) });
        // Pick a running download back up after a reload.
        if let Some(id) = storage(true).and_then(|s| s.get_item(&panel.session_key()).ok().flatten()) {
            panel.follow(id);
        }
        let p = panel.clone();
        on(&element::<Element>(&panel.id("download")), "click", move || start(p.clone()));
        let p = panel.clone();
        on(&element::<Element>(&panel.id("cancel")), "click", move || cancel(&p));
    }
    show_health();
}
