//! Integration tests for W1-S3 space-scoped hybrid search:
//! `GET /api/v1/search?space=watch|read&q=...&limit=...`, including
//! `@<LibraryName>` / `!@<LibraryName>` scoping and Read-space `@AO3`.
//!
//! Catalog rows, tags, artwork-cache rows and `meta` counters are seeded
//! directly with SQL (no scanner dependency). The default fixture runs well
//! under the 64 MiB budget (`mode: "nucleo"`). The over-budget test builds a
//! state with the 8 MiB minimum budget and large overview strings so both
//! spaces fall back to SQLite FTS5 (`mode: "fts"`, `fallback: true`).
//! Shared seeding/request helpers live in `tests/search_api/support.rs`.

#![allow(clippy::unwrap_used, clippy::expect_used, reason = "test assertions")]

mod common;

#[path = "search_api/support.rs"]
mod support;

use axum::http::StatusCode;
use serde_json::{Value, json};
use support::*;

// ---------------------------------------------------------------------------
// Auth, validation and scopes
// ---------------------------------------------------------------------------

#[tokio::test]
async fn unauthenticated_rejected_and_input_validated() {
    let fx = Fixture::normal().await;

    let anon = fx.app.client();
    let r = anon.get("/api/v1/search?space=watch&q=frieren").await;
    assert_eq!(r.status, StatusCode::UNAUTHORIZED);
    assert_eq!(r.error_code().as_deref(), Some("unauthorized"));

    let r = fx.bob.get("/api/v1/search?space=music&q=frieren").await;
    assert_eq!(r.status, StatusCode::UNPROCESSABLE_ENTITY);
    assert_eq!(r.error_code().as_deref(), Some("validation_failed"));

    // Missing space defaults to watch; default budget fits -> nucleo mode.
    let r = fx.bob.get("/api/v1/search?q=frieren").await;
    assert_eq!(r.status, StatusCode::OK);
    let v = r.json_value();
    assert_eq!(v["space"], "watch");
    assert_eq!(v["mode"], "nucleo");
    assert_eq!(v["fallback"], false);
    assert!(v["warning"].is_null());

    // Scoped API keys: read:watch cannot query read; read:read cannot query watch.
    let watch_key = scoped_key(&fx.app, &fx.bob, &["read:watch"]).await;
    let r = watch_key.get("/api/v1/search?space=watch&q=frieren").await;
    assert_eq!(r.status, StatusCode::OK);
    assert!(
        !ids(&r.json_value()).contains(&20),
        "API key must still honour the account ACL"
    );
    let r = watch_key.get("/api/v1/search?space=read&q=frieren").await;
    assert_eq!(r.status, StatusCode::FORBIDDEN);
    assert_eq!(r.error_code().as_deref(), Some("forbidden"));

    let read_key = scoped_key(&fx.app, &fx.bob, &["read:read"]).await;
    let r = read_key.get("/api/v1/search?space=watch&q=frieren").await;
    assert_eq!(r.status, StatusCode::FORBIDDEN);
    let r = read_key.get("/api/v1/search?space=read&q=frieren").await;
    assert_eq!(r.status, StatusCode::OK);
    assert_eq!(r.json_value()["space"], "read");
}

#[tokio::test]
async fn empty_query_returns_no_results() {
    let fx = Fixture::normal().await;
    for q in ["", "   ", "!@fantasy"] {
        let v = search(&fx.bob, "watch", q).await;
        assert_empty(&v);
        assert_eq!(v["query"], q);
        assert_eq!(v["mode"], "nucleo");
        assert_eq!(v["fallback"], false);
        assert!(v["include_tags"].as_array().unwrap().is_empty());
    }
    assert_no_hits(&fx.bob, "watch", "??? @nonexistent").await;
    assert_no_hits(&fx.bob, "read", "").await;
}

// ---------------------------------------------------------------------------
// Fuzzy search, space isolation, ACL and AO3 visibility
// ---------------------------------------------------------------------------

