//! Android. The engine works in app-private storage; finished files are then
//! published to shared storage through the Java side (MediaStore or a folder
//! the user picked).

use super::Platform;
use jni::objects::{JClass, JObject, JString, JValue};
use jni::sys::jint;
use jni::{JNIEnv, JavaVM};
use slint::android::AndroidApp;
use std::cell::RefCell;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, OnceLock, PoisonError};
use ytdl_core::engine::{JsRuntime, Toolchain};
use ytdl_core::settings::Settings;
use ytdl_core::{Error, ErrorKind, Mode, updater};

/// Python's version, which names its folders.
const PYTHON: &str = "python3.14";

/// Cancels every running download; set once the interface exists.
static CANCEL_ALL: OnceLock<Box<dyn Fn() + Send + Sync>> = OnceLock::new();

pub fn on_cancel_all(handler: impl Fn() + Send + Sync + 'static) {
    let _ = CANCEL_ALL.set(Box::new(handler));
}

type FolderPicked = Box<dyn FnOnce(String)>;

thread_local! {
    /// Waiting for the folder chooser; lives on the interface thread.
    static PICKING: RefCell<Option<FolderPicked>> = const { RefCell::new(None) };
}

/// Readable names of user-picked folders, by their `content://` address.
static LABELS: Mutex<Vec<(String, String)>> = Mutex::new(Vec::new());

pub struct Android {
    app: AndroidApp,
    files: PathBuf,
    cache: PathBuf,
    native_libs: PathBuf,
}

fn tool_error(message: &str, details: impl std::fmt::Display) -> Error {
    Error::new(ErrorKind::ToolMissing, message).with_details(details.to_string())
}

fn kind(mode: Mode) -> jint {
    jint::from(mode == Mode::Video)
}

fn tree(settings: &Settings, mode: Mode) -> String {
    match mode {
        Mode::Music => settings.music_folder.clone(),
        Mode::Video => settings.video_folder.clone(),
    }
    .unwrap_or_default()
}

impl Android {
    pub fn new(app: AndroidApp) -> Result<Arc<Self>, Error> {
        let mut this = Self { app, files: PathBuf::new(), cache: PathBuf::new(), native_libs: PathBuf::new() };
        this.files = this.string("filesDir", &[])?.into();
        this.cache = this.string("cacheDirPath", &[])?.into();
        this.native_libs = this.string("nativeLibDir", &[])?.into();
        // Whatever a previous run was doing is gone.
        let _ = std::fs::remove_dir_all(this.cache.join("jobs"));
        Ok(Arc::new(this))
    }

    /// Runs `f` with a JNI environment and the activity object.
    fn java<T>(&self, f: impl FnOnce(&mut JNIEnv, &JObject) -> jni::errors::Result<T>) -> Result<T, Error> {
        let run = || -> jni::errors::Result<T> {
            // SAFETY: both pointers come from android-activity and stay valid
            // while the app object exists.
            let vm = unsafe { JavaVM::from_raw(self.app.vm_as_ptr().cast()) }?;
            let mut env = vm.attach_current_thread_permanently()?;
            let activity = unsafe { JObject::from_raw(self.app.activity_as_ptr().cast()) };
            let result = env.with_local_frame(16, |env| f(env, &activity));
            if env.exception_check()? {
                env.exception_describe()?;
                env.exception_clear()?;
            }
            result
        };
        run().map_err(|e| Error::new(ErrorKind::Other, "An Android system call failed.").with_details(e.to_string()))
    }

    /// Calls a Java method taking strings and returning a string.
    fn string(&self, method: &str, args: &[&str]) -> Result<String, Error> {
        self.java(|env, activity| {
            let strings = args.iter().map(|a| env.new_string(a)).collect::<jni::errors::Result<Vec<_>>>()?;
            let values: Vec<JValue> = strings.iter().map(|s| JValue::Object(s)).collect();
            let signature = format!("({})Ljava/lang/String;", "Ljava/lang/String;".repeat(args.len()));
            let result = env.call_method(activity, method, signature, &values)?.l()?;
            if result.is_null() {
                return Ok(String::new());
            }
            Ok(env.get_string(&JString::from(result))?.into())
        })
    }

