//! Shared seed helpers for the Read integration tests (`read_catalog.rs`,
//! `read_library_state.rs`). Not a test target on its own (`tests/read_support/`
//! is a plain module directory compiled into whichever test declares it).
//!
//! Rows are seeded directly so tests do not depend on the scanner; sort_title
//! values are the natural keys the scanner writes (`vol !001 ch !001`).

#![allow(
    dead_code,
    reason = "shared seed helpers used by multiple Read test targets"
)]

use crate::common::{TestApp, TestClient};

const PASSWORD: &str = "memberpass1";

pub struct Seed {
    pub lib_a: i64,
    pub lib_b: i64,
    pub series: i64,
    pub w1: i64,
    pub w2: i64,
    pub w3: i64,
    pub w4: i64,
    pub w5: i64,
    pub ao3: i64,
    pub bob_id: i64,
}

pub async fn insert_series(app: &TestApp, library_id: i64, title: &str, sort_title: &str) -> i64 {
    sqlx::query(
        "INSERT INTO read_series (library_id, title, sort_title, year, overview, added_at, updated_at) VALUES (?1, ?2, ?3, 2020, 'A test series', 900, 900)",
    )
    .bind(library_id)
    .bind(title)
    .bind(sort_title)
    .execute(app.state.db.library())
    .await
    .unwrap()
    .last_insert_rowid()
}

#[allow(
    clippy::too_many_arguments,
    reason = "seed helper mirrors the columns it fills"
)]
pub async fn insert_work(
    app: &TestApp,
    library_id: Option<i64>,
    series_id: Option<i64>,
    kind: &str,
    title: &str,
    sort_title: &str,
    author: Option<&str>,
    year: Option<i32>,
    overview: Option<&str>,
    added_at: i64,
) -> i64 {
    let format = match kind {
        "manga" | "comic" => "cbz",
        "ao3" => "ao3",
        _ => "epub",
    };
    let source = if kind == "ao3" { "ao3" } else { "local" };
    let external_id = (kind == "ao3").then_some("999");
    let metadata_json = (kind == "ao3").then_some(
        r#"{"ao3_id":"999","title":"AO3 Cached Work","authors":["AO3 Author"],"fandoms":["Test Fandom"],"tags":["Fluff"],"summary":"An AO3 summary","words":1234,"chapters":1,"kudos":7,"rating":"General Audiences","warnings":[],"category":null,"updated_at":null,"local_work_id":null}"#,
    );
    sqlx::query(
        "INSERT INTO read_works (library_id, series_id, kind, format, title, sort_title, author, year, overview, language, page_count, chapter_count, word_count, source, external_id, metadata_json, fs_path, added_at, updated_at)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, 'en', 3, 1, 1000, ?10, ?11, ?12, ?13, ?14, ?14)",
    )
    .bind(library_id)
    .bind(series_id)
    .bind(kind)
    .bind(format)
    .bind(title)
    .bind(sort_title)
    .bind(author)
    .bind(year)
    .bind(overview)
    .bind(source)
    .bind(external_id)
    .bind(metadata_json)
    .bind(format!("/fixtures/read/{title}.{format}"))
    .bind(added_at)
    .execute(app.state.db.library())
    .await
    .unwrap()
    .last_insert_rowid()
}

pub async fn add_tag(app: &TestApp, work_id: i64, tag: &str) {
    sqlx::query("INSERT OR IGNORE INTO read_tags (name) VALUES (?1)")
        .bind(tag)
        .execute(app.state.db.library())
        .await
        .unwrap();
    sqlx::query(
        "INSERT OR IGNORE INTO read_work_tags (work_id, tag_id) SELECT ?1, id FROM read_tags WHERE name = ?2 COLLATE NOCASE",
    )
    .bind(work_id)
    .bind(tag)
    .execute(app.state.db.library())
    .await
    .unwrap();
}

pub async fn add_author(app: &TestApp, work_id: i64, author: &str) {
    sqlx::query("INSERT OR IGNORE INTO read_authors (name) VALUES (?1)")
        .bind(author)
        .execute(app.state.db.library())
        .await
        .unwrap();
    sqlx::query(
        "INSERT OR IGNORE INTO read_work_authors (work_id, author_id, role) SELECT ?1, id, 'author' FROM read_authors WHERE name = ?2 COLLATE NOCASE",
    )
    .bind(work_id)
    .bind(author)
    .execute(app.state.db.library())
    .await
    .unwrap();
}

pub async fn add_chapter(app: &TestApp, work_id: i64, idx: i64, title: &str, word_count: i64) {
    sqlx::query("INSERT INTO read_chapters (work_id, chapter_idx, title, word_count) VALUES (?1, ?2, ?3, ?4)")
        .bind(work_id)
        .bind(idx)
        .bind(title)
        .bind(word_count)
        .execute(app.state.db.library())
        .await
        .unwrap();
}

pub async fn set_progress(
    app: &TestApp,
    account_id: i64,
    work_id: i64,
    pct: f64,
    chapter_idx: i64,
    updated_at: i64,
) {
    sqlx::query(
        "INSERT INTO read_progress (account_id, work_id, chapter_idx, block_idx, char_offset, pct, page_idx, updated_at) VALUES (?1, ?2, ?3, 0, 0, ?4, 0, ?5)",
    )
    .bind(account_id)
    .bind(work_id)
    .bind(chapter_idx)
    .bind(pct)
    .bind(updated_at)
    .execute(app.state.db.library())
    .await
    .unwrap();
}