#[tokio::test]
async fn watch_search_matches_title_subtitle_series_and_overview() {
    let fx = Fixture::normal().await;
    let v = search(&fx.bob, "watch", "frieren").await;
    assert_eq!(v["space"], "watch");
    assert_eq!(v["mode"], "nucleo");
    assert_eq!(v["fallback"], false);
    assert!(v["warning"].is_null());
    assert_hit_set(&v, &[1, 2, 10, 11, 12]);
    let order = ids(&v);
    assert_eq!(order[0], 1, "exact title ranks first: {order:?}");
    assert!(pos(&order, 10) < pos(&order, 11) && pos(&order, 10) < pos(&order, 12));
    assert!(
        pos(&order, 11) < pos(&order, 2) && pos(&order, 12) < pos(&order, 2),
        "subtitle before overview: {order:?}"
    );

    let film = hit(&v, 1);
    assert_eq!(film["kind"], "film");
    assert_eq!(film["route"], "/watch/item/1");
    assert_eq!(film["subtitle"], Value::Null);
    assert_eq!(film["year"], 2023);
    assert_eq!(film["palette_seed"], 123);
    assert_eq!(film["library_name"], "Watch A");
    let episode = hit(&v, 11);
    assert_eq!(episode["kind"], "episode");
    assert_eq!(episode["route"], "/watch/item/11");
    assert_eq!(episode["subtitle"], "Frieren Chronicles");
    let series = hit(&v, 10);
    assert_eq!(series["kind"], "series");
    assert_eq!(series["route"], "/watch/series/10");
    assert_eq!(series["subtitle"], Value::Null);
    assert_eq!(series["palette_seed"], 456);

    // Fuzzy subsequence: "frien" still finds "Frieren".
    let fuzzy = search(&fx.bob, "watch", "frien").await;
    assert_hit_set(&fuzzy, &[1, 2, 10, 11, 12]);
    assert_eq!(ids(&fuzzy)[0], 1);
    for h in v["results"].as_array().unwrap() {
        assert!(matches!(
            h["kind"].as_str(),
            Some("film" | "episode" | "series")
        ));
        assert!(h["route"].as_str().unwrap().starts_with("/watch/"));
    }
}

#[tokio::test]
async fn read_search_matches_title_author_series_and_overview() {
    let fx = Fixture::normal().await;
    let v = search(&fx.bob, "read", "frieren").await;
    assert_eq!(v["space"], "read");
    assert_eq!(v["mode"], "nucleo");
    assert_hit_set(&v, &[1, 2, 10, 40]);
    let order = ids(&v);
    assert_eq!(
        order.last(),
        Some(&2),
        "overview-only match ranks last: {order:?}"
    );
    for id in [1, 10, 40] {
        assert!(pos(&order, id) < pos(&order, 2));
    }

    let work = hit(&v, 1);
    assert_eq!(work["kind"], "manga");
    assert_eq!(work["route"], "/read/work/1");
    assert_eq!(work["subtitle"], "Kanehito Yamada");
    assert_eq!(work["library_name"], "Read A");
    assert_eq!(work["palette_seed"], 777);
    let series = hit(&v, 10);
    assert_eq!(series["kind"], "series");
    assert_eq!(series["route"], "/read/series/10");
    assert_eq!(series["subtitle"], Value::Null);
    let ao3 = hit(&v, 40);
    assert_eq!(ao3["kind"], "ao3");
    assert_eq!(ao3["route"], "/read/work/40");
    assert_eq!(ao3["subtitle"], "AO3 Author");
    assert_eq!(ao3["library_id"], 0);
    assert_eq!(ao3["library_name"], "AO3");
    assert_eq!(ao3["poster_url"], Value::Null);

    // Author column is searchable (subtitle field).
    let by_author = search(&fx.bob, "read", "yamada").await;
    assert_hit_set(&by_author, &[1]);
    assert_eq!(hit(&by_author, 1)["subtitle"], "Kanehito Yamada");

    let fuzzy = search(&fx.bob, "read", "frien").await;
    assert_hit_set(&fuzzy, &[1, 2, 10, 40]);
    for h in v["results"].as_array().unwrap() {
        let kind = h["kind"].as_str().unwrap();
        assert!(
            matches!(
                kind,
                "manga" | "comic" | "novel" | "book" | "ao3" | "series"
            ),
            "kind={kind}"
        );
        assert!(h["route"].as_str().unwrap().starts_with("/read/"));
    }
}

