//! `MemoryService`: policy-gated durable memory (REQ-MEM-001..004, REQ-LIFE-001, REQ-RET-002,
//! REQ-RET-004).
//!
//! Every call authenticates the principal and checks policy first. Reads filter by principal, scope,
//! classification, validity and expiry in the query, before any record is opened or ranked; a prompt
//! never receives anything above `internal`. Failure of the store is `unavailable`; a search that finds
//! nothing is a successful, empty answer.

use jarvis_contracts::v1::{
    MemoryCorrectRequest, MemoryExportRequest, MemoryExportResponse, MemoryForgetRequest,
    MemoryForgetResponse, MemoryHit, MemoryListRequest, MemoryListResponse, MemoryRecord,
    MemorySearchRequest, MemorySearchResponse, RememberRequest, RememberResponse,
    memory_service_server::MemoryService,
};
use jarvis_domain::memory::{self, Candidate, Doc, class_rank};
use jarvis_store::{MemoryFilter, MemoryRow, NewMemory};
use time::OffsetDateTime;
use tonic::{Request, Response, Status};
use tracing::error;
use uuid::Uuid;

use crate::service::Svc;

const SEMANTIC_OFF: &str = "unavailable: no embedding model configured; results are lexical";
const SEMANTIC_ON: &str = "local multilingual-e5-small fused with BM25 (reciprocal rank)";
/// Embedding gate chosen on a small authored set (eval/history/memory.json): a candidate needs cosine >= floor and
/// within `margin` of the best one. Not a general constant: see ADR-039.
const GATE: memory::SemanticGate = memory::SemanticGate {
    floor: 0.82,
    margin: 0.03,
};
const CANDIDATE_CAP: i64 = 2000;

fn unavailable(e: &impl std::fmt::Display) -> Status {
    error!(error = %e, "memory store failure");
    Status::unavailable("memory store unavailable")
}

fn record(r: &MemoryRow) -> MemoryRecord {
    MemoryRecord {
        memory_id: r.memory_id.to_string(),
        memory_type: r.mtype.clone(),
        scope: r.scope.clone(),
        classification: r.classification.clone(),
        content: r.content.clone(),
        source_kind: r.source_kind.clone(),
        source_ref: r.source_ref.clone(),
        confirmed: r.confirmed,
        confidence: r.confidence.unwrap_or(0.0),
        valid_until: r.valid_until.unwrap_or(0),
        retention_days: r
            .retention_days
            .and_then(|d| u32::try_from(d).ok())
            .unwrap_or(0),
        revision: r.revision,
        created_at: r.created_at,
        updated_at: r.updated_at,
    }
}

fn parse_id(s: &str) -> Result<Uuid, Status> {
    Uuid::parse_str(s).map_err(|_| Status::invalid_argument("memory_id is not a valid id"))
}

fn at(unix: i64) -> Result<Option<OffsetDateTime>, Status> {
    if unix == 0 {
        return Ok(None);
    }
    OffsetDateTime::from_unix_timestamp(unix)
        .map(Some)
        .map_err(|_| Status::invalid_argument("valid_until is out of range"))
}

