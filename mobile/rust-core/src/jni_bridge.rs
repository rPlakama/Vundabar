//! Panic-free JNI exports bridging Kotlin (`RustPlayerBridge` +
//! `RustBackendBridge`) to the native Rust playback engine and SQLite backend.

use std::ffi::c_void;
use std::path::PathBuf;

use jni::JNIEnv;
use jni::objects::{JClass, JObject, JString};
use jni::sys::{jboolean, jfloat, jint, jlong, jstring};

use crate::MobileRuntime;
use crate::player::OpenMediaRequest;
use crate::store::StartDownloadRequest;

fn read_jstring(env: &mut JNIEnv<'_>, input: JString<'_>) -> Option<String> {
    if input.is_null() {
        return None;
    }
    env.get_string(&input).ok().map(Into::into)
}

fn return_jstring(env: &JNIEnv<'_>, value: &str) -> jstring {
    env.new_string(value)
        .map(|s| s.into_raw())
        .unwrap_or(std::ptr::null_mut())
}

// ---------------------------------------------------------------------------
// RustBackendBridge (`dev.vundabar.mobile.core.rust.RustBackendBridge`)
// ---------------------------------------------------------------------------

#[unsafe(no_mangle)]
pub extern "system" fn Java_dev_vundabar_mobile_core_rust_RustBackendBridge_nativeInitStore(
    mut env: JNIEnv<'_>,
    _class: JClass<'_>,
    db_path: JString<'_>,
) -> jboolean {
    let Some(path) = read_jstring(&mut env, db_path) else {
        return 0;
    };
    let Ok(rt) = MobileRuntime::global() else {
        return 0;
    };
    u8::from(rt.init_store(PathBuf::from(path)).is_ok())
}

#[unsafe(no_mangle)]
pub extern "system" fn Java_dev_vundabar_mobile_core_rust_RustBackendBridge_nativeListWatchDownloads(
    env: JNIEnv<'_>,
    _class: JClass<'_>,
) -> jstring {
    let json = MobileRuntime::global()
        .and_then(|rt| rt.store())
        .and_then(|s| s.list_downloads().map_err(|e| e.to_string()))
        .and_then(|list| serde_json::to_string(&list).map_err(|e| e.to_string()))
        .unwrap_or_else(|_| "[]".to_owned());
    return_jstring(&env, &json)
}

