//! Pure-Rust Listen/Watch queue state machine.
//!
//! Behaviour mirrors `web/js/listen/audio_engine.js` one-for-one: the same
//! `item`/`order`/`index`/`shuffle`/`repeat` representation, the same
//! `removeAt` / `moveItem` / `playNext` index bookkeeping, the same
//! `off -> all -> one -> off` repeat cycle and the same 3s previous-track
//! restart threshold. Everything here is synchronous and allocation-bounded so
//! it can be unit-tested on the host without Android or Tokio.

use std::time::{SystemTime, UNIX_EPOCH};

use serde::Deserialize;

use crate::player::{QueueItem, RepeatMode};

/// Previous-track restart threshold (matches `RESTART_THRESHOLD_MS` in the web
/// audio engine).
pub const RESTART_THRESHOLD_MS: i64 = 3_000;
/// Hard upper bound on queued items (memory safety for JNI callers).
pub const MAX_QUEUE_ITEMS: usize = 2_048;

/// Small xorshift64* generator used for Fisher-Yates shuffle order. Seeded
/// explicitly so tests are deterministic; production seeds from wall clock.
#[derive(Debug, Clone)]
pub struct ShuffleRng {
    state: u64,
}

impl ShuffleRng {
    #[must_use]
    pub fn with_seed(seed: u64) -> Self {
        Self {
            state: if seed == 0 {
                0x9E37_79B9_7F4A_7C15
            } else {
                seed
            },
        }
    }

    #[must_use]
    pub fn from_entropy() -> Self {
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_or(0, |d| d.as_nanos() as u64);
        let stack = (&nanos as *const u64 as usize) as u64;
        Self::with_seed(nanos ^ stack.rotate_left(17) ^ 0xA5A5_5A5A_5A5A_5A5A)
    }

    pub fn next_u64(&mut self) -> u64 {
        let mut x = self.state;
        x ^= x >> 12;
        x ^= x << 25;
        x ^= x >> 27;
        self.state = x;
        x.wrapping_mul(0x2545_F491_4F6C_DD1D)
    }

    /// Uniform value in `[0, 1)` (53 bits of precision).
    pub fn next_unit(&mut self) -> f64 {
        ((self.next_u64() >> 11) as f64) / ((1u64 << 53) as f64)
    }
}

/// Map a repeat string from the JNI contract to [`RepeatMode`].
#[must_use]
pub fn parse_repeat(raw: &str) -> RepeatMode {
    RepeatMode::parse(raw)
}

/// Shuffle `length` indices, keeping `keep_index` at the front when valid.
/// Mirrors `shuffledOrder` in `audio_engine.js`.
#[must_use]
pub fn shuffled_order(length: usize, keep_index: i32, rng: &mut ShuffleRng) -> Vec<usize> {
    let mut rest: Vec<usize> = (0..length)
        .filter(|&idx| keep_index < 0 || idx != keep_index as usize)
        .collect();
    for index in (1..rest.len()).rev() {
        let swap = (rng.next_unit() * (index + 1) as f64) as usize;
        let swap = swap.min(index);
        rest.swap(index, swap);
    }
    if keep_index >= 0 && (keep_index as usize) < length {
        let mut out = Vec::with_capacity(length);
        out.push(keep_index as usize);
        out.extend(rest);
        out
    } else {
        rest
    }
}

/// Complete queue snapshot (identical shape to the web `getQueue()` result).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct QueueState {
    pub items: Vec<QueueItem>,
    pub order: Vec<usize>,
    pub index: i32,
    pub shuffle: bool,
    pub repeat: RepeatMode,
}

impl Default for QueueState {
    fn default() -> Self {
        Self::new()
    }
}

/// Result of a `next`/`previous` step, mirroring the `restart` / `ended` flags
/// returned by the web queue helpers.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct StepOutcome {
    pub restart: bool,
    pub ended: bool,
    /// True when `index` moved to a different item.
    pub moved: bool,
}

impl QueueState {
    #[must_use]
    pub fn new() -> Self {
        Self {
            items: Vec::new(),
            order: Vec::new(),
            index: -1,
            shuffle: false,
            repeat: RepeatMode::Off,
        }
    }