    pub fn log(&self, message: &str) {
        let _ = self.string("log", &[message]);
    }

    /// The test address passed with `adb shell am start -e selfcheck <url>`.
    pub fn self_check_request(&self) -> Option<String> {
        let value = self.string("selfCheckRequest", &[]).ok()?;
        (!value.is_empty()).then_some(value)
    }

    fn engine_path(&self) -> PathBuf {
        self.files.join("engine").join("yt-dlp")
    }

    /// Unpacks Python and the bundled yt-dlp from the APK after an install or
    /// upgrade. Blocking.
    pub fn prepare(&self) -> Result<(), Error> {
        // The startup update check and a first download can both get here.
        static UNPACKING: Mutex<()> = Mutex::new(());
        let _one_at_a_time = UNPACKING.lock().unwrap_or_else(PoisonError::into_inner);
        let fail = |e: &dyn std::fmt::Display| tool_error("The app's components couldn't be unpacked.", e);
        let read_asset = |name: &str| -> Result<Vec<u8>, Error> {
            let name = std::ffi::CString::new(name).map_err(|e| fail(&e))?;
            let mut asset = self.app.asset_manager().open(&name).ok_or_else(|| fail(&"missing asset"))?;
            let mut data = Vec::new();
            asset.read_to_end(&mut data).map_err(|e| fail(&e))?;
            Ok(data)
        };
        let stamp = self.files.join("assets.stamp");
        let wanted = read_asset("stamp")?;
        if std::fs::read(&stamp).is_ok_and(|have| have == wanted) {
            return Ok(());
        }
        let home = self.files.join("python");
        let _ = std::fs::remove_dir_all(&home);
        zip::ZipArchive::new(std::io::Cursor::new(read_asset("python.zip")?))
            .and_then(|mut z| z.extract(&home))
            .map_err(|e| fail(&e))?;
        std::fs::write(self.files.join("cacert.pem"), read_asset("cacert.pem")?).map_err(|e| fail(&e))?;
        // The bundled engine replaces whatever an older version had fetched.
        let engine = self.engine_path();
        std::fs::create_dir_all(self.files.join("engine")).map_err(|e| fail(&e))?;
        std::fs::write(&engine, read_asset("yt-dlp")?).map_err(|e| fail(&e))?;
        let _ = std::fs::remove_file(engine.with_extension("version"));
        std::fs::write(stamp, wanted).map_err(|e| fail(&e))
    }
}

impl Platform for Android {
    fn toolchain(&self) -> Toolchain {
        if let Err(e) = self.prepare() {
            self.log(&format!("{e}: {}", e.details));
        }
        let lib = |name: &str| self.native_libs.join(name);
        let text = |p: &Path| p.to_string_lossy().into_owned();
        Toolchain {
            ytdlp: lib("libpython_exe.so"),
            ytdlp_prefix: vec![text(&self.engine_path())],
            ffmpeg: Some(lib("libffmpeg.so")),
            js_runtime: Some(JsRuntime::QuickJs(lib("libqjs.so"))),
            cookies: None,
            cache_dir: Some(self.cache.join("yt-dlp")),
            env: vec![
                ("PYTHONHOME".into(), text(&self.files.join("python"))),
                ("PYTHONPATH".into(), text(&self.files.join("python/lib").join(PYTHON).join("lib-dynload"))),
                ("PYTHONDONTWRITEBYTECODE".into(), "1".into()),
                ("LD_LIBRARY_PATH".into(), text(&self.native_libs)),
                ("SSL_CERT_FILE".into(), text(&self.files.join("cacert.pem"))),
                ("HOME".into(), text(&self.files)),
                ("TMPDIR".into(), text(&self.cache)),
            ],
        }
    }

    fn settings_files(&self) -> (PathBuf, Option<PathBuf>) {
        (self.files.join("settings.json"), None)
    }

