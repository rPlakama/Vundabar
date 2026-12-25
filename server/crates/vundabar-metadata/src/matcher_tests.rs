//! Unit tests for the Read matcher (scoring, magic input, ISBN, kind alignment).

#![allow(clippy::unwrap_used, clippy::expect_used, reason = "test assertions")]

use super::score::match_title;
use super::*;
use vundabar_types::{IdentifyCandidate, MetadataProviderId, ReadWorkKind};

fn candidate(
    provider: MetadataProviderId,
    id: &str,
    title: &str,
    authors: &[&str],
) -> IdentifyCandidate {
    IdentifyCandidate {
        provider,
        provider_id: id.to_owned(),
        title: title.to_owned(),
        authors: authors.iter().map(|a| (*a).to_owned()).collect(),
        year: None,
        overview: None,
        cover_url: None,
        score: 0.0,
        format_hint: None,
        media_fallback: false,
    }
}

#[test]
fn normalize_title_folds_case_punctuation_and_diacritics() {
    assert_eq!(
        normalize_title("  The Café—Vol. 2: A Tale! "),
        "the cafe vol 2 a tale"
    );
    assert_eq!(normalize_title("Dune"), "dune");
    assert_eq!(normalize_title("---"), "");
    assert_eq!(normalize_title("Pokémon"), "pokemon");
}

#[test]
fn jaro_winkler_basics() {
    assert!((jaro_winkler("", "") - 1.0).abs() < 1e-9);
    assert!(jaro_winkler("", "abc").abs() < 1e-9);
    assert!((jaro_winkler("dune", "dune") - 1.0).abs() < 1e-9);
    let close = jaro_winkler("dune", "dunes");
    assert!(close > 0.9, "expected high similarity, got {close}");
    let far = jaro_winkler("dune", "zzzzzz");
    assert!(far < 0.3, "expected low similarity, got {far}");
    let mid = jaro_winkler("martha", "marhta");
    assert!(mid > 0.9 && mid < 1.0, "transposition score {mid}");
    // Symmetric.
    assert!((jaro_winkler("kitten", "sitting") - jaro_winkler("sitting", "kitten")).abs() < 1e-9);
}

#[test]
fn score_prefers_exact_title_over_partial() {
    let exact = candidate(
        MetadataProviderId::Openlibrary,
        "a",
        "Dune",
        &["Frank Herbert"],
    );
    let partial = candidate(
        MetadataProviderId::Openlibrary,
        "b",
        "Dune Messiah",
        &["Frank Herbert"],
    );
    let unrelated = candidate(
        MetadataProviderId::Openlibrary,
        "c",
        "Pride and Prejudice",
        &["Jane Austen"],
    );
    let s_exact = score_candidate("Dune", &exact);
    let s_partial = score_candidate("Dune", &partial);
    let s_unrelated = score_candidate("Dune", &unrelated);
    assert!(s_exact > 0.99, "exact: {s_exact}");
    assert!(s_partial > 0.8, "containment: {s_partial}");
    assert!(s_partial < s_exact);
    assert!(s_unrelated < 0.65, "unrelated: {s_unrelated}");
    assert!(s_unrelated < ACCEPT_THRESHOLD);
}

#[test]
fn author_and_year_hints_nudge_scores() {
    let mut match_a = candidate(
        MetadataProviderId::Openlibrary,
        "a",
        "Dune",
        &["Frank Herbert"],
    );
    match_a.year = Some(1965);
    let mut match_b = candidate(
        MetadataProviderId::Openlibrary,
        "b",
        "Dune",
        &["Brian Herbert"],
    );
    match_b.year = Some(2000);

    let q = "Dune by Frank Herbert";
    let s_a = score_candidate(q, &match_a);
    let s_b = score_candidate(q, &match_b);
    assert!(
        s_a > s_b,
        "author hint should prefer Frank Herbert: {s_a} vs {s_b}"
    );

    let q_year = "Dune (1965)";
    let s_a_year = score_candidate(q_year, &match_a);
    let s_b_year = score_candidate(q_year, &match_b);
    assert!(
        s_a_year > s_b_year,
        "year hint should prefer 1965: {s_a_year} vs {s_b_year}"
    );
}

