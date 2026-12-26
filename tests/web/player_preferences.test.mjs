import test from 'node:test';
import assert from 'node:assert/strict';

import {
  buildTrackHandoff,
  consumeTrackHandoff,
  getDevicePreferences,
  normalizeDevicePreferences,
  normalizeLanguage,
  normalizePlaybackPreferences,
  normalizeSubtitleMode,
  updateDevicePreferences,
  writeTrackHandoff,
} from '../../web/js/player/player_preferences.js';

function memoryStorage() {
  const map = new Map();
  return {
    getItem: (key) => (map.has(key) ? map.get(key) : null),
    setItem: (key, value) => map.set(key, String(value)),
    removeItem: (key) => map.delete(key),
    clear: () => map.clear(),
  };
}

globalThis.localStorage = memoryStorage();
globalThis.sessionStorage = memoryStorage();

test('language tags normalize to lowercase BCP-47-like values', () => {
  assert.equal(normalizeLanguage(' PT_br '), 'pt-br');
  assert.equal(normalizeLanguage('EN'), 'en');
  assert.equal(normalizeLanguage('english'), 'english');
  assert.equal(normalizeLanguage('zh-Hant-TW'), 'zh-hant-tw');
  assert.equal(normalizeLanguage(''), null);
  assert.equal(normalizeLanguage('   '), null);
  assert.equal(normalizeLanguage('e'), null);
  assert.equal(normalizeLanguage('en--us'), null);
  assert.equal(normalizeLanguage('en/us'), null);
});

test('subtitle modes fall back to auto and preferences preserve booleans', () => {
  assert.equal(normalizeSubtitleMode('FORCED'), 'forced');
  assert.equal(normalizeSubtitleMode('off'), 'off');
  assert.equal(normalizeSubtitleMode('nonsense'), 'auto');
  assert.deepEqual(normalizePlaybackPreferences({}), {
    audio_language: null,
    subtitle_language: null,
    subtitle_mode: 'auto',
    auto_play_next: true,
  });
  const prefs = normalizePlaybackPreferences({
    audio_language: 'JA',
    subtitle_language: 'pt_BR',
    subtitle_mode: 'always',
    auto_play_next: false,
  });
  assert.equal(prefs.audio_language, 'ja');
  assert.equal(prefs.subtitle_language, 'pt-br');
  assert.equal(prefs.subtitle_mode, 'always');
  assert.equal(prefs.auto_play_next, false);
});

test('device preferences clamp, round and validate fields', () => {
  assert.deepEqual(normalizeDevicePreferences({}), {
    volume: 1,
    muted: false,
    qualityCap: 0,
    subtitleOffsetMs: 0,
    subtitleStyle: 'system',
    subtitleTextSize: 'normal',
    subtitleTextWeight: 'normal',
    subtitleFontFamily: 'default',
    subtitleTextColor: 'white',
    subtitleEdgeStyle: 'drop_shadow',
    subtitleBackground: 'semi',
    subtitlePosition: 'bottom',
    preferPlainSubtitles: false,
  });
  const normalized = normalizeDevicePreferences({
    volume: 4,
    muted: 1,
    qualityCap: 720,
    subtitleOffsetMs: 149,
    subtitleStyle: 'custom',
    subtitleTextSize: 'extra_large',
    subtitleTextWeight: 'bold',
    subtitleFontFamily: 'serif',
    subtitleTextColor: 'yellow',
    subtitleEdgeStyle: 'outline',
    subtitleBackground: 'black',
    subtitlePosition: 'top',
    preferPlainSubtitles: 1,
  });
  assert.equal(normalized.volume, 1);
  assert.equal(normalized.muted, true);
  assert.equal(normalized.qualityCap, 720);
  assert.equal(normalized.subtitleOffsetMs, 100);
  assert.equal(normalized.subtitleStyle, 'custom');
  assert.equal(normalized.subtitleTextSize, 'extra_large');
  assert.equal(normalized.subtitleTextWeight, 'bold');
  assert.equal(normalized.subtitleFontFamily, 'serif');
  assert.equal(normalized.subtitleTextColor, 'yellow');
  assert.equal(normalized.subtitleEdgeStyle, 'outline');
  assert.equal(normalized.subtitleBackground, 'black');
  assert.equal(normalized.subtitlePosition, 'top');
  assert.equal(normalized.preferPlainSubtitles, true);
  assert.equal(normalizeDevicePreferences({ subtitleOffsetMs: 99_999 }).subtitleOffsetMs, 10_000);
  assert.equal(normalizeDevicePreferences({ subtitleOffsetMs: -99_999 }).subtitleOffsetMs, -10_000);
  assert.equal(normalizeDevicePreferences({ qualityCap: 999, subtitleStyle: 'huge' }).qualityCap, 0);
  assert.equal(normalizeDevicePreferences({ subtitleStyle: 'huge' }).subtitleStyle, 'system');
  assert.equal(normalizeDevicePreferences({ subtitleTextColor: 'neon', subtitlePosition: 'moon' }).subtitleTextColor, 'white');
  assert.equal(normalizeDevicePreferences({ subtitlePosition: 'moon' }).subtitlePosition, 'bottom');
});

