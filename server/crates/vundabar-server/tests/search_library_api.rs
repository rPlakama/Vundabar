//! Integration tests for `@<LibraryName>` / `!@<LibraryName>` search scoping and
//! Read-space `@AO3`: filters, library-only browse ordering, ACL isolation,
//! same-name content-tag conflicts, trim/lowercase/empty-name edge cases and
//! the over-budget FTS5 fallback.
//!
//! Fixtures and assertion helpers live in `tests/search_api/support.rs`.

#![allow(clippy::unwrap_used, clippy::expect_used, reason = "test assertions")]

mod common;

#[allow(
    dead_code,
    reason = "shared search test support; not every test binary uses every fixture helper"
)]
#[path = "search_api/support.rs"]
mod support;

use serde_json::json;
use support::*;

// ---------------------------------------------------------------------------
// Library-name filtering via `@<Library>` / `!@<Library>` and Read `@AO3`
// ---------------------------------------------------------------------------

/// Admin browse order for `@"Watch A"`: `sort_title` (articles stripped, then
/// lowercased) followed by entry id; `Über` sorts after ASCII titles.
const WATCH_A_BROWSE: [i64; 9] = [2, 1, 10, 4, 5, 3, 12, 11, 6];

#[tokio::test]
async fn library_name_filters_work_in_nucleo_and_fts_and_respect_acl() {
    let fx = Fixture::normal().await;
    let admin = &fx.admin;
    let bob = &fx.bob;

    // Watch: scoping with text, tag filters, exclusion and library-only browse.
    assert_hits(admin, "watch", "@\"Watch B\" frieren", &[20, 30, 31]).await;
    assert_hits(admin, "watch", "@\"Watch A\" @fantasy", &[1, 2, 11, 12]).await;
    assert_hits(admin, "watch", "!@\"Watch A\" frieren", &[20, 30, 31]).await;
    assert_hits(admin, "watch", "@\"Watch B\"", &[20, 30, 31]).await;
    let watch_a = search(admin, "watch", "@\"Watch A\"").await;
    assert_eq!(ids(&watch_a), WATCH_A_BROWSE);
    // Library directives are echoed in `include_tags` (like content tags) so
    // clients can render removable chips.
    assert_eq!(watch_a["include_tags"], json!(["watch a"]));
    assert_eq!(
        ids(&search(bob, "watch", "@\"Watch A\"").await),
        WATCH_A_BROWSE
    );
    // Browse honours `limit`; `total` counts the returned hits after truncation.
    let browse_limit = search_limit(admin, "watch", "@\"Watch A\"", Some(3)).await;
    assert_eq!(ids(&browse_limit), WATCH_A_BROWSE[..3].to_vec());
    assert_eq!(browse_limit["total"], 3);
    // Library browse plus a tag exclusion keeps untagged series and non-matching items.
    assert_hits(admin, "watch", "@\"Watch A\" !@fantasy", &[3, 4, 5, 6, 10]).await;
    // An unclosed quote consumes the rest of the query as the library name.
    assert_hits(admin, "watch", "@\"Watch B", &[20, 30, 31]).await;
    // Exact name only: `@Watch` is a content tag, not a prefix match for `Watch A`.
    assert_no_hits(admin, "watch", "@Watch").await;

    // ACL isolation: bob cannot scope to Watch B / Read B. The response echoes
    // the directive as an ordinary tag, identical to a nonexistent name.
    for q in [
        "@\"Watch B\"",
        "@\"Watch B\" frieren",
        "@\"No Such Library\"",
    ] {
        assert_empty(&search(bob, "watch", q).await);
    }
    assert_no_hits(bob, "read", "@\"Read B\"").await;

    // Read: library scope, `@AO3` union and exclusion, case-insensitive `@AO3`.
    assert_eq!(
        ids(&search(admin, "read", "@\"Read B\"").await),
        vec![20, 30, 21]
    );
    assert_hits(admin, "read", "@\"Read A\" frieren", &[1, 2, 10]).await;
    // Library include without `@AO3` hides AO3-cached works even when they carry the tag.
    assert_hits(admin, "read", "@\"Read A\" @fantasy", &[1, 2]).await;
    assert_hits(
        admin,
        "read",
        "@\"Read A\" @AO3",
        &[1, 2, 3, 4, 5, 6, 10, 40],
    )
    .await;
    assert_hits(admin, "read", "!@AO3 frieren", &[1, 2, 10, 20, 30]).await;
    assert_hits(bob, "read", "@AO3", &[40]).await;
    assert_hits(bob, "read", "@ao3 frieren", &[40]).await;
    assert_hits(bob, "read", "!@AO3 frieren", &[1, 2, 10]).await;
    // `@AO3` browse with a tag exclusion filters AO3 works by tag.
    assert_hits(admin, "read", "@AO3 !@fantasy", &[]).await;
    assert_hits(admin, "read", "@AO3 !@harem", &[40]).await;
    assert_hits(&fx.carol, "read", "@AO3", &[40]).await;

    // Over-budget FTS5 fallback: same scope, browse order and AO3 behavior.
    let fts_fx = budget_fixture().await;
    let fts_bob = &fts_fx.bob;
    let fts_watch = search(fts_bob, "watch", "@\"Watch A\" beacon").await;
    assert_eq!(fts_watch["mode"], "fts");
    assert_hit_set(&fts_watch, &[100, 101, 10]);
    let fts_browse = search(fts_bob, "watch", "@\"Watch A\"").await;
    assert_eq!(fts_browse["mode"], "fts");
    assert_eq!(
        ids(&fts_browse),
        vec![100, 10, 200, 201, 202, 203, 204, 101]
    );
    assert_hits(fts_bob, "watch", "beacon !@\"Watch A\"", &[]).await;
    assert_hits(
        fts_bob,
        "watch",
        "@\"Watch A\" !@signal",
        &[10, 101, 200, 201, 202, 203, 204],
    )
    .await;
    let fts_read = search(fts_bob, "read", "@\"Read A\"").await;
    assert_eq!(fts_read["mode"], "fts");
    assert_eq!(ids(&fts_read), vec![100, 10, 200, 201, 202, 203, 204]);
    let fts_union = search(fts_bob, "read", "@\"Read A\" @AO3").await;
    assert_eq!(fts_union["mode"], "fts");
    assert_eq!(ids(&fts_union), vec![40, 100, 10, 200, 201, 202, 203, 204]);
    let fts_ao3 = search(fts_bob, "read", "@AO3").await;
    assert_eq!(fts_ao3["mode"], "fts");
    assert_hit_set(&fts_ao3, &[40]);
    assert_hits(fts_bob, "read", "@AO3 @fantasy beacon", &[40]).await;
    assert_hits(fts_bob, "read", "@AO3 !@fantasy", &[]).await;
    assert_hits(fts_bob, "read", "@AO3 !@signal", &[40]).await;
    let fts_no_ao3 = search(fts_bob, "read", "!@AO3 beacon").await;
    assert_eq!(fts_no_ao3["mode"], "fts");
    assert_hit_set(&fts_no_ao3, &[100, 10]);
}