    /// Repair invariants (matching `normalizeState` in the web engine): a valid
    /// permutation `order`, in-range `index`, and identity order when not
    /// shuffled.
    #[must_use]
    pub fn normalized(mut self) -> Self {
        let len = self.items.len();
        let valid_order = self.order.len() == len && is_permutation(&self.order, len);
        self.index = if self.index >= 0 && (self.index as usize) < len {
            self.index
        } else {
            -1
        };
        if !valid_order {
            self.order = if self.shuffle && len > 0 {
                // Without an RNG we keep the current item first and the rest in
                // queue order; callers that want randomness pass a `ShuffleRng`
                // through the mutating methods.
                let keep = if self.index >= 0 {
                    self.index as usize
                } else {
                    usize::MAX
                };
                let mut out = Vec::with_capacity(len);
                if keep < len {
                    out.push(keep);
                }
                for idx in 0..len {
                    if idx != keep {
                        out.push(idx);
                    }
                }
                out
            } else {
                (0..len).collect()
            };
        }
        self
    }

    /// Replace the queue; `start_index` is clamped into range. Mirrors
    /// `setQueue(state, items, startIndex)` while also taking the explicit
    /// `shuffle`/`repeat` payload from the JNI command.
    pub fn set_queue(
        &mut self,
        items: Vec<QueueItem>,
        start_index: i64,
        shuffle: bool,
        repeat: RepeatMode,
        rng: &mut ShuffleRng,
    ) -> Result<(), String> {
        if items.len() > MAX_QUEUE_ITEMS {
            return Err(format!(
                "queue capacity exceeded ({} > {MAX_QUEUE_ITEMS})",
                items.len()
            ));
        }
        self.shuffle = shuffle;
        self.repeat = repeat;
        if items.is_empty() {
            self.items = Vec::new();
            self.order = Vec::new();
            self.index = -1;
            return Ok(());
        }
        let len = items.len();
        let clamped = start_index.clamp(0, len.saturating_sub(1) as i64) as usize;
        self.items = items;
        self.order = if shuffle {
            shuffled_order(len, clamped as i32, rng)
        } else {
            (0..len).collect()
        };
        self.index = clamped as i32;
        Ok(())
    }

    /// Append one item (or a batch) to the end of the queue. Mirrors
    /// `enqueue(state, item)`.
    pub fn enqueue(&mut self, incoming: Vec<QueueItem>) -> Result<(), String> {
        if incoming.is_empty() {
            return Ok(());
        }
        if self.items.len().saturating_add(incoming.len()) > MAX_QUEUE_ITEMS {
            return Err(format!("queue capacity exceeded ({MAX_QUEUE_ITEMS})"));
        }
        let start = self.items.len();
        let count = incoming.len();
        self.items.extend(incoming);
        self.order.extend(start..start + count);
        if self.index < 0 && !self.items.is_empty() {
            self.index = 0;
        }
        Ok(())
    }

    /// Insert an item immediately after the current item (or at the front when
    /// the queue is empty). Mirrors `playNext(state, item)`.
    pub fn play_next(&mut self, item: QueueItem) -> Result<(), String> {
        if self.items.len() >= MAX_QUEUE_ITEMS {
            return Err(format!("queue capacity exceeded ({MAX_QUEUE_ITEMS})"));
        }
        let has_current = self.index >= 0 && (self.index as usize) < self.items.len();
        let insert_at = if has_current {
            self.index as usize + 1
        } else {
            0
        };
        self.items.insert(insert_at, item);
        if self.shuffle {
            for value in &mut self.order {
                if *value >= insert_at {
                    *value += 1;
                }
            }
            let order_position = if has_current {
                self.order
                    .iter()
                    .position(|&value| value == self.index as usize)
                    .map_or(self.order.len(), |pos| pos + 1)
            } else {
                0
            };
            self.order.insert(order_position, insert_at);
        } else {
            self.order = (0..self.items.len()).collect();
        }
        if !has_current {
            self.index = insert_at as i32;
        }
        Ok(())
    }

    /// Select a new current item (raw `items` index), keeping the order intact.
    pub fn play_index(&mut self, index: i64) -> bool {
        if index < 0 || (index as usize) >= self.items.len() {
            return false;
        }
        self.index = index as i32;
        true
    }

