//! Shared fixture, SQL seeding and assertion helpers for `tests/search_api.rs`.
//! Kept in a submodule so each search test file stays under the 800-LOC limit.

use std::collections::BTreeSet;
use std::sync::Arc;

use axum::http::StatusCode;
use serde_json::{Value, json};
use vundabar_server::config::Config;
use vundabar_server::startup_trace::StartupTrace;
use vundabar_server::{build_app, build_state};

use crate::common::{TestApp, TestClient};

/// Fixed fixture timestamp (Unix ms).
pub const T0: i64 = 1_700_000_000_000;
/// Warning returned when the fuzzy index is over its memory budget.
pub const OVER_BUDGET_WARNING: &str = "search index over memory budget; using FTS5";
/// Minimal PNG signature; enough for the artwork endpoint's MIME sniffing (it
/// serves raster bytes without decoding).
pub const PNG_BYTES: &[u8] = &[0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A, 0, 0, 0, 0];

// ---------------------------------------------------------------------------
// Request / assertion helpers
// ---------------------------------------------------------------------------

pub fn encode_query(raw: &str) -> String {
    let mut out = String::with_capacity(raw.len());
    for byte in raw.bytes() {
        if byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_' | b'.' | b'~') {
            out.push(char::from(byte));
        } else {
            out.push_str(&format!("%{byte:02X}"));
        }
    }
    out
}

pub async fn search(client: &TestClient, space: &str, q: &str) -> Value {
    search_limit(client, space, q, None).await
}

pub async fn search_limit(client: &TestClient, space: &str, q: &str, limit: Option<u32>) -> Value {
    let mut path = format!("/api/v1/search?space={space}&q={}", encode_query(q));
    if let Some(limit) = limit {
        path.push_str(&format!("&limit={limit}"));
    }
    let response = client.get(&path).await;
    assert_eq!(
        response.status,
        StatusCode::OK,
        "search q={q:?}: {}",
        response.text()
    );
    response.json_value()
}

pub fn ids(v: &Value) -> Vec<i64> {
    v["results"]
        .as_array()
        .unwrap()
        .iter()
        .map(|h| h["entry_id"].as_i64().unwrap())
        .collect()
}

pub fn id_set(v: &Value) -> BTreeSet<i64> {
    ids(v).into_iter().collect()
}

pub fn hit_opt(v: &Value, entry_id: i64) -> Option<&Value> {
    v["results"]
        .as_array()
        .unwrap()
        .iter()
        .find(|h| h["entry_id"] == entry_id)
}

pub fn hit(v: &Value, entry_id: i64) -> &Value {
    hit_opt(v, entry_id).unwrap_or_else(|| panic!("missing hit {entry_id} in {}", v["results"]))
}

pub fn poster(v: &Value, entry_id: i64) -> Option<&str> {
    hit(v, entry_id)["poster_url"].as_str()
}

/// Assert the exact set of returned entry ids and `total == expected.len()`.
pub fn assert_hit_set(v: &Value, expected: &[i64]) {
    let want: BTreeSet<i64> = expected.iter().copied().collect();
    assert_eq!(id_set(v), want, "hit set mismatch: {}", v["results"]);
    assert_eq!(v["total"].as_u64().unwrap() as usize, expected.len());
}

pub fn assert_empty(v: &Value) {
    assert!(
        v["results"].as_array().unwrap().is_empty(),
        "expected no hits: {}",
        v["results"]
    );
    assert_eq!(v["total"], 0);
}

pub async fn assert_hits(client: &TestClient, space: &str, q: &str, expected: &[i64]) {
    assert_hit_set(&search(client, space, q).await, expected);
}

pub async fn assert_no_hits(client: &TestClient, space: &str, q: &str) {
    assert_empty(&search(client, space, q).await);
}

pub fn pos(order: &[i64], entry_id: i64) -> usize {
    order
        .iter()
        .position(|&id| id == entry_id)
        .unwrap_or_else(|| panic!("{entry_id} not in {order:?}"))
}

