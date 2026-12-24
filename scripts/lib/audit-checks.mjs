// Vundabar visual audit — in-page WCAG/layout checks + Node-side keyboard
// focus audit.
//
// `pageChecks` is serialized with Function.prototype.toString() and evaluated
// inside the page, so it must be completely self-contained (no closure refs
// beyond its `payload` argument). It returns `{checks, metrics}` where each
// check is `{id, ok, detail}`.
//
// Contrast model: for each sampled text element, walk the ancestor chain
// composing `background-color` layers from the canvas up; if a background
// image/gradient sits behind the text without an opaque layer above it, the
// element is recorded as excluded instead of guessed. Text foreground alpha is
// composited over the resolved background. Large text (>=24px, or >=18.66px
// bold) uses 3:1; other text 4.5:1; UI boundaries 3:1.

export function pageChecks(payload) {
  const checks = [];
  const exclusions = [];
  const add = (id, ok, detail = '') => checks.push({ id, ok: Boolean(ok), detail: String(detail).slice(0, 600) });
  const $ = (selector) => document.querySelector(selector);
  const $$ = (selector) => Array.from(document.querySelectorAll(selector));
  const isVisible = (el) => {
    if (!el || el.nodeType !== 1) return false;
    if (typeof el.checkVisibility === 'function') {
      try {
        if (!el.checkVisibility({ checkOpacity: true, checkVisibilityCSS: true })) return false;
      } catch {
        /* fall through to rect check */
      }
    }
    const cs = getComputedStyle(el);
    if (cs.display === 'none' || cs.visibility === 'hidden' || cs.visibility === 'collapse') return false;
    const rect = el.getBoundingClientRect();
    return rect.width > 0 && rect.height > 0;
  };
  const describe = (el) => {
    if (!el) return 'null';
    const id = el.id ? `#${el.id}` : '';
    const cls = typeof el.className === 'string' && el.className.trim() ? `.${el.className.trim().split(/\s+/).slice(0, 2).join('.')}` : '';
    return `${el.tagName.toLowerCase()}${id}${cls}`;
  };
  const hasOwnText = (el) => {
    for (const node of el.childNodes) {
      if (node.nodeType === 3 && node.nodeValue && node.nodeValue.trim().length > 0) return true;
    }
    return false;
  };
  const isLeafish = (el) => hasOwnText(el) || el.children.length === 0;

  // --- color helpers -------------------------------------------------------
  const parseColor = (input) => {
    const text = String(input || '').trim();
    if (!text || text === 'transparent') return [0, 0, 0, 0];
    let m = text.match(/^rgba?\(\s*([\d.]+)[,\s]+([\d.]+)[,\s]+([\d.]+)(?:[,\s/]+([\d.]+%?))?\s*\)$/i);
    if (!m) m = text.match(/^color\(srgb\s+([\d.]+)\s+([\d.]+)\s+([\d.]+)(?:\s*\/\s*([\d.]+%?))?\s*\)$/i);
    if (!m) return null;
    const alpha = m[4] === undefined ? 1 : m[4].endsWith('%') ? parseFloat(m[4]) / 100 : parseFloat(m[4]);
    return [parseFloat(m[1]), parseFloat(m[2]), parseFloat(m[3]), Number.isFinite(alpha) ? alpha : 1];
  };
  const compositeOver = (fg, bg) => {
    const a = fg[3];
    return [fg[0] * a + bg[0] * (1 - a), fg[1] * a + bg[1] * (1 - a), fg[2] * a + bg[2] * (1 - a), Math.min(1, a + bg[3] * (1 - a))];
  };
  const luminance = (rgb) => {
    const channel = (value) => {
      const v = value / 255;
      return v <= 0.03928 ? v / 12.92 : ((v + 0.055) / 1.055) ** 2.4;
    };
    return 0.2126 * channel(rgb[0]) + 0.7152 * channel(rgb[1]) + 0.0722 * channel(rgb[2]);
  };
  const contrastRatio = (a, b) => {
    const l1 = luminance(a);
    const l2 = luminance(b);
    return (Math.max(l1, l2) + 0.05) / (Math.min(l1, l2) + 0.05);
  };
  const cssRgb = (rgb) => `rgb(${Math.round(rgb[0])}, ${Math.round(rgb[1])}, ${Math.round(rgb[2])})`;
  const schemeDark = (() => {
    const scheme = (getComputedStyle(document.documentElement).colorScheme || '').toLowerCase();
    if (scheme.includes('dark') && !scheme.includes('light')) return true;
    if (scheme.includes('light') && !scheme.includes('dark')) return false;
    return payload.theme === 'dark';
  })();
  const canvasFallback = schemeDark ? [18, 18, 20, 1] : [255, 255, 255, 1];

  const resolveBackground = (el) => {
    const chain = [];
    for (let node = el; node && node.nodeType === 1; node = node.parentElement) chain.push(node);
    chain.reverse();
    let bg = [0, 0, 0, 0];
    let imageBehind = false;
    let opaque = false;
    for (const node of chain) {
      const cs = getComputedStyle(node);
      const image = cs.backgroundImage && cs.backgroundImage !== 'none';
      const parsed = parseColor(cs.backgroundColor);
      if (parsed) {
        if (image && parsed[3] < 0.985) imageBehind = true;
        if (parsed[3] > 0) {
          bg = compositeOver(parsed, bg);
          if (bg[3] >= 0.985) {
            opaque = true;
            imageBehind = false;
          }
        }
      } else if (image) {
        imageBehind = true;
      }
    }
    let fallbackUsed = false;
    if (!opaque || bg[3] < 0.985) {
      if (bg[3] > 0) bg = compositeOver(bg, canvasFallback);
      else bg = [...canvasFallback];
      fallbackUsed = true;
    }
    return { bg: [bg[0], bg[1], bg[2], 1], uncertain: imageBehind, fallbackUsed };
  };

  // Find the first visible element with its own text inside a container, or
  // the container itself when it directly owns text.
  const textLeafIn = (container, selector = null) => {
    if (!container || !isVisible(container)) return null;
    const candidates = selector ? Array.from(container.querySelectorAll(selector)) : [container, ...Array.from(container.querySelectorAll('*'))];
    for (const el of candidates) {
      if (!isVisible(el)) continue;
      if (hasOwnText(el)) return el;
    }
    return hasOwnText(container) ? container : null;
  };

  const sampleText = (el, category) => {
    if (!el) return { status: 'missing' };
    const cs = getComputedStyle(el);
    const fgRaw = parseColor(cs.color);
    if (!fgRaw) {
      exclusions.push({ category, el: describe(el), reason: `unparsed color "${cs.color}"` });
      return { status: 'excluded' };
    }
    const resolved = resolveBackground(el);
    if (resolved.uncertain) {
      exclusions.push({ category, el: describe(el), reason: 'text over background image/gradient without opaque surface' });
      return { status: 'excluded' };
    }
    const fg = fgRaw[3] < 0.99 ? compositeOver(fgRaw, resolved.bg) : fgRaw;
    const ratio = contrastRatio(fg, resolved.bg);
    const fontSize = parseFloat(cs.fontSize) || 16;
    const weight = parseInt(cs.fontWeight, 10) || 400;
    const large = fontSize >= 24 || (fontSize >= 18.66 && weight >= 700);
    const required = large ? payload.contrast.largeText : payload.contrast.text;
    return {
      status: 'checked',
      category,
      el: describe(el),
      text: (el.innerText || el.textContent || '').trim().slice(0, 48),
      ratio: Math.round(ratio * 100) / 100,
      required,
      large,
      fg: cssRgb(fg),
      bg: cssRgb(resolved.bg),
      fontSize,
      weight,
    };
  };

  const addContrast = (category, el, { requiredOverride = null, allowMissing = true } = {}) => {
    if (!el) {
      if (!allowMissing) add(`contrast-${category}`, false, 'expected element not found');
      return null;
    }
    const result = sampleText(el, category);
    if (result.status === 'checked') {
      const required = requiredOverride ?? result.required;
      const ok = result.ratio + 0.005 >= required;
      add(
        `contrast-${category}`,
        ok,
        `${result.el} "${result.text}" ${result.fg} on ${result.bg} = ${result.ratio}:1 (need ${required}:1${result.large ? ', large' : ''})`,
      );
    }
    return result;
  };

  // --- 1. document head / landmarks ---------------------------------------
  const html = document.documentElement;
  const lang = (html.getAttribute('lang') || '').trim();
  add('html-lang', /^[a-z]{2,3}([-_][a-z0-9]+)*$/i.test(lang), `lang="${lang}"`);
  add('document-title', document.title.trim().length > 0, `title="${document.title.trim().slice(0, 80)}"`);
  const viewportMeta = $('meta[name="viewport"]');
  const viewportContent = viewportMeta ? viewportMeta.getAttribute('content') || '' : '';
  add('viewport-meta', /width\s*=\s*device-width/i.test(viewportContent), `content="${viewportContent}"`);

  const appShell = $(payload.selectors.appShell);
  add('app-shell', Boolean(appShell), appShell ? 'present' : 'missing #app-shell');
  const mainEl = $(payload.selectors.main) || $('main');
  const viewRoot = $(payload.selectors.viewRoot);
  const mainVisible = isVisible(mainEl);
  add('main-visible', mainVisible && mainEl && mainEl.tagName === 'MAIN', mainEl ? `${describe(mainEl)} visible=${mainVisible}` : 'missing <main>');
  add('view-root-in-main', Boolean(viewRoot && mainEl && mainEl.contains(viewRoot)), viewRoot ? 'mounted' : 'missing #view-root');

  const allH1 = $$('h1');
  const visibleH1 = allH1.filter(isVisible);
  const h1Texts = visibleH1.map((h) => (h.innerText || '').trim().slice(0, 60)).filter(Boolean);
  const immersive = payload.route.kind === 'immersive';
  let h1Ok = false;
  let h1Detail = '';
  if (visibleH1.length === 1) {
    h1Ok = h1Texts[0] && h1Texts[0].length > 0;
    h1Detail = `1 visible h1 "${h1Texts[0] || ''}"`;
  } else if (visibleH1.length === 0 && immersive && allH1.length >= 1) {
    h1Ok = true;
    h1Detail = `0 visible h1 (immersive, ${allH1.length} hidden allowed): "${(allH1[0].textContent || '').trim().slice(0, 60)}"`;
  } else if (visibleH1.length > 1) {
    h1Detail = `${visibleH1.length} visible h1s: ${h1Texts.map((t) => `"${t}"`).join(', ')}`;
  } else {
    h1Detail = `no h1 (${allH1.length} total in DOM)`;
  }
  add('h1-single-visible', h1Ok, h1Detail);

  if (immersive) {
    const immersiveAttr = appShell ? appShell.getAttribute('data-immersive') === 'true' : false;
    add('immersive-flag', immersiveAttr, appShell ? `data-immersive="${appShell.getAttribute('data-immersive')}"` : 'no #app-shell');
  }
  const expectedTheme = payload.theme;
  const actualTheme = html.getAttribute('data-theme') || '';
  add('theme-applied', actualTheme === expectedTheme, `html[data-theme]="${actualTheme}" (expected ${expectedTheme})`);

  // --- 2. not blank / loading states --------------------------------------
  const mainText = mainEl ? String(mainEl.innerText || '').replace(/\s+/g, ' ').trim() : '';
  const interactiveSel = 'button, a[href], input:not([type="hidden"]), select, textarea, [role="tab"], [role="button"], [role="slider"], [role="menuitem"]';
  const interactives = mainEl ? $$(interactiveSel).filter((el) => mainEl.contains(el) && isVisible(el)) : [];
  const minText = payload.thresholds.minMainTextLength;
  const blankOk = mainText.length > minText || interactives.length >= 2;
  add('not-blank', blankOk, `mainText=${mainText.length} chars, interactive=${interactives.length}, snippet="${mainText.slice(0, 80)}"`);

  const visibleSkeletons = $$('.skeleton').filter((el) => isVisible(el));
  const routeLoading = $$('.route-loading').filter((el) => isVisible(el));
  add('no-stuck-skeleton', visibleSkeletons.length === 0 && routeLoading.length === 0, `visible .skeleton=${visibleSkeletons.length}, .route-loading=${routeLoading.length}`);

  // --- 3. horizontal overflow (reflow) ------------------------------------
  const vw = window.innerWidth;
  const docSW = document.documentElement.scrollWidth;
  const bodySW = document.body ? document.body.scrollWidth : 0;
  const overflowOk = docSW <= vw + 1 && bodySW <= vw + 1;
  let offenders = [];
  if (!overflowOk) {
    const scrollable = (el) => {
      for (let node = el; node && node.nodeType === 1; node = node.parentElement) {
        const cs = getComputedStyle(node);
        if (['auto', 'scroll', 'hidden', 'clip'].includes(cs.overflowX)) return true;
        if (cs.position === 'fixed') return true;
        if (node === document.body || node === document.documentElement) break;
      }
      return false;
    };
    offenders = $$('body *')
      .filter((el) => {
        if (!isVisible(el)) return false;
        if (scrollable(el)) return false;
        const rect = el.getBoundingClientRect();
        return rect.right > vw + 1 || rect.left < -1;
      })
      .slice(0, 8)
      .map((el) => `${describe(el)} [${Math.round(el.getBoundingClientRect().left)}..${Math.round(el.getBoundingClientRect().right)}]`);
  }
  add('no-horizontal-overflow', overflowOk, `docScrollWidth=${docSW}, bodyScrollWidth=${bodySW}, innerWidth=${vw}${offenders.length ? `; offenders: ${offenders.join(', ')}` : ''}`);

  // --- 4. navigation chrome ------------------------------------------------
  const w = window.innerWidth;
  const h = window.innerHeight;
  const appBar = $(payload.selectors.appBar);
  const navDrawer = $(payload.selectors.navDrawer);
  const navRail = $(payload.selectors.navRail);
  const navBar = $(payload.selectors.navBar);
  const navButton = $(payload.selectors.navDrawerButton);
  const navLinksAll = $$('a[data-nav]').filter((a) => isVisible(a));
  const navCheck = { required: false, mode: '', count: 0, links: navLinksAll.map((a) => a.getAttribute('data-nav')) };
  if (payload.route.kind === 'standard' || payload.route.kind === 'error') {
    navCheck.required = true;
    if (w >= 600) {
      navCheck.mode = w >= 1024 ? 'drawer' : 'rail';
      const container = w >= 1024 ? navDrawer : navRail;
      const containerVisible = isVisible(container);
      const countOk = navLinksAll.length >= payload.thresholds.minNavLinksWide;
      add(
        'nav-chrome',
        isVisible(appBar) && containerVisible && countOk,
        `w=${w} mode=${navCheck.mode} appBar=${isVisible(appBar)} container=${containerVisible} visibleNavLinks=${navLinksAll.length} [${navLinksAll.map((a) => a.getAttribute('data-nav')).join(',')}]`,
      );
      navCheck.count = navLinksAll.length;
    } else if (h < 480) {
      navCheck.mode = 'compact-height';
      const barVisible = isVisible(navBar);
      const buttonVisible = isVisible(navButton);
      const hasExpanded = Boolean(navButton && navButton.hasAttribute('aria-expanded'));
      add(
        'nav-chrome',
        isVisible(appBar) && buttonVisible && hasExpanded && !barVisible,
        `compact-height w=${w} h=${h} appBar=${isVisible(appBar)} drawerButton=${buttonVisible} aria-expanded=${hasExpanded} bottomBarHidden=${!barVisible}`,
      );
      navCheck.count = buttonVisible ? 1 : 0;
    } else {
      navCheck.mode = 'bottom-bar';
      const barVisible = isVisible(navBar);
      const barLinks = navBar ? Array.from(navBar.querySelectorAll('a[data-nav]')).filter(isVisible) : [];
      const countOk = barLinks.length >= payload.thresholds.minNavLinksCompact;
      add(
        'nav-chrome',
        isVisible(appBar) && barVisible && countOk,
        `compact w=${w} appBar=${isVisible(appBar)} bottomBar=${barVisible} links=${barLinks.length}`,
      );
      navCheck.count = barLinks.length;
    }
  }

  // --- 5. contrast ---------------------------------------------------------
  const contrastSamples = [];
  const record = (category, result) => {
    if (result && result.status === 'checked') contrastSamples.push(result);
  };
  const bodyBg = resolveBackground(document.body || document.documentElement);
  const bodyColor = parseColor(getComputedStyle(document.body || document.documentElement).color);
  if (bodyColor && !bodyBg.uncertain) {
    const ratio = contrastRatio(bodyColor[3] < 0.99 ? compositeOver(bodyColor, bodyBg.bg) : bodyColor, bodyBg.bg);
    const ok = ratio + 0.005 >= payload.contrast.text;
    add('contrast-body-text', ok, `body color ${cssRgb(bodyColor)} on ${cssRgb(bodyBg.bg)} = ${Math.round(ratio * 100) / 100}:1 (need ${payload.contrast.text}:1)`);
    if (ok) contrastSamples.push({ category: 'body-text', ratio: Math.round(ratio * 100) / 100, required: payload.contrast.text });
  } else {
    exclusions.push({ category: 'body-text', el: 'body', reason: 'body background image/gradient without opaque surface' });
  }

  const h1Leaf = visibleH1.length ? textLeafIn(visibleH1[0]) || visibleH1[0] : null;
  record('heading', addContrast('heading', h1Leaf));

  // primary paragraph / muted / subtitle text inside main
  const mainScope = mainEl || document.body;
  const mutedSelectors = [
    'main .page-subtitle', 'main .muted', 'main .section-subtitle', 'main .overview',
    'main [class*="subtitle"]', 'main [class*="overview"]', 'main p',
  ];
  let mutedLeaf = null;
  for (const selector of mutedSelectors) {
    const el = $$(selector).find((node) => mainScope.contains(node) && isVisible(node) && hasOwnText(node) && !node.closest('button, .btn, .media-card, .chip, .alert'));
    if (el) {
      mutedLeaf = el;
      break;
    }
  }
  record('paragraph', addContrast('paragraph', mutedLeaf, { allowMissing: true }));

  // buttons
  const filledBtn = $$('.btn--filled, button.btn-filled, .btn-filled, button[class*="btn--filled"], a.btn--filled').find(isVisible);
  record('button-filled', addContrast('button-filled', filledBtn ? textLeafIn(filledBtn) : null, { allowMissing: true }));
  const tonalBtn = $$('.btn--tonal, button.btn--tonal, .btn-tonal').find(isVisible);
  record('button-tonal', addContrast('button-tonal', tonalBtn ? textLeafIn(tonalBtn) : null, { allowMissing: true }));
  const outlinedBtn = $$('.btn--outlined, button.btn--outlined, .btn-outlined').find(isVisible);
  record('button-outlined', addContrast('button-outlined', outlinedBtn ? textLeafIn(outlinedBtn) : null, { allowMissing: true }));

  // nav link (normal + active)
  const navAnchor = navLinksAll[0] || $$('nav a[href]').find(isVisible);
  record('nav-link', addContrast('nav-link', navAnchor ? textLeafIn(navAnchor) : null, { allowMissing: true }));
  const activeNav = navLinksAll.find((a) => a.getAttribute('aria-current') === 'page' || a.classList.contains('is-active'));
  if (activeNav) record('nav-link-active', addContrast('nav-link-active', textLeafIn(activeNav)));

  // media card title
  const card = $$('a.media-card, .media-card, a.watch-series-card, .watch-library-tile, .ao3-work-card').find(isVisible);
  let cardTitleLeaf = null;
  if (card) {
    cardTitleLeaf =
      card.querySelector('.media-card-title') ||
      Array.from(card.querySelectorAll('[class*="title"], h3, h4, .media-card-subtitle')).find((n) => isVisible(n) && hasOwnText(n)) ||
      Array.from(card.querySelectorAll('*')).find((n) => isVisible(n) && hasOwnText(n) && !n.closest('.media-card-poster, .media-card-fallback'));
    if (cardTitleLeaf && cardTitleLeaf.closest('.media-card-poster')) cardTitleLeaf = null;
  }
  record('card-title', addContrast('card-title', cardTitleLeaf ? textLeafIn(cardTitleLeaf) || cardTitleLeaf : null, { allowMissing: true }));

  // table cells
  const cell = $$('table td, table th, [role="cell"], [role="columnheader"]').find((el) => isVisible(el) && hasOwnText(el));
  record('table-cell', addContrast('table-cell', cell || null, { allowMissing: true }));

  // form label + input text
  const label = $$('label').find((el) => isVisible(el) && hasOwnText(el));
  record('form-label', addContrast('form-label', label || null, { allowMissing: true }));
  const textInput = $$('input:not([type="hidden"]):not([type="checkbox"]):not([type="radio"]):not([type="range"]):not([type="file"]):not([type="submit"]):not([type="button"]), textarea, select').find(isVisible);
  record('input-text', addContrast('input-text', textInput || null, { allowMissing: true }));

  // inline links in main
  const inlineLink = $$('main a[href]').find((a) => isVisible(a) && hasOwnText(a) && !a.closest('.media-card, .btn, .chip, nav, .shelf, .ao3-work-card'));
  record('inline-link', addContrast('inline-link', inlineLink || null, { allowMissing: true }));

  // alerts
  const alert = $$('[role="alert"], .alert, .alert-error').find((el) => isVisible(el) && (el.innerText || '').trim().length > 0);
  record('alert', addContrast('alert', alert ? textLeafIn(alert) : null, { allowMissing: true }));

  // UI boundaries (input/outlined-button outlines vs surrounding surface)
  const uiEls = [
    ...$$('input:not([type="hidden"]):not([type="checkbox"]):not([type="radio"]):not([type="range"]):not([type="file"]):not([type="submit"]):not([type="button"]), textarea, select'),
    ...$$('.btn--outlined, button.btn--outlined, .btn-outlined'),
  ].filter(isVisible).slice(0, payload.contrast.maxSamplesPerCategory);
  const uiFailures = [];
  const uiOkCount = [];
  for (const el of uiEls) {
    const cs = getComputedStyle(el);
    const parent = el.parentElement || document.body;
    const parentBg = resolveBackground(parent);
    const ownBg = resolveBackground(el);
    const side = ['Top', 'Right', 'Bottom', 'Left'].find((s) => parseFloat(cs[`border${s}Width`]) >= 1 && cs[`border${s}Style`] !== 'none') || null;
    if (side) {
      const borderColor = parseColor(cs[`border${side}Color`]);
      if (borderColor && !parentBg.uncertain) {
        const opaque = borderColor[3] < 0.99 ? compositeOver(borderColor, parentBg.bg) : borderColor;
        const ratio = contrastRatio(opaque, parentBg.bg);
        if (ratio + 0.005 >= payload.contrast.ui) {
          uiOkCount.push(`${describe(el)} border ${ratio.toFixed(2)}:1`);
          continue;
        }
        uiFailures.push(`${describe(el)} border ${cssRgb(opaque)} on ${cssRgb(parentBg.bg)} = ${ratio.toFixed(2)}:1 (need ${payload.contrast.ui}:1)`);
        continue;
      }
    }
    if (!parentBg.uncertain && !ownBg.uncertain) {
      const ratio = contrastRatio(ownBg.bg, parentBg.bg);
      if (ratio + 0.005 >= payload.contrast.ui) {
        uiOkCount.push(`${describe(el)} fill ${ratio.toFixed(2)}:1`);
        continue;
      }
      uiFailures.push(`${describe(el)} no >=${payload.contrast.ui}:1 boundary (border none; fill ${cssRgb(ownBg.bg)} vs ${cssRgb(parentBg.bg)} = ${ratio.toFixed(2)}:1)`);
    }
  }
  if (uiEls.length > 0) {
    add('contrast-ui-boundary', uiFailures.length === 0, uiFailures.length ? uiFailures.join('; ') : `${uiOkCount.length} control(s): ${uiOkCount.slice(0, 4).join('; ')}`);
  }

  // --- 6. accessible names -------------------------------------------------
  const nameless = [];
  const nameOf = (el) => {
    const aria = (el.getAttribute('aria-label') || '').trim();
    if (aria) return aria;
    const labelledby = (el.getAttribute('aria-labelledby') || '').trim();
    if (labelledby) {
      const text = labelledby
        .split(/\s+/)
        .map((id) => document.getElementById(id)?.innerText || document.getElementById(id)?.textContent || '')
        .join(' ')
        .trim();
      if (text) return text;
    }
    const text = (el.innerText || el.textContent || '').trim();
    if (text) return text;
    const title = (el.getAttribute('title') || '').trim();
    if (title) return title;
    const img = el.querySelector('img[alt]');
    if (img && img.alt.trim()) return img.alt.trim();
    return '';
  };
  for (const el of $$('button, a[href], [role="button"]').filter(isVisible)) {
    if (el.closest('[inert], [aria-hidden="true"]')) continue;
    if (!nameOf(el)) nameless.push(describe(el));
  }
  add('accessible-names', nameless.length === 0, nameless.length ? `nameless: ${nameless.slice(0, 8).join(', ')}` : `${$$('button, a[href]').filter(isVisible).length} visible controls named`);

  const unlabeled = [];
  for (const el of $$('input:not([type="hidden"]):not([type="submit"]):not([type="button"]):not([type="reset"]), textarea, select').filter(isVisible)) {
    const aria = (el.getAttribute('aria-label') || '').trim() || (el.getAttribute('aria-labelledby') || '').trim();
    const labels = el.labels && el.labels.length > 0 ? Array.from(el.labels).map((l) => (l.innerText || '').trim()).join(' ') : '';
    const wrapping = el.closest('label');
    if (!aria && !labels && !wrapping) unlabeled.push(`${describe(el)}${el.getAttribute('name') ? `[name=${el.getAttribute('name')}]` : ''}`);
  }
  add('form-control-labels', unlabeled.length === 0, unlabeled.length ? `unlabeled: ${unlabeled.slice(0, 8).join(', ')}` : 'all visible form controls labeled');

  // --- 7. images / inline scripts / external resources --------------------
  const brokenImages = [];
  let imageCount = 0;
  for (const img of $$('img')) {
    if (!isVisible(img)) continue;
    imageCount += 1;
    if (img.complete && img.naturalWidth === 0) brokenImages.push(`${img.getAttribute('src') || '(no src)'} in ${describe(img.parentElement || img)}`);
  }
  add('images-loaded', brokenImages.length === 0, brokenImages.length ? `broken: ${brokenImages.slice(0, 6).join(', ')}` : `${imageCount} visible image(s) loaded`);

  const inlineScripts = $$('script:not([src])').length;
  add('no-inline-scripts', inlineScripts === 0, `inline <script> count=${inlineScripts}`);

  const external = [];
  try {
    for (const entry of performance.getEntriesByType('resource')) {
      const name = entry.name || '';
      if (!name || name.startsWith('data:') || name.startsWith('blob:')) continue;
      try {
        const url = new URL(name, location.href);
        if (url.origin !== location.origin) external.push(url.href);
      } catch {
        /* ignore malformed */
      }
    }
  } catch {
    /* performance API unavailable */
  }
  add('same-origin-resources', external.length === 0, external.length ? `external: ${external.slice(0, 5).join(', ')}` : 'all subresources same-origin');

  // --- 8. metrics ----------------------------------------------------------
  const rootStyle = getComputedStyle(html);
  const token = (name) => (rootStyle.getPropertyValue(name) || '').trim();
  const tokens = {
    surface: token('--md-sys-color-surface'),
    onSurface: token('--md-sys-color-on-surface'),
    primary: token('--md-sys-color-primary'),
    onPrimary: token('--md-sys-color-on-primary'),
    surfaceContainer: token('--md-sys-color-surface-container'),
  };
  const bodyStyle = getComputedStyle(document.body || html);
  const metrics = {
    viewport: payload.viewport.id,
    width: vw,
    height: h,
    theme: payload.theme,
    htmlDataTheme: actualTheme,
    bodyBg: bodyStyle.backgroundColor,
    bodyColor: bodyStyle.color,
    tokens,
    docScrollWidth: docSW,
    bodyScrollWidth: bodySW,
    mainTextLength: mainText.length,
    interactiveCount: interactives.length,
    h1Count: visibleH1.length,
    h1Text: h1Texts[0] || '',
    cardCount: $$('a.media-card, .media-card, a.watch-series-card, .ao3-work-card, .read-work-card').filter(isVisible).length,
    navCheck,
    contrast: { checked: contrastSamples.length, exclusions: exclusions.slice(0, 8), samples: contrastSamples.slice(0, 16) },
  };
  return { checks, metrics };
}

