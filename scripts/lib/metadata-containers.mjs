// Vundabar literature metadata audit — read-only container ground truth.
//
// Independently inspects the literature directory (ZIP central directory for
// CBZ/EPUB, `unrar lb` for CBR, `mutool info` for PDF) to measure what the
// containers *declare*: ComicInfo.xml fields, EPUB OPF metadata (incl.
// calibre:series / belongs-to-collection / subjects / publisher), PDF /Info,
// CBR entry listings. Nothing here writes to the literature directory; files
// are opened read-only and only byte ranges needed for XML/OPF are read.
//
// The parsers are intentionally independent from the server's Rust parsers so
// the audit can detect gaps (declared but not extracted) as well as errors.

import { open, readdir } from 'node:fs/promises';
import { join } from 'node:path';
import { execCapture, mapLimit, round } from './metadata-common.mjs';

const RASTER_EXT = new Set(['jpg', 'jpeg', 'png', 'webp', 'gif', 'avif', 'bmp']);
const MEDIA_EXT = new Set(['cbz', 'cbr', 'cb7', 'pdf', 'djvu', 'epub', 'fb2', 'mobi', 'html', 'txt', 'docx', 'rtf']);

export function extOf(path) {
  const base = String(path).split('/').pop() || '';
  const dot = base.lastIndexOf('.');
  return dot > 0 ? base.slice(dot + 1).toLowerCase() : '';
}

// ---------------------------------------------------------------------------
// Minimal read-only ZIP reader (central directory + one entry extraction).
// Node's zlib handles deflate; stored entries are sliced directly. Avoids
// reading whole CBZ/EPUB archives over sshfs just to inspect metadata.
// ---------------------------------------------------------------------------

const SIG_EOCD = 0x06054b50;
const SIG_CENTRAL = 0x02014b50;
const SIG_LOCAL = 0x04034b50;

class ZipReader {
  constructor(fh, size) {
    this.fh = fh;
    this.size = size;
    this.entries = [];
  }

  async readRange(offset, length) {
    const buffer = Buffer.allocUnsafe(length);
    let read = 0;
    while (read < length) {
      const { bytesRead } = await this.fh.read(buffer, read, length - read, offset + read);
      if (bytesRead <= 0) break;
      read += bytesRead;
    }
    return read === length ? buffer : buffer.subarray(0, read);
  }

  async open() {
    const tailLen = Math.min(this.size, 65557 + 22);
    const tail = await this.readRange(this.size - tailLen, tailLen);
    let eocd = -1;
    for (let i = tail.length - 22; i >= 0; i -= 1) {
      if (tail.readUInt32LE(i) === SIG_EOCD) {
        eocd = i;
        break;
      }
    }
    if (eocd < 0) throw new Error('ZIP end-of-central-directory record not found');
    const entriesTotal = tail.readUInt16LE(eocd + 10);
    const cdSize = tail.readUInt32LE(eocd + 12);
    const cdOffset = tail.readUInt32LE(eocd + 16);
    if (entriesTotal === 0xffff || cdSize === 0xffffffff || cdOffset === 0xffffffff) {
      throw new Error('ZIP64 archives are not supported by the audit reader');
    }
    const cd = await this.readRange(cdOffset, cdSize);
    let p = 0;
    for (let index = 0; index < entriesTotal; index += 1) {
      if (p + 46 > cd.length || cd.readUInt32LE(p) !== SIG_CENTRAL) break;
      const flags = cd.readUInt16LE(p + 8);
      const method = cd.readUInt16LE(p + 10);
      const compSize = cd.readUInt32LE(p + 20);
      const uncompSize = cd.readUInt32LE(p + 24);
      const nameLen = cd.readUInt16LE(p + 28);
      const extraLen = cd.readUInt16LE(p + 30);
      const commentLen = cd.readUInt16LE(p + 32);
      const localOffset = cd.readUInt32LE(p + 42);
      const name = cd.subarray(p + 46, p + 46 + nameLen).toString(flags & 0x800 ? 'utf8' : 'utf8');
      this.entries.push({ name, method, compSize, uncompSize, localOffset });
      p += 46 + nameLen + extraLen + commentLen;
    }
    return this;
  }

  find(predicate) {
    return this.entries.find((entry) => predicate(entry.name));
  }

