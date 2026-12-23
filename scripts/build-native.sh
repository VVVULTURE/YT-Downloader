#!/usr/bin/env bash
# Builds the C programs the apps bundle, from pinned sources:
#   ffmpeg + ffprobe (with LAME, LGPL) and, for Android, QuickJS-NG.
#
#   scripts/build-native.sh <target> <output-dir>
#
# target: linux-x64 | linux-arm64 | macos-x64 | macos-arm64 (build natively)
#         android-arm64-v8a | android-x86_64 (needs ANDROID_NDK_HOME, on Linux)
#
# Network support is left out of FFmpeg: yt-dlp does the downloading itself and
# only asks FFmpeg to convert and join local files.
set -euo pipefail

FFMPEG_VERSION=9.1
FFMPEG_SHA256=1a4d394ae63d190a526cd052eb4415c156b5c5e2df37efab41a7de0b8fde2433
LAME_VERSION=3.100
LAME_SHA256=ddfe36cab873794038ae2c1210557ad34857a4b6bdc515785d1da9e175b1da1e
QUICKJS_VERSION=0.18.0
QUICKJS_SHA256=28bcd89aa3683fd2a946537e5ce3f11cc46b5cbf3383c7561aaef3df5ff9f1dd

target=${1:?target}
mkdir -p "${2:?output directory}"
out=$(cd "$2" && pwd)
work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT
jobs=$(getconf _NPROCESSORS_ONLN)

fetch() { # url file sha256
  curl --fail --location --silent --show-error --retry 3 -o "$work/$2" "$1"
  local have
  have=$( (command -v sha256sum >/dev/null && sha256sum "$work/$2" || shasum -a 256 "$work/$2") | cut -d' ' -f1)
  [ "$have" = "$3" ] || { echo "checksum mismatch for $2: $have" >&2; exit 1; }
}

cc=cc ar=ar ranlib=ranlib nm=nm strip=strip
lame_host=() ffmpeg_cross=() ldflags=""
abi=""
case $target in
  linux-x64 | linux-arm64 | macos-arm64 | macos-x64) ;;
  android-arm64-v8a | android-x86_64)
    abi=${target#android-}
    ndk=${ANDROID_NDK_HOME:?set ANDROID_NDK_HOME}
    bin=$ndk/toolchains/llvm/prebuilt/linux-x86_64/bin
    if [ "$abi" = arm64-v8a ]; then triple=aarch64-linux-android arch=aarch64; else triple=x86_64-linux-android arch=x86_64; fi
    cc=$bin/${triple}24-clang ar=$bin/llvm-ar ranlib=$bin/llvm-ranlib nm=$bin/llvm-nm strip=$bin/llvm-strip
    lame_host=(--host="$triple")
    ffmpeg_cross=(--enable-cross-compile --target-os=android --arch="$arch")
    # Emulator-only target: not worth requiring an assembler for.
    [ "$abi" = x86_64 ] && ffmpeg_cross+=(--disable-x86asm)
    # Android 15 devices can use 16 KB memory pages.
    ldflags="-Wl,-z,max-page-size=16384"
    ;;
  *) echo "unknown target $target" >&2; exit 2 ;;
esac

fetch "https://downloads.sourceforge.net/project/lame/lame/$LAME_VERSION/lame-$LAME_VERSION.tar.gz" lame.tar.gz "$LAME_SHA256"
fetch "https://ffmpeg.org/releases/ffmpeg-$FFMPEG_VERSION.tar.xz" ffmpeg.tar.xz "$FFMPEG_SHA256"
tar -C "$work" -xf "$work/lame.tar.gz"
tar -C "$work" -xf "$work/ffmpeg.tar.xz"

prefix=$work/prefix
(
  cd "$work/lame-$LAME_VERSION"
  # LAME 3.100's configure predates arm64 macOS; its own guesser is enough
  # because only the library is built.
  CC=$cc AR=$ar RANLIB=$ranlib CFLAGS="-O3 -fPIC" ./configure ${lame_host[@]+"${lame_host[@]}"} \
    --prefix="$prefix" --disable-shared --enable-static --disable-frontend --disable-decoder \
    $([ "$target" = macos-arm64 ] && echo --build=arm-apple-darwin) >/dev/null
  make -j"$jobs" >/dev/null
  make install >/dev/null
)

(
  cd "$work/ffmpeg-$FFMPEG_VERSION"
  ./configure ${ffmpeg_cross[@]+"${ffmpeg_cross[@]}"} \
    --cc="$cc" --ar="$ar" --ranlib="$ranlib" --nm="$nm" --strip="$strip" \
    --extra-cflags="-I$prefix/include" --extra-ldflags="-L$prefix/lib $ldflags" \
    --disable-autodetect --disable-network --disable-doc --disable-debug --disable-ffplay \
    --disable-devices --disable-shared --enable-static --enable-pic --enable-libmp3lame \
    --disable-encoders --enable-encoder=libmp3lame,aac,mjpeg,pcm_s16le \
    --disable-filters --enable-filter=aresample,aformat,anull,atrim,format,null,scale,trim \
    >/dev/null || { tail -n 40 ffbuild/config.log >&2; exit 1; }
  make -j"$jobs" ffmpeg ffprobe >/dev/null
  "$strip" ffmpeg ffprobe
  cp ffmpeg ffprobe "$out/"
  cp COPYING.LGPLv2.1 "$out/FFmpeg-LGPL-2.1.txt"
  cp "$work/lame-$LAME_VERSION/COPYING" "$out/LAME-LGPL-2.0.txt"
)

if [ -n "$abi" ]; then
  fetch "https://github.com/quickjs-ng/quickjs/archive/refs/tags/v$QUICKJS_VERSION.tar.gz" qjs.tar.gz "$QUICKJS_SHA256"
  tar -C "$work" -xf "$work/qjs.tar.gz"
  cmake -S "$work/quickjs-$QUICKJS_VERSION" -B "$work/qjs-build" \
    -DCMAKE_TOOLCHAIN_FILE="$ANDROID_NDK_HOME/build/cmake/android.toolchain.cmake" \
    -DANDROID_ABI="$abi" -DANDROID_PLATFORM=android-24 -DANDROID_SUPPORT_FLEXIBLE_PAGE_SIZES=ON \
    -DCMAKE_BUILD_TYPE=Release -DBUILD_SHARED_LIBS=OFF >/dev/null
  cmake --build "$work/qjs-build" --target qjs_exe --parallel "$jobs" >/dev/null
  "$strip" "$work/qjs-build/qjs"
  cp "$work/qjs-build/qjs" "$out/"
  cp "$work/quickjs-$QUICKJS_VERSION/LICENSE" "$out/QuickJS-NG-MIT.txt"
fi

ls -l "$out"
