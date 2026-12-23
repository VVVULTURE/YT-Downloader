# Architecture

| Folder | What it is |
| --- | --- |
| `crates/core` | Shared logic: requests, search scoring, format choice, link checks, errors, settings, and (feature `engine`) running yt-dlp and updating it |
| `crates/server` | Web backend: job queue, progress stream, file and zip delivery, limits |
| `crates/web` | Browser frontend, compiled to WebAssembly |
| `crates/app` | Desktop and Android app (Slint interface). Platform differences are behind the `Platform` trait in `src/platform/` |
| `crates/pylauncher` | Android only: a `python` executable over CPython's library |
| `android/` | Manifest, two Java classes and the Gradle project that packages the APK |
| `xtask/` | Build tool: web frontend, bundled programs, installers, APKs |
| `packaging/` | Installer, container and release-note templates |
| `scripts/` | FFmpeg/QuickJS build, smoke tests, Windows signing |

## Engine

Extraction is done by [yt-dlp](https://github.com/yt-dlp/yt-dlp), run as a
separate program; FFmpeg converts and joins media. Keeping yt-dlp external is
deliberate: YouTube changes often, and it is the maintained way to keep up. Only
`crates/core/src/engine` knows how it is invoked, so it can be updated or
replaced without touching any interface.

| | Desktop, web | Android |
| --- | --- | --- |
| yt-dlp | official executable | official Python release on python.org's CPython |
| JavaScript runtime | Deno | QuickJS-NG (Deno has no Android build) |

QuickJS-NG is noticeably slower than Deno at YouTube's challenges (about 12 s
against 4 s per video in a Windows measurement), so Android downloads take
longer to start.

## Android

The interface and all logic are Rust. Java covers only what Android offers no
native API for: activity results, permissions, MediaStore, the clipboard and the
foreground service. Executables must be shipped as `lib*.so` files and
extracted at install, which is why `extractNativeLibs` is on.

## Changes from the Python and Node versions

- MP3 conversion in the web edition now happens on the server. The old page
  downloaded a 33 MB WebAssembly FFmpeg and held whole files in memory.
- The web edition no longer supports Vercel: jobs need a long-running process.
- "remix", "reaction" and "instrumental" were added to the words that rule a
  search result out, unless you type them yourself.
