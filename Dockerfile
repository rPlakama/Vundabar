# syntax=docker/dockerfile:1.7
# Reproducible multi-stage container build for Vundabar server (x86_64-linux).
# Uses the pinned flake.nix/flake.lock so embedded WASM, pinned web vendor
# assets (hls.js, jassub), and runtime helpers (ffmpeg, mupdf, djvulibre,
# unrar, fd) match the Nix build 1:1 with zero unpinned downloads.
#
# Standard image (ffmpeg-headless):
#   docker compose up -d --build
#
# HDR/DV tone-mapping compatibility pack (ffmpeg-full):
#   VUNDABAR_SERVER_PACKAGE=server-compat docker compose up -d --build

FROM nixos/nix:2.28.5 AS builder

# Enable flakes and nix-command inside the builder stage.
ENV NIX_CONFIG="experimental-features = nix-command flakes"

WORKDIR /src
COPY . /src

# Build target from flake.nix: "server" (default) or "server-compat" (HDR tone-map).
ARG VUNDABAR_SERVER_PACKAGE=server

# Build the server plus minimal runtime TLS certs + curl for healthchecks
# (all pinned via the repo's flake.lock via --inputs-from), then copy the exact
# Nix closure into /rootfs.
RUN set -eux; \
    SERVER_OUT="$(nix build --no-link --print-out-paths "path:/src#${VUNDABAR_SERVER_PACKAGE}")"; \
    CACERT_OUT="$(nix build --inputs-from path:/src --no-link --print-out-paths nixpkgs#cacert)"; \
    CURL_OUT="$(nix build --inputs-from path:/src --no-link --print-out-paths nixpkgs#curlMinimal)"; \
    mkdir -p /rootfs/nix/store /rootfs/usr/local/bin /rootfs/etc/ssl/certs \
             /rootfs/data /rootfs/cache /rootfs/transcode /rootfs/tmp; \
    chmod 1777 /rootfs/tmp; \
    chown -R 1000:1000 /rootfs/data /rootfs/cache /rootfs/transcode; \
    nix-store -qR "$SERVER_OUT" "$CACERT_OUT" "$CURL_OUT" | xargs -r cp -a -t /rootfs/nix/store/; \
    ln -s "$SERVER_OUT/bin/vundabar-server" /rootfs/usr/local/bin/vundabar-server; \
    ln -s "$CURL_OUT/bin/curl" /rootfs/usr/local/bin/curl; \
    ln -s "$CACERT_OUT/etc/ssl/certs/ca-bundle.crt" /rootfs/etc/ssl/certs/ca-bundle.crt; \
    printf 'hosts: files dns\n' > /rootfs/etc/nsswitch.conf; \
    printf 'root:x:0:0:root:/root:/bin/false\nvundabar:x:1000:1000:Vundabar:/data:/bin/false\n' > /rootfs/etc/passwd; \
    printf 'root:x:0:\nvundabar:x:1000:\n' > /rootfs/etc/group

FROM scratch AS runtime

COPY --from=builder /rootfs /

ENV PATH="/usr/local/bin:/bin" \
    SSL_CERT_FILE="/etc/ssl/certs/ca-bundle.crt" \
    VUNDABAR_BIND_ADDR="0.0.0.0:8097" \
    VUNDABAR_DATA_DIR="/data" \
    VUNDABAR_CACHE_DIR="/cache" \
    VUNDABAR_TRANSCODE_DIR="/transcode" \
    VUNDABAR_FSYNC_INTERVAL_SECS="20" \
    VUNDABAR_LOG="info"

USER 1000:1000
EXPOSE 8097
STOPSIGNAL SIGTERM

HEALTHCHECK --interval=30s --timeout=5s --start-period=15s --retries=3 \
    CMD ["/usr/local/bin/curl", "-fsS", "http://127.0.0.1:8097/api/v1/health"]

ENTRYPOINT ["/usr/local/bin/vundabar-server"]
