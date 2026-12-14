# Astyrz Control Plane — frontend

New UI for the Astyrz panel. It is served additively at **`/next/`** on the existing domain,
uses the **existing session** and the **existing Convoy API**, and leaves the legacy React
app and every Laravel route untouched.

* **URL:** https://cpanel.astyrz.com/next/
* **Stack:** Vite + React 18 + TypeScript + React Router (hash) + Lucide. No UI framework,
  no chart library, no state library.
* **Bundle:** ~315 KB JS (88 KB gzip), 26 KB CSS (6 KB gzip).
* **Design:** `#080808` canvas, `#101010` sidebar, `#141414` cards, `#262626` hairlines,
  `#FF3B30` accent, 6 px radii, Inter fallback stack, 150–220 ms motion.

## Real data only

| Surface | Source |
|---|---|
| Session / identity | existing Laravel session, `window.ConvoyUser` injected by `app.blade.php` |
| Fleet + live state | `GET /api/client/servers`, `GET /api/client/servers/{id}/state` (admin uses `/api/admin/servers`) |
| Server detail | `GET /api/client/servers/{id}/details`, `/backups`, `/settings/*` |
| Power / rename / reinstall / backups / boot order / DNS | existing `PATCH`/`POST`/`PUT` endpoints with CSRF |
| Admin | `/api/admin/overview`, `/servers`, `/users`, `/nodes`, `/address-pools`, `/locations`, `/tokens` |
| Console | `POST /create-console-session` (direct Proxmox noVNC/xterm ticket) |

Pages with no backend (Files, Schedules, Databases, Billing, Activity) show **honest empty
states** and explain what is missing. No mock infrastructure data is rendered anywhere.

## Develop / build

```bash
npm install
npm run dev        # http://localhost:5173, proxies need same origin (use deploy for auth)
npm run build      # dist/
```

## Deploy

The deploy script builds and copies `dist/` to `/var/www/convoy/public/next/` on the panel VM:

```bash
ASTYRZ_HOST=root@panel.example.com ./scripts/deploy.sh
```

Caddy serves it through an **additive** handler in `dockerfiles/caddy/Caddyfile-production`:

```caddyfile
    handle /next/* {
        root * /var/www/public
        try_files {path} /next/index.html
        file_server
    }
```

The file is reloaded without dropping connections (`caddy reload`). The previous Caddyfile
is kept as `Caddyfile-production.bak-<timestamp>` on the VM and inside the container.

## Rollback

```bash
ASTYRZ_HOST=root@panel.example.com ./scripts/rollback.sh
```

Removes `/next` and restores the previous Caddyfile, then reloads. The legacy panel is
unaffected either way; the `/next` route is additive.

## Verification

```bash
npm run test:e2e   # Playwright: login, every page, server tabs, 390 px, customer isolation
```

Last run: legacy `/` 200, new UI 200, zero console/page errors, zero failed requests,
customer sees 3 servers and a foreign server id returns “Server not found”.

## Known gaps (intentional)

* Console connects directly to the Proxmox node (self-signed TLS) until the WebSocket proxy
  exists.
* Sessions are still bcrypt + no MFA; Argon2id and TOTP belong to the Rust auth phase.
* Activity, files, schedules, databases and billing have no backend; their pages say so.
* A small fixed “New control plane” link is injected into the legacy Blade shell
  (`resources/views/app.blade.php`, backup kept) so the new UI is discoverable.