#[tokio::test]
async fn acl_hides_ungranted_libraries_from_members_and_admin_sees_all() {
    let fx = Fixture::normal().await;

    let bob_watch = search(&fx.bob, "watch", "frieren").await;
    assert_hit_set(&bob_watch, &[1, 2, 10, 11, 12]);
    for hidden in [20, 30, 31] {
        assert!(
            hit_opt(&bob_watch, hidden).is_none(),
            "leaked watch entry {hidden}"
        );
    }
    let admin_watch = search(&fx.admin, "watch", "frieren").await;
    assert_hit_set(&admin_watch, &[1, 2, 10, 11, 12, 20, 30, 31]);
    assert_eq!(ids(&admin_watch).last(), Some(&2));
    assert_eq!(hit(&admin_watch, 20)["library_name"], "Watch B");
    assert_eq!(hit(&admin_watch, 31)["subtitle"], "Frieren Hidden Series");

    assert_hits(&fx.bob, "watch", "@fantasy", &[1, 2, 11, 12]).await;
    assert_hits(&fx.admin, "watch", "@fantasy", &[1, 2, 11, 12, 20, 31]).await;

    let bob_read = search(&fx.bob, "read", "frieren").await;
    assert_hit_set(&bob_read, &[1, 2, 10, 40]);
    for hidden in [20, 21, 30] {
        assert!(
            hit_opt(&bob_read, hidden).is_none(),
            "leaked read entry {hidden}"
        );
    }
    let admin_read = search(&fx.admin, "read", "frieren").await;
    assert_hit_set(&admin_read, &[1, 2, 10, 20, 30, 40]);
    assert_eq!(hit(&admin_read, 20)["library_name"], "Read B");
    assert_eq!(hit(&admin_read, 30)["kind"], "series");

    assert_hits(&fx.bob, "read", "@fantasy", &[1, 2, 40]).await;
    assert_hits(&fx.admin, "read", "@fantasy", &[1, 2, 20, 21, 40]).await;
}

#[tokio::test]
async fn ao3_cached_works_are_visible_without_library_grants() {
    let fx = Fixture::normal().await;

    // carol has no grants: only AO3-cached read works are visible.
    let carol_read = search(&fx.carol, "read", "frieren").await;
    assert_hit_set(&carol_read, &[40]);
    let ao3 = hit(&carol_read, 40);
    assert_eq!(ao3["kind"], "ao3");
    assert_eq!(ao3["route"], "/read/work/40");
    assert_eq!(ao3["subtitle"], "AO3 Author");
    assert_eq!(ao3["library_id"], 0);
    assert_eq!(ao3["library_name"], "AO3");
    assert_eq!(ao3["poster_url"], Value::Null);

    assert_hits(&fx.carol, "read", "@fantasy", &[40]).await;
    assert_hits(&fx.carol, "read", "@\"slow burn\"", &[40]).await;
    assert_no_hits(&fx.carol, "watch", "frieren").await;
}

// ---------------------------------------------------------------------------
// Tags
// ---------------------------------------------------------------------------

