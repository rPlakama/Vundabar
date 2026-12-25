// Vundabar visual/WCAG audit — shared primitives (owned by qa-audit).
//
// Zero npm dependencies: only Node 24 built-ins. No external network access:
// the audit talks to the local vundabar-server and local loopback mock servers.

import { spawnSync } from 'node:child_process';
import { accessSync, constants as fsConstants, readFileSync, statSync } from 'node:fs';
import { createServer } from 'node:net';
import { dirname, join, resolve } from 'node:path';
import { fileURLToPath } from 'node:url';
import { createHash } from 'node:crypto';

const HERE = dirname(fileURLToPath(import.meta.url));
export const ROOT = resolve(HERE, '..', '..');
export const CONFIG_PATH = join(ROOT, 'tests', 'visual', 'audit.config.json');

/** Failure that maps to exit code 1 (audit ran, something is wrong). */
export class AuditFail extends Error {
  constructor(message) {
    super(message);
    this.name = 'AuditFail';
    this.exitCode = 1;
  }
}

/** Environment skip that maps to exit code 2 (no browser / toolchain at all). */
export class AuditSkip extends Error {
  constructor(message) {
    super(message);
    this.name = 'AuditSkip';
    this.exitCode = 2;
  }
}

export function loadConfig() {
  return JSON.parse(readFileSync(CONFIG_PATH, 'utf8'));
}

const USAGE = `Usage: node scripts/visual-audit.mjs [options]

Headless Chromium visual, reflow and WCAG 2.2 AA audit of the real Vundabar
server (embedded web shell + WASM) against the committed fixtures and local
loopback AO3/translation mocks.

Options:
  --base-url URL        Audit an already-running server (must be local and
                        either fresh or accept admin/password123). Skips
                        binary build/spawn; mocks + seeding still run.
  --server-bin PATH     Use an explicit vundabar-server binary (skips build).
  --build               Force a cargo build of vundabar-server before running.
  --no-screenshots      Skip PNG capture (faster iteration).
  --only-routes LIST    Comma-separated route ids (or substrings) to audit.
  --only-interactions   Run only the interaction/auth/offline phase.
  --only-groups LIST    Restrict interaction groups (e.g. reader,offline,reduced-motion).
  --no-interactions     Skip the interaction/auth/offline phase.
  --viewports LIST      Comma-separated viewport ids (e.g. 1280x800,360x800).
  --themes LIST         Comma-separated themes (dark,light).
  --workers N           Parallel browser pages for the route matrix (default 4).
  --keep-server         Leave the server + browser running on exit (debug).
  --artifact-dir DIR    Override the artifact directory (default .nix-state/visual-audit).
  --seed-only           Run auth/setup/seed against the server, print ids, exit.
  --scan-timeout-ms N   Override the scan wait timeout (default 60000).
  --verbose             Print per-check details and command output.
  --list-routes         Print the resolved route matrix and exit.
  -h, --help            Show this help.

Exit codes: 0 pass · 1 audit failures · 2 SKIP (browser or toolchain missing).
`;

