//! Android has no `python` program, only CPython's library. This is the small
//! program that turns the library back into a command, so the engine runs
//! yt-dlp there exactly as it runs the yt-dlp binary elsewhere. The APK ships
//! it as `libpython_exe.so`, the only kind of executable Android allows.
//! `PYTHONHOME` and `LD_LIBRARY_PATH` come from the app.

#[cfg(target_os = "android")]
fn main() -> std::process::ExitCode {
    use std::ffi::{CString, c_char, c_int};
    use std::os::unix::ffi::OsStringExt;

    type BytesMain = unsafe extern "C" fn(c_int, *mut *mut c_char) -> c_int;

    let args: Vec<CString> = std::env::args_os().filter_map(|a| CString::new(a.into_vec()).ok()).collect();
    let mut argv: Vec<*mut c_char> = args.iter().map(|a| a.as_ptr().cast_mut()).collect();
    argv.push(std::ptr::null_mut());

    // SAFETY: the names are NUL-terminated, the symbol has this signature in
    // CPython's stable ABI, and `argv` outlives the call.
    let code = unsafe {
        let library = libc::dlopen(c"libpython3.14.so".as_ptr(), libc::RTLD_NOW | libc::RTLD_GLOBAL);
        if library.is_null() {
            eprintln!("ERROR: Python couldn't be loaded");
            return std::process::ExitCode::FAILURE;
        }
        let symbol = libc::dlsym(library, c"Py_BytesMain".as_ptr());
        if symbol.is_null() {
            eprintln!("ERROR: Python has no entry point");
            return std::process::ExitCode::FAILURE;
        }
        let run: BytesMain = std::mem::transmute::<*mut libc::c_void, BytesMain>(symbol);
        run(args.len() as c_int, argv.as_mut_ptr())
    };
    std::process::ExitCode::from(u8::try_from(code).unwrap_or(1))
}

#[cfg(not(target_os = "android"))]
fn main() {
    eprintln!("this launcher is only used on Android");
}
