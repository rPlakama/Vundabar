//! Language-tag matching and preference-tag validation for Watch playback.
//!
//! Embedded container tracks commonly carry ISO 639-2 codes (`eng`, `jpn`),
//! external subtitle files carry ISO 639-1 codes (`en`, `ja`), and clients may
//! send either form plus a region/script suffix (`pt-BR`, `zh-Hant`). Matching
//! canonicalizes both sides to a shared primary language code and compares
//! them case-insensitively; a primary-subtag fallback keeps unlisted codes
//! working without a full ISO 639 registry dependency.

/// Common ISO 639-1, ISO 639-2/B and ISO 639-2/T codes mapped to the
/// canonical ISO 639-1 primary code used for matching.
const LANGUAGE_CODES: &[(&str, &str)] = &[
    ("af", "af"),
    ("afr", "af"),
    ("sq", "sq"),
    ("sqi", "sq"),
    ("alb", "sq"),
    ("ar", "ar"),
    ("ara", "ar"),
    ("hy", "hy"),
    ("hye", "hy"),
    ("arm", "hy"),
    ("az", "az"),
    ("aze", "az"),
    ("eu", "eu"),
    ("eus", "eu"),
    ("baq", "eu"),
    ("be", "be"),
    ("bel", "be"),
    ("bn", "bn"),
    ("ben", "bn"),
    ("bs", "bs"),
    ("bos", "bs"),
    ("bg", "bg"),
    ("bul", "bg"),
    ("my", "my"),
    ("mya", "my"),
    ("bur", "my"),
    ("ca", "ca"),
    ("cat", "ca"),
    ("zh", "zh"),
    ("zho", "zh"),
    ("chi", "zh"),
    ("hr", "hr"),
    ("hrv", "hr"),
    ("cs", "cs"),
    ("ces", "cs"),
    ("cze", "cs"),
    ("da", "da"),
    ("dan", "da"),
    ("nl", "nl"),
    ("nld", "nl"),
    ("dut", "nl"),
    ("en", "en"),
    ("eng", "en"),
    ("et", "et"),
    ("est", "et"),
    ("fil", "fil"),
    ("fi", "fi"),
    ("fin", "fi"),
    ("fr", "fr"),
    ("fra", "fr"),
    ("fre", "fr"),
    ("gl", "gl"),
    ("glg", "gl"),
    ("ka", "ka"),
    ("kat", "ka"),
    ("geo", "ka"),
    ("de", "de"),
    ("deu", "de"),
    ("ger", "de"),
    ("el", "el"),
    ("ell", "el"),
    ("gre", "el"),
    ("he", "he"),
    ("heb", "he"),
    ("iw", "he"),
    ("hi", "hi"),
    ("hin", "hi"),
    ("hu", "hu"),
    ("hun", "hu"),
    ("is", "is"),
    ("isl", "is"),
    ("ice", "is"),
    ("id", "id"),
    ("ind", "id"),
    ("ga", "ga"),
    ("gle", "ga"),
    ("it", "it"),
    ("ita", "it"),
    ("ja", "ja"),
    ("jpn", "ja"),
    ("kk", "kk"),
    ("kaz", "kk"),
    ("km", "km"),
    ("khm", "km"),
    ("ko", "ko"),
    ("kor", "ko"),
    ("ky", "ky"),
    ("kir", "ky"),
    ("lo", "lo"),
    ("lao", "lo"),
    ("la", "la"),
    ("lat", "la"),
    ("lv", "lv"),
    ("lav", "lv"),
    ("lt", "lt"),
    ("lit", "lt"),
    ("mk", "mk"),
    ("mkd", "mk"),
    ("mac", "mk"),
    ("ms", "ms"),
    ("msa", "ms"),
    ("may", "ms"),
    ("ml", "ml"),
    ("mal", "ml"),
    ("mt", "mt"),
    ("mlt", "mt"),
    ("mi", "mi"),
    ("mri", "mi"),
    ("mao", "mi"),
    ("mr", "mr"),
    ("mar", "mr"),
    ("mn", "mn"),
    ("mon", "mn"),
    ("ne", "ne"),
    ("nep", "ne"),
    ("no", "no"),
    ("nor", "no"),
    ("nb", "nb"),
    ("nob", "nb"),
    ("nn", "nn"),
    ("nno", "nn"),
    ("fa", "fa"),
    ("fas", "fa"),
    ("per", "fa"),
    ("pl", "pl"),
    ("pol", "pl"),
    ("pt", "pt"),
    ("por", "pt"),
    ("pa", "pa"),
    ("pan", "pa"),
    ("ro", "ro"),
    ("ron", "ro"),
    ("rum", "ro"),
    ("ru", "ru"),
    ("rus", "ru"),
    ("sr", "sr"),
    ("srp", "sr"),
    ("si", "si"),
    ("sin", "si"),
    ("sk", "sk"),
    ("slk", "sk"),
    ("slo", "sk"),
    ("sl", "sl"),
    ("slv", "sl"),
    ("es", "es"),
    ("spa", "es"),
    ("sw", "sw"),
    ("swa", "sw"),
    ("sv", "sv"),
    ("swe", "sv"),
    ("tl", "tl"),
    ("tgl", "tl"),
    ("ta", "ta"),
    ("tam", "ta"),
    ("te", "te"),
    ("tel", "te"),
    ("th", "th"),
    ("tha", "th"),
    ("tr", "tr"),
    ("tur", "tr"),
    ("uk", "uk"),
    ("ukr", "uk"),
    ("ur", "ur"),
    ("urd", "ur"),
    ("uz", "uz"),
    ("uzb", "uz"),
    ("vi", "vi"),
    ("vie", "vi"),
    ("cy", "cy"),
    ("cym", "cy"),
    ("wel", "cy"),
];

