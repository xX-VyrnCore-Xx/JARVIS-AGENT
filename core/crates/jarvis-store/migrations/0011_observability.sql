-- 0011: trace correlation (REQ-OBS-001), alerts and incident queue (REQ-OBS-004, REQ-INC-001/002/004).
alter table execution.run add column trace_id text not null default replace(gen_random_uuid()::text, '-', '');

create table execution.trace_event (
    seq       bigint generated always as identity primary key,
    trace_id  text not null,
    at        timestamptz not null,
    component text not null check (length(component) <= 160),
    name      text not null check (length(name) <= 80),
    subject   text not null default '' check (length(subject) <= 160)
);
create index trace_event_idx on execution.trace_event (trace_id, seq);

create table security.alert (
    alert_id      uuid primary key,
    dedup_key     text not null check (dedup_key <> '' and length(dedup_key) <= 200),
    kind          text not null check (kind <> '' and length(kind) <= 80),
    severity      text not null check (severity in ('info', 'warning', 'critical')),
    summary       text not null check (length(summary) <= 300),
    first_seen    timestamptz not null,
    last_seen     timestamptz not null,
    last_notified timestamptz not null,
    occurrences   bigint not null default 1,
    state         text not null check (state in ('OPEN', 'RESOLVED'))
);
create unique index alert_open_key on security.alert (dedup_key) where state = 'OPEN';

create table security.incident (
    incident_id          uuid primary key,
    alert_id             uuid not null unique references security.alert (alert_id),
    severity             text not null,
    state                text not null check (state in ('OPEN', 'CONTAINED', 'CLOSED')),
    opened_at            timestamptz not null,
    closed_at            timestamptz,
    root_cause           text,
    residual_risk        text,
    remediation_evidence text,
    signed_off_by        text references security.principal (principal_id)
);

create table security.incident_event (
    seq         bigint generated always as identity primary key,
    incident_id uuid not null references security.incident (incident_id),
    at          timestamptz not null,
    kind        text not null check (length(kind) <= 80),
    detail      text not null check (length(detail) <= 300)
);

grant select, insert, update on security.alert, security.incident to jarvis_security_writer;
grant select, insert on security.incident_event to jarvis_security_writer;
grant usage on all sequences in schema security to jarvis_security_writer;
grant select, insert on execution.trace_event to jarvis_core_writer;
grant usage on all sequences in schema execution to jarvis_core_writer;
grant select on security.alert, security.incident to jarvis_core_writer;
