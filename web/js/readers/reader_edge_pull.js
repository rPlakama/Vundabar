// Vundabar Readers — shared pure edge-pull state machine.
//
// One gesture model powers fixed-page (manga/PDF) and reflowable (novel)
// chapter/volume transitions: pulling past the start/end boundary shows a
// stretchy indicator; passing the commit threshold arms a transition; releasing
// while armed commits. Only a normalised distance is handled here — pointer,
// wheel, rAF, DOM and routing live in `reader_host.js` / the engines.
//
// Semantics (normalised, 0..MAX_PROGRESS):
//   * A pull has a direction: `backward` (towards the start boundary of the
//     current unit) or `forward` (towards the end boundary). In LTR horizontal
//     reading, dragging the finger right pulls backward; RTL inverts the axis
//     (`invert`, `directionFor`). Vertical pulls (webtoon) are never inverted:
//     dragging down pulls backward (top boundary), dragging up forward.
//   * `DEADZONE` (0.12) is the fraction of the commit distance that must be
//     travelled before the pull becomes visible; inside it `progress()` stays 0
//     and `state()` stays PULLING.
//   * Past the deadzone the raw distance is normalised so progress reaches
//     `COMMIT_THRESHOLD` (1.0) exactly at the commit distance, shaped by a
//     rubber-band curve (`resistance`).
//   * Arming uses hysteresis: arm at progress >= 1.0, disarm only below
//     `HYSTERESIS` (0.85).
//   * A muted boundary (no previous/next chapter or volume) resists more,
//     caps its progress at `MUTED_CAP` (never arms), and exposes a cue
//     (`Start` / `Finished`) instead of navigating.
//   * `prefers-reduced-motion`: the gesture still arms/commits, but
//     `reducedMotionResult` reports an in-place `crossfade` instead of a
//     spring; readers replace the stretchy transition with a crossfade.
//
// No DOM or `window`/`document` access at import time; Node tests import this
// module directly.

export const IDLE = 'IDLE';
export const PULLING = 'PULLING';
export const ARMED = 'ARMED';
export const COMMITTING = 'COMMITTING';
export const CANCELLING = 'CANCELLING';

/** All states, in lifecycle order (for documentation/tests). */
export const STATES = Object.freeze([IDLE, PULLING, ARMED, COMMITTING, CANCELLING]);

/** Normalised dead zone: the first 12% of the commit distance never shows. */
export const DEADZONE = 0.12;
/** Arm the transition once resisted progress reaches 1.0. */
export const COMMIT_THRESHOLD = 1.0;
/** Disarm hysteresis: once armed, stay armed until progress falls below 0.85. */
export const HYSTERESIS = 0.85;
/** Progress ceiling at a muted boundary (no previous/next unit). */
export const MUTED_CAP = 0.55;
/** Multiplier applied to the pull distance at a muted boundary. */
export const MUTED_RESISTANCE = 0.6;
/** Hard ceiling for resisted progress past the commit distance. */
export const MAX_PROGRESS = 1.2;
/** Default pixel distance from the gesture origin that maps to progress 1.0. */
export const DEFAULT_COMMIT_DISTANCE = 150;
/** Default spring constants for the rAF damped spring (`springStep`). */
export const SPRING_STIFFNESS = 180;
export const SPRING_DAMPING = 22;
/** Edge-arrival dwell for wheel/trackpad pulls (ms) — shared by readers. */
export const EDGE_DWELL_MS = 220;
/** Spring rest thresholds. */
export const SPRING_POSITION_EPSILON = 0.004;
export const SPRING_VELOCITY_EPSILON = 0.004;

function finite(value, fallback = 0) {
  const n = Number(value);
  return Number.isFinite(n) ? n : fallback;
}

function positive(value, fallback) {
  const n = Number(value);
  return Number.isFinite(n) && n > 0 ? n : fallback;
}

/**
 * Axis sign for reading direction. LTR horizontal reading uses `+1`; RTL
 * horizontal reading inverts the finger axis so that dragging left still
 * advances (forward) and dragging right goes back.
 *
 * @param {boolean} rtl
 * @returns {1 | -1}
 */
export function directionFor(rtl = false) {
  return rtl ? -1 : 1;
}

