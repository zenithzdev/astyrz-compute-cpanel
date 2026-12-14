# Astyrz Control Panel — Implementation Roadmap

**Inputs:** `PHASE_0_AUDIT.md` (environment, security, performance, DB) and
`FEATURE_PARITY_MATRIX.md` (86 feature rows). **Rule:** no phase starts until the previous
phase's exit test passes; no destructive database statement before Phase 9; the PHP panel
remains live and authoritative until Phase 9.

---

## 0. Phase map

| Phase | Name | Outcome | Estimate |
|---|---|---|---|
| **G0** | Safety gate | verified backup, credential hygiene, port lock-down | 2–4 days |
| **1** | Foundations | repo, CI, migrations, config, observability skeleton | 1 week |
| **2** | Auth & access | sessions, Argon2id, RBAC, CSRF, rate limits, audit | 2–3 weeks |
| **3** | Read parity | all GET surfaces + OpenAPI + parity harness | 2–3 weeks |
| **4** | Frontend shell | design system, shell, dashboard, servers, detail | 3–4 weeks |
| **5** | Mutations | power, rename, reinstall, suspend, password, delete | 2–3 weeks |
| **6** | Storage & network | backups, snapshots, IPAM, rate limits, workers | 2–3 weeks |
| **7** | Console & realtime | WS proxy, SSE, metrics sampling, notifications | 2–3 weeks |
| **8** | Net-new surfaces | files, schedules, databases, billing | 4–6 weeks |
| **9** | Cutover | `/next` → `/`, compatibility window, soak | 1–2 weeks |
| **10** | Decommission | retire PHP, delete containers, restore drill | 2–3 days |

Total ≈ 22–30 person-weeks (§14 of the audit). Phase 4 and Phase 5 can run in parallel with
separate engineers once Phase 3's contract is frozen.

---

## G0 — Safety gate (blocking, do first)

**Goal:** make the system recoverable and stop the most severe exposures.

| Task | Detail | Verification |
|---|---|---|
| G0.1 Snapshot VM 107 | Proxmox snapshot + `vzdump` to a second storage | snapshot listed; dump completes 100 % |
| G0.2 Logical DB dump | `mysqldump --single-transaction --routines --triggers` to two locations | restore into a scratch MySQL container; row counts match (5 users, 7 servers, 7 IPs, 6 templates) |
| G0.3 Restore drill | restore dump + start a throwaway copy; hit `/` and one authenticated read | documented RTO/RPO; no writes to production |
| G0.4 Credential hygiene | remove plaintext account/root credential exports; rotate root passwords and the PVE token; move secrets into a store | files gone; old credentials rejected; rotate one key at a time |
| G0.5 SSH hardening | key-only, no root password, restricted source CIDRs | `ssh -o PreferredAuthentications=password` fails |
| G0.6 Firewall | Default-deny INPUT (today it is ACCEPT with only Fail2ban + a bad-IP set); restrict Proxmox 8006/3128, `astyrzd` 8443 and SSH to management sources; keep 80/443 for Caddy/CF; enable `pve-firewall` or an equivalent | external port scan from a non-management host shows only 80/443 |
| G0.7 `onboot` + units | enable VM autostart; systemd unit for the Rust API when it exists | reboot test on a maintenance window |
| G0.8 Origin lock-down | require Cloudflare (authenticated origin pull or mTLS) or restrict 443 to CF ranges | direct origin request fails; panel still loads via domain |

**Exit:** backup restored successfully in a scratch environment, credential files removed,
public management ports closed. **Rollback:** snapshots are the rollback.

> Nothing else in this roadmap may begin before G0.3 and G0.6 pass. This is the only hard gate.

---

## 1. Foundations

**Goal:** a reproducible, testable workspace that can run beside PHP.

