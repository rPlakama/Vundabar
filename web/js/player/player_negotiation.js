// Vundabar Web Shell — PlaybackInfo negotiation and source startup for
// PlaybackEngine.
//
// `PlaybackInfo` is only re-requested when the stream recipe changes: initial
// mount, audio track change, quality cap, burn-in subtitle toggle, fatal codec
// escalation (`_forceTranscode` / `_forceSoftware`) or retry. Seeking, pausing
// and resuming never renegotiate; they operate on the existing source.
//
// Each request carries `start_position_ms` so the server knows which initial
// segment to prepare (full-timeline VOD HLS). On success the response drives
// one of three modes: `direct` (`direct_url`), `hls-native` (`master_url`) or
// `hls-js` (`playlist_url` via `hls_adapter.js`).

import { isAbortName } from './hls_adapter.js';
import { createRecoveryAttempts } from './player_recovery.js';
import {
  attemptPlay,
  startDirectSource,
  startHlsJsSource,
  startNativeHlsSource,
} from './player_media_waiters.js';
import { handleEnded } from './player_video_events.js';

export function pickAudio(info) {
  if (info.selected_audio_index !== null && info.selected_audio_index !== undefined) {
    return Number(info.selected_audio_index);
  }
  const streams = Array.isArray(info.audio_streams) ? info.audio_streams : [];
  const chosen = streams.find((stream) => stream && stream.is_default) || streams[0];
  return chosen && chosen.index !== undefined ? Number(chosen.index) : null;
}

/**
 * Pick the HLS playback mode from browser capabilities.
 *
 * Prefer hls.js whenever MSE is available: Chromium can advertise
 * `canPlayType('application/vnd.apple.mpegurl') === 'maybe'` without actually
 * playing our full-timeline fMP4 VOD pipeline, and the rework's single
 * timeline / error classification / retry behaviour lives in the hls.js
 * adapter. Native HLS is only a fallback for browsers without MSE (e.g. iOS
 * Safari). When neither is available we still pick `hls-js` so the adapter
 * reports a clean `unsupported` error through the recovery path.
 */
export function chooseHlsMode(capabilities = {}) {
  const caps = capabilities || {};
  if (caps.canUseMse) return 'hls-js';
  if (caps.canNativeHls) return 'hls-native';
  return 'hls-js';
}

export function buildPlaybackInfoRequest(capabilities, {
  startPositionMs = 0,
  forceTranscode = false,
  forceSoftware = false,
  qualityCap = 0,
  preferences = {},
  audioIndex = null,
  subtitleIndex = null,
} = {}) {
  const caps = capabilities || {};
  const prefs = preferences || {};
  const request = {
    start_position_ms: Math.max(0, Math.round(Number(startPositionMs) || 0)),
    device_class: 'web',
    supported_video_codecs: caps.videoCodecs,
    supported_audio_codecs: caps.audioCodecs,
    supported_hdr_formats: caps.hdrFormats || [],
    supported_dv_profiles: caps.dvProfiles || [],
    max_audio_channels: caps.maxAudioChannels || 2,
    supports_dv_hdr10_fallback: true,
  };
  if (forceTranscode) request.force_transcode = true;
  if (forceSoftware) request.force_software_transcode = true;
  if (qualityCap > 0) request.max_height = qualityCap;
  if (prefs.audioLanguage) request.preferred_audio_language = prefs.audioLanguage;
  if (prefs.subtitleLanguage) request.preferred_subtitle_language = prefs.subtitleLanguage;
  if (prefs.subtitleMode) request.subtitle_mode = prefs.subtitleMode;
  if (audioIndex !== undefined && audioIndex !== null) request.audio_stream_index = Number(audioIndex);
  if (subtitleIndex !== undefined && subtitleIndex !== null) request.subtitle_stream_index = Number(subtitleIndex);
  return request;
}

