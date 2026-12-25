#!/usr/bin/env python3
"""Evidence collectors for the W5-C3 benchmark report.

Reads the facts file written by `scripts/bench.sh`, the captured API JSON and
the repository's source constants, and returns plain dicts. Budget decisions
and rendering live in `report.py` / `markdown.py` so this module stays a thin,
testable probe layer.

Run directly only via `report.py`; importing it initialises globals with
`probe.init(facts_path)`.
"""
import json
import os
import platform
import re

# Globals initialised by init().
FACTS = {}
ROOT = ""
TMP = ""
REPORT_DIR = ""
RING_BUDGET = 150 * 1024 * 1024
WASM_BUDGET = 350 * 1024
SCAN_ORDER = ("watch", "read_manga", "read_novels")


def init(facts_path):
    """Load KEY=VALUE facts and resolve the repository/temp directories."""
    global FACTS, ROOT, TMP, REPORT_DIR
    facts = {}
    try:
        with open(facts_path, encoding="utf-8") as fh:
            for raw in fh:
                line = raw.rstrip("\n")
                if not line or line.startswith("#"):
                    continue
                key, _, value = line.partition("=")
                facts[key] = value
    except OSError:
        pass
    FACTS = facts
    ROOT = FACTS.get("ROOT") or os.getcwd()
    TMP = FACTS.get("TMP_DIR", "")
    REPORT_DIR = FACTS.get("REPORT_DIR") or os.path.join(ROOT, ".nix-state", "benchmarks")


def fact(key, default=""):
    value = FACTS.get(key, default)
    return default if value == "" else value


def rel(path):
    if path.startswith(ROOT + os.sep):
        return os.path.relpath(path, ROOT)
    return path


def read_text(path):
    if not path:
        return None
    try:
        with open(path, encoding="utf-8", errors="replace") as fh:
            return fh.read()
    except OSError:
        return None


def jload_path(path, default=None):
    if not path or not os.path.isfile(path):
        return default
    try:
        with open(path, encoding="utf-8") as fh:
            return json.load(fh)
    except (OSError, ValueError):
        return default


def jload_key(key, default=None):
    return jload_path(FACTS.get(key, ""), default)


def fmt_int(value):
    if value is None:
        return "—"
    return f"{int(value):,}"


def fmt_ms(value):
    if value is None:
        return "—"
    if isinstance(value, float):
        return f"{value:,.1f}"
    return f"{value:,}"


def cpu_model():
    try:
        with open("/proc/cpuinfo", encoding="utf-8", errors="replace") as fh:
            for line in fh:
                if line.lower().startswith("model name"):
                    return line.split(":", 1)[1].strip()
    except OSError:
        pass
    return platform.processor() or "unknown"


def eval_js_number(expr):
    """Evaluate a simple numeric JS constant expression (`128 * 1024 * 1024`)."""
    expr = re.sub(r"//.*$", "", expr.strip().rstrip(";")).strip()
    if not expr or not re.fullmatch(r"[0-9eE_+\-*/().\s]+", expr):
        return None
    try:
        return int(eval(expr.replace("_", ""), {"__builtins__": {}}, {}))  # noqa: S307
    except Exception:  # noqa: BLE001 - any non-numeric expression is ignored
        return None


