#!/usr/bin/env bash
# Remove an installation created by installer/install.sh.
#
#   sudo bash installer/uninstall.sh                # remove software, KEEP all data
#   sudo bash installer/uninstall.sh --purge-data   # also delete customer storage (typed confirmation)
#
# Default behaviour is deliberately conservative: the service, binary, built panel and nginx site
# are removed, while the database, /var/lib/astyrz (customer storage) and /etc/astyrz (secrets +
# state) stay on disk so a re-install or a manual restore is still possible.
#
# Customer data is only ever removed with --purge-data AND the operator typing DELETE.

set -euo pipefail
HERE="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
# shellcheck source=lib/common.sh
. "${HERE}/lib/common.sh"

PURGE=0
DROP_DB=0
while [[ $# -gt 0 ]]; do
  case "$1" in
    --purge-data) PURGE=1; shift ;;
    --drop-db) DROP_DB=1; shift ;;
    --yes|-y) ASSUME_YES=1; export ASSUME_YES; shift ;;
    -h|--help) sed -n '2,14p' "$0"; exit 0 ;;
    *) die "unknown option $1" ;;
  esac
done

require_root
require_owned_install
detect_os
guard_managed_path "${SERVICE_FILE}"
guard_managed_path "${NGINX_SITE}"

DB_NAME="$(state_get DB_NAME)"; DB_NAME="${DB_NAME:-$DEFAULT_DB_NAME}"
DB_USER="$(state_get DB_USER)"; DB_USER="${DB_USER:-$DEFAULT_DB_USER}"
validate_pg_identifier "${DB_NAME}" "database name"
validate_pg_identifier "${DB_USER}" "database role"

printf '\nThis will remove:\n'
printf '  service      %s\n' "${APP_NAME}.service"
printf '  software     %s\n' "${BIN_DIR}"
printf '  panel files  %s\n' "${WEB_DIR}"
printf '  nginx site   %s\n' "${NGINX_SITE}"
if (( PURGE )); then
  printf '  customer data %s  (DATABASE %s + files)\n' "${DATA_DIR}" "${DB_NAME}"
else
  printf '\nIt will KEEP:\n'
  printf '  database     %s\n' "${DB_NAME}"
  printf '  files        %s\n' "${DATA_DIR}"
  printf '  config       %s\n' "${CONFIG_DIR}"
fi
printf '\n'
confirm "Remove the installation?" || { log "aborted — nothing was changed"; exit 0; }

step "Stopping ${APP_NAME}"
systemctl stop "${APP_NAME}.service" 2>/dev/null ||
  die "could not stop ${APP_NAME}; uninstall aborted"
systemctl disable "${APP_NAME}.service" 2>/dev/null ||
  die "could not disable ${APP_NAME}; uninstall aborted"
rm -f "${SERVICE_FILE}"
systemctl daemon-reload
systemctl reset-failed "${APP_NAME}.service" 2>/dev/null || true
ok "service removed"

if [[ -f "${NGINX_SITE}" ]] && grep -q 'ASTYRZ Compute' "${NGINX_SITE}"; then
  if [[ ! -e "${NGINX_LINK}" ]] ||
     [[ -L "${NGINX_LINK}" && "$(readlink -f -- "${NGINX_LINK}")" == "${NGINX_SITE}" ]]; then
    rm -f -- "${NGINX_LINK}"
  else
    warn "leaving unrelated nginx entry ${NGINX_LINK} untouched"
  fi
  rm -f -- "${NGINX_SITE}"
  nginx -t >/dev/null 2>&1 && systemctl reload nginx 2>/dev/null || true
  ok "nginx site removed"
fi

rm -rf -- "${BIN_DIR}" "${WEB_DIR}"
ok "application files removed"

if (( PURGE )); then
  printf '\n%sThis permanently deletes customer storage and the database.%s\n' "${C_RED}" "${C_RESET}"
  printf 'Type DELETE to confirm: '
  read -r typed || true
  [[ "${typed}" == "DELETE" ]] || die "confirmation did not match — customer data was NOT touched"

  step "Removing customer storage"
  rm -rf -- "${DATA_DIR}"
  ok "removed ${DATA_DIR}"

  if (( DROP_DB )); then
    step "Dropping database"
    sudo -u postgres dropdb --if-exists "${DB_NAME}"
    sudo -u postgres psql -tAqc "select count(*) from pg_roles where rolname='${DB_USER}'" | grep -q '^1$' \
      && sudo -u postgres dropuser --if-exists "${DB_USER}"
    ok "database ${DB_NAME} dropped"
  else
    warn "database ${DB_NAME} kept (pass --drop-db to remove it)"
  fi

  rm -f "${ENV_FILE}" "${KEY_FILE}" "${CONFIG_DIR}/db.pass" "${CONFIG_DIR}/admin.initial"
  rm -rf -- "${CONFIG_DIR}"
  [[ -d "${LOG_DIR}" ]] && rm -rf -- "${LOG_DIR}"
  ok "configuration removed"
  printf '\nBackups in %s were left untouched.\n' "${BACKUP_DIR}"
fi

if id -u "${APP_USER}" >/dev/null 2>&1; then
  printf '\nSystem user %s kept (owns /var/lib/astyrz). Remove with: userdel %s\n' "${APP_USER}" "${APP_USER}"
fi

printf '\n'
ok "uninstall complete"
