# Vundabar API Reference (`/api/v1/*`)

The Vundabar server exposes one JSON + SSE HTTP API under `/api/v1`, consumed
by the embedded Web Shell, the Android client and scripted integrations.
Routes and DTOs are typed in `server/crates/vundabar-types/src/` and implemented
in `server/crates/vundabar-server/src/`; this document is the wire contract for
operators and client authors. See [operator.md](operator.md) for configuration,
RBAC/ACL administration, backup/restore and security posture.

> **Route inventory:** every path below was verified against the registered
> `.route(...)` table in `server/crates/vundabar-server/src/` when this
> reference was last updated (2026-12-24). Anything not registered is not
> documented as working; unknown API paths return the typed `404 not_found`
> envelope (`unknown API route: <path>`).

---

## 1. Conventions

- **Base URL:** same origin as the Web Shell, e.g. `http://127.0.0.1:8097`.
  All API routes are under `/api/v1`. There is no API version negotiation
  beyond the path prefix; `GET /api/v1/health` advertises `version`, `git_rev`
  and `capabilities`.
- **Content type:** request bodies are JSON (`Content-Type: application/json`);
  responses are JSON (`application/json; charset=utf-8`) unless they are
  binary/media (artwork, pages, resources, subtitles, fonts, trickplay, HLS
  segments, backup download, direct stream) or `text/event-stream` for SSE.
  Empty request bodies are accepted where noted (e.g. `POST .../scan`,
  `POST .../playback-info`, `POST .../import`).
- **Field casing:** JSON keys are `snake_case`. Enums are `snake_case` strings
  (`watch`, `read`, `direct_play`, `scan_progress`, ...).
- **Timestamps:** Unix epoch **milliseconds** (`i64`) everywhere:
  `created_at`, `updated_at`, `added_at`, `started_at`, `finished_at`,
  `last_seen_at`, `expires_at`, `last_used`, `last_run_at`, `next_run_at`,
  `reviewed_at`, `server_time_ms`. Durations are milliseconds
  (`duration_ms`, `position_ms`, `start_ms`, `end_ms`); sizes are bytes
  (`bytes`, `size_bytes`, `*_bytes`).
- **Fractions vs. percentages:** `pct` / `progress_pct` is a `0.0–1.0`
  fraction on Read progress (`ReadProgressDto.pct`, `BookmarkDto.pct`);
  `WatchItemCard.progress_pct` and `ReadWorkCard.progress_pct` are `0–100`.
- **Nulls and omitted fields:** `Option` fields are normally emitted as
  `null`; a few are omitted when absent (`error.details`,
  `LibraryDto.entry_count`/`cover_url`, `PageInfo.next_cursor`/`total`,
  `ReadPageEntry.width`/`height`, `ReadChapterContent.translated_lang`/
  `original_html`). Clients must tolerate both.
- **IDs:** numeric `i64` for local rows; AO3 work ids are decimal strings
  (`ao3_id`); scan/job ids are opaque strings (`scan-<uuid>`,
  `translation-<uuid>`, `task-<run_id>`); pagination cursors are opaque
  URL-safe base64 strings (or a numeric activity id for the activity feed).
- **No CORS:** the API is same-origin only (the Web Shell is embedded and
  served from `/`); `connect-src 'self'`. Cross-origin browser clients are not
  supported. Non-browser clients may call it directly.
- **Security headers** are attached to every response (including errors and
  media), see §1.6.

### 1.1 Error envelope

Every non-2xx JSON API response has the shape:

```json
{
  "error": {
    "code": "validation_failed",
    "message": "unsupported sort 'bogus' (expected title|year|added|progress)",
    "details": { "field": "sort" }
  }
}
```

`message` is safe for end users; `details` is optional structured context and
never contains secrets. Internal causes are logged server-side only. Invalid
JSON bodies/queries are mapped into this envelope too (not axum's plain-text
rejection).

| `error.code` | HTTP | Typical cause |
| :--- | :---: | :--- |
| `bad_request` | 400 | Malformed path/query (invalid id, bad cursor, bad `Range` header variant), unknown/invalid request shape |
| `invalid_range` | 400 | Reserved for range validation errors (the direct stream answers 416 for unsatisfiable byte ranges, see §5.2) |
| `unauthorized` | 401 | Missing/invalid session cookie or Bearer token |
| `invalid_credentials` | 401 | Wrong username/password on login or wrong current password on change |
| `invalid_csrf` | 401 | Cookie-session mutation missing/mismatched `X-CSRF-Token` |
| `forbidden` | 403 | Not an admin, missing API-key scope, ungranted library, declarative library edit, `imperative_libraries=false`, self-protection guards |
| `account_disabled` | 403 | Disabled account trying to sign in |
| `not_found` | 404 | Unknown route or resource; invisible/ungranted resources where existence must not leak; another account's collection/job |
| `method_not_allowed` | 405 | Non-GET/HEAD request to a static asset path |
| `conflict` | 409 | Duplicate user/library/collection name; scan already running; task already running; review item no longer pending; last-active-admin guard; delete/last-admin guards; job state conflicts |
| `setup_completed` | 409 | `POST /auth/setup` after any account exists |
| `validation_failed` | 422 | Body/query/path-value validation, invalid library root (`details.field`, `details.code`), invalid provider settings, unsupported filter/sort/kind, etc. |
| `unsupported_media` | 422 | Reserved for unsupported media/container format errors |
| `rate_limited` | 429 | Reserved for rate-limit rejections |
| `payload_too_large` | 413 | Over-cap body/asset (e.g. oversized upload/cover) |
| `setup_required` | 428 | Reserved for routes requiring initial setup |
| `upstream_error` | 502 | AO3/metadata/provider upstream failure or unparseable response; SSRF-blocked upstream |
| `service_unavailable` | 503 | AO3 disabled; HLS transcode still warming up (with `details.retry_after_ms`); missing runtime CLI (e.g. `ffmpeg`/`mutool`/`unrar`/`djvvu`) for an otherwise supported feature |
| `internal` | 500 | Unexpected server error (details logged only) |

Path-not-found style API routes return **404 `not_found`** with
`message: "unknown API route: <path>"`. `405`/`416` from the static/direct
stream layers are status-only responses (no JSON envelope).

### 1.2 Authentication

Two credential kinds are accepted on every authenticated route:

1. **Cookie session** — set by `POST /api/v1/auth/setup` and
   `POST /api/v1/auth/login`:
   - `vundabar_session=<token>; Path=/; HttpOnly; SameSite=Lax; Max-Age=2592000`
     (`Secure` when `security.secure_cookies` is on);
   - `vundabar_csrf=<csrf>; Path=/; SameSite=Lax; Max-Age=2592000` (readable
     by the shell; `Secure` likewise).
   Session TTL is 30 days; `last_seen_at` slides on use. Session tokens are
   stored hashed; the raw cookie value is never logged.
2. **Bearer API key** — `Authorization: Bearer vnd_...`. Keys are created with
   an explicit scope list (`read:watch`, `read:read`, `write:progress`,
   `admin`), shown once at creation, and stored hashed (SHA-256) with a short
   prefix. `last_used` is updated on each use.

Resolution rules (all endpoints):

- If an `Authorization` header is **present**, it must be a valid Bearer key;
  an invalid/revoked key returns `401 unauthorized` and is **never** silently
  downgraded to cookie auth. A malformed header → `401 unauthorized`.
- Otherwise the `vundabar_session` cookie is resolved. A missing/expired/unknown
  cookie means anonymous; `401` is returned by routes that require auth.
- A disabled or deleted account makes its sessions and keys invalid (`401`
  except login, which returns `403 account_disabled`).
- `GET /auth/status`, `GET /health`, `GET /meta` are unauthenticated;
  `GET /auth/setup` semantics: `POST /auth/setup` is unauthenticated (only while
  no account exists). `GET /auth/me` and everything else require a credential.

**Effective scopes:**

- Admin **cookie session** → every scope (`"*"` in `/auth/me.scopes`).
- Member **cookie session** → `read:watch`, `read:read`, `write:progress`.
- **API key** → exactly the scopes granted at creation, even on an admin
  account. Admin routes require the admin **role** *and* the `admin` scope.
- Missing scope on an otherwise valid credential → `403 forbidden` with
  `details.required_scope`.

### 1.3 CSRF (cookie sessions only)

Every **cookie-session mutation** (`POST`, `PUT`, `PATCH`, `DELETE`) must send
the session's CSRF token in the **`X-CSRF-Token`** request header
(case-insensitive). Send the token returned by `/auth/setup`, `/auth/login`,
`/auth/me`, or `/auth/status` (or read the `vundabar_csrf` cookie). If the
`vundabar_csrf` cookie is present on the request it must also match the header
— a matching cookie **alone** is never accepted, because browsers attach
cookies to cross-site requests automatically. Missing/mismatched →
`401 invalid_csrf` (`details.header = "x-csrf-token"`).

- **Bearer API keys are exempt** from CSRF (no ambient browser credential).
- `GET`/`HEAD` never require CSRF.
- Mutations that require CSRF are marked **CSRF** in the endpoint tables below;
  this includes `/auth/logout`, `/auth/password`, `/auth/sign-out-all`,
  `/auth/sessions/{id}`, `/auth/api-keys*`, all admin mutations, collections,
  progress/likes/bookmarks/annotations, AO3 handoff/clear/import, translation
  prefs/jobs, trickplay regeneration, and scan triggers.
- The login/setup endpoints themselves are unauthenticated and need no CSRF.

### 1.4 RBAC, ACLs and visibility

- **Admin** accounts bypass per-library ACLs and may call `/api/v1/admin/*`
  (with an admin cookie session or an admin-role API key carrying the `admin`
  scope).
- **Members** only see libraries granted in `account_library_access` (Admin →
  Users & ACLs). A member's accessible library ids are computed per space
  (`accessible_library_ids`), always scoped by the credential's read scope:
  `read:watch` for Watch routes, `read:read` for Read/AO3/translation routes.
- **ACL ordering:** catalog/search queries filter by accessible library ids
  so ungranted entries are absent rather than merely forbidden. Direct
  resource routes (item/work/series/playback/artwork/pages/chapters/streams/
  subtitles/fonts/trickplay resources) check the owning library:
  - library not found or wrong space → `404 not_found`;
  - library exists but is not granted to the member → `403 forbidden`;
  - existing resource inside an accessible library → `200`;
  - materialized resource whose path is missing on disk/cache → `404`.
- **AO3-cached works** (`read_works.library_id IS NULL`, `kind='ao3'`) are
  visible to any account holding `read:read`; their progress/bookmarks/
  annotations are per-account.
- **Per-account isolation:** progress, likes, collections, bookmarks,
  annotations, AO3 sessions, translation prefs/jobs/audit are keyed by the
  authenticated account. Another account's collection/job/annotation is `404`.
- Scope table: `read:watch` — every Watch `GET`; `read:read` — every Read,
  AO3 and translation `GET` plus `POST /read/ao3/works/{id}/import`;
  `write:progress` — every user-state mutation and scan/trickplay trigger
  (plus admin `admin` scope for `/admin/*`).
- Collection `GET`s are user-state endpoints: any authenticated credential may
  read its own collections (no read scope required); entries are resolved with
  ACL checks so ungranted entries are omitted from the detail response.

### 1.5 Pagination

Two pagination styles are used:

- **Keyset cursors** (`cursor=<opaque>`): Watch item listings, Read work
  listings, `/watch/likes|history|continue`, `/read/likes|history|continue`.
  The cursor is an opaque URL-safe base64 value encoding the last item's sort
  key + id; invalid cursors → `400 bad_request` (`invalid cursor`). Responses
  carry `page: { limit, next_cursor?, total? }`; `next_cursor` is `null`/
  omitted on the last page. `next_cursor` is also mirrored at the top level of
  `WatchItemsPage`/`ReadWorksPage` for convenience.
- **Numeric keyset** for `GET /admin/activity`: `cursor` is the numeric
  activity `id` of the last entry of the previous page; invalid → `400`.
- **Offset-free lists** (limit-only): `/admin/tasks/runs?task_id=&limit=`
  (default 20, max 100, newest first), `/read/translations/audit?limit=`
  (default 100, max 500), `/admin/metadata/queue?status=&limit=`
  (default 100, max 200), `/admin/activity?limit=` (default 20, max 100).
- Limit clamps are applied server-side; unknown/out-of-range values clamp
  rather than error, except enum-like filters (`sort`, `order`, `kind`,
  `space`, `status`) which validate and return `422 validation_failed` /
  `400 bad_request` on unknown values.

### 1.6 Caching, validators and security headers

- **API JSON:** `Cache-Control: no-store` (set by the global headers
  middleware for `/api/*` except media/stream/artwork/page/resource routes).
- **Static Web Shell assets:** ETag (short SHA-256) + `If-None-Match` → `304`;
  `index.html` is `no-cache`, `/wasm/*` is `public, max-age=86400`, other
  assets `public, max-age=3600`. Extension-less non-asset paths fall back to
  `index.html` (SPA deep links); `/wasm/*` files carry `application/wasm` /
  JS content types.
- **Artwork** (`/watch/artwork/*`, `/read/artwork/*`): bytes from
  `media.db:artwork_cache` or the `cache_dir` artwork file; sniffed raster MIME
  (`image/jpeg`, `image/png`, `image/webp`, ...; never SVG as a cover); strong
  `ETag` + `If-None-Match` → `304`; `Cache-Control: private, max-age=3600` or
  `public, max-age=86400, immutable` (ACL-gated → private); `nosniff`.
