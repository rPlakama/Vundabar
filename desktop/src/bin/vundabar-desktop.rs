//! `vundabar-desktop` — launcher and headless core daemon binary.

use std::env;
use std::process::ExitCode;

use vundabar_desktop::daemon::run_daemon;
use vundabar_desktop::launcher::{exec_ui_child, launch_or_show, send_ipc_command};
use vundabar_desktop::paths::DesktopPaths;
use vundabar_desktop::trace;

fn print_usage() {
    println!(
        "Vundabar Desktop {} (Linux — Musika headless-core + GPUI architecture)\n\n\
         Usage:\n\
           vundabar-desktop                Launch or raise the desktop window via the core daemon\n\
           vundabar-desktop --daemon       Run the headless core daemon in the foreground\n\
           vundabar-desktop --ui           Exec the sibling vundabar-desktop-ui GPUI child directly\n\
           vundabar-desktop --ipc <cmd>    Send one control command to ipc.sock (status|show|refresh|space watch|space read|quit)\n\
           vundabar-desktop --version      Print version and exit\n\
           vundabar-desktop --help         Print this help message",
        env!("CARGO_PKG_VERSION")
    );
}

#[tokio::main]
async fn main() -> ExitCode {
    trace::mark("main");
    let args: Vec<String> = env::args().skip(1).collect();

    if args.iter().any(|a| a == "--help" || a == "-h") {
        print_usage();
        return ExitCode::SUCCESS;
    }
    if args.iter().any(|a| a == "--version" || a == "-V") {
        println!("vundabar-desktop {}", env!("CARGO_PKG_VERSION"));
        return ExitCode::SUCCESS;
    }

    let paths = match DesktopPaths::resolve() {
        Ok(p) => p,
        Err(err) => {
            eprintln!("vundabar-desktop: failed to resolve XDG paths: {err}");
            return ExitCode::FAILURE;
        }
    };

    if args.first().map(String::as_str) == Some("--daemon") {
        let headless = args.iter().any(|a| a == "--headless");
        if let Err(err) = run_daemon(paths, !headless).await {
            eprintln!("vundabar-desktop: daemon exited with error: {err}");
            return ExitCode::FAILURE;
        }
        return ExitCode::SUCCESS;
    }

    if args.first().map(String::as_str) == Some("--ui") {
        let err = exec_ui_child(&paths);
        eprintln!("vundabar-desktop: failed to exec vundabar-desktop-ui: {err}");
        return ExitCode::FAILURE;
    }

    if args.first().map(String::as_str) == Some("--ipc") {
        let command = args[1..].join(" ");
        if command.trim().is_empty() {
            eprintln!("vundabar-desktop: --ipc requires a command (e.g. status, show, quit)");
            return ExitCode::from(2);
        }
        match send_ipc_command(&paths.ipc_socket, &command).await {
            Ok(reply) => {
                println!("{reply}");
                return ExitCode::SUCCESS;
            }
            Err(err) => {
                eprintln!("vundabar-desktop: ipc error: {err}");
                return ExitCode::FAILURE;
            }
        }
    }

    match launch_or_show(&paths).await {
        Ok(_) => ExitCode::SUCCESS,
        Err(err) => {
            eprintln!("vundabar-desktop: {err}");
            ExitCode::FAILURE
        }
    }
}
