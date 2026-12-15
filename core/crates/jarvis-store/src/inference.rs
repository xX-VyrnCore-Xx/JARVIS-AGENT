//! Inference accounting: global rolling rate limit, price revisions, cost policy with atomic budget
//! reservation, and the usage ledger (REQ-INF-002/003, REQ-CST-002, REQ-ANA-001/002).

use jarvis_contracts::v1::ErrorClass;
use jarvis_domain::DomainError;
use jarvis_domain::inference::{
    CostMode, CostPolicy, Price, Provider, Tokens, calculated_cost_nano, effective_cap,
};
use time::{Duration, OffsetDateTime};
use uuid::Uuid;

use crate::audit::{AuditEvent, append};
use crate::{Store, StoreError};

fn reject(class: ErrorClass, code: &'static str, message: &'static str) -> StoreError {
    StoreError::Rejected(DomainError {
        class,
        code,
        message,
        retryable: false,
    })
}

/// Result of asking for a dispatch slot.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Slot {
    /// The attempt is recorded; the caller may dispatch now.
    Granted(Uuid),
    /// No capacity; try again after this many milliseconds.
    Denied {
        /// Suggested wait.
        retry_after_ms: u64,
    },
}

/// Result of a budget reservation.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Reserve {
    /// Amount held until settled or released.
    Granted(Uuid),
    /// Refused; nothing was dispatched or held.
    Denied(&'static str),
}

/// Usage of one attempt, as reported by the gateway.
#[derive(Debug, Clone)]
pub struct UsageInput {
    /// Attempt id (also the idempotency key).
    pub attempt_id: Uuid,
    /// Request id.
    pub request_id: String,
    /// Provider.
    pub provider: Provider,
    /// Model.
    pub model_id: String,
    /// Agent that asked.
    pub agent_id: Option<String>,
    /// Task, when any.
    pub task_id: Option<Uuid>,
    /// Start.
    pub started_at: OffsetDateTime,
    /// End.
    pub ended_at: OffsetDateTime,
    /// `completed | cancelled | failed | incomplete | rate_limited`.
    pub outcome: &'static str,
    /// Token counts (each may be unknown).
    pub tokens: Tokens,
    /// `provider_reported | local_tokenizer | estimated | unknown`.
    pub source: &'static str,
    /// Billed charge when an authoritative record exists.
    pub billed_nano: Option<u64>,
}

/// Aggregate over a time range.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct UsageSummary {
    /// Attempts recorded.
    pub attempts: i64,
    /// Sum of known input tokens.
    pub input_tokens: i64,
    /// Sum of known output tokens.
    pub output_tokens: i64,
    /// Attempts whose token counts are unknown.
    pub unknown_usage: i64,
    /// Sum of known calculated charges.
    pub calculated_nano: i64,
    /// Attempts whose charge could not be calculated.
    pub unknown_cost: i64,
    /// Sum of authoritative billed charges.
    pub billed_nano: i64,
}

/// Hypothetical Claude-equivalent cost of non-Claude usage.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Equivalent {
    /// Sum over attempts with known counts and a known price.
    pub known_nano: u128,
    /// Attempts that could not be priced (unknown counts or no price revision in force).
    pub unknown_rows: i64,
}

fn n(v: Option<u64>) -> Option<i64> {
    v.and_then(|x| i64::try_from(x).ok())
}

impl Store {
    /// Sets the owner's NIM cap (1..=39). Anything else is rejected.
    pub async fn set_owner_cap(&self, cap: u32, now: OffsetDateTime) -> Result<(), StoreError> {
        let cap = i32::try_from(cap).unwrap_or(0);
        if !(1..=39).contains(&cap) {
            return Err(reject(
                ErrorClass::InvalidArgument,
                "inference.cap_invalid",
                "cap must be 1..=39",
            ));
        }
        let mut c = self.pool().get().await?;
        let tx = c.transaction().await?;
        tx.execute(
            "update inference.limit_state set owner_cap = $1 where provider = 'nim'",
            &[&cap],
        )
        .await?;
        append(
            &tx,
            &AuditEvent {
                actor: "owner",
                action: "inference.cap_changed",
                subject: "nim",
                outcome: &cap.to_string(),
            },
            now,
        )
        .await?;
        tx.commit().await?;
        Ok(())
    }

