#!/usr/bin/env bash
# Shared helpers for the ASTYRZ installer suite.
# Sourced by install.sh / upgrade.sh / backup.sh / restore.sh / uninstall.sh / configure.sh.
#
# Safety model:
#   * Every path this suite writes is derived from APP_ROOT / CONFIG_DIR / DATA_DIR below.
#   * Nothing outside those paths is modified except the systemd unit, the nginx site and the
#     PostgreSQL database this installer itself created (tracked in install.state).
#   * An existing installation that was not created by this installer is never touched: the
#     scripts abort instead.

set -euo pipefail

# Cron, CI and some remote-exec agents run without HOME; rustup and npm both need one.
export HOME="${HOME:-/root}"

# ---------------------------------------------------------------- identity

APP_NAME="astyrz-panel"
APP_USER="${APP_USER:-astyrz}"
APP_GROUP="${APP_GROUP:-astyrz}"
APP_ROOT="${APP_ROOT:-/opt/astyrz}"
CONFIG_DIR="${CONFIG_DIR:-/etc/astyrz}"
DATA_DIR="${DATA_DIR:-/var/lib/astyrz}"
LOG_DIR="${LOG_DIR:-/var/log/astyrz}"
BACKUP_DIR="${BACKUP_DIR:-/var/backups/astyrz}"
STATE_FILE="${CONFIG_DIR}/install.state"
ENV_FILE="${CONFIG_DIR}/panel.env"
KEY_FILE="${CONFIG_DIR}/panel.key"
SERVICE_FILE="/etc/systemd/system/${APP_NAME}.service"
NGINX_SITE="/etc/nginx/sites-available/${APP_NAME}"
NGINX_LINK="/etc/nginx/sites-enabled/${APP_NAME}"
BIN_DIR="${APP_ROOT}/bin"
BIN_PATH="${BIN_DIR}/astyrzd-api"
WEB_DIR="${APP_ROOT}/web"
# This file lives in <repo>/installer/lib, so the repository root is two levels up.
INSTALLER_LIB_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
INSTALLER_DIR="$(dirname "${INSTALLER_LIB_DIR}")"
SOURCE_DIR="${SOURCE_DIR:-$(dirname "${INSTALLER_DIR}")}"

DEFAULT_PORT=8090
DEFAULT_DB_NAME=astyrz
DEFAULT_DB_USER=astyrz

# ---------------------------------------------------------------- output

if [[ -t 1 ]]; then
  C_RESET=$'\033[0m'; C_DIM=$'\033[2m'; C_RED=$'\033[31m'
  C_GREEN=$'\033[32m'; C_YELLOW=$'\033[33m'; C_BLUE=$'\033[36m'
else
  C_RESET=""; C_DIM=""; C_RED=""; C_GREEN=""; C_YELLOW=""; C_BLUE=""
fi

log()  { printf '%s\n' "${C_DIM}[$(date +%H:%M:%S)]${C_RESET} $*"; }
step() { printf '\n%s==>%s %s\n' "${C_BLUE}" "${C_RESET}" "$*"; }
ok()   { printf '%s  ok%s  %s\n' "${C_GREEN}" "${C_RESET}" "$*"; }
warn() { printf '%s warn%s %s\n' "${C_YELLOW}" "${C_RESET}" "$*" >&2; }
die()  { printf '%s fail%s %s\n' "${C_RED}" "${C_RESET}" "$*" >&2; exit 1; }

confirm() {
  # confirm "question" -> 0 when the operator types y/yes
  local q="${1:-Continue?}"
  if [[ "${ASSUME_YES:-0}" == "1" ]]; then return 0; fi
  local a
  read -r -p "$q [y/N] " a || true
  [[ "${a,,}" == "y" || "${a,,}" == "yes" ]]
}

# ---------------------------------------------------------------- guards

require_root() {
  [[ ${EUID} -eq 0 ]] || die "run as root (sudo bash $0 ...)"
}

# True when this machine already has an ASTYRZ install created by this installer.
# A symlink is never accepted for the state file: state_set() writes it as root.
owns_install() { [[ -f "${STATE_FILE}" && ! -L "${STATE_FILE}" ]]; }

