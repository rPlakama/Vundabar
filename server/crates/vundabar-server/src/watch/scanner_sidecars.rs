//! External subtitle sidecar discovery for one media directory: matches
//! sibling `.srt/.vtt/.ass/.ssa/.sub` files to the video stem and parses
//! language tags (`Show.S01E01.en.srt`, `Test Film (2020).srt`).

use std::path::Path;

use vundabar_probe::is_subtitle_extension;

pub(crate) struct ExternalSub {
    pub(crate) path: String,
    pub(crate) language: Option<String>,
    pub(crate) codec: &'static str,
}

pub(crate) async fn collect_external_subtitles(
    root: &Path,
    media_dir: &Path,
    video_stem: &str,
) -> Vec<ExternalSub> {
    let mut out = Vec::new();
    let Ok(mut reader) = tokio::fs::read_dir(media_dir).await else {
        return out;
    };
    while let Ok(Some(entry)) = reader.next_entry().await {
        let name = entry.file_name();
        let Some(name) = name.to_str() else {
            continue;
        };
        if name.starts_with('.') {
            continue;
        }
        let Some(ext) = Path::new(name).extension().and_then(|e| e.to_str()) else {
            continue;
        };
        if !is_subtitle_extension(ext) {
            continue;
        }
        let stem = Path::new(name)
            .file_stem()
            .and_then(|s| s.to_str())
            .unwrap_or("");
        let Some(language) = subtitle_language_for(video_stem, stem) else {
            continue;
        };
        let Ok(meta) = entry.metadata().await else {
            continue;
        };
        if !meta.is_file() {
            continue;
        }
        let Ok(canonical) = tokio::fs::canonicalize(entry.path()).await else {
            continue;
        };
        if !canonical.starts_with(root) {
            continue;
        }
        out.push(ExternalSub {
            path: canonical.to_string_lossy().into_owned(),
            language,
            codec: subtitle_codec(ext),
        });
    }
    out.sort_by(|a, b| a.path.cmp(&b.path));
    out
}

/// Language assumed for external sidecars without an explicit language suffix
/// (fixture convention: untagged `.srt` sidecars are English).
const DEFAULT_EXTERNAL_LANGUAGE: &str = "en";

fn subtitle_codec(ext: &str) -> &'static str {
    match ext.to_ascii_lowercase().as_str() {
        "vtt" => "webvtt",
        "ass" => "ass",
        "ssa" => "ssa",
        "sub" => "microdvd",
        _ => "subrip",
    }
}

/// Match a subtitle stem against the video stem. `None` = not this video's
/// sidecar; `Some(lang)` = match with the sidecar language (untagged sidecars
/// default to `en` per fixture/repository convention).
///
/// Matching tolerates release tags between the episode marker and the language
/// suffix (`Test.Show.S01E01.1080p.mkv` + `Test.Show.S01E01.en.srt`): the stems
/// must share a non-empty token-boundary prefix and both remainders must start
/// at a token boundary (`Show.S01E010.en` is therefore rejected for `S01E01`).
fn subtitle_language_for(video_stem: &str, sub_stem: &str) -> Option<Option<String>> {
    let video = video_stem.to_ascii_lowercase();
    let sub = sub_stem.to_ascii_lowercase();
    if video.is_empty() || sub.is_empty() {
        return None;
    }
    let common_len = video
        .chars()
        .zip(sub.chars())
        .take_while(|(a, b)| a == b)
        .map(|(ch, _)| ch.len_utf8())
        .sum::<usize>();
    if common_len == 0 {
        return None;
    }
    let common = &video[..common_len];
    let at_boundary = common.ends_with(is_boundary_char);
    let video_rest = &video[common_len..];
    let sub_rest = &sub[common_len..];
    let rest_ok = |rest: &str| rest.is_empty() || at_boundary || rest.starts_with(is_boundary_char);
    if !rest_ok(video_rest) || !rest_ok(sub_rest) {
        return None;
    }
    if sub_rest.is_empty() {
        return Some(Some(DEFAULT_EXTERNAL_LANGUAGE.to_owned()));
    }
    Some(Some(
        language_from_suffix(sub_rest).unwrap_or_else(|| DEFAULT_EXTERNAL_LANGUAGE.to_owned()),
    ))
}

fn is_boundary_char(ch: char) -> bool {
    matches!(ch, '.' | '_' | ' ' | '-')
}

