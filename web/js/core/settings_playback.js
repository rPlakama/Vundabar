// Vundabar Web Shell — Settings → Playback section.
//
// Account defaults for track selection and Up Next are stored server-side and
// consumed by both the Web player and future clients. Volume, quality ceiling
// and subtitle timing/style are device-local and live in the player itself.

import { button, el, formField, setButtonBusy } from './components.js';
import { createFormAlert, errorMessage } from './auth_form.js';
import {
  SUBTITLE_MODES,
  normalizeLanguage,
  normalizeSubtitleMode,
  refreshPlaybackPreferences,
  savePlaybackPreferences,
} from '../player/player_preferences.js';

const LANGUAGE_SUGGESTIONS = [
  ['en', 'English'],
  ['ja', 'Japanese'],
  ['pt', 'Portuguese'],
  ['es', 'Spanish'],
  ['fr', 'French'],
  ['de', 'German'],
  ['it', 'Italian'],
  ['ko', 'Korean'],
  ['zh', 'Chinese'],
  ['ru', 'Russian'],
  ['ar', 'Arabic'],
  ['hi', 'Hindi'],
  ['nl', 'Dutch'],
  ['pl', 'Polish'],
  ['sv', 'Swedish'],
  ['tr', 'Turkish'],
];

function fieldError(field, id) {
  const node = el('p', { class: 'field-error', id, role: 'alert', hidden: true });
  node.hidden = true;
  field.wrapper.append(node);
  const before = (field.input.getAttribute('aria-describedby') || '').trim();
  field.input.setAttribute('aria-describedby', before ? `${before} ${id}` : id);
  return {
    clear() {
      node.textContent = '';
      node.hidden = true;
      field.input.removeAttribute('aria-invalid');
    },
    show(message) {
      node.textContent = message;
      node.hidden = false;
      field.input.setAttribute('aria-invalid', 'true');
    },
  };
}

export function buildPlaybackSection() {
  const status = el('p', { class: 'field-hint settings-playback-status', role: 'status', 'aria-live': 'polite' });
  const alert = createFormAlert('settings-playback-error');
  const languages = el(
    'datalist',
    { id: 'settings-playback-languages' },
    ...LANGUAGE_SUGGESTIONS.map(([code, label]) => el('option', { value: code }, label)),
  );
  const audioField = formField({
    id: 'settings-playback-audio-language',
    name: 'audio_language',
    label: 'Preferred audio language',
    type: 'text',
    required: false,
    placeholder: 'e.g. ja',
    hint: 'Optional language tag such as ja, en, or pt-BR. Leave empty to use the track marked default.',
    autocomplete: 'off',
  });
  const subtitleField = formField({
    id: 'settings-playback-subtitle-language',
    name: 'subtitle_language',
    label: 'Preferred subtitle language',
    type: 'text',
    required: false,
    placeholder: 'e.g. en',
    hint: 'Optional language tag. Used when the subtitle mode would show a track; leave empty for no language preference.',
    autocomplete: 'off',
  });
  const modeField = formField({
    id: 'settings-playback-subtitle-mode',
    name: 'subtitle_mode',
    label: 'Subtitles',
    type: 'select',
    required: false,
    value: 'auto',
    options: SUBTITLE_MODES.map((mode) => ({ value: mode.value, label: mode.label })),
    hint: 'Automatic follows the default/forced flags on each title. Forced only never shows full subtitles automatically.',
  });
  const autoField = formField({
    id: 'settings-playback-autoplay',
    name: 'auto_play_next',
    label: 'Play next episode automatically',
    type: 'toggle',
    value: true,
    hint: 'Shows an Up Next countdown when an episode ends. You can cancel it at any time.',
  });
  audioField.input.setAttribute('list', 'settings-playback-languages');
  subtitleField.input.setAttribute('list', 'settings-playback-languages');

  const audioError = fieldError(audioField, 'settings-playback-audio-error');
  const subtitleError = fieldError(subtitleField, 'settings-playback-subtitle-error');
  const saveBtn = button({
    label: 'Save playback defaults',
    type: 'submit',
    variant: 'filled',
    icon: 'check',
    id: 'settings-playback-save',
  });
  saveBtn.disabled = true;
  const form = el(
    'form',
    { class: 'form', id: 'settings-playback-form' },
    audioField.wrapper,
    subtitleField.wrapper,
    modeField.wrapper,
    autoField.wrapper,
    alert.node,
    el('div', { class: 'form-actions' }, saveBtn),
  );
  form.noValidate = true;

  const section = el(
    'section',
    { class: 'card settings-section settings-playback', 'aria-labelledby': 'settings-playback-heading' },
    el('h2', { class: 'section-title', id: 'settings-playback-heading' }, 'Playback'),
    el(
      'p',
      { class: 'muted settings-section-desc' },
      'Defaults for video playback on your account. Volume, quality ceiling, and subtitle timing/style stay on this device and can be changed from the player.',
    ),
    languages,
    form,
    status,
  );

  function applyValues(prefs) {
    audioField.input.value = prefs.audio_language || '';
    subtitleField.input.value = prefs.subtitle_language || '';
    modeField.input.value = normalizeSubtitleMode(prefs.subtitle_mode);
    autoField.input.checked = prefs.auto_play_next !== false;
  }

  let disposed = false;
  void refreshPlaybackPreferences()
    .then((prefs) => {
      if (disposed) return;
      applyValues(prefs);
      saveBtn.disabled = false;
    })
    .catch(() => {
      if (!disposed) saveBtn.disabled = false;
    });

  for (const field of [audioField, subtitleField]) {
    field.input.addEventListener('input', () => {
      if (field === audioField) audioError.clear();
      else subtitleError.clear();
      status.textContent = '';
    });
  }

  form.addEventListener('submit', async (event) => {
    event.preventDefault();
    if (saveBtn.disabled) return;
    alert.clear();
    status.textContent = '';
    audioError.clear();
    subtitleError.clear();
    const audioRaw = audioField.input.value.trim();
    const subtitleRaw = subtitleField.input.value.trim();
    const audio = normalizeLanguage(audioRaw);
    const subtitle = normalizeLanguage(subtitleRaw);
    let invalid = null;
    if (audioRaw && !audio) {
      audioError.show('Enter a language tag such as en, ja, or pt-BR.');
      invalid = audioField.input;
    } else if (subtitleRaw && !subtitle) {
      subtitleError.show('Enter a language tag such as en, ja, or pt-BR.');
      invalid = subtitleField.input;
    }
    if (invalid) {
      invalid.focus({ preventScroll: true });
      return;
    }
    setButtonBusy(saveBtn, true, 'Saving…');
    try {
      const saved = await savePlaybackPreferences({
        audio_language: audio,
        subtitle_language: subtitle,
        subtitle_mode: modeField.input.value,
        auto_play_next: !!autoField.input.checked,
      });
      if (disposed) return;
      applyValues(saved);
      status.textContent = 'Playback defaults saved.';
    } catch (error) {
      if (disposed) return;
      alert.show(errorMessage(error), false);
      status.textContent = 'Playback defaults were not saved.';
    } finally {
      if (!disposed) setButtonBusy(saveBtn, false);
    }
  });

  return {
    node: section,
    destroy() {
      disposed = true;
    },
  };
}

export default buildPlaybackSection;
