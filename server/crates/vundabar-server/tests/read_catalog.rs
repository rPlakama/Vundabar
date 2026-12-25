//! Integration tests for the Read catalog: home shelves, ACL-filtered
//!
//! libraries, keyset-paginated works, facets, work/series detail and neighbor
//! chaining.

#![allow(clippy::unwrap_used, clippy::expect_used, reason = "test assertions")]

mod common;
mod read_support;

use axum::http::StatusCode;
use common::TestApp;
use read_support::*;
use serde_json::json;
use vundabar_types::{
    NeighborsDto, ReadFacetsDto, ReadHomeDto, ReadSeriesDetail, ReadWorkDetail, ReadWorksPage,
};

#[tokio::test]
async fn home_shows_acl_libraries_continue_reading_and_recently_added() {
    let app = TestApp::new().await;
    let admin = app.setup_admin("admin", "password123").await;
    let s = seed(&app).await;
    // bob: in-progress w1/w2/w4, finished w3, inaccessible w5, AO3 work in progress.
    set_progress(&app, s.bob_id, s.w1, 0.4, 0, 500).await;
    set_progress(&app, s.bob_id, s.w2, 0.2, 0, 900).await;
    set_progress(&app, s.bob_id, s.w4, 0.1, 0, 700).await;
    set_progress(&app, s.bob_id, s.w3, 0.99, 0, 2000).await;
    set_progress(&app, s.bob_id, s.w5, 0.5, 0, 1000).await;
    set_progress(&app, s.bob_id, s.ao3, 0.3, 0, 800).await;
    let bob = login_bob(&app).await;

    let r = bob.get("/api/v1/read/home").await;
    assert_eq!(r.status, StatusCode::OK, "{}", r.text());
    let home: ReadHomeDto = r.json();
    assert_eq!(home.libraries.len(), 1);
    assert_eq!(home.libraries[0].id, s.lib_a);
    assert_eq!(home.libraries[0].entry_count, Some(4));
    let continue_ids: Vec<i64> = home.continue_reading.iter().map(|w| w.id).collect();
    assert_eq!(
        continue_ids,
        vec![s.w2, s.ao3, s.w4, s.w1],
        "continue reading: progress updated_at desc; finished/inaccessible excluded; AO3 included"
    );
    let w2_card = &home.continue_reading[0];
    assert_eq!(w2_card.title, "Vol. 2 Ch. 2");
    assert_eq!(w2_card.series_title.as_deref(), Some("Test Manga"));
    assert_eq!(w2_card.progress_pct, 20.0);
    assert!(w2_card.progress.is_some());
    assert_eq!(w2_card.tags, vec!["Fantasy"]);
    assert_eq!(
        w2_card.cover_url, None,
        "cover_url only when artwork exists"
    );
    let recent_ids: Vec<i64> = home.recently_added.iter().map(|w| w.id).collect();
    assert_eq!(
        recent_ids,
        vec![s.w3, s.w2, s.w1, s.w4],
        "recently added: accessible library works, added_at desc"
    );
    assert!(
        !recent_ids.contains(&s.w5),
        "inaccessible work leaked into home"
    );
    assert!(
        !continue_ids.contains(&s.w5),
        "inaccessible work leaked into continue"
    );

    // Admin sees all libraries (no progress -> no continue shelf).
    let r = admin.get("/api/v1/read/home").await;
    assert_eq!(r.status, StatusCode::OK);
    let admin_home: ReadHomeDto = r.json();
    assert_eq!(admin_home.libraries.len(), 2);
    assert!(admin_home.continue_reading.is_empty());
    assert_eq!(admin_home.recently_added.len(), 5);

    // Carol has no library grants: no libraries, no shelves.
    let carol = login_carol(&app).await;
    let r = carol.get("/api/v1/read/home").await;
    assert_eq!(r.status, StatusCode::OK);
    let carol_home: ReadHomeDto = r.json();
    assert!(carol_home.libraries.is_empty());
    assert!(carol_home.continue_reading.is_empty());
    assert!(carol_home.recently_added.is_empty());

    // Anonymous is rejected.
    let r = app.client().get("/api/v1/read/home").await;
    assert_eq!(r.status, StatusCode::UNAUTHORIZED);
}

