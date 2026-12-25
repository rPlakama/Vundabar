import test from 'node:test';
import assert from 'node:assert/strict';

import { TrackController, normalizeSubtitleIndex, normalizeLang } from '../../web/js/player/player_tracks.js';

class FakeElement {
  constructor(tag) {
    this.tagName = tag.toUpperCase();
    this.listeners = new Map();
    this.dataset = {};
    this.parentNode = null;
    this.kind = '';
    this.label = '';
    this.srclang = '';
    this.src = '';
    this.track = { mode: 'disabled', cues: [] };
  }

  addEventListener(type, handler, options = {}) {
    if (!this.listeners.has(type)) this.listeners.set(type, []);
    this.listeners.get(type).push({ handler, once: !!options.once });
  }

  removeEventListener(type, handler) {
    const list = this.listeners.get(type);
    if (!list) return;
    this.listeners.set(
      type,
      list.filter((entry) => entry.handler !== handler),
    );
  }

  dispatch(type) {
    const list = [...(this.listeners.get(type) || [])];
    for (const entry of list) {
      if (entry.once) this.removeEventListener(type, entry.handler);
      entry.handler({ type, target: this });
    }
  }
}

class FakeVideo extends FakeElement {
  constructor() {
    super('video');
    this.children = [];
  }

  appendChild(child) {
    child.parentNode = this;
    this.children.push(child);
    return child;
  }

  removeChild(child) {
    const index = this.children.indexOf(child);
    if (index >= 0) this.children.splice(index, 1);
    child.parentNode = null;
    return child;
  }
}

globalThis.document = {
  createElement: (tag) => new FakeElement(tag),
};

const normalTracks = () => [
  { index: 2, language: 'en', title: 'English', url: '/api/v1/watch/subtitles/1/2' },
  { index: 3, language: 'en', title: 'Signs', url: '/api/v1/watch/subtitles/1/3', requires_burn_in: true },
];

test('normalize helpers reject invalid indices and language tags', () => {
  assert.equal(normalizeSubtitleIndex(null), null);
  assert.equal(normalizeSubtitleIndex(''), null);
  assert.equal(normalizeSubtitleIndex('0'), 0);
  assert.equal(normalizeSubtitleIndex(-1), null);
  assert.equal(normalizeSubtitleIndex('nope'), null);
  assert.equal(normalizeLang('en-US'), 'en-US');
  assert.equal(normalizeLang('pt_BR'), 'pt-BR');
  assert.equal(normalizeLang('!!!'), 'und');
});

test('burn-in tracks are never given a track element', () => {
  const video = new FakeVideo();
  const controller = new TrackController(video);
  const selected = controller.setTracks(normalTracks(), 2);
  assert.equal(selected, 2);
  assert.equal(video.children.length, 1);
  assert.equal(video.children[0].dataset.streamIndex, '2');
  assert.equal(video.children[0].track.mode, 'showing');
  controller.select(3);
  assert.equal(controller.selected, 3);
  assert.equal(video.children[0].track.mode, 'disabled');
  controller.select(null);
  assert.equal(video.children[0].track.mode, 'disabled');
  controller.destroy();
  assert.equal(video.children.length, 0);
});

test('track load failures are recorded and reported without throwing', () => {
  const video = new FakeVideo();
  const failures = [];
  const controller = new TrackController(video, { onError: (index, message) => failures.push({ index, message }) });
  controller.setTracks(normalTracks(), 2);
  const el = video.children[0];
  assert.doesNotThrow(() => el.dispatch('error'));
  assert.equal(controller.errors.get(2), 'Subtitle track "English" could not be loaded.');
  assert.deepEqual(failures.map((entry) => entry.index), [2]);
  // A fresh track set clears previous load failures.
  controller.setTracks(normalTracks(), null);
  assert.equal(controller.errors.size, 0);
  controller.destroy();
});

test('cue timings shift by the configured offset and restore from origin', () => {
  const video = new FakeVideo();
  const controller = new TrackController(video);
  controller.setTracks(normalTracks(), 2);
  const track = video.children[0].track;
  track.cues = [
    { startTime: 1, endTime: 2 },
    { startTime: 5, endTime: 6.5 },
  ];
  controller.setCueOffset(500);
  assert.deepEqual(track.cues.map((cue) => [cue.startTime, cue.endTime]), [
    [1.5, 2.5],
    [5.5, 7],
  ]);
  controller.setCueOffset(0);
  assert.deepEqual(track.cues.map((cue) => [cue.startTime, cue.endTime]), [
    [1, 2],
    [5, 6.5],
  ]);
  controller.setCueOffset(-2000);
  assert.deepEqual(track.cues.map((cue) => [cue.startTime, cue.endTime]), [
    [0, 0],
    [3, 4.5],
  ]);
  controller.destroy();
});
