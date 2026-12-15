-- 0028: a trigger may carry the task its autonomous run starts with (REQ-DEP-001). The owner sets it; the
-- Core creates the task inside the same transaction that records the dedup key and the run, so a slot
-- can never start a run without its task or twice.
alter table core.trigger add column task_kind text check (task_kind is null or task_kind ~ '^[a-z][a-z0-9_.]{1,63}$');
alter table core.trigger add column task_params text check (task_params is null or length(task_params) <= 2048);
alter table core.trigger add constraint trigger_task_pair check ((task_kind is null) = (task_params is null));