/// Create a Bearer client holding exactly `scopes` for `owner`'s account.
pub async fn scoped_key(app: &TestApp, owner: &TestClient, scopes: &[&str]) -> TestClient {
    let created = owner
        .post(
            "/api/v1/auth/api-keys",
            Some(json!({"name": "search-test", "scopes": scopes})),
        )
        .await;
    assert_eq!(created.status, StatusCode::OK, "{}", created.text());
    let token = created.json_value()["token"].as_str().unwrap().to_owned();
    app.client().with_bearer(token)
}

// ---------------------------------------------------------------------------
// Seed SQL (trusted fixture data; runtime ids substituted via `expand_sql`)
// ---------------------------------------------------------------------------

pub const SEED_SQL: &str = r#"
INSERT INTO watch_series (id, library_id, title, sort_title, year, overview, palette_seed, added_at, updated_at) VALUES
  (10, {watch_a}, 'Frieren Chronicles', 'frieren chronicles', 2024, 'A mage''s quiet adventures.', 456, {t}, {t}),
  (30, {watch_b}, 'Frieren Hidden Series', 'frieren hidden series', 2025, 'Hidden series.', NULL, {t}, {t});
INSERT INTO watch_items (id, library_id, series_id, kind, title, sort_title, year, overview, palette_seed, added_at, updated_at) VALUES
  (1, {watch_a}, NULL, 'film', 'Frieren', 'frieren', 2023, 'An elf mage retraces a hero''s journey.', 123, {t}, {t}),
  (2, {watch_a}, NULL, 'film', 'Beyond the Horizon', 'beyond the horizon', 2020, 'A story about Frieren and her companions.', NULL, {t}, {t}),
  (3, {watch_a}, NULL, 'film', 'Science Fiction Odyssey', 'science fiction odyssey', 2021, 'A space opera.', NULL, {t}, {t}),
  (4, {watch_a}, NULL, 'film', 'Harem Comedy', 'harem comedy', 2019, 'Romantic chaos.', NULL, {t}, {t}),
  (5, {watch_a}, NULL, 'film', 'Quiet Drama', 'quiet drama', 2018, 'A slow burn story.', NULL, {t}, {t}),
  (6, {watch_a}, NULL, 'film', 'Über den Sternen', 'über den sternen', 2022, 'Sterne und Träume.', NULL, {t}, {t}),
  (11, {watch_a}, 10, 'episode', 'The Journey Begins', 'the journey begins', 2024, 'Frieren meets her party.', NULL, {t}, {t}),
  (12, {watch_a}, 10, 'episode', 'The Elf''s Secret', 'the elf''s secret', 2024, 'Secrets of the elf.', NULL, {t}, {t}),
  (20, {watch_b}, NULL, 'film', 'Frieren Hidden Film', 'frieren hidden film', 2025, 'Hidden from members.', NULL, {t}, {t}),
  (31, {watch_b}, 30, 'episode', 'Hidden Episode', 'hidden episode', 2025, 'Episode of a hidden series.', NULL, {t}, {t});
INSERT INTO watch_tags (id, name) VALUES (1,'Fantasy'),(2,'Adventure'),(3,'Science Fiction'),(4,'Space'),(5,'Harem'),(6,'Comedy'),(7,'Slow Burn'),(8,'Drama'),(9,'Über');
INSERT INTO watch_item_tags (item_id, tag_id) VALUES (1,1),(1,2),(2,1),(3,3),(3,4),(4,5),(4,6),(5,7),(5,8),(6,9),(11,1),(11,2),(12,1),(20,1),(31,1);
INSERT INTO watch_genres (id, name) VALUES (1,'Fantasy');
INSERT INTO watch_item_genres (item_id, genre_id) VALUES (1,1);
INSERT INTO read_series (id, library_id, title, sort_title, year, overview, palette_seed, added_at, updated_at) VALUES
  (10, {read_a}, 'Frieren Saga', 'frieren saga', 2021, 'Collected volumes.', 321, {t}, {t}),
  (30, {read_b}, 'Frieren Hidden Read Series', 'frieren hidden read series', 2025, 'Hidden read series.', NULL, {t}, {t});
