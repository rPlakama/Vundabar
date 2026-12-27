// Unit tests for AO3 tag chip-list normalization shared by the hub search
// form and tag-browse filters (`web/js/spaces/read/ao3_tag_list.js`).

import test from 'node:test';
import assert from 'node:assert/strict';

import {
  addAo3Tags,
  joinAo3Tags,
  parseAo3Tags,
  removeAo3Tag,
} from '../../web/js/spaces/read/ao3_tag_list.js';

test('parseAo3Tags splits commas, trims, and dedupes case-insensitively', () => {
  assert.deepEqual(parseAo3Tags(' Fluff, Angst , fluff, Slow Burn, '), ['Fluff', 'Angst', 'Slow Burn']);
  assert.deepEqual(parseAo3Tags(['Fluff', 'fluff, Angst']), ['Fluff', 'Angst']);
  assert.deepEqual(parseAo3Tags(''), []);
  assert.deepEqual(parseAo3Tags(null), []);
});

test('addAo3Tags and removeAo3Tag preserve order and normalize input', () => {
  const tags = addAo3Tags(['Fluff'], 'Angst, fluff');
  assert.deepEqual(tags, ['Fluff', 'Angst']);
  assert.deepEqual(removeAo3Tag(tags, 'FLUFF'), ['Angst']);
  assert.equal(joinAo3Tags(tags), 'Fluff, Angst');
  assert.equal(joinAo3Tags([]), '');
});
