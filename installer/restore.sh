#!/usr/bin/env bash
# Restore an installation from a backup produced by installer/backup.sh.
#
#   sudo bash installer/restore.sh --from /var/backups/astyrz/20260101T030000Z
#
# Integrity is verified before anything is changed: the SHA256 manifest must match and the
# database dump must be readable by pg_restore. The current configuration directory is copied
# aside first, and the service is restarted and health-checked at the end.

set -euo pipefail
HERE="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
# shellcheck source=lib/common.sh
. "${HERE}/lib/common.sh"

FROM=""
while [[ $# -gt 0 ]]; do
  case "$1" in
    --from) FROM="${2:-}"; shift 2 ;;
    --yes|-y) ASSUME_YES=1; export ASSUME_YES; shift ;;
    -h|--help) sed -n '2,10p' "$0"; exit 0 ;;
    *) die "unknown option $1" ;;
  esac
done

require_root
require_owned_install
[[ -n "${FROM}" ]] || die "--from <backup directory> is required"
[[ -d "${FROM}" ]] || die "${FROM} is not a directory"
[[ -f "${FROM}/SHA256SUMS" ]] || die "${FROM} has no SHA256SUMS — refusing to restore"

PORT="$(state_get PORT)"; PORT="${PORT:-$DEFAULT_PORT}"
DB_NAME="$(state_get DB_NAME)"; DB_NAME="${DB_NAME:-$DEFAULT_DB_NAME}"
DB_USER="$(state_get DB_USER)"; DB_USER="${DB_USER:-$DEFAULT_DB_USER}"
validate_port "${PORT}" "API port"
validate_pg_identifier "${DB_NAME}" "database name"
validate_pg_identifier "${DB_USER}" "database role"

step "Verifying backup integrity"
MANIFEST_LINES=0
declare -A MANIFEST_FILES=()
while IFS= read -r manifest_line || [[ -n "${manifest_line}" ]]; do
  [[ "${manifest_line}" =~ ^([0-9A-Fa-f]{64})[[:space:]]{2}(database\.dump|files\.tar\.gz|config\.tar\.gz)$ ]] ||
    die "SHA256SUMS contains an unexpected path or format"
  manifest_name="${BASH_REMATCH[2]}"
  [[ -z "${MANIFEST_FILES[${manifest_name}]+present}" ]] ||
    die "SHA256SUMS contains a duplicate entry"
  MANIFEST_FILES["${manifest_name}"]=1
  (( MANIFEST_LINES += 1 ))
done < "${FROM}/SHA256SUMS"
(( MANIFEST_LINES == 3 )) || die "SHA256SUMS must contain exactly the three backup files"
( cd "${FROM}" && sha256sum --quiet -c SHA256SUMS ) || die "checksum mismatch — backup is corrupt"
ok "checksums match"
pg_restore --list "${FROM}/database.dump" >/dev/null \
  || die "database.dump is not a valid pg_restore archive"
ok "database dump readable"

TABLES=$(pg_restore --list "${FROM}/database.dump" | grep -c 'TABLE DATA' || true)
if (( TABLES == 0 )); then
  die "dump contains no table data — this does not look like a usable backup"
fi

DATA_ROOT="$(basename -- "${DATA_DIR}")"
DATA_STAGE=""
CONFIG_STAGE=""
RESTORE_LOG=""
OWN_SQL=""
SERVICE_WAS_ACTIVE=0
DATABASE_RESTORE_STARTED=0
RESTORE_COMPLETE=0
cleanup_restore_tmp() {
  rm -rf -- "${DATA_STAGE:-}" "${CONFIG_STAGE:-}"
  rm -f -- "${RESTORE_LOG:-}" "${OWN_SQL:-}"
  if (( ! RESTORE_COMPLETE && SERVICE_WAS_ACTIVE && ! DATABASE_RESTORE_STARTED )); then
    systemctl start "${APP_NAME}.service" >/dev/null 2>&1 || true
  fi
}
trap cleanup_restore_tmp EXIT
if [[ -f "${FROM}/files.tar.gz" ]]; then
  DATA_STAGE="$(safe_archive_stage "${FROM}/files.tar.gz" "${DATA_ROOT}" 1)" ||
    die "files.tar.gz contains unsafe or unexpected archive entries"
fi
if [[ -f "${FROM}/config.tar.gz" ]]; then
  CONFIG_STAGE="$(safe_archive_stage "${FROM}/config.tar.gz")" ||
    die "config.tar.gz contains unsafe or unexpected archive entries"
  for required_config in panel.env panel.key install.state; do
    [[ -f "${CONFIG_STAGE}/${required_config}" ]] ||
      die "config.tar.gz is missing ${required_config}; refusing to mix backup and live state"
  done
fi

warn "this replaces the current database '${DB_NAME}' and the contents of ${DATA_DIR}"
confirm "Restore ${FROM} now?" || die "aborted by operator"

