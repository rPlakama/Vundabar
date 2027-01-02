// Vundabar Read Extended — AO3 Work Search form controls (full parity).
//
// Keeps the primary bar compact (`Any Field`, `Fandoms`, `Rating`, `Sort by`,
// `Sort direction`) while placing full Work Info, Work Tags, and Work Stats
// inside collapsible M3 `<details>` sections. All values serialize cleanly to
// `/api/v1/read/ao3/search` and URL query state.

import { toQuery } from '../../core/api_helpers.js';
import { el, button, chip, setButtonBusy } from '../../core/components.js';
import { selectField, textField } from './api_read.js';
import { attachAo3Autocomplete } from './ao3_tags_shared.js';
import { addAo3Tags, joinAo3Tags, parseAo3Tags, removeAo3Tag } from './ao3_tag_list.js';
import {
  AO3_ADVANCED_KEYS,
  AO3_CATEGORIES,
  AO3_COMPLETION,
  AO3_CROSSOVERS,
  AO3_FILTER_KEYS,
  AO3_LANGUAGES,
  AO3_MULTI_KEYS,
  AO3_RATINGS,
  AO3_SORTS,
  AO3_SORT_DIRECTIONS,
  AO3_WARNINGS,
  emptyAo3Values,
} from './ao3_filter_defs.js';

export {
  AO3_CATEGORIES,
  AO3_COMPLETION,
  AO3_CROSSOVERS,
  AO3_FILTER_KEYS,
  AO3_LANGUAGES,
  AO3_RATINGS,
  AO3_SORTS,
  AO3_SORT_DIRECTIONS,
  AO3_WARNINGS,
} from './ao3_filter_defs.js';

const MULTI_SET = new Set(AO3_MULTI_KEYS);

/** Read all AO3 Work Search filter values from a URLSearchParams-like object. */
export function readAo3Query(query) {
  const get = (name) => {
    try {
      return query && typeof query.get === 'function' ? String(query.get(name) || '') : '';
    } catch {
      return '';
    }
  };
  const out = emptyAo3Values();
  for (const key of AO3_FILTER_KEYS) {
    if (key === 'single_chapter') {
      const raw = get(key).toLowerCase();
      out[key] = raw === 'true' || raw === '1';
    } else {
      out[key] = get(key);
    }
  }
  return out;
}

/** True when any filter is non-empty. */
export function hasAo3Filters(values) {
  return AO3_FILTER_KEYS.some((key) => {
    if (key === 'single_chapter') return Boolean(values && values.single_chapter);
    if (MULTI_SET.has(key)) return parseAo3Tags(values?.[key]).length > 0;
    return String(values?.[key] ?? '').trim() !== '';
  });
}

/** True when any advanced (Work Info / Tags / Stats) field is set. */
export function hasAdvancedAo3Filters(values) {
  return AO3_ADVANCED_KEYS.some((key) => {
    if (key === 'single_chapter') return Boolean(values && values.single_chapter);
    if (MULTI_SET.has(key)) return parseAo3Tags(values?.[key]).length > 0;
    return String(values?.[key] ?? '').trim() !== '';
  });
}

/** Serialise form values into the plain query object for `searchAo3`. */
export function ao3QueryParams(values, { limit } = {}) {
  const params = {};
  for (const key of AO3_FILTER_KEYS) {
    if (key === 'single_chapter') {
      if (values && values.single_chapter) params.single_chapter = 'true';
      continue;
    }
    const value = MULTI_SET.has(key)
      ? joinAo3Tags(values?.[key])
      : String(values?.[key] ?? '').trim();
    if (value) params[key] = value;
  }
  if (limit) params.limit = limit;
  return params;
}

/** Serialise values into a URL query string (without the leading `?`). */
export function ao3QueryString(values) {
  return toQuery(ao3QueryParams(values)).replace(/^\?/, '');
}

