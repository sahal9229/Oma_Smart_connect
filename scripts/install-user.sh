#!/usr/bin/env bash
set -euo pipefail

# Installs the CI-built Smart Connect bundle into ~/.local/ with ZERO sudo required.
# Overrides /usr/lib/systemd/user/smartconnectd.service and /usr/share/applications/
# via standard XDG user directories so every CI build can reinstall cleanly.

SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
BIN_SRC="${SCRIPT_DIR}/bin"

BINS=(
  smartconnectd
  smartconnect-mirror
  smartconnect-crosscontrol
  smartconnect-display
  smartconnect-webcam
  smartconnect-files
  smartconnect-fex
  smartconnect-gui
)

mkdir -p \
  "${HOME}/.local/bin" \
  "${HOME}/.config/systemd/user" \
  "${HOME}/.local/share/applications" \
  "${HOME}/.local/share/doc/smartconnect-linux" \
  "${HOME}/.local/share/icons/hicolor/scalable/apps"

# Atomic install replaces running binaries cleanly without ETXTBSY.
for bin in "${BINS[@]}"; do
  install -Dm755 "${BIN_SRC}/${bin}" "${HOME}/.local/bin/${bin}"
done

install -Dm644 "${SCRIPT_DIR}/packaging/systemd/smartconnectd.service" \
  "${HOME}/.config/systemd/user/smartconnectd.service"

install -Dm644 "${SCRIPT_DIR}/packaging/dev.smartconnect.Linux.desktop" \
  "${HOME}/.local/share/applications/dev.smartconnect.Linux.desktop"
sed -i "s|^Exec=smartconnect-gui|Exec=${HOME}/.local/bin/smartconnect-gui|" \
  "${HOME}/.local/share/applications/dev.smartconnect.Linux.desktop"

install -Dm644 "${SCRIPT_DIR}/packaging/dev.smartconnect.Display.desktop" \
  "${HOME}/.local/share/applications/dev.smartconnect.Display.desktop"
sed -i "s|^Exec=smartconnect-display|Exec=${HOME}/.local/bin/smartconnect-display|" \
  "${HOME}/.local/share/applications/dev.smartconnect.Display.desktop"

if [ -f "${SCRIPT_DIR}/icons/dev.smartconnect.Linux.svg" ]; then
  install -Dm644 "${SCRIPT_DIR}/icons/dev.smartconnect.Linux.svg" \
    "${HOME}/.local/share/icons/hicolor/scalable/apps/dev.smartconnect.Linux.svg"
fi

if [ -d "${SCRIPT_DIR}/icons/hicolor" ]; then
  cp -a "${SCRIPT_DIR}/icons/hicolor/." "${HOME}/.local/share/icons/hicolor/"
fi

if [ -f "${SCRIPT_DIR}/doc/README.md" ]; then
  install -Dm644 "${SCRIPT_DIR}/doc/README.md" "${HOME}/.local/share/doc/smartconnect-linux/README.md"
fi
if [ -f "${SCRIPT_DIR}/doc/LICENSE" ]; then
  install -Dm644 "${SCRIPT_DIR}/doc/LICENSE" "${HOME}/.local/share/doc/smartconnect-linux/LICENSE"
fi

update-desktop-database "${HOME}/.local/share/applications" 2>/dev/null || true

if command -v systemctl >/dev/null 2>&1; then
  systemctl --user daemon-reload
  systemctl --user enable smartconnectd.service >/dev/null 2>&1 || true
  systemctl --user restart smartconnectd.service
  echo "smartconnectd status: $(systemctl --user is-active smartconnectd.service || true)"
fi

echo "Installed all 8 Smart Connect binaries to ${HOME}/.local/bin/ (no sudo required)."