- **Reader pages, resources, subtitles, fonts, trickplay tiles, HLS
  playlists/segments:** `ETag`/`304` where deterministic; `nosniff`;
  `Cache-Control` appropriate for the resource.
- **Direct stream:** `Accept-Ranges: bytes`, `Content-Disposition: inline`,
  `Content-Type` from the container, `Content-Length`, single-range
  `206 Partial Content` (`Content-Range: bytes start-end/total`), `HEAD`
  returns headers without a body, unsatisfiable/multi-range/malformed Range →
  `416` with `Content-Range: bytes */total` (empty body).
- **Security headers on every response:**
  `Content-Security-Policy: default-src 'self'; frame-ancestors 'none'; script-src 'self' 'wasm-unsafe-eval'; worker-src 'self'; style-src 'self'; img-src 'self' data:; media-src 'self' blob:; connect-src 'self'; object-src 'none'`,
  `X-Content-Type-Options: nosniff`, `X-Frame-Options: DENY`,
  `Referrer-Policy: same-origin`,
  `Permissions-Policy: camera=(), microphone=(), geolocation=(), payment=()`,
  `Cross-Origin-Resource-Policy: same-origin`.
- **Backup download:** `application/vnd.sqlite3`,
  `Content-Disposition: attachment; filename="<name>"`, `Cache-Control:
  no-store`.
- **Error envelope responses:** JSON, `no-store`, plus security headers.

### 1.7 Server-Sent Events (`GET /api/v1/events`)

`GET /api/v1/events` opens a long-lived `text/event-stream` (requires any
authenticated credential — cookie session or Bearer; `EventSource` uses the
cookie, non-browser clients can set `Authorization: Bearer`). Each SSE
`data:` line is one JSON-serialized `SseEvent`; the event kind is the `"type"`
field inside the payload (there are no named SSE `event:` lines). The first
event is always `hello`; a `heartbeat` is sent every 15 s and as a synthetic
keep-alive after broadcast lag; a `: keep-alive` comment is emitted every 15 s.
`Cache-Control` is not set to no-store on this route; proxies must disable
response buffering for `/api/v1/events`.

| `type` | Payload fields | When |
| :--- | :--- | :--- |
| `hello` | `version`, `git_rev`, `capabilities: string[]`, `server_time_ms` | Immediately on connect. `capabilities` is the same list as `/health`: `watch`, `read`, `readers.fixed`, `readers.reflowable`, `ao3`, `translation`, `playback.hls`, `trickplay`, `admin`, `offline_ledger`, `search`. |
| `scan_progress` | `library_id`, `library_name`, `space`, `phase`, `files_total`, `files_done`, `items_created`, `items_updated`, `items_skipped`, `errors`, `done` | Throughout a library scan (throttled), and once with `done: true` in a terminal phase. `phase` ∈ `queued`, `discovering`, `probing`, `persisting`, `pruning`, `completed`, `failed`, `cancelled`. |
| `job_progress` | `job_id`, `kind`, `label`, `status`, `pct`, `message`, `done` | Background jobs: trickplay (`job_id` `trickplay-...`), translations (`job_id` = translation job id `translation-<uuid>`), scheduled task runs (`job_id` = `task-<run_id>`). `status` ∈ `queued`, `running`, `completed`, `failed`, `cancelled`. |
| `library_updated` | `library_id`, `space` | After a scan reaches a terminal state (and metadata changes), telling catalogs to refresh. |
| `heartbeat` | `server_time_ms` | Every 15 s, and on subscriber lag. |

Reconnect behavior (implemented by the Web Shell; recommended for clients):
on SSE error, show an offline state and probe `GET /api/v1/health` every 5 s
with a 3–4 s timeout; on a healthy probe, mark online and reopen
`EventSource` (a fresh connection re-sends `hello`). Do not assume `id:`/
`Last-Event-ID` replay — no event ids are emitted and scans/jobs are also
queryable via `GET /admin/scans`, `GET /admin/overview`, `GET /admin/tasks/runs`
and `GET /read/translations/jobs` after reconnect. Treat SSE as an
optimization; state is authoritative through the REST reads.

---

## 2. Public routes

| Method & path | Auth | Request | Response |
| :--- | :--- | :--- | :--- |
| `GET /api/v1/health` | none | — | `HealthResponse { status: "ok", version, git_rev, server_time_ms, capabilities }` — liveness/identity probe; never touches the DBs. |
| `GET /api/v1/meta` | none | — | `ServerMetaResponse { version, git_rev, server_time_ms, capabilities, branding: { title, tagline, accent? } }` — bootstrap branding for login/setup screens. |
| `GET /api/v1/events` | any credential | — | SSE stream (§1.7). |

---

## 3. Auth, sessions and API keys

Cookie names/attributes are listed in §1.2. `AuthMeResponse` =
`{ account: AccountDto, csrf_token, scopes: string[] }`; `AccountDto` =
`{ id, username, role: "admin"|"member", disabled, created_at }`.

| Method & path | Auth / scope / CSRF | Request | Response |
| :--- | :--- | :--- | :--- |
| `GET /api/v1/auth/status` | none | — | `AuthStatusResponse { needs_setup, authenticated, account?, csrf_token?, scopes }`. `needs_setup` is true while no account exists; `authenticated` reflects a valid cookie session. |
| `POST /api/v1/auth/setup` | none (only while no account exists) | `{ username, password }` | `AuthMeResponse` + sets session/CSRF cookies. `409 setup_completed` once any account exists. Username 1–32 chars `[A-Za-z0-9._-]`; password ≥ 8 chars (≤ 256, not blank). |
| `POST /api/v1/auth/login` | none | `{ username, password }` | `AuthMeResponse` + sets cookies. Wrong credentials → `401 invalid_credentials`; disabled account → `403 account_disabled`; activity logs `auth.login`/`auth.login_failed` (no password). |
| `POST /api/v1/auth/logout` | any / CSRF | — | `{ ok: true }` + clears both cookies; revokes the current session. |
| `GET /api/v1/auth/me` | any | — | `AuthMeResponse` (`csrf_token` is the session's token; for Bearer keys it is empty and `scopes` lists the key's scopes). |
| `POST /api/v1/auth/password` | any / CSRF | `{ current_password, new_password }` | `{ ok: true }`. Verifies current password (Argon2id), validates new (≥ 8 chars), revokes the account's **other** sessions. Wrong current → `401 invalid_credentials`. |
| `POST /api/v1/auth/sign-out-all` | any / CSRF | — | `SignOutAllResponse { revoked: u64 }` + clears cookies; revokes every session of the account (API keys are not revoked). |
| `GET /api/v1/auth/sessions` | any | — | `Vec<SessionDto>` — own active/expired sessions: `{ id, account_id, username, created_at, expires_at, last_seen_at?, user_agent?, current }`. |
| `DELETE /api/v1/auth/sessions/{id}` | any / CSRF | — | `{ ok: true }`; revokes one of **own** sessions (`404` if not owned); clears cookies if it was the current session. |
| `GET /api/v1/auth/api-keys` | any | — | `Vec<ApiKeyDto>` — own key metadata (`{ id, name, prefix, scopes, created_at, last_used? }`), never tokens. |
| `POST /api/v1/auth/api-keys` | cookie session only, `write:progress` (or admin session) / CSRF | `{ name, scopes: ["read:watch"\|"read:read"\|"write:progress"\|"admin", ...] }` | `CreatedApiKeyResponse { key: ApiKeyDto, token: "vnd_..." }` — token shown once. Requires a **browser session**; Bearer keys get `403` ("API key management requires a browser session"). Name 1–64 chars, scopes non-empty/de-duplicated. |
| `DELETE /api/v1/auth/api-keys/{id}` | cookie session only, `write:progress` (or admin) / CSRF | — | `{ ok: true }`; revokes own key (`404` if not owned). |

Notes:

- `GET /api/v1/auth/status` returns `authenticated: false` when `needs_setup`
  is true even if a stale cookie exists.
- Setup is one-shot per database; the first account is always an `admin`.
- Passwords are hashed with Argon2id in `spawn_blocking`; login compares
  against a dummy hash for unknown users so timing does not reveal account
  existence.
- The CSRF token is bound to the session; logging in/out rotates it.

---

## 4. Collections (shared Watch/Read user state)

Per-account named lists. `CollectionDto` = `{ id, name, space, entry_count,
created_at, updated_at }`; `CollectionDetailDto` = `{ collection, entries:
[CollectionEntryDto] }`; `CollectionEntryDto` = `{ entry_id, space, title,
subtitle?, year?, palette_seed?, route, added_at }` (`route` is the client
route, e.g. `/watch/item/1`, `/watch/series/2`, `/read/work/3`).

| Method & path | Auth / scope / CSRF | Request | Response |
| :--- | :--- | :--- | :--- |
| `GET /api/v1/collections?space=watch\|read` | any | optional `space` filter | `Vec<CollectionDto>`; invalid space → `422`. |
| `POST /api/v1/collections` | any / `write:progress` / CSRF | `CreateCollectionRequest { space, name }` | `CollectionDto`. Name 1–64 chars; duplicate name in the same space (`UNIQUE`) → `409 conflict`. |
| `GET /api/v1/collections/{id}` | any | — | `CollectionDetailDto`; entries resolved with ACL checks — entries in ungranted libraries are silently omitted; another account's collection → `404`. |
| `DELETE /api/v1/collections/{id}` | any / `write:progress` / CSRF | — | `{ ok: true }`; `404` if not owned. |
| `POST /api/v1/collections/{id}/items` | any / `write:progress` / CSRF | `CollectionItemsRequest { space, entry_id }` | `{ ok: true }` (idempotent); space must match collection (`422`); entry must exist in that space (`404`) and be ACL-visible (`403`). |
| `DELETE /api/v1/collections/{id}/items/{entry_id}` | any / `write:progress` / CSRF | — | `{ ok: true }`; `404` if the entry is not in the collection. |

Detail endpoints for Watch/Read items include `collections: CollectionRef[]`
(`{ id, name }`) for the caller's collections containing the entry.

---

## 5. Search

`GET /api/v1/search?space=watch|read&q=<query>&limit=<1..50>` — hybrid
space-scoped search.

- `space` default `watch`; invalid → `422 validation_failed`. Scope:
  `read:watch` for `watch`, `read:read` for `read` (missing → `403`).
- `q` grammar (shared with the Web and Mobile clients; directives start at a
  token boundary):
  - Everything that is not a directive is free text; `?` and `#` stay in the
    echoed text while matching uses its alphanumeric tokens (`foo@bar`,
    `email@example.com`, `!important` stay free text). Quoted spans group words
    (`"science fiction"`) with the quotes stripped from the stored text; an
    unclosed quote consumes the rest of the query.
  - `@tag` includes a content tag (multiple includes are ANDed) and `!@tag`
    excludes it. Names are trimmed, lowercased and deduped per list; a tag may
    appear in both lists (`@tag !@tag`), in which case exclusion wins.
  - `@<LibraryName>` filters to that library and `!@<LibraryName>` excludes it;
    matching is exact against accessible library names after trim + case
    folding (`@"Watch A"`, `!@"slow burn"` for multi-word names). Library-only
    browse (`@"Watch A"`, `@AO3`) returns every entry in that scope (items/works
    plus series, ordered by `sort_title` then id).
  - `@AO3` is Read-only: it selects AO3-cached works (`library_id IS NULL`) and,
    when one exists, an accessible Read library literally named `AO3`; `!@AO3`
    excludes both. In Watch space `@AO3` has no special meaning: it resolves
    like any other `@` directive (a Watch library named `AO3` first, otherwise
    a content tag).
  - Bare `@`/`!@` and empty quoted names (`@""`) are empty directives: dropped
    from both tags and text. Exclude-only queries (`!@tag`, `!@Library`,
    `!@AO3` with no text or include) return no results.
- **ACL & precedence:** indices cover the whole space; every request filters by
  the caller's `accessible_library_ids`, so ungranted libraries never appear.
  AO3-cached works (`library_id IS NULL`) are visible with `read:read`. An
  accessible library whose name equals a content tag wins: the token filters
  the library and is not also applied as a tag (for `!@` it excludes the
  library, not the tag). Names of libraries the caller cannot access are never
  resolved as libraries — they stay content tags, so a member's results are
  identical whether a hidden library with that name exists or not (no existence
  oracle, no entry leakage). A directive that resolves to no accessible library
  and no `@AO3` therefore matches only content tagged with that literal value.
- `limit` default 24, clamped `1–50`.
- Engine: an in-memory `nucleo` fuzzy index per space (built lazily from
  batched SQL queries, invalidated by `search_rev`/`library_rev` counter bumps
  on scans/catalog+ACL changes) with a SQLite FTS5 fallback (`mode: "fts"`,
  `fallback: true`, `warning: "search index over memory budget; using FTS5"`)
  when the estimated index footprint exceeds `search_index_budget_mib`.
