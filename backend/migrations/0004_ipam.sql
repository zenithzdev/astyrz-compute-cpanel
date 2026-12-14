-- IP address management.
--
-- `ip_addresses` is the allocation ledger: one row per usable address (IPv4) or per /64 block
-- (IPv6). Status is the single source of truth; `vm_ips` stays as the per-VM view the server
-- network tab reads, and is written in the same transaction so the two cannot drift.

create table if not exists ip_pools (
    id          uuid primary key default gen_random_uuid(),
    name        text not null unique,
    cidr        cidr not null,
    family      smallint not null,
    gateway     inet,
    dns         text[] not null default '{}',
    vlan        integer,
    node_id     uuid references nodes(id) on delete set null,
    is_public   boolean not null default true,
    notes       text,
    ipv6_next   bigint not null default 0,
    created_at  timestamptz not null default now(),
    constraint ip_pools_family_chk check (family in (4, 6))
);

create table if not exists ip_addresses (
    id          uuid primary key default gen_random_uuid(),
    pool_id     uuid not null references ip_pools(id) on delete cascade,
    address     inet not null,
    prefix_len  smallint not null,
    status      text not null default 'free',
    vm_id       uuid references vms(id) on delete set null,
    customer_id uuid references users(id) on delete set null,
    rdns        text,
    note        text,
    assigned_at timestamptz,
    created_at  timestamptz not null default now(),
    constraint ip_addresses_status_chk check (status in ('free', 'assigned', 'reserved', 'blocked'))
);

-- The duplicate-prevention guarantee: one row per address, enforced by the database.
create unique index if not exists ip_addresses_addr_uniq on ip_addresses (address);
create index if not exists ip_addresses_pool_status_idx on ip_addresses (pool_id, status);
create index if not exists ip_addresses_vm_idx on ip_addresses (vm_id);
create index if not exists ip_addresses_customer_idx on ip_addresses (customer_id);

create table if not exists ip_assignments (
    id          bigserial primary key,
    address_id  uuid not null references ip_addresses(id) on delete cascade,
    vm_id       uuid references vms(id) on delete set null,
    customer_id uuid references users(id) on delete set null,
    action      text not null,
    actor_id    uuid references users(id) on delete set null,
    note        text,
    created_at  timestamptz not null default now(),
    constraint ip_assignments_action_chk check (action in ('assign', 'release', 'reserve', 'block', 'unblock'))
);

create index if not exists ip_assignments_addr_idx on ip_assignments (address_id, created_at desc);

create table if not exists ip_requests (
    id          uuid primary key default gen_random_uuid(),
    customer_id uuid not null references users(id) on delete cascade,
    server_id   uuid not null references vms(id) on delete cascade,
    count       integer not null default 1,
    reason      text,
    status      text not null default 'pending',
    note        text,
    decided_by  uuid references users(id) on delete set null,
    decided_at  timestamptz,
    created_at  timestamptz not null default now(),
    constraint ip_requests_status_chk check (status in ('pending', 'approved', 'rejected', 'withdrawn')),
    constraint ip_requests_count_chk check (count between 1 and 16)
);

create index if not exists ip_requests_status_idx on ip_requests (status, created_at desc);
create index if not exists ip_requests_customer_idx on ip_requests (customer_id, created_at desc);
