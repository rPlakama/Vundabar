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

export function bufferedContiguousEndSec(ranges, atSec, gapToleranceSec = 0.5) {
  try {
    if (!ranges || ranges.length === 0) return atSec;
    const now = Number.isFinite(atSec) ? atSec : 0;
    let end = null;
    for (let i = 0; i < ranges.length; i += 1) {
      const start = ranges.start(i);
      const stop = ranges.end(i);
      if (end === null) {
        if (now >= start - gapToleranceSec && now <= stop + gapToleranceSec) {
          end = stop;
        }
      } else if (start <= end + gapToleranceSec) {
        end = Math.max(end, stop);
      } else {
        break;
      }
    }
    return end !== null ? Math.max(now, end) : now;
  } catch {
    return Number.isFinite(atSec) ? atSec : 0;
  }
}

export function findSmallBufferGapTargetSec(ranges, currentSec, { maxGapSec = 0.75, minAdvanceSec = 0.04 } = {}) {
  try {
    if (!ranges || ranges.length === 0 || !Number.isFinite(currentSec)) return null;
    const firstStart = ranges.start(0);
    if (firstStart > currentSec + 0.001 && firstStart - currentSec <= maxGapSec) {
      return Math.min(ranges.end(0), firstStart + 0.01);
    }
    for (let i = 0; i < ranges.length; i += 1) {
      const start = ranges.start(i);
      const end = ranges.end(i);
      if (currentSec < start) {
        if (start > currentSec + minAdvanceSec && start - currentSec <= maxGapSec) {
          return Math.min(end, start + 0.01);
        }
        return null;
      }
      if (currentSec >= end - 0.15 && i + 1 < ranges.length) {
        const nextStart = ranges.start(i + 1);
        const nextEnd = ranges.end(i + 1);
        if (nextStart > currentSec + minAdvanceSec && nextStart - currentSec <= maxGapSec) {
          return Math.min(nextEnd, nextStart + 0.01);
        }
      }
    }
  } catch {
    /* ignore */
  }
  return null;
}

export function mediaBufferedEndMs(video, { mode, baseMs = 0, mediaStartSec = 0, durationMs = 0 } = {}) {
  let end = 0;
  try {
    const ranges = video && video.buffered;
    const now = Number.isFinite(video && video.currentTime) ? video.currentTime : mediaStartSec;
    if (ranges && ranges.length > 0) {
      const contiguous = bufferedContiguousEndSec(ranges, now, 0.5);
      if (contiguous > now || (now >= ranges.start(0) - 0.5 && now <= ranges.end(ranges.length - 1) + 0.5)) {
        end = contiguous;
      } else {
        for (let i = 0; i < ranges.length; i += 1) end = Math.max(end, ranges.end(i));
      }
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
