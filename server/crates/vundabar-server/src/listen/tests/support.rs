//! Shared Listen test harness: isolated `TestApp`, Bearer/session HTTP clients,
//! library/account/key helpers and synthetic FLAC/PNG fixture builders.

use std::path::{Path, PathBuf};
use std::sync::Arc;

use crate::config::Config;
use crate::startup_trace::StartupTrace;
use crate::state::AppState;
use crate::{build_app, build_state};
use axum::Router;
use axum::body::Body;
use axum::http::{HeaderMap, Method, Request, StatusCode};
use bytes::Bytes;
use http_body_util::BodyExt;
use tempfile::TempDir;
use tower::ServiceExt;
use vundabar_types::ApiKeyScope;

pub use super::fixtures::*;

/// One isolated server instance rooted in a fresh temp directory.
pub struct TestApp {
    pub state: Arc<AppState>,
    pub app: Router,
    pub dir: TempDir,
}

impl TestApp {
    pub async fn new() -> Self {
        let dir = tempfile::tempdir().expect("tempdir");
        let config = Config::for_test_root(dir.path()).expect("test config");
        let state = build_state(config, &StartupTrace::new(false))
            .await
            .expect("build test state");
        let app = build_app(Arc::clone(&state));
        Self { state, app, dir }
    }

    /// Create a temp library root under the test dir.
    pub fn library_root(&self, name: &str) -> PathBuf {
        let root = self.dir.path().join(format!("lib-{name}"));
        std::fs::create_dir_all(&root).expect("create library root");
        root
    }

    /// Insert a `listen`/`music` library row directly.
    pub async fn insert_listen_library(&self, name: &str, root: &Path) -> i64 {
        let now = crate::db::now_ms();
        let result = sqlx::query(
            "INSERT INTO libraries (name, space, kind, root_path, options_json, declarative, created_at)
             VALUES (?1, 'listen', 'music', ?2, '{}', 0, ?3)",
        )
        .bind(name)
        .bind(root.to_string_lossy().into_owned())
        .bind(now)
        .execute(self.state.db.library())
        .await;
        match result {
            Ok(done) => done.last_insert_rowid(),
            Err(err) => panic!("insert listen library {name}: {err}"),
        }
    }

    /// Insert an account row directly (password hashed with Argon2).
    pub async fn insert_account(&self, username: &str, password: &str, role: &str) -> i64 {
        let hash = crate::auth::password::hash_password(password).expect("hash password");
        let now = crate::db::now_ms();
        let result = sqlx::query(
            "INSERT INTO accounts (username, password_hash, role, disabled, created_at) VALUES (?1, ?2, ?3, 0, ?4)",
        )
        .bind(username)
        .bind(&hash)
        .bind(role)
        .bind(now)
        .execute(self.state.db.library())
        .await;
        match result {
            Ok(done) => done.last_insert_rowid(),
            Err(err) => panic!("insert account {username}: {err}"),
        }
    }

    /// Create an API key for an account and return its plaintext token.
    pub async fn create_key(&self, account_id: i64, scopes: &[ApiKeyScope]) -> String {
        let created = crate::auth::api_keys::create_api_key(
            &self.state.db,
            account_id,
            "listen-test",
            scopes,
            false,
            false,
        )
        .await
        .expect("create api key");
        created.token
    }

    /// Grant a member account access to a library.
    pub async fn grant(&self, account_id: i64, library_id: i64) {
        let result = sqlx::query(
            "INSERT OR IGNORE INTO account_library_access (account_id, library_id) VALUES (?1, ?2)",
        )
        .bind(account_id)
        .bind(library_id)
        .execute(self.state.db.library())
        .await;
        assert!(result.is_ok(), "grant access: {:?}", result.err());
    }

    /// Bearer client for an API key.
    pub fn client(&self, token: &str) -> TestClient {
        TestClient {
            app: self.app.clone(),
            bearer: Some(token.to_owned()),
            cookies: String::new(),
            csrf: String::new(),
        }
    }