test('device preference updates merge over the stored value', () => {
  globalThis.localStorage.clear();
  const first = updateDevicePreferences({ qualityCap: 480 });
  assert.equal(first.qualityCap, 480);
  const second = updateDevicePreferences({ volume: 0.35 });
  assert.equal(second.qualityCap, 480);
  assert.equal(second.volume, 0.35);
  assert.deepEqual(getDevicePreferences(), second);
});

test('track handoff preserves absent keys and is consumed once', () => {
  globalThis.sessionStorage.clear();
  writeTrackHandoff({ subtitle_mode: 'off' });
  const first = consumeTrackHandoff();
  assert.deepEqual(first, { subtitle_mode: 'off' });
  assert.equal(Object.prototype.hasOwnProperty.call(first, 'audio_language'), false);
  assert.equal(Object.prototype.hasOwnProperty.call(first, 'subtitle_language'), false);
  assert.equal(consumeTrackHandoff(), null);

  writeTrackHandoff({ audio_language: 'JA', subtitle_language: null, subtitle_mode: 'forced' });
  assert.deepEqual(consumeTrackHandoff(), {
    audio_language: 'ja',
    subtitle_language: null,
    subtitle_mode: 'forced',
  });

  writeTrackHandoff({});
  assert.equal(consumeTrackHandoff(), null);
  writeTrackHandoff({ audio_language: 'en' });
  writeTrackHandoff(null);
  assert.equal(consumeTrackHandoff(), null);
});

test('track handoff builder composes manual choices over carried preferences', () => {
  const baseState = {
    audioStreams: [
      { index: 1, language: 'eng', is_default: true },
      { index: 2, language: 'jpn' },
    ],
    subtitleTracks: [
      { index: 4, language: 'eng', is_forced: false, is_default: true },
      { index: 5, language: 'eng', is_forced: true, is_default: false },
      { index: 6, language: 'fra', is_forced: false, is_default: false },
    ],
    selectedAudio: 2,
    selectedSubtitle: 5,
  };
  // Nothing carried or chosen → no handoff (account defaults keep applying).
  assert.equal(buildTrackHandoff({ trackState: baseState }), null);
  // Carried keys survive when no manual choice overrides them.
  assert.deepEqual(buildTrackHandoff({ carried: { audio_language: 'fr' }, trackState: baseState }), { audio_language: 'fr' });
  // Manual audio selection adds the chosen stream's language and overrides carried.
  assert.deepEqual(
    buildTrackHandoff({
      carried: { audio_language: 'fr', subtitle_mode: 'off' },
      manualAudio: true,
      trackState: baseState,
    }),
    { audio_language: 'jpn', subtitle_mode: 'off' },
  );
  // Manual subtitles: forced-only track → forced mode; default/non-forced → always.
  assert.deepEqual(
    buildTrackHandoff({ manualAudio: true, manualSubtitle: true, trackState: baseState }),
    { audio_language: 'jpn', subtitle_language: 'eng', subtitle_mode: 'forced' },
  );
  assert.deepEqual(
    buildTrackHandoff({ carried: { audio_language: 'jpn' }, manualSubtitle: true, trackState: { ...baseState, selectedSubtitle: 4 } }),
    { audio_language: 'jpn', subtitle_language: 'eng', subtitle_mode: 'always' },
  );
  // Explicit Off overrides carried subtitle settings while preserving audio.
  assert.deepEqual(
    buildTrackHandoff({
      carried: { audio_language: 'jpn', subtitle_language: 'eng', subtitle_mode: 'always' },
      manualSubtitle: true,
      trackState: { ...baseState, selectedSubtitle: null },
    }),
    { audio_language: 'jpn', subtitle_language: 'eng', subtitle_mode: 'off' },
  );
});
