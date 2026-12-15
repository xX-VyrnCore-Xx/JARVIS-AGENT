-- 0002_security: principals and default-deny policy rules (REQ-IAM-002, REQ-IAM-003, REQ-SEC-001).
create schema if not exists security;

create table security.principal (
    principal_id text primary key check (principal_id <> ''),
    kind         text not null check (kind in ('owner_device', 'service', 'agent')),
    created_at   timestamptz not null,
    revoked_at   timestamptz
);

create table security.rule (
    rule_id      bigint generated always as identity primary key,
    principal_id text not null references security.principal (principal_id),
    action       text not null check (action <> ''),   -- exact match on command_type; no wildcards
    effect       text not null check (effect in ('allow', 'deny')),
    revision     bigint not null,
    created_at   timestamptz not null,
    unique (principal_id, action, effect)
);

create table security.policy_state (
    singleton boolean primary key default true check (singleton),
    revision  bigint not null
);
insert into security.policy_state (revision) values (0);