    /// Records the provider's own known limit (for example from its documentation or headers).
    pub async fn set_provider_cap(&self, cap: Option<u32>) -> Result<(), StoreError> {
        let cap = cap.and_then(|c| i32::try_from(c).ok());
        let c = self.pool().get().await?;
        c.execute(
            "update inference.limit_state set provider_cap = $1 where provider = 'nim'",
            &[&cap],
        )
        .await?;
        Ok(())
    }

    async fn nim_cap(
        tx: &tokio_postgres::Transaction<'_>,
    ) -> Result<(u32, Option<OffsetDateTime>), StoreError> {
        let r = tx.query_one("select owner_cap, provider_cap, cooldown_until from inference.limit_state where provider = 'nim'", &[]).await?;
        let owner = u32::try_from(r.get::<_, i32>(0)).unwrap_or(1);
        let known = r
            .get::<_, Option<i32>>(1)
            .and_then(|v| u32::try_from(v).ok());
        Ok((effective_cap(owner, known), r.get(2)))
    }

    /// Takes one dispatch slot. For NIM this enforces the global rolling 60-second limit, counting
    /// every attempt (retries included) across all processes; local and Claude attempts are only
    /// recorded. The row is written before dispatch: a crash after it still counts.
    pub async fn acquire_slot(
        &self,
        provider: Provider,
        request_id: &str,
        now: OffsetDateTime,
    ) -> Result<Slot, StoreError> {
        let mut c = self.pool().get().await?;
        let tx = c.transaction().await?;
        let name = provider.as_str();
        if provider == Provider::Nim {
            tx.execute(
                "select pg_advisory_xact_lock(hashtext('inference.limit.nim'))",
                &[],
            )
            .await?;
            let (cap, cooldown) = Self::nim_cap(&tx).await?;
            if let Some(until) = cooldown.filter(|u| *u > now) {
                let ms = (until - now).whole_milliseconds().max(1);
                return Ok(Slot::Denied {
                    retry_after_ms: u64::try_from(ms).unwrap_or(1),
                });
            }
            let r = tx
                .query_one(
                    "select count(*), min(at) from inference.attempt where provider = 'nim' and at > $1 and at <= $2",
                    &[&(now - Duration::seconds(60)), &now],
                )
                .await?;
            let used = u32::try_from(r.get::<_, i64>(0)).unwrap_or(u32::MAX);
            if used >= cap {
                let oldest: OffsetDateTime = r.get::<_, Option<OffsetDateTime>>(1).unwrap_or(now);
                let ms = (oldest + Duration::seconds(60) - now)
                    .whole_milliseconds()
                    .max(1);
                return Ok(Slot::Denied {
                    retry_after_ms: u64::try_from(ms).unwrap_or(1),
                });
            }
        }
        let id = Uuid::new_v4();
        tx.execute(
            "insert into inference.attempt (attempt_id, provider, request_id, at) values ($1, $2, $3, $4)",
            &[&id, &name, &request_id, &now],
        )
        .await?;
        tx.commit().await?;
        Ok(Slot::Granted(id))
    }

    /// Removes the attempt row of a call that was refused before any dispatch (for example a denied
    /// budget reservation). NIM attempts are never removable: they count against the quota.
    pub async fn discard_undispatched(&self, attempt_id: Uuid) -> Result<(), StoreError> {
        let c = self.pool().get().await?;
        c.execute(
            "delete from inference.attempt where attempt_id = $1 and provider <> 'nim'",
            &[&attempt_id],
        )
        .await?;
        Ok(())
    }

