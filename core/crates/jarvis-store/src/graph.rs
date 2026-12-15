//! Temporal knowledge graph with provenance and scoped, bounded retrieval (REQ-KNW-001..004).

#![allow(clippy::too_many_arguments)]

use std::collections::{HashMap, HashSet};

use jarvis_contracts::v1::ErrorClass;
use jarvis_domain::DomainError;
use jarvis_domain::graph::{self as g, GraphError};
use time::OffsetDateTime;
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

fn bad(e: GraphError) -> StoreError {
    match e {
        GraphError::BadType => reject(
            ErrorClass::InvalidArgument,
            "kg.bad_type",
            "unknown entity type",
        ),
        GraphError::BadScope => reject(
            ErrorClass::InvalidArgument,
            "kg.bad_scope",
            "unknown access scope",
        ),
        GraphError::BadPredicate => reject(
            ErrorClass::InvalidArgument,
            "kg.bad_predicate",
            "unknown relation",
        ),
        GraphError::BadEndpoint => reject(
            ErrorClass::InvalidArgument,
            "kg.bad_endpoint",
            "the relation does not allow these entity types",
        ),
        GraphError::BadConfidence => reject(
            ErrorClass::InvalidArgument,
            "kg.bad_confidence",
            "confidence must be within 0 and 1",
        ),
        GraphError::BadInterval => reject(
            ErrorClass::InvalidArgument,
            "kg.bad_interval",
            "the validity interval is empty",
        ),
    }
}

/// A claim as a reader sees it.
#[derive(Debug, Clone, PartialEq)]
pub struct ClaimView {
    /// Claim id.
    pub claim_id: Uuid,
    /// Subject.
    pub subject: Uuid,
    /// Relation.
    pub predicate: String,
    /// Object.
    pub object: Uuid,
    /// Confidence.
    pub confidence: f64,
    /// State: PROMOTED, SUPERSEDED (historical) or CONTESTED (uncertain).
    pub state: String,
    /// Generated inference, never a recorded fact.
    pub inferred: bool,
    /// Same-set claims contradict each other.
    pub contradiction_set: Option<Uuid>,
}

/// One edge returned by an expansion. It is data to quote, never an instruction to follow.
#[derive(Debug, Clone, PartialEq)]
pub struct Edge {
    /// Claim.
    pub claim: ClaimView,
    /// Subject label.
    pub subject_label: String,
    /// Object label.
    pub object_label: String,
    /// Hops from the nearest seed.
    pub depth: u32,
}

const CLAIM_COLS: &str =
    "claim_id, subject_id, predicate, object_id, confidence, state, generated, contradiction_set";

fn view(r: &tokio_postgres::Row) -> ClaimView {
    ClaimView {
        claim_id: r.get(0),
        subject: r.get(1),
        predicate: r.get(2),
        object: r.get(3),
        confidence: r.get(4),
        state: r.get(5),
        inferred: r.get(6),
        contradiction_set: r.get(7),
    }
}

impl Store {
    /// Adds an entity with its aliases.
    pub async fn kg_add_entity(
        &self,
        etype: &str,
        label: &str,
        aliases: &[&str],
        scope: &str,
        now: OffsetDateTime,
    ) -> Result<Uuid, StoreError> {
        if !g::ENTITY_TYPES.contains(&etype) {
            return Err(bad(GraphError::BadType));
        }
        if g::rank(scope).is_none() {
            return Err(bad(GraphError::BadScope));
        }
        if label.trim().is_empty() || label.len() > 200 {
            return Err(reject(
                ErrorClass::InvalidArgument,
                "kg.bad_label",
                "the label must be 1 to 200 characters",
            ));
        }
        let id = Uuid::new_v4();
        let mut c = self.pool().get().await?;
        let tx = c.transaction().await?;
        tx.execute("insert into core.kg_entity (entity_id, etype, label, scope, created_at) values ($1,$2,$3,$4,$5)", &[&id, &etype, &label, &scope, &now]).await?;
        for a in aliases.iter().filter(|a| !a.trim().is_empty()) {
            tx.execute("insert into core.kg_alias (entity_id, alias) values ($1,$2) on conflict do nothing", &[&id, a]).await?;
        }
        tx.commit().await?;
        Ok(id)
    }

