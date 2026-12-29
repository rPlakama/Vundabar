//! Integration tests for Read user state: content-anchored progress, likes,
//!
//! history/continue lists, bookmarks and annotations (ownership, validation,
//! CSRF and ACL enforcement).

#![allow(clippy::unwrap_used, clippy::expect_used, reason = "test assertions")]

mod common;
mod read_support;

use axum::http::StatusCode;
use common::TestApp;
use read_support::*;
use serde_json::json;
use vundabar_types::{AnnotationDto, BookmarkDto, ReadListDto, ReadProgressDto, ReadWorkDetail};

#[tokio::test]
async fn progress_upsert_keeps_missing_fields_and_clamps_pct() {
    let app = TestApp::new().await;
    let admin = app.setup_admin("admin", "password123").await;
    let s = seed(&app).await;
    let bob = login_bob(&app).await;

    let r = bob
        .post(
            &format!("/api/v1/read/works/{}/progress", s.w1),
            Some(json!({"chapter_idx": 2, "block_idx": 5, "char_offset": 10, "pct": 0.25, "page_idx": 1})),
        )
        .await;
    assert_eq!(r.status, StatusCode::OK, "{}", r.text());
    let p: ReadProgressDto = r.json();
    assert_eq!(p.work_id, s.w1);
    assert_eq!(p.chapter_idx, 2);
    assert_eq!(p.block_idx, 5);
    assert_eq!(p.char_offset, 10);
    assert_eq!(p.pct, 0.25);
    assert_eq!(p.page_idx, 1);

    // Only pct: other fields keep their previous values; pct clamps to 1.0.
    let r = bob
        .post(
            &format!("/api/v1/read/works/{}/progress", s.w1),
            Some(json!({"pct": 1.5})),
        )
        .await;
    assert_eq!(r.status, StatusCode::OK, "{}", r.text());
    let p: ReadProgressDto = r.json();
    assert_eq!(p.pct, 1.0);
    assert_eq!(p.chapter_idx, 2);
    assert_eq!(p.block_idx, 5);
    assert_eq!(p.page_idx, 1);

    // Negative pct clamps to 0.0; negative indices clamp to 0.
    let r = bob
        .post(
            &format!("/api/v1/read/works/{}/progress", s.w1),
            Some(json!({"pct": -0.3, "chapter_idx": -4})),
        )
        .await;
    let p: ReadProgressDto = r.json();
    assert_eq!(p.pct, 0.0);
    assert_eq!(p.chapter_idx, 0);

    // Detail reflects the stored progress.
    let r = bob.get(&format!("/api/v1/read/works/{}", s.w1)).await;
    let detail: ReadWorkDetail = r.json();
    assert_eq!(detail.work.progress_pct, 0.0);
    assert!(detail.work.progress.is_some());

    // Non-finite / wrong-typed pct is a typed validation error.
    let r = bob
        .post(
            &format!("/api/v1/read/works/{}/progress", s.w1),
            Some(json!({"pct": "abc"})),
        )
        .await;
    assert_eq!(r.status, StatusCode::UNPROCESSABLE_ENTITY);
    assert_eq!(r.error_code().as_deref(), Some("validation_failed"));

    // CSRF is required for cookie sessions.
    let r = bob
        .without_csrf()
        .post(
            &format!("/api/v1/read/works/{}/progress", s.w1),
            Some(json!({"pct": 0.5})),
        )
        .await;
    assert_eq!(r.status, StatusCode::UNAUTHORIZED);
    assert_eq!(r.error_code().as_deref(), Some("invalid_csrf"));

    // ACL: bob cannot write progress for an inaccessible work; admin can.
    let r = bob
        .post(
            &format!("/api/v1/read/works/{}/progress", s.w5),
            Some(json!({"pct": 0.5})),
        )
        .await;
    assert_eq!(r.status, StatusCode::FORBIDDEN);
    let r = admin
        .post(
            &format!("/api/v1/read/works/{}/progress", s.w5),
            Some(json!({"pct": 0.5})),
        )
        .await;
    assert_eq!(r.status, StatusCode::OK, "{}", r.text());

    // Anonymous / missing work.
    let r = app
        .client()
        .post(
            &format!("/api/v1/read/works/{}/progress", s.w1),
            Some(json!({"pct": 0.5})),
        )
        .await;
    assert_eq!(r.status, StatusCode::UNAUTHORIZED);
    let r = bob
        .post(
            "/api/v1/read/works/99999/progress",
            Some(json!({"pct": 0.5})),
        )
        .await;
    assert_eq!(r.status, StatusCode::NOT_FOUND);

    // DELETE /api/v1/read/works/{id}/progress clears progress and enforces ACL.
    let r = bob
        .delete(&format!("/api/v1/read/works/{}/progress", s.w5))
        .await;
    assert_eq!(r.status, StatusCode::FORBIDDEN);
    let r = bob
        .delete(&format!("/api/v1/read/works/{}/progress", s.w1))
        .await;
    assert_eq!(r.status, StatusCode::OK, "{}", r.text());
    let history: ReadListDto = bob.get("/api/v1/read/history").await.json();
    assert!(
        history.works.iter().all(|w| w.id != s.w1),
        "deleted progress must be cleared from history"
    );
}

