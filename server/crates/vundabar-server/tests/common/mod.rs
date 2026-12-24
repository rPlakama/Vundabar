//! Shared integration-test harness for the Vundabar server.
//!
//! Each `TestApp` gets its own temp data/cache/transcode directory and an Axum
//! `Router` built through the exact production `build_state` + `build_app`
//! path. Requests go through `tower::ServiceExt::oneshot` (no TCP) except SSE /
//! real-HTTP tests which use `spawn_http`.
//!
//! Admin helpers (`setup_admin`, `insert_library`, `grant_access`) exist so
//! Watch/Read/Admin/Security test files can focus on their domain.

#![allow(
    dead_code,
    reason = "shared test harness used by multiple integration test binaries"
)]

use std::net::SocketAddr;
use std::sync::Arc;

use axum::Router;
use axum::body::Body;
use axum::http::{HeaderMap, Method, Request, StatusCode};
use bytes::Bytes;
use http_body_util::BodyExt;
use serde::de::DeserializeOwned;
use tempfile::TempDir;
use tower::ServiceExt;
use vundabar_server::config::Config;
use vundabar_server::startup_trace::StartupTrace;
use vundabar_server::state::AppState;
use vundabar_server::{build_app, build_state};

/// One isolated server instance.
pub struct TestApp {
    pub state: Arc<AppState>,
    pub app: Router,
    pub dir: TempDir,
}

/// Raw response from a test request.
#[derive(Debug, Clone)]
pub struct TestResponse {
    pub status: StatusCode,
    pub headers: HeaderMap,
    pub body: Bytes,
}

impl TestResponse {
    /// Parse the body as JSON (panics with body context on failure).
    #[must_use]
    pub fn json<T: DeserializeOwned>(&self) -> T {
        match serde_json::from_slice::<T>(&self.body) {
            Ok(value) => value,
            Err(err) => panic!(
                "response body was not valid JSON ({err}): {}",
                String::from_utf8_lossy(&self.body)
            ),
        }
    }

    /// Parse as an untyped JSON value.
    #[must_use]
    pub fn json_value(&self) -> serde_json::Value {
        self.json()
    }

    /// Body as lossy UTF-8 text.
    #[must_use]
    pub fn text(&self) -> String {
        String::from_utf8_lossy(&self.body).into_owned()
    }

    /// Error code from the standard envelope, if present.
    #[must_use]
    pub fn error_code(&self) -> Option<String> {
        serde_json::from_slice::<serde_json::Value>(&self.body)
            .ok()
            .and_then(|v| {
                v.pointer("/error/code")
                    .and_then(|c| c.as_str())
                    .map(str::to_owned)
            })
    }

    /// Header value by name.
    #[must_use]
    pub fn header(&self, name: &str) -> Option<String> {
        self.headers
            .get(name)
            .and_then(|v| v.to_str().ok())
            .map(str::to_owned)
    }

    /// First `Set-Cookie` values.
    #[must_use]
    pub fn set_cookies(&self) -> Vec<String> {
        self.headers
            .get_all("set-cookie")
            .iter()
            .filter_map(|v| v.to_str().ok().map(str::to_owned))
            .collect()
    }
}

impl TestApp {
    /// Create an isolated app rooted in a fresh temp dir.
    pub async fn new() -> Self {
        let dir = match tempfile::tempdir() {
            Ok(dir) => dir,
            Err(err) => panic!("create temp dir: {err}"),
        };
        let config = match Config::for_test_root(dir.path()) {
            Ok(config) => config,
            Err(err) => panic!("test config: {err}"),
        };
        let trace = StartupTrace::new(false);
        let state = match build_state(config, &trace).await {
            Ok(state) => state,
            Err(err) => panic!("build test state: {err:#}"),
        };
        let app = build_app(Arc::clone(&state));
        Self { state, app, dir }
    }

    /// Create an isolated app with `allow_private_provider_endpoints = true`
    /// (for tests that run local mock AO3 / translation / metadata-provider
    /// servers on loopback; untrusted cover/artwork URLs stay strict).
    pub async fn new_with_private_endpoints() -> Self {
        let dir = match tempfile::tempdir() {
            Ok(dir) => dir,
            Err(err) => panic!("create temp dir: {err}"),
        };
        let mut config = match Config::for_test_root(dir.path()) {
            Ok(config) => config,
            Err(err) => panic!("test config: {err}"),
        };
        config.allow_private_provider_endpoints = true;
        let trace = StartupTrace::new(false);
        let state = match build_state(config, &trace).await {
            Ok(state) => state,
            Err(err) => panic!("build test state: {err:#}"),
        };
        let app = build_app(Arc::clone(&state));
        Self { state, app, dir }
    }

    /// Build an app with a custom YAML config; `root` is used for storage
    /// directories unless the YAML overrides them. Returns `None` if the
    /// config is rejected.
    pub async fn from_yaml(yaml: &str) -> Option<Self> {
        let dir = tempfile::tempdir().ok()?;
        let config = Config::from_yaml_and_env(Some(yaml), &|_| None).ok()?;
        let state = build_state(config, &StartupTrace::new(false)).await.ok()?;
        let app = build_app(Arc::clone(&state));
        Some(Self { state, app, dir })
    }

