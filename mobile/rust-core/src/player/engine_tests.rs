use std::path::PathBuf;
use std::sync::Arc;
use std::time::{Duration, Instant};

use super::*;
use crate::player::test_support::temp_path;

const POLL_TIMEOUT: Duration = Duration::from_secs(8);

struct TempWav {
    path: String,
}

impl Drop for TempWav {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.path);
    }
}

fn write_wav(name: &str, duration_ms: u32) -> TempWav {
    let sample_rate = 48_000u32;
    let samples = (u64::from(duration_ms) * u64::from(sample_rate) / 1_000) as usize;
    let data_len = samples * 2;
    let mut bytes = Vec::with_capacity(44 + data_len);
    bytes.extend_from_slice(b"RIFF");
    bytes.extend_from_slice(&((36 + data_len) as u32).to_le_bytes());
    bytes.extend_from_slice(b"WAVE");
    bytes.extend_from_slice(b"fmt ");
    bytes.extend_from_slice(&16u32.to_le_bytes());
    bytes.extend_from_slice(&1u16.to_le_bytes());
    bytes.extend_from_slice(&1u16.to_le_bytes());
    bytes.extend_from_slice(&sample_rate.to_le_bytes());
    bytes.extend_from_slice(&(sample_rate * 2).to_le_bytes());
    bytes.extend_from_slice(&2u16.to_le_bytes());
    bytes.extend_from_slice(&16u16.to_le_bytes());
    bytes.extend_from_slice(b"data");
    bytes.extend_from_slice(&(data_len as u32).to_le_bytes());
    for index in 0..samples {
        let sample = (((index as f64) * 0.05).sin() * 6_000.0) as i16;
        bytes.extend_from_slice(&sample.to_le_bytes());
    }
    let path = temp_path(name);
    std::fs::write(&path, &bytes).unwrap_or_else(|err| panic!("write wav: {err}"));
    TempWav {
        path: path.to_string_lossy().into_owned(),
    }
}

fn listen_item(id: i64, wav: &TempWav, title: &str, duration_ms: i64) -> QueueItem {
    QueueItem {
        item_id: id,
        url: wav.path.clone(),
        is_local_file: true,
        title: title.to_owned(),
        artist: "Test Artist".to_owned(),
        album: "Test Album".to_owned(),
        cover_url: Some(format!("https://cdn.test/cover/{id}.jpg")),
        mime_type: Some("audio/wav".to_owned()),
        duration_ms,
        ..QueueItem::default()
    }
}

fn set_queue_json(items: &[QueueItem], autoplay: bool, repeat: &str) -> String {
    serde_json::json!({
        "action": "set_queue",
        "items": items,
        "start_index": 0,
        "shuffle": false,
        "repeat": repeat,
        "autoplay": autoplay,
    })
    .to_string()
}

async fn wait_for<F>(engine: &Arc<RustPlayerEngine>, what: &str, mut predicate: F)
where
    F: FnMut(&PlayerSnapshot) -> bool,
{
    let deadline = Instant::now() + POLL_TIMEOUT;
    loop {
        let snapshot = engine.snapshot();
        if predicate(&snapshot) {
            return;
        }
        if Instant::now() >= deadline {
            panic!("timed out waiting for {what}: {snapshot:?}");
        }
        tokio::time::sleep(Duration::from_millis(3)).await;
    }
}

#[tokio::test]
async fn fallback_ladder_seek_and_subtitles_compat() {
    let engine = Arc::new(RustPlayerEngine::new());
    engine.load_subtitle_text(
        Some(3),
        Some("WEBVTT\n\n00:00:05.000 --> 00:00:10.000\nBlade Works\n"),
    );
    engine.seek_to(7_000);
    engine.set_rate(1.5);
    let snap = engine.snapshot();
    assert_eq!(snap.position_ms, 7_000);
    assert!((snap.rate - 1.5).abs() < 0.01);
    assert_eq!(snap.active_subtitles.len(), 1);
    assert_eq!(snap.active_subtitles[0].text, "Blade Works");

    assert_eq!(engine.advance_fallback(), Some(FallbackTier::DirectPlaySw));
    assert_eq!(engine.advance_fallback(), Some(FallbackTier::HlsRemux));
    assert_eq!(
        engine.advance_fallback(),
        Some(FallbackTier::HlsHwTranscode)
    );
    assert_eq!(
        engine.advance_fallback(),
        Some(FallbackTier::HlsSwTranscode)
    );
    assert_eq!(engine.advance_fallback(), None);
}

