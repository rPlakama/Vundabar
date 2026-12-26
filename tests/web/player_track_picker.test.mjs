// Node tests for Phase 5 subtitle UI glue: `track_picker.js` pure helpers
// (burn-in selectable, loading/retryable error notes) and `player_actions.js`
// subtitle toggle / offset / caption-style burn-in behaviour.

import test from 'node:test';
import assert from 'node:assert/strict';

import {
  subtitleAvailability,
  subtitleLabel,
  subtitleOptionMeta,
} from '../../web/js/player/track_picker.js';
import { createPlayerActions } from '../../web/js/player/player_actions.js';

// --- track_picker helpers ---------------------------------------------------

test('subtitle picker helpers keep burn-in/error tracks clickable and show loading notes', () => {
  const vtt = { index: 2, title: 'English', language: 'en', codec: 'srt', url: '/subs/2' };
  const burnIn = { index: 3, title: 'Signs', language: 'en', codec: 'pgs', requires_burn_in: true, url: '/subs/3' };

  assert.deepEqual(subtitleAvailability(vtt, {}, []), { disabled: false, note: '' });
  assert.deepEqual(subtitleAvailability(burnIn, {}, []), { disabled: false, note: 'Burn-in (server transcode)' });
  assert.deepEqual(subtitleAvailability(vtt, {}, [2]), { disabled: false, note: 'Loading…' });
  assert.deepEqual(subtitleAvailability(vtt, {}, new Set([2])), { disabled: false, note: 'Loading…' });
  const error = 'Subtitle track "English" could not be loaded (HTTP 404).';
  assert.deepEqual(subtitleAvailability(vtt, { 2: error }, []), {
    disabled: false,
    note: `${error} Retry`,
  });

  assert.equal(subtitleOptionMeta(burnIn, {}, []), 'English · PGS · Burn-in (server transcode)');
  assert.equal(subtitleOptionMeta(vtt, {}, []), 'English · SRT');
  assert.equal(subtitleOptionMeta(vtt, {}, [2]), 'English · SRT · Loading…');
  assert.equal(subtitleOptionMeta(vtt, { 2: error }, []), `English · SRT · ${error} Retry`);
  assert.equal(subtitleLabel({ title: 'Signs', language: 'en', index: 3 }), 'Signs');
  assert.equal(subtitleLabel({ index: 7 }), 'Subtitle 7');
  assert.equal(subtitleLabel({ language: 'und', index: 8 }), 'Subtitle 8');
});

// --- player_actions ---------------------------------------------------------

function makeActions({ tracks, errors = {}, loading = [], selectedSubtitle = null } = {}) {
  const state = {
    audioStreams: [],
    subtitleTracks: tracks,
    subtitleErrors: errors,
    subtitleLoading: loading,
    selectedAudio: null,
    selectedSubtitle,
    switching: false,
  };
  const calls = { selectSubtitle: [], osd: [], setSubtitleOffset: [] };
  const stage = { dataset: {} };
  const engine = {
    selectSubtitle(index) {
      calls.selectSubtitle.push(index);
      state.selectedSubtitle = index;
      return index;
    },
    setSubtitleOffset(ms) {
      calls.setSubtitleOffset.push(ms);
    },
  };
  const actions = createPlayerActions({
    stage,
    getEngine: () => engine,
    getDetail: () => ({ chapters: [] }),
    getTrackState: () => state,
    showOsd: (text) => calls.osd.push(text),
    revealControls: () => {},
    scheduleIdle: () => {},
    setStats: () => {},
    pipSupported: () => false,
    togglePip: () => {},
    navigate: () => {},
  });
  return { actions, state, calls, stage, engine };
}

test('toggleSubtitles prefers text tracks, falls back to burn-in and turns any selection off', () => {
  const text = { index: 2, title: 'English', language: 'en', codec: 'subrip' };
  const burnIn = { index: 3, title: 'Signs', language: 'en', codec: 'pgs', requires_burn_in: true, is_default: true };
  const harness = makeActions({ tracks: [text, burnIn] });
  harness.actions.toggleSubtitles();
  assert.deepEqual(harness.calls.selectSubtitle, [2]);
  assert.deepEqual(harness.calls.osd, ['Subtitles on']);
  assert.equal(harness.state.selectedSubtitle, 2);
  harness.actions.toggleSubtitles();
  assert.deepEqual(harness.calls.selectSubtitle, [2, null]);
  assert.deepEqual(harness.calls.osd, ['Subtitles on', 'Subtitles off']);
  assert.equal(harness.state.selectedSubtitle, null);

  // Burn-in-only list: selected as fallback, then toggled off.
  const burnOnly = makeActions({ tracks: [burnIn] });
  burnOnly.actions.toggleSubtitles();
  assert.deepEqual(burnOnly.calls.selectSubtitle, [3]);
  assert.deepEqual(burnOnly.calls.osd, ['Subtitles on']);
  burnOnly.actions.toggleSubtitles();
  assert.deepEqual(burnOnly.calls.selectSubtitle, [3, null]);
  assert.deepEqual(burnOnly.calls.osd, ['Subtitles on', 'Subtitles off']);
});

