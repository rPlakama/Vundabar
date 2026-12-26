// Shared fakes/helpers for the Phase 5 client subtitle Node tests.
//
// No DOM: fake video + fake TextTrack + stubbed VTTCue + deferred/response
// helpers. Each test file installs and restores the global VTTCue stub
// independently (`installFakeVTTCue()` + `after(restore)`) so test files stay
// isolated under `node --test` (per-file processes) and `node --test <file>`.

export class FakeVTTCue {
  constructor(startTime, endTime, text) {
    this.startTime = startTime;
    this.endTime = endTime;
    this.text = text;
    this.align = 'center';
    this.line = 'auto';
    this.lineAlign = 'start';
    this.position = 'auto';
    this.positionAlign = 'auto';
    this.size = 100;
    this.snapToLines = true;
    this.vertical = '';
  }
}

export class FakeTextTrack {
  constructor(kind, label, language) {
    this.kind = kind;
    this.label = label;
    this.language = language;
    this.mode = 'disabled';
    this.cues = [];
  }

  addCue(cue) {
    this.cues.push(cue);
  }

  removeCue(cue) {
    const index = this.cues.indexOf(cue);
    if (index >= 0) this.cues.splice(index, 1);
  }
}

export class FakeVideo {
  constructor(overrides = {}) {
    this.textTracks = [];
    this.currentTime = 0;
    this.paused = true;
    this.playbackRate = 1;
    this.parentNode = null;
    this.nextElementSibling = null;
    Object.assign(this, overrides);
  }

  addTextTrack(kind, label, language) {
    const track = new FakeTextTrack(kind, label, language);
    this.textTracks.push(track);
    return track;
  }

  addEventListener() {}
  removeEventListener() {}
}

/** Install the fake `VTTCue` global; returns a restore function for `after()`. */
export function installFakeVTTCue() {
  const previous = globalThis.VTTCue;
  globalThis.VTTCue = FakeVTTCue;
  return () => {
    if (previous === undefined) delete globalThis.VTTCue;
    else globalThis.VTTCue = previous;
  };
}

export const tick = (ms = 0) => new Promise((resolve) => setTimeout(resolve, ms));
export const flush = () => tick(0);

export async function waitFor(predicate, { timeoutMs = 1_500, intervalMs = 2 } = {}) {
  const started = Date.now();
  while (!predicate()) {
    if (Date.now() - started > timeoutMs) throw new Error('waitFor timed out');
    await tick(intervalMs);
  }
}

export function deferred() {
  let resolve;
  let reject;
  const promise = new Promise((res, rej) => {
    resolve = res;
    reject = rej;
  });
  return { promise, resolve, reject };
}

export function response(status, body = '') {
  return { ok: status >= 200 && status < 300, status, text: async () => body };
}

export const VTT_SAMPLE = [
  'WEBVTT',
  '',
  '00:00:01.000 --> 00:00:02.000',
  'Hello',
  '',
  '00:00:05.000 --> 00:00:06.500',
  'World',
  '',
].join('\n');

export const SETTINGS_VTT = [
  'WEBVTT',
  '',
  '00:00:01.000 --> 00:00:03.500 align:start position:10% line:85%',
  'Hello <i>world</i>',
  'Second line',
  '',
  '01:02.250 --> 01:04.000',
  'Short form',
  '',
].join('\n');

export function makeTracks() {
  return [
    { index: 2, language: 'en', title: 'English', codec: 'subrip', url: '/api/v1/watch/subtitles/1/2' },
    { index: 3, language: 'en', title: 'Signs', codec: 'pgs', requires_burn_in: true, url: '/api/v1/watch/subtitles/1/3' },
    {
      index: 4,
      language: 'ja',
      title: 'Japanese',
      codec: 'ass',
      url: '/api/v1/watch/subtitles/1/4',
      raw_url: '/api/v1/watch/subtitles/1/4?format=raw',
    },
  ];
}

export function twoVttTracks() {
  return [
    { index: 2, language: 'en', title: 'English', codec: 'subrip', url: '/api/v1/watch/subtitles/1/2' },
    { index: 5, language: 'fr', title: 'French', codec: 'subrip', url: '/api/v1/watch/subtitles/1/5' },
  ];
}

/** Injected `loadAssRenderer` fake that records params and renderer lifecycle. */
export function makeAssHarness() {
  const loaderCalls = [];
  const renderers = [];
  const loadAssRenderer = async (params) => {
    loaderCalls.push(params);
    const renderer = {
      offsetMs: 0,
      timeOffset: 0,
      setOffsetCalls: [],
      destroyed: 0,
      setOffset(ms) {
        this.offsetMs = ms;
        this.timeOffset = ms === 0 ? 0 : -ms / 1000;
        this.setOffsetCalls.push(ms);
      },
      destroy() {
        this.destroyed += 1;
      },
    };
    renderers.push(renderer);
    return renderer;
  };
  return { loaderCalls, renderers, loadAssRenderer };
}