#[tokio::test]
async fn tag_include_exclude_and_quoted_multi_word_tags() {
    let fx = Fixture::normal().await;
    let bob = &fx.bob;

    // Watch tag-only browse; series have no tag rows so @tag excludes them.
    assert_hits(bob, "watch", "@fantasy", &[1, 2, 11, 12]).await;
    assert_hits(bob, "watch", "@fantasy @adventure", &[1, 11]).await;
    assert_hits(bob, "watch", "@fantasy !@adventure", &[2, 12]).await;
    let upper = search(bob, "watch", "@FANTASY @fantasy").await;
    assert_hit_set(&upper, &[1, 2, 11, 12]);
    assert_eq!(upper["include_tags"], json!(["fantasy"]));

    // Quoted multi-word tag is an exact name, not a prefix/substring.
    assert_hits(bob, "watch", "@\"science fiction\"", &[3]).await;
    let multi = search(bob, "watch", "@\"science fiction\"").await;
    assert_eq!(hit(&multi, 3)["matched_tags"], json!(["science fiction"]));
    assert_no_hits(bob, "watch", "@science").await;
    assert_hits(bob, "watch", "@\"science fiction\" @space", &[3]).await;
    assert_hits(bob, "watch", "@fantasy !@\"slow burn\"", &[1, 2, 11, 12]).await;
    assert_hits(bob, "watch", "@\"slow burn\"", &[5]).await;
    // An unclosed quote consumes the rest of the query as the multi-word name.
    assert_hits(bob, "watch", "@\"science fiction", &[3]).await;
    assert_hits(bob, "watch", "@\"slow burn", &[5]).await;

    // Read: works only (read series have no tag rows).
    assert_hits(bob, "read", "@fantasy", &[1, 2, 40]).await;
    assert_hits(bob, "read", "@fantasy @adventure", &[1]).await;
    assert_hits(bob, "read", "@fantasy !@\"slow burn\"", &[1, 2]).await;
    assert_hits(bob, "read", "@\"slow burn\"", &[6, 40]).await;
    assert_hits(bob, "read", "@\"science fiction\"", &[3, 5]).await;
    assert_hits(bob, "read", "@harem", &[4]).await;
    assert_hits(bob, "read", "frieren !@\"slow burn", &[1, 2, 10]).await;

    let combined = search(bob, "watch", "@Fantasy !@\"slow burn\"").await;
    assert_eq!(combined["include_tags"], json!(["fantasy"]));
    assert_eq!(combined["exclude_tags"], json!(["slow burn"]));
    assert!(
        combined["results"]
            .as_array()
            .unwrap()
            .iter()
            .all(|h| h["matched_tags"] == json!(["fantasy"]))
    );
}

#[tokio::test]
async fn text_and_tag_filters_combine() {
    let fx = Fixture::normal().await;
    let bob = &fx.bob;

    assert_hits(bob, "watch", "frieren @fantasy", &[1, 2, 11, 12]).await;
    assert_hits(bob, "watch", "frieren @adventure", &[1, 11]).await;
    assert_hits(bob, "watch", "frieren @fantasy !@adventure", &[2, 12]).await;
    assert_no_hits(bob, "watch", "frieren @\"science fiction\"").await;
    assert_no_hits(bob, "watch", "@fantasy @\"science fiction\"").await;

    let combined = search(bob, "watch", "frieren @fantasy").await;
    assert_eq!(combined["include_tags"], json!(["fantasy"]));
    assert!(
        combined["results"]
            .as_array()
            .unwrap()
            .iter()
            .all(|h| h["matched_tags"] == json!(["fantasy"]))
    );

    assert_hits(bob, "read", "frieren @fantasy", &[1, 2, 40]).await;
    assert_hits(bob, "read", "frieren @adventure", &[1]).await;
    assert_hits(bob, "read", "frieren !@\"slow burn\"", &[1, 2, 10]).await;
    assert_hits(bob, "read", "frieren !@fantasy", &[10]).await;
}

#[tokio::test]
async fn tags_are_text_searchable_and_unicode_matches() {
    let fx = Fixture::normal().await;
    let bob = &fx.bob;

    // Tags participate in fuzzy text search.
    assert_hits(bob, "watch", "space", &[3]).await;

    // Unicode title and tag: case-insensitive matching, lowercased tag echo.
    let by_title = search(bob, "watch", "über").await;
    assert_hit_set(&by_title, &[6]);
    assert_eq!(hit(&by_title, 6)["title"], "Über den Sternen");
    let by_tag = search(bob, "watch", "@ÜBER").await;
    assert_hit_set(&by_tag, &[6]);
    assert_eq!(by_tag["include_tags"], json!(["über"]));
    assert_eq!(hit(&by_tag, 6)["matched_tags"], json!(["über"]));

    // `?`/`#` stay in the echoed text; matching uses alphanumeric tokens.
    let punct = search(bob, "watch", "Frieren?").await;
    assert_eq!(punct["query"], "Frieren?");
    assert_hit_set(&punct, &[1, 2, 10, 11, 12]);
    let cross = search(bob, "watch", "Frieren #elf").await;
    assert_eq!(cross["query"], "Frieren #elf");
    assert_hit_set(&cross, &[1, 12]);
}