impl crate::Daemon {
    /// Filter-then-rank search shared by the gRPC service and chat. Policy for the caller is checked by
    /// the caller; this applies scope, classification, validity and expiry in the query, then ranks.
    #[allow(clippy::too_many_arguments)]
    pub(crate) async fn memory_search(
        &self,
        principal: &str,
        query: &str,
        scopes: &[String],
        max_class: u8,
        mtype: Option<&str>,
        limit: usize,
        budget: usize,
    ) -> Result<(Vec<MemoryHit>, usize), Status> {
        let now = self.clock.now();
        let _ = self.store.purge_expired_memories(now).await;
        let rows = self
            .store
            .memory_candidates(&MemoryFilter {
                principal,
                scopes,
                max_class,
                mtype,
                now,
                limit: CANDIDATE_CAP,
            })
            .await
            .map_err(|e| unavailable(&e))?;
        let docs: Vec<Doc> = rows
            .iter()
            .map(|m| Doc {
                id: m.memory_id.to_string(),
                content: m.content.clone(),
                #[allow(clippy::cast_precision_loss)]
                age_days: (now.unix_timestamp() - m.updated_at).max(0) as f64 / 86_400.0,
                confirmed: m.confirmed,
                confidence: m.confidence,
            })
            .collect();
        let scored = match self.memory_embed.get().cloned() {
            None => memory::rank(query, &docs, 240),
            Some(model) => {
                let items: Vec<(String, i64, String)> = rows
                    .iter()
                    .map(|m| (m.memory_id.to_string(), m.updated_at, m.content.clone()))
                    .collect();
                let q = query.to_owned();
                match tokio::task::spawn_blocking(move || model.cosines(&q, &items)).await {
                    Ok(Ok(cos)) => memory::rank_hybrid(query, &docs, &cos, GATE, 240),
                    // The embedding is an addition: if it fails the search still answers, lexically.
                    Ok(Err(e)) => {
                        tracing::warn!(error = %e, "memory embedding failed; lexical search only");
                        memory::rank(query, &docs, 240)
                    }
                    Err(e) => {
                        tracing::warn!(error = %e, "memory embedding task failed; lexical search only");
                        memory::rank(query, &docs, 240)
                    }
                }
            }
        };
        let mut ranked = memory::fit_budget(scored, budget);
        ranked.truncate(limit);
        let hits = ranked
            .into_iter()
            .filter_map(|s| {
                let m = rows.iter().find(|m| m.memory_id.to_string() == s.id)?;
                Some(MemoryHit {
                    memory_id: s.id,
                    memory_type: m.mtype.clone(),
                    scope: m.scope.clone(),
                    classification: m.classification.clone(),
                    source_kind: m.source_kind.clone(),
                    source_ref: m.source_ref.clone(),
                    excerpt: s.excerpt,
                    lexical: s.lexical,
                    recency: s.recency,
                    provenance: s.provenance,
                    score: s.total,
                })
            })
            .collect();
        Ok((hits, rows.len()))
    }
}

#[tonic::async_trait]
impl MemoryService for Svc {
    async fn remember(
        &self,
        req: Request<RememberRequest>,
    ) -> Result<Response<RememberResponse>, Status> {
        let principal = self
            .authorize_principal(&req, |r| r.principal_id.clone(), "memory.write")
            .await?;
        let r = req.into_inner();
        // The owner stating something is the confirmation.
        let confirmed = r.confirmed || r.source_kind == "owner_stated";
        let confidence = (r.confidence > 0.0).then_some(r.confidence);
        let retention = (r.retention_days > 0).then_some(r.retention_days);
        let cand = Candidate {
            mtype: &r.memory_type,
            scope: &r.scope,
            classification: &r.classification,
            content: &r.content,
            source_kind: &r.source_kind,
            source_ref: &r.source_ref,
            confirmed,
            confidence,
            retention_days: retention,
        };
        memory::validate(&cand).map_err(|e| Status::invalid_argument(e.to_string()))?;
        if r.classification == "sensitive" {
            crate::stream::authorize(&self.0, &principal, "memory.sensitive").await?;
        }
        let new = NewMemory {
            principal: &principal,
            mtype: &r.memory_type,
            scope: &r.scope,
            classification: &r.classification,
            content: &r.content,
            source_kind: &r.source_kind,
            source_ref: &r.source_ref,
            confirmed,
            confidence,
            retention_days: retention,
            valid_until: at(r.valid_until)?,
        };
        let out = self
            .0
            .store
            .remember(&new, self.0.clock.now())
            .await
            .map_err(|e| unavailable(&e))?;
        self.0.inc("memory.remembered");
        Ok(Response::new(RememberResponse {
            memory_id: out.memory_id.to_string(),
            duplicate: out.duplicate,
        }))
    }

