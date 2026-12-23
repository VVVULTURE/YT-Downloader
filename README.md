# YT Downloader

Download YouTube videos as MP3 (music) or MP4 (video), by pasting a link or
searching by artist and song, or creator and title. Written in Rust, for:

| Edition | Get it |
| --- | --- |
| Windows, Linux, macOS | Installers on the [Releases](https://github.com/VVVULTURE/YT-Downloader/releases) page |
| Android 7+ | APK on the Releases page |
| Web | Self-hosted server: release bundle, container image or this repository |

Nothing else needs installing: each package includes the programs it uses.

## What it does

- **Music**: search by artist and song. The official music video is preferred;
  live versions, concerts, covers and the like are passed over. MP3 at 128, 160,
  192, 256 or 320 kbps, or the music video as MP4.
- **Video**: search by creator and title, scored on both. Resolution from 360p
  to 2160p or Best, with an optional bitrate cap of 2 to 20 Mbps.
- **Links**: paste one instead of searching.
- **Playlists**: "Download everything" is off unless you tick it. In the
  browser a playlist arrives as one `.zip`.
- Progress, cancel, and separate music and video folders (desktop and Android).
  Choices are remembered.
- On Android, downloads continue in the background with a notification.

Files land in `Music/YT-Music` and `Videos/YT-Videos` (Android:
`Movies/YT-Videos`), or in folders you pick.

## Installing

- **Windows**: run the setup program. It replaces an installed 2.x version.
- **Linux**: `sudo apt install ./YT-Downloader-*.deb`, or make the `.AppImage`
  executable and run it.
- **macOS**: open the `.dmg` and drag the app to Applications. Builds that are
  not notarized need *System Settings → Privacy & Security → Open Anyway*.
- **Android**: open the APK and allow installing from that source. Use
  `arm64-v8a` on phones.
- **Web**: see [docs/WEB.md](docs/WEB.md).

## For developers

- [docs/ARCHITECTURE.md](docs/ARCHITECTURE.md) — how the code is laid out
- [docs/DEVELOPMENT.md](docs/DEVELOPMENT.md) — building and testing each platform
- [docs/RELEASING.md](docs/RELEASING.md) — the release workflow and signing
- [docs/TROUBLESHOOTING.md](docs/TROUBLESHOOTING.md) — problems and limits

Only download content you have the right to download. DRM-protected, paid and
members-only videos are not supported.
