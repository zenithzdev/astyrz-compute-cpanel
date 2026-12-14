#!/usr/bin/env bash
# Roll back the additive deployment: remove /next and restore the previous Caddyfile.
# The legacy panel was never modified by the /next deployment itself.
set -euo pipefail
HOST="${ASTYRZ_HOST:?set ASTYRZ_HOST, e.g. root@panel.example.com}"
ssh "$HOST" 'set -e
  rm -rf /var/www/convoy/public/next
  cd /var/www/convoy/dockerfiles/caddy
  BACKUP=$(ls -1t Caddyfile-production.bak-* 2>/dev/null | head -1)
  if [ -n "$BACKUP" ]; then
    cp "$BACKUP" Caddyfile-production
    docker cp Caddyfile-production convoy-caddy-1:/etc/caddy/Caddyfile
    docker exec convoy-caddy-1 caddy reload --config /etc/caddy/Caddyfile --adapter caddyfile
  fi
'
echo "Rolled back. Legacy panel still serves https://cpanel.astyrz.com/"
