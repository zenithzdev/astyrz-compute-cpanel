# Astyrz Compute API v1

Base: `https://panel.example.com/api/v1` · JSON only · `Authorization: Bearer …` or session
cookie + `X-Astyrz-CSRF`.

## Conventions

* **Errors** — one shape, always:
```json
{ "error": { "code": "RESOURCE_LIMIT_EXCEEDED",
             "message": "This VPS exceeds the node's available memory.",
             "request_id": "01J8Z…", "fields": { "memory": ["…"] } } }
```
`fields` only for validation (422). No stack traces, SQL, or paths in any response.
* **Status codes** — 200 ok · 201 created · 204 deleted · 400 malformed · 401 unauthenticated ·
  403 authenticated but not allowed · 404 missing *or foreign* (never leak existence) ·
  409 conflict/state · 422 validation · 429 throttled (`Retry-After`) · 500 internal.
* **Pagination** — cursor based: `?limit=50&cursor=…` → `{ "data": [...], "next_cursor": "…" }`.
  Never offset paging (unstable under inserts).
* **Filtering/sorting** — `?state=running&node=1&sort=-created_at`.
* **Idempotency** — mutating posts accept `Idempotency-Key`; replays return the first result.
* **Request id** — `X-Request-Id` echoed on every response and in logs.
* **Money** — integer cents, `{"amount": 1200, "currency": "USD"}`.

## Session & identity

| Method | Path | Notes |
|---|---|---|
| POST | `/auth/login` | `{email,password}` → sets `__Host-astyrz_sid`; 429 after 6 fails |
| POST | `/auth/logout` | revokes session server-side |
| GET | `/me` | `{id,email,name,role,created_at}` |
| GET | `/account/security` | sessions list, API keys (never the secret) |
| GET | `/account/notifications` | paginated inbox |
| POST | `/account/notifications/{id}/read` | — |

## Servers

| Method | Path | Notes |
|---|---|---|
| GET | `/servers` | tenant-scoped list (admin sees all with `?all=1`) |
| POST | `/servers` | admin/provision only; idempotency-key required |
| GET | `/servers/{id}` | detail: node, template, ips, limits |
| PATCH | `/servers/{id}` | name, description |
| DELETE | `/servers/{id}` | async, returns 202 + task id |
| GET | `/servers/{id}/resources` | **allocation maths computed in Rust** |
| GET | `/servers/{id}/metrics?range=1h\|6h\|24h\|7d\|30d` | sampled series |
| GET | `/servers/{id}/network` | ips, mac, gateway, rate limits |
| GET | `/servers/{id}/storage` | disks, usage, backups footprint |
| POST | `/servers/{id}/start` \| `stop` \| `restart` \| `shutdown` | idempotent power ops |
| POST | `/servers/{id}/reinstall` | `{template_id}` → 202 |
| POST | `/servers/{id}/suspend` \| `/unsuspend` | admin |
| POST | `/servers/{id}/console` | → `{ticket, ws_url, expires_at}` |
| GET/PUT | `/servers/{id}/boot-order` | — |
| GET/POST/DELETE | `/servers/{id}/iso` | mount/unmount |
| GET/POST/DELETE | `/servers/{id}/backups` | list/create/delete |
| POST | `/servers/{id}/backups/{b}/restore` | 202 + task |

`GET /servers/{id}/resources` response — the contract the UI depends on:

```json
{
  "server_id": 8,
  "cpu": { "cores": 4, "allocated_millicores": 4000, "used_percent": 12 },
  "memory": { "allocated_bytes": 8589934592, "used_bytes": 4123456789,
              "used_percent": 48, "limit_bytes": 8589934592 },
  "disk": { "allocated_bytes": 107374182400, "used_bytes": 40802189312,
            "used_percent": 38, "limit_bytes": 107374182400 },
  "bandwidth": { "used_bytes": 0, "limit_bytes": null },
  "status": "running",
  "limits": { "snapshots": 3, "backups": 3, "bandwidth": null },
  "node": { "id": 1, "name": "zenith", "location": "main" }
}
```

## Admin

| Method | Path | Notes |
|---|---|---|
| GET | `/admin/users` · POST · PATCH `/{id}` · DELETE | suspend, role, reset password |
| GET | `/admin/servers` | every server, any tenant |
| GET | `/admin/nodes` | capacity + live Proxmox status |
| POST | `/admin/nodes` · PATCH · DELETE | + `POST /admin/nodes/{id}/sync` |
| GET/POST | `/admin/ip-pools` (+ `/{id}/addresses`) | IPAM |
| GET/POST | `/admin/templates`, `/admin/template-groups` | image catalogue |
| GET/POST/DELETE | `/admin/isos` | ISO library |
| GET | `/admin/settings` · PATCH | system settings |
| GET | `/admin/audit` | append-only audit log |
| GET | `/admin/system` | node health, queue depth, worker liveness |
| POST | `/admin/system/jobs/{id}/retry` | dead-letter retry |

## Realtime

| Method | Path | Notes |
|---|---|---|
| GET | `/events` | SSE; events below; `Last-Event-ID` resume |

```
event: server.state      { "id": 8, "state": "running", "at": "2026-12-02T05:10:00Z" }
event: task.progress     { "task": "reinstall", "server": 8, "pct": 42, "step": "unpacking" }
event: metrics           { "server": 8, "cpu": 12, "ram": 48, "disk": 38 }
event: notification      { "id": 41, "kind": "backup.failed", "title": "Backup failed" }
event: heartbeat         { "t": 1764650000 }
```

## Operational

| Method | Path | Auth |
|---|---|---|
| GET | `/health` | none, `{"status":"ok"}` only |
| GET | `/ready` | none, 503 when deps down |
| GET | `/metrics` | loopback only (Prometheus) |
| GET | `/openapi.json` | none — full spec, generated by `utoipa` |

## Compatibility with Convoy (during migration)

`/api/client/*` (24) and `/api/application/*` (58) remain served by PHP until Phase 9.
The Rust service also exposes a **shim** for the 24 client routes during parallel-run so the
new UI can be validated while old clients keep working:

```
Convoy:  GET /api/client/servers          → Astyrz: GET /api/v1/servers
Convoy:  PATCH /api/client/servers/{id}/state {state:"start"} → POST /api/v1/servers/{id}/start
```

The shim is temporary, lives in `astyrz-api/src/compat/`, and is deleted when the PHP app is
retired. It is *not* used by the Astyrz frontend — that talks v1 only.
