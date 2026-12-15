-- 0018: a reply can point at the tool run it proposed or performed (REQ-TOOL-002, REQ-UX-004).
-- Only the id: arguments and contents stay out of the ledger row.
alter table core.turn add column run_id uuid references core.tool_run (run_id);
