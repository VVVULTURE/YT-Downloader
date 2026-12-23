# Releasing

```sh
git tag v3.0.0
git push origin v3.0.0
```

`.github/workflows/release.yml` then tests, builds and smoke-tests every
platform and, only if all of that succeeds, creates the GitHub Release with
`SHA256SUMS.txt` and pushes `ghcr.io/vvvulture/yt-downloader`. A tag with a
suffix (`v3.1.0-rc.1`) becomes a pre-release. The tag sets the version; nothing
needs editing first. Pull requests and manual runs build everything and publish
nothing.

After the first release, make the container package public in its settings on
GitHub if others should pull it.

## Signing (optional repository secrets)

Without any, releases still build. Set these under *Settings → Secrets and
variables → Actions*.

**Android — set this before the first release.** Without a key each build is
signed with a new debug key, so users must uninstall before every update.

```sh
keytool -genkeypair -v -keystore release.keystore -alias ytdl -keyalg RSA -keysize 4096 -validity 10000
base64 -w0 release.keystore
```

`ANDROID_KEYSTORE_BASE64`, `ANDROID_KEYSTORE_PASSWORD`, `ANDROID_KEY_ALIAS`,
`ANDROID_KEY_PASSWORD`. Keep the keystore somewhere safe: it cannot be replaced.

**Windows** (a code-signing certificate as `.pfx`): `WINDOWS_CERT_BASE64`,
`WINDOWS_CERT_PASSWORD`.

**macOS** (Apple Developer ID): `MACOS_CERTIFICATE_BASE64` (`.p12`),
`MACOS_CERTIFICATE_PASSWORD`, `MACOS_SIGNING_IDENTITY`; for notarization also
`APPLE_ID`, `APPLE_TEAM_ID`, `APPLE_APP_PASSWORD`.

## Updating what is bundled

| Component | Where |
| --- | --- |
| yt-dlp | Latest at build time. Desktop and server also update themselves, checking every 6 hours at most; Android too |
| Deno, Windows FFmpeg | Latest (FFmpeg release branch named in `xtask/src/fetch.rs`) |
| FFmpeg, LAME, QuickJS-NG | Versions and checksums in `scripts/build-native.sh` |
| CPython for Android | `xtask/src/fetch.rs` |
| NDK, wasm-bindgen, cargo-ndk | `env` in the workflow |
| Rust crates | `cargo update`, then run the tests |
