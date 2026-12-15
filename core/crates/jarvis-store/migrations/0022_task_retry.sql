-- REQ-EXE-005: a transient failure waits out a capped backoff, and a task may carry a deadline.
alter table execution.task add column retry_at timestamptz;
alter table execution.task add column deadline_at timestamptz;
