# Discord Member Pull

Astyrz Member Pull recovers a Discord community into a destination guild using **only** Discord's
documented OAuth2 authorization-code flow (`identify`, `email`, `guilds.join`) and the official
[Add Guild Member](https://discord.com/developers/docs/resources/guild#add-guild-member) endpoint.

There is no self-bot, no user-token gateway connection, no scraping and no attempt to bypass
Discord's consent or permission model. A member is added only when **all** of the following are true:

1. the member linked their Discord account in the panel,
2. Discord granted the `guilds.join` scope,
3. the member ticked the link-time consent box,
4. the member granted consent for that specific destination guild,
5. the bot is in that guild with the permissions described below,
6. the member is not already in the guild.

## Architecture

```
backend/crates/astyrz-discord/      (new crate)
  oauth.rs            PKCE (S256), single-use state, authorize URL
  identity.rs         /users/@me, account linking
  tokens.rs           AES-256-GCM token vault, refresh, revocation
  membership.rs       member lookup, Add Guild Member, invites, snowflake validation
  member_pull.rs      durable recovery engine (claim, retry, backoff, rate limits)
  recovery.rs        overview, membership check, CSV report
  audit.rs            Discord audit trail writer
  api.rs              official Discord HTTP API + trait used by tests
  config.rs           env configuration

backend/crates/astyrz-store/src/discord.rs   all SQL for discord_* tables
backend/crates/astyrz-api/src/routes/discord.rs
                                   customer OAuth routes, admin routes, WebSocket
migrations/0008_discord.sql        schema
frontend/src/pages/account-discord.tsx
frontend/src/pages/admin-discord.tsx
mitsuha/src/features/memberpull/   /member-pull commands and panel client
```

The engine runs inside the API process as a background task (one tick every 2 s). It is safe to run
several API instances: each result is claimed with a conditional `UPDATE … status = 'pending'`, so
two workers cannot both add the same member.

## Consent model

Consent has two independent layers and both are required by the candidate snapshot in
`store::discord::create_job`:

* `discord_authorizations.consented_at` — set only when the user ticked the consent box **before**
  the OAuth start. The API rejects `POST /me/discord/oauth/start` without `consent: true` and stores
  the flag with the single-use OAuth state. A callback whose state lacks that flag never grants
  guild-join consent.
* `discord_guild_consents` — one row per (account, destination guild), created by
  `POST /me/discord/consent` and revocable by the same endpoint (`consent: false`).

The dashboard cannot add a user who has not granted both. Such accounts appear in job results as
`skipped` with `consent_required` or `authorization_missing`, so an administrator sees *why*.

## Database

Migration `0008_discord.sql`:

| Table | Purpose |
|---|---|
| `discord_accounts` | one Discord identity per Astyrz user; unique `user_id` and unique `discord_user_id` |
| `discord_oauth_states` | single-use state hash + encrypted PKCE verifier, 10 minute TTL |
| `discord_authorizations` | encrypted access/refresh tokens, scopes, consent, revocation |
| `discord_destinations` | guilds an administrator has enabled for recovery |
| `discord_guild_consents` | explicit per-member, per-guild consent |
| `discord_memberships` | last known membership state per account/guild |
| `discord_recovery_jobs` | durable job + counters; one active job per guild (partial unique index) |
| `discord_recovery_results` | per-member snapshot and outcome, unique `(job_id, discord_user_id)` |
| `discord_audit_logs` | append-only Discord audit trail |

Tokens are `bytea` AES-256-GCM ciphertext produced by `astyrz_auth::SecretBox`. No Discord password
is ever requested or stored. OAuth tokens are never included in an API response or a log line.

## Customer API

| Method | Route | Notes |
|---|---|---|
| `GET` | `/api/v1/me/discord` | link status, scopes, expiry, destinations; no tokens |
| `POST` | `/api/v1/me/discord/oauth/start` | `{consent:true}` required; returns authorize URL |
| `GET` | `/api/v1/discord/oauth/callback` | public; validates state + PKCE, links, redirects |
| `POST` | `/api/v1/me/discord/refresh` | refreshes the access token |
| `POST` | `/api/v1/me/discord/revoke` | revokes at Discord and locally, keeps the link |
| `DELETE` | `/api/v1/me/discord` | disconnects and deletes the linked account |
| `POST` | `/api/v1/me/discord/consent` | `{guild_id, consent}` per-guild consent |

## Administrator API

All routes sit behind `AdminUser` and an explicit permission check.

| Method | Route | Permission |
|---|---|---|
| `GET` | `/api/v1/admin/discord/overview` | `audit:read` |
| `GET` | `/api/v1/admin/discord/stats` | `audit:read` |
| `GET` | `/api/v1/admin/discord/accounts?q=&status=` | `audit:read` |
| `GET` | `/api/v1/admin/discord/jobs` | `audit:read` |
| `GET` | `/api/v1/admin/discord/active?guild_id=` | `audit:read` |
| `GET` | `/api/v1/admin/discord/jobs/{id}` | `audit:read` |
| `GET` | `/api/v1/admin/discord/jobs/{id}/results?status=&q=&limit=&offset=` | `audit:read` |
| `GET` | `/api/v1/admin/discord/jobs/{id}/report.csv` | `audit:read` |
| `POST` | `/api/v1/admin/discord/jobs` | `customer:admin` |
| `POST` | `/api/v1/admin/discord/jobs/{id}/action` | `customer:admin` |
| `POST` | `/api/v1/admin/discord/check` | `customer:admin` |
| `POST` | `/api/v1/admin/discord/invite` | `customer:admin` |
| `GET`/`POST` | `/api/v1/admin/discord/destinations` | `audit:read` / `customer:admin` |
| `DELETE` | `/api/v1/admin/discord/destinations/{guild_id}` | `customer:admin` |
| `GET` | `/api/v1/admin/discord/audit?job_id=&limit=` | `audit:read` |
| `GET` | `/api/v1/admin/discord/ws` | `audit:read` (WebSocket snapshots, 1/s) |

`action` accepts `pause`, `resume` or `cancel` and is idempotent. Deleting a destination with
recovery history disables it instead (the audit trail is preserved).

## Mitsuha commands

`/member-pull` is guild-only and requires Discord `ADMINISTRATOR`; the handler re-checks the
permission because the command mutates state outside Discord.

| Command | Behaviour |
|---|---|
| `/member-pull start [guild]` | starts recovery for this server (or an explicit guild id) |
| `/member-pull status` | progress and counters of the active/latest job |
| `/member-pull pause` | stops claiming new work; in-flight member finishes |
| `/member-pull resume` | continues a paused job |
| `/member-pull cancel` | cancels and skips all pending work |
| `/member-pull stats` | global identity statistics and the job summary |
| `/member-pull check [guild]` | reconciles membership without adding anyone |
| `/member-pull invite` | generates a Discord invite for members who cannot be added |

The bot authenticates to the panel with an administrator API token; it never sees OAuth tokens.

## Engine behaviour

* **Idempotency** — `claim_result` requires `status='pending'`; `finish_result` is a no-op for an
  already-terminal row.
* **Rate limits** — a `429` returns `Retry-After` (header or body) as a retry time, stops the current
  batch and leaves the job running. The next tick resumes after the delay.
* **Backoff** — transport and 5xx failures retry with 5 s, 10 s, 20 s … capped at 15 minutes and
  jittered per result; after `ASTYRZ_DISCORD_MAX_ATTEMPTS` the result is permanently failed.
* **Token refresh** — a token within two minutes of expiry is refreshed transparently. A `401` from
  Add Guild Member forces one refresh and one retry. `invalid_grant` marks the authorization revoked.
* **Pause/cancel** — the job status is re-read before every member, so a pause or cancel takes effect
  within one result.
* **Crash recovery** — on boot, rows left in `processing` return to `pending`, and running jobs with
  no work left are marked completed.
* **Audit** — every start/pause/resume/cancel/check/invite and every terminal member outcome writes
  to `discord_audit_logs`.

## Dashboard

`/admin/discord` (Administration → Discord recovery):

* destination selector and “add server” form,
* eight counters: registered, eligible, joined, already present, pending, failed, revoked, expired,
* start/pause/resume/cancel, membership check and invite generation,
* segmented progress bar animated with `transform` only,
* filterable, searchable member results with durable failure reasons and CSV export,
* account search with consent/revocation state,
* live WebSocket snapshots (auto-reconnect).

The member-facing **Account → Discord** tab explains the scopes, requires an explicit consent
checkbox before OAuth, shows the linked profile, per-guild consent switches, token refresh, revoke
and disconnect.

Design: near-black surfaces, white text, a single bright red accent (`#FF2D2D`) for the primary
Discord action and for failures/revocations. No gradients.

## Deployment

### Discord application

1. Create an application and bot at <https://discord.com/developers/applications>.
2. Add the redirect URI exactly: `${ASTYRZ_PUBLIC_URL}/api/v1/discord/oauth/callback`.
3. Enable `identify`, `email` and `guilds.join` on the OAuth2 page.
4. Invite the bot to every destination guild with at least:
   * `Create Instant Invite` (Add Guild Member and invite creation),
   * `Manage Server` (listing existing guild invites when no channel is configured).
5. Use the **same bot token** for the Astyrz panel and Mitsuha. Member Pull adds members through the
   panel, so the panel's bot must be the bot that is in the guild.

### Astyrz API

```env
DISCORD_CLIENT_ID=...
DISCORD_CLIENT_SECRET=...
DISCORD_BOT_TOKEN=...
DISCORD_REDIRECT_URI=https://panel.example.com/api/v1/discord/oauth/callback
ASTYRZ_DISCORD_BATCH=5
ASTYRZ_DISCORD_MAX_ATTEMPTS=5
```

The process refuses to start if only part of the Discord configuration is present. Migrations run on
boot. The reverse proxy must allow WebSocket upgrades on `/api/v1/admin/discord/ws`. The CSP already
allows `https://cdn.discordapp.com` for avatars.

### Mitsuha

```env
ASTYRZ_API_URL=http://127.0.0.1:8090
ASTYRZ_API_TOKEN=ast_...   # administrator token with "*" (or customer:admin + audit:read)
```

A token over plain HTTP is rejected unless the host is loopback.

### Create the bot's API token

Account → API tokens → create with the `*` scope (or explicitly `customer:admin`, `audit:read`).
The token is shown once; store it in the Mitsuha environment, never in the repository.

## Tests

Run:

```bash
cd backend
export TEST_DATABASE_URL=postgres://astyrz:***@127.0.0.1:5432/astyrz_test
cargo test -p astyrz-discord --lib
cargo test -p astyrz-discord --test member_pull_engine -- --test-threads=1
cargo test -p astyrz-store --test discord_store -- --test-threads=1
cargo test -p astyrz-api
cargo check --workspace

cd ../frontend && npm run build
cd /root/mitsuha && cargo test --lib
```

The live-database tests truncate only a database whose name contains `test`.

Covered: PKCE RFC 7636 vector, state single-use, duplicate-link rejection, token sealing, token
refresh, revocation, job snapshot eligibility, already-present members, 403 failure, 429 retry and
batch stop, expired authorization, joined members, pause/resume/cancel idempotency, cancellation of
pending work, CSV escaping, API 503/consent/permission enforcement and response redaction.

## Privacy

* The requested scopes are the minimum needed; no message content is requested.
* The member can revoke at Discord, revoke locally, withdraw per-guild consent, or disconnect and
  delete the link.
* Disconnecting deletes the account, authorization, consents and memberships; historical job results
  keep the Discord id but lose the account link.
* OAuth credentials never leave encrypted storage and are never logged or returned to JavaScript.