# --- Startup ---------------------------------------------------------------
def extract_startup():
    server_err = read_text(FACTS.get("SERVER_ERR", "")) or ""
    trace = []
    for m in re.finditer(r"^vundabar-startup: ([a-z_]+) (\d+)ms\s*$", server_err, re.M):
        trace.append({"phase": m.group(1), "ms": int(m.group(2))})
    phases, shutdown_phases, listening = [], [], False
    for item in trace:
        if not listening:
            phases.append(item)
            if item["phase"] == "listening":
                listening = True
        else:
            shutdown_phases.append(item)
    wall_ms = None
    try:
        start_ns = int(fact("START_NS", "0"))
        health_ns = int(fact("HEALTH_NS", "0"))
        if start_ns and health_ns:
            wall_ms = round((health_ns - start_ns) / 1e6, 1)
    except ValueError:
        wall_ms = None
    health = jload_key("HEALTH_JSON", {}) or {}
    url_m = re.search(r"listening on (http://[^\s]+)", server_err)
    err_lines = [ln for ln in server_err.splitlines() if " ERROR " in ln or "panicked" in ln]
    return {
        "wall_ms": wall_ms,
        "phases": phases,
        "shutdown_phases": shutdown_phases,
        "listening_ms": next((p["ms"] for p in phases if p["phase"] == "listening"), None),
        "health_ok": fact("HEALTH_OK", "0") == "1",
        "health": health,
        "listening_url": url_m.group(1) if url_m else None,
        "stderr_error_lines": len(err_lines),
    }


# --- WASM payload ----------------------------------------------------------
def extract_wasm():
    log = read_text(FACTS.get("WASM_CHECK_LOG", "")) or ""
    raw_m = re.search(r"WASM_RAW_BYTES=(\d+)", log)
    gz_m = re.search(r"WASM_GZIP_BYTES=(\d+)", log)
    try:
        rc = int(fact("WASM_CHECK_RC", "2"))
    except ValueError:
        rc = 2
    raw = int(raw_m.group(1)) if raw_m else None
    gzip = int(gz_m.group(1)) if gz_m else None
    pct = round(gzip * 100.0 / WASM_BUDGET, 1) if gzip is not None else None
    if gzip is not None and gzip < WASM_BUDGET:
        status = "pass"
    elif gzip is not None and gzip >= WASM_BUDGET:
        status = "fail"
    else:
        status = "incomplete"
    try:
        build_ms = int(fact("BUILD_MS", "0"))
    except ValueError:
        build_ms = 0
    try:
        build_wasm_ms = int(fact("BUILD_WASM_MS", "0"))
    except ValueError:
        build_wasm_ms = 0
    return {
        "check_rc": rc,
        "raw_bytes": raw,
        "gzip_bytes": gzip,
        "budget_bytes": WASM_BUDGET,
        "pct_of_budget": pct,
        "status": status,
        "raw_check_output": log.strip().splitlines()[-6:] if log.strip() else [],
        "wasm_build_ms": build_wasm_ms,
        "server_build_ms": None if fact("BUILD_SKIPPED", "0") == "1" else build_ms,
    }