/// Common English language names mapped to their ISO 639-1 code. Used for
/// lenient matching of client-provided names and sibling-filename tokens.
const LANGUAGE_NAMES: &[(&str, &str)] = &[
    ("afrikaans", "af"),
    ("albanian", "sq"),
    ("arabic", "ar"),
    ("armenian", "hy"),
    ("basque", "eu"),
    ("bengali", "bn"),
    ("bulgarian", "bg"),
    ("catalan", "ca"),
    ("chinese", "zh"),
    ("croatian", "hr"),
    ("czech", "cs"),
    ("danish", "da"),
    ("dutch", "nl"),
    ("english", "en"),
    ("estonian", "et"),
    ("farsi", "fa"),
    ("filipino", "fil"),
    ("finnish", "fi"),
    ("french", "fr"),
    ("galician", "gl"),
    ("georgian", "ka"),
    ("german", "de"),
    ("greek", "el"),
    ("hebrew", "he"),
    ("hindi", "hi"),
    ("hungarian", "hu"),
    ("icelandic", "is"),
    ("indonesian", "id"),
    ("irish", "ga"),
    ("italian", "it"),
    ("japanese", "ja"),
    ("kazakh", "kk"),
    ("khmer", "km"),
    ("korean", "ko"),
    ("latin", "la"),
    ("latvian", "lv"),
    ("lithuanian", "lt"),
    ("macedonian", "mk"),
    ("malay", "ms"),
    ("maltese", "mt"),
    ("maori", "mi"),
    ("mongolian", "mn"),
    ("nepali", "ne"),
    ("norwegian", "no"),
    ("persian", "fa"),
    ("polish", "pl"),
    ("portuguese", "pt"),
    ("punjabi", "pa"),
    ("romanian", "ro"),
    ("russian", "ru"),
    ("serbian", "sr"),
    ("sinhala", "si"),
    ("slovak", "sk"),
    ("slovenian", "sl"),
    ("spanish", "es"),
    ("swahili", "sw"),
    ("swedish", "sv"),
    ("tagalog", "tl"),
    ("tamil", "ta"),
    ("telugu", "te"),
    ("thai", "th"),
    ("turkish", "tr"),
    ("ukrainian", "uk"),
    ("urdu", "ur"),
    ("uzbek", "uz"),
    ("vietnamese", "vi"),
    ("welsh", "cy"),
];

/// Maximum normalized length of a preference language tag (bytes).
pub const MAX_LANGUAGE_TAG_LEN: usize = 35;
/// Maximum length of one BCP-47-like subtag (bytes).
const MAX_SUBTAG_LEN: usize = 8;

/// Why a preference language tag was rejected.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LanguageTagError {
    /// The trimmed tag exceeds [`MAX_LANGUAGE_TAG_LEN`].
    TooLong,
    /// The tag is not BCP-47-like (primary 2-8 ASCII letters; optional
    /// `-`-separated 1-8 character alphanumeric subtags).
    InvalidSyntax,
}

impl LanguageTagError {
    /// Human-readable, safe validation reason.
    #[must_use]
    pub fn as_str(self) -> &'static str {
        match self {
            Self::TooLong => "language tag is too long",
            Self::InvalidSyntax => "language tag is not a valid BCP-47-like tag",
        }
    }
}

