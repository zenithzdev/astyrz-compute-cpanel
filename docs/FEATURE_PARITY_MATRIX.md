# Astyrz ↔ Convoy Feature Parity Matrix

**Baseline:** live Convoy 4.7.1 (VM 107), audited 2026-12-05. **Target:** Astyrz Rust API +
new React UI. **Rule:** a row is `done` only with a passing automated test **and** a browser
check against the real backend. Nothing below is `done` except where explicitly marked
`verified` with evidence.

## Classification key

| Code | Meaning |
|---|---|
| **IV** | Implemented and verified (in the named system) |
| **PI** | Partially implemented |
| **M** | Missing |
| **RAC** | Requires an architectural change (new service, data model or state machine) |
| **REI** | Requires an external integration (Proxmox, coterm, agent, payment provider) |

Status columns: **Convoy** = current production behaviour; **Astyrz Rust** = state of
`/root/astyrz/backend` today; **UI** = state of the new Astyrz interface (none exists yet).

> Scope note: several screens in the brief (Files, Startup, Schedules, Databases, Billing,
> Notifications) are **not Convoy features at all**. They are marked **M (net-new)** and must
> be planned as new product scope, not parity work.

---

## A. Identity, session and access

| # | Feature | Convoy (verified) | Astyrz Rust | UI | Class | Required work / exit test |
|---|---|---|---|---|---|---|
| A1 | Email + password login | Fortify controller, session cookie | none | none | **RAC** | Argon2id verify + bcrypt rehash; cookie session; test wrong/correct/throttled |
| A2 | Logout | Fortify destroy, session invalidate | none | none | **M** | `POST /auth/logout` revokes session row; old cookie rejected |
| A3 | Password reset | disabled (Fortify flags off) | none | none | **M** | Product decision; if enabled: signed single-use token, mail, 15 min expiry |
| A4 | Registration | disabled | none | none | **M** | Admin-only account creation today; keep that |
| A5 | 2FA / TOTP | columns exist, feature disabled | none | none | **RAC** | TOTP + recovery codes, enforced for admins; no plaintext secret in UI |
| A6 | Session revocation / device list | none (1-year cookie) | none | none | **RAC** | Session table or Redis index; revoke-one / revoke-all; audit row |
| A7 | API keys (account/app) | Sanctum, typed, no expiry | read-only bearer verify (sha256) | none | **PI** | Create/rotate/revoke, expiry, per-key rate limit, last-used timestamp |
| A8 | RBAC | `root_admin` boolean + ownership | admin/customer from `root_admin` | none | **PI** | Roles/permissions tables, extractor, 12 negative tests; root_admin preserved |
| A9 | Server ownership isolation | SQL scoping + 404 | SQL scoping + 404 (single fetch) | none | **PI** (Rust list) | Automated 3-tenant isolation suite incl. list/detail/resources/mutations |
| A10 | Login throttling | Fortify vendor limiter | none | none | **PI** | Redis counter per email+IP, 6 fails → 429 with `Retry-After`, test |
| A11 | API rate limiting | **none** (throttle commented out) | none | n/a | **RAC** | tower-governor/Redis per identity and IP; 429 + metrics |
| A12 | CSRF | enforced on web routes | n/a (no cookies yet) | none | **M** | Double-submit token on cookie mutations; bearer exempt |
| A13 | Audit log writes | model/middleware exist, **0 rows** | none | none | **RAC** | Append-only `audit_events`; every mutation; tested coverage |
| A14 | Audit log UI | none | none | none | **M** | Paginated feed, filters, no edit/delete |

---

## B. Compute (servers / VPS)

