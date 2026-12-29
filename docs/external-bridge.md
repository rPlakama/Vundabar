# External Bridge (`services.vundabar.externalBridge`)

The External Bridge exposes a narrow, privilege-separated API surface so remote clients (Android, Desktop, scripts, or integrations) can browse and stream media over the internet **without** exposing `vundabar-server`, its Web UI, cookie authentication, AO3 client, metadata providers, or C/C++ media parsers (`ffmpeg`, `mupdf`, `djvulibre`, `unrar`).

> **Important:** The External Bridge is **API-only**. It does **not** serve a Web UI, HTML, JS, CSS, or cookie login. Any non-allowlisted path (including `/`) returns `404 {"error":{"code":"not_found",...}}` at the edge without contacting internal services. Keep the main `vundabar-server` HTTP port on LAN/Tailscale (or behind Cloudflare Access if you ever need browser access remotely).

---

## Architecture & Trust Boundaries

The bridge splits external traffic across three separate Unix users, sockets, and systemd sandboxes:

```mermaid
flowchart LR
  C["Remote Client (Bearer Key)"] --> P["Reverse Proxy / Cloudflare Tunnel"]
  P --> S1["/run/vundabar-external/http.sock"]
  S1 --> E["vundabar-external (vundabar-ext)\nPure Rust · PrivateNetwork · No secrets"]
  E --> S2["/run/vundabar-bridge/ext.sock\nSO_PEERCRED"]
  S2 --> I["vundabar-internal (vundabar-int)\nPure Rust · AF_UNIX only · Policy airlock"]
  I --> S3["/run/vundabar-server/internal.sock\nSO_PEERCRED"]
  S3 --> V["vundabar-server (vundabar)\nDB, caches, read-only media roots"]
```

Why three tiers?

1. **`vundabar-external` (HTTP edge):** Pure Rust (`#![forbid(unsafe_code)]`, zero C dependencies). Parses HTTP, enforces JSON body limits and per-client/IP rate limits, validates route allowlists locally, and forwards typed requests over `AF_UNIX`. Holds zero database access, zero secrets, and runs with `PrivateNetwork = true` in Unix ingress mode.
2. **`vundabar-internal` (Policy airlock):** Pure Rust (`#![forbid(unsafe_code)]`, zero C dependencies). Runs with `PrivateNetwork = true` and `RestrictAddressFamilies = [ "AF_UNIX" ]` — zero IP stack. Verifies peer UID via `SO_PEERCRED`, caches/enforces `allow_external` auth checks, rate-limits media streams, enforces `allowWrites` / `allowAdmin`, and bounds concurrent streams per account and globally.
3. **`vundabar-server` (Core RPC listener):** Only accepts the closed `InternalRpcRequest` enum over `internal.sock` after verifying `vundabar-int`'s UID via `SO_PEERCRED`. Re-checks `allow_admin` and scopes as defense in depth. Subprocess spawning (transcoding / archive extraction) stays disabled unless explicitly opted in.

Socket ownership uses setgid (`2750`) runtime directories:
- `/run/vundabar-server` — `vundabar:vundabar-int-rpc`
- `/run/vundabar-bridge` — `vundabar-int:vundabar-ext-rpc`
- `/run/vundabar-external` — `vundabar-ext:<proxyGroup>` (with `vundabar-external.service` keeping `vundabar-ext-rpc` as its primary group and `<proxyGroup>` as a supplementary group)

---

## NixOS Configuration

Enable the bridge inside `services.vundabar`:

```nix
services.vundabar = {
  enable = true;
  port = 9882; # LAN / Tailscale only (Web Shell + Admin)

  externalBridge = {
    enable = true;
    listenMode = "unix";      # recommended: keeps PrivateNetwork = true
    proxyGroup = "caddy";     # group of your reverse proxy (e.g. caddy, nginx, cloudflared)

    allowWrites = false;      # true enables progress/favorite/bookmark/collection sync
    allowSubprocesses = false; # true enables HLS transcoding/remuxing and ffmpeg/unrar/mutool/ddjvu on cache misses
    allowAdmin = false;       # true mounts /api/v1/admin/* for opted-in admin keys

    rateLimitRpm = 120;       # per-account/IP JSON limit
    mediaRateLimitRpm = 300;  # per-account media/page limit
    maxConcurrentStreams = 16;
    maxStreamsPerAccount = 4;
    allowLoopback = true;     # keeps local providers (e.g. LibreTranslate) reachable
  };
};
```

### Option Reference

See [`server/nix/module.nix`](../server/nix/module.nix) for full option definitions.

| Option | Default | Effect |
| :--- | :--- | :--- |
| `enable` | `false` | Starts `vundabar-internal` and `vundabar-external` alongside `vundabar`. |
| `listenMode` | `"unix"` | `"unix"` listens on `httpSocket` with `PrivateNetwork = true`; `"tcp"` listens on `bindAddr`. |
| `proxyGroup` | `null` | Supplementary group granted access to `/run/vundabar-external/http.sock`. |
| `allowWrites` | `false` | Gates progress, played, favorite/like, bookmark, and collection mutations. |
| `allowSubprocesses` | `false` | When `false`, only cached pages/artwork and direct-play video are served (no HLS transcoding, session control, or archive listing subprocesses). |
| `allowAdmin` | `false` | When `true`, mounts `/api/v1/admin/*` in `vundabar-external` and permits admin keys with `allow_external = true` + `admin` scope. |
| `rateLimitRpm` | `120` | JSON request rate limit per minute (`1–20000`). |
| `mediaRateLimitRpm` | `300` | Media/page request rate limit per minute (`1–20000`). |
| `maxConcurrentStreams` | `16` | Global concurrent stream limit (`1–256`). |
| `maxStreamsPerAccount` | `4` | Per-account concurrent stream limit (`1–64`). |
| `allowLoopback` | `true` | Allows loopback traffic on `vundabar.service` while denying RFC1918 LAN and Tailscale (`100.64.0.0/10`). |

