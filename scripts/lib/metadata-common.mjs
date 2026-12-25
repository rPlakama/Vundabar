// Vundabar literature metadata audit — shared primitives (CLI parsing, JSON IO,
// natural ordering / title-noise heuristics, small process helpers).
//
// Zero npm dependencies: Node 24 built-ins only. Reuses `audit-common.mjs`
// (sleep/freePort/waitFor/runCommand/HttpClient/ROOT/formatMs/truncate) so the
// audit shares one HTTP + process helper implementation with the QA audit.

import { spawn } from 'node:child_process';
import { mkdirSync, readFileSync, writeFileSync } from 'node:fs';
import { dirname, join } from 'node:path';
import { ROOT, formatMs, sha256Hex, sleep, truncate } from './audit-common.mjs';

export { ROOT, formatMs, sha256Hex, sleep, truncate };

export const DEFAULT_LITERATURE_DIR = '/home/rplakama/Projects/litelature-dir';
export const DEFAULT_OUTPUT_DIR = join(ROOT, '.nix-state', 'literature-audit');
export const PROVIDER_IDS = ['anilist', 'mangadex', 'mangaupdates', 'ranobedb', 'openlibrary', 'hardcover'];
export const ACCEPT_THRESHOLD = 0.78;
export const AMBIGUITY_MARGIN = 0.08;

/** Default library mapping (env.yaml declarative libraries + audit metadata). */
export const LIBRARIES = [
  { name: 'Mangas', space: 'read', kind: 'manga', root: 'mangas/mangas', role: 'manga' },
  { name: 'Novels', space: 'read', kind: 'novels', root: 'novels', role: 'novel' },
  { name: 'Books', space: 'read', kind: 'books', root: 'books/local', role: 'book' },
  { name: 'Doujinshi', space: 'read', kind: 'manga', root: 'doujishin', role: 'manga' },
  { name: 'Articles', space: 'read', kind: 'books', root: 'articles/HQSE', role: 'book' },
];

const USAGE = `Usage: node scripts/metadata-audit.mjs [options]

Read-only metadata audit of a Vundabar Read library against the mounted
literature directory. Scans, collects coverage, inspects container metadata
(ComicInfo / EPUB OPF / PDF Info / CBR listing), runs Identify samples and the
apply/review-queue flow, and writes JSON + a markdown summary under --output-dir.
The audit NEVER writes inside --literature-dir (read-only guard markers).

Options:
  --base-url URL         Audit an already-running local server (admin/password123
                         must work or already be authenticated). Skips spawn.
  --server-bin PATH      Spawn this vundabar-server binary on a free port with a
                         throwaway data dir (run inside \`nix develop\` so mutool
                         and unrar are on PATH).
  --data-dir DIR         Override the server data dir (only with --base-url).
  --server-log FILE      Server stderr log to scan for warnings/errors (with
                         --base-url; default: <output-dir>/server.err).
  --guard-marker FILE    Use a marker created before the scan (attach mode);
                         skip the before-scan guard and only verify after the
                         audit phases (for baseline runs whose scan was
                         triggered manually).
  --output-dir DIR       Artifact directory (default .nix-state/literature-audit).
  --literature-dir DIR   Mounted literature root (default
                         /home/rplakama/Projects/litelature-dir).
  --run-label NAME       Label stored in summary.json (e.g. baseline, final).
  --compare DIR          Baseline artifact dir whose summary.json is used for
                         the baseline→final comparison table.
  --sample N             Identify sample count cap (default: all curated samples, 33).
  --skip-identify        Skip Identify search + apply/review-queue phases.
  --skip-apply           Skip only the apply/approve/reject phase.
  --skip-review          Skip the auto-match / locks / review-alias / rescan phase.
  --skip-groundtruth     Skip container ground-truth inspection (ComicInfo/OPF/PDF).
  --skip-reader          Skip reader availability probes.
  --skip-catalog         Skip catalog/detail collection (not useful with scan).
  --only-libraries LIST  Comma-separated library names to scan/audit.
  --scan-timeout-ms N    Scan wait timeout (default 2400000 = 40 min).
  --report-only          Rebuild summary.json/summary.md from existing artifacts
                         (no server needed; merges manual-judgments.json).
  --preserve-check       Small throwaway-server check of external metadata /
                         external cover / field-lock preservation across a real
                         re-extract rescan (use with --server-bin; default
                         library Doujinshi; writes preserve-check.json).
  --addendum-check       post-final addendum: copy the 88 The Bugle Call CBZ and
                         the one GED 100.epub into throwaway roots, scan with
                         --server-bin, verify cNNN order + GED AniList fallback;
                         writes bugle-postfix/ ged-postfix/ addendum.json.
  --port N               Fixed bind port when spawning (default: free port).
  --keep-server          Leave a spawned server running after the audit.
  --keep-tmp             Keep the spawned server's temp dir (data/cache/logs).
  --verbose              Verbose progress logging.
  -h, --help             Show this help.

Exit codes: 0 audit completed (all phases; findings are data, not failures) ·
            1 audit error (setup/collection failed) · 2 usage error.
`;

