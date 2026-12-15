-- M08: governed agents. A manifest does nothing until the owner approves exactly its digest; runs form
-- a tree that shares one budget; every transition is an event and an audit record.
create table core.agent_manifest (
    agent_id    text    not null check (agent_id ~ '^[a-z][a-z0-9_-]{2,31}$'),
    version     integer not null check (version >= 1),
    digest      text    not null,
    body        text    not null,
    state       text    not null check (state in ('PROPOSED', 'APPROVED', 'REJECTED', 'REVOKED')),
    proposed_by text    not null references security.principal (principal_id),
    decided_by  text    references security.principal (principal_id),
    proposed_at timestamptz not null,
    decided_at  timestamptz,
    primary key (agent_id, version)
);

create table core.agent_run (
    run_id        uuid primary key,
    root_run_id   uuid not null,
    parent_run_id uuid references core.agent_run (run_id),
    agent_id      text not null,
    agent_version integer not null,
    principal_id  text not null references security.principal (principal_id),
    depth         integer not null check (depth between 0 and 3),
    state         text not null check (state in ('CREATED', 'READY', 'RUNNING', 'WAITING', 'SUCCEEDED', 'FAILED', 'CANCELLED')),
    scope_actions text[] not null,
    scope_prefix  text not null,
    deadline_at   timestamptz not null,
    revision      bigint not null default 0,
    created_at   timestamptz not null,
    updated_at   timestamptz not null,
    foreign key (agent_id, agent_version) references core.agent_manifest (agent_id, version)
);
create index agent_run_parent_idx on core.agent_run (parent_run_id);
create index agent_run_root_idx on core.agent_run (root_run_id);

create table core.agent_budget (
    root_run_id  uuid primary key references core.agent_run (run_id),
    tokens_limit bigint not null check (tokens_limit > 0),
    tokens_used  bigint not null default 0,
    tools_limit  bigint not null check (tools_limit > 0),
    tools_used   bigint not null default 0,
    nim_limit    bigint not null check (nim_limit > 0),
    nim_used     bigint not null default 0,
    check (tokens_used between 0 and tokens_limit and tools_used between 0 and tools_limit and nim_used between 0 and nim_limit)
);

create table core.agent_event (
    event_id   bigint generated always as identity primary key,
    run_id     uuid not null references core.agent_run (run_id),
    from_state text,
    to_state   text not null,
    actor      text not null,
    detail     text not null default '',
    at         timestamptz not null
);

create table core.agent_step (
    step_id    bigint generated always as identity primary key,
    run_id     uuid not null references core.agent_run (run_id),
    action     text not null,
    ok         boolean not null,
    authorized boolean not null,
    model_id   text,
    decision   text not null default '',
    detail     text not null default '',
    at         timestamptz not null
);
create index agent_step_run_idx on core.agent_step (run_id, step_id);

create table core.agent_result (
    result_id bigint generated always as identity primary key,
    run_id    uuid not null references core.agent_run (run_id),
    kind      text not null check (kind in ('text', 'file_ref', 'summary')),
    reference text not null default '',
    payload   text not null check (length(payload) <= 4096),
    at        timestamptz not null
);

create table core.agent_resource (
    resource text primary key,
    revision bigint not null,
    holder   uuid not null references core.agent_run (run_id)
);

grant select, insert, update on core.agent_manifest, core.agent_run, core.agent_budget, core.agent_resource to jarvis_core_writer;
grant select, insert on core.agent_event, core.agent_step, core.agent_result to jarvis_core_writer;
