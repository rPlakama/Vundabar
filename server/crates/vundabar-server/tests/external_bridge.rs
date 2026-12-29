//! End-to-end security test suite for Vundabar's 3-tier isolated external bridge:
//! `vundabar-external` <-> `vundabar-internal` <-> `vundabar-server`.

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    reason = "integration tests use unwrap/expect for readable assertions"
)]

#[path = "common/mod.rs"]
mod common;

use std::sync::Arc;
use std::time::Duration;

use axum::body::Body;
use axum::http::{Method, Request, StatusCode, header};
use common::TestApp;
use http_body_util::BodyExt;
use serde_json::{Value, json};
use tokio::net::UnixStream;
use tokio::sync::watch;
use tower::ServiceExt;
use vundabar_bridge_proto::{
    ExternalEnvelope, ExternalRequest, InternalRpcRequest, InternalRpcResponse, RpcResponse,
    read_control_frame, write_control_frame,
};
use vundabar_external::config::{ExternalConfig, ListenMode};
use vundabar_internal::config::InternalConfig;

struct BridgeHarness {
    app: TestApp,
    edge: axum::Router,
    internal_sock: std::path::PathBuf,
    ext_sock: std::path::PathBuf,
    shutdown_tx: watch::Sender<bool>,
    tasks: Vec<tokio::task::JoinHandle<()>>,
}

impl BridgeHarness {
    async fn start(allow_writes: bool, allow_subprocesses: bool) -> Self {
        Self::start_with_admin(allow_writes, allow_subprocesses, false).await
    }

