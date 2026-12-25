# Server-connection hint printed by the mobile and TV runners.

print_server_hint() {
  cat <<'EOF'
Server connection from inside Waydroid:
  * Waydroid's default NAT bridge is waydroid0 = 192.168.240.1/24; from Android the
    host is usually reachable at http://192.168.240.1:8097 (check: ip addr show waydroid0).
  * Make Vundabar listen on the bridge or all interfaces, e.g.
    services.vundabar.bind = "0.0.0.0:8097" (or "192.168.240.1:8097"). With the NixOS
    module, waydroid0 is in firewall trustedInterfaces (from virtualisation.waydroid).
  * For plain-HTTP testing set security.secure_cookies = false: Secure cookies are not
    sent over HTTP.
  * In the app's Connect screen enter: http://192.168.240.1:8097
EOF
}
