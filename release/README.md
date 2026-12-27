# Release artifacts

## 0.1.1

Release `0.1.1` patches Google TV / remote player HUD retraction: the player
overlay now auto-retracts after 5 seconds of playback idle (resetting on any
remote/touch input and returning focus cleanly to the player root), and pressing
**Down** from any button in the bottom player bar (`Next ch.`, `Subtitles`,
`Audio`, `Speed`, `Aspect`, `Settings`) retracts the HUD immediately.

### Android

- `vundabar-0.1.1-mobile-release.apk` — **signed** R8-minified,
  resource-shrunk universal release APK (`dev.vundabar.mobile`, versionCode
  `11`, versionName `0.1.1`, 5,652,620 bytes, including 6 bundled reading font
  families).
- `vundabar-0.1.1-mobile-release.apk.sha256` — SHA-256
  `e13b02d0272f18da02948fbde1ce2a2900c14b48e17ac39e8034418666a180df`.

Built with `nix build .#mobile-release` (`/nix/store/6fgh3il7659b8s024kgcaqk9ychwaadw-vundabar-mobile-release-0.1.1`),
then signed with `nix run .#publish-mobile-release` (APK Signature Scheme v2 + v3;
v1 is unused because minSdk is 26) using the local release keystore.

**Signing key (local, never committed):** `.nix-state/release/vundabar-release.jks`
(PKCS12, alias `vundabar`, RSA-4096, valid until 2054-05-13; certificate
SHA-256 `6d32df74444c9004f2eb1a59b5c900294cab16427172b6906870a80b017d7f1b` —
same key as `0.0.4`–`0.1.0` for seamless in-place upgrades).
The matching `VUNDABAR_RELEASE_*` variables live in
`.nix-state/release/release.env` (0600, gitignored):

```sh
source .nix-state/release/release.env
nix run .#publish-mobile-release      # signs and writes releases/<name>.apk + .sha256
```

**Back up `.nix-state/release/`**: losing this keystore means future release
APKs cannot upgrade this install in place (uninstall/reinstall would be
required).

**Verification (2026-12-27):** `gradle :app:testDebugUnitTest` passed
(189 tests across 19 classes, 0 failures); `apksigner verify --verbose --print-certs`
passed (`Verifies`, v2 + v3, RSA-4096); `aapt2 dump badging` confirmed
`dev.vundabar.mobile`, `versionCode='11'`, `versionName='0.1.1'`,
`native-code: 'arm64-v8a' 'armeabi-v7a' 'x86' 'x86_64'`.
No USB adb device was connected at packaging time, so live `adb install` was
skipped for `0.1.1`.

### Server

The server is Nix-first: no standalone binary is committed here because the
`vundabar-server` package wraps runtime tools (ffmpeg, mupdf, djvulibre, unrar)
and libraries from the Nix store (runtime closure ≈ 409 MiB).

```sh
nix build .#server          # -> /nix/store/<hash>-vundabar-server-0.1.1
nix build .#server-compat   # -> /nix/store/<hash>-vundabar-server-compat-0.1.1
```

Release `v0.1.1` was built as:
- `.#server`: `/nix/store/8lcdlv1wv8m63hd128md2lym63jm1cqh-vundabar-server-0.1.1`
- `.#server-compat`: `/nix/store/cqh5a4zxm7vnznvl9a4r9y00b00d8623-vundabar-server-compat-0.1.1`

(`vundabar-server 0.1.1`, revision `dafbae0`, embedded Web Shell + WASM gzip
88,414 bytes) and smoke-tested with an isolated temp `VUNDABAR_CONFIG`:
`/api/v1/health` reported `{"status":"ok","version":"0.1.1","git_rev":"dafbae0",...}`,
`/css/reader_manga.css`, `/js/readers/novel_search.js`, and
`/js/player/hls_adapter.js` returned HTTP 200, and `SIGTERM` shut it down
cleanly (exit 0).

Previous `0.1.0` release artifacts remain in Git history at tag `v0.1.0`.
