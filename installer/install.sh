#!/usr/bin/env bash
# ASTYRZ Compute — one-command installer.
#
#   sudo bash installer/install.sh --domain panel.example.com --email ops@example.com
#
# Creates a complete, independent installation: system user, PostgreSQL database, secrets,
# compiled backend, built frontend, systemd unit, nginx site and the first administrator.
#
# Guarantees:
#   * Never connects to, migrates or restores any other database: it creates its own role and
#     database from the names below.
#   * Never deletes anything it did not create. An existing ASTYRZ installation without this
#     installer's state file is left untouched and the script aborts.
#   * Re-running is safe: completed steps are recorded in /etc/astyrz/install.state.
#
# Options:
#   --domain <name>        public hostname (required unless --no-nginx and --public-url)
#   --email <address>      Let's Encrypt account for automatic TLS
#   --admin-email <addr>   first administrator (default admin@<domain>)
#   --admin-password <pw>  else a strong password is generated and stored once
#   --port <n>             loopback API port (default 8090)
#   --db-name <name>       database name (default astyrz)
#   --public-url <url>     override the computed public URL
#   --no-nginx             do not install or configure nginx
#   --skip-build           reuse an existing binary in target/release (advanced)
#   --firewall             open 80/443 in ufw when ufw is active
#   --yes                  assume yes for prompts (unattended runs)
#   -h, --help             this text

set -euo pipefail
HERE="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
# shellcheck source=lib/common.sh
. "${HERE}/lib/common.sh"

DOMAIN=""; EMAIL=""; ADMIN_EMAIL=""; ADMIN_PASSWORD=""
PORT="${DEFAULT_PORT}"; DB_NAME="${DEFAULT_DB_NAME}"; DB_USER="${DEFAULT_DB_USER}"
PUBLIC_URL=""; WANT_NGINX=1; SKIP_BUILD=0; FIREWALL=0

while [[ $# -gt 0 ]]; do
  case "$1" in
    --domain) DOMAIN="${2:-}"; shift 2 ;;
    --email) EMAIL="${2:-}"; shift 2 ;;
    --admin-email) ADMIN_EMAIL="${2:-}"; shift 2 ;;
    --admin-password) ADMIN_PASSWORD="${2:-}"; shift 2 ;;
    --port) PORT="${2:-}"; shift 2 ;;
    --db-name) DB_NAME="${2:-}"; shift 2 ;;
    --public-url) PUBLIC_URL="${2:-}"; shift 2 ;;
    --no-nginx) WANT_NGINX=0; shift ;;
    --skip-build) SKIP_BUILD=1; shift ;;
    --firewall) FIREWALL=1; shift ;;
    --yes|-y) ASSUME_YES=1; export ASSUME_YES; shift ;;
    -h|--help) sed -n '2,32p' "$0"; exit 0 ;;
    *) die "unknown option $1 (see --help)" ;;
  esac
done

[[ -n "${DOMAIN}" ]] || die "--domain is required (e.g. --domain panel.example.com)"
validate_hostname "${DOMAIN}" "domain"
if [[ -n "${EMAIL}" ]]; then validate_email "${EMAIL}" "certificate email"; fi
ADMIN_EMAIL="${ADMIN_EMAIL:-admin@${DOMAIN}}"
validate_email "${ADMIN_EMAIL}" "administrator email"
if [[ -z "${PUBLIC_URL}" ]]; then
  if [[ -n "${EMAIL}" ]]; then PUBLIC_URL="https://${DOMAIN}"; else PUBLIC_URL="http://${DOMAIN}"; fi
fi
validate_public_url "${PUBLIC_URL}"
validate_port "${PORT}" "API port"
validate_pg_identifier "${DB_NAME}" "database name"
validate_pg_identifier "${DB_USER}" "database role"

require_root
detect_os

step "Pre-flight checks"
guard_foreign_install
if owns_install; then
  log "existing installation of this installer found — resuming/upgrading in place"