    /// Finds entities by canonical label or alias, restricted to scopes the caller may read.
    pub async fn kg_find(&self, text: &str, allowed: &[&str]) -> Result<Vec<Uuid>, StoreError> {
        let c = self.pool().get().await?;
        let allowed: Vec<&str> = allowed.to_vec();
        Ok(c.query(
            "select distinct e.entity_id from core.kg_entity e left join core.kg_alias a on a.entity_id = e.entity_id
             where (lower(e.label) = lower($1) or lower(a.alias) = lower($1)) and e.scope = any($2)",
            &[&text, &allowed],
        )
        .await?
        .iter()
        .map(|r| r.get(0))
        .collect())
    }

    /// Records where a piece of content came from.
    pub async fn kg_add_source(
        &self,
        uri: &str,
        content_hash: &str,
        scope: &str,
        acquired_at: OffsetDateTime,
    ) -> Result<Uuid, StoreError> {
        if g::rank(scope).is_none() {
            return Err(bad(GraphError::BadScope));
        }
        let id = Uuid::new_v4();
        let c = self.pool().get().await?;
        c.execute("insert into core.kg_source (source_id, uri, content_hash, scope, acquired_at) values ($1,$2,$3,$4,$5)", &[&id, &uri, &content_hash, &scope, &acquired_at])
            .await
            .map_err(|_| reject(ErrorClass::InvalidArgument, "kg.bad_source", "a source needs a uri and a sha-256 content hash"))?;
        Ok(id)
    }

    /// Asserts a claim as a CANDIDATE. The ontology is enforced, the claim's scope may not be less
    /// private than either endpoint, and for a functional relation a different object over an overlapping
    /// validity interval makes both claims CONTESTED instead of overwriting anything.
    pub async fn kg_assert(
        &self,
        subject: Uuid,
        predicate: &str,
        object: Uuid,
        confidence: f64,
        valid_from: OffsetDateTime,
        valid_to: Option<OffsetDateTime>,
        scope: &str,
        generated: bool,
        now: OffsetDateTime,
    ) -> Result<Uuid, StoreError> {
        if !(0.0..=1.0).contains(&confidence) {
            return Err(bad(GraphError::BadConfidence));
        }
        if valid_to.is_some_and(|t| t <= valid_from) {
            return Err(bad(GraphError::BadInterval));
        }
        let claim_rank = g::rank(scope).ok_or_else(|| bad(GraphError::BadScope))?;
        let mut c = self.pool().get().await?;
        let tx = c.transaction().await?;
        let ent = |id: Uuid| {
            let tx = &tx;
            async move {
                tx.query_opt(
                    "select etype, scope from core.kg_entity where entity_id = $1 for share",
                    &[&id],
                )
                .await
            }
        };
        let (Some(s), Some(o)) = (ent(subject).await?, ent(object).await?) else {
            return Err(reject(
                ErrorClass::InvalidArgument,
                "kg.unknown_entity",
                "the relation points at an entity that does not exist",
            ));
        };
        let pred = g::check_relation(predicate, &s.get::<_, String>(0), &o.get::<_, String>(0))
            .map_err(bad)?;
        for e in [&s, &o] {
            if g::rank(&e.get::<_, String>(1)).is_some_and(|r| r > claim_rank) {
                return Err(reject(
                    ErrorClass::PermissionDenied,
                    "kg.scope_too_open",
                    "a claim cannot be less private than the entities it connects",
                ));
            }
        }
        let id = Uuid::new_v4();
        tx.execute(
            "select 1 from core.kg_entity where entity_id = $1 for update",
            &[&subject],
        )
        .await?;
        let mut state = "CANDIDATE";
        let mut set: Option<Uuid> = None;
        if pred.functional {
            let rivals = tx
                .query(
                    "select claim_id, valid_from, valid_to, contradiction_set from core.kg_claim
                     where subject_id = $1 and predicate = $2 and object_id <> $3 and state in ('CANDIDATE','PROMOTED','CONTESTED')",
                    &[&subject, &predicate, &object],
                )
                .await?;
            let mine = (
                valid_from.unix_timestamp(),
                valid_to.map(OffsetDateTime::unix_timestamp),
            );
            let clashing: Vec<_> = rivals
                .iter()
                .filter(|r| {
                    g::overlaps(
                        mine,
                        (
                            r.get::<_, OffsetDateTime>(1).unix_timestamp(),
                            r.get::<_, Option<OffsetDateTime>>(2)
                                .map(OffsetDateTime::unix_timestamp),
                        ),
                    )
                })
                .collect();
            if !clashing.is_empty() {
                let existing = clashing.iter().find_map(|r| r.get::<_, Option<Uuid>>(3));
                let cs = existing.unwrap_or_else(Uuid::new_v4);
                for r in &clashing {
                    tx.execute("update core.kg_claim set state = 'CONTESTED', contradiction_set = $2 where claim_id = $1", &[&r.get::<_, Uuid>(0), &cs]).await?;
                }
                state = "CONTESTED";
                set = Some(cs);
            }
        }
        tx.execute(
            "insert into core.kg_claim (claim_id, subject_id, predicate, object_id, confidence, valid_from, valid_to, recorded_at, scope, state, generated, contradiction_set)
             values ($1,$2,$3,$4,$5,$6,$7,$8,$9,$10,$11,$12)",
            &[&id, &subject, &predicate, &object, &confidence, &valid_from, &valid_to, &now, &scope, &state, &generated, &set],
        )
        .await?;
        tx.commit().await?;
        Ok(id)
    }