| Task | Crate / path | Detail |
|---|---|---|
| 1.1 Git + `Cargo.lock` | `/root/astyrz` | initialise repo, commit `backend/`, commit lockfile, `.gitignore` for `target/` |
| 1.2 Rename store | `astyrz-store` → `astyrz-database` | mechanical rename; keep API stable |
| 1.3 Shared config | `astyrz-core::config` or `astyrz-shared` | typed env config, fail-fast, `secrecy` for DB/Redis/PVE secrets |
| 1.4 Error taxonomy | `astyrz-core::error` | one `AppError` → API mapping; no `anyhow` in handlers |
| 1.5 Migrations dir | `backend/migrations/` | baseline `0001_baseline.sql` documenting Convoy's 21 tables (no DDL); additive migrations only from here |
| 1.6 CI | `.github/workflows/ci.yml` or local `just` | `cargo fmt --check`, `clippy -D warnings`, `cargo test`, frontend typecheck/lint/build |
| 1.7 Test DB harness | `backend/tests/common` | disposable MySQL schema from dump, seeded fixtures (3 tenants, 7 servers) |
| 1.8 Parity harness skeleton | `backend/tests/parity` | replay a request against PHP and Rust, normalise JSON, diff |
| 1.9 Observability | `astyrz-api` | JSON tracing, request id, duration, status, user id; `/metrics` loopback |
| 1.10 Dev runbook | `docs/OPERATIONS.md` | start/stop, env, ports, log locations, rollback |

**Exit:** CI green on a clean clone; parity harness runs one endpoint (servers list) and
reports a diff. **Rollback:** none needed (nothing routed).

---

## 2. Auth, RBAC and audit

**Goal:** the browser can log in, sessions are revocable, and every mutation is attributable.

| Task | Crate | Detail |
|---|---|---|
| 2.1 Session store | `astyrz-auth` | opaque 256-bit id, SHA-256 at rest in Redis, `__Host-astyrz_sid`, `HttpOnly; Secure; SameSite=Lax`, idle 30 min / absolute 12 h |
| 2.2 Password verify | `astyrz-auth` | Argon2id for new; detect `$2y$`/`$2a$`, verify via bcrypt, rehash to Argon2id on success |
| 2.3 Login/logout routes | `astyrz-api` | rate limited per email+IP (6/min, exponential lockout), generic error text, audit login success/failure |
| 2.4 CSRF | `astyrz-auth` | double-submit token for cookie mutations, constant-time compare |
| 2.5 API keys | `astyrz-auth` | create/rotate/revoke, prefix + hash, abilities, expiry, `last_used_at`, per-key rate limit |
| 2.6 RBAC | `astyrz-auth` | roles (`admin`, `operator`, `customer`), permissions, `RequirePermission` extractor; keep `root_admin` mapping |
| 2.7 Ownership extractor | `astyrz-auth` | `OwnedServer(id)` → 404 for foreign ids; never 403 leak |
| 2.8 Rate limiting | `astyrz-api` | Redis sliding window: login, authenticated reads, mutations, console tickets |
| 2.9 Audit writer | `astyrz-services::audit` | append-only `audit_events` (actor, action, subject, ip, ua, before/after hashes, request id) |
| 2.10 Account security UI | frontend (Phase 4) | sessions list, revoke all, API key management, TOTP enrolment (if A5 approved) |

**Exit tests:** correct/wrong login; 7th failure → 429; cookie flags asserted; CSRF missing →
403; foreign server → 404; revoked session rejected on next request; audit row for each
mutation; rehash verified by re-login showing `$argon2id$`.
**Rollback:** new routes are unreferenced by the PHP UI; disable with a feature flag.

---

## 3. Read parity

**Goal:** the new UI can render every read screen from Rust only.

| Task | Crate | Endpoints |
|---|---|---|
| 3.1 Servers | `astyrz-services::compute` | list (cursor, filters), detail, resources, network, storage |
| 3.2 Live state | `astyrz-infrastructure` + cache | per-server state, cached 2 s, deduplicated PVE calls |
| 3.3 Nodes/capacity | `astyrz-services::nodes` | node list, capacity maths, health |
| 3.4 IPAM | `astyrz-services::network` | pools, addresses, assignment views |
| 3.5 Backups/snapshots | `astyrz-services::storage` | list, limits, storage usage |
| 3.6 Templates/ISOs/locations | `astyrz-services::catalog` | lists with node scoping |
| 3.7 Activity | `astyrz-services::audit` | paginated, filtered |
| 3.8 Overview | `astyrz-services::overview` | aggregate tiles + node health + attention list |
| 3.9 OpenAPI | `astyrz-api` (utoipa) | `/openapi.json`; generated TS client in CI |
| 3.10 Parity harness | tests | all 24 client + 64 admin GETs diffed |

