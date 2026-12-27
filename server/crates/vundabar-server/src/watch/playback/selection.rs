//! Deterministic audio/subtitle track selection rules for the playback planner.
//!
//! * Audio: valid explicit `audio_stream_index` > preferred-language match
//!   (default-flagged first, then first match) > default-flagged stream >
//!   first stream.
//! * Subtitles: valid explicit `subtitle_stream_index` (including `-1` = Off)
//!   wins, including image-based tracks that require burn-in (the planner
//!   inspects the selected track and forces a burn-in video transcode);
//!   otherwise `SubtitleMode` picks among non-burn-in tracks only.

use vundabar_types::SubtitleMode;

use super::external::SubtitleTrack;
use super::language;
use super::media::StreamRow;

/// Sentinel `subtitle_stream_index` meaning "subtitles off".
pub const SUBTITLE_OFF_INDEX: i32 = -1;

/// Pick the audio stream position (index into `rows`).
///
/// Precedence: valid explicit `audio_stream_index` > preferred-language match
/// (default-flagged first, then first match) > default-flagged stream >
/// first stream. Invalid explicit indices fall through to the language/default
/// rules.
#[must_use]
pub fn select_audio(
    rows: &[&StreamRow],
    requested: Option<i32>,
    preferred_language: Option<&str>,
) -> Option<usize> {
    if rows.is_empty() {
        return None;
    }
    if let Some(index) = requested
        && let Some(position) = rows.iter().position(|row| row.stream_index == index)
    {
        return Some(position);
    }
    if let Some(preferred) = preferred_language
        && !preferred.trim().is_empty()
    {
        if let Some(position) = rows
            .iter()
            .position(|row| row.is_default && audio_matches(row, preferred))
        {
            return Some(position);
        }
        if let Some(position) = rows.iter().position(|row| audio_matches(row, preferred)) {
            return Some(position);
        }
    }
    if let Some(position) = rows.iter().position(|row| row.is_default) {
        return Some(position);
    }
    Some(0)
}

fn audio_matches(row: &StreamRow, preferred: &str) -> bool {
    language::matches(row.language.as_deref(), preferred)
}

/// Pick the subtitle track index for the plan without audio-language context.
#[must_use]
pub fn select_subtitle(
    tracks: &[SubtitleTrack],
    requested: Option<i32>,
    preferred_language: Option<&str>,
    mode: SubtitleMode,
) -> Option<i32> {
    select_subtitle_for_audio(tracks, requested, preferred_language, None, mode)
}

/// Pick the subtitle track index for the plan, using `audio_language` when
/// [`SubtitleMode::Smart`] is active.
///
/// A valid explicit index always wins, including `-1` (Off) and image-based
/// tracks whose `requires_burn_in()` is true. Auto-selection modes
/// (`auto`/`smart`/`always`/`forced`) only consider non-burn-in text tracks,
/// so an unset or unknown explicit index falls back to `mode` without ever
/// selecting an image track automatically.
#[must_use]
pub fn select_subtitle_for_audio(
    tracks: &[SubtitleTrack],
    requested: Option<i32>,
    preferred_language: Option<&str>,
    audio_language: Option<&str>,
    mode: SubtitleMode,
) -> Option<i32> {
    if let Some(index) = requested {
        if index == SUBTITLE_OFF_INDEX {
            return None;
        }
        if tracks.iter().any(|track| track.index == index) {
            return Some(index);
        }
    }
    let preferred = preferred_language.filter(|language| !language.trim().is_empty());
    let selectable = || tracks.iter().filter(|track| !track.requires_burn_in());
    let selected = match mode {
        SubtitleMode::Off => None,
        SubtitleMode::Auto => selectable()
            .find(|track| preferred_match(track, preferred) && track.is_default)
            .or_else(|| {
                selectable().find(|track| preferred_match(track, preferred) && track.is_forced)
            })
            .or_else(|| selectable().find(|track| track.is_default))
            .or_else(|| selectable().find(|track| track.is_forced)),
        SubtitleMode::Smart => {
            let audio_matches_preferred = preferred.is_some_and(|wanted| {
                audio_language.is_some_and(|audio| language::matches(Some(audio), wanted))
            });
            if audio_matches_preferred {
                selectable()
                    .find(|track| preferred_match(track, preferred) && track.is_forced)
                    .or_else(|| selectable().find(|track| track.is_forced))
            } else {
                selectable()
                    .find(|track| preferred_match(track, preferred) && track.is_default)
                    .or_else(|| selectable().find(|track| preferred_match(track, preferred)))
                    .or_else(|| selectable().find(|track| track.is_default))
                    .or_else(|| selectable().find(|track| track.is_forced))
            }
        }
        SubtitleMode::Always => selectable()
            .find(|track| preferred_match(track, preferred) && track.is_default)
            .or_else(|| selectable().find(|track| preferred_match(track, preferred)))
            .or_else(|| selectable().find(|track| track.is_default))
            .or_else(|| selectable().find(|track| track.is_forced))
            .or_else(|| selectable().next()),
        SubtitleMode::Forced => selectable()
            .find(|track| preferred_match(track, preferred) && track.is_forced)
            .or_else(|| selectable().find(|track| track.is_forced)),
    };
    selected.map(|track| track.index)
}