// ---------------------------------------------------------------------------
// Artwork URLs, ordering and limits
// ---------------------------------------------------------------------------

#[tokio::test]
async fn poster_and_cover_urls_only_for_existing_artwork() {
    let fx = Fixture::normal().await;

    let watch = search(&fx.bob, "watch", "frieren").await;
    assert_eq!(poster(&watch, 1), Some("/api/v1/watch/artwork/1/poster"));
    assert_eq!(poster(&watch, 2), None);
    assert_eq!(
        poster(&watch, 10),
        Some("/api/v1/watch/artwork/series/10/poster")
    );
    // Episode 11 has no own poster -> item route falls back to the series poster;
    // episode 12 has its own poster.
    assert_eq!(poster(&watch, 11), Some("/api/v1/watch/artwork/11/poster"));
    assert_eq!(poster(&watch, 12), Some("/api/v1/watch/artwork/12/poster"));

    let read = search(&fx.bob, "read", "frieren").await;
    assert_eq!(poster(&read, 1), Some("/api/v1/read/artwork/1/cover"));
    assert_eq!(poster(&read, 2), None);
    assert_eq!(
        poster(&read, 10),
        Some("/api/v1/read/artwork/series/10/cover")
    );
    assert_eq!(poster(&read, 40), None);

    // Admin-only hidden entries have no artwork rows -> no URLs.
    let admin = search(&fx.admin, "watch", "frieren").await;
    for id in [20, 30, 31] {
        assert_eq!(poster(&admin, id), None);
    }
}

/// Every `poster_url` emitted by search must resolve to cached artwork bytes.
/// In particular a series hit must use the explicit `/artwork/series/{id}/…`
/// route (a collision item with the same numeric id exists) and an episode
/// without its own poster must use the item route, which falls back to the
/// series poster inside the artwork endpoint.
#[tokio::test]
async fn emitted_artwork_urls_resolve_to_cached_bytes() {
    let fx = Fixture::normal().await;
    let cache_root = fx.app.state.config.cache_dir.join("artwork");
    std::fs::create_dir_all(&cache_root).unwrap();
    let cached = cache_root.join("search-poster.png");
    std::fs::write(&cached, PNG_BYTES).unwrap();
    // An item and a work sharing id 10 with the series exercise the collision
    // that makes the ambiguous `/artwork/{series_id}/…` route unsafe.
    let collisions = format!(
        "INSERT INTO watch_items (id, library_id, kind, title, sort_title, added_at, updated_at) \
         VALUES (10, {}, 'film', 'Collision Film', 'collision film', {T0}, {T0});
         INSERT INTO read_works (id, library_id, kind, format, title, sort_title, author, fs_path, source, added_at, updated_at) \
         VALUES (10, {}, 'novel', 'txt', 'Collision Work', 'collision work', 'Collision Author', 'fixture-10.txt', 'local', {T0}, {T0});",
        fx.watch_a, fx.read_a
    );
    run_sql(&fx.app, collisions).await;
    let cache_path = cached.to_string_lossy().replace('\'', "''");
    run_media_sql(
        &fx.app,
        format!(
            "UPDATE artwork_cache SET cache_path = '{cache_path}', mime_type = 'image/png' WHERE space IN ('watch', 'read');"
        ),
    )
    .await;

    for (space, expected_hits, expected_urls) in [
        ("watch", vec![1, 2, 10, 11, 12], 4usize),
        ("read", vec![1, 2, 10, 40], 2usize),
    ] {
        let v = search(&fx.bob, space, "frieren").await;
        assert_hit_set(&v, &expected_hits);
        let mut checked = 0usize;
        for h in v["results"].as_array().unwrap() {
            let Some(url) = h["poster_url"].as_str() else {
                continue;
            };
            let r = fx.bob.get(url).await;
            assert_eq!(
                r.status,
                StatusCode::OK,
                "{space} poster {url} did not resolve"
            );
            assert_eq!(r.header("content-type").as_deref(), Some("image/png"));
            checked += 1;
        }
        assert_eq!(checked, expected_urls, "{space}: artwork URL count");
    }

    // The ambiguous collision URL resolves the film item first (no poster,
    // no series fallback) and would 404 if search had emitted it for series 10.
    let ambiguous = fx.bob.get("/api/v1/watch/artwork/10/poster").await;
    assert_eq!(ambiguous.status, StatusCode::NOT_FOUND);
    let watch = search(&fx.bob, "watch", "frieren").await;
    assert_eq!(
        poster(&watch, 10),
        Some("/api/v1/watch/artwork/series/10/poster")
    );
}

