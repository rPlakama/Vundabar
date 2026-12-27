# Release artifacts

## 0.1.0

Release `0.1.0` fixes Google TV / remote D-pad navigation in the Android player
so every control below the progress bar (Next chapter, Subtitles, Audio, Speed,
Aspect, Settings) is deterministically reachable via Up/Down/Left/Right (blocking
`PlayerView` focus theft, making the timeline scrubber focusable and D-pad
scrubbable, wiring explicit `focusProperties` across all player tiers, and
keeping focus inside the settings side sheet), and adds a universal double-ring
focus/corner highlight across buttons, chips, tabs, nav items, and cards
whenever focused via D-pad or keyboard.

### Android

- `vundabar-0.1.0-mobile-release.apk` — **signed** R8-minified,
  resource-shrunk universal release APK (`dev.vundabar.mobile`, versionCode
  `10`, versionName `0.1.0`, 5,652,620 bytes, including 6 bundled reading font
  families).
- `vundabar-0.1.0-mobile-release.apk.sha256` — SHA-256
  `c2e941f08a8f7c9b0aec75b4e6765b50aff2760eec00aafa40b60f74dd76127d`.

Built with `nix build .#mobile-release` (`/nix/store/71263925bc5kzjmvmillckznjnf0gb6q-vundabar-mobile-release-0.1.0`),
then signed with `nix run .#publish-mobile-release` (APK Signature Scheme v2 + v3;
v1 is unused because minSdk is 26) using the local release keystore.

**Signing key (local, never committed):** `.nix-state/release/vundabar-release.jks`
(PKCS12, alias `vundabar`, RSA-4096, valid until 2054-05-13; certificate
SHA-256 `6d32df74444c9004f2eb1a59b5c900294cab16427172b6906870a80b017d7f1b` —
same key as `0.0.4`–`0.0.9` for seamless in-place upgrades).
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
(188 tests across 19 classes, 0 failures); `apksigner verify --verbose --print-certs`
passed (`Verifies`, v2 + v3, RSA-4096); `aapt2 dump badging` confirmed
`dev.vundabar.mobile`, `versionCode='10'`, `versionName='0.1.0'`,
`native-code: 'arm64-v8a' 'armeabi-v7a' 'x86' 'x86_64'`.
No USB adb device was connected at packaging time, so live `adb install` was
skipped for `0.1.0`.

### Server

The server is Nix-first: no standalone binary is committed here because the
`vundabar-server` package wraps runtime tools (ffmpeg, mupdf, djvulibre, unrar)
and libraries from the Nix store (runtime closure ≈ 409 MiB).

```sh
nix build .#server          # -> /nix/store/<hash>-vundabar-server-0.1.0
nix build .#server-compat   # -> /nix/store/<hash>-vundabar-server-compat-0.1.0
```

Release `v0.1.0` was built as:
- `.#server`: `/nix/store/71nag7vmlim82dlq3zsprbj22yqrv6qb-vundabar-server-0.1.0`
- `.#server-compat`: `/nix/store/3dmanpcwpj2lakzmx94rxy2q2xd4icpw-vundabar-server-compat-0.1.0`

(`vundabar-server 0.1.0`, revision `9bddb83`, embedded Web Shell + WASM gzip
88,417 bytes) and smoke-tested with an isolated temp `VUNDABAR_CONFIG`:
`/api/v1/health` reported `{"status":"ok","version":"0.1.0","git_rev":"9bddb83",...}`,
`/css/reader_manga.css`, `/js/readers/novel_search.js`, and
`/js/player/hls_adapter.js` returned HTTP 200, and `SIGTERM` shut it down
cleanly (exit 0).

Previous `0.0.9` release artifacts remain in Git history at tag `v0.0.9`.
