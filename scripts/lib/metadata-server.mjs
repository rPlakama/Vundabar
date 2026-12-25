// Vundabar literature metadata audit — server lifecycle, scan control,
// read-only guard, read-only SQLite snapshot and server-log parsing.

import { spawn } from 'node:child_process';
import { closeSync, existsSync, mkdirSync, openSync, readFileSync, rmSync, statSync, writeFileSync } from 'node:fs';
import { readFile } from 'node:fs/promises';
import { tmpdir } from 'node:os';
import { join } from 'node:path';
import { DatabaseSync } from 'node:sqlite';
import { HttpClient, ROOT, sleep, waitFor } from './audit-common.mjs';
import { execCapture, readJson, sha256Hex, truncate, writeJson } from './metadata-common.mjs';

const ADMIN_USER = 'admin';
const ADMIN_PASS = 'password123';

export function newHttpClient(baseUrl) {
  return new HttpClient(baseUrl, { label: 'audit' });
}

/** Ensure an authenticated admin session (setup on a fresh DB, login otherwise). */
export async function ensureAdmin(client, log) {
  const status = await client.get('/api/v1/auth/status');
  if (!status.ok) throw new Error(`auth/status failed: HTTP ${status.status} ${truncate(status.text, 160)}`);
  const info = status.json || {};
  if (info.needs_setup) {
    const setup = await client.post('/api/v1/auth/setup', { username: ADMIN_USER, password: ADMIN_PASS });
    if (!setup.ok) throw new Error(`auth/setup failed: HTTP ${setup.status} ${truncate(setup.text, 160)}`);
    log.info('admin account created via /auth/setup');
    return { mode: 'setup', account: setup.json?.account?.username || ADMIN_USER };
  }
  if (!info.authenticated) {
    const login = await client.post('/api/v1/auth/login', { username: ADMIN_USER, password: ADMIN_PASS });
    if (!login.ok) throw new Error(`auth/login failed: HTTP ${login.status} ${truncate(login.text, 160)}`);
    log.info('signed in as admin/password123');
    return { mode: 'login', account: login.json?.account?.username || ADMIN_USER };
  }
  log.info(`existing admin session for ${info.account?.username || 'admin'}`);
  return { mode: 'session', account: info.account?.username || ADMIN_USER };
}

/** Enable every metadata provider (preserving base URLs + supported kinds). */
export async function enableAllProviders(client) {
  const current = await client.get('/api/v1/admin/settings');
  if (!current.ok) throw new Error(`admin/settings failed: HTTP ${current.status} ${truncate(current.text, 160)}`);
  const before = current.json?.metadata_providers || [];
  const providers = before.map((p) => ({ ...p, enabled: true }));
  const update = await client.put('/api/v1/admin/settings', { metadata_providers: providers });
  if (!update.ok) throw new Error(`admin/settings PUT failed: HTTP ${update.status} ${truncate(update.text, 160)}`);
  const after = update.json?.metadata_providers || [];
  return {
    before: before.map((p) => ({ id: p.id, enabled: p.enabled, base_url: p.base_url })),
    after: after.map((p) => ({ id: p.id, enabled: p.enabled, base_url: p.base_url, supported_kinds: p.supported_kinds })),
  };
}

// ---------------------------------------------------------------------------
// Environment facts (tool versions, mount, nixpkgs revision, binary rev)
// ---------------------------------------------------------------------------