fn preferred_match(track: &SubtitleTrack, preferred: Option<&str>) -> bool {
    preferred.is_some_and(|wanted| language::matches(track.language.as_deref(), wanted))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn stream(index: i32, language: Option<&str>, is_default: bool) -> StreamRow {
        StreamRow {
            stream_index: index,
            kind: "audio".to_owned(),
            codec: "aac".to_owned(),
            profile: None,
            language: language.map(str::to_owned),
            title: None,
            width: None,
            height: None,
            channels: None,
            bitrate: None,
            level: None,
            is_default,
            is_forced: false,
            is_external: false,
            hdr_format: None,
            ext_path: None,
            ..StreamRow::default()
        }
    }

    fn track(
        index: i32,
        language: Option<&str>,
        codec: &str,
        is_default: bool,
        is_forced: bool,
    ) -> SubtitleTrack {
        SubtitleTrack {
            index,
            codec: codec.to_owned(),
            language: language.map(str::to_owned),
            title: None,
            is_default,
            is_forced,
            is_external: false,
            path: None,
        }
    }

    fn audio_rows(rows: &[StreamRow]) -> Vec<&StreamRow> {
        rows.iter().collect()
    }

    #[test]
    fn audio_precedence_explicit_then_preferred_then_default_then_first() {
        let rows = [
            stream(1, Some("eng"), true),
            stream(2, Some("jpn"), false),
            stream(3, Some("jpn"), false),
        ];
        let list = audio_rows(&rows);
        // Explicit valid index always wins.
        assert_eq!(select_audio(&list, Some(3), Some("eng")), Some(2));
        // Invalid explicit index falls through to the preferred language.
        assert_eq!(select_audio(&list, Some(999), Some("ja")), Some(1));
        // Preferred match beats the default stream when it is non-default.
        assert_eq!(select_audio(&list, None, Some("jpn")), Some(1));
        // No preferred match: default-flagged stream, then first stream.
        assert_eq!(select_audio(&list, None, Some("de")), Some(0));
        assert_eq!(select_audio(&list, None, None), Some(0));
        let no_default = [stream(1, Some("eng"), false), stream(2, Some("jpn"), false)];
        let no_default_list = audio_rows(&no_default);
        assert_eq!(select_audio(&no_default_list, None, None), Some(0));
        assert_eq!(select_audio(&no_default_list, None, Some("ja")), Some(1));
        assert_eq!(select_audio(&[], None, Some("en")), None);
    }

    #[test]
    fn audio_prefers_default_flagged_match_over_first_match() {
        let rows = [
            stream(1, Some("jpn"), false),
            stream(2, Some("jpn"), true),
            stream(3, Some("eng"), false),
        ];
        let list = audio_rows(&rows);
        assert_eq!(select_audio(&list, None, Some("ja")), Some(1));
        // ISO 639-1 preference matches ISO 639-2 track codes and vice versa.
        assert_eq!(select_audio(&list, None, Some("jpn")), Some(1));
        assert_eq!(select_audio(&list, None, Some("eng")), Some(2));
        assert_eq!(select_audio(&list, None, Some("en-US")), Some(2));
    }

    #[test]
    fn subtitle_auto_only_uses_default_or_forced_tracks() {
        let tracks = [
            track(1, Some("jpn"), "subrip", false, false),
            track(2, Some("eng"), "subrip", false, false),
        ];
        // Preferred non-default/non-forced tracks are ignored in Auto.
        assert_eq!(
            select_subtitle(&tracks, None, Some("en"), SubtitleMode::Auto),
            None
        );
        assert_eq!(
            select_subtitle(&tracks, None, None, SubtitleMode::Auto),
            None
        );

        let default_jpn = [
            track(1, Some("jpn"), "subrip", true, false),
            track(2, Some("eng"), "subrip", false, true),
        ];
        // Preferred-forced beats overall default.
        assert_eq!(
            select_subtitle(&default_jpn, None, Some("en"), SubtitleMode::Auto),
            Some(2)
        );
        // Preferred-default wins.
        assert_eq!(
            select_subtitle(&default_jpn, None, Some("ja"), SubtitleMode::Auto),
            Some(1)
        );
        // No preferred match: overall default, then overall forced.
        assert_eq!(
            select_subtitle(&default_jpn, None, Some("de"), SubtitleMode::Auto),
            Some(1)
        );
        assert_eq!(
            select_subtitle(&default_jpn, None, None, SubtitleMode::Auto),
            Some(1)
        );
        let forced_only = [
            track(1, Some("jpn"), "subrip", false, false),
            track(2, Some("eng"), "subrip", false, true),
        ];
        assert_eq!(
            select_subtitle(&forced_only, None, Some("en"), SubtitleMode::Auto),
            Some(2)
        );
    }

    #[test]
    fn subtitle_always_prefers_language_then_defaults_then_first_text() {
        let tracks = [
            track(1, Some("jpn"), "subrip", false, false),
            track(2, Some("eng"), "subrip", false, false),
            track(3, Some("eng"), "subrip", true, false),
        ];
        // Preferred-language default first (track 3 over track 2).
        assert_eq!(
            select_subtitle(&tracks, None, Some("en"), SubtitleMode::Always),
            Some(3)
        );
        // Non-default preferred track still wins over other-language default.
        let other_default = [
            track(1, Some("jpn"), "subrip", false, false),
            track(2, Some("eng"), "subrip", false, false),
            track(3, Some("jpn"), "subrip", true, false),
        ];
        assert_eq!(
            select_subtitle(&other_default, None, Some("en"), SubtitleMode::Always),
            Some(2)
        );
        // No preferred match: default first, then forced, then first text.
        assert_eq!(
            select_subtitle(&other_default, None, Some("de"), SubtitleMode::Always),
            Some(3)
        );
        let no_flags = [
            track(1, Some("jpn"), "subrip", false, false),
            track(2, Some("eng"), "subrip", false, false),
        ];
        assert_eq!(
            select_subtitle(&no_flags, None, Some("de"), SubtitleMode::Always),
            Some(1)
        );
        assert_eq!(
            select_subtitle(&no_flags, None, None, SubtitleMode::Always),
            Some(1)
        );
    }

    #[test]
    fn subtitle_forced_mode_and_off_mode() {
        let tracks = [
            track(1, Some("jpn"), "subrip", true, true),
            track(2, Some("eng"), "subrip", false, true),
            track(3, Some("eng"), "subrip", false, false),
        ];
        assert_eq!(
            select_subtitle(&tracks, None, Some("en"), SubtitleMode::Forced),
            Some(2)
        );
        assert_eq!(
            select_subtitle(&tracks, None, Some("ja"), SubtitleMode::Forced),
            Some(1)
        );
        // Preferred language is not forced: fall back to the first forced track.
        assert_eq!(
            select_subtitle(&tracks, None, Some("fr"), SubtitleMode::Forced),
            Some(1)
        );
        let only_default_forced = [
            track(1, Some("jpn"), "subrip", true, false),
            track(2, Some("eng"), "subrip", true, false),
        ];
        assert_eq!(
            select_subtitle(&only_default_forced, None, Some("en"), SubtitleMode::Forced),
            None
        );
        assert_eq!(
            select_subtitle(&tracks, None, Some("en"), SubtitleMode::Off),
            None
        );
        // Explicit selection (including Off) overrides the mode.
        assert_eq!(
            select_subtitle(&tracks, Some(3), Some("en"), SubtitleMode::Off),
            Some(3)
        );
        assert_eq!(
            select_subtitle(
                &tracks,
                Some(SUBTITLE_OFF_INDEX),
                Some("en"),
                SubtitleMode::Always
            ),
            None
        );
        // Unknown explicit index falls back to mode selection.
        assert_eq!(
            select_subtitle(&tracks, Some(999), Some("en"), SubtitleMode::Always),
            Some(2)
        );
    }

    #[test]
    fn burn_in_tracks_are_never_auto_selected_but_explicit_selection_wins() {
        let tracks = [
            track(1, Some("eng"), "hdmv_pgs_subtitle", true, true),
            track(2, Some("eng"), "subrip", false, false),
        ];
        // Auto: preferred default is burn-in, so no auto selection at all.
        assert_eq!(
            select_subtitle(&tracks, None, Some("en"), SubtitleMode::Auto),
            None
        );
        // Always: burn-in default skipped; fall back to the first non-burn-in
        // text track.
        assert_eq!(
            select_subtitle(&tracks, None, Some("en"), SubtitleMode::Always),
            Some(2)
        );
        // Forced: burn-in forced tracks skipped.
        let forced_burn_in = [
            track(1, Some("eng"), "dvd_subtitle", false, true),
            track(2, Some("jpn"), "vobsub", false, true),
        ];
        assert_eq!(
            select_subtitle(&forced_burn_in, None, Some("en"), SubtitleMode::Forced),
            None
        );
        // Off: never falls back to a burn-in track.
        assert_eq!(
            select_subtitle(&tracks, None, Some("en"), SubtitleMode::Off),
            None
        );
        // With only burn-in tracks available, no automatic mode selects one.
        let only_burn_in = [
            track(1, Some("eng"), "hdmv_pgs_subtitle", true, false),
            track(2, Some("jpn"), "dvd_subtitle", false, true),
        ];
        for mode in [
            SubtitleMode::Auto,
            SubtitleMode::Always,
            SubtitleMode::Forced,
        ] {
            assert_eq!(
                select_subtitle(&only_burn_in, None, Some("en"), mode),
                None,
                "auto modes must never pick a burn-in track ({mode:?})"
            );
        }
        // Explicit request for a burn-in track succeeds so the planner can
        // force a burn-in transcode, regardless of the selection mode.
        for mode in [
            SubtitleMode::Auto,
            SubtitleMode::Always,
            SubtitleMode::Forced,
            SubtitleMode::Off,
        ] {
            assert_eq!(
                select_subtitle(&tracks, Some(1), None, mode),
                Some(1),
                "explicit burn-in selection must win in {mode:?}"
            );
        }
        // Explicit request for a text track still succeeds.
        assert_eq!(
            select_subtitle(&tracks, Some(2), None, SubtitleMode::Off),
            Some(2)
        );
        // Explicit Off beats a burn-in default.
        assert_eq!(
            select_subtitle(
                &tracks,
                Some(SUBTITLE_OFF_INDEX),
                Some("en"),
                SubtitleMode::Always
            ),
            None
        );
    }

    #[test]
    fn smart_mode_selects_subtitles_only_for_foreign_audio() {
        let tracks = [
            track(1, Some("eng"), "ass", true, false),
            track(2, Some("por"), "ass", false, false),
            track(3, Some("por"), "ass", false, true),
        ];
        // Foreign audio (Japanese) + preferred Portuguese -> selects full Portuguese subtitle.
        assert_eq!(
            select_subtitle_for_audio(&tracks, None, Some("pt"), Some("jpn"), SubtitleMode::Smart),
            Some(2)
        );
        // Matching audio (Portuguese) + preferred Portuguese -> only forced Portuguese track.
        assert_eq!(
            select_subtitle_for_audio(&tracks, None, Some("pt"), Some("por"), SubtitleMode::Smart),
            Some(3)
        );
        // Matching audio (English) + preferred English with no forced track -> None.
        let no_forced = [
            track(1, Some("eng"), "ass", true, false),
            track(2, Some("por"), "ass", false, false),
        ];
        assert_eq!(
            select_subtitle_for_audio(
                &no_forced,
                None,
                Some("en"),
                Some("eng"),
                SubtitleMode::Smart
            ),
            None
        );
    }
}