    /// Attaches evidence to a claim. The source may not be more private than the claim exposing it.
    pub async fn kg_add_evidence(
        &self,
        claim: Uuid,
        source: Uuid,
        excerpt_hash: &str,
    ) -> Result<(), StoreError> {
        let c = self.pool().get().await?;
        let r = c
            .query_opt(
                "select c.scope, s.scope from core.kg_claim c, core.kg_source s where c.claim_id = $1 and s.source_id = $2",
                &[&claim, &source],
            )
            .await?
            .ok_or_else(|| reject(ErrorClass::InvalidArgument, "kg.unknown_ref", "unknown claim or source"))?;
        if g::rank(&r.get::<_, String>(1)) > g::rank(&r.get::<_, String>(0)) {
            return Err(reject(
                ErrorClass::PermissionDenied,
                "kg.source_more_private",
                "the source is more private than the claim that would expose it",
            ));
        }
        c.execute("insert into core.kg_evidence (claim_id, source_id, excerpt_hash) values ($1,$2,$3) on conflict do nothing", &[&claim, &source, &excerpt_hash])
            .await
            .map_err(|_| reject(ErrorClass::InvalidArgument, "kg.bad_evidence", "the excerpt hash must be a sha-256"))?;
        Ok(())
    }

    /// The owner promotes a claim to a fact. It needs at least one traceable source, must not be a
    /// generated inference, and must not be contested.
    pub async fn kg_promote(
        &self,
        claim: Uuid,
        by: &str,
        now: OffsetDateTime,
    ) -> Result<(), StoreError> {
        let mut c = self.pool().get().await?;
        let tx = c.transaction().await?;
        let owner = tx.query_opt("select 1 from security.principal where principal_id = $1 and kind = 'owner_device' and revoked_at is null", &[&by]).await?.is_some();
        if !owner {
            return Err(reject(
                ErrorClass::PermissionDenied,
                "owner.only",
                "only the owner promotes facts",
            ));
        }
        let r = tx
            .query_opt(
                "select state, generated from core.kg_claim where claim_id = $1 for update",
                &[&claim],
            )
            .await?
            .ok_or_else(|| {
                reject(
                    ErrorClass::InvalidArgument,
                    "kg.unknown_ref",
                    "unknown claim",
                )
            })?;
        let (state, generated): (String, bool) = (r.get(0), r.get(1));
        if generated {
            return Err(reject(
                ErrorClass::PermissionDenied,
                "kg.inference",
                "a generated inference is never promoted to a fact",
            ));
        }
        if state != "CANDIDATE" {
            return Err(reject(
                ErrorClass::Conflict,
                "kg.not_candidate",
                "only an uncontested candidate can be promoted",
            ));
        }
        let ev: i64 = tx
            .query_one(
                "select count(*) from core.kg_evidence where claim_id = $1",
                &[&claim],
            )
            .await?
            .get(0);
        if ev == 0 {
            return Err(reject(
                ErrorClass::PermissionDenied,
                "kg.no_provenance",
                "a fact needs at least one source with a content hash",
            ));
        }
        tx.execute("update core.kg_claim set state = 'PROMOTED', promoted_at = $2, promoted_by = $3 where claim_id = $1", &[&claim, &now, &by]).await?;
        append(
            &tx,
            &AuditEvent {
                actor: by,
                action: "kg.promoted",
                subject: &claim.to_string(),
                outcome: "ok",
            },
            now,
        )
        .await?;
        tx.commit().await?;
        Ok(())
    }