  async extract(entry, { maxBytes = 16 * 1024 * 1024 } = {}) {
    if (!entry) throw new Error('entry not found');
    if (entry.uncompSize > maxBytes) throw new Error(`entry too large: ${entry.uncompSize} bytes`);
    const header = await this.readRange(entry.localOffset, 30);
    if (header.length < 30 || header.readUInt32LE(0) !== SIG_LOCAL) throw new Error('bad ZIP local header');
    const nameLen = header.readUInt16LE(26);
    const extraLen = header.readUInt16LE(28);
    const dataOffset = entry.localOffset + 30 + nameLen + extraLen;
    const data = await this.readRange(dataOffset, entry.compSize);
    if (entry.method === 0) return data;
    if (entry.method === 8) {
      const { inflateRawSync } = await import('node:zlib');
      return inflateRawSync(data, { maxOutputLength: maxBytes });
    }
    throw new Error(`unsupported ZIP compression method ${entry.method}`);
  }
}

async function withZip(path, fn) {
  const { stat } = await import('node:fs/promises');
  const st = await stat(path);
  const fh = await open(path, 'r');
  try {
    const zip = await new ZipReader(fh, st.size).open();
    return await fn(zip);
  } finally {
    await fh.close();
  }
}

// ---------------------------------------------------------------------------
// XML / OPF / ComicInfo parsing
// ---------------------------------------------------------------------------

