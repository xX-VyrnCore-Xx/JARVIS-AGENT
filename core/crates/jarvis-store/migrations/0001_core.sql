-- 0001_core: command ledger, aggregates, ordered events, transactional outbox.
-- Invariants (DATA_ARCHITECTURE): unique(principal_id, command_id), unique(aggregate_id, sequence).
create schema if not exists core;

create table core.aggregate (
    aggregate_id uuid primary key,
    revision     bigint not null check (revision >= 0),
    updated_at   timestamptz not null
);

create table core.event (
    event_id       uuid primary key,
    aggregate_id   uuid not null references core.aggregate (aggregate_id),
    sequence       bigint not null check (sequence >= 1),
    event_type     text not null check (event_type <> ''),
    causation_id   uuid not null,
    classification integer not null check (classification between 1 and 4),
    schema_version integer not null check (schema_version >= 1),
    payload        bytea not null,
    occurred_at    timestamptz not null,
    unique (aggregate_id, sequence)
);

create table core.outbox (
    event_id     uuid primary key references core.event (event_id),
    created_at   timestamptz not null,
    delivered_at timestamptz
);

create table core.command_ledger (
    principal_id  text not null check (principal_id <> ''),
    command_id    uuid not null,
    correlation_id uuid not null,
    command_type  text not null,
    aggregate_id  uuid not null,
    request_digest bytea not null check (octet_length(request_digest) = 32),
    outcome_revision bigint not null check (outcome_revision >= 0),
    outcome_error_class integer,          -- null = applied
    outcome_error_code  text,
    recorded_at   timestamptz not null,
    primary key (principal_id, command_id),
    check ((outcome_error_class is null) = (outcome_error_code is null))
);
