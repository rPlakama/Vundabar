import test from 'node:test';
import assert from 'node:assert/strict';

import {
  ListenAudioEngine,
  REPEAT_MODES,
  RESTART_THRESHOLD_MS,
  createQueueState,
  cycleRepeat,
  enqueue,
  moveItem,
  playNext,
  removeAt,
  setQueue,
  stepNext,
  stepPrevious,
  toggleShuffle,
} from '../../web/js/listen/audio_engine.js';

const track = (id) => ({ id, title: `Track ${id}`, artist: 'Artist' });
const ids = (state) => state.items.map((item) => item.id);

test('empty queue starts inert and ignores navigation', () => {
  const state = createQueueState();
  assert.equal(state.index, -1);
  assert.deepEqual(state.items, []);
  assert.deepEqual(state.order, []);
  assert.equal(state.shuffle, false);
  assert.equal(state.repeat, 'off');
  assert.deepEqual(REPEAT_MODES, ['off', 'all', 'one']);
  assert.equal(stepNext(state).index, -1);
  assert.equal(stepPrevious(state, 10_000).index, -1);
  assert.equal(removeAt(state, 0).index, -1);
  assert.deepEqual(moveItem(state, 0, 1).items, []);
  assert.equal(cycleRepeat(state).repeat, 'all');
});

test('setQueue starts at the requested item and empty resets index', () => {
  const [a, b, c] = [track('a'), track('b'), track('c')];
  const state = setQueue(createQueueState(), [a, b, c], 1);
  assert.deepEqual(ids(state), ['a', 'b', 'c']);
  assert.deepEqual(state.order, [0, 1, 2]);
  assert.equal(state.index, 1);
  assert.equal(state.items[state.index], b);

  const clamped = setQueue(state, [a, b], 99);
  assert.equal(clamped.index, 1);
  const empty = setQueue(state, []);
  assert.equal(empty.index, -1);
  assert.deepEqual(empty.items, []);
  assert.equal(empty.repeat, state.repeat);
});

test('shuffle toggle round-trips without losing the current track', () => {
  const state = setQueue(createQueueState(), [track('a'), track('b'), track('c'), track('d')], 1);
  const shuffled = toggleShuffle(state);
  assert.equal(shuffled.shuffle, true);
  assert.equal(shuffled.index, 1);
  assert.equal(shuffled.items[shuffled.order[0]], state.items[1]);
  assert.equal(shuffled.order.length, 4);
  assert.deepEqual([...shuffled.order].sort((x, y) => x - y), [0, 1, 2, 3]);
  assert.deepEqual(ids(state), ['a', 'b', 'c', 'd'], 'input state is not mutated');

  const restored = toggleShuffle(shuffled);
  assert.equal(restored.shuffle, false);
  assert.equal(restored.index, 1);
  assert.deepEqual(restored.order, [0, 1, 2, 3]);
  assert.deepEqual(ids(restored), ['a', 'b', 'c', 'd']);
});

test('repeat cycles off -> all -> one -> off', () => {
  let state = setQueue(createQueueState(), [track('a'), track('b')], 0);
  assert.equal(state.repeat, 'off');
  state = cycleRepeat(state);
  assert.equal(state.repeat, 'all');
  state = cycleRepeat(state);
  assert.equal(state.repeat, 'one');
  state = cycleRepeat(state);
  assert.equal(state.repeat, 'off');
});

test('playNext inserts after the current item and enqueue appends', () => {
  const [a, b, c, x, y] = ['a', 'b', 'c', 'x', 'y'].map(track);
  const base = setQueue(createQueueState(), [a, b, c], 0);
  const next = playNext(base, x);
  assert.deepEqual(ids(next), ['a', 'x', 'b', 'c']);
  assert.equal(next.index, 0);
  assert.deepEqual(next.order, [0, 1, 2, 3]);
  assert.deepEqual(ids(base), ['a', 'b', 'c'], 'playNext is pure');

  const appended = enqueue(next, y);
  assert.deepEqual(ids(appended), ['a', 'x', 'b', 'c', 'y']);
  assert.equal(appended.index, 0);
  assert.deepEqual(appended.order, [0, 1, 2, 3, 4]);

  const first = enqueue(createQueueState(), a);
  assert.equal(first.index, 0);
  assert.deepEqual(ids(first), ['a']);
  const only = playNext(createQueueState(), a);
  assert.equal(only.index, 0);
  assert.deepEqual(ids(only), ['a']);
});

