-- Astyrz Compute — initial schema.
-- PostgreSQL 14+. No extensions beyond pgcrypto (gen_random_uuid) so it runs on a stock
-- managed instance.

create extension if not exists pgcrypto;

-- ---------------------------------------------------------------- identity

create table users (
    id                uuid primary key default gen_random_uuid(),
    email             text        not null,
    email_verified_at timestamptz,
    password_hash     text        not null,
    role              text        not null check (role in ('customer','admin')),
    status            text        not null default 'active'
                                  check (status in ('active','suspended','banned')),
    display_name      text,
    company           text,
    plan_id           uuid,
    totp_secret_enc   bytea,
    totp_enabled      boolean     not null default false,
    totp_recovery_hashes text[],
    failed_logins     integer     not null default 0,
    locked_until      timestamptz,
    last_login_at     timestamptz,
    timezone          text        not null default 'UTC',
    created_at        timestamptz not null default now(),
    updated_at        timestamptz not null default now()
);
create unique index users_email_lower_uniq on users (lower(email));
create index users_plan_idx on users (plan_id);

create table sessions (
    id           uuid primary key default gen_random_uuid(),
    user_id      uuid        not null references users(id) on delete cascade,
    token_hash   bytea       not null unique,
    csrf_token   text        not null,
    ip           inet,
    user_agent   text,
    created_at   timestamptz not null default now(),
    last_seen_at timestamptz not null default now(),
    expires_at   timestamptz not null,
    revoked_at   timestamptz
);
create index sessions_user_idx on sessions (user_id) where revoked_at is null;
create index sessions_expiry_idx on sessions (expires_at);

create table api_tokens (
    id           uuid primary key default gen_random_uuid(),
    user_id      uuid        not null references users(id) on delete cascade,
    name         text        not null,
    prefix       text        not null,
    token_hash   bytea       not null unique,
    scopes       text[]      not null default '{}',
    created_at   timestamptz not null default now(),
    expires_at   timestamptz,
    last_used_at timestamptz,
    revoked_at   timestamptz
);
create index api_tokens_user_idx on api_tokens (user_id) where revoked_at is null;

create table ssh_keys (
    id          uuid primary key default gen_random_uuid(),
    user_id     uuid        not null references users(id) on delete cascade,
    name        text        not null,
    public_key  text        not null,
    fingerprint text        not null,
    created_at  timestamptz not null default now(),
    unique (user_id, fingerprint)
);

create table login_events (
    id         bigserial primary key,
    user_id    uuid references users(id) on delete set null,
    email      text,
    ip         inet,
    user_agent text,
    success    boolean     not null,
    reason     text,
    created_at timestamptz not null default now()
);
create index login_events_user_idx on login_events (user_id, created_at desc);

create table verification_tokens (
    id         uuid primary key default gen_random_uuid(),
    user_id    uuid        not null references users(id) on delete cascade,
    kind       text        not null check (kind in ('email_verify','password_reset','email_change')),
    token_hash bytea       not null unique,
    expires_at timestamptz not null,
    used_at    timestamptz,
    created_at timestamptz not null default now()
);
create index verification_tokens_user_idx on verification_tokens (user_id, kind);

create table notifications (
    id         uuid primary key default gen_random_uuid(),
    user_id    uuid        not null references users(id) on delete cascade,
    kind       text        not null,
    title      text        not null,
    body       text        not null,
    read_at    timestamptz,
    created_at timestamptz not null default now()
);
create index notifications_user_idx on notifications (user_id, created_at desc);

-- ---------------------------------------------------------------- plans

create table plans (
    id              uuid primary key default gen_random_uuid(),
    slug            text    not null unique,
    name            text    not null,
    cpu_cores       integer,
    ram_mib         integer,
    disk_gib        integer,
    bandwidth_mbps  integer,
    ipv4_count      integer,
    ipv6_count      integer,
    max_vms         integer,
    snapshot_limit  integer,
    backup_limit    integer,
    price_cents     integer not null default 0,
    currency        text    not null default 'EUR',
    is_active       boolean not null default true,
    created_at      timestamptz not null default now()
);

alter table users
    add constraint users_plan_fk foreign key (plan_id) references plans(id) on delete set null;

-- ---------------------------------------------------------------- infrastructure

create table nodes (
    id                 uuid primary key default gen_random_uuid(),
    name               text not null unique,
    api_url            text not null,
    api_token_id       text not null,
    api_token_secret   bytea not null,          -- AES-256-GCM, never returned to clients
    tls_verify         boolean not null default true,
    enabled            boolean not null default true,
    status             text not null default 'unknown'
                       check (status in ('online','offline','unknown')),
    last_seen_at       timestamptz,
    pve_version        text,
    cpu_cores          integer,
    memory_bytes       bigint,
    storage_bytes      bigint,
    storage_used_bytes bigint,
    created_at         timestamptz not null default now(),
    updated_at         timestamptz not null default now()
);

create table os_templates (
    id            uuid primary key default gen_random_uuid(),
    slug          text not null unique,
    name          text not null,
    family        text not null check (family in ('ubuntu','debian','rocky','almalinux','windows','other')),
    pve_vmid      integer,
    node_id       uuid references nodes(id) on delete set null,
    requires_cloudinit boolean not null default true,
    min_disk_gib  integer not null default 10,
    is_active     boolean not null default true,
    sort_order    integer not null default 0,
    notes         text
);

