-- 0017: tool runs (REQ-EXE-001, REQ-EXE-003, REQ-EXE-006, REQ-TOOL-002).
-- A run records what was proposed and what happened, never file content or arguments: only the
-- parameter digest, the target path and the sha256 the verifier must observe.
create table core.tool_run (
    run_id        uuid primary key,
    principal_id  text not null references security.principal (principal_id),
    tool          text not null check (tool <> ''),
    target        text not null check (target <> ''),
    params_digest bytea not null check (octet_length(params_digest) = 32),
    risk          text not null check (risk in ('low', 'medium', 'high')),
    state         text not null check (state in
                    ('WAITING_APPROVAL', 'READY', 'RUNNING', 'VERIFYING', 'SUCCEEDED', 'FAILED', 'CANCELLED', 'UNKNOWN_EFFECT')),
    revision      bigint not null default 1,
    expect_sha256 text check (expect_sha256 ~ '^[0-9a-f]{64}$'),   -- what the postcondition must observe
    result_sha256 text check (result_sha256 ~ '^[0-9a-f]{64}$'),
    detail        text check (length(detail) <= 200),
    created_at    timestamptz not null,
    updated_at    timestamptz not null
);
create index tool_run_principal_idx on core.tool_run (principal_id, created_at desc);
create index tool_run_open_idx on core.tool_run (state) where state in ('RUNNING', 'VERIFYING');

-- Durable event per transition; a transition and its event commit together.
create table core.tool_run_event (
    run_id     uuid not null references core.tool_run (run_id) on delete cascade,
    seq        bigint not null,
    from_state text,
    to_state   text not null,
    at         timestamptz not null,
    primary key (run_id, seq)
);

grant select, insert, update on core.tool_run to jarvis_core_writer;
grant select, insert on core.tool_run_event to jarvis_core_writer;
