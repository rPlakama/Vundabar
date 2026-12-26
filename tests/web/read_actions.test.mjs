// Unit tests for Read Space Mark as Read / chapter completion helpers.

import test from 'node:test';
import assert from 'node:assert/strict';

import {
  READ_COMPLETE_THRESHOLD_PCT,
  isWorkRead,
  isChapterRead,
  markReadPayload,
} from '../../web/js/spaces/read/read_actions.js';

test('isWorkRead recognises >= 99.5% progress_pct and 0..1 progress.pct', () => {
  assert.equal(READ_COMPLETE_THRESHOLD_PCT, 99.5);
  assert.equal(isWorkRead(null), false);
  assert.equal(isWorkRead({ progress_pct: 0 }), false);
  assert.equal(isWorkRead({ progress_pct: 99.4 }), false);
  assert.equal(isWorkRead({ progress_pct: 99.5 }), true);
  assert.equal(isWorkRead({ progress_pct: 100 }), true);
  assert.equal(isWorkRead({ progress: { pct: 0.99 } }), false);
  assert.equal(isWorkRead({ progress: { pct: 0.995 } }), true);
  assert.equal(isWorkRead({ progress: { pct: 1 } }), true);
});

test('isChapterRead marks earlier chapters read and all chapters when work is completed', () => {
  const partial = { progress_pct: 40, progress: { chapter_idx: 3, pct: 0.4 } };
  assert.equal(isChapterRead(partial, 0), true);
  assert.equal(isChapterRead(partial, 2), true);
  assert.equal(isChapterRead(partial, 3), false);
  assert.equal(isChapterRead(partial, 4), false);

  const done = { progress_pct: 100, progress: { chapter_idx: 0, pct: 1 } };
  assert.equal(isChapterRead(done, 0), true);
  assert.equal(isChapterRead(done, 9), true);
});

test('markReadPayload targets last page for fixed-page works and last chapter for reflowable works', () => {
  assert.deepEqual(
    markReadPayload({ kind: 'manga', format: 'cbz', page_count: 120, chapter_count: 1 }),
    { chapter_idx: 0, page_idx: 119, block_idx: 0, char_offset: 0, pct: 1 },
  );
  assert.deepEqual(
    markReadPayload({ kind: 'novels', format: 'epub', page_count: 0, chapter_count: 24 }),
    { chapter_idx: 23, page_idx: 0, block_idx: 0, char_offset: 0, pct: 1 },
  );
  assert.deepEqual(
    markReadPayload({ kind: 'books', format: 'epub' }),
    { chapter_idx: 0, page_idx: 0, block_idx: 0, char_offset: 0, pct: 1 },
  );
});
