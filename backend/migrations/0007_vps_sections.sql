-- Per-section server state: credentials, DNS, firewall, ISOs, rescue, customer schedules.
--
-- The panel never stores a plaintext root password. `password_enc` is sealed with the panel key
-- and is only opened for the owning customer on an explicit reveal, which is audited.

create table if not exists vm_credentials (
    vm_id          uuid primary key references vms(id) on delete cascade,
    username       text not null default 'root',
    password_enc   bytea,
    known          boolean not null default false,
    source         text not null default 'reinstall',
    updated_at     timestamptz not null default now(),
    constraint vm_credentials_source_chk check (source in ('reinstall', 'manual', 'generated', 'rescue'))
);

create table if not exists vm_dns (
    vm_id         uuid primary key references vms(id) on delete cascade,
    nameservers   text[] not null default '{}',
    search_domain text,
    updated_at    timestamptz not null default now(),
    applied_at    timestamptz,
    applied_error text
);

create table if not exists firewall_rules (
    id        uuid primary key default gen_random_uuid(),
    vm_id     uuid not null references vms(id) on delete cascade,
    pve_pos   integer,
    direction text not null default 'in',
    action    text not null default 'ACCEPT',
    proto     text not null default 'tcp',
    source    text,
    dest      text,
    dport     text,
    sport     text,
    comment   text,
    enabled   boolean not null default true,
    created_by uuid references users(id) on delete set null,
    created_at timestamptz not null default now(),
    constraint firewall_direction_chk check (direction in ('in', 'out')),
    constraint firewall_action_chk check (action in ('ACCEPT', 'DROP', 'REJECT')),
    constraint firewall_proto_chk check (proto in ('tcp', 'udp', 'icmp', 'icmpv6', 'any'))
);

create index if not exists firewall_rules_vm_idx on firewall_rules (vm_id, created_at);

-- Operator-approved installation media, per node and storage.
create table if not exists allowed_isos (
    id         uuid primary key default gen_random_uuid(),
    node_name  text not null,
    storage    text not null,
    volid      text not null unique,
    label      text,
    enabled    boolean not null default true,
    created_at timestamptz not null default now()
);

create table if not exists vm_rescue (
    vm_id         uuid primary key references vms(id) on delete cascade,
    active        boolean not null default false,
    iso_volid     text,
    boot_order    text,
    password_enc  bytea,
    enabled_at    timestamptz,
    disabled_at   timestamptz
);

-- Customer-owned schedules. Execution goes through the durable job queue.
create table if not exists vm_schedules (
    id          uuid primary key default gen_random_uuid(),
    vm_id       uuid not null references vms(id) on delete cascade,
    created_by  uuid references users(id) on delete set null,
    kind        text not null,
    time_of_day text,
    weekday     smallint,
    timezone    text not null default 'UTC',
    enabled     boolean not null default true,
    last_run_at timestamptz,
    last_status text,
    created_at  timestamptz not null default now(),
    constraint vm_schedules_kind_chk check (kind in ('reboot', 'shutdown', 'start', 'backup')),
    constraint vm_schedules_weekday_chk check (weekday is null or (weekday between 0 and 6))
);

create index if not exists vm_schedules_vm_idx on vm_schedules (vm_id);
