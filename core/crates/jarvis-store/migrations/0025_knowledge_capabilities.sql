-- M10: temporal knowledge graph with provenance and scoped retrieval; versioned capabilities that are
-- learned from verified runs, scanned, tested, measured against a baseline and approved by the owner.
create table core.kg_entity (
    entity_id  uuid primary key,
    etype      text not null check (etype in ('person','organization','place','project','document','concept','event')),
    label      text not null check (label <> '' and length(label) <= 200),
    scope      text not null check (scope in ('public','workspace','memory','private')),
    created_at timestamptz not null
);
create table core.kg_alias (
    entity_id uuid not null references core.kg_entity (entity_id),
    alias     text not null check (alias <> ''),
    primary key (entity_id, alias)
);
create table core.kg_source (
    source_id    uuid primary key,
    uri          text not null check (uri <> ''),
    content_hash text not null check (content_hash ~ '^[0-9a-f]{64}$'),
    scope        text not null check (scope in ('public','workspace','memory','private')),
    acquired_at  timestamptz not null
);
create table core.kg_claim (
    claim_id          uuid primary key,
    subject_id        uuid not null references core.kg_entity (entity_id),
    predicate         text not null,
    object_id         uuid not null references core.kg_entity (entity_id),
    confidence        double precision not null check (confidence between 0 and 1),
    valid_from        timestamptz not null,
    valid_to          timestamptz,
    recorded_at       timestamptz not null,
    scope             text not null check (scope in ('public','workspace','memory','private')),
    state             text not null check (state in ('CANDIDATE','PROMOTED','SUPERSEDED','CONTESTED','REJECTED')),
    generated         boolean not null default false,
    promoted_at       timestamptz,
    promoted_by       text references security.principal (principal_id),
    supersedes        uuid references core.kg_claim (claim_id),
    contradiction_set uuid,
    check (valid_to is null or valid_to > valid_from),
    check (not (generated and promoted_at is not null))
);
create index kg_claim_subject_idx on core.kg_claim (subject_id, predicate);
create index kg_claim_object_idx on core.kg_claim (object_id);
create table core.kg_evidence (
    claim_id     uuid not null references core.kg_claim (claim_id),
    source_id    uuid not null references core.kg_source (source_id),
    excerpt_hash text not null check (excerpt_hash ~ '^[0-9a-f]{64}$'),
    primary key (claim_id, source_id, excerpt_hash)
);

create table core.capability (
    name         text not null check (name ~ '^[a-z][a-z0-9_.-]{2,47}$'),
    version      integer not null check (version >= 1),
    kind         text not null check (kind in ('procedure','tool')),
    state        text not null check (state in ('PROPOSED','APPROVED','ACTIVE','SUPERSEDED','REVOKED','REJECTED')),
    summary      text not null,
    prerequisites text not null default '',
    limits       text not null default '',
    permissions  text[] not null default '{}',
    code         text,
    code_hash    text,
    workspace    text,
    scan_ok      boolean,
    scan_findings text not null default '',
    tests_passed integer not null default 0,
    tests_failed integer not null default 0,
    rollback_to  integer,
    attestation  text,
    approved_by  text references security.principal (principal_id),
    created_by   text not null references security.principal (principal_id),
    created_at   timestamptz not null,
    updated_at   timestamptz not null,
    primary key (name, version)
);
create table core.capability_source (
    name    text not null,
    version integer not null,
    kind    text not null check (kind in ('run','feedback')),
    ref     text not null,
    primary key (name, version, kind, ref),
    foreign key (name, version) references core.capability (name, version)
);
create table core.capability_dep (
    name        text not null,
    version     integer not null,
    dep_name    text not null,
    min_version integer not null check (min_version >= 1),
    primary key (name, version, dep_name),
    foreign key (name, version) references core.capability (name, version)
);
create table core.capability_case (
    name         text not null,
    version      integer not null,
    case_id      text not null,
    baseline_ok  boolean not null,
    candidate_ok boolean not null,
    security_ok  boolean not null,
    primary key (name, version, case_id),
    foreign key (name, version) references core.capability (name, version)
);
create table core.capability_event (
    event_id bigint generated always as identity primary key,
    name     text not null,
    version  integer not null,
    action   text not null,
    actor    text not null,
    at       timestamptz not null
);

grant select, insert, update on core.kg_claim, core.capability to jarvis_core_writer;
grant select, insert on core.kg_entity, core.kg_alias, core.kg_source, core.kg_evidence,
    core.capability_source, core.capability_dep, core.capability_case, core.capability_event to jarvis_core_writer;
grant update on core.capability_case to jarvis_core_writer;
