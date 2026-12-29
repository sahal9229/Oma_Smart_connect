#!/usr/bin/env bash
set -euo pipefail

SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
ROOT_DIR="$(cd "${SCRIPT_DIR}/.." && pwd)"

BIN_SRC="${ROOT_DIR}/bin"
if [[ ! -d "${BIN_SRC}" ]]; then
  echo "Expected prebuilt binaries in ${BIN_SRC}." >&2
  echo "Download and extract the GitHub Actions release tarball first." >&2
  exit 1
fi

install -Dm755 "${BIN_SRC}/omarchy-connectd" "${HOME}/.local/bin/omarchy-connectd"
install -Dm755 "${BIN_SRC}/omarchy-connect" "${HOME}/.local/bin/omarchy-connect"
install -Dm644 "${SCRIPT_DIR}/omarchy-connect.service" "${HOME}/.config/systemd/user/omarchy-connect.service"
install -Dm644 "${SCRIPT_DIR}/omarchy-connect.desktop" "${HOME}/.local/share/applications/omarchy-connect.desktop"

# Expand %h inside Desktop Entry Exec= for launchers that do not parse systemd specifiers.
sed -i "s|%h|${HOME}|g" "${HOME}/.local/share/applications/omarchy-connect.desktop"

"${HOME}/.local/bin/omarchy-connectd" init-identity

if command -v systemctl >/dev/null 2>&1; then
  systemctl --user daemon-reload
  echo "Installed. Start and enable with:"
  echo "  systemctl --user enable --now omarchy-connect.service"
fi

echo "Done! Ensure ${HOME}/.local/bin is in your PATH."
