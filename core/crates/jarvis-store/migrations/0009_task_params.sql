-- 0009: opaque task parameters handed to the worker that claims the task.
alter table execution.task add column params text not null default '' check (length(params) <= 4096);
