// Vundabar visual audit — server lifecycle (binary discovery, build, spawn,
// temp env.yaml, health wait, teardown). Zero dependencies.
//
// Build policy:
//   * explicit `--server-bin` / `$VUNDABAR_SERVER_BIN` → use as-is (missing → SKIP).
//   * `./result/bin/vundabar-server` → use as-is (nix build output).
//   * `server/target/{release,debug}/vundabar-server` → use when fresh; rebuild
//     with `cargo build --manifest-path server/Cargo.toml -p vundabar-server`
//     when missing, stale relative to web/ + server sources, or `--build`.
//   * WASM is rebuilt first when its package is missing/stale so the embedded
//     bundle is current. Missing cargo/browser toolchain → AuditSkip (exit 2);
//     a failing compile → AuditFail (exit 1).

import { spawn } from 'node:child_process';
import { closeSync, createWriteStream, existsSync, mkdirSync, openSync, readFileSync, readdirSync, rmSync, statSync, unlinkSync, writeFileSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { join } from 'node:path';
import {
  AuditFail,
  AuditSkip,
  ROOT,
  findCommand,
  freePort,
  runCommand,
  sleep,
  waitFor,
} from './audit-common.mjs';

const SERVER_ENV_KEYS = [
  'VUNDABAR_BIND_ADDR',
  'VUNDABAR_DATA_DIR',
  'VUNDABAR_CACHE_DIR',
  'VUNDABAR_TRANSCODE_DIR',
  'VUNDABAR_FSYNC_INTERVAL_SECS',
  'VUNDABAR_SECURE_COOKIES',
  'VUNDABAR_ALLOW_PRIVATE_PROVIDER_ENDPOINTS',
  'VUNDABAR_IMPERATIVE_LIBRARIES',
  'VUNDABAR_AO3_BASE_URL',
  'VUNDABAR_AO3_RATE_LIMIT_RPM',
];

function walkFiles(dir, out = []) {
  let entries;
  try {
    entries = readdirSync(dir, { withFileTypes: true });
  } catch {
    return out;
  }
  for (const entry of entries) {
    if (entry.name === '.gitkeep' || entry.name === 'target' || entry.name === 'node_modules') continue;
    const full = join(dir, entry.name);
    if (entry.isDirectory()) walkFiles(full, out);
    else out.push(full);
  }
  return out;
}

function newestMtime(paths) {
  let newest = 0;
  for (const item of paths) {
    let stat;
    try {
      stat = statSync(item);
    } catch {
      continue;
    }
    if (stat.isDirectory()) {
      for (const file of walkFiles(item)) {
        try {
          const m = statSync(file).mtimeMs;
          if (m > newest) newest = m;
        } catch {
          /* ignore vanished file */
        }
      }
    } else {
      newest = Math.max(newest, stat.mtimeMs);
    }
  }
  return newest;
}

function sourceNewestMtime() {
  const serverDir = join(ROOT, 'server');
  const paths = [
    join(ROOT, 'web'),
    join(serverDir, 'crates', 'vundabar-server', 'src'),
    join(serverDir, 'crates', 'vundabar-server', 'build.rs'),
    join(serverDir, 'crates', 'vundabar-server', 'Cargo.toml'),
    join(serverDir, 'migrations_library'),
    join(serverDir, 'migrations_media'),
    join(serverDir, 'Cargo.toml'),
    join(serverDir, 'Cargo.lock'),
  ];
  try {
    for (const entry of readdirSync(join(serverDir, 'crates'), { withFileTypes: true })) {
      if (!entry.isDirectory()) continue;
      const crateDir = join(serverDir, 'crates', entry.name);
      paths.push(join(crateDir, 'src'));
      paths.push(join(crateDir, 'Cargo.toml'));
    }
  } catch {
    /* ignore */
  }
  return newestMtime(paths);
}

function wasmPkgPaths() {
  const dir = join(ROOT, 'server', 'crates', 'vundabar-wasm', 'pkg');
  return {
    dir,
    js: join(dir, 'vundabar_wasm.js'),
    wasm: join(dir, 'vundabar_wasm_bg.wasm'),
    manifest: join(dir, 'manifest.json'),
  };
}

function wasmStale() {
  const pkg = wasmPkgPaths();
  if (!existsSync(pkg.js) || !existsSync(pkg.wasm)) return { stale: true, reason: 'package missing' };
  const pkgMtime = oldestMtime([pkg.js, pkg.wasm]);
  const srcMtime = newestMtime([
    join(ROOT, 'server', 'crates', 'vundabar-wasm', 'src'),
    join(ROOT, 'server', 'crates', 'vundabar-wasm', 'Cargo.toml'),
    join(ROOT, 'server', 'crates', 'vundabar-theme', 'src'),
    join(ROOT, 'server', 'crates', 'vundabar-types', 'src'),
  ]);
  if (srcMtime > pkgMtime) return { stale: true, reason: 'WASM sources newer than package' };
  return { stale: false, reason: '' };
}

function oldestMtime(paths) {
  let oldest = Number.POSITIVE_INFINITY;
  for (const p of paths) {
    try {
      oldest = Math.min(oldest, statSync(p).mtimeMs);
    } catch {
      return 0;
    }
  }
  return Number.isFinite(oldest) ? oldest : 0;
}

function buildEnv() {
  const env = { ...process.env };
  for (const key of SERVER_ENV_KEYS) delete env[key];
  return env;
}

function logTail(text, lines = 30) {
  const parts = String(text || '').trim().split('\n');
  return parts.slice(-lines).join('\n');
}

/** Build the WASM package if missing/stale. */
export function ensureWasm({ log, config }) {
  const state = wasmStale();
  if (!state.stale) {
    log?.debug('WASM package is fresh');
    return;
  }
  log?.info(`building WASM (${state.reason}) via scripts/build-wasm.sh …`);
  if (!findCommand('bash')) throw new AuditSkip('bash not found on PATH; cannot run scripts/build-wasm.sh');
  for (const tool of ['cargo', 'wasm-bindgen', 'wasm-opt']) {
    if (!findCommand(tool)) {
      throw new AuditSkip(`${tool} not found on PATH; cannot build vundabar-wasm (run inside nix develop)`);
    }
  }
  if (!findCommand('wasm-ld') && !findCommand('lld')) {
    throw new AuditSkip('wasm-ld/lld not found on PATH; cannot link vundabar-wasm (run inside nix develop)');
  }
  const result = runCommand('bash', ['scripts/build-wasm.sh'], {
    cwd: ROOT,
    env: process.env,
    timeoutMs: config.server.wasmBuildTimeoutMs,
    label: 'wasm build',
  });
  if (result.status !== 0) {
    throw new AuditFail(
      `WASM build failed (exit ${result.status ?? result.signal}):\n${logTail(result.output, 24)}`,
    );
  }
  log?.info(`WASM built in ${Math.round(result.durationMs / 1000)}s`);
}

/** Build vundabar-server (debug) via cargo. Missing cargo → SKIP; compile error → FAIL. */
export function buildServer({ log, config }) {
  if (!findCommand('cargo')) {
    throw new AuditSkip('cargo not found on PATH; cannot build vundabar-server (run inside nix develop)');
  }
  ensureWasm({ log, config });
  log?.info('building vundabar-server (cargo build -p vundabar-server) …');
  const env = { ...process.env };
  const result = runCommand(
    'cargo',
    ['build', '--manifest-path', 'server/Cargo.toml', '-p', 'vundabar-server'],
    { cwd: ROOT, env, timeoutMs: config.server.buildTimeoutMs, label: 'cargo build' },
  );
  if (result.status !== 0) {
    throw new AuditFail(
      `cargo build -p vundabar-server failed (exit ${result.status ?? result.signal}):\n${logTail(result.output, 30)}`,
    );
  }
  const binary = join(ROOT, 'server', 'target', 'debug', 'vundabar-server');
  if (!existsSync(binary)) {
    throw new AuditFail(`cargo build succeeded but ${binary} is missing`);
  }
  log?.info(`server built in ${Math.round(result.durationMs / 1000)}s`);
  return binary;
}

/** Resolve (and possibly build) the server binary. */
export function resolveServerBinary(opts, { log, config }) {
  const explicit = opts.serverBin || process.env.VUNDABAR_SERVER_BIN || '';
  if (explicit) {
    const resolved = explicit.startsWith('/') ? explicit : join(process.cwd(), explicit);
    if (!existsSync(resolved)) {
      throw new AuditSkip(`server binary not found: ${resolved} (--server-bin / VUNDABAR_SERVER_BIN)`);
    }
    log?.info(`using explicit server binary: ${resolved}`);
    return resolved;
  }
  const resultBin = join(ROOT, 'result', 'bin', 'vundabar-server');
  if (existsSync(resultBin) && !opts.build) {
    log?.info(`using packaged server binary: result/bin/vundabar-server`);
    return resultBin;
  }
  const candidates = [
    join(ROOT, 'server', 'target', 'release', 'vundabar-server'),
    join(ROOT, 'server', 'target', 'debug', 'vundabar-server'),
  ].filter((p) => existsSync(p));
  const srcMtime = sourceNewestMtime();
  let newest = null;
  for (const candidate of candidates) {
    if (!newest || statSync(candidate).mtimeMs > statSync(newest).mtimeMs) newest = candidate;
  }
  let stale = !newest;
  let reason = newest ? '' : 'no server binary found';
  if (newest) {
    const wasm = wasmStale();
    if (statSync(newest).mtimeMs < srcMtime) {
      stale = true;
      reason = 'binary older than web/ or server sources';
    } else if (wasm.stale) {
      stale = true;
      reason = `WASM ${wasm.reason}`;
    }
  }
  if (opts.build) {
    stale = true;
    reason = '--build requested';
  }
  if (!stale && newest) {
    log?.info(`using fresh server binary: ${newest.replace(`${ROOT}/`, '')}`);
    return newest;
  }
  log?.info(`rebuilding server (${reason})`);
  return buildServer({ log, config });
}

function yamlString(value) {
  return JSON.stringify(String(value));
}

function buildEnvYaml({ tmpDir, port, config }) {
  const watchRoot = join(ROOT, 'tests', 'fixtures', 'watch-library');
  const mangaRoot = join(ROOT, 'tests', 'fixtures', 'read-library', 'manga');
  const novelsRoot = join(ROOT, 'tests', 'fixtures', 'read-library', 'novels');
  for (const dir of [watchRoot, mangaRoot, novelsRoot]) {
    if (!existsSync(dir)) throw new AuditFail(`fixture directory missing: ${dir}`);
  }
  const dataDir = join(tmpDir, 'data');
  const cacheDir = join(tmpDir, 'cache');
  const transcodeDir = join(tmpDir, 'transcode');
  for (const dir of [dataDir, cacheDir, transcodeDir]) mkdirSync(dir, { recursive: true });
  const yaml = [
    'server:',
    `  bind_addr: "127.0.0.1:${port}"`,
    'storage:',
    `  data_dir: ${yamlString(dataDir)}`,
    `  cache_dir: ${yamlString(cacheDir)}`,
    `  transcode_dir: ${yamlString(transcodeDir)}`,
    '  fsync_interval_secs: 20',
    'security:',
    '  secure_cookies: false',
    '  allow_private_provider_endpoints: true',
    'search_index_budget_mib: 64',
    'hw_transcode: none',
    'imperative_libraries: true',
    'declarative_libraries:',
    '  - name: "Watch Fixtures"',
    '    space: watch',
    '    kind: series',
    `    root_path: ${yamlString(watchRoot)}`,
    '    options: {}',
    '  - name: "Manga Fixtures"',
    '    space: read',
    '    kind: manga',
    `    root_path: ${yamlString(mangaRoot)}`,
    '    options: {}',
    '  - name: "Novel Fixtures"',
    '    space: read',
    '    kind: novels',
    `    root_path: ${yamlString(novelsRoot)}`,
    '    options: {}',
    '',
  ].join('\n');
  const envPath = join(tmpDir, 'env.yaml');
  writeFileSync(envPath, yaml, { mode: 0o600 });
  return { envPath, dataDir, cacheDir, transcodeDir };
}

/**
 * Spawn vundabar-server against the fixtures inside a per-run temp directory
 * (unique to this process, so concurrent audits never share server state).
 * Logs go to `runDir/server.log`.
 */
export async function startFixtureServer({ binary, runDir, log, config }) {
  const port = await freePort();
  const tmpDir = join(runDir, 'server-state');
  mkdirSync(tmpDir, { recursive: true });
  const { envPath } = buildEnvYaml({ tmpDir, port, config });
  const logPath = join(runDir, 'server.log');
  const logStream = createWriteStream(logPath, { flags: 'w' });
  const env = buildEnv();
  env.VUNDABAR_CONFIG = envPath;
  env.RUST_LOG = env.RUST_LOG || 'warn';
  const proc = spawn(binary, [], { cwd: ROOT, env, stdio: ['ignore', 'pipe', 'pipe'] });
  const ring = [];
  const capture = (chunk) => {
    logStream.write(chunk);
    for (const line of String(chunk).split('\n')) {
      if (line.trim()) ring.push(line);
    }
    if (ring.length > 80) ring.splice(0, ring.length - 80);
  };
  proc.stdout.on('data', capture);
  proc.stderr.on('data', capture);
  let exited = false;
  proc.on('exit', (code, signal) => {
    exited = true;
    logStream.write(`\n[audit] server exited code=${code} signal=${signal}\n`);
  });
  const baseUrl = `http://127.0.0.1:${port}`;
  let stopRequested = false;
  const stop = async () => {
    if (stopRequested) return;
    stopRequested = true;
    if (exited || proc.exitCode !== null) {
      logStream.end();
      return;
    }
    proc.kill('SIGTERM');
    for (let i = 0; i < 40 && !exited && proc.exitCode === null; i += 1) await sleep(100);
    if (!exited && proc.exitCode === null) proc.kill('SIGKILL');
    await sleep(100);
    logStream.end();
  };
  try {
    await waitFor(
      async () => {
        if (exited || proc.exitCode !== null) {
          const tail = logTail(ring.join('\n'), 30);
          throw new AuditFail(`vundabar-server exited during startup:\n${tail}`);
        }
        try {
          const response = await fetch(`${baseUrl}/api/v1/health`, { signal: AbortSignal.timeout(1500) });
          if (!response.ok) return false;
          const body = await response.json();
          return body && body.status === 'ok' ? body : false;
        } catch {
          return false;
        }
      },
      { timeoutMs: config.server.healthTimeoutMs, intervalMs: 150, label: 'server /api/v1/health' },
    );
  } catch (error) {
    await stop();
    if (error instanceof AuditFail) throw error;
    throw new AuditFail(`${error.message}\nserver log tail:\n${logTail(ring.join('\n'), 30)}`);
  }
  log?.info(`server ready at ${baseUrl} (pid ${proc.pid}, log ${logPath})`);
  return {
    baseUrl,
    port,
    binary,
    tmpDir,
    logPath,
    proc,
    logTail: () => logTail(ring.join('\n'), 30),
    stop,
  };
}

/** Resolve artifact dir (repo-relative default or explicit override). */
export function artifactPaths(config, override = '') {
  const artifactDir = override ? (override.startsWith('/') ? override : join(process.cwd(), override)) : join(ROOT, config.artifactDir || '.nix-state/visual-audit');
  mkdirSync(artifactDir, { recursive: true });
  return {
    artifactDir,
    summaryPath: join(artifactDir, 'summary.json'),
    lockPath: join(artifactDir, '.lock'),
  };
}

/**
 * Exclusive lock so concurrent audits do not clean/overwrite each other's
 * artifacts. A live lock holder makes this run SKIP with a clear message
 * (use --artifact-dir for a parallel run); stale locks are reclaimed.
 */
export function acquireArtifactLock(artifactDir) {
  const lockPath = join(artifactDir, '.lock');
  for (let attempt = 0; attempt < 2; attempt += 1) {
    try {
      const fd = openSync(lockPath, 'wx');
      writeFileSync(fd, `${process.pid}\n`);
      closeSync(fd);
      return {
        lockPath,
        release() {
          try {
            unlinkSync(lockPath);
          } catch {
            /* already gone */
          }
        },
      };
    } catch (error) {
      if (error.code !== 'EEXIST') return { lockPath, release() {} };
      let holder = 0;
      try {
        holder = Number.parseInt(readFileSync(lockPath, 'utf8').trim(), 10) || 0;
      } catch {
        holder = 0;
      }
      let alive = false;
      if (holder > 0 && holder !== process.pid) {
        try {
          process.kill(holder, 0);
          alive = true;
        } catch {
          alive = false;
        }
      }
      if (alive) {
        throw new AuditSkip(`another visual audit is already running (pid ${holder}) on ${artifactDir}; wait for it or pass --artifact-dir`);
      }
      try {
        unlinkSync(lockPath);
      } catch {
        /* raced; retry */
      }
    }
  }
  throw new AuditSkip(`could not acquire audit lock at ${lockPath}`);
}

/** Create a unique per-run temp directory (server state, browser profile, logs). */
export function makeRunDir() {
  const dir = join(tmpdir(), `vundabar-visual-${process.pid}-${Date.now().toString(36)}`);
  mkdirSync(dir, { recursive: true });
  return dir;
}
