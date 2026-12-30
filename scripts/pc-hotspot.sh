#!/usr/bin/env bash
set -euo pipefail

# Helper to spin up a local Wi-Fi hotspot on this Linux laptop via NetworkManager (no root needed
# under standard desktop Polkit rules) so a phone can connect directly without a shared router.
#
# Usage:
#   ./scripts/pc-hotspot.sh start [SSID] [PASSWORD]
#   ./scripts/pc-hotspot.sh stop
#   ./scripts/pc-hotspot.sh status

CON_NAME="smartconnect-pc-hotspot"
ACTION="${1:-status}"

if ! command -v nmcli >/dev/null 2>&1; then
  echo "nmcli (NetworkManager) is required for pc-hotspot.sh." >&2
  exit 1
fi

wifi_iface() {
  nmcli -t -f DEVICE,TYPE device status | awk -F: '$2=="wifi"{print $1; exit}'
}

case "${ACTION}" in
  start)
    IFACE="$(wifi_iface)"
    if [ -z "${IFACE}" ]; then
      echo "No Wi-Fi adapter found." >&2
      exit 1
    fi
    SSID="${2:-SmartConnect-PC}"
    PASS="${3:-$(tr -dc 'A-Za-z0-9' </dev/urandom | head -c 16)}"
    nmcli connection delete "${CON_NAME}" >/dev/null 2>&1 || true
    nmcli device wifi hotspot ifname "${IFACE}" con-name "${CON_NAME}" ssid "${SSID}" password "${PASS}"
    echo "Hotspot active on ${IFACE}"
    echo "  SSID:     ${SSID}"
    echo "  Password: ${PASS}"
    echo "Join this Wi-Fi on your phone, then run: smartconnectd connect"
    ;;
  stop)
    nmcli connection down "${CON_NAME}" >/dev/null 2>&1 || true
    nmcli connection delete "${CON_NAME}" >/dev/null 2>&1 || true
    echo "Stopped ${CON_NAME}."
    ;;
  status)
    nmcli -f NAME,TYPE,DEVICE connection show --active | grep -E "^NAME|${CON_NAME}" || echo "${CON_NAME} is not active."
    ;;
  *)
    echo "Usage: $0 {start [SSID] [PASSWORD] | stop | status}" >&2
    exit 1
    ;;
esac
