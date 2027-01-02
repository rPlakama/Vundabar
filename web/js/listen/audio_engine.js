// Vundabar — Listen queue state machine and persistent audio engine.
// Queue helpers are pure/DOM-free for `node --test`; the singleton lazily
// creates `Audio`, persists volume/mute, and feature-detects every browser API.

export const RESTART_THRESHOLD_MS = 3000;
export const REPEAT_MODES = Object.freeze(['off', 'all', 'one']);

const VOLUME_KEY = 'vundabar.listen.volume';
const MUTED_KEY = 'vundabar.listen.muted';
const DEFAULT_VOLUME = 1;

function clamp(value, min, max) { const n = Number(value); return Number.isFinite(n) ? Math.min(max, Math.max(min, n)) : min; }

function finiteOr(value, fallback) { const n = Number(value); return Number.isFinite(n) ? n : fallback; }

function normalizeRepeat(value) {
  const mode = typeof value === 'string' ? value.toLowerCase() : '';
  return REPEAT_MODES.includes(mode) ? mode : 'off';
}

function normalizeItems(items) {
  return Array.isArray(items) ? items.filter((item) => item !== null && item !== undefined) : [];
}

function identityOrder(length) {
  return Array.from({ length }, (_, index) => index);
}

function isPermutation(order, length) {
  if (!Array.isArray(order) || order.length !== length) return false;
  const seen = new Set();
  for (const value of order) {
    if (!Number.isInteger(value) || value < 0 || value >= length || seen.has(value)) return false;
    seen.add(value);
  }
  return true;
}

function shuffledOrder(length, keepIndex = -1, random = Math.random) {
  const rest = [];
  for (let index = 0; index < length; index += 1) {
    if (index !== keepIndex) rest.push(index);
  }
  for (let index = rest.length - 1; index > 0; index -= 1) {
    const swap = Math.floor(random() * (index + 1));
    [rest[index], rest[swap]] = [rest[swap], rest[index]];
  }
  return keepIndex >= 0 && keepIndex < length ? [keepIndex, ...rest] : rest;
}

function normalizeState(state) {
  const source = state && typeof state === 'object' ? state : {};
  const items = normalizeItems(source.items);
  const shuffle = Boolean(source.shuffle);
  const repeat = normalizeRepeat(source.repeat);
  const index = Number.isInteger(source.index) && source.index >= 0 && source.index < items.length ? source.index : -1;
  const order = isPermutation(source.order, items.length)
    ? source.order.slice()
    : (shuffle && items.length ? shuffledOrder(items.length, index) : identityOrder(items.length));
  return { items, order, index, shuffle, repeat };
}

/** Create a queue state (optional items array or `{ items, index, shuffle, repeat }`). */
export function createQueueState(initial = {}) {
  const source = Array.isArray(initial) ? { items: initial } : (initial && typeof initial === 'object' ? initial : {});
  const items = normalizeItems(source.items);
  const shuffle = Boolean(source.shuffle);
  const repeat = normalizeRepeat(source.repeat);
  const rawIndex = items.length ? Math.trunc(finiteOr(source.index, 0)) : -1;
  const index = items.length ? Math.min(items.length - 1, Math.max(0, rawIndex)) : -1;
  const order = isPermutation(source.order, items.length)
    ? source.order.slice()
    : (shuffle && items.length ? shuffledOrder(items.length, index) : identityOrder(items.length));
  return { items, order, index, shuffle, repeat };
}

/** Replace the queue with `items`, starting at `startIndex` (default first item). */
export function setQueue(state, items, startIndex = 0) {
  if (Array.isArray(state)) {
    // Allow `setQueue(items, startIndex?)` as a convenience for empty states.
    if (typeof items === 'number' || items === undefined) startIndex = items ?? 0;
    [items, state] = [state, createQueueState()];
  }
  const base = normalizeState(state);
  const list = normalizeItems(items);
  if (!list.length) {
    return { items: [], order: [], index: -1, shuffle: base.shuffle, repeat: base.repeat };
  }
  const index = Math.min(list.length - 1, Math.max(0, Math.trunc(finiteOr(startIndex, 0))));
  const order = base.shuffle ? shuffledOrder(list.length, index) : identityOrder(list.length);
  return { items: list, order, index, shuffle: base.shuffle, repeat: base.repeat };
}

