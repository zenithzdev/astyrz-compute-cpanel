# Full installation guide

This guide takes you from a bare Ubuntu VPS to a running ASTYRZ Compute panel managing your own
Proxmox VE cluster. Nothing here assumes any existing installation.

* Panel host: Ubuntu 22.04/24.04 or Debian 12/13, 2–4 vCPU, 4 GiB RAM, 20 GiB disk.
* Hypervisor: Proxmox VE 8.x or 9.x with at least one node and a VM template.
* DNS: an `A` record pointing at the panel host.

```
Browser ──HTTPS──▶ nginx (panel host) ──▶ 127.0.0.1:8090  Rust API ──▶ PostgreSQL
                                                    │
                                                    └──HTTPS 8006──▶ Proxmox VE API
```

---

## 1. Prepare the panel host

```bash
# as root on a fresh VPS
curl -fsSL https://raw.githubusercontent.com/zenithzdev/astyrz-compute-cpanel/main/install.sh \
  | sudo bash -s -- --domain panel.example.com --email you@example.com
```

The bootstrap downloads the source into `/opt/astyrz-source`, runs the read-only requirements
checks, and then starts the full installer. To install a branch or tag explicitly, add
`--ref <branch-or-tag>`.

Create the DNS record now if you want a certificate in the same run:

```
panel.example.com.   A   203.0.113.10
```

## 2. Install the panel

```bash
sudo bash installer/install.sh \
  --domain panel.example.com \
  --email you@example.com \
  --admin-email you@example.com
```

What happens, in order:

1. System user `astyrz`, directories under `/opt/astyrz`, `/etc/astyrz`, `/var/lib/astyrz`.
2. Packages: PostgreSQL, build tools; Rust and Node 20 when missing.
3. Database role + database with a generated password (`/etc/astyrz/db.pass`, 0600).
4. Backend and frontend built from source and installed.
5. `/etc/astyrz/panel.env`, systemd unit, nginx site, optional Let's Encrypt certificate.
6. Service started, `/api/v1/ready` verified, first administrator created.

Options: `--no-nginx`, `--port`, `--db-name`, `--admin-password`, `--firewall`, `--yes`.
Run `bash installer/install.sh --help` for the list.

If the password was generated, read it once and delete the file after your first login:

```bash
sudo cat /etc/astyrz/admin.initial
sudo rm /etc/astyrz/admin.initial
```

Open `https://panel.example.com` and sign in. Enable 2FA under **Account → Security**.

## 3. Create the Proxmox API token

The panel talks to Proxmox over its HTTP API. Use a dedicated user and a token with the smallest
privilege set that works — never `root@pam` and never a password.

### 3.1 Role

Datacenter → **Permissions → Roles → Create**:

| Privilege | Why |
|---|---|
| `VM.Audit` | read VM configuration and status |
| `VM.Monitor` | live metrics, `qm monitor` for the console |
| `VM.Console` | noVNC ticket |
| `VM.PowerMgmt` | start / stop / reboot / reset |
| `VM.Config.Options` | boot order, description, tags |
| `VM.Config.Memory` | RAM changes |
| `VM.Config.CPU` | vCPU changes |
| `VM.Config.Disk` | disk resize |
| `VM.Config.Network` | NIC edits |
| `VM.Config.Cloudinit` | cloud-init regeneration |
| `VM.Snapshot` | snapshots |
| `VM.Backup` | backups |
| `VM.Clone` | clone from template (reinstall) |
| `VM.Allocate` | create / destroy guests |
| `Datastore.Audit` | list storages and ISOs |
| `Datastore.AllocateSpace` | create disks and backups |
| `Datastore.AllocateTemplate` | clone templates |
| `Sys.Audit` | node inventory and health |
| `Pool.Audit` | resource pools (optional) |

Name it `AstyrzPanel`.

### 3.2 User and token

Datacenter → **Permissions → Users → Add**:

```
User name: astyrz
Realm:     pve
```

Datacenter → **Permissions → API Tokens → Add**:

```
User:        astyrz@pve
Token ID:    panel
Privilege separation: ✔ (keep enabled)
```

Copy the secret **once** — Proxmox never shows it again. You need two values:

```
token id:  astyrz@pve!panel
secret:    xxxxxxxx-xxxx-xxxx-xxxx-xxxxxxxxxxxx
```

### 3.3 Permissions

Datacenter → **Permissions → Add → API Token Permission**:

```
Path:      /
Token:     astyrz@pve!panel
Role:      AstyrzPanel
Propagate: ✔
```

