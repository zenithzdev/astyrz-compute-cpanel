# Security policy

## Reporting a vulnerability

Do **not** open a public issue for a security problem. Report it privately to the maintainer
(the address configured in `SECURITY.md` of your deployment) with:

* the affected version or commit,
* a description of the issue and the impact,
* reproduction steps, including any request or payload,
* whether the issue is already public.

You will get an acknowledgement within 72 hours and a remediation plan with a timeline.

## Supported versions

| Version | Supported |
|---|---|
| latest `main` | yes |
| latest tagged release | yes |
| older tags | best effort |

## Threat model

ASTYRZ Compute is a multi-tenant control plane in front of a Proxmox VE cluster. The security
boundary is:

* **Trusted:** the panel host, the PostgreSQL instance, the Proxmox API endpoint and its token.
* **Untrusted:** every browser session, every customer account, and every value a customer can
  send (VM names, hostnames, firewall rules, SSH keys, IP allowlists, ticket content).

The panel never executes shell commands and never SSHes into guests for privileged actions; it
talks to the Proxmox HTTP API with a scoped token. Tenant isolation is enforced twice: the SQL
lookup is already scoped by `owner_id`, and the handler re-checks ownership before acting.

## Built-in protections

* Argon2id password hashing; login throttling per account and per address.
* TOTP two-factor with replay prevention (each time step accepted once).
* Sessions: server-side records, hashed tokens, `HttpOnly` + `SameSite=Lax` + `Secure` cookies,
  rotation and revocation, CSRF double-submit on every mutating request.
* Global per-address rate limiting (Redis, with an in-process fallback).
* Security headers: CSP, HSTS, `X-Frame-Options: DENY`, `nosniff`, `Referrer-Policy`,
  `Permissions-Policy`.
* Provider credentials encrypted at rest (AES-256-GCM) and redacted from `Debug` output.
* Audit log for every privileged action, including credential reveals and reinstall requests.
* The service runs as an unprivileged user under systemd hardening (`ProtectSystem=strict`,
  `NoNewPrivileges`, `PrivateTmp`, syscall filtering).

## Operating recommendations

1. Terminate TLS at nginx (the installer does this with certbot) and never expose the API port.
2. Keep `ASTYRZ_COOKIE_SECURE=1` and `ASTYRZ_BEHIND_PROXY=1` in production.
3. Restrict the Proxmox API token to the endpoints the panel needs.
4. Run `installer/backup.sh` on a timer and copy archives off the host.
5. Watch `journalctl -u astyrz-panel` for `request rejected` and `rate limited` lines.

## Never commit

Secrets, `.env` files, keys, database dumps, customer uploads or sessions. `.gitignore` covers
them, but check `git status` before every push.