# --- Reader ring & grid bounds (code constants) ----------------------------
def extract_ring():
    path = os.path.join(ROOT, "web/js/readers/worker_ring.js")
    text = read_text(path)
    out = {
        "path": rel(path),
        "present": text is not None,
        "budget_bytes": RING_BUDGET,
        "constants": [],
        "default_max_bytes": None,
        "status": "incomplete",
    }
    if text is None:
        return out
    for name in ("DEFAULT_MAX_BYTES", "MAX_RING_BYTES", "RING_BUDGET_BYTES", "MAX_BYTES"):
        for m in re.finditer(
            rf"(?:export\s+)?(?:const|let|var)\s+{name}\s*=\s*([^;\n]+)", text
        ):
            value = eval_js_number(m.group(1))
            line = text[: m.start()].count("\n") + 1
            out["constants"].append(
                {"name": name, "expr": m.group(1).strip(), "bytes": value, "line": line}
            )
            if (
                name in ("DEFAULT_MAX_BYTES", "MAX_RING_BYTES", "RING_BUDGET_BYTES")
                and out["default_max_bytes"] is None
                and value is not None
            ):
                out["default_max_bytes"] = value
    if out["default_max_bytes"] is None:
        for m in re.finditer(r"maxBytes\s*=\s*([^,;}\n]+)", text):
            value = eval_js_number(m.group(1))
            if value is not None:
                line = text[: m.start()].count("\n") + 1
                out["constants"].append(
                    {"name": "maxBytes", "expr": m.group(1).strip(), "bytes": value, "line": line}
                )
                out["default_max_bytes"] = value
                break
    if out["default_max_bytes"] is not None:
        out["status"] = "pass" if out["default_max_bytes"] < RING_BUDGET else "fail"
    # Worker-enforced cap unit test (run by bench.sh via `node --test`).
    unit = {"rc": None, "tests": None, "passed": None, "failed": None, "output_tail": []}
    try:
        unit["rc"] = int(fact("RING_TEST_RC", "127"))
    except ValueError:
        unit["rc"] = 127
    log = read_text(FACTS.get("RING_TEST_LOG", "")) or ""
    m = re.search(r"(?:\u2139|#)\s*tests\s+(\d+)", log)
    if m:
        unit["tests"] = int(m.group(1))
    m = re.search(r"(?:\u2139|#)\s*pass\s+(\d+)", log)
    if m:
        unit["passed"] = int(m.group(1))
    m = re.search(r"(?:\u2139|#)\s*fail\s+(\d+)", log)
    if m:
        unit["failed"] = int(m.group(1))
    if log.strip():
        unit["output_tail"] = [ln for ln in log.strip().splitlines() if ln.strip()][-6:]
    out["unit_test"] = unit
    if unit["rc"] not in (None, 0, 127) and out["status"] == "pass":
        out["status"] = "fail"
    return out


def extract_grid():
    out = {
        "budget": "2–6 columns",
        "wasm_path": rel(os.path.join(ROOT, "server/crates/vundabar-wasm/src/grid.rs")),
        "wasm_min_columns": None,
        "wasm_max_columns": None,
        "web_columns_fn": None,
        "bounds": None,
        "status": "incomplete",
    }
    grid_rs = read_text(os.path.join(ROOT, "server/crates/vundabar-wasm/src/grid.rs"))
    if grid_rs:
        m = re.search(r"pub\s+const\s+MIN_COLUMNS\s*:\s*u32\s*=\s*(\d+)\s*;", grid_rs)
        if m:
            out["wasm_min_columns"] = int(m.group(1))
        m = re.search(r"pub\s+const\s+MAX_COLUMNS\s*:\s*u32\s*=\s*(\d+)\s*;", grid_rs)
        if m:
            out["wasm_max_columns"] = int(m.group(1))
    web_dir = os.path.join(ROOT, "web/js")
    web_files = []
    if os.path.isdir(web_dir):
        for base, _dirs, files in os.walk(web_dir):
            for name in sorted(files):
                if name.endswith(".js"):
                    web_files.append(os.path.join(base, name))
    # Prefer web/js/core/wasm.js, then any file that defines columnsForWidth.
    for path in sorted(web_files, key=lambda p: (not p.endswith("/core/wasm.js"), p)):
        text = read_text(path)
        if not text or "columnsForWidth" not in text:
            continue
        fn = {"path": rel(path), "min": None, "max": None, "snippet": None}
        m = re.search(r"Math\.max\(\s*(\d+)\s*,\s*Math\.min\(\s*(\d+)\s*,", text)
        if m:
            fn["min"], fn["max"] = int(m.group(1)), int(m.group(2))
            line = text[: m.start()].count("\n") + 1
            fn["snippet"] = f"line {line}: {m.group(0).strip()}"
        else:
            m = re.search(r"Math\.min\(\s*(\d+)\s*,\s*Math\.max\(\s*(\d+)\s*,", text)
            if m:
                fn["max"], fn["min"] = int(m.group(1)), int(m.group(2))
                line = text[: m.start()].count("\n") + 1
                fn["snippet"] = f"line {line}: {m.group(0).strip()}"
        out["web_columns_fn"] = fn
        break
    wasm_bounds = None
    if out["wasm_min_columns"] is not None and out["wasm_max_columns"] is not None:
        wasm_bounds = (out["wasm_min_columns"], out["wasm_max_columns"])
    fn = out["web_columns_fn"]
    web_bounds = None
    if fn and fn["min"] is not None and fn["max"] is not None:
        web_bounds = (fn["min"], fn["max"])
    out["bounds"] = {"wasm": wasm_bounds, "web": web_bounds}
    if wasm_bounds is not None and wasm_bounds != (2, 6):
        out["status"] = "fail"
    elif web_bounds is not None and web_bounds != (2, 6):
        out["status"] = "fail"
    elif wasm_bounds is not None or web_bounds is not None:
        out["status"] = "pass"
    return out


