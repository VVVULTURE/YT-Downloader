#!/usr/bin/env bash
# Drives a running server through a whole job: submit, wait, fetch the MP3.
#   scripts/smoke-web.sh <server-url> <media-url>
# The server needs ALLOW_ANY_SITE=1 so that the job can use a local test file.
set -euo pipefail
server=$1 media=$2

for _ in $(seq 60); do curl -fsS "$server/healthz" >/dev/null 2>&1 && break; sleep 1; done
health=$(curl -fsS "$server/api/health")
echo "$health"
jq -e '.ready and .ffmpeg and .js_runtime != null' <<<"$health" >/dev/null
curl -fsS "$server/" | grep -q "boot.js"
curl -fsS "$server/ytdl_web_bg.wasm" -o /dev/null

id=$(curl -fsS "$server/api/jobs" -H 'content-type: application/json' \
  -d "{\"mode\":\"music\",\"link\":\"$media\",\"audio_kbps\":128}" | jq -r .id)
for _ in $(seq 120); do
  state=$(curl -fsS "$server/api/jobs/$id")
  case $(jq -r .state <<<"$state") in done | failed) break ;; esac
  sleep 1
done
echo "$state"
jq -e '.state == "done"' <<<"$state" >/dev/null
curl -fsS "$server/api/jobs/$id/files/0" -o smoke.mp3
test "$(wc -c <smoke.mp3)" -gt 10000
rm smoke.mp3
echo "web smoke test passed"