fi
if ! bash "${HERE}/requirements.sh"; then
  die "required checks failed — fix them and re-run (see the table above)"
fi

# ---------------------------------------------------------------- system user + dirs
step "System user and directories"
if ! id -u "${APP_USER}" >/dev/null 2>&1; then
  useradd --system --home-dir "${APP_ROOT}" --shell /usr/sbin/nologin --user-group "${APP_USER}"
  ok "created system user ${APP_USER}"
else
  ok "user ${APP_USER} already exists"
fi
install -d -m 0755 -o root        -g root        "${APP_ROOT}" "${BIN_DIR}"
install -d -m 0750 -o root        -g "${APP_GROUP}" "${WEB_DIR}"
install -d -m 0750 -o "${APP_USER}" -g "${APP_GROUP}" "${DATA_DIR}" "${DATA_DIR}/uploads"
install -d -m 0750 -o root        -g "${APP_GROUP}" "${CONFIG_DIR}"
install -d -m 0750 -o "${APP_USER}" -g "${APP_GROUP}" "${LOG_DIR}"
install -d -m 0700 -o root        -g root        "${BACKUP_DIR}"
chmod 0750 "${CONFIG_DIR}"
state_set INSTALL_ROOT "${APP_ROOT}"
printf '%s\n' "$(instance_id)" > "${CONFIG_DIR}/instance-id"
state_set INSTANCE_ID "$(cat "${CONFIG_DIR}/instance-id")"

# ---------------------------------------------------------------- packages
step "System packages"
apt_refresh
APT_PACKAGES=(curl ca-certificates openssl gnupg build-essential pkg-config libssl-dev
              postgresql postgresql-contrib jq rsync tar)
MISSING=()
for p in "${APT_PACKAGES[@]}"; do
  dpkg -s "$p" >/dev/null 2>&1 || MISSING+=("$p")
