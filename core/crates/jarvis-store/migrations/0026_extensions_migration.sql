-- M11: extension registry with staged, owner-approved, rollback-able versions; migration seal.
alter table core.core_lease add column sealed boolean not null default false;

create table core.extension_version (
    ext_id        text not null,
    version       text not null,
    state         text not null check (state in ('STAGED','TESTED','PENDING','ACTIVE','SUPERSEDED','QUARANTINED','REJECTED')),
    api_min       integer not null,
    api_max       integer not null,
    artifact_hash text not null check (artifact_hash ~ '^[0-9a-f]{64}$'),
    artifact      bytea not null check (length(artifact) <= 1048576),
    permissions   text[] not null,
    granted       text[] not null default '{}',
    memory_mb     integer not null,
    cpu_ms        integer not null,
    network       boolean not null,
    entrypoint    text not null,
    rollback_safe boolean not null,
    test_ok       boolean,
    prior_version text,
    reason        text not null default '',
    approved_by   text references security.principal (principal_id),
    created_at    timestamptz not null,
    updated_at    timestamptz not null,
    primary key (ext_id, version)
);
create unique index extension_one_active on core.extension_version (ext_id) where state = 'ACTIVE';
create table core.extension_dep (
    ext_id      text not null,
    version     text not null,
    dep_id      text not null,
    min_version text not null,
    primary key (ext_id, version, dep_id),
    foreign key (ext_id, version) references core.extension_version (ext_id, version)
);
grant select, insert, update on core.extension_version to jarvis_core_writer;
grant select, insert on core.extension_dep to jarvis_core_writer;