- Response `SearchResponse`: `{ space, query, mode: "nucleo"|"fts",
  include_tags, exclude_tags, results: [SearchHit], total, fallback, warning? }`.
  `SearchHit` = `{ space, entry_id, kind, title, subtitle?, year?, overview?,
  poster_url?, palette_seed?, library_id, library_name, route, score,
  matched_tags }`; `kind` is `film|episode|series|manga|comic|novel|book|ao3`.
  `include_tags` / `exclude_tags` echo the normalized directives parsed from
  `q` (including `@<Library>` and Read `@AO3`, lowercased) so clients can render
  removable chips; `matched_tags` contains only content-tag includes (library
  and AO3 directives are omitted); `total` is the number of hits returned
  after `limit` truncation, not the total match count.
  `poster_url` is set only when artwork exists in `artwork_cache`, using
  collision-safe explicit routes: Watch series →
  `/api/v1/watch/artwork/series/{series_id}/poster`; Watch items/episodes →
  `/api/v1/watch/artwork/{item_id}/poster` (an episode without its own poster
  is advertised when its series has one, and the item route falls back to the
  series artwork); Read series → `/api/v1/read/artwork/series/{series_id}/cover`;
  Read works → `/api/v1/read/artwork/{work_id}/cover`. Series always use the
  explicit `/artwork/series/...` route because the bare artwork route resolves
  items/works first and series/work ids can collide. `score` is the fuzzy score
  (FTS fallback uses a fixed score).

```sh
curl -sS -b jar -G 'http://127.0.0.1:8097/api/v1/search' \
  --data-urlencode 'space=read' --data-urlencode 'q=frieren @fantasy !@harem' --data-urlencode 'limit=10'

# Library scope + quoted multi-word tag; `@AO3` also works in Read space.
curl -sS -b jar -G 'http://127.0.0.1:8097/api/v1/search' \
  --data-urlencode 'space=watch' --data-urlencode 'q=@"Watch A" @fantasy !@"slow burn"' --data-urlencode 'limit=10'
```

---

## 6. Watch space

DTOs are in `server/crates/vundabar-types/src/watch.rs`; all Watch reads need
`read:watch`; state mutations need `write:progress` + CSRF. Library/item ACL
checks apply to every endpoint. Watch and Read are strictly isolated.

### 6.1 Home & catalog