test('removeAt shifts the cursor and selects a sensible replacement', () => {
  const state = setQueue(createQueueState(), [track('a'), track('b'), track('c')], 1);
  const beforeCurrent = removeAt(state, 0);
  assert.deepEqual(ids(beforeCurrent), ['b', 'c']);
  assert.equal(beforeCurrent.index, 0);
  assert.equal(beforeCurrent.items[beforeCurrent.index].id, 'b');

  const current = removeAt(state, 1);
  assert.deepEqual(ids(current), ['a', 'c']);
  assert.equal(current.index, 1);
  assert.equal(current.items[current.index].id, 'c');

  const last = removeAt(setQueue(createQueueState(), [track('a'), track('b'), track('c')], 2), 2);
  assert.deepEqual(ids(last), ['a', 'b']);
  assert.equal(last.index, 1);
  assert.equal(last.items[last.index].id, 'b');

  const unchanged = removeAt(state, 99);
  assert.deepEqual(ids(unchanged), ['a', 'b', 'c']);
  assert.equal(unchanged.index, 1);
});

test('moveItem reorders the queue and keeps the current item selected', () => {
  const [a, b, c] = [track('a'), track('b'), track('c')];
  const state = setQueue(createQueueState(), [a, b, c], 1);
  const moved = moveItem(state, 0, 2);
  assert.deepEqual(ids(moved), ['b', 'c', 'a']);
  assert.equal(moved.index, 0);
  assert.equal(moved.items[moved.index], b);
  assert.deepEqual(moved.order, [0, 1, 2]);
  assert.deepEqual(ids(state), ['a', 'b', 'c'], 'moveItem is pure');

  const back = moveItem(moved, 2, 0);
  assert.deepEqual(ids(back), ['a', 'b', 'c']);
  assert.equal(back.index, 1);
  assert.equal(back.items[back.index], b);
  assert.deepEqual(moveItem(state, 0, 0).order, [0, 1, 2]);
  assert.deepEqual(ids(moveItem(state, -1, 2)), ['a', 'b', 'c']);
});

test('stepNext honors repeat-all wrapping and repeat-one auto vs manual', () => {
  const [a, b, c] = [track('a'), track('b'), track('c')];
  const atEnd = setQueue(createQueueState(), [a, b, c], 2);
  const stopped = stepNext(atEnd);
  assert.equal(stopped.index, 2);
  assert.equal(stopped.ended, true);

  const all = setQueue(cycleRepeat(atEnd), [a, b, c], 2);
  assert.equal(stepNext(all).index, 0);

  const middle = setQueue(createQueueState(), [a, b, c], 1);
  const one = cycleRepeat(cycleRepeat(middle));
  const automatic = stepNext(one);
  assert.equal(automatic.index, 1);
  assert.equal(automatic.restart, true);
  assert.equal(stepNext(one, { manual: true }).index, 2);
});

test('stepPrevious honors the restart threshold and first-item restart', () => {
  const [a, b, c] = [track('a'), track('b'), track('c')];
  const state = setQueue(createQueueState(), [a, b, c], 1);
  assert.equal(RESTART_THRESHOLD_MS, 3000);
  const restarted = stepPrevious(state, 5000);
  assert.equal(restarted.index, 1);
  assert.equal(restarted.restart, true);
  assert.equal(stepPrevious(state, 1000).index, 0);
  assert.equal(stepPrevious(state, RESTART_THRESHOLD_MS).index, 0);

  const first = setQueue(createQueueState(), [a, b, c], 0);
  const atStart = stepPrevious(first, 0);
  assert.equal(atStart.index, 0);
  assert.equal(atStart.restart, true);

  const all = setQueue(cycleRepeat(first), [a, b, c], 0);
  assert.equal(stepPrevious(all, 0).index, 2);
});

test('ListenAudioEngine is safe without DOM and emits queue snapshots', async () => {
  const snapshots = [];
  const unsubscribe = ListenAudioEngine.subscribe((snapshot) => snapshots.push(snapshot));
  assert.deepEqual(ListenAudioEngine.getSnapshot().items, []);
  assert.equal(await ListenAudioEngine.play(), false);

  ListenAudioEngine.setQueue([track('a')], 0);
  assert.equal(snapshots.length, 1);
  assert.deepEqual(ids(ListenAudioEngine.getSnapshot()), ['a']);
  assert.equal(ListenAudioEngine.getSnapshot().index, 0);
  ListenAudioEngine.setQueue([]);
  assert.deepEqual(ListenAudioEngine.getSnapshot().items, []);
  unsubscribe();
});
