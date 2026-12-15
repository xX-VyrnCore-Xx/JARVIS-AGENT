-- 0012: deletion tombstones (REQ-DAT-005, REQ-PRV-005). A tombstone outlives the data it describes:
-- it is carried with every backup and re-applied after a restore so deleted records cannot resurface.
create table core.tombstone (
    kind       text not null check (kind in ('run')),
    subject_id text not null check (subject_id <> ''),
    deleted_at timestamptz not null,
    primary key (kind, subject_id)
);
grant select, insert on core.tombstone to jarvis_core_writer;