# --- Scans -----------------------------------------------------------------
def extract_scans():
    scans = {}
    for key in SCAN_ORDER:
        if fact(f"SCAN_{key}", "0") != "1":
            continue
        raw = jload_key(f"SCAN_{key}_FILE", {}) or {}
        snap = raw.get("snapshot") or {}
        keys = (
            "scan_id", "library_id", "library_name", "space", "phase", "files_total",
            "files_done", "items_created", "items_updated", "items_skipped", "errors",
            "done", "started_at", "finished_at", "cancelled", "error",
        )
        scans[key] = {
            "key": key,
            "label": raw.get("label"),
            "library_id": raw.get("library_id"),
            "scan_id": raw.get("scan_id"),
            "wall_ms": raw.get("wall_ms"),
            "timed_out": bool(raw.get("timed_out")),
            "cancel_sent": bool(raw.get("cancel_sent")),
            "phases_seen": raw.get("phases_seen", []),
            "trigger_http": raw.get("trigger_http"),
            "trigger_error": raw.get("trigger_error"),
            "error": raw.get("error"),
            "last_error": raw.get("last_error"),
            "snapshot": {k: snap.get(k) for k in keys if k in snap} if snap else None,
        }
    return scans


# --- Read-only guard -------------------------------------------------------
def read_writes(key):
    path = FACTS.get(key, "")
    text = read_text(path)
    if text is None:
        return None, []
    lines = [ln.strip() for ln in text.splitlines() if ln.strip()]
    timeouts = [ln for ln in lines if ln.startswith("__FIND_TIMEOUT__")]
    paths = [ln for ln in lines if not ln.startswith("__FIND_TIMEOUT__")]
    return paths, timeouts


def extract_writes():
    roots = [p for p in fact("WRITE_ROOTS", "").split("|") if p]
    baseline, baseline_to = read_writes("WRITES_BASELINE")
    post_scan, post_scan_to = read_writes("WRITES_POST_SCAN")
    post_sd, post_sd_to = read_writes("WRITES_POST_SHUTDOWN")
    out = {
        "marker": fact("WRITES_MARKER", ""),
        "roots": roots,
        "baseline_files": baseline or [],
        "baseline_timeouts": baseline_to,
        "after_scans": post_scan or [],
        "after_scans_timeouts": post_scan_to,
        "after_shutdown": post_sd or [],
        "after_shutdown_timeouts": post_sd_to,
        "new_after_scans": [],
        "new_after_shutdown": [],
        "per_root": {},
        "status": "incomplete",
    }
    if baseline is None or post_scan is None or post_sd is None:
        return out
    base_set = set(baseline)
    new_scan = sorted(set(post_scan) - base_set)
    new_sd = sorted(set(post_sd) - base_set)
    out["new_after_scans"] = new_scan
    out["new_after_shutdown"] = new_sd
    for root in roots:
        prefix = root.rstrip("/") + "/"
        out["per_root"][root] = {
            "after_scans": sum(1 for p in new_scan if p == root or p.startswith(prefix)),
            "after_shutdown": sum(1 for p in new_sd if p == root or p.startswith(prefix)),
        }
    if baseline_to or post_scan_to or post_sd_to:
        out["status"] = "incomplete"
    elif new_scan or new_sd:
        out["status"] = "fail"
    else:
        out["status"] = "pass"
    return out


