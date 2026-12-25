// Vundabar Web Shell — subtitle `<track>` controller.
//
// The playback planner returns WebVTT tracks (`PlaybackInfo.subtitle_tracks`)
// independent of the selected stream; the controller creates one `<track
// kind="subtitles">` per track on the `<video>` element and switches selection
// by setting `TextTrack.mode` (`showing` for the chosen track, `disabled` for
// the rest; `null` = Off). Image subtitles (`requires_burn_in`) never get a `<track>` element; the
// picker lists them as unavailable until burn-in support lands. `<track>` load
// failures are recorded and reported through the optional `onError` callback so
// the player can clear the selection and explain what happened.

export function normalizeLang(language) {
  const raw = String(language || '').trim().replace(/_/g, '-');
  return /^[A-Za-z]{2,3}(-[A-Za-z0-9]{2,8})*$/.test(raw) ? raw : 'und';
}

export function normalizeSubtitleIndex(value) {
  if (value === null || value === undefined || value === '') return null;
  const parsed = Number(value);
  return Number.isFinite(parsed) && parsed >= 0 ? parsed : null;
}

export class TrackController {
  /**
   * @param {HTMLVideoElement} video
   * @param {{ onError?: (index: number, message: string) => void }} options
   */
  constructor(video, { onError } = {}) {
    this.video = video;
    this.tracks = [];
    this.selected = null;
    this._els = [];
    this.errors = new Map();
    this._onError = typeof onError === 'function' ? onError : () => {};
    this.cueOffsetMs = 0;
    this._cueOrigins = new WeakMap();
    this._destroyed = false;
  }

  /**
   * Replace the subtitle tracks and selection. Creates `<track>` elements for
   * each WebVTT entry (only same-origin `url` values from the server DTO).
   */
  setTracks(subtitleTracks, selected) {
    this.tracks = Array.isArray(subtitleTracks)
      ? subtitleTracks.filter((t) => t && t.url && !t.requires_burn_in)
      : [];
    this.errors.clear();
    this.selected = normalizeSubtitleIndex(selected);
    this._build();
    return this.selected;
  }

  /** Select a track by stream index, or `null` for Off. Returns normalized value. */
  select(index) {
    this.selected = normalizeSubtitleIndex(index);
    this._applyModes();
    return this.selected;
  }

  /** Remove all `<track>` elements from the video element. */
  clear() {
    for (const entry of this._els) {
      try {
        if (entry.onError) entry.el.removeEventListener('error', entry.onError);
        if (entry.onLoad) entry.el.removeEventListener('load', entry.onLoad);
        if (entry.el.parentNode) entry.el.parentNode.removeChild(entry.el);
      } catch {
        /* ignore */
      }
    }
    this._els = [];
  }

  /** Shift caption cue timings by `offsetMs` (positive = later). */
  setCueOffset(offsetMs) {
    const raw = Number(offsetMs);
    this.cueOffsetMs = Number.isFinite(raw) ? Math.min(10_000, Math.max(-10_000, Math.round(raw / 100) * 100)) : 0;
    this._applyOffsetToShowing();
    return this.cueOffsetMs;
  }

  destroy() {
    this._destroyed = true;
    this.clear();
    this.errors.clear();
  }

  _build() {
    this.clear();
    if (typeof document === 'undefined') return;
    for (const track of this.tracks) {
      try {
        const el = document.createElement('track');
        const trackIndex = Number(track.index);
        el.kind = 'subtitles';
        el.label = track.title || track.language || `Subtitle ${track.index}`;
        if (track.language) el.srclang = normalizeLang(track.language);
        el.src = track.url;
        el.dataset.streamIndex = String(track.index);
        const onError = () => {
          const message = `Subtitle track "${el.label}" could not be loaded.`;
          this.errors.set(trackIndex, message);
          try {
            this._onError(trackIndex, message);
          } catch {
            /* a listener must never break track setup */
          }
        };
        el.addEventListener('error', onError, { once: true });
        const onLoad = () => this._applyOffsetToTrack(el.track);
        el.addEventListener('load', onLoad);
        this.video.appendChild(el);
        this._els.push({ el, index: trackIndex, onError, onLoad });
      } catch {
        /* skip malformed track */
      }
    }
    this._applyModes();
  }

  _applyModes() {
    const selected = this.selected;
    for (const { el, index } of this._els) {
      const active = selected !== null && Number(index) === Number(selected);
      try {
        if (el.track) {
          el.track.mode = active ? 'showing' : 'disabled';
          if (active) this._applyOffsetToTrack(el.track);
        }
      } catch {
        /* ignore */
      }
    }
  }

  _applyOffsetToShowing() {
    for (const { el, index } of this._els) {
      if (this.selected === null || Number(index) !== Number(this.selected)) continue;
      this._applyOffsetToTrack(el.track);
    }
  }

  _applyOffsetToTrack(track) {
    if (!track || !track.cues) return;
    const shiftMs = this.cueOffsetMs;
    for (let i = 0; i < track.cues.length; i += 1) {
      const cue = track.cues[i];
      if (!cue || !Number.isFinite(cue.startTime) || !Number.isFinite(cue.endTime)) continue;
      let origin = this._cueOrigins.get(cue);
      if (!origin) {
        origin = { start: cue.startTime, end: cue.endTime };
        this._cueOrigins.set(cue, origin);
      }
      const start = Math.max(0, origin.start + shiftMs / 1000);
      const end = Math.max(start, origin.end + shiftMs / 1000);
      try {
        if (cue.startTime !== start) cue.startTime = start;
        if (cue.endTime !== end) cue.endTime = end;
      } catch {
        /* cue mutation is best effort on browsers that lock cue times */
      }
    }
  }
}

export default TrackController;
