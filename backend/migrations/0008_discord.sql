-- Discord Member Pull — identity, OAuth authorization, destination guilds, recovery jobs.
--
-- Design notes:
--   * One Discord account per Astyrz account (`discord_accounts.user_id` unique) and one
--     Astyrz account per Discord account (`discord_user_id` unique). The second constraint is
--     what prevents the same Discord identity from being claimed by two panel accounts.
--   * OAuth access/refresh tokens are AES-256-GCM ciphertext (`bytea`) produced by
--     `astyrz_auth::SecretBox`. No plaintext token ever reaches a column, a log line or the
--     browser.
--   * Consent is two-layered: the user explicitly authorizes the `guilds.join` capability at
--     link time (`discord_authorizations.consented_at`) and then grants consent per destination
--     guild (`discord_guild_consents`). The pull engine refuses to add a user without both.
--   * A job snapshots its candidate set into `discord_recovery_results` so progress is durable,
--     resumable and auditable even if accounts are disconnected later.

-- ---------------------------------------------------------------- accounts

create table if not exists discord_accounts (
    id              uuid primary key default gen_random_uuid(),
    user_id         uuid        not null references users(id) on delete cascade,
    discord_user_id text        not null,
    username        text        not null,
    global_name     text,
    discriminator   text,
    avatar_hash     text,
    email           text,
    email_verified  boolean     not null default false,
    created_at      timestamptz not null default now(),
    updated_at      timestamptz not null default now(),
    constraint discord_accounts_user_id_key unique (user_id),
    constraint discord_accounts_discord_user_id_key unique (discord_user_id),
    constraint discord_accounts_discord_user_id_chk
        check (discord_user_id ~ '^[0-9]{15,25}$')
);
create index if not exists discord_accounts_username_idx
    on discord_accounts (lower(username));

-- ---------------------------------------------------------------- oauth handshake

-- Short-lived, single-use state + PKCE verifier. Stored server side so a callback can only be
-- completed by a browser that started the flow, and so the verifier is never in a cookie.
create table if not exists discord_oauth_states (
    id                uuid primary key default gen_random_uuid(),
    user_id           uuid        not null references users(id) on delete cascade,
    state_hash        bytea       not null unique,
    pkce_verifier_enc bytea       not null,
    return_path       text        not null default '/account',
    consent_granted   boolean     not null default false,
    created_at        timestamptz not null default now(),
    expires_at        timestamptz not null,
    consumed_at       timestamptz
);
create index if not exists discord_oauth_states_user_idx
    on discord_oauth_states (user_id, created_at desc);
create index if not exists discord_oauth_states_expiry_idx
    on discord_oauth_states (expires_at) where consumed_at is null;

-- ---------------------------------------------------------------- authorization

create table if not exists discord_authorizations (
    id                 uuid primary key default gen_random_uuid(),
    discord_account_id uuid        not null unique
                       references discord_accounts(id) on delete cascade,
    scopes             text[]      not null default '{}',
    token_type         text        not null default 'Bearer',
    access_token_enc   bytea       not null,
    refresh_token_enc  bytea,
    access_expires_at  timestamptz not null,
    refresh_expires_at timestamptz,
    guilds_join        boolean     not null default false,
    consented_at       timestamptz,
    last_refreshed_at  timestamptz,
    revoked_at         timestamptz,
    revoke_reason      text,
    created_at         timestamptz not null default now(),
    updated_at         timestamptz not null default now()
);
create index if not exists discord_authorizations_expiry_idx
    on discord_authorizations (access_expires_at) where revoked_at is null;
create index if not exists discord_authorizations_revoked_idx
    on discord_authorizations (revoked_at) where revoked_at is not null;

-- ---------------------------------------------------------------- destinations and consent

create table if not exists discord_destinations (
    guild_id          text primary key,
    name              text        not null,
    invite_channel_id text,
    enabled           boolean     not null default true,
    created_by        uuid references users(id) on delete set null,
    created_at        timestamptz not null default now(),
    updated_at        timestamptz not null default now(),
    constraint discord_destinations_guild_id_chk check (guild_id ~ '^[0-9]{15,25}$')
);

