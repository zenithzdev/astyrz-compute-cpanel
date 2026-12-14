#!/usr/bin/env bash
# Requirements check. Read-only: this script changes nothing.
#
#   sudo bash installer/requirements.sh            # human readable
#   sudo bash installer/requirements.sh --json     # machine readable, for install.sh
#
# Exit codes: 0 all required checks pass, 1 a required check failed.

set -euo pipefail
HERE="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
# shellcheck source=lib/common.sh
. "${HERE}/lib/common.sh"

JSON=0
[[ "${1:-}" == "--json" ]] && JSON=1

FAILED=0
declare -a RESULTS=()

# name|required|status|detail
add() { RESULTS+=("$1|$2|$3|$4"); [[ "$2" == "required" && "$3" != "ok" ]] && FAILED=1; return 0; }

round_up() { printf '%s' "$1"; }

detect_os

# ---- OS -------------------------------------------------------------------
case "${OS_ID}:${OS_VERSION}" in
  ubuntu:22.04|ubuntu:24.04|debian:12|debian:13) add os required ok "${OS_ID} ${OS_VERSION}" ;;
  *) add os required fail "${OS_ID} ${OS_VERSION} (supported: Ubuntu 22.04/24.04, Debian 12/13)" ;;
esac

# ---- architecture ---------------------------------------------------------
case "${ARCH}" in
  x86_64|aarch64) add arch required ok "${ARCH}" ;;
  *) add arch required fail "${ARCH} (need x86_64 or aarch64)" ;;
esac

# ---- systemd --------------------------------------------------------------
if [[ -d /run/systemd/system ]]; then add systemd required ok "present"; else
  add systemd required fail "systemd is required"; fi

# ---- memory ---------------------------------------------------------------
MEM_MB=$(awk '/MemTotal/ {printf "%d", $2/1024}' /proc/meminfo)
if (( MEM_MB >= 4096 )); then add memory required ok "${MEM_MB} MiB"
elif (( MEM_MB >= 2048 )); then add memory warn warn "${MEM_MB} MiB — builds may exhaust memory; 4096 MiB recommended"
else add memory required fail "${MEM_MB} MiB (need at least 2048)"; fi

# ---- CPU ------------------------------------------------------------------
CORES=$(nproc)
if (( CORES >= 2 )); then add cpu required ok "${CORES} vCPU"; else
  add cpu warn warn "${CORES} vCPU — build will be slow"; fi

# ---- disk -----------------------------------------------------------------
AVAIL_MB=$(df -Pm /opt 2>/dev/null | awk 'NR==2 {print $4}' || echo 0)
if (( AVAIL_MB >= 6144 )); then add disk required ok "${AVAIL_MB} MiB free on /opt"
elif (( AVAIL_MB >= 3584 )); then add disk warn warn "${AVAIL_MB} MiB free on /opt — 6144 MiB recommended for a source build"
else add disk required fail "${AVAIL_MB} MiB free on /opt (need at least 3584)"; fi

# ---- privileged ports -----------------------------------------------------
port_busy() { ss -H -ltn "sport = :$1" 2>/dev/null | grep -q .; }
for p in 80 443; do
  if port_busy "$p"; then
    if systemctl is-active --quiet nginx 2>/dev/null; then
      add "port${p}" optional ok "in use by nginx (expected)"
    else
      add "port${p}" optional warn "in use by another service — choose a different port or stop it"
    fi
  else
    add "port${p}" optional ok "free"
  fi
done

if port_busy "${DEFAULT_PORT}"; then
  if owns_install && systemctl is-active --quiet "${APP_NAME}" 2>/dev/null; then
    add "port${DEFAULT_PORT}" required ok "held by this installation (re-run)"
  else
    add "port${DEFAULT_PORT}" required fail "in use — the panel binds ${DEFAULT_PORT} on loopback"
  fi
else add "port${DEFAULT_PORT}" required ok "free"; fi

# ---- conflicting panels ---------------------------------------------------
for svc in apache2 caddy; do
  if systemctl is-active --quiet "$svc" 2>/dev/null; then
    add "conflict-${svc}" optional warn "${svc} is running and will contend for ports 80/443"
  fi
done
if systemctl list-unit-files | grep -q '^astyrz-panel\.service'; then
  if owns_install; then add existing-panel optional ok "our installation — re-running install is safe"
  else add existing-panel optional warn "astyrz-panel.service exists and was not created by this installer"; fi
fi

# ---- postgres -------------------------------------------------------------
if have psql && pg_isready -q 2>/dev/null; then
  PGVER=$(psql --version | awk '{print $3}')
  add postgresql optional ok "${PGVER} running"
elif have psql; then
  add postgresql optional warn "client present, server not ready — install.sh will configure it"
else
  add postgresql optional warn "not installed — install.sh will install and initialise PostgreSQL"
fi

# ---- toolchain ------------------------------------------------------------
have curl || add curl optional warn "missing (installer adds it)"
have openssl || add openssl required fail "openssl is required to generate secrets"
CARGO_BIN="$(command -v cargo || true)"
[[ -z "${CARGO_BIN}" && -x "${HOME:-/root}/.cargo/bin/cargo" ]] && CARGO_BIN="${HOME:-/root}/.cargo/bin/cargo"
if [[ -n "${CARGO_BIN}" ]]; then add rust optional ok "$("${CARGO_BIN}" -V)"; else
  add rust optional warn "missing — installer installs via rustup"; fi
if have node; then
  NODE_MAJOR=$(node -v | sed 's/^v\([0-9]*\).*/\1/')
  if (( NODE_MAJOR >= 20 )); then add node optional ok "v${NODE_MAJOR}"; else add node optional warn "v${NODE_MAJOR} — installer upgrades to 20"; fi
else add node optional warn "missing — installer installs Node 20"; fi

# ---- network --------------------------------------------------------------
if curl -fsS -m 8 -o /dev/null https://crates.io/ 2>/dev/null; then add network optional ok "crates.io reachable"
else add network optional warn "crates.io not reachable — a source build needs outbound HTTPS"; fi

# ---- output ---------------------------------------------------------------
if (( JSON )); then
  printf '{'
  printf '"os":"%s","version":"%s","arch":"%s","memory_mb":%s,"cores":%s,"disk_free_mb":%s,' \
    "${OS_ID}" "${OS_VERSION}" "${ARCH}" "${MEM_MB}" "${CORES}" "${AVAIL_MB}"
  printf '"ok":%s,"checks":[' "$([[ $FAILED -eq 0 ]] && echo true || echo false)"
  first=1
  for r in "${RESULTS[@]}"; do
    IFS='|' read -r n req st det <<<"$r"
    (( first )) || printf ','
    first=0
    printf '{"name":"%s","required":"%s","status":"%s","detail":"%s"}' "$n" "$req" "$st" "${det//\"/\'}"
  done
  printf ']}\n'
else
  printf '\n%-16s %-9s %-6s %s\n' "CHECK" "REQUIRED" "STATUS" "DETAIL"
  for r in "${RESULTS[@]}"; do
    IFS='|' read -r n req st det <<<"$r"
    case "$st" in
      ok)   mark="${C_GREEN}ok${C_RESET}" ;;
      warn) mark="${C_YELLOW}warn${C_RESET}" ;;
      *)    mark="${C_RED}fail${C_RESET}" ;;
    esac
    printf '%-16s %-9s %-6b %s\n' "$n" "$req" "$mark" "$det"
  done
  printf '\n'
fi

exit "$FAILED"
