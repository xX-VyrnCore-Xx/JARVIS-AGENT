-- 0010: scoped capability tokens with delegation (REQ-IAM-003) and one-time approvals (REQ-IAM-004).
create table security.capability (
    token_id        uuid primary key,
    holder          text not null references security.principal (principal_id),
    issuer          text not null references security.principal (principal_id),
    parent_id       uuid references security.capability (token_id),
    actions         text[] not null check (cardinality(actions) between 1 and 64),
    resource_prefix text not null,
    origin          text not null check (origin in ('any', 'local', 'remote')),
    issued_at       timestamptz not null,
    expires_at      timestamptz not null check (expires_at > issued_at),
    revoked_at      timestamptz
);
create index capability_holder_idx on security.capability (holder);

create table security.approval (
    approval_id     uuid primary key,
    principal_id    text not null references security.principal (principal_id),
    action          text not null check (action <> ''),
    target          text not null,
    params_digest   bytea not null check (octet_length(params_digest) = 32),
    policy_revision bigint not null,
    nonce_hash      bytea not null check (octet_length(nonce_hash) = 32),
    issued_at       timestamptz not null,
    expires_at      timestamptz not null check (expires_at > issued_at),
    consumed_at     timestamptz
);

grant select, insert, update on security.capability, security.approval to jarvis_security_writer;
grant select on security.capability to jarvis_core_writer;
grant select, update on security.approval to jarvis_core_writer;
