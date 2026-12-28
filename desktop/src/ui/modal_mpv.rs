//! In-app **`mpv` Playback Modal** controller over native `mpv` JSON IPC.
//!
//! Keeps `mpv` running in its separate hardware-accelerated native window
//! (full HDR10/Dolby Vision/TrueHD/DTS-HD passthrough) while giving the user
//! complete transport, scrub, chapter, audio/sub track, subtitle-delay, speed,
//! volume, skip-segment, HLS fallback, Up Next, and error recovery controls.

use gpui::{Context, FontWeight, SharedString, div, prelude::*, px};

use crate::protocol::{NowPlayingState, UiRequest};
use crate::ui::components::{
    filled_btn, filter_chip, format_duration, outlined_btn, pill_badge, tonal_btn,
};
use crate::ui::route::Route;
use crate::ui::shell::ShellView;
use crate::ui::theme::DesktopTheme;
use crate::ui::widgets::{destructive_btn, scrub_bar, section_card, stepper_row, toggle_chip};

impl ShellView {
    /// Render the full **`mpv` Playback Modal** overlay.
    pub(crate) fn render_mpv_modal(
        &self,
        np: &NowPlayingState,
        t: DesktopTheme,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let dur_ms = np.duration_ms.max(1);
        let pos_frac = ((np.position_ms as f64) / (dur_ms as f64)).clamp(0.0, 1.0) as f32;
        let active_seg = np
            .skip_segments
            .iter()
            .find(|seg| np.position_ms >= seg.start_ms && np.position_ms < seg.end_ms)
            .cloned();

        let mut body = div().flex().flex_col().gap(px(14.0));

        // Header
        body =
            body.child(
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .gap(px(12.0))
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(8.0))
                            .child(pill_badge(
                                if np.playback_mode == "hls" {
                                    "HLS Transcode"
                                } else {
                                    "Direct Play · mpv"
                                },
                                t.primary_container,
                                t.on_primary_container,
                            ))
                            .child(
                                div()
                                    .text_lg()
                                    .font_weight(FontWeight::BOLD)
                                    .text_color(t.on_surface)
                                    .child(SharedString::from(np.title.clone())),
                            ),
                    )
                    .child(
                        div()
                            .flex()
                            .gap(px(6.0))
                            .child(outlined_btn("mpv-m-detail", "Item Detail", t).on_click({
                                let item_id = np.item_id;
                                cx.listener(move |this, _, _, cx| {
                                    this.nav.data.modal = None;
                                    this.navigate(Route::WatchItem { id: item_id }, cx);
                                })
                            }))
                            .child(outlined_btn("mpv-m-close", "Hide (Esc)", t).on_click(
                                cx.listener(|this, _, _, cx| {
                                    this.nav.data.modal = None;
                                    cx.notify();
                                }),
                            ))
                            .child(
                                destructive_btn("mpv-m-stop", "Stop", t).on_click(cx.listener(
                                    |this, _, _, cx| {
                                        this.bridge.send(UiRequest::PlayerStop);
                                        this.nav.data.modal = None;
                                        cx.notify();
                                    },
                                )),
                            ),
                    ),
            );

        // Error recovery banner
        if let Some(ref err) = np.last_error {
            body = body.child(
                div()
                    .p(px(10.0))
                    .rounded(px(10.0))
                    .bg(t.error_container)
                    .text_xs()
                    .text_color(t.on_error_container)
                    .child(SharedString::from(format!("mpv error: {err}"))),
            );
        }

        // Scrub bar + quick chapter jumps
        let dur_secs = (np.duration_ms as f64) / 1000.0;
        let mut transport = div()
            .flex()
            .flex_wrap()
            .items_center()
            .justify_center()
            .gap(px(8.0));
        if !np.chapters.is_empty() {
            let cur_ch = np.current_chapter.unwrap_or(0);
            let max_ch = (np.chapters.len() as i64).saturating_sub(1);
            transport = transport.child(outlined_btn("mpv-m-pch", "⏮ Ch", t).on_click(
                cx.listener(move |this, _, _, cx| {
                    this.bridge.send(UiRequest::PlayerJumpChapter {
                        chapter_idx: (cur_ch - 1).max(0),
                    });
                    cx.notify();
                }),
            ));
            transport = transport.child(outlined_btn("mpv-m-nch", "Ch ⏭", t).on_click(
                cx.listener(move |this, _, _, cx| {
                    this.bridge.send(UiRequest::PlayerJumpChapter {
                        chapter_idx: (cur_ch + 1).min(max_ch),
                    });
                    cx.notify();
                }),
            ));
        }
        transport = transport
            .child(
                outlined_btn("mpv-m-b30", "−30s", t).on_click(cx.listener(|this, _, _, cx| {
                    this.bridge
                        .send(UiRequest::PlayerSeek { delta_secs: -30.0 });
                    cx.notify();
                })),
            )
            .child(
                outlined_btn("mpv-m-b10", "−10s", t).on_click(cx.listener(|this, _, _, cx| {
                    this.bridge
                        .send(UiRequest::PlayerSeek { delta_secs: -10.0 });
                    cx.notify();
                })),
            )
            .child(
                filled_btn(
                    "mpv-m-pause",
                    if np.paused { "▶ Resume" } else { "⏸ Pause" },
                    t,
                )
                .on_click(cx.listener(|this, _, _, cx| {
                    this.bridge.send(UiRequest::PlayerTogglePause);
                    cx.notify();
                })),
            )
            .child(
                outlined_btn("mpv-m-f10", "+10s", t).on_click(cx.listener(|this, _, _, cx| {
                    this.bridge.send(UiRequest::PlayerSeek { delta_secs: 10.0 });
                    cx.notify();
                })),
            )
            .child(
                outlined_btn("mpv-m-f30", "+30s", t).on_click(cx.listener(|this, _, _, cx| {
                    this.bridge.send(UiRequest::PlayerSeek { delta_secs: 30.0 });
                    cx.notify();
                })),
            );

        if let Some(seg) = active_seg {
            let skip_to = (seg.end_ms as f64) / 1000.0;
            let label = format!("Skip {}", seg.kind);
            transport = transport.child(tonal_btn("mpv-m-skip", label, t).on_click(cx.listener(
                move |this, _, _, cx| {
                    this.bridge
                        .send(UiRequest::PlayerSeekAbsolute { pos_secs: skip_to });
                    cx.notify();
                },
            )));
        }

        // Quick percentage seek chips
        let mut seek_pcts = div().flex().gap(px(6.0)).justify_center();
        for pct in [0u32, 25, 50, 75, 90] {
            let target_s = dur_secs * (f64::from(pct) / 100.0);
            seek_pcts = seek_pcts.child(
                filter_chip(format!("mpv-pct-{pct}"), format!("{pct}%"), false, t).on_click(
                    cx.listener(move |this, _, _, cx| {
                        if dur_secs > 0.0 {
                            this.bridge
                                .send(UiRequest::PlayerSeekAbsolute { pos_secs: target_s });
                            cx.notify();
                        }
                    }),
                ),
            );
        }

        body = body
            .child(scrub_bar(
                "mpv-m-scrub",
                pos_frac,
                format_duration(np.position_ms),
                format_duration(np.duration_ms),
                t,
            ))
            .child(seek_pcts)
            .child(transport);

        // Speed, Volume & Subtitle Delay steppers
        let cur_vol = np.volume;
        let cur_spd = np.speed;
        let cur_delay = np.sub_delay_secs;
        let muted = np.muted;

        let mut controls_card = section_card(Some("Playback Controls"), None, t);
        controls_card = controls_card
            .child(stepper_row(
                "Volume",
                if muted {
                    "Muted".to_owned()
                } else {
                    format!("{cur_vol:.0}%")
                },
                div()
                    .flex()
                    .gap(px(4.0))
                    .child(
                        toggle_chip("mpv-m-mute", "Mute", muted, t).on_click(cx.listener(
                            |this, _, _, cx| {
                                this.bridge.send(UiRequest::PlayerToggleMute);
                                cx.notify();
                            },
                        )),
                    )
                    .child(outlined_btn("mpv-m-vdec", "−10", t).on_click(cx.listener(
                        move |this, _, _, cx| {
                            this.bridge.send(UiRequest::PlayerSetVolume {
                                volume: (cur_vol - 10.0).clamp(0.0, 150.0),
                            });
                            cx.notify();
                        },
                    )))
                    .into_any_element(),
                outlined_btn("mpv-m-vinc", "+10", t)
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.bridge.send(UiRequest::PlayerSetVolume {
                            volume: (cur_vol + 10.0).clamp(0.0, 150.0),
                        });
                        cx.notify();
                    }))
                    .into_any_element(),
                t,
            ))
            .child(stepper_row(
                "Speed",
                format!("{cur_spd:.2}×"),
                outlined_btn("mpv-m-sdec", "−0.25", t)
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.bridge.send(UiRequest::PlayerSetSpeed {
                            speed: (cur_spd - 0.25).clamp(0.5, 3.0),
                        });
                        cx.notify();
                    }))
                    .into_any_element(),
                outlined_btn("mpv-m-sinc", "+0.25", t)
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.bridge.send(UiRequest::PlayerSetSpeed {
                            speed: (cur_spd + 0.25).clamp(0.5, 3.0),
                        });
                        cx.notify();
                    }))
                    .into_any_element(),
                t,
            ))
            .child(stepper_row(
                "Subtitle Delay",
                format!("{cur_delay:+.2}s"),
                outlined_btn("mpv-m-ddec", "−0.25s", t)
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.bridge.send(UiRequest::PlayerSetSubtitleDelay {
                            delay_secs: cur_delay - 0.25,
                        });
                        cx.notify();
                    }))
                    .into_any_element(),
                outlined_btn("mpv-m-dinc", "+0.25s", t)
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.bridge.send(UiRequest::PlayerSetSubtitleDelay {
                            delay_secs: cur_delay + 0.25,
                        });
                        cx.notify();
                    }))
                    .into_any_element(),
                t,
            ));
        if cur_delay.abs() > 0.01 {
            controls_card = controls_card.child(div().flex().justify_end().child(
                outlined_btn("mpv-m-dreset", "Reset Subtitle Delay (0.00s)", t).on_click(
                    cx.listener(|this, _, _, cx| {
                        this.bridge
                            .send(UiRequest::PlayerSetSubtitleDelay { delay_secs: 0.0 });
                        cx.notify();
                    }),
                ),
            ));
        }

        let mut speed_presets = div().flex().flex_wrap().gap(px(6.0));
        for rate in [0.75_f64, 1.0, 1.25, 1.5, 2.0] {
            let active = (cur_spd - rate).abs() < 0.05;
            speed_presets = speed_presets.child(
                filter_chip(format!("mpv-spd-{rate}"), format!("{rate}×"), active, t).on_click(
                    cx.listener(move |this, _, _, cx| {
                        this.bridge.send(UiRequest::PlayerSetSpeed { speed: rate });
                        cx.notify();
                    }),
                ),
            );
        }
        controls_card = controls_card.child(speed_presets);
        body = body.child(controls_card);

        // Audio & Subtitle tracks
        if !np.audio_tracks.is_empty() || !np.sub_tracks.is_empty() {
            let mut tracks_card = section_card(Some("Tracks"), None, t);
            if !np.audio_tracks.is_empty() {
                let mut row = div().flex().flex_wrap().gap(px(6.0));
                for tr in &np.audio_tracks {
                    let aid = tr.id;
                    let selected = np.selected_aid == Some(aid) || tr.selected;
                    let label = format!(
                        "{} {}",
                        tr.lang.as_deref().unwrap_or("und"),
                        tr.title
                            .as_deref()
                            .or(tr.codec.as_deref())
                            .unwrap_or("Audio")
                    );
                    row = row.child(
                        filter_chip(format!("mpv-aid-{aid}"), label, selected, t).on_click(
                            cx.listener(move |this, _, _, cx| {
                                this.bridge.send(UiRequest::PlayerSetAudioTrack { aid });
                                cx.notify();
                            }),
                        ),
                    );
                }
                tracks_card = tracks_card
                    .child(
                        div()
                            .text_xs()
                            .text_color(t.on_surface_variant)
                            .child("Audio"),
                    )
                    .child(row);
            }
            if !np.sub_tracks.is_empty() {
                let mut row = div().flex().flex_wrap().gap(px(6.0)).child(
                    filter_chip(
                        "mpv-sid-off",
                        "Off",
                        np.selected_sid.is_none() || np.selected_sid == Some(0),
                        t,
                    )
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.bridge
                            .send(UiRequest::PlayerSetSubtitleTrack { sid: 0 });
                        cx.notify();
                    })),
                );
                for tr in &np.sub_tracks {
                    let sid = tr.id;
                    let selected = np.selected_sid == Some(sid) || tr.selected;
                    let label = format!(
                        "{} {}",
                        tr.lang.as_deref().unwrap_or("und"),
                        tr.title.as_deref().or(tr.codec.as_deref()).unwrap_or("Sub")
                    );
                    row = row.child(
                        filter_chip(format!("mpv-sid-{sid}"), label, selected, t).on_click(
                            cx.listener(move |this, _, _, cx| {
                                this.bridge.send(UiRequest::PlayerSetSubtitleTrack { sid });
                                cx.notify();
                            }),
                        ),
                    );
                }
                tracks_card = tracks_card
                    .child(
                        div()
                            .text_xs()
                            .text_color(t.on_surface_variant)
                            .child("Subtitles"),
                    )
                    .child(row);
            }
            body = body.child(tracks_card);
        }

        // Chapters
        if !np.chapters.is_empty() {
            let mut ch_card = section_card(Some("Chapters"), None, t);
            let mut ch_list = div().flex().flex_wrap().gap(px(6.0));
            for ch in &np.chapters {
                let cidx = ch.index;
                let active = np.current_chapter == Some(cidx);
                let label = format!("{} · {}", ch.title, format_duration(ch.start_ms));
                ch_list = ch_list.child(
                    filter_chip(format!("mpv-ch-{cidx}"), label, active, t).on_click(cx.listener(
                        move |this, _, _, cx| {
                            this.bridge
                                .send(UiRequest::PlayerJumpChapter { chapter_idx: cidx });
                            cx.notify();
                        },
                    )),
                );
            }
            ch_card = ch_card.child(ch_list);
            body = body.child(ch_card);
        }

        // Footer: HLS fallback + Up Next
        let mut footer = div()
            .flex()
            .flex_wrap()
            .items_center()
            .justify_between()
            .gap(px(10.0));
        if np.fallback_hls_url.is_some() && np.playback_mode != "hls" {
            footer = footer.child(
                outlined_btn("mpv-m-hls", "Switch to HLS transcode", t).on_click(cx.listener(
                    |this, _, _, cx| {
                        this.bridge.send(UiRequest::PlayerSwitchFallbackHls);
                        this.bridge.set_toast("Switching to HLS fallback…");
                        cx.notify();
                    },
                )),
            );
        }
        if let Some(ref next_title) = np.next_item_title {
            footer = footer.child(
                tonal_btn("mpv-m-next", format!("Next: {next_title} ›"), t).on_click(cx.listener(
                    |this, _, _, cx| {
                        this.bridge.send(UiRequest::PlayerPlayNext);
                        cx.notify();
                    },
                )),
            );
        }
        body = body.child(footer);

        div()
            .id("mpv-modal-backdrop")
            .absolute()
            .inset_0()
            .bg(gpui::rgba(0x000000B0))
            .flex()
            .items_center()
            .justify_center()
            .p(px(24.0))
            .on_mouse_down(
                gpui::MouseButton::Left,
                cx.listener(|this, _, _, cx| {
                    this.nav.data.modal = None;
                    cx.notify();
                }),
            )
            .child(
                div()
                    .id("mpv-modal-panel")
                    .w_full()
                    .max_w(px(760.0))
                    .max_h(px(740.0))
                    .overflow_y_scroll()
                    .p(px(22.0))
                    .rounded(px(22.0))
                    .bg(t.surface_container)
                    .border_1()
                    .border_color(t.outline_variant)
                    .on_mouse_down(gpui::MouseButton::Left, |_, _, cx| {
                        cx.stop_propagation();
                    })
                    .child(body),
            )
    }
}
