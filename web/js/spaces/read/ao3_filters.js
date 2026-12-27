// Vundabar Read Extended — AO3 search/browse form controls.
//
// Builds the labelled filter form (`q`, `fandom`, `tag`, `rating`, `sort`),
// reads/writes `?q=&fandom=...` URL state, and serialises values into the
// `/api/v1/read/ao3/search` query object.

import { el, button, chip, icon, setButtonBusy } from '../../core/components.js';
import { selectField, textField } from './api_read.js';
import { attachAo3Autocomplete } from './ao3_tags_shared.js';
import { addAo3Tags, joinAo3Tags, parseAo3Tags, removeAo3Tag } from './ao3_tag_list.js';

export const AO3_RATINGS = Object.freeze([
  { value: '', label: 'Any rating' },
  { value: 'general', label: 'General audiences' },
  { value: 'teen', label: 'Teen and up' },
  { value: 'mature', label: 'Mature' },
  { value: 'explicit', label: 'Explicit' },
  { value: 'not_rated', label: 'Not rated' },
]);

export const AO3_SORTS = Object.freeze([
  { value: '', label: 'Best match' },
  { value: 'updated', label: 'Recently updated' },
  { value: 'kudos', label: 'Most kudos' },
  { value: 'words', label: 'Most words' },
  { value: 'title', label: 'Title A–Z' },
]);

export const AO3_FILTER_KEYS = Object.freeze(['q', 'fandom', 'tag', 'rating', 'sort']);

/** Read the AO3 filter values from a URLSearchParams-like object. */
export function readAo3Query(query) {
  const get = (name) => {
    try {
      return query && typeof query.get === 'function' ? String(query.get(name) || '') : '';
    } catch {
      return '';
    }
  };
  return {
    q: get('q'),
    fandom: get('fandom'),
    tag: get('tag'),
    rating: get('rating'),
    sort: get('sort'),
  };
}

/** True when any filter is non-empty. */
export function hasAo3Filters(values) {
  return AO3_FILTER_KEYS.some((key) => {
    if (key === 'tag') return parseAo3Tags(values?.tag).length > 0;
    return String(values?.[key] ?? '').trim() !== '';
  });
}

/** Serialise form values into the plain query object for `searchAo3`. */
export function ao3QueryParams(values, { limit } = {}) {
  const params = {};
  for (const key of AO3_FILTER_KEYS) {
    const value = key === 'tag'
      ? joinAo3Tags(values?.tag)
      : String(values?.[key] ?? '').trim();
    if (value) params[key] = value;
  }
  if (limit) params.limit = limit;
  return params;
}

/** Serialise values into a URL query string (without the leading `?`). */
export function ao3QueryString(values) {
  const params = new URLSearchParams();
  for (const [key, value] of Object.entries(ao3QueryParams(values))) {
    params.set(key, String(value));
  }
  return params.toString();
}

function selectValues(options, current) {
  return options.map((option) => ({ value: option.value, label: option.label }));
}

/**
 * Tag filter field with autocomplete and removable tag labels.
 * Typing a tag and pressing Enter (or picking an autocomplete suggestion)
 * commits it to a chip and clears the input. Multiple tags are allowed and
 * serialize back to AO3's comma-separated `tag` query value.
 * @returns {{ field: HTMLElement, chips: HTMLElement, input: HTMLInputElement,
 *   getTags: () => string[], readTags: () => string[], setTags: (value: any) => void,
 *   commitPending: () => string[], focus: () => void, destroy: () => void }}
 */