/** Multi-value AO3 tag input with autocomplete and removable chips. */
export function createAo3TagField({
  id = 'ao3-search-tag',
  name = 'tag',
  label = 'Additional Tags',
  placeholder = 'e.g. Fluff',
  kind = 'tag',
  initial = [],
} = {}) {
  let tags = parseAo3Tags(initial);
  const field = textField({ id, name, label, value: '', placeholder, autocomplete: 'off' });
  const chips = el('div', {
    class: 'ao3-selected-tags',
    role: 'group',
    'aria-label': `Selected ${label.toLowerCase()}`,
    hidden: true,
  });
  let ac = null;

  function render() {
    chips.replaceChildren();
    for (const tag of tags) {
      chips.appendChild(
        chip({
          label: tag,
          selected: true,
          removable: true,
          onClick: () => remove(tag, true),
          onRemove: () => remove(tag, true),
        }),
      );
    }
    chips.hidden = tags.length === 0;
  }

  function add(raw = field.input.value) {
    const value = String(raw ?? '').trim();
    if (!value) return;
    tags = addAo3Tags(tags, value);
    field.input.value = '';
    if (ac) ac.close();
    render();
  }

  function remove(tag, restoreFocus = false) {
    const needle = String(tag ?? '').trim().toLowerCase();
    const removedIndex = tags.findIndex((entry) => entry.toLowerCase() === needle);
    tags = removeAo3Tag(tags, tag);
    render();
    if (!restoreFocus) return;
    const buttons = [...chips.querySelectorAll('.chip-remove')];
    const nextIndex = removedIndex < 0 ? 0 : Math.min(removedIndex, buttons.length - 1);
    const target = buttons[nextIndex] || field.input;
    try {
      target.focus({ preventScroll: true });
    } catch {
      /* ignore */
    }
  }

  function set(values) {
    tags = parseAo3Tags(values);
    field.input.value = '';
    if (ac) ac.close();
    render();
  }

  function onKeydown(event) {
    if (event.key !== 'Enter' || event.isComposing) return;
    if (!field.input.value.trim()) return;
    const hasActiveSuggestion = field.input.getAttribute('aria-expanded') === 'true'
      && Boolean(field.wrapper.querySelector('.ao3-ac-item--active'));
    if (hasActiveSuggestion) return;
    event.preventDefault();
    add(field.input.value);
  }

  field.input.addEventListener('keydown', onKeydown);
  ac = attachAo3Autocomplete(field.input, {
    kind,
    onPick: (picked) => {
      add(picked);
      try {
        field.input.focus({ preventScroll: true });
      } catch {
        /* ignore */
      }
    },
  });
  render();

  return {
    field: field.wrapper,
    chips,
    input: field.input,
    getTags: () => tags.slice(),
    readTags: () => addAo3Tags(tags, field.input.value),
    setTags: set,
    commitPending: () => {
      if (field.input.value.trim()) add(field.input.value);
      return tags;
    },
    focus: () => {
      try {
        field.input.focus({ preventScroll: true });
      } catch {
        /* ignore */
      }
    },
    destroy: () => {
      field.input.removeEventListener('keydown', onKeydown);
      if (ac) ac.destroy();
    },
  };
}

function createMultiCheckGroup({ id, legend, options, initial }) {
  let selected = new Set(parseAo3Tags(initial).map((v) => v.toLowerCase()));
  const inputs = new Map();
  const group = el('fieldset', { class: 'ao3-chip-group', id });
  group.appendChild(el('legend', { class: 'ao3-chip-group-legend' }, legend));
  const row = el('div', { class: 'ao3-chip-group-row' });
  for (const option of options) {
    const input = el('input', {
      type: 'checkbox',
      class: 'ao3-check-input',
      name: id,
      value: option.value,
      checked: selected.has(option.value.toLowerCase()),
    });
    input.addEventListener('change', () => {
      const key = option.value.toLowerCase();
      if (input.checked) selected.add(key);
      else selected.delete(key);
    });
    inputs.set(option.value, input);
    row.appendChild(el('label', { class: 'ao3-check-pill' }, input, el('span', {}, option.label)));
  }
  group.appendChild(row);
  return {
    element: group,
    read: () => options.filter((o) => inputs.get(o.value)?.checked).map((o) => o.value).join(', '),
    set: (raw) => {
      selected = new Set(parseAo3Tags(raw).map((v) => v.toLowerCase()));
      for (const [val, input] of inputs.entries()) {
        input.checked = selected.has(val.toLowerCase());
      }
    },
  };
}