#[tokio::test]
async fn likes_toggle_and_lists_history_continue_respect_acl_and_cursor() {
    let app = TestApp::new().await;
    let _admin = app.setup_admin("admin", "password123").await;
    let s = seed(&app).await;
    set_progress(&app, s.bob_id, s.w1, 0.4, 0, 500).await;
    set_progress(&app, s.bob_id, s.w2, 0.2, 0, 900).await;
    set_progress(&app, s.bob_id, s.w4, 0.1, 0, 700).await;
    set_progress(&app, s.bob_id, s.w3, 0.99, 0, 2000).await;
    set_progress(&app, s.bob_id, s.w5, 0.5, 0, 1000).await;
    set_progress(&app, s.bob_id, s.ao3, 0.3, 0, 800).await;
    let bob = login_bob(&app).await;

    // Like w1, then w2 (after a tiny delay so created_at differs).
    let r = bob
        .post(
            &format!("/api/v1/read/works/{}/like", s.w1),
            Some(json!({"liked": true})),
        )
        .await;
    assert_eq!(r.status, StatusCode::OK, "{}", r.text());
    let ok: vundabar_types::OkResponse = r.json();
    assert!(ok.ok);
    tokio::time::sleep(std::time::Duration::from_millis(8)).await;
    let r = bob
        .post(
            &format!("/api/v1/read/works/{}/like", s.w2),
            Some(json!({"liked": true})),
        )
        .await;
    assert_eq!(r.status, StatusCode::OK);

    let r = bob.get("/api/v1/read/likes").await;
    assert_eq!(r.status, StatusCode::OK, "{}", r.text());
    let likes: ReadListDto = r.json();
    assert_eq!(
        likes.works.iter().map(|w| w.id).collect::<Vec<_>>(),
        vec![s.w2, s.w1]
    );
    assert!(likes.works.iter().all(|w| w.liked));
    assert_eq!(likes.works[1].progress_pct, 40.0);
    assert_eq!(likes.page.limit, 24);

    // Unlike w1 -> idempotent; detail shows liked=false.
    let r = bob
        .post(
            &format!("/api/v1/read/works/{}/like", s.w1),
            Some(json!({"liked": false})),
        )
        .await;
    assert_eq!(r.status, StatusCode::OK);
    let r = bob.get("/api/v1/read/likes").await;
    let likes: ReadListDto = r.json();
    assert_eq!(
        likes.works.iter().map(|w| w.id).collect::<Vec<_>>(),
        vec![s.w2]
    );
    let r = bob.get(&format!("/api/v1/read/works/{}", s.w1)).await;
    let detail: ReadWorkDetail = r.json();
    assert!(!detail.work.liked);

    // Liking an inaccessible work is 403; anonymous is 401; no CSRF is 401.
    let r = bob
        .post(
            &format!("/api/v1/read/works/{}/like", s.w5),
            Some(json!({"liked": true})),
        )
        .await;
    assert_eq!(r.status, StatusCode::FORBIDDEN);
    let r = bob
        .without_csrf()
        .post(
            &format!("/api/v1/read/works/{}/like", s.w1),
            Some(json!({"liked": true})),
        )
        .await;
    assert_eq!(r.status, StatusCode::UNAUTHORIZED);
    assert_eq!(r.error_code().as_deref(), Some("invalid_csrf"));
    let r = app
        .client()
        .post(
            &format!("/api/v1/read/works/{}/like", s.w1),
            Some(json!({"liked": true})),
        )
        .await;
    assert_eq!(r.status, StatusCode::UNAUTHORIZED);

    // History: all in-progress works (including finished 0.99) updated_at desc,
    // inaccessible w5 filtered out, AO3 included.
    let r = bob.get("/api/v1/read/history").await;
    assert_eq!(r.status, StatusCode::OK, "{}", r.text());
    let history: ReadListDto = r.json();
    assert_eq!(
        history.works.iter().map(|w| w.id).collect::<Vec<_>>(),
        vec![s.w3, s.w2, s.ao3, s.w4, s.w1]
    );

    // Continue: excludes finished w3; keyset pagination across two pages.
    let r = bob.get("/api/v1/read/continue?limit=2").await;
    let page1: ReadListDto = r.json();
    assert_eq!(
        page1.works.iter().map(|w| w.id).collect::<Vec<_>>(),
        vec![s.w2, s.ao3]
    );
    let cursor = page1.page.next_cursor.expect("continue cursor");
    let r = bob
        .get(&format!("/api/v1/read/continue?limit=2&cursor={cursor}"))
        .await;
    let page2: ReadListDto = r.json();
    assert_eq!(
        page2.works.iter().map(|w| w.id).collect::<Vec<_>>(),
        vec![s.w4, s.w1]
    );
    assert!(page2.page.next_cursor.is_none());

    // Carol has no access, no progress and no likes -> empty lists.
    let carol = login_carol(&app).await;
    for path in [
        "/api/v1/read/likes",
        "/api/v1/read/history",
        "/api/v1/read/continue",
    ] {
        let r = carol.get(path).await;
        assert_eq!(r.status, StatusCode::OK);
        let list: ReadListDto = r.json();
        assert!(list.works.is_empty(), "{path} should be empty for carol");
    }
    let r = bob.get("/api/v1/read/history?cursor=garbage").await;
    assert_eq!(r.status, StatusCode::BAD_REQUEST);
}