#[test]
fn evaluate_candidates_thresholds_and_ambiguity() {
    let dune = candidate(
        MetadataProviderId::Openlibrary,
        "a",
        "Dune",
        &["Frank Herbert"],
    );
    let dune_2 = candidate(MetadataProviderId::Anilist, "b", "Dune", &["Frank Herbert"]);
    let other = candidate(
        MetadataProviderId::Openlibrary,
        "c",
        "Something Else Entirely",
        &["Nobody"],
    );

    let one = evaluate_candidates(
        "Dune",
        std::slice::from_ref(&dune),
        MatchThresholds::default(),
    );
    assert_eq!(one.decision, MatchDecision::AutoAccept);
    assert_eq!(one.best_index, Some(0));
    assert!(one.runner_up_score.is_none());

    let two = evaluate_candidates(
        "Dune",
        &[dune.clone(), dune_2.clone()],
        MatchThresholds::default(),
    );
    assert_eq!(two.decision, MatchDecision::Ambiguous);
    assert_eq!(two.runner_up_score, Some(two.best_score));

    let clear = evaluate_candidates(
        "Dune",
        &[dune.clone(), other.clone()],
        MatchThresholds::default(),
    );
    assert_eq!(clear.decision, MatchDecision::AutoAccept);
    assert_eq!(clear.best_index, Some(0));

    let none = evaluate_candidates("Dune", &[other], MatchThresholds::default());
    assert_eq!(none.decision, MatchDecision::NoMatch);
    assert_eq!(none.best_index, Some(0));

    let empty = evaluate_candidates("Dune", &[], MatchThresholds::default());
    assert_eq!(empty.decision, MatchDecision::NoMatch);
    assert!(empty.best_index.is_none());
}

#[test]
fn evaluate_respects_custom_thresholds() {
    let c = candidate(MetadataProviderId::Openlibrary, "a", "Dune Messiah", &[]);
    let strict = MatchThresholds {
        accept: 0.99,
        ambiguity_margin: 0.08,
    };
    assert_eq!(
        evaluate_candidates("Dune", std::slice::from_ref(&c), strict).decision,
        MatchDecision::NoMatch
    );
    let loose = MatchThresholds {
        accept: 0.5,
        ambiguity_margin: 0.08,
    };
    assert_eq!(
        evaluate_candidates("Dune", &[c], loose).decision,
        MatchDecision::AutoAccept
    );
}

#[test]
fn rank_candidates_scores_and_sorts_deterministically() {
    let mut list = vec![
        candidate(MetadataProviderId::Openlibrary, "b", "Dune Messiah", &[]),
        candidate(MetadataProviderId::Openlibrary, "a", "Dune", &[]),
        candidate(MetadataProviderId::Anilist, "c", "Dune", &[]),
    ];
    rank_candidates("Dune", &mut list);
    assert_eq!(list[0].title, "Dune");
    assert_eq!(list[0].provider, MetadataProviderId::Anilist);
    assert_eq!(list[1].provider, MetadataProviderId::Openlibrary);
    assert!(list[0].score >= list[1].score);
    assert!(list[1].score > list[2].score);
    assert!(list.iter().all(|c| (0.0..=1.0).contains(&c.score)));
}

#[test]
fn magic_input_extracts_provider_urls() {
    let m = parse_magic_input("https://anilist.co/manga/12345");
    assert_eq!(m.provider, Some(MetadataProviderId::Anilist));
    assert_eq!(m.provider_id.as_deref(), Some("12345"));
    assert!(m.url.is_some());
    assert_eq!(m.query, "");

    let m = parse_magic_input("https://www.mangadex.org/title/abc-123");
    assert_eq!(m.provider, Some(MetadataProviderId::Mangadex));
    assert_eq!(m.provider_id.as_deref(), Some("abc-123"));

    let m = parse_magic_input("https://openlibrary.org/works/OL45804W");
    assert_eq!(m.provider, Some(MetadataProviderId::Openlibrary));
    assert_eq!(m.provider_id.as_deref(), Some("OL45804W"));

    let m = parse_magic_input("https://ranobedb.org/book/77");
    assert_eq!(m.provider, Some(MetadataProviderId::Ranobedb));
    assert_eq!(m.provider_id.as_deref(), Some("77"));

    let m = parse_magic_input("https://hardcover.app/books/123");
    assert_eq!(m.provider, Some(MetadataProviderId::Hardcover));
    assert_eq!(m.provider_id.as_deref(), Some("123"));

    let m = parse_magic_input("https://example.com/whatever");
    assert_eq!(m.provider, None);
    assert_eq!(m.query, "https://example.com/whatever");
}