#[unsafe(no_mangle)]
pub extern "system" fn Java_dev_vundabar_mobile_core_rust_RustBackendBridge_nativeStartWatchDownload(
    mut env: JNIEnv<'_>,
    _class: JClass<'_>,
    request_json: JString<'_>,
) -> jstring {
    let Some(raw) = read_jstring(&mut env, request_json) else {
        return return_jstring(&env, r#"{"error":"missing request"}"#);
    };
    let res = serde_json::from_str::<StartDownloadRequest>(&raw)
        .map_err(|e| e.to_string())
        .and_then(|req| {
            let rt = MobileRuntime::global()?;
            let store = rt.store()?;
            rt.rt.block_on(store.run_download(req))
        });
    let json = match res {
        Ok(rec) => serde_json::to_string(&rec).unwrap_or_else(|_| "{}".to_owned()),
        Err(err) => serde_json::json!({ "error": err }).to_string(),
    };
    return_jstring(&env, &json)
}

#[unsafe(no_mangle)]
pub extern "system" fn Java_dev_vundabar_mobile_core_rust_RustBackendBridge_nativeDeleteWatchDownload(
    _env: JNIEnv<'_>,
    _class: JClass<'_>,
    item_id: jlong,
) -> jboolean {
    let ok = MobileRuntime::global()
        .and_then(|rt| rt.store())
        .and_then(|s| s.delete_download(item_id).map_err(|e| e.to_string()))
        .is_ok();
    u8::from(ok)
}

// ---------------------------------------------------------------------------
// RustPlayerBridge (`dev.vundabar.mobile.core.rust.RustPlayerBridge`)
// ---------------------------------------------------------------------------

#[unsafe(no_mangle)]
pub extern "system" fn Java_dev_vundabar_mobile_core_rust_RustPlayerBridge_nativeCreate(
    _env: JNIEnv<'_>,
    _class: JClass<'_>,
) -> jlong {
    MobileRuntime::global()
        .map(|rt| rt.create_player())
        .unwrap_or(0)
}

#[unsafe(no_mangle)]
pub extern "system" fn Java_dev_vundabar_mobile_core_rust_RustPlayerBridge_nativeSetSurface(
    env: JNIEnv<'_>,
    _class: JClass<'_>,
    handle: jlong,
    surface: JObject<'_>,
) {
    let Ok(rt) = MobileRuntime::global() else {
        return;
    };
    let Some(player) = rt.player(handle) else {
        return;
    };
    #[cfg(target_os = "android")]
    {
        let raw_win = if surface.is_null() {
            std::ptr::null_mut()
        } else {
            // SAFETY: `env` and `surface` are valid JNI references for the
            // duration of this call; the helper retains a new ANativeWindow
            // reference on success.
            unsafe {
                crate::player::ndk_ffi::native_window_from_surface(
                    env.get_raw().cast::<c_void>(),
                    surface.as_raw().cast::<c_void>(),
                )
            }
        };
        // SAFETY: `raw_win` is either null or freshly retained by
        // `ANativeWindow_fromSurface`; ownership transfers to the pipeline.
        unsafe { player.set_surface(raw_win) };
    }
    #[cfg(not(target_os = "android"))]
    {
        let _ = env;
        let ptr = if surface.is_null() {
            std::ptr::null_mut()
        } else {
            surface.as_raw().cast::<c_void>()
        };
        // SAFETY: Host stub does not dereference pointer.
        unsafe { player.set_surface(ptr) };
    }
}

#[unsafe(no_mangle)]
pub extern "system" fn Java_dev_vundabar_mobile_core_rust_RustPlayerBridge_nativeOpen(
    mut env: JNIEnv<'_>,
    _class: JClass<'_>,
    handle: jlong,
    request_json: JString<'_>,
) -> jboolean {
    let Some(raw) = read_jstring(&mut env, request_json) else {
        return 0;
    };
    let Ok(req) = serde_json::from_str::<OpenMediaRequest>(&raw) else {
        return 0;
    };
    let Ok(rt) = MobileRuntime::global() else {
        return 0;
    };
    let Some(player) = rt.player(handle) else {
        return 0;
    };
    player.open(rt.rt.handle(), req);
    1
}

/// Send one queue command JSON (`nativeQueueCommand`). Returns `true` only
/// when the command parsed and was applied; malformed commands never mutate
/// engine state.
#[unsafe(no_mangle)]
pub extern "system" fn Java_dev_vundabar_mobile_core_rust_RustPlayerBridge_nativeQueueCommand(
    mut env: JNIEnv<'_>,
    _class: JClass<'_>,
    handle: jlong,
    command_json: JString<'_>,
) -> jboolean {
    let Some(raw) = read_jstring(&mut env, command_json) else {
        return 0;
    };
    let ok = MobileRuntime::global()
        .ok()
        .and_then(|rt| rt.player(handle))
        .is_some_and(|player| player.queue_command(&raw));
    u8::from(ok)
}

#[unsafe(no_mangle)]
pub extern "system" fn Java_dev_vundabar_mobile_core_rust_RustPlayerBridge_nativePlay(
    _env: JNIEnv<'_>,
    _class: JClass<'_>,
    handle: jlong,
) {
    if let Ok(rt) = MobileRuntime::global()
        && let Some(player) = rt.player(handle)
    {
        player.play();
    }
}

#[unsafe(no_mangle)]
pub extern "system" fn Java_dev_vundabar_mobile_core_rust_RustPlayerBridge_nativePause(
    _env: JNIEnv<'_>,
    _class: JClass<'_>,
    handle: jlong,
) {
    if let Ok(rt) = MobileRuntime::global()
        && let Some(player) = rt.player(handle)
    {
        player.pause();
    }
}

#[unsafe(no_mangle)]
pub extern "system" fn Java_dev_vundabar_mobile_core_rust_RustPlayerBridge_nativeSeek(
    _env: JNIEnv<'_>,
    _class: JClass<'_>,
    handle: jlong,
    position_ms: jlong,
) {
    if let Ok(rt) = MobileRuntime::global()
        && let Some(player) = rt.player(handle)
    {
        player.seek_to(position_ms);
    }
}

#[unsafe(no_mangle)]
pub extern "system" fn Java_dev_vundabar_mobile_core_rust_RustPlayerBridge_nativeSetRate(
    _env: JNIEnv<'_>,
    _class: JClass<'_>,
    handle: jlong,
    rate: jfloat,
) {
    if let Ok(rt) = MobileRuntime::global()
        && let Some(player) = rt.player(handle)
    {
        player.set_rate(rate);
    }
}

#[unsafe(no_mangle)]
pub extern "system" fn Java_dev_vundabar_mobile_core_rust_RustPlayerBridge_nativeSetVolume(
    _env: JNIEnv<'_>,
    _class: JClass<'_>,
    handle: jlong,
    volume: jfloat,
) {
    if let Ok(rt) = MobileRuntime::global()
        && let Some(player) = rt.player(handle)
    {
        player.set_volume(volume);
    }
}

#[unsafe(no_mangle)]
pub extern "system" fn Java_dev_vundabar_mobile_core_rust_RustPlayerBridge_nativeSelectAudioTrack(
    _env: JNIEnv<'_>,
    _class: JClass<'_>,
    handle: jlong,
    track_number: jint,
) -> jboolean {
    let ok = MobileRuntime::global()
        .ok()
        .and_then(|rt| rt.player(handle))
        .is_some_and(|p| track_number >= 0 && p.select_audio_track(track_number as u32));
    u8::from(ok)
}

#[unsafe(no_mangle)]
pub extern "system" fn Java_dev_vundabar_mobile_core_rust_RustPlayerBridge_nativeLoadSubtitles(
    mut env: JNIEnv<'_>,
    _class: JClass<'_>,
    handle: jlong,
    track_number: jint,
    raw_text: JString<'_>,
) {
    let text = read_jstring(&mut env, raw_text);
    if let Ok(rt) = MobileRuntime::global()
        && let Some(player) = rt.player(handle)
    {
        let track = (track_number >= 0).then_some(track_number as u32);
        player.load_subtitle_text(track, text.as_deref());
    }
}

#[unsafe(no_mangle)]
pub extern "system" fn Java_dev_vundabar_mobile_core_rust_RustPlayerBridge_nativeSnapshot(
    env: JNIEnv<'_>,
    _class: JClass<'_>,
    handle: jlong,
) -> jstring {
    let json = MobileRuntime::global()
        .ok()
        .and_then(|rt| rt.player(handle))
        .and_then(|p| serde_json::to_string(&p.snapshot()).ok())
        .unwrap_or_else(|| "{}".to_owned());
    return_jstring(&env, &json)
}

#[unsafe(no_mangle)]
pub extern "system" fn Java_dev_vundabar_mobile_core_rust_RustPlayerBridge_nativeDestroy(
    _env: JNIEnv<'_>,
    _class: JClass<'_>,
    handle: jlong,
) {
    if let Ok(rt) = MobileRuntime::global() {
        rt.destroy_player(handle);
    }
}
