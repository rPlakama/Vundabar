// Vundabar Web Shell — pure media-element clock mappings for the Play watch
// player. These helpers keep the HLS timestamp-base math (`baseMs` +
// `_mediaStartSec`) and buffered-range queries in one testable place.

export function clamp(value, min, max) {
  return Math.min(max, Math.max(min, value));
}

export function mediaDurationMs(video, knownDurationMs = 0) {
  if (Number(knownDurationMs) > 0) return Number(knownDurationMs);
  const raw = Number(video && video.duration);
  return Number.isFinite(raw) && raw > 0 ? raw * 1000 : 0;
}

export function mediaPositionMs(video, { mode, baseMs = 0, mediaStartSec = 0, durationMs = 0 } = {}) {
  const rawSec = Number.isFinite(video && video.currentTime) ? video.currentTime : 0;
  const relativeSec = mode === 'direct' ? Math.max(0, rawSec) : Math.max(0, rawSec - mediaStartSec);
  const duration = mediaDurationMs(video, durationMs);
  const position = baseMs + relativeSec * 1000;
  return clamp(position, 0, duration > 0 ? duration : Math.max(0, position));
}

export function mediaBufferedEndMs(video, { mode, baseMs = 0, mediaStartSec = 0, durationMs = 0 } = {}) {
  let end = 0;
  try {
    const ranges = video && video.buffered;
    const now = Number.isFinite(video && video.currentTime) ? video.currentTime : mediaStartSec;
    for (let i = 0; i < ranges.length; i += 1) {
      if (now >= ranges.start(i) - 0.5 && now <= ranges.end(i) + 0.5) end = Math.max(end, ranges.end(i));
    }
    if (end === 0 && ranges.length > 0) {
      for (let i = 0; i < ranges.length; i += 1) end = Math.max(end, ranges.end(i));
    }
  } catch {
    /* ignore */
  }
  const relativeEndSec = mode === 'direct' ? Math.max(0, end) : Math.max(0, end - mediaStartSec);
  const absolute = baseMs + relativeEndSec * 1000;
  const duration = mediaDurationMs(video, durationMs);
  return duration > 0 ? Math.min(absolute, duration) : Math.max(0, absolute);
}

export function readBufferedStart(video) {
  try {
    const ranges = video && video.buffered;
    if (ranges && ranges.length > 0) {
      const start = ranges.start(0);
      if (Number.isFinite(start) && start >= 0) return start;
    }
  } catch {
    /* ignore */
  }
  return 0;
}

export function isBufferedMediaSec(video, seconds) {
  try {
    const ranges = video && video.buffered;
    for (let i = 0; i < ranges.length; i += 1) {
      if (seconds >= ranges.start(i) - 0.05 && seconds <= ranges.end(i) - 0.15) return true;
    }
  } catch {
    /* ignore */
  }
  return false;
}

export default mediaPositionMs;