**Exit tests:** parity diff empty (after normalising timestamps/ids); tenant isolation suite;
PVE outage returns a clear `503` state rather than invented numbers; `EXPLAIN` shows index use
for tenant queries.
**Rollback:** PHP still serves the UI; Rust reads only.

---

## 4. Frontend shell and core screens

**Goal:** the redesigned product exists behind `/next` and is usable end to end for reads.

| Task | Detail |
|---|---|
| 4.1 Project | Vite + React + TS strict, `src/{app,features,ui,lib}`, path aliases, ESLint/Prettier |
| 4.2 Design system | tokens, `Card`, `Button`, `Input`, `Select`, `Table`, `Badge`, `StatusDot`, `Skeleton`, `Toast`, `Dialog`, `Drawer`, `Tabs`; Storybook or a `/design` route for review |
| 4.3 Shell | sidebar collapse + persisted state, mobile drawer, top bar, command palette (⌘K), notifications tray, profile menu |
| 4.4 Auth pages | login, session-expired, 403/404/500 states |
| 4.5 Overview | 4 stat tiles, resource bars, node health, recent activity, service cards |
| 4.6 Servers | grid/list toggle, filters by state/node/location, empty/error/skeleton |
| 4.7 Server detail | header (status, power actions, copy IP), tabs: Console, Files*, Startup*, Resources, Backups, Schedules*, Databases*, Allocations, Network, Settings (*placeholder until Phase 7/8 with honest "not enabled" states) |
| 4.8 Resources | server-side numbers only; uPlot charts for history (Phase 7) and allocation bars now |
| 4.9 Account/settings | profile, security, sessions, API keys |
| 4.10 Quality | axe pass, 390/768/1440 screenshots, reduced-motion, keyboard journeys |

**Exit test:** full customer journey (login → overview → server → resources → settings) on
`/next` with zero console errors, ≤180 KiB gz initial JS, no CLS above 0.1.
**Rollback:** `/next` unreferenced.

Design constraints (non-negotiable, from the brief): black/white + `#FF3B30` only; no rainbow
status colours; no gradients/glass; 150–220 ms motion; skeletons not spinners; accent used
once per view.

---

## 5. Mutations

**Goal:** replace the PHP write paths for the core server lifecycle.

| Task | Detail |
|---|---|
| 5.1 Command model | `POST /servers/{id}/{start|stop|reboot|shutdown}` → 202 + task id; state check + idempotency key |
| 5.2 Task engine | `jobs_v2` rows, worker claim, heartbeat, retry/backoff, dead-letter, per-server lock |
| 5.3 Power | Proxmox call + state reconciliation; test 4×3 matrix |
| 5.4 Rename / description | validation, audit, optimistic UI |
| 5.5 Reinstall | template resolution, build chain, scratch VMID test, failure path, notification |
| 5.6 Suspend / unsuspend | blocks mutations, reason field, audit |
| 5.7 Root password | agent/in-guest path only; never log the password; rotate on completion |
| 5.8 Delete | confirmation token, backup check, queued delete, task polling |
| 5.9 Create (admin) | transaction: limits, IP, template, node capacity; idempotency key |
| 5.10 Audit coverage | every mutation writes before/after + request id |

**Exit tests:** power matrix; idempotent replay; lock contention (two reinstall requests → one
runs, one 409); scratch reinstall completes; no mutation succeeds when Proxmox did not confirm;
every row has an audit event.
**Rollback:** server-side feature flag; PHP queue remains the writer until soak.

---

## 6. Storage, network and workers

**Goal:** backups/snapshots/IPAM/rate limits through Rust, workers replacing Horizon.

