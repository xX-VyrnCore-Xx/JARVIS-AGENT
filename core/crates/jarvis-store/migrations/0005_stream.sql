-- 0005_stream: a gapless, commit-ordered global cursor for event streams (REQ-COM-004).
-- The counter row is locked by every event-writing transaction until it commits, so cursor order is
-- commit order and a reader that has seen cursor N can never later see a committed event below N.
create table core.stream_head (
    singleton boolean primary key default true check (singleton),
    head      bigint not null default 0,
    floor     bigint not null default 0   -- events with cursor <= floor are no longer streamable
);
insert into core.stream_head (singleton) values (true);

alter table core.event add column global_seq bigint;
with ordered as (
    select event_id, row_number() over (order by occurred_at, aggregate_id, sequence) as n from core.event
)
update core.event e set global_seq = ordered.n from ordered where e.event_id = ordered.event_id;
update core.stream_head set head = coalesce((select max(global_seq) from core.event), 0);
alter table core.event alter column global_seq set not null;
create unique index event_global_seq_idx on core.event (global_seq);