export async function negotiateSource(engine, { startPositionMs = 0, audioIndex, subtitleIndex, play = true, reason = 'switch', epoch } = {}) {
  if (engine.destroyed) return;
  engine._clearRecoveryTimer();
  engine._clearVideoErrorTimer?.();
  engine._clearSeekDebounce();
  const activeEpoch = epoch !== undefined ? epoch : engine._nextSeekEpoch();
  const targetMs = Math.max(0, Math.round(Number(startPositionMs) || 0));

  // Tear down the active source immediately so stale timeupdates/fetches stop
  // before the network request starts. The old session lease is released; the
  // new PlaybackInfo creates the session for the new recipe.
  engine._teardownSource();
  const token = engine._token;
  engine._loading = true;
  engine._seeking = false;
  engine._pendingTargetMs = targetMs;
  engine._lastPositionMs = targetMs;
  engine.playIntent = !!play;
  engine._emit('loading', { reason });
  engine._setState('loading');
  engine._emit('time', engine._timePayload(targetMs));
  engine._emit('tracks', engine._tracksPayload({ switching: true }));
  void engine._session.stop({ keepalive: false });

  const prefetched = reason === 'init' ? engine._prefetchedInfo : null;
  engine._prefetchedInfo = null;

  try {
    const request = buildPlaybackInfoRequest(engine.capabilities, {
      startPositionMs: targetMs,
      forceTranscode: engine._forceTranscode,
      forceSoftware: engine._forceSoftware,
      qualityCap: engine._qualityCap,
      preferences: engine._preferences,
      audioIndex,
      subtitleIndex,
    });
    const info = prefetched
      ? await prefetched
      : await engine._session.request(request);
    if (engine._isStale(token) || engine._isSeekStale(activeEpoch)) {
      // A superseded request may still have created a server session. Release
      // it without touching the session the current request adopted.
      if (typeof engine._session.discard === 'function') void engine._session.discard(info);
      else void engine._session.stop({ keepalive: false });
      return;
    }
    await applySourceInfo(engine, info, { startPositionMs: targetMs, token, epoch: activeEpoch });
  } catch (error) {
    if (engine._isStale(token) || engine._isSeekStale(activeEpoch) || isAbortName(error)) return;
    engine._loading = false;
    engine._seeking = false;
    engine._pendingTargetMs = null;
    engine._fail(error);
  }
}

