//! Unit tests for the Watch wire DTOs (`watch.rs`).
//!
//! Split out of `watch.rs` via `#[cfg(test)] #[path = "watch_tests.rs"]` to
//! keep the hand-maintained source file under the 800-LOC modularity cap.

use super::*;

#[test]
fn playback_tier_wire_names() {
    let t = PlaybackTier::DirectPlay;
    assert_eq!(
        serde_json::to_string(&t).ok().as_deref(),
        Some("\"direct_play\"")
    );
    assert_eq!(t.as_str(), "direct_play");
}

#[test]
fn subtitle_mode_wire_names_and_default() {
    assert_eq!(SubtitleMode::default(), SubtitleMode::Auto);
    for (mode, name) in [
        (SubtitleMode::Auto, "auto"),
        (SubtitleMode::Smart, "smart"),
        (SubtitleMode::Always, "always"),
        (SubtitleMode::Forced, "forced"),
        (SubtitleMode::Off, "off"),
    ] {
        let text = serde_json::to_string(&mode);
        assert_eq!(text.ok(), Some(format!("\"{name}\"")));
        assert_eq!(SubtitleMode::parse(name), Some(mode));
        assert_eq!(mode.as_str(), name);
    }
    assert_eq!(SubtitleMode::parse("ALWAYS"), Some(SubtitleMode::Always));
    assert_eq!(SubtitleMode::parse("sometimes"), None);
}

#[test]
fn playback_info_request_accepts_new_optional_fields() {
    let parsed: Result<PlaybackInfoRequest, _> = serde_json::from_str(
        r#"{"audio_stream_index":2,"preferred_audio_language":"ja","preferred_subtitle_language":"eng","subtitle_mode":"forced","force_software_transcode":true}"#,
    );
    let req = parsed.ok();
    assert_eq!(
        req,
        Some(PlaybackInfoRequest {
            audio_stream_index: Some(2),
            preferred_audio_language: Some("ja".into()),
            preferred_subtitle_language: Some("eng".into()),
            subtitle_mode: Some(SubtitleMode::Forced),
            force_software_transcode: Some(true),
            ..PlaybackInfoRequest::default()
        })
    );
    // Older clients omitting the new fields still parse.
    let old: Result<PlaybackInfoRequest, _> = serde_json::from_str(r#"{"max_height":720}"#);
    let old = old.ok();
    assert_eq!(
        old,
        Some(PlaybackInfoRequest {
            max_height: Some(720),
            ..PlaybackInfoRequest::default()
        })
    );
}

#[test]
fn subtitle_track_requires_burn_in_defaults_false_for_old_payloads() {
    let parsed: Result<SubtitleTrackDto, _> = serde_json::from_str(
        r#"{"index":3,"language":"eng","title":null,"codec":"subrip","format":"vtt","is_default":false,"is_forced":false,"url":"/api/v1/watch/subtitles/2/3"}"#,
    );
    assert!(parsed.is_ok());
    let track = parsed.ok();
    assert_eq!(
        track.as_ref().map(|track| track.requires_burn_in),
        Some(false)
    );
    assert_eq!(
        track.and_then(|track| track.raw_url),
        None,
        "older payloads omit raw_url"
    );
}

#[test]
fn subtitle_track_raw_url_round_trips_and_is_omitted_when_absent() {
    let ass = SubtitleTrackDto {
        index: 3,
        language: Some("eng".into()),
        title: Some("English".into()),
        codec: "ass".into(),
        format: "ass".into(),
        is_default: true,
        is_forced: false,
        requires_burn_in: false,
        url: "/api/v1/watch/subtitles/2/3".into(),
        raw_url: Some("/api/v1/watch/subtitles/2/3?format=raw".into()),
    };
    let text = serde_json::to_string(&ass);
    assert!(text.is_ok());
    if let Ok(text) = text {
        assert!(
            text.contains(r#""raw_url":"/api/v1/watch/subtitles/2/3?format=raw""#),
            "raw_url must serialize when present: {text}"
        );
        let back: Result<SubtitleTrackDto, _> = serde_json::from_str(&text);
        assert_eq!(back.ok(), Some(ass.clone()));
    }

    let text = SubtitleTrackDto {
        raw_url: None,
        ..ass.clone()
    };
    let text = serde_json::to_string(&text);
    assert!(text.is_ok());
    if let Ok(text) = text {
        assert!(
            !text.contains("raw_url"),
            "absent raw_url must not serialize: {text}"
        );
        let back: Result<SubtitleTrackDto, _> = serde_json::from_str(&text);
        assert_eq!(
            back.ok().map(|track| track.raw_url),
            Some(None),
            "missing raw_url deserializes as None"
        );
    }
}

#[test]
fn preferences_round_trip_and_defaults() {
    let defaults = PlaybackPreferencesDto::default();
    assert_eq!(defaults.audio_language, None);
    assert_eq!(defaults.subtitle_language, None);
    assert_eq!(defaults.subtitle_mode, SubtitleMode::Auto);
    assert!(defaults.auto_play_next);
    assert_eq!(
        serde_json::from_str::<PlaybackPreferencesDto>("{}").ok(),
        Some(defaults.clone())
    );
    let prefs = PlaybackPreferencesDto {
        audio_language: Some("ja".into()),
        subtitle_language: Some("pt-br".into()),
        subtitle_mode: SubtitleMode::Forced,
        auto_play_next: false,
    };
    let text = serde_json::to_string(&prefs);
    assert!(text.is_ok());
    if let Ok(text) = text {
        assert_eq!(
            serde_json::from_str::<PlaybackPreferencesDto>(&text).ok(),
            Some(prefs)
        );
    }
}

#[test]
fn item_card_round_trips() {
    let card = WatchItemCard {
        id: 4,
        library_id: 1,
        series_id: Some(2),
        kind: WatchItemKind::Episode,
        title: "Pilot".into(),
        subtitle: Some("Show".into()),
        year: Some(2020),
        season_number: Some(1),
        episode_number: Some(1),
        duration_ms: 1_500_000,
        overview: None,
        palette_seed: Some(0xff336699),
        poster_url: Some("/api/v1/watch/artwork/2/poster".into()),
        backdrop_url: None,
        added_at: 100,
        progress: None,
        favorite: false,
        progress_pct: 0.0,
    };
    let text = serde_json::to_string(&card);
    assert!(text.is_ok());
    if let Ok(text) = text {
        let back: Result<WatchItemCard, _> = serde_json::from_str(&text);
        assert_eq!(back.ok(), Some(card));
    }
}

#[test]
fn watch_progress_update_sync_fields_default_and_round_trip() {
    let minimal: Result<WatchProgressUpdate, _> = serde_json::from_str(r#"{"position_ms":1200}"#);
    assert_eq!(
        minimal.ok(),
        Some(WatchProgressUpdate {
            position_ms: 1200,
            duration_ms: None,
            watched: None,
            client_updated_at: None,
            force_reset: None,
        })
    );
    let full = WatchProgressUpdate {
        position_ms: 42_000,
        duration_ms: Some(120_000),
        watched: Some(false),
        client_updated_at: Some(1_700_000_000_000),
        force_reset: Some(true),
    };
    let text = serde_json::to_string(&full);
    assert!(text.is_ok());
    if let Ok(text) = text {
        assert_eq!(
            serde_json::from_str::<WatchProgressUpdate>(&text).ok(),
            Some(full)
        );
    }
}
