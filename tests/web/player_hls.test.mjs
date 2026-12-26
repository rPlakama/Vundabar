// Node tests for pure HLS playlist/budget helpers (`web/js/player/hls_mse.js`).

import test from 'node:test';
import assert from 'node:assert/strict';

import {
  HLS_AHEAD_MS,
  HLS_AHEAD_MIN_MS,
  HLS_BUFFER_BUDGET_BYTES,
  HLS_REBUFFER_RESUME_SEC,
  HLS_START_BUFFER_SEC,
  bufferTargetMs,
  parseHlsPlaylist,
  resolveUrl,
} from '../../web/js/player/hls_mse.js';

test('parses an fMP4 event playlist and resolves relative URIs', () => {
  const playlist = parseHlsPlaylist(
    [
      '#EXTM3U',
      '#EXT-X-VERSION:7',
      '#EXT-X-MAP:URI="init.mp4"',
      '#EXTINF:2.0,',
      'seg_00000.m4s',
      '#EXTINF:2.0,',
      'seg_00001.m4s',
      '#EXT-X-ENDLIST',
    ].join('\n'),
    'https://vundabar.test/api/v1/watch/stream/hls/s1/stream.m3u8',
  );
  assert.equal(playlist.ended, true);
  assert.equal(playlist.mapUrl, 'https://vundabar.test/api/v1/watch/stream/hls/s1/init.mp4');
  assert.equal(playlist.segments.length, 2);
  assert.equal(playlist.segments[1].url, 'https://vundabar.test/api/v1/watch/stream/hls/s1/seg_00001.m4s');
  assert.equal(playlist.segments[1].duration, 2);
});

test('growing playlists report no ENDLIST yet and ignore malformed comments', () => {
  const playlist = parseHlsPlaylist('#EXTM3U\n#EXT-X-MAP:URI="init.mp4"\n#EXTINF:1.5,\nseg_00000.m4s\n#EXT-X-PROGRAM-DATE-TIME:2026-01-01T00:00:00Z\n', 'https://v.test/s/stream.m3u8');
  assert.equal(playlist.ended, false);
  assert.equal(playlist.segments.length, 1);
  assert.equal(playlist.segments[0].duration, 1.5);
  assert.deepEqual(parseHlsPlaylist('', 'https://v.test/x.m3u8'), {
    mapUrl: null,
    segments: [],
    ended: false,
    mediaSequence: 0,
  });
  const sequenced = parseHlsPlaylist(
    '#EXTM3U\n#EXT-X-MEDIA-SEQUENCE:12\n#EXTINF:4.0,\nseg_00012.m4s\n#EXTINF:4.0,\nseg_00013.m4s\n',
    'https://v.test/s/stream.m3u8',
  );
  assert.equal(sequenced.mediaSequence, 12);
  assert.deepEqual(sequenced.segments.map((s) => s.seq), [12, 13]);
  assert.equal(resolveUrl('seg.m4s', 'https://v.test/a/b.m3u8'), 'https://v.test/a/seg.m4s');
});

test('buffer target respects both time and byte budgets', () => {
  assert.equal(bufferTargetMs(0), HLS_AHEAD_MS);
  assert.equal(bufferTargetMs(1000), HLS_AHEAD_MS);
  assert.equal(bufferTargetMs(HLS_BUFFER_BUDGET_BYTES / 12), 12_000);
  assert.equal(bufferTargetMs(HLS_BUFFER_BUDGET_BYTES), HLS_AHEAD_MIN_MS);
  assert.ok(HLS_AHEAD_MIN_MS < HLS_AHEAD_MS);
  assert.ok(HLS_START_BUFFER_SEC >= 3 && HLS_REBUFFER_RESUME_SEC >= 2);
});
