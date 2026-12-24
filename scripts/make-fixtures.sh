#!/usr/bin/env bash
# Regenerate Vundabar's committed, deterministic test fixtures.
#
# Wrapper around scripts/make-fixtures.py. If ffmpeg/ffprobe are already on
# PATH the generator runs directly; otherwise this script re-executes it inside
# the pinned Nix dev shell (which provides ffmpeg-headless, ffprobe and mupdf's
# mutool). Extra arguments are forwarded to the Python generator, e.g.:
#
#   bash scripts/make-fixtures.sh            # regenerate tests/fixtures/
#   bash scripts/make-fixtures.sh --check    # rebuild in a temp dir + byte-compare
#
# The generated files are committed; do not hand-edit them.
set -euo pipefail

repo_root="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
cd "$repo_root"

if [ ! -f scripts/make-fixtures.py ]; then
  printf '%s: scripts/make-fixtures.py is missing\n' "${0##*/}" >&2
  exit 1
fi

if command -v ffmpeg >/dev/null 2>&1 && command -v ffprobe >/dev/null 2>&1; then
  exec python3 scripts/make-fixtures.py "$@"
fi

if ! command -v nix >/dev/null 2>&1; then
  printf '%s: ffmpeg/ffprobe are not on PATH and nix is unavailable.\n' "${0##*/}" >&2
  printf 'Run inside the dev shell instead: nix develop -c python3 scripts/make-fixtures.py\n' >&2
  exit 1
fi

# Keep Nix caches inside the (gitignored) repo directories, matching the dev
# shell defaults used by scripts/check-all.sh.
export XDG_CACHE_HOME="${XDG_CACHE_HOME:-$repo_root/.nix-cache}"
export XDG_STATE_HOME="${XDG_STATE_HOME:-$repo_root/.nix-state}"
export NIX_CONFIG="${NIX_CONFIG:-eval-cache = false}"
exec nix develop .# --command python3 scripts/make-fixtures.py "$@"