    /// Anonymous client.
    pub fn anonymous(&self) -> TestClient {
        TestClient {
            app: self.app.clone(),
            bearer: None,
            cookies: String::new(),
            csrf: String::new(),
        }
    }

    /// Log in with username/password and return a cookie + CSRF client.
    pub async fn login(&self, username: &str, password: &str) -> TestClient {
        let response = self
            .anonymous()
            .post(
                "/api/v1/auth/login",
                Some(serde_json::json!({ "username": username, "password": password })),
            )
            .await;
        assert_eq!(
            response.status,
            StatusCode::OK,
            "login failed: {} {}",
            response.status,
            response.text()
        );
        let value = response.json_value();
        let csrf = value
            .get("csrf_token")
            .and_then(|token| token.as_str())
            .unwrap_or_default()
            .to_owned();
        TestClient {
            app: self.app.clone(),
            bearer: None,
            cookies: cookie_header(&response),
            csrf,
        }
    }

    /// Run a Listen scan through the production coordinator and wait for the
    /// terminal snapshot.
    pub async fn scan_via_coordinator(
        &self,
        library_id: i64,
    ) -> vundabar_types::admin::ScanProgressDto {
        let library = crate::auth::acl::get_library(&self.state.db, library_id)
            .await
            .expect("library row");
        let accepted =
            crate::scanners::spawn_library_scan(&self.state, &library, "test").expect("spawn scan");
        for _ in 0..400 {
            if let Some(snapshot) = self.state.jobs.scan(&accepted.scan_id)
                && snapshot.done
            {
                return snapshot;
            }
            tokio::time::sleep(std::time::Duration::from_millis(10)).await;
        }
        panic!("scan did not finish in time");
    }

    /// Run a Listen scan synchronously (no coordinator), asserting success.
    /// Uses a unique scan id and drops the transient job snapshot afterwards so
    /// the library is never reported as "scan running" for coordinator tests.
    pub async fn scan_direct(&self, library_id: i64) {
        let library = crate::auth::acl::get_library(&self.state.db, library_id)
            .await
            .expect("library row");
        let scan_id = format!("test-direct-{library_id}-{}", crate::db::now_ms());
        crate::listen::scanner::run_scan(&self.state, &library, &scan_id)
            .await
            .expect("listen scan");
        self.state.jobs.remove_scan(&scan_id);
    }
}

/// Cookie header value from a response's `Set-Cookie` headers.
pub fn cookie_header(response: &TestResponse) -> String {
    response
        .set_cookies()
        .iter()
        .filter_map(|cookie| cookie.split(';').next())
        .map(str::trim)
        .filter(|pair| !pair.is_empty() && !pair.ends_with('='))
        .collect::<Vec<_>>()
        .join("; ")
}

/// Raw response from a test request.
#[derive(Debug, Clone)]
pub struct TestResponse {
    pub status: StatusCode,
    pub headers: HeaderMap,
    pub body: Bytes,
}

impl TestResponse {
    #[must_use]
    pub fn json_value(&self) -> serde_json::Value {
        serde_json::from_slice(&self.body).unwrap_or_else(|err| {
            panic!(
                "response body was not valid JSON ({err}): {}",
                String::from_utf8_lossy(&self.body)
            )
        })
    }

    #[must_use]
    pub fn text(&self) -> String {
        String::from_utf8_lossy(&self.body).into_owned()
    }

    #[must_use]
    pub fn header(&self, name: &str) -> Option<String> {
        self.headers
            .get(name)
            .and_then(|value| value.to_str().ok())
            .map(str::to_owned)
    }

    #[must_use]
    pub fn error_code(&self) -> Option<String> {
        self.json_value()
            .pointer("/error/code")
            .and_then(|value| value.as_str())
            .map(str::to_owned)
    }

    #[must_use]
    pub fn set_cookies(&self) -> Vec<String> {
        self.headers
            .get_all("set-cookie")
            .iter()
            .filter_map(|value| value.to_str().ok().map(str::to_owned))
            .collect()
    }
}