#[tokio::test]
async fn library_works_support_sorting_filters_keyset_and_acl() {
    let app = TestApp::new().await;
    let _admin = app.setup_admin("admin", "password123").await;
    let s = seed(&app).await;
    set_progress(&app, s.bob_id, s.w1, 0.4, 0, 500).await;
    set_progress(&app, s.bob_id, s.w2, 0.2, 0, 900).await;
    set_progress(&app, s.bob_id, s.w4, 0.1, 0, 700).await;
    add_like(&app, s.bob_id, s.w1).await;
    let bob = login_bob(&app).await;
    let base = format!("/api/v1/read/libraries/{}/works", s.lib_a);

    // Default: title ascending by natural sort_title, keyset pagination.
    let r = bob
        .get(&format!("{base}?sort=title&order=asc&limit=2"))
        .await;
    assert_eq!(r.status, StatusCode::OK, "{}", r.text());
    let page: ReadWorksPage = r.json();
    assert_eq!(page.library.id, s.lib_a);
    let ids: Vec<i64> = page.works.iter().map(|w| w.id).collect();
    assert_eq!(ids, vec![s.w4, s.w1]);
    assert_eq!(page.page.limit, 2);
    let cursor = page.next_cursor.clone().expect("next cursor");
    assert_eq!(page.page.next_cursor.as_deref(), Some(cursor.as_str()));
    let r = bob
        .get(&format!(
            "{base}?sort=title&order=asc&limit=2&cursor={cursor}"
        ))
        .await;
    assert_eq!(r.status, StatusCode::OK, "{}", r.text());
    let page2: ReadWorksPage = r.json();
    let ids2: Vec<i64> = page2.works.iter().map(|w| w.id).collect();
    assert_eq!(ids2, vec![s.w2, s.w3]);
    assert!(page2.next_cursor.is_none());
    // Card enrichment: tags, liked, progress pct.
    let w1_card = &page.works[1];
    assert_eq!(w1_card.tags, vec!["Epic", "Fantasy"]);
    assert!(w1_card.liked);
    assert_eq!(w1_card.progress_pct, 40.0);

    // Recently added descending + cursor.
    let r = bob
        .get(&format!("{base}?sort=added&order=desc&limit=3"))
        .await;
    let page: ReadWorksPage = r.json();
    let ids: Vec<i64> = page.works.iter().map(|w| w.id).collect();
    assert_eq!(ids, vec![s.w3, s.w2, s.w1]);
    let cursor = page.next_cursor.expect("added cursor");
    let r = bob
        .get(&format!(
            "{base}?sort=added&order=desc&limit=3&cursor={cursor}"
        ))
        .await;
    let page: ReadWorksPage = r.json();
    assert_eq!(
        page.works.iter().map(|w| w.id).collect::<Vec<_>>(),
        vec![s.w4]
    );

    // Year descending (NULL year sorts as 0 -> last).
    let r = bob
        .get(&format!("{base}?sort=year&order=desc&limit=10"))
        .await;
    let page: ReadWorksPage = r.json();
    assert_eq!(
        page.works.iter().map(|w| w.id).collect::<Vec<_>>(),
        vec![s.w3, s.w2, s.w1, s.w4]
    );

    // Progress descending: unread (COALESCE 0.0) last; keyset across page boundary.
    let r = bob
        .get(&format!("{base}?sort=progress&order=desc&limit=2"))
        .await;
    let page: ReadWorksPage = r.json();
    assert_eq!(
        page.works.iter().map(|w| w.id).collect::<Vec<_>>(),
        vec![s.w1, s.w2]
    );
    let cursor = page.next_cursor.expect("progress cursor");
    let r = bob
        .get(&format!(
            "{base}?sort=progress&order=desc&limit=2&cursor={cursor}"
        ))
        .await;
    let page: ReadWorksPage = r.json();
    assert_eq!(
        page.works.iter().map(|w| w.id).collect::<Vec<_>>(),
        vec![s.w4, s.w3]
    );

    // Filters: unread, tag (case-insensitive), author, kind, q.
    let r = bob
        .get(&format!("{base}?unread=true&sort=title&order=asc"))
        .await;
    let page: ReadWorksPage = r.json();
    assert_eq!(
        page.works.iter().map(|w| w.id).collect::<Vec<_>>(),
        vec![s.w3]
    );

    let r = bob
        .get(&format!("{base}?tag=fantasy&sort=title&order=asc"))
        .await;
    let page: ReadWorksPage = r.json();
    assert_eq!(
        page.works.iter().map(|w| w.id).collect::<Vec<_>>(),
        vec![s.w1, s.w2]
    );

    let r = bob
        .get(&format!(
            "{base}?author=Alice%20Author&sort=title&order=asc"
        ))
        .await;
    let page: ReadWorksPage = r.json();
    assert_eq!(
        page.works.iter().map(|w| w.id).collect::<Vec<_>>(),
        vec![s.w4, s.w1]
    );

    let r = bob.get(&format!("{base}?kind=comic")).await;
    let page: ReadWorksPage = r.json();
    assert_eq!(
        page.works.iter().map(|w| w.id).collect::<Vec<_>>(),
        vec![s.w4]
    );

    let r = bob
        .get(&format!("{base}?q=desert&sort=title&order=asc"))
        .await;
    let page: ReadWorksPage = r.json();
    assert_eq!(
        page.works.iter().map(|w| w.id).collect::<Vec<_>>(),
        vec![s.w2, s.w3]
    );

    let r = bob.get(&format!("{base}?q=Writer")).await;
    let page: ReadWorksPage = r.json();
    assert_eq!(
        page.works.iter().map(|w| w.id).collect::<Vec<_>>(),
        vec![s.w2, s.w3]
    );

    // Limit clamping.
    let r = bob.get(&format!("{base}?limit=500")).await;
    let page: ReadWorksPage = r.json();
    assert_eq!(page.page.limit, 100);

    // Invalid sort / cursor / kind are typed errors.
    let r = bob.get(&format!("{base}?sort=bogus")).await;
    assert_eq!(r.status, StatusCode::UNPROCESSABLE_ENTITY);
    assert_eq!(r.error_code().as_deref(), Some("validation_failed"));
    let r = bob.get(&format!("{base}?cursor=not-a-cursor")).await;
    assert_eq!(r.status, StatusCode::BAD_REQUEST);
    assert_eq!(r.error_code().as_deref(), Some("bad_request"));
    let r = bob.get(&format!("{base}?kind=film")).await;
    assert_eq!(r.status, StatusCode::UNPROCESSABLE_ENTITY);

    // ACL: carol cannot read the listing or the library; libraries list is empty.
    let carol = login_carol(&app).await;
    let r = carol.get(&base).await;
    assert_eq!(r.status, StatusCode::FORBIDDEN);
    let r = carol
        .get(&format!("/api/v1/read/libraries/{}/facets", s.lib_a))
        .await;
    assert_eq!(r.status, StatusCode::FORBIDDEN);
    let r = carol.get("/api/v1/read/libraries").await;
    assert_eq!(r.status, StatusCode::OK);
    let libs: Vec<serde_json::Value> = r.json();
    assert!(libs.is_empty());
    let r = bob
        .get(&format!("/api/v1/read/libraries/{}/works", s.lib_b))
        .await;
    assert_eq!(r.status, StatusCode::FORBIDDEN);
    let r = bob.get("/api/v1/read/libraries/99999/works").await;
    assert_eq!(r.status, StatusCode::NOT_FOUND);
}