#[tokio::test]
async fn paused_queue_navigation_manual_next_previous_and_shuffle_index() {
    let first = write_wav("engine-nav-a", 500);
    let second = write_wav("engine-nav-b", 700);
    let third = write_wav("engine-nav-c", 900);
    let engine = Arc::new(RustPlayerEngine::new());
    let items = vec![
        listen_item(1, &first, "Track A", 500),
        listen_item(2, &second, "Track B", 700),
        listen_item(3, &third, "Track C", 900),
    ];

    assert!(engine.queue_command(&set_queue_json(&items, false, "off")));
    let snap = engine.snapshot();
    assert_eq!(snap.state, PlayerState::Paused);
    assert_eq!(snap.queue_index, 0);
    assert_eq!(snap.queue_len, 3);
    assert_eq!(snap.current_title, "Track A");
    assert_eq!(snap.current_artist, "Test Artist");
    assert_eq!(snap.current_album, "Test Album");
    assert_eq!(snap.current_cover_url.as_deref(), Some("https://cdn.test/cover/1.jpg"));
    assert_eq!(snap.repeat, "off");
    assert!(!snap.shuffle);
    assert!(snap.is_audio_only);
    assert_eq!(snap.tracks.len(), 0);
    assert_eq!(snap.position_ms, 0);

    // Manual next while paused moves to the next raw item and stays paused.
    assert!(engine.queue_command(r#"{"action":"next"}"#));
    let snap = engine.snapshot();
    assert_eq!(snap.state, PlayerState::Paused);
    assert_eq!(snap.queue_index, 1);
    assert_eq!(snap.current_title, "Track B");
    assert_eq!(snap.position_ms, 0);

    // Manual next at the end with repeat=off ends the queue.
    assert!(engine.queue_command(r#"{"action":"next"}"#));
    let snap = engine.snapshot();
    assert_eq!(snap.state, PlayerState::Paused);
    assert_eq!(snap.queue_index, 2);
    assert_eq!(snap.current_title, "Track C");

    // Previous with position > 3s restarts the current item at 0.
    assert!(engine.queue_command(
        r#"{"action":"set_queue","items":[],"autoplay":false}"#
    ));
    assert_eq!(engine.snapshot().state, PlayerState::Idle);
    assert_eq!(engine.snapshot().queue_index, -1);
    assert_eq!(engine.snapshot().queue_len, 0);

    // Repeat-one does not affect manual next.
    let repeat_one = serde_json::json!({
        "action": "set_queue",
        "items": [items[0], items[1]],
        "repeat": "one",
        "autoplay": false,
    })
    .to_string();
    assert!(engine.queue_command(&repeat_one));
    assert_eq!(engine.snapshot().repeat, "one");
    assert!(engine.queue_command(r#"{"action":"next"}"#));
    assert_eq!(engine.snapshot().queue_index, 1);
    assert_eq!(engine.snapshot().current_title, "Track B");
    assert_eq!(engine.snapshot().state, PlayerState::Paused);

    // Previous backtracking from item 1 at position 0 moves to item 0.
    assert!(engine.queue_command(r#"{"action":"previous","position_ms":0}"#));
    let snap = engine.snapshot();
    assert_eq!(snap.queue_index, 0);
    assert_eq!(snap.current_title, "Track A");
    assert_eq!(snap.state, PlayerState::Paused);

    // Shuffle keeps the selected item at the front; queue_index stays the raw
    // items index, not the shuffle-order position.
    let shuffled = serde_json::json!({
        "action": "set_queue",
        "items": [items[0], items[1], items[2]],
        "start_index": 2,
        "shuffle": true,
        "autoplay": false,
    })
    .to_string();
    assert!(engine.queue_command(&shuffled));
    let snap = engine.snapshot();
    assert!(snap.shuffle);
    assert_eq!(snap.queue_index, 2);
    assert_eq!(snap.current_title, "Track C");
    assert_eq!(snap.queue_len, 3);
}

#[tokio::test]
async fn auto_advance_on_eos_ends_queue_and_sets_audio_only() {
    let first = write_wav("engine-adv-a", 300);
    let second = write_wav("engine-adv-b", 400);
    let engine = Arc::new(RustPlayerEngine::new());
    let items = vec![
        listen_item(11, &first, "First", 300),
        listen_item(12, &second, "Second", 400),
    ];
    assert!(engine.queue_command(&set_queue_json(&items, true, "off")));
    wait_for(&engine, "ended after auto-advance", |snap| {
        snap.state == PlayerState::Ended
    })
    .await;
    let snap = engine.snapshot();
    assert_eq!(snap.queue_index, 1);
    assert_eq!(snap.current_title, "Second");
    assert_eq!(snap.current_artist, "Test Artist");
    assert_eq!(snap.duration_ms, 400);
    assert_eq!(snap.position_ms, 400);
    assert_eq!(snap.queue_len, 2);
    assert_eq!(snap.repeat, "off");
    assert!(snap.is_audio_only);
    assert_eq!(snap.audio_codec, "pcm_s16le");
    assert_eq!(snap.tracks.len(), 1);
    assert!(snap.error.is_none());
    assert!(snap.buffered_ahead_ms <= 400);
    let stats = engine.inner.lock().pipeline.stats();
    assert!(stats.flush_count >= 2);
    assert!(stats.fed_audio_packets >= 2);
    assert!(stats.audio_eos && stats.audio_drained);
}

#[tokio::test]
async fn seek_while_loading_repositions_demuxer_and_flushes_pipeline() {
    let long = write_wav("engine-seek-long", 3_000);
    let engine = Arc::new(RustPlayerEngine::new());
    let items = vec![listen_item(21, &long, "Long", 3_000)];
    assert!(engine.queue_command(&set_queue_json(&items, true, "off")));
    // Immediately seek before the pump gets a chance to feed packets.
    engine.seek_to(1_500);
    wait_for(&engine, "ended after seek", |snap| {
        snap.state == PlayerState::Ended
    })
    .await;
    let snap = engine.snapshot();
    assert_eq!(snap.position_ms, 3_000);
    assert_eq!(snap.duration_ms, 3_000);
    let stats = engine.inner.lock().pipeline.stats();
    assert!(
        stats.fed_audio_packets <= 5,
        "seek should skip the first half; fed {} packets",
        stats.fed_audio_packets
    );
    assert!(stats.flush_count >= 2);
}

#[tokio::test]
async fn paused_seek_then_play_resumes_from_target() {
    let wav = write_wav("engine-paused-seek", 1_000);
    let engine = Arc::new(RustPlayerEngine::new());
    let items = vec![listen_item(31, &wav, "Paused", 1_000)];
    assert!(engine.queue_command(&set_queue_json(&items, false, "off")));
    assert_eq!(engine.snapshot().state, PlayerState::Paused);
    engine.seek_to(600);
    let snap = engine.snapshot();
    assert_eq!(snap.state, PlayerState::Paused);
    assert_eq!(snap.position_ms, 600);
    assert_eq!(snap.duration_ms, 1_000);
    let flushes_before = engine.inner.lock().pipeline.stats().flush_count;
    engine.play();
    wait_for(&engine, "ended after resume", |snap| {
        snap.state == PlayerState::Ended
    })
    .await;
    let snap = engine.snapshot();
    assert_eq!(snap.position_ms, 1_000);
    assert!(engine.inner.lock().pipeline.stats().flush_count > flushes_before);
    assert!(snap.error.is_none());
}

#[tokio::test]
async fn preloads_next_item_before_current_track_ends() {
    let long = write_wav("engine-preload-long", 10_000);
    let short = write_wav("engine-preload-short", 300);
    let engine = Arc::new(RustPlayerEngine::new());
    let items = vec![
        listen_item(41, &long, "Long", 10_000),
        listen_item(42, &short, "Short", 300),
    ];
    assert!(engine.queue_command(&set_queue_json(&items, true, "off")));
    // Pause immediately so the first item does not race to EOS while we
    // inspect the background preload of the next item.
    engine.pause();
    let deadline = Instant::now() + Duration::from_secs(3);
    loop {
        let ready = {
            let g = engine.inner.lock();
            g.preload
                .as_ref()
                .is_some_and(|preloaded| preloaded.index == 1)
        };
        if ready {
            break;
        }
        if Instant::now() >= deadline {
            panic!(
                "next item was not preloaded; state={:?}",
                engine.snapshot().state
            );
        }
        tokio::time::sleep(Duration::from_millis(2)).await;
    }
    assert_eq!(engine.snapshot().state, PlayerState::Paused);
    engine.play();
    wait_for(&engine, "preloaded next item ended", |snap| {
        snap.state == PlayerState::Ended && snap.queue_index == 1
    })
    .await;
    let snap = engine.snapshot();
    assert_eq!(snap.current_title, "Short");
    assert_eq!(snap.position_ms, 300);
    assert!(snap.error.is_none());
}

#[tokio::test]
async fn error_state_is_visible_and_recovers_with_new_queue() {
    let missing = {
        let path: PathBuf = temp_path("engine-missing-does-not-exist");
        let _ = std::fs::remove_file(&path);
        path.to_string_lossy().into_owned()
    };
    let wav = write_wav("engine-recover", 200);
    let engine = Arc::new(RustPlayerEngine::new());
    let bad = vec![QueueItem {
        item_id: 50,
        url: missing,
        is_local_file: true,
        title: "Missing".to_owned(),
        duration_ms: 1_000,
        ..QueueItem::default()
    }];
    assert!(engine.queue_command(&set_queue_json(&bad, true, "off")));
    wait_for(&engine, "error state", |snap| {
        snap.state == PlayerState::Error
    })
    .await;
    let snap = engine.snapshot();
    let error = snap.error.clone().unwrap_or_default();
    assert!(!error.is_empty(), "expected error message");
    assert_eq!(snap.queue_index, 0);
    assert_eq!(snap.current_title, "Missing");

    let good = vec![listen_item(51, &wav, "Recovered", 200)];
    assert!(engine.queue_command(&set_queue_json(&good, true, "off")));
    wait_for(&engine, "recovered end", |snap| {
        snap.state == PlayerState::Ended
    })
    .await;
    let snap = engine.snapshot();
    assert!(snap.error.is_none());
    assert_eq!(snap.current_title, "Recovered");
    assert_eq!(snap.queue_index, 0);
    assert_eq!(snap.queue_len, 1);
}

#[tokio::test]
async fn malformed_commands_and_invalid_indices_fail_without_mutation() {
    let wav = write_wav("engine-invalid", 400);
    let engine = Arc::new(RustPlayerEngine::new());
    let items = vec![
        listen_item(61, &wav, "One", 400),
        listen_item(62, &wav, "Two", 400),
    ];
    assert!(engine.queue_command(&set_queue_json(&items, false, "off")));
    let before = engine.snapshot();

    assert!(!engine.queue_command("not json"));
    assert!(!engine.queue_command(r#"{"action":"bogus"}"#));
    assert!(!engine.queue_command(r#"{"action":"play_index","index":9}"#));
    assert!(!engine.queue_command(r#"{"action":"play_index","index":-1}"#));
    assert!(!engine.queue_command(r#"{"action":"remove_at","index":5}"#));
    assert!(!engine.queue_command(r#"{"action":"move","from":0,"to":9}"#));
    assert!(!engine.queue_command(r#"{"action":"enqueue"}"#));
    assert!(!engine.queue_command(r#"{"action":"set_queue","items":"oops"}"#));

    let after = engine.snapshot();
    assert_eq!(after.queue_index, before.queue_index);
    assert_eq!(after.queue_len, before.queue_len);
    assert_eq!(after.current_title, before.current_title);
    assert_eq!(after.state, before.state);
    assert_eq!(after.position_ms, before.position_ms);
}

#[tokio::test]
async fn queue_mutations_keep_current_playback_and_update_snapshot() {
    let first = write_wav("engine-mut-a", 600);
    let second = write_wav("engine-mut-b", 600);
    let third = write_wav("engine-mut-c", 600);
    let engine = Arc::new(RustPlayerEngine::new());
    let items = vec![
        listen_item(71, &first, "A", 600),
        listen_item(72, &second, "B", 600),
        listen_item(73, &third, "C", 600),
    ];
    assert!(engine.queue_command(&set_queue_json(&items, false, "off")));
    // Enqueue while paused: current item stays selected, queue grows.
    let extra = listen_item(74, &third, "D", 600);
    let enqueue = serde_json::json!({"action": "enqueue", "item": extra}).to_string();
    assert!(engine.queue_command(&enqueue));
    let snap = engine.snapshot();
    assert_eq!(snap.queue_len, 4);
    assert_eq!(snap.queue_index, 0);
    assert_eq!(snap.current_title, "A");

    // Move current item to the end: index follows the same item.
    assert!(engine.queue_command(r#"{"action":"move","from":0,"to":3}"#));
    let snap = engine.snapshot();
    assert_eq!(snap.queue_index, 3);
    assert_eq!(snap.current_title, "A");
    assert_eq!(snap.queue_len, 4);

    // Play-next inserts immediately after the current item.
    let inserted = listen_item(75, &second, "Inserted", 600);
    let play_next = serde_json::json!({"action": "play_next", "item": inserted}).to_string();
    assert!(engine.queue_command(&play_next));
    let snap = engine.snapshot();
    assert_eq!(snap.queue_index, 3);
    assert_eq!(snap.current_title, "A");
    assert_eq!(snap.queue_len, 5);
    assert!(engine.queue_command(r#"{"action":"next"}"#));
    assert_eq!(engine.snapshot().current_title, "Inserted");

    // Remove the current item: selection moves to the replacement.
    assert!(engine.queue_command(r#"{"action":"remove_at","index":4}"#));
    let snap = engine.snapshot();
    assert_eq!(snap.queue_len, 4);
    assert_eq!(snap.current_title, "A");
    assert_eq!(snap.queue_index, 3);

    // Cycle repeat off -> all -> one -> off.
    assert!(engine.queue_command(r#"{"action":"cycle_repeat"}"#));
    assert_eq!(engine.snapshot().repeat, "all");
    assert!(engine.queue_command(r#"{"action":"cycle_repeat"}"#));
    assert_eq!(engine.snapshot().repeat, "one");
    assert!(engine.queue_command(r#"{"action":"cycle_repeat"}"#));
    assert_eq!(engine.snapshot().repeat, "off");

    // Toggle shuffle keeps the current raw index.
    assert!(engine.queue_command(r#"{"action":"set_shuffle","enabled":true}"#));
    assert!(engine.snapshot().shuffle);
    assert_eq!(engine.snapshot().queue_index, 3);
    assert!(engine.queue_command(r#"{"action":"set_shuffle","enabled":false}"#));
    assert!(!engine.snapshot().shuffle);
}

#[tokio::test]
async fn legacy_open_playback_sets_watch_fields_and_audio_only_false() {
    let fixture = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/sample.mp4");
    let req: OpenMediaRequest = serde_json::from_value(serde_json::json!({
        "item_id": 9001,
        "url": fixture.to_string_lossy(),
        "is_hls": false,
        "is_local_file": true,
        "tier": "direct_play",
        "duration_ms": 1000,
    }))
    .unwrap_or_else(|err| panic!("request: {err}"));
    let engine = Arc::new(RustPlayerEngine::new());
    let rt = tokio::runtime::Handle::current();
    engine.open(&rt, req);
    wait_for(&engine, "legacy open ended", |snap| {
        snap.state == PlayerState::Ended
    })
    .await;
    let snap = engine.snapshot();
    assert_eq!(snap.queue_index, 0);
    assert_eq!(snap.queue_len, 1);
    assert!(!snap.is_audio_only);
    assert_eq!(snap.tier, "direct_play");
    assert_eq!(snap.video_codec, "avc1");
    assert_eq!(snap.audio_codec, "mp4a");
    assert!(snap.video_width > 0 && snap.video_height > 0);
    assert!(snap.duration_ms > 0);
    assert_eq!(snap.position_ms, snap.duration_ms);
    assert!(snap.error.is_none());
    assert_eq!(snap.current_title, "");
    assert!(snap.tracks.iter().any(|t| t.kind == TrackKind::Video));
    assert!(snap.tracks.iter().any(|t| t.kind == TrackKind::Audio));
    assert_eq!(engine.advance_fallback(), Some(FallbackTier::DirectPlaySw));
}

#[tokio::test]
async fn play_index_autoplays_selected_item_and_ends() {
    let first = write_wav("engine-pi-a", 300);
    let second = write_wav("engine-pi-b", 250);
    let engine = Arc::new(RustPlayerEngine::new());
    let items = vec![
        listen_item(81, &first, "A", 300),
        listen_item(82, &second, "B", 250),
    ];
    assert!(engine.queue_command(&set_queue_json(&items, false, "off")));
    assert!(engine.queue_command(r#"{"action":"play_index","index":1}"#));
    wait_for(&engine, "play_index ended", |snap| {
        snap.state == PlayerState::Ended
    })
    .await;
    let snap = engine.snapshot();
    assert_eq!(snap.queue_index, 1);
    assert_eq!(snap.current_title, "B");
    assert_eq!(snap.position_ms, 250);
    assert!(snap.error.is_none());
}