/// Map a full English language name (`english`, `japanese`, ...) to its
/// canonical ISO 639-1 code; `None` for codes and unknown words.
#[must_use]
pub fn name_code(raw: &str) -> Option<&'static str> {
    let lower = raw.trim().to_ascii_lowercase();
    LANGUAGE_NAMES
        .iter()
        .find(|(name, _)| *name == lower)
        .map(|(_, code)| *code)
}

/// Canonical primary language code for `raw` (ISO 639-1 where known).
///
/// Handles ISO 639-1 (`en`), ISO 639-2/B and /T (`eng`, `fre`, `fra`), common
/// English names (`english`), and BCP-47-like suffixes (`pt-BR`, `zh-Hant`,
/// `en-US`) where only the primary subtag decides the match. Unknown
/// well-formed primary subtags are returned lowercase as-is; empty or
/// malformed input yields `None`.
#[must_use]
pub fn canonical_code(raw: &str) -> Option<String> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return None;
    }
    let lower = trimmed.to_ascii_lowercase();
    let primary = lower.split(['-', '_']).next()?;
    if primary.is_empty() {
        return None;
    }
    if let Some((_, code)) = LANGUAGE_CODES.iter().find(|(alias, _)| *alias == primary) {
        return Some((*code).to_owned());
    }
    if let Some((_, code)) = LANGUAGE_NAMES.iter().find(|(name, _)| *name == primary) {
        return Some((*code).to_owned());
    }
    if (2..=8).contains(&primary.len()) && primary.bytes().all(|byte| byte.is_ascii_alphabetic()) {
        return Some(primary.to_owned());
    }
    None
}

/// Whether a track language matches a preferred language.
///
/// Both sides are case-insensitive and normalized through [`canonical_code`],
/// so `eng`/`en`, `jpn`/`ja`, `pt-BR`/`por` and `english`/`en` all match.
/// A missing track language never matches.
#[must_use]
pub fn matches(track_language: Option<&str>, preferred_language: &str) -> bool {
    let Some(track) = track_language else {
        return false;
    };
    let Some(preferred) = canonical_code(preferred_language) else {
        return false;
    };
    let Some(track) = canonical_code(track) else {
        return false;
    };
    track == preferred
}

