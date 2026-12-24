// No console window behind the app on Windows.
#![cfg_attr(all(windows, not(debug_assertions)), windows_subsystem = "windows")]

#[cfg(not(target_os = "android"))]
fn main() -> std::process::ExitCode {
    ytdl_app::run_desktop()
}

// On Android the system loads the library instead; this binary is unused.
#[cfg(target_os = "android")]
fn main() {}
