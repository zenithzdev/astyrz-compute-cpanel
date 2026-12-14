-- Billing: invoices, payments, renewals, service requests.
--
-- Money is stored as integer minor units (cents) plus an ISO-4217 currency. There are no
-- floating point amounts anywhere in this schema: a rounding error in an invoice is a bug the
-- customer sees.

create table if not exists billing_settings (
    id                boolean primary key default true,
    currency          text not null default 'EUR',
    tax_rate_bp       integer not null default 0,   -- basis points: 1900 = 19.00 %
    tax_label         text not null default 'VAT',
    invoice_prefix    text not null default 'AST',
    next_invoice_seq  bigint not null default 1,
    company_name      text not null default 'Astyrz Compute',
    company_address   text,
    company_tax_id    text,
    payment_terms_days integer not null default 7,
    updated_at        timestamptz not null default now(),
    constraint billing_settings_singleton check (id),
    constraint billing_settings_tax_chk check (tax_rate_bp between 0 and 10000),
    constraint billing_settings_terms_chk check (payment_terms_days between 0 and 120)
);

insert into billing_settings (id) values (true) on conflict (id) do nothing;

-- Service lifecycle lives on the VM row: what was sold has an expiry, not just a power state.
alter table vms add column if not exists expires_at     timestamptz;
alter table vms add column if not exists billing_state  text not null default 'active';
alter table vms add column if not exists billing_cycle  text not null default 'monthly';
alter table vms add column if not exists suspended_at   timestamptz;
do $$ begin
    alter table vms add constraint vms_billing_state_chk
        check (billing_state in ('active', 'suspended', 'cancelled'));
exception when duplicate_object then null; end $$;
do $$ begin
    alter table vms add constraint vms_billing_cycle_chk
        check (billing_cycle in ('monthly', 'quarterly', 'yearly'));
exception when duplicate_object then null; end $$;

create table if not exists invoices (
    id             uuid primary key default gen_random_uuid(),
    number         text not null unique,
    customer_id    uuid not null references users(id) on delete cascade,
    status         text not null default 'open',
    currency       text not null,
    subtotal_cents bigint not null default 0,
    tax_rate_bp    integer not null default 0,
    tax_cents      bigint not null default 0,
    total_cents    bigint not null default 0,
    amount_paid_cents bigint not null default 0,
    issued_at      timestamptz not null default now(),
    due_at         timestamptz not null,
    paid_at        timestamptz,
    notes          text,
    created_at     timestamptz not null default now(),
    updated_at     timestamptz not null default now(),
    constraint invoices_status_chk check (status in ('draft', 'open', 'paid', 'void')),
    constraint invoices_money_chk  check (subtotal_cents >= 0 and tax_cents >= 0 and total_cents >= 0),
    constraint invoices_tax_chk    check (tax_rate_bp between 0 and 10000)
);

create index if not exists invoices_customer_idx on invoices (customer_id, issued_at desc);
create index if not exists invoices_status_idx   on invoices (status, due_at);

create table if not exists invoice_items (
    id               bigserial primary key,
    invoice_id       uuid not null references invoices(id) on delete cascade,
    server_id        uuid references vms(id) on delete set null,
    description      text not null,
    quantity         integer not null default 1,
    unit_price_cents bigint not null,
    amount_cents     bigint not null,
    period_start     timestamptz,
    period_end       timestamptz,
    constraint invoice_items_amount_chk check (amount_cents >= 0 and quantity > 0)
);

create index if not exists invoice_items_invoice_idx on invoice_items (invoice_id);

-- A payment is a fact about money that arrived. It is only ever created server side.
create table if not exists payments (
    id            uuid primary key default gen_random_uuid(),
    invoice_id    uuid not null references invoices(id) on delete restrict,
    customer_id   uuid not null references users(id) on delete cascade,
    amount_cents  bigint not null,
    currency      text not null,
    method        text not null,
    provider      text,
    provider_ref  text,
    reference     text,
    status        text not null default 'succeeded',
    recorded_by   uuid references users(id) on delete set null,
    metadata      jsonb not null default '{}'::jsonb,
    created_at    timestamptz not null default now(),
    constraint payments_status_chk check (status in ('pending', 'succeeded', 'failed', 'refunded')),
    constraint payments_method_chk check (method in ('manual', 'gateway', 'credit')),
    constraint payments_amount_chk check (amount_cents > 0)
);

create index if not exists payments_invoice_idx  on payments (invoice_id);
create index if not exists payments_customer_idx on payments (customer_id, created_at desc);
-- the same gateway transaction must never be applied twice
create unique index if not exists payments_provider_ref_uniq
    on payments (provider, provider_ref) where provider_ref is not null;

create table if not exists refunds (
    id           uuid primary key default gen_random_uuid(),
    payment_id   uuid not null references payments(id) on delete restrict,
    amount_cents bigint not null,
    reason       text,
    created_by   uuid references users(id) on delete set null,
    created_at   timestamptz not null default now(),
    constraint refunds_amount_chk check (amount_cents > 0)
);

-- What each invoice actually covered, so a renewal has a history rather than a drifting date.
create table if not exists service_renewals (
    id           bigserial primary key,
    server_id    uuid not null references vms(id) on delete cascade,
    invoice_id   uuid references invoices(id) on delete set null,
    period_start timestamptz not null,
    period_end   timestamptz not null,
    amount_cents bigint not null default 0,
    created_at   timestamptz not null default now()
);

create index if not exists service_renewals_server_idx on service_renewals (server_id, created_at desc);

create table if not exists service_requests (
    id          uuid primary key default gen_random_uuid(),
    customer_id uuid not null references users(id) on delete cascade,
    server_id   uuid not null references vms(id) on delete cascade,
    kind        text not null,
    details     jsonb not null default '{}'::jsonb,
    status      text not null default 'pending',
    note        text,
    decided_by  uuid references users(id) on delete set null,
    decided_at  timestamptz,
    created_at  timestamptz not null default now(),
    constraint service_requests_kind_chk   check (kind in ('upgrade', 'downgrade', 'cancel')),
    constraint service_requests_status_chk check (status in ('pending', 'approved', 'rejected', 'withdrawn'))
);

create index if not exists service_requests_status_idx   on service_requests (status, created_at desc);
create index if not exists service_requests_customer_idx on service_requests (customer_id, created_at desc);
