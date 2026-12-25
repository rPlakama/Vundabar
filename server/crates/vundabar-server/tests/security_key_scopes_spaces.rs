//! W5-C1 security & privacy regression suite — space-scoped API-key write rules.
//!
//! A key with `read:watch` + `read:read` can read both spaces but every Watch /
//! Read / AO3 / translation / collection mutation fails with `403 forbidden` +
//! `required_scope: "write:progress"` and leaves state untouched. A
//! `write:progress`-only key can mutate scope-free user state (collections,
//! translation prefs, AO3 handoff) but cannot read either catalog, and
//! ACL-bearing mutations still demand the space read scope.
//!
//! The combined `read:watch` + `read:read` + `write:progress` writer key is
//! covered in `security_key_writer.rs`. CSRF behaviour for the same routes (cookie sessions) is in
//! `security_csrf_spaces.rs`; core search/collection scope matrix in
//! `security_api_keys.rs`.

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    reason = "integration tests use unwrap/expect for readable assertions"
)]

#[path = "security_support.rs"]
mod security_support;

use axum::http::StatusCode;
use security_support::common::{TestApp, TestClient};
use security_support::*;
use serde_json::{Value, json};

struct SpaceFixture {
    bob: TestClient,
    bob_id: i64,
    watch_item: i64,
    read_work: i64,
}

/// Admin + member bob granted one Watch library and one Read library, both
/// scanned from fixtures, plus the target item/work ids.
async fn seed_spaces(app: &TestApp) -> SpaceFixture {
    let _admin = app.setup_admin("admin", "password123").await;
    let bob_id = app.insert_account("bob", "bobpassword1", "member").await;
    let bob = app.login("bob", "bobpassword1").await;
    let watch_lib = app
        .insert_library("Scope Watch", "watch", "films", &watch_library_root())
        .await;
    let read_lib = app
        .insert_library("Scope Read", "read", "manga", &read_manga_root())
        .await;
    app.grant_access(bob_id, watch_lib).await;
    app.grant_access(bob_id, read_lib).await;
    scan_library(app, watch_lib).await;
    scan_library(app, read_lib).await;
    let watch_item = watch_item_for_media(app, watch_lib, "Test Film")
        .await
        .expect("watch fixture film");
    let read_work = read_work_for(app, read_lib, "Vol. 1 Ch. 1.cbz")
        .await
        .expect("read fixture CBZ");
    SpaceFixture {
        bob,
        bob_id,
        watch_item,
        read_work,
    }
}

async fn count1(app: &TestApp, sql: &str, a: i64) -> i64 {
    sqlx::query_scalar(sqlx::AssertSqlSafe(sql.to_owned()))
        .bind(a)
        .fetch_one(app.state.db.library())
        .await
        .unwrap_or_else(|err| panic!("count `{sql}`: {err}"))
}

async fn count2(app: &TestApp, sql: &str, a: i64, b: i64) -> i64 {
    sqlx::query_scalar(sqlx::AssertSqlSafe(sql.to_owned()))
        .bind(a)
        .bind(b)
        .fetch_one(app.state.db.library())
        .await
        .unwrap_or_else(|err| panic!("count `{sql}`: {err}"))
}

