-- REQ-CNV-004: how much of an assistant reply the owner actually heard before interrupting it.
-- A row exists only for interrupted replies; the reply itself stays whole and immutable.
create table core.turn_delivery (
    conversation_id uuid   not null,
    seq             bigint not null,
    delivered_chars integer not null check (delivered_chars >= 0),
    recorded_at     timestamptz not null,
    primary key (conversation_id, seq),
    foreign key (conversation_id, seq) references core.turn (conversation_id, seq) on delete cascade
);
grant select, insert, update on core.turn_delivery to jarvis_core_writer;
