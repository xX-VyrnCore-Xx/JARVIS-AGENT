-- M09: persistent goals, per-capability autonomy levels, triggers with dedup, owner kill switch.
create table core.goal (
    goal_id       uuid primary key,
    owner_id      text not null references security.principal (principal_id),
    description   text not null check (description <> ''),
    priority      integer not null default 3 check (priority between 1 and 5),
    deadline_at   timestamptz,
    scope_actions text[] not null,
    scope_prefix  text not null,
    budget_runs   integer not null check (budget_runs > 0),
    runs_started  integer not null default 0 check (runs_started >= 0),
    parent_id     uuid references core.goal (goal_id),
    state         text not null check (state in ('DRAFT','APPROVED','ACTIVE','PAUSED','COMPLETED','FAILED','CANCELLED')),
    revision      bigint not null default 0,
    expires_at    timestamptz,
    needs_review  boolean not null default false,
    blocked_by    text not null default '',
    created_at    timestamptz not null,
    updated_at    timestamptz not null,
    check (runs_started <= budget_runs)
);

create table core.goal_criterion (
    goal_id uuid not null references core.goal (goal_id),
    key     text not null check (key <> ''),
    text    text not null check (text <> ''),
    primary key (goal_id, key)
);

create table core.goal_evidence (
    evidence_id bigint generated always as identity primary key,
    goal_id     uuid not null,
    key         text not null,
    ok          boolean not null,
    verified    boolean not null,
    detail      text not null default '',
    at          timestamptz not null,
    foreign key (goal_id, key) references core.goal_criterion (goal_id, key)
);

create table core.goal_event (
    event_id   bigint generated always as identity primary key,
    goal_id    uuid not null references core.goal (goal_id),
    from_state text,
    to_state   text not null,
    actor      text not null,
    detail     text not null default '',
    at         timestamptz not null
);

create table core.autonomy_level (
    principal_id text not null references security.principal (principal_id),
    capability   text not null check (capability <> ''),
    level        smallint not null check (level between 0 and 5),
    primary key (principal_id, capability)
);

create table core.autonomy_state (
    singleton        boolean primary key default true check (singleton),
    suspended        boolean not null default false,
    suspended_by     text,
    suspended_at     timestamptz,
    quiet_start      integer not null default 0,
    quiet_end        integer not null default 0,
    tz_offset_min    integer not null default 0,
    max_runs_per_day integer not null default 10,
    max_concurrent   integer not null default 2,
    max_run_secs     integer not null default 600
);
insert into core.autonomy_state (singleton) values (true);

create table core.trigger (
    trigger_id    uuid primary key,
    goal_id       uuid not null references core.goal (goal_id),
    source        text not null,
    predicate     text not null default '',
    tz_offset_min integer not null default 0,
    schedule_kind text not null check (schedule_kind in ('every','daily','event')),
    schedule_arg  bigint not null default 0,
    cooldown_secs integer not null default 0,
    expires_at    timestamptz not null,
    enabled       boolean not null default true,
    last_fire_at  timestamptz,
    created_at    timestamptz not null
);

create table core.trigger_fire (
    dedup_key  text primary key,
    trigger_id uuid not null references core.trigger (trigger_id),
    fired_at   timestamptz not null,
    run_id     uuid not null references execution.run (run_id)
);

grant select, insert, update on core.goal, core.autonomy_level, core.autonomy_state, core.trigger to jarvis_core_writer;
grant select, insert on core.goal_criterion, core.goal_evidence, core.goal_event, core.trigger_fire to jarvis_core_writer;
