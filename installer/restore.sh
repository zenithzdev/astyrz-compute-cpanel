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

step "Verifying backup integrity"
( cd "${FROM}" && sha256sum --quiet -c SHA256SUMS ) || die "checksum mismatch — backup is corrupt"
ok "checksums match"
pg_restore --list "${FROM}/database.dump" >/dev/null \
  || die "database.dump is not a valid pg_restore archive"
ok "database dump readable"

TABLES=$(pg_restore --list "${FROM}/database.dump" | grep -c 'TABLE DATA' || true)
if (( TABLES == 0 )); then
  die "dump contains no table data — this does not look like a usable backup"
fi
warn "this replaces the current database '${DB_NAME}' and the contents of ${DATA_DIR}"
confirm "Restore ${FROM} now?" || die "aborted by operator"

# ---- keep the current state aside ---------------------------------------
TS="$(date -u +%Y%m%dT%H%M%SZ)"
SAFE="${BACKUP_DIR}/pre-restore-${TS}"
mkdir -p "${SAFE}"; chmod 700 "${SAFE}"
step "Saving current configuration to ${SAFE}"
cp -a "${CONFIG_DIR}/." "${SAFE}/config/" 2>/dev/null || true
sudo -u postgres pg_dump --format=custom --no-owner --dbname="${DB_NAME}" \
  > "${SAFE}/database.dump" 2>/dev/null || warn "could not snapshot the current database"

step "Stopping ${APP_NAME}"
systemctl stop "${APP_NAME}.service" || true

step "Restoring database"
# Restore as the superuser (extensions and their comments are superuser-only), then hand every
# application object to the panel role. Restoring directly as the app role fails on
# "must be owner of extension pgcrypto".
DB_PASS="$(cat "${CONFIG_DIR}/db.pass")"
sudo -u postgres pg_restore --clean --if-exists --no-owner --dbname="${DB_NAME}" \
  < "${FROM}/database.dump" 2>/tmp/astyrz-restore.log || {
    tail -20 /tmp/astyrz-restore.log; die "pg_restore reported errors (see /tmp/astyrz-restore.log)"
  }
ok "database restored"

step "Repairing object ownership"
OWN_SQL=/tmp/astyrz-restore-own.sql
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
rm -f "${OWN_SQL}"
ok "objects owned by ${DB_USER}"

step "Restoring files"
if tar -tzf "${FROM}/files.tar.gz" >/dev/null 2>&1; then
  tar -C "$(dirname "${DATA_DIR}")" -xzf "${FROM}/files.tar.gz"
  chown -R "${APP_USER}:${APP_GROUP}" "${DATA_DIR}"
  ok "customer storage restored into ${DATA_DIR}"
fi
if tar -tzf "${FROM}/config.tar.gz" >/dev/null 2>&1; then
  tar -C "${CONFIG_DIR}" -xzf "${FROM}/config.tar.gz"
  chown root:"${APP_GROUP}" "${ENV_FILE}" 2>/dev/null || true
  chmod 0640 "${ENV_FILE}" 2>/dev/null || true
  chown "${APP_USER}:${APP_GROUP}" "${KEY_FILE}" 2>/dev/null || true
  chmod 0600 "${KEY_FILE}" 2>/dev/null || true
  ok "configuration restored"
fi

step "Starting and verifying"
systemctl start "${APP_NAME}.service"
if wait_for_ready "http://127.0.0.1:${PORT}" 90; then
  ok "restore complete — panel is ready"
else
  die "panel did not become ready after restore; previous state kept in ${SAFE}"
fi