    /// The provider answered 429: no NIM attempt is granted until `retry_after_ms` has passed.
    pub async fn note_rate_limited(
        &self,
        retry_after_ms: u64,
        now: OffsetDateTime,
    ) -> Result<(), StoreError> {
        let until = now
            + Duration::milliseconds(
                i64::try_from(retry_after_ms)
                    .unwrap_or(60_000)
                    .clamp(1, 3_600_000),
            );
        let c = self.pool().get().await?;
        c.execute(
            "update inference.limit_state set cooldown_until = greatest(coalesce(cooldown_until, $1), $1) where provider = 'nim'",
            &[&until],
        )
        .await?;
        Ok(())
    }

    /// Whether a NIM attempt could be granted right now (read only; the slot itself is the authority).
    pub async fn nim_has_capacity(&self, now: OffsetDateTime) -> Result<bool, StoreError> {
        let mut c = self.pool().get().await?;
        let tx = c.transaction().await?;
        let (cap, cooldown) = Self::nim_cap(&tx).await?;
        if cooldown.is_some_and(|u| u > now) {
            return Ok(false);
        }
        let used: i64 = tx
            .query_one("select count(*) from inference.attempt where provider = 'nim' and at > $1 and at <= $2", &[&(now - Duration::seconds(60)), &now])
            .await?
            .get(0);
        Ok(u32::try_from(used).unwrap_or(u32::MAX) < cap)
    }

    /// Adds an immutable price revision (owner reviewed; the source URL must be https).
    pub async fn add_price_revision(
        &self,
        provider: Provider,
        model_id: &str,
        effective_from: OffsetDateTime,
        source_url: &str,
        price: &Price,
        now: OffsetDateTime,
    ) -> Result<Uuid, StoreError> {
        let id = Uuid::new_v4();
        let mut c = self.pool().get().await?;
        let tx = c.transaction().await?;
        tx.execute(
            "insert into inference.price_revision
               (revision_id, provider, model_id, effective_from, observed_at, source_url, input_nano, output_nano, cache_read_nano, cache_write_nano)
             values ($1, $2, $3, $4, $5, $6, $7, $8, $9, $10)",
            &[&id, &provider.as_str(), &model_id, &effective_from, &now, &source_url, &n(Some(price.input)), &n(Some(price.output)), &n(price.cache_read), &n(price.cache_write)],
        )
        .await
        .map_err(|_| reject(ErrorClass::InvalidArgument, "price.invalid", "invalid or duplicate price revision"))?;
        append(
            &tx,
            &AuditEvent {
                actor: "owner",
                action: "price.revision_added",
                subject: model_id,
                outcome: "ok",
            },
            now,
        )
        .await?;
        tx.commit().await?;
        Ok(id)
    }

    /// The revision in force for `model_id` at `at`: the latest one effective at or before `at`.
    pub async fn price_at(
        &self,
        provider: Provider,
        model_id: &str,
        at: OffsetDateTime,
    ) -> Result<Option<(Uuid, Price)>, StoreError> {
        let c = self.pool().get().await?;
        Ok(c.query_opt(
            "select revision_id, input_nano, output_nano, cache_read_nano, cache_write_nano
             from inference.price_revision where provider = $1 and model_id = $2 and effective_from <= $3
             order by effective_from desc limit 1",
            &[&provider.as_str(), &model_id, &at],
        )
        .await?
        .map(|r| {
            let u = |i: usize| r.get::<_, Option<i64>>(i).and_then(|v| u64::try_from(v).ok());
            (r.get(0), Price { input: u(1).unwrap_or(0), output: u(2).unwrap_or(0), cache_read: u(3), cache_write: u(4) })
        }))
    }

