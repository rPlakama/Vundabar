#!/usr/bin/env python3
"""Markdown rendering for the Vundabar W5-C3 benchmark report."""
import json

import probe

SCAN_ORDER = probe.SCAN_ORDER


def render(report, ctx, budgets, notes):
    env = report["environment"]
    startup = ctx["startup"]
    wasm = ctx["wasm"]
    ring = ctx["ring"]
    grid = ctx["grid"]
    scans = ctx["scans"]
    writes = ctx["writes"]
    catalog = ctx["catalog"]
    db = ctx["db"]
    visual = ctx["visual"]
    fmt_int = probe.fmt_int
    fmt_ms = probe.fmt_ms
    md = []
    add = md.append

    add(
        f"## Vundabar benchmark — {report['generated_at'][:10]} "
        f"({env['git_rev']}, {env['build_mode']})"
    )
    add("")
    verdict_long = {
        "PASS": "all measured budgets pass",
        "FAIL": "one or more budgets failed",
        "INCOMPLETE": "benchmark could not verify every required budget "
        "(tooling/artifact/source missing)",
    }[report["verdict"]]
    add(f"**Result:** {report['verdict']} — {verdict_long} (exit {report['exit_code']})")
    add("")
    if report["fatal"]:
        add(f"> FATAL: {report['fatal']['message']}")
        add("")

    # --- Budgets -----------------------------------------------------------
    add("### Budgets")
    add("")
    add("| Budget | Measured | Target | Result |")
    add("| --- | --- | --- | --- |")
    for b in budgets:
        add(f"| {b['label']} | {b['measured']} | {b['target']} | {b['status'].upper()} |")
    add("")

    # --- Environment -------------------------------------------------------
    add("### Environment")
    add("")
    add("| Item | Value |")
    add("| --- | --- |")
    add(f"| Host | `{env['hostname']}` ({env['arch']}) |")
    add(f"| CPU | {env['cpu_model']} ({env['threads']} threads) |")
    add(f"| Kernel | `{env['kernel']}` |")
    add(f"| Rust / Cargo | `{env['rustc']}` / `{env['cargo']}` |")
    build_line = f"{env['build_mode']}"
    if env["build_ms"] is not None:
        build_line += f", server build {env['build_ms']:,} ms"
    build_line += f", binary {env['binary_bytes']:,} bytes"
    if env.get("binary_mtime_utc") not in (None, "", "unknown"):
        build_line += f" (built {env['binary_mtime_utc']})"
    add(f"| Build | {build_line} |")
    add(f"| Git revision | `{env['git_rev']}` ({env['git_dirty_files']} dirty file(s) in working tree) |")
    server_line = f"`vundabar-server {env['server_version']}` (`{env['server_git_rev']}`)"
    if startup["listening_url"]:
        server_line += f", listening on `{startup['listening_url']}`"
    add(f"| Server | {server_line} |")
    add(f"| Watch root | `{env['watch_root']}` (moontier mode: {env['moontier_mode']}) |")
    add(f"| Watch probe concurrency | `{env.get('watch_probe_concurrency', 'auto')}` (auto = min(16, cores); `VUNDABAR_PROBE_CONCURRENCY` overrides) |")
    add("")

    # --- Startup -----------------------------------------------------------
    add("### Cold startup (`VUNDABAR_STARTUP_TRACE=1`)")
    add("")
    if startup["phases"]:
        add("| Phase | Elapsed (ms) |")
        add("| --- | ---: |")
        for item in startup["phases"]:
            add(f"| `{item['phase']}` | {item['ms']:,} |")
        add(
            f"| `/api/v1/health` 200 (wall clock from spawn) | {fmt_ms(startup['wall_ms'])} |"
        )
    else:
        add(f"No `vundabar-startup:` lines captured (wall clock: {fmt_ms(startup['wall_ms'])} ms).")
    if startup["shutdown_phases"]:
        add("")
        add(
            "Shutdown trace: "
            + ", ".join(f"`{p['phase']}` {p['ms']:,} ms" for p in startup["shutdown_phases"])
            + "."
        )
    add("")

    # --- WASM --------------------------------------------------------------
    add("### WASM payload")
    add("")
    add("| Metric | Value |")
    add("| --- | --- |")
    if wasm["raw_bytes"] is not None and wasm["gzip_bytes"] is not None:
        add(f"| Raw `.wasm` | {wasm['raw_bytes']:,} bytes |")
        add(
            f"| Gzip (`gzip -9 -n`) | {wasm['gzip_bytes']:,} bytes "
            f"({wasm['pct_of_budget']}% of the 350 KiB budget) |"
        )
        add(f"| Budget | {probe.WASM_BUDGET:,} bytes (350 KiB) |")
        add(f"| Raw WASM build | {wasm['wasm_build_ms']:,} ms |")
    else:
        add("| WASM size | not measured |")
    add("")

    # --- Scans -------------------------------------------------------------
    add("### Library scans")
    add("")
    add(
        "| Library | Space | Files done/total | Created | Updated | Skipped | Errors | "
        "Wall (ms) | Result |"
    )
    add("| --- | --- | --- | ---: | ---: | ---: | ---: | ---: | --- |")
    if not scans:
        add("| — | — | — | — | — | — | — | — | not run |")
    for key in SCAN_ORDER:
        s = scans.get(key)
        if s is None:
            if key == "watch":
                add(
                    f"| Bench Watch (moontier) | watch | — | — | — | — | — | — | "
                    f"{env['moontier_mode'].upper()} |"
                )
            continue
        snap = s.get("snapshot") or {}
        if snap:
            files = f"{snap.get('files_done', '?')}/{snap.get('files_total', '?')}"
            created = fmt_int(snap.get("items_created"))
            updated = fmt_int(snap.get("items_updated"))
            skipped = fmt_int(snap.get("items_skipped"))
            errors = fmt_int(snap.get("errors"))
        else:
            files = created = updated = skipped = errors = "—"
        if s["timed_out"]:
            result = "FAIL (timeout)"
        elif s.get("trigger_http") in (404, 405):
            result = "INCOMPLETE (route unavailable)"
        elif (snap.get("phase") or "") == "completed":
            budget_ms = env.get("moontier_budget_ms")
            if (
                key == "watch"
                and budget_ms is not None
                and s.get("wall_ms") is not None
                and s["wall_ms"] >= budget_ms
            ):
                result = f"FAIL (over {budget_ms:,} ms budget)"
            else:
                result = "PASS"
        else:
            result = "FAIL"
        label = s.get("label") or key
        space = snap.get("space") or ("watch" if key == "watch" else "read")
        add(
            f"| {label} | {space} | {files} | {created} | {updated} | {skipped} | {errors} | "
            f"{fmt_ms(s['wall_ms'])} | {result} |"
        )
    add("")

    # --- Catalog -----------------------------------------------------------
    add("### Catalog after scans")
    add("")
    add("| Metric | Value |")
    add("| --- | --- |")
    if catalog["overview_http"] == "200":
        add(f"| `watch_items` (overview) | {fmt_int(catalog['watch_items'])} |")
        add(f"| `read_works` (overview) | {fmt_int(catalog['read_works'])} |")
        add(
            f"| Libraries | {catalog['watch_libraries']} Watch / "
            f"{catalog['read_libraries']} Read |"
        )
        for lib in catalog["libraries_after"]:
            add(f"| Library `{lib['name']}` entry_count | {fmt_int(lib['entry_count'])} |")
        if catalog["watch_items_page"]["http"] == "200":
            add(
                "| `GET /watch/libraries/{id}/items?limit=1` total | "
                f"{fmt_int(catalog['watch_items_page']['total'])} |"
            )
        if catalog["read_manga_page"]["http"] == "200":
            add(
                "| `GET /read/libraries/{id}/works?limit=1` (manga) total | "
                f"{fmt_int(catalog['read_manga_page']['total'])} |"
            )
        if catalog["read_novels_page"]["http"] == "200":
            add(
                "| `GET /read/libraries/{id}/works?limit=1` (novels) total | "
                f"{fmt_int(catalog['read_novels_page']['total'])} |"
            )
    else:
        add(f"| `GET /api/v1/admin/overview` | HTTP {catalog['overview_http']} |")
    add("")

    # --- Database & storage ------------------------------------------------
    add("### Database & storage")
    add("")
    add("| Artifact | During/after scans (bytes) | After SIGTERM checkpoint (bytes) |")
    add("| --- | ---: | ---: |")
    during = db["during"] or {}
    after = db["after_shutdown"]
    for label, key in (
        ("`library.db`", "library_db_bytes"),
        ("`library.db-wal`", "library_wal_bytes"),
        ("`media.db`", "media_db_bytes"),
        ("`media.db-wal`", "media_wal_bytes"),
        ("`data/` total", "data_dir_bytes"),
        ("`cache/` total", "cache_dir_bytes"),
        ("`transcode/` total", "transcode_dir_bytes"),
    ):
        add(f"| {label} | {fmt_int(during.get(key))} | {fmt_int(after.get(key))} |")
    add("")

    # --- Read-only guard ---------------------------------------------------
    add("### Read-only library guard")
    add("")
    add(
        "A marker file is created before any scan; `find <root> -xdev -newer <marker>` runs "
        "after the scans and again after shutdown. Any file newer than the marker would mean "
        "a write inside a library root."
    )
    add("")
    add("| Root | New files after scans | New files after shutdown |")
    add("| --- | ---: | ---: |")
    if writes["per_root"]:
        for root, counts in writes["per_root"].items():
            add(f"| `{root}` | {counts['after_scans']} | {counts['after_shutdown']} |")
    else:
        add("| — | — | — |")
    add("")
    new_files = writes["new_after_scans"] + writes["new_after_shutdown"]
    if new_files:
        add("Files newer than the marker (first 10):")
        add("")
        for path in new_files[:10]:
            add(f"- `{path}`")
        add("")
    if writes["baseline_files"]:
        add(
            f"Note: {len(writes['baseline_files'])} file(s) were already newer than the marker "
            "before the scans (clock skew or an external writer); they are excluded from the "
            "post-scan counts."
        )
        add("")

    # --- Browser-side budgets ----------------------------------------------
    add("### Browser-side budgets (code constants)")
    add("")
    add("| Budget | Source | Measured | Target | Result |")
    add("| --- | --- | --- | --- | --- |")
    ring_src = f"`{ring['path']}`"
    if ring["constants"]:
        c = ring["constants"][0]
        ring_src += f" (`{c['name']} = {c['expr']}`)"
    if ring["default_max_bytes"] is not None:
        ring_measured = (
            f"{fmt_int(ring['default_max_bytes'])} bytes "
            f"({ring['default_max_bytes'] / (1024 * 1024):.0f} MiB)"
        )
    else:
        ring_measured = "not found"
    add(
        f"| Fixed-page reader bitmap ring | {ring_src} | {ring_measured} | "
        f"< 150 MiB (157,286,400 bytes) | {ring['status'].upper()} |"
    )
    grid_src = f"`{grid['wasm_path']}`"
    if grid["web_columns_fn"]:
        grid_src += f" + `{grid['web_columns_fn']['path']}`"
    if grid["bounds"] and (grid["bounds"]["wasm"] or grid["bounds"]["web"]):
        parts = []
        if grid["bounds"]["wasm"]:
            parts.append(f"wasm {grid['bounds']['wasm'][0]}–{grid['bounds']['wasm'][1]}")
        if grid["bounds"]["web"]:
            parts.append(f"web {grid['bounds']['web'][0]}–{grid['bounds']['web'][1]}")
        grid_measured = ", ".join(parts)
    else:
        grid_measured = "not found"
    add(
        f"| Virtual grid column bounds | {grid_src} | {grid_measured} | 2–6 columns | "
        f"{grid['status'].upper()} |"
    )
    add("")
    unit = ring.get("unit_test") or {}
    if unit.get("rc") == 0 and unit.get("tests") is not None:
        add(
            f"`node --test tests/web/worker_ring.test.mjs`: {unit.get('passed', '?')}/"
            f"{unit['tests']} tests pass (worker-enforced ring cap)."
        )
    elif unit.get("rc") == 127:
        add("`node --test tests/web/worker_ring.test.mjs` was not run (node unavailable).")
    elif unit.get("rc") is not None:
        add(
            f"`node --test tests/web/worker_ring.test.mjs` FAILED (rc {unit['rc']}): "
            + " | ".join(unit.get("output_tail", [])[-2:])
        )
    add("")

    # --- Visual audit ------------------------------------------------------
    add("### Visual audit artifacts")
    add("")
    if visual["present"]:
        add(f"`{visual['path']}` present (mtime {visual.get('mtime', '?')}).")
        add("")
        add("```json")
        add(
            json.dumps(
                {
                    k: visual[k]
                    for k in ("totals", "browser", "browser_info", "perf", "interactions", "failure_count")
                    if k in visual
                },
                indent=2,
            )
        )
        add("```")
        if visual.get("failures_preview"):
            add("")
            add("Recent audit failures (QA owns the pass/fail gate; listed for context):")
            add("")
            for f in visual["failures_preview"]:
                add(
                    f"- `{f.get('route', '?')}` @ {f.get('viewport', '?')} "
                    f"({f.get('theme', '?')}): `{f.get('check', '?')}` — {f.get('detail', '')}"
                )
    else:
        add(f"`{visual['path']}` not present. {visual.get('note', '')}")
    add("")

    # --- Notes -------------------------------------------------------------
    add("### Notes")
    add("")
    for note in notes:
        add(f"- {note}")
    add("")
    return "\n".join(md)