#[tokio::test]
async fn limit_clamps_and_truncates_after_relevance_sort() {
    let fx = Fixture::normal().await;

    let full = search(&fx.bob, "watch", "frieren").await;
    assert_eq!(full["total"], 5);
    let full_order = ids(&full);
    assert_eq!(full_order[0], 1);
    assert_eq!(full_order[4], 2);

    let two = search_limit(&fx.bob, "watch", "frieren", Some(2)).await;
    assert_eq!(two["total"], 2);
    assert_eq!(ids(&two), full_order[..2].to_vec());

    // limit=0 clamps up to 1; limit=100 clamps down to 50 (all 5 rows here).
    let zero = search_limit(&fx.bob, "watch", "frieren", Some(0)).await;
    assert_eq!(zero["total"], 1);
    assert_eq!(ids(&zero), vec![1]);
    let huge = search_limit(&fx.bob, "watch", "frieren", Some(100)).await;
    assert_eq!(huge["total"], 5);
    assert_eq!(id_set(&huge), id_set(&full));

    let read = search(&fx.bob, "read", "frieren").await;
    let read_order = ids(&read);
    assert_eq!(read_order.last(), Some(&2));
    let read_two = search_limit(&fx.bob, "read", "frieren", Some(2)).await;
    assert_eq!(read_two["total"], 2);
    assert_eq!(ids(&read_two), read_order[..2].to_vec());
}

#[tokio::test]
async fn index_rebuilds_when_search_rev_or_library_rev_changes() {
    let fx = Fixture::normal().await;

    assert_no_hits(&fx.admin, "watch", "zephyr").await;

    // Insert a row + tag without bumping counters: the cached index is kept.
    let insert = format!(
        "INSERT INTO watch_items (id, library_id, kind, title, sort_title, year, overview, added_at, updated_at)
         VALUES (50, {}, 'film', 'Zephyr Rising', 'zephyr rising', 2026, 'A storm over the sea.', {T0}, {T0});
         INSERT INTO watch_tags (name) VALUES ('Storm');
         INSERT INTO watch_item_tags (item_id, tag_id) SELECT 50, id FROM watch_tags WHERE name = 'Storm';",
        fx.watch_a
    );
    run_sql(&fx.app, insert).await;
    assert_no_hits(&fx.admin, "watch", "zephyr").await;

    // search_rev bump -> rebuild picks up the new row and its tag.
    bump(&fx.app, "search_rev").await;
    let after = search(&fx.admin, "watch", "zephyr").await;
    assert_hit_set(&after, &[50]);
    assert_eq!(hit(&after, 50)["route"], "/watch/item/50");
    assert_eq!(hit(&after, 50)["year"], 2026);
    assert_hits(&fx.admin, "watch", "@storm", &[50]).await;

    // library_rev bump also invalidates the cached index.
    let insert_two = format!(
        "INSERT INTO watch_items (id, library_id, kind, title, sort_title, year, added_at, updated_at)
         VALUES (51, {}, 'film', 'Zephyr Two', 'zephyr two', 2026, {T0}, {T0});",
        fx.watch_a
    );
    run_sql(&fx.app, insert_two).await;
    bump(&fx.app, "library_rev").await;
    assert_hits(&fx.admin, "watch", "zephyr", &[50, 51]).await;
}

