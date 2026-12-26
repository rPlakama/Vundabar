// Unit tests for the shared Read/Watch search-query helpers
// (`web/js/core/search_query.js`): chip label formatting and directive removal
// must mirror the server's `parse_query` rules for quoted multi-word names,
// free-text quotes, unclosed quotes and include/exclude separation.

import test from 'node:test';
import assert from 'node:assert/strict';

import {
  formatTagToken,
  normalizeQuery,
  quoteTag,
  stripTagToken,
} from '../../web/js/core/search_query.js';

test('normalizeQuery trims and collapses whitespace', () => {
  assert.equal(normalizeQuery('  frieren   @fantasy\t!@harem '), 'frieren @fantasy !@harem');
  assert.equal(normalizeQuery(null), '');
  assert.equal(normalizeQuery(undefined), '');
  assert.equal(normalizeQuery(42), '42');
});

test('formatTagToken quotes multi-word names and keeps single words bare', () => {
  assert.equal(quoteTag('fantasy'), 'fantasy');
  assert.equal(quoteTag('Watch A'), '"Watch A"');
  assert.equal(formatTagToken('action'), '@action');
  assert.equal(formatTagToken('science fiction'), '@"science fiction"');
  assert.equal(formatTagToken('Watch A', false), '@"Watch A"');
  assert.equal(formatTagToken('Read B', true), '!@"Read B"');
  assert.equal(formatTagToken('slow burn', true), '!@"slow burn"');
  assert.equal(formatTagToken('ao3'), '@ao3');
});

test('stripTagToken removes a quoted multi-word include and keeps other directives', () => {
  assert.equal(stripTagToken('@"Watch A" @action', 'watch a', false), '@action');
  assert.equal(stripTagToken('!@"Read B" @action', 'read b', true), '@action');
  assert.equal(
    stripTagToken('@action @"Watch A" "science fiction"', 'watch a', false),
    '@action "science fiction"',
  );
  assert.equal(stripTagToken('@"Watch A"', 'watch a', false), '');
});

test('stripTagToken keeps the same tag in the other list and removes duplicates of its kind', () => {
  assert.equal(stripTagToken('@tag !@tag', 'tag', false), '!@tag');
  assert.equal(stripTagToken('@tag !@tag', 'tag', true), '@tag');
  assert.equal(stripTagToken('@tag @tag text', 'tag', false), 'text');
  assert.equal(stripTagToken('@tag @tag text', 'other', false), '@tag @tag text');
  assert.equal(
    stripTagToken('@"science fiction" @"science fiction" book', 'science fiction', false),
    'book',
  );
});

test('stripTagToken preserves free-text quoting and non-matching tokens verbatim', () => {
  assert.equal(
    stripTagToken('@"Watch A" "science fiction" @tag', 'watch a', false),
    '"science fiction" @tag',
  );
  assert.equal(
    stripTagToken('email@example.com !important foo@bar @action', 'action', false),
    'email@example.com !important foo@bar',
  );
  // The unclosed free-text quote swallows `@action` as text; nothing matches.
  assert.equal(
    stripTagToken('unclosed "free text @action', 'action', false),
    'unclosed "free text @action',
  );
});

test('stripTagToken treats unclosed quoted tags as one directive and matches case-insensitively', () => {
  assert.equal(stripTagToken('@"Watch A', 'watch a', false), '');
  assert.equal(stripTagToken('@"Watch A" @action', 'watch a', false), '@action');
  assert.equal(stripTagToken('@"WATCH A" @action', 'watch a', false), '@action');
  assert.equal(stripTagToken('!@"Read B" @action', 'read b', false), '!@"Read B" @action');
  assert.equal(stripTagToken('@action !@"Read B"', 'read b', true), '@action');
});

test('stripTagToken normalises surrounding whitespace and tolerates empty input', () => {
  assert.equal(stripTagToken('   @action   !@"slow burn"   foo  ', 'slow burn', true), '@action foo');
  assert.equal(stripTagToken('  @tag  ', 'tag', false), '');
  assert.equal(stripTagToken('', 'tag', false), '');
  assert.equal(stripTagToken(null, 'tag', false), '');
  assert.equal(stripTagToken('@tag', undefined, false), '@tag');
});

test('formatTagToken labels round-trip through stripTagToken', () => {
  const includeLabel = formatTagToken('watch a', false);
  const excludeLabel = formatTagToken('read b', true);
  assert.equal(includeLabel, '@"watch a"');
  assert.equal(excludeLabel, '!@"read b"');
  assert.equal(stripTagToken(`${includeLabel} ${excludeLabel} frieren`, 'watch a', false), '!@"read b" frieren');
  assert.equal(stripTagToken(`${includeLabel} ${excludeLabel} frieren`, 'read b', true), '@"watch a" frieren');
});
