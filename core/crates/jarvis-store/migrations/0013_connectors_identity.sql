-- 0013: connector registry (REQ-CTX-003, REQ-PRV-005) and the persistent identity (REQ-VIS-001).
create schema if not exists integration;

create table integration.connector (
    connector_id     uuid primary key,
    host             text not null check (host ~ '^[a-z0-9]([a-z0-9.-]*[a-z0-9])?$' and length(host) <= 253),
    port             integer not null check (port between 1 and 65535),
    purposes         text[] not null check (cardinality(purposes) between 1 and 16),
    max_class        text not null check (max_class in ('public', 'internal', 'sensitive')),
    retention_notice text not null check (length(retention_notice) between 20 and 4000),
    notice_digest    bytea not null check (octet_length(notice_digest) = 32),
    created_at       timestamptz not null,
    enabled_at       timestamptz,
    enabled_by       text references security.principal (principal_id),
    unique (host, port)
);

create table core.identity (
    singleton    boolean primary key default true check (singleton),
    revision     bigint not null,
    display_name text not null check (length(display_name) between 1 and 80),
    tone         text not null check (length(tone) <= 500),
    preferences  text not null check (length(preferences) <= 4000),
    approved_by  text not null references security.principal (principal_id),
    updated_at   timestamptz not null
);

grant usage on schema integration to jarvis_core_writer;
grant select, insert, update on integration.connector to jarvis_core_writer;
grant select, insert, update on core.identity to jarvis_core_writer;