INSERT INTO read_works (id, library_id, series_id, kind, format, title, sort_title, author, year, overview, palette_seed, fs_path, source, external_id, added_at, updated_at) VALUES
  (1, {read_a}, 10, 'manga', 'txt', 'Frieren Manga Vol. 1', 'frieren manga vol. 1', 'Kanehito Yamada', 2020, 'Elf mage manga.', 777, 'fixture-1.txt', 'local', NULL, {t}, {t}),
  (2, {read_a}, NULL, 'novel', 'txt', 'The Quiet Library', 'the quiet library', 'Jane Doe', 2019, 'A tale of Frieren''s library.', NULL, 'fixture-2.txt', 'local', NULL, {t}, {t}),
  (3, {read_a}, NULL, 'manga', 'txt', 'Science Fiction Stories', 'science fiction stories', 'Isaac Asimov', 2018, 'Anthology.', NULL, 'fixture-3.txt', 'local', NULL, {t}, {t}),
  (4, {read_a}, NULL, 'comic', 'txt', 'Harem Days', 'harem days', 'Someone', 2017, 'Romantic comedy.', NULL, 'fixture-4.txt', 'local', NULL, {t}, {t}),
  (5, {read_a}, NULL, 'book', 'txt', 'Space Opera', 'space opera', 'Someone Else', 2016, 'Galactic empire.', NULL, 'fixture-5.txt', 'local', NULL, {t}, {t}),
  (6, {read_a}, NULL, 'novel', 'txt', 'Slow Burn Romance', 'slow burn romance', 'Another Writer', 2015, 'A slow burn.', NULL, 'fixture-6.txt', 'local', NULL, {t}, {t}),
  (40, NULL, NULL, 'ao3', 'ao3', 'Frieren AO3 Fic', 'frieren ao3 fic', 'AO3 Author', 2024, 'An AO3 cached work about Frieren.', NULL, NULL, 'ao3', 'ao3-fixture-40', {t}, {t}),
  (20, {read_b}, NULL, 'novel', 'txt', 'Frieren Hidden Novel', 'frieren hidden novel', 'Hidden Author', 2025, 'Hidden from members.', NULL, 'fixture-20.txt', 'local', NULL, {t}, {t}),
  (21, {read_b}, 30, 'novel', 'txt', 'Hidden Volume Two', 'hidden volume two', 'Hidden Author', 2025, 'Hidden volume.', NULL, 'fixture-21.txt', 'local', NULL, {t}, {t});
INSERT INTO read_tags (id, name) VALUES (1,'Fantasy'),(2,'Adventure'),(3,'Science Fiction'),(4,'Space'),(5,'Harem'),(6,'Comedy'),(7,'Slow Burn');
INSERT INTO read_work_tags (work_id, tag_id) VALUES (1,1),(1,2),(2,1),(3,3),(3,4),(4,5),(4,6),(5,3),(5,4),(6,7),(40,1),(40,7),(20,1),(20,5),(21,1);
INSERT INTO read_authors (id, name) VALUES (1,'Kanehito Yamada');
INSERT INTO read_work_authors (work_id, author_id, role) VALUES (1, 1, 'author');
"#;

pub const ARTWORK_SQL: &str = r#"
INSERT INTO artwork_cache (space, entry_kind, entry_id, kind, content_hash, mime_type, updated_at) VALUES
  ('watch','watch_item',1,'poster','h','image/jpeg',{t}),
  ('watch','watch_series',10,'poster','h','image/jpeg',{t}),
  ('watch','watch_item',12,'poster','h','image/jpeg',{t}),
  ('read','read_work',1,'cover','h','image/jpeg',{t}),
  ('read','read_series',10,'cover','h','image/jpeg',{t});
"#;

/// Fixed rows of the over-budget fixture. Episode 101 has no poster of its own
/// (falls back to series 10); AO3 work 40 has no library row; the artwork rows
/// exercise FTS-mode URL resolution.
pub const BUDGET_SEED_SQL: &str = r#"
INSERT INTO watch_series (id, library_id, title, sort_title, year, overview, added_at, updated_at) VALUES
  (10, {watch_a}, 'Beacon Series', 'beacon series', 2024, 'A signal in the dark.', {t}, {t});