    fn folder_label(&self, settings: &Settings, mode: Mode) -> String {
        let chosen = tree(settings, mode);
        if chosen.is_empty() {
            return match mode {
                Mode::Music => "Music/YT-Music".into(),
                Mode::Video => "Movies/YT-Videos".into(),
            };
        }
        let mut labels = LABELS.lock().unwrap_or_else(PoisonError::into_inner);
        if let Some((_, label)) = labels.iter().find(|(uri, _)| *uri == chosen) {
            return label.clone();
        }
        let label = self.string("folderLabel", &[&chosen]).unwrap_or_else(|_| chosen.clone());
        labels.push((chosen, label.clone()));
        label
    }

    fn job_dirs(&self, _settings: &Settings, mode: Mode) -> Result<(PathBuf, PathBuf), Error> {
        let base = self.cache.join("jobs").join(if mode == Mode::Music { "music" } else { "video" });
        let _ = std::fs::remove_dir_all(&base);
        Ok((base.join("out"), base.join("tmp")))
    }

    fn publish(&self, file: &Path, settings: &Settings, mode: Mode) -> Result<(), Error> {
        let video = if mode == Mode::Video || file.extension().is_some_and(|e| e == "mp4") { "1" } else { "0" };
        let problem = self.string("publish", &[&file.to_string_lossy(), video, &tree(settings, mode)])?;
        if !problem.is_empty() {
            return Err(
                Error::new(ErrorKind::Storage, "The download couldn't be saved to your storage.").with_details(problem)
            );
        }
        let _ = std::fs::remove_file(file);
        Ok(())
    }

    fn pick_folder(&self, _current: &Settings, mode: Mode, done: Box<dyn FnOnce(String)>) {
        PICKING.with(|p| *p.borrow_mut() = Some(done));
        let _ = self.java(|env, activity| {
            env.call_method(activity, "pickFolder", "(I)V", &[JValue::Int(kind(mode))]).map(drop)
        });
    }

    fn open_folder(&self, settings: &Settings, mode: Mode) -> Result<(), Error> {
        let video = if mode == Mode::Video { "1" } else { "0" };
        let problem = self.string("openFolder", &[video, &tree(settings, mode)])?;
        if problem.is_empty() {
            return Ok(());
        }
        Err(Error::new(ErrorKind::Storage, "No app on this device can show that folder. Use your Files app.")
            .with_details(problem))
    }

    fn paste(&self) -> Option<String> {
        self.string("pasteText", &[]).ok().filter(|s| !s.is_empty())
    }

    fn background(&self, status: Option<(&str, Option<f32>)>) {
        let (active, text, percent) = match status {
            Some((text, fraction)) => (true, text, fraction.map_or(-1, |f| (f * 100.0) as jint)),
            None => (false, "", -1),
        };
        let _ = self.java(|env, activity| {
            let text = env.new_string(text)?;
            env.call_method(
                activity,
                "setBusy",
                "(ZLjava/lang/String;I)V",
                &[JValue::Bool(active.into()), JValue::Object(&text), JValue::Int(percent)],
            )
            .map(drop)
        });
    }

    fn update_engine(&self) -> Result<Option<String>, String> {
        self.prepare().map_err(|e| e.details)?;
        updater::update(&self.engine_path(), false)
    }
}

/// Java: the folder chooser returned (an empty address if dismissed).
#[unsafe(no_mangle)]
pub extern "system" fn Java_io_github_vvvulture_ytdownloader_MainActivity_nativeFolderPicked<'a>(
    mut env: JNIEnv<'a>,
    _class: JClass<'a>,
    uri: JString<'a>,
) {
    let uri: String = env.get_string(&uri).map(Into::into).unwrap_or_default();
    let _ = slint::invoke_from_event_loop(move || {
        if let Some(done) = PICKING.with(|p| p.borrow_mut().take())
            && !uri.is_empty()
        {
            done(uri);
        }
    });
}

/// Java: "Cancel" in the notification, or the app was swiped away.
#[unsafe(no_mangle)]
pub extern "system" fn Java_io_github_vvvulture_ytdownloader_MainActivity_nativeCancelAll<'a>(
    _env: JNIEnv<'a>,
    _class: JClass<'a>,
) {
    if let Some(cancel) = CANCEL_ALL.get() {
        cancel();
    }
}
