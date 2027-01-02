use super::*;

fn item(id: i64) -> QueueItem {
    QueueItem {
        item_id: id,
        url: format!("https://vundabar.test/listen/stream/direct/{id}"),
        title: format!("Track {id}"),
        artist: "Artist".to_owned(),
        duration_ms: 60_000,
        ..QueueItem::default()
    }
}

fn items(ids: &[i64]) -> Vec<QueueItem> {
    ids.iter().copied().map(item).collect()
}

fn ids(state: &QueueState) -> Vec<i64> {
    state.items.iter().map(|entry| entry.item_id).collect()
}

fn seeded() -> ShuffleRng {
    ShuffleRng::with_seed(0x1234_5678_9ABC_DEF0)
}

#[test]
fn empty_queue_is_inert_and_ignores_navigation() {
    let mut state = QueueState::new();
    assert_eq!(state.index, -1);
    assert!(state.items.is_empty());
    assert!(state.order.is_empty());
    assert!(!state.shuffle);
    assert_eq!(state.repeat, RepeatMode::Off);
    assert!(!state.step_next(false).ended);
    assert_eq!(state.step_previous(10_000).restart, false);
    assert!(!state.remove_at(0));
    assert!(!state.move_item(0, 1));
    state.cycle_repeat();
    assert_eq!(state.repeat, RepeatMode::All);
}

#[test]
fn set_queue_clamps_start_and_empty_resets_index() {
    let mut rng = seeded();
    let mut state = QueueState::new();
    state
        .set_queue(items(&[1, 2, 3]), 1, false, RepeatMode::Off, &mut rng)
        .unwrap_or_else(|err| unreachable!("{err}"));
    assert_eq!(ids(&state), vec![1, 2, 3]);
    assert_eq!(state.order, vec![0, 1, 2]);
    assert_eq!(state.index, 1);
    assert_eq!(state.current().map(|entry| entry.item_id), Some(2));

    state
        .set_queue(items(&[1, 2]), 99, false, RepeatMode::Off, &mut rng)
        .unwrap_or_else(|err| unreachable!("{err}"));
    assert_eq!(state.index, 1);

    state.repeat = RepeatMode::All;
    state
        .set_queue(Vec::new(), 0, false, RepeatMode::All, &mut rng)
        .unwrap_or_else(|err| unreachable!("{err}"));
    assert_eq!(state.index, -1);
    assert!(state.items.is_empty());
    assert!(state.order.is_empty());
    assert_eq!(state.repeat, RepeatMode::All);
}

#[test]
fn set_queue_rejects_over_capacity() {
    let mut rng = seeded();
    let mut state = QueueState::new();
    let too_many: Vec<QueueItem> = (0..=MAX_QUEUE_ITEMS as i64).map(item).collect();
    assert!(
        state
            .set_queue(too_many, 0, false, RepeatMode::Off, &mut rng)
            .is_err()
    );
    state
        .set_queue(items(&[1]), 0, false, RepeatMode::Off, &mut rng)
        .unwrap_or_else(|err| unreachable!("{err}"));
    let mut full = QueueState::new();
    full.items = (0..MAX_QUEUE_ITEMS as i64).map(item).collect();
    full.order = (0..MAX_QUEUE_ITEMS).collect();
    full.index = 0;
    assert!(full.enqueue(vec![item(9_999)]).is_err());
    assert!(full.play_next(item(9_999)).is_err());
}

#[test]
fn shuffle_keeps_current_first_and_round_trips() {
    let mut rng = seeded();
    let mut state = QueueState::new();
    state
        .set_queue(items(&[1, 2, 3, 4]), 1, false, RepeatMode::Off, &mut rng)
        .unwrap_or_else(|err| unreachable!("{err}"));
    state.set_shuffle(true, &mut rng);
    assert!(state.shuffle);
    assert_eq!(state.index, 1);
    assert_eq!(state.items[state.order[0]].item_id, 2);
    assert_eq!(state.order.len(), 4);
    let mut sorted = state.order.clone();
    sorted.sort_unstable();
    assert_eq!(sorted, vec![0, 1, 2, 3]);

    state.set_shuffle(false, &mut rng);
    assert!(!state.shuffle);
    assert_eq!(state.index, 1);
    assert_eq!(state.order, vec![0, 1, 2, 3]);

    // Setting the same value is a no-op and keeps the shuffled order.
    state.set_shuffle(true, &mut rng);
    let before = state.order.clone();
    state.set_shuffle(true, &mut rng);
    assert_eq!(state.order, before);
}

#[test]
fn shuffled_order_respects_keep_index_and_is_a_permutation() {
    let mut rng = seeded();
    for len in 0..12usize {
        let order = shuffled_order(len, 2, &mut rng);
        assert_eq!(order.len(), len);
        let mut sorted = order.clone();
        sorted.sort_unstable();
        assert_eq!(sorted, (0..len).collect::<Vec<_>>());
        if len > 2 {
            assert_eq!(order[0], 2);
        }
    }
}