| Task | Detail |
|---|---|
| 6.1 Backup create/restore/delete | Proxmox `vzdump` + task polling; limit + throttle; notifications |
| 6.2 Snapshot create/rollback/delete | `snapshot_limit` enforcement |
| 6.3 Prune jobs | orphaned backups, stale tasks, expired sessions, audit retention |
| 6.4 IPAM writes | allocation/release in a transaction, conflict detection, audit |
| 6.5 Network settings | validate against pool; apply; rollback on failure |
| 6.6 Rate-limit sync | replace `SyncServerRateLimitsJob`; drift detection |
| 6.7 Usage rollup | 5-minute buckets from PVE counters; no double counting |
| 6.8 Worker supervision | N workers, graceful drain, heartbeat in `/ready` |
| 6.9 Job dashboard | queue depth, failures, retry UI (replaces Horizon) |

**Exit tests:** create→restore→delete round trip on a scratch VM; injected Proxmox failure
leaves VM usable and job failed with a clear reason; rollup has no gaps over 24 h; lock expiry
does not wedge a server.
**Rollback:** pause Rust workers; PHP jobs remain enabled.

---

## 7. Console, realtime and metrics

**Goal:** secure console through Astyrz, live state without polling storms.

| Task | Detail |
|---|---|
| 7.1 Console ticket | short-lived, single-use, scoped to server+user, audit |
| 7.2 WS proxy | axum `WebSocketUpgrade`, auth before upgrade, idle timeout, max frame, backpressure |
| 7.3 Frontend terminal | xterm.js dynamic import, reconnect with backoff, no token in URL |
| 7.4 SSE bus | `server.state`, `task.progress`, `notification`, heartbeat; `Last-Event-ID` replay |
| 7.5 Metric sampler | 30 s per server, 30 d retention, downsampling on read |
| 7.6 Charts | 1 h / 6 h / 24 h / 7 d ranges; load only on the resources tab |
| 7.7 Notifications | persisted inbox + SSE + read/unread |
| 7.8 Load check | 100 simulated VMs, 50 SSE clients, console open/close churn |

**Exit tests:** two browsers see a power action ≤1 s; reconnect replays without duplicates;
console audit rows exist; no direct PVE port needed from the browser; sampler gap <90 s over
24 h.

---

## 8. Net-new surfaces (scope decision required)

These are **not** Convoy parity. Each needs a product decision before implementation.

| Surface | Decision needed | Minimum implementation |
|---|---|---|
| Files | agent vs guest agent; path jail; size limits | list/read/write/rename/delete, audit, no shell, 1 MiB editor cap |
| Schedules | semantics (PVE hook vs in-guest cron); concurrency | CRUD, next-run preview, per-server lock, audited runs |
| Databases | provisioned DB VM vs in-guest engine | create/list/backup/rotate credentials; secrets vault; no plaintext after creation |
| Billing | what is sold, currency/tax, provider | plans, ledger, invoices, webhooks, idempotent payment state |
| Startup | cloud-init vs command | validated fields, preview, apply on next boot |
| Allocations | read-only vs request workflow | per-server IP/MAC list first; request workflow later |
| IPv6 / DNS | product scope | pool type + provider integration; no fake records |

Rule: any surface that cannot be completed end-to-end ships behind a disabled flag with an
honest empty state — never with mock data or non-functional buttons.

---

## 9. Cutover

| Step | Detail |
|---|---|
| 9.1 Compat shim | map the 24 client routes to v1 during parallel run |
| 9.2 Caddy | `/next` + `/api/v1` to Rust; everything else PHP; `X-Astyrz-Backend` header |
| 9.3 Internal soak | 48 h internal use, both backends writing nothing conflicting |
| 9.4 Customer cutover | `/` → new UI; keep `/legacy` for a week |
| 9.5 `/api/application` | Rust shim for 58 routes, external client suite green |
| 9.6 Monitoring | error rate ≤ baseline, p95 ≤ baseline + 20 ms, zero 5xx budget |

**Rollback:** restore `caddy.pre-rust.conf`, reload (≤10 s), PHP containers untouched.
**Exit:** 48 h zero 5xx, no data loss, restore drill still passes.

---

## 10. Decommission