    async fn search(
        &self,
        req: Request<MemorySearchRequest>,
    ) -> Result<Response<MemorySearchResponse>, Status> {
        let principal = self
            .authorize_principal(&req, |r| r.principal_id.clone(), "memory.read")
            .await?;
        let r = req.into_inner();
        if r.query.trim().is_empty() || memory::tokens(&r.query).is_empty() {
            return Err(Status::invalid_argument(
                "the query has no searchable words",
            ));
        }
        let mut max_class = match r.max_classification.as_str() {
            "" | "internal" => 1,
            "public" => 0,
            "sensitive" => 2,
            _ => {
                return Err(Status::invalid_argument(
                    "max_classification must be public, internal or sensitive",
                ));
            }
        };
        match r.purpose.as_str() {
            // What may enter a prompt never exceeds `internal`, whatever the caller asks.
            "" | "prompt" => max_class = max_class.min(class_rank("internal")),
            "owner_view" => {}
            _ => {
                return Err(Status::invalid_argument(
                    "purpose must be prompt or owner_view",
                ));
            }
        }
        if max_class >= class_rank("sensitive") {
            crate::stream::authorize(&self.0, &principal, "memory.sensitive").await?;
        }
        let scopes: Vec<String> = if r.scopes.is_empty() {
            vec!["global".into()]
        } else {
            r.scopes.clone()
        };
        if scopes.len() > 16 || scopes.iter().any(|s| !memory::valid_scope(s)) {
            return Err(Status::invalid_argument("scopes are invalid"));
        }
        let mtype = (!r.memory_type.is_empty()).then_some(r.memory_type.as_str());
        if mtype.is_some_and(|t| memory::MemoryType::parse(t).is_none()) {
            return Err(Status::invalid_argument("unknown memory type"));
        }
        let limit = if r.limit == 0 { 10 } else { r.limit.min(50) } as usize;
        let budget = if r.token_budget == 0 {
            800
        } else {
            r.token_budget.min(4000)
        } as usize;
        let (hits, candidates) = self
            .0
            .memory_search(
                &principal, &r.query, &scopes, max_class, mtype, limit, budget,
            )
            .await?;
        self.0.inc("memory.searches");
        Ok(Response::new(MemorySearchResponse {
            no_result: hits.is_empty(),
            hits,
            candidates: u32::try_from(candidates).unwrap_or(u32::MAX),
            semantic_index: if self.0.memory_embed.get().is_some() {
                SEMANTIC_ON
            } else {
                SEMANTIC_OFF
            }
            .into(),
        }))
    }

    async fn list(
        &self,
        req: Request<MemoryListRequest>,
    ) -> Result<Response<MemoryListResponse>, Status> {
        let principal = self
            .authorize_principal(&req, |r| r.principal_id.clone(), "memory.read")
            .await?;
        let r = req.into_inner();
        let scope = if r.scope.is_empty() {
            "global".to_owned()
        } else {
            r.scope
        };
        if !memory::valid_scope(&scope) {
            return Err(Status::invalid_argument("scope is invalid"));
        }
        let sensitive = crate::stream::authorize(&self.0, &principal, "memory.sensitive")
            .await
            .is_ok();
        let rows = self
            .0
            .store
            .memory_candidates(&MemoryFilter {
                principal: &principal,
                scopes: &[scope],
                max_class: if sensitive { 2 } else { 1 },
                mtype: None,
                now: self.0.clock.now(),
                limit: i64::from(if r.limit == 0 { 100 } else { r.limit.min(500) }),
            })
            .await
            .map_err(|e| unavailable(&e))?;
        Ok(Response::new(MemoryListResponse {
            records: rows.iter().map(record).collect(),
        }))
    }

    async fn correct(
        &self,
        req: Request<MemoryCorrectRequest>,
    ) -> Result<Response<MemoryRecord>, Status> {
        let principal = self
            .authorize_principal(&req, |r| r.principal_id.clone(), "memory.correct")
            .await?;
        let r = req.into_inner();
        let id = parse_id(&r.memory_id)?;
        let cur = self
            .0
            .store
            .get_memory(&principal, id)
            .await
            .map_err(|e| unavailable(&e))?
            .ok_or_else(|| Status::not_found("no such memory"))?;
        if cur.classification == "sensitive" {
            crate::stream::authorize(&self.0, &principal, "memory.sensitive").await?;
        }
        // A correction is the owner's word: it is validated like a new record and becomes confirmed.
        memory::validate(&Candidate {
            mtype: &cur.mtype,
            scope: &cur.scope,
            classification: &cur.classification,
            content: &r.content,
            source_kind: "owner_stated",
            source_ref: &cur.source_ref,
            confirmed: true,
            confidence: None,
            retention_days: None,
        })
        .map_err(|e| Status::invalid_argument(e.to_string()))?;
        let reason: String = r.reason.chars().take(200).collect();
        let row = self
            .0
            .store
            .correct_memory(&principal, id, &r.content, &reason, self.0.clock.now())
            .await
            .map_err(|e| unavailable(&e))?
            .ok_or_else(|| Status::not_found("no such memory"))?;
        self.0.inc("memory.corrected");
        Ok(Response::new(record(&row)))
    }