#[test]
fn repeat_cycles_off_all_one_off() {
    let mut state = QueueState::new();
    assert_eq!(state.repeat, RepeatMode::Off);
    state.cycle_repeat();
    assert_eq!(state.repeat, RepeatMode::All);
    state.cycle_repeat();
    assert_eq!(state.repeat, RepeatMode::One);
    state.cycle_repeat();
    assert_eq!(state.repeat, RepeatMode::Off);
    assert_eq!(RepeatMode::parse("ALL"), RepeatMode::All);
    assert_eq!(RepeatMode::parse("bogus"), RepeatMode::Off);
}

#[test]
fn play_next_inserts_after_current_and_enqueue_appends() {
    let mut rng = seeded();
    let mut state = QueueState::new();
    state
        .set_queue(items(&[1, 2, 3]), 0, false, RepeatMode::Off, &mut rng)
        .unwrap_or_else(|err| unreachable!("{err}"));
    state
        .play_next(item(88))
        .unwrap_or_else(|err| unreachable!("{err}"));
    assert_eq!(ids(&state), vec![1, 88, 2, 3]);
    assert_eq!(state.index, 0);
    assert_eq!(state.order, vec![0, 1, 2, 3]);

    state
        .enqueue(vec![item(99)])
        .unwrap_or_else(|err| unreachable!("{err}"));
    assert_eq!(ids(&state), vec![1, 88, 2, 3, 99]);
    assert_eq!(state.index, 0);
    assert_eq!(state.order, vec![0, 1, 2, 3, 4]);

    let mut first = QueueState::new();
    first
        .enqueue(vec![item(7)])
        .unwrap_or_else(|err| unreachable!("{err}"));
    assert_eq!(first.index, 0);
    let mut only = QueueState::new();
    only.play_next(item(7))
        .unwrap_or_else(|err| unreachable!("{err}"));
    assert_eq!(only.index, 0);
    assert_eq!(ids(&only), vec![7]);
}

#[test]
fn play_next_with_shuffle_keeps_order_bookkeeping_consistent() {
    let mut rng = seeded();
    let mut state = QueueState::new();
    state
        .set_queue(items(&[1, 2, 3, 4]), 2, true, RepeatMode::Off, &mut rng)
        .unwrap_or_else(|err| unreachable!("{err}"));
    let current_order_pos = state
        .order
        .iter()
        .position(|&value| value == state.index as usize)
        .unwrap_or(0);
    state
        .play_next(item(55))
        .unwrap_or_else(|err| unreachable!("{err}"));
    assert_eq!(ids(&state), vec![1, 2, 3, 55, 4]);
    let mut sorted = state.order.clone();
    sorted.sort_unstable();
    assert_eq!(sorted, vec![0, 1, 2, 3, 4]);
    let new_pos = state
        .order
        .iter()
        .position(|&value| value == 3)
        .unwrap_or(usize::MAX);
    assert_eq!(new_pos, current_order_pos + 1);
}

#[test]
fn remove_at_shifts_cursor_and_keeps_current_or_picks_next() {
    let mut rng = seeded();
    let mut state = QueueState::new();
    state
        .set_queue(items(&[1, 2, 3]), 1, false, RepeatMode::Off, &mut rng)
        .unwrap_or_else(|err| unreachable!("{err}"));

    let mut before = state.clone();
    assert!(before.remove_at(0));
    assert_eq!(ids(&before), vec![2, 3]);
    assert_eq!(before.index, 0);
    assert_eq!(before.current().map(|entry| entry.item_id), Some(2));

    let mut current = state.clone();
    assert!(current.remove_at(1));
    assert_eq!(ids(&current), vec![1, 3]);
    assert_eq!(current.index, 1);
    assert_eq!(current.current().map(|entry| entry.item_id), Some(3));

    let mut last = state.clone();
    last.index = 2;
    assert!(last.remove_at(2));
    assert_eq!(ids(&last), vec![1, 2]);
    assert_eq!(last.index, 1);
    assert_eq!(last.current().map(|entry| entry.item_id), Some(2));

    let mut unchanged = state.clone();
    assert!(!unchanged.remove_at(99));
    assert_eq!(ids(&unchanged), vec![1, 2, 3]);
    assert_eq!(unchanged.index, 1);

    // Removing the only item leaves an inert queue.
    let mut single = QueueState::new();
    single
        .set_queue(items(&[5]), 0, false, RepeatMode::Off, &mut rng)
        .unwrap_or_else(|err| unreachable!("{err}"));
    assert!(single.remove_at(0));
    assert_eq!(single.index, -1);
    assert!(single.items.is_empty());
}