#[tokio::test]
async fn ao3_is_read_only_and_bare_markers_are_literal() {
    let fx = Fixture::normal().await;
    let admin = &fx.admin;
    let bob = &fx.bob;

    // `@AO3` is Read-only: in Watch it is a plain content tag (none exists), so
    // it matches nothing and `!@AO3` excludes nothing.
    let watch_ao3 = search(admin, "watch", "@AO3").await;
    assert_empty(&watch_ao3);
    assert_eq!(watch_ao3["include_tags"], json!(["ao3"]));
    assert_hits(
        admin,
        "watch",
        "frieren !@AO3",
        &[1, 2, 10, 11, 12, 20, 30, 31],
    )
    .await;
    // Read `@AO3` lowercases the directive (`@Ao3` -> `ao3`).
    assert_hits(admin, "read", "@Ao3", &[40]).await;

    // Bare `@`/`!@` and empty quoted names are empty directives: dropped from
    // tags and free text, so the rest of the query behaves normally.
    let marker = search(bob, "watch", "@ @fantasy").await;
    assert_hit_set(&marker, &[1, 2, 11, 12]);
    assert_eq!(marker["include_tags"], json!(["fantasy"]));
    let empty = search(admin, "watch", "@\"\" !@\"\" @").await;
    assert_empty(&empty);
    assert!(empty["include_tags"].as_array().unwrap().is_empty());
    assert!(empty["exclude_tags"].as_array().unwrap().is_empty());

    // Exclude-only (`!@Library` / `!@AO3`) returns nothing like `!@tag`, while
    // echoing the directive; with text it filters entries (library exclusion
    // keeps AO3-cached works in Read unless `!@AO3` is also present).
    let excl_lib = search(admin, "watch", "!@\"Watch A\"").await;
    assert_empty(&excl_lib);
    assert_eq!(excl_lib["exclude_tags"], json!(["watch a"]));
    let excl_ao3 = search(admin, "read", "!@AO3").await;
    assert_empty(&excl_ao3);
    assert_eq!(excl_ao3["exclude_tags"], json!(["ao3"]));
    assert_hits(admin, "watch", "frieren !@\"Watch A\"", &[20, 30, 31]).await;
    assert_hits(bob, "watch", "frieren !@\"Watch A\"", &[]).await;
    assert_hits(admin, "read", "frieren !@\"Read B\"", &[1, 2, 10, 40]).await;
    assert_hits(bob, "read", "frieren !@\"Read B\"", &[1, 2, 10, 40]).await;
}

