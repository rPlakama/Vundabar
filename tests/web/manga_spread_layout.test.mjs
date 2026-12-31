import test from 'node:test';
import assert from 'node:assert/strict';

import { computeSpreadDrawRects } from '../../web/js/readers/reader_math.js';

function approxEqual(actual, expected, eps = 1e-6) {
  assert.ok(Math.abs(actual - expected) <= eps, `expected ${actual} to be within ${eps} of ${expected}`);
}

test('dual-page spread pages stay glued with zero gap across viewport widths', () => {
  const pages = [
    { slot: 'left', width: 800, height: 1200 },
    { slot: 'right', width: 800, height: 1200 },
  ];
  for (const canvasWidth of [640, 1000, 1440, 1920, 2560, 3440]) {
    const [left, right] = computeSpreadDrawRects(pages, {
      canvasWidth,
      canvasHeight: 1080,
      dpr: 1,
    });
    assert.equal(left.x + left.w, right.x, `gap found at width ${canvasWidth}`);
    approxEqual(left.x + left.w + right.w, canvasWidth - left.x, 1);
    approxEqual(left.y, right.y);
    approxEqual(left.h, right.h);
  }
});

test('dual-page spread handles mixed aspect ratios, input order, zoom, pan, and fractional dpr', () => {
  const pages = [
    { slot: 'right', width: 1000, height: 1200 },
    { slot: 'left', width: 800, height: 1200 },
  ];
  const [right, left] = computeSpreadDrawRects(pages, {
    canvasWidth: 1920,
    canvasHeight: 1080,
    zoom: 2,
    panX: -37.3,
    panY: 12,
    dpr: 1.5,
  });
  assert.equal(left.x + left.w, right.x);
  approxEqual(left.h, right.h);
  approxEqual(left.h, 1080 * 2);
  approxEqual(right.x * 1.5, Math.round(right.x * 1.5));
});

test('single half-slot page in dual mode aligns flush to the center seam', () => {
  const [coverLeft] = computeSpreadDrawRects([{ slot: 'left', width: 800, height: 1200 }], {
    canvasWidth: 1920,
    canvasHeight: 1080,
    dpr: 1,
  });
  assert.equal(coverLeft.x + coverLeft.w, 960);

  const [coverRight] = computeSpreadDrawRects([{ slot: 'right', width: 800, height: 1200 }], {
    canvasWidth: 1920,
    canvasHeight: 1080,
    dpr: 1,
  });
  assert.equal(coverRight.x, 960);
});

test('single full page centers horizontally and vertically', () => {
  const [page] = computeSpreadDrawRects([{ slot: 'full', width: 800, height: 1200 }], {
    canvasWidth: 1920,
    canvasHeight: 1080,
    dpr: 1,
  });
  approxEqual(page.h, 1080);
  approxEqual(page.w, 720);
  approxEqual(page.x, 600);
  approxEqual(page.y, 0);
});
