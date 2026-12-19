#!/usr/bin/env bash
# Writes the panel environment file, the systemd unit and the nginx site, then reloads what it
# changed. Safe to re-run: every file is rewritten from the arguments and install.state.
#
#   sudo bash installer/configure.sh --domain panel.example.com --email ops@example.com
#   sudo bash installer/configure.sh --domain panel.example.com --no-nginx
#
# Options:
#   --domain <name>     public hostname (default: value from install.state)
#   --port <n>          loopback port for the API (default 8090)
#   --email <address>   request a Let's Encrypt certificate via certbot
#   --no-nginx          do not manage nginx (e.g. TLS terminated elsewhere)
#   --no-tls            keep plain HTTP even if an email is given
#   --restart           restart the panel after writing the environment
#   --show              print the resolved configuration and exit

set -euo pipefail
HERE="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
# shellcheck source=lib/common.sh
. "${HERE}/lib/common.sh"

require_root
guard_foreign_install
require_owned_install
detect_os

DOMAIN="$(state_get DOMAIN)"
PORT="$(state_get PORT)"; PORT="${PORT:-$DEFAULT_PORT}"
EMAIL=""
WANT_NGINX=1
WANT_TLS=1
DO_RESTART=0
SHOW=0

while [[ $# -gt 0 ]]; do
  case "$1" in
    --domain) DOMAIN="$2"; shift 2 ;;
    --port) PORT="$2"; shift 2 ;;
    --email) EMAIL="$2"; shift 2 ;;
    --no-nginx) WANT_NGINX=0; shift ;;
    --no-tls) WANT_TLS=0; shift ;;
    --restart) DO_RESTART=1; shift ;;
    --show) SHOW=1; shift ;;
    -h|--help) sed -n '2,20p' "$0"; exit 0 ;;
    *) die "unknown option $1" ;;
  esac
done

[[ -n "${DOMAIN}" ]] || die "--domain is required (or set DOMAIN in install.state)"
DB_NAME="$(state_get DB_NAME)"; DB_NAME="${DB_NAME:-$DEFAULT_DB_NAME}"
DB_USER="$(state_get DB_USER)"; DB_USER="${DB_USER:-$DEFAULT_DB_USER}"
[[ -f "${CONFIG_DIR}/db.pass" ]] || die "missing ${CONFIG_DIR}/db.pass (database password)"
DB_PASS="$(cat "${CONFIG_DIR}/db.pass")"
validate_hostname "${DOMAIN}" "domain"
validate_port "${PORT}" "API port"
validate_pg_identifier "${DB_NAME}" "database name"
validate_pg_identifier "${DB_USER}" "database role"
[[ "${DB_PASS}" =~ ^[A-Fa-f0-9]{32,128}$ ]] ||
  die "${CONFIG_DIR}/db.pass is not a valid installer-generated secret"
if [[ -n "${EMAIL}" ]]; then validate_email "${EMAIL}" "certificate email"; fi

if (( WANT_TLS )); then PUBLIC_URL="https://${DOMAIN}"; COOKIE_SECURE=1; else
  PUBLIC_URL="http://${DOMAIN}"; COOKIE_SECURE=0; fi
validate_public_url "${PUBLIC_URL}"

if (( SHOW )); then
  printf 'domain        %s\n' "${DOMAIN}"
  printf 'public url    %s\n' "${PUBLIC_URL}"
  printf 'api port      %s\n' "${PORT}"
  printf 'database      %s (role %s)\n' "${DB_NAME}" "${DB_USER}"
  printf 'config        %s\n' "${ENV_FILE}"
  printf 'nginx         %s\n' "$([[ $WANT_NGINX == 1 ]] && echo managed || echo not managed)"
  printf 'tls           %s\n' "$([[ $COOKIE_SECURE == 1 ]] && echo https || echo http)"
  exit 0
fi

guard_managed_path "${SERVICE_FILE}"
guard_managed_path "${NGINX_SITE}"
guard_managed_path "$(dirname -- "${NGINX_LINK}")"
if [[ -e "${NGINX_LINK}" || -L "${NGINX_LINK}" ]]; then
  [[ -L "${NGINX_LINK}" && "$(readlink -f -- "${NGINX_LINK}")" == "${NGINX_SITE}" ]] ||
    die "${NGINX_LINK} is not the installer-managed site; refusing to replace it"
fi