    async fn start_with_admin(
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

    async fn edge_req(
        &self,
        method: Method,
        uri: &str,
        bearer: Option<&str>,
        cookie: Option<&str>,
        body: Option<Value>,
    ) -> (StatusCode, Value, axum::http::HeaderMap) {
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
        let json = serde_json::from_slice(&bytes).unwrap_or(Value::Null);
        (status, json, headers)
    }

    async fn shutdown(self) {
        let _ = self.shutdown_tx.send(true);
        for t in self.tasks {
            let _ = t.await;
        }
        self.app.shutdown().await;
    }
}

async fn seed_watch_and_read(app: &TestApp) -> (i64, i64, i64, i64, i64, i64) {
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

async fn create_key_via_http(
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

#[tokio::test]
async fn external_bridge_security_invariants_read_only() {
    let h = BridgeHarness::start(false, false).await;
    let admin = h.app.setup_admin("admin", "AdminPass123!").await;
    let (watch_lib, read_lib, item_allowed, _item_denied, media_file_id, pdf_work) =
        seed_watch_and_read(&h.app).await;

    // Create member granted only watch_lib and read_lib.
    let create_user = admin
        .post(
            "/api/v1/admin/users",
            Some(json!({
                "username": "alice",
                "password": "AlicePassword123!",
                "role": "member",
                "library_ids": [watch_lib, read_lib],
            })),
        )
        .await;
    assert_eq!(create_user.status, StatusCode::OK);
    let alice = h.app.login("alice", "AlicePassword123!").await;

    // 1. Admin scope lockout: cannot mint allow_external key with admin scope
    // when allow_admin = false (for either admin or member accounts).
    let (st, _) = create_key_via_http(&admin, "adm-ext-admin", &["admin"], true).await;
    assert_eq!(st, StatusCode::UNPROCESSABLE_ENTITY);
    let (st, _) = create_key_via_http(&alice, "mem-adm-scope", &["admin"], true).await;
    assert_eq!(st, StatusCode::UNPROCESSABLE_ENTITY);

    // Non-admin-scoped external key on an admin account IS allowed, sees its
    // libraries without leaking root_path, and cannot reach admin endpoints.
    let (st, adm_scoped_ext_json) = create_key_via_http(
        &admin,
        "adm-ext-media",
        &["read:watch", "read:read", "write:progress"],
        true,
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    let adm_scoped_ext_token = adm_scoped_ext_json["token"]
        .as_str()
        .expect("adm scoped ext token");
    let (st, adm_ext_libs, _) = h
        .edge_req(
            Method::GET,
            "/api/v1/watch/libraries",
            Some(adm_scoped_ext_token),
            None,
            None,
        )
        .await;
    assert_eq!(st, StatusCode::OK);
    assert!(!adm_ext_libs.to_string().contains("root_path"));
    let (st, _, _) = h
        .edge_req(
            Method::GET,
            "/api/v1/admin/overview",
            Some(adm_scoped_ext_token),
            None,
            None,
        )
        .await;
    assert_eq!(st, StatusCode::NOT_FOUND);

    // Mint normal admin keys (allow_external = false) and confirm rejected on bridge.
    let (st, adm_key_json) =
        create_key_via_http(&admin, "adm-lan", &["read:watch", "admin"], false).await;
    assert_eq!(st, StatusCode::OK);
    let adm_token = adm_key_json["token"].as_str().expect("adm token");

    let (st, adm_no_scope_json) =
        create_key_via_http(&admin, "adm-ro", &["read:watch"], false).await;
    assert_eq!(st, StatusCode::OK);
    let adm_ro_token = adm_no_scope_json["token"].as_str().expect("adm ro token");

    // Cookie-only request must be rejected with 401 before IPC.
    let (st, _, _) = h
        .edge_req(
            Method::GET,
            "/api/v1/watch/libraries",
            None,
            Some("vundabar_session=fake"),
            None,
        )
        .await;
    assert_eq!(st, StatusCode::UNAUTHORIZED);

    for tok in [adm_token, adm_ro_token] {
        let (st, _, _) = h
            .edge_req(
                Method::GET,
                "/api/v1/watch/libraries",
                Some(tok),
                None,
                None,
            )
            .await;
        assert_eq!(st, StatusCode::FORBIDDEN);
    }

    // 2. Opt-in enforcement: member key with allow_external = false works on LAN, denied on bridge.
    let (st, lan_json) = create_key_via_http(&alice, "alice-lan", &["read:watch"], false).await;
    assert_eq!(st, StatusCode::OK);
    let alice_lan_token = lan_json["token"].as_str().expect("alice lan token");
    let lan_check = h
        .app
        .client()
        .with_bearer(alice_lan_token)
        .get("/api/v1/watch/libraries")
        .await;
    assert_eq!(lan_check.status, StatusCode::OK);
    let (st, _, _) = h
        .edge_req(
            Method::GET,
            "/api/v1/watch/libraries",
            Some(alice_lan_token),
            None,
            None,
        )
        .await;
    assert_eq!(st, StatusCode::FORBIDDEN);

    // Mint opted-in external member key.
    let (st, ext_json) = create_key_via_http(
        &alice,
        "alice-ext",
        &["read:watch", "read:read", "write:progress"],
        true,
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    let ext_token = ext_json["token"].as_str().expect("alice ext token");

    // Health exposes minimal {"status":"ok"} only + security headers.
    let (st, health_body, hdrs) = h
        .edge_req(Method::GET, "/api/v1/health", None, None, None)
        .await;
    assert_eq!(st, StatusCode::OK);
    assert_eq!(health_body, json!({ "status": "ok" }));
    assert_eq!(
        hdrs.get(header::X_CONTENT_TYPE_OPTIONS)
            .and_then(|v| v.to_str().ok()),
        Some("nosniff")
    );
    assert_eq!(
        hdrs.get(header::X_FRAME_OPTIONS)
            .and_then(|v| v.to_str().ok()),
        Some("DENY")
    );

    // 3. Unmounted surface returns 404.
    for path in [
        "/",
        "/api/v1/admin/overview",
        "/api/v1/auth/login",
        "/api/v1/auth/setup",
        "/api/v1/metadata/cover-proxy",
        "/api/v1/read/ao3/search",
        "/api/v1/read/translations/prefs",
    ] {
        let (st, _, _) = h
            .edge_req(Method::GET, path, Some(ext_token), None, None)
            .await;
        assert_eq!(st, StatusCode::NOT_FOUND, "path {path} must be 404");
    }

    // 4. Path traversal / smuggling rejected locally with 400.
    for bad_path in [
        "/api/v1/watch/../admin/backup",
        "/api/v1/read/works/1/resources/%2e%2e/secret",
    ] {
        let (st, _, _) = h
            .edge_req(Method::GET, bad_path, Some(ext_token), None, None)
            .await;
        assert!(
            matches!(st, StatusCode::BAD_REQUEST | StatusCode::NOT_FOUND),
            "bad path {bad_path} got {st}"
        );
    }

    // 5. DTO sanitization: no `root_path` field in Watch or Read libraries.
    for lib_path in ["/api/v1/watch/libraries", "/api/v1/read/libraries"] {
        let (st, body, _) = h
            .edge_req(Method::GET, lib_path, Some(ext_token), None, None)
            .await;
        assert_eq!(st, StatusCode::OK, "{lib_path} body={body}");
        assert!(
            !body.to_string().contains("root_path"),
            "{lib_path} leaked root_path: {body}"
        );
        assert!(
            !body.to_string().contains("/secret/"),
            "{lib_path} leaked filesystem path: {body}"
        );
    }

    // 6. Write gate: allow_writes = false denies progress update even with write:progress scope.
    let (st, _, _) = h
        .edge_req(
            Method::POST,
            &format!("/api/v1/watch/items/{item_allowed}/progress"),
            Some(ext_token),
            None,
            Some(json!({ "position_ms": 12000 })),
        )
        .await;
    assert_eq!(st, StatusCode::FORBIDDEN);

    // 7. Zero subprocesses on cache miss: uncached subtitle & PDF page return 503.
    let (st, _, _) = h
        .edge_req(
            Method::GET,
            &format!("/api/v1/watch/subtitles/{media_file_id}/0"),
            Some(ext_token),
            None,
            None,
        )
        .await;
    assert_eq!(st, StatusCode::SERVICE_UNAVAILABLE);

    let (st, _, _) = h
        .edge_req(
            Method::GET,
            &format!("/api/v1/read/works/{pdf_work}/pages/0"),
            Some(ext_token),
            None,
            None,
        )
        .await;
    assert_eq!(st, StatusCode::SERVICE_UNAVAILABLE);

    // 8. Admin kill-switch revokes all external keys while preserving LAN keys.
    let kill = admin.delete("/api/v1/admin/api-keys/external").await;
    assert_eq!(kill.status, StatusCode::OK);
    assert_eq!(kill.json_value()["revoked"].as_u64(), Some(2));
    let lan_still_ok = h
        .app
        .client()
        .with_bearer(alice_lan_token)
        .get("/api/v1/watch/libraries")
        .await;
    assert_eq!(lan_still_ok.status, StatusCode::OK);

    // Ensure sockets exist and clean shutdown succeeds.
    assert!(h.internal_sock.exists());
    assert!(h.ext_sock.exists());
    h.shutdown().await;
}

#[tokio::test]
async fn external_bridge_write_gate_and_acl_enforcement() {
    let h = BridgeHarness::start(true, false).await;
    let admin = h.app.setup_admin("admin", "AdminPass123!").await;
    let (watch_lib, _read_lib, item_allowed, item_denied, _mf, _pdf) =
        seed_watch_and_read(&h.app).await;

    let _ = admin
        .post(
            "/api/v1/admin/users",
            Some(json!({
                "username": "bob",
                "password": "BobPassword123!",
                "role": "member",
                "library_ids": [watch_lib],
            })),
        )
        .await;
    let bob = h.app.login("bob", "BobPassword123!").await;
    let (st, ext_json) =
        create_key_via_http(&bob, "bob-ext", &["read:watch", "write:progress"], true).await;
    assert_eq!(st, StatusCode::OK);
    let tok = ext_json["token"].as_str().expect("bob ext token");

    // Granted library succeeds.
    let (st, body, _) = h
        .edge_req(
            Method::POST,
            &format!("/api/v1/watch/items/{item_allowed}/progress"),
            Some(tok),
            None,
            Some(json!({ "position_ms": 5000 })),
        )
        .await;
    assert_eq!(st, StatusCode::OK, "body={body}");
    assert_eq!(body["position_ms"].as_i64(), Some(5000));

    // Ungranted library denied with 403.
    let (st, _, _) = h
        .edge_req(
            Method::POST,
            &format!("/api/v1/watch/items/{item_denied}/progress"),
            Some(tok),
            None,
            Some(json!({ "position_ms": 5000 })),
        )
        .await;
    assert_eq!(st, StatusCode::FORBIDDEN);

    h.shutdown().await;
}

#[tokio::test]
async fn so_peercred_rejects_mismatched_uid_on_both_sockets() {
    let app = TestApp::new().await;
    let sock_dir = app.dir.path().join("peercred");
    std::fs::create_dir_all(&sock_dir).expect("create sock dir");
    let internal_sock = sock_dir.join("internal.sock");
    let ext_sock = sock_dir.join("ext.sock");
    // SAFETY: `geteuid(2)` is always safe to call and has no preconditions.
    let wrong_uid = unsafe { libc::geteuid() }.wrapping_add(10_000);

    let (tx, rx) = watch::channel(false);
    let mut rx1 = rx.clone();
    let s1 = internal_sock.clone();
    let state = Arc::clone(&app.state);
    let t1 = tokio::spawn(async move {
        let stop = async move {
            while !*rx1.borrow() {
                if rx1.changed().await.is_err() {
                    break;
                }
            }
        };
        let _ = vundabar_server::internal_rpc::serve_internal_rpc(state, s1, wrong_uid, stop).await;
    });

    let mut rx2 = rx;
    let int_cfg = InternalConfig {
        ext_socket: ext_sock.clone(),
        external_peer_uid: wrong_uid,
        internal_rpc_socket: internal_sock.clone(),
        allow_writes: false,
        allow_admin: false,
        json_rpm: 60,
        media_rpm: 60,
        rate_burst: 10,
        max_streams_per_account: 2,
        max_streams_global: 4,
        auth_cache_ttl_secs: 15,
        auth_cache_max_entries: 32,
    };
    let t2 = tokio::spawn(async move {
        let stop = async move {
            while !*rx2.borrow() {
                if rx2.changed().await.is_err() {
                    break;
                }
            }
        };
        let _ = vundabar_internal::serve(int_cfg, stop).await;
    });

    for _ in 0..100 {
        if internal_sock.exists() && ext_sock.exists() {
            break;
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
    }

    // Attempting to send Health over either socket must fail immediately (connection closed).
    let mut s_int = UnixStream::connect(&internal_sock)
        .await
        .expect("connect int");
    let _ = write_control_frame(
        &mut s_int,
        &InternalRpcRequest::Call {
            caller: None,
            request: Box::new(ExternalRequest::Health),
        },
    )
    .await;
    let res: Result<InternalRpcResponse, _> = read_control_frame(&mut s_int).await;
    assert!(res.is_err(), "internal.sock must drop mismatched peer UID");

    let mut s_ext = UnixStream::connect(&ext_sock).await.expect("connect ext");
    let _ = write_control_frame(
        &mut s_ext,
        &ExternalEnvelope {
            bearer_token: None,
            request: ExternalRequest::Health,
        },
    )
    .await;
    let res2: Result<RpcResponse, _> = read_control_frame(&mut s_ext).await;
    assert!(res2.is_err(), "ext.sock must drop mismatched peer UID");

    let _ = tx.send(true);
    let _ = t1.await;
    let _ = t2.await;
    app.shutdown().await;
}

#[tokio::test]
async fn external_bridge_opt_in_admin_surface() {
    let h = BridgeHarness::start_with_admin(false, false, true).await;
    let (watch_lib, _read_lib, _ia, _id, _mf, _pdf) = seed_watch_and_read(&h.app).await;

    // Seed admin directly with allow_admin enabled on `state.config`.
    let db = &h.app.state.db;
    let pw = vundabar_server::auth::password::hash_password("AdminPass123!").expect("hash");
    let admin_acct = vundabar_server::auth::accounts::insert_account(
        db,
        "admin",
        &pw,
        vundabar_types::AccountRole::Admin,
    )
    .await
    .expect("insert admin");
    let member_acct = vundabar_server::auth::accounts::insert_account(
        db,
        "carol",
        &pw,
        vundabar_types::AccountRole::Member,
    )
    .await
    .expect("insert member");
    h.app.grant_access(member_acct.id, watch_lib).await;

    // Member still cannot hold admin scope on external key.
    let mem_adm_err = vundabar_server::auth::api_keys::create_api_key(
        db,
        member_acct.id,
        "mem-adm",
        &[vundabar_types::ApiKeyScope::Admin],
        true,
        true,
    )
    .await;
    assert!(mem_adm_err.is_err());

    let member_key = vundabar_server::auth::api_keys::create_api_key(
        db,
        member_acct.id,
        "mem-ext",
        &[vundabar_types::ApiKeyScope::ReadWatch],
        true,
        true,
    )
    .await
    .expect("member ext key");

    let admin_no_scope = vundabar_server::auth::api_keys::create_api_key(
        db,
        admin_acct.id,
        "adm-noscope",
        &[vundabar_types::ApiKeyScope::ReadWatch],
        true,
        true,
    )
    .await
    .expect("admin ro ext key");

    let admin_key = vundabar_server::auth::api_keys::create_api_key(
        db,
        admin_acct.id,
        "adm-full",
        &[vundabar_types::ApiKeyScope::Admin],
        true,
        true,
    )
    .await
    .expect("admin full ext key");

    // Member and admin-without-admin-scope are denied on /api/v1/admin/overview.
    for tok in [&member_key.token, &admin_no_scope.token] {
        let (st, _, _) = h
            .edge_req(Method::GET, "/api/v1/admin/overview", Some(tok), None, None)
            .await;
        assert_eq!(st, StatusCode::FORBIDDEN);
    }

    // Opted-in admin key with `admin` scope reaches full admin surface.
    for path in [
        "/api/v1/admin/overview",
        "/api/v1/admin/libraries",
        "/api/v1/admin/users",
        "/api/v1/admin/settings",
        "/api/v1/admin/tasks",
        "/api/v1/admin/activity",
        "/api/v1/admin/backup",
    ] {
        let (st, body, _) = h
            .edge_req(Method::GET, path, Some(&admin_key.token), None, None)
            .await;
        assert_eq!(st, StatusCode::OK, "admin path {path} body={body}");
    }

    // Admin libraries response preserves root_path when allow_admin = true.
    let (st, libs, _) = h
        .edge_req(
            Method::GET,
            "/api/v1/admin/libraries",
            Some(&admin_key.token),
            None,
            None,
        )
        .await;
    assert_eq!(st, StatusCode::OK);
    assert!(libs.to_string().contains("root_path"));

    // Member Watch libraries call STILL strips root_path even when allow_admin = true.
    let (st, mem_libs, _) = h
        .edge_req(
            Method::GET,
            "/api/v1/watch/libraries",
            Some(&member_key.token),
            None,
            None,
        )
        .await;
    assert_eq!(st, StatusCode::OK);
    assert!(!mem_libs.to_string().contains("root_path"));

    h.shutdown().await;
}
