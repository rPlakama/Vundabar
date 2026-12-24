// Node tests for the shared pure edge-pull state machine
// (`web/js/readers/reader_edge_pull.js`). Run with `node --test tests/web/*.test.mjs`.
//
// Covers: dead zone, threshold arming, hysteresis disarm, RTL inversion, muted
// boundary cap/cue, commit/cancel lifecycle, reduced-motion crossfade fallback
// and the rAF damped spring helper.

import test from 'node:test';
import assert from 'node:assert/strict';

import {
  IDLE,
  PULLING,
  ARMED,
  COMMITTING,
  CANCELLING,
  STATES,
  DEADZONE,
  COMMIT_THRESHOLD,
  HYSTERESIS,
  MUTED_CAP,
  MAX_PROGRESS,
  createEdgePullState,
  directionFor,
  invert,
  resistance,
  mutedBoundaryCap,
  applyHysteresis,
  reducedMotionResult,
  springStep,
} from '../../web/js/readers/reader_edge_pull.js';

function makeState(overrides = {}) {
  return createEdgePullState({
    rtl: false,
    reducedMotion: false,
    mutedStart: false,
    mutedEnd: false,
    commitDistance: 100,
    ...overrides,
  });
}

test('exports expose the documented states and constants', () => {
  assert.deepEqual(STATES, [IDLE, PULLING, ARMED, COMMITTING, CANCELLING]);
  assert.equal(DEADZONE, 0.12);
  assert.equal(COMMIT_THRESHOLD, 1.0);
  assert.equal(HYSTERESIS, 0.85);
  assert.ok(MUTED_CAP > 0 && MUTED_CAP < 1);
  assert.ok(MAX_PROGRESS >= 1 && MAX_PROGRESS < 1.5);
});

test('starts IDLE and reports safe defaults', () => {
  const state = makeState();
  assert.equal(state.state(), IDLE);
  assert.equal(state.progress(), 0);
  assert.equal(state.direction(), 'none');
  assert.equal(state.edge(), 'none');
  assert.equal(state.shouldCommit(), false);
  assert.equal(state.isArmed(), false);
  assert.equal(state.cue(), null);
  // endPull before startPull is a harmless no-op.
  const result = state.endPull();
  assert.equal(result.commit, false);
  assert.equal(state.state(), IDLE);
});

test('dead zone: movement inside 0..0.12 never shows progress or arms', () => {
  const state = makeState();
  state.startPull(0);
  assert.equal(state.state(), PULLING);
  for (const pos of [4, 8, 12]) {
    // commitDistance 100 -> raw distance 0.04..0.12; 0.12 is the dead-zone edge.
    state.movePull(pos);
    assert.equal(state.progress(), 0, `progress at ${pos}px`);
    assert.equal(state.direction(), 'none');
    assert.equal(state.shouldCommit(), false);
    assert.equal(state.cue(), null);
    assert.equal(state.state(), PULLING);
  }
  // 13px = 0.13 normalized: just past the dead zone, progress becomes visible.
  state.movePull(13);
  assert.ok(state.progress() > 0, 'progress becomes visible past the dead zone');
  assert.equal(state.direction(), 'backward');
  assert.equal(state.state(), PULLING);
  assert.equal(state.shouldCommit(), false);
});

test('threshold arming: exactly 1.0 at the commit distance, not below', () => {
  const state = makeState();
  state.startPull(0);

  state.movePull(99); // 0.99 normalized -> resisted progress just under 1.0
  assert.ok(state.progress() < COMMIT_THRESHOLD);
  assert.ok(state.progress() > 0.98);
  assert.equal(state.state(), PULLING);
  assert.equal(state.shouldCommit(), false);
  assert.equal(state.isArmed(), false);

  state.movePull(100); // 1.0 normalized -> resistance(1.0) === 1.0 -> armed
  assert.equal(state.progress(), COMMIT_THRESHOLD);
  assert.equal(state.state(), ARMED);
  assert.equal(state.shouldCommit(), true);
  assert.equal(state.isArmed(), true);
  assert.equal(state.direction(), 'backward');
  assert.equal(state.edge(), 'start');
  assert.equal(state.cue(), null);

  // Far past the commit distance the rubber-band curve saturates safely.
  state.movePull(600);
  assert.equal(state.progress(), MAX_PROGRESS);
  assert.equal(state.state(), ARMED);
  assert.equal(state.shouldCommit(), true);
});