    /// Remove the item at `index`; mirrors `removeAt`. Invalid indices are a
    /// no-op returning `false`.
    pub fn remove_at(&mut self, index: i64) -> bool {
        let len = self.items.len();
        if index < 0 || (index as usize) >= len {
            return false;
        }
        let at = index as usize;
        let old_order_position = self.order.iter().position(|&value| value == at);
        self.items.remove(at);
        self.order.retain(|&value| value != at);
        for value in &mut self.order {
            if *value > at {
                *value -= 1;
            }
        }
        let current = self.index;
        let mut next_index = -1i32;
        if current >= 0 {
            let current_usize = current as usize;
            if at < current_usize {
                next_index = current - 1;
            } else if at > current_usize {
                next_index = current;
            } else if !self.items.is_empty() {
                next_index = match old_order_position {
                    Some(order_pos) => {
                        let n = self.order.len();
                        let picked = if order_pos < n {
                            order_pos
                        } else {
                            n.saturating_sub(1)
                        };
                        self.order
                            .get(picked)
                            .copied()
                            .map_or_else(|| (self.items.len() - 1) as i32, |value| value as i32)
                    }
                    None => at.min(self.items.len() - 1) as i32,
                };
            }
        }
        self.index = next_index;
        true
    }

    /// Move an item within the raw `items` list, keeping the current item
    /// selected. Mirrors `moveItem`.
    pub fn move_item(&mut self, from: i64, to: i64) -> bool {
        let len = self.items.len();
        if from < 0 || to < 0 || from as usize >= len || to as usize >= len || from == to {
            return false;
        }
        let source = from as usize;
        let target = to as usize;
        let moved = self.items.remove(source);
        self.items.insert(target, moved);
        let moved_index = |value: usize| -> usize {
            if value == source {
                target
            } else if source < target && value > source && value <= target {
                value - 1
            } else if target < source && value >= target && value < source {
                value + 1
            } else {
                value
            }
        };
        if self.shuffle {
            for value in &mut self.order {
                *value = moved_index(*value);
            }
        } else {
            self.order = (0..self.items.len()).collect();
        }
        if self.index >= 0 {
            self.index = moved_index(self.index as usize) as i32;
        }
        true
    }

    /// Set shuffle explicitly. Turning shuffle on reshuffles with the current
    /// item pinned first; turning it off restores queue order.
    pub fn set_shuffle(&mut self, enabled: bool, rng: &mut ShuffleRng) {
        if enabled == self.shuffle {
            return;
        }
        self.shuffle = enabled;
        let len = self.items.len();
        if len == 0 {
            self.order = Vec::new();
            return;
        }
        self.order = if enabled {
            shuffled_order(len, self.index, rng)
        } else {
            (0..len).collect()
        };
    }

    /// Cycle `off -> all -> one -> off`.
    pub fn cycle_repeat(&mut self) {
        self.repeat = self.repeat.cycled();
    }

    /// Clear the queue (frees the item/order allocations) while preserving the
    /// shuffle/repeat preferences.
    pub fn clear(&mut self) {
        self.items = Vec::new();
        self.order = Vec::new();
        self.index = -1;
    }

    /// Advance the cursor. `manual = true` is a user `next` command;
    /// `manual = false` is an automatic end-of-track advance.
    pub fn step_next(&mut self, manual: bool) -> StepOutcome {
        let outcome = StepOutcome::default();
        if self.items.is_empty() || self.index < 0 {
            return outcome;
        }
        let Some(position) = self
            .order
            .iter()
            .position(|&value| value == self.index as usize)
        else {
            return outcome;
        };
        if self.repeat == RepeatMode::One && !manual {
            return StepOutcome {
                restart: true,
                ..outcome
            };
        }
        if position + 1 < self.order.len() {
            self.index = self.order[position + 1] as i32;
            return StepOutcome {
                moved: true,
                ..outcome
            };
        }
        if self.repeat == RepeatMode::All || (manual && self.repeat == RepeatMode::One) {
            let wrapped = self.order[0];
            if wrapped as i32 == self.index {
                return StepOutcome {
                    restart: true,
                    ..outcome
                };
            }
            self.index = wrapped as i32;
            return StepOutcome {
                moved: true,
                ..outcome
            };
        }
        StepOutcome {
            ended: true,
            ..outcome
        }
    }