#[tokio::test]
async fn bookmarks_and_annotations_crud_ownership_validation_and_csrf() {
    let app = TestApp::new().await;
    let admin = app.setup_admin("admin", "password123").await;
    let s = seed(&app).await;
    let bob = login_bob(&app).await;
    let carol = login_carol(&app).await;

    // --- Bookmarks ---
    let r = bob
        .post(
            &format!("/api/v1/read/works/{}/bookmarks", s.w1),
            Some(json!({"chapter_idx": 1, "block_idx": 2, "char_offset": 3, "pct": 0.2, "label": "Nice spot"})),
        )
        .await;
    assert_eq!(r.status, StatusCode::OK, "{}", r.text());
    let bookmark: BookmarkDto = r.json();
    assert_eq!(bookmark.work_id, s.w1);
    assert_eq!(bookmark.chapter_idx, 1);
    assert_eq!(bookmark.block_idx, 2);
    assert_eq!(bookmark.char_offset, 3);
    assert_eq!(bookmark.pct, 0.2);
    assert_eq!(bookmark.label, "Nice spot");
    assert!(bookmark.created_at > 0);

    // Defaults for omitted fields; pct clamps into 0..=1.
    let r = bob
        .post(
            &format!("/api/v1/read/works/{}/bookmarks", s.w1),
            Some(json!({"pct": 3.5})),
        )
        .await;
    assert_eq!(r.status, StatusCode::OK);
    let second: BookmarkDto = r.json();
    assert_eq!(second.pct, 1.0);
    assert_eq!(second.chapter_idx, 0);
    assert_eq!(second.label, "");

    let r = bob
        .get(&format!("/api/v1/read/works/{}/bookmarks", s.w1))
        .await;
    assert_eq!(r.status, StatusCode::OK);
    let list: Vec<BookmarkDto> = r.json();
    assert_eq!(list.len(), 2);

    // Another account's bookmark is invisible (404 on delete, not leaked).
    let r = carol
        .post(
            &format!("/api/v1/read/works/{}/bookmarks", s.ao3),
            Some(json!({"label": "carol's"})),
        )
        .await;
    assert_eq!(r.status, StatusCode::OK, "{}", r.text());
    let carol_bookmark: BookmarkDto = r.json();
    let r = bob
        .delete(&format!("/api/v1/read/bookmarks/{}", carol_bookmark.id))
        .await;
    assert_eq!(r.status, StatusCode::NOT_FOUND);
    let r = carol
        .get(&format!("/api/v1/read/works/{}/bookmarks", s.ao3))
        .await;
    let list: Vec<BookmarkDto> = r.json();
    assert_eq!(
        list.len(),
        1,
        "carol's bookmark must survive bob's delete attempt"
    );

    // Admin's bookmark on an inaccessible work cannot be deleted by bob either.
    let r = admin
        .post(
            &format!("/api/v1/read/works/{}/bookmarks", s.w5),
            Some(json!({"label": "admin"})),
        )
        .await;
    assert_eq!(r.status, StatusCode::OK, "{}", r.text());
    let admin_bookmark: BookmarkDto = r.json();
    let r = bob
        .delete(&format!("/api/v1/read/bookmarks/{}", admin_bookmark.id))
        .await;
    assert_eq!(r.status, StatusCode::NOT_FOUND);

    // Own delete works; CSRF required; ACL enforced on create/list.
    let r = bob
        .without_csrf()
        .delete(&format!("/api/v1/read/bookmarks/{}", bookmark.id))
        .await;
    assert_eq!(r.status, StatusCode::UNAUTHORIZED);
    assert_eq!(r.error_code().as_deref(), Some("invalid_csrf"));
    let r = bob
        .delete(&format!("/api/v1/read/bookmarks/{}", bookmark.id))
        .await;
    assert_eq!(r.status, StatusCode::OK, "{}", r.text());
    let r = bob
        .get(&format!("/api/v1/read/works/{}/bookmarks", s.w1))
        .await;
    let list: Vec<BookmarkDto> = r.json();
    assert_eq!(list.len(), 1);
    let r = bob
        .post(
            &format!("/api/v1/read/works/{}/bookmarks", s.w5),
            Some(json!({})),
        )
        .await;
    assert_eq!(r.status, StatusCode::FORBIDDEN);
    let r = bob
        .get(&format!("/api/v1/read/works/{}/bookmarks", s.w5))
        .await;
    assert_eq!(r.status, StatusCode::FORBIDDEN);

    // --- Annotations ---
    let r = bob
        .post(
            &format!("/api/v1/read/works/{}/annotations", s.w2),
            Some(json!({"chapter_idx": 1, "start_block": 2, "start_char": 5, "end_block": 2, "end_char": 9, "quote": "Some quote", "note": "a note", "color": "#ff0000"})),
        )
        .await;
    assert_eq!(r.status, StatusCode::OK, "{}", r.text());
    let annotation: AnnotationDto = r.json();
    assert_eq!(annotation.work_id, s.w2);
    assert_eq!(annotation.chapter_idx, 1);
    assert_eq!(annotation.start_block, 2);
    assert_eq!(annotation.start_char, 5);
    assert_eq!(annotation.end_block, 2);
    assert_eq!(annotation.end_char, 9);
    assert_eq!(annotation.quote, "Some quote");
    assert_eq!(annotation.note, "a note");
    assert_eq!(annotation.color, "#ff0000");

    let r = bob
        .get(&format!("/api/v1/read/works/{}/annotations", s.w2))
        .await;
    assert_eq!(r.status, StatusCode::OK);
    let list: Vec<AnnotationDto> = r.json();
    assert_eq!(list.len(), 1);

    // PATCH: omitted fields keep their values; color defaults to "primary".
    let r = bob
        .patch(
            &format!("/api/v1/read/annotations/{}", annotation.id),
            Some(json!({"note": "updated note"})),
        )
        .await;
    assert_eq!(r.status, StatusCode::OK, "{}", r.text());
    let updated: AnnotationDto = r.json();
    assert_eq!(updated.note, "updated note");
    assert_eq!(updated.color, "#ff0000");
    assert_eq!(updated.quote, "Some quote");
    let r = bob
        .post(
            &format!("/api/v1/read/works/{}/annotations", s.w2),
            Some(json!({"start_block": 0, "start_char": 0, "end_block": 0, "end_char": 4, "quote": "plain"})),
        )
        .await;
    let plain: AnnotationDto = r.json();
    assert_eq!(plain.color, "primary");
    assert_eq!(plain.note, "");

    // Validation: inverted range, bad color, oversized note.
    let r = bob
        .post(
            &format!("/api/v1/read/works/{}/annotations", s.w2),
            Some(json!({"start_block": 3, "start_char": 0, "end_block": 1, "end_char": 0, "quote": "bad"})),
        )
        .await;
    assert_eq!(r.status, StatusCode::UNPROCESSABLE_ENTITY);
    let r = bob
        .post(
            &format!("/api/v1/read/works/{}/annotations", s.w2),
            Some(json!({"start_block": 0, "start_char": 0, "end_block": 0, "end_char": 1, "quote": "bad", "color": "not a color!"})),
        )
        .await;
    assert_eq!(r.status, StatusCode::UNPROCESSABLE_ENTITY);
    let r = bob
        .patch(
            &format!("/api/v1/read/annotations/{}", annotation.id),
            Some(json!({"color": "bad color"})),
        )
        .await;
    assert_eq!(r.status, StatusCode::UNPROCESSABLE_ENTITY);

    // Ownership: carol gets 404 on bob's annotation; admin cannot patch bob's
    // annotation either (own only), and bob cannot touch admin's.
    let r = carol
        .patch(
            &format!("/api/v1/read/annotations/{}", annotation.id),
            Some(json!({"note": "hijack"})),
        )
        .await;
    assert_eq!(r.status, StatusCode::NOT_FOUND);
    let r = carol
        .delete(&format!("/api/v1/read/annotations/{}", annotation.id))
        .await;
    assert_eq!(r.status, StatusCode::NOT_FOUND);
    let r = admin
        .post(
            &format!("/api/v1/read/works/{}/annotations", s.w5),
            Some(json!({"start_block": 0, "start_char": 0, "end_block": 0, "end_char": 1, "quote": "admin"})),
        )
        .await;
    assert_eq!(r.status, StatusCode::OK, "{}", r.text());
    let admin_annotation: AnnotationDto = r.json();
    let r = bob
        .delete(&format!("/api/v1/read/annotations/{}", admin_annotation.id))
        .await;
    assert_eq!(r.status, StatusCode::NOT_FOUND);

    // CSRF + ACL + delete.
    let r = bob
        .without_csrf()
        .delete(&format!("/api/v1/read/annotations/{}", annotation.id))
        .await;
    assert_eq!(r.status, StatusCode::UNAUTHORIZED);
    let r = bob
        .post(&format!("/api/v1/read/works/{}/annotations", s.w5), Some(json!({"start_block": 0, "start_char": 0, "end_block": 0, "end_char": 1, "quote": "x"})))
        .await;
    assert_eq!(r.status, StatusCode::FORBIDDEN);
    let r = bob
        .delete(&format!("/api/v1/read/annotations/{}", annotation.id))
        .await;
    assert_eq!(r.status, StatusCode::OK, "{}", r.text());
    let r = bob
        .get(&format!("/api/v1/read/works/{}/annotations", s.w2))
        .await;
    let list: Vec<AnnotationDto> = r.json();
    assert_eq!(list.len(), 1);
    assert_eq!(list[0].quote, "plain");
    let r = bob.delete("/api/v1/read/annotations/999999").await;
    assert_eq!(r.status, StatusCode::NOT_FOUND);
}