test('hysteresis disarm: stays armed down to 0.85, disarms below it', () => {
  const state = makeState();
  state.startPull(0);
  state.movePull(100);
  assert.equal(state.state(), ARMED);

  // 90px -> ~0.919 progress; 84px -> ~0.867: both at/above 0.85 stay armed.
  state.movePull(90);
  assert.ok(state.progress() >= HYSTERESIS);
  assert.equal(state.state(), ARMED);
  assert.equal(state.shouldCommit(), true);

  state.movePull(84);
  assert.ok(state.progress() >= HYSTERESIS, `progress ${state.progress()} should stay >= 0.85`);
  assert.equal(state.state(), ARMED);
  assert.equal(state.shouldCommit(), true);

  // 81px -> ~0.840 progress: below the hysteresis band -> disarmed.
  state.movePull(81);
  assert.ok(state.progress() < HYSTERESIS);
  assert.equal(state.state(), PULLING);
  assert.equal(state.shouldCommit(), false);
  assert.equal(state.isArmed(), false);

  // Re-arming requires crossing the full 1.0 threshold again.
  state.movePull(98);
  assert.equal(state.state(), PULLING);
  assert.equal(state.shouldCommit(), false);
  state.movePull(100);
  assert.equal(state.state(), ARMED);
  assert.equal(state.shouldCommit(), true);
});

test('RTL inversion: axis helpers and gesture direction', () => {
  assert.equal(directionFor(false), 1);
  assert.equal(directionFor(true), -1);
  assert.equal(invert(30, false), 30);
  assert.equal(invert(30, true), -30);
  assert.equal(invert(-30, true), 30);
  assert.equal(invert(0, true), 0);

  // RTL: dragging the finger left (negative axis delta) pulls backward.
  const rtlBack = makeState({ rtl: true });
  rtlBack.startPull(200);
  rtlBack.movePull(100); // delta -100 -> logical +100 -> backward
  assert.equal(rtlBack.direction(), 'backward');
  assert.equal(rtlBack.edge(), 'start');
  assert.equal(rtlBack.state(), ARMED);
  assert.equal(rtlBack.shouldCommit(), true);

  // RTL: dragging right (positive axis delta) pulls forward.
  const rtlFwd = makeState({ rtl: true });
  rtlFwd.startPull(100);
  rtlFwd.movePull(200); // delta +100 -> logical -100 -> forward
  assert.equal(rtlFwd.direction(), 'forward');
  assert.equal(rtlFwd.edge(), 'end');
  assert.equal(rtlFwd.state(), ARMED);
  assert.equal(rtlFwd.shouldCommit(), true);

  // LTR uses the opposite mapping.
  const ltrBack = makeState({ rtl: false });
  ltrBack.startPull(0);
  ltrBack.movePull(100);
  assert.equal(ltrBack.direction(), 'backward');
  const ltrFwd = makeState({ rtl: false });
  ltrFwd.startPull(200);
  ltrFwd.movePull(100);
  assert.equal(ltrFwd.direction(), 'forward');
  assert.equal(ltrFwd.shouldCommit(), true);
});

test('muted boundary: higher resistance, capped progress, no arming, Start/Finished cue', () => {
  // Muted backward pull (start of book, no previous unit).
  const start = makeState({ mutedStart: true });
  start.startPull(0);
  start.movePull(100); // would arm at a live boundary
  assert.equal(start.direction(), 'backward');
  assert.equal(start.isMuted(), true);
  assert.equal(start.shouldCommit(), false);
  assert.equal(start.state(), PULLING);
  assert.ok(start.progress() <= MUTED_CAP, `progress ${start.progress()} must be capped`);
  assert.equal(start.cue(), 'Start');

  // Pulling much further never exceeds the muted cap and never arms.
  start.movePull(500);
  assert.equal(start.progress(), MUTED_CAP);
  assert.equal(start.state(), PULLING);
  assert.equal(start.isArmed(), false);
  assert.equal(start.shouldCommit(), false);
  assert.equal(start.cue(), 'Start');

  // Releasing at a muted boundary cancels (no commit), even past threshold.
  const cancelResult = start.endPull(2.5);
  assert.equal(cancelResult.commit, false);
  assert.equal(cancelResult.direction, 'backward');
  assert.equal(start.state(), CANCELLING);
  start.finish();
  assert.equal(start.state(), IDLE);
  assert.equal(start.cue(), null);

  // Muted forward pull (end of book, no next unit) -> "Finished".
  const end = makeState({ mutedEnd: true });
  end.startPull(200);
  end.movePull(0); // LTR dragging left -> forward
  assert.equal(end.direction(), 'forward');
  assert.equal(end.isMuted(), true);
  assert.equal(end.cue(), 'Finished');
  end.movePull(-400);
  assert.equal(end.progress(), MUTED_CAP);
  assert.equal(end.shouldCommit(), false);
  assert.equal(end.state(), PULLING);

  // A live boundary on the other side is unaffected by the muted flag.
  const mixed = makeState({ mutedStart: true, mutedEnd: false });
  mixed.startPull(200);
  mixed.movePull(100); // forward -> live
  assert.equal(mixed.isMuted(), false);
  assert.equal(mixed.state(), ARMED);
  assert.equal(mixed.shouldCommit(), true);
  assert.equal(mixed.cue(), null);
});

