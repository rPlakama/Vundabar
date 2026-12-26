// Vundabar Web Shell — shared search-query helpers for the Read and Watch
// search views (`web/js/spaces/read/search.js`, `web/js/spaces/watch/search.js`).
//
// Mirrors the server's `parse_query` directive rules: `@tag` / `@Library`
// includes, `!@tag` / `!@Library` excludes and double-quoted multi-word names
// (`@"science fiction"`, `!@"Watch A"`). An unclosed quote consumes the rest
// of the query. `formatTagToken` renders the matching chip/matched-tag label
// (quoting multi-word names so the label round-trips through the parser), and
// `stripTagToken` removes one chip's directive from the raw input while
// preserving free text, other directives and the original quoting.

/**
 * Collapse whitespace runs and trim a raw search input.
 * @param {unknown} raw
 * @returns {string}
 */
export function normalizeQuery(raw) {
  return String(raw === null || raw === undefined ? '' : raw)
    .replace(/\s+/g, ' ')
    .trim();
}

/**
 * Quote a tag/library name for a directive when it contains whitespace.
 * @param {unknown} tag
 * @returns {string}
 */
export function quoteTag(tag) {
  const value = String(tag === null || tag === undefined ? '' : tag).trim();
  return /\s/.test(value) ? `"${value}"` : value;
}

/**
 * Render a directive label such as `@tag`, `@"multi word"`, `!@tag` or
 * `!@"multi word"` (used for chips, matched tags and result summaries).
 * @param {unknown} tag
 * @param {boolean} [exclude]
 * @returns {string}
 */
export function formatTagToken(tag, exclude = false) {
  return `${exclude ? '!' : ''}@${quoteTag(tag)}`;
}

/**
 * Remove one tag directive from a raw query, mirroring the server parser:
 * `@tag`, `!@tag`, `@"multi word"` and `!@"multi word"` are directives; the
 * matching directive token is dropped while free text and other directives are
 * preserved verbatim. The include/exclude flag must match so removing an
 * include never drops the same tag written as an exclude. Duplicate directives
 * of the same kind are all removed; non-matching tokens stay in place.
 * @param {unknown} rawQuery
 * @param {unknown} tag directive value from the server response
 * @param {boolean} [exclude]
 * @returns {string}
 */
export function stripTagToken(rawQuery, tag, exclude = false) {
  const text = String(rawQuery === null || rawQuery === undefined ? '' : rawQuery);
  const wantTag = String(tag === null || tag === undefined ? '' : tag)
    .trim()
    .toLowerCase();
  const wantExclude = Boolean(exclude);
  const kept = [];
  let index = 0;
  while (index < text.length) {
    while (index < text.length && /\s/.test(text[index])) index += 1;
    if (index >= text.length) break;
    const start = index;
    let isTag = false;
    let isExclude = false;
    if (text[index] === '!' && text[index + 1] === '@') {
      isTag = true;
      isExclude = true;
      index += 2;
    } else if (text[index] === '@') {
      isTag = true;
      index += 1;
    }
    if (isTag) {
      let quoted = false;
      let value = '';
      while (index < text.length) {
        const ch = text[index];
        if (ch === '"') {
          quoted = !quoted;
          index += 1;
          continue;
        }
        if (!quoted && /\s/.test(ch)) break;
        value += ch;
        index += 1;
      }
      if (value.trim().toLowerCase() === wantTag && isExclude === wantExclude) continue;
      kept.push(text.slice(start, index));
      continue;
    }
    let quoted = false;
    while (index < text.length) {
      const ch = text[index];
      if (!quoted && /\s/.test(ch)) break;
      if (ch === '"') quoted = !quoted;
      index += 1;
    }
    kept.push(text.slice(start, index));
  }
  return kept.join(' ').trim();
}