export function parseArgs(argv) {
  const opts = {
    baseUrl: '',
    serverBin: '',
    build: false,
    screenshots: true,
    onlyRoutes: [],
    onlyInteractions: false,
    noInteractions: false,
    groups: [],
    viewports: [],
    themes: [],
    workers: 0,
    keepServer: false,
    artifactDir: '',
    seedOnly: false,
    scanTimeoutMs: 0,
    verbose: false,
    listRoutes: false,
    help: false,
  };
  const need = (i, flag) => {
    if (i + 1 >= argv.length) throw new AuditFail(`${flag} needs a value`);
    return argv[i + 1];
  };
  for (let i = 0; i < argv.length; i += 1) {
    const arg = argv[i];
    switch (arg) {
      case '--base-url':
        opts.baseUrl = need(i, arg).replace(/\/+$/, '');
        i += 1;
        break;
      case '--base-url=':
        opts.baseUrl = arg.slice('--base-url='.length).replace(/\/+$/, '');
        break;
      case '--server-bin':
        opts.serverBin = need(i, arg);
        i += 1;
        break;
      case '--build':
        opts.build = true;
        break;
      case '--no-screenshots':
        opts.screenshots = false;
        break;
      case '--only-routes':
        opts.onlyRoutes = need(i, arg)
          .split(',')
          .map((s) => s.trim())
          .filter(Boolean);
        i += 1;
        break;
      case '--only-interactions':
        opts.onlyInteractions = true;
        break;
      case '--only-groups':
        opts.groups = need(i, arg).split(',').map((s) => s.trim()).filter(Boolean);
        i += 1;
        break;
      case '--no-interactions':
        opts.noInteractions = true;
        break;
      case '--viewports':
        opts.viewports = need(i, arg)
          .split(',')
          .map((s) => s.trim())
          .filter(Boolean);
        i += 1;
        break;
      case '--themes':
        opts.themes = need(i, arg)
          .split(',')
          .map((s) => s.trim())
          .filter(Boolean);
        i += 1;
        break;
      case '--workers':
        opts.workers = Number.parseInt(need(i, arg), 10) || 0;
        i += 1;
        break;
      case '--keep-server':
        opts.keepServer = true;
        break;
      case '--artifact-dir':
        opts.artifactDir = need(i, arg);
        i += 1;
        break;
      case '--seed-only':
        opts.seedOnly = true;
        break;
      case '--scan-timeout-ms':
        opts.scanTimeoutMs = Number.parseInt(need(i, arg), 10) || 0;
        i += 1;
        break;
      case '--verbose':
        opts.verbose = true;
        break;
      case '--list-routes':
        opts.listRoutes = true;
        break;
      case '-h':
      case '--help':
        opts.help = true;
        break;
      default:
        if (arg.startsWith('--base-url=')) {
          opts.baseUrl = arg.slice('--base-url='.length).replace(/\/+$/, '');
        } else if (arg.startsWith('--server-bin=')) {
          opts.serverBin = arg.slice('--server-bin='.length);
        } else if (arg.startsWith('--only-routes=')) {
          opts.onlyRoutes = arg
            .slice('--only-routes='.length)
            .split(',')
            .map((s) => s.trim())
            .filter(Boolean);
        } else if (arg.startsWith('--viewports=')) {
          opts.viewports = arg
            .slice('--viewports='.length)
            .split(',')
            .map((s) => s.trim())
            .filter(Boolean);
        } else if (arg.startsWith('--themes=')) {
          opts.themes = arg
            .slice('--themes='.length)
            .split(',')
            .map((s) => s.trim())
            .filter(Boolean);
        } else if (arg.startsWith('--only-groups=')) {
          opts.groups = arg.slice('--only-groups='.length).split(',').map((s) => s.trim()).filter(Boolean);
        } else if (arg.startsWith('--artifact-dir=')) {
          opts.artifactDir = arg.slice('--artifact-dir='.length);
        } else if (arg.startsWith('--workers=')) {
          opts.workers = Number.parseInt(arg.slice('--workers='.length), 10) || 0;
        } else {
          throw new AuditFail(`unknown argument: ${arg} (try --help)`);
        }
    }
  }
  return opts;
}

export { USAGE };

export function createLog(verbose) {
  const started = Date.now();
  const stamp = () => `${((Date.now() - started) / 1000).toFixed(1)}s`;
  const emit = (prefix, args) => {
    // eslint-disable-next-line no-console
    console.log(`${prefix} ${args.join(' ')}`);
  };
  return {
    verbose,
    info: (...a) => emit(`[visual ${stamp()}]`, a),
    step: (...a) => emit(`\n[visual ${stamp()}]`, a),
    warn: (...a) => emit(`[visual ${stamp()}] WARN`, a),
    debug: (...a) => {
      if (verbose) emit(`[visual ${stamp()}]`, a);
    },
    raw: (...a) => console.log(...a),
    error: (...a) => console.error(`[visual ${stamp()}] ERROR`, ...a),
  };
}

export const sleep = (ms) => new Promise((resolveSleep) => setTimeout(resolveSleep, ms));

export function formatMs(ms) {
  if (ms < 1000) return `${Math.round(ms)}ms`;
  if (ms < 60000) return `${(ms / 1000).toFixed(1)}s`;
  return `${Math.floor(ms / 60000)}m${String(Math.round((ms % 60000) / 1000)).padStart(2, '0')}s`;
}

