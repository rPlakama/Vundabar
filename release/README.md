# Release artifacts

## 0.0.6

### Android

- `vundabar-0.0.6-mobile-release.apk` — **signed** R8-minified,
  resource-shrunk universal release APK (`dev.vundabar.mobile`, versionCode
  `6`, versionName `0.0.6`, 3,464,404 bytes).
- `vundabar-0.0.6-mobile-release.apk.sha256` — SHA-256
  `f6eb8389cef67a8b5b77c503db3bc555a9967f74609829db8172175629e981bd`.

Built with `nix build .#mobile-release` (`/nix/store/8djlps9ml6mcp3k4pknr6gvphw2i2b3i-vundabar-mobile-release-0.0.6`),
then signed with `nix run .#publish-mobile-release` (APK Signature Scheme v2 + v3;
v1 is unused because minSdk is 26) using the local release keystore.

**Signing key (local, never committed):** `.nix-state/release/vundabar-release.jks`
(PKCS12, alias `vundabar`, RSA-4096, valid until 2054-05-13; certificate
SHA-256 `6d32df74444c9004f2eb1a59b5c900294cab16427172b6906870a80b017d7f1b` —
same key as `0.0.4`/`0.0.5` for seamless in-place upgrades).
The matching `VUNDABAR_RELEASE_*` variables live in
`.nix-state/release/release.env` (0600, gitignored):

```sh
source .nix-state/release/release.env
nix run .#publish-mobile-release      # signs and writes releases/<name>.apk + .sha256
```

**Back up `.nix-state/release/`**: losing this keystore means future release
APKs cannot upgrade this install in place (uninstall/reinstall would be
required).

**Verification (2026-12-26):** `apksigner verify --verbose --print-certs`
passed (`Verifies`, v2 + v3, RSA-4096); `aapt2 dump badging` confirmed
`dev.vundabar.mobile`, `versionCode='6'`, `versionName='0.0.6'`,
`native-code: 'arm64-v8a' 'armeabi-v7a' 'x86' 'x86_64'`.
No USB adb device was connected at packaging time, so live `adb install` was
skipped for `0.0.6`.

### Server

The server is Nix-first: no standalone binary is committed here because the
`vundabar-server` package wraps runtime tools (ffmpeg, mupdf, djvulibre, unrar)
and libraries from the Nix store (runtime closure ≈ 409 MiB).

```sh
nix build .#server          # -> /nix/store/<hash>-vundabar-server-0.0.6
```

Release `v0.0.6` was built as
`/nix/store/8aawww8knzi5w27nhly07f9j6rh8i7cf-vundabar-server-0.0.6`
(`vundabar-server 0.0.6`, revision `2c52be6`, embedded Web Shell + WASM) and
smoke-tested: `/api/v1/health` reported `{"status":"ok","version":"0.0.6",...}`,
`/js/admin/auto_scan.js` returned HTTP 200, and `SIGTERM` shut it down cleanly
(exit 0).

Previous `0.0.5` release artifacts remain in Git history at tag `v0.0.5`.
