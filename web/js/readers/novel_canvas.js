// Vundabar Reflowable Novel Reader — chapter DOM rendering & hardening.
//
// `#novel-content` is the ONLY place in the Read Space that writes server
// chapter HTML with `innerHTML`; the server already sanitizes chapter bodies
// (ammonia + SVG pass). As defence in depth this module then:
//   * demotes content headings by one level so the reader keeps exactly one
//     visible `<h1>` (`#reader-title`) and a clean h1 → h2 → h3 hierarchy,
//   * strips scripts/styles/forms/embeds and `on*` / `style` attributes (strict
//     CSP forbids inline styles; never let a chapter trigger CSP violations),
//   * rewrites relative image sources to the same-origin resource endpoint and
//     removes external/unsafe images,
//   * marks external links `target="_blank" rel="noopener noreferrer"` and
//     neutralises `javascript:`/`data:` links.

import { resourceUrl } from '../spaces/read/api_read.js';

const DROP_SELECTOR = 'script,style,link,iframe,object,embed,form,input,button,select,textarea,base,meta,noscript,template';
const HEADING_DEMOTION = [
  ['h5', 'h6'],
  ['h4', 'h5'],
  ['h3', 'h4'],
  ['h2', 'h3'],
  ['h1', 'h2'],
];

/** True when the chapter response carries both translated and original HTML. */
export function chapterHasTranslation(chapter) {
  if (!chapter || typeof chapter !== 'object') return false;
  return Boolean(
    chapter.translated &&
      typeof chapter.html === 'string' &&
      chapter.html &&
      typeof chapter.original_html === 'string' &&
      chapter.original_html &&
      chapter.html !== chapter.original_html,
  );
}

/**
 * Pick the HTML to render: `showTranslated` selects the translated `html` when
 * a translation exists; otherwise the original (`original_html`, falling back
 * to `html` for untranslated chapters).
 */
export function pickChapterHtml(chapter, showTranslated = false) {
  if (!chapter || typeof chapter !== 'object') return '';
  const html = typeof chapter.html === 'string' ? chapter.html : '';
  const original = typeof chapter.original_html === 'string' ? chapter.original_html : '';
  if (chapterHasTranslation(chapter)) return showTranslated ? html : original;
  return html || original;
}

function isExternalUrl(value) {
  return /^(https?:)?\/\//i.test(value);
}

function isUnsafeScheme(value) {
  return /^\s*(javascript|vbscript|data|file):/i.test(value);
}

function rewriteImageSrc(src, workId) {
  const value = String(src || '').trim();
  if (!value) return '';
  if (/^data:image\/(png|jpe?g|gif|webp|avif);/i.test(value)) return value;
  if (isUnsafeScheme(value)) return '';
  if (isExternalUrl(value)) return '';
  if (value.startsWith('/api/') || value.startsWith('/wasm/') || value.startsWith('/assets/')) return value;
  if (value.startsWith('/')) return value;
  return resourceUrl(workId, value);
}

function rewriteLinkHref(href, workId) {
  const value = String(href || '').trim();
  if (!value) return { href: '', external: false };
  if (value.startsWith('#')) return { href: value, external: false };
  if (isUnsafeScheme(value)) return { href: '', external: false };
  if (isExternalUrl(value)) {
    if (/^https?:\/\//i.test(value) || /^\/\//.test(value)) {
      return { href: value.startsWith('//') ? `https:${value}` : value, external: true };
    }
    return { href: '', external: false };
  }
  if (value.startsWith('/api/')) return { href: value, external: false };
  if (value.startsWith('/')) return { href: value, external: false };
  return { href: resourceUrl(workId, value), external: false };
}

function demoteHeadings(content) {
  for (const [from, to] of HEADING_DEMOTION) {
    const headings = Array.from(content.querySelectorAll(from));
    for (const heading of headings) {
      const replacement = document.createElement(to);
      for (const attr of Array.from(heading.attributes)) {
        try {
          replacement.setAttribute(attr.name, attr.value);
        } catch {
          /* ignore malformed attribute */
        }
      }
      while (heading.firstChild) replacement.appendChild(heading.firstChild);
      heading.replaceWith(replacement);
    }
  }
}

function hardenAttributes(content) {
  const elements = [content, ...Array.from(content.querySelectorAll('*'))];
  for (const node of elements) {
    if (node.nodeType !== 1) continue;
    for (const attr of Array.from(node.attributes)) {
      const name = attr.name.toLowerCase();
      if (name.startsWith('on')) {
        node.removeAttribute(attr.name);
        continue;
      }
      if (name === 'style' || name === 'srcdoc' || name === 'formaction' || name === 'srcset' || name === 'ping') {
        node.removeAttribute(attr.name);
        continue;
      }
      if (name === 'contenteditable' || name === 'autofocus' || name === 'tabindex' && node.tagName !== 'A') {
        node.removeAttribute(attr.name);
      }
    }
  }
}

function hardenLinks(content, workId) {
  const links = Array.from(content.querySelectorAll('a[href]'));
  for (const link of links) {
    const raw = link.getAttribute('href') || '';
    const { href, external } = rewriteLinkHref(raw, workId);
    if (!href) {
      link.removeAttribute('href');
      link.setAttribute('role', 'text');
      continue;
    }
    link.setAttribute('href', href);
    if (external) {
      link.setAttribute('target', '_blank');
      link.setAttribute('rel', 'noopener noreferrer');
    } else if (raw.startsWith('#')) {
      link.removeAttribute('target');
    } else {
      link.removeAttribute('target');
    }
  }
  // SVG `use`/`image` references must stay internal; external hrefs are dropped.
  for (const node of Array.from(content.querySelectorAll('image, use, feimage'))) {
    for (const attrName of ['href', 'xlink:href']) {
      if (!node.hasAttribute(attrName)) continue;
      const value = node.getAttribute(attrName) || '';
      if (isExternalUrl(value) || isUnsafeScheme(value)) node.removeAttribute(attrName);
    }
  }
}

function hardenImages(content, workId) {
  const images = Array.from(content.querySelectorAll('img'));
  for (const image of images) {
    const raw = image.getAttribute('src') || '';
    const next = rewriteImageSrc(raw, workId);
    if (!next) {
      image.removeAttribute('src');
      image.classList.add('novel-img-blocked');
      continue;
    }
    image.setAttribute('src', next);
    image.setAttribute('loading', 'eager');
    image.setAttribute('decoding', 'async');
    image.setAttribute('draggable', 'false');
    if (!image.hasAttribute('alt')) image.setAttribute('alt', '');
  }
}

/**
 * Render a chapter's HTML into `#novel-content`.
 * @param {HTMLElement} content
 * @param {object} chapter ReadChapterContent
 * @param {{ workId: number|string, showTranslated?: boolean }} options
 * @returns {HTMLElement} content
 */
export function renderChapterHtml(content, chapter, { workId, showTranslated = false } = {}) {
  if (!content) return content;
  const html = pickChapterHtml(chapter, showTranslated);
  // The single sanctioned `innerHTML` write in the Read Space: server-sanitized
  // chapter HTML, hardened further below before it is ever laid out.
  content.innerHTML = html;
  for (const node of Array.from(content.querySelectorAll(DROP_SELECTOR))) node.remove();
  demoteHeadings(content);
  hardenAttributes(content);
  hardenLinks(content, workId);
  hardenImages(content, workId);
  return content;
}

export default renderChapterHtml;