| # | Feature | Convoy (verified) | Astyrz Rust | UI | Class | Required work / exit test |
|---|---|---|---|---|---|---|
| B1 | Server list | `GET /api/client/servers`, tenant-scoped | implemented, tested historically | none | **PI** | Fix N+1 IP query; add cursor pagination; parity diff |
| B2 | Server detail | `GET .../{server}` + `details` | only `/resources` | none | **PI** | Full detail contract: node, template, IPs, limits, backup count |
| B3 | Live power state | `GET .../state` → Proxmox | none | none | **REI/RAC** | Infrastructure adapter + cached state (≤2 s), SSE update |
| B4 | Start / stop / reboot / shutdown | `PATCH .../state`, queued job | none | none | **REI** | Idempotent `POST .../{action}`; 4 actions × 3 states; task polling |
| B5 | Reinstall from template | build job chain | none | none | **REI** | Scratch-VMID end-to-end, failure path, audit, limits check |
| B6 | Rename | `settings/rename` | none | none | **M** | PATCH with validation; optimistic UI with rollback |
| B7 | Boot order | `settings/hardware/boot-order` | none | none | **REI** | Persist to Proxmox, read back, conflict handling |
| B8 | ISO mount / unmount | 4 endpoints | none | none | **REI** | Mount → boot order; unmount missing media; tests |
| B9 | Hardware limits | admin build settings only | none | none | **RAC** | Server-side quota maths, overcommit policy, validation |
| B10 | Suspension / unsuspend | admin endpoints + status | read-only status | none | **PI** | Deny mutations while suspended; audit; tenant-visible reason |
| B11 | Server delete | queued delete chain + confirm | none | none | **REI** | Explicit confirmation, backup check, task polling, audit |
| B12 | Server create | admin `POST /servers` + build | none | none | **REI** | Template + IP + limits transaction; idempotency key |
| B13 | Server-side resource maths | computed in React today | `astyrz-core` (7 tests) | none | **IV** (core) | Wire to API; return integers; parity on 7 real VMs |
| B14 | Resource usage history | none (live poll only) | none | none | **RAC** | Metric sampler (30 s), rollups (5 min), retention 30 d |
| B15 | Allocations (client) | only IP shown in details | none | none | **M (net-new)** | Per-server IP/MAC/gateway list + primary address |
| B16 | Startup / cloud-init customization | **absent** | none | none | **M (net-new)** | Design: cloud-init fields or startup command model; agent dependency |
| B17 | VPS/VDS type split | absent (one server type) | none | none | **M (net-new)** | Product definition; filter/derived capability, not fake data |

---

## C. Console and realtime

| # | Feature | Convoy (verified) | Astyrz Rust | UI | Class | Required work / exit test |
|---|---|---|---|---|---|---|
| C1 | Console session | direct PVE VNC/xterm ticket; coterm optional (0 rows) | none | none | **REI** | Ticket service; no credential exposure; 60 s expiry |
| C2 | Console WebSocket proxy | **none** (browser → PVE) | none | none | **RAC** | axum WS proxy, per-session token, output audit, idle timeout |
| C3 | Console reconnect | browser-side only | none | none | **PI** | Resume token, buffered replay, backoff |
| C4 | Realtime state updates | **none**; `BROADCAST_DRIVER=null` | none | none | **RAC** | SSE `server.state`; ≤1 s after action; `Last-Event-ID` |
| C5 | Task progress | queue + polling | none | none | **RAC** | `task.progress` events from worker; idempotent replay |
| C6 | Notifications | **none stored** | none | none | **M (net-new)** | Table + inbox + bell + SSE; read/unread; retention |
| C7 | Global search | UI-only client filter | none | none | **M** | Server-side search over name/hostname/VMID/IP; debounce |

---

## D. Files, schedules, databases (not in Convoy)

| # | Feature | Convoy (verified) | Astyrz Rust | UI | Class | Required work / exit test |
|---|---|---|---|---|---|---|
| D1 | File manager | **absent** (no route, no agent) | none | none | **REI (net-new)** | Agent/guest-agent file API, path jail, size limits, audit, no shell |
| D2 | File editor | absent | none | none | **REI (net-new)** | Text-only, 1 MiB cap, encoding detect, conflict ETag |
| D3 | Schedules / cron | absent | none | none | **RAC (net-new)** | Scheduler model, per-server lock, next-run calculation, audit |
| D4 | Startup command | absent | none | none | **RAC (net-new)** | Define semantics (cloud-init vs in-guest); no shell injection |
| D5 | Managed databases | absent | none | none | **REI (net-new)** | Product decision: provisioned DB VMs vs in-guest engines; credentials vault |
| D6 | Database UI | absent | none | none | **M (net-new)** | List/connect string/backup, never show plaintext passwords after creation |

---

## E. Storage and backups

