# ASTYRZ Compute

A self-hosted VPS control panel for Proxmox VE.

It gives your customers a clean dashboard to manage their own servers — power, console, reinstall,
backups, snapshots, networking — while you keep full control of the hypervisor from an admin area.
One Rust binary serves both the API and the React panel; nginx sits in front.

![Dashboard](docs/screenshots/dashboard.png)

---

## What it does

**For you (admin)**
- Add Proxmox nodes with an API token, discover and import existing VMs.
- Create customers, plans and quotas; assign servers to people.
- Manage OS images for reinstall, IP address pool, announcements, audit log.

**For your customers**
- Dashboard with their own servers only — they never see host CPU/RAM/disk or other tenants.
- Power actions, live state, noVNC console, hostname and root password.
- Reinstall the OS from a template (Linux, Windows, BSD).
- Snapshots, backups, schedules, firewall, per-VM IP allowlist, SSH keys.
- Account security: 2FA, API tokens, sessions, login history.

**Built in:** Argon2id passwords, TOTP, CSRF protection, per-IP rate limiting, audit log,
dark/light theme, mobile layout from 320 px.

---

## Requirements

| | |
|---|---|
| Panel host | Ubuntu 22.04/24.04 or Debian 12/13, 2 vCPU, 4 GB RAM, 20 GB disk |
| Hypervisor | Proxmox VE 8 or 9, reachable over HTTPS (port 8006) |
| DNS | an `A` record pointing at the panel host |

---

## Install (one command)

```bash
curl -fsSL https://raw.githubusercontent.com/zenithzdev/astyrz-compute-cpanel/main/install.sh \
  | sudo bash -s -- --domain panel.example.com --email you@example.com
```

The bootstrap downloads the selected GitHub revision into `/opt/astyrz-source` and runs the
auditable installer from that checkout. To install a branch or tag explicitly:

```bash
curl -fsSL https://raw.githubusercontent.com/zenithzdev/astyrz-compute-cpanel/main/install.sh \
  | sudo bash -s -- --ref release/cpanel-public-update \
    --domain panel.example.com --email you@example.com
```

The installer creates everything itself: system user, PostgreSQL database, secrets, builds,
systemd service, nginx site and your admin account. It never touches an existing installation
unless that installation was created by this installer.

When it finishes, open `https://panel.example.com` and sign in. If the password was generated:

```bash
sudo cat /etc/astyrz/admin.initial   # then delete this file after logging in
```

> **No domain yet?** Run with `--no-nginx` and test on `127.0.0.1:8090`.

---

## First setup (5 steps)

**1. Create a Proxmox user and token**

In Proxmox: *Datacenter → Permissions*

```
Role:      AstyrzPanel   (privileges listed in docs/INSTALL.md §3)
User:      astyrz@pve
API Token: astyrz@pve!panel      (privilege separation on)
Permission: path / , role AstyrzPanel, propagate ✓
```

Copy the token secret — Proxmox shows it once.

**2. Connect the node**

Panel → **Admin → Nodes → Add node**

```
Name        pve1
API URL     https://YOUR-PVE-IP:8006
Token ID    astyrz@pve!panel
Secret      <the token secret>
```

**3. Import or create servers** — *Discover* imports existing VMs, or *Create* makes new ones.
Assign each server to a customer under **Admin → Customers**.

**4. Register OS templates** — *Admin → OS images*: add the VMID of a Proxmox template
(guest agent + cloud-init drive). The panel checks it live and marks the image `ready`.

**5. Give customers access** — create plans under **Admin → Plans**, then hand out logins.

Full walkthrough with exact privileges, templates and troubleshooting:
**[docs/INSTALL.md](docs/INSTALL.md)**

---

## Screenshots

| Customer | Admin |
|---|---|
| ![Servers](docs/screenshots/servers.png) | ![Nodes](docs/screenshots/admin-nodes.png) |
| ![Server page](docs/screenshots/server-overview.png) | ![Reinstall](docs/screenshots/server-reinstall.png) |
| ![Mobile](docs/screenshots/mobile-dashboard.png) | ![Light theme](docs/screenshots/dashboard-light.png) |

More: [`docs/screenshots`](docs/screenshots) — all captured from a demo database with fictional data.

---

## Day-to-day

```bash
sudo bash installer/backup.sh                  # database + files + key
sudo bash installer/upgrade.sh                 # rebuild, deploy, health-check, auto-rollback
sudo bash installer/restore.sh --from <dir>    # verified restore
sudo bash installer/uninstall.sh               # keeps data unless --purge-data
```

Health: `/api/v1/health` (alive) and `/api/v1/ready` (database OK).
Logs: `journalctl -u astyrz-panel -f`.

---

## Security

- TLS through nginx + certbot; API listens on loopback only.
- Dedicated `astyrz@pve!panel` token — never `root@pam`.
- Enable 2FA on every admin account.
- Keep `ASTYRZ_ALLOW_REINSTALL=0` until you have tested a reinstall on a throwaway VM.
- Copy backups off the host; test a restore.

Report vulnerabilities per [SECURITY.md](SECURITY.md).

---

## Project layout

```
backend/      Rust workspace (api, store, auth, proxmox client, core, worker)
frontend/     React + TypeScript panel
installer/    install, configure, upgrade, backup, restore, uninstall
docs/         INSTALL.md, API.md, screenshots
```

Development: `cd backend && cargo test --release` · `cd frontend && npm install && npm run dev`.
See [CONTRIBUTING.md](CONTRIBUTING.md).

## License

MIT — see [LICENSE](LICENSE).
