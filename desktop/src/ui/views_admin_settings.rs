//! Admin Dashboard Tab 6: `Settings & Branding` + Backups (Export / Download / Dry-run Restore).

use gpui::{Context, FontWeight, SharedString, div, prelude::*, px};
use vundabar_types::ServerSettingsUpdate;

use crate::protocol::UiRequest;
use crate::ui::components::{
    filled_btn, filter_chip, format_bytes, outlined_btn, pill_badge, tonal_btn,
};
use crate::ui::route::AdminTab;
use crate::ui::shell::ShellView;
use crate::ui::state::ModalState;
use crate::ui::theme::DesktopTheme;
use crate::ui::widgets::{kv_row, section_card, stepper_row, toggle_chip};

impl ShellView {
    pub(crate) fn render_admin_settings(
        &self,
        t: DesktopTheme,
        cx: &mut Context<Self>,
    ) -> gpui::Div {
        let d = &self.nav.data;
        let mut col = div().flex().flex_col().gap(px(14.0));

        if let Some(ref s) = d.admin_settings {
            let mut hw_row = div().flex().flex_wrap().gap(px(6.0));
            for mode in ["none", "vaapi", "nvenc", "qsv"] {
                let m_owned = mode.to_owned();
                hw_row = hw_row.child(
                    filter_chip(format!("as-hw-{mode}"), mode, s.hw_transcode == mode, t).on_click(
                        cx.listener(move |this, _, _, cx| {
                            let update = ServerSettingsUpdate {
                                hw_transcode: Some(m_owned.clone()),
                                ..Default::default()
                            };
                            this.bridge.send(UiRequest::SaveAdminSettings { update });
                            this.bridge.set_toast("HW transcode updated");
                            this.load_admin_tab(AdminTab::Settings, cx);
                        }),
                    ),
                );
            }
            let budget = s.search_index_budget_mib;
            let retention = s.backup_retention;
            let ao3_cfg = s.ao3.clone();

            col = col
                .child(
                    section_card(Some("Branding & Core"), None, t)
                        .child(kv_row("Title", s.branding.title.clone(), t))
                        .child(kv_row("Tagline", s.branding.tagline.clone(), t))
                        .child(
                            div()
                                .flex()
                                .flex_col()
                                .gap(px(4.0))
                                .child(
                                    div()
                                        .text_xs()
                                        .text_color(t.on_surface_variant)
                                        .child("HW Transcode"),
                                )
                                .child(hw_row),
                        )
                        .child(stepper_row(
                            "Search Index Budget",
                            format!("{budget} MiB"),
                            outlined_btn("as-sib-d", "−64", t)
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    let update = ServerSettingsUpdate {
                                        search_index_budget_mib: Some(
                                            (budget - 64).clamp(64, 1024),
                                        ),
                                        ..Default::default()
                                    };
                                    this.bridge.send(UiRequest::SaveAdminSettings { update });
                                    this.load_admin_tab(AdminTab::Settings, cx);
                                }))
                                .into_any_element(),
                            outlined_btn("as-sib-i", "+64", t)
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    let update = ServerSettingsUpdate {
                                        search_index_budget_mib: Some(
                                            (budget + 64).clamp(64, 1024),
                                        ),
                                        ..Default::default()
                                    };
                                    this.bridge.send(UiRequest::SaveAdminSettings { update });
                                    this.load_admin_tab(AdminTab::Settings, cx);
                                }))
                                .into_any_element(),
                            t,
                        ))
                        .child(stepper_row(
                            "Backup Retention",
                            retention.to_string(),
                            outlined_btn("as-br-d", "−", t)
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    let update = ServerSettingsUpdate {
                                        backup_retention: Some((retention - 1).clamp(1, 30)),
                                        ..Default::default()
                                    };
                                    this.bridge.send(UiRequest::SaveAdminSettings { update });
                                    this.load_admin_tab(AdminTab::Settings, cx);
                                }))
                                .into_any_element(),
                            outlined_btn("as-br-i", "+", t)
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    let update = ServerSettingsUpdate {
                                        backup_retention: Some((retention + 1).clamp(1, 30)),
                                        ..Default::default()
                                    };
                                    this.bridge.send(UiRequest::SaveAdminSettings { update });
                                    this.load_admin_tab(AdminTab::Settings, cx);
                                }))
                                .into_any_element(),
                            t,
                        )),
                )
                .child(
                    section_card(Some("AO3 & Translation Defaults"), None, t)
                        .child(
                            toggle_chip("as-ao3-en", "AO3 Integration Enabled", ao3_cfg.enabled, t)
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    let mut next = ao3_cfg.clone();
                                    next.enabled = !next.enabled;
                                    let update = ServerSettingsUpdate {
                                        ao3: Some(next),
                                        ..Default::default()
                                    };
                                    this.bridge.send(UiRequest::SaveAdminSettings { update });
                                    this.bridge.set_toast("AO3 setting updated");
                                    this.load_admin_tab(AdminTab::Settings, cx);
                                })),
                        )
                        .child(kv_row("AO3 Base URL", s.ao3.base_url.clone(), t))
                        .child(kv_row(
                            "AO3 Rate Limit",
                            format!("{} req/min", s.ao3.rate_limit_rpm),
                            t,
                        ))
                        .child(kv_row(
                            "Translation Provider",
                            s.translation.default_provider.clone(),
                            t,
                        ))
                        .child(kv_row(
                            "Translation Pair",
                            format!(
                                "{} → {}",
                                s.translation.default_source_language,
                                s.translation.default_target_language
                            ),
                            t,
                        )),
                );

            let mut pcard = section_card(Some("Metadata Providers"), None, t);
            for p in &s.metadata_providers {
                pcard = pcard.child(
                    div()
                        .flex()
                        .items_center()
                        .justify_between()
                        .child(
                            div()
                                .text_xs()
                                .font_weight(FontWeight::MEDIUM)
                                .child(SharedString::from(format!("{} ({})", p.name, p.base_url))),
                        )
                        .child(pill_badge(
                            if p.enabled { "enabled" } else { "disabled" },
                            if p.enabled {
                                t.primary_container
                            } else {
                                t.surface_container_high
                            },
                            if p.enabled {
                                t.on_primary_container
                            } else {
                                t.on_surface_variant
                            },
                        )),
                );
            }
            col = col.child(pcard);
        }

        // Backups section
        let mut bk_card = section_card(Some("Backups"), None, t).child(div().flex().child(
            filled_btn("bk-export", "Export New Backup", t).on_click(cx.listener(
                |this, _, _, cx| {
                    this.bridge.send(UiRequest::ExportAdminBackup);
                    this.bridge.set_toast("Exporting backup…");
                    this.load_admin_tab(AdminTab::Settings, cx);
                },
            )),
        ));
        for b in &d.admin_backups {
            let fname_dl = b.file_name.clone();
            let fname_rs = b.file_name.clone();
            bk_card = bk_card.child(
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .gap(px(10.0))
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .child(
                                div()
                                    .text_xs()
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .child(SharedString::from(b.file_name.clone())),
                            )
                            .child(
                                div()
                                    .text_xs()
                                    .text_color(t.on_surface_variant)
                                    .child(SharedString::from(format_bytes(b.bytes))),
                            ),
                    )
                    .child(
                        div()
                            .flex()
                            .gap(px(6.0))
                            .child(
                                tonal_btn(format!("bk-dl-{}", b.file_name), "Download", t)
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        this.bridge.send(UiRequest::DownloadAdminBackup {
                                            file_name: fname_dl.clone(),
                                        });
                                        this.bridge.set_toast(
                                            "Backup saved to ~/.config/vundabar-desktop/backups",
                                        );
                                        cx.notify();
                                    })),
                            )
                            .child(
                                outlined_btn(format!("bk-rs-{}", b.file_name), "Restore…", t)
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        this.nav.data.admin_restore_preview = None;
                                        this.nav.data.modal = Some(ModalState::BackupRestore {
                                            file_name: fname_rs.clone(),
                                        });
                                        cx.notify();
                                    })),
                            ),
                    ),
            );
        }
        col.child(bk_card)
    }
}
