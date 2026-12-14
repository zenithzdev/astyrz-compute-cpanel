# Feature parity matrix

Legend — **Convoy**: current behaviour. **Rust**: target implementation.
**Frontend**: Astyrz UI surface. **Tests**: evidence required before "done".
Status: `todo` · `wip` · `done` · `cut` (removed, justified) · `blocked`.

> Nothing may be marked `done` without a passing test **and** a browser check against the
> real API. At the time of writing only the audit exists, so every feature is `todo`/`cut`/
> `blocked`. This file is the contract for the migration, not a progress bar of wishes.

## A. Identity & access

| Feature | Convoy | Rust | Frontend | Tests | Status |
|---|---|---|---|---|---|
| Email + password login | Fortify, session cookie | axum + argon2id, `axum-session` | `/login` | correct/wrong/throttled | todo (bearer keys work instead) |
| Logout + session revocation | Fortify | `DELETE /api/v1/auth/session` | top bar menu | old session rejected | todo |
| Password reset | Fortify (mail) | `POST /api/v1/auth/reset` | reset screens | token expiry | todo |
| API keys (account/application) | Sanctum, typed | sha256 keys, prefix lookup | settings → API | scope + revoke | **rust done (verify-only)** |
| Root admin flag | `users.root_admin` | `Role` column read-only in v1 | admin nav gate | non-admin 403 | todo |
| Server ownership check | `Server::user_id` | `authz::OwnsServer` extractor | — | 6 negative cases | todo |
| Login throttling | Laravel throttle | tower `RateLimitLayer` + redis | — | 6 attempts → 429 | todo |
| Audit log | `activity_logs` (unused) | `audit::log()` on every mutation | activity feed | event coverage | todo |

## B. Compute

| Feature | Convoy | Rust | Frontend | Tests | Status |
|---|---|---|---|---|---|
| List VPS | `GET /api/client/servers` | `GET /api/v1/servers` | VPS grid | 3 tenants, isolation | **rust done / frontend todo** |
| VPS detail | `GET .../details` | `GET /api/v1/servers/:id` | detail header | 404 for foreign id | rust: resources only |
| Live power state | `GET .../state` (poll) | SSE `server.state` | status pill | state matches Proxmox | todo |
| Start / stop / restart | `SendPowerCommandJob` | `POST .../{action}` idempotent | buttons | 3×3 state matrix | todo |
| Reinstall from template | build job chain | `POST .../reinstall` | reinstall modal | scratch VMID run | todo |
| Rename | `POST .../rename` | `PATCH /api/v1/servers/:id` | inline edit | validation | todo |
| Boot order | settings endpoint | `PUT .../boot-order` | settings | persists to Proxmox | todo |
| ISO mount / unmount | settings endpoints | `POST .../iso` | settings | mount → boot order | todo |
| Hardware limits (cpu/ram/disk) | admin only | `PATCH .../limits` (admin) | admin edit | quota math | todo |
| Console (VNC/term) | coterm + JWT ticket | `POST .../console` + WS proxy | xterm | connect/reconnect | blocked (coterm sidecar) |
| Suspension | `status=suspended` | `POST .../suspend` | — | login denied while suspended | todo |

## C. Infrastructure (admin)

| Feature | Convoy | Rust | Frontend | Tests | Status |
|---|---|---|---|---|---|
| Node list + capacity | `GET /api/admin/nodes` | `GET /api/v1/admin/nodes` | nodes page | capacity math | todo |
| Node create/update/delete | 8 endpoints | `.../admin/nodes` CRUD | node form | Proxmox validation | todo |
| Node sync (usages, rate limits) | 2 scheduled jobs | `workers::node_sync` | — | idempotent rerun | todo |
| IPAM pools + addresses | 9 endpoints | `.../admin/ip-pools` | IPAM table | allocate/release conflict | todo |
| Templates + groups | 8 endpoints | `.../admin/templates` | images page | sync from node | todo |
| ISO library | CRUD + download monitor | `.../admin/isos` | ISO list | progress resume | todo |
| Locations | CRUD | `.../admin/locations` | settings | — | todo |
| Coterm registry | CRUD + token reset | keep external | — | — | blocked |

## D. Data & operations

| Feature | Convoy | Rust | Frontend | Tests | Status |
|---|---|---|---|---|---|
| Backups (create/restore/delete) | jobs + Proxmox storage | `.../backups` | backups tab | create+restore | todo |
| Backup restore progress | `MonitorBackupRestorationJob` | SSE `task.progress` | progress row | interrupt/resume | todo |
| Snapshots | limits only | `.../snapshots` | snapshots tab | limit enforcement | todo |
| Activity feed | `activity_logs` | `GET /api/v1/activity` | activity page | pagination | todo |
| Notifications | none stored | `notifications` table + SSE | bell + centre | read/unread | todo |
| Resource metrics (cpu/ram/disk/net) | none (UI polls) | `metrics` sampling worker + SSE | sparklines | 1h/6h/24h ranges | todo |
| Usage rollups (5 min) | `UpdateUsagesCommand` | `workers::usage_rollup` | dashboard | no drift over 24h | todo |

## E. Explicit removals (justified)

| Feature | Why removed |
|---|---|
| Laravel Horizon UI | Redis/Laravel-specific; replaced by a native Rust job dashboard with the same information (queue depth, failures, retries). |
| Laravel telemetry pings | Vendor analytics for Convoy; not applicable to a white-label panel. |
| Bastion/coterm provisioning | Out of scope for v1, remains an external service the Rust API tickts into. |

## F. Deliberate additions (not in Convoy)

| Feature | Rationale |
|---|---|
| SSE event stream | replaces per-second polling; one connection per tab |
| Server-side resource math | single source of truth, tested in Rust |
| Persistent notifications | Convoy has none; needed for async job outcomes |
| Metrics history | required for the dashboard graphs |
| OpenAPI v1 spec | external API consumers need a contract |

## Parity exit criteria

The migration is **not** complete until:

1. Every non-`cut` row above is `done`.
2. A parity test file runs the same request against PHP and Rust and diffs the JSON for the
   24 client + 58 application endpoints.
3. Tenants still see only their own VPS (automated isolation test).
4. Reinstall works end-to-end on a scratch VMID.
5. The panel has run 72 h on Rust with no 5xx and no data loss.

## Progress log (append-only, evidence-based)

| Date | What actually works | Evidence |
|---|---|---|
| 2026-12-02 | Rust workspace builds; `astyrz-core` resource maths (7 unit tests) | `cargo test -p astyrz-core` → 7 passed |
| 2026-12-02 | `/health`, `/ready`, `/api/v1/version` | `curl` → 200 |
| 2026-12-02 | Bearer API-key auth against the real `personal_access_tokens` (sha256) | admin + customer tokens → 200 with correct identities |
| 2026-12-02 | `GET /api/v1/servers` tenant-scoped: admin 7 VMs, customer 3 (100–102) | isolation output recorded |
| 2026-12-02 | `GET /api/v1/servers/:id/resources`; foreign id → 404 (not 403), unknown id → 404 | four-case test |
| 2026-12-02 | Latency + RSS measured | `PERFORMANCE.md` table |
