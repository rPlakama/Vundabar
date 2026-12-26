# Waydroid runners & NixOS module (implementation notes)

User-facing documentation — prerequisites, NixOS setup, first-time `waydroid
init`, connecting the Android client to a host Vundabar server, Google TV /
Leanback mode, troubleshooting and the verification record — lives in
[`docs/waydroid.md`](../../docs/waydroid.md). This file documents the layout
and the engineering decisions for maintainers.

## Layout

```text
flake.nix                         # apps/packages waydroid, android, google-tv; nixosModules.waydroid; checks
nix/waydroid/
├── runners.nix                   # single runner factory (assembles scripts + bakes defaults)
├── module.nix                    # nixosModules.waydroid (`vundabar.waydroid.*`)
├── checks.nix                    # checks.waydroid-module-eval + checks.waydroid-runners-test
├── scripts/
│   ├── common.sh                 # CLI resolution, status parsing, session start/stop/UI, hints
│   ├── session-stop.sh           # stop_session (session + Google TV runners only)
│   ├── apk.sh                    # releases/ latest-version discovery, aapt2 detection, app list/install/launch
│   ├── android-shell.sh          # adb / root-shell channel, am start, pidof, monkey
│   ├── server-hint.sh            # host/server connection hint
│   ├── runner-session.sh         # vundabar-waydroid
│   ├── runner-android.sh         # vundabar-waydroid-android
│   └── runner-google-tv.sh       # vundabar-waydroid-google-tv (+ TV display props/restore)
tests/waydroid/
├── run-tests.sh                  # container-free assertions against fake CLIs
├── fake-waydroid                 # simulated waydroid 1.6.3 CLI + state
├── fake-adb                      # simulated adb (connect/get-state/shell am/monkey/pidof/dumpsys)
├── fake-systemctl                # active waydroid-container.service
└── fake-sudo                     # always fails (deterministic non-root path)
docs/waydroid.md                  # user documentation
```

## Outputs

| Flake output | Binary / value | Purpose |
| :--- | :--- | :--- |
| `apps.<system>.waydroid` / `packages.<system>.waydroid` | `bin/vundabar-waydroid` | start/inspect/stop Waydroid, `show-full-ui` |
| `apps.<system>.android` / `packages.<system>.android` | `bin/vundabar-waydroid-android` | install + launch the highest-version `releases/vundabar-<version>.apk` |
| `apps.<system>.google-tv` / `packages.<system>.google-tv` | `bin/vundabar-waydroid-google-tv` | 1920x1080 @ 320 dpi (960x540 dp) + Leanback launch of the highest-version `releases/vundabar-google-tv-<version>.apk` / `--restore` |
| `nixosModules.waydroid` | module (`vundabar.waydroid.{enable,releasesDir,installRunners}`) | enables `virtualisation.waydroid`, installs the same runner derivations + `android-tools` |
| `checks.<system>.waydroid-module-eval` | runCommand | pure-eval contract for the NixOS module |
| `checks.<system>.waydroid-runners-test` | runCommand | fake-CLI tests of the real runner scripts |

App/package attribute names mirror each other; binary names are prefixed with
`vundabar-` on purpose. `virtualisation.waydroid` puts `waydroid` (or
`waydroid-nftables`) on the system PATH, and installing a runner called
`waydroid` would collide with that CLI in `/run/current-system/sw/bin`. The
runners resolve the CLI in this order: `$VUNDABAR_WAYDROID_BIN` → `waydroid` on
PATH (host/NixOS module package) → the pinned `pkgs.waydroid` fallback baked
into the runner. That keeps `nix run .#waydroid*` working off-NixOS while the
NixOS module drives the host's `virtualisation.waydroid.package` (including the
nftables variant).

## Reuse (`/inherit`)

* Command implementations exist **once** in `nix/waydroid/scripts/*.sh`;
  `runners.nix` concatenates the shared fragments (`common.sh`, `apk.sh`,
  `android-shell.sh`, `session-stop.sh`, `server-hint.sh`) with a thin
  runner-specific entrypoint. No script is copied between runners.