#[tokio::test]
async fn over_budget_index_falls_back_to_fts_for_both_spaces() {
    let fx = budget_fixture().await;
    let bob = &fx.bob;

    // --- Watch: over budget -> FTS5 + warning/fallback ----------------------
    let watch = search(bob, "watch", "beacon").await;
    assert_eq!(watch["space"], "watch");
    assert_eq!(watch["mode"], "fts");
    assert_eq!(watch["fallback"], true);
    assert_eq!(watch["warning"], OVER_BUDGET_WARNING);
    assert_hit_set(&watch, &[100, 101, 10]);
    assert_eq!(
        ids(&watch),
        vec![100, 101, 10],
        "direct film, series-title episode, then series"
    );
    assert_eq!(hit(&watch, 100)["route"], "/watch/item/100");
    assert_eq!(hit(&watch, 101)["subtitle"], "Beacon Series");
    assert_eq!(hit(&watch, 10)["route"], "/watch/series/10");
    // Batched artwork lookup still applies in FTS mode (episode falls back).
    assert_eq!(
        poster(&watch, 100),
        Some("/api/v1/watch/artwork/100/poster")
    );
    assert_eq!(
        poster(&watch, 101),
        Some("/api/v1/watch/artwork/101/poster")
    );
    assert_eq!(
        poster(&watch, 10),
        Some("/api/v1/watch/artwork/series/10/poster")
    );

    let tagged = search(bob, "watch", "beacon @signal").await;
    assert_eq!(tagged["mode"], "fts");
    assert_eq!(tagged["fallback"], true);
    assert_hit_set(&tagged, &[100]);
    assert_eq!(hit(&tagged, 100)["matched_tags"], json!(["signal"]));
    assert_hits(bob, "watch", "beacon !@signal", &[101, 10]).await;
    assert_no_hits(bob, "watch", "beacon @\"science fiction\"").await;
    let browse = search(bob, "watch", "@signal").await;
    assert_eq!(browse["mode"], "fts");
    assert_hit_set(&browse, &[100]);
    // Unicode tag names are matched case-insensitively in FTS mode too.
    assert_hits(bob, "watch", "@über", &[100]).await;

    // --- Read: over budget -> FTS5, AO3 visible, ACL enforced ---------------
    let read = search(bob, "read", "beacon").await;
    assert_eq!(read["space"], "read");
    assert_eq!(read["mode"], "fts");
    assert_eq!(read["fallback"], true);
    assert_eq!(read["warning"], OVER_BUDGET_WARNING);
    assert_hit_set(&read, &[100, 40, 10]);
    assert_eq!(ids(&read).last(), Some(&10), "series hit ranks after works");
    assert_eq!(hit(&read, 100)["route"], "/read/work/100");
    assert_eq!(hit(&read, 100)["subtitle"], "Signal Scribe");
    assert_eq!(poster(&read, 100), Some("/api/v1/read/artwork/100/cover"));
    assert_eq!(hit(&read, 40)["kind"], "ao3");
    assert_eq!(hit(&read, 40)["library_id"], 0);
    assert_eq!(hit(&read, 40)["library_name"], "AO3");
    assert_eq!(poster(&read, 40), None);
    assert_eq!(
        poster(&read, 10),
        Some("/api/v1/read/artwork/series/10/cover")
    );

    // Author column is indexed by read_works_fts.
    assert_hits(bob, "read", "scribe", &[100]).await;
    let read_tagged = search(bob, "read", "beacon @signal").await;
    assert_hit_set(&read_tagged, &[100]);
    assert_eq!(hit(&read_tagged, 100)["matched_tags"], json!(["signal"]));
    assert_hits(bob, "read", "beacon !@signal", &[40, 10]).await;
    assert_hits(bob, "read", "@signal", &[100]).await;
    assert_hits(bob, "read", "@über", &[100]).await;

    // ACL in FTS mode: carol (no grants) sees only the AO3 work.
    let carol_read = search(&fx.carol, "read", "beacon").await;
    assert_eq!(carol_read["mode"], "fts");
    assert_hit_set(&carol_read, &[40]);
    assert_no_hits(&fx.carol, "watch", "beacon").await;

    // Empty query in FTS mode still returns no results and reports the mode.
    let empty = search(bob, "watch", "").await;
    assert_empty(&empty);
    assert_eq!(empty["mode"], "fts");
    assert_eq!(empty["fallback"], true);
    assert_eq!(empty["warning"], OVER_BUDGET_WARNING);

    // Robustness: when the FTS table is missing, the LIKE retry still serves
    // the same hits and tag filters (exercises the FTS-error fallback path).
    run_sql(&fx.app, "DROP TABLE watch_items_fts".to_owned()).await;
    let like_watch = search(bob, "watch", "beacon").await;
    assert_eq!(like_watch["mode"], "fts");
    assert_eq!(like_watch["fallback"], true);
    assert_hit_set(&like_watch, &[100, 101, 10]);
    assert_eq!(ids(&like_watch), vec![100, 101, 10]);
    assert_hits(bob, "watch", "beacon @signal", &[100]).await;
    assert_hits(bob, "watch", "beacon !@signal", &[101, 10]).await;
}

