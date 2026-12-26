// Vundabar Web Shell — Audio & Subtitle track picker dialog for the player.
//
// Built with the shell's native `<dialog>` primitive (`openDialog`): focus trap
// and focus restore are native, Escape closes the dialog (the player's global
// shortcut handler ignores keys while `dialog[open]` is present). The dialog
// body is re-rendered from the engine's live track state after each selection:
//   - Audio: selecting a stream awaits `onSelectAudio(index)` (the engine
//     renegotiates PlaybackInfo and restarts at the same position).
//   - Subtitles: selecting a WebVTT/ASS track (or "Off") calls
//     `onSelectSubtitle(index | null)` synchronously; selecting a server
//     burn-in track (PGS/VobSub, `requires_burn_in: true`) is allowed and the
//     engine renegotiates a burn-in transcode. Burn-in tracks show a clear
//     "Burn-in (server transcode)" note and disable timing/style controls,
//     because cue styling does not apply to server-rendered overlays.
//
// `getState()` returns:
//   { audioStreams: WatchStreamDto[], subtitleTracks: SubtitleTrackDto[],
//     subtitleErrors?: object, subtitleLoading?: number[],
//     selectedAudio: number|null, selectedSubtitle: number|null, switching?: boolean }

import { clearChildren, el, icon, openDialog } from '../core/components.js';
import { SUBTITLE_STYLES } from './player_preferences.js';

function languageName(code) {
  const raw = String(code || '').trim();
  if (!raw || raw === 'und' || raw === 'unknown') return '';
  try {
    if (typeof Intl !== 'undefined' && Intl.DisplayNames) {
      const display = new Intl.DisplayNames([navigator.language || 'en'], { type: 'language' });
      const label = display.of(raw.toLowerCase());
      if (label && label.toLowerCase() !== raw.toLowerCase()) return label;
    }
  } catch {
    /* fall through to the raw code */
  }
  return raw.toUpperCase();
}

function channelLabel(channels) {
  const count = Number(channels);
  if (!Number.isFinite(count) || count <= 0) return '';
  if (count === 1) return 'Mono';
  if (count === 2) return 'Stereo';
  if (count === 6) return '5.1';
  if (count === 8) return '7.1';
  return `${count} ch`;
}

function audioLabel(stream) {
  const lang = languageName(stream.language);
  const title = stream.title ? String(stream.title) : '';
  return title || lang || `Audio ${stream.index}`;
}

function audioMeta(stream) {
  const parts = [];
  if (stream.title && stream.language) {
    const lang = languageName(stream.language);
    if (lang) parts.push(lang);
  }
  if (stream.codec) parts.push(String(stream.codec).toUpperCase());
  const channels = channelLabel(stream.channels);
  if (channels) parts.push(channels);
  if (stream.is_default) parts.push('Default');
  return parts.join(' · ');
}

export function subtitleLabel(track) {
  const title = track.title ? String(track.title) : '';
  if (title) return title;
  const lang = languageName(track.language);
  return lang || `Subtitle ${track.index}`;
}

export function subtitleMeta(track) {
  const parts = [];
  if (track.title && track.language) {
    const lang = languageName(track.language);
    if (lang) parts.push(lang);
  }
  if (track.is_forced) parts.push('Forced');
  if (track.is_default) parts.push('Default');
  if (track.codec) parts.push(String(track.codec).toUpperCase());
  return parts.join(' · ');
}

function loadingIndexSet(loading) {
  if (loading instanceof Set) return new Set([...loading].map(Number));
  if (Array.isArray(loading)) return new Set(loading.map(Number));
  return new Set();
}

/**
 * Availability + note for one subtitle option. Burn-in tracks are selectable
 * (the engine renegotiates the stream) and carry a transcode note; in-flight
 * loads show a "Loading…" note; failed tracks stay clickable with a Retry note
 * so transient errors never permanently lock a track out.
 */
export function subtitleAvailability(track, errors, loading) {
  if (!track || typeof track !== 'object') return { disabled: false, note: '' };
  const index = Number(track.index);
  if (loadingIndexSet(loading).has(index)) return { disabled: false, note: 'Loading…' };
  const error = errors && errors[String(track.index)];
  // Transient failures never permanently lock a track out: keep the option
  // clickable so selecting it retries (the engine clears the error and
  // re-selects the track).
  if (error) return { disabled: false, note: `${String(error)} Retry` };
  if (track.requires_burn_in) return { disabled: false, note: 'Burn-in (server transcode)' };
  return { disabled: false, note: '' };
}

/** Combined meta line shown under a subtitle option label. */
export function subtitleOptionMeta(track, errors, loading) {
  const availability = subtitleAvailability(track, errors, loading);
  return [subtitleMeta(track), availability.note].filter(Boolean).join(' · ');
}