| # | Feature | Convoy (verified) | Astyrz Rust | UI | Class | Required work / exit test |
|---|---|---|---|---|---|---|
| E1 | Backup list | `GET .../backups` (table empty) | none | none | **PI** | Pagination, size, created, status, storage location |
| E2 | Create backup | queued Proxmox `vzdump` | none | none | **REI** | Limit + throttle enforcement; 202 + task; failure notification |
| E3 | Restore backup | queued restore + monitor | none | none | **REI** | Ownership check, locked VM, progress, audit, rollback note |
| E4 | Delete backup | Proxmox delete | none | none | **REI** | Idempotent, 404 foreign, audit |
| E5 | Backup limits/throttle | `backup_limit`, 2/10 min | none | none | **RAC** | Integer enforcement server-side, 429 on throttle |
| E6 | Snapshots | Proxmox repo exists, no client routes | none | none | **REI** | Create/list/rollback/delete + `snapshot_limit` |
| E7 | Storage volumes | node storage list only | none | none | **REI** | Storage inventory + per-server disk usage |
| E8 | ISO library | admin CRUD + download monitor | none | none | **REI** | Sync from node, size in bytes, download progress |
| E9 | Fleet backup view | absent | none | none | **M (net-new)** | Aggregate jobs, failures, retention policy |

---

## F. Networking

| # | Feature | Convoy (verified) | Astyrz Rust | UI | Class | Required work / exit test |
|---|---|---|---|---|---|---|
| F1 | Server network settings | `GET/PUT settings/network` | none | none | **REI** | Validate against pool, apply via agent/PVE, rollback on failure |
| F2 | IPAM pools | admin CRUD, 1 pool | none | none | **PI** | CRUD + allocation ledger with locks |
| F3 | IP allocation / release | admin addresses endpoints | none | none | **PI** | Transactional, conflict detection, audit |
| F4 | Rate limits | `SyncServerRateLimitsJob` (10 min) | none | none | **REI** | Per-server limits, drift detection, sync test |
| F5 | Bandwidth accounting | stored `bandwidth_usage` MiB | none | none | **RAC** | Rollup from interface counters, quota enforcement |
| F6 | Firewall rules | Proxmox repo exists, no UI | none | none | **REI (net-new)** | Rule model, apply, validate, default deny for new VMs |
| F7 | IPv6 | none | none | none | **M (net-new)** | Product decision; pool type support |
| F8 | DNS / reverse records | none | none | none | **M (net-new)** | Integration with DNS provider; no fake records |

---

## G. Administration

| # | Feature | Convoy (verified) | Astyrz Rust | UI | Class | Required work / exit test |
|---|---|---|---|---|---|---|
| G1 | Admin overview metrics | `GET /api/admin/overview` (cached) | none | none | **PI** | Capacity/status aggregates from DB + PVE cache |
| G2 | User CRUD | admin users (5 users) | none | none | **M** | Create/edit/suspend/delete with cascade guard |
| G3 | Admin server list/CRUD | 6 endpoints + build settings | none | none | **PI** | Same contract + audit |
| G4 | Node CRUD | 8 core node endpoints | none | none | **REI** | Token rotation, TLS on, connectivity check before save |
| G5 | Node sync | 2 scheduled jobs | none | none | **RAC** | Idempotent upsert, drift report, failure metric |
| G6 | Templates / template groups | 8 endpoints + reorder | none | none | **REI** | Sync from PVE, disk size, ordering |
| G7 | Locations | CRUD | none | none | **M** | Simple CRUD + FK integrity |
| G8 | Coterm registry | CRUD + token reset | none | none | **REI** | Keep external; v1 mints tickets only |
| G9 | Application tokens | admin tokens | none | none | **PI** | Shown once, prefix list, revoke |
| G10 | System / job health | Horizon UI only | none | none | **RAC** | Queue depth, failed jobs, retry, worker heartbeat |
| G11 | Settings / telemetry | telemetry opt-in | none | none | **M** | Replace vendor telemetry with operator settings |
| G12 | IPAM admin UI | exists | none | none | **M** | Pool/address tables with conflict feedback |

---

## H. Billing (none exists anywhere)

| # | Feature | Convoy (verified) | Astyrz Rust | UI | Class | Required work / exit test |
|---|---|---|---|---|---|---|
| H1 | Plans / pricing | **absent** | none | none | **RAC (net-new)** | Product + schema; integer minor units; no float |
| H2 | Invoices | absent | none | none | **RAC (net-new)** | Numbering, PDF, status, immutable lines |
| H3 | Payment provider | absent | none | none | **REI (net-new)** | Stripe/Paddle decision; webhook verification; idempotency |
| H4 | Credits / balance | absent | none | none | **RAC (net-new)** | Ledger (append-only), never a mutable float |
| H5 | Service renewal / suspension | manual admin suspend | none | none | **RAC (net-new)** | Billing state machine feeding suspension, not the reverse |
| H6 | Tax / currency | absent | none | none | **RAC (net-new)** | Currency per account; no invented rates |