export async function collectEnvironment({ literatureDir, log }) {
  const env = {
    sampled_at: new Date().toISOString(),
    hostname: process.env.HOSTNAME || '',
    node: process.version,
    platform: `${process.platform} ${process.arch}`,
    repo_root: ROOT,
    literature_dir: literatureDir,
  };
  try {
    const lock = readJson(join(ROOT, 'flake.lock'), null);
    const nodes = lock?.nodes || {};
    const nixpkgsKey = Object.keys(nodes).find((key) => (nodes[key]?.original?.repo || '').toLowerCase() === 'nixpkgs');
    if (nixpkgsKey) {
      const node = nodes[nixpkgsKey];
      env.nixpkgs = {
        key: nixpkgsKey,
        rev: node.locked?.rev || null,
        nar_hash: node.locked?.narHash || null,
        last_modified: node.locked?.lastModified || null,
        ref: node.original?.ref || null,
      };
    }
  } catch {
    /* flake.lock optional */
  }
  const version = async (cmd, args, pattern) => {
    const r = await execCapture(cmd, args, { timeoutMs: 15000 });
    const text = `${r.stdout}\n${r.stderr}`;
    if (r.error) return { available: false, error: r.error };
    const m = pattern ? text.match(pattern) : null;
    return { available: true, version: (m ? m[0] : text.split('\n').find((l) => l.trim()) || '').trim().slice(0, 120) };
  };
  env.tools = {
    unrar: await version('unrar', [], /UNRAR\s+[\d.]+/),
    mutool: await version('mutool', ['-v'], /mutool version\s+[\d.]+/),
    python3: await version('python3', ['--version'], /Python\s+[\d.]+/),
    nix: await version('nix', ['--version'], /nix[^\n]*/),
  };
  try {
    const mounts = readFileSync('/proc/mounts', 'utf8').split('\n');
    env.mounts = mounts
      .filter((line) => line.includes(literatureDir) || /sshfs|fuse\.sshfs/.test(line))
      .map((line) => {
        const [source, target, fstype, options] = line.split(' ');
        return { source, target, fstype, options: options?.slice(0, 300) };
      });
  } catch {
    env.mounts = [];
  }
  env.uname = (await execCapture('uname', ['-srm'], { timeoutMs: 5000 })).stdout.trim();
  log.debug(`environment: ${JSON.stringify({ nixpkgs: env.nixpkgs?.rev, tools: env.tools })}`);
  return env;
}

// ---------------------------------------------------------------------------
// Spawn / attach
// ---------------------------------------------------------------------------

export function writeEnvYaml({ dir, port, literatureDir, libraries }) {
  const q = (s) => JSON.stringify(s);
  const lines = [
    'server:',
    `  bind_addr: "127.0.0.1:${port}"`,
    'storage:',
    `  data_dir: ${q(join(dir, 'data'))}`,
    `  cache_dir: ${q(join(dir, 'cache'))}`,
    `  transcode_dir: ${q(join(dir, 'transcode'))}`,
    '  fsync_interval_secs: 20',
    'security:',
    '  secure_cookies: false',
    '  allow_private_provider_endpoints: true',
    'search_index_budget_mib: 64',
    'hw_transcode: none',
    'imperative_libraries: true',
    'declarative_libraries:',
  ];
  for (const lib of libraries) {
    lines.push(
      `  - name: ${q(lib.name)}`,
      `    space: ${lib.space}`,
      `    kind: ${lib.kind}`,
      `    root_path: ${q(join(literatureDir, lib.root))}`,
      '    options: {}',
    );
  }
  const path = join(dir, 'env.yaml');
  writeFileSync(path, `${lines.join('\n')}\n`, { mode: 0o600 });
  return path;
}

/**
 * Spawn a throwaway server on a free port with declarative Read libraries.
 * Returns a handle with baseUrl, tmp dir, log path, pid and stop().
 */
export async function spawnAuditServer({ bin, port, literatureDir, libraries, outputDir, keepTmp, log }) {
  if (!existsSync(bin)) throw new Error(`--server-bin not found: ${bin}`);
  const dir = join(tmpdir(), `vundabar-lit-audit-${process.pid}-${Date.now()}`);
  for (const sub of ['data', 'cache', 'transcode', 'logs']) mkdirSync(join(dir, sub), { recursive: true });
  const envPath = writeEnvYaml({ dir, port, literatureDir, libraries });
  const logPath = join(dir, 'logs', 'server.err');
  const outPath = join(dir, 'logs', 'server.out');
  const logFd = openSync(logPath, 'a');
  const outFd = openSync(outPath, 'a');
  const child = spawn(bin, [], {
    env: { ...process.env, VUNDABAR_CONFIG: envPath, VUNDABAR_LOG: process.env.VUNDABAR_AUDIT_LOG || 'info' },
    stdio: ['ignore', outFd, logFd],
    detached: false,
  });
  closeSync(logFd);
  closeSync(outFd);
  let exited = null;
  child.on('exit', (code, signal) => {
    exited = { code, signal };
  });
  const baseUrl = `http://127.0.0.1:${port}`;
  log.info(`spawned ${bin} pid=${child.pid} on ${baseUrl} (tmp ${dir})`);
  try {
    await waitFor(
      async () => {
        if (exited) throw new Error(`server exited early (code=${exited.code} signal=${exited.signal})`);
        const res = await fetch(`${baseUrl}/api/v1/health`, { signal: AbortSignal.timeout(1500) });
        return res.ok;
      },
      { timeoutMs: 90000, intervalMs: 300, label: 'server health' },
    );
  } catch (error) {
    const tail = existsSync(logPath) ? readFileSync(logPath, 'utf8').slice(-1200) : '';
    throw new Error(`server failed to start: ${error.message}\n${tail}`);
  }
  const handle = {
    spawned: true,
    bin,
    bin_sha256: sha256Hex(readFileSync(bin)),
    baseUrl,
    port,
    pid: child.pid,
    tmpDir: dir,
    dataDir: join(dir, 'data'),
    logPath,
    outPath,
    outputDir,
    async stop() {
      if (child.exitCode === null && !exited) {
        child.kill('SIGTERM');
        try {
          await waitFor(async () => exited !== null, { timeoutMs: 20000, intervalMs: 200, label: 'server shutdown' });
        } catch {
          child.kill('SIGKILL');
        }
      }
      if (keepTmp) return;
      try {
        rmSync(dir, { recursive: true, force: true });
      } catch {
        /* best effort */
      }
    },
  };
  return handle;
}

