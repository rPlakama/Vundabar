// Vundabar Web Shell — Audio & Subtitle track picker dialog for the player.
//
// Built with the shell's native `<dialog>` primitive (`openDialog`): focus trap
// and focus restore are native, Escape closes the dialog (the player's global
// shortcut handler ignores keys while `dialog[open]` is present). The dialog
// body is re-rendered from the engine's live track state after each selection:
//   - Audio: selecting a stream awaits `onSelectAudio(index)` (the engine
//     renegotiates PlaybackInfo and restarts at the same position).
//   - Subtitles: selecting a WebVTT track (or "Off") calls
//     `onSelectSubtitle(index | null)` synchronously.
//
// `getState()` returns:
//   { audioStreams: WatchStreamDto[], subtitleTracks: SubtitleTrackDto[],
//     selectedAudio: number|null, selectedSubtitle: number|null, switching?: boolean }

import { clearChildren, el, icon, openDialog } from '../core/components.js';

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

function subtitleLabel(track) {
  const title = track.title ? String(track.title) : '';
  if (title) return title;
  const lang = languageName(track.language);
  return lang || `Subtitle ${track.index}`;
}

function subtitleMeta(track) {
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

function optionButton({ selected, disabled, iconName, label, meta, onClick, id, pressedAttr, dataset }) {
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
    el('span', { class: 'track-picker-mark', 'aria-hidden': 'true' }, selected ? icon(iconName || 'check', { size: 20 }) : null),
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
 *   getState: () => { audioStreams?: any[], subtitleTracks?: any[], selectedAudio?: any, selectedSubtitle?: any, switching?: boolean },
 *   onSelectAudio: (index: number) => Promise<any> | any,
 *   onSelectSubtitle: (index: number|null) => any,
 *   onClose?: () => void,
 * }} options
 * @returns {{ dialog: HTMLDialogElement, close: () => void, refresh: () => void }}
 */
export function openTrackPicker({ getState, onSelectAudio, onSelectSubtitle, onClose } = {}) {
  const stateFn = typeof getState === 'function' ? getState : () => ({});
  let busyAudio = null;
  let closed = false;

  const body = el('div', { class: 'track-picker', id: 'track-picker-body' });

  const handleAudio = async (index) => {
    if (busyAudio !== null || typeof onSelectAudio !== 'function') return;
    busyAudio = index;
    render();
    try {
      await onSelectAudio(index);
    } catch {
      /* the engine reports playback errors through its own event stream */
    } finally {
      busyAudio = null;
      if (!closed) render();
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
    const state = stateFn() || {};
    const audioStreams = Array.isArray(state.audioStreams) ? state.audioStreams : [];
    const subtitleTracks = Array.isArray(state.subtitleTracks) ? state.subtitleTracks : [];
    const selectedAudio = state.selectedAudio === null || state.selectedAudio === undefined ? null : Number(state.selectedAudio);
    const selectedSubtitle = state.selectedSubtitle === null || state.selectedSubtitle === undefined ? null : Number(state.selectedSubtitle);
    const switching = busyAudio !== null || !!state.switching;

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
              { class: 'track-picker-option is-selected is-busy', 'aria-live': 'polite' },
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

    // --- Subtitles ----------------------------------------------------------
    const subtitleList = el('div', {
      class: 'track-picker-list',
      role: 'group',
      'aria-label': 'Subtitle tracks',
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
      subtitleList.append(
        optionButton({
          selected,
          iconName: 'check',
          label: subtitleLabel(track),
          meta: subtitleMeta(track),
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
          el('span', { class: 'track-picker-hint muted' }, 'WebVTT'),
        ),
        subtitleList,
      ),
    );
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
