//! Tabbed Settings (`Appearance` | `Playback` | `Account`).

use gpui::{Context, FontWeight, SharedString, Window, div, prelude::*, px};
use vundabar_types::SubtitleMode;

use crate::protocol::UiRequest;
use crate::ui::bridge::BridgeState;
use crate::ui::components::{
    empty_state, filled_btn, filter_chip, format_bytes, outlined_btn, pill_badge, section_header,
    tonal_btn,
};
use crate::ui::i18n::{DesktopLocale, tr};
use crate::ui::route::{Route, SettingsTab};
use crate::ui::shell::ShellView;
use crate::ui::state::{ConfirmAction, ModalState};
use crate::ui::theme::{DesktopTheme, ThemeMode};
use crate::ui::widgets::{destructive_btn, section_card, stepper_row, toggle_chip, warning_banner};

impl ShellView {
    pub(crate) fn render_settings_view(
        &self,
        tab: SettingsTab,
        st: &BridgeState,
        window: &Window,
        t: DesktopTheme,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let locale = self.nav.locale;
        let mut col = div().flex().flex_col().gap(px(16.0)).max_w(px(820.0));
        col = col.child(section_header(tr(locale, "settings.title"), None, t));

        let tabs = div()
            .flex()
            .gap(px(8.0))
            .child(
                filter_chip(
                    "set-tab-app",
                    tr(locale, "settings.appearance"),
                    tab == SettingsTab::Appearance,
                    t,
                )
                .on_click(cx.listener(|this, _, _, cx| {
                    this.navigate(
                        Route::Settings {
                            tab: SettingsTab::Appearance,
                        },
                        cx,
                    );
                })),
            )
            .child(
                filter_chip(
                    "set-tab-play",
                    tr(locale, "settings.playback"),
                    tab == SettingsTab::Playback,
                    t,
                )
                .on_click(cx.listener(|this, _, _, cx| {
                    this.navigate(
                        Route::Settings {
                            tab: SettingsTab::Playback,
                        },
                        cx,
                    );
                })),
            )
            .child(
                filter_chip(
                    "set-tab-acc",
                    tr(locale, "settings.account"),
                    tab == SettingsTab::Account,
                    t,
                )
                .on_click(cx.listener(|this, _, _, cx| {
                    this.navigate(
                        Route::Settings {
                            tab: SettingsTab::Account,
                        },
                        cx,
                    );
                })),
            );
        col = col.child(tabs);

        match tab {
            SettingsTab::Appearance => {
                let mut modes = div().flex().flex_wrap().gap(px(8.0));
                for mode in ThemeMode::ALL {
                    modes = modes.child(
                        filter_chip(
                            format!("theme-mode-{mode:?}"),
                            mode.label(),
                            self.nav.theme_mode == mode,
                            t,
                        )
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.nav.theme_mode = mode;
                            this.persist_prefs();
                            cx.notify();
                        })),
                    );
                }
                let mut locales = div().flex().flex_wrap().gap(px(8.0));
                for loc in DesktopLocale::ALL {
                    locales = locales.child(
                        filter_chip(
                            format!("locale-{}", loc.code()),
                            loc.label(),
                            self.nav.locale == loc,
                            t,
                        )
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.nav.locale = loc;
                            this.persist_prefs();
                            cx.notify();
                        })),
                    );
                }
                let used = format_bytes(st.snapshot.offline_cache_bytes.max(0) as u64);
                let limit_bytes = st.snapshot.prefs.cache_limit_bytes;
                let mut limit_row = div().flex().flex_wrap().gap(px(6.0));
                for (mib, label) in [
                    (256_i64, "256 MiB"),
                    (512, "512 MiB"),
                    (1024, "1 GiB"),
                    (2048, "2 GiB"),
                ] {
                    let bytes = mib * 1024 * 1024;
                    limit_row = limit_row.child(
                        filter_chip(format!("cl-{mib}"), label, limit_bytes == bytes, t).on_click(
                            cx.listener(move |this, _, _, cx| {
                                this.bridge.send(UiRequest::SetCacheLimit { bytes });
                                this.bridge.set_toast(format!("Cache limit set to {label}"));
                                cx.notify();
                            }),
                        ),
                    );
                }

                col = col
                    .child(
                        section_card(
                            Some("Theme Polarity"),
                            Some("Auto reads GNOME/Linux color-scheme; cover palettes override detail views."),
                            t,
                        )
                        .child(modes),
                    )
                    .child(section_card(Some("Language"), None, t).child(locales))
                    .child(
                        section_card(
                            Some("Image Cache"),
                            Some(&format!("Currently cached: {used} (limit: {})", format_bytes(limit_bytes.max(0) as u64))),
                            t,
                        )
                        .child(limit_row)
                        .child(
                            div().flex().child(
                                outlined_btn("cache-purge", "Purge Cache", t).on_click(cx.listener(
                                    |this, _, _, cx| {
                                        this.nav.data.modal = Some(ModalState::Confirm {
                                            title: "Purge artwork cache?".to_owned(),
                                            body: "Cached posters and pages will be re-fetched on demand.".to_owned(),
                                            confirm_label: "Purge".to_owned(),
                                            action: ConfirmAction::PurgeCache,
                                        });
                                        cx.notify();
                                    },
                                )),
                            ),
                        ),
                    );
            }
            SettingsTab::Playback => {
                let sp = &self.nav.data.watch_playback_prefs;
                let mpv = &self.nav.data.mpv_prefs;
                let mut sub_modes = div().flex().flex_wrap().gap(px(6.0));
                for sm in [
                    SubtitleMode::Auto,
                    SubtitleMode::Smart,
                    SubtitleMode::Always,
                    SubtitleMode::Forced,
                    SubtitleMode::Off,
                ] {
                    sub_modes = sub_modes.child(
                        filter_chip(
                            format!("pb-sm-{sm:?}"),
                            sm.as_str(),
                            sp.subtitle_mode == sm,
                            t,
                        )
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.nav.data.watch_playback_prefs.subtitle_mode = sm;
                            cx.notify();
                        })),
                    );
                }
                let auto_next = sp.auto_play_next;
                let hwdec = mpv.hwdec;
                let spd = mpv.default_speed;
                let vol = mpv.default_volume;
                let scale = mpv.subtitle_scale;

                col = col
                    .child(
                        section_card(
                            Some("Server-Synced Playback Preferences"),
                            Some("Applied across Desktop, Web, and Android."),
                            t,
                        )
                        .child(
                            div()
                                .text_xs()
                                .text_color(t.on_surface_variant)
                                .child("Preferred Audio Language"),
                        )
                        .child(self.pb_audio_lang.render_box(
                            "pb-alang",
                            false,
                            window,
                            t,
                            |this, ev, _, cx| {
                                let _ = this.pb_audio_lang.handle_key_down(ev, cx);
                                cx.notify();
                            },
                            cx,
                        ))
                        .child(
                            div()
                                .text_xs()
                                .text_color(t.on_surface_variant)
                                .child("Preferred Subtitle Language"),
                        )
                        .child(self.pb_sub_lang.render_box(
                            "pb-slang",
                            false,
                            window,
                            t,
                            |this, ev, _, cx| {
                                let _ = this.pb_sub_lang.handle_key_down(ev, cx);
                                cx.notify();
                            },
                            cx,
                        ))
                        .child(sub_modes)
                        .child(
                            toggle_chip("pb-autonext", "Auto-play next episode", auto_next, t)
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.nav.data.watch_playback_prefs.auto_play_next =
                                        !this.nav.data.watch_playback_prefs.auto_play_next;
                                    cx.notify();
                                })),
                        )
                        .child(
                            filled_btn("pb-save", "Save Playback Preferences", t).on_click(
                                cx.listener(|this, _, _, cx| {
                                    let al = this.pb_audio_lang.value.trim().to_owned();
                                    let sl = this.pb_sub_lang.value.trim().to_owned();
                                    this.nav.data.watch_playback_prefs.audio_language =
                                        (!al.is_empty()).then_some(al);
                                    this.nav.data.watch_playback_prefs.subtitle_language =
                                        (!sl.is_empty()).then_some(sl);
                                    this.bridge.send(UiRequest::SaveWatchPlaybackPrefs {
                                        prefs: this.nav.data.watch_playback_prefs.clone(),
                                    });
                                    this.bridge.set_toast("Playback preferences saved");
                                    cx.notify();
                                }),
                            ),
                        ),
                    )
                    .child(
                        section_card(Some("Local mpv Options"), None, t)
                            .child(
                                toggle_chip("mpv-hwdec", "Hardware decoding (auto-safe)", hwdec, t)
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.nav.data.mpv_prefs.hwdec =
                                            !this.nav.data.mpv_prefs.hwdec;
                                        this.persist_prefs();
                                        cx.notify();
                                    })),
                            )
                            .child(stepper_row(
                                "Default Speed",
                                format!("{spd:.2}×"),
                                outlined_btn("lmpv-sd", "−", t)
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.nav.data.mpv_prefs.default_speed =
                                            (this.nav.data.mpv_prefs.default_speed - 0.25)
                                                .clamp(0.5, 3.0);
                                        this.persist_prefs();
                                        cx.notify();
                                    }))
                                    .into_any_element(),
                                outlined_btn("lmpv-si", "+", t)
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.nav.data.mpv_prefs.default_speed =
                                            (this.nav.data.mpv_prefs.default_speed + 0.25)
                                                .clamp(0.5, 3.0);
                                        this.persist_prefs();
                                        cx.notify();
                                    }))
                                    .into_any_element(),
                                t,
                            ))
                            .child(stepper_row(
                                "Default Volume",
                                format!("{vol:.0}%"),
                                outlined_btn("lmpv-vd", "−10", t)
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.nav.data.mpv_prefs.default_volume =
                                            (this.nav.data.mpv_prefs.default_volume - 10.0)
                                                .clamp(0.0, 150.0);
                                        this.persist_prefs();
                                        cx.notify();
                                    }))
                                    .into_any_element(),
                                outlined_btn("lmpv-vi", "+10", t)
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.nav.data.mpv_prefs.default_volume =
                                            (this.nav.data.mpv_prefs.default_volume + 10.0)
                                                .clamp(0.0, 150.0);
                                        this.persist_prefs();
                                        cx.notify();
                                    }))
                                    .into_any_element(),
                                t,
                            ))
                            .child(stepper_row(
                                "Subtitle Scale",
                                format!("{scale:.2}×"),
                                outlined_btn("lmpv-ssd", "−0.1", t)
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.nav.data.mpv_prefs.subtitle_scale =
                                            (this.nav.data.mpv_prefs.subtitle_scale - 0.1)
                                                .clamp(0.5, 2.5);
                                        this.persist_prefs();
                                        cx.notify();
                                    }))
                                    .into_any_element(),
                                outlined_btn("lmpv-ssi", "+0.1", t)
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.nav.data.mpv_prefs.subtitle_scale =
                                            (this.nav.data.mpv_prefs.subtitle_scale + 0.1)
                                                .clamp(0.5, 2.5);
                                        this.persist_prefs();
                                        cx.notify();
                                    }))
                                    .into_any_element(),
                                t,
                            )),
                    );
            }
            SettingsTab::Account => {
                let user_label = st
                    .snapshot
                    .username
                    .clone()
                    .unwrap_or_else(|| "Not signed in".to_owned());
                col =
                    col.child(
                        section_card(Some(&user_label), Some(&st.snapshot.server_url), t).child(
                            div()
                                .flex()
                                .flex_wrap()
                                .gap(px(8.0))
                                .child(
                                    outlined_btn("acc-connect", "Switch Server / Sign in", t)
                                        .on_click(cx.listener(|this, _, _, cx| {
                                            this.navigate(Route::Auth, cx);
                                        })),
                                )
                                .child(tonal_btn("acc-logout", "Sign out", t).on_click(
                                    cx.listener(|this, _, _, cx| {
                                        this.bridge.send(UiRequest::Logout);
                                        this.navigate(Route::Auth, cx);
                                    }),
                                ))
                                .child(
                                    destructive_btn("acc-so-all", "Sign out all sessions", t)
                                        .on_click(cx.listener(|this, _, _, cx| {
                                            this.nav.data.modal = Some(ModalState::Confirm {
                                            title: "Sign out of all devices?".to_owned(),
                                            body:
                                                "Revokes every active session including this one."
                                                    .to_owned(),
                                            confirm_label: "Sign out all".to_owned(),
                                            action: ConfirmAction::SignOutAll,
                                        });
                                            cx.notify();
                                        })),
                                ),
                        ),
                    );

                // Change Password
                col = col.child(
                    section_card(Some("Change Password"), None, t)
                        .child(self.form_pass.render_box(
                            "cp-cur",
                            false,
                            window,
                            t,
                            |this, ev, _, cx| {
                                let _ = this.form_pass.handle_key_down(ev, cx);
                                cx.notify();
                            },
                            cx,
                        ))
                        .child(self.form_pass2.render_box(
                            "cp-new",
                            false,
                            window,
                            t,
                            |this, ev, _, cx| {
                                let _ = this.form_pass2.handle_key_down(ev, cx);
                                cx.notify();
                            },
                            cx,
                        ))
                        .child(outlined_btn("cp-save", "Update Password", t).on_click(
                            cx.listener(|this, _, _, cx| {
                                let cur = this.form_pass.value.clone();
                                let next = this.form_pass2.value.clone();
                                if cur.is_empty() || next.is_empty() {
                                    return;
                                }
                                this.bridge.send(UiRequest::ChangePassword {
                                    current_password: cur,
                                    new_password: next,
                                });
                                this.form_pass.clear();
                                this.form_pass2.clear();
                                this.bridge.set_toast("Password update sent");
                                cx.notify();
                            }),
                        )),
                );

                // One-time created API key token banner (fixes previously unrendered field!)
                if let Some(ref token) = self.nav.data.created_api_key_token {
                    let tok_copy = token.clone();
                    col = col.child(warning_banner(
                        "New API Key Created (shown once!)",
                        token,
                        Some(
                            div()
                                .flex()
                                .gap(px(6.0))
                                .child(tonal_btn("ak-copy", "Copy", t).on_click(cx.listener(
                                    move |this, _, _, cx| {
                                        cx.write_to_clipboard(gpui::ClipboardItem::new_string(
                                            tok_copy.clone(),
                                        ));
                                        this.bridge.set_toast("API key copied to clipboard");
                                        cx.notify();
                                    },
                                )))
                                .child(outlined_btn("ak-dismiss", "Dismiss", t).on_click(
                                    cx.listener(|this, _, _, cx| {
                                        this.nav.data.created_api_key_token = None;
                                        cx.notify();
                                    }),
                                ))
                                .into_any_element(),
                        ),
                        t,
                    ));
                }

                // API Keys
                let create_ak = filled_btn("ak-open-create", "+ Create API Key", t)
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.form_a.clear();
                        this.nav.data.modal = Some(ModalState::CreateApiKey);
                        cx.notify();
                    }))
                    .into_any_element();
                col = col.child(section_header("API Keys", Some(create_ak), t));
                if self.nav.data.api_keys.is_empty() {
                    col = col.child(empty_state(
                        "No API keys",
                        "Create a scoped API key for scripts, mobile, or external bridge clients.",
                        t,
                    ));
                } else {
                    for k in &self.nav.data.api_keys {
                        let kid = k.id;
                        let kname = k.name.clone();
                        col = col.child(
                            div()
                                .flex()
                                .items_center()
                                .justify_between()
                                .p(px(12.0))
                                .rounded(px(12.0))
                                .bg(t.surface_container_low)
                                .border_1()
                                .border_color(t.outline_variant)
                                .child(
                                    div()
                                        .flex()
                                        .items_center()
                                        .gap(px(8.0))
                                        .child(
                                            div()
                                                .text_sm()
                                                .text_color(t.on_surface)
                                                .child(SharedString::from(format!(
                                                    "{} ({}…)",
                                                    k.name, k.prefix
                                                ))),
                                        )
                                        .child(pill_badge(
                                            if k.allow_external { "external" } else { "local" },
                                            if k.allow_external {
                                                t.tertiary_container
                                            } else {
                                                t.surface_container_high
                                            },
                                            if k.allow_external {
                                                t.on_tertiary_container
                                            } else {
                                                t.on_surface_variant
                                            },
                                        )),
                                )
                                .child(
                                    destructive_btn(format!("revoke-key-{kid}"), "Revoke", t)
                                        .on_click(cx.listener(move |this, _, _, cx| {
                                            this.nav.data.modal = Some(ModalState::Confirm {
                                                title: format!("Revoke API key “{kname}”?"),
                                                body: "Clients using this key will lose access immediately.".to_owned(),
                                                confirm_label: "Revoke".to_owned(),
                                                action: ConfirmAction::RevokeApiKey { key_id: kid },
                                            });
                                            cx.notify();
                                        })),
                                ),
                        );
                    }
                }

                // Active Sessions
                col = col.child(section_header("Active Sessions", None, t));
                for s in &self.nav.data.sessions {
                    let sid = s.id;
                    let is_cur = s.current;
                    col = col.child(
                        div()
                            .flex()
                            .items_center()
                            .justify_between()
                            .p(px(12.0))
                            .rounded(px(12.0))
                            .bg(t.surface_container_low)
                            .border_1()
                            .border_color(t.outline_variant)
                            .child(
                                div()
                                    .flex()
                                    .items_center()
                                    .gap(px(8.0))
                                    .child(
                                        div()
                                            .text_xs()
                                            .font_weight(FontWeight::MEDIUM)
                                            .text_color(t.on_surface)
                                            .child(SharedString::from(
                                                s.user_agent
                                                    .clone()
                                                    .unwrap_or_else(|| "Unknown client".to_owned()),
                                            )),
                                    )
                                    .child(pill_badge(
                                        if is_cur { "Current" } else { "Active" },
                                        t.secondary_container,
                                        t.on_secondary_container,
                                    )),
                            )
                            .child(
                                outlined_btn(format!("rev-sess-{sid}"), "Revoke", t).on_click(
                                    cx.listener(move |this, _, _, cx| {
                                        this.nav.data.modal = Some(ModalState::Confirm {
                                            title: "Revoke session?".to_owned(),
                                            body: "That device will need to sign in again."
                                                .to_owned(),
                                            confirm_label: "Revoke".to_owned(),
                                            action: ConfirmAction::RevokeSession {
                                                session_id: sid,
                                            },
                                        });
                                        cx.notify();
                                    }),
                                ),
                            ),
                    );
                }
            }
        }
        col
    }
}
