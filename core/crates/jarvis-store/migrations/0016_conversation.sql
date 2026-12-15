-- 0016: canonical conversation ledger (REQ-CNV-001, REQ-PROD-001, REQ-DAT-002 conversation/message).
-- Only finalized turns are stored; partial model output never becomes a turn.
create table core.conversation (
    conversation_id uuid primary key,
    owner           text not null references security.principal (principal_id),
    title           text not null check (length(title) <= 200),
    classification  text not null default 'internal' check (classification in ('public', 'internal', 'sensitive')),
    next_seq        bigint not null default 1,
    created_at      timestamptz not null
);

create table core.turn (
    conversation_id uuid not null references core.conversation (conversation_id) on delete cascade,
    seq             bigint not null check (seq > 0),
    turn_id         uuid not null unique,
    role            text not null check (role in ('user', 'assistant')),
    content         bytea not null,                    -- sealed with the data key when the Core runs with a cipher
    client_turn_id  text check (length(client_turn_id) between 1 and 128),
    reply_to_seq    bigint,
    status          text not null check (status in ('final', 'unavailable')),
    path            text not null check (path in ('deterministic', 'model', 'none')),
    provider        text,
    model_id        text,
    created_at      timestamptz not null,
    primary key (conversation_id, seq),
    check ((role = 'user') = (client_turn_id is not null)),
    check ((role = 'assistant') = (reply_to_seq is not null))
);
-- A client retry (same client_turn_id) never creates a second user turn; a user turn gets one reply.
create unique index turn_client_idem on core.turn (conversation_id, client_turn_id) where role = 'user';
create unique index turn_single_reply on core.turn (conversation_id, reply_to_seq) where role = 'assistant';

grant select, insert, update on core.conversation to jarvis_core_writer;
grant select, insert on core.turn to jarvis_core_writer;
