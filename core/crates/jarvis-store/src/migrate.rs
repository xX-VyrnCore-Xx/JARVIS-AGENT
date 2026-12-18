use deadpool_postgres::Pool;
use sha2::{Digest, Sha256};

use crate::StoreError;

const MIGRATIONS: &[(&str, &str)] = &[
    ("0001_core", include_str!("../migrations/0001_core.sql")),
    (
        "0002_security",
        include_str!("../migrations/0002_security.sql"),
    ),
    (
        "0003_audit_pairing",
        include_str!("../migrations/0003_audit_pairing.sql"),
    ),
    (
        "0004_delivery_lease",
        include_str!("../migrations/0004_delivery_lease.sql"),
    ),
    ("0005_stream", include_str!("../migrations/0005_stream.sql")),
    ("0006_roles", include_str!("../migrations/0006_roles.sql")),
    ("0007_device", include_str!("../migrations/0007_device.sql")),
    (
        "0008_execution",
        include_str!("../migrations/0008_execution.sql"),
    ),
    (
        "0009_task_params",
        include_str!("../migrations/0009_task_params.sql"),
    ),
    (
        "0010_capability_approval",
        include_str!("../migrations/0010_capability_approval.sql"),
    ),
    (
        "0011_observability",
        include_str!("../migrations/0011_observability.sql"),
    ),
    (
        "0012_tombstone",
        include_str!("../migrations/0012_tombstone.sql"),
    ),
    (
        "0013_connectors_identity",
        include_str!("../migrations/0013_connectors_identity.sql"),
    ),
    (
        "0014_inference",
        include_str!("../migrations/0014_inference.sql"),
    ),
    (
        "0015_cognition",
        include_str!("../migrations/0015_cognition.sql"),
    ),
    (
        "0016_conversation",
        include_str!("../migrations/0016_conversation.sql"),
    ),
    (
        "0017_tool_run",
        include_str!("../migrations/0017_tool_run.sql"),
    ),
    (
        "0018_turn_run",
        include_str!("../migrations/0018_turn_run.sql"),
    ),
    ("0019_memory", include_str!("../migrations/0019_memory.sql")),
    (
        "0020_connector_account",
        include_str!("../migrations/0020_connector_account.sql"),
    ),
    (
        "0021_turn_delivery",
        include_str!("../migrations/0021_turn_delivery.sql"),
    ),
    (
        "0022_task_retry",
        include_str!("../migrations/0022_task_retry.sql"),
    ),
    ("0023_agents", include_str!("../migrations/0023_agents.sql")),
    (
        "0024_goals_autonomy",
        include_str!("../migrations/0024_goals_autonomy.sql"),
    ),
    (
        "0025_knowledge_capabilities",
        include_str!("../migrations/0025_knowledge_capabilities.sql"),
    ),
    (
        "0026_extensions_migration",
        include_str!("../migrations/0026_extensions_migration.sql"),
    ),
    (
        "0027_checkpoints_profile",
        include_str!("../migrations/0027_checkpoints_profile.sql"),
    ),
    (
        "0028_trigger_task",
        include_str!("../migrations/0028_trigger_task.sql"),
    ),
    (
        "0029_goal_steps",
        include_str!("../migrations/0029_goal_steps.sql"),
    ),
    (
        "0030_conversation_archive",
        include_str!("../migrations/0030_conversation_archive.sql"),
    ),
    (
        "0031_runtime_role",
        include_str!("../migrations/0031_runtime_role.sql"),
    ),
    (
        "0032_proactive_mark",
        include_str!("../migrations/0032_proactive_mark.sql"),
    ),
];

pub(crate) async fn run(pool: &Pool) -> Result<(), StoreError> {
    let mut client = pool.get().await?;
    let tx = client.transaction().await?;
    // Serialize concurrent migrators.
    tx.execute("select pg_advisory_xact_lock(7403001)", &[])
        .await?;
    tx.batch_execute(
        "create table if not exists public.schema_migration (
             name text primary key, checksum bytea not null, applied_at timestamptz not null default now())",
    )
    .await?;
    for (name, sql) in MIGRATIONS {
        let sum = Sha256::digest(sql.as_bytes()).to_vec();
        match tx
            .query_opt(
                "select checksum from public.schema_migration where name = $1",
                &[name],
            )
            .await?
        {
            Some(row) => {
                let applied: Vec<u8> = row.get(0);
                if applied != sum {
                    return Err(StoreError::MigrationChecksum(name));
                }
            }
            None => {
                tx.batch_execute(sql).await?;
                tx.execute(
                    "insert into public.schema_migration (name, checksum) values ($1, $2)",
                    &[name, &sum],
                )
                .await?;
            }
        }
    }
    tx.commit().await?;
    Ok(())
}