> **Note:** Keep `listenMode = "unix"` behind a local reverse proxy. `vundabar-external`'s TCP mode currently enforces `IPAddressDeny = [ "any" ]` in `server/nix/module.nix`.

---

## External API Keys & Kill-Switch

1. **Opt-in only:** API keys created before enabling the bridge default to `allow_external = 0` (LAN-only) and are rejected on the external bridge.
2. **Minting an external key:** Create a key from a **browser session** (LAN/Tailscale Web UI or `POST /api/v1/auth/api-keys` with CSRF) and set `"allow_external": true`.
   - When `allowAdmin = false` (default), only keys without the `admin` scope can set `allow_external = true`.
   - When `allowAdmin = true`, **admin** accounts may also mint `allow_external = true` keys carrying the `admin` scope to call `/api/v1/admin/*`. Member keys can never hold `admin`.
3. **Using the key:** Pass `Authorization: Bearer vnd_...` on every authenticated request to the external bridge hostname.
4. **Emergency kill-switch:** Revoke **all** external keys immediately without affecting LAN keys:

   ```sh
   DELETE /api/v1/admin/api-keys/external
   ```

---

## Exposed vs. Blocked Surface

**Mounted by default (`vundabar-external/src/routes.rs`):**
- Health & identity: `GET /api/v1/health` (minimal `{ "status": "ok" }`, no version/rev), `GET /api/v1/auth/me`
- Shared: `GET /api/v1/search`, `GET /api/v1/collections`, `GET /api/v1/collections/{id}` (plus add/remove when `allowWrites = true`)
- Watch: home, libraries, items, facets, detail, series, likes, history, continue, playback-info (direct-play unless `allowSubprocesses = true`), direct stream (range requests supported), HLS stream playlists/init/segments and session heartbeat/delete (owner-only; requires `allowSubprocesses = true`), subtitles, fonts, artwork (and progress/played/favorite when `allowWrites = true`)
- Read: home, libraries, works, detail, series, page manifest, pages, chapters, resources, likes, history, continue, artwork (and progress/like/bookmarks when `allowWrites = true`)
- Admin (`allowAdmin = true` **only**): `/api/v1/admin/*` (`vundabar-external/src/admin_routes.rs`); returns `404` when disabled.

**Always blocked on the external bridge:**
- Web Shell HTML/JS/CSS, `/`, `/setup`, `/admin/*` UI
- Cookie login/logout/session/API-key management (`/api/v1/auth/*` except `GET /api/v1/auth/me`)
- AO3 browsing/session handoff, metadata identify/cover proxy, and translation routes

---

## Reverse Proxy Examples

### Caddy + Cloudflare Tunnel (Recommended)

Keep `services.vundabar.externalBridge.proxyGroup = "caddy";` and forward a loopback-only Caddy site to the Unix socket:

```caddyfile
http://127.0.0.1:8098 {
    reverse_proxy unix//run/vundabar-external/http.sock {
        header_up X-Real-IP {http.request.header.CF-Connecting-IP}
        flush_interval -1
    }
}
```

Then route your dedicated API subdomain in `cloudflared`:

```yaml
ingress:
  - hostname: api.yourdomain.com
    service: http://127.0.0.1:8098
  - service: http_status:404
```

`flush_interval -1` keeps media streaming unbuffered, and forwarding `CF-Connecting-IP` as `X-Real-IP` ensures rate limiting tracks individual clients rather than `127.0.0.1`.

*(Alternative: `cloudflared` can connect directly to a Unix socket if you change `proxyGroup` to the group `cloudflared` runs as.)*

### Nginx

```nginx
location / {
    proxy_pass http://unix:/run/vundabar-external/http.sock;
    proxy_set_header X-Real-IP $remote_addr;
    client_max_body_size 64k;
    proxy_buffering off;
}
```

---

## Troubleshooting

- **`SO_PEERCRED` rejected / permission denied between services:** Confirm your flake input includes commit `483ab26` or later — `vundabar-internal.service` must run in the host user namespace (no `PrivateUsers = true`) so `SO_PEERCRED` sees `vundabar-ext`'s real UID rather than `65534`, and `vundabar-external.service` keeps `vundabar-ext-rpc` as its primary group with `proxyGroup` as a supplementary group.
- **`401 unauthorized` on valid LAN key:** Existing/default keys have `allow_external = 0`. Mint a new key with `"allow_external": true`.
- **`403` / `404` on progress writes or `/api/v1/admin/*`:** Check `allowWrites` / `allowAdmin` on `services.vundabar.externalBridge` and confirm the key has the matching scope (`write:progress` / `admin`).
- **`503 service_unavailable` on video transcode or CBR archive listing:** `allowSubprocesses = false` only serves cached content and direct-play video. Either pre-cache/direct-play or opt into `allowSubprocesses = true`.
