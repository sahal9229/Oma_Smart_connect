#!/usr/bin/env bash
set -euo pipefail

# Downloads the latest green GitHub Actions artifact for sahal9229/Oma_Smart_connect,
# verifies SHA-256, installs all 8 binaries into ~/.local/bin/, and restarts smartconnectd.

REPO="${SMARTCONNECT_REPO:-sahal9229/Oma_Smart_connect}"
ARTIFACT="smartconnect-linux-x86_64-user"
RUN_ID="${1:-}"

if [ -z "${RUN_ID}" ]; then
  RUN_ID="$(gh run list -R "${REPO}" --workflow build.yml --status success --limit 1 --json databaseId -q '.[0].databaseId')"
fi

if [ -z "${RUN_ID}" ]; then
  echo "No successful build.yml run found in ${REPO}." >&2
  exit 1
fi

WORK="/tmp/smartconnect-ci-update-${RUN_ID}"
trap 'rm -rf "${WORK}"' EXIT
mkdir -p "${WORK}"
cd "${WORK}"

echo "Downloading artifact '${ARTIFACT}' from run ${RUN_ID} (${REPO})..."
gh run download "${RUN_ID}" -R "${REPO}" -n "${ARTIFACT}" || {
  ART_ID="$(gh api "repos/${REPO}/actions/runs/${RUN_ID}/artifacts" --jq ".artifacts[] | select(.name == \"${ARTIFACT}\") | .id")"
  ZIP_URL="$(gh api -i "repos/${REPO}/actions/artifacts/${ART_ID}/zip" 2>&1 | awk -F': ' 'tolower($1)=="location"{print $2}' | tr -d '\r')"
  curl -4 -fL --retry 3 --connect-timeout 15 "${ZIP_URL}" -o artifact.zip
  python3 -m zipfile -e artifact.zip .
  rm -f artifact.zip
}

sha256sum -c SHA256SUMS
tar -xzf smartconnect-linux-x86_64-user.tar.gz

GUI_WAS_RUNNING=0
if pgrep -f '(^|/)smartconnect-gui( |$)' >/dev/null 2>&1; then
  GUI_WAS_RUNNING=1
  pkill -TERM -f '(^|/)smartconnect-gui( |$)' || true
  sleep 1
fi

"${WORK}/smartconnect-linux-x86_64-user/install-user.sh"

if [ "${GUI_WAS_RUNNING}" -eq 1 ]; then
  if [ -z "${WAYLAND_DISPLAY:-}" ]; then
    eval "$(systemctl --user show-environment 2>/dev/null | grep -E '^(WAYLAND_DISPLAY|XDG_RUNTIME_DIR|DBUS_SESSION_BUS_ADDRESS|DISPLAY)=' | sed 's/^/export /' || true)"
  fi
  nohup setsid "${HOME}/.local/bin/smartconnect-gui" >/dev/null 2>&1 </dev/null &
  echo "Relaunched smartconnect-gui."
fi

echo "Updated successfully from run ${RUN_ID}."
