//! The native app. `main.rs` starts it on desktop; Android loads this library
//! and calls `android_main`.

mod controller;
mod platform;

slint::include_modules!();

#[cfg(not(target_os = "android"))]
pub use desktop_entry::run_desktop;

#[cfg(not(target_os = "android"))]
mod desktop_entry {
    use crate::controller::Controller;
    use crate::platform::Platform;
    use crate::platform::desktop::Desktop;
    use slint::ComponentHandle;
    use std::process::ExitCode;
    use std::sync::Arc;
    use std::time::Duration;

    /// `--self-check [URL]`: verify the installed tools without a window.
    fn self_check(url: Option<String>) -> ExitCode {
        let tools = Desktop::new().toolchain();
        let work = std::env::temp_dir().join(format!("ytdl-self-check-{}", std::process::id()));
        let result = tokio::runtime::Runtime::new()
            .map_err(|e| e.to_string())
            .and_then(|rt| rt.block_on(ytdl_core::engine::self_check(&tools, &work, url.as_deref())));
        let _ = std::fs::remove_dir_all(&work);
        match result {
            Ok(report) => {
                println!("SELFCHECK PASS: {report}");
                ExitCode::SUCCESS
            }
            Err(error) => {
                println!("SELFCHECK FAIL: {error}");
                ExitCode::FAILURE
            }
        }
    }

    pub fn run_desktop() -> ExitCode {
        let mut args = std::env::args().skip(1);
        if args.next().as_deref() == Some("--self-check") {
            return self_check(args.next());
        }
        let run = || -> Result<(), Box<dyn std::error::Error>> {
            let controller = Controller::new(Arc::new(Desktop::new()))?;
            controller.window.run()?;
            // Closing the window stops downloads and their child processes.
            controller.running.cancel_all();
            let deadline = std::time::Instant::now() + Duration::from_secs(3);
            while controller.running.any() && std::time::Instant::now() < deadline {
                controller.runtime().block_on(tokio::time::sleep(Duration::from_millis(20)));
            }
            Ok(())
        };
        match run() {
            Ok(()) => ExitCode::SUCCESS,
            Err(error) => {
                eprintln!("YT Downloader couldn't start: {error}");
                ExitCode::FAILURE
            }
        }
    }
}

#[cfg(target_os = "android")]
#[unsafe(no_mangle)]
fn android_main(app: slint::android::AndroidApp) {
    use crate::controller::Controller;
    use crate::platform::Platform;
    use crate::platform::android::{Android, on_cancel_all};
    use slint::ComponentHandle;

    // The system can start a second activity in a process that still has one;
    // the interface can only be created once, so start over cleanly.
    if slint::android::init(app.clone()).is_err() {
        std::process::exit(0);
    }
    let run = || -> Result<(), Box<dyn std::error::Error>> {
        let platform = Android::new(app)?;
        let controller = Controller::new(platform.clone())?;
        let running = controller.running.clone();
        on_cancel_all(move || running.cancel_all());

        if let Some(url) = platform.self_check_request() {
            let platform = platform.clone();
            controller.runtime().spawn(async move {
                let settings = ytdl_core::settings::Settings::default();
                let result = match platform.prepare() {
                    Err(e) => Err(format!("{e}: {}", e.details)),
                    Ok(()) => {
                        let tools = platform.toolchain();
                        let (work, _) = platform.job_dirs(&settings, ytdl_core::Mode::Music).unwrap_or_default();
                        let url = (url != "offline").then_some(url.as_str());
                        let checked = ytdl_core::engine::self_check(&tools, &work, url).await;
                        // Publishing to shared storage is part of the check.
                        checked.and_then(|report| {
                            platform
                                .publish(&work.join("tone.mp3"), &settings, ytdl_core::Mode::Music)
                                .map(|()| format!("{report}; published to Music ok"))
                                .map_err(|e| format!("publish: {}", e.details))
                        })
                    }
                };
                platform.log(&match result {
                    Ok(report) => format!("SELFCHECK PASS: {report}"),
                    Err(error) => format!("SELFCHECK FAIL: {error}"),
                });
            });
        }
        controller.window.run()?;
        controller.running.cancel_all();
        Ok(())
    };
    if let Err(error) = run() {
        eprintln!("YT Downloader couldn't start: {error}");
    }
    // Nothing is left to do, and a restart needs a fresh process.
    std::process::exit(0);
}