#[test]
fn magic_input_extracts_prefixes_and_isbn() {
    let m = parse_magic_input("anilist:42 Dune");
    assert_eq!(m.provider, Some(MetadataProviderId::Anilist));
    assert_eq!(m.provider_id.as_deref(), Some("42"));
    assert_eq!(m.query, "Dune");

    let m = parse_magic_input("mangadex:abc-123");
    assert_eq!(m.provider, Some(MetadataProviderId::Mangadex));
    assert_eq!(m.provider_id.as_deref(), Some("abc-123"));

    let m = parse_magic_input("isbn:978-0-441-17271-9");
    assert_eq!(m.isbn.as_deref(), Some("9780441172719"));
    assert_eq!(m.query, "");

    let m = parse_magic_input("0-441-17271-7 Dune");
    assert_eq!(m.isbn.as_deref(), Some("0441172717"));
    assert_eq!(m.query, "Dune");

    // Not an ISBN: too short / non-numeric.
    let m = parse_magic_input("Dune 1965");
    assert_eq!(m.isbn, None);
    assert_eq!(m.query, "Dune 1965");

    let m = parse_magic_input("Dune by Frank Herbert");
    assert_eq!(m.provider, None);
    assert_eq!(m.isbn, None);
    assert_eq!(m.query, "Dune by Frank Herbert");
}

#[test]
fn magic_input_handles_bracket_tags_and_urn_isbn() {
    let m = parse_magic_input("[alid-30642] Vagabond");
    assert_eq!(m.provider, Some(MetadataProviderId::Anilist));
    assert_eq!(m.provider_id.as_deref(), Some("30642"));
    assert_eq!(m.query, "Vagabond");

    let m = parse_magic_input("[md-abc-123]");
    assert_eq!(m.provider, Some(MetadataProviderId::Mangadex));
    assert_eq!(m.provider_id.as_deref(), Some("abc-123"));

    let m = parse_magic_input("[isbn-978-0-441-17271-9] Dune");
    assert_eq!(m.isbn.as_deref(), Some("9780441172719"));
    assert_eq!(m.query, "Dune");

    let m = parse_magic_input("urn:isbn:0-441-17271-7");
    assert_eq!(m.isbn.as_deref(), Some("0441172717"));

    let m = parse_magic_input("[Group] Dune");
    assert_eq!(m.provider, None);
    assert_eq!(m.query, "[Group] Dune");
}

#[test]
fn isbn_checksum_rejects_bad_numbers() {
    // Valid ISBN-13 / ISBN-10.
    assert_eq!(
        parse_magic_input("9780441172719").isbn.as_deref(),
        Some("9780441172719")
    );
    assert_eq!(
        parse_magic_input("0441172717").isbn.as_deref(),
        Some("0441172717")
    );
    // One digit off: not an ISBN, kept as a text query.
    let m = parse_magic_input("9780441172718");
    assert_eq!(m.isbn, None);
    assert_eq!(m.query, "9780441172718");
    // Not enough digits.
    assert_eq!(parse_magic_input("12345").isbn, None);
}

#[test]
fn match_title_strips_noise_and_trailing_volume_markers() {
    assert_eq!(
        match_title("[Group] The Boxer 001 (2020) (Digital)"),
        "boxer 001"
    );
    assert_eq!(
        match_title("Golden Kamuy - Satoru Noda - Vol. 1"),
        "golden kamuy satoru noda"
    );
    assert_eq!(match_title("Mushoku Tensei Vol. 3"), "mushoku tensei");
    assert_eq!(match_title("Re:Zero v07"), "re zero");
    assert_eq!(match_title("Vol. 81 [Caps. 001 - 005]"), "vol 81");
    assert_eq!(match_title("The Apothecary Diaries"), "apothecary diaries");
}

