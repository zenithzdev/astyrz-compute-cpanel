#!/usr/bin/env bash
# Build and publish the Astyrz control plane behind /next on the panel VM.
# Requires SSH access to the panel host (set ASTYRZ_HOST if it is not the default).
set -euo pipefail

HOST="${ASTYRZ_HOST:?set ASTYRZ_HOST, e.g. root@panel.example.com}"
REMOTE_DIR="/var/www/convoy/public/next"
TARBALL="/tmp/astyrz-next.tgz"

cd "$(dirname "$0")/.."
npm run build

tar czf "$TARBALL" -C dist .
scp "$TARBALL" "$HOST:/tmp/astyrz-next.tgz"
ssh "$HOST" "set -e
  rm -rf '$REMOTE_DIR'
  mkdir -p '$REMOTE_DIR'
  tar xzf /tmp/astyrz-next.tgz -C '$REMOTE_DIR'
  chown -R 1001:1001 '$REMOTE_DIR'
"
echo "Deployed to https://cpanel.astyrz.com/next/"