    /// Owner sets the cost policy. Importing a key does nothing here: only this call can enable Claude.
    pub async fn set_cost_policy(
        &self,
        owner: &str,
        mode: CostMode,
        monthly_limit_nano: u64,
        per_request_limit_nano: u64,
        claude_model: Option<&str>,
        now: OffsetDateTime,
    ) -> Result<CostPolicy, StoreError> {
        let (m, per) = (n(Some(monthly_limit_nano)), n(Some(per_request_limit_nano)));
        let (Some(m), Some(per)) = (m, per) else {
            return Err(reject(
                ErrorClass::InvalidArgument,
                "cost.invalid",
                "budget out of range",
            ));
        };
        if mode == CostMode::ClaudeOptIn
            && (m == 0 || per == 0 || per > m || claude_model.is_none())
        {
            return Err(reject(
                ErrorClass::InvalidArgument,
                "cost.invalid",
                "opt-in needs positive budgets and a model",
            ));
        }
        let name = if mode == CostMode::ClaudeOptIn {
            "claude_opt_in"
        } else {
            "free_only"
        };
        let mut c = self.pool().get().await?;
        let tx = c.transaction().await?;
        let ok = tx
            .query_opt("select 1 from security.principal where principal_id = $1 and kind = 'owner_device' and revoked_at is null", &[&owner])
            .await?
            .is_some();
        if !ok {
            return Err(reject(
                ErrorClass::PermissionDenied,
                "cost.not_owner",
                "only the owner changes the cost policy",
            ));
        }
        let rev: i32 = tx
            .query_one(
                "update inference.budget set mode = $1, monthly_limit_nano = $2, per_request_limit_nano = $3,
                    claude_model = $4, enabled_by = $5, revision = revision + 1 returning revision",
                &[&name, &m, &per, &claude_model, &owner],
            )
            .await?
            .get(0);
        append(
            &tx,
            &AuditEvent {
                actor: owner,
                action: "cost.policy_changed",
                subject: name,
                outcome: &format!("revision={rev}"),
            },
            now,
        )
        .await?;
        tx.commit().await?;
        Ok(CostPolicy {
            mode,
            monthly_limit_nano,
            per_request_limit_nano,
            revision: u32::try_from(rev).unwrap_or(0),
        })
    }

    /// The current cost policy (defaults: free only, zero budgets).
    pub async fn cost_policy(&self) -> Result<CostPolicy, StoreError> {
        let c = self.pool().get().await?;
        let r = c.query_one("select mode, monthly_limit_nano, per_request_limit_nano, revision from inference.budget", &[]).await?;
        let mode = if r.get::<_, String>(0) == "claude_opt_in" {
            CostMode::ClaudeOptIn
        } else {
            CostMode::FreeOnly
        };
        Ok(CostPolicy {
            mode,
            monthly_limit_nano: u64::try_from(r.get::<_, i64>(1)).unwrap_or(0),
            per_request_limit_nano: u64::try_from(r.get::<_, i64>(2)).unwrap_or(0),
            revision: u32::try_from(r.get::<_, i32>(3)).unwrap_or(0),
        })
    }

    /// Atomically reserves `amount_nano` of the monthly budget for one paid attempt. The budget row
    /// is locked for the check-and-hold, so concurrent reservations cannot overshoot the limit.
    pub async fn reserve(
        &self,
        attempt_id: Uuid,
        amount_nano: u64,
        now: OffsetDateTime,
    ) -> Result<Reserve, StoreError> {
        let Some(amount) = n(Some(amount_nano)).filter(|a| *a > 0) else {
            return Ok(Reserve::Denied("cost.invalid_amount"));
        };
        let mut c = self.pool().get().await?;
        let tx = c.transaction().await?;
        let r = tx
            .query_one(
                "select mode, monthly_limit_nano, per_request_limit_nano, reserved_nano, spent_nano, period_start
                 from inference.budget where singleton for update",
                &[],
            )
            .await?;
        let (mode, monthly, per, mut reserved, mut spent): (String, i64, i64, i64, i64) =
            (r.get(0), r.get(1), r.get(2), r.get(3), r.get(4));
        let period: OffsetDateTime = r.get(5);
        if (period.year(), period.month()) != (now.year(), now.month()) {
            // New month: spending resets, outstanding holds stay.
            spent = 0;
            tx.execute(
                "update inference.budget set spent_nano = 0, period_start = $1",
                &[&now],
            )
            .await?;
        }
        let verdict = if mode != "claude_opt_in" {
            Some("cost.not_opted_in")
        } else if amount > per {
            Some("cost.per_request_exceeded")
        } else if spent + reserved + amount > monthly {
            Some("cost.monthly_exceeded")
        } else {
            None
        };
        if let Some(code) = verdict {
            tx.commit().await?;
            return Ok(Reserve::Denied(code));
        }
        let id = Uuid::new_v4();
        let inserted = tx
            .execute(
                "insert into inference.reservation (reservation_id, attempt_id, amount_nano, state, created_at)
                 values ($1, $2, $3, 'reserved', $4) on conflict (attempt_id) do nothing",
                &[&id, &attempt_id, &amount, &now],
            )
            .await?;
        if inserted == 0 {
            tx.commit().await?;
            return Ok(Reserve::Denied("cost.already_reserved"));
        }
        reserved += amount;
        tx.execute(
            "update inference.budget set reserved_nano = $1",
            &[&reserved],
        )
        .await?;
        tx.commit().await?;
        Ok(Reserve::Granted(id))
    }