#[tokio::test]
async fn progress_conflict_resolution_and_force_reset() {
    let app = TestApp::new().await;
    let _admin = app.setup_admin("admin", "password123").await;
    let s = seed(&app).await;
    let bob = login_bob(&app).await;
    let path = format!("/api/v1/read/works/{}/progress", s.w1);

    let base_now = vundabar_server::db::now_ms();
    let t_older = base_now - 60_000;
    let t_newer = base_now - 30_000;
    let t_stale = base_now - 45_000;

    // Initial offline write preserves client_updated_at.
    let r = bob
        .post(
            &path,
            Some(json!({
                "chapter_idx": 1,
                "block_idx": 2,
                "char_offset": 3,
                "pct": 0.2,
                "page_idx": 4,
                "client_updated_at": t_older,
            })),
        )
        .await;
    assert_eq!(r.status, StatusCode::OK, "{}", r.text());
    let p: ReadProgressDto = r.json();
    assert_eq!(p.chapter_idx, 1);
    assert_eq!(p.pct, 0.2);
    assert_eq!(p.updated_at, t_older);

    // Newer partial update merges previous fields and records t_newer.
    let p: ReadProgressDto = bob
        .post(
            &path,
            Some(json!({
                "pct": 0.6,
                "client_updated_at": t_newer,
            })),
        )
        .await
        .json();
    assert_eq!(p.chapter_idx, 1);
    assert_eq!(p.block_idx, 2);
    assert_eq!(p.char_offset, 3);
    assert_eq!(p.page_idx, 4);
    assert_eq!(p.pct, 0.6);
    assert_eq!(p.updated_at, t_newer);

    // Strictly older update is rejected and returns existing server DTO intact.
    let p: ReadProgressDto = bob
        .post(
            &path,
            Some(json!({
                "chapter_idx": 9,
                "pct": 0.1,
                "client_updated_at": t_stale,
            })),
        )
        .await
        .json();
    assert_eq!(p.chapter_idx, 1);
    assert_eq!(p.pct, 0.6);
    assert_eq!(p.updated_at, t_newer);

    // Equal timestamp is accepted (strict `<`, no skew tolerance).
    let p: ReadProgressDto = bob
        .post(
            &path,
            Some(json!({
                "pct": 0.65,
                "client_updated_at": t_newer,
            })),
        )
        .await
        .json();
    assert_eq!(p.pct, 0.65);
    assert_eq!(p.updated_at, t_newer);

    // force_reset bypasses the stale-timestamp rejection.
    let p: ReadProgressDto = bob
        .post(
            &path,
            Some(json!({
                "chapter_idx": 0,
                "pct": 0.05,
                "client_updated_at": t_stale,
                "force_reset": true,
            })),
        )
        .await
        .json();
    assert_eq!(p.chapter_idx, 0);
    assert_eq!(p.pct, 0.05);
    assert_eq!(p.updated_at, t_stale);

    // Future client timestamp is clamped to server now.
    let before_future = vundabar_server::db::now_ms();
    let p: ReadProgressDto = bob
        .post(
            &path,
            Some(json!({
                "pct": 0.8,
                "client_updated_at": before_future + 86_400_000,
            })),
        )
        .await
        .json();
    let after_future = vundabar_server::db::now_ms();
    assert_eq!(p.pct, 0.8);
    assert!(
        p.updated_at >= before_future && p.updated_at <= after_future,
        "expected clamped updated_at in [{before_future}, {after_future}], got {}",
        p.updated_at
    );

    // Non-positive client_updated_at uses server time instead of rejecting.
    let before_zero = vundabar_server::db::now_ms();
    let p: ReadProgressDto = bob
        .post(
            &path,
            Some(json!({
                "pct": 0.3,
                "client_updated_at": 0,
            })),
        )
        .await
        .json();
    assert_eq!(p.pct, 0.3);
    assert!(p.updated_at >= before_zero);

    // force_reset with a future client_updated_at is still clamped to server now.
    let before_reset_future = vundabar_server::db::now_ms();
    let p: ReadProgressDto = bob
        .post(
            &path,
            Some(json!({
                "pct": 0.9,
                "client_updated_at": before_reset_future + 86_400_000,
                "force_reset": true,
            })),
        )
        .await
        .json();
    let after_reset_future = vundabar_server::db::now_ms();
    assert_eq!(p.pct, 0.9);
    assert!(p.updated_at >= before_reset_future && p.updated_at <= after_reset_future);

    // Concurrent old + new POST never regresses below the newer timestamp.
    let race_base = after_reset_future - 30_000;
    let _: ReadProgressDto = bob
        .post(
            &path,
            Some(json!({
                "pct": 0.1,
                "client_updated_at": race_base,
                "force_reset": true,
            })),
        )
        .await
        .json();
    let race_old_ts = race_base + 5_000;
    let race_new_ts = race_base + 10_000;
    let (r_old, r_new) = tokio::join!(
        bob.post(
            &path,
            Some(json!({
                "pct": 0.12,
                "client_updated_at": race_old_ts,
            })),
        ),
        bob.post(
            &path,
            Some(json!({
                "pct": 0.77,
                "client_updated_at": race_new_ts,
            })),
        ),
    );
    let _old_p: ReadProgressDto = r_old.json();
    let _new_p: ReadProgressDto = r_new.json();
    let final_detail: ReadWorkDetail = bob
        .get(&format!("/api/v1/read/works/{}", s.w1))
        .await
        .json();
    assert_eq!(
        final_detail.work.progress.map(|p| (p.pct, p.updated_at)),
        Some((0.77, race_new_ts))
    );
}