* Build-specific defaults are baked once per build: `@APK_PREFIX@`
  (`vundabar-` for `android`, `vundabar-google-tv-` for `google-tv`),
  `@DEFAULT_RELEASES_DIR@` (empty unless overridden via `nixosModules.waydroid`),
  and `@FALLBACK_WAYDROID@` = `${waydroidPackage}/bin/waydroid`; all are
  overridable at runtime (`--apk`, `VUNDABAR_WAYDROID_APK`, `--releases-dir`,
  `VUNDABAR_RELEASES_DIR`, `VUNDABAR_WAYDROID_BIN`).
* The NixOS module installs the **same derivations** as the flake
  apps/packages when `releasesDir` is left at `null`; it only re-imports
  `runners.nix` with the consumer's nixpkgs when `releasesDir` is overridden.
* `checks.nix` reuses `runners.nix` with a stub waydroid CLI so
  `nix flake check` never builds the Android APK or the real Waydroid closure.

## Waydroid 1.6.3 behaviour the scripts rely on

Verified against the pinned nixpkgs `waydroid` source (`1.6.3`) and the
upstream `waydroid/waydroid` tag `1.6.3`:

| Behaviour | Consequence in the runners |
| :--- | :--- |
| `waydroid status` exits 0 for `STOPPED` and for an uninitialized install; status lines are tab-separated (`Session:\tRUNNING`, `Container:\tRUNNING`, `IP address:\t192.168.240.x`) | parse stdout with regexes; `--status` exits 0 only for `Session: RUNNING`; uninitialized output is detected from `not initialized` |
| `waydroid session start` is a foreground daemon that requires a Wayland socket and a running container manager (`waydroid-container.service` / `sudo waydroid container start`) | `ensure_session` starts the systemd unit when possible, then detaches the session with `nohup`, logs to `$STATE_DIR/session.log`, and polls `status` until `Session: RUNNING` (or the process died, so failures surface in ~1 s) |
| `waydroid app install` commits a `PackageInstaller` session asynchronously; `app_manager.install` ignores `installApp`'s return value and the CLI exits 0 even when installation fails | install is verified by polling `waydroid app list` for `packageName: <id>`; missing packages are reported with the installed-package list and a `--package` hint |
| `waydroid app launch` exits 0 when the package is missing or has no launch intent (`WayDroidService.getAppLaunchIntent`/`launchApp` only log) | with adb/root shell the process is verified (`pidof` + `dumpsys activity activities`); fallbacks are `monkey` and `am start -n`; without a shell channel the runner says it cannot verify |
| `waydroid shell` requires root and does not propagate the remote exit code; `am start` exits 0 for `Error: Activity not started ...` / `Error type 3` (printed to stderr) | `android-shell.sh` captures output and parses `Error:` / `Error type` / `Exception`; root access is obtained via root, `sudo -n`, or interactive sudo only when stdin is a TTY and only for the TV runner |
| The Waydroid image starts `adbd` on `sys.boot_completed=1`; `waydroid status` prints the container IP (DHCP lease); `adb connect <ip>:5555` works without root | adb is the preferred launch/verification channel; `android-tools` is bundled in the mobile/TV runtimeInputs and added to NixOS `systemPackages` |
| `PackageInstaller` sessions from a system-uid caller set `INSTALL_REPLACE_EXISTING` and allow downgrades | default install replaces/updates in place; `--reinstall` additionally removes the package first (clears app data) and waits until it disappears from `app list` |
| `persist.waydroid.width` / `height` apply on session start; `waydroid prop set` / `get` exit 0 even when the session is gone | TV mode sets the props, reads them back, compares with the target, and restarts the session (with `GRID_UNIT_PX`) only when something differs; `--no-restart` skips the restart and warns |
| `ro.sf.lcd_density` comes from `waydroid_base.prop` (host `ro.sf.lcd_density` or `GRID_UNIT_PX * 20`) when a session starts (`session_manager.py` + `helpers/images.py`) | TV density uses `GRID_UNIT_PX=<dpi/20>` (default 320 → 16) on session start; the read-back of `ro.sf.lcd_density` is compared and a mismatch (e.g. a host `ro.sf.lcd_density` overriding it) is reported as a warning while the resolution still applies |
| `waydroid app install`/`launch`/`list`/`prop` wait for the `waydroidplatform` binder service (up to 1000 s in `IPlatform.get_service`) | every such call is wrapped in `timeout ${VUNDABAR_WAYDROID_APP_TIMEOUT:-240}` so a broken Android boot cannot hang the runner forever |
| Whichever `android.intent.category.LEANBACK_LAUNCHER` filter the APK declares is only exercised by an implicit intent; an explicit `-n` component bypasses intent-filter matching | TV launch first runs `am start -a android.intent.action.MAIN -c android.intent.category.LEANBACK_LAUNCHER -p <pkg>` (package-scoped implicit, so it fails unless the installed APK really declares the filter), then the explicit component `-n <pkg>/<activity>`, then `waydroid app launch`, then monkey, then normal `am start -n` |

