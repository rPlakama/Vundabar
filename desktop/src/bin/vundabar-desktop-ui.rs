//! `vundabar-desktop-ui` — disposable GPUI window child binary.

use std::process::ExitCode;

use vundabar_desktop::paths::DesktopPaths;
use vundabar_desktop::trace;
use vundabar_desktop::ui::run_ui;

fn main() -> ExitCode {
    trace::mark("ui.main");
    let paths = match DesktopPaths::resolve() {
        Ok(p) => p,
        Err(err) => {
            eprintln!("vundabar-desktop-ui: failed to resolve XDG paths: {err}");
            return ExitCode::FAILURE;
        }
    };
    run_ui(paths.daemon_socket);
    ExitCode::SUCCESS
}