test('muted boundary helpers: resistance and cap', () => {
  // (1, 1) is the commit point for a live pull.
  assert.equal(resistance(1, false), 1);
  assert.equal(resistance(0, false), 0);
  assert.equal(resistance(-5, false), 0);
  // Responsive near the start, flattening (rubber band) past the commit point.
  assert.ok(resistance(0.5, false) > 0.5 && resistance(0.5, false) < 0.7);
  assert.ok(resistance(2, false) < 2 * resistance(1, false));
  assert.ok(resistance(3, false) <= MAX_PROGRESS);
  assert.equal(resistance(100, false), MAX_PROGRESS);

  // Muted pulls are damped: less progress at the same distance, capped.
  assert.ok(resistance(0.5, true) < resistance(0.5, false));
  assert.ok(resistance(1, true) <= MUTED_CAP);
  assert.equal(resistance(50, true), MUTED_CAP);

  assert.equal(mutedBoundaryCap(0.9, true), MUTED_CAP);
  assert.equal(mutedBoundaryCap(0.3, true), 0.3);
  assert.equal(mutedBoundaryCap(0.9, false), 0.9);
  assert.equal(mutedBoundaryCap(9, false), MAX_PROGRESS);
  assert.equal(mutedBoundaryCap(-1, true), 0);
});

test('applyHysteresis pure helper', () => {
  assert.equal(applyHysteresis(0.99, false), false);
  assert.equal(applyHysteresis(1.0, false), true);
  assert.equal(applyHysteresis(1.2, false), true);
  assert.equal(applyHysteresis(0.9, true), true);
  assert.equal(applyHysteresis(0.85, true), true);
  assert.equal(applyHysteresis(0.849, true), false);
  assert.equal(applyHysteresis(0.99, true), true);
  assert.equal(applyHysteresis(1.0, false, { armAt: 1.0, disarmAt: 0.5 }), true);
  assert.equal(applyHysteresis(0.6, true, { armAt: 1.0, disarmAt: 0.5 }), true);
  assert.equal(applyHysteresis(0.4, true, { armAt: 1.0, disarmAt: 0.5 }), false);
});

test('commit lifecycle: armed release commits, unarmed release cancels', () => {
  const state = makeState();
  state.startPull(0);
  state.movePull(130);
  assert.equal(state.state(), ARMED);
  const result = state.endPull(1.2);
  assert.equal(result.commit, true);
  assert.equal(result.direction, 'backward');
  assert.equal(result.animation, 'spring');
  assert.equal(result.velocity, 1.2);
  assert.equal(result.durationMs, 260);
  assert.equal(state.state(), COMMITTING);
  assert.equal(state.shouldCommit(), true);
  // endPull/finish are idempotent and reset cleanly.
  assert.equal(state.endPull().commit, true);
  state.finish();
  assert.equal(state.state(), IDLE);
  assert.equal(state.shouldCommit(), false);
  assert.equal(state.progress(), 0);

  // A fresh gesture starts from a clean slate.
  state.startPull(0);
  state.movePull(60);
  assert.equal(state.shouldCommit(), false);
  const cancel = state.endPull();
  assert.equal(cancel.commit, false);
  assert.equal(cancel.animation, 'spring');
  assert.equal(state.state(), CANCELLING);
  state.finish();
  assert.equal(state.state(), IDLE);
});

test('muted release is a cancel even with velocity', () => {
  const state = makeState({ mutedEnd: true });
  state.startPull(100);
  state.movePull(0);
  state.movePull(-500);
  const result = state.endPull(99);
  assert.equal(result.commit, false);
  assert.equal(state.state(), CANCELLING);
});

test('cancel() aborts an armed gesture without committing', () => {
  const state = makeState();
  state.startPull(0);
  state.movePull(140);
  assert.equal(state.state(), ARMED);
  const result = state.cancel();
  assert.equal(result.commit, false);
  assert.equal(state.state(), CANCELLING);
  assert.equal(state.progress(), 0);
  assert.equal(state.shouldCommit(), false);
  state.finish();
  assert.equal(state.state(), IDLE);
});