## APK package id / activity detection

`mobile/app/build.gradle.kts` sets `applicationIdSuffix = ".debug"` on the
debug build type, so `packages.mobile` (`vundabar-mobile.apk`) installs as
`dev.vundabar.mobile.debug`, while `packages.mobile-release` /
`publish-mobile-release` use `dev.vundabar.mobile`. The activity class is
`dev.vundabar.mobile.MainActivity` (namespace) in both cases, so the component
is `<applicationId>/dev.vundabar.mobile.MainActivity` — not `/.MainActivity`,
which would resolve to `dev.vundabar.mobile.debug.MainActivity` for the debug
build.

`apk.sh` runs `aapt2 dump badging` (from `pkgs.aapt`, 2.6 MiB, bundled in the
mobile/TV runtimeInputs) and parses `package: name='...'`,
`launchable-activity: name='...'` and `leanback-launchable-activity:
name='...'`. Overrides: `--package`, `--activity`, `VUNDABAR_WAYDROID_PACKAGE`.
If aapt2 cannot parse the APK (corrupt/custom file), a filename heuristic is
used (`vundabar-mobile.apk` / `*debug*` → `.debug`, `*release*` → release) and
a warning tells the user to pass `--package`. The TV runner warns when no
`leanback-launchable-activity` is reported (pre-TV APK) and falls back to the
explicit component.

`aapt2` (8.13.2) is intentional: the build-tools `aapt2` inside
`mobileNix.androidHome` would pull the whole Android SDK closure into the
runners, while `pkgs.aapt` is tiny and was verified to parse the current debug
APK (package id, launchable + leanback activities, banner).

## TV display: 1920x1080 @ 320 dpi = 960x540 dp

* `--width`/`--height` default to 1920/1080, `--dpi` to 320, padding to 0/0.
* Density: `GRID_UNIT_PX=16` → `ro.sf.lcd_density=320` (Waydroid 1.6.3 derives
  the density at session start; `waydroid prop set ro.sf.lcd_density` is a
  no-op because `ro.*` is read-only).
* Logical viewport: `1920 * 160 / 320 = 960` × `1080 * 160 / 320 = 540` dp
  (the Android TV 1080p reference). The mobile client's TV layout uses
  `960x540 dp` as one of its heuristics and checked the 80 dp NavigationRail
  branch (`< 1024 dp`) and non-compact height (`>= 480 dp`); `--dpi 240` yields
  `1280x720 dp` and the `>= 1024 dp` permanent-drawer branch.
* `--restore` (alias `--reset-size`) unsets `persist.waydroid.width`,
  `height`, `width_padding`, `height_padding` (`prop set <key> ""`) and
  restarts the session without `GRID_UNIT_PX`, so the image/default density
  comes back. It never installs or launches the app.
* `--no-restart` stores the props without restarting; the new size applies on
  the next session start (documented and warned).

