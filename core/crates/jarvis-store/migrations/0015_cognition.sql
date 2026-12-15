-- 0015: reflection with reviewed improvements (REQ-COG-004) and owner controls on identity (REQ-IDN-004).
create schema if not exists cognition;

create table cognition.reflection (
    reflection_id uuid primary key,
    run_id        uuid references execution.run (run_id) on delete set null,
    outcome       text not null check (outcome in ('succeeded', 'failed', 'unknown', 'partial')),
    note          text not null check (length(note) between 1 and 2000),
    created_at    timestamptz not null
);

-- A candidate improvement is only a proposal. It can be approved solely by an owner who names the
-- regression test that covers it; nothing here changes code, weights or policy by itself.
create table cognition.improvement (
    improvement_id uuid primary key,
    reflection_id  uuid not null references cognition.reflection (reflection_id) on delete cascade,
    proposal       text not null check (length(proposal) between 1 and 2000),
    state          text not null default 'proposed' check (state in ('proposed', 'approved', 'rejected')),
    revision       integer not null default 1,
    reviewed_by    text references security.principal (principal_id),
    regression_test text,
    reviewed_at    timestamptz,
    created_at     timestamptz not null,
    constraint approval_needs_review check (
        state <> 'approved' or (reviewed_by is not null and regression_test is not null and length(regression_test) >= 10)
    )
);

alter table core.identity add column adaptation boolean not null default true;

grant usage on schema cognition to jarvis_core_writer;
grant select, insert, update on cognition.reflection, cognition.improvement to jarvis_core_writer;
grant delete on core.identity to jarvis_core_writer;
