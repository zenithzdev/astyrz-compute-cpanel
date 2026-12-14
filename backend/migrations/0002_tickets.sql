-- Support tickets.
--
-- A ticket belongs to exactly one customer; staff never create tickets on a customer's behalf
-- (they reply inside one). `server_id` is optional and, when present, is validated against the
-- caller's own inventory in the API layer so a ticket cannot be attached to someone else's VM.

create table if not exists tickets (
    id          uuid primary key default gen_random_uuid(),
    customer_id uuid not null references users(id) on delete cascade,
    server_id   uuid references vms(id) on delete set null,
    subject     text not null,
    department  text not null default 'technical',
    priority    text not null default 'normal',
    status      text not null default 'open',
    created_at  timestamptz not null default now(),
    updated_at  timestamptz not null default now(),
    closed_at   timestamptz,
    constraint tickets_department_chk check (department in ('technical', 'billing', 'network', 'abuse')),
    constraint tickets_priority_chk   check (priority in ('low', 'normal', 'high', 'urgent')),
    constraint tickets_status_chk     check (status in ('open', 'answered', 'customer_reply', 'closed'))
);

create index if not exists tickets_customer_idx on tickets (customer_id, created_at desc);
create index if not exists tickets_status_idx on tickets (status, created_at desc);

create table if not exists ticket_messages (
    id          bigserial primary key,
    ticket_id   uuid not null references tickets(id) on delete cascade,
    author_id   uuid references users(id) on delete set null,
    author_role text not null,
    body        text not null,
    created_at  timestamptz not null default now(),
    constraint ticket_messages_role_chk check (author_role in ('customer', 'staff'))
);

create index if not exists ticket_messages_ticket_idx on ticket_messages (ticket_id, created_at);
