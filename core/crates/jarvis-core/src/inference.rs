//! The inference gateway (REQ-INF-*, REQ-ROUTE-*, REQ-CST-*, REQ-ANA-*): routes, gates cost,
//! limits NIM, streams, and accounts for every attempt.
//!
//! Order of every call: privacy/capability/cost filters (pure) -> egress approval and audit (remote
//! only) -> NIM slot or budget reservation -> network -> usage ledger. Nothing reaches a network
//! before the first three. A stream that does not finish yields [`Outcome::Incomplete`], which is a
//! different type from [`Outcome::Complete`] so partial text cannot be mistaken for a result.

use std::sync::Arc;
use std::time::Duration;

use jarvis_domain::identity::{IdentityDoc, compose_identity_block};
use jarvis_domain::inference::{
    Complexity, Dispatch, ModelProfile, Provider, Reason, Registry, RouteRequest, Tokens,
    evaluate_dispatch, retry_delay_ms, route, worst_case_nano,
};
use jarvis_domain::queue::Priority;
use jarvis_domain::{DataClass, DenyReason};
use jarvis_store::{Reserve, Slot, UsageInput};
use time::OffsetDateTime;
use tokio::sync::watch;
use tokio::time::Instant;
use uuid::Uuid;

use crate::Daemon;
use crate::egress::{EgressError, Gateway};
use crate::gate::PriorityGate;
use crate::http::{Endpoint, HttpError, Sse, post_json};

/// A chat message.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Message {
    /// `system`, `user` or `assistant`.
    pub role: &'static str,
    /// Text.
    pub content: String,
}

/// One inference request.
#[derive(Debug, Clone)]
pub struct InferRequest {
    /// Correlation id; every attempt of this request shares it.
    pub request_id: String,
    /// Conversation so far.
    pub messages: Vec<Message>,
    /// Highest classification of anything in `messages` (required: unclassified is refused).
    pub label: Option<DataClass>,
    /// Registered purpose of the transfer.
    pub purpose: String,
    /// Output cap (required for any paid model).
    pub max_output_tokens: Option<u32>,
    /// Simple or complex.
    pub complexity: Complexity,
    /// Structured output wanted.
    pub needs_schema: bool,
    /// Total time allowed, all candidates included.
    pub deadline: Duration,
    /// Agent that asked.
    pub agent_id: Option<String>,
    /// Queue priority.
    pub priority: Priority,
}

/// What came back.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Outcome {
    /// The provider finished the stream.
    Complete {
        /// Full text.
        text: String,
    },
    /// The stream broke, timed out, was cancelled or was malformed: `partial` must never trigger an action.
    Incomplete {
        /// Text received so far.
        partial: String,
        /// Why it stopped.
        why: &'static str,
    },
}

/// A finished call.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Answer {
    /// Result.
    pub outcome: Outcome,
    /// Provider that answered.
    pub provider: Provider,
    /// Model that answered.
    pub model_id: String,
    /// Registry version the route was decided on.
    pub registry_version: u32,
    /// Reason code of the first choice and of every skipped candidate: explains the decision.
    pub reasons: Vec<String>,
    /// Token counts when known.
    pub tokens: Tokens,
}

/// No model could be used. Explicit, never a silent downgrade or a fabricated answer.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Unavailable {
    /// Registry version.
    pub registry_version: u32,
    /// Every candidate and why it was not used.
    pub reasons: Vec<String>,
    /// When capacity is expected back, if known.
    pub retry_after_ms: Option<u64>,
}

/// Where a model is served.
#[derive(Debug, Clone)]
pub struct Binding {
    /// Model profile (must be in the registry).
    pub model_id: String,
    /// Endpoint.
    pub endpoint: Endpoint,
}

/// The gateway.
pub struct InferenceGateway {
    daemon: Arc<Daemon>,
    egress: Arc<Gateway>,
    registry: Registry,
    bindings: Vec<Binding>,
    identity: Option<IdentityDoc>,
    cancel: watch::Sender<bool>,
    gate: PriorityGate,
}