#[tokio::test]
async fn universal_search_merges_spaces_and_scopes_by_library_tags() {
    let fx = Fixture::normal().await;
    let bob = &fx.bob;

    // Free-text query across both spaces returns both Watch and Read hits.
    let all = search(bob, "all", "frieren").await;
    let spaces: std::collections::HashSet<&str> = all["results"]
        .as_array()
        .expect("results array")
        .iter()
        .filter_map(|h| h["space"].as_str())
        .collect();
    assert!(
        spaces.contains("watch"),
        "universal search includes Watch hits"
    );
    assert!(
        spaces.contains("read"),
        "universal search includes Read hits"
    );

    // @AO3 scopes universal search exclusively to Read AO3 works.
    let ao3_only = search(bob, "all", "@AO3").await;
    let ao3_hits = ao3_only["results"].as_array().expect("results array");
    assert!(!ao3_hits.is_empty());
    assert!(
        ao3_hits
            .iter()
            .all(|h| h["space"] == "read" && h["library_name"] == "AO3"),
        "@AO3 must only return AO3 works in universal search"
    );

    // Scoped API key with only read:read still works with space=all and returns only Read hits.
    let read_key = scoped_key(&fx.app, bob, &["read:read"]).await;
    let scoped = search(&read_key, "all", "frieren").await;
    let scoped_hits = scoped["results"].as_array().expect("results array");
    assert!(!scoped_hits.is_empty());
    assert!(scoped_hits.iter().all(|h| h["space"] == "read"));

    // Posters inserted into media.db:artwork_cache AFTER the Nucleo index was
    // built must appear immediately in Search without waiting for search_rev.
    let before = search(bob, "watch", "frieren").await;
    let target_id = ids(&before)
        .into_iter()
        .find(|&id| poster(&before, id).is_none());
    if let Some(item_id) = target_id {
        sqlx::query(
            "INSERT INTO artwork_cache (space, entry_kind, entry_id, kind, content_hash, mime_type, updated_at)
             VALUES ('watch', 'watch_item', ?1, 'poster', 'deadbeef', 'image/jpeg', 1)",
        )
        .bind(item_id)
        .execute(fx.app.state.db.media())
        .await
        .expect("insert artwork_cache");
        let after = search(bob, "watch", "frieren").await;
        assert_eq!(
            poster(&after, item_id),
            Some(format!("/api/v1/watch/artwork/{item_id}/poster").as_str()),
            "newly cached poster must appear immediately in search results"
        );
    }
}
