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

    if let Err(err) = write_asset_etags(&staged, &out_dir.join("asset_etags.rs")) {
        eprintln!("failed to generate build-time asset ETag table: {err}");
        std::process::exit(1);
    }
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

/// Generate `$OUT_DIR/asset_etags.rs`: a sorted `&[(&str, &str)]` table mapping
/// staged asset relative paths to strong ETags (`"<first 32 hex of SHA-256>"`),
/// eliminating runtime whole-directory hashing in `src/assets.rs`.
fn write_asset_etags(staged: &Path, out_file: &Path) -> std::io::Result<()> {
    let mut entries = Vec::new();
    collect_asset_etags(staged, "", &mut entries)?;
    entries.sort_by(|a, b| a.0.cmp(&b.0));

    let mut code = String::from("&[\n");
    for (rel, etag) in entries {
        code.push_str(&format!("    ({rel:?}, {etag:?}),\n"));
    }
    code.push_str("]\n");
    fs::write(out_file, code)
}

fn collect_asset_etags(
    dir: &Path,
    prefix: &str,
    entries: &mut Vec<(String, String)>,
) -> std::io::Result<()> {
    for entry in fs::read_dir(dir)? {
        let entry = entry?;
        let name = entry.file_name().to_string_lossy().into_owned();
        let rel = if prefix.is_empty() {
            name
        } else {
            format!("{prefix}/{name}")
        };
        let path = entry.path();
        if path.is_dir() {
            collect_asset_etags(&path, &rel, entries)?;
        } else if path.is_file() {
            let bytes = fs::read(&path)?;
            let digest = sha256(&bytes);
            let mut hex = String::with_capacity(34);
            hex.push('"');
            for byte in digest.iter().take(16) {
                const HEX: &[u8; 16] = b"0123456789abcdef";
                hex.push(HEX[usize::from(byte >> 4)] as char);
                hex.push(HEX[usize::from(byte & 0x0f)] as char);
            }
            hex.push('"');
            entries.push((rel, hex));
        }
    }
    Ok(())
}

/// Minimal FIPS 180-4 SHA-256 (zero build-dependencies, matches `sha2::Sha256`).
fn sha256(data: &[u8]) -> [u8; 32] {
    const K: [u32; 64] = [
        0x428a2f98, 0x71374491, 0xb5c0fbcf, 0xe9b5dba5, 0x3956c25b, 0x59f111f1, 0x923f82a4,
        0xab1c5ed5, 0xd807aa98, 0x12835b01, 0x243185be, 0x550c7dc3, 0x72be5d74, 0x80deb1fe,
        0x9bdc06a7, 0xc19bf174, 0xe49b69c1, 0xefbe4786, 0x0fc19dc6, 0x240ca1cc, 0x2de92c6f,
        0x4a7484aa, 0x5cb0a9dc, 0x76f988da, 0x983e5152, 0xa831c66d, 0xb00327c8, 0xbf597fc7,
        0xc6e00bf3, 0xd5a79147, 0x06ca6351, 0x14292967, 0x27b70a85, 0x2e1b2138, 0x4d2c6dfc,
        0x53380d13, 0x650a7354, 0x766a0abb, 0x81c2c92e, 0x92722c85, 0xa2bfe8a1, 0xa81a664b,
        0xc24b8b70, 0xc76c51a3, 0xd192e819, 0xd6990624, 0xf40e3585, 0x106aa070, 0x19a4c116,
        0x1e376c08, 0x2748774c, 0x34b0bcb5, 0x391c0cb3, 0x4ed8aa4a, 0x5b9cca4f, 0x682e6ff3,
        0x748f82ee, 0x78a5636f, 0x84c87814, 0x8cc70208, 0x90befffa, 0xa4506ceb, 0xbef9a3f7,
        0xc67178f2,
    ];
    let mut h: [u32; 8] = [
        0x6a09e667, 0xbb67ae85, 0x3c6ef372, 0xa54ff53a, 0x510e527f, 0x9b05688c, 0x1f83d9ab,
        0x5be0cd19,
    ];

    let bit_len = (data.len() as u64).wrapping_mul(8);
    let mut padded = Vec::with_capacity(data.len() + 72);
    padded.extend_from_slice(data);
    padded.push(0x80);
    while (padded.len() % 64) != 56 {
        padded.push(0);
    }
    padded.extend_from_slice(&bit_len.to_be_bytes());

    let (blocks, _) = padded.as_chunks::<64>();
    for block in blocks {
        let mut w = [0u32; 64];
        let (words, _) = block.as_chunks::<4>();
        for (i, chunk) in words.iter().enumerate() {
            w[i] = u32::from_be_bytes(*chunk);
        }
        for i in 16..64 {
            let s0 = w[i - 15].rotate_right(7) ^ w[i - 15].rotate_right(18) ^ (w[i - 15] >> 3);
            let s1 = w[i - 2].rotate_right(17) ^ w[i - 2].rotate_right(19) ^ (w[i - 2] >> 10);
            w[i] = w[i - 16]
                .wrapping_add(s0)
                .wrapping_add(w[i - 7])
                .wrapping_add(s1);
        }

        let [mut a, mut b, mut c, mut d, mut e, mut f, mut g, mut hh] = h;
        for i in 0..64 {
            let s1 = e.rotate_right(6) ^ e.rotate_right(11) ^ e.rotate_right(25);
            let ch = (e & f) ^ ((!e) & g);
            let temp1 = hh
                .wrapping_add(s1)
                .wrapping_add(ch)
                .wrapping_add(K[i])
                .wrapping_add(w[i]);
            let s0 = a.rotate_right(2) ^ a.rotate_right(13) ^ a.rotate_right(22);
            let maj = (a & b) ^ (a & c) ^ (b & c);
            let temp2 = s0.wrapping_add(maj);

            hh = g;
            g = f;
            f = e;
            e = d.wrapping_add(temp1);
            d = c;
            c = b;
            b = a;
            a = temp1.wrapping_add(temp2);
        }

        h[0] = h[0].wrapping_add(a);
        h[1] = h[1].wrapping_add(b);
        h[2] = h[2].wrapping_add(c);
        h[3] = h[3].wrapping_add(d);
        h[4] = h[4].wrapping_add(e);
        h[5] = h[5].wrapping_add(f);
        h[6] = h[6].wrapping_add(g);
        h[7] = h[7].wrapping_add(hh);
    }

    let mut out = [0u8; 32];
    let (dst_words, _) = out.as_chunks_mut::<4>();
    for (dst, word) in dst_words.iter_mut().zip(h) {
        *dst = word.to_be_bytes();
    }
    out
}
