-- 0014: inference accounting (REQ-INF-002, REQ-ANA-001/002, REQ-CST-002).
create schema if not exists inference;

-- Every outbound attempt (including retries) takes one row here BEFORE dispatch; the rolling-window
-- limit is evaluated against this table under an advisory lock, so it holds across processes.
create table inference.attempt (
    attempt_id uuid primary key,
    provider   text not null check (provider in ('local', 'nim', 'claude')),
    request_id text not null check (length(request_id) between 1 and 128),
    at         timestamptz not null
);
create index attempt_provider_at on inference.attempt (provider, at desc);

create table inference.limit_state (
    provider       text primary key check (provider in ('nim')),
    owner_cap      integer not null check (owner_cap between 1 and 39),
    provider_cap   integer check (provider_cap between 1 and 1000),
    cooldown_until timestamptz
);
insert into inference.limit_state (provider, owner_cap) values ('nim', 35);

-- Immutable price revisions, nano-USD per token. Rows are never updated or deleted.
create table inference.price_revision (
    revision_id    uuid primary key,
    provider       text not null check (provider in ('claude')),
    model_id       text not null,
    effective_from timestamptz not null,
    observed_at    timestamptz not null,
    source_url     text not null check (source_url like 'https://%'),
    input_nano     bigint not null check (input_nano >= 0),
    output_nano    bigint not null check (output_nano >= 0),
    cache_read_nano  bigint check (cache_read_nano >= 0),
    cache_write_nano bigint check (cache_write_nano >= 0),
    unique (provider, model_id, effective_from)
);
create function inference.immutable() returns trigger language plpgsql as
$$ begin raise exception 'inference.price_revision is immutable'; end $$;
create trigger price_revision_immutable before update or delete on inference.price_revision
    for each row execute function inference.immutable();

create table inference.budget (
    singleton            boolean primary key default true check (singleton),
    mode                 text not null default 'free_only' check (mode in ('free_only', 'claude_opt_in')),
    monthly_limit_nano   bigint not null default 0 check (monthly_limit_nano >= 0),
    per_request_limit_nano bigint not null default 0 check (per_request_limit_nano >= 0),
    revision             integer not null default 0,
    period_start         timestamptz not null default date_trunc('month', now()),
    reserved_nano        bigint not null default 0 check (reserved_nano >= 0),
    spent_nano           bigint not null default 0 check (spent_nano >= 0),
    claude_model         text,
    enabled_by           text references security.principal (principal_id)
);
insert into inference.budget (singleton) values (true);

create table inference.reservation (
    reservation_id uuid primary key,
    attempt_id     uuid not null unique,
    amount_nano    bigint not null check (amount_nano > 0),
    state          text not null check (state in ('reserved', 'settled', 'released')),
    created_at     timestamptz not null,
    closed_at      timestamptz
);

-- One row per attempt: replays are ignored, unknown counts stay NULL.
create table inference.usage (
    attempt_id     uuid primary key,
    request_id     text not null,
    provider       text not null check (provider in ('local', 'nim', 'claude')),
    model_id       text not null,
    agent_id       text,
    task_id        uuid,
    started_at     timestamptz not null,
    ended_at       timestamptz not null,
    outcome        text not null check (outcome in ('completed', 'cancelled', 'failed', 'incomplete', 'rate_limited')),
    input_tokens   bigint check (input_tokens >= 0),
    output_tokens  bigint check (output_tokens >= 0),
    cache_read_tokens  bigint check (cache_read_tokens >= 0),
    cache_write_tokens bigint check (cache_write_tokens >= 0),
    source         text not null check (source in ('provider_reported', 'local_tokenizer', 'estimated', 'unknown')),
    price_revision uuid references inference.price_revision (revision_id),
    billed_nano    bigint check (billed_nano >= 0),
    calculated_nano bigint check (calculated_nano >= 0),
    latency_ms     integer not null check (latency_ms >= 0)
);
create index usage_started on inference.usage (started_at);

grant usage on schema inference to jarvis_core_writer;
grant select, insert, update on inference.attempt, inference.limit_state, inference.budget,
    inference.reservation, inference.usage to jarvis_core_writer;
grant select, insert on inference.price_revision to jarvis_core_writer;
