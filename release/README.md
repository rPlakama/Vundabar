# Release artifacts

## 0.0.4

### Android

- `vundabar-0.0.4-mobile-release.apk` — **signed** R8-minified,
  resource-shrunk universal release APK (`dev.vundabar.mobile`, versionCode
  `4`, versionName `0.0.4`, 3,448,020 bytes).
- `vundabar-0.0.4-mobile-release.apk.sha256` — SHA-256
  `a8d706bb3d94db83d06a7e0cf31e1c8b5e869bea0415e09e9eee00cc5998d4e7`.

Built with `nix build .#mobile-release`, then signed with
`nix run .#publish-mobile-release` (APK Signature Scheme v2 + v3; v1 is
unused because minSdk is 26) using the local release keystore.

**Signing key (local, never committed):** `.nix-state/release/vundabar-release.jks`
(PKCS12, alias `vundabar`, RSA-4096, valid until 2054-05-13; certificate
SHA-256 `6d32df74444c9004f2eb1a59b5c900294cab16427172b6906870a80b017d7f1b`).
The matching `VUNDABAR_RELEASE_*` variables live in
`.nix-state/release/release.env` (0600, gitignored):

```sh
source .nix-state/release/release.env
nix run .#publish-mobile-release      # signs and writes releases/<name>.apk + .sha256
```

**Back up `.nix-state/release/`**: losing this keystore means future release
APKs cannot upgrade this install in place (uninstall/reinstall would be
required).

**Install verification (2026-12-26):** on a USB-connected Samsung SM-A556E
(Android 17 / API 37, arm64-v8a), the previous unsigned artifact failed with
`INSTALL_PARSE_FAILED_NO_CERTIFICATES`; this signed APK installs
(`adb install -r` → `Success`), cold-launches `MainActivity` (~0.5 s), renders
the first-run server screen, and logs no crash.

**ABIs (`universal`):** `native-code: 'arm64-v8a' 'armeabi-v7a' 'x86'
'x86_64'`. The only native library bundled is
`libandroidx.graphics.path.so`, present for all four ABIs; no app-specific
`.so` is packaged because the optional Rust JNI core is not part of either
the debug or release APK (the bridges degrade gracefully). The size drop from
the debug APK (25.0 MB, 76.2 MB uncompressed, 44.5 MB `classes.dex` + split
dex files) to this release APK (3.45 MB, 6.3 MB uncompressed, 5.57 MB single
`classes.dex`) is R8 full mode + resource shrinking, not a missing ABI.

### Server

The server is Nix-first: no standalone binary is committed here because the
`vundabar-server` package wraps runtime tools (ffmpeg, mupdf, djvulibre, unrar)
and libraries from the Nix store (runtime closure ≈ 409 MiB).

```sh
nix build .#server          # -> /nix/store/<hash>-vundabar-server-0.0.4
```

Release `v0.0.4` was built as
`/nix/store/87gi0gzq56bm4j7fn9hb6a616v8z3lz6-vundabar-server-0.0.4`
(`vundabar-server 0.0.4`, revision `27857be`, embedded Web Shell + WASM) and
smoke-tested: `/api/v1/health` reported `{"status":"ok","version":"0.0.4",
"git_rev":"27857be"}`, the served `/css/reader_manga.css` contains the 0.0.4
floating-HUD rules, and `SIGTERM` shut it down cleanly.

The previous `release/vundabar-0.0.3-mobile.apk` artifact was a debug build
(`dev.vundabar.mobile.debug`, versionName `0.1.0-debug`) and has been removed;
it remains in Git history at tag `v0.0.3`.