#[test]
fn remove_at_with_shuffle_uses_order_to_pick_replacement() {
    let mut rng = seeded();
    let mut state = QueueState::new();
    state
        .set_queue(items(&[1, 2, 3, 4]), 1, true, RepeatMode::Off, &mut rng)
        .unwrap_or_else(|err| unreachable!("{err}"));
    // Force a known order where raw index 1 sits at order position 2.
    state.order = vec![3, 0, 1, 2];
    state.index = 1;
    assert!(state.remove_at(1));
    // [3,0,2] ⇒ remapped [2,0,1]; old order position 2 now holds raw
    // index 1, which is item id 3 in the compacted list [1,3,4].
    assert_eq!(state.order, vec![2, 0, 1]);
    assert_eq!(state.index, 1);
    assert_eq!(state.current().map(|entry| entry.item_id), Some(3));
}

#[test]
fn move_item_reorders_and_follows_current() {
    let mut rng = seeded();
    let mut state = QueueState::new();
    state
        .set_queue(items(&[1, 2, 3]), 1, false, RepeatMode::Off, &mut rng)
        .unwrap_or_else(|err| unreachable!("{err}"));
    let original = state.clone();
    assert!(state.move_item(0, 2));
    assert_eq!(ids(&state), vec![2, 3, 1]);
    assert_eq!(state.index, 0);
    assert_eq!(state.current().map(|entry| entry.item_id), Some(2));
    assert_eq!(state.order, vec![0, 1, 2]);

    assert!(state.move_item(2, 0));
    assert_eq!(ids(&state), vec![1, 2, 3]);
    assert_eq!(state.index, 1);
    assert_eq!(state.current().map(|entry| entry.item_id), Some(2));
    assert!(!state.move_item(0, 0));
    assert!(!state.move_item(-1, 2));
    assert_eq!(ids(&original), vec![1, 2, 3]);
}

#[test]
fn move_item_with_shuffle_remaps_order() {
    let mut rng = seeded();
    let mut state = QueueState::new();
    state
        .set_queue(items(&[1, 2, 3, 4]), 1, true, RepeatMode::Off, &mut rng)
        .unwrap_or_else(|err| unreachable!("{err}"));
    state.order = vec![0, 1, 2, 3];
    state.index = 1;
    assert!(state.move_item(0, 3));
    // Items [2,3,4,1]; raw index mapping: 0->3, 1->0, 2->1, 3->2.
    assert_eq!(state.order, vec![3, 0, 1, 2]);
    assert_eq!(state.index, 0);
    assert_eq!(state.current().map(|entry| entry.item_id), Some(2));
}

#[test]
fn step_next_matches_web_repeat_and_manual_semantics() {
    let mut rng = seeded();
    let mut at_end = QueueState::new();
    at_end
        .set_queue(items(&[1, 2, 3]), 2, false, RepeatMode::Off, &mut rng)
        .unwrap_or_else(|err| unreachable!("{err}"));
    let stopped = at_end.step_next(false);
    assert!(stopped.ended);
    assert_eq!(at_end.index, 2);

    let mut all = at_end.clone();
    all.repeat = RepeatMode::All;
    let wrapped = all.step_next(false);
    assert!(wrapped.moved);
    assert_eq!(all.index, 0);

    let mut middle = at_end.clone();
    middle.index = 1;
    middle.repeat = RepeatMode::One;
    let auto = middle.step_next(false);
    assert!(auto.restart);
    assert_eq!(middle.index, 1);
    let manual = middle.step_next(true);
    assert!(manual.moved);
    assert_eq!(middle.index, 2);

    // Manual next at end with repeat-one wraps to the front.
    let mut last_one = middle.clone();
    last_one.index = 2;
    let wrap_one = last_one.step_next(true);
    assert!(wrap_one.moved);
    assert_eq!(last_one.index, 0);

    // Single-item repeat-one auto and manual both restart.
    let mut single = QueueState::new();
    single
        .set_queue(items(&[9]), 0, false, RepeatMode::One, &mut rng)
        .unwrap_or_else(|err| unreachable!("{err}"));
    let auto_single = single.step_next(false);
    assert!(auto_single.restart);
    let manual_single = single.step_next(true);
    assert!(manual_single.restart);
    assert_eq!(single.index, 0);
}