// ---------------------------------------------------------------------------
// Scan orchestration
// ---------------------------------------------------------------------------

export async function listReadLibraries(client) {
  const res = await client.get('/api/v1/read/libraries');
  if (!res.ok) throw new Error(`read/libraries failed: HTTP ${res.status} ${truncate(res.text, 160)}`);
  return res.json || [];
}

/** Trigger one scan per selected library; returns [{library, scan_id, triggered_at}]. */
export async function triggerScans(client, { libraries, selectedNames, log }) {
  const chosen = libraries.filter((lib) => !selectedNames.length || selectedNames.includes(lib.name));
  const triggered = [];
  for (const lib of chosen) {
    const res = await client.post('/api/v1/admin/scan', { library_id: lib.id });
    if (!res.ok) throw new Error(`scan trigger failed for ${lib.name}: HTTP ${res.status} ${truncate(res.text, 200)}`);
    triggered.push({ library: lib.name, library_id: lib.id, scan_id: res.json?.scan_id || null, triggered_at: Date.now() });
    log.info(`scan triggered: ${lib.name} (${res.json?.scan_id})`);
  }
  return triggered;
}

/**
 * Poll /admin/scans until every triggered scan reaches a terminal state.
 * Records a coarse timeline + per-library final ScanProgressDto.
 */
export async function waitForScans(client, triggered, { timeoutMs, log, label = 'scan' }) {
  const started = Date.now();
  const timeline = [];
  const final = {};
  let lastLog = 0;
  for (;;) {
    const res = await client.get('/api/v1/admin/scans');
    const scans = res.ok && Array.isArray(res.json) ? res.json : [];
    const byId = new Map(scans.map((s) => [s.scan_id, s]));
    const snapshot = { t_ms: Date.now() - started, states: {} };
    let allDone = true;
    for (const item of triggered) {
      const s = byId.get(item.scan_id);
      if (!s) {
        allDone = false;
        snapshot.states[item.library] = { phase: 'missing' };
        continue;
      }
      snapshot.states[item.library] = {
        phase: s.phase,
        files_total: s.files_total,
        files_done: s.files_done,
        items_created: s.items_created,
        errors: s.errors,
      };
      if (!s.done) allDone = false;
      else final[item.library] = s;
    }
    const now = Date.now();
    if (now - started - lastLog >= 5000 || allDone) {
      lastLog = now - started;
      const parts = Object.entries(snapshot.states).map(([name, st]) => `${name}:${st.phase}${st.files_total ? ` ${st.files_done ?? 0}/${st.files_total}` : ''}`);
      log.info(`[${label} +${Math.round((now - started) / 1000)}s] ${parts.join(' · ')}`);
      timeline.push(snapshot);
    }
    if (allDone) return { timed_out: false, wall_ms: Date.now() - started, timeline, final };
    if (Date.now() - started >= timeoutMs) {
      log.warn(`[${label}] timeout after ${timeoutMs}ms; partial state recorded`);
      return { timed_out: true, wall_ms: Date.now() - started, timeline, final, partial: scans.filter((s) => triggered.some((t) => t.scan_id === s.scan_id)) };
    }
    await sleep(1500);
  }
}

// ---------------------------------------------------------------------------
// Read-only guard (`find <literature> -xdev -newer <marker>`)
// ---------------------------------------------------------------------------

export function createGuardMarker(outputDir) {
  const marker = join(outputDir, 'readonly-guard.marker');
  writeFileSync(marker, `vundabar literature metadata audit read-only guard marker\ncreated: ${new Date().toISOString()}\n`);
  return { marker, created_at: new Date().toISOString(), mtime: statSync(marker).mtime.toISOString() };
}

