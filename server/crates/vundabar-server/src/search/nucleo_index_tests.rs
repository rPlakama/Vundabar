//! Unit tests for the `nucleo` fuzzy catalog index (`nucleo_index.rs`).

use super::*;
use crate::search::query::parse_query;

#[allow(clippy::too_many_arguments, reason = "test fixture helper")]
fn entry(
    space: MediaSpace,
    id: i64,
    kind: &str,
    title: &str,
    subtitle: Option<&str>,
    overview: Option<&str>,
    library_id: Option<i64>,
    tags: &[&str],
) -> CatalogEntry {
    CatalogEntry {
        space,
        entry_id: id,
        kind: kind.to_owned(),
        title: title.to_owned(),
        sort_key: title.to_lowercase(),
        subtitle: subtitle.map(str::to_owned),
        year: None,
        overview: overview.map(str::to_owned),
        palette_seed: None,
        library_id,
        library_name: if library_id.is_some() {
            "Lib".to_owned()
        } else {
            AO3_LIBRARY_NAME.to_owned()
        },
        route: match space {
            MediaSpace::Watch => format!("/watch/item/{id}"),
            MediaSpace::Read => format!("/read/work/{id}"),
            MediaSpace::Listen => format!("/listen/track/{id}"),
        },
        poster_url: None,
        tags: tags.iter().map(|tag| tag.to_lowercase()).collect(),
    }
}

fn index(entries: Vec<CatalogEntry>) -> CatalogIndex {
    CatalogIndex {
        entries: entries.into_iter().map(IndexedEntry::new).collect(),
    }
}

fn ids(hits: &[SearchHit]) -> Vec<i64> {
    hits.iter().map(|hit| hit.entry_id).collect()
}

#[test]
fn budget_helpers_compare_estimate_against_mib() {
    assert_eq!(budget_bytes(8), 8 * 1024 * 1024);
    assert!(!should_fallback(0, 0));
    assert!(should_fallback(1, 0));
    assert!(!should_fallback(budget_bytes(8), 8));
    assert!(should_fallback(budget_bytes(8) + 1, 8));
    assert_eq!(utf32_bytes("abc"), 3);
    assert_eq!(utf32_bytes("über"), 16);
    assert_eq!(tag_bytes("abc"), 7);
}

#[test]
fn estimate_grows_with_overview_and_counts_unicode() {
    let small = entry(
        MediaSpace::Watch,
        1,
        "film",
        "Frieren",
        None,
        Some("short"),
        Some(1),
        &[],
    );
    let large = entry(
        MediaSpace::Watch,
        2,
        "film",
        "Frieren",
        None,
        Some(&"x".repeat(4_500_000)),
        Some(1),
        &[],
    );
    let ascii = estimate_entry_bytes(&small);
    let big = estimate_entry_bytes(&large);
    assert!(ascii >= ENTRY_OVERHEAD_BYTES);
    assert!(
        big > budget_bytes(8),
        "4.5M ASCII overview should exceed 8 MiB"
    );
    let unicode = entry(
        MediaSpace::Watch,
        3,
        "film",
        "Über",
        None,
        Some("äöü"),
        Some(1),
        &["über"],
    );
    // 4-byte UTF-32 copies for non-ASCII title/overview/tag.
    assert!(estimate_entry_bytes(&unicode) > ascii);
}