-- ---------------------------------------------------------------- VMs

create table vms (
    id             uuid primary key default gen_random_uuid(),
    node_id        uuid not null references nodes(id) on delete restrict,
    vmid           integer not null,
    customer_id    uuid references users(id) on delete set null,
    plan_id        uuid references plans(id) on delete set null,
    name           text not null,
    hostname       text,
    state          text not null default 'unknown'
                   check (state in ('running','stopped','paused','suspended','unknown')),
    last_status_at timestamptz,
    vcpus          integer not null default 1,
    memory_mib     integer not null default 1024,
    disk_gib       integer not null default 10,
    ostemplate     text,
    imported_from  text,
    notes          text,
    created_at     timestamptz not null default now(),
    updated_at     timestamptz not null default now(),
    unique (node_id, vmid)
);
create index vms_customer_idx on vms (customer_id);
create unique index vms_hostname_uniq on vms (lower(hostname)) where hostname is not null;

create table vm_ips (
    id          uuid primary key default gen_random_uuid(),
    vm_id       uuid not null references vms(id) on delete cascade,
    address     inet not null,
    prefix_len  smallint not null,
    family      smallint not null check (family in (4,6)),
    is_primary  boolean not null default false,
    gateway     inet,
    rdns        text,
    created_at  timestamptz not null default now(),
    unique (address)
);
create unique index vm_ips_primary_uniq on vm_ips (vm_id, family) where is_primary;

-- ---------------------------------------------------------------- operations

create table operations (
    id              uuid primary key default gen_random_uuid(),
    kind            text not null,
    vm_id           uuid references vms(id) on delete cascade,
    node_id         uuid references nodes(id) on delete set null,
    customer_id     uuid references users(id) on delete set null,
    actor_id        uuid references users(id) on delete set null,
    state           text not null default 'queued'
                    check (state in ('queued','running','succeeded','failed','cancelled')),
    attempts        integer not null default 0,
    max_attempts    integer not null default 3,
    idempotency_key text unique,
    pve_upid        text,
    payload         jsonb not null default '{}'::jsonb,
    result          jsonb,
    error_code      text,
    error_message   text,
    next_attempt_at timestamptz not null default now(),
    timeout_at      timestamptz,
    created_at      timestamptz not null default now(),
    started_at      timestamptz,
    finished_at     timestamptz
);
create index operations_state_idx on operations (state, next_attempt_at);
create index operations_vm_idx on operations (vm_id, created_at desc);
-- One in-flight destructive operation per VM. Power actions are covered by this too,
-- which is what stops a double-click from issuing two starts.
create unique index operations_one_active_per_vm
    on operations (vm_id)
    where state in ('queued','running');

create table snapshots (
    id          uuid primary key default gen_random_uuid(),
    vm_id       uuid not null references vms(id) on delete cascade,
    name        text not null,
    description text,
    snaptime    timestamptz,
    created_at  timestamptz not null default now(),
    unique (vm_id, name)
);

create table backups (
    id            uuid primary key default gen_random_uuid(),
    vm_id         uuid not null references vms(id) on delete cascade,
    storage       text not null,
    volid         text,
    size_bytes    bigint,
    status        text not null default 'queued'
                  check (status in ('queued','running','ok','failed','deleted')),
    kind          text not null default 'manual' check (kind in ('manual','scheduled')),
    operation_id  uuid references operations(id) on delete set null,
    error_message text,
    created_at    timestamptz not null default now(),
    completed_at  timestamptz,
    expires_at    timestamptz
);
create index backups_vm_idx on backups (vm_id, created_at desc);

create table backup_schedules (
    id             uuid primary key default gen_random_uuid(),
    vm_id          uuid not null references vms(id) on delete cascade,
    storage        text not null,
    interval_hours integer not null default 24 check (interval_hours between 1 and 720),
    retention_days integer not null default 7 check (retention_days between 1 and 365),
    enabled        boolean not null default true,
    last_run_at    timestamptz,
    next_run_at    timestamptz not null default now(),
    created_at     timestamptz not null default now(),
    unique (vm_id)
);

-- ---------------------------------------------------------------- platform

create table announcements (
    id           uuid primary key default gen_random_uuid(),
    title        text not null,
    body         text not null,
    level        text not null default 'info' check (level in ('info','warning','critical')),
    active       boolean not null default true,
    published_at timestamptz not null default now(),
    expires_at   timestamptz
);

create table audit_logs (
    id          bigserial primary key,
    actor_id    uuid references users(id) on delete set null,
    actor_role  text,
    action      text not null,
    target_type text,
    target_id   text,
    ip          inet,
    request_id  text,
    metadata    jsonb not null default '{}'::jsonb,
    created_at  timestamptz not null default now()
);
create index audit_logs_actor_idx on audit_logs (actor_id, created_at desc);
create index audit_logs_target_idx on audit_logs (target_type, target_id, created_at desc);
create index audit_logs_time_idx on audit_logs (created_at desc);
