# Release artifacts

## 0.0.8

### Android

- `vundabar-0.0.8-mobile-release.apk` — **signed** R8-minified,
  resource-shrunk universal release APK (`dev.vundabar.mobile`, versionCode
  `8`, versionName `0.0.8`, 5,636,236 bytes, including 6 bundled reading font
  families).
- `vundabar-0.0.8-mobile-release.apk.sha256` — SHA-256
  `4dea0ea37513b6f6a90d11f0ea9c51cb73e4a850b47ec66e9dc5c6f6f879636f`.

Built with `nix build .#mobile-release` (`/nix/store/hnzkk4r2wvnnz54f5g2h0jb8v4850bpv-vundabar-mobile-release-0.0.8`),
then signed with `nix run .#publish-mobile-release` (APK Signature Scheme v2 + v3;
v1 is unused because minSdk is 26) using the local release keystore.

**Signing key (local, never committed):** `.nix-state/release/vundabar-release.jks`
(PKCS12, alias `vundabar`, RSA-4096, valid until 2054-05-13; certificate
SHA-256 `6d32df74444c9004f2eb1a59b5c900294cab16427172b6906870a80b017d7f1b` —
same key as `0.0.4`/`0.0.5`/`0.0.6` for seamless in-place upgrades).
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
`dev.vundabar.mobile`, `versionCode='8'`, `versionName='0.0.8'`,
`native-code: 'arm64-v8a' 'armeabi-v7a' 'x86' 'x86_64'`.
No USB adb device was connected at packaging time, so live `adb install` was
skipped for `0.0.8`.

### Server

The server is Nix-first: no standalone binary is committed here because the
`vundabar-server` package wraps runtime tools (ffmpeg, mupdf, djvulibre, unrar)
and libraries from the Nix store (runtime closure ≈ 409 MiB).

```sh
nix build .#server          # -> /nix/store/<hash>-vundabar-server-0.0.8
nix build .#server-compat   # -> /nix/store/<hash>-vundabar-server-compat-0.0.8
```

Release `v0.0.8` was built as:
- `.#server`: `/nix/store/2ay70zgjnmraj34g8bvm3nd1sbxnlrxj-vundabar-server-0.0.8`
- `.#server-compat`: `/nix/store/wk1g5lc7icmg8i038xxhv4rv5y55cbmd-vundabar-server-compat-0.0.8`

(`vundabar-server 0.0.8`, revision `d5df08c`, embedded Web Shell + WASM gzip
88,417 bytes) and smoke-tested with a temp `VUNDABAR_CONFIG`:
`/api/v1/health` reported `{"status":"ok","version":"0.0.8","git_rev":"d5df08c",...}`,
`/css/reader_manga.css` returned HTTP 200, and `SIGTERM` shut it down cleanly
(exit 0).

Previous `0.0.7` release artifacts remain in Git history at tag `v0.0.7`.
