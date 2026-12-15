-- Execution checkpoints and output verification (REQ-EXE-004, REQ-EXE-006); user profile attributes and
-- the personalization switch (REQ-USR-001..003).
alter table execution.task add column checkpoint_ref text check (checkpoint_ref is null or length(checkpoint_ref) between 1 and 512);
alter table execution.task add column output_hash text check (output_hash is null or output_hash ~ '^[0-9a-f]{64}$');
alter table execution.task add column expected_output_hash text check (expected_output_hash is null or expected_output_hash ~ '^[0-9a-f]{64}$');

alter table core.memory add column attr_key text check (attr_key is null or attr_key ~ '^[a-z][a-z0-9_]{1,31}$');
create table core.personalization (
    principal_id text primary key references security.principal (principal_id),
    enabled      boolean not null default true,
    updated_at   timestamptz not null
);
grant select, insert, update on core.personalization to jarvis_core_writer;