export async function checkReadOnlyGuard({ literatureDir, marker, log, phase }) {
  const r = await execCapture('find', [literatureDir, '-xdev', '-newer', marker, '-print'], { timeoutMs: 180000 });
  const lines = r.stdout.split(/\r?\n/).filter(Boolean);
  const result = {
    phase,
    checked_at: new Date().toISOString(),
    command: `find ${literatureDir} -xdev -newer ${marker} -print`,
    status: r.status,
    error: r.error || (r.status !== 0 ? r.stderr.trim().slice(0, 300) : null),
    newer_count: lines.length,
    newer: lines.slice(0, 50),
  };
  if (lines.length === 0 && !result.error) log.info(`read-only guard (${phase}): clean — no file/dir newer than marker`);
  else log.warn(`read-only guard (${phase}): ${lines.length} newer path(s)${result.error ? `; error=${result.error}` : ''}`);
  return result;
}

// ---------------------------------------------------------------------------
// Read-only SQLite snapshot (node:sqlite)
// ---------------------------------------------------------------------------

const castBig = (col) => `CAST(${col} AS TEXT) AS ${col}`;

export function readDbSnapshot({ dataDir, log }) {
  const dbPath = join(dataDir, 'library.db');
  const snap = {
    generated_at: new Date().toISOString(),
    db_path: dbPath,
    ok: false,
    error: null,
    counts: {},
    works: [],
    authors: {},
    tags: {},
    series: [],
    queue: [],
    sizes: {},
  };
  if (!existsSync(dbPath)) {
    snap.error = `library.db not found at ${dbPath}`;
    return snap;
  }
  try {
    for (const [name, file] of [
      ['library.db', 'library.db'],
      ['library.db-wal', 'library.db-wal'],
      ['media.db', 'media.db'],
      ['media.db-wal', 'media.db-wal'],
    ]) {
      const p = join(dataDir, file);
      snap.sizes[name] = existsSync(p) ? statSync(p).size : 0;
    }
    const db = new DatabaseSync(dbPath, { readOnly: true });
    try {
      const tables = ['read_works', 'read_series', 'read_authors', 'read_tags', 'read_work_tags', 'read_work_authors', 'read_chapters', 'metadata_review_queue'];
      for (const table of tables) {
        try {
          snap.counts[table] = db.prepare(`SELECT COUNT(*) AS c FROM ${table}`).get().c;
        } catch (error) {
          snap.counts[table] = null;
          snap.error = snap.error || `${table}: ${error.message}`;
        }
      }
      const workRows = db
        .prepare(
          `SELECT id, library_id, series_id, kind, format, title, sort_title, author, year, overview, language,
                  page_count, chapter_count, word_count, palette_seed, cover_rel, fs_path,
                  ${castBig('fs_size')}, ${castBig('fs_mtime_ns')}, source, external_id, metadata_json, added_at, updated_at
           FROM read_works ORDER BY id`,
        )
        .all();
      for (const row of workRows) {
        const work = { ...row };
        if (work.fs_mtime_ns !== null && work.fs_mtime_ns !== undefined) work.fs_mtime_ns = String(work.fs_mtime_ns);
        work.metadata = null;
        work.metadata_parse_error = null;
        if (work.metadata_json) {
          try {
            work.metadata = JSON.parse(work.metadata_json);
          } catch (error) {
            work.metadata_parse_error = String(error.message || error);
          }
        }
        snap.works.push(work);
      }
      try {
        for (const row of db
          .prepare(
            `SELECT wa.work_id AS work_id, a.name AS name FROM read_work_authors wa JOIN read_authors a ON a.id = wa.author_id ORDER BY wa.work_id, a.id`,
          )
          .all()) {
          (snap.authors[row.work_id] ||= []).push(row.name);
        }
      } catch (error) {
        snap.error = snap.error || `authors: ${error.message}`;
      }
      try {
        for (const row of db
          .prepare(`SELECT wt.work_id AS work_id, t.name AS name FROM read_work_tags wt JOIN read_tags t ON t.id = wt.tag_id ORDER BY wt.work_id, t.id`)
          .all()) {
          (snap.tags[row.work_id] ||= []).push(row.name);
        }
      } catch (error) {
        snap.error = snap.error || `tags: ${error.message}`;
      }
      snap.series = db.prepare('SELECT id, library_id, title, sort_title, year, overview, palette_seed, added_at, updated_at FROM read_series ORDER BY id').all();
      try {
        snap.queue = db
          .prepare('SELECT id, work_id, provider, provider_id, candidate_json, status, created_at, reviewed_at FROM metadata_review_queue ORDER BY id')
          .all()
          .map((row) => ({ ...row, candidate: safeParse(row.candidate_json) }));
      } catch (error) {
        snap.error = snap.error || `queue: ${error.message}`;
      }
      snap.ok = true;
    } finally {
      db.close();
    }
  } catch (error) {
    snap.error = String(error.message || error);
    log.warn(`DB snapshot failed: ${snap.error}`);
  }
  return snap;
}