/// HTTP client bound to one app with optional Bearer/cookie/CSRF credentials.
#[derive(Debug, Clone)]
pub struct TestClient {
    pub app: Router,
    pub bearer: Option<String>,
    pub cookies: String,
    pub csrf: String,
}

impl TestClient {
    pub async fn request(
        &self,
        method: Method,
        path: &str,
        extra_headers: &[(&str, &str)],
        body: Option<serde_json::Value>,
    ) -> TestResponse {
        let mut builder = Request::builder()
            .method(method.clone())
            .uri(path)
            .header("user-agent", "VundabarTests/1.0");
        if !self.cookies.is_empty() {
            builder = builder.header("cookie", &self.cookies);
        }
        if let Some(token) = &self.bearer {
            builder = builder.header("authorization", format!("Bearer {token}"));
        }
        for (name, value) in extra_headers {
            builder = builder.header(*name, *value);
        }
        let is_mutation = !matches!(method, Method::GET | Method::HEAD | Method::OPTIONS);
        if is_mutation && !self.csrf.is_empty() {
            builder = builder.header("x-csrf-token", &self.csrf);
        }
        let request = match body {
            Some(value) => builder
                .header("content-type", "application/json")
                .body(Body::from(value.to_string())),
            None => builder.body(Body::empty()),
        };
        let request = builder_body(request, method, path);
        let response = self
            .app
            .clone()
            .oneshot(request)
            .await
            .unwrap_or_else(|err| panic!("oneshot {path}: {err}"));
        let status = response.status();
        let headers = response.headers().clone();
        let body = response
            .into_body()
            .collect()
            .await
            .unwrap_or_else(|err| panic!("collect body {path}: {err}"))
            .to_bytes();
        TestResponse {
            status,
            headers,
            body,
        }
    }

    pub async fn get(&self, path: &str) -> TestResponse {
        self.request(Method::GET, path, &[], None).await
    }

    pub async fn get_with(&self, path: &str, headers: &[(&str, &str)]) -> TestResponse {
        self.request(Method::GET, path, headers, None).await
    }

    pub async fn head(&self, path: &str) -> TestResponse {
        self.request(Method::HEAD, path, &[], None).await
    }

    pub async fn head_with(&self, path: &str, headers: &[(&str, &str)]) -> TestResponse {
        self.request(Method::HEAD, path, headers, None).await
    }

    pub async fn post(&self, path: &str, body: Option<serde_json::Value>) -> TestResponse {
        self.request(Method::POST, path, &[], body).await
    }
}

fn builder_body(
    request: Result<Request<Body>, axum::http::Error>,
    method: Method,
    path: &str,
) -> Request<Body> {
    match request {
        Ok(request) => request,
        Err(err) => panic!("build test request {method} {path}: {err}"),
    }
}

/// Fully seeded test world: accessible "Music" library (4 tracks, 3 albums,
/// 2 artists, embedded + sibling covers) and "Hidden" library (1 track) that a
/// member without a grant must never see, plus admin + member API keys.
pub struct Seeded {
    pub app: TestApp,
    pub music_root: PathBuf,
    pub music_lib: i64,
    pub hidden_lib: i64,
    pub admin_id: i64,
    pub admin_key: String,
    pub member_id: i64,
    pub member_key: String,
    pub dawn_id: i64,
    pub night_id: i64,
    pub first_id: i64,
    pub hidden_album_id: i64,
    pub ada_id: i64,
    pub beta_id: i64,
    pub gamma_id: i64,
    pub morning_id: i64,
    pub evening_id: i64,
    pub city_id: i64,
    pub first_track_id: i64,
    pub secret_id: i64,
    pub morning_audio_id: i64,
    pub secret_audio_id: i64,
    pub morning_path: PathBuf,
}

