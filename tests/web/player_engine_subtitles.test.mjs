// Node tests for PlaybackEngine ↔ TrackController subtitle interaction:
// burn-in (PGS/VobSub) toggles renegotiate PlaybackInfo, text↔text/off switches
// stay in place, fonts reach TrackController, failed tracks are retryable and
// `_tracksPayload` carries loading/error state.

import test from 'node:test';
import assert from 'node:assert/strict';

import { applySourceInfo } from '../../web/js/player/player_negotiation.js';
import {
  BURN_IN_TRACK,
  TEXT_TRACK,
  TEXT_TRACK_2,
  createHlsModule,
  fakeProgress,
  fakeSession,
  fakeTracks,
  flush,
  hlsInfo,
  playingEngine,
  spyNegotiate,
} from './player_engine_support.mjs';

// --- Subtitle interaction (burn-in) ------------------------------------------

test('selectSubtitle: burn-in toggles renegotiate, text↔text and text↔off do not', async () => {
  const info = hlsInfo({ subtitle_tracks: [TEXT_TRACK, BURN_IN_TRACK, TEXT_TRACK_2], selected_subtitle_index: 2 });
  const { engine, events } = playingEngine({ info });
  engine.selectedSubtitle = 2;
  engine._burnInIndex = null;
  engine._tracks.selected = 2;
  const negotiated = spyNegotiate(engine);

  // text -> text: in-place TrackController switch only
  assert.equal(engine.selectSubtitle(4), 4);
  await flush();
  assert.equal(negotiated.length, 0);
  assert.deepEqual(engine._tracks.calls.at(-1), ['select', 4]);
  assert.equal(engine._burnInIndex, null);

  // text -> off
  assert.equal(engine.selectSubtitle(null), null);
  await flush();
  assert.equal(negotiated.length, 0);
  assert.deepEqual(engine._tracks.calls.at(-1), ['select', null]);

  // off -> burn-in: renegotiate with the burn-in stream index
  assert.equal(engine.selectSubtitle(3), 3);
  await flush();
  assert.equal(negotiated.length, 1);
  assert.equal(negotiated[0].reason, 'subtitle');
  assert.equal(negotiated[0].subtitleIndex, 3);
  assert.equal(negotiated[0].startPositionMs, 42_000);
  assert.equal(negotiated[0].play, true);
  assert.equal(engine._burnInIndex, 3);
  assert.deepEqual(engine._tracks.calls.at(-1), ['select', 3]);
  // The selected burn-in index is reported to the UI immediately.
  const tracksEvent = events.filter(([type]) => type === 'tracks').at(-1);
  assert.equal(tracksEvent[1].selectedSubtitle, 3);

  // burn-in -> text: renegotiate with the text stream index so the server
  // restores Direct Play / Remux.
  assert.equal(engine.selectSubtitle(2), 2);
  await flush();
  assert.equal(negotiated.length, 2);
  assert.equal(negotiated[1].reason, 'subtitle');
  assert.equal(negotiated[1].subtitleIndex, 2);
  assert.equal(engine._burnInIndex, null);

  // burn-in -> off: renegotiate with -1
  engine.selectedSubtitle = 3;
  engine._burnInIndex = 3;
  assert.equal(engine.selectSubtitle(null), null);
  await flush();
  assert.equal(negotiated.length, 3);
  assert.equal(negotiated[2].subtitleIndex, -1);
  assert.equal(engine._burnInIndex, null);
});

