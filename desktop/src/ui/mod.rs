//! Disposable GPUI window child (`vundabar-desktop-ui`).
//!
//! Connects to the core daemon's `daemon.sock`, binds desktop keyboard
//! shortcuts (`1` Watch, `2` Read, `r` Refresh, `ctrl-q` Quit Core), and opens
//! a single Material Design 3 window. Closing the window exits this child
//! process while leaving `vundabar-desktop --daemon` running in the background.

pub mod bridge;
pub mod shell;
pub mod theme;

use std::path::PathBuf;

use gpui::{
    App, Application, Bounds, KeyBinding, TitlebarOptions, WindowBounds, WindowOptions, prelude::*,
    px, size,
};

use crate::trace;
use crate::ui::bridge::DaemonBridge;
use crate::ui::shell::{QuitCore, RefreshHome, ShellView, SwitchToRead, SwitchToWatch};

/// Launch the GPUI event loop connected to `daemon_socket`.
pub fn run_ui(daemon_socket: PathBuf) {
    trace::mark("ui.start");
    let bridge = DaemonBridge::connect(daemon_socket);

    Application::new().run(move |cx: &mut App| {
        cx.bind_keys([
            KeyBinding::new("1", SwitchToWatch, None),
            KeyBinding::new("2", SwitchToRead, None),
            KeyBinding::new("r", RefreshHome, None),
            KeyBinding::new("ctrl-q", QuitCore, None),
        ]);

        let bounds = Bounds::centered(None, size(px(1180.0), px(760.0)), cx);
        let bridge_for_window = bridge.clone();
        let _ = cx.open_window(
            WindowOptions {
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
