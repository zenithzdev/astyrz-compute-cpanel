-- 0011: per-server IP allowlist.
-- Entries listed here are pushed into the guest (nftables allow set + fail2ban ignoreip/unban)
-- and into the node's fail2ban, so a customer can never lock themselves out with a typo.
create table if not exists vm_allowlist (
    id          uuid primary key default gen_random_uuid(),
    vm_id       uuid not null references vms(id) on delete cascade,
    cidr        text not null,
    note        text,
    created_by  uuid references users(id) on delete set null,
    created_at  timestamptz not null default now(),
    unique (vm_id, cidr)
);

create index if not exists vm_allowlist_vm_idx on vm_allowlist (vm_id);