pub async fn seed_app() -> Seeded {
    let app = TestApp::new().await;
    let music_root = app.library_root("music");
    let hidden_root = app.library_root("hidden");
    seed_music_library(&music_root);
    seed_hidden_library(&hidden_root);
    let music_lib = app.insert_listen_library("Music", &music_root).await;
    let hidden_lib = app.insert_listen_library("Hidden", &hidden_root).await;

    let admin_id = app.insert_account("admin", "admin-pass-123", "admin").await;
    let admin_key = app
        .create_key(
            admin_id,
            &[ApiKeyScope::ReadListen, ApiKeyScope::WriteProgress],
        )
        .await;
    let member_id = app
        .insert_account("listener", "member-pass-123", "member")
        .await;
    let member_key = app
        .create_key(
            member_id,
            &[ApiKeyScope::ReadListen, ApiKeyScope::WriteProgress],
        )
        .await;
    app.grant(member_id, music_lib).await;

    app.scan_direct(music_lib).await;
    app.scan_direct(hidden_lib).await;

    let id_where = |sql: &'static str, value: &'static str| {
        let app = &app;
        async move {
            sqlx::query_scalar(sql)
                .bind(value)
                .fetch_one(app.state.db.library())
                .await
                .unwrap_or_else(|err| panic!("lookup {value}: {err}"))
        }
    };
    let dawn_id = id_where("SELECT id FROM listen_albums WHERE title = ?1", ALBUM_DAWN).await;
    let night_id = id_where("SELECT id FROM listen_albums WHERE title = ?1", ALBUM_NIGHT).await;
    let first_id = id_where("SELECT id FROM listen_albums WHERE title = ?1", ALBUM_FIRST).await;
    let hidden_album_id = id_where(
        "SELECT id FROM listen_albums WHERE title = ?1",
        ALBUM_HIDDEN,
    )
    .await;
    let ada_id = id_where("SELECT id FROM listen_artists WHERE name = ?1", ARTIST_ADA).await;
    let beta_id = id_where("SELECT id FROM listen_artists WHERE name = ?1", ARTIST_BETA).await;
    let gamma_id = id_where(
        "SELECT id FROM listen_artists WHERE name = ?1",
        ARTIST_GAMMA,
    )
    .await;
    let morning_id = id_where(
        "SELECT id FROM listen_tracks WHERE title = ?1",
        TITLE_MORNING,
    )
    .await;
    let evening_id = id_where(
        "SELECT id FROM listen_tracks WHERE title = ?1",
        TITLE_EVENING,
    )
    .await;
    let city_id = id_where("SELECT id FROM listen_tracks WHERE title = ?1", TITLE_CITY).await;
    let first_track_id =
        id_where("SELECT id FROM listen_tracks WHERE title = ?1", TITLE_FIRST).await;
    let secret_id = id_where(
        "SELECT id FROM listen_tracks WHERE title = ?1",
        TITLE_SECRET,
    )
    .await;
    let audio_where = |sql: &'static str, value: i64| {
        let app = &app;
        async move {
            sqlx::query_scalar(sql)
                .bind(value)
                .fetch_one(app.state.db.library())
                .await
                .unwrap_or_else(|err| panic!("audio lookup {value}: {err}"))
        }
    };
    let morning_audio_id = audio_where(
        "SELECT id FROM listen_audio_files WHERE track_id = ?1 ORDER BY id LIMIT 1",
        morning_id,
    )
    .await;
    let secret_audio_id = audio_where(
        "SELECT id FROM listen_audio_files WHERE track_id = ?1 ORDER BY id LIMIT 1",
        secret_id,
    )
    .await;
    let morning_path = music_root.join("Ada/Dawn/01 Morning Light.flac");
    Seeded {
        app,
        music_root,
        music_lib,
        hidden_lib,
        admin_id,
        admin_key,
        member_id,
        member_key,
        dawn_id,
        night_id,
        first_id,
        hidden_album_id,
        ada_id,
        beta_id,
        gamma_id,
        morning_id,
        evening_id,
        city_id,
        first_track_id,
        secret_id,
        morning_audio_id,
        secret_audio_id,
        morning_path,
    }
}
