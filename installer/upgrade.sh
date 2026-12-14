#!/usr/bin/env bash
# Upgrade an installation created by installer/install.sh.
#
#   sudo bash installer/upgrade.sh            # backup, rebuild, deploy, verify
#   sudo bash installer/upgrade.sh --no-backup --yes
#
# The previous binary is kept as astyrzd-api.prev and is restored automatically when the new
# build fails to become ready. Database migrations run at service start and are additive.

set -euo pipefail
HERE="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
# shellcheck source=lib/common.sh
. "${HERE}/lib/common.sh"

DO_BACKUP=1
while [[ $# -gt 0 ]]; do
  case "$1" in
    --no-backup) DO_BACKUP=0; shift ;;
    --yes|-y) ASSUME_YES=1; export ASSUME_YES; shift ;;
    -h|--help) sed -n '2,12p' "$0"; exit 0 ;;
    *) die "unknown option $1" ;;
  esac
done

require_root
require_owned_install
detect_os
PORT="$(state_get PORT)"; PORT="${PORT:-$DEFAULT_PORT}"
PREV="${BIN_PATH}.prev"

if (( DO_BACKUP )); then
  step "Backing up before the upgrade"
  bash "${HERE}/backup.sh" --quiet
fi

step "Building from ${SOURCE_DIR}"
if ! have cargo; then
  # shellcheck disable=SC1091
  if [[ -f "${HOME:-/root}/.cargo/env" ]]; then
    set +u; . "${HOME:-/root}/.cargo/env"; set -u
    export PATH="${HOME}/.cargo/bin:${PATH}"
  fi
fi
have cargo || die "cargo is not installed; run installer/install.sh first"
( cd "${SOURCE_DIR}/backend" && cargo build --release --locked )
if [[ -f "${SOURCE_DIR}/frontend/package-lock.json" ]]; then
  ( cd "${SOURCE_DIR}/frontend" && npm ci --no-audit --no-fund && npm run build )
else
  ( cd "${SOURCE_DIR}/frontend" && npm install --no-audit --no-fund && npm run build )
fi

step "Deploying"
[[ -f "${BIN_PATH}" ]] && cp -a "${BIN_PATH}" "${PREV}"
install -m 0755 -o root -g "${APP_GROUP}" "${SOURCE_DIR}/backend/target/release/astyrzd-api" "${BIN_PATH}"
rsync -a --delete --chown=root:"${APP_GROUP}" --chmod=D0750,F0640 \
  "${SOURCE_DIR}/frontend/dist/" "${WEB_DIR}/"

step "Restarting and verifying"
systemctl reset-failed "${APP_NAME}.service" 2>/dev/null || true
systemctl restart "${APP_NAME}.service"
if wait_for_ready "http://127.0.0.1:${PORT}" 90; then
  ok "upgrade complete — panel is ready"
  state_set VERSION "$(cd "${SOURCE_DIR}" && git describe --tags --always 2>/dev/null || echo unknown)"
  state_set UPGRADED_AT "$(date -u +%Y-%m-%dT%H:%M:%SZ)"
else
  warn "new build did not become ready; rolling back to the previous binary"
  if [[ -f "${PREV}" ]]; then
    install -m 0755 -o root -g "${APP_GROUP}" "${PREV}" "${BIN_PATH}"
    systemctl restart "${APP_NAME}.service"
    wait_for_ready "http://127.0.0.1:${PORT}" 60 && ok "rolled back; the previous version is running" \
      || die "rollback also failed — inspect: journalctl -u ${APP_NAME} -n 80"
  else
    die "no previous binary to roll back to"
  fi
fi