INSERT INTO watch_items (id, library_id, series_id, kind, title, sort_title, year, overview, added_at, updated_at) VALUES
  (100, {watch_a}, NULL, 'film', 'Beacon', 'beacon', 2024, 'A lighthouse keeper listens.', {t}, {t}),
  (101, {watch_a}, 10, 'episode', 'Pilot', 'pilot', 2024, 'The first episode.', {t}, {t});
INSERT INTO watch_tags (id, name) VALUES (1,'Signal'),(2,'Über');
INSERT INTO watch_item_tags (item_id, tag_id) VALUES (100,1),(100,2);
INSERT INTO read_series (id, library_id, title, sort_title, year, overview, added_at, updated_at) VALUES
  (10, {read_a}, 'Beacon Saga', 'beacon saga', 2021, 'Collected beacon volumes.', {t}, {t});
INSERT INTO read_works (id, library_id, series_id, kind, format, title, sort_title, author, year, overview, fs_path, source, external_id, added_at, updated_at) VALUES
  (100, {read_a}, NULL, 'novel', 'txt', 'Beacon Read', 'beacon read', 'Signal Scribe', 2020, 'A keeper''s log.', 'fixture-100.txt', 'local', NULL, {t}, {t}),
  (40, NULL, NULL, 'ao3', 'ao3', 'Beacon AO3', 'beacon ao3', 'AO3 Author', 2024, 'A cached beacon tale.', NULL, 'ao3', 'ao3-fixture-40', {t}, {t});
INSERT INTO read_tags (id, name) VALUES (1,'Signal'),(2,'Fantasy'),(3,'Über');
INSERT INTO read_work_tags (work_id, tag_id) VALUES (100,1),(100,3),(40,2);
"#;

pub const BUDGET_ARTWORK_SQL: &str = r#"
INSERT INTO artwork_cache (space, entry_kind, entry_id, kind, content_hash, mime_type, updated_at) VALUES
  ('watch','watch_item',100,'poster','h','image/jpeg',{t}),
  ('watch','watch_series',10,'poster','h','image/jpeg',{t}),
  ('read','read_work',100,'cover','h','image/jpeg',{t}),
  ('read','read_series',10,'cover','h','image/jpeg',{t});
"#;

pub fn expand_sql(sql: &str, libs: &[(&str, i64)]) -> String {
    let mut out = sql.replace("{t}", &T0.to_string());
    for (key, value) in libs {
        out = out.replace(key, &value.to_string());
    }
    out
}

pub async fn run_sql(app: &TestApp, sql: String) {
    sqlx::raw_sql(sqlx::AssertSqlSafe(sql))
        .execute(app.state.db.library())
        .await
        .unwrap();
}

pub async fn run_media_sql(app: &TestApp, sql: String) {
    sqlx::raw_sql(sqlx::AssertSqlSafe(sql))
        .execute(app.state.db.media())
        .await
        .unwrap();
}

pub async fn bump(app: &TestApp, key: &str) {
    app.state.db.bump_meta_counter(key).await.unwrap();
}

// ---------------------------------------------------------------------------
// Fixture: admin + bob (Watch A + Read A) + carol (no grants)
// ---------------------------------------------------------------------------

pub struct Fixture {
    pub app: TestApp,
    pub admin: TestClient,
    pub bob: TestClient,
    pub carol: TestClient,
    pub watch_a: i64,
    pub read_a: i64,
}