pub async fn add_like(app: &TestApp, account_id: i64, work_id: i64) {
    sqlx::query("INSERT OR IGNORE INTO likes (account_id, space, entry_id, created_at) VALUES (?1, 'read', ?2, 100)")
        .bind(account_id)
        .bind(work_id)
        .execute(app.state.db.library())
        .await
        .unwrap();
}

pub async fn add_cover(app: &TestApp, entry_kind: &str, entry_id: i64) {
    sqlx::query(
        "INSERT INTO artwork_cache (space, entry_kind, entry_id, kind, content_hash, mime_type, width, height, palette_seed, source_path, cache_path, updated_at) VALUES ('read', ?1, ?2, 'cover', 'hash', 'image/jpeg', 400, 600, 0, '', '/tmp/cover.jpg', 1)",
    )
    .bind(entry_kind)
    .bind(entry_id)
    .execute(app.state.db.media())
    .await
    .unwrap();
}

pub async fn add_palette(app: &TestApp, entry_kind: &str, entry_id: i64, seed: u32) {
    let scheme = vundabar_theme::palette_for_seed(seed);
    sqlx::query(
        "INSERT INTO palette_cache (space, entry_kind, entry_id, seed_argb, source_hex, source_hash, scheme_json, updated_at) VALUES ('read', ?1, ?2, ?3, ?4, 'hash', ?5, 1)",
    )
    .bind(entry_kind)
    .bind(entry_id)
    .bind(i64::from(seed))
    .bind(&scheme.source_hex)
    .bind(serde_json::to_string(&scheme).unwrap())
    .execute(app.state.db.media())
    .await
    .unwrap();
}

/// Seed two Read libraries (one granted to bob, one not), a 3-volume series,
/// a standalone work, an inaccessible work and one AO3-cached work.
pub async fn seed(app: &TestApp) -> Seed {
    let bob_id = app.insert_account("bob", PASSWORD, "member").await;
    app.insert_account("carol", PASSWORD, "member").await;
    let lib_a = app
        .insert_library("Novels", "read", "novels", "/fixtures/read/novels")
        .await;
    let lib_b = app
        .insert_library("Manga", "read", "manga", "/fixtures/read/manga")
        .await;
    app.grant_access(bob_id, lib_a).await;
    let series = insert_series(app, lib_a, "Test Manga", "test manga").await;
    let w1 = insert_work(
        app,
        Some(lib_a),
        Some(series),
        "manga",
        "Vol. 1 Ch. 1",
        "vol !001 ch !001",
        Some("Alice Author"),
        Some(2001),
        Some("The beginning"),
        1000,
    )
    .await;
    let w2 = insert_work(
        app,
        Some(lib_a),
        Some(series),
        "manga",
        "Vol. 2 Ch. 2",
        "vol !002 ch !002",
        Some("Bob Writer"),
        Some(2002),
        Some("A desert epic"),
        2000,
    )
    .await;
    let w3 = insert_work(
        app,
        Some(lib_a),
        Some(series),
        "manga",
        "Vol. 2 Ch. 10.5",
        "vol !002 ch !0210.500000000",
        Some("Bob Writer"),
        Some(2003),
        Some("A desert finale"),
        3000,
    )
    .await;
    let w4 = insert_work(
        app,
        Some(lib_a),
        None,
        "comic",
        "Solo Comic",
        "solo comic",
        Some("Alice Author"),
        None,
        Some("A standalone comic"),
        500,
    )
    .await;
    let w5 = insert_work(
        app,
        Some(lib_b),
        None,
        "manga",
        "Other Manga",
        "other manga",
        Some("Zed Writer"),
        Some(1999),
        None,
        4000,
    )
    .await;
    let ao3 = insert_work(
        app,
        None,
        None,
        "ao3",
        "AO3 Cached Work",
        "ao3 cached work",
        Some("AO3 Author"),
        None,
        Some("An AO3 summary"),
        5000,
    )
    .await;
    add_tag(app, w1, "Fantasy").await;
    add_tag(app, w1, "Epic").await;
    add_tag(app, w2, "Fantasy").await;
    add_tag(app, w4, "Comedy").await;
    add_author(app, w1, "Alice Author").await;
    add_author(app, w2, "Bob Writer").await;
    add_author(app, w3, "Bob Writer").await;
    add_author(app, w4, "Alice Author").await;
    add_chapter(app, w1, 0, "Chapter One", 100).await;
    add_chapter(app, w2, 0, "Chapter One", 100).await;
    add_chapter(app, w2, 1, "Chapter Two", 200).await;
    add_chapter(app, ao3, 0, "Only Chapter", 1234).await;
    Seed {
        lib_a,
        lib_b,
        series,
        w1,
        w2,
        w3,
        w4,
        w5,
        ao3,
        bob_id,
    }
}

pub async fn login_bob(app: &TestApp) -> TestClient {
    app.login("bob", PASSWORD).await
}

pub async fn login_carol(app: &TestApp) -> TestClient {
    app.login("carol", PASSWORD).await
}