fn body(model: &str, msgs: &[(String, &'static str)], max: Option<u32>) -> String {
    let m: Vec<serde_json::Value> = msgs
        .iter()
        .map(|(c, r)| serde_json::json!({ "role": r, "content": c }))
        .collect();
    let mut v = serde_json::json!({ "model": model, "messages": m, "stream": true,
        "stream_options": { "include_usage": true } });
    if let Some(n) = max {
        v["max_tokens"] = n.into();
    }
    v.to_string()
}

struct Streamed {
    text: String,
    tokens: Tokens,
    result: Result<(), &'static str>,
}

async fn read_stream(
    mut resp: crate::http::Response,
    until: Instant,
    mut cancel: watch::Receiver<bool>,
) -> Streamed {
    let (mut text, mut tokens, mut sse, mut done) =
        (String::new(), Tokens::default(), Sse::default(), false);
    let result = loop {
        let next = tokio::select! {
            r = tokio::time::timeout_at(until, resp.next_chunk()) => match r {
                Err(_) => break Err("timeout"),
                Ok(r) => r,
            },
            _ = cancel.changed() => break Err("cancelled"),
        };
        match next {
            Err(_) => break Err("stream_broken"),
            Ok(None) => {
                break if done {
                    Ok(())
                } else {
                    Err("stream_ended_early")
                };
            }
            Ok(Some(bytes)) => {
                let Ok(events) = sse.feed(&bytes) else {
                    break Err("malformed");
                };
                for e in events {
                    if e == "[DONE]" {
                        done = true;
                        continue;
                    }
                    let Ok(v) = serde_json::from_str::<serde_json::Value>(&e) else {
                        return Streamed {
                            text,
                            tokens,
                            result: Err("malformed"),
                        };
                    };
                    if let Some(c) = v["choices"][0]["delta"]["content"].as_str() {
                        text.push_str(c);
                    }
                    if let Some(u) = v.get("usage").filter(|u| u.is_object()) {
                        tokens.input = u["prompt_tokens"].as_u64();
                        tokens.output = u["completion_tokens"].as_u64();
                    }
                }
            }
        }
    };
    Streamed {
        text,
        tokens,
        result,
    }
}

impl InferenceGateway {
    /// Builds a gateway. `bindings` must name registered models only.
    #[must_use]
    pub fn new(
        daemon: Arc<Daemon>,
        egress: Arc<Gateway>,
        registry: Registry,
        bindings: Vec<Binding>,
        identity: Option<IdentityDoc>,
    ) -> Self {
        let (cancel, _) = watch::channel(false);
        Self {
            daemon,
            egress,
            registry,
            bindings,
            identity,
            cancel,
            gate: PriorityGate::new(4, Duration::from_secs(2)),
        }
    }

    /// Replaces the admission gate (concurrent requests, aging step).
    #[must_use]
    pub fn with_gate(mut self, slots: usize, age_step: Duration) -> Self {
        self.gate = PriorityGate::new(slots, age_step);
        self
    }

    /// Cancels every in-flight stream of this gateway; each records a `cancelled` usage row.
    pub fn cancel_all(&self) {
        let _ = self.cancel.send(true);
        // Re-arm for later calls.
        let tx = self.cancel.clone();
        tokio::spawn(async move {
            tokio::time::sleep(Duration::from_millis(50)).await;
            let _ = tx.send(false);
        });
    }

    fn binding(&self, m: &ModelProfile) -> Option<&Binding> {
        self.bindings.iter().find(|b| b.model_id == m.model_id)
    }

    /// Runs one request through route -> gates -> network -> ledger.
    pub async fn infer(&self, req: &InferRequest) -> Result<Answer, Unavailable> {
        let d = &self.daemon;
        let until = Instant::now() + req.deadline;
        let Some(_permit) = self.gate.acquire(req.priority, req.deadline).await else {
            return Err(self.down("queue_deadline", &[]));
        };
        let store = &d.store;
        let now = || d.clock.now();
        let mut reasons: Vec<String> = Vec::new();
        let policy = store
            .cost_policy()
            .await
            .map_err(|_| self.down("store_unavailable", &[]))?;
        let quota = store
            .nim_has_capacity(now())
            .await
            .map_err(|_| self.down("store_unavailable", &[]))?;
        let tokens_in = u32::try_from(
            req.messages
                .iter()
                .map(|m| m.content.len() / 3 + 1)
                .sum::<usize>(),
        )
        .unwrap_or(u32::MAX);
        let routed = route(
            &self.registry,
            &RouteRequest {
                context_class: req.label.unwrap_or(DataClass::Secret),
                input_tokens: tokens_in,
                needs_schema: req.needs_schema,
                complexity: req.complexity,
                egress_open: d.egress_allowed(),
                nim_quota_available: quota,
                policy,
            },
        );
        for (m, why) in &routed.excluded {
            reasons.push(format!("{}:{}", m.model_id, why.code()));
        }
        if req.label.is_none() {
            reasons.push(format!("request:{}", DenyReason::Unclassified.code()));
        }
        let mut retry_after = None;
        let msgs_in: Vec<(String, &'static str)> = {
            let mut v = Vec::new();
            if let Some(id) = &self.identity {
                v.push((compose_identity_block(id), "system"));
            }
            v.extend(req.messages.iter().map(|m| (m.content.clone(), m.role)));
            v
        };
        for (model, why) in &routed.eligible {
            if Instant::now() >= until {
                reasons.push(format!("{}:deadline", model.model_id));
                break;
            }
            let Some(bind) = self.binding(model) else {
                reasons.push(format!("{}:no_endpoint", model.model_id));
                continue;
            };
            let price = if model.provider == Provider::Claude {
                store
                    .price_at(Provider::Claude, &model.model_id, now())
                    .await
                    .ok()
                    .flatten()
            } else {
                None
            };
            let max_cost = price.and_then(|(_, p)| {
                worst_case_nano(
                    u64::from(tokens_in),
                    req.max_output_tokens.map(u64::from),
                    &p,
                )
            });
            match evaluate_dispatch(model, &policy, price.is_some(), max_cost, quota) {
                Dispatch::AllowFree | Dispatch::AllowReserved => {}
                other => {
                    reasons.push(format!("{}:cost.{other:?}", model.model_id));
                    continue;
                }
            }
            // Remote: classification, redaction, registry and audit BEFORE anything else.
            let texts: Vec<&str> = msgs_in.iter().map(|(c, _)| c.as_str()).collect();
            let sent: Vec<(String, &'static str)> = if model.provider.is_remote() {
                match self
                    .egress
                    .approve_messages(
                        &bind.endpoint.host,
                        bind.endpoint.port,
                        &req.purpose,
                        req.label,
                        &texts,
                    )
                    .await
                {
                    Ok(a) => a
                        .messages()
                        .iter()
                        .cloned()
                        .zip(msgs_in.iter().map(|(_, r)| *r))
                        .collect(),
                    Err(EgressError::Denied(r)) => {
                        reasons.push(format!("{}:{}", model.model_id, r.code()));
                        continue;
                    }
                    Err(_) => {
                        reasons.push(format!("{}:egress.unavailable", model.model_id));
                        continue;
                    }
                }
            } else {
                msgs_in.clone()
            };
            let started = now();
            let slot = match store
                .acquire_slot(model.provider, &req.request_id, started)
                .await
            {
                Ok(Slot::Granted(id)) => id,
                Ok(Slot::Denied { retry_after_ms }) => {
                    retry_after = Some(retry_after_ms);
                    reasons.push(format!(
                        "{}:{}",
                        model.model_id,
                        Reason::QuotaExhausted.code()
                    ));
                    continue;
                }
                Err(_) => {
                    reasons.push(format!("{}:store_unavailable", model.model_id));
                    continue;
                }
            };
            let reservation = match (model.provider, max_cost) {
                (Provider::Claude, Some(c)) => match store.reserve(slot, c, started).await {
                    Ok(Reserve::Granted(r)) => Some(r),
                    Ok(Reserve::Denied(code)) => {
                        reasons.push(format!("{}:{code}", model.model_id));
                        let _ = store.discard_undispatched(slot).await;
                        continue;
                    }
                    Err(_) => continue,
                },
                _ => None,
            };
            let json = body(&model.model_id, &sent, req.max_output_tokens);
            let attempt = async {
                let resp = post_json(&bind.endpoint, &json).await?;
                Ok::<_, HttpError>(resp)
            }
            .await;
            let (outcome_name, streamed): (&'static str, Option<Streamed>) = match attempt {
                Err(_) => ("failed", None),
                Ok(resp) if resp.head.status == 429 => {
                    let ra = resp
                        .head
                        .retry_after_ms
                        .unwrap_or(retry_delay_ms(1, 1000, 60_000, None, 500));
                    let _ = store.note_rate_limited(ra, now()).await;
                    retry_after = Some(ra);
                    ("rate_limited", None)
                }
                Ok(resp) if resp.head.location.is_some() => ("failed", None),
                Ok(resp) if resp.head.status != 200 => ("failed", None),
                Ok(resp) => {
                    let s = read_stream(resp, until, self.cancel.subscribe()).await;
                    let name = match s.result {
                        Ok(()) => "completed",
                        Err("cancelled") => "cancelled",
                        Err(_) => "incomplete",
                    };
                    (name, Some(s))
                }
            };
            let tokens = streamed.as_ref().map_or_else(Tokens::default, |s| s.tokens);
            let source = if tokens.input.is_some() {
                "provider_reported"
            } else {
                "unknown"
            };
            let _ = self
                .account(slot, req, model, started, outcome_name, tokens, source)
                .await;
            if let Some(r) = reservation {
                // Billed amounts come from provider billing records; until reconciled the
                // calculated charge (capped at the hold) is what is settled.
                let calc = price
                    .and_then(|(_, p)| jarvis_domain::inference::calculated_cost_nano(&tokens, &p))
                    .and_then(|c| u64::try_from(c).ok());
                match (outcome_name, calc) {
                    ("failed" | "rate_limited", _) => {
                        let _ = store.release_reservation(r, now()).await;
                    }
                    (_, Some(c)) => {
                        let _ = store.settle_reservation(r, c, now()).await;
                    }
                    // Unknown usage on a paid call: settle the whole hold (conservative).
                    (_, None) => {
                        let _ = store
                            .settle_reservation(r, max_cost.unwrap_or(0), now())
                            .await;
                    }
                }
            }
            reasons.insert(0, format!("{}:{}", model.model_id, why.code()));
            let Some(s) = streamed else {
                reasons.push(format!("{}:{outcome_name}", model.model_id));
                continue;
            };
            // A stream that finished without a single visible character (a reasoning model that spent its whole budget thinking, or a
            // provider that sent only metadata) is not an answer: the next eligible model is tried instead of storing an empty reply.
            if s.result.is_ok() && s.text.trim().is_empty() {
                reasons.push(format!("{}:empty_output", model.model_id));
                continue;
            }
            let outcome = match s.result {
                Ok(()) => Outcome::Complete { text: s.text },
                Err(why) => Outcome::Incomplete {
                    partial: s.text,
                    why,
                },
            };
            return Ok(Answer {
                outcome,
                provider: model.provider,
                model_id: model.model_id.clone(),
                registry_version: routed.registry_version,
                reasons,
                tokens: s.tokens,
            });
        }
        let mut u = self.down("no_eligible_model", &reasons);
        u.retry_after_ms = retry_after;
        u.registry_version = routed.registry_version;
        Err(u)
    }

    fn down(&self, why: &str, reasons: &[String]) -> Unavailable {
        let mut r = vec![why.to_owned()];
        r.extend(reasons.iter().cloned());
        Unavailable {
            registry_version: self.registry.version,
            reasons: r,
            retry_after_ms: None,
        }
    }

    #[allow(clippy::too_many_arguments)]
    async fn account(
        &self,
        attempt: Uuid,
        req: &InferRequest,
        model: &ModelProfile,
        started: OffsetDateTime,
        outcome: &'static str,
        tokens: Tokens,
        source: &'static str,
    ) -> Result<bool, jarvis_store::StoreError> {
        self.daemon
            .store
            .record_usage(&UsageInput {
                attempt_id: attempt,
                request_id: req.request_id.clone(),
                provider: model.provider,
                model_id: model.model_id.clone(),
                agent_id: req.agent_id.clone(),
                task_id: None,
                started_at: started,
                ended_at: self.daemon.clock.now(),
                outcome,
                tokens,
                source,
                billed_nano: None,
            })
            .await
    }
}

/// Why structured output was rejected.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum StructError {
    /// The stream did not finish: partial output is never parsed for actions.
    Incomplete,
    /// Not a JSON object.
    NotAnObject,
    /// A required key is missing.
    Missing(String),
}

/// Validates structured output: only a complete stream can yield a value, and it must be a JSON
/// object holding every required key. Partial output can never reach this success path.
pub fn parse_structured(
    outcome: &Outcome,
    required: &[&str],
) -> Result<serde_json::Value, StructError> {
    let Outcome::Complete { text } = outcome else {
        return Err(StructError::Incomplete);
    };
    let v: serde_json::Value =
        serde_json::from_str(text.trim()).map_err(|_| StructError::NotAnObject)?;
    let Some(o) = v.as_object() else {
        return Err(StructError::NotAnObject);
    };
    for k in required {
        if !o.contains_key(*k) {
            return Err(StructError::Missing((*k).to_owned()));
        }
    }
    Ok(v)
}

/// Turns a measured benchmark (`scripts/bench_models.py`, validation split) into registry profiles.
/// Only a model that answered every request is registered, and only with the figures that were measured:
/// quality is the field accuracy x 100, latency the median in ms. Nothing is estimated or defaulted upward.
///
/// # Errors
/// The text is not a benchmark report.
pub fn nim_profiles_from_benchmark(text: &str) -> Result<Vec<ModelProfile>, String> {
    let v: serde_json::Value = serde_json::from_str(text).map_err(|e| format!("benchmark: {e}"))?;
    let models = v["models"].as_object().ok_or("benchmark: no `models`")?;
    let mut out = Vec::new();
    for (id, m) in models {
        let (Some(q), Some(ms)) = (m["quality"].as_f64(), m["latency_ms_median"].as_u64()) else {
            continue;
        };
        if m["failures"].as_u64() != Some(0) || m["invocable"].as_bool() != Some(true) {
            continue;
        }
        out.push(ModelProfile {
            provider: Provider::Nim,
            model_id: id.clone(),
            context_tokens: 32_000,
            supports_schema: false,
            max_class: DataClass::Internal,
            quality: (q.clamp(0.0, 1.0) * 100.0).round() as u8,
            latency_ms: u32::try_from(ms).unwrap_or(u32::MAX),
            verified_free: true, // owner-asserted through the NIM flags, as for the single-model binding
            available: true,
        });
    }
    Ok(out)
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;

    #[test]
    fn only_complete_objects_with_required_keys_validate() {
        let ok = Outcome::Complete {
            text: " {\"tool\":\"x\",\"n\":1} ".into(),
        };
        assert!(parse_structured(&ok, &["tool", "n"]).is_ok());
        assert_eq!(
            parse_structured(&ok, &["tool", "zzz"]),
            Err(StructError::Missing("zzz".into()))
        );
        let partial = Outcome::Incomplete {
            partial: "{\"tool\":\"x\"}".into(),
            why: "timeout",
        };
        assert_eq!(
            parse_structured(&partial, &["tool"]),
            Err(StructError::Incomplete),
            "a parseable partial is still partial"
        );
        assert_eq!(
            parse_structured(&Outcome::Complete { text: "[1]".into() }, &[]),
            Err(StructError::NotAnObject)
        );
        assert_eq!(
            parse_structured(
                &Outcome::Complete {
                    text: "nope".into()
                },
                &[]
            ),
            Err(StructError::NotAnObject)
        );
    }

    #[test]
    fn only_fully_answering_measured_models_are_registered() {
        let report = r#"{"models":{
            "a":{"quality":0.5,"latency_ms_median":800,"failures":0,"invocable":true},
            "b":{"quality":0.9,"latency_ms_median":300,"failures":2,"invocable":true},
            "c":{"quality":null,"latency_ms_median":null,"failures":15,"invocable":false}}}"#;
        let p = nim_profiles_from_benchmark(report).unwrap();
        assert_eq!(p.len(), 1);
        assert_eq!(
            (p[0].model_id.as_str(), p[0].quality, p[0].latency_ms),
            ("a", 50, 800)
        );
        assert!(nim_profiles_from_benchmark("{}").is_err());
    }
}