create table if not exists discord_guild_consents (
    id                 uuid primary key default gen_random_uuid(),
    discord_account_id uuid        not null references discord_accounts(id) on delete cascade,
    guild_id           text        not null references discord_destinations(guild_id) on delete cascade,
    consented_at       timestamptz not null default now(),
    revoked_at         timestamptz,
    unique (discord_account_id, guild_id)
);
create index if not exists discord_guild_consents_guild_idx
    on discord_guild_consents (guild_id) where revoked_at is null;

create table if not exists discord_memberships (
    id                 uuid primary key default gen_random_uuid(),
    discord_account_id uuid        not null references discord_accounts(id) on delete cascade,
    guild_id           text        not null,
    status             text        not null default 'unknown'
                       check (status in ('present', 'joined', 'left', 'absent', 'failed', 'unknown')),
    joined_at          timestamptz,
    last_checked_at    timestamptz,
    last_error         text,
    unique (discord_account_id, guild_id)
);
create index if not exists discord_memberships_guild_idx
    on discord_memberships (guild_id, status);

-- ---------------------------------------------------------------- recovery jobs

create table if not exists discord_recovery_jobs (
    id             uuid primary key default gen_random_uuid(),
    guild_id       text        not null references discord_destinations(guild_id) on delete restrict,
    status         text        not null default 'running'
                   check (status in ('running', 'paused', 'cancelled', 'completed')),
    created_by     uuid references users(id) on delete set null,
    batch_size     integer     not null default 5 check (batch_size between 1 and 25),
    total          integer     not null default 0,
    processed      integer     not null default 0,
    succeeded      integer     not null default 0,
    already_present integer    not null default 0,
    failed         integer     not null default 0,
    skipped        integer     not null default 0,
    last_error     text,
    created_at     timestamptz not null default now(),
    started_at     timestamptz not null default now(),
    finished_at    timestamptz,
    paused_at      timestamptz,
    updated_at     timestamptz not null default now()
);

-- At most one running/paused job per destination: starting twice cannot double-add members or
-- interleave rate-limit budgets.
create unique index if not exists discord_recovery_jobs_active_uniq
    on discord_recovery_jobs (guild_id) where status in ('running', 'paused');
create index if not exists discord_recovery_jobs_created_idx
    on discord_recovery_jobs (created_at desc);

create table if not exists discord_recovery_results (
    id                 uuid primary key default gen_random_uuid(),
    job_id             uuid        not null references discord_recovery_jobs(id) on delete cascade,
    discord_account_id uuid references discord_accounts(id) on delete set null,
    discord_user_id    text        not null,
    username           text,
    status             text        not null default 'pending'
                       check (status in ('pending', 'processing', 'joined', 'already_present',
                                         'failed', 'skipped', 'revoked', 'expired')),
    error_code         text,
    error_message      text,
    attempts           integer     not null default 0,
    next_attempt_at    timestamptz not null default now(),
    processed_at       timestamptz,
    created_at         timestamptz not null default now(),
    unique (job_id, discord_user_id)
);
create index if not exists discord_recovery_results_due_idx
    on discord_recovery_results (job_id, next_attempt_at) where status = 'pending';
create index if not exists discord_recovery_results_status_idx
    on discord_recovery_results (job_id, status);
create index if not exists discord_recovery_results_user_idx
    on discord_recovery_results (discord_user_id);
create index if not exists discord_recovery_results_processing_idx
    on discord_recovery_results (status) where status = 'processing';

-- ---------------------------------------------------------------- audit

create table if not exists discord_audit_logs (
    id                 bigserial primary key,
    actor_id           uuid references users(id) on delete set null,
    actor_role         text,
    action             text        not null,
    job_id             uuid references discord_recovery_jobs(id) on delete set null,
    discord_account_id uuid references discord_accounts(id) on delete set null,
    guild_id           text,
    discord_user_id    text,
    ip                 inet,
    metadata           jsonb       not null default '{}'::jsonb,
    created_at         timestamptz not null default now()
);
create index if not exists discord_audit_logs_created_idx
    on discord_audit_logs (created_at desc);
create index if not exists discord_audit_logs_job_idx
    on discord_audit_logs (job_id, created_at desc);
create index if not exists discord_audit_logs_account_idx
    on discord_audit_logs (discord_account_id, created_at desc);
