-- 0006_roles: least-privilege database roles that enforce write ownership (REQ-DAT-001, AT-DAT-001).
-- NOLOGIN group roles: the Core (or a future per-service connection) assumes exactly one of them.
-- Requires CREATEROLE for the migrating user. Nobody but the schema owner gets DELETE anywhere.
do $$
declare r text;
begin
    foreach r in array array['jarvis_worker', 'jarvis_core_writer', 'jarvis_security_writer'] loop
        if not exists (select 1 from pg_roles where rolname = r) then
            execute format('create role %I nologin', r);
        end if;
    end loop;
end $$;

revoke all on schema core, security from public;
revoke all on all tables in schema core, security from public;

-- Untrusted workers: read the event log only. No policy, audit, ledger or pairing access.
grant usage on schema core to jarvis_worker;
grant select on core.event to jarvis_worker;

-- Core state owner: writes core.*, reads (never writes) the policy tables it enforces.
grant usage on schema core, security to jarvis_core_writer;
grant select, insert, update on all tables in schema core to jarvis_core_writer;
grant select on security.principal, security.rule to jarvis_core_writer;

-- Security owner: policy, pairing and the append-only audit chain. No access to core.*.
grant usage on schema security to jarvis_security_writer;
grant usage on all sequences in schema security to jarvis_security_writer;
grant select, insert, update on security.principal, security.rule, security.policy_state, security.pairing
    to jarvis_security_writer;
grant select, insert on security.audit_log to jarvis_security_writer;
grant select, update on security.audit_head to jarvis_security_writer;
