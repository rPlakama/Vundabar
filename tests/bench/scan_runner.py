#!/usr/bin/env python3
"""Trigger one library scan over HTTP and poll /admin/scans until terminal."""
import json
import sys
import time
import urllib.error
import urllib.request

base, jar, csrf, library_id, label, timeout_s, out_path = sys.argv[1:8]
library_id = int(library_id)
timeout_s = float(timeout_s)


def cookie_header(path):
    parts = []
    with open(path, "r", encoding="utf-8") as fh:
        for raw in fh:
            line = raw.rstrip("\n")
            if line.startswith("#HttpOnly_"):
                line = line[len("#HttpOnly_"):]
            elif line.startswith("#") or not line.strip():
                continue
            cols = line.split("\t")
            if len(cols) >= 7:
                parts.append(f"{cols[5]}={cols[6]}")
    return "; ".join(parts)


COOKIE = cookie_header(jar)


def call(method, path, body=None, timeout=15):
    data = None if body is None else json.dumps(body).encode("utf-8")
    headers = {"Cookie": COOKIE, "Accept": "application/json"}
    if body is not None:
        headers["Content-Type"] = "application/json"
    if method != "GET":
        headers["X-CSRF-Token"] = csrf
    req = urllib.request.Request(base + path, data=data, headers=headers, method=method)
    with urllib.request.urlopen(req, timeout=timeout) as resp:
        raw = resp.read()
        return resp.status, (json.loads(raw) if raw else None)


result = {
    "library_id": library_id,
    "label": label,
    "scan_id": None,
    "wall_ms": None,
    "timed_out": False,
    "cancel_sent": False,
    "phases_seen": [],
    "trigger_http": None,
    "trigger_error": None,
    "snapshot": None,
    "error": None,
    "last_error": None,
    "started_at_ms": int(time.time() * 1000),
}

start = time.monotonic()
try:
    status, body = call("POST", f"/api/v1/admin/libraries/{library_id}/scan", {})
    result["trigger_http"] = status
    result["scan_id"] = (body or {}).get("scan_id")
except urllib.error.HTTPError as exc:
    result["trigger_http"] = exc.code
    try:
        detail = exc.read().decode("utf-8", "replace")[:400]
    except Exception:
        detail = ""
    result["trigger_error"] = f"HTTP {exc.code}: {detail}"
except Exception as exc:  # noqa: BLE001 - record any transport failure
    result["trigger_error"] = f"{type(exc).__name__}: {exc}"

if result["scan_id"]:
    scan_id = result["scan_id"]
    deadline = start + timeout_s
    snapshot = None
    while True:
        try:
            _, rows = call("GET", "/api/v1/admin/scans")
            if isinstance(rows, list):
                for row in rows:
                    if row.get("scan_id") == scan_id:
                        snapshot = row
                        phase = row.get("phase")
                        if phase and phase not in result["phases_seen"]:
                            result["phases_seen"].append(phase)
                        break
            if snapshot is not None and snapshot.get("done") is True:
                break
        except Exception as exc:  # noqa: BLE001
            result["last_error"] = f"{type(exc).__name__}: {exc}"
        if time.monotonic() >= deadline:
            result["timed_out"] = True
            break
        time.sleep(0.2)

    if result["timed_out"]:
        # Stop the over-budget scan before tearing the server down.
        try:
            call("POST", "/api/v1/admin/scan/cancel", {"library_id": library_id})
            result["cancel_sent"] = True
        except Exception as exc:  # noqa: BLE001
            result["last_error"] = f"cancel: {type(exc).__name__}: {exc}"
        cancel_deadline = time.monotonic() + 15.0
        while time.monotonic() < cancel_deadline:
            try:
                _, rows = call("GET", "/api/v1/admin/scans")
                if isinstance(rows, list):
                    for row in rows:
                        if row.get("scan_id") == scan_id:
                            snapshot = row
                            phase = row.get("phase")
                            if phase and phase not in result["phases_seen"]:
                                result["phases_seen"].append(phase)
                            break
                if snapshot is not None and snapshot.get("done") is True:
                    break
            except Exception as exc:  # noqa: BLE001
                result["last_error"] = f"{type(exc).__name__}: {exc}"
            time.sleep(0.25)

    result["snapshot"] = snapshot
    if result["timed_out"] and not (snapshot or {}).get("done"):
        phase = (snapshot or {}).get("phase", "unknown")
        result["error"] = (
            f"scan did not reach a terminal phase within {timeout_s:.0f}s (last phase: {phase})"
        )

result["wall_ms"] = round((time.monotonic() - start) * 1000.0, 1)
with open(out_path, "w", encoding="utf-8") as fh:
    json.dump(result, fh, indent=2)