export function truncate(text, max = 240) {
  const value = String(text ?? '');
  return value.length > max ? `${value.slice(0, max - 1)}…` : value;
}

export function slug(value) {
  return String(value)
    .toLowerCase()
    .replace(/[^a-z0-9]+/g, '-')
    .replace(/^-+|-+$/g, '');
}

export function sha256Hex(buffer) {
  return createHash('sha256').update(buffer).digest('hex');
}

/** Find an executable on PATH (manual scan; no shell). */
export function findCommand(name) {
  if (!name) return '';
  if (name.includes('/')) {
    try {
      accessSync(name, fsConstants.X_OK);
      return name;
    } catch {
      return '';
    }
  }
  for (const dir of (process.env.PATH || '').split(':')) {
    if (!dir) continue;
    const candidate = join(dir, name);
    try {
      accessSync(candidate, fsConstants.X_OK);
      if (statSync(candidate).isFile()) return candidate;
    } catch {
      /* keep looking */
    }
  }
  return '';
}

/** Ask the OS for an unused loopback TCP port. */
export async function freePort() {
  return new Promise((resolvePort, reject) => {
    const server = createServer();
    server.unref();
    server.on('error', reject);
    server.listen(0, '127.0.0.1', () => {
      const address = server.address();
      const port = typeof address === 'object' && address ? address.port : 0;
      server.close(() => (port ? resolvePort(port) : reject(new Error('no port'))));
    });
  });
}

/**
 * Poll `probe` until it resolves truthy. `probe` may return a value, throw, or
 * resolve falsy. Rejects with a labeled timeout error.
 */
export async function waitFor(probe, { timeoutMs = 10000, intervalMs = 100, label = 'condition' } = {}) {
  const started = Date.now();
  let lastError = null;
  for (;;) {
    try {
      const value = await probe();
      if (value) return value;
    } catch (error) {
      lastError = error;
    }
    if (Date.now() - started >= timeoutMs) {
      const suffix = lastError ? ` (last error: ${truncate(lastError.message, 120)})` : '';
      throw new Error(`timed out after ${timeoutMs}ms waiting for ${label}${suffix}`);
    }
    await sleep(intervalMs);
  }
}

/** Run a command synchronously, capturing stdout/stderr and timing. */
export function runCommand(command, args, { cwd = ROOT, env = process.env, timeoutMs = 600000, label = '' } = {}) {
  const started = Date.now();
  const result = spawnSync(command, args, {
    cwd,
    env,
    timeout: timeoutMs,
    maxBuffer: 64 * 1024 * 1024,
    encoding: 'utf8',
  });
  const output = `${result.stdout || ''}${result.stderr || ''}`;
  return {
    command: [command, ...args].join(' '),
    label,
    status: result.status,
    signal: result.signal,
    error: result.error || null,
    stdout: result.stdout || '',
    stderr: result.stderr || '',
    output,
    durationMs: Date.now() - started,
  };
}

/** Parse one Set-Cookie header into `{name, value, maxAge}` (first pair only). */
export function parseSetCookie(header) {
  const parts = String(header).split(';').map((p) => p.trim());
  const first = parts.shift() || '';
  const eq = first.indexOf('=');
  if (eq <= 0) return null;
  const name = first.slice(0, eq).trim();
  const value = first.slice(eq + 1).trim();
  let maxAge = null;
  for (const part of parts) {
    const lower = part.toLowerCase();
    if (lower.startsWith('max-age=')) {
      const parsed = Number.parseInt(part.slice(8), 10);
      if (Number.isFinite(parsed)) maxAge = parsed;
    }
  }
  return { name, value, maxAge };
}

/**
 * Minimal HTTP client with a manual cookie jar + CSRF double-submit. Uses
 * global fetch; never throws on non-2xx (callers assert), only on transport
 * errors. `baseUrl` has no trailing slash.
 */
export class HttpClient {
  constructor(baseUrl, { label = 'client', cookieHeader = '', csrf = '' } = {}) {
    this.baseUrl = baseUrl.replace(/\/+$/, '');
    this.label = label;
    this.cookies = new Map();
    this.csrf = csrf || '';
    if (cookieHeader) {
      for (const pair of cookieHeader.split(';')) {
        const eq = pair.indexOf('=');
        if (eq > 0) this.cookies.set(pair.slice(0, eq).trim(), pair.slice(eq + 1).trim());
      }
    }
  }

