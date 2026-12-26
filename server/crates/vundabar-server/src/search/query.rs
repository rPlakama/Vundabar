//! Tag-aware search query parser (`@tag`, `!@tag`, quoted multi-word tags).
//!
//! Contract shared with the Web and Mobile clients:
//! * `@isekai` includes entries tagged `isekai` (multiple includes are ANDed).
//! * `!@harem` excludes entries tagged `harem`.
//! * `@"science fiction"` / `!@"slow burn"` match multi-word tags.
//! * `@<LibraryName>` / `!@<LibraryName>` and Read-space `@AO3` are parsed by
//!   the same rules; the parent module's `resolve_library_scope` partitions
//!   them from content tags per request (accessible library names win over
//!   same-named tags; inaccessible names stay tags so ACL boundaries are not
//!   disclosed).
//! * Everything else is free text. `?` and `#` inside text are preserved.
//! * Tags are trimmed, lowercased (Unicode-aware) and de-duplicated.
//! * A tag at a token boundary is recognized only when the token starts with
//!   `@` (include) or `!@` (exclude); `foo@bar` and `!important` stay text.
//!   A bare `@` / `!@` is an empty directive and is dropped from tags and text.
//!
//! [`ParsedQuery::text`] keeps the free-text remainder verbatim (minus quotes),
//! while [`text_tokens`] derives the alphanumeric search tokens used by both
//! the `nucleo` fuzzy index and the SQLite FTS5 fallback.

use vundabar_types::ParsedQuery;

/// Parse `@tag`, `!@tag` and quoted multi-word tags out of a raw query string.
///
/// Tag order follows first appearance; duplicates (case-insensitively) are
/// collapsed. A tag that appears as both include and exclude stays in both
/// lists; exclusion wins during filtering.
#[must_use]
pub fn parse_query(raw: &str) -> ParsedQuery {
    let mut parsed = ParsedQuery::default();
    let mut text_parts: Vec<String> = Vec::new();
    let mut chars = raw.trim().chars().peekable();
    while let Some(&c) = chars.peek() {
        if c.is_whitespace() {
            chars.next();
            continue;
        }
        // Decide whether this token is a tag directive (`@tag` / `!@tag`).
        let mut lookahead = chars.clone();
        let (is_tag, exclude) = match (lookahead.next(), lookahead.next()) {
            (Some('!'), Some('@')) => {
                chars.next();
                chars.next();
                (true, true)
            }
            (Some('@'), _) => {
                chars.next();
                (true, false)
            }
            _ => (false, false),
        };
        if is_tag {
            let mut quoted = false;
            let mut buf = String::new();
            while let Some(&ch) = chars.peek() {
                chars.next();
                if ch == '"' {
                    quoted = !quoted;
                    continue;
                }
                if ch.is_whitespace() && !quoted {
                    break;
                }
                buf.push(ch);
            }
            let tag = buf.trim().to_lowercase();
            if !tag.is_empty() {
                let target = if exclude {
                    &mut parsed.exclude_tags
                } else {
                    &mut parsed.include_tags
                };
                if !target.contains(&tag) {
                    target.push(tag);
                }
            }
            continue;
        }
        // Free-text token; quotes keep words together but are stripped from
        // the stored text. A lone `#`/`?` stays in the token as typed.
        let mut quoted = false;
        let mut buf = String::new();
        while let Some(&ch) = chars.peek() {
            if ch.is_whitespace() && !quoted {
                break;
            }
            chars.next();
            if ch == '"' {
                quoted = !quoted;
                continue;
            }
            buf.push(ch);
        }
        let text = buf.trim();
        if !text.is_empty() {
            text_parts.push(text.to_owned());
        }
    }
    parsed.text = text_parts.join(" ");
    parsed
}

/// Split free text into alphanumeric search tokens (Unicode-aware).
///
/// Both matching engines consume the same tokens: the fuzzy index builds one
/// `nucleo` atom per token, and the FTS5 fallback quotes each token. This
/// keeps punctuation such as `?`, `#`, `:`, or `'` in [`ParsedQuery::text`]
/// (so the response echoes what the user typed and `#`/`?` are never treated as
/// directives) while still matching `Frieren?` against `Frieren`.
#[must_use]
pub(crate) fn text_tokens(text: &str) -> Vec<String> {
    text.split(|c: char| !c.is_alphanumeric())
        .filter(|token| !token.is_empty())
        .map(str::to_owned)
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tags_quotes_and_text_parse_together() {
        let q = parse_query("dragon @isekai !@harem @\"science fiction\" !@\"slow burn\" tail");
        assert_eq!(q.include_tags, vec!["isekai", "science fiction"]);
        assert_eq!(q.exclude_tags, vec!["harem", "slow burn"]);
        assert_eq!(q.text, "dragon tail");
    }

    #[test]
    fn tags_are_lowercased_and_deduplicated() {
        let q = parse_query("  @Drama   @drama !@Harem !@harem  ");
        assert_eq!(q.include_tags, vec!["drama"]);
        assert_eq!(q.exclude_tags, vec!["harem"]);
        assert!(q.text.is_empty());
    }

    #[test]
    fn empty_and_whitespace_queries_are_empty() {
        for raw in ["", "   ", "\t\n"] {
            let q = parse_query(raw);
            assert!(q.text.is_empty());
            assert!(q.include_tags.is_empty());
            assert!(q.exclude_tags.is_empty());
        }
    }

    #[test]
    fn unicode_tags_are_lowercased_and_deduped() {
        let q = parse_query("@Über @ÄCTION @über @Märchen");
        assert_eq!(q.include_tags, vec!["über", "äction", "märchen"]);
        assert!(q.text.is_empty());
    }

    #[test]
    fn question_and_hash_marks_stay_in_free_text() {
        let q = parse_query("what? #isekai @tag#1");
        assert_eq!(q.text, "what? #isekai");
        assert_eq!(q.include_tags, vec!["tag#1"]);
        assert!(q.exclude_tags.is_empty());
    }

    #[test]
    fn quoted_free_text_groups_words() {
        let q = parse_query("\"science fiction\" @tag");
        assert_eq!(q.text, "science fiction");
        assert_eq!(q.include_tags, vec!["tag"]);
    }

    #[test]
    fn lone_markers_and_embedded_at_signs_stay_text() {
        let q = parse_query("@ !@ foo@bar !important @");
        assert_eq!(q.text, "foo@bar !important");
        assert!(q.include_tags.is_empty());
        assert!(q.exclude_tags.is_empty());
    }

    #[test]
    fn unclosed_quotes_consume_to_end() {
        let q = parse_query("@\"science fiction");
        assert_eq!(q.include_tags, vec!["science fiction"]);
        let q2 = parse_query("\"science fiction");
        assert_eq!(q2.text, "science fiction");
    }

    #[test]
    fn same_tag_can_be_included_and_excluded() {
        let q = parse_query("@tag !@tag");
        assert_eq!(q.include_tags, vec!["tag"]);
        assert_eq!(q.exclude_tags, vec!["tag"]);
    }

    #[test]
    fn text_tokens_are_alphanumeric_runs() {
        assert_eq!(
            text_tokens("Frieren? #isekai science-fiction über!"),
            vec!["Frieren", "isekai", "science", "fiction", "über"]
        );
        assert!(text_tokens("??? --- #").is_empty());
        assert_eq!(text_tokens("Frieren's"), vec!["Frieren", "s"]);
    }
}
