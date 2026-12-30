use super::*;

#[test]
fn lz4_round_trip_and_caps() {
    let sample = serde_json::json!({
        "watch": (0..20).map(|i| serde_json::json!({
            "item_id": i,
            "position_ms": i * 15000,
            "duration_ms": 1_800_000,
            "watched": false,
            "client_updated_at": 1_700_000_000_000i64 + i,
        })).collect::<Vec<_>>()
    });
    let raw = serde_json::to_vec(&sample).unwrap_or_default();
    let compressed = lz4_flex::compress_prepend_size(&raw);
    assert!(compressed.len() < raw.len());
    let restored = decompress_lz4_capped(&compressed, SYNC_MAX_DECOMPRESSED_BYTES);
    assert_eq!(restored.ok(), Some(raw));

    // Truncated input rejected.
    assert!(decompress_lz4_capped(&[1, 2], SYNC_MAX_DECOMPRESSED_BYTES).is_err());

    // Bomb-size prefix rejected before allocation.
    let mut bomb = (SYNC_MAX_DECOMPRESSED_BYTES as u32 + 1)
        .to_le_bytes()
        .to_vec();
    bomb.extend_from_slice(&[0, 0, 0, 0]);
    let err = decompress_lz4_capped(&bomb, SYNC_MAX_DECOMPRESSED_BYTES);
    assert!(err.is_err());
    if let Err(e) = err {
        assert_eq!(e.code, ErrorCode::PayloadTooLarge);
    }
}

#[tokio::test]
async fn apply_read_batch_rejects_non_finite_pct_as_invalid() {
    let root = std::env::temp_dir().join(format!(
        "vundabar-sync-nan-test-{}-{}",
        std::process::id(),
        now_ms()
    ));
    let _ = std::fs::create_dir_all(&root);
    let cfg = match crate::config::Config::for_test_root(&root) {
        Ok(c) => c,
        Err(err) => panic!("test config: {err}"),
    };
    let trace = crate::startup_trace::StartupTrace::new(false);
    let state = match crate::state::build_state(cfg, &trace).await {
        Ok(s) => s,
        Err(err) => panic!("build state: {err}"),
    };
    let now = now_ms();
    let account_res = sqlx::query(
        "INSERT INTO accounts (username, password_hash, role, disabled, created_at)
         VALUES ('reader', 'hash', 'admin', 0, ?1)",
    )
    .bind(now)
    .execute(state.db.library())
    .await;
    let account_id = match account_res {
        Ok(r) => r.last_insert_rowid(),
        Err(err) => panic!("insert account: {err}"),
    };
    let work_res = sqlx::query(
        "INSERT INTO read_works (library_id, kind, format, title, sort_title, added_at, updated_at)
         VALUES (NULL, 'manga', 'cbz', 'Work', 'Work', ?1, ?1)",
    )
    .bind(now)
    .execute(state.db.library())
    .await;
    let work_id = match work_res {
        Ok(r) => r.last_insert_rowid(),
        Err(err) => panic!("insert work: {err}"),
    };
    let auth = AuthContext {
        account: vundabar_types::AccountDto {
            id: account_id,
            username: "reader".to_owned(),
            role: vundabar_types::AccountRole::Admin,
            disabled: false,
            created_at: now,
        },
        credential: crate::auth::acl::Credential::Session {
            session_id: 1,
            csrf_token: "csrf".to_owned(),
        },
        scopes: ApiKeyScope::all().to_vec(),
    };
    let entries = vec![
        SyncReadEntry {
            work_id,
            update: vundabar_types::ReadProgressUpdate {
                chapter_idx: Some(1),
                block_idx: None,
                char_offset: None,
                pct: Some(f64::NAN),
                page_idx: None,
                client_updated_at: Some(now),
                force_reset: None,
            },
        },
        SyncReadEntry {
            work_id,
            update: vundabar_types::ReadProgressUpdate {
                chapter_idx: Some(1),
                block_idx: None,
                char_offset: None,
                pct: Some(f64::INFINITY),
                page_idx: None,
                client_updated_at: Some(now),
                force_reset: None,
            },
        },
    ];
    let mut tx = match state.db.library().begin_with("BEGIN IMMEDIATE").await {
        Ok(tx) => tx,
        Err(err) => panic!("begin tx: {err}"),
    };
    let outcome = apply_read_batch(&mut tx, &auth, true, &[], &entries, now).await;
    let (outcomes, wrote_any) = match outcome {
        Ok(pair) => pair,
        Err(err) => panic!("apply_read_batch: {err}"),
    };
    let _ = tx.commit().await;
    assert!(!wrote_any);
    assert_eq!(outcomes.len(), 2);
    assert_eq!(outcomes[0].status, SyncEntryStatus::Invalid);
    assert_eq!(outcomes[1].status, SyncEntryStatus::Invalid);
    assert!(outcomes[0].progress.is_none());
    assert!(outcomes[1].progress.is_none());

    state.db.shutdown().await;
    let _ = std::fs::remove_dir_all(&root);
}