test('selectSubtitle supersedes an in-flight burn-in switch (burn-in click immediately followed by Off)', async () => {
  const info = hlsInfo({ subtitle_tracks: [TEXT_TRACK, BURN_IN_TRACK], selected_subtitle_index: 2 });
  const { engine } = playingEngine({ info });
  engine._tracks.selected = 2;
  const negotiated = spyNegotiate(engine);

  assert.equal(engine.selectSubtitle(3), 3);
  assert.equal(engine.selectedSubtitle, 3);
  assert.equal(engine._burnInIndex, 3);
  assert.equal(engine.selectSubtitle(null), null, 'Off must not be swallowed by the in-flight burn-in switch');
  assert.equal(engine.selectedSubtitle, null);
  assert.equal(engine._burnInIndex, null);
  await flush();

  assert.equal(negotiated.length, 2);
  assert.equal(negotiated[0].reason, 'subtitle');
  assert.equal(negotiated[0].subtitleIndex, 3);
  assert.equal(negotiated[1].reason, 'subtitle');
  assert.equal(negotiated[1].subtitleIndex, -1);
  assert.equal(engine._burnInIndex, null);
});

test('selectSubtitle during an in-flight negotiation renegotiates so the newer index wins', async () => {
  const info = hlsInfo({ subtitle_tracks: [TEXT_TRACK, BURN_IN_TRACK, TEXT_TRACK_2], selected_subtitle_index: 3 });
  const { engine } = playingEngine({ info });
  engine._tracks.selected = 3;
  const negotiated = spyNegotiate(engine);

  // burn-in active -> click text 2 (renegotiation in flight) -> immediately pick text 4
  assert.equal(engine.selectSubtitle(2), 2);
  engine._loading = true;
  engine.state = 'loading';
  assert.equal(engine.selectSubtitle(4), 4);
  await flush();

  assert.equal(negotiated.length, 2);
  assert.equal(negotiated[0].subtitleIndex, 2);
  assert.equal(negotiated[1].subtitleIndex, 4, 'the in-flight response carries the older index; renegotiate');
  assert.equal(negotiated[1].reason, 'subtitle');
  assert.equal(engine.selectedSubtitle, 4);
});

test('selectSubtitle ignores unknown indices and treats undefined as "no change"', () => {
  const info = hlsInfo({ subtitle_tracks: [TEXT_TRACK, BURN_IN_TRACK], selected_subtitle_index: 2 });
  const { engine } = playingEngine({ info });
  engine._tracks.selected = 2;
  const negotiated = spyNegotiate(engine);
  const selectCallsBefore = engine._tracks.calls.length;

  assert.equal(engine.selectSubtitle(99), 2, 'unknown index returns the current selection');
  assert.equal(engine.selectSubtitle(undefined), 2, 'undefined returns the current selection');
  assert.equal(engine._tracks.calls.length, selectCallsBefore, 'no TrackController call for ignored requests');

  assert.equal(engine.selectSubtitle(2), 2, 'same active index is a no-op');
  assert.equal(engine._tracks.calls.length, selectCallsBefore, 'same-index selection does not reload');
  assert.equal(negotiated.length, 0);
});

test('a previously failed subtitle track can be re-selected to retry (no permanent lockout)', () => {
  const info = hlsInfo({ subtitle_tracks: [TEXT_TRACK, TEXT_TRACK_2], selected_subtitle_index: 2 });
  const { engine } = playingEngine({ info });
  engine._tracks.selected = 2;
  const negotiated = spyNegotiate(engine);
  const callsBefore = engine._tracks.calls.length;

  // Simulate a transient failure on the selected track: engine clears it.
  engine._tracks.errors.set(2, 'HTTP 500');
  engine._handleSubtitleTrackError(2, 'Subtitle track "English" could not be loaded (HTTP 500).');
  assert.equal(engine.selectedSubtitle, null);
  assert.equal(engine._tracks.selected, null);
  assert.equal(engine._tracks.errors.has(2), true);

  // Re-selecting the track clears its error and asks TrackController to load again.
  assert.equal(engine.selectSubtitle(2), 2);
  assert.equal(engine._tracks.errors.has(2), false, 'stale error is cleared for the retry');
  assert.equal(engine._tracks.selected, 2);
  assert.deepEqual(engine._tracks.calls.at(-1), ['select', 2]);
  assert.ok(engine._tracks.calls.length > callsBefore);
  assert.equal(negotiated.length, 0, 'text retry does not renegotiate PlaybackInfo');

  // A background track that failed can also be retried.
  engine._tracks.errors.set(4, 'HTTP 503');
  assert.equal(engine.selectSubtitle(4), 4);
  assert.equal(engine._tracks.errors.has(4), false);
  assert.equal(engine._tracks.selected, 4);
});

