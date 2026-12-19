#!/usr/bin/env bash
# Backup database + customer storage for an installation created by installer/install.sh.
#
#   sudo bash installer/backup.sh                 # to /var/backups/astyrz/<timestamp>
#   sudo bash installer/backup.sh --out /mnt/nas --keep 30
#   sudo bash installer/backup.sh --quiet         # errors only (used by upgrade.sh)
#
# The archive contains:
#   database.dump      pg_dump custom format (restore with pg_restore)
#   files.tar.gz       DATA_DIR — customer uploads, tenant files (never modified in place)
#   config.tar.gz      panel.env, panel.key, install.state — needed to decrypt stored secrets
#   SHA256SUMS         integrity manifest (checked by restore.sh)
#
# Backups are additive: nothing is deleted except archives this script itself created beyond
# the retention count.

set -euo pipefail
HERE="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
# shellcheck source=lib/common.sh
. "${HERE}/lib/common.sh"

OUT=""; KEEP=14; QUIET=0
while [[ $# -gt 0 ]]; do
  case "$1" in
    --out) OUT="${2:-}"; shift 2 ;;
    --keep) KEEP="${2:-14}"; shift 2 ;;
    --quiet) QUIET=1; shift ;;
    -h|--help) sed -n '2,18p' "$0"; exit 0 ;;
    *) die "unknown option $1" ;;
  esac
done

require_root
require_owned_install
detect_os
[[ "${KEEP}" =~ ^[0-9]+$ ]] && (( KEEP >= 1 && KEEP <= 10000 )) ||
  die "--keep must be an integer from 1 to 10000"

DB_NAME="$(state_get DB_NAME)"; DB_NAME="${DB_NAME:-$DEFAULT_DB_NAME}"
validate_pg_identifier "${DB_NAME}" "database name"
OUT="${OUT:-${BACKUP_DIR}}"
TS="$(date -u +%Y%m%dT%H%M%SZ)"
DEST="${OUT}/${TS}"

mkdir -p "${DEST}"
chmod 700 "${OUT}" "${DEST}"
[[ $QUIET == 1 ]] || step "Backing up to ${DEST}"

# ---- database -------------------------------------------------------------
[[ $QUIET == 1 ]] || log "dumping database ${DB_NAME}"
if ! sudo -u postgres pg_dump --format=custom --no-owner --dbname="${DB_NAME}" \
     > "${DEST}/database.dump"; then
  rm -rf -- "${DEST}"
  die "pg_dump failed; no partial backup kept"
fi
# The dump is 0600 root, so verification reads it as root (no database connection needed).
TABLES=$(pg_restore --list "${DEST}/database.dump" | grep -c 'TABLE DATA' || true)
(( TABLES > 0 )) || { rm -rf -- "${DEST}"; die "dump contains no table data — refusing to keep it"; }
[[ $QUIET == 1 ]] || ok "database dumped (${TABLES} tables with data)"

# ---- customer files -------------------------------------------------------
[[ $QUIET == 1 ]] || log "archiving ${DATA_DIR}"
[[ ! -L "${DATA_DIR}" ]] || die "${DATA_DIR} is a symlink — refusing to archive redirected data"
if [[ -d "${DATA_DIR}" ]]; then
  tar -C "$(dirname "${DATA_DIR}")" -czf "${DEST}/files.tar.gz" -- "$(basename "${DATA_DIR}")"
else
  warn "${DATA_DIR} does not exist; archiving an empty tree"
  tar -czf "${DEST}/files.tar.gz" --files-from /dev/null
fi

# ---- configuration --------------------------------------------------------
FILES=()
[[ -f "${ENV_FILE}" ]]   && FILES+=("$(basename "${ENV_FILE}")")
[[ -f "${KEY_FILE}" ]]   && FILES+=("$(basename "${KEY_FILE}")")
[[ -f "${STATE_FILE}" ]] && FILES+=("$(basename "${STATE_FILE}")")
tar -C "${CONFIG_DIR}" -czf "${DEST}/config.tar.gz" "${FILES[@]}"

# ---- manifest -------------------------------------------------------------
( cd "${DEST}" && sha256sum database.dump files.tar.gz config.tar.gz > SHA256SUMS )
chmod 600 "${DEST}"/*
[[ $QUIET == 1 ]] || ok "files + config archived"

# ---- retention (only our own timestamp directories) -----------------------
mapfile -t OLD < <(find "${OUT}" -maxdepth 1 -mindepth 1 -type d -name '20*T*Z' -printf '%f\n' \
                   | sort -r | tail -n +$((KEEP + 1)))
for d in "${OLD[@]:-}"; do
  [[ -n "${d}" ]] || continue
  rm -rf -- "${OUT:?}/${d}"
  [[ $QUIET == 1 ]] || log "pruned old backup ${d}"
done

if [[ $QUIET != 1 ]]; then
  SIZE=$(du -sh "${DEST}" | awk '{print $1}')
  ok "backup complete: ${DEST} (${SIZE})"
  printf '  restore with: sudo bash installer/restore.sh --from %s\n' "${DEST}"
fi
