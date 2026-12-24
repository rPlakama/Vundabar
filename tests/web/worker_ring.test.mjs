// Node tests for the fixed-page reader's pure LRU bitmap ring
// (`web/js/readers/worker_ring.js`). Run with `node --test tests/web/*.test.mjs`.

import test from 'node:test';
import assert from 'node:assert/strict';

import {
  createBitmapRing,
  DEFAULT_MAX_BYTES,
  DEFAULT_MAX_ENTRIES,
} from '../../web/js/readers/worker_ring.js';

const KiB = 1024;
const MiB = 1024 * KiB;

test('defaults stay under the 150 MiB reader cap', () => {
  assert.equal(DEFAULT_MAX_BYTES, 128 * MiB);
  assert.ok(DEFAULT_MAX_BYTES < 150 * MiB);
  assert.equal(DEFAULT_MAX_ENTRIES, 24);
  const ring = createBitmapRing();
  const stats = ring.stats();
  assert.equal(stats.bytes, 0);
  assert.equal(stats.entries, 0);
  assert.equal(stats.evicted, 0);
  assert.equal(stats.maxBytes, DEFAULT_MAX_BYTES);
  assert.equal(stats.maxEntries, DEFAULT_MAX_ENTRIES);
});

test('put/get/has/delete account bytes and entries', () => {
  const ring = createBitmapRing({ maxBytes: 1000, maxEntries: 8 });
  assert.equal(ring.put('a', { bytes: 100, bitmap: 'a' }), true);
  assert.equal(ring.put('b', { bytes: 250, bitmap: 'b' }), true);
  assert.equal(ring.get('a').bitmap, 'a');
  assert.equal(ring.has('b'), true);
  assert.equal(ring.has('missing'), false);
  assert.equal(ring.get('missing'), undefined);
  assert.deepEqual(ring.stats(), { bytes: 350, entries: 2, evicted: 0, maxBytes: 1000, maxEntries: 8 });

  assert.equal(ring.delete('a'), true);
  assert.equal(ring.delete('a'), false);
  assert.equal(ring.has('a'), false);
  assert.deepEqual(ring.stats(), { bytes: 250, entries: 1, evicted: 0, maxBytes: 1000, maxEntries: 8 });
  assert.deepEqual(ring.keys(), ['b']);
});

test('LRU order: get refreshes recency, has does not', () => {
  const ring = createBitmapRing({ maxBytes: 300, maxEntries: 3 });
  ring.put('a', { bytes: 100 });
  ring.put('b', { bytes: 100 });
  ring.put('c', { bytes: 100 });
  assert.deepEqual(ring.keys(), ['a', 'b', 'c']);

  // Touch 'a' so 'b' becomes the least-recently-used entry.
  assert.equal(ring.get('a').bytes, 100);
  assert.deepEqual(ring.keys(), ['b', 'c', 'a']);

  // Adding 'd' evicts 'b' (oldest), not 'a'.
  assert.equal(ring.put('d', { bytes: 100 }), true);
  assert.equal(ring.has('b'), false);
  assert.equal(ring.has('a'), true);
  assert.equal(ring.has('c'), true);
  assert.equal(ring.has('d'), true);
  assert.equal(ring.stats().evicted, 1);
  assert.deepEqual(ring.keys(), ['c', 'a', 'd']);

  // has() does not refresh: 'c' is still the oldest and gets evicted next.
  assert.equal(ring.has('c'), true);
  assert.equal(ring.put('e', { bytes: 100 }), true);
  assert.equal(ring.has('c'), false);
  assert.equal(ring.has('a'), true);
  assert.equal(ring.has('d'), true);
  assert.equal(ring.has('e'), true);
  assert.equal(ring.stats().entries, 3);
  assert.equal(ring.stats().bytes, 300);
});

test('re-putting an existing key updates bytes and makes it most recent', () => {
  const ring = createBitmapRing({ maxBytes: 500, maxEntries: 8 });
  ring.put('a', { bytes: 100 });
  ring.put('b', { bytes: 100 });
  ring.put('a', { bytes: 200 });
  assert.deepEqual(ring.keys(), ['b', 'a']);
  assert.equal(ring.stats().bytes, 300);
  assert.equal(ring.stats().entries, 2);
  assert.equal(ring.stats().evicted, 0);
  assert.equal(ring.get('a').bytes, 200);
});

test('byte budget is never exceeded after put (evicts LRU first)', () => {
  const ring = createBitmapRing({ maxBytes: 400, maxEntries: 10 });
  for (const [key, bytes] of [['a', 150], ['b', 150], ['c', 150]]) {
    assert.equal(ring.put(key, { bytes }), true);
  }
  // 450 > 400: 'a' must have been evicted.
  assert.equal(ring.has('a'), false);
  assert.equal(ring.has('b'), true);
  assert.equal(ring.has('c'), true);
  assert.equal(ring.stats().bytes, 300);
  assert.equal(ring.stats().entries, 2);
  assert.equal(ring.stats().evicted, 1);
});