/** Append one or more items to the end of the queue. */
export function enqueue(state, item) {
  const base = normalizeState(state);
  const incoming = Array.isArray(item) ? normalizeItems(item) : normalizeItems([item]);
  if (!incoming.length) return base;
  const start = base.items.length;
  const items = base.items.concat(incoming);
  const order = base.order.concat(incoming.map((_, offset) => start + offset));
  const index = base.index >= 0 ? base.index : 0;
  return { ...base, items, order, index };
}

/** Insert an item immediately after the current track (or advance if omitted). */
export function playNext(state, item) {
  if (arguments.length < 2 || item === undefined) return stepNext(state, { manual: true });
  const base = normalizeState(state);
  const incoming = Array.isArray(item) ? normalizeItems(item) : normalizeItems([item]);
  if (!incoming.length) return base;
  const count = incoming.length;
  const hasCurrent = base.index >= 0 && base.index < base.items.length;
  const insertAt = hasCurrent ? base.index + 1 : 0;
  const items = base.items.slice();
  items.splice(insertAt, 0, ...incoming);
  const order = base.shuffle
    ? base.order.map((value) => (value >= insertAt ? value + count : value))
    : identityOrder(items.length);
  if (base.shuffle) {
    const newIndices = incoming.map((_, offset) => insertAt + offset);
    let orderPosition = 0;
    if (hasCurrent) {
      const currentPosition = order.indexOf(base.index);
      orderPosition = currentPosition >= 0 ? currentPosition + 1 : order.length;
    }
    order.splice(orderPosition, 0, ...newIndices);
  }
  return { ...base, items, order, index: hasCurrent ? base.index : insertAt };
}

/** Remove the item at `index`, keeping the current item focused when possible. */
export function removeAt(state, index) {
  const base = normalizeState(state);
  const at = Number(index);
  if (!Number.isInteger(at) || at < 0 || at >= base.items.length) return base;
  const oldOrderPosition = base.order.indexOf(at);
  const items = base.items.slice();
  items.splice(at, 1);
  const order = base.order.filter((value) => value !== at).map((value) => (value > at ? value - 1 : value));
  let nextIndex = -1;
  if (base.index >= 0) {
    if (at < base.index) nextIndex = base.index - 1;
    else if (at > base.index) nextIndex = base.index;
    else if (items.length) {
      const nextPosition = oldOrderPosition >= 0
        ? (oldOrderPosition < order.length ? oldOrderPosition : order.length - 1)
        : Math.min(at, items.length - 1);
      nextIndex = oldOrderPosition >= 0 ? order[nextPosition] : nextPosition;
    }
  }
  return { ...base, items, order, index: nextIndex };
}

/** Move an item within the queue, keeping the current item selected. */
export function moveItem(state, from, to) {
  const base = normalizeState(state);
  const source = Number(from);
  const target = Number(to);
  const valid = Number.isInteger(source) && Number.isInteger(target)
    && source >= 0 && source < base.items.length && target >= 0 && target < base.items.length && source !== target;
  if (!valid) return base;
  const items = base.items.slice();
  const [moved] = items.splice(source, 1);
  items.splice(target, 0, moved);
  const movedIndex = (value) => {
    if (value === source) return target;
    if (source < target && value > source && value <= target) return value - 1;
    if (target < source && value >= target && value < source) return value + 1;
    return value;
  };
  const order = base.shuffle ? base.order.map(movedIndex) : identityOrder(items.length);
  return { ...base, items, order, index: base.index >= 0 ? movedIndex(base.index) : -1 };
}

/** Toggle shuffle while keeping the current track selected; off restores queue order. */
export function toggleShuffle(state) {
  const base = normalizeState(state);
  const shuffle = !base.shuffle;
  if (!base.items.length) return { ...base, shuffle, order: [] };
  if (!shuffle) return { ...base, shuffle: false, order: identityOrder(base.items.length) };
  return { ...base, shuffle: true, order: shuffledOrder(base.items.length, base.index) };
}

/** Cycle repeat mode: off -> all -> one -> off. */
export function cycleRepeat(state) {
  const base = normalizeState(state);
  const position = REPEAT_MODES.indexOf(base.repeat);
  const repeat = REPEAT_MODES[(position + 1) % REPEAT_MODES.length];
  return { ...base, repeat };
}