test('applySourceInfo accepts a burn-in selection returned by the server and passes fonts to TrackController', async () => {
  const hlsModule = createHlsModule();
  const { engine, video } = playingEngine({ info: null });
  engine._hlsModule = hlsModule;
  engine._tracks = fakeTracks();
  engine._session = fakeSession(null);
  engine._loading = true;
  engine.state = 'loading';
  engine.playIntent = true;
  const fonts = [{ index: 0, file_name: 'Anime.ttf', mime_type: 'font/ttf', url: '/api/v1/watch/fonts/70/0' }];
  const info = hlsInfo({ selected_subtitle_index: 3, subtitle_tracks: [TEXT_TRACK, BURN_IN_TRACK], fonts });

  const applied = applySourceInfo(engine, info, { startPositionMs: 0, token: engine._token, epoch: engine._seekEpoch });
  await flush();
  assert.equal(hlsModule.instances.length, 1);
  video.readyState = 3;
  video.emit('canplay');
  await applied;

  assert.equal(engine.selectedSubtitle, 3, 'burn-in selection is preserved');
  assert.equal(engine._burnInIndex, 3);
  assert.equal(engine.mode, 'hls-js');
  const setCall = engine._tracks.calls.find(([name]) => name === 'setTracks');
  assert.ok(setCall, 'TrackController.setTracks called');
  assert.equal(setCall[1], 3);
  assert.deepEqual(setCall[2], { fonts });
  assert.equal(engine.selectedAudio, 1);
  assert.equal(engine.getStats().burnIn, 3);
  assert.equal('baseMs' in engine.getStats(), false, 'stats no longer expose rebasing');
  assert.equal(engine.getStats().mode, 'hls-js');
});

test('_tracksPayload carries subtitleErrors and subtitleLoading', () => {
  const info = hlsInfo({ subtitle_tracks: [TEXT_TRACK, BURN_IN_TRACK], selected_subtitle_index: 2 });
  const { engine } = playingEngine({ info });
  engine.selectedSubtitle = 2;
  engine._tracks.errors.set(2, 'HTTP 500');
  engine._tracks.loading.add(4);
  const payload = engine._tracksPayload({ switching: true });
  assert.deepEqual(payload.subtitleErrors, { 2: 'HTTP 500' });
  assert.deepEqual(payload.subtitleLoading, [4]);
  assert.equal(payload.selectedSubtitle, 2);
  assert.equal(payload.switching, true);
  assert.equal(payload.subtitleTracks.length, 2);
});

test('track load errors clear the selection only for the selected track', () => {
  const info = hlsInfo({ subtitle_tracks: [TEXT_TRACK, TEXT_TRACK_2], selected_subtitle_index: 2 });
  const { engine, events } = playingEngine({ info });
  engine.selectedSubtitle = 2;
  engine._tracks.selected = 2;

  // Background track failure: selection is untouched, tracks event emitted.
  engine._handleSubtitleTrackError(4, 'HTTP 500');
  assert.equal(engine.selectedSubtitle, 2);
  assert.equal(events.filter(([type]) => type === 'notice').length, 0);
  assert.equal(events.filter(([type]) => type === 'tracks').length, 1);

  // Selected track failure: clear selection, deselect in TrackController, notify.
  engine._handleSubtitleTrackError(2, 'Subtitle track could not be loaded (HTTP 500).');
  assert.equal(engine.selectedSubtitle, null);
  assert.equal(engine._burnInIndex, null);
  assert.equal(engine._tracks.selected, null);
  const notice = events.find(([type]) => type === 'notice');
  assert.ok(notice);
  assert.match(notice[1].message, /could not be loaded/);
  assert.equal(events.filter(([type]) => type === 'tracks').length, 2);
});
