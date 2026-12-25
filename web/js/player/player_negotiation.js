// Vundabar Web Shell — PlaybackInfo negotiation and source startup for
// PlaybackEngine. Kept separate so the engine class stays focused on public
// playback state and the seek/buffer machine, while the request shape,
// stale-token checks and direct/native-HLS/MSE startup live together here.

import { isAbortName } from './hls_mse.js';
import { createRecoveryAttempts } from './player_recovery.js';
import {
  startDirectSource,
  startMseSource,
  startNativeHlsSource,
} from './player_media_waiters.js';

export function pickAudio(info) {
  if (info.selected_audio_index !== null && info.selected_audio_index !== undefined) {
    return Number(info.selected_audio_index);
  }
  const streams = Array.isArray(info.audio_streams) ? info.audio_streams : [];
  const chosen = streams.find((stream) => stream && stream.is_default) || streams[0];
  return chosen && chosen.index !== undefined ? Number(chosen.index) : null;
}

export function canNativeHls(engine) {
  return !!engine.capabilities.canNativeHls;
}

export async function negotiateSource(engine, { startPositionMs = 0, audioIndex, subtitleIndex, play = true, reason = 'switch', epoch } = {}) {
  if (engine.destroyed) return;
  engine._clearRecoveryTimer();
  engine._clearSeekDebounce();
  const activeEpoch = epoch !== undefined ? epoch : engine._nextSeekEpoch();
  const targetMs = Math.max(0, Math.round(Number(startPositionMs) || 0));

  // Tear down the active source immediately so stale timeupdates/fetches stop
  // before the network request starts.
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

  try {
    const request = {
      start_position_ms: targetMs,
      supported_video_codecs: engine.capabilities.videoCodecs,
      supported_audio_codecs: engine.capabilities.audioCodecs,
    };
    if (engine._forceTranscode) request.force_transcode = true;
    if (engine._forceSoftware) request.force_software_transcode = true;
    if (engine._qualityCap > 0) request.max_height = engine._qualityCap;
    if (engine._preferences.audioLanguage) request.preferred_audio_language = engine._preferences.audioLanguage;
    if (engine._preferences.subtitleLanguage) request.preferred_subtitle_language = engine._preferences.subtitleLanguage;
    if (engine._preferences.subtitleMode) request.subtitle_mode = engine._preferences.subtitleMode;
    if (audioIndex !== undefined && audioIndex !== null) request.audio_stream_index = Number(audioIndex);
    if (subtitleIndex !== undefined && subtitleIndex !== null) request.subtitle_stream_index = Number(subtitleIndex);
    const info = await engine._session.request(request);
    if (engine._isStale(token) || engine._isSeekStale(activeEpoch)) {
      engine._session.adopt(info);
      void engine._session.stop({ keepalive: false });
      return;
    }
    await applySourceInfo(engine, info, { startPositionMs: targetMs, token, epoch: activeEpoch });
  } catch (error) {
    if (engine._isStale(token) || engine._isSeekStale(activeEpoch) || isAbortName(error)) return;
    engine._loading = false;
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
  if (engine.selectedSubtitle !== null) {
    const chosen = engine.subtitleTracks.find((track) => track && Number(track.index) === engine.selectedSubtitle);
    if (!chosen || chosen.requires_burn_in) engine.selectedSubtitle = null;
  }
  engine.error = null;
  engine.completed = false;
  engine._mediaStartSec = 0;

  let mode = 'direct';
  let startMs = Math.max(0, Math.round(Number(startPositionMs) || 0));
  if (info.tier !== 'direct_play' || !info.direct_url) {
    mode = canNativeHls(engine) ? 'hls-native' : 'hls-mse';
    if (engine.durationMs > 0) startMs = Math.min(startMs, Math.max(0, engine.durationMs - 400));
  } else if (engine.durationMs > 0) {
    startMs = Math.min(startMs, Math.max(0, engine.durationMs - 250));
  }
  engine.mode = mode;
  engine.baseMs = mode === 'direct' ? 0 : startMs;
  engine._pendingTargetMs = startMs;
  engine._lastPositionMs = startMs;
  engine._session.adopt(info);

  engine._tracks.setTracks(engine.subtitleTracks, engine.selectedSubtitle);
  engine._emit('meta', { info, mode, baseMs: engine.baseMs });
  engine._emit('tracks', engine._tracksPayload());
  engine._emit('time', engine._timePayload(startMs));

  try {
    if (engine.mode === 'direct') await startDirectSource(engine, startMs, token, epoch);
    else if (engine.mode === 'hls-native') await startNativeHlsSource(engine, token, epoch);
    else await startMseSource(engine, token, epoch);
    if (engine._isStale(token) || engine._isSeekStale(epoch)) return;

    const softwareIgnored = engine._forceSoftware && info.tier === 'hw_transcode';
    engine._recoveryAttempts = createRecoveryAttempts();
    if (softwareIgnored) engine._recoveryAttempts.softwareFallbacks = 1;
    engine._loading = false;
    engine._seeking = false;
    engine._pendingTargetMs = null;
    engine.setRate(engine.rate);
    engine._tracks.select(engine.selectedSubtitle);
    engine._emit('time', engine._timePayload());
    engine._emit('buffer', engine._bufferPayload());

    if (engine.playIntent) await engine._tryPlay();
    else engine._setState('paused');
  } catch (error) {
    if (engine._isAborted(token, error) || engine._isSeekStale(epoch)) return;
    engine._loading = false;
    engine._seeking = false;
    engine._pendingTargetMs = null;
    engine._fail(error);
  }
}

export default negotiateSource;
