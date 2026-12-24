//! In-process SSE event bus (`/api/v1/events`).
//!
//! A single `tokio::sync::broadcast` channel fans out [`SseEvent`]s to every
//! connected browser. Slow consumers may lag and receive a synthetic
//! `Heartbeat` instead of stalling the bus.

use vundabar_types::SseEvent;
use vundabar_types::events::default_capabilities;

/// Broadcast capacity; generous so a burst of scan progress never drops the
/// terminal `LibraryUpdated` event for ordinary consumers.
pub const EVENT_CHANNEL_CAPACITY: usize = 256;

/// Event bus shared through `AppState`.
pub struct EventBus {
    tx: tokio::sync::broadcast::Sender<SseEvent>,
    version: String,
    git_rev: String,
}

impl std::fmt::Debug for EventBus {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("EventBus")
            .field("subscribers", &self.tx.receiver_count())
            .finish_non_exhaustive()
    }
}

impl EventBus {
    /// Create a bus with the given capacity.
    #[must_use]
    pub fn new(capacity: usize) -> Self {
        let (tx, _rx) = tokio::sync::broadcast::channel(capacity.max(8));
        Self {
            tx,
            version: env!("CARGO_PKG_VERSION").to_owned(),
            git_rev: "dev".to_owned(),
        }
    }

    /// Attach the build identity advertised in `Hello`.
    #[must_use]
    pub fn with_identity(mut self, version: impl Into<String>, git_rev: impl Into<String>) -> Self {
        self.version = version.into();
        self.git_rev = git_rev.into();
        self
    }

    /// Publish an event to all current subscribers (no-op without listeners).
    pub fn publish(&self, event: SseEvent) {
        // A send error only means "no active receivers"; that is expected.
        let _ = self.tx.send(event);
    }

    /// Subscribe to future events.
    #[must_use]
    pub fn subscribe(&self) -> tokio::sync::broadcast::Receiver<SseEvent> {
        self.tx.subscribe()
    }

    /// Number of active subscribers.
    #[must_use]
    pub fn subscriber_count(&self) -> usize {
        self.tx.receiver_count()
    }

    /// Build the initial `Hello` event for a newly connected client.
    #[must_use]
    pub fn hello_event(&self) -> SseEvent {
        SseEvent::Hello {
            version: self.version.clone(),
            git_rev: self.git_rev.clone(),
            capabilities: default_capabilities(),
            server_time_ms: crate::db::now_ms(),
        }
    }
}

impl Default for EventBus {
    fn default() -> Self {
        Self::new(EVENT_CHANNEL_CAPACITY)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn publish_reaches_subscribers() {
        let bus = EventBus::new(16).with_identity("0.1.0", "abc123");
        let mut rx = bus.subscribe();
        assert_eq!(bus.subscriber_count(), 1);
        bus.publish(SseEvent::Heartbeat {
            server_time_ms: 123,
        });
        let got = rx.recv().await;
        assert!(matches!(
            got,
            Ok(SseEvent::Heartbeat {
                server_time_ms: 123
            })
        ));
        let hello = bus.hello_event();
        match hello {
            SseEvent::Hello {
                version,
                git_rev,
                capabilities,
                ..
            } => {
                assert_eq!(version, "0.1.0");
                assert_eq!(git_rev, "abc123");
                assert!(capabilities.contains(&"watch".to_owned()));
                assert!(capabilities.contains(&"read".to_owned()));
            }
            other => panic!("expected Hello, got {other:?}"),
        }
    }

    #[test]
    fn publish_without_receivers_is_silent() {
        let bus = EventBus::new(8);
        bus.publish(SseEvent::Heartbeat { server_time_ms: 1 });
        assert_eq!(bus.subscriber_count(), 0);
    }
}