    /// Anonymous client bound to this app.
    #[must_use]
    pub fn client(&self) -> TestClient {
        TestClient {
            app: self.app.clone(),
            cookies: String::new(),
            csrf: String::new(),
            bearer: None,
            user_agent: Some("VundabarTests/1.0".to_owned()),
        }
    }

    /// Run first-run setup over HTTP and return an authenticated admin client.
    pub async fn setup_admin(&self, username: &str, password: &str) -> TestClient {
        let anonymous = self.client();
        let response = anonymous
            .post(
                "/api/v1/auth/setup",
                Some(serde_json::json!({
                    "username": username,
                    "password": password,
                })),
            )
            .await;
        assert_eq!(
            response.status,
            StatusCode::OK,
            "setup failed: {} {}",
            response.status,
            response.text()
        );
        let me: serde_json::Value = response.json();
        let csrf = me
            .get("csrf_token")
            .and_then(|v| v.as_str())
            .unwrap_or_default()
            .to_owned();
        let cookies = cookie_header_from(&response);
        assert!(!cookies.is_empty(), "setup must set session cookies");
        TestClient {
            app: self.app.clone(),
            cookies,
            csrf,
            bearer: None,
            user_agent: Some("VundabarTests/1.0".to_owned()),
        }
    }

    /// Log in an existing account over HTTP.
    pub async fn login(&self, username: &str, password: &str) -> TestClient {
        let anonymous = self.client();
        let response = anonymous
            .post(
                "/api/v1/auth/login",
                Some(serde_json::json!({
                    "username": username,
                    "password": password,
                })),
            )
            .await;
        assert_eq!(
            response.status,
            StatusCode::OK,
            "login failed: {} {}",
            response.status,
            response.text()
        );
        let me: serde_json::Value = response.json();
        let csrf = me
            .get("csrf_token")
            .and_then(|v| v.as_str())
            .unwrap_or_default()
            .to_owned();
        TestClient {
            app: self.app.clone(),
            cookies: cookie_header_from(&response),
            csrf,
            bearer: None,
            user_agent: Some("VundabarTests/1.0".to_owned()),
        }
    }

    /// Insert a library row directly (bypasses admin CRUD; admin tests exercise
    /// the HTTP path). `root_path` should be an existing readable directory for
    /// scan tests.
    pub async fn insert_library(
        &self,
        name: &str,
        space: &str,
        kind: &str,
        root_path: &str,
    ) -> i64 {
        let now = vundabar_server::db::now_ms();
        let result = sqlx::query(
            "INSERT INTO libraries (name, space, kind, root_path, options_json, declarative, created_at)
             VALUES (?1, ?2, ?3, ?4, '{}', 0, ?5)",
        )
        .bind(name)
        .bind(space)
        .bind(kind)
        .bind(root_path)
        .bind(now)
        .execute(self.state.db.library())
        .await;
        match result {
            Ok(done) => done.last_insert_rowid(),
            Err(err) => panic!("insert library {name}: {err}"),
        }
    }

    /// Create a library whose root is a fresh directory under the temp dir.
    pub async fn insert_library_with_dir(
        &self,
        name: &str,
        space: &str,
        kind: &str,
    ) -> (i64, std::path::PathBuf) {
        let safe: String = name
            .chars()
            .map(|c| if c.is_ascii_alphanumeric() { c } else { '_' })
            .collect();
        let root = self
            .dir
            .path()
            .join(format!("lib-{safe}-{}", vundabar_server::db::now_ms()));
        let _ = std::fs::create_dir_all(&root);
        let id = self
            .insert_library(name, space, kind, &root.to_string_lossy())
            .await;
        (id, root)
    }

    /// Grant an account access to a library directly.
    pub async fn grant_access(&self, account_id: i64, library_id: i64) {
        let result = sqlx::query(
            "INSERT OR IGNORE INTO account_library_access (account_id, library_id) VALUES (?1, ?2)",
        )
        .bind(account_id)
        .bind(library_id)
        .execute(self.state.db.library())
        .await;
        assert!(result.is_ok(), "grant access: {:?}", result.err());
    }