# Existing symlink components are rejected before any installer-managed path is written. This
# prevents an apparently normal directory such as /var/lib/astyrz from redirecting writes into an
# unrelated tree.
guard_managed_path() {
  local path="${1:-}" parent
  [[ -n "${path}" ]] || die "managed path is empty"
  [[ "${path}" == /* ]] || die "managed paths must be absolute"
  path="${path%/}"; [[ -n "${path}" ]] || path="/"
  while :; do
    [[ ! -L "${path}" ]] ||
      die "${path} is a symlink — refusing to modify a redirected installation"
    [[ "${path}" == "/" ]] && break
    parent="${path%/*}"; [[ -n "${parent}" ]] || parent="/"
    path="${parent}"
  done
}

guard_managed_file() {
  local path="${1:-}"
  [[ -n "${path}" ]] || die "managed file path is empty"
  guard_managed_path "${path}"
  if [[ -e "${path}" ]] && [[ "$(stat -c '%h' -- "${path}")" != "1" ]]; then
    die "${path} has multiple hard links — refusing to overwrite a redirected file"
  fi
}

guard_managed_paths() {
  guard_managed_path "${APP_ROOT}"
  guard_managed_path "${BIN_DIR}"
  guard_managed_path "${WEB_DIR}"
  guard_managed_path "${CONFIG_DIR}"
  guard_managed_path "${DATA_DIR}"
  guard_managed_path "${DATA_DIR}/uploads"
  guard_managed_path "${LOG_DIR}"
  guard_managed_path "${BACKUP_DIR}"
}

guard_managed_files() {
  guard_managed_file "${STATE_FILE}"
  guard_managed_file "${ENV_FILE}"
  guard_managed_file "${KEY_FILE}"
  guard_managed_file "${CONFIG_DIR}/db.pass"
  guard_managed_file "${CONFIG_DIR}/instance-id"
  guard_managed_file "${CONFIG_DIR}/admin.initial"
  guard_managed_file "${BIN_PATH}"
}

# Refuse to run on a machine with an ASTYRZ installation we did not create.
guard_foreign_install() {
  guard_managed_paths
  guard_managed_files
  if [[ -e "${CONFIG_DIR}" ]] && ! owns_install; then
    die "found ${CONFIG_DIR} without install.state — this is an existing installation this
     installer did not create. Refusing to modify it. If you are sure this host is disposable,
     move ${CONFIG_DIR} away yourself and re-run."
  fi
  if owns_install; then
    local install_root
    install_root="$(state_get INSTALL_ROOT)"
    if [[ "${install_root}" != "${APP_ROOT}" ]]; then
      die "install.state belongs to ${install_root:-an unknown root}, not ${APP_ROOT}; refusing to continue"
    fi
  fi
}

# Guard for data-affecting operations: the target must be ours.
require_owned_install() {
  guard_managed_paths
  guard_managed_files
  owns_install || die "no installation created by this installer at ${CONFIG_DIR}; nothing to do"
}

state_get() {
  local key="${1:-}" line
  [[ "${key}" =~ ^[A-Z][A-Z0-9_]*$ ]] || return 1
  [[ -f "${STATE_FILE}" && ! -L "${STATE_FILE}" ]] || return 0
  while IFS= read -r line || [[ -n "${line}" ]]; do
    case "${line}" in
      "${key}"=*) printf '%s' "${line#*=}"; return 0 ;;
    esac
  done < "${STATE_FILE}"
}

state_set() {
  local key="$1" value="$2"
  [[ "${key}" =~ ^[A-Z][A-Z0-9_]*$ ]] || die "invalid installer state key"
  [[ "${value}" != *$'\n'* && "${value}" != *$'\r'* ]] ||
    die "installer state values cannot contain newlines"
  # 0750 root:astyrz — the service user must be able to traverse the directory to read its
  # key and env file; the files themselves stay 0600/0640.
  install -d -m 0750 -o root -g "${APP_GROUP}" "${CONFIG_DIR}"
  touch "${STATE_FILE}"; chmod 0600 "${STATE_FILE}"
  local tmp found=0 line
  tmp="$(mktemp "${STATE_FILE}.tmp.XXXXXX")"
  chmod 0600 "${tmp}"
  while IFS= read -r line || [[ -n "${line}" ]]; do
    case "${line}" in
      "${key}"=*)
        printf '%s=%s\n' "${key}" "${value}" >> "${tmp}"
        found=1
        ;;
      *) printf '%s\n' "${line}" >> "${tmp}" ;;
    esac
  done < "${STATE_FILE}"
  if (( ! found )); then printf '%s=%s\n' "${key}" "${value}" >> "${tmp}"; fi
  mv -f -- "${tmp}" "${STATE_FILE}"
  chmod 0600 "${STATE_FILE}"
}

# ---------------------------------------------------------------- platform

detect_os() {
  [[ -r /etc/os-release ]] || die "cannot read /etc/os-release; unsupported system"
  # shellcheck disable=SC1091
  . /etc/os-release
  OS_ID="${ID:-unknown}"
  OS_VERSION="${VERSION_ID:-0}"
  OS_CODENAME="${VERSION_CODENAME:-}"
  ARCH="$(uname -m)"
  case "${OS_ID}:${OS_VERSION}" in
    ubuntu:22.04|ubuntu:24.04|debian:12|debian:13) : ;;
    *)
      warn "untested platform ${OS_ID} ${OS_VERSION}; supported: Ubuntu 22.04/24.04, Debian 12/13"
      ;;
  esac
  case "${ARCH}" in
    x86_64|aarch64) : ;;
    *) die "unsupported architecture ${ARCH} (x86_64 and aarch64 are supported)" ;;
  esac
}

have() { command -v "$1" >/dev/null 2>&1; }

# Cloud images run unattended-upgrades/cloud-init on first boot, and both hold the dpkg lock.
# Wait for it instead of failing an otherwise valid installation.
wait_apt_lock() {
  local deadline=$((SECONDS + ${1:-300}))
  local locks=(/var/lib/dpkg/lock-frontend /var/lib/dpkg/lock /var/lib/apt/lists/lock)
  while (( SECONDS < deadline )); do
    local busy=0
    for l in "${locks[@]}"; do
      [[ -e "$l" ]] || continue
      command -v fuser >/dev/null 2>&1 && fuser "$l" >/dev/null 2>&1 && busy=1
    done
    (( busy == 0 )) && return 0
    log "waiting for the apt/dpkg lock to be released"
    sleep 5
  done
  return 1
}

apt_install() {
  wait_apt_lock || die "apt/dpkg lock is still held after 5 minutes"
  DEBIAN_FRONTEND=noninteractive apt-get install -y --no-install-recommends "$@" >/dev/null
}

apt_refresh() {
  if [[ "${APT_UPDATED:-0}" != "1" ]]; then
    log "refreshing apt package lists"
    wait_apt_lock || die "apt/dpkg lock is still held after 5 minutes"
    DEBIAN_FRONTEND=noninteractive apt-get update -qq >/dev/null
    APT_UPDATED=1
  fi
}

random_secret() { openssl rand -hex "${1:-32}"; }

validate_pg_identifier() {
  local value="${1:-}" label="${2:-PostgreSQL identifier}"
  [[ "${value}" =~ ^[a-z_][a-z0-9_]{0,62}$ ]] ||
    die "${label} must be lowercase letters, digits and underscores, starting with a letter or underscore"
}

validate_port() {
  local value="${1:-}" label="${2:-port}"
  [[ "${value}" =~ ^[0-9]+$ ]] && (( value >= 1 && value <= 65535 )) ||
    die "${label} must be an integer from 1 to 65535"
}

validate_hostname() {
  local value="${1:-}" label="${2:-hostname}" part
  [[ "${#value}" -le 253 && "${value}" =~ ^[A-Za-z0-9]([A-Za-z0-9.-]*[A-Za-z0-9])?$ ]] ||
    die "${label} must be a valid hostname"
  [[ "${value}" != *..* ]] || die "${label} must not contain empty labels"
  IFS='.' read -r -a parts <<< "${value}"
  for part in "${parts[@]}"; do
    [[ "${#part}" -le 63 && "${part}" =~ ^[A-Za-z0-9]([A-Za-z0-9-]*[A-Za-z0-9])?$ ]] ||
      die "${label} contains an invalid label"
  done
}

validate_email() {
  local value="${1:-}" label="${2:-email}"
  [[ "${#value}" -le 320 && "${value}" =~ ^[^[:space:]@]+@[^[:space:]@]+[.][^[:space:]@]+$ ]] ||
    die "${label} must be a valid email address"
}

validate_public_url() {
  local value="${1:-}" host port
  [[ "${value}" =~ ^https?://[A-Za-z0-9.-]+(:[0-9]+)?$ ]] ||
    die "public URL must be an http(s) origin without a path or query string"
  host="${value#*://}"
  if [[ "${host}" == *:* ]]; then
    port="${host##*:}"
    host="${host%:*}"
    validate_port "${port}" "public URL port"
  fi
  validate_hostname "${host}" "public URL host"
}

# URL-encode a value for use inside a postgres:// URL.
urlencode() {
  local s="$1" out="" c i
  for (( i=0; i<${#s}; i++ )); do
    c="${s:i:1}"
    case "$c" in
      [a-zA-Z0-9.~_-]) out+="$c" ;;
      *) out+=$(printf '%%%02X' "'$c") ;;
    esac
  done
  printf '%s' "$out"
}

instance_id() {
  if [[ -f "${CONFIG_DIR}/instance-id" ]]; then cat "${CONFIG_DIR}/instance-id"; else
    openssl rand -hex 8
  fi
}

# ---------------------------------------------------------------- postgres

psql_root() { sudo -u postgres psql -v ON_ERROR_STOP=1 -tAqc "$1"; }

db_exists() {
  validate_pg_identifier "${1}" "database name"
  [[ "$(psql_root "select count(*) from pg_database where datname = '${1}'")" == "1" ]]
}

role_exists() {
  validate_pg_identifier "${1}" "database role"
  [[ "$(psql_root "select count(*) from pg_roles where rolname = '${1}'")" == "1" ]]
}

wait_for_ready() {
  local url="${1}" deadline=$((SECONDS + ${2:-90}))
  while (( SECONDS < deadline )); do
    if curl -fsS -m 3 "${url}/api/v1/ready" >/dev/null 2>&1; then return 0; fi
    sleep 2
  done
  return 1
}

# Stage a backup archive in a fresh private directory after validating every member. The caller
# must remove the returned directory. Extraction never happens directly in a live application
# directory, and links/devices are rejected before staged content is copied anywhere.
safe_archive_stage() {
  local archive="${1:-}" expected_root="${2:-}" allow_empty="${3:-0}"
  local list stage member bad
  [[ -f "${archive}" && ! -L "${archive}" ]] || return 1
  list="$(mktemp "${TMPDIR:-/tmp}/astyrz-archive-list.XXXXXX")" || return 1
  if ! tar --list --file="${archive}" --gzip > "${list}" 2>/dev/null; then
    rm -f -- "${list}"
    return 1
  fi
  stage="$(mktemp -d "${TMPDIR:-/tmp}/astyrz-archive.XXXXXX")" || {
    rm -f -- "${list}"
    return 1
  }
  while IFS= read -r member || [[ -n "${member}" ]]; do
    [[ -n "${member}" ]] || continue
    [[ "${member}" != /* && "${member}" != *$'\n'* ]] || {
      rm -rf -- "${stage}"; rm -f -- "${list}"; return 1;
    }
    case "${member}" in
      ../*|*/../*|*/..|..|*//*|./*|*/./*) rm -rf -- "${stage}"; rm -f -- "${list}"; return 1 ;;
    esac
    if [[ -n "${expected_root}" ]]; then
      [[ "${member}" == "${expected_root}" || "${member}" == "${expected_root}/"* ]] || {
        rm -rf -- "${stage}"; rm -f -- "${list}"; return 1;
      }
    else
      case "${member}" in
        panel.env|panel.key|install.state) ;;
        *) rm -rf -- "${stage}"; rm -f -- "${list}"; return 1 ;;
      esac
    fi
  done < "${list}"
  if ! tar --extract --file="${archive}" --directory="${stage}" \
      --no-same-owner --no-same-permissions --no-overwrite-dir 2>/dev/null; then
    rm -rf -- "${stage}"; rm -f -- "${list}"; return 1
  fi
  bad="$(find "${stage}" -xdev \( ! -type f ! -type d \) -print -quit)"
  if [[ -n "${bad}" ]]; then
    rm -rf -- "${stage}"; rm -f -- "${list}"; return 1
  fi
  bad="$(find "${stage}" -xdev -type f -links +1 -print -quit)"
  if [[ -n "${bad}" ]]; then
    rm -rf -- "${stage}"; rm -f -- "${list}"; return 1
  fi
  if [[ -n "${expected_root}" && ! -d "${stage}/${expected_root}" && "${allow_empty}" != "1" ]]; then
    rm -rf -- "${stage}"; rm -f -- "${list}"; return 1
  fi
  rm -f -- "${list}"
  printf '%s' "${stage}"
}