/** Advance; repeat-one auto-play marks `restart`, end without repeat marks `ended`. */
export function stepNext(state, { manual = false } = {}) {
  const base = normalizeState(state);
  if (!base.items.length || base.index < 0) return base;
  const position = base.order.indexOf(base.index);
  if (position < 0) return base;
  if (base.repeat === 'one' && !manual) return { ...base, restart: true };
  if (position < base.order.length - 1) return { ...base, index: base.order[position + 1] };
  if (base.repeat === 'all' || (manual && base.repeat === 'one')) {
    const wrapped = base.order[0];
    return wrapped === base.index ? { ...base, restart: true } : { ...base, index: wrapped };
  }
  return { ...base, ended: true };
}

/** Previous item, or `restart` past the 3s threshold / at the start; repeat-all wraps. */
export function stepPrevious(state, positionMs = 0, options = {}) {
  const base = normalizeState(state);
  if (!base.items.length || base.index < 0) return base;
  let position = positionMs;
  let threshold = RESTART_THRESHOLD_MS;
  if (positionMs && typeof positionMs === 'object') {
    threshold = finiteOr(positionMs.thresholdMs, threshold);
    position = positionMs.positionMs ?? positionMs.currentTimeMs ?? 0;
  } else if (options && typeof options === 'object' && options.thresholdMs !== undefined) {
    threshold = finiteOr(options.thresholdMs, threshold);
  }
  const ms = Number(position);
  if (Number.isFinite(ms) && ms > threshold) return { ...base, restart: true };
  const currentPosition = base.order.indexOf(base.index);
  if (currentPosition > 0) return { ...base, index: base.order[currentPosition - 1] };
  if (base.repeat === 'all') {
    const wrapped = base.order[base.order.length - 1];
    return wrapped === base.index ? { ...base, restart: true } : { ...base, index: wrapped };
  }
  return { ...base, restart: true };
}

const queueSet = setQueue;

/* ------------------------------------------------------------------ */
/* Browser playback engine                                             */
/* ------------------------------------------------------------------ */

function storageGet(key) {
  try {
    if (typeof localStorage === 'undefined') return null;
    return localStorage.getItem(key);
  } catch {
    return null;
  }
}

function storageSet(key, value) {
  try {
    if (typeof localStorage === 'undefined') return;
    localStorage.setItem(key, value);
  } catch {
    /* private mode or quota: keep in-memory */
  }
}

function readVolume() {
  const raw = storageGet(VOLUME_KEY);
  if (raw === null || raw === undefined || raw === '') return DEFAULT_VOLUME;
  const value = Number(raw);
  return Number.isFinite(value) ? Math.min(1, Math.max(0, value)) : DEFAULT_VOLUME;
}

function readMuted() {
  const raw = storageGet(MUTED_KEY);
  return raw === 'true' || raw === '1';
}

function trackTitle(track) {
  if (!track) return '';
  if (typeof track === 'string') return track;
  return String(track.title ?? track.name ?? 'Untitled');
}

function trackArtist(track) {
  if (!track || typeof track === 'string') return '';
  return String(track.artist ?? track.artist_name ?? track.album_artist_name ?? track.albumArtist ?? '');
}

function trackAlbum(track) {
  if (!track || typeof track === 'string') return '';
  return String(track.album ?? track.album_title ?? track.albumTitle ?? '');
}

function trackCover(track) {
  if (!track || typeof track === 'string') return '';
  const cover = track.coverUrl ?? track.cover_url ?? track.poster_url ?? track.posterUrl ?? track.artwork_url ?? track.artworkUrl;
  return typeof cover === 'string' ? cover : '';
}

function trackSource(track) {
  if (typeof track === 'string') return track;
  if (!track || typeof track !== 'object') return '';
  const source = track.src ?? track.stream_url ?? track.streamUrl ?? track.url ?? track.audio_url ?? track.audioUrl;
  return typeof source === 'string' ? source : '';
}

function trackDurationSeconds(track) {
  if (!track || typeof track === 'string') return 0;
  const value = Number(track.durationMs ?? track.duration_ms ?? track.duration);
  return Number.isFinite(value) && value > 0 ? value / 1000 : 0;
}