function optionButton({ selected, disabled, busy, iconName, label, meta, onClick, id, pressedAttr, dataset }) {
  const attrs = {
    type: 'button',
    class: `track-picker-option${selected ? ' is-selected' : ''}`,
    'aria-pressed': selected ? 'true' : 'false',
    disabled: !!disabled,
    onClick,
  };
  if (id) attrs.id = id;
  if (dataset) attrs.dataset = dataset;
  if (pressedAttr !== undefined) attrs[pressedAttr] = selected ? 'true' : 'false';
  return el(
    'button',
    attrs,
    el(
      'span',
      { class: 'track-picker-mark', 'aria-hidden': 'true' },
      busy ? el('span', { class: 'spinner spinner--small' }) : selected ? icon(iconName || 'check', { size: 20 }) : null,
    ),
    el(
      'span',
      { class: 'track-picker-copy' },
      el('span', { class: 'track-picker-label' }, label),
      meta ? el('span', { class: 'track-picker-meta' }, meta) : null,
    ),
  );
}

/**
 * Open the Audio & Subtitles dialog.
 * @param {{
 *   getState: () => { audioStreams?: any[], subtitleTracks?: any[], subtitleErrors?: object, subtitleLoading?: number[], selectedAudio?: any, selectedSubtitle?: any, switching?: boolean },
 *   onSelectAudio: (index: number) => Promise<any> | any,
 *   onSelectSubtitle: (index: number|null) => any,
 *   getSubtitleSettings?: () => { offsetMs?: number, style?: string },
 *   onSubtitleOffset?: (deltaMs: number) => any,
 *   onSubtitleStyle?: (style: string) => any,
 *   onClose?: () => void,
 * }} options
 * @returns {{ dialog: HTMLDialogElement, close: () => void, refresh: () => void }}
 */