    /// Create a member account directly (bypasses admin API) and return its id.
    pub async fn insert_account(&self, username: &str, password: &str, role: &str) -> i64 {
        let hash = match vundabar_server::auth::password::hash_password(password) {
            Ok(hash) => hash,
            Err(err) => panic!("hash password: {err}"),
        };
        let now = vundabar_server::db::now_ms();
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

    /// Create a member over the Admin API and return its id + logged-in client.
    pub async fn create_member(
        &self,
        admin: &TestClient,
        username: &str,
        password: &str,
    ) -> (i64, TestClient) {
        let response = admin
            .post(
                "/api/v1/admin/users",
                Some(serde_json::json!({
                    "username": username,
                    "password": password,
                    "role": "member",
                    "library_ids": [],
                })),
            )
            .await;
        assert_eq!(
            response.status,
            StatusCode::OK,
            "create member failed: {} {}",
            response.status,
            response.text()
        );
        let value: serde_json::Value = response.json();
        let id = value.get("id").and_then(|v| v.as_i64()).unwrap_or_default();
        let client = self.login(username, password).await;
        (id, client)
    }

    /// Bind a real TCP listener for SSE/streaming tests. Returns the base URL
    /// (`http://127.0.0.1:<port>`) and a task handle to abort at test end.
    pub async fn spawn_http(&self) -> (String, tokio::task::JoinHandle<()>) {
        let listener = match tokio::net::TcpListener::bind("127.0.0.1:0").await {
            Ok(listener) => listener,
            Err(err) => panic!("bind test listener: {err}"),
        };
        let addr: SocketAddr = match listener.local_addr() {
            Ok(addr) => addr,
            Err(err) => panic!("listener addr: {err}"),
        };
        let app = self.app.clone();
        let handle = tokio::spawn(async move {
            let _ = axum::serve(listener, app).await;
        });
        (format!("http://127.0.0.1:{}", addr.port()), handle)
    }

    /// Gracefully close DB pools (optional; temp dir removal happens on drop).
    pub async fn shutdown(&self) {
        self.state.db.shutdown().await;
    }
}

/// Extract a `Cookie` request header value from a response's `Set-Cookie`s.
#[must_use]
pub fn cookie_header_from(response: &TestResponse) -> String {
    response
        .set_cookies()
        .iter()
        .filter_map(|cookie| cookie.split(';').next())
        .map(str::trim)
        .filter(|pair| !pair.is_empty() && !pair.ends_with('='))
        .collect::<Vec<_>>()
        .join("; ")
}

/// HTTP client bound to one app with optional cookie/CSRF/Bearer credentials.
#[derive(Debug, Clone)]
pub struct TestClient {
    pub app: Router,
    pub cookies: String,
    pub csrf: String,
    pub bearer: Option<String>,
    pub user_agent: Option<String>,
}

impl TestClient {
    /// Replace the cookie header (returns a clone; the original is unchanged).
    #[must_use]
    pub fn with_cookies(&self, cookies: impl AsRef<str>) -> Self {
        let mut client = self.clone();
        client.cookies = cookies.as_ref().to_owned();
        client
    }

    /// Clear the CSRF token (to test rejection).
    #[must_use]
    pub fn without_csrf(&self) -> Self {
        let mut client = self.clone();
        client.csrf.clear();
        client
    }

    /// Set a Bearer API key token.
    #[must_use]
    pub fn with_bearer(&self, token: impl AsRef<str>) -> Self {
        let mut client = self.clone();
        client.bearer = Some(token.as_ref().to_owned());
        client
    }

    /// Set a custom `User-Agent`.
    #[must_use]
    pub fn with_user_agent(&self, ua: impl AsRef<str>) -> Self {
        let mut client = self.clone();
        client.user_agent = Some(ua.as_ref().to_owned());
        client
    }

    /// Send a request with an optional JSON body.
    pub async fn request(
        &self,
        method: Method,
        path: &str,
        body: Option<serde_json::Value>,
    ) -> TestResponse {
        let mut builder = Request::builder().method(method.clone()).uri(path);
        if let Some(ua) = &self.user_agent {
            builder = builder.header("user-agent", ua);
        }
        if !self.cookies.is_empty() {
            builder = builder.header("cookie", &self.cookies);
        }
        if let Some(token) = &self.bearer {
            builder = builder.header("authorization", format!("Bearer {token}"));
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
        let request = match request {
            Ok(request) => request,
            Err(err) => panic!("build test request {method} {path}: {err}"),
        };
        let response = match self.app.clone().oneshot(request).await {
            Ok(response) => response,
            Err(err) => panic!("oneshot {path}: {err}"),
        };
        let status = response.status();
        let headers = response.headers().clone();
        let body = match response.into_body().collect().await {
            Ok(collected) => collected.to_bytes(),
            Err(err) => panic!("collect body {path}: {err}"),
        };
        TestResponse {
            status,
            headers,
            body,
        }
    }

    pub async fn get(&self, path: &str) -> TestResponse {
        self.request(Method::GET, path, None).await
    }

    pub async fn head(&self, path: &str) -> TestResponse {
        self.request(Method::HEAD, path, None).await
    }

    pub async fn post(&self, path: &str, body: Option<serde_json::Value>) -> TestResponse {
        self.request(Method::POST, path, body).await
    }

    pub async fn put(&self, path: &str, body: Option<serde_json::Value>) -> TestResponse {
        self.request(Method::PUT, path, body).await
    }

    pub async fn patch(&self, path: &str, body: Option<serde_json::Value>) -> TestResponse {
        self.request(Method::PATCH, path, body).await
    }

    pub async fn delete(&self, path: &str) -> TestResponse {
        self.request(Method::DELETE, path, None).await
    }
}