/** Build the full-parity AO3 Work Search form. */
export function createAo3SearchForm({ initial = {}, onSubmit, onClear } = {}) {
  const values = { ...emptyAo3Values(), ...(initial || {}) };

  const qField = textField({
    id: 'ao3-search-input',
    name: 'q',
    label: 'Any field',
    type: 'search',
    value: values.q,
    placeholder: 'Keyword or phrase',
    autocomplete: 'off',
  });
  const fandomField = createAo3TagField({
    id: 'ao3-search-fandom',
    name: 'fandom',
    label: 'Fandoms',
    kind: 'fandom',
    placeholder: 'e.g. Original Work',
    initial: values.fandom,
  });
  const ratingField = selectField({ id: 'ao3-search-rating', name: 'rating', label: 'Rating', value: values.rating, options: AO3_RATINGS });
  const sortField = selectField({ id: 'ao3-search-sort', name: 'sort', label: 'Sort by', value: values.sort, options: AO3_SORTS });
  const dirField = selectField({ id: 'ao3-search-dir', name: 'sort_direction', label: 'Sort direction', value: values.sort_direction || 'desc', options: AO3_SORT_DIRECTIONS });

  // Work Info
  const titleField = textField({ id: 'ao3-search-title', name: 'title', label: 'Title', value: values.title, placeholder: 'Work title', autocomplete: 'off' });
  const creatorField = textField({ id: 'ao3-search-creator', name: 'creator', label: 'Creator', value: values.creator, placeholder: 'Author or pseud', autocomplete: 'off' });
  const dateField = textField({ id: 'ao3-search-date', name: 'date', label: 'Date', value: values.date, placeholder: '> 2 weeks ago or 2022-2024', autocomplete: 'off' });
  const wordsField = textField({ id: 'ao3-search-words', name: 'words', label: 'Word count', value: values.words, placeholder: '1000-5000, >10000', autocomplete: 'off' });
  const completeField = selectField({ id: 'ao3-search-complete', name: 'complete', label: 'Completion status', value: values.complete, options: AO3_COMPLETION });
  const crossoverField = selectField({ id: 'ao3-search-crossover', name: 'crossover', label: 'Crossovers', value: values.crossover, options: AO3_CROSSOVERS });
  const languageField = selectField({ id: 'ao3-search-language', name: 'language', label: 'Language', value: values.language, options: AO3_LANGUAGES });
  const singleChapterInput = el('input', {
    id: 'ao3-search-single-chapter',
    name: 'single_chapter',
    type: 'checkbox',
    checked: Boolean(values.single_chapter),
  });
  const singleChapterRow = el(
    'label',
    { class: 'ao3-check-row', for: 'ao3-search-single-chapter' },
    singleChapterInput,
    el('span', {}, 'Single chapter (one-shots only)'),
  );

  // Work Tags
  const warningsGroup = createMultiCheckGroup({ id: 'ao3-search-warnings', legend: 'Warnings', options: AO3_WARNINGS, initial: values.warnings });
  const categoriesGroup = createMultiCheckGroup({ id: 'ao3-search-categories', legend: 'Categories', options: AO3_CATEGORIES, initial: values.categories });
  const charactersField = createAo3TagField({
    id: 'ao3-search-characters',
    name: 'characters',
    label: 'Characters',
    kind: 'character',
    placeholder: 'e.g. Natsuki Subaru',
    initial: values.characters,
  });
  const relationshipsField = createAo3TagField({
    id: 'ao3-search-relationships',
    name: 'relationships',
    label: 'Relationships',
    kind: 'relationship',
    placeholder: 'e.g. Subaru Natsuki/Ram',
    initial: values.relationships,
  });
  const tagField = createAo3TagField({
    id: 'ao3-search-tag',
    name: 'tag',
    label: 'Additional Tags',
    kind: 'freeform',
    placeholder: 'e.g. Fluff, Slow Burn',
    initial: values.tag,
  });

  // Work Stats
  const hitsField = textField({ id: 'ao3-search-hits', name: 'hits', label: 'Hits', value: values.hits, placeholder: '>1000 or 100-500', autocomplete: 'off' });
  const kudosField = textField({ id: 'ao3-search-kudos', name: 'kudos', label: 'Kudos', value: values.kudos, placeholder: '>100', autocomplete: 'off' });
  const commentsField = textField({ id: 'ao3-search-comments', name: 'comments', label: 'Comments', value: values.comments, placeholder: '>10', autocomplete: 'off' });
  const bookmarksField = textField({ id: 'ao3-search-bookmarks', name: 'bookmarks', label: 'Bookmarks', value: values.bookmarks, placeholder: '>50', autocomplete: 'off' });

  const advancedDetails = el(
    'details',
    { class: 'ao3-advanced', open: hasAdvancedAo3Filters(values) },
    el('summary', { class: 'ao3-advanced-summary' }, 'Work Info, Tags & Stats filters'),
    el(
      'div',
      { class: 'ao3-advanced-body' },
      el(
        'div',
        { class: 'ao3-section' },
        el('h3', { class: 'ao3-section-title' }, 'Work Info'),
        el(
          'div',
          { class: 'ao3-filter-grid' },
          titleField.wrapper,
          creatorField.wrapper,
          dateField.wrapper,
          wordsField.wrapper,
          completeField.wrapper,
          crossoverField.wrapper,
          languageField.wrapper,
        ),
        singleChapterRow,
      ),
      el(
        'div',
        { class: 'ao3-section' },
        el('h3', { class: 'ao3-section-title' }, 'Work Tags'),
        warningsGroup.element,
        categoriesGroup.element,
        el(
          'div',
          { class: 'ao3-filter-grid' },
          charactersField.field,
          relationshipsField.field,
          tagField.field,
        ),
        charactersField.chips,
        relationshipsField.chips,
        tagField.chips,
      ),
      el(
        'div',
        { class: 'ao3-section' },
        el('h3', { class: 'ao3-section-title' }, 'Work Stats'),
        el(
          'div',
          { class: 'ao3-filter-grid' },
          hitsField.wrapper,
          kudosField.wrapper,
          commentsField.wrapper,
          bookmarksField.wrapper,
        ),
      ),
    ),
  );

  const submitBtn = button({ label: 'Search AO3', icon: 'search', variant: 'filled', type: 'submit', id: 'ao3-search-submit' });
  const clearBtn = button({
    label: 'Clear',
    icon: 'close',
    variant: 'text',
    type: 'button',
    id: 'ao3-search-clear',
    onClick: () => {
      const blank = emptyAo3Values();
      setValues(blank);
      if (typeof onClear === 'function') onClear();
      else if (typeof onSubmit === 'function') onSubmit(blank);
    },
  });

  const form = el(
    'form',
    { class: 'ao3-search-form', id: 'ao3-search-form', role: 'search', novalidate: '' },
    el(
      'div',
      { class: 'ao3-filter-grid' },
      qField.wrapper,
      fandomField.field,
      ratingField.wrapper,
      sortField.wrapper,
      dirField.wrapper,
    ),
    fandomField.chips,
    advancedDetails,
    el(
      'div',
      { class: 'ao3-filter-actions' },
      submitBtn,
      clearBtn,
      el('span', { class: 'ao3-filter-hint' }, 'Passive rate-governed AO3 browsing; numeric and date fields accept ranges (1000-5000) and operators (>1000, <500).'),
    ),
  );

  function readValues() {
    return {
      q: qField.input.value.trim(),
      title: titleField.input.value.trim(),
      creator: creatorField.input.value.trim(),
      date: dateField.input.value.trim(),
      complete: completeField.select.value || '',
      crossover: crossoverField.select.value || '',
      single_chapter: Boolean(singleChapterInput.checked),
      words: wordsField.input.value.trim(),
      language: languageField.select.value || '',
      fandom: joinAo3Tags(fandomField.readTags()),
      rating: ratingField.select.value || '',
      warnings: warningsGroup.read(),
      categories: categoriesGroup.read(),
      characters: joinAo3Tags(charactersField.readTags()),
      relationships: joinAo3Tags(relationshipsField.readTags()),
      tag: joinAo3Tags(tagField.readTags()),
      hits: hitsField.input.value.trim(),
      kudos: kudosField.input.value.trim(),
      comments: commentsField.input.value.trim(),
      bookmarks: bookmarksField.input.value.trim(),
      sort: sortField.select.value || '',
      sort_direction: dirField.select.value || '',
    };
  }

  function setValues(next = {}) {
    const setText = (key, input) => {
      if (key in next) input.value = next[key] == null ? '' : String(next[key]);
    };
    setText('q', qField.input);
    setText('title', titleField.input);
    setText('creator', creatorField.input);
    setText('date', dateField.input);
    setText('words', wordsField.input);
    setText('hits', hitsField.input);
    setText('kudos', kudosField.input);
    setText('comments', commentsField.input);
    setText('bookmarks', bookmarksField.input);
    if ('complete' in next) completeField.select.value = next.complete || '';
    if ('crossover' in next) crossoverField.select.value = next.crossover || '';
    if ('language' in next) languageField.select.value = next.language || '';
    if ('rating' in next) ratingField.select.value = next.rating || '';
    if ('sort' in next) sortField.select.value = next.sort || '';
    if ('sort_direction' in next) dirField.select.value = next.sort_direction || 'desc';
    if ('single_chapter' in next) singleChapterInput.checked = Boolean(next.single_chapter);
    if ('fandom' in next) fandomField.setTags(next.fandom);
    if ('characters' in next) charactersField.setTags(next.characters);
    if ('relationships' in next) relationshipsField.setTags(next.relationships);
    if ('tag' in next) tagField.setTags(next.tag);
    if ('warnings' in next) warningsGroup.set(next.warnings);
    if ('categories' in next) categoriesGroup.set(next.categories);
  }

  function setBusy(busy) {
    setButtonBusy(submitBtn, Boolean(busy), 'Searching…');
    clearBtn.disabled = Boolean(busy);
  }

  form.addEventListener('submit', (event) => {
    event.preventDefault();
    fandomField.commitPending();
    charactersField.commitPending();
    relationshipsField.commitPending();
    tagField.commitPending();
    if (typeof onSubmit === 'function') onSubmit(readValues());
  });

  return {
    element: form,
    readValues,
    setValues,
    setBusy,
    focusInput: () => {
      try {
        qField.input.focus({ preventScroll: true });
      } catch {
        /* ignore */
      }
    },
    destroy: () => {
      fandomField.destroy();
      charactersField.destroy();
      relationshipsField.destroy();
      tagField.destroy();
    },
    fields: { q: qField.input, fandom: fandomField.input, tag: tagField.input, rating: ratingField.select, sort: sortField.select },
    submitBtn,
    clearBtn,
  };
}

export default {
  createAo3SearchForm,
  createAo3TagField,
  readAo3Query,
  ao3QueryParams,
  ao3QueryString,
  hasAo3Filters,
  hasAdvancedAo3Filters,
};