  static fromSession(baseUrl, session, label = 'client') {
    const client = new HttpClient(baseUrl, { label, cookieHeader: session.cookieHeader, csrf: session.csrf });
    return client;
  }

  cookieHeader() {
    return [...this.cookies.entries()].map(([k, v]) => `${k}=${v}`).join('; ');
  }

  session() {
    return {
      cookieHeader: this.cookieHeader(),
      csrf: this.csrf,
      cookies: Object.fromEntries(this.cookies.entries()),
    };
  }

  setSession(session) {
    this.cookies = new Map(Object.entries(session.cookies || {}));
    this.csrf = session.csrf || '';
    return this;
  }

  async request(method, path, { body, headers = {}, timeoutMs = 30000 } = {}) {
    const url = path.startsWith('http') ? path : `${this.baseUrl}${path}`;
    const requestHeaders = { Accept: 'application/json', ...headers };
    const cookie = this.cookieHeader();
    if (cookie) requestHeaders.Cookie = cookie;
    const upper = method.toUpperCase();
    if (upper !== 'GET' && upper !== 'HEAD' && this.csrf) {
      requestHeaders['X-CSRF-Token'] = this.csrf;
    }
    let payload;
    if (body !== undefined && body !== null) {
      if (typeof body === 'string' || body instanceof Uint8Array) {
        payload = body;
      } else {
        payload = JSON.stringify(body);
        requestHeaders['Content-Type'] = requestHeaders['Content-Type'] || 'application/json';
      }
    }
    const controller = new AbortController();
    const timer = setTimeout(() => controller.abort(), timeoutMs);
    try {
      const response = await fetch(url, {
        method: upper,
        headers: requestHeaders,
        body: payload,
        redirect: 'manual',
        signal: controller.signal,
      });
      const setCookies = typeof response.headers.getSetCookie === 'function' ? response.headers.getSetCookie() : [];
      for (const header of setCookies) {
        const parsed = parseSetCookie(header);
        if (!parsed) continue;
        if (parsed.maxAge === 0 || parsed.value === '') this.cookies.delete(parsed.name);
        else this.cookies.set(parsed.name, parsed.value);
      }
      const text = await response.text();
      let json = null;
      try {
        json = text ? JSON.parse(text) : null;
      } catch {
        json = null;
      }
      if (json && typeof json === 'object') {
        if (typeof json.csrf_token === 'string' && json.csrf_token) this.csrf = json.csrf_token;
        if (json.account && json.account.username && typeof json.csrf_token !== 'string') {
          // `/me` returns csrf_token too; nothing extra needed.
        }
      }
      return { status: response.status, ok: response.ok, headers: response.headers, text, json, url };
    } finally {
      clearTimeout(timer);
    }
  }

  get(path, options = {}) {
    return this.request('GET', path, options);
  }
  post(path, body, options = {}) {
    return this.request('POST', path, { ...options, body });
  }
  put(path, body, options = {}) {
    return this.request('PUT', path, { ...options, body });
  }
  patch(path, body, options = {}) {
    return this.request('PATCH', path, { ...options, body });
  }
  del(path, body, options = {}) {
    return this.request('DELETE', path, { ...options, body });
  }
}

/** Assert a response is 2xx, throwing an informative AuditFail otherwise. */
export function expectOk(response, label, { allow = [] } = {}) {
  const okStatuses = [200, 201, 204, ...allow];
  if (okStatuses.includes(response.status)) return response;
  throw new AuditFail(`${label} failed: HTTP ${response.status} ${truncate(response.text, 300)}`);
}

/** Create a check result object. */
export function check(id, ok, detail = '', extra = {}) {
  return { id, ok: Boolean(ok), detail: ok ? detail : detail || 'failed', ...extra };
}

/** Extract a short human message from a browser error entry. */
export function errorSummary(entry) {
  const parts = [entry.source || entry.kind || 'error'];
  if (entry.url) parts.push(entry.url);
  return truncate(`${parts.join(' · ')}: ${entry.text || entry.message || ''}`, 300);
}