export function parseAuditArgs(argv) {
  const opts = {
    baseUrl: '',
    serverBin: '',
    dataDir: '',
    serverLog: '',
    guardMarker: '',
    outputDir: DEFAULT_OUTPUT_DIR,
    compare: '',
    literatureDir: DEFAULT_LITERATURE_DIR,
    runLabel: '',
    sample: 0,
    skipIdentify: false,
    skipApply: false,
    skipReview: false,
    skipGroundtruth: false,
    skipReader: false,
    skipCatalog: false,
    onlyLibraries: [],
    scanTimeoutMs: 2400000,
    reportOnly: false,
    preserveCheck: false,
    addendumCheck: false,
    port: 0,
    keepServer: false,
    keepTmp: false,
    verbose: false,
    help: false,
  };
  const need = (i, flag) => {
    if (i + 1 >= argv.length) throw new UsageError(`${flag} needs a value`);
    return argv[i + 1];
  };
  for (let i = 0; i < argv.length; i += 1) {
    const arg = argv[i];
    const eq = arg.indexOf('=');
    const flag = eq > 0 ? arg.slice(0, eq) : arg;
    const inline = eq > 0 ? arg.slice(eq + 1) : undefined;
    const value = (name) => {
      if (inline !== undefined) return inline;
      const v = need(i, name);
      i += 1;
      return v;
    };
    switch (flag) {
      case '--base-url':
        opts.baseUrl = value(flag).replace(/\/+$/, '');
        break;
      case '--server-bin':
        opts.serverBin = value(flag);
        break;
      case '--data-dir':
        opts.dataDir = value(flag);
        break;
      case '--server-log':
        opts.serverLog = value(flag);
        break;
      case '--guard-marker':
        opts.guardMarker = value(flag);
        break;
      case '--output-dir':
        opts.outputDir = value(flag);
        break;
      case '--literature-dir':
        opts.literatureDir = value(flag).replace(/\/+$/, '');
        break;
      case '--run-label':
        opts.runLabel = value(flag);
        break;
      case '--compare':
        opts.compare = value(flag);
        break;
      case '--sample':
        opts.sample = Number.parseInt(value(flag), 10) || 0;
        break;
      case '--skip-identify':
        opts.skipIdentify = true;
        break;
      case '--skip-apply':
        opts.skipApply = true;
        break;
      case '--skip-review':
        opts.skipReview = true;
        break;
      case '--skip-groundtruth':
        opts.skipGroundtruth = true;
        break;
      case '--skip-reader':
        opts.skipReader = true;
        break;
      case '--skip-catalog':
        opts.skipCatalog = true;
        break;
      case '--only-libraries':
        opts.onlyLibraries = value(flag)
          .split(',')
          .map((s) => s.trim())
          .filter(Boolean);
        break;
      case '--scan-timeout-ms':
        opts.scanTimeoutMs = Number.parseInt(value(flag), 10) || opts.scanTimeoutMs;
        break;
      case '--report-only':
        opts.reportOnly = true;
        break;
      case '--preserve-check':
        opts.preserveCheck = true;
        break;
      case '--addendum-check':
        opts.addendumCheck = true;
        break;
      case '--port':
        opts.port = Number.parseInt(value(flag), 10) || 0;
        break;
      case '--keep-server':
        opts.keepServer = true;
        break;
      case '--keep-tmp':
        opts.keepTmp = true;
        break;
      case '--verbose':
        opts.verbose = true;
        break;
      case '-h':
      case '--help':
        opts.help = true;
        break;
      default:
        throw new UsageError(`unknown argument: ${arg} (try --help)`);
    }
  }
  return opts;
}

