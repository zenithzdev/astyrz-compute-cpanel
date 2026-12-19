# Migration plan (staged, reversible)

Rule: **the panel stays up throughout.** Every phase has an exit test and a rollback that is
a single reverse-proxy switch away. No phase deletes PHP code; deletion happens only in
Phase 10 after proof of non-use.

## Phase 0 — Baseline (done)

- Measured the running system: 180 routes, 22 tables, 335 PHP files, 324 TS files,
  1.7 MB bundle, TTFB 40–70 ms, authenticated API 25–28 ms (`PERFORMANCE.md`).
- Captured schema + row counts (`CONVEY_AUDIT.md`).
- Rollback: none needed (read-only).

## Phase 1 — Audit & plan (done)

- `CONVEY_AUDIT.md`, `FEATURE_PARITY.md`, `RUST_ARCHITECTURE.md`, `API.md`, this file.
- Exit test: every existing route is classified A/B/C/D in the audit table.
- Rollback: n/a.

## Phase 2 — Rust skeleton against the live DB (**partially done**)

Environment work completed: 2 GB swap file (`/swapfile2`, in `/etc/fstab`), rustup 1.100.1
minimal toolchain at `/root/.cargo`, `build-essential` + `pkg-config` (a linker was missing —
`rustc` alone cannot link).

Done and verified (see `FEATURE_PARITY.md` progress log):

- workspace compiles: `cargo check --workspace` 47 s, `cargo build --release` 1 m 05 s with
  `CARGO_BUILD_JOBS=2`;
- `astyrz-core` resource maths + 7 passing unit tests;
- `astyrz-api` serves `/health`, `/ready`, `/api/v1/version`, `/api/v1/me`,
  `/api/v1/servers`, `/api/v1/servers/{id}/resources`;
