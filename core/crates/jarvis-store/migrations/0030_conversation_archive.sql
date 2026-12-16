-- 0030: archiving a conversation hides it from the history list without touching a single turn (the ledger stays append-only).
alter table core.conversation add column archived_at timestamptz;
