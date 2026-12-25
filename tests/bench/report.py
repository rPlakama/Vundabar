#!/usr/bin/env python3
"""Assemble the Vundabar W5-C3 benchmark report (JSON + markdown) from facts.

Invoked by `scripts/bench.sh` as:
    python3 tests/bench/report.py <facts.env>

Writes its JSON/markdown output to the report directory and prints the
markdown summary + report paths on stdout. Exit code follows the benchmark
verdict: 0 all budgets pass, 1 a budget failed, 2 tooling/artifact/source is
missing (or FATAL was recorded by the shell wrapper).
"""
import datetime
import json
import os
import platform
import socket
import sys

sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))

import markdown  # noqa: E402
import probe  # noqa: E402


def main():
    facts_path = sys.argv[1] if len(sys.argv) > 1 else ""
    probe.init(facts_path)
    ctx = probe.collect()
    fact = probe.fact
    NOW = datetime.datetime.now(datetime.timezone.utc)
    STAMP = NOW.strftime("%Y%m%dT%H%M%SZ")

    startup = ctx["startup"]
    wasm = ctx["wasm"]
    ring = ctx["ring"]
    grid = ctx["grid"]
    scans = ctx["scans"]
    writes = ctx["writes"]
    catalog = ctx["catalog"]
    db = ctx["db"]
    visual = ctx["visual"]

    moontier_mode = fact("MOONTIER_MODE", "missing")
    moontier_reason = fact("MOONTIER_REASON", "")
    try:
        moontier_budget = int(fact("MOONTIER_BUDGET_MS", "120000"))
    except ValueError:
        moontier_budget = 120000
    try:
        scan_timeout = int(fact("SCAN_TIMEOUT", "180"))
    except ValueError:
        scan_timeout = 180

    budgets = []

    def add_budget(bid, label, measured, target, status, note=""):
        budgets.append(
            {
                "id": bid,
                "label": label,
                "measured": measured,
                "target": target,
                "status": status,
                "note": note,
            }
        )

    # --- Budgets -----------------------------------------------------------
    add_budget(
        "server_startup",
        "Cold startup to `/health` 200",
        f"{probe.fmt_ms(startup['wall_ms'])} ms" if startup["wall_ms"] is not None else "—",
        "no fixed budget (record only)",
        "pass" if startup["health_ok"] else "incomplete",
        "wall clock from process spawn to first 200"
        if startup["health_ok"]
        else "server did not become healthy",
    )

    if wasm["gzip_bytes"] is None:
        add_budget(
            "wasm_gzip",
            "WASM gzip payload",
            "not measured",
            "< 350 KiB (358,400 bytes)",
            "incomplete",
            "scripts/check-wasm-size.sh produced no size",
        )
    else:
        add_budget(
            "wasm_gzip",
            "WASM gzip payload",
            f"{probe.fmt_int(wasm['gzip_bytes'])} bytes ({wasm['pct_of_budget']}% of budget)",
            "< 350 KiB (358,400 bytes)",
            "pass" if wasm["status"] == "pass" else "fail",
            f"raw {probe.fmt_int(wasm['raw_bytes'])} bytes"
            if wasm["raw_bytes"] is not None
            else "",
        )

    if ring["status"] == "incomplete":
        add_budget(
            "reader_ring",
            "Fixed-page reader bitmap ring",
            "constant not found",
            "< 150 MiB (157,286,400 bytes)",
            "incomplete",
            f"{ring['path']} missing or has no recognised byte constant",
        )
    else:
        add_budget(
            "reader_ring",
            "Fixed-page reader bitmap ring",
            f"{probe.fmt_int(ring['default_max_bytes'])} bytes "
            f"({ring['default_max_bytes'] / (1024 * 1024):.0f} MiB)",
            "< 150 MiB (157,286,400 bytes)",
            ring["status"],
            "code default in web/js/readers/worker_ring.js; worker-enforced cap in "
            "tests/web/worker_ring.test.mjs",
        )

    if grid["status"] == "incomplete":
        add_budget(
            "grid_columns",
            "Virtual grid column bounds",
            "not found",
            "2–6 columns",
            "incomplete",
            "vundabar-wasm grid.rs constants / web columnsForWidth not found",
        )
    else:
        bounds = grid["bounds"]
        parts = []
        if bounds["wasm"]:
            parts.append(f"wasm {bounds['wasm'][0]}–{bounds['wasm'][1]}")
        if bounds["web"]:
            parts.append(f"web {bounds['web'][0]}–{bounds['web'][1]}")
        add_budget(
            "grid_columns",
            "Virtual grid column bounds",
            ", ".join(parts),
            "2–6 columns",
            grid["status"],
            "vundabar-wasm MIN/MAX_COLUMNS + web columnsForWidth clamp",
        )

    # moontier Watch scan.
    moontier_scan = scans.get("watch")
    if moontier_mode == "skipped":
        add_budget(
            "moontier_scan",
            "moontier Watch scan",
            "skipped (fixtures only)",
            f"< {moontier_budget:,} ms (2 min)",
            "skipped",
            moontier_reason or "VUNDABAR_BENCH_SKIP_MOONTIER=1",
        )
    elif moontier_mode != "run":
        add_budget(
            "moontier_scan",
            "moontier Watch scan",
            "not run",
            f"< {moontier_budget:,} ms (2 min)",
            "incomplete",
            moontier_reason or "watch root unavailable",
        )
    elif moontier_scan is None:
        add_budget(
            "moontier_scan",
            "moontier Watch scan",
            "no scan result",
            f"< {moontier_budget:,} ms (2 min)",
            "incomplete",
            "scan runner did not run",
        )
    else:
        snap = moontier_scan.get("snapshot") or {}
        trig_err = str(moontier_scan.get("trigger_error") or "")
        if (
            moontier_scan.get("trigger_http") in (404, 405)
            or "HTTP 404" in trig_err
            or "HTTP 405" in trig_err
        ):
            add_budget(
                "moontier_scan",
                "moontier Watch scan",
                "route unavailable",
                f"< {moontier_budget:,} ms (2 min)",
                "incomplete",
                f"POST /api/v1/admin/libraries/{{id}}/scan failed: {trig_err}",
            )
        else:
            problems = []
            if moontier_scan["timed_out"]:
                problems.append(f"timed out after {probe.fmt_ms(moontier_scan['wall_ms'])} ms")
            if (snap.get("phase") or "") != "completed":
                problems.append(f"phase {snap.get('phase', 'missing')}")
            if (
                moontier_scan["wall_ms"] is not None
                and moontier_scan["wall_ms"] >= moontier_budget
            ):
                problems.append(
                    f"wall {probe.fmt_ms(moontier_scan['wall_ms'])} ms >= {moontier_budget:,} ms"
                )
            if not moontier_scan["timed_out"] and (
                snap.get("items_created", 0) + snap.get("items_updated", 0)
            ) <= 0:
                problems.append("no items created/updated")
            measured = (
                f"{probe.fmt_ms(moontier_scan['wall_ms'])} ms; "
                f"{snap.get('files_done', '?')}/{snap.get('files_total', '?')} files; "
                f"{snap.get('items_created', '?')} created, {snap.get('items_updated', '?')} updated, "
                f"{snap.get('items_skipped', '?')} skipped, {snap.get('errors', '?')} errors"
            )
            add_budget(
                "moontier_scan",
                "moontier Watch scan",
                measured,
                f"< {moontier_budget:,} ms (2 min)",
                "fail" if problems else "pass",
                "; ".join(problems) if problems else "read-only scan; trickplay disabled",
            )

    # Fixture Read scans.
    read_keys = [k for k in ("read_manga", "read_novels") if fact(f"SCAN_{k}", "0") == "1"]
    read_bits, read_fail, read_incomplete = [], False, False
    for key in read_keys:
        s = scans.get(key)
        if s is None:
            read_incomplete = True
            read_bits.append(f"{key}: no result")
            continue
        trig_err = str(s.get("trigger_error") or "")
        if (
            s.get("trigger_http") in (404, 405)
            or "HTTP 404" in trig_err
            or "HTTP 405" in trig_err
        ):
            read_incomplete = True
            read_bits.append(f"{key}: route unavailable")
            continue
        snap = s.get("snapshot") or {}
        created = snap.get("items_created", 0) or 0
        read_bits.append(f"{key}: {created} created in {probe.fmt_ms(s.get('wall_ms'))} ms")
        if (
            s["timed_out"]
            or (snap.get("phase") or "") != "completed"
            or (snap.get("items_created", 0) + snap.get("items_updated", 0)) <= 0
        ):
            read_fail = True
    if read_fail:
        read_status = "fail"
    elif read_incomplete or not read_keys:
        read_status = "incomplete"
    else:
        read_status = "pass"
    if (
        isinstance(ctx["overview"], dict)
        and ctx["overview"].get("read_works") is not None
        and ctx["overview"].get("read_works", 0) <= 0
    ):
        read_status = "fail"
        read_bits.append("read_works == 0 after scans")
    add_budget(
        "fixture_read_scans",
        "Read fixture scans (manga + novels)",
        "; ".join(read_bits) if read_bits else "not run",
        "completed; read_works >= 1",
        read_status,
        "tests/fixtures/read-library/{manga,novels}",
    )

    # Catalog populated.
    if ctx["overview_http"] != "200" or not isinstance(ctx["overview"], dict):
        add_budget(
            "catalog_populated",
            "Catalog populated after scans",
            "overview unavailable",
            "read_works >= 1; watch_items >= 1 when moontier scanned",
            "incomplete",
            f"GET /api/v1/admin/overview -> HTTP {ctx['overview_http']}",
        )
    else:
        watch_items = ctx["overview"].get("watch_items", 0) or 0
        read_works = ctx["overview"].get("read_works", 0) or 0
        problems = []
        if read_works <= 0:
            problems.append("read_works == 0")
        if moontier_mode == "run" and watch_items <= 0:
            problems.append("watch_items == 0")
        if moontier_mode != "run" and watch_items != 0:
            problems.append(f"watch_items == {watch_items} without a Watch scan")
        add_budget(
            "catalog_populated",
            "Catalog populated after scans",
            f"watch_items {probe.fmt_int(watch_items)}, read_works {probe.fmt_int(read_works)}",
            "read_works >= 1; watch_items >= 1 when moontier scanned",
            "fail" if problems else "pass",
            "; ".join(problems),
        )

    # Read-only guard.
    if writes["status"] == "incomplete":
        guard_note = "find did not complete or output missing"
        if (
            writes["baseline_timeouts"]
            or writes["after_scans_timeouts"]
            or writes["after_shutdown_timeouts"]
        ):
            guard_note = "find -newer marker timed out (time-boxed at 120s per root)"
        add_budget(
            "readonly_guard",
            "Read-only library guard",
            "not verified",
            "0 files newer than marker",
            "incomplete",
            guard_note,
        )
    else:
        new_total = len(writes["new_after_scans"]) + len(writes["new_after_shutdown"])
        add_budget(
            "readonly_guard",
            "Read-only library guard",
            f"{new_total} files newer than pre-scan marker across {len(writes['roots'])} root(s)",
            "0 files newer than marker after scans and after shutdown",
            writes["status"],
            "find <root> -xdev -newer <marker>; baseline taken before scans",
        )

    # Browser-side audit artifacts (informational; QA gate owns pass/fail).
    if visual["present"]:
        totals = visual.get("totals") or {}
        measured = (
            f"summary.json present: {totals.get('runs', '?')} runs, "
            f"{totals.get('checks', '?')} checks, {totals.get('failed', '?')} failed"
        )
    else:
        measured = "summary.json not present"
    add_budget(
        "browser_audit",
        "Browser visual/WCAG audit artifacts",
        measured,
        "informational (QA gate)",
        "info",
        visual.get("note", ""),
    )

    # --- Environment, exit code, notes -------------------------------------
    fatal = fact("FATAL", "0") == "1"
    fails = [b for b in budgets if b["status"] == "fail"]
    incomplete = [b for b in budgets if b["status"] == "incomplete"]
    if fatal:
        exit_code = 2
    elif fails:
        exit_code = 1
    elif incomplete:
        exit_code = 2
    else:
        exit_code = 0
    verdict = {0: "PASS", 1: "FAIL", 2: "INCOMPLETE"}[exit_code]
    verdict_long = {
        0: "all measured budgets pass",
        1: "one or more budgets failed",
        2: "benchmark could not verify every required budget (tooling/artifact/source missing)",
    }[exit_code]

    try:
        bin_bytes = int(fact("BIN_BYTES", "0") or 0)
    except ValueError:
        bin_bytes = 0
    environment = {
        "hostname": socket.gethostname(),
        "arch": platform.machine(),
        "kernel": platform.release(),
        "cpu_model": probe.cpu_model(),
        "threads": os.cpu_count(),
        "rustc": fact("RUSTC", "unknown"),
        "cargo": fact("CARGO", "unknown"),
        "git_rev": fact("GIT_REV", "unknown"),
        "git_dirty_files": fact("GIT_DIRTY", "?"),
        "build_mode": fact("BUILD_MODE", "debug"),
        "build_ms": wasm["server_build_ms"],
        "binary_path": probe.rel(fact("BIN", "")),
        "binary_bytes": bin_bytes,
        "binary_mtime_utc": fact("BIN_MTIME_UTC", "unknown"),
        "binary_sha256": fact("BIN_SHA256", "unknown"),
        "server_version": startup["health"].get("version")
        if isinstance(startup["health"], dict)
        else None,
        "server_git_rev": startup["health"].get("git_rev")
        if isinstance(startup["health"], dict)
        else None,
        "bind_addr": fact("BIND_ADDR", ""),
        "watch_root": fact("WATCH_ROOT", ""),
        "moontier_mode": moontier_mode,
        "moontier_reason": moontier_reason,
        "scan_timeout_secs": scan_timeout,
        "moontier_budget_ms": moontier_budget,
        "watch_probe_concurrency": fact("PROBE_CONCURRENCY", "auto"),
        "wasm_budget_bytes": probe.WASM_BUDGET,
        "ring_budget_bytes": probe.RING_BUDGET,
        "temp_dir_kept": fact("KEEP_TMP", "0") == "1",
    }

    notes = [
        "Cold startup is measured from process spawn to the first HTTP 200 from "
        "GET /api/v1/health; `vundabar-startup:` phase lines are cumulative elapsed ms "
        "from process start (VUNDABAR_STARTUP_TRACE=1).",
        "Scan wall time is measured from the scan trigger POST to the terminal "
        "`done: true` snapshot polled from GET /api/v1/admin/scans every 200 ms; the "
        "moontier scan is time-boxed and cancelled when it exceeds the budget.",
        "Watch probe concurrency defaults to min(16, cores) (VUNDABAR_PROBE_CONCURRENCY overrides); it is recorded in the environment table.",
        "Watch library is registered with options.trickplay_enabled=false; trickplay "
        "generation, HLS/transcode, hardware transcode and browser playback are outside "
        "this benchmark.",
        "Library roots are only read (scan/find). Writes are detected by comparing "
        "`find <root> -xdev -newer <marker>` after scans and after shutdown against a "
        "baseline taken before any scan.",
        "Reader bitmap-ring cap is verified from the code default in "
        "web/js/readers/worker_ring.js and the worker-ring unit tests; virtual grid "
        "column bounds come from vundabar-wasm MIN/MAX_COLUMNS and the web "
        "columnsForWidth clamp. Browser-side timing/memory/DOM evidence is produced by "
        "scripts/visual-audit.mjs (.nix-state/visual-audit/summary.json).",
    ]
    if moontier_mode == "skipped":
        notes.append("moontier Watch scan was skipped on request; Watch numbers are absent from this run.")
    elif moontier_mode == "missing":
        notes.append(f"moontier Watch scan did not run: {moontier_reason}.")
    if fact("BUILD_MODE", "debug") == "debug":
        notes.append(
            "Server built in debug mode; use --release for fair production throughput "
            "numbers (startup/scan may differ)."
        )
    if fact("KEEP_TMP", "0") == "1":
        notes.append(f"Temp instance kept for inspection at {probe.TMP}.")
    if fatal:
        notes.append(f"FATAL: {fact('FATAL_MSG', '')}")

    report = {
        "schema": "vundabar-benchmark/1",
        "generated_at": NOW.strftime("%Y-%m-%dT%H:%M:%SZ"),
        "verdict": verdict,
        "exit_code": exit_code,
        "fatal": {"fatal": fatal, "message": fact("FATAL_MSG", "")} if fatal else None,
        "environment": environment,
        "results": {
            "startup": startup,
            "wasm": wasm,
            "reader": {"ring": ring, "grid": grid},
            "scans": scans,
            "catalog": catalog,
            "database": db,
            "readonly_guard": writes,
            "visual_audit": visual,
        },
        "budgets": budgets,
        "notes": notes,
    }

    # --- Render + write ----------------------------------------------------
    md_text = markdown.render(report, ctx, budgets, notes)
    report_dir = probe.REPORT_DIR
    os.makedirs(report_dir, exist_ok=True)
    report_path = os.path.join(report_dir, f"report-{STAMP}.json")
    stable_path = os.path.join(report_dir, "report.json")
    md_path = os.path.join(report_dir, f"report-{STAMP}.md")
    stable_md = os.path.join(report_dir, "report.md")
    for path, text in (
        (report_path, json.dumps(report, indent=2) + "\n"),
        (stable_path, json.dumps(report, indent=2) + "\n"),
        (md_path, md_text + "\n"),
        (stable_md, md_text + "\n"),
    ):
        with open(path, "w", encoding="utf-8") as fh:
            fh.write(text)

    print(md_text)
    print("")
    print(f"Report: {report_path}")
    print(f"Stable: {stable_path}")
    print(f"Markdown: {md_path}")
    print(f"Exit: {exit_code} ({verdict})")
    return exit_code


if __name__ == "__main__":
    sys.exit(main())