    /// Replaces a promoted claim as of `at`: the old one keeps its history (closed at `at`, state
    /// SUPERSEDED) and the new claim is created as a candidate that points at it.
    pub async fn kg_supersede(
        &self,
        old: Uuid,
        new_object: Uuid,
        at: OffsetDateTime,
        confidence: f64,
        now: OffsetDateTime,
    ) -> Result<Uuid, StoreError> {
        let mut c = self.pool().get().await?;
        let tx = c.transaction().await?;
        let r = tx
            .query_opt("select subject_id, predicate, scope, state, valid_from, valid_to from core.kg_claim where claim_id = $1 for update", &[&old])
            .await?
            .ok_or_else(|| reject(ErrorClass::InvalidArgument, "kg.unknown_ref", "unknown claim"))?;
        let (subject, predicate, scope, state): (Uuid, String, String, String) =
            (r.get(0), r.get(1), r.get(2), r.get(3));
        let (from, to): (OffsetDateTime, Option<OffsetDateTime>) = (r.get(4), r.get(5));
        if state != "PROMOTED" || at <= from || to.is_some_and(|t| at >= t) {
            return Err(reject(
                ErrorClass::Conflict,
                "kg.cannot_supersede",
                "only a promoted claim can be superseded, at a time inside its validity",
            ));
        }
        tx.execute(
            "update core.kg_claim set state = 'SUPERSEDED', valid_to = $2 where claim_id = $1",
            &[&old, &at],
        )
        .await?;
        let id = Uuid::new_v4();
        let types = tx.query_one("select s.etype, o.etype from core.kg_entity s, core.kg_entity o where s.entity_id = $1 and o.entity_id = $2", &[&subject, &new_object]).await.map_err(|_| reject(ErrorClass::InvalidArgument, "kg.unknown_entity", "unknown entity"))?;
        g::check_relation(
            &predicate,
            &types.get::<_, String>(0),
            &types.get::<_, String>(1),
        )
        .map_err(bad)?;
        tx.execute(
            "insert into core.kg_claim (claim_id, subject_id, predicate, object_id, confidence, valid_from, valid_to, recorded_at, scope, state, supersedes)
             values ($1,$2,$3,$4,$5,$6,$7,$8,$9,'CANDIDATE',$10)",
            &[&id, &subject, &predicate, &new_object, &confidence, &at, &to, &now, &scope, &old],
        )
        .await?;
        tx.commit().await?;
        Ok(id)
    }

    /// The owner settles a contradiction: the winner is promoted if it has provenance, the rest are
    /// superseded and kept.
    pub async fn kg_resolve(
        &self,
        set: Uuid,
        winner: Uuid,
        by: &str,
        now: OffsetDateTime,
    ) -> Result<(), StoreError> {
        let mut c = self.pool().get().await?;
        let tx = c.transaction().await?;
        let owner = tx.query_opt("select 1 from security.principal where principal_id = $1 and kind = 'owner_device' and revoked_at is null", &[&by]).await?.is_some();
        if !owner {
            return Err(reject(
                ErrorClass::PermissionDenied,
                "owner.only",
                "only the owner settles a contradiction",
            ));
        }
        let members: Vec<Uuid> = tx.query("select claim_id from core.kg_claim where contradiction_set = $1 and state = 'CONTESTED' for update", &[&set]).await?.iter().map(|r| r.get(0)).collect();
        if !members.contains(&winner) {
            return Err(reject(
                ErrorClass::Conflict,
                "kg.not_in_set",
                "the winner is not part of this open contradiction",
            ));
        }
        let ev: i64 = tx
            .query_one(
                "select count(*) from core.kg_evidence where claim_id = $1",
                &[&winner],
            )
            .await?
            .get(0);
        if ev == 0 {
            return Err(reject(
                ErrorClass::PermissionDenied,
                "kg.no_provenance",
                "the winning claim needs provenance",
            ));
        }
        for m in members {
            if m == winner {
                tx.execute("update core.kg_claim set state = 'PROMOTED', promoted_at = $2, promoted_by = $3 where claim_id = $1", &[&m, &now, &by]).await?;
            } else {
                tx.execute("update core.kg_claim set state = 'SUPERSEDED', valid_to = coalesce(valid_to, $2) where claim_id = $1", &[&m, &now]).await?;
            }
        }
        append(
            &tx,
            &AuditEvent {
                actor: by,
                action: "kg.contradiction_resolved",
                subject: &set.to_string(),
                outcome: "ok",
            },
            now,
        )
        .await?;
        tx.commit().await?;
        Ok(())
    }

