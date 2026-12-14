# Changelog

All notable changes are recorded here. The project follows [Semantic Versioning](https://semver.org/).

## [Unreleased]

### Added

* **Universal installer** for Ubuntu 22.04/24.04 and Debian 12/13: `installer/install.sh`,
  `requirements.sh`, `configure.sh`, `upgrade.sh`, `backup.sh`, `restore.sh`, `uninstall.sh`.
  Idempotent, creates an independent installation, never touches an existing one it did not make.
* `astyrzd-api create-admin <email>` CLI mode so a fresh installation gets its first
  administrator without manual SQL (password via `ASTYRZ_ADMIN_PASSWORD`).
* Global per-address rate limiting middleware with Redis counters and an in-process fallback;
  stricter budget for `/api/v1/auth/*`; `ASTYRZ_RATE_LIMIT_PER_MIN` and
  `ASTYRZ_RATE_LIMIT_AUTH_PER_MIN`.
* Repository packaging: `.gitignore`, `.gitattributes`, `.env.example`, `SECURITY.md`,
  `CONTRIBUTING.md`, `CHANGELOG.md`, install-focused `README.md`.

### Changed

* Every action dialog (power, reinstall, delete confirmations) closes immediately when the
  request is accepted; results arrive through toasts, live state and the floating progress bar.
* Rate limiting is applied to all `/api/v1` routes except `/health` and `/ready`.

### Fixed

* Reinstall confirmation dialog stayed open after the operation was queued.

## [0.9.0]

* Multi-OS reinstall engine (Linux, Windows, BSD) with per-image health and resumable steps.
* NUMA/memory-hotplug normalisation to stop Proxmox start failures on large guests.
* Per-VM IP allowlisting (nftables in guest, managed fail2ban sidecar on the node).
* Customer privacy: node-level metrics filtered from the customer dashboard and WebSocket.
* Dark theme by default with a light option; CSS-variable token system.
* Mobile dialogs via portals, bottom sheets below `sm`, safe-area aware footers.
* Live state polling (4–8 s) with optimistic badges.