/**
 * Invert a signed axis delta for RTL horizontal reading.
 *
 * @param {number} value
 * @param {boolean} rtl
 * @returns {number}
 */
export function invert(value, rtl = false) {
  const out = finite(value) * directionFor(Boolean(rtl));
  return out === 0 ? 0 : out;
}

/**
 * Rubber-band resistance curve. `distance` is the normalised travel beyond the
 * dead zone (1.0 = commit distance). The curve is monotonically increasing and
 * passes through (1, 1), so the commit threshold maps to the commit distance.
 * Muted pulls are damped and capped at {@link MUTED_CAP}.
 *
 * @param {number} distance
 * @param {boolean} [muted]
 * @returns {number}
 */
export function resistance(distance, muted = false) {
  const d = Math.max(0, finite(distance));
  if (d <= 0) return 0;
  const isMuted = Boolean(muted);
  // Higher resistance at a muted boundary: the pull feels heavier sooner.
  const p = isMuted ? d * MUTED_RESISTANCE : d;
  const k = 0.45;
  const curved = (p * (1 + k)) / (1 + k * p);
  return isMuted ? Math.min(curved, MUTED_CAP) : Math.min(curved, MAX_PROGRESS);
}

/**
 * Cap progress at a muted boundary (or at `MAX_PROGRESS` otherwise).
 *
 * @param {number} progress
 * @param {boolean} [muted]
 * @returns {number}
 */
export function mutedBoundaryCap(progress, muted = true) {
  const p = Math.max(0, finite(progress));
  return muted ? Math.min(p, MUTED_CAP) : Math.min(p, MAX_PROGRESS);
}

/**
 * Hysteresis used for arming/disarming the commit state.
 *
 * @param {number} progress resisted progress
 * @param {boolean} armed whether the state was already armed
 * @param {{ armAt?: number, disarmAt?: number }} [options]
 * @returns {boolean} next armed value
 */
export function applyHysteresis(progress, armed, { armAt = COMMIT_THRESHOLD, disarmAt = HYSTERESIS } = {}) {
  const p = finite(progress);
  if (armed) return p >= disarmAt;
  return p >= armAt;
}

/**
 * Decide the release result, honouring `prefers-reduced-motion`.
 *
 * `commit` is true only when the gesture was armed and the boundary was not
 * muted. `animation` is `crossfade` under reduced motion (the reader swaps
 * content in place with a short opacity crossfade instead of a spring) and
 * `spring` otherwise.
 *
 * @param {{ reducedMotion?: boolean, armed?: boolean, muted?: boolean,
 *           direction?: string, progress?: number, velocity?: number }} [options]
 * @returns {{ commit: boolean, animation: 'crossfade' | 'spring', reducedMotion: boolean,
 *             direction: 'backward' | 'forward' | 'none', progress: number,
 *             velocity: number, durationMs: number }}
 */
export function reducedMotionResult({
  reducedMotion = false,
  armed = false,
  muted = false,
  direction = 'none',
  progress = 0,
  velocity = 0,
} = {}) {
  const commit = Boolean(armed && !muted);
  const dir = direction === 'backward' || direction === 'forward' ? direction : 'none';
  const reduced = Boolean(reducedMotion);
  return {
    commit,
    animation: reduced ? 'crossfade' : 'spring',
    reducedMotion: reduced,
    direction: dir,
    progress: finite(progress),
    velocity: finite(velocity),
    durationMs: reduced ? 0 : commit ? 260 : 180,
  };
}

/**
 * One step of a damped spring integrated with semi-implicit Euler (sub-stepped
 * for stability at any frame time). Used by readers for the rAF retract
 * animation of the edge-pull pill and for zoom/pan easing.
 *
 * @param {{ position?: number, velocity?: number, target?: number,
 *           stiffness?: number, damping?: number, dt?: number }} [state]
 * @returns {{ position: number, velocity: number, settled: boolean }}
 */