| Method & path | Scope / CSRF | Query / body | Response |
| :--- | :--- | :--- | :--- |
| `GET /api/v1/watch/home` | `read:watch` | — | `WatchHomeDto { libraries: [LibraryDto], continue_watching: [WatchItemCard], next_up: [WatchItemCard], recently_added: [WatchItemCard] }` — ACL-filtered; each shelf is capped at **12**: `continue_watching` = in-progress items (`position_ms > 0 && watched = 0`) by most recent progress; `next_up` = per series with any watched/in-progress episode, the first unwatched episode after the last engaged one (fallback: first unwatched), ordered by last-progress recency; `recently_added` = newest `added_at`. |
| `GET /api/v1/watch/libraries` | `read:watch` | — | `Vec<LibraryDto>` — accessible Watch libraries only, with `entry_count` (film/episode rows) and `cover_url` when known. |
| `GET /api/v1/watch/libraries/{id}/items` | `read:watch` | `WatchItemsQuery`: `sort=title\|year\|added\|duration\|rating` (default `title`; `rating` orders by `COALESCE(rating, 0)` and is not emitted on cards — only `WatchItemDetail.rating` exposes it), `order=asc\|desc` (default asc for `title`/`duration`, desc for `year`/`added`/`rating`), `unwatched=true`, `genre`, `year`, `studio`, `person`, `tag`, `q`, `limit` (default 48; clamped 1–200), `cursor` | `WatchItemsPage { library: LibraryDto, items: [WatchItemCard], page: PageInfo, next_cursor? }`. Keyset pagination (`next_cursor` both in `page` and top-level; `page.total` = filtered total); filters combine with AND; `q` is an escaped LIKE match over item title, series title and overview. `403`/`404` per §1.4. |
| `GET /api/v1/watch/libraries/{id}/facets` | `read:watch` | — | `WatchFacetsDto { genres, years, studios, people, tags }` for the library's items (sorted; years descending numeric). |
| `GET /api/v1/watch/items/{id}` | `read:watch` | — | `WatchItemDetail { item: WatchItemCard, overview?, rating?, genres, tags, studios, people: [PersonCredit], series?, season?, media_file?, streams: [WatchStreamDto], chapters: [WatchChapterDto], segments: [WatchSegmentDto], palette?, collections: [CollectionRef], playable, next_episode? }`. `poster_url`/`backdrop_url` are `Some` only when artwork rows exist (`artwork_cache`), checked in batch; `palette` is present when computed; `playable` is true when a media file/stream exists. |
| `GET /api/v1/watch/series/{id}` | `read:watch` | — | `WatchSeriesDetail { series: WatchSeriesSummary, seasons: [WatchSeasonGroup], palette?, favorite, next_up?, similar: [WatchItemCard], collections: [CollectionRef] }`. `seasons` ordered by season number; episodes within a season by episode number; `similar` from the same library/genres (bounded). |
| `GET /api/v1/watch/artwork/{id}/{kind}` | any authenticated credential (ACL-checked; scope not re-checked) | `kind` ∈ `poster\|backdrop\|logo\|thumb` (unknown → `404`) | Image bytes. `id` resolves a Watch item first, then a series; an item without its own artwork falls back to its series artwork; `404` when absent/unreadable; ACL via the resolved library (`403` when ungranted); sniffed raster MIME only (never SVG), strong `ETag` (sha256) + `If-None-Match` → `304`, `Cache-Control: private, max-age=3600`, `nosniff`. Series cards/hits use the explicit `/watch/artwork/series/{id}/{kind}` route to stay collision-safe; item cards use `/watch/artwork/{item_id}/{kind}` (with series fallback). |
| `GET /api/v1/watch/artwork/series/{id}/{kind}` | `read:watch` (ACL via the series' library) | `kind` ∈ `poster\|backdrop\|logo\|thumb` | Same response rules, resolving the id explicitly as a Watch series (no item fallback attempt). |
| `GET /api/v1/watch/likes` | `read:watch` | `limit` (default 50, clamped 1–200), `cursor` | `WatchListDto { items: [WatchItemCard], page }` — favorited **items** (positive like entries; the internal series-favorite keys are not listed), ACL-filtered, newest like first. |
| `GET /api/v1/watch/history` | `read:watch` | `limit` (default 50, clamped 1–200), `cursor` | `WatchListDto` — items with watch progress, most recently updated first, ACL-filtered. |
| `GET /api/v1/watch/continue` | `read:watch` | `limit` (default 24, clamped 1–200; `cursor` is ignored/not supported) | `WatchListDto` — in-progress items (`position_ms > 0 && watched = 0`), most recent first, ACL-filtered; same shelf as Home's `continue_watching` with a larger cap. |

`WatchItemCard` fields: `{ id, library_id, series_id?, kind:
"film"|"episode"|"extra", title, subtitle?, year?, season_number?,
episode_number?, duration_ms, overview?, palette_seed?, poster_url?,
backdrop_url?, added_at, progress?: WatchProgressDto, favorite, progress_pct }`.
`WatchProgressDto` = `{ position_ms, duration_ms, watched, updated_at }`.
`WatchStreamDto` = `{ index, kind, codec, profile?, language?, title?, width?,
height?, channels?, bitrate?, level?, is_default, is_forced, is_external,
hdr_format? }`. In `WatchItemDetail.streams`, `kind` is `video`,
`audio`, `subtitle` or `attachment` (embedded MKV font attachments; `codec` is
the attachment MIME type). Subtitles include embedded streams
(`is_external: false`) and sibling sidecar files (`is_external: true`).
External sidecar files are not exposed as `WatchMediaFileDto` rows; `playable`
is true when the item has a media file with a video stream. `WatchMediaFileDto` = `{ id, container, duration_ms, width?,
height?, video_codec?, audio_codec?, size_bytes, label? }`. `PersonCredit` =
`{ name, role, character?, ordering }`. `WatchChapterDto` = `{ start_ms,
end_ms?, title? }`; `WatchSegmentDto` = `{ kind, start_ms, end_ms, source }`.

### 6.2 Progress, played, favorite

| Method & path | Scope / CSRF | Body | Response |
| :--- | :--- | :--- | :--- |
| `POST /api/v1/watch/items/{id}/progress` | `write:progress` + CSRF | `WatchProgressUpdate { position_ms, duration_ms?, watched? }` | `WatchProgressDto` (`{ position_ms, duration_ms, watched, updated_at }`); item ACL. `duration_ms` omitted/0 → the item's probed duration; `position_ms` is clamped to `[0, duration]`; an explicit `watched` wins (`true` with position 0 → position becomes duration); otherwise the item auto-marks watched when `position/duration >= 0.9` (never when duration is 0). |
| `POST /api/v1/watch/items/{id}/played` | `write:progress` + CSRF | `PlayedRequest { watched }` | `WatchProgressDto`: `true` → `position_ms = duration_ms`, `watched = true`; `false` → `position_ms = 0`, `watched = false`. |
| `POST /api/v1/watch/items/{id}/favorite` | `write:progress` + CSRF | `FavoriteRequest { favorite }` | `{ ok: true }` — idempotent favorite toggle for an item; drives `WatchItemCard.favorite` and `/watch/likes`. |
| `POST /api/v1/watch/series/{id}/favorite` | `write:progress` + CSRF | `FavoriteRequest { favorite }` | `{ ok: true }` — favorite toggle for a series (`WatchSeriesDetail.favorite`); stored in `likes` under a negative internal entry key so it never appears in `/watch/likes`. |

### 6.3 Trickplay

| Method & path | Auth / scope / CSRF | Request | Response |
| :--- | :--- | :--- | :--- |
| `GET /api/v1/watch/items/{id}/trickplay` | `read:watch` | — | `TrickplayManifestDto { item_id, media_file_id, available, generated, interval_secs, tile_width, tile_height, cols, rows, count, tiles: [{ index, start_ms, url }] }`. If the library has `options.trickplay_enabled == true` and no fresh sheet exists, generation is triggered lazily (bounded `spawn_blocking`, per-media lock; failure is logged and swallowed) so a short video may be `available: true, generated: true` on first request. With the option off, a fresh cached sheet is still served if present; otherwise `available: false`, `generated: false`, empty `tiles` (never an error). No media file → `available: false`. |
| `POST /api/v1/watch/items/{id}/trickplay` | `write:progress` + CSRF | empty or `{}` | `TrickplayManifestDto` — force regeneration (runs even if the library's trickplay option is off; `404` when the item has no media file; an ffmpeg/generation failure surfaces as `500 internal` instead of a manifest). |
| `GET /api/v1/watch/trickplay/{media_file_id}/{tile}` | `read:watch` | `tile` is the sprite-sheet index (`0..`) | Sprite JPEG (cached under `cache_dir/trickplay/<media_file_id>/`, 5×5 tiles of 320×180 at 10 s intervals), ACL via the media file's item → library; `ETag`/`304`; `404` when not generated/tile out of range. |

Layout: `interval_secs` default 10, 5×5 tiles of 320×180 JPEG (`tile_width=320`,
`tile_height=180`, `cols=5`, `rows=5`), `count = max(1, ceil(duration_ms /
(interval_secs*1000)))` frames; tile `i` starts at `i * interval_secs * cols *
rows` seconds; the manifest URL is `/api/v1/watch/trickplay/{media_file_id}/{i}`
(`tile` is the sprite-sheet index). Sheets are cached under `cache_dir`, never
in the library root. Regions are generated with `ffmpeg`; missing ffmpeg →
unavailable manifest, never a 500.

### 6.4 Playback planning, streaming, subtitles & fonts

| Method & path | Auth / scope / CSRF | Request | Response |
| :--- | :--- | :--- | :--- |
| `POST /api/v1/watch/items/{id}/playback-info` | `read:watch` | `PlaybackInfoRequest { audio_stream_index?, subtitle_stream_index?, start_position_ms?, max_height?, supported_video_codecs?, supported_audio_codecs?, force_transcode?, preferred_audio_language?, preferred_subtitle_language?, subtitle_mode?, force_software_transcode? }` (empty body/`{}` accepted) | `PlaybackInfo` — see below. Item ACL; `404` for missing item/media. |
| `GET\|HEAD /api/v1/watch/stream/direct/{media_file_id}` | `read:watch` | optional `Range: bytes=...` | Original file bytes with `Accept-Ranges: bytes`, `206`/`Content-Range` for single ranges, `200` full, `416` unsatisfiable, `Content-Disposition: inline`, `Content-Type` from container; `404` if the media row or file is missing; ACL via the owning item. |
| `GET /api/v1/watch/stream/hls/{session_id}/master.m3u8` | `read:watch` | — | Master playlist (static, `application/vnd.apple.mpegurl`); never starts `ffmpeg`. |
| `GET /api/v1/watch/stream/hls/{session_id}/stream.m3u8` | `read:watch` | — | Full-timeline VOD media playlist (`fMP4`; `#EXT-X-PLAYLIST-TYPE:VOD`, `#EXT-X-MAP:URI="init.mp4"`, `#EXT-X-INDEPENDENT-SEGMENTS`, every `seg_%05d.m4s` + `#EXT-X-ENDLIST`). Returned immediately, before `ffmpeg` starts. Segments target 6 s; the final segment carries the remainder (tiny end-of-container tails ≤250 ms caused by audio priming are folded into the previous segment so the playlist never declares a segment FFmpeg will not produce). |
| `GET /api/v1/watch/stream/hls/{session_id}/{file}` | `read:watch` | `file` = `init.mp4` or `seg_00000.m4s`... | Init segment (`video/mp4`) or media segment (`video/iso.segment`), both `Cache-Control: private, max-age=3600`. The first request for a missing `init`/segment lazily spawns the session's FFmpeg runner at the requested segment (`-start_number N`, input `-ss N*6`); requests wait up to ~15 s for the segment to be written and may return `503 service_unavailable` with `details.state = "starting"` / `"at_capacity"` / `"failed"` and `details.retry_after_ms`. A request for the last declared segment after FFmpeg exited cleanly without producing it returns `404` with `details.state = "end_of_stream"` instead of respawning. Anything else → `404`. |
| `GET /api/v1/watch/playback/sessions` | any credential (ACL-filtered; no read scope check) | — | `Vec<PlaybackSessionDto>` — active live sessions for libraries the caller can access (admin: all; member: sessions of granted Watch libraries; sessions are server-wide per library, not private per account): `{ id, item_id, media_file_id, tier, created_at, last_seen_at, expires_at, running }`, sorted by `created_at`. |
| `DELETE /api/v1/watch/playback/sessions/{session_id}` | `read:watch` + CSRF | — | `{ ok: true }` — stop the session (any session in a Watch library the caller can access), kill ffmpeg and remove its temp dir; `404` for an unknown/expired session (`details.state: "expired"`). |
| `POST /api/v1/watch/playback/sessions/{session_id}/heartbeat` | `read:watch` + CSRF | — | `PlaybackSessionHeartbeatDto { session_id, expires_at }` — refresh the session's 30-minute metadata lease and return the new expiry; `404` for a missing/expired/stopped session (`details.state: "expired"`). The FFmpeg child is parked after 90 s without a segment/init request independently of heartbeats; the next segment request transparently respawns it. Only HLS sessions have IDs; direct play has none. |
| `GET /api/v1/watch/playback/preferences` | `read:watch` | — | `PlaybackPreferencesDto { audio_language?, subtitle_language?, subtitle_mode, auto_play_next }` — the caller's account defaults; missing/corrupt stored data yields defaults (`null`, `null`, `"auto"`, `true`). |
| `PUT /api/v1/watch/playback/preferences` | `write:progress` + CSRF | `PlaybackPreferencesDto` (empty body → defaults) | Normalized preferences. Language tags are lowercased BCP-47-like tags (`en`, `eng`, `pt-br`); underscores are rejected with `422 validation_failed` (`details.field`). Stored in `account_settings` under `watch.playback.preferences`; no schema change. |
| `GET /api/v1/watch/subtitles/{media_file_id}/{stream_index}` | `read:watch` | optional `?format=raw` | WebVTT text (`text/vtt; charset=utf-8`) from embedded text streams (extracted via ffmpeg with `-vn -an -dn`, 120 s timeout) or sibling `.srt/.vtt/.ass` files (converted/cached under `cache_dir/subtitles`), or raw subtitle bytes when `format=raw` (ASS/SSA → `text/x-ssa; charset=utf-8`, used by the `jassub` renderer). Concurrent requests for the same artifact are single-flight coalesced onto one FFmpeg run. `nosniff`; ACL via item. `404` for unknown stream; `503` when ffmpeg is unavailable or extraction times out (`details.state: "timeout"`). |
| `GET /api/v1/watch/fonts/{media_file_id}/{attachment_index}` | `read:watch` | — | Extracted MKV font attachment bytes (cached under `cache_dir/fonts`), `nosniff`, ACL via item; `404` when absent. |

`PlaybackInfo` fields: `{ item_id, media_file_id, tier, reason, duration_ms,
direct_url?, hls_url?, hls?: HlsInfoDto, video_streams, audio_streams,
subtitle_streams, selected_audio_index?, selected_subtitle_index?,
subtitle_tracks: [SubtitleTrackDto], fonts: [FontAttachmentDto], chapters:
[WatchChapterDto], segments: [WatchSegmentDto], session_id? }`.

`SubtitleTrackDto` is `{ index, language?, title?, codec, format: "vtt",
is_default, is_forced, requires_burn_in, url, raw_url? }`. `url` always serves
WebVTT (used for text cues and as the ASS fallback); `raw_url` is present for
ASS/SSA tracks (`/api/v1/watch/subtitles/{media_file_id}/{index}?format=raw`)
and consumed by the `jassub` renderer. Image subtitle codecs (PGS/VobSub/DVD/
DVB) are listed with `requires_burn_in: true`; the planner never auto-selects
them, but an explicit `subtitle_stream_index` for one is accepted and forces a
video transcode with server-side overlay burn-in (the reason notes the burn-in
requirement). Selecting a text track/off again renegotiates back to DirectPlay
or Remux when otherwise possible.

**Tier selection** (`PlaybackTier`: `direct_play`, `remux`, `audio_transcode`,
`hw_transcode`, `sw_transcode`; `reason` explains the decision):

- `direct_play`: browser-compatible video codec + browser-compatible default
  audio + a directly playable container (MP4/WebM), no downscale requested →
  `direct_url = /api/v1/watch/stream/direct/{media_file_id}`; no HLS session.
- `remux`: video/audio can be stream-copied but the container is not directly
  playable (e.g. MKV) or a non-default audio stream is selected → fMP4 HLS,
  stream copy.
- `audio_transcode`: video copied; audio is not browser/fMP4-copy compatible
  (e.g. FLAC/DTS/AC-3) or cannot be copied into fMP4 → AAC 192k in fMP4 HLS.
- `hw_transcode` / `sw_transcode`: video codec is not browser-compatible (or
  `max_height` requires downscaling) → H.264/AAC in fMP4 HLS. `hw_transcode`
  is chosen only when the configured `hw_transcode` backend resolves to an
  available encoder (vaapi/qsv/nvenc); otherwise `sw_transcode` with the reason
  noting the unavailable hardware encoder.
- HLS tiers create a session (`session_id`, `hls` = `{ session_id,
  master_url, playlist_url, segment_format: "fmp4", codecs?: "avc1...,
  mp4a...", expires_at }`, `hls_start_ms = 0`) with temp files strictly under
  `transcode_dir/<session_id>/` (0700). `start_position_ms` selects the
  initial segment only; the VOD playlist is never rebased. Concurrency is
  bounded (4 copy/audio remux, 2 video encode). The FFmpeg child is throttled
  with `SIGSTOP`/`SIGCONT` around a ~90 s runway, old segments behind the
  playhead are pruned, an idle child is parked after 90 s, and session metadata
  is reaped after 30 min without access. Playlist requests never wait; first
  segment/init requests may return `503 service_unavailable` with
  `details.state` = `starting`/`at_capacity`/`failed` and
  `details.retry_after_ms`; missing `ffmpeg` → `503 service_unavailable`
  ("ffmpeg is not available...").
- **Audio/subtitle selection:** `audio_stream_index` / `subtitle_stream_index`
  are the container stream indices from `WatchStreamDto.index`. A valid
  explicit index always wins. Otherwise audio follows
  `preferred_audio_language` → default track → first track. Subtitles follow
  `preferred_subtitle_language` and `subtitle_mode` (`auto` default: only
  default/forced tracks; `always`: first preferred text track; `forced`: only
  forced tracks; `off`: none). `subtitle_tracks` always list WebVTT URLs;
  embedded text streams are converted on demand; MKV font attachments are
  exposed as `fonts` (`{ index, file_name, mime_type,
  url: /api/v1/watch/fonts/{media_file_id}/{attachment_index} }`) and passed
  to `jassub` for ASS/SSA typesetting.
- **Capability negotiation:** `supported_video_codecs` (honoured names: `h264`,
  `hevc`, `hevc_main10`, `vp9`, `av1`) and `supported_audio_codecs` (`aac`,
  `mp3`, `opus`, `vorbis`) let the client describe what it can decode.
  Omitting a list keeps the historical browser assumption; an explicitly empty
  list means "supports none" and forces the corresponding transcode, so
  clients that cannot probe should omit the field rather than send `[]`.
  Unknown names are ignored. `force_transcode` forces H.264/AAC HLS;
  `force_software_transcode` forces software libx264/AAC even when hardware
  encoding is configured (and even when no hardware encoder is available).
  `max_height` caps the encoded height (quality ceiling).
- `start_position_ms` is the initial resume position: it selects the HLS
  runner's first segment (`-ss` before `-i`) and is mirrored by the client's
  `hls.js startPosition`; it is not a timeline offset. `max_height` caps the
  encoded height. HLS sessions are server-wide but
  authorized by Watch-library ACL: any member with access to the library can
  stop a session in it; `GET /playback/sessions` lists sessions of the
  caller's accessible libraries (admins see all). Session expiry is enforced
  on every HLS playlist/segment/init and session lookup: an expired session is
  reaped and returns `404` with `details.state: "expired"`. The `hls.js`
  player renegotiates from the exact current position when it sees that state
  (for direct play there is no session). Clients should heartbeat the session
  every ~15 s while visible; a heartbeat sent after expiry receives the same
  `404` and the next stream request drives renegotiation.

### 6.5 Watch item collection helper

There is no separate Watch-only collection toggle route; use the shared
`/api/v1/collections/{id}/items` + Watch item detail's `collections` refs
(§4). `POST /api/v1/watch/items/{id}/collection` is **not registered** in this
build.

---

## 7. Read space

DTOs are in `server/crates/vundabar-types/src/read.rs`; all Read reads need
`read:read`, mutations need `write:progress` + CSRF. Formats:
fixed-page (`cbz`, `cbr`, `cb7`, `pdf`, `djvu`) vs reflowable (`epub`, `fb2`,
`mobi`, `html`, `txt`, `docx`, `rtf`, `ao3`). `ReadWorkKind` = `manga`,
`comic`, `novel`, `book`, `ao3`. `ReaderKind` = `fixed_page` | `reflowable`.

### 7.1 Home, catalog & artwork

| Method & path | Scope / CSRF | Query / body | Response |
| :--- | :--- | :--- | :--- |
| `GET /api/v1/read/home` | `read:read` | — | `ReadHomeDto { libraries: [LibraryDto], continue_reading: [ReadWorkCard], recently_added: [ReadWorkCard] }` — ACL-filtered; continue = progress > 0 and `pct < 0.98` (max 12, most recent first); recently added = newest `added_at` (max 24). |
| `GET /api/v1/read/libraries` | `read:read` | — | `Vec<LibraryDto>` — accessible Read libraries with `entry_count` (works). |
| `GET /api/v1/read/libraries/{id}/works` | `read:read` | `ReadWorksQuery`: `sort=title\|year\|added\|progress` (aliases `recent`, `reading`; default `title`), `order=asc\|desc` (default: asc for title, desc otherwise), `unread=true`, `tag`, `author`, `kind` (`manga\|comic\|novel\|book\|ao3`), `q`, `limit` (default 24, clamped 1–100), `cursor` | `ReadWorksPage { library: LibraryDto, works: [ReadWorkCard], page: PageInfo, next_cursor? }`. `unread=true` excludes works with progress (or finished); `q` LIKE-matches title/author/overview; invalid sort/order/kind/cursor → `422`/`400`. |
| `GET /api/v1/read/libraries/{id}/facets` | `read:read` | — | `ReadFacetsDto { tags, years, authors, kinds }`. |
| `GET /api/v1/read/works/{id}` | `read:read` | — | `ReadWorkDetail { work: ReadWorkCard, palette?, chapters: [ReadChapterSummary], neighbors: NeighborsDto, bookmarks: [BookmarkDto], annotations: [AnnotationDto], collections: [CollectionRef], series?, language?, source_path?, metadata_source? }` — caller's bookmarks/annotations only; `cover_url` only if artwork exists; AO3 works have `library_id: 0` in the card (the DB row is `NULL`). |
| `GET /api/v1/read/series/{id}` | `read:read` | — | `ReadSeriesDetail { series: ReadSeriesSummary, works: [ReadWorkCard], palette?, collections: [CollectionRef], resume_work? }` — works in natural volume/chapter order. |
| `GET /api/v1/read/works/{id}/neighbors` | `read:read` | — | `NeighborsDto { prev_work?, next_work?, index, total }` — previous/next work in the library sequence (series grouped, natural ordering); used for seamless multi-volume chaining. |
| `GET /api/v1/read/artwork/{id}/{kind}` | `read:read` | `kind` ∈ `cover\|backdrop` (other kind → `404`) | Image bytes; `id` resolves a **work first, then a series** (ids collide — clients/cards/series hits use the explicit `work`/`series` routes below); `404` when absent; ACL; sniffed raster MIME (never SVG), `ETag`/`304`, `nosniff`, private cache. |
| `GET /api/v1/read/artwork/work/{id}/{kind}` | `read:read` | `kind` ∈ `cover\|backdrop` | Same, explicitly resolving a work id. |
| `GET /api/v1/read/artwork/series/{id}/{kind}` | `read:read` | `kind` ∈ `cover\|backdrop` | Same, explicitly resolving a series id. |

`ReadWorkCard` = `{ id, library_id, series_id?, series_title?, kind, format,
reader_kind, title, author?, year?, overview?, page_count, chapter_count,
word_count, palette_seed?, cover_url?, added_at, progress?:
ReadProgressDto, progress_pct, liked, tags: [string] }`.
`ReadProgressDto` = `{ work_id, chapter_idx, block_idx, char_offset, pct,
page_idx, updated_at }` (content-anchored: chapter, block, char offset,
fraction, page index). `ReadSeriesSummary` = `{ id, library_id, title,
sort_title, year?, overview?, cover_url?, palette_seed?, work_count, added_at,
updated_at }`. `ReadChapterSummary` = `{ index, title, word_count,
has_translation }`.

### 7.2 Progress, likes & lists

| Method & path | Scope / CSRF | Request | Response |
| :--- | :--- | :--- | :--- |
| `POST /api/v1/read/works/{id}/progress` | `write:progress` + CSRF | `ReadProgressUpdate { chapter_idx?, block_idx?, char_offset?, pct?, page_idx? }` | `ReadProgressDto`. Missing fields keep their previous value (or defaults `0` on first write); negative indices clamp to 0; `pct` finite and clamped `0.0–1.0`; non-finite → `422`. Work ACL. |
| `POST /api/v1/read/works/{id}/like` | `write:progress` + CSRF | `LikeRequest { liked }` | `{ ok: true }`; idempotent set/unset of the caller's like (`liked` reflected in cards/detail). |
| `GET /api/v1/read/likes` | `read:read` | `limit`, `cursor` | `ReadListDto { works: [ReadWorkCard], page }` — liked works (ACL-filtered, newest like first). |
| `GET /api/v1/read/history` | `read:read` | `limit`, `cursor` | `ReadListDto` — works with reading progress, most recently updated first, ACL-filtered. |
| `GET /api/v1/read/continue` | `read:read` | `limit`, `cursor` | `ReadListDto` — works in progress (`pct < 0.98`), most recent first, ACL-filtered. |

### 7.3 Bookmarks & annotations

| Method & path | Scope / CSRF | Request | Response |
| :--- | :--- | :--- | :--- |
| `GET /api/v1/read/works/{id}/bookmarks` | `read:read` | — | `Vec<BookmarkDto>` for the caller, newest first (or anchor order); `BookmarkDto` = `{ id, work_id, chapter_idx, block_idx, char_offset, pct, label, created_at }`. |
| `POST /api/v1/read/works/{id}/bookmarks` | `write:progress` + CSRF | `CreateBookmarkRequest { chapter_idx?, block_idx?, char_offset?, pct?, label? }` | `BookmarkDto`; missing fields default 0; `label` ≤ 200 chars (truncated); `pct` finite clamped `0.0–1.0`; work ACL. |
| `DELETE /api/v1/read/bookmarks/{id}` | `write:progress` + CSRF | — | `{ ok: true }`; `404` if missing or not owned. |
| `GET /api/v1/read/works/{id}/annotations` | `read:read` | — | `Vec<AnnotationDto>` for the caller, reading order; `AnnotationDto` = `{ id, work_id, chapter_idx, start_block, start_char, end_block, end_char, quote, note, color, created_at, updated_at }`. |
| `POST /api/v1/read/works/{id}/annotations` | `write:progress` + CSRF | `CreateAnnotationRequest { chapter_idx?, start_block, start_char, end_block, end_char, quote, note?, color? }` | `AnnotationDto`; `quote` non-empty (trimmed) ≤ 4000 chars; `note` ≤ 4000; `color` ≤ 32 chars and must be a safe palette role / `#RRGGBB` token (default `primary`); inverted/negative range → `422`; work ACL. |
| `PATCH /api/v1/read/annotations/{id}` | `write:progress` + CSRF | `UpdateAnnotationRequest { note?, color? }` | `AnnotationDto`; omitted fields keep their value; `404` if missing/not owned. |
| `DELETE /api/v1/read/annotations/{id}` | `write:progress` + CSRF | — | `{ ok: true }`; `404` if missing/not owned. |

### 7.4 Fixed pages, chapters & resources

| Method & path | Scope | Request | Response |
| :--- | :--- | :--- | :--- |
| `GET /api/v1/read/works/{id}/pages` | `read:read` | — | `PageManifestDto { work_id, reader_kind, format, page_count, pages: [ReadPageEntry], chapters: [ReadChapterSummary] }`. Fixed-page works: `pages` = `[{ index, url: "/api/v1/read/works/{id}/pages/{idx}", width?, height? }]`; reflowable works: `pages` empty and `chapters` lists the chapter entries. `404` for unknown work; `422`/`503` if the format can't be served. Reflowable chapter HTML is served from `media.db:chapter_cache`; fixed pages are rendered/extracted on demand. |
| `GET /api/v1/read/works/{id}/pages/{idx}` | `read:read` | — | Raster page image bytes (`image/jpeg`, `image/png`, ... sniffed; `nosniff`; ETag/304). CBZ: random-access zip entry; CBR: `unrar`; CB7: `sevenz-rust2`; PDF: `mutool`; DjVu: `ddjvu` with in-process PPM→PNG. Rendered pages cached under `cache_dir/pages/<work_id>/<idx>.png` (never in the library root). `404` for out-of-range page; `503` when the required CLI is missing; `422`/`413` for corrupt/oversized archives/pages; work ACL. |
| `GET /api/v1/read/works/{id}/chapters/{idx}` | `read:read` | query `lang=<code>` selects a cached translation; `original=1` includes/returns the original HTML | `ReadChapterContent { work_id, index, title, html, word_count, total_chapters, resources_base?, translated, translated_lang?, original_html? }`. Without `lang` (or no cached translation) the sanitized original HTML from `chapter_cache` is returned (`translated: false`); `?original=1` alone returns the original; `?lang=xx&original=1` returns translated HTML plus `original_html`; `lang` is validated (1–16 chars `[A-Za-z0-9_-]`). Relative resource URLs are rewritten to `/api/v1/read/works/{id}/resources/{href}`. Work ACL; `404` for missing chapter. |
| `GET /api/v1/read/works/{id}/resources/{*path}` | `read:read` | path relative to the EPUB/FB2 resource root | Resource bytes with normalized MIME from `base_mime` (images, CSS, fonts); SVG resources are sanitized (`image/svg+xml; charset=utf-8`; scripts/events/external refs stripped; XML camelCase attributes preserved); `nosniff`; ETag/304; cached under `cache_dir`/`media.db:epub_resources`. `404` for missing/escaped path (path traversal blocked); work ACL. |

Security: all reflowable HTML is sanitized server-side before caching
(`ammonia` + SVG pass); scripts, event handlers, `javascript:` links and
external references are removed; resources are served same-origin with
`nosniff`; SVG is never served as a cover image.

### 7.5 Manual Identify (Read work metadata)

| Method & path | Auth / scope / CSRF | Request | Response |
| :--- | :--- | :--- | :--- |
| `GET /api/v1/read/works/{id}/identify` | `read:read` | query `q` (defaults to the **series title** when the work belongs to a series, else the cleaned work title), `limit` (1–25, default 10) | `IdentifySearchResponse { work_id, query, candidates: [IdentifyCandidate], providers_enabled, failed_providers, provider_status }`; candidate = `{ provider, provider_id, title, authors: [string], year?, overview?, cover_url?, score, format_hint? }`; `provider_status` entry = `{ provider, ok, error?, candidates }` (e.g. Hardcover without a token reports `missing_api_key` here and is not counted in `failed_providers`). Searches enabled providers for the work's kind; `q` supports `provider:id` (e.g. `anilist:30642`), provider URLs (`https://anilist.co/manga/30642`) and ISBN-10/13 in `q` and performs **direct by-id/ISBN lookup** with score `1.0`; `Title - Author` and `(year)` hints only affect scoring (providers receive the title-only query); cover URLs are not fetched during search; `providers_enabled: false` when no provider applies. Work ACL. |
| `POST /api/v1/read/works/{id}/identify/apply` | `write:progress` + CSRF | `ApplyIdentifyRequest { provider, provider_id, title?, overview?, year?, cover_url?, tags?, authors? }` | `ApplyIdentifyResponse { work: ReadWorkCard, applied: false, queued_for_review: true }` — **enqueues** a pending admin review item; the work is not modified until an admin approves (§10.8). `authors` (≤ 16, each 1–100 chars, optional) is stored in the queued candidate and written to the work on approval. |

Admin review queue endpoints are documented under Admin (§13.8) and are owned
by the Read metadata module (`/api/v1/admin/metadata/queue*`, `.../review*`,
`.../locks`, `.../match*`), not by the
admin CRUD module.

---

## 8. AO3

All AO3 routes require `read:read` for reads; mutations additionally require
`write:progress` + CSRF (import also requires `read:read`). Cookies are stored
encrypted per account (`library.db:ao3_sessions`, AES-256-GCM with
`<data_dir>/ao3.key`); no route ever returns a cookie or key. `ao3.enabled`
false → `503 service_unavailable` ("AO3 integration is disabled") for handoff,
search, work and import; session status still reports `configured: false`.

| Method & path | Auth / scope / CSRF | Request | Response |
| :--- | :--- | :--- | :--- |
| `GET /api/v1/read/ao3/session` | `read:read` | — | `Ao3SessionStatus { configured, authenticated, username?, updated_at? }` — `configured = ao3.enabled && base_url non-empty`; `authenticated` true after a handoff; no cookie values. |
| `POST /api/v1/read/ao3/session/handoff` | `write:progress` + CSRF | `Ao3HandoffRequest { cookies: [{ name, value, domain? }] }` | `Ao3SessionStatus`. Cookies are validated (≤ 32 cookies; names 1–128 chars, values ≤ 4096; control chars/header separators rejected; empty pairs skipped), serialized, encrypted and stored; activity logged without values. `503` when AO3 is disabled. |
| `DELETE /api/v1/read/ao3/session` | `write:progress` + CSRF | — | `Ao3SessionStatus` (`authenticated: false`); deletes the stored AO3 cookies only (the key file is kept). |
| `GET /api/v1/read/ao3/search` | `read:read` | `q?`, `fandom?`, `tag?` (comma-separated tags are AND-filtered), `rating?`, `sort?`, `page?` (1–1000, default 1), `limit?` (1–50, default 20) | `Ao3SearchResponse { results: [Ao3WorkCard], page, total?, source: "remote"\|"cache", warning? }`. `Ao3WorkCard` = `{ ao3_id, title, authors, fandoms, tags, summary?, words, chapters, kudos, rating?, warnings, category?, updated_at?, local_work_id? }`. On upstream failure (or zero remote results with cached matches) serves imported works with `source: "cache"` + `warning`; `local_work_id` links to imported rows. |
| `GET /api/v1/read/ao3/works/{ao3_id}` | `read:read` | numeric `ao3_id` | `Ao3WorkDetail { work: Ao3WorkCard, chapter_titles: [string], local_work_id? }`; cached fallback on upstream failure; otherwise `502 upstream_error`; invalid id → `400 bad_request`. |
| `POST /api/v1/read/ao3/works/{ao3_id}/import` | `write:progress` + `read:read` + CSRF | empty body or `{ target_language? }` | `Ao3ImportResponse { local_work_id, title, chapter_count }`. Fetches the work + chapters through the rate-governed client, sanitizes HTML, stores `chapter_cache`/`read_chapters` and creates the `read_works` row (`kind='ao3'`, `format='ao3'`, `source='ao3'`, `library_id=NULL`, `external_id=<ao3_id>`). Work with no chapters → `502`; upstream error → `502`; re-import refreshes the existing row. |

---

## 9. Translations

Provider preferences are per-account (defaults from `settings.translation`);
writes require `write:progress` + CSRF. API keys are write-only and encrypted
with the same `data_dir/ao3.key`; jobs are account-scoped.

| Method & path | Auth / scope / CSRF | Request | Response |
| :--- | :--- | :--- | :--- |
| `GET /api/v1/read/translations/prefs` | `read:read` | — | `TranslationPrefsDto { provider, source_language, target_language, model, endpoint, api_key_configured }`. |
| `PUT /api/v1/read/translations/prefs` | `write:progress` + CSRF | `TranslationPrefsUpdate { provider?, source_language?, target_language?, model?, endpoint?, api_key?, clear_api_key? }` | Updated `TranslationPrefsDto`; omitted fields keep current values; `source_language` empty → `auto`; `target_language` required 1–16 `[A-Za-z0-9_-]`; `model` ≤ 128 printable; `endpoint` `http(s)://` with authority or empty to clear; `api_key` ≤ 4096 printable, write-only; `clear_api_key: true` removes it. |
| `POST /api/v1/read/translations/jobs` | `write:progress` + CSRF | `CreateTranslationJobRequest { work_id, chapter_idx?, source_language?, target_language?, provider? }` | `TranslationJobDto { id, work_id, work_title, chapter_idx?, source_language, target_language, provider, status, progress, total, error?, created_at, updated_at }`; job id `translation-<uuid>`; omitted `chapter_idx` = every chapter; empty effective endpoint → `422`; work ACL. Runs in the background; progress over SSE `job_progress` (`job_id` = job id); cache hit/miss and provider calls are audited. |
| `GET /api/v1/read/translations/jobs` | `read:read` | — | `Vec<TranslationJobDto>` — own jobs, newest first. |
| `GET /api/v1/read/translations/jobs/{id}` | `read:read` | — | `TranslationJobDto`; another account's job → `404`. |
| `POST /api/v1/read/translations/jobs/{id}/cancel` | `write:progress` + CSRF | — | `TranslationJobDto` (status `cancelled`); already cancelled → idempotent 200; `completed`/`failed` → `409 conflict`. |
| `POST /api/v1/read/translations/jobs/{id}/retry` | `write:progress` + CSRF | — | `TranslationJobDto` (`queued`, same id, fresh worker); only `failed`/`cancelled` jobs (`409` otherwise). |
| `GET /api/v1/read/translations/audit` | `read:read` | `limit?` (1–500, default 100) | `Vec<TranslationAuditDto>` — own rows, newest first: `{ id, work_id?, chapter_idx?, provider, target_language, chars, cached, status, created_at }` (`status: "ok"|"error"`; `cached` true for cache hits). |

Translated chapters are read through
`GET /api/v1/read/works/{id}/chapters/{idx}?lang=<target>` (§7.4): a matching
`translation_cache` row is served with `translated: true` and
`translated_lang`; `original=1` also returns `original_html`. Cache rows are
validated against the source chapter `content_hash` (a changed chapter is a
cache miss). Provider retries apply to 429/5xx; 401/403/404 and parse errors
are not retried; cancellation is checked before/after every provider call and
between chunks. Loopback/private provider endpoints require
`security.allow_private_provider_endpoints: true` (see operator guide §11).

---

## 10. Admin (RBAC: admin role + `admin` scope)

All `/api/v1/admin/*` routes require an admin account whose credential carries
the `admin` scope (`AdminUser`): admin cookie session or an admin-role API key
with the `admin` scope. Members get `403 forbidden`; non-admin keys get `403`
("API key does not carry the 'admin' scope"). Cookie-session mutations require
CSRF. Admin actions log activity without secrets.

### 10.1 Overview

| Method & path | Request | Response |
| :--- | :--- | :--- |
| `GET /api/v1/admin/overview` | — | `AdminOverview { version, git_rev, server_time_ms, uptime_secs, bind_addr, accounts, admins, watch_libraries, read_libraries, watch_items, read_works, active_sessions, active_api_keys, storage: { data_dir, cache_dir, transcode_dir, data_dir_bytes, cache_dir_bytes, transcode_dir_bytes }, scans: [ScanProgressDto], jobs: [JobProgressDto], database: { library_db_bytes, media_db_bytes, library_wal_bytes, media_wal_bytes, write_epoch } }`. Storage/file sizes are collected in `spawn_blocking`; `write_epoch` is the current fsync-batcher write window counter. |

### 10.2 Libraries, path validation & scans

| Method & path | CSRF | Request | Response |
| :--- | :--- | :--- | :--- |
| `GET /api/v1/admin/libraries` | — | — | `Vec<LibraryDto>` (all libraries, with `declarative`, `entry_count`, `cover_url?`). |
| `POST /api/v1/admin/libraries` | CSRF | `LibraryUpsertRequest { name, space, kind, root_path, options? }` | `LibraryDto`. Validates name 1–64 unique (case-insensitive), `kind.space == space`, options must be a JSON object, root absolute/existing/readable dir, canonicalized; rejects `422` with `details.field` + `details.code` (`storage_overlap`: `root_inside_storage`/`storage_inside_root`; `root_overlap`: `same_root`/`inside_existing`/`contains_existing`) and conflicts for duplicate names (`409`). `403` when `imperative_libraries=false`. |
| `PATCH /api/v1/admin/libraries/{id}` | CSRF | `LibraryUpsertRequest` (full replacement) | `LibraryDto`. Declarative row → `403` (`details.reason: declarative_library_read_only`); `imperative_libraries=false` → `403` (`imperative_libraries_disabled`); otherwise same validation as create (excluding self from overlap/name checks). |
| `DELETE /api/v1/admin/libraries/{id}` | CSRF | — | `{ ok: true }`; declarative → `403`; `imperative_libraries=false` → `403`; cascade removes its catalog rows (files untouched). |
| `POST /api/v1/admin/libraries/validate` | — (read-only; no CSRF required) | `PathValidationRequest { root_path, space?, exclude_library_id? }` | `PathValidationResponse { valid, root_path, code?, message, readable, writable, detected_files?, warnings }`. Never writes. `code` ∈ `empty_path`, `not_absolute`, `not_found`, `not_accessible`, `not_a_directory`, `not_readable`, `storage_overlap`; `detected_files` is a bounded shallow media-ish count (depth ≤ 5, cap 100k); overlaps with existing libraries are warnings (hard errors at create/update). |
| `POST /api/v1/admin/libraries/{id}/scan` | CSRF | empty body or `{}` | `ScanAccepted { scan_id, libraries: [id] }`; starts a background scan (`spawn_library_scan`) and returns immediately. `409 conflict` if a scan is already running for that library. |
| `POST /api/v1/admin/scan` | CSRF | optional `{ library_id?, force? }` (empty body allowed) | `ScanAccepted { scan_id, libraries: [ids...] }`; with `library_id` scans just that library; without it starts scans for every library not already scanning (skips running ones; `409` when none could start, with `details.reason: no_libraries` or `all_libraries_scanning`). `scan_id` is the first started scan's id. |
| `POST /api/v1/admin/scan/cancel` | CSRF | optional `{ library_id? }` | `{ ok: true }`; cancels active scans for one library or all; returns `200` even when nothing was running. |
| `GET /api/v1/admin/scans` | — | — | `Vec<ScanProgressDto>` — active scans first, then recently finished: `{ scan_id, library_id, library_name, space, phase, files_total, files_done, items_created, items_updated, items_skipped, errors, done, started_at, finished_at?, cancelled, error? }`. |

Scan progress is also streamed on SSE (`scan_progress`); the terminal snapshot
has `done: true` and phase `completed`/`failed`/`cancelled`; `errors` counts
per-file failures that did not abort the scan; a failed scan carries `error`
and increments `errors`.

### 10.3 Users, ACLs, sessions and API keys

| Method & path | CSRF | Request | Response |
| :--- | :--- | :--- | :--- |
| `GET /api/v1/admin/users` | — | — | `Vec<AdminUserDto>`: `{ id, username, role, disabled, created_at, library_ids: [i64], active_sessions, api_keys }` (all accounts incl. admins; `library_ids` are explicit grants). |
| `POST /api/v1/admin/users` | CSRF | `CreateUserRequest { username, password, role?, library_ids? }` | `AdminUserDto`; `role` defaults to `member`; username/password validated (same rules as setup; duplicate → `409`); `library_ids` must reference existing libraries (`422` otherwise). Logs `admin.user_created`. |
| `PATCH /api/v1/admin/users/{id}` | CSRF | `UpdateUserRequest { role?, disabled?, password?, library_ids?, revoke_credentials? }` (empty body allowed) | `AdminUserDto`. `library_ids` replaces grants; `revoke_credentials=true` revokes all sessions + API keys (`activity: admin.credentials_revoked`). Guards: cannot disable/demote/delete the last active admin (`409 last_active_admin`); cannot disable/demote/reset own password through the admin API (`403 self_*_forbidden`, `details.reason` `self_disable_forbidden`/`self_demote_forbidden`/`self_password_forbidden`); self `revoke_credentials` is allowed but invalidates the current session. |
| `DELETE /api/v1/admin/users/{id}` | CSRF | — | `{ ok: true }`; cascades sessions, keys, ACL grants, collections, progress; self-delete → `403 self_delete_forbidden`; last active admin → `409 last_active_admin`. |
| `GET /api/v1/admin/access-matrix` | — | — | `AccessMatrixDto { libraries: [LibraryDto], members: [AdminUserDto] }` — all libraries + non-admin members for the ACL matrix. |
| `GET /api/v1/admin/sessions` | — | — | `AdminSessionsResponse { sessions: [SessionDto] }` — all sessions (with usernames). |
| `DELETE /api/v1/admin/sessions/{id}` | CSRF | — | `{ ok: true }`; revokes any session (`404` if missing). |
| `GET /api/v1/admin/api-keys` | — | — | `Vec<AdminApiKeyDto>`: `{ id, account_id, username, name, prefix, scopes, created_at, last_used? }` (never tokens). |
| `DELETE /api/v1/admin/api-keys/{id}` | CSRF | — | `{ ok: true }`; revokes any key (`404` if missing). |

### 10.4 Scheduled tasks

| Method & path | CSRF | Request | Response |
| :--- | :--- | :--- | :--- |
| `GET /api/v1/admin/tasks` | — | — | `Vec<ScheduledTaskDto>`: `{ id, name, kind, interval_secs, enabled, last_run_at?, next_run_at?, last_status?, last_message?, updated_at }`. Seeded tasks: `library_scan` (21600 s), `trickplay` (86400 s), `cache_cleanup` (86400 s); all disabled initially. |
| `PATCH /api/v1/admin/tasks/{id}` | CSRF | `UpdateTaskRequest { name?, enabled?, interval_secs? }` (empty allowed) | `ScheduledTaskDto`. `name` 1–64 chars unique (case-insensitive); `interval_secs` 60–2592000; enabling (or changing interval) sets `next_run_at = now + interval`; disabling clears it. Logs `admin.task_updated`. |
| `POST /api/v1/admin/tasks/{id}/run` | CSRF | empty or `{}` | `TaskTriggerResponse { run_id, task_id, job_id }` (`job_id = "task-<run_id>"`). `409 conflict` (`details.reason: task_running`, `details.run_id`) if the task already has an active run. Progress on SSE `job_progress`; history rows in `task_runs`. |
| `POST /api/v1/admin/tasks/{id}/cancel` | CSRF | empty or `{}` | `{ ok: true }`; cancels active run's job + in-flight scans (`library_scan`) or trickplay jobs (`trickplay`), marks runs `cancelled` synchronously; `200` even if nothing was running. |
| `GET /api/v1/admin/tasks/runs` | — | `task_id?`, `limit?` (1–100, default 20) | `Vec<TaskRunDto>` newest first: `{ id, task_id?, task_name, kind, status, message?, started_at, finished_at?, triggered_by? }` (`status` queued/running/completed/failed/cancelled; `triggered_by` = username for manual runs, `scheduler` for scheduled runs, `null` only for legacy rows). |

Task kinds: `library_scan` scans every library not already scanning and waits
for completion (bounded to 24 h); `trickplay` queues trickplay regeneration for
libraries with `options.trickplay_enabled == true`; `cache_cleanup` removes
transcode dirs idle > 1 h, backups beyond `settings.backup_retention`, stale
trickplay caches for removed media and orphaned Read page/artwork caches.
Scheduler ticks every 25 s and triggers enabled due tasks.

### 10.5 Activity log

| Method & path | CSRF | Request | Response |
| :--- | :--- | :--- | :--- |
| `GET /api/v1/admin/activity` | — | `kind?` (substring/prefix match on dotted kind, e.g. `admin`, `scan`, `auth`), `level?` (`info\|warn\|error`), `limit?` (1–100, default 20), `cursor?` (numeric activity id) | `ActivityPageDto { entries: [ActivityEntryDto], page: PageInfo, next_cursor? }`; `ActivityEntryDto` = `{ id, kind, level, message, account_id?, username?, library_id?, created_at }`; newest first; `page.total` is the total matching count. |
| `POST /api/v1/admin/activity/prune` | CSRF | optional `{ retention_days? }` (empty allowed; 1–3650, default `settings.translation.audit_retention_days`) | `ActivityPruneResponse { ok: true, pruned, translation_audit_pruned, retention_days }`; prunes `activity_log` older than `retention_days` and `translation_audit` older than `audit_retention_days`. |

### 10.6 Backup & restore

| Method & path | CSRF | Request | Response |
| :--- | :--- | :--- | :--- |
| `POST /api/v1/admin/backup/export` | CSRF | empty or `{}` | `BackupExportResponse { backup: BackupInfoDto, download_url }`; `BackupInfoDto` = `{ file_name, path, bytes, created_at, sha256 }`. Creates `<data_dir>/backups/library-<UTC>.db` via `VACUUM INTO`, computes SHA-256, prunes backups older than `settings.backup_retention` days (keeping the new file), logs the event (hash truncated, never secrets). |
| `GET /api/v1/admin/backup` | — | — | `Vec<BackupInfoDto>` — backups in `<data_dir>/backups`, newest first, with sizes/hashes. |
| `GET /api/v1/admin/backup/download/{file_name}` | — | — | Raw SQLite backup file (`application/vnd.sqlite3`, `Content-Disposition: attachment`, `no-store`). File name must match `[A-Za-z0-9._-]+` (no separators/`..`/absolute) and resolve inside the backups dir; invalid name → `400 bad_request` (`details.reason: invalid_file_name`); missing/escaping → `404`. |
| `POST /api/v1/admin/backup/restore` | CSRF | `BackupRestoreRequest { file_name, confirm? (default false) }` | `BackupRestoreResponse { validated, restored, accounts, libraries, access_grants, settings, message }`. Always validates: strict file name/reachability inside backups, `SQLite format 3\0` header, required tables (`accounts`, `libraries`, `account_library_access`, `server_settings`) + columns, every row's role/space/kind/JSON/ACL references. `confirm=false` → dry-run (`restored: false`, counts reported, no writes); `confirm=true` → single transaction import: accounts upsert by username (password hash/role/disabled; existing `created_at` kept), libraries matched by name then root_path (root-path collisions skipped and named in `message`), ACL grants replaced for imported accounts, `server_settings` upserted; sessions/keys/catalog not in the backup stay untouched; zero-active-admin result → `409`; invalid file name → `400`; missing backup → `404`; corrupt/invalid contents or failed validation → `422 validation_failed`; zero-active-admin result → `422 validation_failed` (`details.reason: no_active_admin`); logs `admin.backup_restore_validated`/`admin.backup_restored`. |

### 10.7 Settings & branding

| Method & path | CSRF | Request | Response |
| :--- | :--- | :--- | :--- |
| `GET /api/v1/admin/settings` | — | — | `ServerSettingsDto { branding: { title, tagline, accent? }, search_index_budget_mib, hw_transcode, metadata_providers: [MetadataProviderConfigDto], translation: TranslationSettingsDto, ao3: Ao3SettingsDto, backup_retention }`. |
| `PUT /api/v1/admin/settings` | CSRF | `ServerSettingsUpdate` (all fields optional; omitted sections unchanged) | Updated `ServerSettingsDto`. Validation: branding title 1–48, tagline ≤ 96, accent `#RRGGBB` (lowercased); `search_index_budget_mib` 8–1024; `hw_transcode` enum; provider `base_url` http(s); translation `default_target_language` non-empty and `default_endpoint` http(s) or empty; `ao3.base_url` http(s) and `rate_limit_rpm` clamped 1–120; `backup_retention` 1–365. Logs section names only (never values). |

`MetadataProviderConfigDto` = `{ id, name, enabled, base_url,
supported_kinds }`; `TranslationSettingsDto` = `{ default_provider,
default_source_language, default_target_language, default_model,
default_endpoint, audit_retention_days }`; `Ao3SettingsDto` = `{ enabled,
base_url, rate_limit_rpm, flaresolverr_url? }`. Provider defaults and
semantics are in the operator guide (§10–§12).

### 10.8 Metadata review queue, locks and auto-match (owned by Read metadata module)

Despite the `/admin` prefix these routes are registered by
`read/metadata_api.rs` / `read/metadata_review.rs`, not by the admin CRUD
module. Review items are created by manual identify apply (§7.5) and are also
the pending queue used for candidate review; `metadata_source` / `do_not_match`
live in each work's `metadata_json` (`docs/metadata-review.md` §3).

| Method & path | Auth / CSRF | Request | Response |
| :--- | :--- | :--- | :--- |
| `GET /api/v1/admin/metadata/queue` | admin | `status?` (`pending\|approved\|rejected`), `limit?` (1–200, default 100) | `MetadataQueueResponse { items: [MetadataReviewItemDto], pending }`; pending first, newest first; item = `{ id, work_id, work_title, provider, provider_id, candidate, status, created_at, reviewed_at? }`. |
| `POST /api/v1/admin/metadata/queue/{id}/approve` | admin + CSRF | empty or `{}` | `ApplyIdentifyResponse { work, applied: true, queued_for_review: false }`. Applies candidate metadata (title/sort, authors, overview, year, tags when provided; `palette_seed` from cached cover) and marks approved; candidate `cover_url` is fetched only over `http(s)` through the strict SSRF-safe client — if blocked/failed, metadata still applies, the cover is skipped and a `metadata.cover` warning is logged. `404` unknown item; `409` if not pending. |
| `POST /api/v1/admin/metadata/queue/{id}/reject` | admin + CSRF | empty or `{}` | `{ ok: true }`; marks rejected; `404` unknown; `409` if not pending. |
| `GET /api/v1/admin/metadata/review` | admin | `limit?` (1–200, default 100) | `MetadataQueueResponse { items, pending }` — pending review items only, pending first/newest first (same item shape as the queue list). |
| `GET /api/v1/admin/metadata/review/{work_id}` | admin | `limit?` | `MetadataQueueResponse` — review items for one work; `pending` = number of returned items; `404` unknown work. |
| `POST /api/v1/admin/metadata/review/{work_id}/dismiss` | admin + CSRF | empty or `{}` | `{ ok: true }` — rejects all pending review items for that work (idempotent); `404` unknown work; activity `metadata.review_dismiss`. |
| `GET /api/v1/admin/metadata/locks` | admin | — | `MetadataLocksResponse { work_ids: [i64] }` — sorted works currently locked (`do_not_match: true`). |
| `PATCH /api/v1/admin/metadata/locks` | admin + CSRF | `MetadataLocksUpdate { work_ids: [i64], locked: bool }` | `{ ok: true }`; `work_ids` 1–200; `404` unknown work; `422` invalid count/id/body. Locks persist in `metadata_json.do_not_match`, survive rescans and are skipped by auto-match; manual identify is unaffected. |
| `POST /api/v1/admin/metadata/match` | admin + CSRF | `MetadataMatchRequest { work_id?, library_id?, limit? }` (`{}` allowed; `limit` 1–100, default 20) | `MetadataMatchAccepted { job_id: "metadata-match-<uuid>", works }` — starts a background auto-match job; progress is published as `JobProgressDto` (`job_progress` SSE events, `kind: "metadata_match"`) and message `matched X, skipped Y, failed Z`. Eligibility: local works with `library_id`, no `metadata_source`, not `do_not_match`, and an enabled provider for the work kind (oldest ids first). `409` when no provider is enabled or no eligible work exists; activity `metadata.match`. Auto-accept only fills missing overview/year/authors and fetches the candidate cover through the strict SSRF-safe client; it never overwrites an existing title. |
| `GET /api/v1/admin/metadata/match/{job_id}` | admin | — | `JobProgressDto` for a match job; `404` unknown job id. |

---

## 11. Worked flows (curl)

All examples assume `BASE=http://127.0.0.1:8097`; cookie-jar and CSRF handling
mirrors the Web Shell (`core/api.js`). Replace credentials/paths.

### 11.1 Setup → CSRF → create library → validate → scan → SSE

```sh
BASE=http://127.0.0.1:8097
JAR=$(mktemp)

# 1. First-run: create the admin (cookies + CSRF token in one response).
CSRF=$(curl -sS -c "$JAR" -H 'Content-Type: application/json' \
  -d '{"username":"admin","password":"change-me-please"}' \
  "$BASE/api/v1/auth/setup" | python3 -c 'import json,sys; print(json.load(sys.stdin)["csrf_token"])')

# 2. Validate a candidate root without saving it (read-only preview).
curl -sS -b "$JAR" -H "X-CSRF-Token: $CSRF" -H 'Content-Type: application/json' \
  -d '{"root_path":"/srv/media/manga","space":"read"}' \
  "$BASE/api/v1/admin/libraries/validate"

# 3. Create an imperative library.
LIB=$(curl -sS -b "$JAR" -H "X-CSRF-Token: $CSRF" -H 'Content-Type: application/json' \
  -d '{"name":"Manga","space":"read","kind":"manga","root_path":"/srv/media/manga","options":{}}' \
  "$BASE/api/v1/admin/libraries" | python3 -c 'import json,sys; print(json.load(sys.stdin)["id"])')

# 4. Trigger a scan; poll /admin/scans until done (SSE also emits scan_progress).
SCAN=$(curl -sS -b "$JAR" -H "X-CSRF-Token: $CSRF" -H 'Content-Type: application/json' \
  -d '{}' "$BASE/api/v1/admin/libraries/$LIB/scan" | python3 -c 'import json,sys; print(json.load(sys.stdin)["scan_id"])')
curl -sS -b "$JAR" "$BASE/api/v1/admin/scans" | python3 -m json.tool

# 5. Live events (SSE; -N disables buffering). First event is `hello`,
#    then `scan_progress`, `library_updated`, `heartbeat`, ...
curl -sS -N -b "$JAR" "$BASE/api/v1/events"
```

### 11.2 Member ACL isolation

```sh
# Admin creates a member with a grant to library $LIB (read:read).
MEMBER=$(curl -sS -b "$JAR" -H "X-CSRF-Token: $CSRF" -H 'Content-Type: application/json' \
  -d "{\"username\":\"reader1\",\"password\":\"reader-pass-1\",\"role\":\"member\",\"library_ids\":[$LIB]}" \
  "$BASE/api/v1/admin/users" | python3 -c 'import json,sys; print(json.load(sys.stdin)["id"])')

# Member signs in; own cookie jar + CSRF token.
MEMBER_JAR=$(mktemp)
MEMBER_CSRF=$(curl -sS -c "$MEMBER_JAR" -H 'Content-Type: application/json' \
  -d '{"username":"reader1","password":"reader-pass-1"}' \
  "$BASE/api/v1/auth/login" | python3 -c 'import json,sys; print(json.load(sys.stdin)["csrf_token"])')

# Sees only granted libraries / works.
curl -sS -b "$MEMBER_JAR" "$BASE/api/v1/read/libraries"
curl -sS -b "$MEMBER_JAR" "$BASE/api/v1/read/libraries/$LIB/works?limit=10"

# An ungranted library -> 403 forbidden; an admin route -> 403.
curl -sS -i -b "$MEMBER_JAR" "$BASE/api/v1/read/libraries/999/works"
curl -sS -i -b "$MEMBER_JAR" "$BASE/api/v1/admin/overview"

# Review progress (mutation needs CSRF for cookie sessions).
curl -sS -b "$MEMBER_JAR" -H "X-CSRF-Token: $MEMBER_CSRF" -H 'Content-Type: application/json' \
  -d '{"chapter_idx":0,"block_idx":3,"pct":0.25}' \
  "$BASE/api/v1/read/works/1/progress"
```

### 11.3 Scoped API key (Bearer, CSRF-exempt)

```sh
# Created from a browser session (cookie + CSRF); token shown exactly once.
KEY=$(curl -sS -b "$JAR" -H "X-CSRF-Token: $CSRF" -H 'Content-Type: application/json' \
  -d '{"name":"sync script","scopes":["read:watch","read:read","write:progress"]}' \
  "$BASE/api/v1/auth/api-keys" | python3 -c 'import json,sys; print(json.load(sys.stdin)["token"])')

# Bearer calls need no cookies or CSRF header.
curl -sS -H "Authorization: Bearer $KEY" "$BASE/api/v1/watch/home"
curl -sS -H "Authorization: Bearer $KEY" -H 'Content-Type: application/json' \
  -d '{"position_ms":42000,"duration_ms":1500000}' \
  "$BASE/api/v1/watch/items/1/progress"

# Scope enforcement: a read-only key cannot mutate (403 required_scope).
RO_KEY=$(curl -sS -b "$JAR" -H "X-CSRF-Token: $CSRF" -H 'Content-Type: application/json' \
  -d '{"name":"read only","scopes":["read:watch"]}' \
  "$BASE/api/v1/auth/api-keys" | python3 -c 'import json,sys; print(json.load(sys.stdin)["token"])')
curl -sS -i -H "Authorization: Bearer $RO_KEY" \
  -H 'Content-Type: application/json' -d '{"position_ms":1}' \
  "$BASE/api/v1/watch/items/1/progress"   # -> 403 missing required scope 'write:progress'

# A key cannot manage keys, even on an admin account (browser session required).
curl -sS -i -H "Authorization: Bearer $KEY" -H 'Content-Type: application/json' \
  -d '{"name":"nope","scopes":["admin"]}' "$BASE/api/v1/auth/api-keys"   # -> 401/403
```

### 11.4 Playback: playback-info → stream / HLS

```sh
# Negotiate a plan (audio/subtitle indices are container stream indices).
PLAN=$(curl -sS -b "$MEMBER_JAR" -H "X-CSRF-Token: $MEMBER_CSRF" \
  -H 'Content-Type: application/json' \
  -d '{"audio_stream_index":1,"subtitle_stream_index":2,"start_position_ms":0}' \
  "$BASE/api/v1/watch/items/1/playback-info")
echo "$PLAN" | python3 -m json.tool     # tier, reason, direct_url/hls_url, subtitle_tracks, fonts, chapters

# Direct play: single-range request (206 + Content-Range).
curl -sS -b "$MEMBER_JAR" -r 0-1023 -D - -o /dev/null "$BASE/api/v1/watch/stream/direct/1"

# HLS (remux/transcode tiers): the VOD playlist is immediate; init/segment
# requests start ffmpeg on demand. A 503 with `details.retry_after_ms` means
# "still starting"; retry shortly.
curl -sS -b "$MEMBER_JAR" "$BASE/api/v1/watch/stream/hls/<session_id>/master.m3u8"
curl -sS -b "$MEMBER_JAR" "$BASE/api/v1/watch/stream/hls/<session_id>/stream.m3u8"

# Subtitles -> WebVTT (default) or raw ASS (?format=raw); fonts -> attachment
# bytes; trickplay manifest.
curl -sS -b "$MEMBER_JAR" "$BASE/api/v1/watch/subtitles/1/2"
curl -sS -b "$MEMBER_JAR" "$BASE/api/v1/watch/subtitles/1/2?format=raw"
curl -sS -b "$MEMBER_JAR" "$BASE/api/v1/watch/fonts/1/0" -o font.ttf
curl -sS -b "$MEMBER_JAR" "$BASE/api/v1/watch/items/1/trickplay" | python3 -m json.tool

# Tear down an HLS session explicitly (optional; idle sessions are reaped).
curl -sS -b "$MEMBER_JAR" -X DELETE "$BASE/api/v1/watch/playback/sessions/<session_id>"
```

### 11.5 Reader: pages → chapter → progress

```sh
# Fixed-page work (manga CBZ): manifest, first page, then anchor progress.
curl -sS -b "$MEMBER_JAR" "$BASE/api/v1/read/works/1/pages" | python3 -m json.tool
curl -sS -b "$MEMBER_JAR" "$BASE/api/v1/read/works/1/pages/0" -o page-0.png

# Reflowable work (novel EPUB): chapter list in the manifest, chapter HTML,
# EPUB resources, then content-anchored progress.
curl -sS -b "$MEMBER_JAR" "$BASE/api/v1/read/works/2/pages" | python3 -m json.tool
curl -sS -b "$MEMBER_JAR" "$BASE/api/v1/read/works/2/chapters/0" | python3 -c \
  'import json,sys; d=json.load(sys.stdin); print(d["title"], len(d["html"]), "bytes; translated:", d["translated"])'
curl -sS -b "$MEMBER_JAR" -H "X-CSRF-Token: $MEMBER_CSRF" -H 'Content-Type: application/json' \
  -d '{"chapter_idx":0,"block_idx":4,"char_offset":12,"pct":0.4}' \
  "$BASE/api/v1/read/works/2/progress"

# Bookmark + annotation at the current anchor.
curl -sS -b "$MEMBER_JAR" -H "X-CSRF-Token: $MEMBER_CSRF" -H 'Content-Type: application/json' \
  -d '{"chapter_idx":0,"block_idx":4,"char_offset":12,"pct":0.4,"label":"Here"}' \
  "$BASE/api/v1/read/works/2/bookmarks"
curl -sS -b "$MEMBER_JAR" -H "X-CSRF-Token: $MEMBER_CSRF" -H 'Content-Type: application/json' \
  -d '{"chapter_idx":0,"start_block":4,"start_char":0,"end_block":4,"end_char":20,"quote":"A sentence","note":"remember"}' \
  "$BASE/api/v1/read/works/2/annotations"
```

### 11.6 AO3 handoff → search → import

```sh
# 1. Store browser cookies (encrypted at rest, never returned).
curl -sS -b "$MEMBER_JAR" -H "X-CSRF-Token: $MEMBER_CSRF" -H 'Content-Type: application/json' \
  -d '{"cookies":[{"name":"_otwarchive_session","value":"<cookie value from browser>"}]}' \
  "$BASE/api/v1/read/ao3/session/handoff"

# 2. Session status.
curl -sS -b "$MEMBER_JAR" "$BASE/api/v1/read/ao3/session"

# 3. Search AO3 (falls back to cached imported works with source:"cache").
curl -sS -b "$MEMBER_JAR" -G "$BASE/api/v1/read/ao3/search" \
  --data-urlencode 'q=coffee shop' --data-urlencode 'limit=10'

# 4. Work detail, then import into the local Read catalog.
curl -sS -b "$MEMBER_JAR" "$BASE/api/v1/read/ao3/works/123456"
curl -sS -b "$MEMBER_JAR" -H "X-CSRF-Token: $MEMBER_CSRF" -H 'Content-Type: application/json' \
  -d '{}' "$BASE/api/v1/read/ao3/works/123456/import"   # -> { local_work_id, title, chapter_count }
# Reader now serves it: /read/open/<local_work_id>; chapter content via
# GET /api/v1/read/works/<local_work_id>/chapters/0
```

### 11.7 Translation job

```sh
# 1. Per-account provider prefs (write-only API key encrypted at rest).
curl -sS -b "$MEMBER_JAR" -H "X-CSRF-Token: $MEMBER_CSRF" -X PUT \
  -H 'Content-Type: application/json' \
  -d '{"provider":"libre_translate","source_language":"ja","target_language":"en","endpoint":"http://127.0.0.1:5000"}' \
  "$BASE/api/v1/read/translations/prefs"

# 2. Start a job for every chapter of a work (or pass "chapter_idx": 0).
JOB=$(curl -sS -b "$MEMBER_JAR" -H "X-CSRF-Token: $MEMBER_CSRF" -H 'Content-Type: application/json' \
  -d '{"work_id":2,"target_language":"en"}' \
  "$BASE/api/v1/read/translations/jobs" | python3 -c 'import json,sys; print(json.load(sys.stdin)["id"])')

# 3. Poll job state; SSE also emits job_progress with job_id == $JOB.
curl -sS -b "$MEMBER_JAR" "$BASE/api/v1/read/translations/jobs/$JOB"
# 4. Read the translated chapter; keep the original alongside.
curl -sS -b "$MEMBER_JAR" "$BASE/api/v1/read/works/2/chapters/0?lang=en&original=1"
# 5. Audit rows; cancel/retry as needed.
curl -sS -b "$MEMBER_JAR" "$BASE/api/v1/read/translations/audit?limit=20"
curl -sS -b "$MEMBER_JAR" -H "X-CSRF-Token: $MEMBER_CSRF" -X POST \
  "$BASE/api/v1/read/translations/jobs/$JOB/cancel"
```

> Local LibreTranslate/Ollama endpoints on loopback require
> `security.allow_private_provider_endpoints: true` (env
> `VUNDABAR_ALLOW_PRIVATE_PROVIDER_ENDPOINTS=1`); otherwise the job fails with
> a safe "endpoint is not allowed by server policy" message and an audit error
> row.

### 11.8 Backup export → dry-run restore → confirm

```sh
# Export a consistent online snapshot (VACUUM INTO <data_dir>/backups/...).
BK=$(curl -sS -b "$JAR" -H "X-CSRF-Token: $CSRF" -H 'Content-Type: application/json' \
  -d '{}' "$BASE/api/v1/admin/backup/export")
echo "$BK" | python3 -m json.tool
FILE=$(echo "$BK" | python3 -c 'import json,sys; print(json.load(sys.stdin)["backup"]["file_name"])')

# Download it (admin session; no CSRF for GET).
curl -sS -b "$JAR" -o "backup.db" "$BASE/api/v1/admin/backup/download/$FILE"

# Validate without changing anything (dry-run), then apply.
curl -sS -b "$JAR" -H "X-CSRF-Token: $CSRF" -H 'Content-Type: application/json' \
  -d "{\"file_name\":\"$FILE\",\"confirm\":false}" "$BASE/api/v1/admin/backup/restore"
curl -sS -b "$JAR" -H "X-CSRF-Token: $CSRF" -H 'Content-Type: application/json' \
  -d "{\"file_name\":\"$FILE\",\"confirm\":true}" "$BASE/api/v1/admin/backup/restore"
```

### 11.9 Identify → admin review → approve

```sh
# Member searches enabled metadata providers for a Read work.
curl -sS -b "$MEMBER_JAR" -G "$BASE/api/v1/read/works/2/identify" --data-urlencode 'q=Frieren'
# Selecting a candidate only enqueues it for admin review.
curl -sS -b "$MEMBER_JAR" -H "X-CSRF-Token: $MEMBER_CSRF" -H 'Content-Type: application/json' \
  -d '{"provider":"mangadex","provider_id":"abc-123","title":"Frieren","year":2020,"tags":["fantasy"],"cover_url":"https://uploads.mangadex.org/covers/abc-123.jpg"}' \
  "$BASE/api/v1/read/works/2/identify/apply"

# Admin reviews the queue and approves/rejects (metadata applied on approve;
# cover fetched via strict SSRF-safe client, skipped if blocked).
curl -sS -b "$JAR" "$BASE/api/v1/admin/metadata/queue?status=pending"
curl -sS -b "$JAR" -H "X-CSRF-Token: $CSRF" -H 'Content-Type: application/json' -d '{}' \
  "$BASE/api/v1/admin/metadata/queue/1/approve"
curl -sS -b "$JAR" -H "X-CSRF-Token: $CSRF" -H 'Content-Type: application/json' -d '{}' \
  "$BASE/api/v1/admin/metadata/queue/2/reject"
```

### 11.10 Scheduled task run

```sh
# Run "Cache cleanup" now; watch SSE job_progress with job_id "task-<run_id>".
curl -sS -b "$JAR" -H "X-CSRF-Token: $CSRF" -H 'Content-Type: application/json' -d '{}' \
  "$BASE/api/v1/admin/tasks/3/run"
curl -sS -b "$JAR" "$BASE/api/v1/admin/tasks/runs?task_id=3&limit=5"
curl -sS -b "$JAR" -H "X-CSRF-Token: $CSRF" -H 'Content-Type: application/json' -d '{}' \
  "$BASE/api/v1/admin/tasks/3/cancel"
```

---

## 12. DTO quick index

| DTO | Source file | Notes |
| :--- | :--- | :--- |
| `AccountDto`, `AccountRole`, `ApiKeyScope`, `AuthMeResponse`, `AuthStatusResponse`, `SessionDto`, `ApiKeyDto`, `CreatedApiKeyResponse`, `SignOutAllResponse`, `OkResponse` | `vundabar-types/src/auth.rs` | §3 |
| `ApiErrorEnvelope`, `ApiErrorBody`, `ErrorCode` | `vundabar-types/src/error.rs` | §1.1 |
| `LibraryDto`, `PageInfo`, `CollectionDto`, `CollectionRef`, `CollectionEntryDto`, `CollectionDetailDto`, `CreateCollectionRequest`, `CollectionItemsRequest` | `vundabar-types/src/library.rs` | §4, §6–7 |
| `SseEvent`, `ScanPhase`, `JobStatus`, `HealthResponse`, `ServerMetaResponse` | `vundabar-types/src/events.rs` | §1.7, §2 |
| `SearchHit`, `SearchResponse`, `SearchMode`, `ParsedQuery` | `vundabar-types/src/search.rs` | §5 |
| `WatchItemCard`, `WatchItemDetail`, `WatchSeriesDetail`, `WatchHomeDto`, `WatchItemsPage`, `WatchFacetsDto`, `WatchItemsQuery`, `PlaybackInfo`, `PlaybackTier`, `PlaybackSessionDto`, `SubtitleTrackDto`, `FontAttachmentDto`, `HlsInfoDto`, `TrickplayManifestDto`, `TrickplayTileDto`, `WatchProgressDto`, `WatchProgressUpdate`, `PlayedRequest`, `FavoriteRequest`, `WatchListDto`, `ScanRequest`, `ScanAccepted` | `vundabar-types/src/watch.rs` | §6, §10.2 |
| `ReadWorkCard`, `ReadWorkDetail`, `ReadSeriesDetail`, `ReadSeriesSummary`, `ReadChapterSummary`, `ReadChapterContent`, `PageManifestDto`, `ReadPageEntry`, `NeighborsDto`, `ReadProgressDto`, `ReadProgressUpdate`, `BookmarkDto`, `CreateBookmarkRequest`, `AnnotationDto`, `CreateAnnotationRequest`, `UpdateAnnotationRequest`, `ReadHomeDto`, `ReadWorksPage`, `ReadFacetsDto`, `ReadWorksQuery`, `ReadListDto`, `LikeRequest`, AO3 DTOs, translation DTOs, identify DTOs | `vundabar-types/src/read.rs` | §7–9, §10.8 |
| `AdminOverview`, `StorageStats`, `DatabaseStats`, `ScanProgressDto`, `JobProgressDto`, `LibraryUpsertRequest`, `PathValidationRequest/Response`, `AdminUserDto`, `CreateUserRequest`, `UpdateUserRequest`, `AccessMatrixDto`, `AdminSessionsResponse`, `AdminApiKeyDto`, `ScheduledTaskDto`, `UpdateTaskRequest`, `TaskRunDto`, `TaskTriggerResponse`, `ActivityEntryDto`, `ActivityPageDto`, `BackupInfoDto`, `BackupExportResponse`, `BackupRestoreRequest/Response`, `BrandingDto`, `MetadataProviderConfigDto`, `TranslationSettingsDto`, `Ao3SettingsDto`, `ServerSettingsDto`, `ServerSettingsUpdate`, `MetadataReviewItemDto`, `MetadataQueueResponse` | `vundabar-types/src/admin.rs` | §10 |
| `PaletteScheme`, `PaletteRoles` | `vundabar-types/src/palette.rs` | Cover-derived M3 HCT palette (`palette` fields on detail DTOs; 36 roles kebab-case in `roles`, plus `seed_argb`, `source_hex`, `dark`, `light`). |

Errors are always the `ApiErrorEnvelope` shape; any 2xx body is the DTO
named in the tables. Where a table says "empty or `{}`", the route accepts a
bodyless request or any JSON object (empty/whitespace body → defaults).

---

## 13. Known limitations / notes

- SSE has no replay (`Last-Event-ID` ignored); REST snapshots (`/admin/scans`,
  `/admin/overview`, `/admin/tasks/runs`, `/read/translations/jobs`) are
  authoritative after reconnect.
- HLS playback sessions are in-memory and authorized by Watch-library ACL
  (not per-account): `GET /playback/sessions` lists sessions in libraries the
  caller can access, and any such caller with `read:watch` may delete one.
  Restarting the server drops sessions; stale temp dirs are cleaned by the
  cache-cleanup task. Only a single byte range is honoured per request.
- API keys cannot manage API keys/sessions (`403`); use a browser session.
- API keys on an admin account do not bypass the `admin` scope requirement
  for `/admin/*`.
- Backups cover `library.db` (accounts/libraries/ACLs/settings/catalog/user
  state/encrypted secrets) only; `media.db` caches and `data_dir/ao3.key` are
  not included. Restore never deletes current data absent from the backup,
  and a backup with zero active admins is refused (`422`).
- Translation/identify/AO3 features depend on external connectivity and, for
  local providers/loopback mocks, on `security.allow_private_provider_endpoints`.
- Multi-range `Range` requests are treated as unsatisfiable (`416`); only
  single ranges are supported.
- There is no HTTP/2 or TLS listener; terminate TLS at a reverse proxy and
  enable `security.secure_cookies`.
