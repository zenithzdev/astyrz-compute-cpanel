# ASTYRZ Compute

A production-oriented, multi-tenant VPS control panel: Rust (axum + tokio + sqlx/PostgreSQL) API,
React/TypeScript panel, Proxmox VE as the hypervisor.

```bash
git clone https://github.com/zenithzdev/astyrz-compute-cpanel.git
cd astyrz-compute-cpanel
sudo bash installer/install.sh --domain panel.example.com --email you@example.com
```

Full step-by-step guide, including Proxmox API token and role setup: **[docs/INSTALL.md](docs/INSTALL.md)**.

The installer creates an independent installation — its own system user, PostgreSQL role and
database, secrets, builds, systemd unit and nginx site — and never touches another ASTYRZ
installation or database.

---

## Overview

Two portals share one backend:

* **Customer portal** — dashboard, servers (power, console, reinstall, networking, snapshots,
  backups, schedules), live metrics limited to their own VM, account security (2FA, API tokens,
  SSH keys, sessions, login history).
* **Administration portal** — nodes and live Proxmox discovery, customers, plans/quotas, IPAM,
  OS images, audit log, announcements.

| Component | Stack |
|---|---|
| API | Rust, axum, tokio, sqlx (PostgreSQL) |
| Panel | React 18, TypeScript, Tailwind, Vite |
| Hypervisor | Proxmox VE 8/9 over `/api2/json` with a scoped API token |
| Database | PostgreSQL 14+ (17 recommended) |
| Front door | nginx + certbot, or any reverse proxy |

## Screenshots

| | |
|---|---|
| ![Dashboard](docs/screenshots/dashboard.png) | ![Servers](docs/screenshots/servers.png) |
| **Dashboard** — fleet at a glance, own resources only | **Servers** — live state per VM |
| ![Server overview](docs/screenshots/server-overview.png) | ![Reinstall](docs/screenshots/server-reinstall.png) |
| **Server overview** — live metrics, quick actions | **Reinstall** — multi-OS image picker |
| ![Admin nodes](docs/screenshots/admin-nodes.png) | ![Admin audit](docs/screenshots/admin-audit.png) |
| **Admin → Nodes** — Proxmox fleet and health | **Admin → Audit** — every privileged action |
| ![Light theme](docs/screenshots/dashboard-light.png) | ![Mobile](docs/screenshots/mobile-dashboard.png) |
| **Light theme** | **Mobile** (390 px) |

More in [`docs/screenshots`](docs/screenshots) (login, power, networking, firewall, snapshots,
backups, storage, admin customers/plans/OS images, account security, mobile pages). All captures
come from a demo database with fictional data.

## Features

* Power operations (start, shutdown, reboot, stop, reset, pause, suspend) with lock detection and
  NUMA/hotplug pre-flight repair.
* noVNC browser console over a short-lived, single-use ticket.
* Live metrics and state through a visibility-aware poller (4–8 s) with optimistic badges.
* **Multi-OS reinstall engine**: Linux (cloud-init), Windows and BSD families, per-image health,
  nine server-side gates, resumable job steps, floating progress UI, rotated credentials.
* Per-VM IP allowlist rendered as nftables sets in the guest plus a managed fail2ban sidecar on
  the node.
* Snapshots, backups, schedules, firewall rules, SSH keys, ISO library.
* Tenant isolation enforced in SQL and re-checked in handlers; customers never see node-level
  CPU/RAM/disk or other tenants' resources.
* TOTP 2FA with replay protection, API tokens with scopes, session management, audit log.
* Dark and light themes, mobile-first layout (works from 320 px up).

## Supported operating systems

| Distribution | Version | Status |
|---|---|---|
| Ubuntu | 22.04 LTS | supported |
| Ubuntu | 24.04 LTS | supported |
| Debian | 12 (bookworm) | supported |
| Debian | 13 (trixie) | supported |

Architectures: `x86_64`, `aarch64`. The panel host does not need to be a Proxmox node, but it
needs HTTPS access to the Proxmox API.

## System requirements

| Resource | Minimum | Recommended |
|---|---|---|
| CPU | 2 vCPU | 4 vCPU |
| RAM | 2 GiB | 4 GiB (source build) |
| Disk on `/opt` | 3.5 GiB | 8 GiB |
| OS | see table above | Ubuntu 24.04 / Debian 12 |
| Network | outbound HTTPS (crates.io, npm, your Proxmox host) | — |

The installer checks all of this (`installer/requirements.sh`) and refuses to start on a machine
that does not meet it.

## Installation

### 1. DNS

Point an `A` (and `AAAA` if you have IPv6) record at the panel host **before** running the
installer if you want a certificate in the same pass:

```
panel.example.com.  A  203.0.113.10
```

### 2. Run the installer

```bash
git clone https://github.com/zenithzdev/astyrz-compute-cpanel.git
cd astyrz-compute-cpanel
sudo bash installer/install.sh --domain panel.example.com --email you@example.com
```

Full step-by-step guide, including Proxmox API token and role setup: **[docs/INSTALL.md](docs/INSTALL.md)**.

Options:

| Flag | Meaning |
|---|---|
| `--domain <name>` | public hostname (required) |
| `--email <addr>` | Let's Encrypt account; issues and installs the certificate |
| `--admin-email <addr>` | first administrator (default `admin@<domain>`) |
| `--admin-password <pw>` | otherwise a strong password is generated once |
| `--port <n>` | loopback API port (default 8090) |
| `--db-name <name>` | database name (default `astyrz`) |
| `--no-nginx` | you terminate TLS elsewhere |
| `--firewall` | open 80/443 in ufw when ufw is active |
| `--yes` | unattended |

What it does, in order: checks the platform → creates the `astyrz` system user and directories →
installs packages (PostgreSQL, build tools) → creates the database role and database with a
generated password → installs Rust/Node when missing → builds backend and frontend → installs
them under `/opt/astyrz` → writes `/etc/astyrz/panel.env`, the systemd unit and the nginx site →
starts and health-checks the service → creates the administrator.

Every step is recorded in `/etc/astyrz/install.state`; re-running resumes instead of repeating.

### 3. First login

```bash
sudo cat /etc/astyrz/admin.initial   # only when the password was generated
```

Open `https://panel.example.com`, sign in, change the password, then delete
`/etc/astyrz/admin.initial`, enable 2FA and add your Proxmox node under **Admin → Nodes**.

### 4. Prove the backups

```bash
sudo bash installer/backup.sh
```

## Domain and SSL

* nginx site: `/etc/nginx/sites-available/astyrz-panel`
* Change domain or add TLS later:

```bash
sudo bash installer/configure.sh --domain panel.example.com --email you@example.com --restart
```

If certbot fails (DNS not pointing here yet) the panel stays on HTTP; the command prints why and
can be re-run safely.

## Database

* Role and database names are chosen by the installer (`--db-name`, role `astyrz`).
* The password is generated into `/etc/astyrz/db.pass` (0600) and referenced only from
  `/etc/astyrz/panel.env` (0640 `root:astyrz`).
* Migrations live in `backend/migrations/` and run automatically at service start; they are
  additive and never drop customer data.
* The installer refuses to run when `/etc/astyrz` exists without its own `install.state`, so it
  cannot migrate, reset or overwrite a database it did not create.

## Firewall

Inbound: `80/tcp` and `443/tcp`. The API listens on `127.0.0.1:8090` only.

```bash
sudo ufw allow 80/tcp
sudo ufw allow 443/tcp
```

Outbound: HTTPS to your Proxmox node(s), Debian/Ubuntu mirrors, crates.io and npm during builds.

## Upgrade

```bash
cd astyrz-compute-cpanel && git pull
sudo bash installer/upgrade.sh
```

The upgrade takes a backup first, rebuilds, deploys, restarts and health-checks. If the new
build does not become ready the previous binary (`astyrzd-api.prev`) is restored automatically.

## Backup and restore

```bash
sudo bash installer/backup.sh                    # /var/backups/astyrz/<timestamp>
sudo bash installer/backup.sh --out /mnt/nas --keep 30
```

An archive contains `database.dump` (pg_dump custom format), `files.tar.gz` (customer storage),
`config.tar.gz` (`panel.env`, `panel.key`, `install.state` — required to decrypt stored provider
credentials) and `SHA256SUMS`.

```bash
sudo bash installer/restore.sh --from /var/backups/astyrz/20260101T030000Z
```

Restore verifies checksums and that the dump contains table data before touching anything, saves
the current configuration aside, then restores database and files and health-checks the service.

## Uninstallation

```bash
sudo bash installer/uninstall.sh                # removes software, KEEPS database and customer storage
sudo bash installer/uninstall.sh --purge-data   # also deletes customer storage after typing DELETE
sudo bash installer/uninstall.sh --purge-data --drop-db
```

Customer uploads, the database and `/etc/astyrz` survive a normal uninstall by design.

## Troubleshooting

| Symptom | Check |
|---|---|
| Service not starting | `journalctl -u astyrz-panel -n 80 --no-pager` |
| 502 from nginx | is the API up? `curl -s localhost:8090/api/v1/ready` |
| Certificate not issued | DNS points here? `sudo certbot --nginx -d panel.example.com` prints the reason |
| Login loop | cookies need HTTPS: `ASTYRZ_COOKIE_SECURE=1` only behind TLS |
| "Too many requests" | rate limit; wait a minute or raise `ASTYRZ_RATE_LIMIT_PER_MIN` |
| Migrations failed at boot | `journalctl -u astyrz-panel` shows the failing migration; restore a backup |
| Panel cannot reach Proxmox | `curl -k https://<pve>:8006/api2/json/version` from the panel host |
| Installer refuses to run | an installation not created by the installer exists in `/etc/astyrz` |

Logs: `journalctl -u astyrz-panel -f`; with `ASTYRZ_LOG_JSON=1` every line is structured and
carries a request id.

## Security recommendations

1. Keep TLS on and never expose port 8090 publicly.
2. Use a dedicated Proxmox API token with the smallest privilege set that works.
3. Enable 2FA on every administrator account.
4. Back up off-host and test a restore once a quarter.
5. Keep the host patched; the panel uses only stable Rust/Node dependencies.
6. Review **Admin → Audit** for credential reveals and reinstall requests.

See `SECURITY.md` for the threat model and how to report issues.

## Development

```bash
cd backend && cargo build && cargo test --release
cd ../frontend && npm install && npm run dev
```

See `CONTRIBUTING.md` for layout, testing and migration rules.

## License

MIT — see `LICENSE`.
