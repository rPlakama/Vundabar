// Vundabar Web Shell — Settings → Playback & Subtitles section.
//
// Account defaults (preferred audio/subtitle language, 5-mode Jellyfin-style
// subtitle selection, Up Next autoplay) and subtitle appearance & rendering
// preferences (text size, font, weight, color, drop shadow, background,
// vertical position, ASS/SSA override) sync with your account and apply
// immediately in the player. Volume, mute, quality ceiling, and subtitle timing
// offset remain device-local.

import { button, el, formField, setButtonBusy } from './components.js';
import { createFormAlert, errorMessage } from './auth_form.js';
import {
  DEFAULT_DEVICE_PREFERENCES,
  SUBTITLE_BACKGROUNDS,
  SUBTITLE_EDGE_STYLES,
  SUBTITLE_FONT_FAMILIES,
  SUBTITLE_MODES,
  SUBTITLE_POSITIONS,
  SUBTITLE_STYLES,
  SUBTITLE_TEXT_COLORS,
  SUBTITLE_TEXT_SIZES,
  SUBTITLE_TEXT_WEIGHTS,
  getDevicePreferences,
  normalizeLanguage,
  normalizeSubtitleMode,
  refreshPlaybackPreferences,
  savePlaybackPreferences,
  updateDevicePreferences,
} from '../player/player_preferences.js';