export async function applySourceInfo(engine, info, { startPositionMs = 0, token, epoch } = {}) {
  engine.info = info;
  engine.durationMs = Number(info.duration_ms) > 0 ? Number(info.duration_ms) : 0;
  engine.subtitleTracks = Array.isArray(info.subtitle_tracks) ? info.subtitle_tracks : [];
  engine.selectedAudio = pickAudio(info);
  const rawSub = info.selected_subtitle_index;
  engine.selectedSubtitle = rawSub === null || rawSub === undefined || Number(rawSub) < 0 ? null : Number(rawSub);
  const chosenSub =
    engine.selectedSubtitle === null
      ? null
      : engine.subtitleTracks.find((track) => track && Number(track.index) === engine.selectedSubtitle) || null;
  if (chosenSub === null) engine.selectedSubtitle = null;
  // Burn-in tracks are selected through PlaybackInfo (the server transcodes the
  // overlay); TrackController only records the index and renders nothing.
  engine._burnInIndex = chosenSub && chosenSub.requires_burn_in ? Number(chosenSub.index) : null;
  engine._subtitleTarget = engine.selectedSubtitle;
  engine.error = null;
  engine.completed = false;

  let mode = 'direct';
  let startMs = Math.max(0, Math.round(Number(startPositionMs) || 0));
  if (info.tier !== 'direct_play' || !info.direct_url) {
    mode = chooseHlsMode(engine.capabilities);
    if (engine.durationMs > 0) startMs = Math.min(startMs, Math.max(0, engine.durationMs - 400));
  } else if (engine.durationMs > 0) {
    startMs = Math.min(startMs, Math.max(0, engine.durationMs - 250));
  }
  engine.mode = mode;
  engine._pendingTargetMs = startMs;
  engine._lastPositionMs = startMs;
  engine._session.adopt(info);

  // In DirectPlay mode, let the first video Range request grab the HTTP/1.1
  // connection slot immediately and attach subtitle/font fetches right after
  // `loadedmetadata`.
  let deferredTracksDone = false;
  let onDeferredMeta = null;
  const clearDeferredMeta = () => {
    if (onDeferredMeta && engine.video) {
      engine.video.removeEventListener('loadedmetadata', onDeferredMeta);
      onDeferredMeta = null;
    }
  };
  const flushDeferredTracks = () => {
    if (deferredTracksDone) return;
    deferredTracksDone = true;
    clearDeferredMeta();
    if (engine.destroyed || engine._isStale(token) || engine._isSeekStale(epoch)) return;
    engine._tracks.setTracks(engine.subtitleTracks, engine.selectedSubtitle, { fonts: info.fonts });
  };
  if (mode === 'direct') {
    onDeferredMeta = flushDeferredTracks;
    engine.video.addEventListener('loadedmetadata', onDeferredMeta, { once: true });
  } else {
    deferredTracksDone = true;
    engine._tracks.setTracks(engine.subtitleTracks, engine.selectedSubtitle, { fonts: info.fonts });
  }
  engine._emit('meta', { info, mode });
  engine._emit('tracks', engine._tracksPayload());
  engine._emit('time', engine._timePayload(startMs));

  try {
    if (mode === 'direct') {
      await startDirectSource(engine, startMs, token, epoch);
      flushDeferredTracks();
    } else if (mode === 'hls-native') {
      await startNativeHlsSource(engine, startMs, token, epoch);
    } else {
      await startHlsJsSource(engine, startMs, token, epoch);
    }
    if (engine._isStale(token) || engine._isSeekStale(epoch)) return;

    // Position lock: keep it while hls.js is still seeking to the resume target
    // (currentTime still at 0). Release only when the element reached the
    // target (or the target is 0); otherwise apply the unified seek path if
    // hls.js did not seek on its own, and let `seeked`/`playing`/`timeupdate`
    // settle the lock later.
    if (engine._pendingTargetMs !== null) {
      const curSec = Number.isFinite(engine.video.currentTime) ? engine.video.currentTime : 0;
      const curMs = Math.round(curSec * 1000);
      const reached = startMs <= 0 || Math.abs(curMs - engine._pendingTargetMs) <= 1000;
      if (reached) {
        engine._pendingTargetMs = null;
      } else if (!engine.video.seeking) {
        try {
          engine.video.currentTime = engine._pendingTargetMs / 1000;
        } catch {
          /* ignore; the pending lock is released below if the seek failed */
        }
      }
    }
    engine._lastPositionMs = Math.round(Number(engine.getPositionMs()) || startMs);
    if (engine._tracks && typeof engine._tracks.sync === 'function') engine._tracks.sync();

    const softwareIgnored = engine._forceSoftware && info.tier === 'hw_transcode';
    engine._recoveryAttempts = createRecoveryAttempts();
    if (softwareIgnored) engine._recoveryAttempts.softwareFallbacks = 1;
    engine._loading = false;
    engine._seeking = false;

    // Natural end may already have fired during startup (short media or a
    // resume near the tail): never override `ended` with buffering/playing.
    if (engine.completed || engine.state === 'ended') return;
    if (engine.video.ended && engine.video.currentTime > 0 && !engine.video.seeking) {
      handleEnded(engine);
      return;
    }

    engine.setRate(engine.rate);
    engine._emit('time', engine._timePayload());
    engine._emit('buffer', engine._bufferPayload());

    if (engine.playIntent) {
      if (engine.video.readyState < 3 || engine._pendingTargetMs !== null) engine._setState('buffering');
      await attemptPlay(engine);
    } else {
      engine._setState('paused');
    }
  } catch (error) {
    clearDeferredMeta();
    if (engine.destroyed || engine._isAborted(token, error) || engine._isSeekStale(epoch)) return;
    engine._loading = false;
    engine._seeking = false;
    engine._pendingTargetMs = null;
    engine._fail(error);
  }
}

export default negotiateSource;