If you keep privilege separation enabled, the token inherits the user's permissions; add the same
entry for the **user** `astyrz@pve` as well.

### 3.4 TLS

The panel verifies the Proxmox certificate. Either:

* use a certificate Proxmox trusts (recommended), or
* when creating the node in the panel, disable **Verify TLS** for that node.

## 4. Connect the node

In the panel: **Admin → Nodes → Add node**

| Field | Value |
|---|---|
| Name | any label, e.g. `pve1` |
| API URL | `https://203.0.113.10:8006` |
| Token ID | `astyrz@pve!panel` |
| Token secret | the secret from step 3.2 |
| Verify TLS | on unless you use a self-signed certificate |

The panel probes the API and stores the secret encrypted (AES-256-GCM). It is never returned by
any endpoint.

Then click **Discover** to import existing guests, or **Create** to provision new ones. Assign VMs
to customers from **Admin → Customers**.

## 5. Prepare VM templates

The panel clones templates for every new server and for OS reinstall.

1. Create a VM with your OS, install `qemu-guest-agent`, `cloud-init` (Linux) and enable the
   **QEMU Guest Agent** in *Options*.
2. Install the cloud-init drive: **Hardware → Add → CloudInit Drive**.
3. Convert it to a template: right-click → **Convert to template**.
4. In the panel: **Admin → OS images → Add image**:

   | Field | Example |
   |---|---|
   | Slug | `ubuntu-2404` |
   | Display name | Ubuntu 24.04 LTS |
   | Proxmox VMID | `9000` (the template) |
   | OS type | `linux` |
   | Architecture | `amd64` |
   | Version | `24.04` |

   The panel probes the VMID live before saving and marks the image `ready`, `not_template`,
   `missing` or `locked`.

Repeat for each OS you offer. Windows images need cloudbase-init; BSD images skip cloud-init and
use image-defined credentials.

## 6. Networking and IPAM

The panel does not reconfigure your network. Give each guest an address from your provider and
record it under **Admin → IPAM** so the customer sees their IP.

Useful features that build on this:

* **Per-VM allowlist** (Server → Firewall): renders nftables rules inside the guest and a managed
  fail2ban sidecar on the node, so only listed addresses reach SSH.
* **Console** uses a single-use ticket, never a stored password.

## 7. Plans and quotas

**Admin → Plans** defines vCPU / RAM / disk / VM count. Customers can only deploy within their
plan, and the server-side quota check runs again on every provisioning call.

## 8. Operations

```bash
# backups (database + customer storage + config/key)
sudo bash installer/backup.sh --out /mnt/backups --keep 14

# upgrade after git pull
cd astyrz-compute-cpanel && git pull && sudo bash installer/upgrade.sh

# restore
sudo bash installer/restore.sh --from /var/backups/astyrz/<timestamp>

# uninstall: keeps database + data unless --purge-data is given
sudo bash installer/uninstall.sh
```

Health endpoints: `/api/v1/health` (liveness) and `/api/v1/ready` (database reachable).

Logs: `journalctl -u astyrz-panel -f`, structured JSON by default.

## 9. Troubleshooting

| Symptom | Cause / fix |
|---|---|
| Add node fails with 401 | token id must include the user: `astyrz@pve!panel` |
| Add node fails with 403 | role missing a privilege, or permissions not applied on `/` with propagate |
| TLS error on node probe | install a trusted certificate on Proxmox or disable *Verify TLS* |
| Reinstall refuses to start | image must be a template, the VM stopped, and `ASTYRZ_ALLOW_REINSTALL=1` in `/etc/astyrz/panel.env` |
| Console blank | guest needs `qemu-guest-agent` and VM.Console/VM.Monitor privileges |
| 502 from nginx | API down: `systemctl status astyrz-panel` |
| Login loop | cookies need HTTPS; keep `ASTYRZ_COOKIE_SECURE=1` only behind TLS |
| Installer refuses to run | `/etc/astyrz` exists without `install.state` — a foreign installation |

## 10. Security checklist

1. Never expose port 8090; nginx is the only public entry.
2. Use the dedicated `astyrz@pve!panel` token, not `root@pam`.
3. Keep the Proxmox token secret out of shell history and tickets.
4. Enable 2FA for every administrator.
5. Copy backups off the host and test a restore quarterly.
6. Watch **Admin → Audit** for credential reveals and reinstall requests.
7. Keep `ASTYRZ_ALLOW_REINSTALL=0` until you have tested the workflow with a disposable VM.
