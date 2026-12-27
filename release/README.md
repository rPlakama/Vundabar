# Release artifacts

## 0.0.9

Release `0.0.9` ships Media3 merged subtitle ID matching and subtitle read-timeout
hardening on Android, HLS `initPTS` subtitle timing synchronization and streaming
large MKV font attachment probing on server/web, Luthesca web reader parity
(zero-shift floating HUDs, full keyboard map, in-chapter `/` search, pinned
character-level anchor preservation, continuous line length & 2-column spread),
and split cover/title Read cards with direct Work Detail `Mark read` controls.

### Android

- `vundabar-0.0.9-mobile-release.apk` — **signed** R8-minified,
  resource-shrunk universal release APK (`dev.vundabar.mobile`, versionCode
  `9`, versionName `0.0.9`, 5,636,236 bytes, including 6 bundled reading font
  families).
- `vundabar-0.0.9-mobile-release.apk.sha256` — SHA-256
  `552aa47be6bcce00d4c09775ab9345ba723fd6d20d63243ddd4918a6cf0ccca2`.

Built with `nix build .#mobile-release` (`/nix/store/qhkss288zkbcinqkxa8pfm0rz6diyf6b-vundabar-mobile-release-0.0.9`),
then signed with `nix run .#publish-mobile-release` (APK Signature Scheme v2 + v3;
v1 is unused because minSdk is 26) using the local release keystore.

**Signing key (local, never committed):** `.nix-state/release/vundabar-release.jks`
(PKCS12, alias `vundabar`, RSA-4096, valid until 2054-05-13; certificate
SHA-256 `6d32df74444c9004f2eb1a59b5c900294cab16427172b6906870a80b017d7f1b` —
same key as `0.0.4`–`0.0.8` for seamless in-place upgrades).
The matching `VUNDABAR_RELEASE_*` variables live in
`.nix-state/release/release.env` (0600, gitignored):

```sh
source .nix-state/release/release.env
nix run .#publish-mobile-release      # signs and writes releases/<name>.apk + .sha256
```

**Back up `.nix-state/release/`**: losing this keystore means future release
APKs cannot upgrade this install in place (uninstall/reinstall would be
required).

**Verification (2026-12-27):** `apksigner verify --verbose --print-certs`
passed (`Verifies`, v2 + v3, RSA-4096); `aapt2 dump badging` confirmed
`dev.vundabar.mobile`, `versionCode='9'`, `versionName='0.0.9'`,
`native-code: 'arm64-v8a' 'armeabi-v7a' 'x86' 'x86_64'`.
No USB adb device was connected at packaging time, so live `adb install` was
skipped for `0.0.9`.

### Server

The server is Nix-first: no standalone binary is committed here because the
`vundabar-server` package wraps runtime tools (ffmpeg, mupdf, djvulibre, unrar)
and libraries from the Nix store (runtime closure ≈ 409 MiB).

```sh
nix build .#server          # -> /nix/store/<hash>-vundabar-server-0.0.9
nix build .#server-compat   # -> /nix/store/<hash>-vundabar-server-compat-0.0.9
```

Release `v0.0.9` was built as:
- `.#server`: `/nix/store/lsminikyi9j87h6xrsrizranq9yqrhv2-vundabar-server-0.0.9`
- `.#server-compat`: `/nix/store/93z04fq67lnkhbdbs1pdrvx8kd9hl1h0-vundabar-server-compat-0.0.9`

(`vundabar-server 0.0.9`, revision `528f42c`, embedded Web Shell + WASM gzip
88,414 bytes) and smoke-tested with an isolated temp `VUNDABAR_CONFIG`:
`/api/v1/health` reported `{"status":"ok","version":"0.0.9","git_rev":"528f42c",...}`,
`/css/reader_manga.css`, `/js/readers/novel_search.js`,
`/js/readers/novel_measure.js` (containing `MEASURE_RANGE`), and
`/js/player/hls_adapter.js` (containing `computeInitPtsShiftMs`) returned
HTTP 200, and `SIGTERM` shut it down cleanly (exit 0).

Previous `0.0.8` release artifacts remain in Git history at tag `v0.0.8`.
