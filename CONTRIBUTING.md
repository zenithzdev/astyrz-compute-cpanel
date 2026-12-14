# Contributing

Thanks for improving ASTYRZ Compute. This document keeps contributions reviewable and safe for
operators who run the panel in production.

## Ground rules

1. **Never commit customer data.** No database dumps, uploads, sessions, logs, `.env` files or
   screenshots of real accounts. `.gitignore` covers the usual paths; check `git status`.
2. **Never break tenant isolation.** Any new query that returns customer-visible rows must be
   scoped by the owner and re-checked in the handler.
3. **No new privilege in the browser.** Authorisation decisions live server-side; hiding a button
   is not access control.
4. **No shelling out to `qm`, `pct`, `ssh` or `sudo`** from application code. Hypervisor work goes
   through `astyrz-proxmox`.
5. **Do not fake success.** If a feature cannot complete, return an error and record the state;
   inventing a success path is a bug.

## Development setup

```bash
git clone <repo> && cd astyrz

# backend
cd backend
export DATABASE_URL=postgres://astyrz:astyrz@127.0.0.1:5432/astyrz_dev
cargo build
cargo test            # integration tests skip without TEST_DATABASE_URL

# frontend
cd ../frontend
npm install
npm run dev           # proxies /api to 127.0.0.1:8090
```

Requirements: Rust stable, Node 20+, PostgreSQL 14+.

## Code layout

* `backend/crates/astyrz-store` — every SQL statement in the product.
* `backend/crates/astyrz-api` — HTTP routing, extractors, handlers, background jobs.
* `backend/crates/astyrz-proxmox` — the only crate that talks to a hypervisor.
* `backend/crates/astyrz-core` — pure domain logic, unit-tested without I/O.
* `frontend/src` — React panel; `pages/server` holds the per-VM tabs.

## Tests

* `cargo test --release` must stay green (144 tests at the time of writing, plus DB-backed tests
  when `TEST_DATABASE_URL` is set).
* Frontend checks live in `frontend/scripts/check-*.cjs` and drive a real browser through
  Playwright against a running panel.
* A bug fix needs a test that fails before the fix.

## Migrations

* Add migrations as `backend/migrations/NNNN_name.sql`; they must be additive.
* Migrations run automatically at service start; never edit one that has shipped — add a new one.
* Never run migrations against a production database from a development branch.

## Pull requests

* One logical change per PR, with a short description of the failure mode it fixes.
* Include the output of `cargo test --release` (and the browser check you ran) in the description.
* Never include generated files (`target/`, `dist/`, `node_modules/`).

## Security issues

Follow `SECURITY.md`; do not open a public issue.
