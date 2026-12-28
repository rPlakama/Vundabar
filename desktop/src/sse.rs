//! Live SSE subscriber for `GET /api/v1/events` inside the headless core daemon.
//!
//! Feeds `active_scans`, `active_jobs`, and `library_updated` events into
//! [`DesktopStateSnapshot`] with exponential backoff reconnect and graceful
//! pause when unauthorized or limited behind `vundabar-external`.

use std::sync::Arc;
use std::time::Duration;

use tokio::sync::watch;
use vundabar_types::SseEvent;

use crate::client::ApiClientError;
use crate::daemon::CoreInner;
use crate::protocol::{DaemonFrame, LiveJobState, LiveScanState};
use crate::sse_parser::SseParser;

/// Background SSE loop terminated cleanly when `stop` becomes `true`.
pub(crate) async fn run_sse_loop(core: Arc<CoreInner>, mut stop: watch::Receiver<bool>) {
    let mut backoff = Duration::from_secs(1);

    loop {
        if *stop.borrow() {
            break;
        }
        let client = match core.client().await {
            Ok(c) => c,
            Err(_) => {
                if sleep_or_stop(Duration::from_secs(5), &mut stop).await {
                    break;
                }
                continue;
            }
        };
        let authed = core.snapshot.read().await.authenticated;
        if !authed {
            if sleep_or_stop(Duration::from_secs(3), &mut stop).await {
                break;
            }
            continue;
        }

        let resp_res = client.open_sse_stream().await;
        match resp_res {
            Ok(mut resp) => {
                backoff = Duration::from_secs(1);
                let mut parser = SseParser::new();
                loop {
                    tokio::select! {
                        chunk = resp.chunk() => {
                            match chunk {
                                Ok(Some(bytes)) => {
                                    for msg in parser.feed(&bytes) {
                                        handle_sse_data(&core, &msg.data).await;
                                    }
                                }
                                Ok(None) | Err(_) => break,
                            }
                        }
                        changed = stop.changed() => {
                            if changed.is_err() || *stop.borrow() {
                                return;
                            }
                        }
                    }
                }
            }
            Err(ApiClientError::Unauthorized(_)) => {
                backoff = Duration::from_secs(15);
            }
            Err(ApiClientError::Http { status: 404, .. }) => {
                core.next_snapshot(|s| s.external_bridge_limited = true)
                    .await;
                backoff = Duration::from_secs(30);
            }
            Err(_) => {
                backoff = (backoff * 2).min(Duration::from_secs(30));
            }
        }

        if sleep_or_stop(backoff, &mut stop).await {
            break;
        }
    }
}

async fn handle_sse_data(core: &Arc<CoreInner>, data: &str) {
    let Ok(ev) = serde_json::from_str::<SseEvent>(data) else {
        return;
    };
    match ev {
        SseEvent::Hello { capabilities, .. } => {
            let ao3 = capabilities.iter().any(|c| c == "ao3");
            let tr = capabilities.iter().any(|c| c == "translation");
            core.next_snapshot(|s| {
                s.ao3_available = ao3;
                s.translations_available = tr;
            })
            .await;
        }
        SseEvent::ScanProgress {
            library_id,
            library_name,
            phase,
            files_total,
            files_done,
            done,
            ..
        } => {
            let phase_str = format!("{phase:?}").to_ascii_lowercase();
            let entry = LiveScanState {
                library_id,
                library_name: library_name.clone(),
                phase: phase_str,
                files_total,
                files_done,
                done,
            };
            core.next_snapshot(|s| {
                s.active_scans.retain(|x| x.library_id != library_id);
                if !done {
                    s.active_scans.push(entry);
                }
            })
            .await;
            if done {
                let _ = core.events.send(DaemonFrame::Event {
                    kind: "scan_complete".to_owned(),
                    message: format!("Scan finished: {library_name}"),
                });
            }
        }
        SseEvent::JobProgress {
            job_id,
            kind,
            label,
            status,
            pct,
            message,
            done,
        } => {
            let status_str = format!("{status:?}").to_ascii_lowercase();
            let entry = LiveJobState {
                job_id: job_id.clone(),
                kind: kind.clone(),
                label,
                status: status_str,
                pct,
                message,
                done,
            };
            core.next_snapshot(|s| {
                s.active_jobs.retain(|x| x.job_id != job_id);
                if !done {
                    s.active_jobs.push(entry);
                }
            })
            .await;
            if kind == "translation" {
                let _ = core.events.send(DaemonFrame::Event {
                    kind: "translation_updated".to_owned(),
                    message: if done {
                        "Translation job updated".to_owned()
                    } else {
                        String::new()
                    },
                });
            }
        }
        SseEvent::LibraryUpdated { .. } => {
            core.refresh_from_server().await;
            let _ = core.events.send(DaemonFrame::Event {
                kind: "library_updated".to_owned(),
                message: "Library updated".to_owned(),
            });
        }
        SseEvent::Heartbeat { .. } => {}
    }
}

async fn sleep_or_stop(dur: Duration, stop: &mut watch::Receiver<bool>) -> bool {
    tokio::select! {
        _ = tokio::time::sleep(dur) => false,
        changed = stop.changed() => changed.is_err() || *stop.borrow(),
    }
}
