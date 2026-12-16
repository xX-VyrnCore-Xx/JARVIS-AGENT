-- 0029: the steps of a goal and what each autonomous run did with them. Steps are fixed when the goal is written, so the
-- owner's approval of a goal covers exactly these steps; there is no update path. Results are append-only per run.
create table core.goal_step (
    goal_id       uuid not null references core.goal (goal_id),
    ord           smallint not null check (ord between 1 and 8),
    tool          text not null check (tool ~ '^[a-z][a-z0-9_.]{1,63}$'),
    arg_keys      text[] not null,
    arg_values    text[] not null,
    criterion_key text,
    primary key (goal_id, ord),
    check (cardinality(arg_keys) = cardinality(arg_values))
);

create table core.goal_step_result (
    run_id uuid not null references execution.run (run_id),
    ord    smallint not null check (ord between 1 and 8),
    tool   text not null,
    state  text not null check (state in ('SUCCEEDED', 'FAILED', 'HELD')),
    detail text not null check (length(detail) <= 2000),
    at     timestamptz not null,
    primary key (run_id, ord)
);

grant select, insert on core.goal_step, core.goal_step_result to jarvis_core_writer;
