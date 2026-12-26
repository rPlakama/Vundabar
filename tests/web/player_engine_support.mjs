// Shared Node test support for the reworked Watch PlaybackEngine.
//
// Provides a DOM-free fake `<video>` element (event listeners, `currentTime`
// setter that enters `seeking`, src/load stubs), stub TrackController /
// ProgressSync / PlaybackSession objects, a fake hls.js ESM module, and an
// engine factory pre-wired in the "playing on hls.js at 42 s" state.

import { PlaybackEngine } from '../../web/js/player/playback_engine.js';

export const flush = () => new Promise((resolve) => setTimeout(resolve, 0));
export const wait = (ms) => new Promise((resolve) => setTimeout(resolve, ms));

export function fakeRanges(pairs) {
  return {
    length: pairs.length,
    start: (i) => pairs[i][0],
    end: (i) => pairs[i][1],
  };
}

export function createVideo(overrides = {}) {
  const listeners = new Map();
  let currentTime = 0;
  let seeking = false;
  let srcValue = '';
  const video = {
    paused: true,
    readyState: 0,
    duration: 0,
    volume: 1,
    muted: false,
    playbackRate: 1,
    error: null,
    srcObject: null,
    videoWidth: 0,
    videoHeight: 0,
    buffered: fakeRanges([]),
    playCalls: 0,
    pauseCalls: 0,
    loadCalls: 0,
    seekWrites: 0,
    autoSeek: true,
    play: async () => {
      video.playCalls += 1;
      video.paused = false;
    },
    pause: () => {
      video.pauseCalls += 1;
      video.paused = true;
    },
    load: () => {
      video.loadCalls += 1;
    },
    canPlayType: () => '',
    addEventListener(type, fn) {
      if (!listeners.has(type)) listeners.set(type, new Set());
      listeners.get(type).add(fn);
    },
    removeEventListener(type, fn) {
      if (listeners.has(type)) listeners.get(type).delete(fn);
    },
    listenerCount(type) {
      return (listeners.get(type) || new Set()).size;
    },
    emit(type) {
      for (const fn of [...(listeners.get(type) || [])]) fn({ type, target: video });
    },
    removeAttribute(name) {
      if (name === 'src') srcValue = '';
    },
    getAttribute(name) {
      return name === 'src' ? srcValue || null : null;
    },
  };
  Object.defineProperty(video, 'src', {
    configurable: true,
    get: () => srcValue,
    set: (value) => {
      srcValue = String(value);
    },
  });
  Object.defineProperty(video, 'currentTime', {
    configurable: true,
    get: () => currentTime,
    set: (value) => {
      const next = Number(value);
      currentTime = Number.isFinite(next) && next > 0 ? next : 0;
      video.seekWrites += 1;
      if (video.autoSeek !== false) seeking = true;
    },
  });
  Object.defineProperty(video, 'seeking', {
    configurable: true,
    get: () => seeking,
    set: (value) => {
      seeking = !!value;
    },
  });
  Object.assign(video, overrides);
  if (overrides.currentTime !== undefined && overrides.seeking === undefined) video.seeking = false;
  return video;
}

export function fakeTracks() {
  return {
    errors: new Map(),
    loading: new Set(),
    selected: null,
    calls: [],
    setTracks(tracks, selected, options = {}) {
      this.calls.push(['setTracks', selected, options]);
      this.selected = selected === null || selected === undefined ? null : Number(selected);
      return this.selected;
    },
    select(index) {
      this.calls.push(['select', index]);
      this.selected = index === null || index === undefined ? null : Number(index);
      return this.selected;
    },
    clear() {
      this.calls.push(['clear']);
      this.selected = null;
    },
    setCueOffset(ms) {
      this.calls.push(['setCueOffset', ms]);
      return Number(ms) || 0;
    },
    destroy() {
      this.calls.push(['destroy']);
    },
  };
}

export function fakeProgress() {
  return {
    calls: [],
    notePlaying() {
      this.calls.push(['notePlaying']);
    },
    schedule() {
      this.calls.push(['schedule']);
    },
    flush(options) {
      this.calls.push(['flush', options]);
      return Promise.resolve();
    },
    prepareExit() {
      this.calls.push(['prepareExit']);
    },
    destroy() {
      this.calls.push(['destroy']);
    },
  };
}

export function fakeSession(info, overrides = {}) {
  const session = {
    id: (info && info.hls && info.hls.session_id) || null,
    requests: [],
    stops: 0,
    discards: 0,
    prepared: 0,
    destroyed: 0,
    async request(body) {
      this.requests.push(body);
      return info;
    },
    adopt() {},
    discard() {
      this.discards += 1;
      return Promise.resolve();
    },
    stop() {
      this.stops += 1;
      return Promise.resolve();
    },
    prepareExit() {
      this.prepared += 1;
      return Promise.resolve();
    },
    destroy() {
      this.destroyed += 1;
    },
    ...overrides,
  };
  return session;
}

