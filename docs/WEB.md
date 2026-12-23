# Running the web edition

## Release bundle or image

The `web-linux-*.tar.gz` bundle needs nothing installed (glibc 2.35+):
`./ytdl-server`, then open http://localhost:3000. It includes a `Dockerfile`,
`docker-compose.yml` and a systemd unit. Or:

```sh
docker run -p 3000:3000 -e ACCESS_PASSWORD=choose-one ghcr.io/vvvulture/yt-downloader:latest
```

## Render

*New → Blueprint* and pick the repository; `render.yaml` builds the root
`Dockerfile`. A service created for the old Node version has **Root Directory**
`web-app` and the Node runtime: create it again from the blueprint, or set the
runtime to Docker and clear the root directory.

## Settings (environment variables)

| Name | Default | Meaning |
| --- | --- | --- |
| `PORT` | 3000 | Listen port |
| `ACCESS_PASSWORD` | none | Required to start downloads |
| `MAX_ACTIVE_JOBS` / `MAX_QUEUED_JOBS` | 2 / 10 | Concurrency and queue length |
| `MAX_JOBS_PER_CLIENT` | 3 | Per address |
| `MAX_PLAYLIST_ITEMS` | 50 | Longer playlists are cut off |
| `MAX_FILE_MB` | 4096 | Largest file |
| `JOB_TTL_MINUTES` | 30 | How long finished files are kept |
| `ABANDON_SECONDS` | 180 | Cancel a job nobody is watching |
| `DATA_DIR`, `TOOLS_DIR`, `WEB_DIR`, `YTDLP_PATH` | beside the program | Locations |
| `COOKIES_FILE` | `cookies.txt` or `/etc/secrets/cookies.txt` | See below |
| `TRUST_PROXY` | on for Render | Use `X-Forwarded-For` for per-client limits |
| `ALLOW_ANY_SITE` | off | Accept links beyond YouTube |
| `ENGINE_AUTO_UPDATE` | on | Keep yt-dlp current |
| `KEEPALIVE_URL`, `KEEPALIVE_MINUTES` | Render URL, 13 | Self-ping for hosts that sleep |

Anyone who can reach the server can use it: put a public one behind HTTPS and
set `ACCESS_PASSWORD`.

## "Sign in to confirm you're not a bot"

YouTube often demands this of datacenter addresses. The dependable remedy is a
cookies file from a **throwaway** account (accounts used this way can be
limited): in a private window sign in, open `youtube.com/robots.txt`, export the
cookies in Netscape format, close the window. Put the file at `COOKIES_FILE`
(on Render, a Secret File named `cookies.txt`). Never commit it.

`GET /api/health?probe=1` runs a real extraction and reports the result (not
available when a password is set).

## API

`POST /api/jobs` (JSON request, `x-access-password` if set) →
`GET /api/jobs/{id}` or `/events` (server-sent progress) →
`GET /api/jobs/{id}/files/{n}` or `/zip`. `DELETE /api/jobs/{id}` cancels.
`GET /healthz`, `GET /api/health`.