#[test]
fn context_scoring_penalises_wrong_kind_and_short_subsets() {
    let mut manga = candidate(
        MetadataProviderId::Anilist,
        "m1",
        "Mushoku Tensei: Jobless Reincarnation",
        &["Rifujin na Magonote"],
    );
    manga.format_hint = Some("manga".to_owned());
    let mut novel = candidate(
        MetadataProviderId::Ranobedb,
        "n1",
        "Mushoku Tensei: Jobless Reincarnation",
        &["Rifujin na Magonote"],
    );
    novel.format_hint = Some("novel".to_owned());
    let kind = Some(ReadWorkKind::Novel);
    let manga_score = score_candidate_with_context("Mushoku Tensei", &manga, kind, None);
    let novel_score = score_candidate_with_context("Mushoku Tensei", &novel, kind, None);
    assert!(
        novel_score > manga_score,
        "novel candidate must beat its manga adaptation: {novel_score} vs {manga_score}"
    );
    assert!(novel_score > 0.86, "novel score: {novel_score}");
    assert!(manga_score < 0.70, "manga mismatch penalty: {manga_score}");

    // A short subset title no longer gets the old containment floor:
    // query "Deep Sea Embers" vs candidate "Deep Sea" is below auto-match.
    let mut subset = candidate(
        MetadataProviderId::Openlibrary,
        "OL1W",
        "Deep Sea",
        &["Some Author"],
    );
    subset.format_hint = Some("book".to_owned());
    let subset_score =
        score_candidate_with_context("Deep Sea Embers", &subset, Some(ReadWorkKind::Novel), None);
    assert!(
        subset_score < ACCEPT_THRESHOLD,
        "short subset must not auto-accept: {subset_score}"
    );
    // ... while the correct full title is exact.
    let mut exact = candidate(
        MetadataProviderId::Ranobedb,
        "2",
        "Deep Sea Embers",
        &["Some Author"],
    );
    exact.format_hint = Some("novel".to_owned());
    assert_eq!(
        score_candidate_with_context("Deep Sea Embers", &exact, Some(ReadWorkKind::Novel), None),
        1.0
    );
}

#[test]
fn external_id_hint_scores_one_and_rank_evaluates() {
    let mut a = candidate(MetadataProviderId::Anilist, "30642", "Vagabond", &[]);
    a.format_hint = Some("manga".to_owned());
    let mut b = candidate(MetadataProviderId::Anilist, "999", "Vagabond", &[]);
    b.format_hint = Some("manga".to_owned());
    assert_eq!(
        score_candidate_with_context("unrelated", &a, Some(ReadWorkKind::Manga), Some("30642")),
        1.0
    );
    assert_eq!(b.score, 0.0, "unranked helper candidate");
    rank_candidates_with_context(
        "Vagabond",
        &mut [b, a.clone()],
        Some(ReadWorkKind::Manga),
        Some("30642"),
    );
    let mut list = vec![
        candidate(MetadataProviderId::Anilist, "999", "Vagabond", &[]),
        a,
    ];
    rank_candidates_with_context(
        "Vagabond",
        &mut list,
        Some(ReadWorkKind::Manga),
        Some("30642"),
    );
    assert_eq!(list[0].provider_id, "30642");
    assert_eq!(list[0].score, 1.0);
    let one = evaluate_scored(&list[..1], MatchThresholds::default());
    assert_eq!(one.decision, MatchDecision::AutoAccept);
    let both = evaluate_scored(&list, MatchThresholds::default());
    assert_eq!(both.decision, MatchDecision::Ambiguous);
}

#[test]
fn provider_query_strips_author_year_hints() {
    assert_eq!(provider_query("Vagabond - Takehiko Inoue"), "Vagabond");
    assert_eq!(provider_query("Vagabond by Takehiko Inoue"), "Vagabond");
    assert_eq!(provider_query("Vagabond (1998)"), "Vagabond");
    assert_eq!(provider_query("Golden Kamuy - Satoru Noda"), "Golden Kamuy");
    assert_eq!(provider_query("Dune Messiah"), "Dune Messiah");
}