- bearer API-key auth verified against the real `personal_access_tokens` table (sha256,
  matching Convoy's storage format);
- tenant isolation proven: admin sees 7 VMs, customer sees 3, foreign id answers 404;
- latency + RSS measured and recorded in `PERFORMANCE.md`.

Still missing from Phase 2's original definition: `/api/v1/me` works via **bearer keys only** —
cookie session auth (and therefore the browser UI) is Phase 4.

Operational note: the binary currently runs from `nohup` on `127.0.0.1:8081`, **not** enabled at
boot and **not** routed to by the proxy. Start it with:

```bash
set -a; . /root/astyrz-db.env; set +a
/srv/astyrz/backend/target/release/astyrz-api
```

Original Phase 2 definition:
- `sqlx` connects to the **existing** MySQL database; no schema changes yet.
- Toolchain install on the panel VM (`rustup`, ~1.5 GB) — **blocker: RAM**. Host has ~0.4 GB
  free and 6.8/8 GB swap used; the 4 GB panel VM has ~1 GB headroom. Options, in order:
  1. stop VM 103 temporarily during builds (frees ~40 GB host-side) — needs owner consent;
  2. build with `CARGO_BUILD_JOBS=1` + `-Z` thin LTO off (slow but survives);
  3. cross-compile elsewhere and ship the binary (needs a build host).
- Exit test: `curl /api/v1/me` returns the logged-in user from the real DB.
- Rollback: nothing is routed to Rust yet.

## Phase 3 — Read APIs + resource maths

- Implement `GET /api/v1/servers`, `/servers/:id`, `/servers/:id/resources`, `/admin/nodes`.
- Port `SyncServerUsagesJob` maths to `astyrz-core::resources` with unit tests.
- Exit test: for all 7 VMs, Rust `/resources` numbers equal the Proxmox-derived values;
  tenant isolation test passes (customer-a sees 3, customer-b 1, admin 7).
- Rollback: PHP endpoints unchanged; Rust is read-only and unlinked from the UI.

## Phase 4 — Auth parity

- Sessions + argon2 (existing bcrypt/argon hashes verified through Laravel's format),
  typed API keys, CSRF, throttling, RBAC extractors.
- Exit test: all four real accounts log in through Rust; old sessions still work on PHP;
  negative tests (foreign server → 404, non-admin → 403, 6 bad logins → 429).
- Rollback: `/api/v1/auth/*` not exposed publicly until Phase 8.

## Phase 5 — Astyrz frontend (parallel to Rust)

- New Vite + React app, own design system, own routing; talks **only** to `/api/v1`.
- Ships behind `/next` on the same domain so both UIs are usable side by side.
- Exit test: browser run of the full customer journey on `/next` with no console errors,
  no layout overflow at 390/768/1440, skeletons on every async surface.
- Rollback: `/next` is an unused path.

## Phase 6 — Mutations + workers

- Power ops, rename, reinstall, backups, notices — all through Rust, all idempotent,
  per-server advisory lock replacing `LocksPerSubject`.
- Exit test: reinstall completes end-to-end on a **scratch VMID** (never 100–106);
  power matrix passes; job retries/backoff verified by injecting a failure.
- Rollback: PHP queue still running, Rust worker paused by flag.

## Phase 7 — Realtime + notifications + metrics

- SSE bus, metric sampler (30 s), rollups (5 min), notification persistence.
- Exit test: two browsers see state changes ≤1 s after the action; 24 h of metrics with no
  gaps > 90 s; reconnect with `Last-Event-ID` replays without duplicates.
- Rollback: SSE disabled → UI falls back to a 5 s poll (same v1 responses).

## Phase 8 — Traffic cutover (customer UI)

- Reverse proxy: `/` → Rust UI; `/api/v1` → Rust; `/api/client`, `/api/application`,
  `/api/admin` → PHP (compat window).
- Exit test: 48 h soak, zero 5xx, error rate ≤ baseline, both tenants verified.
- Rollback: restore the previous Caddy snippet (kept as `caddy.pre-rust.conf`), 10 s reload.

## Phase 9 — Retire PHP surfaces

- Port `/api/application` (58 routes) to Rust; keep a compatibility shim until clients move.
- Stop PHP-FPM for the panel UI; keep PHP containers only for the compat endpoints.
- Exit test: external API client test-suite green against Rust; 72 h with PHP stopped.

## Phase 10 — Delete PHP

- Remove containers, `app/`, `composer.*`, Horizon/Redis payloads, 86 migrations (schema now
  owned by `sqlx/migrations`).
- Exit test: cold start from empty Redis + built binary serves the panel; backup/restore
  drill restores a VM row and its IP.
- Rollback: git tag `pre-delete-php` + a verified DB dump.

## Data continuity rules

1. **No destructive migrations** until Phase 9. Rust reads the existing schema; new tables
   are additive only (`notifications`, `metrics_samples`, `audit_events` v2, `jobs_v2`).
2. `servers.user_id` cascade stays as-is but Rust never relies on it: moves are explicit
   `UPDATE … SET user_id` inside a transaction with an audit row.
3. `memory`/`disk` remain bytes; `status` keeps the transient enum semantics; "running" is
   always derived from Proxmox, never stored.
4. Nightly `mysqldump` before every destructive phase (also closes the gap found during the
   account reset, where a cascade silently removed 7 server rows).

## Known blockers

| # | Blocker | Impact | Mitigation |
|---|---|---|---|
| 1 | Host RAM exhaustion (0.4 GB free, swap 6.8/8) | Rust builds may OOM/thrash | pause VM 103 during builds (owner consent) or cross-compile |
| 2 | No Rust toolchain installed | Phase 2 gate | `rustup` on panel VM (1.5 GB disk available?) |
| 3 | coterm console service is a separate sidecar | console parity deferred | ticket integration only in v1 |
| 4 | Provider MAC filtering on `vmbr0` | new VPS networking must go through NAT rules | network service must not assume direct IPs |
| 5 | Single Proxmox node | no HA/failover testing | document as single-node assumption |

## Timeline honesty

Phase 2–4 is roughly 2–3 weeks of focused work for one engineer; Phase 5–7 another 3–4 weeks;
Phase 8–10 a further 1–2 weeks including soak. This is a **multi-month** migration, not a
single session. Any claim of "done" before Phase 8 soak violates the parity exit criteria in
`FEATURE_PARITY.md`.
