# Release artifacts

## 0.0.4

### Android

- `vundabar-0.0.4-mobile-release-unsigned.apk` — R8-minified, resource-shrunk
  universal release APK built with `nix build .#mobile-release`
  (`dev.vundabar.mobile`, versionCode `4`, versionName `0.0.4`, 3,413,293 bytes).
  **Unsigned:** sign it with your release key (`nix run .#publish-mobile-release`
  with `VUNDABAR_RELEASE_STORE_FILE`, `VUNDABAR_RELEASE_STORE_PASSWORD`,
  `VUNDABAR_RELEASE_KEY_ALIAS`; optional `VUNDABAR_RELEASE_KEY_PASSWORD`) before
  installing. Debug builds (`nix build .#mobile`) are a different package id
  (`dev.vundabar.mobile.debug`) and cannot be upgraded in place to this APK.
- `vundabar-0.0.4-mobile-release-unsigned.apk.sha256` — SHA-256 of the APK
  (`6f0a65a4a4cf88c68544789151e35e7892e60eba9ba31c61ad79ef1a3ce81248`).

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
