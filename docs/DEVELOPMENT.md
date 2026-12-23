# Building and testing

Rust 1.92 or newer. Commands run from the repository root.

```sh
cargo test --workspace --exclude ytdl-web --features ytdl-core/engine
cargo clippy --workspace --exclude ytdl-web --all-targets --features ytdl-core/engine -- -D warnings
cargo clippy -p ytdl-web --target wasm32-unknown-unknown -- -D warnings
```

The tests use a stand-in yt-dlp and need no network. Tests against real YouTube
are ignored by default:

```sh
YTDL_TOOLS_DIR=/path/to/tools cargo test -p ytdl-core --features engine --test live -- --ignored
```

## Tools

The apps expect `yt-dlp`, `ffmpeg`, `ffprobe` and `deno` in one folder:

```sh
cargo xtask tools windows-x64 tools                  # Windows
scripts/build-native.sh linux-x64 native             # Linux and macOS first build FFmpeg
cargo xtask tools linux-x64 tools native             # (or: ... tools system, to use your own)
```

## Desktop

```sh
YTDL_TOOLS_DIR=$PWD/tools cargo run --release -p ytdl-app
YTDL_TOOLS_DIR=$PWD/tools cargo run --release -p ytdl-app -- --self-check
```

Linux needs `libfontconfig-dev` and `libxkbcommon-dev`. Installers:
`cargo build --release -p ytdl-app`, then `cargo xtask package
windows|linux|macos <tools> <version> ...` (run `cargo xtask` for the
arguments). Windows needs [Inno Setup 6](https://jrsoftware.org/isinfo.php),
Linux needs `dpkg-deb`, and the `.dmg` must be built on a Mac.

## Web

```sh
rustup target add wasm32-unknown-unknown
cargo install wasm-bindgen-cli --version 0.2.130 --locked   # must match Cargo.lock
cargo xtask web
cargo run --release -p ytdl-server        # with WEB_DIR=dist/web TOOLS_DIR=tools
```

## Android

Needed: JDK 17+, Gradle 9.9.4, the Android SDK (platform 36, build-tools 36.0.0,
NDK 27.3.13750724), `cargo install cargo-ndk --version 4.1.2`, and
`rustup target add aarch64-linux-android x86_64-linux-android`.

FFmpeg and QuickJS for Android are built on Linux (or taken from the `native-*`
artifacts of a workflow run) into `native/<abi>/`:

```sh
ANDROID_NDK_HOME=... scripts/build-native.sh android-arm64-v8a native/arm64-v8a
ANDROID_HOME=... ANDROID_NDK_HOME=... cargo xtask android native 3.0.0 dist/release
adb install dist/release/*arm64-v8a.apk
```

Set `GRADLE` if `gradle` is not on the PATH. `scripts/smoke-android.sh <apk>`
checks an APK on a running emulator.
