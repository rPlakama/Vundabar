//! Vundabar Mobile Rust Core (`libvundabar_mobile_core.so`).
//!
//! Houses the in-house native Android video player engine (pure-Rust MKV/MP4/HLS
//! demuxers, deterministic seek/buffer/fallback state machine, subtitle cue
//! engine, and Android NDK `AMediaCodec` / `ANativeWindow` / `AAudio` bridge)
//! plus the offline SQLite WAL Watch download & progress sync backend.
//!
//! Jetpack Compose owns the UI; Kotlin communicates over the thin JNI layer in
//! [`jni_bridge`].

pub mod jni_bridge;
pub mod player;
pub mod store;

use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicI64, Ordering};

use once_cell::sync::OnceCell;
use parking_lot::Mutex;
use tokio::runtime::Runtime;

use crate::player::engine::RustPlayerEngine;
use crate::store::MobileStore;

/// Shared process-wide Tokio runtime and player/store handles for JNI callers.
pub struct MobileRuntime {
    pub rt: Runtime,
    pub store: Mutex<Option<Arc<MobileStore>>>,
    pub players: Mutex<HashMap<i64, Arc<RustPlayerEngine>>>,
    next_handle: AtomicI64,
}

static RUNTIME: OnceCell<Arc<MobileRuntime>> = OnceCell::new();

impl MobileRuntime {
    /// Return the global singleton runtime, creating it lazily on first use.
    pub fn global() -> Result<Arc<Self>, String> {
        RUNTIME
            .get_or_try_init(|| {
                let rt = tokio::runtime::Builder::new_multi_thread()
                    .worker_threads(4)
                    .enable_all()
                    .thread_name("vundabar-core")
                    .build()
                    .map_err(|err| format!("failed to build tokio runtime: {err}"))?;
                Ok(Arc::new(Self {
                    rt,
                    store: Mutex::new(None),
                    players: Mutex::new(HashMap::new()),
                    next_handle: AtomicI64::new(1),
                }))
            })
            .map(Arc::clone)
    }

    /// Initialize or reopen the SQLite WAL offline store under `db_path`.
    pub fn init_store(&self, db_path: PathBuf) -> Result<Arc<MobileStore>, String> {
        let store = Arc::new(MobileStore::open(&db_path).map_err(|e| e.to_string())?);
        *self.store.lock() = Some(Arc::clone(&store));
        Ok(store)
    }

    pub fn store(&self) -> Result<Arc<MobileStore>, String> {
        self.store
            .lock()
            .as_ref()
            .map(Arc::clone)
            .ok_or_else(|| "mobile store is not initialized".to_owned())
    }

    /// Allocate a new native player instance and return its opaque handle id.
    pub fn create_player(&self) -> i64 {
        let handle = self.next_handle.fetch_add(1, Ordering::Relaxed);
        let engine = Arc::new(RustPlayerEngine::with_runtime(self.rt.handle().clone()));
        self.players.lock().insert(handle, engine);
        handle
    }

    pub fn player(&self, handle: i64) -> Option<Arc<RustPlayerEngine>> {
        self.players.lock().get(&handle).map(Arc::clone)
    }

    pub fn destroy_player(&self, handle: i64) {
        if let Some(engine) = self.players.lock().remove(&handle) {
            engine.destroy();
        }
    }
}
