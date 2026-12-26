//! Build script: stages `/web` + `vundabar-wasm/pkg` + `/vendor` assets into
//! `$OUT_DIR/assets` (embedded by `assets.rs`), and resolves the build identity
//! (`VUNDABAR_GIT_REV`).
//!
//! Env contract (same shape as the reference packaging):
//!   VUNDABAR_WEB_DIR       directory whose contents are served at "/"
//!   VUNDABAR_WASM_PKG_DIR  wasm-bindgen --out-dir contents served at "/wasm/"
//!   VUNDABAR_VENDOR_DIR    pinned hls.js/jassub runtime files served at "/vendor/"
//!   VUNDABAR_GIT_REV       git revision string advertised in Hello/health/meta
//! Local `cargo build` falls back to `<repo>/web` and
//! `<repo>/server/crates/vundabar-wasm/pkg`, and to `<repo>/.nix-state/vendor`
//! for the vendor assets staged by `nix develop`; a missing wasm package or
//! vendor directory is allowed (the browser audit builds WASM / stages vendor
//! first; the server still boots and serves the shell).

use std::env;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

/// Runtime files `packages.web-vendor-assets` must provide under `/vendor/`.
const REQUIRED_VENDOR_FILES: [&str; 8] = [
    "hls.mjs",
    "jassub.es.js",
    "jassub-worker.js",
    "jassub-worker-legacy.js",
    "jassub-worker-modern.js",
    "jassub-worker.wasm",
    "jassub-worker-modern.wasm",
    "default.woff2",
];

fn main() {
    println!("cargo:rerun-if-env-changed=VUNDABAR_WEB_DIR");
    println!("cargo:rerun-if-env-changed=VUNDABAR_WASM_PKG_DIR");
    println!("cargo:rerun-if-env-changed=VUNDABAR_VENDOR_DIR");
    println!("cargo:rerun-if-env-changed=VUNDABAR_GIT_REV");
    println!("cargo:rerun-if-changed=../../migrations_library");
    println!("cargo:rerun-if-changed=../../migrations_media");

    let manifest_dir = PathBuf::from(env::var("CARGO_MANIFEST_DIR").unwrap_or_default());
    let repo_root = manifest_dir
        .parent()
        .and_then(Path::parent)
        .and_then(Path::parent)
        .map(Path::to_path_buf)
        .unwrap_or_else(|| manifest_dir.clone());

    let git_rev = env::var("VUNDABAR_GIT_REV")
        .ok()
        .filter(|v| !v.trim().is_empty())
        .unwrap_or_else(|| detect_git_rev(&repo_root));
    println!("cargo:rustc-env=VUNDABAR_GIT_REV={git_rev}");

    let web_dir = env::var("VUNDABAR_WEB_DIR")
        .map(PathBuf::from)
        .unwrap_or_else(|_| repo_root.join("web"));
    let wasm_dir = env::var("VUNDABAR_WASM_PKG_DIR")
        .map(PathBuf::from)
        .unwrap_or_else(|_| repo_root.join("server/crates/vundabar-wasm/pkg"));
    let vendor_dir = env::var("VUNDABAR_VENDOR_DIR")
        .ok()
        .filter(|v| !v.trim().is_empty())
        .map(PathBuf::from)
        .unwrap_or_else(|| repo_root.join(".nix-state/vendor"));

    let out_dir = PathBuf::from(env::var("OUT_DIR").unwrap_or_default());
    let staged = out_dir.join("assets");
    let _ = fs::remove_dir_all(&staged);
    let _ = fs::create_dir_all(staged.join("wasm"));
    let _ = fs::create_dir_all(staged.join("vendor"));

    if web_dir.is_dir() {
        println!("cargo:rerun-if-changed={}", web_dir.display());
        if let Err(err) = copy_tree(&web_dir, &staged) {
            println!(
                "cargo:warning=failed to stage web assets from {}: {err}",
                web_dir.display()
            );
        }
    }
    if !staged.join("index.html").is_file() {
        let _ = fs::write(
            staged.join("index.html"),
            "<!doctype html><html lang=\"en\"><head><meta charset=\"utf-8\"><title>Vundabar</title></head><body><main><h1>Vundabar</h1><p>Web assets not staged.</p></main></body></html>",
        );
    } else if let Ok(html) = fs::read_to_string(staged.join("index.html")) {
        // Bust any browser disk-cached CSS/JS from previous deployments using the git rev.
        let suffix = format!("?v={git_rev}");
        let stamped = html
            .replace(
                "</head>",
                &format!("  <meta name=\"vundabar-rev\" content=\"{git_rev}\">\n</head>"),
            )
            .replace(".css\"", &format!(".css{suffix}\""))
            .replace("/js/app.js\"", &format!("/js/app.js{suffix}\""));
        let _ = fs::write(staged.join("index.html"), stamped);
    }

    if wasm_dir.is_dir() {
        println!("cargo:rerun-if-changed={}", wasm_dir.display());
        if let Err(err) = copy_tree(&wasm_dir, &staged.join("wasm")) {
            println!(
                "cargo:warning=failed to stage wasm package from {}: {err}",
                wasm_dir.display()
            );
        }
    } else {
        println!(
            "cargo:warning=vundabar-wasm package not found at {} (run scripts/build-wasm.sh)",
            wasm_dir.display()
        );
    }

    stage_vendor(&vendor_dir, &staged.join("vendor"));
}

fn stage_vendor(vendor_dir: &Path, staged: &Path) {
    if !vendor_dir.is_dir() {
        println!(
            "cargo:warning=web vendor assets not found at {} (run `nix develop` or `nix build .#web-vendor-assets`)",
            vendor_dir.display()
        );
        return;
    }
    println!("cargo:rerun-if-changed={}", vendor_dir.display());
    if let Err(err) = copy_tree(vendor_dir, staged) {
        println!(
            "cargo:warning=failed to stage vendor assets from {}: {err}",
            vendor_dir.display()
        );
        return;
    }
    let missing: Vec<&str> = REQUIRED_VENDOR_FILES
        .iter()
        .copied()
        .filter(|rel| !staged.join(rel).is_file())
        .collect();
    if !missing.is_empty() {
        println!(
            "cargo:warning=vendor assets at {} are incomplete (missing: {}); player HLS/ASS features may fail (run `nix build .#web-vendor-assets`)",
            vendor_dir.display(),
            missing.join(", ")
        );
    }
}

fn detect_git_rev(repo_root: &Path) -> String {
    let output = Command::new("git")
        .arg("-C")
        .arg(repo_root)
        .args(["rev-parse", "--short", "HEAD"])
        .output();
    match output {
        Ok(out) if out.status.success() => {
            let rev = String::from_utf8_lossy(&out.stdout).trim().to_owned();
            if rev.is_empty() {
                "dev".to_owned()
            } else {
                rev
            }
        }
        _ => "dev".to_owned(),
    }
}

fn copy_tree(src: &Path, dst: &Path) -> std::io::Result<()> {
    fs::create_dir_all(dst)?;
    for entry in fs::read_dir(src)? {
        let entry = entry?;
        let name = entry.file_name();
        // Never ship editor/VCS leftovers or gitkeep markers.
        if name == ".gitkeep" || name == ".DS_Store" || name == "Thumbs.db" {
            continue;
        }
        let path = entry.path();
        let target = dst.join(&name);
        if path.is_dir() {
            copy_tree(&path, &target)?;
        } else {
            fs::copy(&path, &target)?;
        }
    }
    Ok(())
}
