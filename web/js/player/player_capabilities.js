// Vundabar Web Shell — browser media capability probes for playback planning.
//
// The planner decides Direct Play / Remux / AudioTranscode / Transcode from
// what the client can actually decode and display (HDR, Dolby Vision profiles,
// multi-channel audio). Probe once per player mount and pass the capability
// snapshot in `PlaybackInfoRequest`.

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

function probeDisplayHdr() {
  if (typeof window === 'undefined' || typeof window.matchMedia !== 'function') {
    return { highDynamicRange: false, rec2020: false, p3: false };
  }
  try {
    return {
      highDynamicRange: window.matchMedia('(dynamic-range: high)').matches,
      rec2020: window.matchMedia('(color-gamut: rec2020)').matches,
      p3: window.matchMedia('(color-gamut: p3)').matches,
    };
  } catch {
    return { highDynamicRange: false, rec2020: false, p3: false };
  }
}

export function probeSupportedVideoCodecs(video) {
  const check = (mseMime, playMime) => probeMse(mseMime) || probePlayType(video, playMime, { requireProbably: true });
  const out = [];
  if (check('video/mp4; codecs="avc1.42E01E"', 'video/mp4; codecs="avc1.42E01E"')) out.push('h264');
  if (check('video/mp4; codecs="hvc1.1.6.L93.B0"', 'video/mp4; codecs="hvc1.1.6.L93.B0"')) out.push('hevc');
  if (
    check('video/mp4; codecs="hvc1.2.4.L150.B0"', 'video/mp4; codecs="hvc1.2.4.L150.B0"') ||
    check('video/mp4; codecs="hvc1.2.4.L153.B0"', 'video/mp4; codecs="hvc1.2.4.L153.B0"')
  ) {
    out.push('hevc_main10');
  }
  if (check('video/mp4; codecs="vp09.00.10.08"', 'video/mp4; codecs="vp09.00.10.08"')) out.push('vp9');
  if (check('video/mp4; codecs="vp09.02.10.10"', 'video/mp4; codecs="vp09.02.10.10"')) out.push('vp9_profile2');
  if (check('video/mp4; codecs="av01.0.04M.08"', 'video/mp4; codecs="av01.0.04M.08"')) out.push('av1');
  if (check('video/mp4; codecs="av01.0.08M.10"', 'video/mp4; codecs="av01.0.08M.10"')) out.push('av1_10bit');
  return out;
}

export function probeSupportedAudioCodecs(video) {
  const check = (mseMime, playMime) => probeMse(mseMime) || probePlayType(video, playMime);
  const out = [];
  if (check('audio/mp4; codecs="mp4a.40.2"', 'audio/mp4; codecs="mp4a.40.2"')) out.push('aac');
  if (check('audio/mp4; codecs="mp4a.40.34"', 'audio/mp4; codecs="mp4a.40.34"')) out.push('mp3');
  if (check('audio/mp4; codecs="opus"', 'audio/mp4; codecs="opus"') || check('audio/webm; codecs="opus"', 'audio/webm; codecs="opus"')) out.push('opus');
  if (check('audio/webm; codecs="vorbis"', 'audio/webm; codecs="vorbis"')) out.push('vorbis');
  if (check('audio/mp4; codecs="ec-3"', 'audio/mp4; codecs="ec-3"')) out.push('eac3');
  if (check('audio/mp4; codecs="ac-3"', 'audio/mp4; codecs="ac-3"')) out.push('ac3');
  return out;
}

export function probeHdrAndDolbyVision(video, videoCodecs) {
  const display = probeDisplayHdr();
  const hdrFormats = [];
  const dvProfiles = [];
  if (!display.highDynamicRange) {
    return { hdrFormats, dvProfiles, display };
  }
  const has10Bit = videoCodecs.includes('hevc_main10') || videoCodecs.includes('vp9_profile2') || videoCodecs.includes('av1_10bit');
  if (has10Bit) {
    hdrFormats.push('hdr10', 'hlg');
  }
  const check = (mime) => probeMse(mime) || probePlayType(video, mime, { requireProbably: true });
  if (check('video/mp4; codecs="dvh1.05.06"') || check('video/mp4; codecs="dvhe.05.06"')) {
    dvProfiles.push(5);
  }
  if (check('video/mp4; codecs="dvh1.08.06"') || check('video/mp4; codecs="dvhe.08.06"')) {
    dvProfiles.push(8);
  }
  if (dvProfiles.length > 0) {
    hdrFormats.push('dv');
  }
  return { hdrFormats, dvProfiles, display };
}

let cachedCapabilities = null;
let hdrListenerBound = false;

/** Clear the cached capability snapshot (e.g. when display HDR gamut changes). */
export function invalidatePlaybackCapabilitiesCache() {
  cachedCapabilities = null;
}

function bindHdrInvalidation() {
  if (hdrListenerBound) return;
  if (typeof window === 'undefined' || typeof window.matchMedia !== 'function') return;
  hdrListenerBound = true;
  const onChange = () => {
    cachedCapabilities = null;
  };
  for (const query of ['(dynamic-range: high)', '(color-gamut: rec2020)', '(color-gamut: p3)']) {
    try {
      const mq = window.matchMedia(query);
      if (mq && typeof mq.addEventListener === 'function') {
        mq.addEventListener('change', onChange);
      } else if (mq && typeof mq.addListener === 'function') {
        mq.addListener(onChange);
      }
    } catch {
      /* ignore */
    }
  }
}

/** Probe every codec/container/HDR signal needed by the request and recovery paths. */
export function probePlaybackCapabilities(video) {
  if (video && cachedCapabilities) return cachedCapabilities;
  if (video) bindHdrInvalidation();
  const videoCodecs = probeSupportedVideoCodecs(video);
  const audioCodecs = probeSupportedAudioCodecs(video);
  const { hdrFormats, dvProfiles } = probeHdrAndDolbyVision(video, videoCodecs);
  let nativeHls = false;
  try {
    nativeHls = !!video && typeof video.canPlayType === 'function' && !!video.canPlayType('application/vnd.apple.mpegurl');
  } catch {
    nativeHls = false;
  }
  const maxAudioChannels = audioCodecs.includes('eac3') || audioCodecs.includes('ac3') ? 6 : 2;
  const result = {
    videoCodecs,
    audioCodecs,
    hdrFormats,
    dvProfiles,
    maxAudioChannels,
    supportsH264: videoCodecs.includes('h264'),
    supportsAac: audioCodecs.includes('aac'),
    canNativeHls: nativeHls,
    canUseMse: !!mediaSourceProbe(),
  };
  if (video) cachedCapabilities = result;
  return result;
}

export default probePlaybackCapabilities;
