-- 0020: connector accounts (REQ-INTG-002, REQ-INTG-005, REQ-GOOG-101, REQ-GOOG-104) and a sync ledger
-- (REQ-INTG-003). The imported client configuration and the tokens are sealed at rest; neither is ever
-- returned over the API or written to the audit chain.
create table core.connector_account (
    provider          text not null check (provider in ('google')),
    principal_id      text not null references security.principal (principal_id),
    state             text not null check (state in
                        ('UNCONFIGURED', 'AUTHORIZING', 'CONNECTED', 'DEGRADED', 'REAUTH_REQUIRED', 'DISCONNECTED', 'REVOKED')),
    client_sealed     bytea,
    tokens_sealed     bytea,
    granted_scopes    text not null default '',
    requested_scopes  text not null default '',
    access_expires_at timestamptz,
    scope_revision    bigint not null default 0,
    detail            text not null default '' check (length(detail) <= 200),
    revision          bigint not null default 1,
    created_at        timestamptz not null,
    updated_at        timestamptz not null,
    primary key (provider, principal_id)
);

-- One row per external event ever ingested: a duplicate delivery cannot ingest twice, and the cursor
-- moves with the event in the same transaction.
create table core.sync_event (
    provider     text not null,
    principal_id text not null,
    external_id  text not null check (external_id <> '' and length(external_id) <= 200),
    stream       text not null,
    ingested_at  timestamptz not null,
    primary key (provider, principal_id, external_id)
);
create table core.sync_cursor (
    provider     text not null,
    principal_id text not null,
    stream       text not null,
    cursor       text not null check (length(cursor) <= 500),
    updated_at   timestamptz not null,
    primary key (provider, principal_id, stream)
);

grant select, insert, update, delete on core.connector_account to jarvis_core_writer;
grant select, insert on core.sync_event to jarvis_core_writer;
grant select, insert, update on core.sync_cursor to jarvis_core_writer;
