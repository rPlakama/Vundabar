//! Shared harness for 3-tier isolated external bridge integration tests.

#![allow(
    dead_code,
    clippy::unwrap_used,
    clippy::expect_used,
    reason = "shared integration test harness"
)]

use std::sync::Arc;
use std::time::Duration;

use axum::body::Body;
use axum::http::{Method, Request, StatusCode, header};
use http_body_util::BodyExt;
use serde_json::{Value, json};
use tokio::sync::watch;
use tower::ServiceExt;
use vundabar_external::config::{ExternalConfig, ListenMode};
use vundabar_internal::config::InternalConfig;

use crate::common::{self, TestApp};

pub struct BridgeHarness {
    pub app: TestApp,
    pub edge: axum::Router,
    pub internal_sock: std::path::PathBuf,
    pub ext_sock: std::path::PathBuf,
    shutdown_tx: watch::Sender<bool>,
    tasks: Vec<tokio::task::JoinHandle<()>>,
}

impl BridgeHarness {
    pub async fn start(allow_writes: bool, allow_subprocesses: bool) -> Self {
        Self::start_with_admin(allow_writes, allow_subprocesses, false).await
    }

    pub async fn start_with_admin(
        allow_writes: bool,
        allow_subprocesses: bool,
        allow_admin: bool,
    ) -> Self {
        let app = TestApp::new().await;
        let sock_dir = app.dir.path().join("sock");
        std::fs::create_dir_all(&sock_dir).expect("create sock dir");
        let internal_sock = sock_dir.join("internal.sock");
        let ext_sock = sock_dir.join("ext.sock");
        let http_sock = sock_dir.join("http.sock");
        // SAFETY: `geteuid(2)` is always safe to call and has no preconditions.
        let current_uid = unsafe { libc::geteuid() };

        let state = if allow_subprocesses || allow_admin {
            let mut cfg = (*app.state.config).clone();
            cfg.internal_rpc_allow_subprocesses = allow_subprocesses;
            cfg.internal_rpc_allow_admin = allow_admin;
            let trace = vundabar_server::startup_trace::StartupTrace::new(false);
            vundabar_server::build_state(cfg, &trace)
                .await
                .expect("rebuild state")
        } else {
            Arc::clone(&app.state)
        };

        let (shutdown_tx, shutdown_rx) = watch::channel(false);

        let mut rx_core = shutdown_rx.clone();
        let core_sock = internal_sock.clone();
        let core_task = tokio::spawn(async move {
            let stop = async move {
                while !*rx_core.borrow() {
                    if rx_core.changed().await.is_err() {
                        break;
                    }
                }
            };
            let _ = vundabar_server::internal_rpc::serve_internal_rpc(
                state,
                core_sock,
                current_uid,
                stop,
            )
            .await;
        });

        let mut rx_int = shutdown_rx;
        let int_cfg = InternalConfig {
            ext_socket: ext_sock.clone(),
            external_peer_uid: current_uid,
            internal_rpc_socket: internal_sock.clone(),
            allow_writes,
            allow_subprocesses,
            allow_admin,
            json_rpm: 600,
            media_rpm: 600,
            rate_burst: 100,
            max_streams_per_account: 4,
            max_streams_global: 16,
            auth_cache_ttl_secs: 15,
            auth_cache_max_entries: 64,
        };
        let int_task = tokio::spawn(async move {
            let stop = async move {
                while !*rx_int.borrow() {
                    if rx_int.changed().await.is_err() {
                        break;
                    }
                }
            };
            let _ = vundabar_internal::serve(int_cfg, stop).await;
        });

        // Wait until both sockets are bound and accepting.
        for _ in 0..100 {
            if internal_sock.exists() && ext_sock.exists() {
                break;
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }

        let ext_cfg = ExternalConfig {
            listen: ListenMode::Unix {
                socket: http_sock,
                mode: 0o660,
            },
            ext_socket: ext_sock.clone(),
            trust_x_real_ip: true,
            rate_limit_rpm: 600,
            rate_limit_burst: 100,
            rpc_timeout_secs: 10,
            allow_admin,
        };
        let edge = vundabar_external::build_app(&ext_cfg);

        Self {
            app,
            edge,
            internal_sock,
            ext_sock,
            shutdown_tx,
            tasks: vec![core_task, int_task],
        }
    }

    pub async fn edge_req_raw(
        &self,
        method: Method,
        uri: &str,
        bearer: Option<&str>,
        cookie: Option<&str>,
        body: Option<Value>,
    ) -> (StatusCode, bytes::Bytes, axum::http::HeaderMap) {
        let mut builder = Request::builder().method(method).uri(uri);
        if let Some(tok) = bearer {
            builder = builder.header(header::AUTHORIZATION, format!("Bearer {tok}"));
        }
        if let Some(c) = cookie {
            builder = builder.header(header::COOKIE, c);
        }
        let req = match body {
            Some(v) => builder
                .header(header::CONTENT_TYPE, "application/json")
                .body(Body::from(v.to_string()))
                .expect("build json req"),
            None => builder.body(Body::empty()).expect("build empty req"),
        };
        let resp = self.edge.clone().oneshot(req).await.expect("edge oneshot");
        let status = resp.status();
        let headers = resp.headers().clone();
        let bytes = resp
            .into_body()
            .collect()
            .await
            .expect("read body")
            .to_bytes();
        (status, bytes, headers)
    }

    pub async fn edge_req(
        &self,
        method: Method,
        uri: &str,
        bearer: Option<&str>,
        cookie: Option<&str>,
        body: Option<Value>,
    ) -> (StatusCode, Value, axum::http::HeaderMap) {
        let (status, bytes, headers) = self.edge_req_raw(method, uri, bearer, cookie, body).await;
        let json = serde_json::from_slice(&bytes).unwrap_or(Value::Null);
        (status, json, headers)
    }

    pub async fn shutdown(self) {
        let _ = self.shutdown_tx.send(true);
        for t in self.tasks {
            let _ = t.await;
        }
        self.app.shutdown().await;
    }
}

pub async fn seed_watch_and_read(app: &TestApp) -> (i64, i64, i64, i64, i64, i64) {
    let db = app.state.db.library();
    let watch_lib_allowed: i64 = sqlx::query_scalar(
        "INSERT INTO libraries (name, space, kind, root_path, options_json, declarative, created_at)
         VALUES ('AllowedWatch', 'watch', 'films', '/secret/watch/allowed', '{}', 0, 1) RETURNING id",
    )
    .fetch_one(db)
    .await
    .expect("insert watch lib 1");

    let watch_lib_denied: i64 = sqlx::query_scalar(
        "INSERT INTO libraries (name, space, kind, root_path, options_json, declarative, created_at)
         VALUES ('DeniedWatch', 'watch', 'films', '/secret/watch/denied', '{}', 0, 1) RETURNING id",
    )
    .fetch_one(db)
    .await
    .expect("insert watch lib 2");

    let read_lib_allowed: i64 = sqlx::query_scalar(
        "INSERT INTO libraries (name, space, kind, root_path, options_json, declarative, created_at)
         VALUES ('AllowedRead', 'read', 'books', '/secret/read/allowed', '{}', 0, 1) RETURNING id",
    )
    .fetch_one(db)
    .await
    .expect("insert read lib");

    let item_allowed: i64 = sqlx::query_scalar(
        "INSERT INTO watch_items (library_id, kind, title, sort_title, duration_ms, added_at, updated_at)
         VALUES (?1, 'film', 'Allowed Film', 'allowed film', 100000, 1, 1) RETURNING id",
    )
    .bind(watch_lib_allowed)
    .fetch_one(db)
    .await
    .expect("insert allowed item");

    let item_denied: i64 = sqlx::query_scalar(
        "INSERT INTO watch_items (library_id, kind, title, sort_title, duration_ms, added_at, updated_at)
         VALUES (?1, 'film', 'Denied Film', 'denied film', 100000, 1, 1) RETURNING id",
    )
    .bind(watch_lib_denied)
    .fetch_one(db)
    .await
    .expect("insert denied item");

    let media_file_id: i64 = sqlx::query_scalar(
        "INSERT INTO watch_media_files (item_id, library_id, fs_path, fs_size, fs_mtime_ns, container, duration_ms, probe_version, probed_at)
         VALUES (?1, ?2, '/secret/watch/allowed/movie.mkv', 1024, 1, 'mkv', 100000, 1, 1) RETURNING id",
    )
    .bind(item_allowed)
    .bind(watch_lib_allowed)
    .fetch_one(db)
    .await
    .expect("insert media file");

    let pdf_work: i64 = sqlx::query_scalar(
        "INSERT INTO read_works (library_id, kind, format, title, sort_title, fs_path, fs_size, fs_mtime_ns, page_count, added_at, updated_at)
         VALUES (?1, 'book', 'pdf', 'Uncached PDF', 'uncached pdf', '/secret/read/allowed/book.pdf', 1024, 1, 5, 1, 1) RETURNING id",
    )
    .bind(read_lib_allowed)
    .fetch_one(db)
    .await
    .expect("insert pdf work");

    (
        watch_lib_allowed,
        read_lib_allowed,
        item_allowed,
        item_denied,
        media_file_id,
        pdf_work,
    )
}

pub async fn create_key_via_http(
    client: &common::TestClient,
    name: &str,
    scopes: &[&str],
    allow_external: bool,
) -> (StatusCode, Value) {
    let resp = client
        .post(
            "/api/v1/auth/api-keys",
            Some(json!({
                "name": name,
                "scopes": scopes,
                "allow_external": allow_external,
            })),
        )
        .await;
    (resp.status, resp.json_value())
}
