#!/usr/bin/env bash
# ASTYRZ Compute — public bootstrap installer.
#
# One command from a clean Ubuntu/Debian host:
#   curl -fsSL https://raw.githubusercontent.com/zenithzdev/astyrz-compute-cpanel/main/install.sh \
#     | sudo bash -s -- --domain panel.example.com --email you@example.com
#
# This small bootstrap only obtains the signed-by-GitHub source tree. The full installer lives in
# installer/install.sh so it can be inspected, tested and re-run locally.

set -euo pipefail

REPO_URL="${ASTYRZ_REPO_URL:-https://github.com/zenithzdev/astyrz-compute-cpanel.git}"
REF="${ASTYRZ_INSTALL_REF:-main}"
SOURCE_DIR="${ASTYRZ_SOURCE_DIR:-/opt/astyrz-source}"
declare -a INSTALL_ARGS=()

die() {
  printf 'astyrz installer: %s\n' "$*" >&2
  exit 1
}

usage() {
  sed -n '2,12p' "$0"
  cat <<'EOF'

Bootstrap options:
  --ref <branch-or-tag>  source revision (default: main)
  --source-dir <path>   checkout directory (default: /opt/astyrz-source)
  --help                show this help

All other arguments are passed to installer/install.sh.
EOF
}

while [[ $# -gt 0 ]]; do
  case "$1" in
    --ref)
      REF="${2:-}"
      [[ -n "${REF}" ]] || die "--ref needs a branch or tag"
      shift 2
      ;;
    --source-dir)
      SOURCE_DIR="${2:-}"
      [[ -n "${SOURCE_DIR}" ]] || die "--source-dir needs a path"
      shift 2
      ;;
    -h|--help)
      usage
      exit 0
      ;;
    *)
      INSTALL_ARGS+=("$1")
      shift
      ;;
  esac
done

[[ "${EUID}" -eq 0 ]] || die "run with sudo"
[[ "${REF}" =~ ^[A-Za-z0-9][A-Za-z0-9._/-]*$ ]] ||
  die "invalid source revision"
[[ "${SOURCE_DIR}" == /* && "${SOURCE_DIR}" != */ ]] ||
  die "source directory must be an absolute path"
[[ ! -L "${SOURCE_DIR}" ]] || die "source directory must not be a symlink"

if ! command -v git >/dev/null 2>&1; then
  command -v apt-get >/dev/null 2>&1 ||
    die "git is missing and this host has no apt-get; install git and retry"
  export DEBIAN_FRONTEND=noninteractive
  apt-get update
  apt-get install -y --no-install-recommends ca-certificates git
fi

if [[ -e "${SOURCE_DIR}" && ! -d "${SOURCE_DIR}/.git" ]]; then
  die "${SOURCE_DIR} exists and is not an ASTYRZ source checkout"
fi

if [[ -d "${SOURCE_DIR}/.git" ]]; then
  [[ -z "$(git -C "${SOURCE_DIR}" status --porcelain)" ]] ||
    die "${SOURCE_DIR} has local changes; use a different --source-dir"
  origin="$(git -C "${SOURCE_DIR}" config --get remote.origin.url || true)"
  case "${origin}" in
    "${REPO_URL}"|"${REPO_URL%.git}"|git@github.com:zenithzdev/astyrz-compute-cpanel.git)
      ;;
    *)
      die "${SOURCE_DIR} is not the configured ASTYRZ repository"
      ;;
  esac
  git -C "${SOURCE_DIR}" fetch --depth 1 origin "${REF}"
  git -C "${SOURCE_DIR}" checkout --detach FETCH_HEAD
else
  install -d -m 0755 "$(dirname -- "${SOURCE_DIR}")"
  git clone --depth 1 --branch "${REF}" --single-branch "${REPO_URL}" "${SOURCE_DIR}"
fi

[[ -f "${SOURCE_DIR}/installer/install.sh" ]] ||
  die "downloaded source does not contain installer/install.sh"

exec env SOURCE_DIR="${SOURCE_DIR}" bash "${SOURCE_DIR}/installer/install.sh" "${INSTALL_ARGS[@]}"
