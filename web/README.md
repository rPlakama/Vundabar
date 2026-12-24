# Vundabar Web Shell

Zero-bundler Vanilla ES Modules + `wasm-bindgen` Material Design 3 web client, embedded into `vundabar-server` at compile time.

See [../docs/web-shell.md](../docs/web-shell.md) for the complete architecture, navigation model, Material Design 3 visual restraint rules, and verification gates.

## Directory Layout

- `css/` — Semantic M3 tokens (`tokens.css`), adaptive shell layout, components, space views (`watch.css`, `read.css`, `ao3.css`), immersive surfaces (`player.css`, `reader_*.css`), and `admin.css`
- `js/core/` — History router, adaptive shell & Space Switcher, `space_registry.js`, API/SSE client, IndexedDB offline ledger, dynamic HCT theme controller, M3 components, scan HUD, WASM loader
- `js/spaces/watch/` — Isolated Watch Space views (Films, Series, Anime)
- `js/spaces/read/` — Isolated Read Space views (Manga, Novels, Books, AO3, Translations)
- `js/player/` — Route-backed `PlaybackEngine` video player
- `js/readers/` — Route-backed Fixed-Page (`OffscreenCanvas` `< 150 MiB` ring) & Reflowable (CSS Multi-Column) readers
- `js/admin/` — Isolated Jellyfin-style Admin Dashboard (`/admin/*`)