export function springStep({
  position = 0,
  velocity = 0,
  target = 0,
  stiffness = SPRING_STIFFNESS,
  damping = SPRING_DAMPING,
  dt = 1 / 60,
} = {}) {
  let p = finite(position);
  let v = finite(velocity);
  const t = finite(target);
  const k = Math.max(0, finite(stiffness, SPRING_STIFFNESS));
  const c = Math.max(0, finite(damping, SPRING_DAMPING));
  let step = finite(dt, 1 / 60);
  if (step <= 0) step = 1 / 60;
  // Clamp long frames (background tab) so the spring never explodes.
  if (step > 1 / 20) step = 1 / 20;
  const subSteps = Math.max(1, Math.ceil(step / (1 / 120)));
  const h = step / subSteps;
  for (let i = 0; i < subSteps; i += 1) {
    const accel = -k * (p - t) - c * v;
    v += accel * h;
    p += v * h;
  }
  if (!Number.isFinite(p)) p = t;
  if (!Number.isFinite(v)) v = 0;
  const settled = Math.abs(p - t) <= SPRING_POSITION_EPSILON && Math.abs(v) <= SPRING_VELOCITY_EPSILON;
  if (settled) {
    p = t;
    v = 0;
  }
  return { position: p, velocity: v, settled };
}

/**
 * Create an edge-pull gesture state machine.
 *
 * @param {{
 *   reducedMotion?: boolean,
 *   rtl?: boolean,
 *   mutedStart?: boolean,
 *   mutedEnd?: boolean,
 *   commitDistance?: number,
 *   axis?: 'x' | 'y',
 * }} [options]
 */