## Server networking assumption

Waydroid 1.6.3's `data/scripts/waydroid-net.sh` hardcodes the LXC bridge:
`waydroid0`, `LXC_ADDR=192.168.240.1`, `LXC_NETWORK=192.168.240.0/24`,
DHCP `.2-.254`, NAT via iptables/nftables. From inside Android the host is
therefore normally `http://192.168.240.1:<port>` (the bridge address; the
container is `192.168.240.x`). The runners only print this as a hint and say
to verify with `ip addr show waydroid0`; nothing in the repo claims it was
verified on a live container. `virtualisation.waydroid` adds
`networking.firewall.trustedInterfaces = [ "waydroid0" ]`, so with
`services.vundabar.bind = "0.0.0.0:8097"` (or `"192.168.240.1:8097"`) and
`openFirewall = false`, the container can reach the server while the LAN
cannot. `security.secure_cookies` must be `false` for plain HTTP; the mobile
client's `network_security_config.xml` permits cleartext for self-hosted LAN
origins.

## Tests & verification

* `tests/waydroid/run-tests.sh` (181 assertions, ~9.5 s) drives the real runner
  scripts with fake `waydroid`/`adb`/`systemctl`/`sudo`. It runs in
  `nix flake check` as `checks.x86_64-linux.waydroid-runners-test` using the
  runners built with a stub mobile package and stub waydroid CLI, so the check
  does not build the Android APK or the real Waydroid CLI, stays fast (~10 s)
  and never touches binder, LXC, adb devices or the Gradle build. Its closure
  only needs `pkgs.aapt` + `pkgs.android-tools` (plus `bash`, `coreutils` and
  `gnugrep` for the harness), all available from the binary cache.
* The **real** runner derivations do carry the pinned `pkgs.waydroid` 1.6.3
  fallback closure (measured 712 MiB for `vundabar-waydroid`; 810 MiB for the
  mobile/TV runners with `pkgs.aapt` + `pkgs.android-tools`). That is the
  price of `nix run .#waydroid*` working without a host Waydroid CLI; on NixOS
  the module's own `pkgs.waydroid`/`waydroid-nftables` package is already in
  the system closure and wins on PATH. The runner check uses a stub CLI so
  `nix flake check` never fetches the real Waydroid closure.
* `checks.x86_64-linux.waydroid-module-eval` evaluates
  `nixosModules.waydroid` with nixpkgs' `virtualisation.waydroid` (pure eval,
  no system build, no kernel-config assertions triggered) and asserts the
  enable/disable/no-runners/custom-releasesDir branches.
* `nix flake check` evaluates all outputs; on the committed tree with warm
  caches it took 4.9 s (baseline before the Waydroid outputs: 3.0 s),
  including the two checks; the cold run (first `bash`-interactive fetch and a
  `writeShellApplication` shellcheck rebuild) took 16–19 s.
* On a real Waydroid host, verify beyond this: container/session start, APK
  install + launch, UI rendering, HTTP reachability, the Leanback intent
  resolving, D-pad focus and the 960x540 dp layout. These cannot be verified on
  the development workstation (not NixOS, no binder, no Waydroid container) —
  see the verification record in `docs/waydroid.md`.

## Adding/changing a runner

1. Put shared logic in the existing `scripts/*.sh` fragment (do not duplicate);
   runner-specific option parsing/flow goes in `scripts/runner-*.sh`.
2. Add/adjust the `mkRunner` entry in `runners.nix` (`name` stays
   `vundabar-*`; `parts` lists the fragments in order; `runtimeInputs` stays
   minimal).
3. If a new flake app/package is added, wire it in `flake.nix`
   (`packages`, `apps`) and `nixosModules.waydroid` if it should be installed
   system-wide; keep binary names collision-free with `waydroid`.
4. Extend `tests/waydroid/run-tests.sh` (and the fake CLIs) for the new
   behaviour, and run `nix flake check` on a committed tree (flakes only see
   tracked files) or a clean-source copy.