function getMediaSession() {
  try {
    if (typeof navigator === 'undefined' || !navigator.mediaSession) return null;
    return navigator.mediaSession;
  } catch {
    return null;
  }
}

function absoluteUrl(value) {
  const raw = String(value || '').trim();
  if (!raw) return '';
  try {
    const base = (typeof document !== 'undefined' && document.baseURI)
      || (typeof location !== 'undefined' && location.href)
      || 'http://localhost/';
    return new URL(raw, base).href;
  } catch {
    return '';
  }
}

class AudioEngine {
  constructor() {
    this._queue = createQueueState();
    this._audio = null;
    this._playing = false;
    this._volume = readVolume();
    this._muted = readMuted();
    this._subscribers = new Set();
    this._mediaHandlersBound = false;

    this._onPlay = () => this._setPlaying(true);
    this._onPause = () => this._setPlaying(false);
    this._onEnded = () => this._handleEnded();
    this._onProgress = () => this._emit();
    this._onError = () => this._setPlaying(false);
  }

  _setPlaying(playing) {
    this._playing = Boolean(playing);
    this._syncMediaSession();
    this._emit();
  }

  _currentTrack() {
    const { items, index } = this._queue;
    return index >= 0 && index < items.length ? items[index] : null;
  }

  _ensureAudio() {
    if (this._audio) return this._audio;
    const Ctor = typeof Audio !== 'undefined'
      ? Audio
      : (typeof globalThis !== 'undefined' ? globalThis.Audio : undefined);
    if (typeof Ctor !== 'function') return null;
    let audio;
    try {
      audio = new Ctor();
    } catch {
      return null;
    }
    this._audio = audio;
    try {
      audio.preload = 'metadata';
      audio.volume = this._volume;
      audio.muted = this._muted;
    } catch {
      /* read-only mocks are fine */
    }
    const events = [
      ['play', this._onPlay],
      ['pause', this._onPause],
      ['ended', this._onEnded],
      ['timeupdate', this._onProgress],
      ['durationchange', this._onProgress],
      ['loadedmetadata', this._onProgress],
      ['error', this._onError],
    ];
    if (typeof audio.addEventListener === 'function') {
      for (const [name, handler] of events) {
        try {
          audio.addEventListener(name, handler);
        } catch {
          /* optional event support */
        }
      }
    } else {
      for (const [name, handler] of events) {
        try {
          audio[`on${name}`] = handler;
        } catch {
          /* optional event support */
        }
      }
    }
    return audio;
  }

  _bindMediaSession() {
    const session = getMediaSession();
    if (!session || typeof session.setActionHandler !== 'function' || this._mediaHandlersBound) return;
    this._mediaHandlersBound = true;
    const bind = (action, handler) => {
      try {
        session.setActionHandler(action, handler);
      } catch {
        /* action unsupported in this browser */
      }
    };
    bind('play', () => { void this.play(); });
    bind('pause', () => this.pause());
    bind('stop', () => this.pause());
    bind('previoustrack', () => this.prev());
    bind('nexttrack', () => this.next());
    bind('seekbackward', (details) => {
      const offset = Math.abs(finiteOr(details && details.seekOffset, 10));
      this.seek(this._currentTimeSeconds() - offset);
    });
    bind('seekforward', (details) => {
      const offset = Math.abs(finiteOr(details && details.seekOffset, 10));
      this.seek(this._currentTimeSeconds() + offset);
    });
    bind('seekto', (details) => {
      if (details && Number.isFinite(Number(details.seekTime))) this.seek(Number(details.seekTime));
    });
  }

  _syncMediaSession() {
    const session = getMediaSession();
    if (!session) return;
    this._bindMediaSession();
    const track = this._currentTrack();
    try {
      if (!track) {
        session.metadata = null;
        session.playbackState = 'none';
        return;
      }
      if (typeof MediaMetadata === 'function') {
        const cover = trackCover(track);
        const artwork = cover ? (() => {
          const src = absoluteUrl(cover);
          return src ? [{ src }] : [];
        })() : [];
        session.metadata = new MediaMetadata({
          title: trackTitle(track) || 'Untitled',
          artist: trackArtist(track) || 'Vundabar',
          album: trackAlbum(track) || '',
          artwork,
        });
      }
      session.playbackState = this._playing ? 'playing' : 'paused';
    } catch {
      /* Media Session metadata can be rejected by the platform */
    }
  }