test('direction flips re-evaluate from the origin and disarm via hysteresis', () => {
  const state = makeState();
  state.startPull(0);
  state.movePull(120); // backward, armed
  assert.equal(state.state(), ARMED);
  state.movePull(-40); // forward, 40px -> 0.4 normalized, below 0.85
  assert.equal(state.direction(), 'forward');
  assert.equal(state.state(), PULLING);
  assert.equal(state.shouldCommit(), false);
  state.movePull(-120); // forward, 120px -> armed
  assert.equal(state.direction(), 'forward');
  assert.equal(state.state(), ARMED);
  assert.equal(state.shouldCommit(), true);
});

test('reducedMotionResult: crossfade fallback while still requiring a commit', () => {
  const reduced = reducedMotionResult({ reducedMotion: true, armed: true, direction: 'forward' });
  assert.equal(reduced.commit, true);
  assert.equal(reduced.animation, 'crossfade');
  assert.equal(reduced.reducedMotion, true);
  assert.equal(reduced.direction, 'forward');
  assert.equal(reduced.durationMs, 0);

  const reducedMuted = reducedMotionResult({ reducedMotion: true, armed: true, muted: true });
  assert.equal(reducedMuted.commit, false);
  assert.equal(reducedMuted.animation, 'crossfade');

  const reducedUnarmed = reducedMotionResult({ reducedMotion: true, armed: false });
  assert.equal(reducedUnarmed.commit, false);
  assert.equal(reducedUnarmed.animation, 'crossfade');

  const normal = reducedMotionResult({ armed: true, direction: 'backward' });
  assert.equal(normal.commit, true);
  assert.equal(normal.animation, 'spring');
  assert.equal(normal.reducedMotion, false);
  assert.ok(normal.durationMs > 0);

  const normalCancel = reducedMotionResult({ armed: false });
  assert.equal(normalCancel.commit, false);
  assert.equal(normalCancel.animation, 'spring');
  assert.equal(reducedMotionResult().commit, false);
});

test('reduced-motion state machine commits with a crossfade result', () => {
  const state = makeState({ reducedMotion: true });
  state.startPull(0);
  state.movePull(99);
  assert.equal(state.state(), PULLING, 'threshold still gates the commit');
  state.movePull(100);
  assert.equal(state.state(), ARMED);
  const result = state.endPull(0.8);
  assert.equal(result.commit, true);
  assert.equal(result.animation, 'crossfade');
  assert.equal(result.durationMs, 0);
  assert.equal(state.state(), COMMITTING);

  // Reduced motion does not bypass muted boundaries.
  const muted = makeState({ reducedMotion: true, mutedEnd: true });
  muted.startPull(100);
  muted.movePull(0);
  const cancelled = muted.endPull();
  assert.equal(cancelled.commit, false);
  assert.equal(cancelled.animation, 'crossfade');
  assert.equal(muted.state(), CANCELLING);
});

test('vertical axis (webtoon) is never RTL-inverted', () => {
  const vertical = createEdgePullState({ axis: 'y', rtl: true, commitDistance: 100 });
  vertical.startPull(0);
  vertical.movePull(100); // dragging down at the top -> backward
  assert.equal(vertical.direction(), 'backward');
  assert.equal(vertical.state(), ARMED);
  const forward = createEdgePullState({ axis: 'y', rtl: true, commitDistance: 100 });
  forward.startPull(200);
  forward.movePull(100); // dragging up at the bottom -> forward
  assert.equal(forward.direction(), 'forward');
  assert.equal(forward.state(), ARMED);
});

test('springStep converges to its target and settles', () => {
  let step = { position: 1, velocity: 0 };
  let settledAt = -1;
  for (let i = 0; i < 240; i += 1) {
    step = springStep({ ...step, target: 0, dt: 1 / 60 });
    if (step.settled) {
      settledAt = i;
      break;
    }
  }
  assert.ok(settledAt >= 0, 'spring settles within 4 seconds');
  assert.equal(step.position, 0);
  assert.equal(step.velocity, 0);

  // Moving forward towards a positive target works too.
  let forward = { position: 0, velocity: 0 };
  for (let i = 0; i < 240 && !forward.settled; i += 1) {
    forward = springStep({ ...forward, target: 1, dt: 1 / 60 });
  }
  assert.equal(forward.settled, true);
  assert.equal(forward.position, 1);
  assert.equal(forward.velocity, 0);

  // Large frame gaps are clamped and never produce NaN/Infinity.
  const huge = springStep({ position: 0, velocity: 0, target: 1, dt: 10 });
  assert.ok(Number.isFinite(huge.position));
  assert.ok(Number.isFinite(huge.velocity));
  const garbage = springStep({ position: Number.NaN, velocity: Infinity, target: Number.NaN, dt: Number.NaN });
  assert.ok(Number.isFinite(garbage.position));
  assert.ok(Number.isFinite(garbage.velocity));
});