# --- DB & storage sizes ----------------------------------------------------
def file_bytes(path):
    try:
        return os.path.getsize(path)
    except OSError:
        return 0


def dir_bytes(path):
    total = 0
    for base, _dirs, files in os.walk(path):
        for name in files:
            total += file_bytes(os.path.join(base, name))
    return total


def extract_db(overview):
    data_dir = os.path.join(TMP, "data")
    cache_dir = os.path.join(TMP, "cache")
    transcode_dir = os.path.join(TMP, "transcode")
    after = {
        "library_db_bytes": file_bytes(os.path.join(data_dir, "library.db")),
        "media_db_bytes": file_bytes(os.path.join(data_dir, "media.db")),
        "library_wal_bytes": file_bytes(os.path.join(data_dir, "library.db-wal")),
        "media_wal_bytes": file_bytes(os.path.join(data_dir, "media.db-wal")),
        "data_dir_bytes": dir_bytes(data_dir),
        "cache_dir_bytes": dir_bytes(cache_dir),
        "transcode_dir_bytes": dir_bytes(transcode_dir),
    }
    during = None
    if isinstance(overview, dict):
        db = overview.get("database") or {}
        st = overview.get("storage") or {}
        during = {
            "library_db_bytes": db.get("library_db_bytes"),
            "media_db_bytes": db.get("media_db_bytes"),
            "library_wal_bytes": db.get("library_wal_bytes"),
            "media_wal_bytes": db.get("media_wal_bytes"),
            "write_epoch": db.get("write_epoch"),
            "data_dir_bytes": st.get("data_dir_bytes"),
            "cache_dir_bytes": st.get("cache_dir_bytes"),
            "transcode_dir_bytes": st.get("transcode_dir_bytes"),
        }
    return {
        "during": during,
        "after_shutdown": after,
        "paths": {"data_dir": data_dir, "cache_dir": cache_dir, "transcode_dir": transcode_dir},
    }


# --- Visual audit artifacts ------------------------------------------------
def extract_visual():
    path = os.path.join(ROOT, ".nix-state/visual-audit/summary.json")
    out = {"present": False, "path": rel(path), "note": ""}
    data = jload_path(path)
    if not isinstance(data, dict):
        out["note"] = (
            "not generated yet; run `nix develop -c node scripts/visual-audit.mjs` "
            "(browser-side ring/grid measurements live there, not in bench.sh)"
        )
        return out
    out["present"] = True
    try:
        import datetime

        out["mtime"] = datetime.datetime.fromtimestamp(
            os.path.getmtime(path), datetime.timezone.utc
        ).strftime("%Y-%m-%dT%H:%M:%SZ")
    except OSError:
        pass
    for key in ("generated_at", "base_url", "duration_ms", "server_version", "git_rev", "totals", "browser", "browser_info"):
        if key in data:
            out[key] = data[key]
    # Keep the audit perf compact: timings + route-load summary, not the full
    # per-route/per-viewport map.
    perf = data.get("perf")
    if isinstance(perf, dict):
        compact_perf = {}
        if isinstance(perf.get("timings"), dict):
            compact_perf["timings"] = perf["timings"]
        if isinstance(perf.get("screenshots"), dict):
            compact_perf["screenshots"] = {
                k: perf["screenshots"][k] for k in ("count", "bytes") if k in perf["screenshots"]
            }
        rl = perf.get("routeLoadMs")
        if isinstance(rl, dict):
            compact_perf["routeLoadMs"] = {
                k: rl[k] for k in ("avg", "min", "max", "slowest") if k in rl
            }
        out["perf"] = compact_perf
    inter = data.get("interactions")
    if isinstance(inter, dict):
        compact = {}
        for key, value in inter.items():
            if isinstance(value, (bool, int, float, str)):
                compact[key] = value
            elif isinstance(value, dict):
                compact[key] = value.get("passed", value.get("ok"))
            else:
                compact[key] = "present"
        out["interactions"] = compact
    elif isinstance(inter, list):
        out["interactions"] = {
            "count": len(inter),
            "passed": sum(1 for item in inter if isinstance(item, dict) and item.get("ok")),
            "failed": sum(1 for item in inter if isinstance(item, dict) and item.get("ok") is False),
        }
    if isinstance(data.get("failures"), list):
        out["failure_count"] = len(data["failures"])
        out["failures_preview"] = [
            {k: f.get(k) for k in ("route", "viewport", "theme", "check", "detail") if k in f}
            for f in data["failures"][:5]
            if isinstance(f, dict)
        ]
    if "screenshots" in data:
        shot = data["screenshots"]
        if isinstance(shot, dict):
            out["screenshots"] = {k: shot[k] for k in ("count", "bytes") if k in shot}
        elif isinstance(shot, (int, float)):
            out["screenshots"] = {"count": shot}
        elif isinstance(shot, list):
            out["screenshots"] = {"count": len(shot)}
    return out


