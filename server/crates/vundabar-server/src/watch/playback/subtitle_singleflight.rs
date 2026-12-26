//! Per-key single-flight deduplication for subtitle extraction.
//!
//! Concurrent requests for the same cached artifact (for example the same
//! embedded subtitle stream converted to WebVTT, or extracted as raw ASS) are
//! coalesced onto one FFmpeg invocation. The first caller becomes the leader
//! and runs the work; later callers wait for its outcome and receive a clone.
//!
//! Design notes:
//! * Callers must check the cache *before* entering [`SingleFlight::run`] so a
//!   cache hit never touches the flight registry.
//! * A failed attempt is delivered to every caller already waiting on it and
//!   the registry entry is removed, so the next request retries from scratch.
//! * If the leader future is cancelled (client disconnect, request timeout)
//!   its guard removes the registry entry and wakes waiters, which elect a new
//!   leader; no lock is ever held across an `.await`.
//! * The registry lock is a short-lived `std::sync::Mutex` around the map only.

use std::collections::HashMap;
use std::future::Future;
use std::hash::Hash;
use std::sync::{Arc, Mutex};

use tokio::sync::watch;

use crate::error::AppError;

/// Result shared by every caller coalesced onto one flight.
pub(super) type SharedResult<T> = Result<T, AppError>;

#[derive(Clone)]
enum State<T> {
    Pending,
    Done(SharedResult<T>),
    Cancelled,
}

struct Flight<T> {
    state: watch::Sender<State<T>>,
}

impl<T> Flight<T> {
    fn new() -> Self {
        let (state, _receiver) = watch::channel(State::Pending);
        Self { state }
    }
}

enum WaitOutcome<T> {
    Done(SharedResult<T>),
    /// The leader was cancelled before publishing a result; retry.
    Retry,
}

/// Registry of in-flight extractions keyed by cache identity.
pub(super) struct SingleFlight<K, T> {
    flights: Mutex<HashMap<K, Arc<Flight<T>>>>,
}

impl<K, T> SingleFlight<K, T>
where
    K: Eq + Hash + Clone + Send,
    T: Clone + Send + Sync + 'static,
{
    pub(super) fn new() -> Self {
        Self {
            flights: Mutex::new(HashMap::new()),
        }
    }

    /// Run `work` once for `key`, coalescing concurrent callers onto the same
    /// result. See the module docs for failure and cancellation semantics.
    pub(super) async fn run<F, Fut>(&self, key: K, work: F) -> SharedResult<T>
    where
        F: FnOnce() -> Fut + Send,
        Fut: Future<Output = SharedResult<T>> + Send,
    {
        loop {
            let (flight, is_leader) = self.join(&key);
            if is_leader {
                let mut guard = LeaderGuard {
                    flights: &self.flights,
                    key: key.clone(),
                    flight: Arc::clone(&flight),
                    completed: false,
                };
                let result = work().await;
                // Publish before the guard removes the registry entry: waiters
                // see `Done`; the guard drop deletes the entry so a later
                // request starts a fresh attempt (cache hit or retry).
                let _ = flight.state.send(State::Done(result.clone()));
                guard.completed = true;
                drop(guard);
                return result;
            }
            match self.wait(&flight).await {
                WaitOutcome::Done(result) => return result,
                WaitOutcome::Retry => continue,
            }
        }
    }

    /// Register interest in `key`; returns the shared flight and whether this
    /// caller became its leader.
    fn join(&self, key: &K) -> (Arc<Flight<T>>, bool) {
        let mut flights = self
            .flights
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        if let Some(flight) = flights.get(key) {
            return (Arc::clone(flight), false);
        }
        let flight = Arc::new(Flight::new());
        flights.insert(key.clone(), Arc::clone(&flight));
        (flight, true)
    }

    /// Wait for the leader of `flight` to publish an outcome (or cancel).
    async fn wait(&self, flight: &Arc<Flight<T>>) -> WaitOutcome<T> {
        let mut receiver = flight.state.subscribe();
        loop {
            let state = receiver.borrow_and_update().clone();
            match state {
                State::Done(result) => return WaitOutcome::Done(result),
                State::Cancelled => return WaitOutcome::Retry,
                State::Pending => {}
            }
            if receiver.changed().await.is_err() {
                return WaitOutcome::Retry;
            }
        }
    }

    #[cfg(test)]
    fn inflight_len(&self) -> usize {
        self.flights
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .len()
    }
}

/// Removes the flight entry when the leader finishes or its future is dropped.
struct LeaderGuard<'a, K, T>
where
    K: Eq + Hash,
{
    flights: &'a Mutex<HashMap<K, Arc<Flight<T>>>>,
    key: K,
    flight: Arc<Flight<T>>,
    completed: bool,
}

impl<K, T> Drop for LeaderGuard<'_, K, T>
where
    K: Eq + Hash,
{
    fn drop(&mut self) {
        {
            let mut flights = self
                .flights
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner());
            let is_current = flights
                .get(&self.key)
                .is_some_and(|current| Arc::ptr_eq(current, &self.flight));
            if is_current {
                flights.remove(&self.key);
            }
        }
        if !self.completed {
            // The leader was cancelled before publishing: wake waiters so one
            // of them takes over as the new leader.
            let _ = self.flight.state.send(State::Cancelled);
        }
    }
}

#[cfg(test)]
#[allow(
    clippy::unwrap_used,
    clippy::expect_used,
    reason = "test assertions use unwrap/expect for readable failures"
)]
mod tests {
    use std::sync::Arc;
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::time::Duration;