export function fakeAdapter() {
  return {
    isClosed: false,
    isRecovering: false,
    destroyed: 0,
    destroy() {
      this.destroyed += 1;
      this.isClosed = true;
    },
  };
}

export function hlsInfo(overrides = {}) {
  return {
    item_id: 7,
    media_file_id: 70,
    tier: 'remux',
    reason: 'test hls',
    duration_ms: 120_000,
    direct_url: null,
    hls: {
      session_id: 'sess-1',
      master_url: '/api/v1/watch/stream/hls/sess-1/master.m3u8',
      playlist_url: '/api/v1/watch/stream/hls/sess-1/stream.m3u8',
      segment_format: 'fmp4',
      codecs: 'avc1.64001f,mp4a.40.2',
    },
    audio_streams: [{ index: 1, is_default: true, codec: 'aac', language: 'eng' }],
    video_streams: [{ index: 0, codec: 'h264' }],
    subtitle_tracks: [],
    selected_audio_index: 1,
    selected_subtitle_index: null,
    fonts: [],
    ...overrides,
  };
}

export function directInfo(overrides = {}) {
  return hlsInfo({
    tier: 'direct_play',
    reason: 'direct',
    direct_url: '/api/v1/watch/stream/direct/70',
    hls: undefined,
    ...overrides,
  });
}

/** Engine already "playing" on an hls.js source at 42 s with stubs attached. */
export function playingEngine({ mode = 'hls-js', info = hlsInfo() } = {}) {
  const events = [];
  const video = createVideo({ paused: false, readyState: 4, duration: 120, currentTime: 42 });
  const engine = new PlaybackEngine({ itemId: 7, video, onEvent: (type, payload) => events.push([type, payload]) });
  engine.info = info;
  engine.mode = mode;
  engine.durationMs = 120_000;
  engine.state = 'playing';
  engine.playIntent = true;
  engine._lastPositionMs = 42_000;
  engine.selectedAudio = info && info.selected_audio_index !== undefined ? info.selected_audio_index : null;
  const rawSub = info && info.selected_subtitle_index;
  engine.selectedSubtitle = rawSub === null || rawSub === undefined || Number(rawSub) < 0 ? null : Number(rawSub);
  engine._subtitleTarget = engine.selectedSubtitle;
  engine._burnInIndex = null;
  engine._hlsAdapter = mode === 'hls-js' ? fakeAdapter() : null;
  engine._tracks = fakeTracks();
  engine._progress = fakeProgress();
  engine._session = fakeSession(info);
  video.src = 'blob:http://localhost/vundabar-hls';
  return { engine, video, events, session: engine._session };
}

export function spyNegotiate(engine) {
  const calls = [];
  engine._negotiate = async (options) => {
    calls.push(options);
  };
  return calls;
}

export function createHlsModule({ supported = true } = {}) {
  const instances = [];
  class FakeHls {
    constructor(config) {
      this.config = config;
      this.listeners = new Map();
      this.attached = null;
      this.loadedUrl = null;
      this.recoverCalls = 0;
      this.destroyed = false;
      instances.push(this);
    }

    static isSupported() {
      return supported;
    }

    on(event, fn) {
      if (!this.listeners.has(event)) this.listeners.set(event, new Set());
      this.listeners.get(event).add(fn);
    }

    off(event, fn) {
      const set = this.listeners.get(event);
      if (set) set.delete(fn);
    }

    attachMedia(video) {
      this.attached = video;
    }

    loadSource(url) {
      this.loadedUrl = url;
    }

    recoverMediaError() {
      this.recoverCalls += 1;
    }

    destroy() {
      this.destroyed = true;
    }

    emit(event, data) {
      for (const fn of [...(this.listeners.get(event) || [])]) fn(event, data);
    }
  }
  return {
    default: FakeHls,
    Hls: FakeHls,
    Events: { ERROR: 'hlsError', FRAG_BUFFERED: 'hlsFragBuffered' },
    instances,
  };
}

export const BURN_IN_TRACK = { index: 3, codec: 'pgs', language: 'eng', title: 'English PGS', url: '/api/v1/watch/subtitles/70/3', requires_burn_in: true };
export const TEXT_TRACK = { index: 2, codec: 'srt', language: 'eng', title: 'English', url: '/api/v1/watch/subtitles/70/2', requires_burn_in: false };
export const TEXT_TRACK_2 = { index: 4, codec: 'vtt', language: 'spa', title: 'Spanish', url: '/api/v1/watch/subtitles/70/4', requires_burn_in: false };