export function createEdgePullState({
  reducedMotion = false,
  rtl = false,
  mutedStart = false,
  mutedEnd = false,
  commitDistance = DEFAULT_COMMIT_DISTANCE,
  axis = 'x',
} = {}) {
  const commitPx = positive(commitDistance, DEFAULT_COMMIT_DISTANCE);
  const horizontal = axis !== 'y' && axis !== 'vertical';
  const reduced = Boolean(reducedMotion);

  let phase = IDLE;
  let startPos = 0;
  let lastPos = 0;
  let direction = 'none';
  let armed = false;
  let muted = false;
  let progressValue = 0;
  let committed = false;
  let lastVelocity = 0;
  let resultValue = reducedMotionResult({ reducedMotion: reduced, armed: false, muted: false });

  function resetGesture() {
    startPos = 0;
    lastPos = 0;
    direction = 'none';
    armed = false;
    muted = false;
    progressValue = 0;
    committed = false;
    lastVelocity = 0;
    resultValue = reducedMotionResult({ reducedMotion: reduced, armed: false, muted: false });
  }

  function isMutedDirection(dir) {
    if (dir === 'backward') return Boolean(mutedStart);
    if (dir === 'forward') return Boolean(mutedEnd);
    return false;
  }

  /**
   * Begin tracking a gesture at `axisPos` (pointer coordinate along the pull
   * axis, or a virtual 0 origin for wheel/trackpad accumulation).
   * @param {number} axisPos
   */
  function startPull(axisPos) {
    resetGesture();
    startPos = finite(axisPos, 0);
    lastPos = startPos;
    phase = PULLING;
    return phase;
  }

  /**
   * Feed the current axis coordinate. Returns the resisted progress.
   * @param {number} axisPos
   * @returns {number}
   */
  function movePull(axisPos) {
    if (phase === IDLE || phase === COMMITTING || phase === CANCELLING) return progressValue;
    const pos = finite(axisPos, lastPos);
    lastPos = pos;
    const delta = pos - startPos;
    const logical = horizontal ? invert(delta, rtl) : delta;
    const rawDistance = Math.abs(logical) / commitPx;
    if (logical === 0 || rawDistance <= DEADZONE) {
      // Inside the dead zone: tracked as a gesture, but nothing visible/armed.
      direction = 'none';
      muted = false;
      progressValue = 0;
      armed = false;
      phase = PULLING;
      resultValue = reducedMotionResult({ reducedMotion: reduced, armed: false, muted: false });
      return progressValue;
    }
    direction = logical > 0 ? 'backward' : 'forward';
    muted = isMutedDirection(direction);
    // Normalise so that the commit distance maps to 1.0 after the dead zone.
    const effective = (rawDistance - DEADZONE) / (1 - DEADZONE);
    progressValue = muted ? mutedBoundaryCap(resistance(effective, true), true) : resistance(effective, false);
    const nextArmed = applyHysteresis(progressValue, armed);
    if (!nextArmed) progressValue = Math.min(progressValue, COMMIT_THRESHOLD);
    armed = nextArmed;
    phase = armed ? ARMED : PULLING;
    resultValue = reducedMotionResult({
      reducedMotion: reduced,
      armed,
      muted,
      direction,
      progress: progressValue,
    });
    return progressValue;
  }

  /**
   * Release the gesture. Commits when armed and not muted; otherwise cancels
   * (the reader springs or crossfades the indicator back). Returns the result
   * of {@link reducedMotionResult}; idempotent once released.
   * @param {number} [velocity]
   */
  function endPull(velocity = 0) {
    lastVelocity = finite(velocity);
    if (phase === COMMITTING || phase === CANCELLING) return resultValue;
    if (phase === IDLE) {
      resultValue = reducedMotionResult({ reducedMotion: reduced, armed: false, muted: false });
      return resultValue;
    }
    if (armed && !muted && direction !== 'none') {
      committed = true;
      phase = COMMITTING;
      resultValue = reducedMotionResult({
        reducedMotion: reduced,
        armed: true,
        muted: false,
        direction,
        progress: progressValue,
        velocity: lastVelocity,
      });
    } else {
      committed = false;
      phase = CANCELLING;
      resultValue = reducedMotionResult({
        reducedMotion: reduced,
        armed: false,
        muted,
        direction,
        progress: progressValue,
        velocity: lastVelocity,
      });
    }
    return resultValue;
  }

  /**
   * Abort a gesture without committing (pointercancel, Escape, selection).
   * Returns the cancel result.
   */
  function cancel() {
    const wasPulling = phase === PULLING || phase === ARMED;
    const dir = direction;
    armed = false;
    committed = false;
    progressValue = 0;
    muted = false;
    phase = wasPulling || phase === IDLE ? CANCELLING : phase;
    resultValue = reducedMotionResult({
      reducedMotion: reduced,
      armed: false,
      muted: false,
      direction: dir,
      progress: 0,
      velocity: lastVelocity,
    });
    return resultValue;
  }

  /**
   * Finish the transition/animation: return to IDLE and clear gesture state.
   * The last `result()` stays available for the caller until the next pull.
   */
  function finish() {
    phase = IDLE;
    startPos = 0;
    lastPos = 0;
    direction = 'none';
    armed = false;
    muted = false;
    progressValue = 0;
    committed = false;
    lastVelocity = 0;
    return phase;
  }

  return {
    /** @returns {string} current state (`IDLE|PULLING|ARMED|COMMITTING|CANCELLING`) */
    state: () => phase,
    /** @returns {number} current resisted progress (0..MAX_PROGRESS; 0 inside dead zone) */
    progress: () => progressValue,
    /** @returns {'backward' | 'forward' | 'none'} */
    direction: () => direction,
    /** @returns {'start' | 'end' | 'none'} physical boundary the direction maps to */
    edge: () => (direction === 'backward' ? 'start' : direction === 'forward' ? 'end' : 'none'),
    /** @returns {boolean} true while armed (ready to commit) or committed */
    isArmed: () => Boolean(armed && direction !== 'none'),
    /** @returns {boolean} true when the current boundary is muted (no neighbour) */
    isMuted: () => Boolean(muted && direction !== 'none'),
    /** @returns {boolean} true when releasing now would commit a transition */
    shouldCommit: () => Boolean(armed && !muted && direction !== 'none'),
    /**
     * Boundary cue for muted pulls: `Start` at the beginning of a book,
     * `Finished` at the end; `null` when the pull can commit or is idle.
     * @returns {'Start' | 'Finished' | null}
     */
    cue: () => {
      if (!muted || direction === 'none' || phase === IDLE) return null;
      return direction === 'backward' ? 'Start' : 'Finished';
    },
    /** @returns {object} last computed result (see {@link reducedMotionResult}) */
    result: () => resultValue,
    startPull,
    movePull,
    endPull,
    cancel,
    finish,
    reset: finish,
  };
}

export default createEdgePullState;