export function decodeXml(text) {
  return String(text ?? '')
    .replace(/<!\[CDATA\[([\s\S]*?)\]\]>/g, '$1')
    .replace(/&#x([0-9a-fA-F]+);/g, (_, hex) => String.fromCodePoint(Number.parseInt(hex, 16)))
    .replace(/&#(\d+);/g, (_, dec) => String.fromCodePoint(Number.parseInt(dec, 10)))
    .replace(/&lt;/g, '<')
    .replace(/&gt;/g, '>')
    .replace(/&quot;/g, '"')
    .replace(/&apos;/g, "'")
    .replace(/&nbsp;/g, ' ')
    .replace(/&amp;/g, '&');
}

function cleanText(raw) {
  return decodeXml(String(raw ?? '').replace(/<[^>]+>/g, ' '))
    .replace(/\s+/g, ' ')
    .trim();
}

/** Parse ComicInfo.xml into a field map (first value per element; ignores <Pages>). */
export function parseComicInfo(xml) {
  let body = String(xml ?? '');
  // Strip the outer <ComicInfo> wrapper so nested elements are matched
  // individually; `<Pages>` children are skipped by the simple-tag regex.
  body = body.replace(/^[\s\S]*?<ComicInfo[^>]*>/i, '').replace(/<\/ComicInfo>[\s\S]*$/i, '');
  const fields = {};
  const re = /<([A-Za-z][A-Za-z0-9_]*)(?:\s[^>]*)?>([^<]*)<\/\1>/g;
  let m;
  while ((m = re.exec(body)) !== null) {
    const name = m[1];
    if (name === 'ComicInfo' || name === 'Pages' || name === 'Page') continue;
    const value = cleanText(m[2]);
    if (value && fields[name] === undefined) fields[name] = value;
  }
  return fields;
}

function attr(tag, name) {
  const m = tag.match(new RegExp(`\\b${name.replace(/[.*+?^${}()|[\]\\]/g, '\\$&')}\\s*=\\s*"([^"]*)"`, 'i'));
  return m ? decodeXml(m[1]).trim() : '';
}

/** Parse an EPUB OPF package document (DC elements + collection/series metas). */
export function parseOpf(opfXml) {
  const xml = String(opfXml ?? '');
  const dc = (tag) => {
    const out = [];
    const re = new RegExp(`<dc:${tag}\\b[^>]*>([\\s\\S]*?)</dc:${tag}>`, 'gi');
    let m;
    while ((m = re.exec(xml)) !== null) {
      const value = cleanText(m[1]);
      if (value) out.push(value);
    }
    return out;
  };
  const metas = { name: {}, property: {} };
  const metaRe = /<meta\b([^>]*?)(?:\/>|>([\s\S]*?)<\/meta>)/gi;
  let m;
  while ((m = metaRe.exec(xml)) !== null) {
    const attrs = m[1] || '';
    const content = cleanText(m[2] || '');
    const name = attr(attrs, 'name');
    const property = attr(attrs, 'property');
    const value = attr(attrs, 'content') || content;
    if (!value) continue;
    if (name) (metas.name[name] ||= []).push(value);
    if (property) (metas.property[property] ||= []).push(value);
  }
  const first = (key, prop = false) => {
    const list = (prop ? metas.property[key] : metas.name[key]) || [];
    return list[0] ?? null;
  };
  const belongs = [...(metas.property['belongs-to-collection'] || []), ...(metas.name['belongs-to-collection'] || [])];
  const groupPos = [...(metas.property['group-position'] || []), ...(metas.name['group-position'] || [])];
  return {
    title: dc('title')[0] ?? null,
    creators: dc('creator'),
    language: dc('language')[0] ?? null,
    date: dc('date')[0] ?? null,
    publisher: dc('publisher')[0] ?? null,
    description: dc('description')[0] ?? null,
    subjects: dc('subject'),
    calibre_series: first('calibre:series'),
    calibre_series_index: first('calibre:series_index'),
    belongs_to_collection: belongs,
    group_position: groupPos,
    calibre_title_sort: first('calibre:title_sort'),
    series_declared: first('calibre:series') || belongs[0] || null,
    series_index_declared: first('calibre:series_index') || groupPos[0] || null,
  };
}

export function parsePdfInfo(stdout) {
  const info = {};
  for (const key of ['Title', 'Author', 'Subject', 'Keywords', 'Creator', 'Producer', 'CreationDate', 'ModDate']) {
    const m = stdout.match(new RegExp(`^\\s*${key}:\\s*(.*)$`, 'm'));
    if (m && m[1].trim()) info[key.toLowerCase()] = m[1].trim();
  }
  const pages = stdout.match(/Pages:\s*(\d+)/);
  return { pages: pages ? Number.parseInt(pages[1], 10) : null, info };
}

// ---------------------------------------------------------------------------
// Container inspection per file
// ---------------------------------------------------------------------------

async function inspectCbz(path) {
  return withZip(path, async (zip) => {
    const comic = zip.find((name) => name.split('/').pop().toLowerCase() === 'comicinfo.xml');
    const comicinfo = comic ? parseComicInfo(await zip.extract(comic).then((b) => b.toString('utf8'))) : null;
    const page_images = zip.entries.filter((entry) => {
      const base = entry.name.split('/').pop();
      if (!base || base.startsWith('.') || entry.name.startsWith('__MACOSX/')) return false;
      return RASTER_EXT.has(extOf(base));
    }).length;
    return { kind: 'cbz', ok: true, entry_count: zip.entries.length, page_images, has_comicinfo: Boolean(comic), comicinfo: comicinfo || {} };
  });
}

async function inspectEpub(path) {
  return withZip(path, async (zip) => {
    let opfPath = null;
    const container = zip.find((name) => name === 'META-INF/container.xml');
    if (container) {
      const xml = (await zip.extract(container)).toString('utf8');
      const m = xml.match(/full-path\s*=\s*"([^"]+)"/);
      if (m) opfPath = m[1];
    }
    if (!opfPath) {
      const fallback = zip.find((name) => name.toLowerCase().endsWith('.opf'));
      opfPath = fallback ? fallback.name : null;
    }
    if (!opfPath) throw new Error('EPUB has no OPF package document');
    const opfEntry = zip.find((name) => name === opfPath) || zip.find((name) => name.toLowerCase().endsWith('.opf'));
    if (!opfEntry) throw new Error(`OPF entry missing: ${opfPath}`);
    const opf = parseOpf((await zip.extract(opfEntry)).toString('utf8'));
    const has_cover_decl = Boolean(zip.find((name) => /cover/i.test(name.split('/').pop() || '')));
    return { kind: 'epub', ok: true, opf_path: opfEntry.name, entry_count: zip.entries.length, has_cover_decl, opf };
  });
}

async function inspectPdf(path) {
  const result = await execCapture('mutool', ['info', path], { timeoutMs: 90000 });
  if (result.error) return { kind: 'pdf', ok: false, error: `mutool missing: ${result.error}` };
  if (result.status !== 0) return { kind: 'pdf', ok: false, error: `mutool exit ${result.status}: ${(result.stderr || '').trim().slice(0, 160)}` };
  const parsed = parsePdfInfo(result.stdout);
  return { kind: 'pdf', ok: parsed.pages !== null, pages: parsed.pages, info: parsed.info, error: parsed.pages === null ? 'unparseable mutool info' : null };
}

async function inspectCbr(path) {
  const list = await execCapture('unrar', ['lb', '--', path], { timeoutMs: 90000 });
  if (list.error) return { kind: 'cbr', ok: false, error: `unrar missing: ${list.error}` };
  if (list.status !== 0) return { kind: 'cbr', ok: false, error: `unrar exit ${list.status}: ${(list.stderr || '').trim().slice(0, 160)}` };
  const names = list.stdout.split(/\r?\n/).map((s) => s.trim()).filter(Boolean);
  const imageExt = new Set(['jpg', 'jpeg', 'png', 'webp', 'gif', 'avif', 'bmp']);
  const page_images = names.filter((name) => {
    const base = name.split('/').pop();
    return base && !base.startsWith('.') && imageExt.has(extOf(base));
  }).length;
  const comicName = names.find((name) => name.split('/').pop().toLowerCase() === 'comicinfo.xml');
  let comicinfo = null;
  if (comicName) {
    const extract = await execCapture('unrar', ['p', '-inul', '--', path, comicName], { timeoutMs: 90000 });
    if (extract.status === 0) comicinfo = parseComicInfo(extract.stdout);
  }
  return { kind: 'cbr', ok: true, entry_count: names.length, page_images, has_comicinfo: Boolean(comicName), comicinfo: comicinfo || {} };
}

async function inspectFile(absPath, ext) {
  try {
    if (ext === 'cbz') return await inspectCbz(absPath);
    if (ext === 'epub') return await inspectEpub(absPath);
    if (ext === 'pdf') return await inspectPdf(absPath);
    if (ext === 'cbr') return await inspectCbr(absPath);
    return { kind: ext, ok: true, note: 'not inspected (no declared-metadata parser)' };
  } catch (error) {
    return { kind: ext, ok: false, error: String(error.message || error).slice(0, 200) };
  }
}

// ---------------------------------------------------------------------------
// Filesystem inventory + ground-truth walk (read-only)
// ---------------------------------------------------------------------------

async function walk(root, rel = '', out = []) {
  let entries;
  try {
    entries = await readdir(join(root, rel), { withFileTypes: true });
  } catch (error) {
    out.push({ rel: rel || '.', error: String(error.message || error) });
    return out;
  }
  for (const entry of entries) {
    const childRel = rel ? `${rel}/${entry.name}` : entry.name;
    if (entry.isDirectory()) await walk(root, childRel, out);
    else if (entry.isFile()) out.push({ rel: childRel });
  }
  return out;
}

function fileRole(rel) {
  const base = rel.split('/').pop() || '';
  const ext = extOf(base);
  if (MEDIA_EXT.has(ext)) return { role: 'media', ext };
  if (RASTER_EXT.has(ext)) return { role: 'raster', ext };
  if (ext === 'sh' || ext === 'py') return { role: 'script', ext };
  if (ext === 'sqlite3' || ext === 'db') return { role: 'database', ext };
  if (/^core\.\d+$/.test(base)) return { role: 'core_dump', ext: '' };
  return { role: 'other', ext };
}

function seriesFor(rootRel, rel, library) {
  const inner = rel.startsWith(`${rootRel}/`) ? rel.slice(rootRel.length + 1) : rel;
  const parts = inner.split('/');
  if (parts.length < 2) return null;
  return parts[0];
}

/**
 * Inventory the literature directory and inspect every media container under
 * the selected library roots. Returns { inventory, groundtruth }.
 */
export async function collectGroundtruth({ literatureDir, libraries, log, skipInspect = false }) {
  const started = Date.now();
  const allFiles = await walk(literatureDir);
  const fileErrors = allFiles.filter((f) => f.error).map((f) => ({ rel: f.rel, error: f.error }));
  const entries = allFiles.filter((f) => f.rel && f.rel !== '.');
  const topLevel = {};
  const byExt = {};
  const nonMedia = [];
  for (const { rel } of entries) {
    const top = rel.includes('/') ? rel.split('/')[0] : '(root)';
    topLevel[top] = (topLevel[top] || 0) + 1;
    const info = fileRole(rel);
    byExt[info.ext || '(none)'] = (byExt[info.ext || '(none)'] || 0) + 1;
    if (info.role !== 'media') nonMedia.push({ rel, role: info.role, ext: info.ext });
  }
  const outOfRoot = nonMedia.filter((f) => /^mangas\/thumbnails\//.test(f.rel) || /^mangas\/mangas\/\.archive\.sqlite3$/.test(f.rel));
  const nonMediaSummary = {};
  for (const item of nonMedia) {
    const key = `${item.role}${item.ext ? `:${item.ext}` : ''}`;
    nonMediaSummary[key] = (nonMediaSummary[key] || 0) + 1;
  }

  const libraryByRoot = new Map(libraries.map((lib) => [lib.root.replace(/\/+$/, ''), lib]));
  const perLibrary = {};
  const mediaFiles = [];
  for (const lib of libraries) {
    const prefix = `${lib.root.replace(/\/+$/, '')}/`;
    const inRoot = entries.filter(({ rel }) => rel.startsWith(prefix));
    const extCounts = {};
    const libNonMedia = [];
    for (const { rel } of inRoot) {
      const info = fileRole(rel);
      if (info.role === 'media') {
        const series = seriesFor(lib.root, rel, lib);
        mediaFiles.push({ library: lib.name, root: lib.root, rel, abs: join(literatureDir, rel), ext: info.ext, series, stem: rel.split('/').pop().replace(/\.[A-Za-z0-9]{1,5}$/, '') });
      } else {
        libNonMedia.push({ rel, role: info.role, ext: info.ext });
      }
      extCounts[info.ext || '(none)'] = (extCounts[info.ext || '(none)'] || 0) + 1;
    }
    perLibrary[lib.name] = {
      root: lib.root,
      files_total: inRoot.length,
      media_files: mediaFiles.filter((f) => f.library === lib.name).length,
      by_ext: extCounts,
      non_media: libNonMedia,
    };
  }
  // Files under the literature root that are not inside any configured root.
  const outsideRoots = entries
    .filter(({ rel }) => !libraries.some((lib) => rel.startsWith(`${lib.root.replace(/\/+$/, '')}/`)))
    .map(({ rel }) => ({ rel, ...fileRole(rel) }));

  const inventory = {
    generated_at: new Date().toISOString(),
    literature_dir: literatureDir,
    files_total: entries.length,
    media_files: mediaFiles.length,
    non_media_files: nonMedia.length,
    top_level: topLevel,
    by_ext: byExt,
    non_media_summary: nonMediaSummary,
    outside_configured_roots: outsideRoots,
    per_library: perLibrary,
    walk_errors: fileErrors,
  };

  log.info(`inventory: ${entries.length} files total, ${mediaFiles.length} media, ${nonMedia.length} non-media (${(Date.now() - started) / 1000}s)`);

  if (skipInspect) {
    return { inventory, groundtruth: null, mediaFiles };
  }

  log.info(`inspecting container metadata for ${mediaFiles.length} media files (read-only, concurrency 6)…`);
  let done = 0;
  const inspected = await mapLimit(mediaFiles, 6, async (file) => {
    const container = await inspectFile(file.abs, file.ext);
    done += 1;
    if (done % 100 === 0) log.debug(`groundtruth ${done}/${mediaFiles.length}`);
    return { ...file, container };
  });
  const withSeries = inspected.filter((f) => f.series);
  const containerAgg = {};
  for (const file of inspected) {
    const key = file.ext;
    const agg = (containerAgg[key] ||= {
      total: 0,
      ok: 0,
      failed: 0,
      errors: [],
      has_comicinfo: 0,
      comicinfo_fields: {},
      page_images: 0,
      pages_known: 0,
      pdf_info_any: 0,
      pdf_info_title: 0,
      pdf_info_author: 0,
      opf: { title: 0, creators: 0, language: 0, date: 0, publisher: 0, description: 0, subjects: 0, calibre_series: 0, calibre_series_index: 0, belongs_to_collection: 0, group_position: 0, series_declared: 0, series_index_declared: 0 },
    });
    agg.total += 1;
    const c = file.container || {};
    if (!c.ok) {
      agg.failed += 1;
      if (agg.errors.length < 8) agg.errors.push({ rel: file.rel, error: c.error || 'unknown' });
      continue;
    }
    agg.ok += 1;
    if (c.has_comicinfo) {
      agg.has_comicinfo += 1;
      for (const field of Object.keys(c.comicinfo || {})) agg.comicinfo_fields[field] = (agg.comicinfo_fields[field] || 0) + 1;
    }
    if (typeof c.page_images === 'number') {
      agg.page_images += c.page_images;
      agg.pages_known += 1;
    }
    if (c.kind === 'pdf' && c.pages !== null) {
      agg.pages_known += 1;
      if (c.info && Object.keys(c.info).length) agg.pdf_info_any += 1;
      if (c.info && c.info.title) agg.pdf_info_title += 1;
      if (c.info && c.info.author) agg.pdf_info_author += 1;
    }
    if (c.kind === 'epub' && c.opf) {
      for (const key2 of Object.keys(agg.opf)) {
        const v = c.opf[key2];
        if (Array.isArray(v) ? v.length > 0 : Boolean(v)) agg.opf[key2] += 1;
      }
    }
  }

  // Per-library declared-metadata rollup (denominators = media files in root).
  const declaredByLibrary = {};
  for (const lib of libraries) {
    const files = inspected.filter((f) => f.library === lib.name);
    const count = (pred) => files.filter(pred).length;
    declaredByLibrary[lib.name] = {
      files: files.length,
      by_format: files.reduce((acc, f) => {
        acc[f.ext] = (acc[f.ext] || 0) + 1;
        return acc;
      }, {}),
      comicinfo: count((f) => f.container?.has_comicinfo),
      title_declared: count((f) => f.container?.comicinfo?.Title || f.container?.opf?.title || f.container?.info?.title || f.container?.pdf?.title),
      author_declared: count((f) => f.container?.comicinfo?.Writer || (f.container?.opf?.creators || []).length || f.container?.info?.author),
      series_declared: count((f) => f.container?.comicinfo?.Series || f.container?.opf?.series_declared),
      tags_declared: count((f) => f.container?.comicinfo?.Genre || f.container?.comicinfo?.Tags || (f.container?.opf?.subjects || []).length),
      language_declared: count((f) => f.container?.comicinfo?.Language || f.container?.comicinfo?.LanguageISO || f.container?.opf?.language),
      year_declared: count((f) => f.container?.comicinfo?.Year || f.container?.opf?.date),
      overview_declared: count((f) => f.container?.comicinfo?.Summary || f.container?.opf?.description),
      publisher_declared: count((f) => f.container?.comicinfo?.Publisher || f.container?.opf?.publisher),
      epub_series_declared: count((f) => f.ext === 'epub' && f.container?.opf?.series_declared),
      epub_calibre_series: count((f) => f.ext === 'epub' && f.container?.opf?.calibre_series),
      epub_collection: count((f) => f.ext === 'epub' && (f.container?.opf?.belongs_to_collection || []).length > 0),
      pdf_series_declared: 0,
    };
  }

  // Per-series declared rollup (series folder / filename derived).
  const seriesAgg = {};
  for (const file of withSeries) {
    const key = `${file.library} :: ${file.series}`;
    const agg = (seriesAgg[key] ||= { library: file.library, series: file.series, files: 0, formats: {}, with_comicinfo: 0, with_series_declared: 0, declared_series_values: {}, declared_year: {} });
    agg.files += 1;
    agg.formats[file.ext] = (agg.formats[file.ext] || 0) + 1;
    if (file.container?.has_comicinfo) agg.with_comicinfo += 1;
    if (file.container?.comicinfo?.Series) {
      agg.with_series_declared += 1;
      const v = file.container.comicinfo.Series;
      agg.declared_series_values[v] = (agg.declared_series_values[v] || 0) + 1;
    }
    if (file.container?.opf?.series_declared) {
      agg.with_series_declared += 1;
      const v = file.container.opf.series_declared;
      agg.declared_series_values[v] = (agg.declared_series_values[v] || 0) + 1;
    }
    if (file.container?.comicinfo?.Year) {
      const y = file.container.comicinfo.Year;
      agg.declared_year[y] = (agg.declared_year[y] || 0) + 1;
    }
  }

  const groundtruth = {
    generated_at: new Date().toISOString(),
    duration_s: round((Date.now() - started) / 1000, 1),
    inspected_files: inspected.length,
    failed_inspections: inspected.filter((f) => !f.container?.ok).length,
    containers: containerAgg,
    declared_by_library: declaredByLibrary,
    series: seriesAgg,
    files: inspected.map((f) => ({
      library: f.library,
      rel: f.rel,
      abs: f.abs,
      ext: f.ext,
      series: f.series,
      stem: f.stem,
      container: f.container,
    })),
  };
  log.info(`container ground truth done in ${groundtruth.duration_s}s (failed ${groundtruth.failed_inspections})`);
  return { inventory, groundtruth, mediaFiles };
}