# --- Catalog ---------------------------------------------------------------
def extract_catalog(overview, overview_http, libraries_before, libraries_after,
                    watch_items_page, read_manga_page, read_novels_page):
    def lib_rows(libs):
        return [
            {
                "id": lib.get("id"),
                "name": lib.get("name"),
                "space": lib.get("space"),
                "kind": lib.get("kind"),
                "entry_count": lib.get("entry_count"),
            }
            for lib in (libs or [])
            if isinstance(lib, dict)
        ]

    def page_total(page, http_key):
        total = None
        if isinstance(page, dict):
            total = (page.get("page") or {}).get("total")
            if total is None:
                total = page.get("total")
        return {"http": fact(http_key, "000"), "total": total}

    return {
        "overview_http": overview_http,
        "accounts": overview.get("accounts") if isinstance(overview, dict) else None,
        "watch_libraries": overview.get("watch_libraries") if isinstance(overview, dict) else None,
        "read_libraries": overview.get("read_libraries") if isinstance(overview, dict) else None,
        "watch_items": overview.get("watch_items") if isinstance(overview, dict) else None,
        "read_works": overview.get("read_works") if isinstance(overview, dict) else None,
        "libraries_before": lib_rows(libraries_before),
        "libraries_after": lib_rows(libraries_after),
        "watch_items_page": page_total(watch_items_page, "WATCH_ITEMS_HTTP"),
        "read_manga_page": page_total(read_manga_page, "READ_MANGA_HTTP"),
        "read_novels_page": page_total(read_novels_page, "READ_NOVELS_HTTP"),
    }


def collect():
    """Read every captured artifact and return the context consumed by report.py."""
    overview = jload_key("OVERVIEW_JSON", {}) or {}
    overview_http = fact("OVERVIEW_HTTP", "000")
    libraries_before = jload_key("LIBS_JSON", []) or []
    libraries_after = jload_key("LIBS_AFTER_JSON", []) or []
    watch_items_page = jload_key("WATCH_ITEMS_JSON", None)
    read_manga_page = jload_key("READ_MANGA_JSON", None)
    read_novels_page = jload_key("READ_NOVELS_JSON", None)
    overview_dict = overview if isinstance(overview, dict) and overview else None
    return {
        "startup": extract_startup(),
        "wasm": extract_wasm(),
        "ring": extract_ring(),
        "grid": extract_grid(),
        "scans": extract_scans(),
        "writes": extract_writes(),
        "overview": overview,
        "overview_http": overview_http,
        "catalog": extract_catalog(
            overview_dict,
            overview_http,
            libraries_before,
            libraries_after,
            watch_items_page,
            read_manga_page,
            read_novels_page,
        ),
        "db": extract_db(overview_dict),
        "visual": extract_visual(),
    }