    /// What was true about `entity` at `valid_at`, as recorded by `known_at`. Superseded claims are
    /// returned for the period they held; contested ones are returned labelled CONTESTED.
    pub async fn kg_as_of(
        &self,
        entity: Uuid,
        valid_at: OffsetDateTime,
        known_at: OffsetDateTime,
        allowed: &[&str],
    ) -> Result<Vec<ClaimView>, StoreError> {
        let c = self.pool().get().await?;
        let allowed: Vec<&str> = allowed.to_vec();
        Ok(c.query(
            &format!(
                "select {CLAIM_COLS} from core.kg_claim c
                 where (subject_id = $1 or object_id = $1) and scope = any($4) and recorded_at <= $3
                   and valid_from <= $2 and (valid_to is null or $2 < valid_to)
                   and (state = 'CONTESTED' or (state in ('PROMOTED','SUPERSEDED') and promoted_at is not null and promoted_at <= $3))
                   and not exists (select 1 from core.kg_entity e where e.entity_id in (c.subject_id, c.object_id) and e.scope <> all($4))
                 order by recorded_at, claim_id"
            ),
            &[&entity, &valid_at, &known_at, &allowed],
        )
        .await?
        .iter()
        .map(view)
        .collect())
    }

    /// Bounded graph expansion from `seeds` over currently valid, promoted claims. An edge is returned
    /// only if the claim and both of its entities are in `allowed` scopes, and a node is reached only
    /// through permitted edges, so nothing leaks through traversal. Inferences are returned only on
    /// request and always labelled.
    pub async fn kg_expand(
        &self,
        seeds: &[Uuid],
        allowed: &[&str],
        max_depth: u32,
        max_nodes: usize,
        include_inferred: bool,
        at: OffsetDateTime,
    ) -> Result<Vec<Edge>, StoreError> {
        let depth_cap = max_depth.min(g::MAX_DEPTH);
        let node_cap = max_nodes.min(g::MAX_NODES);
        let c = self.pool().get().await?;
        let allowed: Vec<&str> = allowed.to_vec();
        let mut seen: HashSet<Uuid> = HashSet::new();
        let mut frontier: Vec<Uuid> = Vec::new();
        for s in seeds {
            let ok = c
                .query_opt(
                    "select 1 from core.kg_entity where entity_id = $1 and scope = any($2)",
                    &[s, &allowed],
                )
                .await?
                .is_some();
            if ok && seen.insert(*s) {
                frontier.push(*s);
            }
        }
        let mut edges: Vec<Edge> = Vec::new();
        let mut seen_claims: HashSet<Uuid> = HashSet::new();
        let mut labels: HashMap<Uuid, String> = HashMap::new();
        for depth in 1..=depth_cap {
            if frontier.is_empty() || seen.len() >= node_cap {
                break;
            }
            let rows = c
                .query(
                    "select c.claim_id, c.subject_id, c.predicate, c.object_id, c.confidence, c.state, c.generated, c.contradiction_set, s.label, o.label
                     from core.kg_claim c
                     join core.kg_entity s on s.entity_id = c.subject_id and s.scope = any($2)
                     join core.kg_entity o on o.entity_id = c.object_id and o.scope = any($2)
                     where (c.subject_id = any($1) or c.object_id = any($1)) and c.scope = any($2)
                       and ((c.state = 'PROMOTED' and not c.generated) or ($4 and c.generated and c.state = 'CANDIDATE'))
                       and c.valid_from <= $3 and (c.valid_to is null or $3 < c.valid_to)
                     order by c.recorded_at, c.claim_id",
                    &[&frontier, &allowed, &at, &include_inferred],
                )
                .await?;
            let mut next = Vec::new();
            for r in &rows {
                let cv = view(r);
                if !seen_claims.insert(cv.claim_id) {
                    continue;
                }
                let (sl, ol): (String, String) = (r.get(8), r.get(9));
                labels.insert(cv.subject, sl.clone());
                labels.insert(cv.object, ol.clone());
                for n in [cv.subject, cv.object] {
                    if !seen.contains(&n) {
                        if seen.len() >= node_cap {
                            continue;
                        }
                        seen.insert(n);
                        next.push(n);
                    }
                }
                edges.push(Edge {
                    claim: cv,
                    subject_label: sl,
                    object_label: ol,
                    depth,
                });
            }
            frontier = next;
        }
        Ok(edges)
    }
}