test('entry-count budget evicts least-recently-used entries', () => {
  const ring = createBitmapRing({ maxBytes: 10 * MiB, maxEntries: 2 });
  ring.put('a', { bytes: 10 });
  ring.put('b', { bytes: 10 });
  ring.get('a');
  ring.put('c', { bytes: 10 });
  assert.equal(ring.has('b'), false);
  assert.equal(ring.has('a'), true);
  assert.equal(ring.has('c'), true);
  assert.equal(ring.stats().entries, 2);
  assert.equal(ring.stats().bytes, 20);
  assert.equal(ring.stats().evicted, 1);
});

test('a single oversize entry is rejected, drains the ring, and reports false', () => {
  const ring = createBitmapRing({ maxBytes: 1000, maxEntries: 10 });
  ring.put('a', { bytes: 300 });
  ring.put('b', { bytes: 300 });
  assert.equal(ring.stats().bytes, 600);

  assert.equal(ring.put('huge', { bytes: 1001 }), false);
  assert.equal(ring.has('huge'), false);
  assert.equal(ring.has('a'), false);
  assert.equal(ring.has('b'), false);
  assert.equal(ring.stats().bytes, 0);
  assert.equal(ring.stats().entries, 0);
  // Both prior entries were evicted by the oversize attempt.
  assert.equal(ring.stats().evicted, 2);

  // Exactly at the budget is allowed and leaves no room for anything else.
  assert.equal(ring.put('exact', { bytes: 1000 }), true);
  assert.equal(ring.stats().bytes, 1000);
  assert.equal(ring.put('next', { bytes: 1 }), true);
  assert.equal(ring.has('exact'), false);
  assert.equal(ring.has('next'), true);
  assert.equal(ring.stats().bytes, 1);
  assert.equal(ring.stats().evicted, 3);
});

test('clear() empties the ring without recording LRU evictions', () => {
  const ring = createBitmapRing({ maxBytes: 500, maxEntries: 8 });
  ring.put('a', { bytes: 100 });
  ring.put('b', { bytes: 100 });
  assert.equal(ring.clear(), 2);
  assert.deepEqual(ring.stats(), { bytes: 0, entries: 0, evicted: 0, maxBytes: 500, maxEntries: 8 });
  assert.equal(ring.get('a'), undefined);
  assert.equal(ring.clear(), 0);
});

test('invalid entries and keys are rejected without corrupting accounting', () => {
  const ring = createBitmapRing({ maxBytes: 500, maxEntries: 8 });
  assert.equal(ring.put(null, { bytes: 10 }), false);
  assert.equal(ring.put('a', null), false);
  assert.equal(ring.put('a', {}), false);
  assert.equal(ring.put('a', { bytes: -5 }), false);
  assert.equal(ring.put('a', { bytes: Number.NaN }), false);
  assert.equal(ring.put('a', { bytes: 'not-a-number' }), false);
  assert.equal(ring.has('a'), false);
  assert.deepEqual(ring.stats(), { bytes: 0, entries: 0, evicted: 0, maxBytes: 500, maxEntries: 8 });

  // Numeric keys are normalised to strings, fractional bytes rounded up.
  assert.equal(ring.put(7, { bytes: 10.2 }), true);
  assert.equal(ring.has('7'), true);
  assert.equal(ring.get(7).bytes, 10.2);
  assert.equal(ring.stats().bytes, 11);
});

test('default-budget ring evicts decoded 1080p frames tightly under 128 MiB', () => {
  const ring = createBitmapRing();
  const frameBytes = 1920 * 1080 * 4; // ~7.9 MiB RGBA bitmap
  assert.equal(ring.put('w1:0', { bytes: frameBytes }), true);
  for (let i = 0; i < 30; i += 1) {
    assert.equal(ring.put(`w1:${i + 1}`, { bytes: frameBytes }), true);
    assert.ok(ring.stats().bytes <= DEFAULT_MAX_BYTES, 'ring never exceeds maxBytes');
    assert.ok(ring.stats().bytes < 150 * MiB, 'ring stays under the 150 MiB reader cap');
  }
  // The byte budget binds before the entry cap: 128 MiB / 7.9 MiB = 16 frames.
  const expectedEntries = Math.floor(DEFAULT_MAX_BYTES / frameBytes);
  assert.equal(ring.stats().entries, expectedEntries);
  assert.ok(ring.stats().entries < DEFAULT_MAX_ENTRIES);
  assert.ok(ring.stats().bytes > 0.95 * DEFAULT_MAX_BYTES);
  assert.ok(ring.stats().evicted > 0);
  assert.equal(ring.has('w1:0'), false);
  assert.equal(ring.has('w1:30'), true);
});
