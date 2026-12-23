# Third-party components

The app's own code is in this repository. Release packages also contain these
programs and libraries, each under its own license and run or linked as noted.

| Component | Used for | License | Source |
| --- | --- | --- | --- |
| yt-dlp | Finding and downloading media | Unlicense. The standalone executables bundle GPLv3+ code and are GPLv3+ as a whole; Android uses the plain Python release | https://github.com/yt-dlp/yt-dlp |
| Deno | JavaScript runtime yt-dlp needs (desktop, web) | MIT | https://github.com/denoland/deno |
| QuickJS-NG | The same, on Android | MIT | https://github.com/quickjs-ng/quickjs |
| FFmpeg | Converting and joining media (separate program) | LGPL | https://ffmpeg.org — Windows: https://github.com/BtbN/FFmpeg-Builds (LGPL build); other platforms: `scripts/build-native.sh` |
| LAME | MP3 encoding, inside FFmpeg | LGPL 2.0+ | https://lame.sourceforge.io |
| CPython, with OpenSSL and SQLite | Runs yt-dlp on Android | PSF 2.0; Apache 2.0; public domain | https://www.python.org |
| Mozilla CA certificates (via curl.se) | HTTPS on Android | MPL 2.0 | https://curl.se/docs/caextract.html |
| Slint | Desktop and Android interface | Slint Royalty-free License 2.0 | https://slint.dev |
| Rust crates | See `Cargo.lock` | Mostly MIT / Apache 2.0 | https://crates.io |

The exact FFmpeg configuration is printed by `ffmpeg -version`, and the pinned
source versions and checksums are in `scripts/build-native.sh`.