/// A read-only key (`read:watch`+`read:read`) cannot mutate any user state;
/// a `write:progress`-only key can mutate but cannot read either catalog.
#[tokio::test]
async fn read_only_keys_cannot_mutate_and_write_keys_cannot_read() {
    let app = TestApp::new().await;
    let fx = seed_spaces(&app).await;
    let bob = &fx.bob;
    let item = fx.watch_item;
    let work = fx.read_work;

    let (_, ro_token) = create_api_key(bob, "bob-read-only", &["read:watch", "read:read"]).await;
    let ro = app.client().with_bearer(&ro_token);
    let (_, wp_token) = create_api_key(bob, "bob-write-only", &["write:progress"]).await;
    let wp = app.client().with_bearer(&wp_token);

    // --- Read-only key: reads work in both spaces. ---
    for path in [
        "/api/v1/watch/home",
        "/api/v1/watch/libraries",
        &format!("/api/v1/watch/items/{item}"),
        "/api/v1/read/home",
        "/api/v1/read/libraries",
        &format!("/api/v1/read/works/{work}"),
    ] {
        let response = ro.get(path).await;
        assert_eq!(
            response.status,
            StatusCode::OK,
            "read-only key GET {path}: {} {}",
            response.status,
            response.text().chars().take(160).collect::<String>()
        );
    }

    let bookmarks_before = count2(
        &app,
        "SELECT count(*) FROM read_bookmarks WHERE account_id = ?1 AND work_id = ?2",
        fx.bob_id,
        work,
    )
    .await;
    let annotations_before = count2(
        &app,
        "SELECT count(*) FROM read_annotations WHERE account_id = ?1 AND work_id = ?2",
        fx.bob_id,
        work,
    )
    .await;
    let collections_before = count1(
        &app,
        "SELECT count(*) FROM collections WHERE account_id = ?1",
        fx.bob_id,
    )
    .await;
    let ao3_before = count1(
        &app,
        "SELECT count(*) FROM ao3_sessions WHERE account_id = ?1",
        fx.bob_id,
    )
    .await;

    // Seed one bookmark + annotation + collection + AO3 session through the
    // valid cookie session so owner-scoped PATCH/DELETE verbs can be attempted
    // with the read-only key too.
    let bookmark: Value = bob
        .post(
            &format!("/api/v1/read/works/{work}/bookmarks"),
            Some(json!({"chapter_idx": 0, "label": "owner-mark"})),
        )
        .await
        .json();
    let bookmark_id = bookmark["id"].as_i64().expect("bookmark id");
    let annotation: Value = bob
        .post(
            &format!("/api/v1/read/works/{work}/annotations"),
            Some(json!({
                "chapter_idx": 0,
                "start_block": 0,
                "start_char": 0,
                "end_block": 0,
                "end_char": 5,
                "quote": "owner quote",
                "note": "owner-note",
            })),
        )
        .await
        .json();
    let annotation_id = annotation["id"].as_i64().expect("annotation id");
    let collection_id = create_collection(bob, "watch", "owner-collection").await;
    let handoff = bob
        .post(
            "/api/v1/read/ao3/session/handoff",
            Some(json!({"cookies": [{"name": "_otwarchive_session", "value": "owner-cookie"}]})),
        )
        .await;
    assert_eq!(
        handoff.status,
        StatusCode::OK,
        "seed AO3 session: {}",
        handoff.text()
    );
    let prefs_seed = bob
        .put(
            "/api/v1/read/translations/prefs",
            Some(json!({"target_language": "fr"})),
        )
        .await;
    assert_eq!(
        prefs_seed.status,
        StatusCode::OK,
        "seed prefs: {}",
        prefs_seed.text()
    );

    // --- Every mutation with the read-only key: 403 + write:progress. ---
    let mutations: Vec<(&str, &str, String, Option<Value>)> = vec![
        (
            "watch progress",
            "POST",
            format!("/api/v1/watch/items/{item}/progress"),
            Some(json!({"position_ms": 1000, "duration_ms": 5000})),
        ),
        (
            "watch played",
            "POST",
            format!("/api/v1/watch/items/{item}/played"),
            Some(json!({"watched": true})),
        ),
        (
            "watch favorite",
            "POST",
            format!("/api/v1/watch/items/{item}/favorite"),
            Some(json!({"favorite": true})),
        ),
        (
            "read progress",
            "POST",
            format!("/api/v1/read/works/{work}/progress"),
            Some(json!({"chapter_idx": 1, "pct": 0.5})),
        ),
        (
            "read like",
            "POST",
            format!("/api/v1/read/works/{work}/like"),
            Some(json!({"liked": true})),
        ),
        (
            "bookmark create",
            "POST",
            format!("/api/v1/read/works/{work}/bookmarks"),
            Some(json!({"chapter_idx": 0, "label": "ro-mark"})),
        ),
        (
            "bookmark delete",
            "DELETE",
            format!("/api/v1/read/bookmarks/{bookmark_id}"),
            None,
        ),
        (
            "annotation create",
            "POST",
            format!("/api/v1/read/works/{work}/annotations"),
            Some(json!({
                "chapter_idx": 0,
                "start_block": 0,
                "start_char": 0,
                "end_block": 0,
                "end_char": 5,
                "quote": "ro quote",
            })),
        ),
        (
            "annotation update",
            "PATCH",
            format!("/api/v1/read/annotations/{annotation_id}"),
            Some(json!({"note": "ro-note"})),
        ),
        (
            "annotation delete",
            "DELETE",
            format!("/api/v1/read/annotations/{annotation_id}"),
            None,
        ),
        (
            "collection create",
            "POST",
            "/api/v1/collections".to_owned(),
            Some(json!({"space": "watch", "name": "ro-collection"})),
        ),
        (
            "collection delete",
            "DELETE",
            format!("/api/v1/collections/{collection_id}"),
            None,
        ),
        (
            "translation prefs update",
            "PUT",
            "/api/v1/read/translations/prefs".to_owned(),
            Some(json!({"target_language": "de"})),
        ),
        (
            "translation job create",
            "POST",
            "/api/v1/read/translations/jobs".to_owned(),
            Some(
                json!({"work_id": work, "chapter_idx": 0, "target_language": "de", "provider": "openai"}),
            ),
        ),
        (
            "AO3 handoff",
            "POST",
            "/api/v1/read/ao3/session/handoff".to_owned(),
            Some(json!({"cookies": [{"name": "_otwarchive_session", "value": "ro-cookie"}]})),
        ),
        (
            "AO3 logout",
            "DELETE",
            "/api/v1/read/ao3/session".to_owned(),
            None,
        ),
        (
            "API key create",
            "POST",
            "/api/v1/auth/api-keys".to_owned(),
            Some(json!({"name": "ro-escalate", "scopes": ["admin"]})),
        ),
    ];
    for (label, method, path, body) in &mutations {
        let response = send(&ro, method, path, body.clone()).await;
        let value = assert_error_envelope(
            &response,
            StatusCode::FORBIDDEN,
            "forbidden",
            &format!("read-only key -> {label}"),
        );
        if *label != "API key create" {
            assert_eq!(
                value
                    .pointer("/error/details/required_scope")
                    .and_then(Value::as_str),
                Some("write:progress"),
                "read-only key -> {label}: 403 must name the missing write:progress scope"
            );
        }
    }

    // State unchanged by every rejected mutation.
    assert_eq!(
        count2(
            &app,
            "SELECT count(*) FROM watch_progress WHERE account_id = ?1 AND item_id = ?2",
            fx.bob_id,
            item
        )
        .await,
        0,
        "read-only key must not write watch progress"
    );
    assert_eq!(
        count2(
            &app,
            "SELECT count(*) FROM read_progress WHERE account_id = ?1 AND work_id = ?2",
            fx.bob_id,
            work
        )
        .await,
        0,
        "read-only key must not write read progress"
    );
    assert_eq!(
        count2(&app, "SELECT count(*) FROM likes WHERE account_id = ?1 AND space = 'watch' AND entry_id = ?2", fx.bob_id, item).await,
        0
    );
    assert_eq!(
        count2(
            &app,
            "SELECT count(*) FROM likes WHERE account_id = ?1 AND space = 'read' AND entry_id = ?2",
            fx.bob_id,
            work
        )
        .await,
        0
    );
    assert_eq!(
        count2(
            &app,
            "SELECT count(*) FROM read_bookmarks WHERE account_id = ?1 AND work_id = ?2",
            fx.bob_id,
            work
        )
        .await,
        bookmarks_before + 1
    );
    assert_eq!(
        count2(
            &app,
            "SELECT count(*) FROM read_annotations WHERE account_id = ?1 AND work_id = ?2",
            fx.bob_id,
            work
        )
        .await,
        annotations_before + 1
    );
    let note: String = sqlx::query_scalar("SELECT note FROM read_annotations WHERE id = ?1")
        .bind(annotation_id)
        .fetch_one(app.state.db.library())
        .await
        .expect("annotation note");
    assert_eq!(
        note, "owner-note",
        "read-only key must not edit annotations"
    );
    assert_eq!(
        count1(
            &app,
            "SELECT count(*) FROM collections WHERE account_id = ?1",
            fx.bob_id
        )
        .await,
        collections_before + 1
    );
    let prefs: Value = bob.get("/api/v1/read/translations/prefs").await.json();
    assert_eq!(
        prefs["target_language"], "fr",
        "read-only key must not change translation prefs"
    );
    assert_eq!(
        count1(
            &app,
            "SELECT count(*) FROM ao3_sessions WHERE account_id = ?1",
            fx.bob_id
        )
        .await,
        ao3_before + 1,
        "read-only key must not replace or clear the AO3 session"
    );
    assert_eq!(
        count1(
            &app,
            "SELECT count(*) FROM translation_jobs WHERE account_id = ?1",
            fx.bob_id
        )
        .await,
        0
    );
    assert_eq!(
        count1(
            &app,
            "SELECT count(*) FROM api_keys WHERE account_id = ?1",
            fx.bob_id
        )
        .await,
        2,
        "read-only key must not mint keys"
    );

    // --- write:progress-only key: no catalog reads. ---
    for (label, path, required) in [
        ("watch home", "/api/v1/watch/home", "read:watch"),
        ("watch libraries", "/api/v1/watch/libraries", "read:watch"),
        ("watch item", "/api/v1/watch/items/1", "read:watch"),
        ("read home", "/api/v1/read/home", "read:read"),
        ("read libraries", "/api/v1/read/libraries", "read:read"),
        ("read work", "/api/v1/read/works/1", "read:read"),
        (
            "watch search",
            "/api/v1/search?space=watch&q=x",
            "read:watch",
        ),
        ("read search", "/api/v1/search?space=read&q=x", "read:read"),
        (
            "watch artwork",
            "/api/v1/watch/artwork/1/poster",
            "read:watch",
        ),
        ("read artwork", "/api/v1/read/artwork/1/cover", "read:read"),
    ] {
        let response = wp.get(path).await;
        let value = assert_error_envelope(
            &response,
            StatusCode::FORBIDDEN,
            "forbidden",
            &format!("write-only key -> {label}"),
        );
        assert_eq!(
            value
                .pointer("/error/details/required_scope")
                .and_then(Value::as_str),
            Some(required),
            "write-only key -> {label}: expected missing {required}"
        );
    }

    // Write-only key can mutate user state that does not resolve a catalog
    // entry: shared collections, translation prefs and AO3 session handoff.
    let wp_collection = wp
        .post(
            "/api/v1/collections",
            Some(json!({"space": "watch", "name": "write-only-collection"})),
        )
        .await;
    assert_eq!(
        wp_collection.status,
        StatusCode::OK,
        "write:progress key may create a collection: {} {}",
        wp_collection.status,
        wp_collection.text()
    );
    let wp_prefs = wp
        .put(
            "/api/v1/read/translations/prefs",
            Some(json!({"target_language": "es"})),
        )
        .await;
    assert_eq!(
        wp_prefs.status,
        StatusCode::OK,
        "write:progress key may update translation prefs: {} {}",
        wp_prefs.status,
        wp_prefs.text()
    );
    assert_eq!(wp_prefs.json_value()["target_language"], "es");
    let wp_handoff = wp
        .post(
            "/api/v1/read/ao3/session/handoff",
            Some(
                json!({"cookies": [{"name": "_otwarchive_session", "value": "write-only-cookie"}]}),
            ),
        )
        .await;
    assert_eq!(
        wp_handoff.status,
        StatusCode::OK,
        "write:progress key may hand off an AO3 session: {} {}",
        wp_handoff.status,
        wp_handoff.text()
    );

    // Space user-state mutations resolve the item/work through the ACL helper,
    // which also requires the space read scope. A write-only key is therefore
    // denied at the read-scope gate (least privilege: it cannot read catalog
    // entries) and no user state changes.
    let space_mutations: Vec<(&str, String, Value, &str)> = vec![
        (
            "watch progress",
            format!("/api/v1/watch/items/{item}/progress"),
            json!({"position_ms": 12_345, "duration_ms": 60_000}),
            "read:watch",
        ),
        (
            "watch played",
            format!("/api/v1/watch/items/{item}/played"),
            json!({"watched": true}),
            "read:watch",
        ),
        (
            "watch favorite",
            format!("/api/v1/watch/items/{item}/favorite"),
            json!({"favorite": true}),
            "read:watch",
        ),
        (
            "read progress",
            format!("/api/v1/read/works/{work}/progress"),
            json!({"chapter_idx": 1, "pct": 0.5}),
            "read:read",
        ),
        (
            "read like",
            format!("/api/v1/read/works/{work}/like"),
            json!({"liked": true}),
            "read:read",
        ),
        (
            "bookmark create",
            format!("/api/v1/read/works/{work}/bookmarks"),
            json!({"chapter_idx": 0, "label": "write-only-mark"}),
            "read:read",
        ),
        (
            "annotation create",
            format!("/api/v1/read/works/{work}/annotations"),
            json!({
                "chapter_idx": 0,
                "start_block": 0,
                "start_char": 0,
                "end_block": 0,
                "end_char": 5,
                "quote": "write-only quote",
            }),
            "read:read",
        ),
    ];
    for (label, path, body, required) in &space_mutations {
        let response = wp.post(path, Some(body.clone())).await;
        let value = assert_error_envelope(
            &response,
            StatusCode::FORBIDDEN,
            "forbidden",
            &format!("write-only key -> {label}"),
        );
        assert_eq!(
            value
                .pointer("/error/details/required_scope")
                .and_then(Value::as_str),
            Some(*required),
            "write-only key -> {label}: ACL-bearing mutation must demand the space read scope"
        );
    }
    assert_eq!(
        count2(
            &app,
            "SELECT count(*) FROM watch_progress WHERE account_id = ?1 AND item_id = ?2",
            fx.bob_id,
            item
        )
        .await,
        0,
        "write-only key must not write watch progress without the read scope"
    );
    assert_eq!(
        count2(
            &app,
            "SELECT count(*) FROM read_progress WHERE account_id = ?1 AND work_id = ?2",
            fx.bob_id,
            work
        )
        .await,
        0
    );
    assert_eq!(
        count2(
            &app,
            "SELECT count(*) FROM likes WHERE account_id = ?1 AND space = 'watch' AND entry_id = ?2",
            fx.bob_id,
            item
        )
        .await,
        0
    );
    assert_eq!(
        count2(
            &app,
            "SELECT count(*) FROM read_bookmarks WHERE account_id = ?1 AND work_id = ?2",
            fx.bob_id,
            work
        )
        .await,
        bookmarks_before + 1
    );
    assert_eq!(
        count2(
            &app,
            "SELECT count(*) FROM read_annotations WHERE account_id = ?1 AND work_id = ?2",
            fx.bob_id,
            work
        )
        .await,
        annotations_before + 1
    );

    app.shutdown().await;
}
