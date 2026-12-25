//! Unit tests for the Watch path & filename parser.

#![allow(clippy::unwrap_used, clippy::expect_used, reason = "test assertions")]

use super::*;

fn rel(path: &str) -> ParsedEntry {
    parse_watch_path(Path::new(path))
}

#[test]
fn parses_fixture_film_path() {
    let entry = rel("Films/Test Film (2020)/Test Film (2020).mp4");
    assert_eq!(entry.kind, ParsedKind::Film);
    assert_eq!(entry.title, "Test Film");
    assert_eq!(entry.year, Some(2020));
    assert_eq!(entry.label, None);
    assert_eq!(entry.release_group, None);
    assert_eq!(entry.media_dir, "Films/Test Film (2020)");
    assert_eq!(entry.series_title, None);
    assert_eq!(entry.series_dir, None);
    assert_eq!(entry.season_number, None);
}

#[test]
fn parses_fixture_series_episodes() {
    let e01 = rel("Series/Test Show/Season 01/Test.Show.S01E01.1080p.mkv");
    assert_eq!(e01.kind, ParsedKind::Episode);
    assert_eq!(e01.series_title.as_deref(), Some("Test Show"));
    assert_eq!(e01.season_number, Some(1));
    assert_eq!(e01.episode_number, Some(1));
    assert_eq!(e01.episode_end, None);
    assert_eq!(e01.title, "", "filename carries no distinct episode title");
    assert_eq!(e01.label.as_deref(), Some("1080p"));
    assert_eq!(e01.media_dir, "Series/Test Show/Season 01");
    assert_eq!(e01.series_dir.as_deref(), Some("Series/Test Show"));
    assert_eq!(
        e01.season_dir.as_deref(),
        Some("Series/Test Show/Season 01")
    );
    assert_eq!(e01.year, None);

    let e02 = rel("Series/Test Show/Season 01/Test.Show.S01E02.1080p.mkv");
    assert_eq!(e02.season_number, Some(1));
    assert_eq!(e02.episode_number, Some(2));
    assert_eq!(e02.title, "");

    let s02 = rel("Series/Test Show/Season 02/Test.Show.S02E01.1080p.mp4");
    assert_eq!(s02.series_title.as_deref(), Some("Test Show"));
    assert_eq!(s02.season_number, Some(2));
    assert_eq!(s02.episode_number, Some(1));
    assert_eq!(s02.series_dir.as_deref(), Some("Series/Test Show"));
    assert_eq!(
        s02.season_dir.as_deref(),
        Some("Series/Test Show/Season 02")
    );
}

#[test]
fn parses_multi_episode_markers() {
    let multi = parse_episode_marker("Show.S01E01E02.1080p").expect("E01E02");
    assert_eq!(multi.season, Some(1));
    assert_eq!(multi.episode, 1);
    assert_eq!(multi.episode_end, Some(2));

    let dashed = parse_episode_marker("Show.S01E01-E02.720p").expect("E01-E02");
    assert_eq!((dashed.episode, dashed.episode_end), (1, Some(2)));

    let range = parse_episode_marker("Show.S01E01-02").expect("E01-02");
    assert_eq!((range.episode, range.episode_end), (1, Some(2)));

    let entry = rel("Show/Season 01/Show.S01E01E02.720p.mkv");
    assert_eq!(entry.episode_number, Some(1));
    assert_eq!(entry.episode_end, Some(2));
    assert_eq!(entry.label.as_deref(), Some("720p"));
}

#[test]
fn parses_sxxeyy_variants_and_nxm() {
    let lower = parse_episode_marker("show.s1e2.hdtv").expect("s1e2");
    assert_eq!((lower.season, lower.episode), (Some(1), 2));
    let dotted = parse_episode_marker("Show.S01.E02").expect("S01.E02");
    assert_eq!((dotted.season, dotted.episode), (Some(1), 2));
    let nxm = parse_episode_marker("Show.1x02.WEB-DL").expect("1x02");
    assert_eq!((nxm.season, nxm.episode), (Some(1), 2));
    // Resolutions and codecs must not look like episode markers.
    assert!(parse_episode_marker("Movie.1920x1080.1080p.x264").is_none());
    assert!(parse_episode_marker("Test Film (2020)").is_none());
}

#[test]
fn parses_moontier_release_filename() {
    let entry = rel(
        "Hell's Paradise/Season 1/Hells.Paradise.S01E01.The.Death.Row.Convict.and.the.Executioner.REPACK.1080p.CR.WEB-DL.AAC.2.0.h265.DUAL-Kallango.mkv",
    );
    assert_eq!(entry.kind, ParsedKind::Episode);
    assert_eq!(entry.series_title.as_deref(), Some("Hell's Paradise"));
    assert_eq!(entry.season_number, Some(1));
    assert_eq!(entry.episode_number, Some(1));
    assert_eq!(entry.title, "The Death Row Convict and the Executioner");
    assert_eq!(entry.label.as_deref(), Some("1080p"));
    assert_eq!(entry.release_group.as_deref(), Some("Kallango"));
    assert_eq!(entry.series_dir.as_deref(), Some("Hell's Paradise"));
    assert_eq!(entry.media_dir, "Hell's Paradise/Season 1");
}

