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
owns_install() { [[ -f "${STATE_FILE}" ]]; }

# Refuse to run on a machine with an ASTYRZ installation we did not create.
guard_foreign_install() {
  if [[ -e "${CONFIG_DIR}" ]] && ! owns_install; then
    die "found ${CONFIG_DIR} without install.state — this is an existing installation this
     installer did not create. Refusing to modify it. If you are sure this host is disposable,
     move ${CONFIG_DIR} away yourself and re-run."
  fi
  if owns_install; then
    # shellcheck disable=SC1090
    . "${STATE_FILE}"
    if [[ "${INSTALL_ROOT:-}" != "${APP_ROOT}" ]]; then
      die "install.state belongs to ${INSTALL_ROOT}, not ${APP_ROOT}; refusing to continue"
    fi
  fi
}

# Guard for data-affecting operations: the target must be ours.
require_owned_install() {
  owns_install || die "no installation created by this installer at ${CONFIG_DIR}; nothing to do"
  # shellcheck disable=SC1090
  . "${STATE_FILE}"
}

state_get() {
  [[ -f "${STATE_FILE}" ]] || { echo ""; return; }
  # shellcheck disable=SC1090
  ( . "${STATE_FILE}"; printf '%s' "${!1:-}" )
}

state_set() {
  local key="$1" value="$2"
  # 0750 root:astyrz — the service user must be able to traverse the directory to read its
  # key and env file; the files themselves stay 0600/0640.
  install -d -m 0750 -o root -g "${APP_GROUP}" "${CONFIG_DIR}"
  touch "${STATE_FILE}"; chmod 0600 "${STATE_FILE}"
  if grep -qE "^${key}=" "${STATE_FILE}" 2>/dev/null; then
    local tmp; tmp="$(mktemp)"
    sed "s|^${key}=.*|${key}=${value}|" "${STATE_FILE}" > "${tmp}"
    cat "${tmp}" > "${STATE_FILE}"; rm -f "${tmp}"
  else
    printf '%s=%s\n' "${key}" "${value}" >> "${STATE_FILE}"
  fi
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
  [[ "$(psql_root "select count(*) from pg_database where datname = '${1}'")" == "1" ]]
}

role_exists() {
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
