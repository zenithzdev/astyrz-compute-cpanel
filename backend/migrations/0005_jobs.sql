-- Durable job queue.
--
-- A job is claimed with one atomic UPDATE … FOR UPDATE SKIP LOCKED, stamped with a lease, and
-- only the lease holder may finish it. A crashed worker therefore cannot strand a job: when the
-- lease expires the same claim query hands it to the next worker.

create table if not exists jobs (
    id               uuid primary key default gen_random_uuid(),
    kind             text not null,
    payload          jsonb not null default '{}'::jsonb,
    idempotency_key  text,
    status           text not null default 'pending',
    priority         integer not null default 100,
    attempts         integer not null default 0,
    max_attempts     integer not null default 5,
    run_at           timestamptz not null default now(),
    lease_owner      text,
    lease_expires_at timestamptz,
    started_at       timestamptz,
    finished_at      timestamptz,
    last_error       text,
    result           jsonb,
    created_by       uuid references users(id) on delete set null,
    created_at       timestamptz not null default now(),
    updated_at       timestamptz not null default now(),
    constraint jobs_status_chk check (status in ('pending', 'running', 'succeeded', 'failed', 'cancelled'))
);

-- Idempotency: enqueueing the same key twice yields one job, not two.
create unique index if not exists jobs_idempotency_uniq
    on jobs (idempotency_key) where idempotency_key is not null;
create index if not exists jobs_due_idx on jobs (priority, run_at) where status = 'pending';
create index if not exists jobs_running_idx on jobs (lease_expires_at) where status = 'running';
create index if not exists jobs_kind_idx on jobs (kind, created_at desc);

create table if not exists job_runs (
    id         bigserial primary key,
    job_id     uuid not null references jobs(id) on delete cascade,
    attempt    integer not null,
    worker     text,
    outcome    text not null,
    error      text,
    duration_ms integer,
    started_at timestamptz not null default now(),
    finished_at timestamptz
);

create index if not exists job_runs_job_idx on job_runs (job_id, started_at desc);

-- Recurring automations. The worker promotes a schedule to a job when it comes due, keyed by
-- (schedule, bucket) so a clock nudge cannot double-fire it.
create table if not exists job_schedules (
    id               uuid primary key default gen_random_uuid(),
    kind             text not null unique,
    payload          jsonb not null default '{}'::jsonb,
    interval_seconds integer not null,
    enabled          boolean not null default true,
    last_enqueued_at timestamptz,
    created_at       timestamptz not null default now()
);

-- Overdue tracking: invoices previously had no way to be flagged as past due.
alter table invoices add column if not exists overdue_at timestamptz;
alter table invoices drop constraint if exists invoices_status_chk;
alter table invoices add constraint invoices_status_chk
    check (status in ('draft', 'open', 'issued', 'overdue', 'paid', 'void'));

create table if not exists notifications (
    id         uuid primary key default gen_random_uuid(),
    user_id    uuid references users(id) on delete cascade,
    kind       text not null,
    title      text not null,
    body       text,
    link       text,
    read_at    timestamptz,
    created_at timestamptz not null default now()
);

create index if not exists notifications_user_idx on notifications (user_id, created_at desc);

insert into job_schedules (kind, interval_seconds) values
    ('billing.expiry_warning', 3600),
    ('billing.renewal_reminder', 3600),
    ('billing.overdue_detection', 3600),
    ('vm.auto_suspend', 1800),
    ('vm.auto_unsuspend', 900),
    ('node.health', 300)
on conflict (kind) do nothing;
