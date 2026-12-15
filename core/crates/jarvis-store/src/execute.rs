use jarvis_contracts::v1::{CommandEnvelope, ErrorClass};
use jarvis_domain::{Clock, DomainError, validate_command};
use sha2::{Digest, Sha256};
use time::OffsetDateTime;
use uuid::Uuid;

use crate::{Store, StoreError};

/// Recorded result of a command.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CommandOutcome {
    /// The command was applied; the aggregate is now at `revision`.
    Applied {
        /// New aggregate revision.
        revision: u64,
    },
    /// The command was refused after being recorded (e.g. stale revision).
    Rejected {
        /// Standard error class.
        class: ErrorClass,
        /// Stable machine code.
        code: String,
        /// Aggregate revision observed when it was refused.
        revision: u64,
    },
}

/// Result of [`Store::execute`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Executed {
    /// The (possibly previously) recorded outcome.
    pub outcome: CommandOutcome,
    /// True when this call returned an outcome recorded by an earlier call.
    pub replayed: bool,
}

/// Events derived from commands are classified C2 (confidential) until typed handlers refine it.
const DEFAULT_CLASSIFICATION: i32 = 3;

fn digest(cmd: &CommandEnvelope) -> Vec<u8> {
    let mut h = Sha256::new();
    for part in [
        cmd.command_type.as_bytes(),
        cmd.aggregate_id.as_bytes(),
        &cmd.expected_revision.to_be_bytes(),
        &cmd.payload,
    ] {
        h.update(u64::try_from(part.len()).unwrap_or(u64::MAX).to_be_bytes());
        h.update(part);
    }
    h.finalize().to_vec()
}

fn rev(v: i64) -> Result<u64, StoreError> {
    u64::try_from(v).map_err(|_| StoreError::Corrupt("negative revision"))
}

fn class_from(v: i32) -> Result<ErrorClass, StoreError> {
    ErrorClass::try_from(v).map_err(|_| StoreError::Corrupt("unknown error class"))
}