test('toggleSubtitles skips errored tracks and reports when nothing is usable', () => {
  const text = { index: 2, title: 'English', codec: 'subrip' };
  const burnIn = { index: 3, title: 'Signs', codec: 'pgs', requires_burn_in: true };
  const errored = { 2: 'Subtitle track "English" could not be loaded (HTTP 503).' };

  const a = makeActions({ tracks: [text, burnIn], errors: errored });
  a.actions.toggleSubtitles();
  assert.deepEqual(a.calls.selectSubtitle, [3]);
  assert.deepEqual(a.calls.osd, ['Subtitles on']);

  const b = makeActions({ tracks: [text], errors: errored });
  b.actions.toggleSubtitles();
  assert.deepEqual(b.calls.selectSubtitle, []);
  assert.deepEqual(b.calls.osd, ['No text subtitles available']);

  const c = makeActions({ tracks: [] });
  c.actions.toggleSubtitles();
  assert.deepEqual(c.calls.selectSubtitle, []);
  assert.deepEqual(c.calls.osd, ['No text subtitles available']);
});

test('toggleSubtitles remembers the last text track and ignores remembered burn-in when text exists', () => {
  const text2 = { index: 2, title: 'English', codec: 'subrip' };
  const text4 = { index: 4, title: 'French', codec: 'subrip', is_default: true };
  const burnIn = { index: 3, title: 'Signs', codec: 'pgs', requires_burn_in: true };

  const a = makeActions({ tracks: [text2, text4, burnIn], selectedSubtitle: 2 });
  a.actions.noteTracksChanged();
  a.state.selectedSubtitle = null;
  a.actions.toggleSubtitles();
  assert.deepEqual(a.calls.selectSubtitle, [2], 'remembered non-default text track wins');

  const b = makeActions({ tracks: [text2, text4, burnIn], selectedSubtitle: 3 });
  b.actions.noteTracksChanged();
  b.state.selectedSubtitle = null;
  b.actions.toggleSubtitles();
  assert.deepEqual(b.calls.selectSubtitle, [4], 'default text track beats remembered burn-in');

  const c = makeActions({ tracks: [burnIn], selectedSubtitle: 3 });
  c.actions.noteTracksChanged();
  c.state.selectedSubtitle = null;
  c.actions.toggleSubtitles();
  assert.deepEqual(c.calls.selectSubtitle, [3], 'remembered burn-in is reused when no text track exists');
});

test('offset and caption style are guarded while burn-in is selected and unchanged for text tracks', () => {
  const text = { index: 2, title: 'English', language: 'en', codec: 'subrip' };
  const burnIn = { index: 3, title: 'Signs', language: 'en', codec: 'pgs', requires_burn_in: true };

  const burn = makeActions({ tracks: [text, burnIn], selectedSubtitle: 3 });
  burn.actions.adjustSubtitleOffset(100);
  assert.deepEqual(burn.calls.setSubtitleOffset, []);
  assert.match(burn.calls.osd.at(-1), /Burn-in/i);
  assert.equal(burn.actions.getDevicePrefs().subtitleOffsetMs, 0);
  burn.actions.setSubtitleStyle('large');
  assert.match(burn.calls.osd.at(-1), /Burn-in/i);
  assert.equal(burn.actions.getDevicePrefs().subtitleStyle, 'system');
  assert.equal(burn.stage.dataset.subtitleStyle, undefined);

  const textSel = makeActions({ tracks: [text, burnIn], selectedSubtitle: 2 });
  textSel.actions.adjustSubtitleOffset(100);
  assert.deepEqual(textSel.calls.setSubtitleOffset, [100]);
  assert.equal(textSel.actions.getDevicePrefs().subtitleOffsetMs, 100);
  assert.equal(textSel.calls.osd.at(-1), 'Subtitles delayed by 100 ms');
  textSel.actions.adjustSubtitleOffset(-100);
  assert.deepEqual(textSel.calls.setSubtitleOffset, [100, 0]);
  assert.equal(textSel.calls.osd.at(-1), 'Subtitle timing reset');
  textSel.actions.setSubtitleStyle('large');
  assert.equal(textSel.actions.getDevicePrefs().subtitleStyle, 'large');
  assert.equal(textSel.stage.dataset.subtitleStyle, 'large');
  assert.equal(textSel.calls.osd.at(-1), 'Caption style: Large');
});
