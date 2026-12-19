# Rust architecture

**Decision:** modular monolith, one binary + one worker binary, domain-oriented modules,
layered so HTTP never contains business rules. Not microservices — the workload (single
Proxmox node, 7–100 VMs) does not justify the operational cost.

```
backend/
  Cargo.toml                 # workspace
  crates/
    astyrz-api/              # axum app: routers, extractors, handlers (thin)
    astyrz-core/             # domain: services, state machines, resource math
    astyrz-store/            # sqlx repositories, migrations, transactions
    astyrz-proxmox/          # Proxmox VE client (reqwest, task polling)
    astyrz-events/           # SSE bus + redis pub/sub fanout
    astyrz-worker/           # tokio workers: provisioning, backups, sync, rollup
    astyrz-shared/           # config, errors, telemetry, ids, time
  migrations/                # sqlx migrations (existing schema preserved)
```

## Layering rule (enforced by module privacy, not convention)

```
HTTP handler (astyrz-api)      ← auth, parse, validate, map errors
      ↓ calls
Service (astyrz-core)          ← business rules, state transitions, resource math
      ↓ calls
Repository (astyrz-store)      ← SQL only, returns typed structs
      ↓
PostgreSQL/MySQL + external Proxmox API
```

`astyrz-core` does **not** depend on `axum`. It is unit-testable without a server, which is
where the resource/billing maths gets tested.

## Stack and why

| Choice | Reason |
|---|---|
| `axum` 0.8 + `tower` | typed extractors, middleware without magic, first-class SSE/WS |
| `tokio` | async runtime used by everything below |
| `sqlx` (MySQL, compile-time checked) | same DB as Convoy; no ORM surprises; `query!` verified at build |
| `serde` | contracts; `#[serde(deny_unknown_fields)]` on inputs |
| `tracing` + `tracing-subscriber` (JSON) | structured logs, request ids |
| `reqwest` | Proxmox client, bounded pool |
| `redis` (deadpool-redis) | queue, pub/sub for SSE fanout, rate-limit counters |
| `argon2` | password hashing (Convoy-compatible reset path) |
| `secrecy` | secrets never `Debug`-printed |
| `argon2`/`sha2` | API keys stored as sha256, compared constant-time |
| `axum-extra` SSE | server-sent events for state/metrics/task progress |

No ORM, no diesel, no actix. No GraphQL. No microservices.

## Module boundaries (`astyrz-core`)

| Module | Responsibility |
|---|---|
| `auth` | sessions, API keys, password policy, throttling counters |
| `authz` | ownership/role checks as pure functions + extractor |
| `compute` | server CRUD, power state machine, lifecycle transitions |
| `provision` | build/reinstall pipeline, template resolution, ISO handling |
| `resources` | **all allocation maths** (integer maths, see below) |
| `network` | IPAM pools, assignments, MAC/IP bookkeeping |
| `storage` | backups, snapshots, limits |
| `monitor` | metric sampling, rollups, thresholds → notifications |
| `notifications` | persistent inbox + fanout |
| `audit` | append-only audit log writer |
| `settings` | system + per-user settings |
| `users` | accounts, admin operations |

## Resource maths (server-side only)

All quantities are integer:

```rust
pub struct Bytes(u64);      // memory, disk, bandwidth
pub struct Millicores(u32); // cpu: 1000 = 1 vCPU
pub struct Cents(i64);      // money, minor units, never f64
```

```rust
pub struct Allocation { pub used: Bytes, pub total: Bytes, pub reserved: Bytes }
impl Allocation {
    pub fn available(&self) -> Bytes { ... }        // saturating_sub
    pub fn percent(&self, part: Bytes) -> u8 { ... } // round-half-up, 0..=100
}
```

Rules:
* percentage is computed once, in Rust, and returned as an integer (`u8`) — the UI never
  divides.
* overcommit is an explicit policy value per node (`cpu_overcommit`, `ram_overcommit`),
  never an implicit consequence of float rounding.
* money: `Cents(i64)`, multiply/divide with `checked_*`, rounding at the boundary only.

## Authentication model

* **Browser:** opaque session id in the backwards-compatible `astyrz_session` cookie
  (HttpOnly, SameSite=Lax, Secure when `ASTYRZ_COOKIE_SECURE=1`), with a server-side PostgreSQL
  session row and `expires_at`.
* **API:** `Authorization: Bearer astyrz_<prefix>_<secret>`; only `sha256(secret)` is stored;
  lookup by prefix, constant-time compare, `last_used_at` updated lazily.
* **CSRF:** double-submit token on cookie-auth routes (`X-CSRF-Token` header), not required
  for bearer requests.
* Every handler that touches a server resolves it through `OwnedServer(id)` which returns
  `404` (not `403`) for foreign servers — no existence leak.

## Realtime: SSE, not WS (v1)

SSE is one-directional, which is all the panel needs (server state, metrics, task progress,
notifications). It survives proxies better than WS and needs no custom framing.

```
GET /api/v1/events            → text/event-stream
  event: server.state         data: {"id":8,"state":"running"}
  event: task.progress        data: {"task":"reinstall","server":8,"pct":42}
  event: metrics              data: {"server":8,"cpu":12,"ram":48}
  event: notification         data: {"id":41,"kind":"backup.failed"}
```

Fanout: worker/API publishes to Redis `astyrz.events`; each API instance subscribes and
filters per subscriber's authorized server set. Connection cap per user (4) to bound memory.
Heartbeat every 20 s; client reconnects with `Last-Event-ID`.

Console stays WebSocket — it is bidirectional and already served by coterm.

## Workers

Single `astyrz-worker` binary, N supervised loop tasks:

| Task | Cadence | Guarantees |
|---|---|---|
| `provision` | queue | per-server advisory lock (`GET_LOCK`) = Convoy's `LocksPerSubject` |
| `node_sync` | 5 min | idempotent upsert |
| `backup_watch` | queue + poll | resumable, deadline-based |
| `usage_rollup` | 5 min | exactly-once per bucket (unique key) |
| `metric_sample` | 30 s | bounded write rate, retention 30 d |
| `prune` | daily | bounded batches |

Retries: exponential backoff with jitter, max 5 attempts, dead-letter table on failure.
Idempotency: every job carries an `idempotency_key`; duplicate keys are no-ops.

## Observability

* JSON logs via `tracing`, one line per request: `request_id`, `route`, `status`,
  `duration_ms`, `user_id`, `error_code`.
* `GET /health` → liveness only (`{"status":"ok"}`), no internals.
* `GET /ready` → DB + Redis reachability, 503 when not ready.
* `GET /metrics` → Prometheus text format, bound to localhost by default.

## Config

12-factor via env, typed with `envy`/`config`, validated at boot and fail-fast:

```
DATABASE_URL, REDIS_URL, PROXMOX_URL, PROXMOX_TOKEN, APP_URL, SESSION_SECRET,
RUST_LOG, PORT, WORKER_CONCURRENCY, METRICS_RETENTION_DAYS
```
Secrets are `SecretString`; the process refuses to start if `DATABASE_URL` or
`SESSION_SECRET` is missing, and refuses production start with `RUST_LOG=debug` on secrets.