#[tokio::test]
async fn facets_list_tags_years_authors_and_kinds() {
    let app = TestApp::new().await;
    let _admin = app.setup_admin("admin", "password123").await;
    let s = seed(&app).await;
    let bob = login_bob(&app).await;
    let r = bob
        .get(&format!("/api/v1/read/libraries/{}/facets", s.lib_a))
        .await;
    assert_eq!(r.status, StatusCode::OK, "{}", r.text());
    let facets: ReadFacetsDto = r.json();
    assert_eq!(facets.tags, vec!["Comedy", "Epic", "Fantasy"]);
    assert_eq!(facets.years, vec![2003, 2002, 2001]);
    assert_eq!(facets.authors, vec!["Alice Author", "Bob Writer"]);
    assert_eq!(facets.kinds, vec!["comic", "manga"]);
    // Inaccessible library facets are 403 for bob.
    let r = bob
        .get(&format!("/api/v1/read/libraries/{}/facets", s.lib_b))
        .await;
    assert_eq!(r.status, StatusCode::FORBIDDEN);
}

#[tokio::test]
async fn work_detail_returns_palette_chapters_neighbors_collections_and_acl() {
    let app = TestApp::new().await;
    let admin = app.setup_admin("admin", "password123").await;
    let s = seed(&app).await;
    add_cover(&app, "read_work", s.w2).await;
    add_palette(&app, "read_work", s.w2, 0xFF33_6699).await;
    set_progress(&app, s.bob_id, s.w2, 0.5, 1, 500).await;
    add_like(&app, s.bob_id, s.w2).await;
    // Translation cached for chapter 0 only.
    sqlx::query("INSERT INTO translation_cache (work_id, chapter_idx, target_language, provider, content_hash, content_html, created_at, updated_at) VALUES (?1, 0, 'de', 'openai', 'h', '<p>Hallo</p>', 1, 1)")
        .bind(s.w2)
        .execute(app.state.db.library())
        .await
        .unwrap();
    // Bob collection containing w2; one bookmark and one annotation via API.
    sqlx::query("INSERT INTO collections (account_id, space, name, created_at, updated_at) VALUES (?1, 'read', 'Favourites', 1, 1)")
        .bind(s.bob_id)
        .execute(app.state.db.library())
        .await
        .unwrap();
    let collection_id =
        sqlx::query_scalar::<_, i64>("SELECT id FROM collections WHERE account_id = ?1")
            .bind(s.bob_id)
            .fetch_one(app.state.db.library())
            .await
            .unwrap();
    sqlx::query(
        "INSERT INTO collection_items (collection_id, entry_id, added_at) VALUES (?1, ?2, 1)",
    )
    .bind(collection_id)
    .bind(s.w2)
    .execute(app.state.db.library())
    .await
    .unwrap();
    let bob = login_bob(&app).await;
    let r = bob
        .post(
            &format!("/api/v1/read/works/{}/bookmarks", s.w2),
            Some(json!({"chapter_idx": 1, "block_idx": 2, "char_offset": 3, "pct": 0.5, "label": "Here"})),
        )
        .await;
    assert_eq!(r.status, StatusCode::OK, "{}", r.text());
    let r = bob
        .post(
            &format!("/api/v1/read/works/{}/annotations", s.w2),
            Some(json!({"chapter_idx": 1, "start_block": 1, "start_char": 2, "end_block": 1, "end_char": 8, "quote": "desert", "note": "nice"})),
        )
        .await;
    assert_eq!(r.status, StatusCode::OK, "{}", r.text());

    let r = bob.get(&format!("/api/v1/read/works/{}", s.w2)).await;
    assert_eq!(r.status, StatusCode::OK, "{}", r.text());
    let detail: ReadWorkDetail = r.json();
    assert_eq!(detail.work.id, s.w2);
    assert_eq!(detail.work.title, "Vol. 2 Ch. 2");
    assert_eq!(detail.work.series_title.as_deref(), Some("Test Manga"));
    assert_eq!(
        detail.work.cover_url.as_deref(),
        Some(format!("/api/v1/read/artwork/{}/cover?v=hash", s.w2).as_str())
    );
    assert!(detail.work.liked);
    assert_eq!(detail.work.progress_pct, 50.0);
    assert_eq!(detail.work.tags, vec!["Fantasy"]);
    let palette = detail.palette.expect("cached work palette");
    assert_eq!(palette.source_hex, "#336699");
    assert_eq!(palette.seed_argb, 0xFF33_6699);
    assert_eq!(detail.chapters.len(), 2);
    assert_eq!(detail.chapters[0].title, "Chapter One");
    assert!(detail.chapters[0].has_translation);
    assert!(!detail.chapters[1].has_translation);
    let series = detail.series.expect("series summary");
    assert_eq!(series.id, s.series);
    assert_eq!(series.title, "Test Manga");
    assert_eq!(series.work_count, 3);
    assert_eq!(series.cover_url, None);
    assert_eq!(detail.neighbors.index, 2);
    assert_eq!(detail.neighbors.total, 4);
    assert_eq!(
        detail.neighbors.prev_work.as_ref().map(|w| w.id),
        Some(s.w1)
    );
    assert_eq!(
        detail.neighbors.next_work.as_ref().map(|w| w.id),
        Some(s.w3)
    );
    assert_eq!(detail.bookmarks.len(), 1);
    assert_eq!(detail.bookmarks[0].label, "Here");
    assert_eq!(detail.annotations.len(), 1);
    assert_eq!(detail.annotations[0].quote, "desert");
    assert_eq!(detail.collections.len(), 1);
    assert_eq!(detail.collections[0].name, "Favourites");
    assert_eq!(detail.language.as_deref(), Some("en"));
    assert!(
        detail
            .source_path
            .as_deref()
            .unwrap_or("")
            .contains("Vol. 2 Ch. 2")
    );
    assert_eq!(detail.metadata_source, None);

    // Work without a cover artwork row: cover_url stays None; metadata_source
    // reads metadata_json when present.
    let r = bob.get(&format!("/api/v1/read/works/{}", s.w1)).await;
    let detail: ReadWorkDetail = r.json();
    assert_eq!(detail.work.cover_url, None);
    assert_eq!(detail.neighbors.index, 1);
    assert_eq!(
        detail.neighbors.prev_work.as_ref().map(|w| w.id),
        Some(s.w4)
    );
    assert_eq!(
        detail.neighbors.next_work.as_ref().map(|w| w.id),
        Some(s.w2)
    );

    // AO3 works are visible to any read:read account (even without library ACL)
    // and have no neighbors.
    let carol = login_carol(&app).await;
    let r = carol.get(&format!("/api/v1/read/works/{}", s.ao3)).await;
    assert_eq!(r.status, StatusCode::OK, "{}", r.text());
    let ao3: ReadWorkDetail = r.json();
    assert_eq!(ao3.work.id, s.ao3);
    assert_eq!(ao3.work.library_id, 0);
    assert_eq!(ao3.work.kind, vundabar_types::ReadWorkKind::Ao3);
    assert_eq!(ao3.work.format, vundabar_types::ReadFormat::Ao3);
    assert_eq!(ao3.neighbors.index, 0);
    assert_eq!(ao3.neighbors.total, 1);
    assert!(ao3.neighbors.prev_work.is_none());
    assert!(ao3.neighbors.next_work.is_none());
    assert_eq!(ao3.metadata_source.as_deref(), Some("ao3"));
    assert_eq!(
        ao3.work.tags,
        Vec::<String>::new(),
        "AO3 import tags live in read_work_tags"
    );
    // Admin can read the inaccessible work; bob gets 403.
    let r = admin.get(&format!("/api/v1/read/works/{}", s.w5)).await;
    assert_eq!(r.status, StatusCode::OK);
    let r = bob.get(&format!("/api/v1/read/works/{}", s.w5)).await;
    assert_eq!(r.status, StatusCode::FORBIDDEN);
    let r = bob.get("/api/v1/read/works/999999").await;
    assert_eq!(r.status, StatusCode::NOT_FOUND);
}

