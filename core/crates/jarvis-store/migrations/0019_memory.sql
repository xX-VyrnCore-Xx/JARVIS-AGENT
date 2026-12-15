-- 0019: memory records (REQ-MEM-001..004, REQ-LIFE-001, REQ-LIFE-004, REQ-RET-002).
-- Content is sealed at rest. Provenance and scope are mandatory columns; secrets are not storable
-- (no 'secret' class). A deleted memory leaves only a tombstone carrying its id.
create table core.memory (
    memory_id      uuid primary key,
    principal_id   text not null references security.principal (principal_id),
    mtype          text not null check (mtype in
                     ('working', 'episodic', 'semantic', 'procedural', 'prospective', 'user', 'project', 'operational', 'reflective')),
    scope          text not null check (scope ~ '^(global|(conversation|project|task):[A-Za-z0-9._-]{1,64})$'),
    classification text not null check (classification in ('public', 'internal', 'sensitive')),
    content        bytea not null,
    source_kind    text not null check (source_kind in ('owner_stated', 'conversation', 'tool_run', 'inferred', 'imported')),
    source_ref     text not null check (source_ref <> '' and length(source_ref) <= 200),
    confirmed      boolean not null,
    confidence     real check (confidence between 0 and 1),
    valid_from     timestamptz not null,
    valid_until    timestamptz,
    retention_days integer check (retention_days between 1 and 3650),
    expires_at     timestamptz,
    revision       bigint not null default 1,
    created_at     timestamptz not null,
    updated_at     timestamptz not null
);
create index memory_principal_scope_idx on core.memory (principal_id, scope);

-- Earlier contents of a corrected memory (version history); removed together with the memory.
create table core.memory_revision (
    memory_id uuid not null references core.memory (memory_id) on delete cascade,
    revision  bigint not null,
    content   bytea not null,
    reason    text not null check (length(reason) <= 200),
    at        timestamptz not null,
    primary key (memory_id, revision)
);

alter table core.tombstone drop constraint tombstone_kind_check;
alter table core.tombstone add constraint tombstone_kind_check check (kind in ('run', 'memory'));

grant select, insert, update, delete on core.memory to jarvis_core_writer;
grant select, insert, delete on core.memory_revision to jarvis_core_writer;
