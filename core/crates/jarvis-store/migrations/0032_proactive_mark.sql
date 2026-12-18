-- 0032: what the proactive engine has already announced (ADR-042), so a Core restart does not repeat the morning brief, an event
-- reminder, a suggestion or an anomaly notice. Only a key and a time: no text of any notice is kept.
create table core.proactive_mark (
    key text primary key check (length(key) between 1 and 300),
    at  bigint not null
);

grant select, insert, update, delete on core.proactive_mark to jarvis_core_writer;