#[test]
fn step_previous_honors_threshold_and_wrap() {
    let mut rng = seeded();
    let mut state = QueueState::new();
    state
        .set_queue(items(&[1, 2, 3]), 1, false, RepeatMode::Off, &mut rng)
        .unwrap_or_else(|err| unreachable!("{err}"));
    let restarted = state.step_previous(5_000);
    assert!(restarted.restart);
    assert_eq!(state.index, 1);
    assert_eq!(state.step_previous(1_000).moved, true);
    assert_eq!(state.index, 0);

    let mut first = state.clone();
    first.index = 0;
    first.repeat = RepeatMode::Off;
    let at_start = first.step_previous(0);
    assert!(at_start.restart);
    assert_eq!(first.index, 0);

    let mut all = first.clone();
    all.repeat = RepeatMode::All;
    let wrapped = all.step_previous(0);
    assert!(wrapped.moved);
    assert_eq!(all.index, 2);

    // Exactly at the threshold does not restart.
    let mut boundary = state.clone();
    boundary.index = 1;
    assert!(boundary.step_previous(RESTART_THRESHOLD_MS).moved);
    assert_eq!(boundary.index, 0);
}

#[test]
fn preload_next_index_follows_order_and_repeat() {
    let mut rng = seeded();
    let mut state = QueueState::new();
    state
        .set_queue(items(&[1, 2, 3]), 0, true, RepeatMode::Off, &mut rng)
        .unwrap_or_else(|err| unreachable!("{err}"));
    assert_eq!(state.preload_next_index(), Some(state.order[1]));
    let mut last = state.clone();
    last.index = last.order[2] as i32;
    assert_eq!(last.preload_next_index(), None);
    last.repeat = RepeatMode::All;
    assert_eq!(last.preload_next_index(), Some(last.order[0]));
    last.repeat = RepeatMode::One;
    assert_eq!(last.preload_next_index(), None);
}

#[test]
fn clear_frees_items_but_keeps_preferences() {
    let mut rng = seeded();
    let mut state = QueueState::new();
    state
        .set_queue(items(&[1, 2]), 0, true, RepeatMode::One, &mut rng)
        .unwrap_or_else(|err| unreachable!("{err}"));
    state.clear();
    assert!(state.items.is_empty());
    assert!(state.order.is_empty());
    assert_eq!(state.index, -1);
    assert!(state.shuffle);
    assert_eq!(state.repeat, RepeatMode::One);
}

#[test]
fn parses_every_contract_action() {
    let commands = [
        r#"{"action":"set_queue","items":[{"item_id":1,"url":"https://x/listen/stream/direct/1","title":"A","artist":"B","album":"C","duration_ms":1000}],"start_index":0,"shuffle":false,"repeat":"off","autoplay":true}"#,
        r#"{"action":"enqueue","item":{"item_id":2,"url":"u"}}"#,
        r#"{"action":"play_next","item":{"item_id":3,"url":"u"}}"#,
        r#"{"action":"play_next"}"#,
        r#"{"action":"play_index","index":2}"#,
        r#"{"action":"next"}"#,
        r#"{"action":"previous"}"#,
        r#"{"action":"remove_at","index":1}"#,
        r#"{"action":"move","from":0,"to":2}"#,
        r#"{"action":"set_shuffle","enabled":true}"#,
        r#"{"action":"cycle_repeat"}"#,
        r#"{"action":"clear"}"#,
    ];
    for raw in commands {
        assert!(parse_queue_command(raw).is_ok(), "failed: {raw}");
    }
    assert!(parse_queue_command("{}").is_err());
    assert!(parse_queue_command(r#"{"action":"bogus"}"#).is_err());
    assert!(parse_queue_command("not json").is_err());
    assert!(parse_queue_command("").is_err());
}

#[test]
fn set_queue_command_defaults_and_unknown_fields() {
    let parsed = parse_queue_command(
            r#"{"action":"set_queue","items":[{"item_id":7,"url":"u","title":"T","extra":42}],"start_index":3,"autoplay":true,"unknown":"ignored"}"#,
        )
        .unwrap_or_else(|err| unreachable!("{err}"));
    match parsed {
        QueueCommand::SetQueue {
            items,
            start_index,
            shuffle,
            repeat,
            autoplay,
        } => {
            assert_eq!(items.len(), 1);
            assert_eq!(items[0].item_id, 7);
            assert_eq!(items[0].title, "T");
            assert_eq!(start_index, 3);
            assert!(!shuffle);
            assert_eq!(repeat, None);
            assert!(autoplay);
        }
        _ => unreachable!("expected SetQueue"),
    }
}

#[test]
fn audio_only_hint_detects_listen_items() {
    let mut entry = item(1);
    assert!(is_audio_only_hint(&entry));
    entry.url = "https://vundabar.test/api/v1/watch/stream/direct/9".to_owned();
    assert!(!is_audio_only_hint(&entry));
    entry.url = "file:///data/offline/song.flac".to_owned();
    assert!(is_audio_only_hint(&entry));
    entry.url = "https://x/audio?sig=1".to_owned();
    entry.mime_type = Some("audio/mpeg".to_owned());
    assert!(is_audio_only_hint(&entry));
    entry.mime_type = Some("video/mp4".to_owned());
    assert!(!is_audio_only_hint(&entry));
}