fn language_from_suffix(rest: &str) -> Option<String> {
    let cleaned = rest.trim_start_matches(['.', '_', ' ', '-']);
    let token = cleaned
        .split(['.', '_', ' ', '-'])
        .next()
        .unwrap_or("")
        .trim();
    if token.is_empty() {
        return None;
    }
    let mapped: Option<&'static str> = match token {
        "en" | "eng" | "english" => Some("en"),
        "ja" | "jpn" | "jp" | "japanese" => Some("ja"),
        "es" | "spa" | "spanish" => Some("es"),
        "fr" | "fre" | "fra" | "french" => Some("fr"),
        "de" | "ger" | "deu" | "german" => Some("de"),
        "it" | "ita" | "italian" => Some("it"),
        "pt" | "por" | "portuguese" => Some("pt"),
        "ru" | "rus" | "russian" => Some("ru"),
        "ko" | "kor" | "korean" => Some("ko"),
        "zh" | "chi" | "zho" | "chs" | "cht" | "chinese" => Some("zh"),
        "ar" | "ara" | "arabic" => Some("ar"),
        "hi" | "hin" | "hindi" => Some("hi"),
        "pl" | "pol" | "polish" => Some("pl"),
        "nl" | "dut" | "nld" | "dutch" => Some("nl"),
        "sv" | "swe" | "swedish" => Some("sv"),
        "no" | "nor" | "norwegian" => Some("no"),
        "da" | "dan" | "danish" => Some("da"),
        "fi" | "fin" | "finnish" => Some("fi"),
        "cs" | "cze" | "ces" | "czech" => Some("cs"),
        "hu" | "hun" | "hungarian" => Some("hu"),
        "el" | "gre" | "ell" | "greek" => Some("el"),
        "he" | "heb" | "hebrew" => Some("he"),
        "tr" | "tur" | "turkish" => Some("tr"),
        "vi" | "vie" | "vietnamese" => Some("vi"),
        "th" | "tha" | "thai" => Some("th"),
        "id" | "ind" | "indonesian" => Some("id"),
        "ms" | "may" | "malay" => Some("ms"),
        "uk" | "ukr" | "ukrainian" => Some("uk"),
        "ro" | "rum" | "ron" | "romanian" => Some("ro"),
        "bg" | "bul" | "bulgarian" => Some("bg"),
        "hr" | "hrv" | "croatian" => Some("hr"),
        "sr" | "srp" | "serbian" => Some("sr"),
        "sk" | "slo" | "slk" | "slovak" => Some("sk"),
        "sl" | "slv" | "slovenian" => Some("sl"),
        "ca" | "cat" | "catalan" => Some("ca"),
        "fa" | "per" | "persian" => Some("fa"),
        "bn" | "ben" | "bengali" => Some("bn"),
        "ta" | "tam" | "tamil" => Some("ta"),
        "te" | "tel" | "telugu" => Some("te"),
        "ml" | "mal" | "malayalam" => Some("ml"),
        "kn" | "kan" | "kannada" => Some("kn"),
        "mr" | "mar" | "marathi" => Some("mr"),
        "gu" | "guj" | "gujarati" => Some("gu"),
        "pa" | "pan" | "punjabi" => Some("pa"),
        "ur" | "urd" | "urdu" => Some("ur"),
        _ => None,
    };
    if let Some(code) = mapped {
        return Some(code.to_owned());
    }
    if (2..=3).contains(&token.len()) && token.chars().all(|ch| ch.is_ascii_alphabetic()) {
        return Some(token.to_owned());
    }
    None
}

#[allow(clippy::unwrap_used, clippy::expect_used, reason = "test assertions")]
#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn matches_external_subtitle_stems_and_languages() {
        assert_eq!(
            subtitle_language_for("Test Film (2020)", "Test Film (2020)"),
            Some(Some("en".to_owned()))
        );
        assert_eq!(
            subtitle_language_for("Test.Show.S01E01.1080p", "Test.Show.S01E01.en"),
            Some(Some("en".to_owned()))
        );
        assert_eq!(
            subtitle_language_for("Test.Show.S01E01.1080p", "Test.Show.S01E01"),
            Some(Some("en".to_owned()))
        );
        assert_eq!(
            subtitle_language_for("Test.Show.S01E01.1080p", "Test.Show.S01E01.jpn.forced"),
            Some(Some("ja".to_owned()))
        );
        assert_eq!(
            subtitle_language_for("Test.Show.S01E01.1080p", "Other.Show.S01E01.en"),
            None
        );
        // Episode-number prefix boundary: S01E010 is not S01E01.
        assert_eq!(
            subtitle_language_for("Show.S01E01.1080p", "Show.S01E010.en"),
            None
        );
        assert_eq!(subtitle_codec("srt"), "subrip");
        assert_eq!(subtitle_codec("VTT"), "webvtt");
        assert_eq!(subtitle_codec("ass"), "ass");
        assert_eq!(language_from_suffix(".eng"), Some("en".to_owned()));
        assert_eq!(language_from_suffix(".xx"), Some("xx".to_owned()));
        assert_eq!(language_from_suffix(".forced"), None);
    }
}
