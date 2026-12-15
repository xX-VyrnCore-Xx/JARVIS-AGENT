-- 0003_audit_pairing: tamper-evident audit chain (REQ-SEC-003) and one-time pairing (REQ-IAM-001).
create table security.audit_log (
    seq        bigint primary key check (seq > 0),
    ts_micros  bigint not null,
    actor      text not null,
    action     text not null,
    subject    text not null,
    outcome    text not null,
    prev_hash  bytea not null check (octet_length(prev_hash) = 32),
    hash       bytea not null check (octet_length(hash) = 32)
);

create table security.audit_head (
    singleton boolean primary key default true check (singleton),
    seq       bigint not null,
    hash      bytea not null check (octet_length(hash) = 32)
);
insert into security.audit_head (seq, hash) values (0, '\x0000000000000000000000000000000000000000000000000000000000000000');

-- Append-only: ordinary roles cannot rewrite or drop history. A database superuser still can, which is
-- why verification also checks an HMAC anchor kept outside the database.
create function security.audit_immutable() returns trigger language plpgsql as $$
begin
    raise exception 'security.audit_log is append-only';
end $$;
create trigger audit_no_update_delete before update or delete on security.audit_log
    for each row execute function security.audit_immutable();
create trigger audit_no_truncate before truncate on security.audit_log
    for each statement execute function security.audit_immutable();

create table security.pairing (
    code_hash    bytea primary key check (octet_length(code_hash) = 32),
    principal_id text not null check (principal_id <> ''),
    kind         text not null check (kind in ('owner_device', 'service', 'agent')),
    expires_micros bigint not null,
    used_micros  bigint
);
