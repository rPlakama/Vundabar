// Node tests for pure player shortcut target guards.

import test from 'node:test';
import assert from 'node:assert/strict';

import {
  isEditableTarget,
  isNativeSpaceTarget,
} from '../../web/js/player/player_shortcuts.js';

function target(matches) {
  return {
    closest(selector) {
      return matches.some((token) => selector.includes(token)) ? {} : null;
    },
  };
}

test('Space is left to native buttons/links, and editable fields are ignored', () => {
  assert.equal(isNativeSpaceTarget(target(['button'])), true);
  assert.equal(isNativeSpaceTarget(target(['a[href]'])), true);
  assert.equal(isNativeSpaceTarget(target(['summary'])), true);
  assert.equal(isNativeSpaceTarget(target(['div'])), false);
  assert.equal(isNativeSpaceTarget(null), false);

  assert.equal(isEditableTarget(target(['input'])), true);
  assert.equal(isEditableTarget(target(['textarea'])), true);
  assert.equal(isEditableTarget(target(['select'])), true);
  assert.equal(isEditableTarget(target(['button'])), false);
});