export class UsageError extends Error {
  constructor(message) {
    super(message);
    this.name = 'UsageError';
    this.exitCode = 2;
  }
}

export { USAGE };

/** Minimal stderr/stdout logger with elapsed seconds. */
export function createAuditLog(verbose) {
  const started = Date.now();
  const stamp = () => `${((Date.now() - started) / 1000).toFixed(1)}s`;
  const emit = (level, args) => {
    const line = `[audit ${stamp()}] ${level ? `${level} ` : ''}${args.join(' ')}`;
    if (level === 'ERROR' || level === 'WARN') console.error(line);
    else console.log(line);
  };
  return {
    verbose,
    info: (...a) => emit('', a),
    step: (...a) => emit('', [`\n== `, ...a]),
    warn: (...a) => emit('WARN', a),
    error: (...a) => emit('ERROR', a),
    debug: (...a) => {
      if (verbose) emit('DEBUG', a);
    },
  };
}

export function ensureDir(dir) {
  mkdirSync(dir, { recursive: true });
}

export function readJson(path, fallback = undefined) {
  try {
    return JSON.parse(readFileSync(path, 'utf8'));
  } catch (error) {
    if (fallback !== undefined) return fallback;
    throw error;
  }
}

export function writeJson(path, value) {
  ensureDir(dirname(path));
  writeFileSync(path, `${JSON.stringify(value, null, 2)}\n`);
}

export function writeText(path, text) {
  ensureDir(dirname(path));
  writeFileSync(path, text);
}

/** Run a command asynchronously, capturing stdout/stderr (utf8). */
export function execCapture(command, args, { timeoutMs = 120000, env = process.env } = {}) {
  return new Promise((resolve) => {
    const started = Date.now();
    let stdout = '';
    let stderr = '';
    let settled = false;
    const child = spawn(command, args, { env, stdio: ['ignore', 'pipe', 'pipe'] });
    const timer = setTimeout(() => {
      if (!settled) child.kill('SIGKILL');
    }, timeoutMs);
    child.stdout.on('data', (chunk) => {
      stdout += chunk;
      if (stdout.length > 8 * 1024 * 1024) stdout = stdout.slice(-8 * 1024 * 1024);
    });
    child.stderr.on('data', (chunk) => {
      stderr += chunk;
      if (stderr.length > 8 * 1024 * 1024) stderr = stderr.slice(-8 * 1024 * 1024);
    });
    const finish = (result) => {
      if (settled) return;
      settled = true;
      clearTimeout(timer);
      resolve({
        command: [command, ...args].join(' '),
        stdout,
        stderr,
        status: result.status,
        signal: result.signal,
        error: result.error ? String(result.error.message || result.error) : null,
        timedOut: Boolean(result.timedOut),
        durationMs: Date.now() - started,
      });
    };
    child.on('error', (error) => finish({ status: null, signal: null, error: { message: error.message }, timedOut: false }));
    child.on('close', (status, signal) => finish({ status, signal, error: null, timedOut: false }));
    child.on('exit', () => {
      /* close follows */
    });
  });
}