1. Stop PHP-FPM/Caddy static; keep MySQL + Redis.
2. Delete `app/`, `resources/scripts`, `composer.*`, Horizon config (tag `pre-delete-php`).
3. Freeze Convoy migrations; schema owned by SQLx baseline.
4. Remove `convoy-workspace` image, unused containers and dev tooling.
5. Final restore drill: cold start from empty Redis + binary + dump.
6. Update docs: runbook, on-call, backup schedule, RTO/RPO.

---

## Work breakdown by crate (initial sprint order)

| Sprint | Crates touched | Outcome |
|---|---|---|
| S1 | `astyrz-core`, `astyrz-database` | config/error, migrations baseline, test harness |
| S2 | `astyrz-auth` | sessions, Argon2id, CSRF, RBAC, rate limits |
| S3 | `astyrz-services`, `astyrz-api` | read endpoints + OpenAPI |
| S4 | `astyrz-infrastructure`, `astyrz-agents` | PVE adapter, state/capacity, agent client |
| S5 | `astyrz-workers` | job engine, power/reinstall |
| S6 | `astyrz-websocket` | console proxy, SSE fanout |
| S7 | frontend | shell, dashboard, servers, detail |
| S8 | all | cutover + soak + decommission |

---

## Test strategy

| Layer | Tooling | Gate |
|---|---|---|
| Unit (maths, state machines) | `cargo test`, property tests for integer rounding | 100 % of core branches |
| Repository | sqlx against a disposable MySQL from dump | every query has a test |
| HTTP contract | `axum::Router` + `tower::ServiceExt` | status/body/error shape |
| Authz matrix | table-driven 3 tenants × resources × actions | zero leakage |
| Parity | PHP vs Rust JSON diff | 88 GET routes + mutations |
| Browser | Playwright on `/next` at 390/768/1440 | journeys, a11y, no console errors |
| Load | k6/oha against v1 | p95 budget, no connection leaks |
| Failure injection | kill PVE/Redis/MySQL mid-job | recovery + no phantom success |

CI runs unit + contract + authz on every push; parity and browser run nightly against a
staging copy.

---

## Risk register

| Risk | Likelihood | Impact | Mitigation |
|---|---|---|---|
| Data loss during migration | Low | Critical | G0 backup + drill; additive migrations; no destructive DDL before Phase 9 |
| State-machine divergence (build/delete) | Medium | High | Port semantics, scratch-VMID tests, PHP remains writer until soak |
| Console regression blocks UX | Medium | High | Ship WS proxy before cutover; keep PVE direct path behind admin flag |
| Agent source unavailable | High | Medium | Treat `astyrzd` as pinned dependency; monitor; plan rebuild only if needed |
| Host resource contention during builds | Medium | Medium | Build on host with `-j2`, off-peak; current host has 6 GiB free |
| Cloudflare/origin mismatch | Medium | Medium | Test both paths in staging; lock origin before cutover |
| Scope creep from net-new surfaces | High | High | Phase 8 gated by explicit product decisions; flags + honest empty states |
| Frontend bundle bloat | Medium | Medium | Budget in CI (size-limit), dynamic import for charts/terminal/editor |

---

## Definition of done (per feature)

1. Rust handler → service → repository, no business logic in the handler.
2. Input validation with typed errors; no unwrap on user input.
3. Tenant/role check through the extractor, not ad hoc.
4. Audit event on every mutation.
5. Unit + integration test, plus parity or browser check where applicable.
6. OpenAPI updated; generated client compiles.
7. Skeleton/empty/error states in the UI.
8. Logs contain request id, actor, route, status, duration; no secrets.
9. Rollback/flag documented.

---

## Immediate next actions (after approval of this Phase 0)

1. Execute **G0.1–G0.4**: snapshot, dump, restore drill, remove plaintext credentials.
2. Execute **G0.5–G0.8**: SSH keys only, firewall 8006/3128/8443, VM `onboot`, origin lock.
3. Initialise git, commit the 3 crates and `Cargo.lock`, create `migrations/` and CI.
4. Freeze the v1 read contract (OpenAPI draft) from the audited route list.
5. Start **Phase 2** (auth) only after G0.3 and G0.6 pass.

**Not started:** any code change, migration, service restart, or Phase 1 task. This document
and the two companion reports are the only Phase 0 outputs.
