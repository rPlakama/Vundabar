# Waydroid: Android Client on Linux (Mobile & Google TV)

Run and test the Vundabar Android client (`/mobile`) inside
[Waydroid](https://waydro.id) on a Linux desktop: install the Nix-built APK
into a containerised Android 13 system, launch it as a normal phone app or in
Google TV / Leanback mode, and point it at a Vundabar server running on the
same host.

The integration is Nix-first:

| Entry point | What it does |
| :--- | :--- |
| `nix run .#waydroid` | start the container/session if needed and open the Android full UI (`waydroid show-full-ui`); also `--status`, `--stop`, `--dry-run` |
| `nix run .#android` | ensure the session, find the highest-version `releases/vundabar-$version.apk`, install, verify and launch it |
| `nix run .#google-tv` | TV mode: 1920x1080 @ 320 dpi (960x540 dp), zero padding, immersive full-screen, install + `LEANBACK_LAUNCHER` launch of the highest-version `releases/vundabar-google-tv-$version.apk`; `--restore` resets the display |
| `nixosModules.waydroid` | enables nixpkgs' `virtualisation.waydroid` and installs the same three runner binaries + `android-tools` (adb) on a NixOS host |

Implementation notes for maintainers live in
[`nix/waydroid/README.md`](../nix/waydroid/README.md). The mobile client itself
is documented in [`mobile/README.md`](../mobile/README.md).

> **Verification scope (read this first).** The development workstation where
> this integration was built is **not NixOS and has no Android binder / Waydroid
> container**, so the container, Android boot, APK install/launch, adb, HTTP
> reachability, Leanback resolution, rendering, D-pad focus and TV layout were
> **not** exercised on a live Waydroid host. Everything that can be verified
> without binder was: `nix flake check` (module contract + fake-CLI runner
> tests), `nix build` of the real runner derivations, `--help`/`--dry-run`/
> `--status` of the Nix-built runners, and `aapt2 dump badging` of the
> Nix-built debug APK. See [§10 Verification record](#10-verification-record)
> and [§11 What is not verified](#11-what-is-not-verified-yet) for the exact
> evidence and the real-host checklist.

---

## 1. Architecture

```text
┌──────────────────────────── host (Linux / NixOS) ────────────────────────────┐
│                                                                              │
│  vundabar-server  ──HTTP/SSE──►  waydroid0 bridge 192.168.240.1/24            │
│  (bind 0.0.0.0:8097)              (NAT + DHCP, created when a session starts) │
│                                         │                                    │
│  ┌──────────────────────────────────────┼─────────────────────────────────┐  │
│  │ Waydroid container (LXC, Android 13 image)                            │  │
│  │   Android 192.168.240.x  ──►  http://192.168.240.1:8097               │  │
│  │   Vundabar APK (dev.vundabar.mobile.debug)                            │  │
│  │     LAUNCHER activity        ── phone/tablet UI                        │  │
│  │     LEANBACK_LAUNCHER filter ── Google TV / Leanback mode              │  │
│  └────────────────────────────────────────────────────────────────────────┘  │
│                                                                              │
│  vundabar-waydroid        ── status / session / show-full-ui / stop          │
│  vundabar-waydroid-mobile ── aapt2 detect / app install / app list / launch  │
│  vundabar-waydroid-tv     ── display props + GRID_UNIT_PX / Leanback intent  │
│  adb (bundled android-tools) ── rootless shell channel for intents/verifies  │
└──────────────────────────────────────────────────────────────────────────────┘
```

* **Waydroid** runs a full Android 13 (LineageOS-based) system in an LXC
  container using binder and a Wayland window. Its default network
  (`data/scripts/waydroid-net.sh` in waydroid 1.6.3) is an LXC bridge
  `waydroid0` at **192.168.240.1/24** with DHCP `.2–.254` and NAT; the Android
  container gets `192.168.240.x` and reaches the host at `192.168.240.1`.
* **Vundabar server** stays a normal host service (`services.vundabar` or
  `nix run .#localLibTest`). No server-side code is Waydroid-specific.
* **APK source:** `packages.mobile` (`nix build .#mobile`) produces
  `vundabar-mobile.apk`, the debug universal APK. `mobile/app/build.gradle.kts`
  applies `applicationIdSuffix = ".debug"` to the debug build type, so its
  package id is **`dev.vundabar.mobile.debug`**; the release build
  (`packages.mobile-release`, `publish-mobile-release`) is
  **`dev.vundabar.mobile`**. The activity class is always
  `dev.vundabar.mobile.MainActivity` (namespace), so the launch component is
  `<applicationId>/dev.vundabar.mobile.MainActivity`.
* **Runners** are small `pkgs.writeShellApplication` scripts built by
  `nix/waydroid/runners.nix` and shared by the flake apps/packages and
  `nixosModules.waydroid`. Their command logic lives once in
  `nix/waydroid/scripts/*.sh`.

---

## 2. Prerequisites

### 2.1 NixOS host (recommended)

* `x86_64-linux` NixOS with flakes; this flake as an input
  (`vundabar.nixosModules.waydroid`).
* A **Wayland session** (`WAYLAND_DISPLAY`, `XDG_RUNTIME_DIR`) for the Waydroid
  UI. The container session refuses to start without a Wayland socket; on X11
  run Waydroid inside Weston/XWayland or use a nested Wayland compositor.
* A **binder-capable kernel**: `CONFIG_ANDROID_BINDER_IPC`, `CONFIG_ANDROID_BINDERFS`,
  `CONFIG_MEMFD_CREATE` and PSI (`psi=1` boot parameter), plus user namespaces
  (kernel ≥ 4.18) and LXC (the module enables `virtualisation.lxc.enable`).
  * nixpkgs' common kernel config requests `CONFIG_ANDROID_BINDER_IPC=y` and
    `CONFIG_ANDROID_BINDERFS=y` as optional entries (`optional = true`) for
    kernels that expose them, so a stock NixOS kernel from this flake's pinned
    nixpkgs generally satisfies the binder requirements; Waydroid itself runs
    `modprobe binder_linux` and mounts binderfs when needed.
  * If you use a custom/minimal kernel that drops binder or PSI, either switch
    to a binder-capable kernel (for example the community
    [`nix-cachyos-kernel`](https://github.com/xddxdd/nix-cachyos-kernel) flake,
    used by many NixOS Waydroid setups, or a custom `structuredExtraConfig`
    with the options above) or let `virtualisation.waydroid` fail the build:
    `nixpkgs`' Waydroid module registers `system.requiredKernelConfig` for
    `ANDROID_BINDER_IPC`, `ANDROID_BINDERFS` and `MEMFD_CREATE`, so a kernel
    that lacks them fails `nixos-rebuild` with a "CONFIG_… is not enabled!"
    message instead of booting a broken configuration. `vundabar.nixosModules.waydroid`
    does not override your kernel; it only adds `psi=1` through
    `virtualisation.waydroid`.
  * Verify on the running system:
    ```sh
    zcat /proc/config.gz 2>/dev/null | grep -E 'CONFIG_(ANDROID_BINDER_IPC|ANDROID_BINDERFS|MEMFD_CREATE|PSI)='
    cat /proc/cmdline | tr ' ' '\n' | grep -E '^psi=1$'
    ls -l /dev/binderfs /dev/binder 2>/dev/null   # after a session has started
    ```
    (`/proc/config.gz` requires `CONFIG_IKCONFIG_PROC`; otherwise inspect your
    kernel derivation's config.)
* A working Wayland desktop with Mesa/GPU drivers (software rendering works
  but is slow; hardware video decode in the Android client depends on the
  Waydroid image and host codecs and is outside the scope of this
  integration).

### 2.2 Non-NixOS Linux with Nix

The flake apps work on any Linux host with Nix (flakes enabled) and Waydroid
installed by the distribution (`waydroid` CLI and `waydroid-container.service`
or a manually started `sudo waydroid container start`):

```sh
nix run .#waydroid          # uses `waydroid` from PATH, falls back to the pinned nixpkgs CLI
nix run .#android           # latest releases/vundabar-$version.apk
nix run .#google-tv         # latest releases/vundabar-google-tv-$version.apk (TV mode)
```

The runners resolve the CLI as `$VUNDABAR_WAYDROID_BIN` → `waydroid` on PATH →
the pinned `pkgs.waydroid` (1.6.3) baked into the runner, so `nix run` also
works when the host has no `waydroid` CLI on PATH (the kernel, LXC and
container service must still be set up). `adb` is bundled (`android-tools`) in
the mobile/TV runners; the host's `waydroid` binary/daemon still does the real
container work. The host must provide the same kernel/binder/PSI prerequisites
as above; `vundabar.nixosModules.waydroid` is NixOS-only.

### 2.3 Android image and APK

* **Android image:** official Waydroid images are downloaded on first
  `sudo waydroid init` (see [§4](#4-first-time-waydroid-initialization)); the
  default is LineageOS-based Android 13 (VANILLA, no Google apps). There is
  **no official Android TV image** — see [§8](#8-google-tv--leanback-mode).
* **APK:** `nix build .#mobile` (default; debug, signed with the debug key,
  package `dev.vundabar.mobile.debug`); or a signed release APK from
  `nix run .#publish-mobile-release` (`--apk PATH --package dev.vundabar.mobile`).
  `nix build .#mobile-release` alone is **unsigned** and cannot be installed
  until signed.

---

## 3. Enabling on NixOS (`nixosModules.waydroid`)

Add the flake as an input and import `vundabar.nixosModules.waydroid`:

```nix
{
  inputs.vundabar.url = "path:/path/to/vundabar"; # or a git ref
  # inputs.nix-cachyos-kernel.url = ...;          # optional: binder-capable kernel

  outputs = { self, nixpkgs, vundabar, ... }: {
    nixosConfigurations.media = nixpkgs.lib.nixosSystem {
      system = "x86_64-linux";
      modules = [
        ./configuration.nix
        vundabar.nixosModules.default          # services.vundabar (server)
        vundabar.nixosModules.waydroid         # virtualisation.waydroid + runners
      ];
    };
  };
}
```

Minimal `configuration.nix` for host + Waydroid client testing:

```nix
services.vundabar = {
  enable = true;
  bind = "0.0.0.0:8097";      # or 127.0.0.1:8097 for browser-only use
  secureCookies = false;      # plain HTTP between the Waydroid container and the host
  openFirewall = false;       # waydroid0 is trusted by virtualisation.waydroid
  # libraries = [ ... ];     # see docs/operator.md §3
};

vundabar.waydroid = {
  enable = true;              # default
  installRunners = true;      # default: vundabar-waydroid{,-android,-google-tv} + android-tools on PATH
  # releasesDir = "/srv/vundabar/releases";   # optional fallback outside a repo checkout
};
# virtualisation.waydroid.package remains user-configurable, e.g. waydroid-nftables
# on nftables hosts (the nixpkgs default follows networking.nftables.enable).
```

Apply and inspect:

```sh
sudo nixos-rebuild switch --flake .#media
systemctl status waydroid-container.service
waydroid status
```

### 3.1 What the module sets

`vundabar.waydroid` options:

| Option | Type | Default | Meaning |
| :--- | :--- | :--- | :--- |
| `enable` | bool | `true` | Turn on `virtualisation.waydroid` and install the runners (with `installRunners`). `false` disables the whole integration and leaves `virtualisation.waydroid` alone. |
| `releasesDir` | null or str | `null` | Optional fallback directory containing `vundabar-<version>.apk` and `vundabar-google-tv-<version>.apk` when run outside a checkout without `--releases-dir` or `VUNDABAR_RELEASES_DIR`. When `null`, `<repo>/releases` is auto-discovered from `$PWD` and the exact flake app derivations are installed. |
| `installRunners` | bool | `true` | Add `vundabar-waydroid`, `vundabar-waydroid-android`, `vundabar-waydroid-google-tv` and `android-tools` (adb) to `environment.systemPackages`. |

`virtualisation.waydroid` is enabled by the module and supplies everything
else: `waydroid-container.service` (`ExecStart = <pkg>/bin/waydroid container start`),
`environment.etc."gbinder.d/waydroid.conf"`, `services.dbus.packages`,
`virtualisation.lxc.enable`, `networking.firewall.trustedInterfaces = [ "waydroid0" ]`,
`boot.kernelParams = [ "psi=1" ]`, `environment.systemPackages` with the
Waydroid CLI, `system.requiredKernelConfig` and the kernel-version assertion.
Its `package` option stays yours to override (for example `waydroid-nftables`);
the runners prefer the `waydroid` CLI on PATH, so they drive what
`virtualisation.waydroid.package` installs.

Runner **binaries** are named `vundabar-waydroid*` on purpose: a runner called
`waydroid` would collide with the `waydroid` CLI in
`/run/current-system/sw/bin`. The flake attribute names are
`waydroid`, `android` and `google-tv`:

```sh
nix run .#waydroid -- --status
nix run .#android -- --dry-run
nix run .#google-tv -- --help
nix build .#waydroid .#android .#google-tv   # derivations: vundabar-waydroid*
```

On NixOS with the module you can also call `vundabar-waydroid`,
`vundabar-waydroid-android` and `vundabar-waydroid-google-tv` directly from the
system profile.

---

## 4. First-time Waydroid initialization

The `waydroid-container.service` unit starts at boot, but the Android images
and config must be downloaded once (needs network access to `ota.waydro.id`):

```sh
# Default: LineageOS-based Android 13, VANILLA (no Google apps).
sudo waydroid init

# With Google apps / Play Store (needed for GMS/TV-ish apps; larger download):
sudo waydroid init -s GAPPS
```

`sudo waydroid init` writes `/var/lib/waydroid/waydroid.cfg` and images under
`/var/lib/waydroid/images`. Other flags (waydroid 1.6.3): `-f`/`--force`
re-initialize configs/images, `-i`/`--images_path` use custom images,
`-r`/`--rom_type` (`lineage`, `bliss`), `-c` / `-v` custom OTA channels. After
init, restart the container service if it was already running, then check:

```sh
sudo systemctl restart waydroid-container.service
waydroid status
# Session:  STOPPED
# Vendor type: MAINLINE
```

`vundabar-waydroid` and the mobile/TV runners detect an uninitialized install
(`Waydroid is not initialized, run "waydroid init"`) and tell you to run
`sudo waydroid init` instead of hanging.

Image downloads are a Waydroid-level operation; `--dry-run` never touches
them. `sudo waydroid upgrade` updates the images later. A full reset is
destructive (removes installed apps/app data) — see the Waydroid
troubleshooting guide and [§9](#9-troubleshooting); do not run it casually.

---

## 5. Running the client

### 5.1 Session / UI runner — `nix run .#waydroid`

```sh
nix run .#waydroid                 # ensure container+session, then `waydroid show-full-ui`
nix run .#waydroid -- --status     # print `waydroid status`; exit 0 only when Session: RUNNING
nix run .#waydroid -- --stop       # `waydroid session stop` (stops the Android container too)
nix run .#waydroid -- --dry-run    # print the commands/plan; no Waydroid invocation at all
nix run .#waydroid -- --help
```

The default action:

1. `waydroid status`; if the session is already `RUNNING`, continue.
2. Otherwise make sure the container manager is up: if `systemctl` exists and
   `waydroid-container.service` is not active, try
   `sudo systemctl start waydroid-container` (root, passwordless sudo, or an
   interactive sudo prompt when stdin is a terminal; never prompts in
   non-interactive/CI use). If that fails, the runner still tries
   `waydroid session start` (works when you started the container manually with
   `sudo waydroid container start`).
3. Start `waydroid session start` detached with `nohup`; its output goes to
   `$VUNDABAR_WAYDROID_STATE_DIR/session.log` (default
   `$XDG_STATE_HOME/vundabar/waydroid/session.log`, i.e.
   `~/.local/state/vundabar/waydroid/session.log`). Poll `waydroid status` until
   `Session: RUNNING` (default timeout 90 s; `VUNDABAR_WAYDROID_BOOT_TIMEOUT`).
   If the background process exits early, the runner fails in about a second
   and prints the tail of the session log plus the service/init hints.
4. `waydroid show-full-ui` (timeout `VUNDABAR_WAYDROID_APP_TIMEOUT`, default
   240 s — Waydroid's `IPlatform.get_service` can wait a long time for the
   Android platform service while the container is booting).

`--stop` calls `waydroid session stop` and waits until `waydroid status` no
longer reports a running session/container. It leaves the
`waydroid-container.service` manager running; the next start reuses it.

The session log is the place to look when a start fails; `waydroid log` also
follows Waydroid's own log (`/var/lib/waydroid/waydroid.log` when running as
root, `/tmp/tools.log` otherwise).

### 5.2 Android runner — `nix run .#android`

```sh
nix run .#android                                    # install + launch latest releases/vundabar-$version.apk
nix run .#android -- --reinstall                     # remove first (clears app data/credentials), then install
nix run .#android -- --no-launch                     # install only
nix run .#android -- --dry-run
nix run .#android -- --releases-dir /path/to/releases
nix run .#android -- --apk ./releases/vundabar-0.1.0.apk
nix run .#android -- --help
```

Options: `--apk PATH`, `--releases-dir DIR`, `--package PKG`, `--activity CLASS`,
`--reinstall`, `--no-launch`, `--dry-run`, `--help`.

Flow:

1. Resolve the APK: `--apk` → `VUNDABAR_WAYDROID_APK` → highest-version
   `vundabar-<version>.apk` in `releases/` (resolved via `--releases-dir`,
   `VUNDABAR_RELEASES_DIR`, or walking up from `$PWD` to `<repo>/releases`).
   Missing/unreadable APKs fail before touching Waydroid.
2. Detect the package id and activity from the APK with `aapt2 dump badging`
   (`pkgs.aapt`, bundled; see [§5.4](#54-package-id-and-apk-detection)):
   debug APK → `dev.vundabar.mobile.debug`, activity
   `dev.vundabar.mobile.MainActivity`. Override with `--package` / `--activity`
   (or `VUNDABAR_WAYDROID_PACKAGE`); a filename heuristic is the last resort.
3. Ensure the session is running (same logic as `vundabar-waydroid`, starting
   it in the background if needed).
4. `waydroid app install <apk>` — then **verify** by polling `waydroid app
   list` for `packageName: <pkg>` (default up to 30 s,
   `VUNDABAR_WAYDROID_INSTALL_WAIT`). Waydroid's `app install` exits 0 even
   when the install fails or is still pending, so this verification is the
   real success check; on failure the runner prints the installed packages,
   the `waydroid log`/`logcat` hint and a `--package` hint.
   Default install replaces an existing package in place (a PackageInstaller
   session from the system-uid WayDroid platform service sets
   `INSTALL_REPLACE_EXISTING` and allows downgrades). `--reinstall` calls
   `waydroid app remove <pkg>` first, waits until it disappears from
   `app list`, then installs — this clears app data (saved server credentials,
   offline cache, preferences).
5. `waydroid app launch <pkg>`. This goes through WayDroidService.launchApp:
   it resolves the launch intent (Leanback first when the *image* reports
   `FEATURE_LEANBACK`, otherwise `CATEGORY_LAUNCHER`) and calls
   `startActivity`; a missing package or missing launch intent is only logged
   and the CLI still exits 0. When adb or a root shell is available the runner
   verifies the process (`pidof <pkg>` / `dumpsys activity activities`) and
   falls back to `monkey -p <pkg> -c android.intent.category.LAUNCHER 1` and
   then `am start -a android.intent.action.MAIN -c
   android.intent.category.LAUNCHER -n <pkg>/<activity>`. Without either
   channel it accepts `waydroid app launch`'s exit status, prints a note that
   it could not verify the process, and exits 0.
6. Print the server-connection hint ([§7](#7-connecting-the-client-to-the-vundabar-server)).

`--dry-run` resolves the APK/package/activity and prints the planned commands
(including the fallback chain) without executing `waydroid`, `aapt2` is the
only host probe it may run; no binder/container is needed.

### 5.3 Google TV / Leanback runner — `nix run .#google-tv`

```sh
nix run .#google-tv                                    # 1920x1080 @ 320 dpi, padding 0, latest releases/vundabar-google-tv-$version.apk
nix run .#google-tv -- --dry-run
nix run .#google-tv -- --dpi 240                       # 1920x1080 @ 240 dpi = 1280x720 dp
nix run .#google-tv -- --width 1280 --height 720 --dpi 240
nix run .#google-tv -- --no-restart                    # store props, keep the running session
nix run .#google-tv -- --restore                       # alias: --reset-size; unset + restart with default density
nix run .#google-tv -- --reinstall
nix run .#google-tv -- --releases-dir /path/to/releases
nix run .#google-tv -- --apk PATH --package PKG
nix run .#google-tv -- --help
```

Options: `--apk`, `--releases-dir`, `--package`, `--activity`, `--width` (default 1920),
`--height` (default 1080), `--dpi` (default 320; multiple of 20 between 20 and
960), `--reinstall`, `--no-restart`, `--restore`/`--reset-size`, `--dry-run`,
`--help`.

Display handling (detail in [§8](#8-google-tv--leanback-mode)):

1. Ensure a session; when a fresh session is started the runner exports
   `GRID_UNIT_PX=$((dpi/20))` so `ro.sf.lcd_density` is `dpi` (320 → 16).
2. Read current `persist.waydroid.width`, `height`, `width_padding`,
   `height_padding`, `ro.sf.lcd_density`; set width/height/padding to the
   target (each verified by reading back); compare density.
3. If anything differed, restart the session with `GRID_UNIT_PX` and verify
   the read-back. On a cold start this means the session is started once to
   store the props and once more to apply them; subsequent runs only restart
   when the props/density actually differ (a warning is printed if
   `ro.sf.lcd_density` does not stick, e.g. a host `ro.sf.lcd_density`
   overriding `GRID_UNIT_PX`; the resolution is still active).
4. `--no-restart` stores the props but skips the restart and warns that the
   new size/density applies on the next session start.
5. `--restore`/`--reset-size` unsets the four props (`waydroid prop set <key>
   ""`), restarts the session **without** `GRID_UNIT_PX` (image/default
   density), and best-effort resets `policy_control` to `null*` when adb or a
   root shell is available. It never installs or launches the app.
6. Install (same verified flow as the mobile runner), detect the launch
   channel, then launch in TV order (see [§8.3](#83-launch-order-and-channels));
   system bars are hidden best-effort with `settings put global policy_control
   immersive.full=*` so the phone image's status/navigation bars do not eat the
   1920x1080 TV surface.
7. Print the D-pad/remote reminder and the `--restore` hint.

`--dry-run` prints the APK/package/activity, the target display and logical
viewport, whether aapt2 found a Leanback activity in the APK, the prop/session
plan, the install verification and the full launch/fallback chain — without
running Waydroid. It never needs binder.

### 5.4 Package id and APK detection

`aapt2 dump badging` is parsed for:

```text
package: name='dev.vundabar.mobile.debug' ...
launchable-activity: name='dev.vundabar.mobile.MainActivity' ...
leanback-launchable-activity: name='dev.vundabar.mobile.MainActivity' ... banner='...'
```

* `package` → `PKG` (component prefix and `app launch` / `app list` id).
* `launchable-activity` → `ACTIVITY` (used by `monkey` and explicit normal
  `am start -n`); `leanback-launchable-activity` → `LEANBACK_ACTIVITY` (used
  by the TV explicit Leanback component). Both are
  `dev.vundabar.mobile.MainActivity` for the current client.
* `--package` / `--activity` override the detected values;
  `VUNDABAR_WAYDROID_PACKAGE` overrides the package when no `--package` is
  given.
* If aapt2 cannot inspect the file, the runner warns and uses a filename
  heuristic: `vundabar-mobile.apk` / `*debug*` → `dev.vundabar.mobile.debug`,
  `*release*` → `dev.vundabar.mobile`, otherwise release. Pass `--package` for
  custom artifacts.

Always launch a debug APK with package `dev.vundabar.mobile.debug`; a release
APK (signed via `publish-mobile-release`, or an unsigned build signed with
`apksigner`) uses `dev.vundabar.mobile`. Mixing them up is the most common
cause of "package did not appear in `waydroid app list`" — the runner's error
message includes the installed-package list to make this obvious.

### 5.5 Environment variables

| Variable | Default | Used by |
| :--- | :--- | :--- |
| `VUNDABAR_WAYDROID_BIN` | `waydroid` on PATH, then the pinned nixpkgs CLI | all |
| `VUNDABAR_WAYDROID_STATE_DIR` | `$XDG_STATE_HOME/vundabar/waydroid` | all (session log, pid file) |
| `VUNDABAR_WAYDROID_BOOT_TIMEOUT` | `90` s | session start wait |
| `VUNDABAR_WAYDROID_APP_TIMEOUT` | `240` s | `show-full-ui`, `app install/list/launch`, `prop get/set` |
| `VUNDABAR_WAYDROID_INSTALL_WAIT` | `30` s | `app list` polling after install/remove |
| `VUNDABAR_WAYDROID_APP_WAIT` | `8` s | process-verification polling after launch |
| `VUNDABAR_WAYDROID_APK` | latest matching APK in `releases/` | android, google-tv |
| `VUNDABAR_RELEASES_DIR` | auto-discovered `<repo>/releases` | android, google-tv |
| `VUNDABAR_WAYDROID_PACKAGE` | aapt2-detected package | android, google-tv |
| `VUNDABAR_ADB_BIN` | `adb` from runtimeInputs/PATH | mobile, TV (tests inject the fake) |

---

## 6. What gets installed, and where

| Artifact | Location |
| :--- | :--- |
| Runner derivations | `/nix/store/...-vundabar-waydroid{,-mobile,-tv}/bin/vundabar-waydroid*` (`nix build .#waydroid .#waydroid-mobile .#waydroid-tv`) |
| Default APK | `/nix/store/...-vundabar-mobile-0.1.0/vundabar-mobile.apk` (`nix build .#mobile`; referenced by the mobile/TV runners) |
| Android images/config | `/var/lib/waydroid/` (root: `waydroid.cfg`, `images/`, `waydroid.log`) |
| Android user data / installed apps | `~/.local/share/waydroid/data/` (bind-mounted into the container as `/data`) |
| Runner session log | `$XDG_STATE_HOME/vundabar/waydroid/session.log` (default `~/.local/state/vundabar/waydroid/session.log`) |
| Android app package | `dev.vundabar.mobile.debug` (debug) / `dev.vundabar.mobile` (release), installed by `waydroid app install` |
| Host server | `services.vundabar` (`vundabar-server`) or `nix run .#localLibTest` |

The mobile client stores server credentials encrypted with an Android Keystore
key inside the container's app data; `--reinstall` removes the package and
therefore clears them. `waydroid app remove <pkg>` does the same from a shell.

---

## 7. Connecting the client to the Vundabar server

### 7.1 Host address from inside Waydroid

Waydroid creates `waydroid0` at **192.168.240.1/24** and NATs the container
(`192.168.240.x`) through the host (`data/scripts/waydroid-net.sh` in
waydroid 1.6.3: `LXC_ADDR=192.168.240.1`, `LXC_NETWORK=192.168.240.0/24`,
DHCP `.2–.254`). Android therefore reaches the host at
**`http://192.168.240.1:8097`** in the default configuration. This is the
address to enter on the app's Connect screen.

That address depends on the network setup (a custom Waydroid bridge or LXC
configuration can change it): check the host bridge with

```sh
ip addr show waydroid0
waydroid status            # prints the container's IP: "IP address: 192.168.240.x"
```

The runner prints the same hint after launch; it does **not** claim the
address was verified on a live container here.

### 7.2 Server binding, firewall and cookies

* **Bind:** make the server listen where the container can reach it —
  `services.vundabar.bind = "0.0.0.0:8097"` (or `nix run .#localLibTest` with
  `VUNDABAR_LOCAL_BIND=0.0.0.0:8097`; the default `127.0.0.1:8097` is **not**
  reachable from the container). With the NixOS module, `virtualisation.waydroid`
  adds `networking.firewall.trustedInterfaces = [ "waydroid0" ]`, so with
  `openFirewall = false` (default) the container can reach `:8097` on the host
  while the LAN cannot. If you bind `0.0.0.0` with the host firewall disabled,
  you are exposing the server to the LAN — keep the firewall on or bind
  `127.0.0.1` and use a port forward/proxy instead.
  Binding directly to `192.168.240.1:8097` is fragile at boot: `waydroid0` is
  created when the Waydroid session starts, so a server that starts earlier
  fails to bind that address. Prefer `0.0.0.0:8097` + firewall/trusted
  interface.
* **Non-NixOS firewall:** allow the container to reach the host port on
  `waydroid0` (for example `sudo ufw allow in on waydroid0 to any port 8097
  proto tcp`, or allow `192.168.240.0/24`); Waydroid's own script installs the
  NAT/FORWARD rules and DHCP/DNS INPUT rules. On systems with `firewalld`,
  put `waydroid0` in the trusted zone (Waydroid docs).
* **Cookies over plain HTTP:** set `services.vundabar.secureCookies = false`
  (NixOS module) or `security.secure_cookies: false` (hand-written
  `env.yaml`). With the default `true`, session cookies carry `Secure` and are
  not sent over `http://`, so login appears to succeed but later requests are
  unauthenticated. `nix run .#localLibTest` already writes
  `secure_cookies: false`.
* **Cleartext HTTP in the app:** `mobile/app/src/main/res/xml/network_security_config.xml`
  sets `cleartextTrafficPermitted="true"` at the base level (self-hosted LAN
  HTTP is a first-class deployment; AO3 hosts are denied cleartext), so
  `http://192.168.240.1:8097` works without app changes. There is no
  `adb reverse` equivalent for Waydroid's NAT network; the bridge address is
  the supported path.
* **HTTPS alternative:** put the server behind a TLS reverse proxy on the host
  and use `https://<host>`; the debug client trusts user-installed CAs, so a
  local self-signed CA can be installed in the Waydroid image (e.g. via
  `adb`/`waydroid shell`) for HTTPS testing. This is optional and not needed
  for the LAN HTTP flow.

### 7.3 First connection

1. Start the server on the host. For a fresh local instance:
   `nix run .#localLibTest` (after `VUNDABAR_LOCAL_BIND=0.0.0.0:8097` if you
   need the container to reach it), then open `http://127.0.0.1:8097/setup` on
   the host browser and create the admin account; add libraries and trigger
   scans from Admin → Libraries & Scans (see `docs/operator.md`).
2. Check reachability from the host's own network namespace:
   `curl -fsS http://192.168.240.1:8097/api/v1/health` while a session is
   running (the bridge exists only then).
3. In Waydroid, launch the app (`nix run .#waydroid-mobile` or
   `nix run .#waydroid-tv`). On the Connect screen enter
   `http://192.168.240.1:8097`, then log in (cookie session) or use an API key
   (create one in the Web/Android settings; API keys are write-only and are
   not stored in plain text by the client).
4. If the app cannot connect: confirm the server is bound to `0.0.0.0`
   (`ss -ltnp | grep 8097` on the host), `curl` works from the bridge address,
   the host firewall trusts `waydroid0`, and `secure_cookies` is `false`. See
   [§9](#9-troubleshooting).

TV-specific note: text entry on a TV-styled layout needs a hardware keyboard
(Waydroid forwards the host keyboard when its window has focus) or an IME;
alternatively `adb -s <container-ip>:5555 shell input text 'http://192.168.240.1:8097'`
(plus `input keyevent KEYCODE_ENTER`) can fill a focused field — best-effort,
not verified here. The simplest first-run flow on TV is to connect once in
`vundabar-waydroid-mobile` mode (phone UI with a keyboard) and then launch
`vundabar-waydroid-tv`; the credentials persist in the app data.

---

## 8. Google TV / Leanback mode

### 8.1 What Waydroid does and does not provide

Waydroid ships **no official Android TV image**: the official OTA images are
LineageOS-based phone/tablet builds (`VANILLA`, `FOSS`, `GAPPS`), with a phone
launcher and phone system bars, and `FEATURE_LEANBACK` is not reported by the
image. There is no Google TV launcher, no Play Store TV discovery and no
remote-control hardware. Therefore `waydroid-tv` tests the **client's
Leanback/TV mode** inside a phone image by combining:

* a **1920x1080 display at 320 dpi** with zero padding → a **960x540 dp**
  logical viewport, the Android TV 1080p reference. The mobile client's TV
  layout treats 960x540 dp as TV and lays out a 10-foot UI (80 dp
  NavigationRail + 880 dp content, larger type/cards); `--dpi 240` gives
  1280x720 dp and the `>= 1024 dp` permanent-drawer branch if you want to
  compare.
* the **`LEANBACK_LAUNCHER` intent-filter** on `.MainActivity` (plus
  `android:banner` and `uses-feature android.software.leanback
  required="false"`), which the runner exercises through a real Leanback
  intent; the client also enables its TV mode when it detects
  `FEATURE_LEANBACK`/`UI_MODE_TYPE_TELEVISION` or the 960x540 dp viewport.
* **D-pad input** from the host keyboard: Waydroid forwards key events to
  Android, so arrow keys act as the D-pad, Enter/Space as OK/center and
  Escape as Back. The client maps D-pad focus to its screens, player, manga
  pager and novel reader (see `mobile/README.md`); this has not been verified
  on a live Waydroid window.
* best-effort **immersive full-screen** (`settings put global policy_control
  immersive.full=*`) so the phone image's status/navigation bars do not cover
  the TV surface; `--restore` resets it to `null*` when a shell channel is
  available.
* optional third-party **Android TV images**: community WayDroid-ATV builds
  (Android TV 13 images for Waydroid, e.g. `WayDroid-ATV/waydroid-androidtv-builds`)
  can be initialised with `sudo waydroid init -f -i <images-dir>`; on such an
  image `FEATURE_LEANBACK` is reported and `waydroid app launch` itself
  prefers the Leanback intent. Those images are outside this repository and
  untested here; `vundabar-waydroid-tv` remains image-agnostic.

### 8.2 Display props, density and restore

| Prop / mechanism | TV value | Why |
| :--- | :--- | :--- |
| `persist.waydroid.width` | `--width` (1920) | Android display width; applies on session start |
| `persist.waydroid.height` | `--height` (1080) | Android display height; applies on session start |
| `persist.waydroid.width_padding` | `0` | zero horizontal padding (full 16:9 surface) |
| `persist.waydroid.height_padding` | `0` | zero vertical padding |
| `GRID_UNIT_PX` at session start | `--dpi / 20` (320 → `16`) | Waydroid 1.6.3: `ro.sf.lcd_density = GRID_UNIT_PX * 20` when the host has no `ro.sf.lcd_density` (`session_manager.py` → `helpers/images.py` → `waydroid.prop`); needs a session start |
| `settings put global policy_control` | `immersive.full=*` | hide phone status/nav bars for TV full-screen (best-effort) |

`--dpi` only accepts multiples of 20 between 20 and 960 because the density is
derived from the integer `GRID_UNIT_PX`; `320` → 16, `240` → 12, `300` → 15.
The default `1920x1080 @ 320` maps to `960x540 dp` (`--dpi 240` → `1280x720 dp`,
`--dpi 213` is not representable). The runner verifies the props and density by
reading them back after the restart; if `ro.sf.lcd_density` differs from the
target (for example a host `ro.sf.lcd_density` overrides `GRID_UNIT_PX`), it
warns while the resolution remains active. `--restore` unsets the four
`persist.waydroid.*` props and restarts the session without `GRID_UNIT_PX`, so
the image/default density returns; it also resets `policy_control` to `null*`
when adb/root shell is available.

### 8.3 Launch order and channels

The TV runner tries, in order:

1. **Install** the APK and verify `packageName: <pkg>` in `waydroid app list`
   (same as the mobile runner).
2. **Implicit Leanback intent** — `am start -a android.intent.action.MAIN -c
   android.intent.category.LEANBACK_LAUNCHER -p <pkg>`. Because it is implicit
   and restricted to the package, it only resolves when the installed APK
   really declares a `MAIN` + `LEANBACK_LAUNCHER` activity; this is the real
   test of the TV manifest. If it fails, the runner says so (the APK may be a
   pre-TV build or installed under another package id).
3. **Explicit Leanback component** — `am start -a android.intent.action.MAIN -c
   android.intent.category.LEANBACK_LAUNCHER -n <pkg>/<leanback-activity>`.
   An explicit `-n` bypasses intent-filter matching, so this starts
   `.MainActivity` even when the filter is absent or ambiguous.
4. **`waydroid app launch <pkg>`** — the platform-service launch (normal
   launcher intent on a phone image; Leanback-first on a real Android TV
   image).
5. **`monkey -p <pkg> -c android.intent.category.LAUNCHER 1`** then **`am
   start -a android.intent.action.MAIN -c android.intent.category.LAUNCHER -n
   <pkg>/<activity>`** — normal-launch fallbacks.

Channels for steps 2–5 (the runner reports which one it uses):

* **adb (preferred, no root):** the runner takes the container IP from
  `waydroid status` (`IP address:`), runs `adb connect <ip>:5555` (the image
  starts `adbd` on boot), checks `adb -s <ip>:5555 get-state` = `device`, and
  runs `am`/`monkey`/`pidof`/`dumpsys`/`settings` through `adb shell`. The
  Android SDK platform-tools `adb` is bundled in the mobile/TV runtimeInputs
  (`android-tools`), so no host adb is needed.
* **root shell:** when adb is unavailable, `sudo -n waydroid shell ...`
  (passwordless sudo), directly if already root, or an interactive sudo prompt
  only if stdin is a terminal and only for the TV runner. If stdin is not a
  terminal and sudo needs a password, the channel is skipped (the mobile
  runner never prompts).
* **none:** if neither channel works, the TV runner cannot send the Leanback
  intent; it prints a note and falls back to `waydroid app launch` (normal
  launch) without process verification.

Success is judged from output and process state, not just exit codes:
`am start` exits 0 even for `Error: Activity not started, unable to resolve
...` / `Error type 3`, so `android-shell.sh` captures stdout/stderr and treats
`Error:`/`Error type`/`Exception` as failure (and `Warning:` variants such as
"task brought to the front" as success); the app is then confirmed with
`pidof <pkg>` or `dumpsys activity activities`. A launch that reports success
but leaves no process is treated as a failure and the next fallback is tried.

### 8.4 Remote control and text input

* Arrow keys = D-pad, Enter/Space = OK/center, Escape = Back; the Waydroid
  window must have keyboard focus (Waydroid forwards host key events to
  Android). A physical gamepad/remote that Waydroid exposes as key events also
  works.
* Text fields (server URL, login, search, AO3 cookie, API key) need a hardware
  keyboard or a working IME. The TV layout is 10-foot and focus-driven; the
  initial focus of bottom sheets is best-effort and untested on a real device.
  For automated first-run input, `adb -s <ip>:5555 shell input text ...` is a
  possible workaround (best-effort, not verified here); connecting once in
  `vundabar-waydroid-mobile` mode is simpler and persists credentials.
* `--restore` or `--reset-size` restores the default Waydroid window size and
  density for normal phone/tablet use: `vundabar-waydroid-tv --restore`.

---

## 9. Troubleshooting

| Symptom | Likely cause | Fix |
| :--- | :--- | :--- |
| `Waydroid is not initialized. Run 'sudo waydroid init' ...` | Images/config not downloaded yet (or `/var/lib/waydroid` wiped) | `sudo waydroid init` (or `-s GAPPS`); then `sudo systemctl restart waydroid-container.service` and `waydroid status` |
| Runner fails after ~1 s with "waydroid session start exited before the session became RUNNING" | Container manager not running, no Wayland socket, binder/LXC failure | `sudo systemctl status waydroid-container`; `sudo systemctl start waydroid-container` (or `sudo waydroid container start` in another terminal); run from a Wayland session; read `$XDG_STATE_HOME/vundabar/waydroid/session.log`, `waydroid log`, `sudo dmesg` |
| `WayDroid container is not listening` in the session log | `waydroid-container.service`/manual container not running | Start the service/container as above; the runner's hint lists the commands |
| `WARNING: Service manager /dev/binder has died` / `Failed to load binder driver` / `binder` errors | Kernel lacks `CONFIG_ANDROID_BINDER_IPC`/`ANDROID_BINDERFS` or PSI; missing `psi=1` | Use a binder-capable kernel; the NixOS module fails the build with `requiredKernelConfig` messages when binder/MEMFD options are missing and adds `psi=1`; verify `/proc/config.gz` and `/proc/cmdline`; `sudo dmesg | grep -i binder`; `modprobe binder_linux` |
| `binder_linux: module not found` / `Failed to mount binderfs` | Kernel built without binder or binderfs | Same as above; rebuild the kernel with `ANDROID_BINDER_IPC=y`, `ANDROID_BINDERFS=y`, `MEMFD_CREATE=y`, PSI; `boot.kernelParams = [ "psi=1" ]` (the module adds it) |
| `WayDroid session is stopped` in `app list`/`app install`/`prop get` output, or `waydroid app list` prints nothing | Session not running when the app command ran | `vundabar-waydroid --status`; start with `vundabar-waydroid`; the mobile/TV runners auto-start the session, but a broken session start must be fixed first |
| `package '<pkg>' did not appear in 'waydroid app list' after 30s` | Wrong `--package` (debug vs release), install failed, or PackageInstaller still running | Check `Installed packages: ...` in the runner error; run `aapt2 dump packagename <apk>`; pass `--package`; check `waydroid log` / `waydroid logcat`; retry with `--reinstall` |
| `aapt2 could not determine the package id` / aapt2 missing | Corrupt/custom APK or aapt2 unavailable | Pass `--package <id>`; `aapt2 dump packagename <apk>`; use a real APK build |
| App installs but does not open; runner says "could not launch ... through any channel" | App crash, wrong package/activity, or no adb/root channel | `sudo waydroid logcat` / `adb logcat`; check `--package`/`--activity`; ensure `adb`/root channel is available (`vundabar-waydroid-tv` prints the channel); inspect `waydroid log` |
| `waydroid app launch` returns immediately and nothing appears | `launchApp` logs missing package/launch intent and exits 0 | The runner verifies the process and tries monkey/`am start -n`; check `waydroid app list`; use the TV runner to see the implicit Leanback failure message |
| TV mode: app opens in phone layout | 960x540 dp not applied or the client detected phone mode | Verify props/density: `vundabar-waydroid-tv --dry-run`; after a run check `waydroid prop get persist.waydroid.width|height|ro.sf.lcd_density`; a host `ro.sf.lcd_density` overrides `GRID_UNIT_PX` (warning printed); ensure the session was restarted (no `--no-restart`); `--restore` resets the display |
| TV mode: Leanback implicit intent fails, explicit component is used | Installed APK predates the `LEANBACK_LAUNCHER` filter or `--package` points at an old/mismatched build | Rebuild/install the current debug APK (`nix build .#mobile`, `--reinstall`); verify `aapt2 dump badging <apk>` shows `leanback-launchable-activity` |
| Black screen / no Waydroid window | GPU/Wayland issues, Waydroid window not mapped, wrong compositor | Check the Wayland session, Mesa/GPU drivers, `waydroid log`, `waydroid show-full-ui`; Waydroid docs cover compositor-specific issues; software rendering is slow but diagnostic |
| No network/DNS inside Android; host `192.168.240.1` unreachable | NAT bridge not up, firewall blocking FORWARD/INPUT, DNS/DHCP blocked | `ip addr show waydroid0` on the host (exists only while a session runs); `sudo iptables -L FORWARD -n`; on non-NixOS allow DNS/DHCP and forwarding (Waydroid `networking-issues` docs); NixOS trusts `waydroid0` automatically |
| App cannot connect to `http://192.168.240.1:8097` | Server bound to `127.0.0.1`, host firewall, `secure_cookies=true`, wrong host IP | `VUNDABAR_LOCAL_BIND=0.0.0.0:8097` / `services.vundabar.bind = "0.0.0.0:8097"`; `curl` from the bridge address on the host; `secure_cookies=false`; `ip addr show waydroid0` |
| Login succeeds but later requests are unauthenticated / redirect to login | `secure_cookies: true` over plain HTTP | Set `secureCookies = false` / `security.secure_cookies: false`; restart the server |
| `adb connect` fails / `adb` channel not used | `adbd` not up yet, adb server conflict, wrong IP | `waydroid status` IP; `adb connect <ip>:5555`; `adb devices`; test `adb -s <ip>:5555 shell getprop sys.boot_completed`; the TV runner falls back to a root shell or `waydroid app launch` and reports the channel |
| Session start works but `show-full-ui`/`app list` times out (240 s) | Android not fully booted or platform service stuck | Check `waydroid log`/`logcat`; restart the session (`vundabar-waydroid --stop`, then `vundabar-waydroid`); increase `VUNDABAR_WAYDROID_APP_TIMEOUT` for slow hosts |
| `waydroid` commands work but runner says "waydroid CLI not found" | `VUNDABAR_WAYDROID_BIN` invalid and neither PATH nor the pinned fallback is executable | Unset/fix `VUNDABAR_WAYDROID_BIN`; use the NixOS module or `nix run`; `command -v waydroid` |
| NixOS build fails with `CONFIG_ANDROID_BINDER_IPC is not enabled!` (or BINDERFS/MEMFD_CREATE) | Kernel is not binder-capable | Switch to a binder-capable kernel (e.g. `nix-cachyos-kernel`), or disable Waydroid (`vundabar.waydroid.enable = false` / `virtualisation.waydroid.enable = false`) |
| NixOS build fails with `Waydroid needs user namespace support` | Kernel older than 4.18 | Use a newer kernel |
| `nix run .#waydroid*` fails because a file is missing | Untracked files in a dirty checkout (flakes only see tracked files) | Commit the files (or run from a clean-source path flake copy); `nix flake check` on the committed tree |
| `nix flake check` tries to build the Android APK | Not expected: `checks.waydroid-runners-test` uses a stub mobile package; only `nix build .#mobile` / `.#waydroid-mobile` build the real APK | Check you did not add the flake app derivations to the runner check; the check builds `vundabar-waydroid*` from `nix/waydroid/checks.nix` |
| Waydroid crash loops / stale state | Corrupt images/overlays or leftover session | Stop the service and session; update images (`sudo waydroid upgrade`); reset as described in the Waydroid troubleshooting docs (destructive: removes installed apps/data) |

Diagnostic commands:

```sh
waydroid status
waydroid log
sudo waydroid logcat
vundabar-waydroid --status
cat "${XDG_STATE_HOME:-$HOME/.local/state}/vundabar/waydroid/session.log"
adb devices
adb -s <container-ip>:5555 shell getprop sys.boot_completed
adb -s <container-ip>:5555 shell pidof dev.vundabar.mobile.debug
```

---

## 10. Verification record

Ran on the development workstation (2026-12-24, `x86_64-linux`, Nix/Lix
2.95.4, not NixOS, no binder/Waydroid container). Commands used
`XDG_CACHE_HOME=$PWD/.nix-cache XDG_STATE_HOME=$PWD/.nix-state
NIX_CONFIG='eval-cache = false'`. Before the files were committed, flake
checks/builds ran against a clean-source copy of the tree
(`path:/tmp/vb-waydroid-flake`, ~8 MiB, no reference clones, build outputs or
untracked core files), because flakes only see tracked files. The first block
of rows is that pre-commit validation; the second block repeats the key checks
on the **committed repository** at HEAD `a9eaaea` (`waydroid: flake runners,
NixOS module and TV/Mobile test workflow`; `mobile` was committed in `d74be96`).

| Check | Command | Result |
| :--- | :--- | :--- |
| Flake evaluation (all outputs, no build) | `nix flake check --no-build path:/tmp/vb-waydroid-flake` | **rc 0**; evaluates `packages.waydroid{,-mobile,-tv}` (`vundabar-waydroid*` derivations), `apps.waydroid*`, `nixosModules.waydroid`; baseline outputs (`server`, `wasm-assets`, `mobile`, `mobile-release`, `localLibTest`, `publish-mobile*`, devShell) unchanged |
| Full flake check (cold) | `nix flake check path:/tmp/vb-waydroid-flake` | **rc 0**, 3 checks: `module-hardening-contract`, `waydroid-module-eval`, `waydroid-runners-test` → `waydroid runner tests: 181 passed, 0 failed` (16–19 s: first fetch of `bash`-interactive dev output and a `writeShellApplication` shellcheck rebuild; one-time) |
| Full flake check (warm) | `nix flake check path:/tmp/vb-waydroid-flake` | **rc 0**, 4.9 s (baseline before this work: 3.0 s) |
| Module contract | `checks.x86_64-linux.waydroid-module-eval` | asserts: `virtualisation.waydroid.enable = true`; `waydroid-container.service` ExecStart contains `waydroid container start`; `gbinder.d/waydroid.conf` present; `psi=1`; `virtualisation.lxc.enable`; `waydroid0` in trusted interfaces; `CONFIG_ANDROID_BINDER_IPC` / `BINDERFS` / `MEMFD_CREATE` in `requiredKernelConfig`; runners + `android-tools` + waydroid CLI installed; `mobilePackage` default; disabled branch (`vundabar.waydroid.enable = false`) removes everything; `installRunners = false` keeps Waydroid but no runners/adb; `mobilePackage = pkgs.hello` override accepted |
| Module eval (direct impure) | `nix eval --impure --json --file /tmp/vb-waydroid-module-eval.nix` | matches the contract; `defaultRunners = [vundabar-waydroid, vundabar-waydroid-mobile, vundabar-waydroid-tv, android-tools]`, `defaultTrustedIfaces = [waydroid0, lo]`, `containerExecStart = .../waydroid-1.6.3/bin/waydroid container start`; no kernel assertion triggered (eval only) |
| Real runner builds (pre-commit copy) | `nix build --no-link --print-out-paths path:/tmp/vb-waydroid-flake#waydroid path:/tmp/vb-waydroid-flake#waydroid-mobile path:/tmp/vb-waydroid-flake#waydroid-tv` | **SUCCESS** → `/nix/store/aq92…-vundabar-waydroid`, `/nix/store/8n2i…-vundabar-waydroid-mobile`, `/nix/store/fyl7…-vundabar-waydroid-tv` (first build before the TV `policy_control` addition; shellcheck passes in `writeShellApplication`; Android APK reused from the clean-source `mobile` build `/nix/store/vz19…-vundabar-mobile-0.1.0`) |
| Runner `--help` | each Nix-built runner `--help` | rc 0, usage printed |
| Runner `--status` (no Waydroid on host) | `/nix/store/aq92…/bin/vundabar-waydroid --status` | prints `Waydroid is not initialized, run "waydroid init"`, rc 1 (uninitialized handling) |
| Runner `--dry-run` (Nix-built, default APK) | `vundabar-waydroid-mobile --dry-run`, `vundabar-waydroid-tv --dry-run`, `vundabar-waydroid --dry-run` | prints APK `/nix/store/vz19…/vundabar-mobile.apk`, package `dev.vundabar.mobile.debug`, activity `dev.vundabar.mobile.MainActivity`; mobile: LAUNCHER + LEANBACK activities detected; TV: `persist.waydroid.width 1920`, `height 1080`, padding `0`, `GRID_UNIT_PX=16`, `logical viewport 960x540 dp`, `LEANBACK_LAUNCHER -p dev.vundabar.mobile.debug`, explicit fallback, `waydroid app launch`; session: `waydroid status`, `session start`, `show-full-ui`; no Waydroid invocation |
| Fake-CLI runner suite (raw scripts and Nix-built) | `bash tests/waydroid/run-tests.sh <session> <mobile> <tv>` | **181 passed, 0 failed** (~9.6 s) with fake `waydroid`/`adb`/`systemctl`/`sudo`; covers help/dry-run, status/stop, session start/stop/start-failure, install verification + failure detection, `--reinstall` ordering, `--no-launch`, `--package`/`--activity` overrides, mobile launch verification + monkey/total fallback, no-shell-channel path, TV display props/restart, `--no-restart`, `--restore` (props unset + density reset), implicit Leanback resolve, explicit fallback when LEANBACK is missing, total launch failure, `--dpi`/`--width` validation |
| APK manifest (aapt2) | `aapt2 dump badging /nix/store/vz19…/vundabar-mobile.apk` | `package: name='dev.vundabar.mobile.debug'`; `application: ... banner='res/drawable-xhdpi-v4/tv_banner.png'`; `launchable-activity: name='dev.vundabar.mobile.MainActivity'`; `leanback-launchable-activity: name='dev.vundabar.mobile.MainActivity' ... banner='res/drawable-xhdpi-v4/tv_banner.png'` (banner + Leanback filter are in the Nix-built APK) |
| Modularity | `bash scripts/check-modularity.sh --quiet` on the committed tree | Waydroid files are all `< 800` LOC (`run-tests.sh` 617, `fake-waydroid` 247, `fake-adb` 197, scripts 15–504, Nix files 106–138); the gate reported 3 failures in **other tracks' in-progress files** (`server/crates/vundabar-metadata/src/matcher.rs`, `server/crates/vundabar-types/src/read.rs`, `server/crates/vundabar-server/src/read/formats/work_meta.rs`), none in `nix/waydroid`, `tests/waydroid` or `flake.nix` |

### 10.1 Committed repository (`HEAD a9eaaea`)

The working tree was dirty from other tracks' in-progress edits when these were
run; `nix flake check` only builds the `checks` (module hardening + Waydroid
module eval + Waydroid runner tests), none of which compile `server/` or `web/`
or rebuild the APK, so the dirty files do not affect the results. `nix build
.#server` / `.#wasm-assets` would pick up their working-tree content and are
not part of this record.

| Check | Command | Result |
| :--- | :--- | :--- |
| Flake evaluation (all outputs, no build) | `nix flake check --no-build` | **rc 0**, 3.8 s; evaluates `packages.waydroid{,-mobile,-tv}`, `apps.waydroid*`, `nixosModules.waydroid`, and all pre-existing outputs; `nixosModules.waydroid` appears in `checking NixOS module ...` |
| Full flake check (warm) | `nix flake check` | **rc 0**, 4.9 s; `running 3 flake checks...`; `waydroid-runners-test` → `181 passed, 0 failed`; `waydroid-module-eval` passes; `module-hardening-contract` still passes |
| Waydroid checks directly | `nix build --no-link --print-out-paths .#checks.x86_64-linux.waydroid-runners-test .#checks.x86_64-linux.waydroid-module-eval` | **SUCCESS** → `/nix/store/wyyl…-vundabar-waydroid-runners-test`, `/nix/store/h26r…-vundabar-waydroid-module-eval` |
| Real runner builds | `nix build --no-link --print-out-paths .#waydroid .#waydroid-mobile .#waydroid-tv` | **SUCCESS** → `/nix/store/aq92…-vundabar-waydroid`, `/nix/store/8n2i…-vundabar-waydroid-mobile`, `/nix/store/gqgi…-vundabar-waydroid-tv`; the Android APK resolved to the already-built `/nix/store/vz19…-vundabar-mobile-0.1.0` (clean-source `mobile` build from `d74be96`), so no Gradle rebuild was needed |
| `nix eval` module output | `nix eval .#nixosModules.waydroid`; `nix eval --raw .#nixosModules.waydroid --apply 'm: builtins.typeOf m'` | plain `nix eval` prints `«lambda @ …/nix/waydroid/module.nix:22:1»` **rc 0**; `--apply` → `lambda`; the module contract itself is exercised by the `waydroid-module-eval` check |
| Flake output inventory | `nix flake show --json` | `apps.x86_64-linux`: `waydroid`, `waydroid-mobile`, `waydroid-tv`; `packages.x86_64-linux`: same three; `nixosModules`: `default`, `waydroid`; `checks.x86_64-linux`: `module-hardening-contract`, `waydroid-module-eval`, `waydroid-runners-test` |
| `nix run` entry points | `nix run .#waydroid-mobile -- --dry-run`, `nix run .#waydroid-tv -- --dry-run`, `nix run .#waydroid -- --dry-run`, `nix run .#waydroid -- --help`, `nix run .#waydroid -- --status` | dry-run/help **rc 0** (no Waydroid invocation; outputs as in the pre-commit rows); `--status` **rc 1** with `Waydroid is not initialized, run "waydroid init"` (correct on this host) |
| Fake-CLI runner suite (repo-built runners) | `bash tests/waydroid/run-tests.sh <session> <mobile> <tv>` with the Nix-built binaries under `/nix/store/aq92…`, `8n2i…`, `gqgi…` | **181 passed, 0 failed** (~9.3 s) |
| `aapt2` on the default APK | `aapt2 dump badging /nix/store/vz19…/vundabar-mobile.apk` | package `dev.vundabar.mobile.debug`; `leanback-launchable-activity` + `application` banner `res/drawable-xhdpi-v4/tv_banner.png`; mobile/TV dry-runs auto-detect `LAUNCHER + LEANBACK_LAUNCHER` and the Leanback activity |

Not run here (environment constraints): anything that needs a running
Waydroid container/binder (see [§11](#11-what-is-not-verified-yet)),
`nix build .#mobile` / `.#mobile-release` for the current tree (the APK output
was reused from the shared store; the lead separately verified `nix build
.#mobile` → `/nix/store/vz19…`), and `nix build .#server` / `.#wasm-assets`
on the dirty tree (other tracks' work in progress; unrelated to this
integration).

---

## 11. What is not verified yet

Everything below requires a real Waydroid host with binder, a Wayland session
and the Android image. It was **not** exercised on the development workstation
(no binder, not NixOS), so treat it as the real-host acceptance checklist:

- [ ] `sudo waydroid init` image download, `waydroid-container.service` start,
  `waydroid session start` reaching `Session: RUNNING` on a binder-capable
  NixOS kernel.
- [ ] `vundabar-waydroid` opening `show-full-ui` and `--stop` cleanly stopping
  the session/container.
- [ ] `vundabar-waydroid-mobile` installing the debug APK (`dev.vundabar.mobile.debug`)
  through PackageInstaller and launching it; `--reinstall` clearing app data
  and reinstalling.
- [ ] adb channel: `waydroid status` IP, `adb connect <ip>:5555`, `adb shell am
  start`, `pidof`/`dumpsys` verification, `monkey` fallback; root-shell channel
  (`sudo waydroid shell ...`) when adb fails.
- [ ] Release APK: `nix run .#publish-mobile-release` with a keystore, then
  `vundabar-waydroid-mobile --apk releases/vundabar-mobile-v0.1.0-universal-release.apk --package dev.vundabar.mobile`.
- [ ] HTTP reachability: host `192.168.240.1:8097` from inside Android, login
  with `secure_cookies: false`, server bind `0.0.0.0:8097` + `waydroid0`
  trusted, SSE/playback/reader flows in the client.
- [ ] TV display: 1920x1080 @ 320 dpi applied and observed (`waydroid prop get`
  / `wm size` / `wm density`), 960x540 dp layout, 80 dp NavigationRail branch,
  `--dpi 240` → 1280x720 dp permanent-drawer branch, `--restore` returning to
  the default size/density.
- [ ] TV launch: implicit `LEANBACK_LAUNCHER` resolving on the installed APK,
  explicit component fallback when the filter is absent, `waydroid app launch`
  fallback, immersive `policy_control` hiding the bars, `--restore` resetting
  it.
- [ ] D-pad/remote: arrow keys + Enter + Escape through the Waydroid window
  (focus rings, player skip/seek, manga/novel paging, Back), and TV text input
  (hardware keyboard / IME / adb `input text`).
- [ ] Rendering/video: Compose/Media3 playback, HLS/remux, subtitles, codec
  support and performance in the container (image/GPU dependent).
- [ ] Community WayDroid-ATV images (`sudo waydroid init -f -i <images>`) and
  `FEATURE_LEANBACK`-first `waydroid app launch`.
- [ ] NixOS rebuild on a binder-capable kernel: `virtualisation.waydroid`
  assertions/`requiredKernelConfig` pass and `waydroid-container.service`
  starts at boot.

If a real-host run finds a mismatch, update this document, `nix/waydroid/README.md`
and `tests/waydroid/run-tests.sh` together.

---

## 12. Relation to `nix flake check` and the existing builds

* `nix flake check` evaluates every output and builds the `checks`: the
  existing `module-hardening-contract`, plus `waydroid-module-eval` (pure eval,
  no build) and `waydroid-runners-test` (real runner scripts with stub
  APK/CLI, fake `waydroid`/`adb`/`systemctl`/`sudo`; **does not build the
  Android APK or the real Waydroid CLI**, does not touch binder/containers).
  Warm `nix flake check` went from ~3.0 s to ~4.9 s on this workstation; the
  check itself (cold, including the first fetch of `bash`-interactive and a
  `writeShellApplication` rebuild) took 16–19 s, one-time.
* `nix build .#server`, `.#wasm-assets`, `.#mobile`, `.#mobile-release`,
  `.#localLibTest`, `nix run .#publish-mobile*` and `devShells.default` are
  unchanged; the new `packages.waydroid{,-mobile,-tv}` are additive and the
  mobile/TV runners depend on `packages.mobile` (so `nix run .#waydroid-mobile`
  builds the APK if it is not already in the store).
* `nix build .#waydroid` / `.#waydroid-mobile` / `.#waydroid-tv` build the
  runner derivations (`vundabar-waydroid*`). The `waydroid` CLI is **not** in
  `runtimeInputs`: the runners resolve `$VUNDABAR_WAYDROID_BIN` → `waydroid` on
  PATH (the host/NixOS module package) → the pinned `pkgs.waydroid` fallback
  path baked into the script. Because that fallback is a store reference, the
  **real** runner derivations carry the pinned `pkgs.waydroid` 1.6.3 closure as
  a build dependency (measured: 712 MiB for `vundabar-waydroid`; 810 MiB for
  the mobile/TV runners with `pkgs.aapt` + `pkgs.android-tools`), so `nix run
  .#waydroid*` works on hosts without a Waydroid CLI; on NixOS the host
  package is already in the system closure and is what PATH resolves first.
  `nix flake check`'s `waydroid-runners-test` builds the runners with a **stub**
  `waydroidPackage`, so the check does not pull the real Waydroid closure
  (only `bash`, `coreutils`, `gnugrep` for the harness and `pkgs.aapt` +
  `pkgs.android-tools` for the mobile/TV runtimeInputs — both already
  substitutable from the binary cache and required by the real runners too).
* Flakes only see tracked files: commit the new `nix/waydroid/**`,
  `tests/waydroid/**`, `docs/waydroid.md` and the `flake.nix` edits before
  running `nix flake check` / `nix build .#waydroid*` from the repository
  flake. The pre-commit results in §10 were produced from an equivalent
  clean-source copy; §10.1 repeats them on the committed repository (HEAD
  `a9eaaea`).
* `scripts/check-all.sh` runs fmt/clippy/tests/JS/modularity/WASM/visual
  gates; it does not drive Waydroid. The Waydroid integration adds no Rust,
  JS, Kotlin or CSS changes and no Gradle dependencies; the mobile manifest /
  TV resources are the mobile track's changes.

---

## 13. File map

| Path | Contents |
| :--- | :--- |
| `flake.nix` | apps/packages `waydroid`, `android`, `google-tv`; `nixosModules.waydroid`; `checks.waydroid-module-eval`, `checks.waydroid-runners-test`; imports `nix/waydroid/*` |
| `nix/waydroid/runners.nix` | runner factory: assembles `scripts/*.sh`, bakes `@APK_PREFIX@` / `@DEFAULT_RELEASES_DIR@` / `@FALLBACK_WAYDROID@`, builds `writeShellApplication` derivations with minimal runtimeInputs |
| `nix/waydroid/module.nix` | `nixosModules.waydroid`: `vundabar.waydroid.{enable,releasesDir,installRunners}`, enables `virtualisation.waydroid`, installs runners + `android-tools` |
| `nix/waydroid/checks.nix` | module contract check + runner fake-CLI check (stub CLI) |
| `nix/waydroid/scripts/` | shared `common.sh`, `session-stop.sh`, `apk.sh`, `android-shell.sh`, `server-hint.sh`; entrypoints `runner-session.sh`, `runner-android.sh`, `runner-google-tv.sh` |
| `nix/waydroid/README.md` | implementation notes, Waydroid 1.6.3 behaviour table, test/verification design |
| `tests/waydroid/run-tests.sh` + `fake-waydroid`, `fake-adb`, `fake-systemctl`, `fake-sudo` | container-free runner tests (181 assertions) |
| `docs/waydroid.md` | this document (user guide) |
| `mobile/README.md` | links here; documents the client, Leanback manifest, TV layout and its unverified D-pad/rendering notes |

Related: [`docs/operator.md`](operator.md) (server, NixOS module, `env.yaml`,
`secure_cookies`, libraries, firewall), [`mobile/README.md`](../mobile/README.md)
(client, build, tests), [`nix/waydroid/README.md`](../nix/waydroid/README.md)
(implementation and verification design).