export function createAo3TagField({
  id = 'ao3-search-tag',
  name = 'tag',
  label = 'Tag',
  placeholder = 'e.g. Fluff',
  initial = [],
} = {}) {
  let tags = parseAo3Tags(initial);
  const field = textField({
    id,
    name,
    label,
    value: '',
    placeholder,
    autocomplete: 'off',
  });
  const chips = el('div', {
    class: 'ao3-selected-tags',
    role: 'group',
    'aria-label': 'Selected tags',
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

  function readTags() {
    return addAo3Tags(tags, field.input.value);
  }

  function commitPending() {
    if (field.input.value.trim()) add(field.input.value);
    return tags;
  }

  function focus() {
    try {
      field.input.focus({ preventScroll: true });
    } catch {
      /* ignore */
    }
  }

  function onKeydown(event) {
    if (event.key !== 'Enter' || event.isComposing) return;
    if (!field.input.value.trim()) return;
    // Let the autocomplete combobox pick an arrow-highlighted suggestion first;
    // otherwise Enter commits the typed tag to a chip without submitting.
    const hasActiveSuggestion = field.input.getAttribute('aria-expanded') === 'true'
      && Boolean(field.wrapper.querySelector('.ao3-ac-item--active'));
    if (hasActiveSuggestion) return;
    event.preventDefault();
    add(field.input.value);
  }

  field.input.addEventListener('keydown', onKeydown);
  ac = attachAo3Autocomplete(field.input, {
    kind: 'tag',
    onPick: (name) => {
      add(name);
      focus();
    },
  });
  render();

  return {
    field: field.wrapper,
    chips,
    input: field.input,
    getTags: () => tags.slice(),
    readTags,
    setTags: set,
    commitPending,
    focus,
    destroy: () => {
      field.input.removeEventListener('keydown', onKeydown);
      if (ac) ac.destroy();
    },
  };
}

/**
 * Build the AO3 search form.
 * @param {{ initial?: object, onSubmit?: (values: object) => void, onClear?: () => void }} options
 * @returns {{ element: HTMLElement, readValues: () => object, setValues: (values: object) => void,
 *             setBusy: (busy: boolean) => void, focusInput: () => void, fields: object }}
 */
export function createAo3SearchForm({ initial = {}, onSubmit, onClear } = {}) {
  const values = { q: '', fandom: '', tag: '', rating: '', sort: '', ...(initial || {}) };
  const qField = textField({
    id: 'ao3-search-input',
    name: 'q',
    label: 'Search AO3',
    type: 'search',
    value: values.q,
    placeholder: 'Title, author, or keyword',
    autocomplete: 'off',
  });
  const fandomField = textField({
    id: 'ao3-search-fandom',
    name: 'fandom',
    label: 'Fandom',
    value: values.fandom,
    placeholder: 'e.g. Original Work',
    autocomplete: 'off',
  });
  const tagField = createAo3TagField({
    id: 'ao3-search-tag',
    name: 'tag',
    label: 'Tag',
    placeholder: 'e.g. Fluff',
    initial: values.tag,
  });
  const ratingField = selectField({
    id: 'ao3-search-rating',
    name: 'rating',
    label: 'Rating',
    value: values.rating,
    options: selectValues(AO3_RATINGS, values.rating),
  });
  const sortField = selectField({
    id: 'ao3-search-sort',
    name: 'sort',
    label: 'Sort by',
    value: values.sort,
    options: selectValues(AO3_SORTS, values.sort),
  });
  const submitBtn = button({ label: 'Search AO3', icon: 'search', variant: 'filled', type: 'submit', id: 'ao3-search-submit' });
  const clearBtn = button({
    label: 'Clear',
    icon: 'close',
    variant: 'text',
    type: 'button',
    id: 'ao3-search-clear',
    onClick: () => {
      setValues({ q: '', fandom: '', tag: '', rating: '', sort: '' });
      if (typeof onClear === 'function') onClear();
      else if (typeof onSubmit === 'function') onSubmit({ q: '', fandom: '', tag: '', rating: '', sort: '' });
    },
  });

  const form = el(
    'form',
    { class: 'ao3-search-form', id: 'ao3-search-form', role: 'search', novalidate: '' },
    el(
      'div',
      { class: 'ao3-filter-grid' },
      qField.wrapper,
      fandomField.wrapper,
      tagField.field,
      ratingField.wrapper,
      sortField.wrapper,
    ),
    tagField.chips,
    el(
      'div',
      { class: 'ao3-filter-actions' },
      submitBtn,
      clearBtn,
      el('span', { class: 'ao3-filter-hint' }, 'Results come from AO3 through the server’s passive rate-governed client; cached results are shown when AO3 is unreachable.'),
    ),
  );

  function readValues() {
    return {
      q: qField.input.value.trim(),
      fandom: fandomField.input.value.trim(),
      tag: joinAo3Tags(tagField.readTags()),
      rating: ratingField.select.value || '',
      sort: sortField.select.value || '',
    };
  }

  function setValues(next = {}) {
    for (const key of AO3_FILTER_KEYS) {
      if (!(key in next)) continue;
      const value = next[key] === undefined || next[key] === null ? '' : String(next[key]);
      if (key === 'q') qField.input.value = value;
      else if (key === 'fandom') fandomField.input.value = value;
      else if (key === 'tag') tagField.setTags(value);
      else if (key === 'rating') ratingField.select.value = value;
      else if (key === 'sort') sortField.select.value = value;
    }
  }

  function setBusy(busy) {
    setButtonBusy(submitBtn, Boolean(busy), 'Searching…');
    clearBtn.disabled = Boolean(busy);
  }

  const fandomAc = attachAo3Autocomplete(fandomField.input, { kind: 'fandom' });

  form.addEventListener('submit', (event) => {
    event.preventDefault();
    fandomAc.close();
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
      fandomAc.destroy();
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
};