  _currentTimeSeconds() {
    const audio = this._audio;
    if (!audio) return 0;
    const value = Number(audio.currentTime);
    return Number.isFinite(value) ? Math.max(0, value) : 0;
  }

  _durationSeconds() {
    const audio = this._audio;
    if (audio) {
      const value = Number(audio.duration);
      if (Number.isFinite(value) && value > 0) return value;
    }
    return trackDurationSeconds(this._currentTrack());
  }

  _emit() {
    const snapshot = this.getSnapshot();
    for (const listener of Array.from(this._subscribers)) {
      try {
        listener(snapshot);
      } catch {
        /* subscriber failures must never break playback */
      }
    }
  }

  _applyQueue(next) {
    this._queue = {
      items: next.items,
      order: next.order,
      index: next.index,
      shuffle: next.shuffle,
      repeat: next.repeat,
    };
  }

  _seekToStart() {
    if (this._audio) {
      try {
        this._audio.currentTime = 0;
      } catch {
        /* ignore */
      }
    }
    this._emit();
  }

  _stopMedia() {
    if (!this._audio) {
      this._playing = false;
      return;
    }
    try {
      if (typeof this._audio.pause === 'function') this._audio.pause();
    } catch {
      /* ignore */
    }
    try {
      if (typeof this._audio.removeAttribute === 'function') this._audio.removeAttribute('src');
      else this._audio.src = '';
      if (typeof this._audio.load === 'function') this._audio.load();
    } catch {
      /* ignore */
    }
    this._playing = false;
    this._playSeq = (this._playSeq || 0) + 1;
  }

  _loadCurrent({ autoplay = false } = {}) {
    this._playSeq = (this._playSeq || 0) + 1;
    const track = this._currentTrack();
    const source = track ? trackSource(track) : '';
    if (!track || !source) {
      this._stopMedia();
      this._setPlaying(false);
      return;
    }
    const audio = this._ensureAudio();
    if (!audio) { this._setPlaying(false); return; }
    try {
      if (typeof audio.pause === 'function') audio.pause();
      audio.src = source;
      if (typeof audio.load === 'function') audio.load();
      audio.currentTime = 0;
    } catch {
      /* mock/embeds may not implement every HTMLMediaElement member */
    }
    this._setPlaying(false);
    if (autoplay) void this._playAudio();
  }

  async _playAudio() {
    const audio = this._ensureAudio();
    if (!audio || typeof audio.play !== 'function') return false;
    const seq = (this._playSeq || 0) + 1;
    this._playSeq = seq;
    let result;
    try {
      result = audio.play();
    } catch {
      if (this._playSeq === seq) this._setPlaying(false);
      return false;
    }
    if (result && typeof result.then === 'function') {
      try {
        await result;
      } catch {
        if (this._playSeq === seq) this._setPlaying(false);
        return false;
      }
    }
    if (this._playSeq !== seq) return false;
    this._setPlaying(true);
    return true;
  }

  _handleEnded() {
    const current = this._queue;
    if (!current.items.length) {
      this._setPlaying(false);
      return;
    }
    if (current.repeat === 'one') {
      this._seekToStart();
      void this._playAudio();
      return;
    }
    const next = stepNext(current);
    if (next.restart) {
      this._seekToStart();
      void this._playAudio();
      return;
    }
    if (next.ended || next.index === current.index) {
      this._setPlaying(false);
      return;
    }
    this._applyQueue(next);
    this._loadCurrent({ autoplay: true });
  }

  /** Current immutable-ish render snapshot for UI subscribers. */
  getSnapshot() {
    const track = this._currentTrack();
    return {
      items: this._queue.items.slice(),
      index: this._queue.index,
      track,
      title: track ? trackTitle(track) : '',
      artist: track ? trackArtist(track) : '',
      album: track ? trackAlbum(track) : '',
      coverUrl: track ? trackCover(track) : '',
      isPlaying: this._playing,
      currentTime: this._currentTimeSeconds(),
      duration: this._durationSeconds(),
      volume: this._volume,
      muted: this._muted,
      shuffle: this._queue.shuffle,
      repeat: this._queue.repeat,
    };
  }

