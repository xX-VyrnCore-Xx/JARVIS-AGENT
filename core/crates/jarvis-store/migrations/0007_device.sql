-- 0007_device: remote devices bound to a principal by the SHA-256 fingerprint of their TLS
-- certificate (REQ-IAM-001, REQ-DEP-002). A device exists only after redeeming a one-time pairing code.
create table security.device (
    fingerprint  bytea primary key check (octet_length(fingerprint) = 32),
    principal_id text not null references security.principal (principal_id),
    paired_at    timestamptz not null,
    revoked_at   timestamptz
);
create index device_principal_idx on security.device (principal_id);

grant select, insert, update on security.device to jarvis_security_writer;
grant select on security.device to jarvis_core_writer;