export function openTrackPicker({
  getState,
  onSelectAudio,
  onSelectSubtitle,
  getSubtitleSettings,
  onSubtitleOffset,
  onSubtitleSync,
  onSubtitleStyle,
  onClose,
} = {}) {
  const stateFn = typeof getState === 'function' ? getState : () => ({});
  let busyAudio = null;
  let preferredFocusId = '';
  let closed = false;

  const body = el('div', { class: 'track-picker', id: 'track-picker-body' });

  const handleAudio = async (index) => {
    if (busyAudio !== null || typeof onSelectAudio !== 'function') return;
    busyAudio = index;
    preferredFocusId = 'track-picker-audio-busy';
    render();
    try {
      await onSelectAudio(index);
    } catch {
      /* the engine reports playback errors through its own event stream */
    } finally {
      busyAudio = null;
      if (!closed) {
        preferredFocusId = `track-picker-audio-${index}`;
        render();
      }
    }
  };

  const handleSubtitle = (index) => {
    if (typeof onSelectSubtitle !== 'function') return;
    try {
      onSelectSubtitle(index);
    } catch {
      /* ignore */
    }
    render();
  };

  const render = () => {
    if (closed) return;
    const active = document.activeElement;
    const activeId = active && body.contains(active) && active.id ? active.id : '';
    const restoreId = preferredFocusId || activeId;
    preferredFocusId = '';
    const state = stateFn() || {};
    const audioStreams = Array.isArray(state.audioStreams) ? state.audioStreams : [];
    const subtitleTracks = Array.isArray(state.subtitleTracks) ? state.subtitleTracks : [];
    const subtitleErrors = state.subtitleErrors && typeof state.subtitleErrors === 'object' ? state.subtitleErrors : {};
    const subtitleLoading = Array.isArray(state.subtitleLoading) ? state.subtitleLoading.map(Number) : [];
    const selectedAudio = state.selectedAudio === null || state.selectedAudio === undefined ? null : Number(state.selectedAudio);
    const selectedSubtitle = state.selectedSubtitle === null || state.selectedSubtitle === undefined ? null : Number(state.selectedSubtitle);
    const switching = busyAudio !== null || !!state.switching;
    const settings = typeof getSubtitleSettings === 'function' ? getSubtitleSettings() || {} : {};
    const offsetMs = Number(settings.offsetMs) || 0;
    const subtitleOn = selectedSubtitle !== null;
    const selectedSubtitleTrack =
      subtitleOn && subtitleTracks.length
        ? subtitleTracks.find((track) => track && Number(track.index) === selectedSubtitle) || null
        : null;
    const burnInSelected = !!(selectedSubtitleTrack && selectedSubtitleTrack.requires_burn_in);

    clearChildren(body);

    // --- Audio tracks -------------------------------------------------------
    const audioList = el('div', {
      class: 'track-picker-list',
      role: 'group',
      'aria-label': 'Audio tracks',
      'aria-busy': switching ? 'true' : 'false',
    });
    if (audioStreams.length === 0) {
      audioList.append(el('p', { class: 'track-picker-empty muted' }, 'No audio tracks were reported for this title.'));
    } else {
      for (const stream of audioStreams) {
        const index = Number(stream.index);
        const selected = selectedAudio !== null && index === selectedAudio;
        const meta = audioMeta(stream);
        if (switching && busyAudio === index) {
          audioList.append(
            el(
              'div',
              {
                id: 'track-picker-audio-busy',
                class: 'track-picker-option is-selected is-busy',
                role: 'status',
                tabindex: '-1',
                'aria-live': 'polite',
              },
              el('span', { class: 'track-picker-mark', 'aria-hidden': 'true' }, el('span', { class: 'spinner spinner--small' })),
              el(
                'span',
                { class: 'track-picker-copy' },
                el('span', { class: 'track-picker-label' }, audioLabel(stream)),
                el('span', { class: 'track-picker-meta' }, 'Switching audio…'),
              ),
            ),
          );
          continue;
        }
        audioList.append(
          optionButton({
            selected,
            disabled: switching,
            iconName: 'check',
            label: audioLabel(stream),
            meta,
            onClick: () => {
              void handleAudio(index);
            },
            id: `track-picker-audio-${index}`,
            dataset: { audioIndex: String(index) },
          }),
        );
      }
    }
    body.append(
      el(
        'section',
        { class: 'track-picker-section', 'aria-labelledby': 'track-picker-audio-heading' },
        el(
          'div',
          { class: 'track-picker-heading-row' },
          el('h2', { class: 'track-picker-heading', id: 'track-picker-audio-heading' }, 'Audio'),
          switching ? el('span', { class: 'track-picker-busy muted', role: 'status' }, 'Switching…') : null,
        ),
        audioList,
      ),
    );

    if (typeof onSubtitleOffset === 'function' || typeof onSubtitleStyle === 'function') {
      const timingDisabled = !subtitleOn || burnInSelected || typeof onSubtitleOffset !== 'function';
      const offsetText = offsetMs === 0 ? '0 ms' : `${offsetMs > 0 ? '+' : ''}${offsetMs} ms`;
      const timingButtons = [
        el(
          'button',
          {
            id: 'track-picker-offset-earlier',
            type: 'button',
            class: 'btn btn--tonal track-picker-offset-btn',
            disabled: timingDisabled || offsetMs <= -10_000,
            onClick: () => {
              if (typeof onSubtitleOffset !== 'function') return;
              onSubtitleOffset(-100);
              render();
            },
          },
          '−100 ms',
        ),
        el(
          'button',
          {
            id: 'track-picker-offset-reset',
            type: 'button',
            class: 'btn btn--text track-picker-offset-btn',
            disabled: timingDisabled || offsetMs === 0,
            onClick: () => {
              if (typeof onSubtitleOffset !== 'function') return;
              onSubtitleOffset(-offsetMs);
              render();
            },
          },
          'Reset',
        ),
        el(
          'button',
          {
            id: 'track-picker-offset-later',
            type: 'button',
            class: 'btn btn--tonal track-picker-offset-btn',
            disabled: timingDisabled || offsetMs >= 10_000,
            onClick: () => {
              if (typeof onSubtitleOffset !== 'function') return;
              onSubtitleOffset(100);
              render();
            },
          },
          '+100 ms',
        ),
        typeof onSubtitleSync === 'function'
          ? el(
              'button',
              {
                id: 'track-picker-subtitle-sync',
                type: 'button',
                class: 'btn btn--outlined track-picker-offset-btn',
                disabled: !subtitleOn || burnInSelected,
                onClick: () => {
                  onSubtitleSync();
                },
              },
              'Sync',
            )
          : null,
      ].filter(Boolean);
      const styleSelectId = 'track-picker-subtitle-style';
      let styleSelect = null;
      if (typeof onSubtitleStyle === 'function') {
        styleSelect = el('select', {
          id: styleSelectId,
          class: 'field-control track-picker-style-select',
          disabled: burnInSelected,
          onChange: () => {
            if (typeof onSubtitleStyle === 'function') onSubtitleStyle(styleSelect.value);
          },
        });
        for (const style of SUBTITLE_STYLES) {
          styleSelect.append(el('option', { value: style.value }, style.label));
        }
        styleSelect.value = SUBTITLE_STYLES.some((style) => style.value === settings.style) ? settings.style : 'system';
      }
      body.append(
        el(
          'section',
          { class: 'track-picker-section', 'aria-labelledby': 'track-picker-subtitle-options-heading' },
          el(
            'div',
            { class: 'track-picker-heading-row' },
            el('h2', { class: 'track-picker-heading', id: 'track-picker-subtitle-options-heading' }, 'Subtitle options'),
          ),
          el(
            'div',
            { class: 'track-picker-timing' },
            el(
              'div',
              { class: 'track-picker-row-label' },
              el('span', { class: 'field-label' }, 'Timing'),
              el('span', { class: 'track-picker-hint muted', id: 'track-picker-offset-label', role: 'status', 'aria-live': 'polite' }, `Offset: ${offsetText}`),
            ),
            el('div', { class: 'track-picker-offset-row', role: 'group', 'aria-label': 'Subtitle timing offset' }, ...timingButtons),
            !subtitleOn
              ? el('p', { class: 'track-picker-hint muted' }, 'Turn on a text subtitle track to adjust its timing.')
              : burnInSelected
                ? el(
                    'p',
                    { class: 'track-picker-hint muted', id: 'track-picker-burn-in-hint' },
                    'Burn-in subtitles are rendered by the server; timing and caption style are not adjustable.',
                  )
                : null,
          ),
          styleSelect
            ? el(
                'div',
                { class: 'track-picker-style' },
                el('label', { class: 'field-label', htmlFor: styleSelectId }, 'Caption style'),
                styleSelect,
              )
            : null,
        ),
      );
    }

    // --- Subtitles ----------------------------------------------------------
    const subtitleList = el('div', {
      class: 'track-picker-list',
      role: 'group',
      'aria-label': 'Subtitle tracks',
      'aria-busy': subtitleLoading.length > 0 ? 'true' : 'false',
    });
    subtitleList.append(
      optionButton({
        selected: selectedSubtitle === null,
        iconName: 'check',
        label: 'Off',
        meta: 'No subtitles',
        onClick: () => handleSubtitle(null),
        id: 'track-picker-subtitle-off',
        dataset: { subtitleIndex: 'off' },
      }),
    );
    for (const track of subtitleTracks) {
      const index = Number(track.index);
      const selected = selectedSubtitle !== null && index === selectedSubtitle;
      const availability = subtitleAvailability(track, subtitleErrors, subtitleLoading);
      const meta = subtitleOptionMeta(track, subtitleErrors, subtitleLoading);
      const isLoading = subtitleLoading.includes(index);
      subtitleList.append(
        optionButton({
          selected,
          disabled: availability.disabled,
          busy: isLoading,
          iconName: 'check',
          label: subtitleLabel(track),
          meta,
          onClick: () => handleSubtitle(index),
          id: `track-picker-subtitle-${index}`,
          dataset: { subtitleIndex: String(index) },
        }),
      );
    }
    if (subtitleTracks.length === 0) {
      subtitleList.append(el('p', { class: 'track-picker-empty muted' }, 'No subtitle tracks are available for this title.'));
    }
    body.append(
      el(
        'section',
        { class: 'track-picker-section', 'aria-labelledby': 'track-picker-subtitle-heading' },
        el(
          'div',
          { class: 'track-picker-heading-row' },
          el('h2', { class: 'track-picker-heading', id: 'track-picker-subtitle-heading' }, 'Subtitles'),
          el('span', { class: 'track-picker-hint muted' }, 'WebVTT · ASS · Burn-in'),
        ),
        subtitleList,
      ),
    );

    if (restoreId) {
      const target = document.getElementById(restoreId);
      if (target && !target.disabled && typeof target.focus === 'function') {
        try {
          target.focus({ preventScroll: true });
        } catch {
          /* ignore */
        }
      } else {
        const fallback = body.querySelector('button:not([disabled]), [tabindex="-1"]:not([disabled])');
        if (fallback && typeof fallback.focus === 'function') {
          try {
            fallback.focus({ preventScroll: true });
          } catch {
            /* ignore */
          }
        }
      }
    }
  };

  const dialogApi = openDialog({
    id: 'track-picker-dialog',
    title: 'Audio & Subtitles',
    size: 'medium',
    body,
    actions: [
      {
        id: 'track-picker-done',
        label: 'Done',
        variant: 'text',
        onClick: (api) => {
          if (api && typeof api.close === 'function') api.close();
        },
      },
    ],
    onClose: () => {
      closed = true;
      if (typeof onClose === 'function') {
        try {
          onClose();
        } catch {
          /* ignore */
        }
      }
    },
  });

  const dialogEl = dialogApi && dialogApi.dialog ? dialogApi.dialog : null;
  if (dialogEl && !dialogEl.id) dialogEl.id = 'track-picker-dialog';
  render();

  return {
    dialog: dialogEl,
    close: () => {
      try {
        if (dialogApi && typeof dialogApi.close === 'function') dialogApi.close();
      } catch {
        /* ignore */
      }
    },
    refresh: render,
  };
}

export default openTrackPicker;