impl Fixture {
    pub async fn normal() -> Self {
        let app = TestApp::new().await;
        let admin = app.setup_admin("admin", "password123").await;
        let bob_id = app.insert_account("bob", "memberpass1", "member").await;
        app.insert_account("carol", "memberpass2", "member").await;
        let watch_a = app
            .insert_library("Watch A", "watch", "films", "/tmp/vundabar-search/watch-a")
            .await;
        let watch_b = app
            .insert_library("Watch B", "watch", "series", "/tmp/vundabar-search/watch-b")
            .await;
        let read_a = app
            .insert_library("Read A", "read", "manga", "/tmp/vundabar-search/read-a")
            .await;
        let read_b = app
            .insert_library("Read B", "read", "novels", "/tmp/vundabar-search/read-b")
            .await;
        app.grant_access(bob_id, watch_a).await;
        app.grant_access(bob_id, read_a).await;
        let libs = [
            ("{watch_a}", watch_a),
            ("{watch_b}", watch_b),
            ("{read_a}", read_a),
            ("{read_b}", read_b),
        ];
        run_sql(&app, expand_sql(SEED_SQL, &libs)).await;
        run_media_sql(&app, expand_sql(ARTWORK_SQL, &[])).await;
        bump(&app, "search_rev").await;
        bump(&app, "library_rev").await;
        let bob = app.login("bob", "memberpass1").await;
        let carol = app.login("carol", "memberpass2").await;
        Self {
            app,
            admin,
            bob,
            carol,
            watch_a,
            read_a,
        }
    }
}

// ---------------------------------------------------------------------------
// Over-budget FTS5 fallback
// ---------------------------------------------------------------------------

/// ~1.22 MiB ASCII overview: each filler entry estimates at ~2.44 MiB, so five
/// fillers per space exceed the 8 MiB budget while the FTS index stays cheap
/// (long repeated tokens with no overlap with the test search terms).
pub fn filler_overview() -> String {
    "abcdefghijklmnopqrstuvwxyzabcdefghijklmnopqrstuvwxyzabcdefghij ".repeat(20_000)
}

pub struct BudgetFixture {
    pub app: TestApp,
    pub bob: TestClient,
    pub carol: TestClient,
}

pub async fn budget_fixture() -> BudgetFixture {
    let dir = tempfile::tempdir().unwrap();
    let mut config = Config::for_test_root(dir.path()).unwrap();
    // 8 MiB is the minimum accepted by Config::load; the filler rows below
    // push both space estimates over it.
    config.search_index_budget_mib = 8;
    let state = build_state(config, &StartupTrace::new(false))
        .await
        .unwrap();
    let app = build_app(Arc::clone(&state));
    let app = TestApp { state, app, dir };
    let bob_id = app.insert_account("bob", "memberpass1", "member").await;
    app.insert_account("carol", "memberpass2", "member").await;
    let watch_a = app
        .insert_library(
            "Watch A",
            "watch",
            "films",
            "/tmp/vundabar-search/budget-watch",
        )
        .await;
    let read_a = app
        .insert_library(
            "Read A",
            "read",
            "manga",
            "/tmp/vundabar-search/budget-read",
        )
        .await;
    app.grant_access(bob_id, watch_a).await;
    app.grant_access(bob_id, read_a).await;

    let libs = [("{watch_a}", watch_a), ("{read_a}", read_a)];
    run_sql(&app, expand_sql(BUDGET_SEED_SQL, &libs)).await;
    run_media_sql(&app, expand_sql(BUDGET_ARTWORK_SQL, &[])).await;

    let filler = filler_overview();
    let mut fillers = String::new();
    for index in 0..5i64 {
        let id = 200 + index;
        fillers.push_str(&format!(
            "INSERT INTO watch_items (id, library_id, kind, title, sort_title, overview, added_at, updated_at) \
             VALUES ({id}, {watch_a}, 'film', 'Filler Film {index}', 'filler film {index}', '{filler}', {T0}, {T0});\n\
             INSERT INTO read_works (id, library_id, kind, format, title, sort_title, author, overview, fs_path, source, added_at, updated_at) \
             VALUES ({id}, {read_a}, 'novel', 'txt', 'Filler Volume {index}', 'filler volume {index}', 'Filler Author', '{filler}', 'fixture-{id}.txt', 'local', {T0}, {T0});\n"
        ));
    }
    run_sql(&app, fillers).await;
    bump(&app, "search_rev").await;
    bump(&app, "library_rev").await;
    let bob = app.login("bob", "memberpass1").await;
    let carol = app.login("carol", "memberpass2").await;
    BudgetFixture { app, bob, carol }
}
