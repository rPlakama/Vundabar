// Vundabar Web Shell — browser media capability probes for playback planning.
//
// The planner decides Direct Play / Remux / Transcode from what the client can
// actually decode. Probe once per player mount and pass the codec lists in
// `PlaybackInfoRequest`; never assume H.264/AAC support (Chromium builds
// without proprietary codecs exist).

export function getMediaSourceCtor() {
  if (typeof window !== 'undefined') {
    return window.MediaSource || window.ManagedMediaSource || null;
  }
  if (typeof MediaSource !== 'undefined') return MediaSource;
  if (typeof ManagedMediaSource !== 'undefined') return ManagedMediaSource;
  return null;
}

function mediaSourceProbe() {
  return getMediaSourceCtor();
}

function probeMse(mime) {
  const mse = mediaSourceProbe();
  if (!mse || typeof mse.isTypeSupported !== 'function') return false;
  try {
    return !!mse.isTypeSupported(mime);
  } catch {
    return false;
  }
}

function probePlayType(video, mime, { requireProbably = false } = {}) {
  if (!video || typeof video.canPlayType !== 'function') return false;
  try {
    const support = video.canPlayType(mime);
    return requireProbably ? support === 'probably' : !!support;
  } catch {
    return false;
  }
}

export function probeSupportedVideoCodecs(video) {
  const check = (mseMime, playMime) => probeMse(mseMime) || probePlayType(video, playMime, { requireProbably: true });
  const out = [];
  if (check('video/mp4; codecs="avc1.42E01E"', 'video/mp4; codecs="avc1.42E01E"')) out.push('h264');
  if (check('video/mp4; codecs="hvc1.1.6.L93.B0"', 'video/mp4; codecs="hvc1.1.6.L93.B0"')) out.push('hevc');
  if (check('video/mp4; codecs="hvc1.2.4.L150.B0"', 'video/mp4; codecs="hvc1.2.4.L150.B0"')) out.push('hevc_main10');
  if (check('video/mp4; codecs="vp09.00.10.08"', 'video/mp4; codecs="vp09.00.10.08"')) out.push('vp9');
  if (check('video/mp4; codecs="av01.0.04M.08"', 'video/mp4; codecs="av01.0.04M.08"')) out.push('av1');
  return out;
}

export function probeSupportedAudioCodecs(video) {
  const check = (mseMime, playMime) => probeMse(mseMime) || probePlayType(video, playMime);
  const out = [];
  if (check('audio/mp4; codecs="mp4a.40.2"', 'audio/mp4; codecs="mp4a.40.2"')) out.push('aac');
  if (check('audio/mp4; codecs="mp4a.40.34"', 'audio/mp4; codecs="mp4a.40.34"')) out.push('mp3');
  if (check('audio/mp4; codecs="opus"', 'audio/mp4; codecs="opus"') || check('audio/webm; codecs="opus"', 'audio/webm; codecs="opus"')) out.push('opus');
  if (check('audio/webm; codecs="vorbis"', 'audio/webm; codecs="vorbis"')) out.push('vorbis');
  return out;
}

/** Probe every codec/container signal needed by the request and recovery paths. */
export function probePlaybackCapabilities(video) {
  const videoCodecs = probeSupportedVideoCodecs(video);
  const audioCodecs = probeSupportedAudioCodecs(video);
  let nativeHls = false;
  try {
    nativeHls = !!video && typeof video.canPlayType === 'function' && !!video.canPlayType('application/vnd.apple.mpegurl');
  } catch {
    nativeHls = false;
  }
  return {
    videoCodecs,
    audioCodecs,
    supportsH264: videoCodecs.includes('h264'),
    supportsAac: audioCodecs.includes('aac'),
    canNativeHls: nativeHls,
    canUseMse: !!mediaSourceProbe(),
  };
}

export default probePlaybackCapabilities;