const LANGUAGE_SUGGESTIONS = [
  ['en', 'English'],
  ['ja', 'Japanese'],
  ['pt-BR', 'Portuguese (Brazil)'],
  ['pt', 'Portuguese'],
  ['es-419', 'Spanish (Latin America)'],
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

function modeHint(value) {
  const entry = SUBTITLE_MODES.find((mode) => mode.value === value);
  return (entry && entry.hint) || 'Choose how subtitles are selected automatically when playback starts.';
}

function applyPreviewAttributes(box, prefs) {
  box.dataset.subtitleStyle = prefs.subtitleStyle;
  box.dataset.subSize = prefs.subtitleTextSize;
  box.dataset.subWeight = prefs.subtitleTextWeight;
  box.dataset.subFont = prefs.subtitleFontFamily;
  box.dataset.subColor = prefs.subtitleTextColor;
  box.dataset.subEdge = prefs.subtitleEdgeStyle;
  box.dataset.subBg = prefs.subtitleBackground;
  box.dataset.subPos = prefs.subtitlePosition;
}

function buildAppearanceSubsection() {
  let device = getDevicePreferences();
  const status = el('p', { class: 'field-hint settings-playback-status', role: 'status', 'aria-live': 'polite' });

  const previewText = el(
    'span',
    { class: 'subtitle-preview-cue' },
    'The quick brown fox jumps over the lazy dog.\nSubtitle appearance preview',
  );
  const previewBox = el(
    'div',
    {
      class: 'subtitle-preview-box',
      id: 'settings-subtitle-preview',
      role: 'img',
      'aria-label': 'Live subtitle appearance preview',
    },
    previewText,
  );

  const presetField = formField({
    id: 'settings-sub-preset',
    name: 'subtitle_style',
    label: 'Appearance mode',
    type: 'select',
    value: device.subtitleStyle,
    options: SUBTITLE_STYLES,
    hint: 'Choose Custom to apply the text size, font, color, edge and background options below.',
  });
  const sizeField = formField({
    id: 'settings-sub-size',
    name: 'subtitle_text_size',
    label: 'Text size',
    type: 'select',
    value: device.subtitleTextSize,
    options: SUBTITLE_TEXT_SIZES,
  });
  const fontField = formField({
    id: 'settings-sub-font',
    name: 'subtitle_font_family',
    label: 'Font family',
    type: 'select',
    value: device.subtitleFontFamily,
    options: SUBTITLE_FONT_FAMILIES,
  });
  const weightField = formField({
    id: 'settings-sub-weight',
    name: 'subtitle_text_weight',
    label: 'Text weight',
    type: 'select',
    value: device.subtitleTextWeight,
    options: SUBTITLE_TEXT_WEIGHTS,
  });
  const colorField = formField({
    id: 'settings-sub-color',
    name: 'subtitle_text_color',
    label: 'Text color',
    type: 'select',
    value: device.subtitleTextColor,
    options: SUBTITLE_TEXT_COLORS,
  });
  const edgeField = formField({
    id: 'settings-sub-edge',
    name: 'subtitle_edge_style',
    label: 'Drop shadow / edge',
    type: 'select',
    value: device.subtitleEdgeStyle,
    options: SUBTITLE_EDGE_STYLES,
  });
  const bgField = formField({
    id: 'settings-sub-bg',
    name: 'subtitle_background',
    label: 'Background',
    type: 'select',
    value: device.subtitleBackground,
    options: SUBTITLE_BACKGROUNDS,
  });
  const posField = formField({
    id: 'settings-sub-pos',
    name: 'subtitle_position',
    label: 'Vertical position',
    type: 'select',
    value: device.subtitlePosition,
    options: SUBTITLE_POSITIONS,
  });
  const plainField = formField({
    id: 'settings-sub-plain',
    name: 'prefer_plain_subtitles',
    label: 'Override ASS/SSA styling (render as WebVTT)',
    type: 'toggle',
    value: !!device.preferPlainSubtitles,
    hint: 'Off keeps native anime/ASS styling via JASSUB. Turn on to render ASS tracks with your custom text size and colors above.',
  });

  function syncUi(next, note = '') {
    device = next;
    presetField.input.value = device.subtitleStyle;
    sizeField.input.value = device.subtitleTextSize;
    fontField.input.value = device.subtitleFontFamily;
    weightField.input.value = device.subtitleTextWeight;
    colorField.input.value = device.subtitleTextColor;
    edgeField.input.value = device.subtitleEdgeStyle;
    bgField.input.value = device.subtitleBackground;
    posField.input.value = device.subtitlePosition;
    plainField.input.checked = !!device.preferPlainSubtitles;
    applyPreviewAttributes(previewBox, device);
    if (note) status.textContent = note;
  }

  function savePatch(patch, { promoteCustom = false } = {}) {
    const nextPatch = promoteCustom && device.subtitleStyle !== 'custom'
      ? { ...patch, subtitleStyle: 'custom' }
      : patch;
    syncUi(updateDevicePreferences(nextPatch), 'Subtitle appearance saved and synced to your account.');
  }

  presetField.input.addEventListener('change', () => savePatch({ subtitleStyle: presetField.input.value }));
  sizeField.input.addEventListener('change', () => savePatch({ subtitleTextSize: sizeField.input.value }, { promoteCustom: true }));
  fontField.input.addEventListener('change', () => savePatch({ subtitleFontFamily: fontField.input.value }, { promoteCustom: true }));
  weightField.input.addEventListener('change', () => savePatch({ subtitleTextWeight: weightField.input.value }, { promoteCustom: true }));
  colorField.input.addEventListener('change', () => savePatch({ subtitleTextColor: colorField.input.value }, { promoteCustom: true }));
  edgeField.input.addEventListener('change', () => savePatch({ subtitleEdgeStyle: edgeField.input.value }, { promoteCustom: true }));
  bgField.input.addEventListener('change', () => savePatch({ subtitleBackground: bgField.input.value }, { promoteCustom: true }));
  posField.input.addEventListener('change', () => savePatch({ subtitlePosition: posField.input.value }, { promoteCustom: true }));
  plainField.input.addEventListener('change', () => savePatch({ preferPlainSubtitles: !!plainField.input.checked }));

  const resetBtn = button({
    id: 'settings-sub-reset',
    label: 'Reset subtitle appearance',
    icon: 'refresh',
    variant: 'outlined',
    onClick: () => {
      syncUi(
        updateDevicePreferences({
          subtitleStyle: DEFAULT_DEVICE_PREFERENCES.subtitleStyle,
          subtitleTextSize: DEFAULT_DEVICE_PREFERENCES.subtitleTextSize,
          subtitleTextWeight: DEFAULT_DEVICE_PREFERENCES.subtitleTextWeight,
          subtitleFontFamily: DEFAULT_DEVICE_PREFERENCES.subtitleFontFamily,
          subtitleTextColor: DEFAULT_DEVICE_PREFERENCES.subtitleTextColor,
          subtitleEdgeStyle: DEFAULT_DEVICE_PREFERENCES.subtitleEdgeStyle,
          subtitleBackground: DEFAULT_DEVICE_PREFERENCES.subtitleBackground,
          subtitlePosition: DEFAULT_DEVICE_PREFERENCES.subtitlePosition,
          preferPlainSubtitles: DEFAULT_DEVICE_PREFERENCES.preferPlainSubtitles,
        }),
        'Subtitle appearance reset to defaults.',
      );
    },
  });

  syncUi(device);

  return el(
    'div',
    { class: 'settings-subtitle-appearance', id: 'settings-subtitle-appearance' },
    el('h3', { class: 'settings-subsection-title' }, 'Subtitle appearance & rendering'),
    el(
      'p',
      { class: 'muted settings-section-desc' },
      'Customize how WebVTT and text subtitles look across your signed-in devices. Changes apply immediately in the player. Volume, mute, quality cap, and subtitle timing offset remain device-local.',
    ),
    previewBox,
    presetField.wrapper,
    el(
      'div',
      { class: 'subtitle-settings-grid' },
      sizeField.wrapper,
      fontField.wrapper,
      weightField.wrapper,
      colorField.wrapper,
      edgeField.wrapper,
      bgField.wrapper,
      posField.wrapper,
    ),
    plainField.wrapper,
    el('div', { class: 'form-actions' }, resetBtn),
    status,
  );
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
    placeholder: 'e.g. pt-BR or en',
    hint: 'Optional language tag. Used by Smart, Default, Always and Forced subtitle modes.',
    autocomplete: 'off',
  });
  const modeField = formField({
    id: 'settings-playback-subtitle-mode',
    name: 'subtitle_mode',
    label: 'Subtitle mode',
    type: 'select',
    required: false,
    value: 'auto',
    options: SUBTITLE_MODES.map((mode) => ({ value: mode.value, label: mode.label })),
    hint: modeHint('auto'),
  });
  const modeHintNode = modeField.wrapper.querySelector('.field-hint');
  modeField.input.addEventListener('change', () => {
    if (modeHintNode) modeHintNode.textContent = modeHint(modeField.input.value);
    status.textContent = '';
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
    el('h2', { class: 'section-title', id: 'settings-playback-heading' }, 'Playback & Subtitles'),
    el(
      'p',
      { class: 'muted settings-section-desc' },
      'Account-synced defaults for audio/subtitle track selection and subtitle styling. Volume, mute, quality cap, and subtitle timing offset stay local to this device.',
    ),
    languages,
    form,
    status,
    buildAppearanceSubsection(),
  );

  function applyValues(prefs) {
    audioField.input.value = prefs.audio_language || '';
    subtitleField.input.value = prefs.subtitle_language || '';
    const mode = normalizeSubtitleMode(prefs.subtitle_mode);
    modeField.input.value = mode;
    if (modeHintNode) modeHintNode.textContent = modeHint(mode);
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