function safeParse(raw) {
  try {
    return JSON.parse(raw);
  } catch {
    return null;
  }
}

// ---------------------------------------------------------------------------
// Server log + activity parsing
// ---------------------------------------------------------------------------

/**
 * Incrementally read a server log from a byte offset; returns provider
 * failures + warning/error lines seen since the offset. Used to attribute
 * per-query provider failures when the API response lacks per-provider info.
 */
export async function readLogSince(logPath, offset) {
  let text = '';
  let size = 0;
  try {
    const st = statSync(logPath);
    size = st.size;
    if (size <= offset) return { offset: size, failures: [], lines: [] };
    const { open } = await import('node:fs/promises');
    const fh = await open(logPath, 'r');
    try {
      const len = Math.min(size - offset, 1024 * 1024);
      const buf = Buffer.allocUnsafe(len);
      await fh.read(buf, 0, len, offset);
      text = buf.toString('utf8');
    } finally {
      await fh.close();
    }
  } catch {
    return { offset, failures: [], lines: [] };
  }
  const lines = text.split(/\r?\n/).filter(Boolean);
  const failures = [];
  for (const line of lines) {
    const m = line.match(/metadata provider search failed provider="([^"]+)" error=(.*)$/);
    if (m) failures.push({ provider: m[1], error: m[2].trim() });
  }
  return { offset: size, failures, lines };
}

export function summarizeServerLog(logPath) {
  const summary = {
    path: logPath,
    exists: false,
    lines_total: 0,
    warn_count: 0,
    error_count: 0,
    provider_failures: [],
    provider_failure_counts: {},
    slow_statements: 0,
    cover_messages: [],
    scan_messages: [],
    warnings: [],
    errors: [],
  };
  if (!logPath || !existsSync(logPath)) return summary;
  summary.exists = true;
  const text = readFileSync(logPath, 'utf8');
  const lines = text.split(/\r?\n/).filter(Boolean);
  summary.lines_total = lines.length;
  const providerCounts = {};
  for (const line of lines) {
    const isWarn = /\bWARN\b/.test(line);
    const isError = /\bERROR\b/.test(line);
    if (isWarn) summary.warn_count += 1;
    if (isError) summary.error_count += 1;
    if (!isWarn && !isError) continue;
    const clean = line.replace(/^.*?\b(WARN|ERROR)\b\s*/, '$1 ');
    const prov = line.match(/metadata provider search failed provider="([^"]+)" error=(.*)$/);
    if (prov) {
      const key = `${prov[1]}: ${prov[2].trim().replace(/\d+/g, 'N')}`;
      providerCounts[prov[1]] = providerCounts[prov[1]] || {};
      providerCounts[prov[1]][key] = (providerCounts[prov[1]][key] || 0) + 1;
      summary.provider_failures.push({ provider: prov[1], error: prov[2].trim() });
      if (summary.warnings.length < 60 && !summary.warnings.includes(clean)) summary.warnings.push(truncate(clean, 260));
      continue;
    }
    if (/slow statement/.test(line)) {
      summary.slow_statements += 1;
      continue;
    }
    if (/cover/i.test(line)) {
      if (summary.cover_messages.length < 20) summary.cover_messages.push(truncate(clean, 260));
    }
    if (/scan|unreadable|failed to process|extract/i.test(line)) {
      if (summary.scan_messages.length < 30) summary.scan_messages.push(truncate(clean, 260));
    }
    if (isError) {
      if (summary.errors.length < 30) summary.errors.push(truncate(clean, 260));
    } else if (summary.warnings.length < 60 && !summary.warnings.includes(clean)) {
      summary.warnings.push(truncate(clean, 260));
    }
  }
  summary.provider_failure_counts = providerCounts;
  return summary;
}

export { writeJson };
