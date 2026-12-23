# Troubleshooting and limits

| Problem | What to do |
| --- | --- |
| Downloads suddenly fail | Usually a YouTube change. The app updates yt-dlp by itself; restart it, or update the app |
| "Sign in to confirm you're not a bot" | Common on servers: see [WEB.md](WEB.md) |
| "That resolution isn't available" | Pick another resolution, or Best |
| Android stops a long download | Turn off battery optimisation for the app. Android 15 also limits background data work to about 6 hours a day |
| Linux window doesn't open | Install the libraries listed in the `.deb`; try `SLINT_BACKEND=winit-software` |
| A component is reported missing | Antivirus may have quarantined it: restore it or reinstall |

Limits:

- No DRM-protected, paid or members-only content.
- Web playlists are limited to `MAX_PLAYLIST_ITEMS`, and files are kept only for
  `JOB_TTL_MINUTES`.
- There is no iOS edition.
