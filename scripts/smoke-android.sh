#!/usr/bin/env bash
# On a running emulator: install the APK, run its self-check against a file
# served by this machine, then check that the interface starts and stays up.
#   scripts/smoke-android.sh <apk>
set -euo pipefail
apk=$1
pkg=io.github.vvvulture.ytdownloader
activity=$pkg/.MainActivity

python3 -m http.server 8000 --directory tests/fixtures >/dev/null 2>&1 &
server=$!
trap 'kill $server' EXIT

adb install -r "$apk"
adb logcat -G 8M
adb logcat -c
# 10.0.2.2 is the emulator's name for the machine running it.
adb shell am start -n "$activity" -e selfcheck http://10.0.2.2:8000/tone.m4a
result=""
for _ in $(seq 90); do
  result=$(adb logcat -d -s YTDL:I | grep -m1 SELFCHECK || true)
  [ -n "$result" ] && break
  sleep 3
done
echo "$result"
if ! grep -q "SELFCHECK PASS" <<<"$result"; then
  # Keep the whole log; print what concerns the app and why it might be stuck.
  mkdir -p dist
  adb logcat -d >dist/android-logcat.txt
  grep -E "YTDL|ytdownloader|ytdl_app|ANR in|lowmemorykiller|Fatal signal|FATAL" dist/android-logcat.txt | tail -n 200
  adb shell ps -A -o PID,PPID,STAT,WCHAN,NAME | grep -E "ytdown|python|ffmpeg|qjs" || echo "no app process is running"
  exit 1
fi

# The published file is visible to other apps.
adb shell content query --uri content://media/external/audio/media --projection _display_name:relative_path \
  | grep "Music/YT-Music"

adb shell am force-stop "$pkg"
adb shell am start -W -n "$activity"
sleep 10
adb shell pidof "$pkg"
mkdir -p dist
adb exec-out screencap -p >dist/android-screen.png
if adb logcat -d | grep -E "FATAL EXCEPTION|panicked at|Fatal signal"; then
  echo "the app crashed" >&2
  exit 1
fi
echo "android smoke test passed"