#[test]
fn fuzzy_search_ranks_title_before_subtitle_and_overview() {
    let watch = index(vec![
        entry(
            MediaSpace::Watch,
            1,
            "film",
            "Frieren",
            None,
            Some("An elf mage."),
            Some(1),
            &[],
        ),
        entry(
            MediaSpace::Watch,
            2,
            "film",
            "Beyond the Horizon",
            None,
            Some("A story about Frieren and her companions."),
            Some(1),
            &[],
        ),
        entry(
            MediaSpace::Watch,
            3,
            "episode",
            "Pilot",
            Some("Frieren Chronicles"),
            None,
            Some(1),
            &[],
        ),
        entry(
            MediaSpace::Watch,
            4,
            "series",
            "Frieren Chronicles",
            None,
            None,
            Some(1),
            &[],
        ),
    ]);
    let parsed = parse_query("frien");
    let hits = search(
        &watch,
        &parsed,
        &LibraryScope::unfiltered(MediaSpace::Watch, &[1]),
        50,
    );
    assert_eq!(hits.len(), 4);
    assert_eq!(hits[0].entry_id, 1, "title match must rank first");
    assert_eq!(hits[3].entry_id, 2, "overview match must rank last");
    assert_eq!(hits[0].space, MediaSpace::Watch);
    assert!(hits.iter().all(|hit| hit.score > 0.0));
    assert!(hits[0].matched_tags.is_empty());
    assert!(
        search(
            &watch,
            &parsed,
            &LibraryScope::unfiltered(MediaSpace::Watch, &[]),
            50
        )
        .is_empty()
    );

    let read = index(vec![
        entry(
            MediaSpace::Read,
            5,
            "ao3",
            "Frieren AO3 Fic",
            Some("AO3 Author"),
            None,
            None,
            &[],
        ),
        entry(
            MediaSpace::Read,
            6,
            "manga",
            "Frieren Manga",
            Some("Yamada"),
            None,
            Some(2),
            &[],
        ),
    ]);
    // Read ACL: AO3 work allowed with no library grants; library work hidden.
    let read_hits = search(
        &read,
        &parsed,
        &LibraryScope::unfiltered(MediaSpace::Read, &[]),
        50,
    );
    assert_eq!(ids(&read_hits), vec![5]);
    assert_eq!(read_hits[0].library_id, 0);
    assert_eq!(read_hits[0].library_name, "AO3");
    assert_eq!(read_hits[0].route, "/read/work/5");
    let read_granted = search(
        &read,
        &parsed,
        &LibraryScope::unfiltered(MediaSpace::Read, &[2]),
        50,
    );
    assert_eq!(ids(&read_granted), vec![5, 6]);
}

#[test]
fn tag_filters_are_and_include_exclude_and_skip_series() {
    let catalog = index(vec![
        entry(
            MediaSpace::Watch,
            1,
            "film",
            "Alpha",
            None,
            None,
            Some(1),
            &["Fantasy", "Adventure"],
        ),
        entry(
            MediaSpace::Watch,
            2,
            "film",
            "Beta",
            None,
            None,
            Some(1),
            &["Fantasy", "Harem"],
        ),
        entry(
            MediaSpace::Watch,
            3,
            "series",
            "Gamma",
            None,
            None,
            Some(1),
            &[],
        ),
    ]);
    let scope = LibraryScope::unfiltered(MediaSpace::Watch, &[1]);
    let both = search(&catalog, &parse_query("@fantasy @adventure"), &scope, 50);
    assert_eq!(ids(&both), vec![1]);
    let exclude = search(&catalog, &parse_query("@fantasy !@harem"), &scope, 50);
    assert_eq!(ids(&exclude), vec![1]);
    let only_series = search(&catalog, &parse_query("gamma"), &scope, 50);
    assert_eq!(ids(&only_series), vec![3]);
    // Include tags exclude untagged series; exclude-only leaves it.
    let browse = search(&catalog, &parse_query("@fantasy"), &scope, 50);
    assert_eq!(ids(&browse), vec![1, 2]);
    let untagged_exclude = search(&catalog, &parse_query("gamma !@harem"), &scope, 50);
    assert_eq!(ids(&untagged_exclude), vec![3]);
}