// Node-side helper: serialize + run the in-page check function.
export async function runInPageChecks(page, payload) {
  const expression = `(${pageChecks.toString()})(${JSON.stringify(payload)})`;
  return page.evaluate(expression);
}

/**
 * Real-keyboard focus audit: Tab through the first stops, verify each focused
 * element matches :focus-visible with a visible indicator (outline or
 * box-shadow), and verify main-content focus targets are not obscured by the
 * sticky app bar / bottom bar.
 */
export async function runFocusAudit(page, { selectors, maxTabs = 5 }) {
  const checks = [];
  await page.evaluate('(() => { if (document.activeElement && document.activeElement.blur) document.activeElement.blur(); window.focus(); return true; })()');
  const stops = [];
  for (let i = 0; i < maxTabs; i += 1) {
    await page.pressKey('Tab');
    await page.evaluate('new Promise((r) => requestAnimationFrame(() => requestAnimationFrame(r)))');
    const info = await page.evaluate(`(() => {
      const el = document.activeElement;
      if (!el || el === document.body || el === document.documentElement) return { none: true };
      const cs = getComputedStyle(el);
      const rect = el.getBoundingClientRect();
      const appBar = document.querySelector(${JSON.stringify(selectors.appBar)});
      const navBar = document.querySelector(${JSON.stringify(selectors.navBar)});
      const barInfo = (node) => {
        if (!node) return null;
        const bcs = getComputedStyle(node);
        if (bcs.display === 'none' || bcs.visibility === 'hidden') return null;
        const r = node.getBoundingClientRect();
        if (r.width <= 0 || r.height <= 0) return null;
        return { position: bcs.position, top: r.top, bottom: r.bottom, height: r.height };
      };
      return {
        tag: el.tagName.toLowerCase(),
        id: el.id || '',
        cls: typeof el.className === 'string' ? el.className.trim().split(/\\s+/).slice(0, 2).join('.') : '',
        text: (el.getAttribute('aria-label') || el.innerText || el.getAttribute('title') || '').trim().slice(0, 40),
        focusVisible: el.matches(':focus-visible'),
        outlineStyle: cs.outlineStyle,
        outlineWidth: cs.outlineWidth,
        outlineColor: cs.outlineColor,
        boxShadow: cs.boxShadow,
        rect: { top: Math.round(rect.top), bottom: Math.round(rect.bottom), left: Math.round(rect.left), right: Math.round(rect.right), width: Math.round(rect.width), height: Math.round(rect.height) },
        inMain: Boolean(el.closest(${JSON.stringify(selectors.main)})),
        inHeader: Boolean(el.closest(${JSON.stringify(selectors.appBar)})),
        appBar: barInfo(appBar),
        navBar: barInfo(navBar),
      };
    })()`);
    if (info.none) break;
    stops.push(info);
    if (stops.length >= 3 && stops.some((s) => s.inMain)) break;
  }
  const parseAlpha = (color) => {
    const m = String(color || '').match(/rgba?\(([^)]+)\)/);
    if (!m) return 0;
    const parts = m[1].split(/[,/\s]+/).filter(Boolean);
    return parts.length >= 4 ? Number.parseFloat(parts[3]) : 1;
  };
  const hasIndicator = (s) => {
    const outlineVisible = s.outlineStyle !== 'none' && Number.parseFloat(s.outlineWidth) >= 1 && parseAlpha(s.outlineColor) > 0.05;
    const shadowVisible = s.boxShadow && s.boxShadow !== 'none' && s.boxShadow.trim().length > 0;
    return outlineVisible || shadowVisible;
  };
  if (!stops.length) {
    checks.push({ id: 'keyboard-tab', ok: false, detail: 'Tab focused no element within the page (keyboard trap or no focusables)' });
  } else {
    const badFocusVisible = stops.filter((s) => !s.focusVisible);
    checks.push({
      id: 'keyboard-tab',
      ok: true,
      detail: `Tab stops: ${stops.map((s) => `${s.tag}${s.id ? `#${s.id}` : ''}${s.cls ? `.${s.cls}` : ''}`).join(' -> ')}`,
    });
    checks.push({
      id: 'focus-visible',
      ok: badFocusVisible.length === 0 && stops.every(hasIndicator),
      detail: stops
        .map((s) => {
          const indicator = hasIndicator(s) ? `outline=${s.outlineStyle} ${s.outlineWidth}` : 'NO INDICATOR';
          return `${s.tag}${s.id ? `#${s.id}` : ''}${s.cls ? `.${s.cls}` : ''}${s.focusVisible ? '' : ' (not :focus-visible)'} ${indicator}`;
        })
        .join('; '),
    });
    const obscured = [];
    for (const stop of stops) {
      if (!stop.inMain || stop.inHeader) continue;
      const rect = stop.rect;
      if (stop.appBar && stop.appBar.position !== 'static' && stop.appBar.height > 0) {
        if (rect.top < stop.appBar.bottom - 1) obscured.push(`${stop.tag}${stop.id ? `#${stop.id}` : ''} top=${rect.top} < appBar.bottom=${Math.round(stop.appBar.bottom)}`);
      }
      if (stop.navBar && stop.navBar.position !== 'static' && stop.navBar.height > 0) {
        if (rect.bottom > stop.navBar.top + 1) obscured.push(`${stop.tag}${stop.id ? `#${stop.id}` : ''} bottom=${rect.bottom} > navBar.top=${Math.round(stop.navBar.top)}`);
      }
    }
    checks.push({
      id: 'focus-not-obscured',
      ok: obscured.length === 0,
      detail: obscured.length ? obscured.join('; ') : `${stops.filter((s) => s.inMain).length} main-content focus stop(s) clear of sticky bars`,
    });
  }
  await page.evaluate('(() => { if (document.activeElement && document.activeElement.blur) document.activeElement.blur(); return true; })()').catch(() => {});
  return { checks, stops };
}

// --- 200% text zoom probe (used by interactions) ---------------------------
export async function withZoom200(page, fn) {
  const before = await page.evaluate('parseFloat(getComputedStyle(document.documentElement).fontSize)');
  await page.evaluate("document.documentElement.style.fontSize = '200%'; true");
  await page.evaluate('new Promise((r) => requestAnimationFrame(() => requestAnimationFrame(() => setTimeout(r, 250))))');
  const after = await page.evaluate('parseFloat(getComputedStyle(document.documentElement).fontSize)');
  let result;
  try {
    result = await fn({ before, after });
  } finally {
    await page.evaluate("document.documentElement.style.removeProperty('font-size'); true").catch(() => {});
  }
  return result;
}

/** Overflow metrics after a layout change (zoom / reduced motion). */
export async function overflowProbe(page) {
  return page.evaluate(`(() => {
    const vw = window.innerWidth;
    const docSW = document.documentElement.scrollWidth;
    const bodySW = document.body ? document.body.scrollWidth : 0;
    let offenders = [];
    if (docSW > vw + 1 || bodySW > vw + 1) {
      offenders = Array.from(document.querySelectorAll('body *')).filter((el) => {
        if (typeof el.checkVisibility === 'function' && !el.checkVisibility({ checkOpacity: true, checkVisibilityCSS: true })) return false;
        for (let node = el; node && node.nodeType === 1; node = node.parentElement) {
          const cs = getComputedStyle(node);
          if (['auto', 'scroll', 'hidden', 'clip'].includes(cs.overflowX) || cs.position === 'fixed') return false;
          if (node === document.body || node === document.documentElement) break;
        }
        const r = el.getBoundingClientRect();
        return r.right > vw + 1 || r.left < -1;
      }).slice(0, 6).map((el) => (el.tagName.toLowerCase() + (el.id ? '#' + el.id : '') + (typeof el.className === 'string' && el.className.trim() ? '.' + el.className.trim().split(/\\s+/).slice(0, 2).join('.') : '')));
    }
    return { ok: docSW <= vw + 1 && bodySW <= vw + 1, vw, docSW, bodySW, offenders };
  })()`);
}