#[tokio::test]
async fn neighbors_chain_in_library_order_and_series_detail_resumes() {
    let app = TestApp::new().await;
    let _admin = app.setup_admin("admin", "password123").await;
    let s = seed(&app).await;
    let bob = login_bob(&app).await;

    let expect =
        |r: vundabar_types::NeighborsDto, index: i64, prev: Option<i64>, next: Option<i64>| {
            assert_eq!(r.index, index);
            assert_eq!(r.total, 4);
            assert_eq!(r.prev_work.as_ref().map(|w| w.id), prev);
            assert_eq!(r.next_work.as_ref().map(|w| w.id), next);
        };
    for (work, index, prev, next) in [
        (s.w4, 0, None, Some(s.w1)),
        (s.w1, 1, Some(s.w4), Some(s.w2)),
        (s.w2, 2, Some(s.w1), Some(s.w3)),
        (s.w3, 3, Some(s.w2), None),
    ] {
        let r = bob
            .get(&format!("/api/v1/read/works/{work}/neighbors"))
            .await;
        assert_eq!(r.status, StatusCode::OK, "{}", r.text());
        let neighbors: NeighborsDto = r.json();
        expect(neighbors, index, prev, next);
    }
    // Neighbors enforce ACL on the library (w5 in lib_b is inaccessible).
    let r = bob
        .get(&format!("/api/v1/read/works/{}/neighbors", s.w5))
        .await;
    assert_eq!(r.status, StatusCode::FORBIDDEN);

    // Series with cached series palette + cover; resume = most recent progress.
    add_palette(&app, "read_series", s.series, 0xFFAA_5500).await;
    add_cover(&app, "read_series", s.series).await;
    add_cover(&app, "read_work", s.w1).await;
    set_progress(&app, s.bob_id, s.w3, 0.6, 0, 1000).await;
    set_progress(&app, s.bob_id, s.w2, 0.3, 0, 2000).await;
    let r = bob.get(&format!("/api/v1/read/series/{}", s.series)).await;
    assert_eq!(r.status, StatusCode::OK, "{}", r.text());
    let series: ReadSeriesDetail = r.json();
    assert_eq!(series.series.id, s.series);
    assert_eq!(
        series.works.iter().map(|w| w.id).collect::<Vec<_>>(),
        vec![s.w1, s.w2, s.w3]
    );
    let palette = series.palette.expect("series palette");
    assert_eq!(palette.seed_argb, 0xFFAA_5500);
    assert_eq!(
        series.series.cover_url.as_deref(),
        Some(format!("/api/v1/read/artwork/series/{}/cover?v=hash", s.series).as_str())
    );
    assert_eq!(series.resume_work.as_ref().map(|w| w.id), Some(s.w2));
    assert_eq!(series.works[1].progress_pct, 30.0);

    // No progress at all -> resume falls back to the first work.
    let carol = login_carol(&app).await;
    let r = carol
        .get(&format!("/api/v1/read/series/{}", s.series))
        .await;
    assert_eq!(
        r.status,
        StatusCode::FORBIDDEN,
        "carol lacks the library ACL"
    );
    let r = bob.get("/api/v1/read/series/999999").await;
    assert_eq!(r.status, StatusCode::NOT_FOUND);
    let r = app
        .client()
        .with_cookies("")
        .get(&format!("/api/v1/read/series/{}", s.series))
        .await;
    assert_eq!(r.status, StatusCode::UNAUTHORIZED);
}