done
if (( ${#MISSING[@]} )); then
  log "installing: ${MISSING[*]}"
  apt_install "${MISSING[@]}"
fi
ok "system packages present"

# ---------------------------------------------------------------- postgres
step "PostgreSQL"
systemctl enable --quiet postgresql 2>/dev/null || true
systemctl start postgresql 2>/dev/null || true
for _ in $(seq 1 30); do pg_isready -q 2>/dev/null && break; sleep 1; done
pg_isready -q || die "PostgreSQL did not start"

if [[ ! -f "${CONFIG_DIR}/db.pass" ]]; then
  ( umask 077; openssl rand -hex 24 > "${CONFIG_DIR}/db.pass" )
  ok "generated database password"
fi
DB_PASS="$(cat "${CONFIG_DIR}/db.pass")"
[[ "${DB_PASS}" =~ ^[A-Fa-f0-9]{32,128}$ ]] ||
  die "${CONFIG_DIR}/db.pass is not a valid installer-generated secret"

if role_exists "${DB_USER}"; then
  psql_root "alter role ${DB_USER} with login password '${DB_PASS}'" >/dev/null
  ok "role ${DB_USER} exists (password synchronised)"
else
  psql_root "create role ${DB_USER} login password '${DB_PASS}'" >/dev/null
  ok "created role ${DB_USER}"
fi
if db_exists "${DB_NAME}"; then
  ok "database ${DB_NAME} exists — migrations will be applied at start"
else
  psql_root "create database ${DB_NAME} owner ${DB_USER}" >/dev/null
  ok "created database ${DB_NAME}"
fi
state_set DB_NAME "${DB_NAME}"
state_set DB_USER "${DB_USER}"

# ---------------------------------------------------------------- toolchains
step "Build toolchain"
if ! have cargo; then
  log "installing Rust via rustup (minimal profile)"
  curl --proto '=https' --tlsv1.2 -sSf https://sh.rustup.rs | sh -s -- -y --profile minimal >/dev/null
  # rustup's env script is not `set -u` clean, so relax it just for the source.
  set +u
  # shellcheck disable=SC1091
  . "${HOME:-/root}/.cargo/env"
  set -u
  export PATH="${HOME}/.cargo/bin:${PATH}"
fi
have cargo || die "cargo is still not on PATH after installing Rust"
ok "cargo $(cargo -V | awk '{print $2}')"

NODE_OK=0
if have node; then
  NODE_MAJOR=$(node -v | sed 's/^v\([0-9]*\).*/\1/')
  (( NODE_MAJOR >= 20 )) && NODE_OK=1
fi
if (( ! NODE_OK )); then
  log "installing Node.js 20 from NodeSource"
  curl -fsSL https://deb.nodesource.com/setup_20.x | bash - >/dev/null
  apt_install nodejs
fi
have npm || die "npm is missing after installing Node.js"
ok "node $(node -v), npm $(npm -v)"

# ---------------------------------------------------------------- build
step "Building the backend"
if (( SKIP_BUILD )) && [[ -x "${SOURCE_DIR}/backend/target/release/astyrzd-api" ]]; then
  ok "reusing existing release binary (--skip-build)"
else
  ( cd "${SOURCE_DIR}/backend" && cargo build --release --locked )
fi
[[ -x "${SOURCE_DIR}/backend/target/release/astyrzd-api" ]] || die "backend binary not produced"
ok "backend built"

step "Building the frontend"
if [[ -f "${SOURCE_DIR}/frontend/package-lock.json" ]]; then
  ( cd "${SOURCE_DIR}/frontend" && npm ci --no-audit --no-fund )
else
  ( cd "${SOURCE_DIR}/frontend" && npm install --no-audit --no-fund )
fi
( cd "${SOURCE_DIR}/frontend" && npm run build )
[[ -f "${SOURCE_DIR}/frontend/dist/index.html" ]] || die "frontend build produced no index.html"
ok "frontend built"

# ---------------------------------------------------------------- deploy files
step "Installing application files"
install -m 0755 -o root -g "${APP_GROUP}" "${SOURCE_DIR}/backend/target/release/astyrzd-api" "${BIN_PATH}"
rsync -a --delete --chown=root:"${APP_GROUP}" --chmod=D0750,F0640 \
  "${SOURCE_DIR}/frontend/dist/" "${WEB_DIR}/"
chmod 0750 "${WEB_DIR}"
ok "binary at ${BIN_PATH}, panel at ${WEB_DIR}"

if [[ ! -f "${KEY_FILE}" ]]; then
  ( umask 077; openssl rand -hex 32 > "${KEY_FILE}" )
  ok "generated session-sealing key"
fi
chown "${APP_USER}:${APP_GROUP}" "${KEY_FILE}"
chmod 0600 "${KEY_FILE}"

# ---------------------------------------------------------------- configure
step "Writing configuration, systemd unit and nginx site"
CONFIGURE_ARGS=(--domain "${DOMAIN}" --port "${PORT}")
if (( WANT_NGINX )); then
  if [[ -n "${EMAIL}" ]]; then CONFIGURE_ARGS+=(--email "${EMAIL}"); else CONFIGURE_ARGS+=(--no-tls); fi
else
  CONFIGURE_ARGS+=(--no-nginx --no-tls)
fi
# configure.sh re-reads state; PORT/DB come from there.
state_set PORT "${PORT}"
bash "${HERE}/configure.sh" "${CONFIGURE_ARGS[@]}"
CONFIGURED_PUBLIC_URL="$(state_get PUBLIC_URL)"
PUBLIC_URL="${CONFIGURED_PUBLIC_URL:-${PUBLIC_URL}}"

# ---------------------------------------------------------------- start + verify
step "Starting ${APP_NAME}"
systemctl reset-failed "${APP_NAME}.service" 2>/dev/null || true
systemctl restart "${APP_NAME}.service"
if ! wait_for_ready "http://127.0.0.1:${PORT}" 90; then
  warn "panel did not answer /ready within 90 s; last log lines:"
  journalctl -u "${APP_NAME}.service" -n 25 --no-pager || true
  die "installation incomplete: service failed to become ready (data is intact; re-run after fixing)"
fi
ok "API healthy, database reachable"

if ! curl -fsS -m 5 "http://127.0.0.1:${PORT}/" | grep -qi '<div id="root"'; then
  die "frontend index was not served as expected — check ${WEB_DIR}"
fi
ok "frontend served"

# ---------------------------------------------------------------- admin account
step "Administrator account"
GENERATED=0
if [[ -z "${ADMIN_PASSWORD}" ]]; then
  ADMIN_PASSWORD="$(openssl rand -base64 18 | tr -d '/+=' | cut -c1-20)"
  GENERATED=1
fi
( set -a; . "${ENV_FILE}"; set +a
  ASTYRZ_ADMIN_PASSWORD="${ADMIN_PASSWORD}" \
  runuser -u "${APP_USER}" -- env DATABASE_URL="${DATABASE_URL}" ASTYRZ_KEY_FILE="${KEY_FILE}" \
    ASTYRZ_ADMIN_PASSWORD="${ADMIN_PASSWORD}" "${BIN_PATH}" create-admin "${ADMIN_EMAIL}" ) \
  | tail -1 | sed 's/^/  /'
ok "administrator ready: ${ADMIN_EMAIL}"

if (( GENERATED )); then
  ( umask 077; printf 'email: %s\npassword: %s\n' "${ADMIN_EMAIL}" "${ADMIN_PASSWORD}" > "${CONFIG_DIR}/admin.initial" )
  chmod 0600 "${CONFIG_DIR}/admin.initial"
fi

# ---------------------------------------------------------------- firewall
if (( FIREWALL )); then
  step "Firewall"
  if have ufw && ufw status 2>/dev/null | grep -q "Status: active"; then
    ufw allow 80/tcp >/dev/null; ufw allow 443/tcp >/dev/null
    ok "ufw: 80/tcp and 443/tcp allowed"
  else
    warn "ufw is not active — open 80/443 in whatever firewall you use"
  fi
fi

# ---------------------------------------------------------------- result
state_set INSTALLED_AT "$(date -u +%Y-%m-%dT%H:%M:%SZ)"
state_set VERSION "$(cd "${SOURCE_DIR}" && git describe --tags --always 2>/dev/null || echo unknown)"
state_set BUILT_BY "install.sh"

printf '\n%s─────────────────────────────────────────────────────────%s\n' "${C_GREEN}" "${C_RESET}"
printf '  ASTYRZ Compute is installed and running\n'
printf '%s─────────────────────────────────────────────────────────%s\n' "${C_GREEN}" "${C_RESET}"
printf '  Panel URL     %s\n' "${PUBLIC_URL}"
printf '  Service       systemctl status %s\n' "${APP_NAME}"
printf '  Config        %s\n' "${ENV_FILE}"
printf '  Data          %s\n' "${DATA_DIR}"
printf '  Backups       %s\n' "${BACKUP_DIR}"
printf '  Admin email   %s\n' "${ADMIN_EMAIL}"
if (( GENERATED )); then
  printf '  Admin pass    stored in %s (delete after first login)\n' "${CONFIG_DIR}/admin.initial"
fi
if (( WANT_NGINX )) && [[ -z "${EMAIL}" ]]; then
  printf '\n  TLS: no --email given, so the panel is on http. Add a certificate with:\n'
  printf '       sudo bash installer/configure.sh --domain %s --email you@example.com --restart\n' "${DOMAIN}"
fi
printf '\n  Next: log in, then run  sudo bash installer/backup.sh  once to prove backups work.\n\n'
