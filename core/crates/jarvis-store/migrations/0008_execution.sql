-- 0008_execution: minimal run/task/attempt/effect kernel (REQ-CORE-004, REQ-RUN-004, REQ-IAM-002).
-- Every effect is journaled as INTENT before it is attempted, so a crash leaves a durable trace that
-- is reconciled by observation instead of being blindly repeated. Fencing tokens stop stale workers.
create schema if not exists execution;
create sequence execution.fence_seq;

create table execution.run (
    run_id       uuid primary key,
    principal_id text not null references security.principal (principal_id),
    state        text not null check (state in ('ACTIVE', 'CANCELLED', 'SUCCEEDED', 'FAILED')),
    revision     bigint not null default 0,
    created_at   timestamptz not null,
    updated_at   timestamptz not null
);

create table execution.task (
    task_id      uuid primary key,
    run_id       uuid not null references execution.run (run_id),
    kind         text not null check (kind <> ''),
    state        text not null check (state in
        ('READY', 'LEASED', 'RUNNING', 'RETRY_WAIT', 'SUCCEEDED', 'FAILED', 'CANCELLED', 'UNKNOWN_EFFECT')),
    revision     bigint not null default 0,
    attempts     integer not null default 0,
    max_attempts integer not null check (max_attempts between 1 and 10),
    created_at   timestamptz not null,
    updated_at   timestamptz not null
);
create index task_claim_idx on execution.task (created_at, task_id) where state in ('READY', 'RETRY_WAIT');

create table execution.attempt (
    attempt_id    uuid primary key,
    task_id       uuid not null references execution.task (task_id),
    number        integer not null,
    worker_id     text not null check (worker_id <> ''),
    fencing_token bigint not null unique,
    lease_until   timestamptz not null,
    state         text not null check (state in ('ACTIVE', 'SUCCEEDED', 'FAILED', 'EXPIRED', 'CANCELLED')),
    created_at    timestamptz not null,
    unique (task_id, number)
);

create table execution.effect (
    effect_id       uuid primary key,
    attempt_id      uuid not null references execution.attempt (attempt_id),
    task_id         uuid not null references execution.task (task_id),
    idempotency_key text not null check (idempotency_key <> ''),
    state           text not null check (state in ('INTENT', 'CONFIRMED', 'UNKNOWN', 'ABSENT')),
    recorded_at     timestamptz not null,
    resolved_at     timestamptz,
    unique (task_id, idempotency_key)
);

grant usage on schema execution to jarvis_core_writer;
grant select, insert, update on all tables in schema execution to jarvis_core_writer;
grant usage on sequence execution.fence_seq to jarvis_core_writer;
grant select on security.principal to jarvis_core_writer;
