// Vundabar Read Extended — shared AO3 Work Search & Tag Search option tables.
//
// Single source of truth for every AO3 Work Search field, enum value, and
// multi-value tag key used by `ao3_filters.js`, `ao3_hub.js`, and `ao3_tag_view.js`.

export const AO3_RATINGS = Object.freeze([
  { value: '', label: 'Any rating' },
  { value: 'general', label: 'General audiences' },
  { value: 'teen', label: 'Teen and up' },
  { value: 'mature', label: 'Mature' },
  { value: 'explicit', label: 'Explicit' },
  { value: 'not_rated', label: 'Not rated' },
]);

export const AO3_WARNINGS = Object.freeze([
  { value: 'cntw', label: 'Creator Chose Not To Use Archive Warnings' },
  { value: 'violence', label: 'Graphic Depictions Of Violence' },
  { value: 'death', label: 'Major Character Death' },
  { value: 'none', label: 'No Archive Warnings Apply' },
  { value: 'noncon', label: 'Rape/Non-Con' },
  { value: 'underage', label: 'Underage Sex' },
]);

export const AO3_CATEGORIES = Object.freeze([
  { value: 'F/F', label: 'F/F' },
  { value: 'F/M', label: 'F/M' },
  { value: 'Gen', label: 'Gen' },
  { value: 'M/M', label: 'M/M' },
  { value: 'Multi', label: 'Multi' },
  { value: 'Other', label: 'Other' },
]);

export const AO3_COMPLETION = Object.freeze([
  { value: '', label: 'All works' },
  { value: 'true', label: 'Complete works only' },
  { value: 'false', label: 'Works in progress only' },
]);

export const AO3_CROSSOVERS = Object.freeze([
  { value: '', label: 'Include crossovers' },
  { value: 'false', label: 'Exclude crossovers' },
  { value: 'true', label: 'Only crossovers' },
]);

export const AO3_SORTS = Object.freeze([
  { value: 'best_match', label: 'Best match' },
  { value: 'author', label: 'Creator' },
  { value: 'title', label: 'Title' },
  { value: 'created', label: 'Date posted' },
  { value: 'updated', label: 'Date updated' },
  { value: 'words', label: 'Word count' },
  { value: 'hits', label: 'Hits' },
  { value: 'kudos', label: 'Kudos' },
  { value: 'comments', label: 'Comments' },
  { value: 'bookmarks', label: 'Bookmarks' },
]);

export const AO3_SORT_DIRECTIONS = Object.freeze([
  { value: 'desc', label: 'Descending' },
  { value: 'asc', label: 'Ascending' },
]);

export const AO3_LANGUAGES = Object.freeze([
  { value: '', label: 'Any language' },
  { value: 'en', label: 'English' },
  { value: 'ptBR', label: 'Português brasileiro' },
  { value: 'ptPT', label: 'Português europeu' },
  { value: 'es', label: 'Español' },
  { value: 'fr', label: 'Français' },
  { value: 'de', label: 'Deutsch' },
  { value: 'it', label: 'Italiano' },
  { value: 'ru', label: 'Русский' },
  { value: 'ja', label: '日本語' },
  { value: 'zh', label: '中文-普通话 國語' },
  { value: 'ko', label: '한국어' },
  { value: 'pl', label: 'Polski' },
  { value: 'nl', label: 'Nederlands' },
  { value: 'sv', label: 'Svenska' },
  { value: 'tr', label: 'Türkçe' },
  { value: 'uk', label: 'Українська' },
  { value: 'ar', label: 'العربية' },
  { value: 'id', label: 'Bahasa Indonesia' },
  { value: 'vi', label: 'Tiếng Việt' },
  { value: 'fi', label: 'Suomi' },
  { value: 'cs', label: 'Čeština' },
]);

export const AO3_TAG_KINDS = Object.freeze([
  { value: 'tag', label: 'All tag types' },
  { value: 'fandom', label: 'Fandoms' },
  { value: 'relationship', label: 'Relationships' },
  { value: 'character', label: 'Characters' },
  { value: 'freeform', label: 'Additional Tags' },
]);

export const AO3_MULTI_KEYS = Object.freeze([
  'fandom',
  'characters',
  'relationships',
  'tag',
  'warnings',
  'categories',
]);

export const AO3_ADVANCED_KEYS = Object.freeze([
  'title',
  'creator',
  'date',
  'complete',
  'crossover',
  'single_chapter',
  'words',
  'language',
  'warnings',
  'categories',
  'characters',
  'relationships',
  'tag',
  'hits',
  'kudos',
  'comments',
  'bookmarks',
]);

export const AO3_FILTER_KEYS = Object.freeze([
  'q',
  'title',
  'creator',
  'date',
  'complete',
  'crossover',
  'single_chapter',
  'words',
  'language',
  'fandom',
  'rating',
  'warnings',
  'categories',
  'characters',
  'relationships',
  'tag',
  'hits',
  'kudos',
  'comments',
  'bookmarks',
  'sort',
  'sort_direction',
]);

export function emptyAo3Values() {
  const out = {};
  for (const key of AO3_FILTER_KEYS) {
    out[key] = key === 'single_chapter' ? false : '';
  }
  return out;
}