    async fn close_reservation(
        &self,
        id: Uuid,
        actual_nano: Option<u64>,
        now: OffsetDateTime,
    ) -> Result<(), StoreError> {
        let mut c = self.pool().get().await?;
        let tx = c.transaction().await?;
        tx.execute(
            "select 1 from inference.budget where singleton for update",
            &[],
        )
        .await?;
        let Some(r) = tx
            .query_opt("select amount_nano from inference.reservation where reservation_id = $1 and state = 'reserved' for update", &[&id])
            .await?
        else {
            return Err(reject(ErrorClass::Conflict, "cost.reservation_closed", "reservation is not open"));
        };
        let held: i64 = r.get(0);
        // Settlement never charges more than what was held: the hold was the worst case.
        let spent = actual_nano
            .and_then(|a| n(Some(a)))
            .map_or(0, |a| a.min(held));
        let state = if actual_nano.is_some() {
            "settled"
        } else {
            "released"
        };
        tx.execute(
            "update inference.reservation set state = $2, closed_at = $3 where reservation_id = $1",
            &[&id, &state, &now],
        )
        .await?;
        tx.execute("update inference.budget set reserved_nano = reserved_nano - $1, spent_nano = spent_nano + $2", &[&held, &spent]).await?;
        tx.commit().await?;
        Ok(())
    }

    /// Settles a reservation with the actual charge (capped at the held amount).
    pub async fn settle_reservation(
        &self,
        id: Uuid,
        actual_nano: u64,
        now: OffsetDateTime,
    ) -> Result<(), StoreError> {
        self.close_reservation(id, Some(actual_nano), now).await
    }

    /// Releases a reservation without charge (the call was never dispatched).
    pub async fn release_reservation(
        &self,
        id: Uuid,
        now: OffsetDateTime,
    ) -> Result<(), StoreError> {
        self.close_reservation(id, None, now).await
    }

    /// `(reserved, spent)` of the current budget, nano-USD.
    pub async fn budget_state(&self) -> Result<(u64, u64), StoreError> {
        let c = self.pool().get().await?;
        let r = c
            .query_one(
                "select reserved_nano, spent_nano from inference.budget",
                &[],
            )
            .await?;
        Ok((
            u64::try_from(r.get::<_, i64>(0)).unwrap_or(0),
            u64::try_from(r.get::<_, i64>(1)).unwrap_or(0),
        ))
    }