    async fn forget(
        &self,
        req: Request<MemoryForgetRequest>,
    ) -> Result<Response<MemoryForgetResponse>, Status> {
        let principal = self
            .authorize_principal(&req, |r| r.principal_id.clone(), "memory.delete")
            .await?;
        let id = parse_id(&req.get_ref().memory_id)?;
        let done = self
            .0
            .store
            .forget_memory(&principal, id, self.0.clock.now())
            .await
            .map_err(|e| unavailable(&e))?;
        if !done {
            return Err(Status::not_found("no such memory"));
        }
        self.0.inc("memory.forgotten");
        Ok(Response::new(MemoryForgetResponse { deleted: true }))
    }

    async fn export(
        &self,
        req: Request<MemoryExportRequest>,
    ) -> Result<Response<MemoryExportResponse>, Status> {
        let principal = self
            .authorize_principal(&req, |r| r.principal_id.clone(), "memory.export")
            .await?;
        let sensitive = crate::stream::authorize(&self.0, &principal, "memory.sensitive")
            .await
            .is_ok();
        let all = self
            .0
            .store
            .export_memories(&principal)
            .await
            .map_err(|e| unavailable(&e))?;
        let records: Vec<serde_json::Value> = all
            .iter()
            .filter(|(m, _)| sensitive || m.classification != "sensitive")
            .map(|(m, hist)| {
                serde_json::json!({
                    "memory_id": m.memory_id.to_string(), "type": m.mtype, "scope": m.scope, "classification": m.classification,
                    "content": m.content, "source_kind": m.source_kind, "source_ref": m.source_ref,
                    "confirmed": m.confirmed, "confidence": m.confidence, "valid_until": m.valid_until,
                    "retention_days": m.retention_days, "revision": m.revision,
                    "created_at": m.created_at, "updated_at": m.updated_at,
                    "history": hist.iter().map(|(rev, c, why)| serde_json::json!({"revision": rev, "content": c, "reason": why})).collect::<Vec<_>>(),
                })
            })
            .collect();
        let json = serde_json::to_string_pretty(
            &serde_json::json!({"format": "jarvis.memory.export.v1", "records": records}),
        )
        .map_err(|_| Status::internal("export could not be encoded"))?;
        let ev = jarvis_store::AuditEvent {
            actor: &principal,
            action: "memory.exported",
            subject: "-",
            outcome: "ok",
        };
        if let Err(e) = self.0.store.audit(&ev, self.0.clock.now()).await {
            return Err(unavailable(&e));
        }
        Ok(Response::new(MemoryExportResponse {
            json,
            disclosure: "This export is plaintext and not encrypted; copies already exported, and backups made before a deletion, are outside the Core's control.".into(),
        }))
    }
}

/// What a paired remote device may do with memory: read what is not sensitive, never write. Sensitive memories never leave the
/// Core host (the data class rule), whatever the device's policy says, and remembering, correcting, forgetting and exporting
/// stay on the host (ADR-029).
#[derive(Clone)]
pub(crate) struct ReadOnlyMemory(pub(crate) Svc);

fn host_only<T>() -> Result<Response<T>, Status> {
    Err(Status::permission_denied(
        "memories can only be changed or exported on the Core host",
    ))
}

#[tonic::async_trait]
impl MemoryService for ReadOnlyMemory {
    async fn search(
        &self,
        req: Request<MemorySearchRequest>,
    ) -> Result<Response<MemorySearchResponse>, Status> {
        if req.get_ref().max_classification == "sensitive" {
            return Err(Status::permission_denied(
                "sensitive memories are not available on remote devices",
            ));
        }
        let mut r = MemoryService::search(&self.0, req).await?;
        r.get_mut().hits.retain(|h| h.classification != "sensitive");
        Ok(r)
    }

    async fn list(
        &self,
        req: Request<MemoryListRequest>,
    ) -> Result<Response<MemoryListResponse>, Status> {
        let mut r = MemoryService::list(&self.0, req).await?;
        r.get_mut()
            .records
            .retain(|m| m.classification != "sensitive");
        Ok(r)
    }

    async fn remember(
        &self,
        _: Request<RememberRequest>,
    ) -> Result<Response<RememberResponse>, Status> {
        host_only()
    }

    async fn correct(
        &self,
        _: Request<MemoryCorrectRequest>,
    ) -> Result<Response<MemoryRecord>, Status> {
        host_only()
    }

    async fn forget(
        &self,
        _: Request<MemoryForgetRequest>,
    ) -> Result<Response<MemoryForgetResponse>, Status> {
        host_only()
    }

    async fn export(
        &self,
        _: Request<MemoryExportRequest>,
    ) -> Result<Response<MemoryExportResponse>, Status> {
        host_only()
    }
}
