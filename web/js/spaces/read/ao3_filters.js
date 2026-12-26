// Vundabar Read Extended — AO3 search/browse form controls.
//
// Builds the labelled filter form (`q`, `fandom`, `tag`, `rating`, `sort`),
// reads/writes `?q=&fandom=...` URL state, and serialises values into the
// `/api/v1/read/ao3/search` query object.

import { el, button, icon, setButtonBusy } from '../../core/components.js';
import { selectField, textField } from './api_read.js';
import { attachAo3Autocomplete } from './ao3_tags_shared.js';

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
  return AO3_FILTER_KEYS.some((key) => String(values?.[key] ?? '').trim() !== '');
}

/** Serialise form values into the plain query object for `searchAo3`. */
export function ao3QueryParams(values, { limit } = {}) {
  const params = {};
  for (const key of AO3_FILTER_KEYS) {
    const value = String(values?.[key] ?? '').trim();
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
  const tagField = textField({
    id: 'ao3-search-tag',
    name: 'tag',
    label: 'Tag',
    value: values.tag,
    placeholder: 'e.g. Fluff',
    autocomplete: 'off',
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
      tagField.wrapper,
      ratingField.wrapper,
      sortField.wrapper,
    ),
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
      tag: tagField.input.value.trim(),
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
      else if (key === 'tag') tagField.input.value = value;
      else if (key === 'rating') ratingField.select.value = value;
      else if (key === 'sort') sortField.select.value = value;
    }
  }

  function setBusy(busy) {
    setButtonBusy(submitBtn, Boolean(busy), 'Searching…');
    clearBtn.disabled = Boolean(busy);
  }

  const fandomAc = attachAo3Autocomplete(fandomField.input, { kind: 'fandom' });
  const tagAc = attachAo3Autocomplete(tagField.input, { kind: 'tag' });

  form.addEventListener('submit', (event) => {
    event.preventDefault();
    fandomAc.close();
    tagAc.close();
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
      tagAc.destroy();
    },
    fields: { q: qField.input, fandom: fandomField.input, tag: tagField.input, rating: ratingField.select, sort: sortField.select },
    submitBtn,
    clearBtn,
  };
}

export default { createAo3SearchForm, readAo3Query, ao3QueryParams, ao3QueryString, hasAo3Filters };
