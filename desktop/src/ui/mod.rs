//! Disposable GPUI window child (`vundabar-desktop-ui`).
//!
//! Connects to the core daemon's `daemon.sock`, binds desktop keyboard
//! shortcuts (`1` Watch, `2` Read, `/` Search, `p` mpv modal, `?` shortcuts,
//! `alt-left` Back, `ctrl-r`/`r` Refresh, `escape` Close/Exit, `ctrl-q` Quit Core),
//! and opens a single Material Design 3 window.

pub mod bridge;
pub mod chrome;
pub mod components;
pub mod dialogs;
pub mod dialogs_admin;
pub mod dialogs_read;
pub mod i18n;
pub mod loaders;
pub mod loaders_admin;
pub mod loaders_read;
pub mod loaders_watch;
pub mod manga_layout;
pub mod modal_mpv;
pub mod novel_blocks;
pub mod novel_paginator;
pub mod novel_prefs;
pub mod route;
pub mod shell;
pub mod shortcuts;
pub mod state;
pub mod text_input;
pub mod theme;
pub mod views_admin;
pub mod views_admin_ops;
pub mod views_admin_settings;
pub mod views_ao3;
pub mod views_ao3_detail;
pub mod views_auth;
pub mod views_detail_shared;
pub mod views_lists;
pub mod views_read_catalog;
pub mod views_read_detail;
pub mod views_reader_manga;
pub mod views_reader_novel;
pub mod views_reader_novel_panels;
pub mod views_reader_shared;
pub mod views_search;
pub mod views_settings;
pub mod views_translations;
pub mod views_watch_catalog;
pub mod views_watch_detail;
pub mod widgets;

use std::path::PathBuf;

use gpui::{
    App, Application, Bounds, KeyBinding, TitlebarOptions, WindowBounds, WindowOptions, prelude::*,
    px, size,
};

use crate::trace;
use crate::ui::bridge::DaemonBridge;
use crate::ui::shell::{
    EscapeAction, FocusSearch, GoBack, OpenMpvModal, OpenShortcuts, QuitCore, RefreshHome,
    ShellView, SwitchToRead, SwitchToWatch,
};

/// Launch the GPUI event loop connected to `daemon_socket`.
pub fn run_ui(daemon_socket: PathBuf) {
    trace::mark("ui.start");
    let bridge = DaemonBridge::connect(daemon_socket);

    Application::new().run(move |cx: &mut App| {
        cx.bind_keys([
            KeyBinding::new("1", SwitchToWatch, None),
            KeyBinding::new("2", SwitchToRead, None),
            KeyBinding::new("/", FocusSearch, None),
            KeyBinding::new("alt-left", GoBack, None),
            KeyBinding::new("r", RefreshHome, None),
            KeyBinding::new("ctrl-r", RefreshHome, None),
            KeyBinding::new("p", OpenMpvModal, None),
            KeyBinding::new("shift-/", OpenShortcuts, None),
            KeyBinding::new("escape", EscapeAction, None),
            KeyBinding::new("ctrl-q", QuitCore, None),
        ]);

        let bounds = Bounds::centered(None, size(px(1280.0), px(820.0)), cx);
        let bridge_for_window = bridge.clone();
        let _ = cx.open_window(
            WindowOptions {
                app_id: Some("vundabar-desktop".to_owned()),
                window_bounds: Some(WindowBounds::Windowed(bounds)),
                titlebar: Some(TitlebarOptions {
                    title: Some("Vundabar".into()),
                    ..Default::default()
                }),
                ..Default::default()
            },
            move |window, cx| cx.new(|cx| ShellView::new(window, cx, bridge_for_window)),
        );

        cx.activate(true);
    });
}
