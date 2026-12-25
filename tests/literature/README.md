# Literature metadata audit (read-only, real library)

This directory points at the **reproducible audit harness** for the read-only
literature collection (`/home/rplakama/Projects/litelature-dir`); it is not a
cargo test target. Nothing here writes to the literature tree.

* Human report: [`docs/literature-metadata-report.md`](../../docs/literature-metadata-report.md)
  (baseline → final, per-work gaps, residual bugs, post-final addendum).
* Implementation notes for the Read metadata workstream:
  [`docs/metadata-review.md`](../../docs/metadata-review.md).
* Harness: `scripts/metadata-audit.mjs` + `scripts/lib/metadata-*.mjs`
  (zero npm dependencies; Node 24 built-ins `fetch`, `node:sqlite`, `node:zlib`;
  every file < 800 LOC).
* Machine artifacts and binary snapshots: `.nix-state/literature-audit/`
  (gitignored local state): `baseline/`, `final/`, `doujinshi-postfinal/`,
  `preserve-check/`, `preserve-check-final/`, `bugle-postfix/`, `ged-postfix/`,
  `bin/`, `*.log`.

Modes (all need `mutool` + `unrar` on `PATH`, e.g. via `nix develop .#`):

```sh
# full audit against a running server (attach mode; server already scanned)
node scripts/metadata-audit.mjs --base-url http://127.0.0.1:48641 \
  --server-log /tmp/vundabar-lit-final/logs/server.err \
  --guard-marker /tmp/vundabar-lit-final/guard-marker \
  --output-dir .nix-state/literature-audit/final \
  --compare .nix-state/literature-audit/baseline --run-label final

# rebuild summary.json/summary.md offline (merges manual-judgments.json)
node scripts/metadata-audit.mjs --report-only \
  --output-dir .nix-state/literature-audit/final \
  --compare .nix-state/literature-audit/baseline --run-label final

# spawn-mode small-library runs (build DB + scan + audit + stop)
node scripts/metadata-audit.mjs --server-bin <binary> --only-libraries Doujinshi \
  --skip-identify --output-dir .nix-state/literature-audit/doujinshi-postfinal

# targeted post-final checks
node scripts/metadata-audit.mjs --preserve-check --server-bin <binary> \
  --only-libraries Doujinshi --output-dir .nix-state/literature-audit/preserve-check-final
node scripts/metadata-audit.mjs --addendum-check --server-bin <binary> \
  --output-dir .nix-state/literature-audit
```

Read-only guard: every run creates a marker outside the literature tree and
checks `find <literature> -xdev -newer <marker> -print` before/after; all runs
reported 0 changes (see `guards.json` and report §10.12).

The 78 manual identify verdicts live in
`.nix-state/literature-audit/final/manual-judgments.json` (33 clean + 33 default
+ 12 stored); the report appendix A renders them next to the automatic top
candidates.