/// Validate and normalize an optional preference language tag.
///
/// Trims whitespace, treats an empty/whitespace-only value as `None`,
/// lowercases the tag and accepts BCP-47-like syntax: a 2-8 letter primary
/// language subtag followed by optional `-`-separated 1-8 character
/// alphanumeric subtags (script, region, variant), at most
/// [`MAX_LANGUAGE_TAG_LEN`] bytes in total. Codes are kept in their supplied
/// form (lowercased); [`matches`] canonicalizes aliases when matching.
pub fn normalize_preference_tag(raw: &str) -> Result<Option<String>, LanguageTagError> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Ok(None);
    }
    if trimmed.len() > MAX_LANGUAGE_TAG_LEN {
        return Err(LanguageTagError::TooLong);
    }
    let normalized = trimmed.to_ascii_lowercase();
    let mut parts = normalized.split('-');
    let Some(primary) = parts.next() else {
        return Err(LanguageTagError::InvalidSyntax);
    };
    if !(2..=8).contains(&primary.len()) || !primary.bytes().all(|byte| byte.is_ascii_alphabetic())
    {
        return Err(LanguageTagError::InvalidSyntax);
    }
    for part in parts {
        if part.is_empty()
            || part.len() > MAX_SUBTAG_LEN
            || !part.bytes().all(|byte| byte.is_ascii_alphanumeric())
        {
            return Err(LanguageTagError::InvalidSyntax);
        }
    }
    Ok(Some(normalized))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn iso_639_aliases_and_primary_subtag_fallback_match() {
        assert_eq!(canonical_code("eng").as_deref(), Some("en"));
        assert_eq!(canonical_code("EN").as_deref(), Some("en"));
        assert_eq!(canonical_code("jpn").as_deref(), Some("ja"));
        assert_eq!(canonical_code("ja").as_deref(), Some("ja"));
        assert_eq!(canonical_code("fre").as_deref(), Some("fr"));
        assert_eq!(canonical_code("fra").as_deref(), Some("fr"));
        assert_eq!(canonical_code("ger").as_deref(), Some("de"));
        assert_eq!(canonical_code("deu").as_deref(), Some("de"));
        assert_eq!(canonical_code("chi").as_deref(), Some("zh"));
        assert_eq!(canonical_code("zho").as_deref(), Some("zh"));
        assert_eq!(canonical_code("por").as_deref(), Some("pt"));
        assert_eq!(canonical_code("pt-BR").as_deref(), Some("pt"));
        assert_eq!(canonical_code("es-419").as_deref(), Some("es"));
        assert_eq!(canonical_code("zh-Hant").as_deref(), Some("zh"));
        assert_eq!(canonical_code("English").as_deref(), Some("en"));
        assert_eq!(canonical_code("Japanese").as_deref(), Some("ja"));
        // Unlisted but well-formed primary subtags pass through.
        assert_eq!(canonical_code("haw").as_deref(), Some("haw"));
        assert_eq!(canonical_code("yue-HK").as_deref(), Some("yue"));
        assert_eq!(canonical_code("und").as_deref(), Some("und"));
        assert_eq!(canonical_code("  "), None);
        assert_eq!(canonical_code("e"), None);
        assert_eq!(canonical_code("12"), None);
        assert_eq!(canonical_code("en!"), None);
    }

    #[test]
    fn matches_handles_cross_code_and_missing_languages() {
        assert!(matches(Some("eng"), "en"));
        assert!(matches(Some("en"), "eng"));
        assert!(matches(Some("jpn"), "ja"));
        assert!(matches(Some("ja"), "jpn"));
        assert!(matches(Some("pt-BR"), "por"));
        assert!(matches(Some("eng"), "en-US"));
        assert!(matches(Some("en"), "English"));
        assert!(matches(Some("eng"), "ENG"));
        assert!(!matches(Some("eng"), "ja"));
        assert!(!matches(Some("jpn"), "en"));
        assert!(!matches(None, "en"));
        assert!(!matches(Some("eng"), ""));
        assert!(!matches(Some("eng"), "not a tag"));
    }

    #[test]
    fn name_code_only_maps_full_names() {
        assert_eq!(name_code("English"), Some("en"));
        assert_eq!(name_code("japanese"), Some("ja"));
        assert_eq!(name_code("portuguese"), Some("pt"));
        assert_eq!(name_code("eng"), None);
        assert_eq!(name_code("en"), None);
        assert_eq!(name_code("notalanguage"), None);
    }

    #[test]
    fn preference_tags_trim_normalize_and_validate() {
        assert_eq!(normalize_preference_tag("  "), Ok(None));
        assert_eq!(normalize_preference_tag(""), Ok(None));
        assert_eq!(
            normalize_preference_tag(" EN-us "),
            Ok(Some("en-us".to_owned()))
        );
        assert_eq!(
            normalize_preference_tag("pt-BR"),
            Ok(Some("pt-br".to_owned()))
        );
        assert_eq!(
            normalize_preference_tag("zh-Hant-CN"),
            Ok(Some("zh-hant-cn".to_owned()))
        );
        assert_eq!(
            normalize_preference_tag("es-419"),
            Ok(Some("es-419".to_owned()))
        );
        // BCP-47 allows 4-8 letter primary subtags; common language names are
        // accepted so the preferences UI can store what the user typed (the
        // planner canonicalizes names when matching tracks).
        assert_eq!(
            normalize_preference_tag("English"),
            Ok(Some("english".to_owned()))
        );
        assert_eq!(
            normalize_preference_tag("japanese"),
            Ok(Some("japanese".to_owned()))
        );
        assert_eq!(
            normalize_preference_tag("e"),
            Err(LanguageTagError::InvalidSyntax)
        );
        assert_eq!(
            normalize_preference_tag("en_US"),
            Err(LanguageTagError::InvalidSyntax)
        );
        assert_eq!(
            normalize_preference_tag("notalanguage"),
            Err(LanguageTagError::InvalidSyntax)
        );
        assert_eq!(
            normalize_preference_tag("abcdefghi"),
            Err(LanguageTagError::InvalidSyntax)
        );
        assert_eq!(
            normalize_preference_tag("en-"),
            Err(LanguageTagError::InvalidSyntax)
        );
        assert_eq!(
            normalize_preference_tag("en--us"),
            Err(LanguageTagError::InvalidSyntax)
        );
        assert_eq!(
            normalize_preference_tag("en-abcdefghi"),
            Err(LanguageTagError::InvalidSyntax)
        );
        assert_eq!(
            normalize_preference_tag("en us"),
            Err(LanguageTagError::InvalidSyntax)
        );
        assert_eq!(
            normalize_preference_tag("<script>"),
            Err(LanguageTagError::InvalidSyntax)
        );
        let long = format!("en-{}", "a".repeat(MAX_LANGUAGE_TAG_LEN));
        assert_eq!(
            normalize_preference_tag(&long),
            Err(LanguageTagError::TooLong)
        );
    }
}