  /** Public read-only copy of the queue state. */
  getQueue() {
    return {
      items: this._queue.items.slice(),
      order: this._queue.order.slice(),
      index: this._queue.index,
      shuffle: this._queue.shuffle,
      repeat: this._queue.repeat,
    };
  }

  /** Subscribe to playback/queue snapshots; returns an unsubscribe function. */
  subscribe(listener) {
    if (typeof listener !== 'function') return () => {};
    this._subscribers.add(listener);
    return () => {
      this._subscribers.delete(listener);
    };
  }

  /** Replace the active queue and load its starting track (no autoplay by default). */
  setQueue(items, startIndex = 0, options = {}) {
    if (startIndex && typeof startIndex === 'object') {
      options = startIndex;
      startIndex = options.startIndex ?? 0;
    }
    const next = queueSet(this._queue, items, startIndex);
    this._applyQueue(next);
    const autoplay = Boolean(options && options.autoplay);
    if (!this._queue.items.length) {
      this._stopMedia();
      this._syncMediaSession();
      this._emit();
      return this.getQueue();
    }
    this._loadCurrent({ autoplay });
    return this.getQueue();
  }

  async play() {
    const track = this._currentTrack();
    if (!track) return false;
    if (!trackSource(track)) return false;
    if (!this._audio || !this._audio.src) {
      this._loadCurrent({ autoplay: false });
      if (!this._audio) return false;
    }
    return this._playAudio();
  }

  pause() {
    this._playSeq = (this._playSeq || 0) + 1;
    if (this._audio && typeof this._audio.pause === 'function') {
      try {
        this._audio.pause();
      } catch {
        /* ignore */
      }
    }
    this._playing = false;
    this._syncMediaSession();
    this._emit();
  }

  seek(positionSeconds) {
    const audio = this._audio;
    const value = Number(positionSeconds);
    if (!audio || !Number.isFinite(value)) return false;
    const duration = this._durationSeconds();
    const target = Math.max(0, duration > 0 ? Math.min(value, duration) : value);
    try {
      audio.currentTime = target;
    } catch {
      return false;
    }
    this._emit();
    return true;
  }

  next() {
    const current = this._queue;
    if (!current.items.length) return;
    const wasPlaying = this._playing;
    const next = stepNext(current, { manual: true });
    if (next.ended) {
      this.pause();
      return;
    }
    if (next.restart) {
      this._seekToStart();
      if (wasPlaying) void this._playAudio();
      return;
    }
    if (next.index === current.index) return;
    this._applyQueue(next);
    this._loadCurrent({ autoplay: wasPlaying });
  }

  prev() {
    const current = this._queue;
    if (!current.items.length) return;
    const wasPlaying = this._playing;
    const positionMs = this._currentTimeSeconds() * 1000;
    const next = stepPrevious(current, positionMs);
    if (next.restart) {
      this._seekToStart();
      if (wasPlaying) void this._playAudio();
      return;
    }
    if (next.index === current.index) return;
    this._applyQueue(next);
    this._loadCurrent({ autoplay: wasPlaying });
  }

  setVolume(volume) {
    if (!Number.isFinite(Number(volume))) return this._volume;
    const next = clamp(volume, 0, 1);
    this._volume = next;
    if (this._audio) {
      try {
        this._audio.volume = next;
      } catch {
        /* ignore */
      }
    }
    storageSet(VOLUME_KEY, String(next));
    this._emit();
    return next;
  }

  toggleMute() {
    this._muted = !this._muted;
    if (this._audio) {
      try {
        this._audio.muted = this._muted;
      } catch {
        /* ignore */
      }
    }
    storageSet(MUTED_KEY, this._muted ? 'true' : 'false');
    this._emit();
    return this._muted;
  }

  toggleShuffle() {
    this._applyQueue(toggleShuffle(this._queue));
    this._emit();
    return this._queue.shuffle;
  }

  cycleRepeat() {
    this._applyQueue(cycleRepeat(this._queue));
    this._emit();
    return this._queue.repeat;
  }
}

/** Process-wide singleton used by the MiniPlayer and Listen views. */
export const ListenAudioEngine = new AudioEngine();
export const listenAudioEngine = ListenAudioEngine;
export default ListenAudioEngine;
