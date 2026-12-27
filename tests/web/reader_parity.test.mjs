// Node tests for Luthesca web reader parity helpers:
//   - Novel prefs normalization (measure 50..80ch, legacy width migration, 2-col spread)
//   - Geometry & 2-column spread math
//   - UTF-16 <-> UTF-8 byte offset conversion for DOM Range anchoring
//   - Instant page transform helper

import test from 'node:test';
import assert from 'node:assert/strict';

import {
  DEFAULT_NOVEL_PREFS,
  MEASURE_RANGE,
  computeNovelGeometry,
  normalizeNovelPrefs,
  pagesFallback,
  utf16UnitToUtf8Byte,
  utf8ByteToUnit,
} from '../../web/js/readers/novel_measure.js';
import { applyPageTransform } from '../../web/js/readers/novel_pager.js';

test('normalizeNovelPrefs migrates legacy width presets to ch measure and clamps spread', () => {
  assert.equal(normalizeNovelPrefs({}).measure, DEFAULT_NOVEL_PREFS.measure);
  assert.equal(normalizeNovelPrefs({ width: 'narrow' }).measure, 54);
  assert.equal(normalizeNovelPrefs({ width: 'wide' }).measure, 78);
  assert.equal(normalizeNovelPrefs({ measure: 40 }).measure, MEASURE_RANGE.min);
  assert.equal(normalizeNovelPrefs({ measure: 120 }).measure, MEASURE_RANGE.max);
  assert.equal(normalizeNovelPrefs({ spread: 2 }).spread, 2);
  assert.equal(normalizeNovelPrefs({ spread: 3 }).spread, 1);
});

test('computeNovelGeometry activates 2-column spread only on wide viewports in paged mode', () => {
  const wideSpread = computeNovelGeometry({
    viewportWidth: 1400,
    viewportHeight: 900,
    prefs: { mode: 'paged', measure: 60, fontSize: 18, spread: 2 },
  });
  assert.equal(wideSpread.columns, 2);
  assert.equal(wideSpread.contentWidth, wideSpread.colWidth * 2 + wideSpread.columnGap);
  assert.equal(wideSpread.pageStride, (wideSpread.colWidth + wideSpread.columnGap) * 2);

  const narrowViewport = computeNovelGeometry({
    viewportWidth: 700,
    viewportHeight: 900,
    prefs: { mode: 'paged', measure: 60, fontSize: 18, spread: 2 },
  });
  assert.equal(narrowViewport.columns, 1);
  assert.equal(narrowViewport.pageStride, narrowViewport.colWidth + narrowViewport.columnGap);

  const scrollMode = computeNovelGeometry({
    viewportWidth: 1400,
    viewportHeight: 900,
    prefs: { mode: 'scroll', measure: 60, fontSize: 18, spread: 2 },
  });
  assert.equal(scrollMode.columns, 1);
});

test('pagesFallback counts spread pages correctly for 1-column and 2-column layouts', () => {
  assert.equal(pagesFallback({ trackWidth: 1948, colWidth: 600, columnGap: 48, columns: 1 }), 3);
  assert.equal(pagesFallback({ trackWidth: 1948, colWidth: 600, columnGap: 48, columns: 2 }), 2);
  assert.equal(pagesFallback({ trackWidth: 2596, colWidth: 600, columnGap: 48, columns: 2 }), 2);
});

test('UTF-16 <-> UTF-8 offset conversion round-trips ASCII, CJK, and emoji accurately', () => {
  const sample = 'Maomao — 猫猫 🍵 tea';
  for (let unit = 0; unit <= sample.length; unit += 1) {
    // Skip surrogate pair middle units.
    if (unit > 0 && sample.charCodeAt(unit - 1) >= 0xd800 && sample.charCodeAt(unit - 1) <= 0xdbff) continue;
    const bytes = utf16UnitToUtf8Byte(sample, unit);
    assert.equal(utf8ByteToUnit(sample, bytes), unit, `round-trip failed at unit ${unit}`);
  }
});

test('applyPageTransform uses pageStride for multi-column spreads and toggles instant class', () => {
  const classEvents = [];
  const styleProps = new Map();
  const fakeContent = {
    offsetWidth: 100,
    classList: {
      add(cls) { classEvents.push(`+${cls}`); },
      remove(cls) { classEvents.push(`-${cls}`); },
    },
    style: {
      transform: '',
      setProperty(k, v) { styleProps.set(k, v); },
    },
  };
  const x = applyPageTransform({
    content: fakeContent,
    page: 2,
    pageCount: 5,
    pageStride: 1296,
    instant: true,
  });
  assert.equal(x, -2592);
  assert.equal(fakeContent.style.transform, 'translate3d(-2592px, 0, 0)');
  assert.equal(styleProps.get('--novel-translate-x'), '-2592px');
  assert.deepEqual(classEvents, ['+is-instant', '-is-instant']);
});
