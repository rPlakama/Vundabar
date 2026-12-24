# Packaging source allowlist for Vundabar Cargo/WASM/server derivations.
#
# Only what the build reads reaches the store copy. Local reference clones
# (Luthesca/, ivikwe/, Musika/, jellyfin/), build outputs, caches and editor
# leftovers never leak in. `.cargo/` is excluded on purpose so packaged
# binaries stay portable (native CPU flags are a local dev convenience only).
{
  lib,
  root,
}:
let
  allowFiles = [
    "server/Cargo.toml"
    "server/Cargo.lock"
    "server/env.yaml.example"
    "flake.nix"
    "README.md"
  ];
  allowTrees = [
    "server/crates"
    "server/nix"
    "server/migrations_library"
    "server/migrations_media"
    "web"
    "scripts"
    "tests"
    "docs"
  ];
  excludedPrefixes = [
    "server/crates/vundabar-wasm/pkg"
    "server/target"
    "web/pkg"
    "web/assets/wasm"
  ];
  underTree =
    rel: builtins.any (tree: rel == tree || lib.hasPrefix (tree + "/") rel) allowTrees;
  excluded = rel: builtins.any (p: rel == p || lib.hasPrefix (p + "/") rel) excludedPrefixes;
in
lib.cleanSourceWith {
  src = root;
  filter =
    path: type:
    let
      rel = lib.removePrefix (toString root + "/") (toString path);
    in
    !excluded rel
    && (
      (type == "directory" && (underTree rel || builtins.elem rel [ "server" "tests" "docs" ]))
      || (type == "regular" && (builtins.elem rel allowFiles || underTree rel))
    );
}