    use tokio::sync::Notify;

    use super::*;

    #[tokio::test]
    async fn concurrent_callers_share_one_execution() {
        let flight = Arc::new(SingleFlight::<u8, u32>::new());
        let calls = Arc::new(AtomicUsize::new(0));
        let started = Arc::new(Notify::new());
        let release = Arc::new(Notify::new());
        let mut handles = Vec::new();
        for _ in 0..8 {
            let flight = Arc::clone(&flight);
            let calls = Arc::clone(&calls);
            let started = Arc::clone(&started);
            let release = Arc::clone(&release);
            handles.push(tokio::spawn(async move {
                flight
                    .run(7u8, || async move {
                        calls.fetch_add(1, Ordering::SeqCst);
                        started.notify_one();
                        release.notified().await;
                        Ok(42)
                    })
                    .await
            }));
        }
        // Wait for the leader to enter the work, then give every other caller
        // a chance to join the in-flight entry while the leader is parked.
        started.notified().await;
        tokio::time::sleep(Duration::from_millis(25)).await;
        assert_eq!(
            flight.inflight_len(),
            1,
            "all callers must share one flight"
        );
        release.notify_one();
        for handle in handles {
            let result = tokio::time::timeout(Duration::from_secs(2), handle)
                .await
                .expect("coalesced caller should finish")
                .expect("caller task");
            assert_eq!(result.ok(), Some(42));
        }
        assert_eq!(
            calls.load(Ordering::SeqCst),
            1,
            "the leader alone must execute the work"
        );
        assert_eq!(flight.inflight_len(), 0, "registry entry must be removed");
    }

    #[tokio::test]
    async fn failure_is_shared_with_waiters_and_next_call_retries() {
        let flight = Arc::new(SingleFlight::<u8, u32>::new());
        let calls = Arc::new(AtomicUsize::new(0));
        let started = Arc::new(Notify::new());
        let release = Arc::new(Notify::new());

        let leader = {
            let flight = Arc::clone(&flight);
            let calls = Arc::clone(&calls);
            let started = Arc::clone(&started);
            let release = Arc::clone(&release);
            tokio::spawn(async move {
                flight
                    .run(7u8, || async move {
                        calls.fetch_add(1, Ordering::SeqCst);
                        started.notify_one();
                        release.notified().await;
                        Err(AppError::internal("boom"))
                    })
                    .await
            })
        };
        started.notified().await;
        // A second caller joins while the failing attempt is still running and
        // must observe the same failure instead of running its own work.
        let waiter = {
            let flight = Arc::clone(&flight);
            let calls = Arc::clone(&calls);
            tokio::spawn(async move {
                flight
                    .run(7u8, || async move {
                        calls.fetch_add(1, Ordering::SeqCst);
                        Ok(99)
                    })
                    .await
            })
        };
        tokio::time::sleep(Duration::from_millis(25)).await;
        release.notify_one();
        let leader = leader.await.expect("leader task");
        let waiter = waiter.await.expect("waiter task");
        assert_eq!(leader.unwrap_err().message, "boom");
        assert_eq!(
            waiter.unwrap_err().message,
            "boom",
            "waiter must share the leader's failure"
        );
        assert_eq!(calls.load(Ordering::SeqCst), 1, "one attempt only");
        assert_eq!(flight.inflight_len(), 0, "failed entry must be forgotten");

        // The next request starts a brand-new attempt and may succeed.
        let retry_calls = Arc::clone(&calls);
        let retried = flight
            .run(7u8, || async move {
                retry_calls.fetch_add(1, Ordering::SeqCst);
                Ok(99)
            })
            .await;
        assert_eq!(retried.ok(), Some(99));
        assert_eq!(calls.load(Ordering::SeqCst), 2, "retry runs work again");
    }

    #[tokio::test]
    async fn cancelled_leader_leaves_entry_clean_and_waiter_takes_over() {
        let flight = Arc::new(SingleFlight::<u8, u32>::new());
        let started = Arc::new(Notify::new());
        let leader_calls = Arc::new(AtomicUsize::new(0));
        let waiter_calls = Arc::new(AtomicUsize::new(0));

        let leader = {
            let flight = Arc::clone(&flight);
            let started = Arc::clone(&started);
            let leader_calls = Arc::clone(&leader_calls);
            tokio::spawn(async move {
                flight
                    .run(1u8, || async move {
                        leader_calls.fetch_add(1, Ordering::SeqCst);
                        started.notify_one();
                        std::future::pending::<SharedResult<u32>>().await
                    })
                    .await
            })
        };
        started.notified().await;
        let waiter = {
            let flight = Arc::clone(&flight);
            let waiter_calls = Arc::clone(&waiter_calls);
            tokio::spawn(async move {
                flight
                    .run(1u8, || async move {
                        waiter_calls.fetch_add(1, Ordering::SeqCst);
                        Ok(7)
                    })
                    .await
            })
        };
        tokio::time::sleep(Duration::from_millis(25)).await;
        assert_eq!(flight.inflight_len(), 1);
        leader.abort();
        assert!(leader.await.is_err(), "leader task must be cancelled");
        let result = tokio::time::timeout(Duration::from_secs(2), waiter)
            .await
            .expect("waiter must take over after leader cancellation")
            .expect("waiter task");
        assert_eq!(result.ok(), Some(7));
        assert_eq!(leader_calls.load(Ordering::SeqCst), 1);
        assert_eq!(waiter_calls.load(Ordering::SeqCst), 1);
        assert_eq!(flight.inflight_len(), 0, "cancelled entry must be removed");
    }
}