# ---------------------------------------------------------------- environment file
step "Writing ${ENV_FILE}"
install -d -m 0750 -o root -g "${APP_GROUP}" "${CONFIG_DIR}"
umask 077
write_environment() {
  cat > "${ENV_FILE}" <<EOF
# Managed by installer/configure.sh — regenerated on every configure run.
# Values here are installation secrets: keep the file 0640 root:${APP_GROUP}.
DATABASE_URL=postgres://$(urlencode "${DB_USER}"):$(urlencode "${DB_PASS}")@127.0.0.1:5432/${DB_NAME}
ASTYRZ_BIND=127.0.0.1:${PORT}
ASTYRZ_PUBLIC_URL=${PUBLIC_URL}
ASTYRZ_COOKIE_SECURE=${COOKIE_SECURE}
ASTYRZ_KEY_FILE=${KEY_FILE}
ASTYRZ_STATIC_DIR=${WEB_DIR}
ASTYRZ_BEHIND_PROXY=1
ASTYRZ_SESSION_TTL_HOURS=336
ASTYRZ_ALLOW_REGISTRATION=1
ASTYRZ_TASK_TIMEOUT=1800
ASTYRZ_RATE_LIMIT_PER_MIN=600
ASTYRZ_RATE_LIMIT_AUTH_PER_MIN=30
ASTYRZ_LOG_JSON=1
RUST_LOG=info,astyrz_api=info
EOF
}
write_environment
chown root:"${APP_GROUP}" "${ENV_FILE}"
chmod 0640 "${ENV_FILE}"
ok "environment written (0640 root:${APP_GROUP})"

state_set DOMAIN "${DOMAIN}"
state_set PORT "${PORT}"
state_set PUBLIC_URL "${PUBLIC_URL}"

# ---------------------------------------------------------------- systemd unit
step "Installing ${SERVICE_FILE}"
sed -e "s|@APP_USER@|${APP_USER}|g" \
    -e "s|@APP_GROUP@|${APP_GROUP}|g" \
    -e "s|@ENV_FILE@|${ENV_FILE}|g" \
    -e "s|@BIN@|${BIN_PATH}|g" \
    -e "s|@DATA_DIR@|${DATA_DIR}|g" \
    -e "s|@LOG_DIR@|${LOG_DIR}|g" \
    -e "s|@CONFIG_DIR@|${CONFIG_DIR}|g" \
    "${HERE}/lib/astyrz-panel.service.in" > "${SERVICE_FILE}"
chmod 0644 "${SERVICE_FILE}"
systemctl daemon-reload
systemctl enable --quiet "${APP_NAME}.service"
ok "unit installed and enabled"

# ---------------------------------------------------------------- nginx
if (( WANT_NGINX )); then
  step "Configuring nginx for ${DOMAIN}"
  if ! have nginx; then apt_refresh; apt_install nginx-light; fi
  sed -e "s|@DOMAIN@|${DOMAIN}|g" -e "s|@PORT@|${PORT}|g" \
    "${HERE}/lib/nginx.conf.in" > "${NGINX_SITE}"
  chmod 0644 "${NGINX_SITE}"
  ln -sfn "${NGINX_SITE}" "${NGINX_LINK}"
  # Leave unrelated/default server blocks untouched; nginx selects this exact server_name.
  nginx -t >/dev/null 2>&1 || die "nginx configuration test failed; nothing was reloaded"
  systemctl enable --quiet nginx
  systemctl reload nginx 2>/dev/null || systemctl start nginx
  ok "nginx site enabled and reloaded"

  if (( WANT_TLS )) && [[ -n "${EMAIL}" ]]; then
    step "Requesting a TLS certificate for ${DOMAIN}"
    if ! have certbot; then apt_refresh; apt_install certbot python3-certbot-nginx; fi
    CERTBOT_LOG="$(mktemp "${TMPDIR:-/tmp}/astyrz-certbot.XXXXXX")"
    chmod 0600 "${CERTBOT_LOG}"
    if certbot --nginx -d "${DOMAIN}" --non-interactive --agree-tos -m "${EMAIL}" --redirect \
        >"${CERTBOT_LOG}" 2>&1; then
      rm -f -- "${CERTBOT_LOG}"
      ok "certificate installed; https enabled with redirect"
      state_set TLS 1
    else
      rm -f -- "${CERTBOT_LOG}"
      warn "certbot failed; falling back to http so the session cookie remains usable"
      warn "DNS for ${DOMAIN} must point at this server before a certificate can be issued"
      PUBLIC_URL="http://${DOMAIN}"
      COOKIE_SECURE=0
      write_environment
      chown root:"${APP_GROUP}" "${ENV_FILE}"
      chmod 0640 "${ENV_FILE}"
      state_set PUBLIC_URL "${PUBLIC_URL}"
      state_set TLS 0
    fi
  else
    state_set TLS 0
  fi
else
  log "nginx not managed (--no-nginx); the API listens on 127.0.0.1:${PORT}"
  state_set TLS 0
fi

if (( DO_RESTART )); then
  step "Restarting ${APP_NAME}"
  systemctl restart "${APP_NAME}.service"
  if wait_for_ready "http://127.0.0.1:${PORT}" 60; then ok "panel is ready"; else
    die "panel did not become ready; check journalctl -u ${APP_NAME} -n 50"; fi
fi

printf '\n'
ok "configuration complete"
printf '  panel     %s\n' "${PUBLIC_URL}"
printf '  config    %s\n' "${ENV_FILE}"
printf '  service   %s\n' "${APP_NAME}.service"
