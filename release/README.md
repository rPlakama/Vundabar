# Release artifacts

## 0.0.8

Refreshed 0.0.8 bundle adds the mobile subtitle track selection fix and the
AO3 search/tag removable-label UX on web and mobile (with server cached
comma-separated tag filtering).

### Android

- `vundabar-0.0.8-mobile-release.apk` — **signed** R8-minified,
  resource-shrunk universal release APK (`dev.vundabar.mobile`, versionCode
  `8`, versionName `0.0.8`, 5,636,236 bytes, including 6 bundled reading font
  families).
- `vundabar-0.0.8-mobile-release.apk.sha256` — SHA-256
  `4107e4f03226848dcbd68551e2d14e922adb62aead4e3cd1ad722308854bc750`.

Built with `nix build .#mobile-release` (`/nix/store/082nb6hnv1ba3zb19d0pc7y1a40ilc1r-vundabar-mobile-release-0.0.8`),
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
- `.#server`: `/nix/store/wf2vzqyb6mpfzn3w7llvvnjsc2c9zw61-vundabar-server-0.0.8`
- `.#server-compat`: `/nix/store/zlk11wq6jac107mvli00w31l18kvl3nm-vundabar-server-compat-0.0.8`

(`vundabar-server 0.0.8`, revision `7ef4601`, embedded Web Shell + WASM gzip
88,417 bytes) and smoke-tested with a temp `VUNDABAR_CONFIG`:
`/api/v1/health` reported `{"status":"ok","version":"0.0.8","git_rev":"7ef4601",...}`,
`/css/reader_manga.css`, `/js/spaces/read/ao3_filters.js` (containing
`createAo3TagField`), and `/js/spaces/read/ao3_tag_list.js` returned HTTP 200,
and `SIGTERM` shut it down cleanly (exit 0).

Previous `0.0.7` release artifacts remain in Git history at tag `v0.0.7`.
