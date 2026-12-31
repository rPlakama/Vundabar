// Node tests for browser media capability probes (`player_capabilities.js`).

import test, { beforeEach } from 'node:test';
import assert from 'node:assert/strict';

import {
  invalidatePlaybackCapabilitiesCache,
  probePlaybackCapabilities,
  probeSupportedAudioCodecs,
  probeSupportedVideoCodecs,
} from '../../web/js/player/player_capabilities.js';

beforeEach(() => {
  invalidatePlaybackCapabilitiesCache();
});

function withWindow(mediaSource, fn) {
  const previous = globalThis.window;
  globalThis.window = mediaSource ? { MediaSource: mediaSource } : undefined;
  try {
    return fn();
  } finally {
    if (previous === undefined) delete globalThis.window;
    else globalThis.window = previous;
  }
}

test('detects codecs from MSE support and native canPlayType', () => {
  const mse = {
    isTypeSupported(mime) {
      return mime.includes('avc1.42E01E') || mime.includes('mp4a.40.2');
    },
  };
  const video = {
    canPlayType(mime) {
      return mime.includes('hvc1.1.6') ? 'probably' : '';
    },
  };
  withWindow(mse, () => {
    assert.deepEqual(probeSupportedVideoCodecs(video), ['h264', 'hevc']);
    assert.deepEqual(probeSupportedAudioCodecs(video), ['aac']);
    const caps = probePlaybackCapabilities(video);
    assert.equal(caps.supportsH264, true);
    assert.equal(caps.supportsAac, true);
    assert.equal(caps.canNativeHls, false);
    assert.equal(caps.canUseMse, true);
  });
});

test('does not assume H.264/AAC when the browser cannot decode them', () => {
  const video = { canPlayType: () => '' };
  withWindow(null, () => {
    assert.deepEqual(probeSupportedVideoCodecs(video), []);
    assert.deepEqual(probeSupportedAudioCodecs(video), []);
    const caps = probePlaybackCapabilities(video);
    assert.equal(caps.supportsH264, false);
    assert.equal(caps.supportsAac, false);
    assert.equal(caps.canNativeHls, false);
  });
});

test('detects native HLS and ignores throwing canPlayType', () => {
  const hlsVideo = {
    canPlayType(mime) {
      return mime === 'application/vnd.apple.mpegurl' ? 'maybe' : '';
    },
  };
  withWindow(null, () => {
    assert.equal(probePlaybackCapabilities(hlsVideo).canNativeHls, true);
  });
  invalidatePlaybackCapabilitiesCache();
  const throwingVideo = {
    canPlayType() {
      throw new Error('unsupported');
    },
  };
  withWindow(null, () => {
    const caps = probePlaybackCapabilities(throwingVideo);
    assert.equal(caps.canNativeHls, false);
    assert.deepEqual(caps.videoCodecs, []);
  });
});