#[test]
fn parses_flat_series_and_category_folders() {
    // Flat show folder: parent is the series dir, prefix matches the folder.
    let flat = rel("Series/Test Show/Test.Show.S01E01.1080p.mkv");
    assert_eq!(flat.series_title.as_deref(), Some("Test Show"));
    assert_eq!(flat.series_dir.as_deref(), Some("Series/Test Show"));
    assert_eq!(flat.season_number, Some(1));

    // Category folder + show only in the filename.
    let category = rel("Anime/Some Anime - 05 - The Beginning.mkv");
    assert_eq!(category.series_title.as_deref(), Some("Some Anime"));
    assert_eq!(category.series_dir, None);
    assert_eq!(category.season_number, Some(1));
    assert_eq!(category.episode_number, Some(5));
    assert_eq!(category.title, "The Beginning");
}

#[test]
fn parses_anime_absolute_numbering_and_brackets() {
    let entry = rel("Anime/[SubsPlease] Some Anime - 05 (1080p) [ABCD1234].mkv");
    assert_eq!(entry.kind, ParsedKind::Episode);
    assert_eq!(entry.series_title.as_deref(), Some("Some Anime"));
    assert_eq!(entry.series_dir, None);
    assert_eq!(entry.episode_number, Some(5));
    assert_eq!(entry.season_number, Some(1));
    assert_eq!(entry.title, "");
    assert_eq!(entry.label.as_deref(), Some("1080p"));
    assert_eq!(entry.release_group.as_deref(), Some("SubsPlease"));

    let versioned = parse_episode_marker("[Group] Show - 12v2 [720p]").expect("- 12v2");
    assert_eq!(versioned.episode, 12);

    // A 4-digit year after a dash is not an absolute episode number.
    assert!(parse_episode_marker("Show - 2020 [1080p]").is_none());
}

#[test]
fn parses_episode_word_markers() {
    let entry = rel("Show/Season 2/Show Episode 04 - Pilot.mkv");
    assert_eq!(entry.season_number, Some(2));
    assert_eq!(entry.episode_number, Some(4));
    assert_eq!(entry.title, "Pilot");

    let ep = parse_episode_marker("Show Ep. 07").expect("Ep. 07");
    assert_eq!(ep.episode, 7);
    let compact = parse_episode_marker("Show Ep07").expect("Ep07");
    assert_eq!(compact.episode, 7);
    let bare = parse_episode_marker("Show E09").expect("E09");
    assert_eq!(bare.episode, 9);
    assert!(parse_episode_marker("Epic Movie").is_none());
}

#[test]
fn film_titles_strip_release_tags_and_fall_back_to_folder() {
    let tagged = rel("Films/Some Movie/Some.Movie.720p.BluRay.x264-GROUP.mkv");
    assert_eq!(tagged.kind, ParsedKind::Film);
    assert_eq!(tagged.title, "Some Movie");
    assert_eq!(tagged.label.as_deref(), Some("720p"));
    assert_eq!(tagged.release_group.as_deref(), Some("GROUP"));

    let folder = rel("Films/Another Film (2019)/movie.mp4");
    assert_eq!(folder.title, "Another Film");
    assert_eq!(folder.year, Some(2019));

    let no_year = rel("Films/No Year Film/No.Year.Film.1080p.WEB-DL.AAC2.0.H.264.mkv");
    assert_eq!(no_year.title, "No Year Film");
    assert_eq!(no_year.year, None);
    assert_eq!(no_year.label.as_deref(), Some("1080p"));
}

#[test]
fn clean_text_handles_years_groups_and_title_words() {
    let clean = clean_title_text("Test Film (2020)");
    assert_eq!(clean.title, "Test Film");
    assert_eq!(clean.year, Some(2020));

    let clean = clean_title_text("[Group] Title (2021) [1080p]");
    assert_eq!(clean.title, "Title");
    assert_eq!(clean.year, Some(2021));
    assert_eq!(clean.label.as_deref(), Some("1080p"));
    assert_eq!(clean.release_group.as_deref(), Some("Group"));

    let clean = clean_title_text("Blade Runner 2049");
    assert_eq!(clean.title, "Blade Runner 2049");
    assert_eq!(clean.year, None);
}

#[test]
fn season_dir_detection() {
    assert_eq!(parse_season_dir("Season 01"), Some(1));
    assert_eq!(parse_season_dir("Season 1"), Some(1));
    assert_eq!(parse_season_dir("season_2"), Some(2));
    assert_eq!(parse_season_dir("S02"), Some(2));
    assert_eq!(parse_season_dir("Specials"), Some(0));
    assert_eq!(parse_season_dir("Season 00"), Some(0));
    assert_eq!(parse_season_dir("Season 1 (1080p)"), Some(1));
    assert_eq!(parse_season_dir("Movies"), None);
    assert_eq!(parse_season_dir("Season"), None);
}

#[test]
fn sort_title_and_compare_normalization() {
    assert_eq!(sort_title("The Office"), "office");
    assert_eq!(sort_title("A Quiet Place"), "quiet place");
    assert_eq!(sort_title("Hell's Paradise"), "hells paradise");
    assert_eq!(sort_title("Test Film"), "test film");
    assert_eq!(sort_title("  Show: Part 2  "), "show part 2");
    assert_eq!(
        normalize_for_compare("Hell's Paradise"),
        normalize_for_compare("Hells Paradise")
    );
}

#[test]
fn extension_helpers() {
    assert!(is_video_extension("mkv"));
    assert!(is_video_extension(".MP4"));
    assert!(!is_video_extension("srt"));
    assert!(is_subtitle_extension(".srt"));
    assert!(is_subtitle_extension("ASS"));
    assert!(!is_subtitle_extension("mkv"));
    assert!(is_nfo_extension("NFO"));
    assert!(!is_nfo_extension("nfo.bak"));
}
