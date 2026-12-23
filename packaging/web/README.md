# YT Downloader web @VERSION@

A complete deployment: the server (`ytdl-server`), the browser frontend
(`web/`) and the programs it uses (`tools/`: yt-dlp, FFmpeg, Deno). Linux with
glibc 2.35 or newer. Nothing else needs installing.

Run it directly:

    ./ytdl-server            # http://localhost:3000

With Docker:

    docker compose up -d     # or: docker build -t yt-downloader .

As a service, see `yt-downloader.service`.

Settings are environment variables: `PORT`, `ACCESS_PASSWORD`, `COOKIES_FILE`,
`MAX_ACTIVE_JOBS`, `MAX_QUEUED_JOBS`, `MAX_JOBS_PER_CLIENT`,
`MAX_PLAYLIST_ITEMS`, `MAX_FILE_MB`, `JOB_TTL_MINUTES`, `DATA_DIR`,
`TRUST_PROXY`, `ALLOW_ANY_SITE`, `ENGINE_AUTO_UPDATE`, `KEEPALIVE_URL`,
`KEEPALIVE_MINUTES`. Put a public server behind HTTPS and set
`ACCESS_PASSWORD`.

Only download content you have the right to download.
