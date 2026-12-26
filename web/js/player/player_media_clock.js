// Vundabar Web Shell — real-timeline media clock helpers for the Watch player.
//
// The server serves a full-timeline VOD HLS playlist, so `video.currentTime` is
// the movie timestamp end to end for Direct Play, native HLS and hls.js alike.
// There is no `baseMs` / `_mediaStartSec` rebasing any more: only the buffered
// range queries and a few pure conversions live here.

export function clamp(value, min, max) {
  return Math.min(max, Math.max(min, value));
}

/**
 * Known duration = max(PlaybackInfo.duration_ms, live `video.duration`).
 * Playlist `EXTINF` sums can be a few milliseconds off from the probed
 * duration; keeping the larger value avoids trimming the tail.
 */
export function mediaDurationMs(video, knownDurationMs = 0) {
  const known = Number(knownDurationMs);
  const raw = Number(video && video.duration);
  const live = Number.isFinite(raw) && raw > 0 ? raw * 1000 : 0;
  return Math.max(Number.isFinite(known) && known > 0 ? known : 0, live);
}

/** Current playback position in ms, read straight from the media element. */
export function mediaPositionMs(video, { durationMs = 0 } = {}) {
  const raw = Number(video && video.currentTime);
  const position = Number.isFinite(raw) && raw > 0 ? raw * 1000 : 0;
  const duration = Number(durationMs) > 0 ? Number(durationMs) : 0;
  return clamp(position, 0, duration > 0 ? duration : position);
}

/** End of the contiguous buffered range containing `atSec` (seconds). */
export function bufferedContiguousEndSec(ranges, atSec, gapToleranceSec = 0.05) {
  try {
    if (!ranges || ranges.length === 0) return Number.isFinite(atSec) ? atSec : 0;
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

/** Contiguous buffered runway (seconds) starting at `atSec`; returns 0 inside gaps. */
export function bufferedAheadSec(ranges, atSec, { gapToleranceSec = 0.05 } = {}) {
  const anchor = Number.isFinite(atSec) ? atSec : 0;
  const end = bufferedContiguousEndSec(ranges, anchor, gapToleranceSec);
  return Math.max(0, end - anchor);
}

/** End of the contiguous buffered runway (ms) at the current playhead. */
export function mediaBufferedEndMs(video, { durationMs = 0 } = {}) {
  const raw = Number(video && video.currentTime);
  const now = Number.isFinite(raw) && raw > 0 ? raw : 0;
  let end = now;
  try {
    const ranges = video && video.buffered;
    if (ranges && ranges.length > 0) end = bufferedContiguousEndSec(ranges, now, 0.05);
  } catch {
    /* ignore */
  }
  const ms = Math.max(0, end * 1000);
  const duration = Number(durationMs) > 0 ? Number(durationMs) : 0;
  return duration > 0 ? Math.min(ms, duration) : ms;
}

export default mediaPositionMs;