#[tokio::test]
async fn accessible_library_name_wins_over_same_named_content_tag() {
    let fx = Fixture::normal().await;
    let admin = &fx.admin;
    // A content tag named like library `Watch A` on item 20 in `Watch B`, and a
    // Read tag `Read A` on work 20 in `Read B` (admin-only entries).
    run_sql(
        &fx.app,
        "INSERT INTO watch_tags (id, name) VALUES (100, 'Watch A');
         INSERT INTO watch_item_tags (item_id, tag_id) VALUES (20, 100);
         INSERT INTO read_tags (id, name) VALUES (100, 'Read A');
         INSERT INTO read_work_tags (work_id, tag_id) VALUES (20, 100);"
            .to_owned(),
    )
    .await;
    bump(&fx.app, "search_rev").await;

    // `@Watch A` resolves to the accessible library and ignores the content
    // tag: item 20 is not returned by the scope, `!@Watch A` does not exclude
    // it from a Watch B query, and library browse still returns every Watch A
    // entry even though none carries a `watch a` tag.
    assert_eq!(
        ids(&search(admin, "watch", "@\"Watch A\"").await),
        WATCH_A_BROWSE
    );
    assert_hits(admin, "watch", "@\"Watch B\"", &[20, 30, 31]).await;
    assert_hits(admin, "watch", "frieren !@\"Watch A\"", &[20, 30, 31]).await;
    assert_hits(admin, "watch", "@\"Watch B\" !@\"Watch A\"", &[20, 30, 31]).await;
    // Read: `@"Read A"` scopes to Read A only (AO3 works excluded); `@AO3` opts
    // back into AO3. `!@"Read A"` excludes the library rather than the `read a`
    // tag, so work 20 in Read B stays (and AO3 work 40 stays, `!@AO3` absent).
    assert_hits(admin, "read", "@\"Read A\"", &[1, 2, 3, 4, 5, 6, 10]).await;
    assert_hits(
        admin,
        "read",
        "@\"Read A\" @AO3",
        &[1, 2, 3, 4, 5, 6, 10, 40],
    )
    .await;
    assert_hits(admin, "read", "frieren !@\"Read A\"", &[20, 30, 40]).await;
}

#[tokio::test]
async fn inaccessible_library_name_is_a_content_tag_and_leaks_nothing() {
    let fx = Fixture::normal().await;
    // A content tag named like the hidden `Watch B` library exists in Watch A.
    run_sql(
        &fx.app,
        "INSERT INTO watch_tags (id, name) VALUES (101, 'Watch B');
         INSERT INTO watch_item_tags (item_id, tag_id) VALUES (1, 101);"
            .to_owned(),
    )
    .await;
    bump(&fx.app, "search_rev").await;

    // Bob gets the accessible tag match, exactly as he would if no library
    // were named `Watch B`; the hidden library's entries never appear.
    let bob_hidden = search(&fx.bob, "watch", "@\"Watch B\"").await;
    assert_hit_set(&bob_hidden, &[1]);
    assert_eq!(bob_hidden["include_tags"], json!(["watch b"]));
    let bob_missing = search(&fx.bob, "watch", "@\"No Such Library\"").await;
    assert_empty(&bob_missing);
    assert_eq!(bob_missing["include_tags"], json!(["no such library"]));
    // Admin, who can access Watch B, resolves the name as the library first:
    // only Watch B entries, not Watch A item 1 despite its tag.
    let admin_lib = search(&fx.admin, "watch", "@\"Watch B\"").await;
    assert_hit_set(&admin_lib, &[20, 30, 31]);
}