    /// Records one attempt's usage exactly once. Returns whether a row was inserted (`false` for a
    /// replay). Unknown counts stay NULL; Claude charges use the revision in force at the start time.
    pub async fn record_usage(&self, u: &UsageInput) -> Result<bool, StoreError> {
        let (rev, calc): (Option<Uuid>, Option<i64>) = match u.provider {
            Provider::Claude => match self
                .price_at(Provider::Claude, &u.model_id, u.started_at)
                .await?
            {
                Some((id, p)) => (
                    Some(id),
                    calculated_cost_nano(&u.tokens, &p).and_then(|c| i64::try_from(c).ok()),
                ),
                None => (None, None),
            },
            // Local and NIM free-tier attempts are verified no-fee: a known zero.
            _ => (None, Some(0)),
        };
        let latency = i32::try_from((u.ended_at - u.started_at).whole_milliseconds().max(0))
            .unwrap_or(i32::MAX);
        let c = self.pool().get().await?;
        let inserted = c
            .execute(
                "insert into inference.usage
                   (attempt_id, request_id, provider, model_id, agent_id, task_id, started_at, ended_at, outcome,
                    input_tokens, output_tokens, cache_read_tokens, cache_write_tokens, source, price_revision,
                    billed_nano, calculated_nano, latency_ms)
                 values ($1,$2,$3,$4,$5,$6,$7,$8,$9,$10,$11,$12,$13,$14,$15,$16,$17,$18)
                 on conflict (attempt_id) do nothing",
                &[
                    &u.attempt_id, &u.request_id, &u.provider.as_str(), &u.model_id, &u.agent_id, &u.task_id,
                    &u.started_at, &u.ended_at, &u.outcome, &n(u.tokens.input), &n(u.tokens.output),
                    &n(u.tokens.cache_read), &n(u.tokens.cache_write), &u.source, &rev,
                    &n(u.billed_nano), &calc, &latency,
                ],
            )
            .await?;
        Ok(inserted == 1)
    }

    /// Aggregate usage in `[from, to)`.
    pub async fn usage_summary(
        &self,
        from: OffsetDateTime,
        to: OffsetDateTime,
    ) -> Result<UsageSummary, StoreError> {
        let c = self.pool().get().await?;
        let r = c
            .query_one(
                "select count(*), coalesce(sum(input_tokens), 0)::bigint, coalesce(sum(output_tokens), 0)::bigint,
                        count(*) filter (where input_tokens is null or output_tokens is null),
                        coalesce(sum(calculated_nano), 0)::bigint, count(*) filter (where calculated_nano is null),
                        coalesce(sum(billed_nano), 0)::bigint
                 from inference.usage where started_at >= $1 and started_at < $2",
                &[&from, &to],
            )
            .await?;
        Ok(UsageSummary {
            attempts: r.get(0),
            input_tokens: r.get(1),
            output_tokens: r.get(2),
            unknown_usage: r.get(3),
            calculated_nano: r.get(4),
            unknown_cost: r.get(5),
            billed_nano: r.get(6),
        })
    }

    /// What the non-Claude usage in `[from, to)` would have cost on `claude_model`, priced with the
    /// revision in force at each attempt's start. Rows that cannot be priced are counted, not zeroed.
    pub async fn claude_equivalent(
        &self,
        claude_model: &str,
        from: OffsetDateTime,
        to: OffsetDateTime,
    ) -> Result<Equivalent, StoreError> {
        let rows = {
            let c = self.pool().get().await?;
            c.query(
                "select started_at, input_tokens, output_tokens from inference.usage
                 where provider <> 'claude' and started_at >= $1 and started_at < $2",
                &[&from, &to],
            )
            .await?
        };
        let (mut known, mut unknown) = (0u128, 0i64);
        for r in rows {
            let at: OffsetDateTime = r.get(0);
            let t = Tokens {
                input: r
                    .get::<_, Option<i64>>(1)
                    .and_then(|v| u64::try_from(v).ok()),
                output: r
                    .get::<_, Option<i64>>(2)
                    .and_then(|v| u64::try_from(v).ok()),
                ..Tokens::default()
            };
            // Comparison uses uncached input and output rates only.
            let p = self.price_at(Provider::Claude, claude_model, at).await?;
            match p.and_then(|(_, p)| {
                calculated_cost_nano(
                    &t,
                    &Price {
                        cache_read: None,
                        cache_write: None,
                        ..p
                    },
                )
            }) {
                Some(c) => known += c,
                None => unknown += 1,
            }
        }
        Ok(Equivalent {
            known_nano: known,
            unknown_rows: unknown,
        })
    }
}
