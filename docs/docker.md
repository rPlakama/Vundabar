# Running Vundabar with Docker Compose

Vundabar ships a reproducible multi-stage [Dockerfile](../Dockerfile) (built via the pinned `flake.nix` / `flake.lock` on `x86_64-linux`) and [docker-compose.yml](../docker-compose.yml). No host Nix installation is required.

## Quick start

```sh
cp .env.example .env
mkdir -p data cache transcode media
docker compose up -d --build
```

Open <http://127.0.0.1:8097> and finish first-run admin setup.

## Notes

- **Read-only media roots:** `VUNDABAR_MEDIA_DIR` is mounted at `/media:ro`. Add extra `:ro` bind mounts in `docker-compose.yml` if Watch and Read libraries live on different drives. Never point `data`, `cache`, or `transcode` inside a media root (validated at boot).
- **LAN / reverse proxy:** Keep `VUNDABAR_BIND_HOST=127.0.0.1` behind a reverse proxy (and set `VUNDABAR_SECURE_COOKIES=true` over HTTPS), or set `VUNDABAR_BIND_HOST=0.0.0.0` for direct LAN access.
- **Permissions:** Match `PUID` / `PGID` in `.env` to the owner of `data/`, `cache/`, and `transcode/` (`id -u` / `id -g`).
- **HDR / Dolby Vision tone-mapping:** Set `VUNDABAR_SERVER_PACKAGE=server-compat` in `.env` and rebuild to bundle `ffmpeg-full` (libplacebo/VAAPI/NVENC). For VAAPI/QSV, uncomment the `/dev/dri` device mapping in `docker-compose.yml` and set `VUNDABAR_HW_TRANSCODE=vaapi`.
- **Declarative libraries:** Copy [server/env.yaml.example](../server/env.yaml.example) to `env.yaml` (mode `0600`), update container paths (`/media/...`), uncomment the `env.yaml` volume and `VUNDABAR_CONFIG=/config/env.yaml` in `docker-compose.yml`, and restart.
- **Graceful shutdown:** `stop_grace_period: 30s` and `STOPSIGNAL SIGTERM` let SQLite finish its `TRUNCATE` WAL checkpoint cleanly.

## Common commands

```sh
docker compose logs -f vundabar
docker compose ps
docker compose down
docker compose up -d --build
```
