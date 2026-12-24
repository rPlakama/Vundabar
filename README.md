# Vundabar

Vundabar is a self-hosted, multi-user media library unifying **Watch** (Films, Series, Anime — inheriting `iviKwe`) and **Read** (Manga, Novels, Books, AO3 & Translations — inheriting `Luthesca`), structured around **Jellyfin** domain/admin separation and **Musika** headless-core / local-first resilience.

## Monorepo Layout

```text
.
├── server/          # Linux-only Rust workspace (Axum + SQLite WAL + WASM/theme crates)
├── web/             # Zero-bundler Vanilla ES Modules + Material Design 3 Web Shell (embedded by server)
├── mobile/          # Native Android Jetpack Compose / Material 3 client (1:1 parity target)
├── docs/            # Architecture & design plans (e.g. docs/web-shell.md)
└── scripts/         # Quality gates, WASM build, modularity & visual audit scripts
```

## Documentation

- [Web Shell Design & Architecture](docs/web-shell.md)
- [Server Workspace](server/README.md)
- [Web Client](web/README.md)
- [Mobile Client](mobile/README.md)
