-- 0031: the running Core stops being the schema owner (REQ-DAT-001). One NOLOGIN role is the union of the three service roles
-- from 0006: it can read and write what the Core writes, append to the audit chain, and nothing else. It cannot create, alter or
-- drop anything, and it cannot update or delete a table no service role was granted that on. The migrating user (the schema
-- owner) is made a member so the daemon can `SET ROLE` into it; migrations still run as the owner.
do $$
begin
    if not exists (select 1 from pg_roles where rolname = 'jarvis_core_runtime') then
        create role jarvis_core_runtime nologin;
    end if;
end $$;
grant jarvis_core_writer, jarvis_security_writer, jarvis_worker to jarvis_core_runtime;
grant usage on all sequences in schema core, security, execution to jarvis_core_runtime;
grant jarvis_core_runtime to current_user;