#[test]
fn tag_only_browse_sorts_by_title_and_sets_matched_tags() {
    let catalog = index(vec![
        entry(
            MediaSpace::Watch,
            2,
            "film",
            "Zulu",
            None,
            None,
            Some(1),
            &["fantasy"],
        ),
        entry(
            MediaSpace::Watch,
            1,
            "film",
            "Alpha",
            None,
            None,
            Some(1),
            &["fantasy"],
        ),
    ]);
    let scope = LibraryScope::unfiltered(MediaSpace::Watch, &[1]);
    let parsed = parse_query("@fantasy");
    let hits = search(&catalog, &parsed, &scope, 50);
    assert_eq!(ids(&hits), vec![1, 2]);
    assert!(hits.iter().all(|hit| hit.score == TAG_ONLY_SCORE));
    assert!(hits.iter().all(|hit| hit.matched_tags == vec!["fantasy"]));
    assert!(search(&catalog, &parse_query(""), &scope, 50).is_empty());
    assert!(search(&catalog, &parse_query("!@fantasy"), &scope, 50).is_empty());
}

#[test]
fn unicode_matching_and_limit_clamp() {
    let catalog = index(vec![entry(
        MediaSpace::Watch,
        1,
        "film",
        "Über den Sternen",
        None,
        None,
        Some(1),
        &["Über"],
    )]);
    let scope = LibraryScope::unfiltered(MediaSpace::Watch, &[1]);
    let by_text = search(&catalog, &parse_query("über"), &scope, 50);
    assert_eq!(ids(&by_text), vec![1]);
    let by_tag = search(&catalog, &parse_query("@ÜBER"), &scope, 50);
    assert_eq!(ids(&by_tag), vec![1]);
    assert_eq!(by_tag[0].matched_tags, vec!["über"]);
    // A limit of 0 still clamps to one result at most.
    assert_eq!(search(&catalog, &parse_query("über"), &scope, 0).len(), 1);
}

#[test]
fn library_scope_browse_only_and_ao3_gate() {
    let watch = index(vec![
        entry(
            MediaSpace::Watch,
            1,
            "film",
            "Alpha",
            None,
            None,
            Some(1),
            &["fantasy"],
        ),
        entry(
            MediaSpace::Watch,
            2,
            "series",
            "Beta",
            None,
            None,
            Some(2),
            &[],
        ),
    ]);
    let watch_a = LibraryScope {
        ids: vec![1],
        allow_ao3: false,
        filtered: true,
    };
    // Library-only browse (`@<Library>` + empty parsed query) returns the scoped
    // entries without requiring a text or content-tag include.
    assert_eq!(
        ids(&search(&watch, &parse_query(""), &watch_a, 50)),
        vec![1]
    );
    // `!@tag` alone with an unfiltered scope still returns nothing; with an
    // included library it browses the scope and excludes tagged entries only.
    let unfiltered = LibraryScope::unfiltered(MediaSpace::Watch, &[1, 2]);
    assert!(search(&watch, &parse_query("!@fantasy"), &unfiltered, 50).is_empty());
    let watch_all = LibraryScope {
        ids: vec![1, 2],
        allow_ao3: false,
        filtered: true,
    };
    assert_eq!(
        ids(&search(&watch, &parse_query("!@fantasy"), &watch_all, 50)),
        vec![2]
    );

    let read = index(vec![
        entry(
            MediaSpace::Read,
            3,
            "manga",
            "Gamma",
            None,
            None,
            Some(1),
            &[],
        ),
        entry(MediaSpace::Read, 4, "ao3", "Delta", None, None, None, &[]),
    ]);
    // Read scope gates AO3-cached works (`allow_ao3`) independently of library
    // ids: `@AO3` only, `@"Read A"` only, and the union.
    let ao3_only = LibraryScope {
        ids: vec![],
        allow_ao3: true,
        filtered: true,
    };
    assert_eq!(
        ids(&search(&read, &parse_query(""), &ao3_only, 50)),
        vec![4]
    );
    let lib_only = LibraryScope {
        ids: vec![1],
        allow_ao3: false,
        filtered: true,
    };
    assert_eq!(
        ids(&search(&read, &parse_query(""), &lib_only, 50)),
        vec![3]
    );
    let union = LibraryScope {
        ids: vec![1],
        allow_ao3: true,
        filtered: true,
    };
    assert_eq!(
        ids(&search(&read, &parse_query(""), &union, 50)),
        vec![4, 3]
    );
}
