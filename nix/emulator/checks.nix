# Container-free, KVM-free checks for the Nix Android / Google TV emulator
# runners (stub SDK/emulator/adb; never downloads system images or touches KVM).
{
  pkgs,
  lib,
  testsDir,
}:
let
  stubSdk = pkgs.runCommand "vundabar-emulator-sdk-stub" { } ''
    mkdir -p "$out/libexec/android-sdk/platform-tools" \
             "$out/libexec/android-sdk/emulator" \
             "$out/libexec/android-sdk/cmdline-tools/8.0/bin" \
             "$out/libexec/android-sdk/build-tools/36.0.0"
    for b in platform-tools/adb emulator/emulator cmdline-tools/8.0/bin/avdmanager build-tools/36.0.0/apksigner; do
      cat > "$out/libexec/android-sdk/$b" <<'EOF'
#!/bin/sh
echo "stub sdk binary; tests inject fakes via VUNDABAR_*_BIN" >&2
exit 1
EOF
      chmod +x "$out/libexec/android-sdk/$b"
    done
  '';

  testRunners = import ./runners.nix {
    inherit pkgs lib;
    phoneSdk = stubSdk;
    tvSdk = stubSdk;
  };
in
{
  emulator-runners-test = pkgs.runCommand "vundabar-emulator-runners-test" {
    nativeBuildInputs = [
      pkgs.bash
      pkgs.coreutils
      pkgs.gnugrep
    ];
  } ''
    bash ${testsDir}/run-tests.sh \
      ${testRunners.android}/bin/vundabar-android \
      ${testRunners.google-tv}/bin/vundabar-google-tv
    touch "$out"
  '';
}