impl Store {
    /// Validates, authorizes (not yet), and applies a command exactly once per
    /// `(principal_id, command_id)` (REQ-CORE-001).
    ///
    /// * An invalid envelope is refused before any database access.
    /// * Repeating a command ID with identical content returns the recorded outcome.
    /// * Reusing a command ID with different content is a `CONFLICT`.
    /// * A stale `expected_revision` (non-zero and not current) is a recorded `CONFLICT`.
    pub async fn execute(
        &self,
        cmd: &CommandEnvelope,
        clock: &dyn Clock,
    ) -> Result<Executed, StoreError> {
        validate_command(cmd, clock).map_err(StoreError::Rejected)?;
        if cmd.aggregate_id.is_empty() {
            return Err(StoreError::Rejected(DomainError {
                class: ErrorClass::InvalidArgument,
                code: "command.missing_aggregate_id",
                message: "aggregate_id is required",
                retryable: false,
            }));
        }
        // validate_command already proved these parse.
        let command_id = Uuid::try_parse(&cmd.command_id)
            .map_err(|_| StoreError::Corrupt("validated command_id unparsable"))?;
        let correlation_id = Uuid::try_parse(&cmd.correlation_id)
            .map_err(|_| StoreError::Corrupt("validated correlation_id unparsable"))?;
        let aggregate_id = Uuid::try_parse(&cmd.aggregate_id)
            .map_err(|_| StoreError::Corrupt("validated aggregate_id unparsable"))?;
        let expected = i64::try_from(cmd.expected_revision).map_err(|_| {
            StoreError::Rejected(DomainError {
                class: ErrorClass::InvalidArgument,
                code: "command.invalid_expected_revision",
                message: "expected_revision out of range",
                retryable: false,
            })
        })?;
        let sum = digest(cmd);
        let now: OffsetDateTime = clock.now();

        let mut client = self.pool().get().await?;
        let tx = client.transaction().await?;
        // Serialize concurrent attempts of the same command ID (no row exists yet to lock).
        let lock_key = format!("{}:{}", cmd.principal_id, command_id);
        tx.execute(
            "select pg_advisory_xact_lock(hashtextextended($1, 0))",
            &[&lock_key],
        )
        .await?;

        if let Some(row) = tx
            .query_opt(
                "select request_digest, outcome_revision, outcome_error_class, outcome_error_code
                 from core.command_ledger where principal_id = $1 and command_id = $2",
                &[&cmd.principal_id, &command_id],
            )
            .await?
        {
            let recorded: Vec<u8> = row.get(0);
            if recorded != sum {
                return Err(StoreError::Rejected(DomainError {
                    class: ErrorClass::Conflict,
                    code: "command.id_reuse",
                    message: "command_id was already used with different content",
                    retryable: false,
                }));
            }
            let revision = rev(row.get(1))?;
            let class: Option<i32> = row.get(2);
            let code: Option<String> = row.get(3);
            let outcome = match (class, code) {
                (None, None) => CommandOutcome::Applied { revision },
                (Some(c), Some(code)) => CommandOutcome::Rejected {
                    class: class_from(c)?,
                    code,
                    revision,
                },
                _ => return Err(StoreError::Corrupt("ledger error columns inconsistent")),
            };
            return Ok(Executed {
                outcome,
                replayed: true,
            });
        }

        tx.execute(
            "insert into core.aggregate (aggregate_id, revision, updated_at) values ($1, 0, $2)
             on conflict do nothing",
            &[&aggregate_id, &now],
        )
        .await?;
        let current = rev(tx
            .query_one(
                "select revision from core.aggregate where aggregate_id = $1 for update",
                &[&aggregate_id],
            )
            .await?
            .get(0))?;

        let (outcome, new_revision, err): (CommandOutcome, u64, Option<(i32, &str)>) = if expected
            != 0
            && rev(expected)? != current
        {
            (
                CommandOutcome::Rejected {
                    class: ErrorClass::Conflict,
                    code: "command.stale_revision".to_owned(),
                    revision: current,
                },
                current,
                Some((ErrorClass::Conflict as i32, "command.stale_revision")),
            )
        } else {
            let next = current + 1;
            let next_i =
                i64::try_from(next).map_err(|_| StoreError::Corrupt("revision overflow"))?;
            let event_id = Uuid::new_v4();
            let stored_payload =
                self.seal_payload(&event_id, &aggregate_id, next_i, &cmd.payload)?;
            let global: i64 = tx
                .query_one(
                    "update core.stream_head set head = head + 1 where singleton returning head",
                    &[],
                )
                .await?
                .get(0);
            tx.execute(
                    "insert into core.event (event_id, aggregate_id, sequence, event_type, causation_id,
                         classification, schema_version, payload, occurred_at, global_seq)
                     values ($1, $2, $3, $4, $5, $6, 1, $7, $8, $9)",
                    &[&event_id, &aggregate_id, &next_i, &cmd.command_type, &command_id,
                      &DEFAULT_CLASSIFICATION, &stored_payload, &now, &global],
                )
                .await?;
            tx.execute(
                "insert into core.outbox (event_id, created_at) values ($1, $2)",
                &[&event_id, &now],
            )
            .await?;
            tx.execute(
                "update core.aggregate set revision = $2, updated_at = $3 where aggregate_id = $1",
                &[&aggregate_id, &next_i, &now],
            )
            .await?;
            (CommandOutcome::Applied { revision: next }, next, None)
        };

        let new_rev_i =
            i64::try_from(new_revision).map_err(|_| StoreError::Corrupt("revision overflow"))?;
        let (ec, ecode): (Option<i32>, Option<&str>) = match err {
            Some((c, code)) => (Some(c), Some(code)),
            None => (None, None),
        };
        tx.execute(
            "insert into core.command_ledger (principal_id, command_id, correlation_id, command_type,
                 aggregate_id, request_digest, outcome_revision, outcome_error_class, outcome_error_code,
                 recorded_at) values ($1, $2, $3, $4, $5, $6, $7, $8, $9, $10)",
            &[&cmd.principal_id, &command_id, &correlation_id, &cmd.command_type, &aggregate_id,
              &sum, &new_rev_i, &ec, &ecode, &now],
        )
        .await?;
        tx.commit().await?;
        Ok(Executed {
            outcome,
            replayed: false,
        })
    }
}