    /// Previous-track navigation with the 3s restart threshold; mirrors
    /// `stepPrevious(state, positionMs)`.
    pub fn step_previous(&mut self, position_ms: i64) -> StepOutcome {
        let outcome = StepOutcome::default();
        if self.items.is_empty() || self.index < 0 {
            return outcome;
        }
        if position_ms > RESTART_THRESHOLD_MS {
            return StepOutcome {
                restart: true,
                ..outcome
            };
        }
        let Some(current_position) = self
            .order
            .iter()
            .position(|&value| value == self.index as usize)
        else {
            return StepOutcome {
                restart: true,
                ..outcome
            };
        };
        if current_position > 0 {
            self.index = self.order[current_position - 1] as i32;
            return StepOutcome {
                moved: true,
                ..outcome
            };
        }
        if self.repeat == RepeatMode::All {
            let wrapped = self.order[self.order.len() - 1];
            if wrapped as i32 == self.index {
                return StepOutcome {
                    restart: true,
                    ..outcome
                };
            }
            self.index = wrapped as i32;
            return StepOutcome {
                moved: true,
                ..outcome
            };
        }
        StepOutcome {
            restart: true,
            ..outcome
        }
    }

    /// Raw index of the item that will play next on automatic EOS, used to
    /// preload the next track (gapless-style preload). `None` when the current
    /// track will restart or the queue ends.
    #[must_use]
    pub fn preload_next_index(&self) -> Option<usize> {
        if self.items.is_empty() || self.index < 0 || self.repeat == RepeatMode::One {
            return None;
        }
        let position = self
            .order
            .iter()
            .position(|&value| value == self.index as usize)?;
        if position + 1 < self.order.len() {
            Some(self.order[position + 1])
        } else if self.repeat == RepeatMode::All {
            let first = self.order[0];
            (first as i32 != self.index).then_some(first)
        } else {
            None
        }
    }

    #[must_use]
    pub fn current(&self) -> Option<&QueueItem> {
        if self.index < 0 {
            return None;
        }
        self.items.get(self.index as usize)
    }

    #[must_use]
    pub fn current_index(&self) -> Option<usize> {
        if self.index < 0 {
            None
        } else {
            Some(self.index as usize)
        }
    }
}

fn is_permutation(order: &[usize], len: usize) -> bool {
    if order.len() != len {
        return false;
    }
    let mut seen = vec![false; len];
    for &value in order {
        if value >= len || seen[value] {
            return false;
        }
        seen[value] = true;
    }
    true
}

/// JNI `nativeQueueCommand` command parsed from its top-level `action` field.
#[derive(Debug, Clone, Deserialize)]
#[serde(tag = "action", rename_all = "snake_case")]
pub enum QueueCommand {
    SetQueue {
        #[serde(default)]
        items: Vec<QueueItem>,
        #[serde(default)]
        start_index: i64,
        #[serde(default)]
        shuffle: bool,
        #[serde(default)]
        repeat: Option<String>,
        #[serde(default)]
        autoplay: bool,
    },
    Enqueue {
        item: QueueItem,
    },
    PlayNext {
        #[serde(default)]
        item: Option<QueueItem>,
    },
    PlayIndex {
        index: i64,
    },
    Next {
        #[serde(default)]
        position_ms: Option<i64>,
    },
    Previous {
        #[serde(default)]
        position_ms: Option<i64>,
    },
    RemoveAt {
        index: i64,
    },
    Move {
        from: i64,
        to: i64,
    },
    SetShuffle {
        enabled: bool,
    },
    CycleRepeat,
    Clear,
}

/// Parse a queue command JSON payload. Unknown fields are ignored, missing
/// `action` is an error, and non-object payloads are rejected.
pub fn parse_queue_command(json: &str) -> Result<QueueCommand, String> {
    if json.trim().is_empty() {
        return Err("empty queue command".to_owned());
    }
    serde_json::from_str::<QueueCommand>(json)
        .map_err(|err| format!("invalid queue command: {err}"))
}

/// Heuristic `is_audio_only` hint for queue items before the container is
/// opened. Listen items are audio-only; Watch items are video. `mime_type`,
/// audio file extensions and the `/listen/` stream route are recognised.
#[must_use]
pub fn is_audio_only_hint(item: &QueueItem) -> bool {
    if item
        .mime_type
        .as_deref()
        .is_some_and(|mime| mime.trim().to_ascii_lowercase().starts_with("audio/"))
    {
        return true;
    }
    if item.url.contains("/listen/") {
        return true;
    }
    let path = item
        .url
        .split(['?', '#'])
        .next()
        .unwrap_or(item.url.as_str())
        .to_ascii_lowercase();
    [
        ".mp3", ".flac", ".ogg", ".oga", ".opus", ".wav", ".m4a", ".aac", ".alac", ".mka",
    ]
    .iter()
    .any(|ext| path.ends_with(ext))
}

#[cfg(test)]
#[path = "queue_tests.rs"]
mod tests;