# ---- keep the current state aside ---------------------------------------
TS="$(date -u +%Y%m%dT%H%M%SZ)"
SAFE="${BACKUP_DIR}/pre-restore-${TS}"
[[ ! -e "${SAFE}" ]] || die "a pre-restore snapshot already exists at ${SAFE}; refusing to overwrite it"
install -d -m 0700 "${SAFE}" "${SAFE}/config"
step "Saving current configuration to ${SAFE}"
if ! cp -a "${CONFIG_DIR}/." "${SAFE}/config/" 2>/dev/null; then
  die "could not snapshot the current configuration; restore aborted"
fi
if [[ -d "${DATA_DIR}" ]]; then
  install -d -m 0700 "${SAFE}/data"
  rsync -a --safe-links "${DATA_DIR}/" "${SAFE}/data/" ||
    die "could not snapshot current customer data; restore aborted"
fi
if ! sudo -u postgres pg_dump --format=custom --no-owner --dbname="${DB_NAME}" \
    > "${SAFE}/database.dump" 2>/dev/null; then
  die "could not snapshot the current database; restore aborted"
fi

step "Stopping ${APP_NAME}"
if systemctl is-active --quiet "${APP_NAME}.service"; then
  SERVICE_WAS_ACTIVE=1
fi
systemctl stop "${APP_NAME}.service" ||
  die "could not stop ${APP_NAME}; restore aborted before changing the database"

step "Restoring database"
DATABASE_RESTORE_STARTED=1
# Restore as the superuser (extensions and their comments are superuser-only), then hand every
# application object to the panel role. Restoring directly as the app role fails on
# "must be owner of extension pgcrypto".
RESTORE_LOG="$(mktemp "${TMPDIR:-/tmp}/astyrz-restore.XXXXXX")"
chmod 0600 "${RESTORE_LOG}"
if ! sudo -u postgres pg_restore --clean --if-exists --no-owner --dbname="${DB_NAME}" \
    < "${FROM}/database.dump" 2>"${RESTORE_LOG}"; then
  cp -f -- "${RESTORE_LOG}" "${SAFE}/restore.log" 2>/dev/null || true
  chmod 0600 "${SAFE}/restore.log" 2>/dev/null || true
  die "pg_restore reported errors; details were kept in ${SAFE}/restore.log"
fi
rm -f -- "${RESTORE_LOG}"; RESTORE_LOG=""
ok "database restored"

step "Repairing object ownership"
OWN_SQL="$(mktemp "${TMPDIR:-/tmp}/astyrz-restore-own.XXXXXX")"
chmod 0600 "${OWN_SQL}"
cat > "${OWN_SQL}" <<SQL
DO \$\$
DECLARE r record;
BEGIN
  FOR r IN SELECT tablename FROM pg_tables WHERE schemaname = 'public' LOOP
    EXECUTE format('ALTER TABLE public.%I OWNER TO %I', r.tablename, '${DB_USER}');
  END LOOP;
  FOR r IN SELECT sequence_name FROM information_schema.sequences WHERE sequence_schema = 'public' LOOP
    EXECUTE format('ALTER SEQUENCE public.%I OWNER TO %I', r.sequence_name, '${DB_USER}');
  END LOOP;
  FOR r IN SELECT viewname FROM pg_views WHERE schemaname = 'public' LOOP
    EXECUTE format('ALTER VIEW public.%I OWNER TO %I', r.viewname, '${DB_USER}');
  END LOOP;
END \$\$;
GRANT ALL ON SCHEMA public TO ${DB_USER};
SQL
sudo -u postgres psql -q -v ON_ERROR_STOP=1 -d "${DB_NAME}" -f "${OWN_SQL}" \
  || die "could not hand restored objects to ${DB_USER}"
rm -f -- "${OWN_SQL}"
ok "objects owned by ${DB_USER}"

step "Restoring files"
if [[ -n "${DATA_STAGE}" ]]; then
  [[ ! -L "${DATA_DIR}" ]] || die "${DATA_DIR} is a symlink — refusing to restore into it"
  install -d -m 0750 -o "${APP_USER}" -g "${APP_GROUP}" "${DATA_DIR}"
  install -d -m 0700 "${DATA_STAGE}/${DATA_ROOT}"
  rsync -a --delete --safe-links "${DATA_STAGE}/${DATA_ROOT}/" "${DATA_DIR}/"
  chown -R "${APP_USER}:${APP_GROUP}" "${DATA_DIR}"
  ok "customer storage restored into ${DATA_DIR}"
fi
if [[ -n "${CONFIG_STAGE}" ]]; then
  for config_name in panel.env panel.key install.state; do
    [[ -f "${CONFIG_STAGE}/${config_name}" ]] &&
      install -m 0600 "${CONFIG_STAGE}/${config_name}" "${CONFIG_DIR}/${config_name}"
  done
  chown root:"${APP_GROUP}" "${ENV_FILE}"
  chmod 0640 "${ENV_FILE}"
  chown "${APP_USER}:${APP_GROUP}" "${KEY_FILE}"
  chmod 0600 "${KEY_FILE}"
  ok "configuration restored"
fi

step "Starting and verifying"
systemctl start "${APP_NAME}.service"
if wait_for_ready "http://127.0.0.1:${PORT}" 90; then
  RESTORE_COMPLETE=1
  ok "restore complete — panel is ready"
else
  die "panel did not become ready after restore; the pre-restore snapshot is in ${SAFE}"
fi
