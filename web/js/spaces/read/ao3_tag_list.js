// Pure tag-list helpers for AO3 search/browse filter inputs.
//
// AO3's `work_search[other_tag_names]` field takes a comma-separated tag
// string while the UI renders each selected tag as a removable chip and keeps
// the text input empty for the next entry. These helpers normalize both forms
// (case-insensitive dedupe, trim, comma splitting) for URL/query persistence
// and chip rendering.

function splitRaw(values) {
  const items = Array.isArray(values) ? values : [values];
  const out = [];
  for (const item of items) {
    if (item === undefined || item === null) continue;
    for (const part of String(item).split(',')) {
      const tag = part.trim();
      if (tag) out.push(tag);
    }
  }
  return out;
}

/** Normalize a string or array into unique, trimmed tag names. */
export function parseAo3Tags(value) {
  const seen = new Set();
  const tags = [];
  for (const tag of splitRaw(value)) {
    const key = tag.toLowerCase();
    if (seen.has(key)) continue;
    seen.add(key);
    tags.push(tag);
  }
  return tags;
}

/** Serialize tags into the comma-separated AO3 query field value. */
export function joinAo3Tags(tags) {
  return parseAo3Tags(tags).join(', ');
}

/** Append one or more tags, preserving order and removing duplicates. */
export function addAo3Tags(tags, raw) {
  return parseAo3Tags([...parseAo3Tags(tags), raw]);
}

/** Remove a tag case-insensitively. */
export function removeAo3Tag(tags, tag) {
  const needle = String(tag ?? '').trim().toLowerCase();
  if (!needle) return parseAo3Tags(tags);
  return parseAo3Tags(tags).filter((entry) => entry.toLowerCase() !== needle);
}

export default { parseAo3Tags, joinAo3Tags, addAo3Tags, removeAo3Tag };