/** Map with bounded concurrency, preserving input order. */
export async function mapLimit(items, limit, fn) {
  const results = new Array(items.length);
  let next = 0;
  const workers = Array.from({ length: Math.max(1, Math.min(limit, items.length)) }, async () => {
    for (;;) {
      const index = next;
      next += 1;
      if (index >= items.length) return;
      results[index] = await fn(items[index], index);
    }
  });
  await Promise.all(workers);
  return results;
}

// ---------------------------------------------------------------------------
// Natural ordering (mirrors the intent of read/series_order.rs, independent
// implementation used only to check the server's order, never to feed it).
// ---------------------------------------------------------------------------

function tokenize(text) {
  const tokens = [];
  const chars = [...String(text ?? '')];
  let i = 0;
  while (i < chars.length) {
    const c = chars[i];
    if (/[0-9]/.test(c)) {
      const start = i;
      while (i < chars.length && /[0-9]/.test(chars[i])) i += 1;
      let frac = '';
      if (i + 1 < chars.length && chars[i] === '.' && /[0-9]/.test(chars[i + 1])) {
        i += 1;
        const fstart = i;
        while (i < chars.length && /[0-9]/.test(chars[i])) i += 1;
        frac = chars.slice(fstart, i).join('').replace(/0+$/, '');
      }
      tokens.push({ t: 'num', int: chars.slice(start, i).join('').replace(/^0+/, '') || '0', frac });
    } else if (/[\p{L}\p{N}]/u.test(c)) {
      const start = i;
      while (i < chars.length && /[\p{L}\p{N}]/u.test(chars[i]) && !/[0-9]/.test(chars[i])) i += 1;
      tokens.push({ t: 'text', v: chars.slice(start, i).join('').toLowerCase() });
    } else {
      i += 1;
    }
  }
  return tokens;
}

function compareNumTokens(a, b) {
  if (a.int.length !== b.int.length) return a.int.length - b.int.length;
  if (a.int !== b.int) return a.int < b.int ? -1 : 1;
  if (a.frac !== b.frac) return a.frac < b.frac ? -1 : 1;
  return 0;
}

/** Natural comparison of two titles/filenames (numbers compare numerically). */
export function naturalCmp(a, b) {
  const ta = tokenize(a);
  const tb = tokenize(b);
  const n = Math.min(ta.length, tb.length);
  for (let i = 0; i < n; i += 1) {
    const x = ta[i];
    const y = tb[i];
    if (x.t !== y.t) return x.t === 'num' ? -1 : 1;
    const diff = x.t === 'num' ? compareNumTokens(x, y) : x.v < y.v ? -1 : x.v > y.v ? 1 : 0;
    if (diff !== 0) return diff;
  }
  return ta.length - tb.length;
}

const EXTRA_RE = /\b(extras?|bonus|omake|side[ -]?stor(?:y|ies)|special|one[ -]?shot|pilot|prologue|epilogue|interlude|afterword|appendix)\b/i;
const VOLUME_RE = /\b(?:vol(?:ume)?\.?|v)\s*0*(\d+(?:\.\d+)?)/i;
const CHAPTER_RE = /\b(?:chapter|chap\.?|ch\.?|cap[ií]tulo|cap\.?)\s*0*(\d+(?:\.\d+)?)/i;
const C_PREFIX_RE = /\bc(\d{2,})(?:\.(\d+))?(?::|\s|$)/i;

/**
 * Independent order-marker parser for a work title or filename stem.
 * Returns { kind: 'volume'|'chapter'|'number'|null, value, extra, raw }.
 * Used only to sanity-check the server's natural ordering.
 */
