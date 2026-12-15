-- 0004_delivery_lease: at-least-once outbox delivery with claim leases, durable consumer inbox,
-- and the exclusive Core lease (REQ-COM-003, REQ-RUN-003).
alter table core.outbox
    add column attempts    integer not null default 0,
    add column lease_until timestamptz;

create index outbox_pending_idx on core.outbox (created_at, event_id) where delivered_at is null;

create table core.inbox (
    consumer    text not null check (consumer <> ''),
    event_id    uuid not null references core.event (event_id),
    received_at timestamptz not null,
    primary key (consumer, event_id)
);

create table core.core_lease (
    singleton  boolean primary key default true check (singleton),
    holder     uuid,
    expires_at timestamptz,
    epoch      bigint not null default 0
);
insert into core.core_lease (singleton) values (true);