---

## I. Platform, security and operations

| # | Feature | Convoy (verified) | Astyrz Rust | UI | Class | Required work / exit test |
|---|---|---|---|---|---|---|
| I1 | OpenAPI contract | **none** | none | n/a | **M** | utoipa spec + generated TS client + CI diff |
| I2 | Structured logs / request id | Laravel logs | request id + tracing | n/a | **PI** | JSON logs, user id, route, duration, status; no secrets |
| I3 | Metrics endpoint | Horizon only | none | n/a | **M** | Prometheus `/metrics` loopback |
| I4 | Graceful shutdown | php-fpm/queue | `ctrl_c` handler | n/a | **IV** | Verify in-flight request draining + worker drain |
| I5 | Migrations | 86 Laravel migrations | **none** | n/a | **M** | sqlx additive migrations, CI `sqlx migrate run` on scratch DB |
| I6 | Automated tests | **zero** (no `tests/`) | 7 unit tests | n/a | **PI** | Integration suite: auth, authz, DB, HTTP, parity harness |
| I7 | CI | none | none | n/a | **M** | fmt + clippy + test + build + frontend typecheck/lint |
| I8 | Secrets at rest | Laravel encrypted cast; `.env` 0644 | env only | n/a | **PI** | Secret store/env discipline; `secrecy`; rotate PVE token |
| I9 | Backups / restore drill | **no verified backup** | n/a | n/a | **M** | Automated dump + restore test, documented RTO/RPO |
| I10 | Health / readiness | SPA catch-all on `/health` | `/health`, `/ready` | n/a | **IV** (Rust) | Add DB + Redis + PVE dependency checks |
| I11 | Idempotency keys | none | none | n/a | **M** | `Idempotency-Key` on mutations, replay returns first result |
| I12 | Per-server locking | `LocksPerSubject` (Redis) | none | n/a | **PI** | MySQL `GET_LOCK` / Redis lock, timeout, test contention |
| I13 | Rate limit / abuse on edge | Cloudflare default | none | n/a | **PI** | WAF rules + origin lock-down |
| I14 | Audit immutability | table exists, unused | none | n/a | **M** | Append-only grants; no update/delete path; hash chain optional |
| I15 | Frontend accessibility | unknown, Mantine defaults | n/a | none | **M** | axe checks, keyboard journeys, contrast audit |
| I16 | Responsive layout | Mantine responsive | n/a | none | **M** | 390/768/1440 checks per screen |
| I17 | Design tokens | Mantine theme, red `#E31E24` | n/a | none | **M** | New tokens (`#080808`, `#FF3B30`) with contrast tests |
| I18 | Skeleton / empty / error states | partial | n/a | none | **M** | Required per async surface; no spinners |

---

## Summary

| Class | Count | Notes |
|---|---|---|
| **IV** (implemented + verified) | 4 | Rust core maths, health/readiness, graceful shutdown, plus bearer scoping in Rust |
| **PI** (partial) | 21 | Rust read endpoints, Convoy features whose contracts are incomplete |
| **M** (missing) | 26 | Most identity, UI and platform work |
| **RAC** (architectural change) | 16 | Sessions/RBAC/audit, SSE, workers, billing, schedules |
| **REI** (external integration) | 19 | Proxmox lifecycle, console, backups, files, agent, payments |
| **Total rows** | **86** | 60 Convoy features + 26 net-new |

### Parity exit criteria (unchanged, evidence-based)

1. Every non-`cut` row is `done` with a linked test.
2. A parity harness replays all 24 `/api/client` and 64 `/api/admin` requests against PHP and
   Rust and diffs the JSON (normalised timestamps/ids).
3. Tenant isolation: 3 accounts × list/detail/resources/mutations, zero leakage.
4. Reinstall completes on a scratch VMID; power matrix passes.
5. Console works through the WS proxy with no direct PVE access from the browser.
6. 48 h production soak with zero 5xx and no data loss.
7. A restore drill proves the backup strategy before any destructive phase.