export function orderMarker(title, fsPath = '') {
  const base = String(fsPath || '').split('/').pop() || '';
  const stem = base.replace(/\.[A-Za-z0-9]{1,5}$/, '');
  const candidates = [String(title || ''), stem].filter(Boolean);
  for (const text of candidates) {
    const extra = EXTRA_RE.test(text);
    let m = text.match(CHAPTER_RE);
    if (m) return { kind: 'chapter', value: Number(m[1]), extra, raw: m[0] };
    m = text.match(VOLUME_RE);
    if (m) return { kind: 'volume', value: Number(m[1]), extra, raw: m[0] };
    m = text.match(C_PREFIX_RE);
    if (m) return { kind: 'chapter', value: Number(m[1] + (m[2] ? `.${m[2]}` : '')), extra, raw: m[0] };
  }
  // Standalone number: "The Boxer 001 (2020) ..." or "100.epub" / "1.epub".
  for (const text of candidates) {
    const stripped = text.replace(/\([^)]*\)|\[[^\]]*\]|\{[^}]*\}/g, ' ');
    const m = stripped.match(/(?:^|\s)(\d{1,4}(?:\.\d+)?)(?:\s|$)/);
    if (m) return { kind: 'number', value: Number(m[1]), extra: EXTRA_RE.test(text), raw: m[0].trim() };
  }
  return { kind: null, value: null, extra: EXTRA_RE.test(candidates[0] || ''), raw: '' };
}

/**
 * Heuristics for "suspicious" titles: raw filename stems, release tags,
 * nhentai ids, volume/chapter markers left in the display title, etc.
 * Returns a list of reason codes (empty = looks clean).
 */
export function titleNoise(title) {
  const t = String(title ?? '').trim();
  const reasons = [];
  if (!t) return ['empty'];
  if (/^nhentai-\d+/i.test(t)) reasons.push('nhentai_id');
  if (/\[Caps?\.?\s*\d/i.test(t) || /\[Caps\b/i.test(t)) reasons.push('caps_range');
  if (/\[[^\]]*(?:English|Digital|Scan|Translation|Traduzido|PT-BR|Web Novel|ShadowCam|LuCaZ|Yamete|Hennojin|Decensored|Uncensored|Color|Colorized|Completed|Ongoing)[^\]]*\]/i.test(t)) {
    reasons.push('release_tags');
  }
  if (/[\[{]/.test(t)) reasons.push('brackets');
  if (/\b(?:Digital|Scanlation|Scanlator|Web Novel Edition|ShadowCam|LuCaZ|Hennojin|YameteOnii-sama)\b/i.test(t)) reasons.push('release_words');
  if (/^c\d{2,}[:.]/i.test(t)) reasons.push('chapter_prefix');
  if (/\b(?:Chapter|Ch\.?|Cap[ií]tulo|Cap\.?)\s*0*\d+\b/i.test(t)) reasons.push('chapter_marker_in_title');
  if (/\b(?:Vol(?:ume)?\.?|v)\s*0*\d+\b/.test(t)) reasons.push('volume_marker_in_title');
  if (/^[0-9]+(?:\.[0-9]+)?$/.test(t)) reasons.push('numeric_only_title');
  if (/^unofficial_/i.test(t)) reasons.push('unofficial_prefix');
  if (/_/.test(t)) reasons.push('underscore');
  if (t.length > 110) reasons.push('overlong');
  if (/\b(?:Satoru Noda|Sui Ishida|Takehiko Inoue|Yasuhiro Nightow|Rifujin na Magonote|Yen Press|Kobo)\b/.test(t)) reasons.push('author_or_publisher_in_title');
  return reasons;
}

/** Very small natural-similarity helper for manual/automated candidate review. */
export function normalizeLoose(text) {
  return String(text ?? '')
    .normalize('NFKD')
    .replace(/[\u0300-\u036f]/g, '')
    .toLowerCase()
    .replace(/[^a-z0-9]+/g, ' ')
    .trim();
}

export function pct(part, total) {
  if (!total) return '0.0%';
  return `${((part / total) * 100).toFixed(1)}%`;
}

export function round(value, digits = 3) {
  if (typeof value !== 'number' || !Number.isFinite(value)) return value;
  const factor = 10 ** digits;
  return Math.round(value * factor) / factor;
}

export function toInt(value) {
  const n = Number.parseInt(String(value ?? ''), 10);
  return Number.isFinite(n) ? n : null;
}

export { join };