#[tokio::test]
async fn watch_library_named_ao3_is_an_ordinary_library() {
    let fx = Fixture::normal().await;
    // A Watch library literally named `AO3` is not the Read AO3-cached sentinel:
    // `@AO3` filters that library like any other `@<LibraryName>` directive.
    let lib = fx
        .app
        .insert_library("AO3", "watch", "films", "/tmp/vundabar-search/watch-ao3")
        .await;
    run_sql(
        &fx.app,
        format!(
            "INSERT INTO watch_items (id, library_id, kind, title, sort_title, year, added_at, updated_at) \
             VALUES (61, {lib}, 'film', 'Frieren Watch AO3', 'frieren watch ao3', 2026, {T0}, {T0});"
        ),
    )
    .await;
    bump(&fx.app, "search_rev").await;
    bump(&fx.app, "library_rev").await;

    assert_hits(&fx.admin, "watch", "@AO3", &[61]).await;
    assert_hits(
        &fx.admin,
        "watch",
        "frieren !@AO3",
        &[1, 2, 10, 11, 12, 20, 30, 31],
    )
    .await;
    // Bob has no grant to that library: `@AO3` stays a content tag for him and
    // Watch has no `ao3` tag, so nothing leaks.
    assert_no_hits(&fx.bob, "watch", "@AO3").await;
}

#[tokio::test]
async fn read_library_named_ao3_is_scoped_together_with_cached_works() {
    let fx = Fixture::normal().await;
    let ao3_lib = fx
        .app
        .insert_library("AO3", "read", "novels", "/tmp/vundabar-search/read-ao3")
        .await;
    run_sql(
        &fx.app,
        format!(
            "INSERT INTO read_works (id, library_id, kind, format, title, sort_title, author, year, overview, fs_path, source, added_at, updated_at) \
             VALUES (41, {ao3_lib}, 'novel', 'txt', 'Local AO3 Archive', 'local ao3 archive', 'Archive Author', 2024, 'Cached locally.', 'fixture-41.txt', 'local', {T0}, {T0});"
        ),
    )
    .await;
    bump(&fx.app, "search_rev").await;
    bump(&fx.app, "library_rev").await;

    // Admin (all libraries): `@AO3` covers cached work 40 + library work 41;
    // `!@AO3` excludes both.
    assert_hits(&fx.admin, "read", "@AO3", &[40, 41]).await;
    assert_hits(&fx.admin, "read", "@\"AO3\" ao3", &[40, 41]).await;
    assert_hits(&fx.admin, "read", "!@AO3 ao3", &[]).await;
    // Bob has no grant to the `AO3` library: only the cached AO3 work is visible.
    assert_hits(&fx.bob, "read", "@AO3", &[40]).await;
    assert_hits(&fx.bob, "read", "!@AO3 ao3", &[]).await;
}

#[tokio::test]
async fn library_names_match_after_trim_and_lowercase_and_empty_names_are_ignored() {
    let fx = Fixture::normal().await;
    let padded = fx
        .app
        .insert_library(
            "  Padded  ",
            "watch",
            "films",
            "/tmp/vundabar-search/padded",
        )
        .await;
    fx.app
        .insert_library("", "watch", "films", "/tmp/vundabar-search/empty-name")
        .await;
    run_sql(
        &fx.app,
        format!(
            "INSERT INTO watch_items (id, library_id, kind, title, sort_title, year, added_at, updated_at) \
             VALUES (60, {padded}, 'film', 'Padded Film', 'padded film', 2026, {T0}, {T0});"
        ),
    )
    .await;
    bump(&fx.app, "search_rev").await;
    bump(&fx.app, "library_rev").await;

    // Library names are trimmed and lowercased on both sides (`  Padded  `).
    assert_hits(&fx.admin, "watch", "@padded", &[60]).await;
    assert_hits(&fx.admin, "watch", "@\"  PADDED  \"", &[60]).await;
    // Empty quoted directives are dropped mid-query; the rest still matches.
    let v = search(&fx.admin, "watch", "@padded @\"\"").await;
    assert_hit_set(&v, &[60]);
    assert_eq!(v["include_tags"], json!(["padded"]));
    // A bare `@` never selects the empty-named library.
    assert_no_hits(&fx.admin, "watch", "@").await;
}
