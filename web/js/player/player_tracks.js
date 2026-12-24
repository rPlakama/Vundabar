// Vundabar Web Shell — subtitle `<track>` + embedded font controller.
//
// The playback planner returns WebVTT tracks (`PlaybackInfo.subtitle_tracks`)
// independent of the selected stream; the controller creates one `<track
// kind="subtitles">` per track on the `<video>` element and switches selection
// by setting `TextTrack.mode` (`showing` for the chosen track, `disabled` for
// the rest; `null` = Off). Embedded MKV font attachments (`PlaybackInfo.fonts`)
// are registered best-effort as `FontFace` families (file stem + full file
// name) and removed from `document.fonts` on destroy. No errors are logged.

function normalizeLang(language) {
  const raw = String(language || '').trim().replace(/_/g, '-');
  return /^[A-Za-z]{2,3}(-[A-Za-z0-9]{2,8})*$/.test(raw) ? raw : 'und';
}

export function normalizeSubtitleIndex(value) {
  if (value === null || value === undefined || value === '') return null;
  const parsed = Number(value);
  return Number.isFinite(parsed) && parsed >= 0 ? parsed : null;
}

export class TrackController {
  /** @param {HTMLVideoElement} video */
  constructor(video) {
    this.video = video;
    this.tracks = [];
    this.selected = null;
    this._els = [];
    this._fonts = [];
    this._destroyed = false;
  }

  /**
   * Replace the subtitle tracks and selection. Creates `<track>` elements for
   * each WebVTT entry (only same-origin `url` values from the server DTO).
   */
  setTracks(subtitleTracks, selected) {
    this.tracks = Array.isArray(subtitleTracks) ? subtitleTracks.filter((t) => t && t.url) : [];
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
        if (entry.el.parentNode) entry.el.parentNode.removeChild(entry.el);
      } catch {
        /* ignore */
      }
    }
    this._els = [];
  }

  /** Register embedded font attachments best-effort (never throws). */
  registerFonts(fonts) {
    if (!Array.isArray(fonts) || !fonts.length) return;
    if (typeof FontFace === 'undefined' || typeof document === 'undefined' || !document.fonts) return;
    for (const font of fonts) {
      if (!font || !font.url) continue;
      const fileName = String(font.file_name || 'WatchFont');
      const stem = fileName.replace(/\.[A-Za-z0-9]+$/, '') || fileName;
      for (const family of new Set([stem, fileName])) {
        try {
          const safeUrl = String(font.url).replace(/["\\\s]/g, (char) => encodeURIComponent(char));
          const face = new FontFace(family, `url("${safeUrl}")`);
          face
            .load()
            .then((loaded) => {
              if (this._destroyed) return;
              try {
                document.fonts.add(loaded);
                this._fonts.push(loaded);
              } catch {
                /* ignore */
              }
            })
            .catch(() => {});
        } catch {
          /* best effort only */
        }
      }
    }
  }

  destroy() {
    this._destroyed = true;
    this.clear();
    for (const face of this._fonts) {
      try {
        if (typeof document !== 'undefined' && document.fonts) document.fonts.delete(face);
      } catch {
        /* ignore */
      }
    }
    this._fonts = [];
  }

  _build() {
    this.clear();
    if (typeof document === 'undefined') return;
    for (const track of this.tracks) {
      try {
        const el = document.createElement('track');
        el.kind = 'subtitles';
        el.label = track.title || track.language || `Subtitle ${track.index}`;
        if (track.language) el.srclang = normalizeLang(track.language);
        el.src = track.url;
        el.dataset.streamIndex = String(track.index);
        this.video.appendChild(el);
        this._els.push({ el, index: Number(track.index) });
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
        if (el.track) el.track.mode = active ? 'showing' : 'disabled';
      } catch {
        /* ignore */
      }
    }
  }
}

export default TrackController;
