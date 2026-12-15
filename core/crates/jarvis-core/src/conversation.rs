//! `ConversationService` (REQ-CNV-001, REQ-CNV-002, REQ-PROD-001): one ledger, one policy path.
//!
//! `Ask` appends the user turn exactly once per `client_turn_id`, resolves references against recent
//! turns, answers deterministically when it can (real clock; honest "not available" for tools that
//! do not exist yet), and otherwise goes through the inference gateway. A reply is stored only when
//! final; a stream that did not finish becomes an explicit "unavailable" turn, never a partial one.

use std::sync::Arc;

use jarvis_contracts::v1::{
    AskRequest, AskResponse, CreateConversationRequest, CreateConversationResponse,
    ListTurnsRequest, ListTurnsResponse, Turn, conversation_service_server::ConversationService,
};
use jarvis_domain::reference::{Resolution, Turn as RefTurn, resolve};
use jarvis_domain::style::{Status, report};
use jarvis_domain::{DataClass, inference::Complexity, queue::Priority};
use jarvis_store::{Reply, StoredTurn};
use tonic::{Request, Response, Status as GrpcStatus};
use uuid::Uuid;

use crate::Daemon;
use crate::inference::{InferRequest, Message, Outcome};
use crate::service::Svc;

fn ts(t: time::OffsetDateTime) -> prost_types::Timestamp {
    prost_types::Timestamp {
        seconds: t.unix_timestamp(),
        nanos: i32::try_from(t.nanosecond()).unwrap_or(0),
    }
}

fn to_proto(t: &StoredTurn) -> Turn {
    Turn {
        turn_id: t.turn_id.to_string(),
        seq: u64::try_from(t.seq).unwrap_or(0),
        role: t.role.clone(),
        content: t.content.clone(),
        status: t.status.clone(),
        path: t.path.clone(),
        provider: t.provider.clone().unwrap_or_default(),
        model_id: t.model_id.clone().unwrap_or_default(),
        client_turn_id: t.client_turn_id.clone().unwrap_or_default(),
        created_at: Some(ts(t.created_at)),
    }
}

fn italian(text: &str) -> bool {
    let l = format!(" {} ", text.to_lowercase());
    [
        " il ",
        " la ",
        " che ",
        " per ",
        " non ",
        " cancella",
        " elimina",
        " apri",
        " sono ",
        " ore ",
        " ricordami",
        " tutto",
        " quello",
        " un ",
        " una ",
    ]
    .iter()
    .any(|w| l.contains(w))
}

fn say(it: bool, italian_text: String, english_text: String) -> String {
    if it { italian_text } else { english_text }
}

impl Daemon {
    /// The answer to one user turn. Never panics, never fabricates: every branch is a real result
    /// or an explicit statement of why there is none.
    async fn answer(
        self: &Arc<Self>,
        principal: &str,
        conv: Uuid,
        class: &str,
        user: &StoredTurn,
    ) -> Result<(String, &'static str, &'static str, Option<(String, String)>), GrpcStatus> {
        let hist: Vec<StoredTurn> = self
            .store
            .recent_turns(conv, 12)
            .await
            .map_err(|_| GrpcStatus::unavailable("conversation store unavailable"))?;
        let before: Vec<RefTurn> = hist
            .iter()
            .filter(|t| t.seq < user.seq)
            .map(|t| RefTurn {
                role: t.role.clone(),
                text: t.content.clone(),
            })
            .collect();
        let it = italian(&user.content);
        match resolve(&before, &user.content) {
            Resolution::Clarify { candidates } => {
                let list = candidates.join(", ");
                let msg = say(
                    it,
                    if candidates.is_empty() {
                        "Quale file intendi? Non vedo un riferimento chiaro.".to_owned()
                    } else {
                        format!("Quale intendi? Candidati: {list}.")
                    },
                    if candidates.is_empty() {
                        "Which file do you mean? I do not see a clear reference.".to_owned()
                    } else {
                        format!("Which one do you mean? Candidates: {list}.")
                    },
                );
                Ok((msg, "final", "deterministic", None))
            }
            Resolution::Resolved {
                intent: "time.query",
                ..
            } => {
                let now = self.clock.now();
                let hhmm = format!("{:02}:{:02}", now.hour(), now.minute());
                Ok((
                    say(
                        it,
                        format!("Sono le {hhmm} UTC."),
                        format!("It is {hhmm} UTC."),
                    ),
                    "final",
                    "deterministic",
                    None,
                ))
            }
            Resolution::Resolved { intent, .. } if intent != "model.chat" => {
                let cap = intent.to_owned();
                let m = report(&Status::Unavailable { capability: cap });
                Ok((m, "unavailable", "deterministic", None))
            }
            Resolution::Resolved { .. }
                if jarvis_domain::reason::extract_expression(&user.content)
                    .and_then(|e| jarvis_domain::reason::evaluate(&e).ok().map(|v| (e, v)))
                    .is_some() =>
            {
                // Arithmetic is a fixed rule: same answer every time, zero model calls (REQ-RSN-001).
                let (expr, v) = jarvis_domain::reason::extract_expression(&user.content)
                    .and_then(|e| jarvis_domain::reason::evaluate(&e).ok().map(|v| (e, v)))
                    .unwrap_or_default();
                let n = jarvis_domain::reason::format_number(v);
                Ok((
                    say(it, format!("{expr} = {n}"), format!("{expr} = {n}")),
                    "final",
                    "deterministic",
                    None,
                ))
            }
            Resolution::Resolved { .. } => {
                let Some(gw) = self.inference.get().cloned() else {
                    return Ok((
                        report(&Status::Unavailable {
                            capability: "language model".into(),
                        }),
                        "unavailable",
                        "none",
                        None,
                    ));
                };
                let label = DataClass::parse(class);
                let mut messages: Vec<Message> = before
                    .iter()
                    .rev()
                    .take(6)
                    .rev()
                    .map(|t| Message {
                        role: if t.role == "user" {
                            "user"
                        } else {
                            "assistant"
                        },
                        content: t.text.clone(),
                    })
                    .collect();
                messages.push(Message {
                    role: "user",
                    content: user.content.clone(),
                });
                let req = InferRequest {
                    request_id: format!("conv-{conv}-{}", user.seq),
                    messages,
                    label,
                    purpose: "inference".into(),
                    max_output_tokens: Some(1024),
                    complexity: if user.content.len() > 400 {
                        Complexity::Complex
                    } else {
                        Complexity::Simple
                    },
                    needs_schema: false,
                    deadline: std::time::Duration::from_secs(60),
                    agent_id: Some(principal.to_owned()),
                    priority: Priority::Interactive,
                };
                let _in_flight = self.begin_model_request();
                match gw.infer(&req).await {
                    Ok(a) => match a.outcome {
                        Outcome::Complete { text } => Ok((
                            text,
                            "final",
                            "model",
                            Some((a.provider.as_str().to_owned(), a.model_id)),
                        )),
                        Outcome::Incomplete { why, .. } => Ok((
                            report(&Status::Failed {
                                code: format!("stream.{why}"),
                            }),
                            "unavailable",
                            "model",
                            None,
                        )),
                    },
                    Err(_) => Ok((
                        report(&Status::Unavailable {
                            capability: "language model".into(),
                        }),
                        "unavailable",
                        "none",
                        None,
                    )),
                }
            }
        }
    }
}

#[tonic::async_trait]
impl ConversationService for Svc {
    async fn create(
        &self,
        req: Request<CreateConversationRequest>,
    ) -> Result<Response<CreateConversationResponse>, GrpcStatus> {
        let principal = self
            .authorize_principal(&req, |r| r.principal_id.clone(), "conversation.create")
            .await?;
        let r = req.into_inner();
        let class = if r.classification.is_empty() {
            "internal"
        } else {
            r.classification.as_str()
        };
        let id = self
            .0
            .store
            .create_conversation(&principal, &r.title, class, self.0.clock.now())
            .await
            .map_err(|_| GrpcStatus::invalid_argument("invalid conversation"))?;
        Ok(Response::new(CreateConversationResponse {
            conversation_id: id.to_string(),
        }))
    }

    async fn ask(&self, req: Request<AskRequest>) -> Result<Response<AskResponse>, GrpcStatus> {
        let principal = self
            .authorize_principal(&req, |r| r.principal_id.clone(), "conversation.ask")
            .await?;
        let r = req.into_inner();
        let conv = Uuid::parse_str(&r.conversation_id)
            .map_err(|_| GrpcStatus::invalid_argument("conversation_id"))?;
        let d = &self.0;
        let class = d
            .store
            .conversation_class(conv, &principal)
            .await
            .map_err(|_| GrpcStatus::unavailable("conversation store unavailable"))?
            .ok_or_else(|| GrpcStatus::permission_denied("not your conversation"))?;
        let (user, created) = d
            .store
            .append_user_turn(conv, &r.client_turn_id, &r.text, d.clock.now())
            .await
            .map_err(|_| GrpcStatus::invalid_argument("invalid turn"))?;
        if let Some(existing) = d
            .store
            .reply_to(conv, user.seq)
            .await
            .map_err(|_| GrpcStatus::unavailable("conversation store unavailable"))?
        {
            return Ok(Response::new(AskResponse {
                user_turn: Some(to_proto(&user)),
                assistant_turn: Some(to_proto(&existing)),
                duplicate: !created,
            }));
        }
        let (text, status, path, who) = d.answer(&principal, conv, &class, &user).await?;
        let reply = d
            .store
            .append_reply(
                conv,
                user.seq,
                &Reply {
                    text: &text,
                    status,
                    path,
                    provider: who.as_ref().map(|w| w.0.as_str()),
                    model_id: who.as_ref().map(|w| w.1.as_str()),
                },
                d.clock.now(),
            )
            .await
            .map_err(|_| GrpcStatus::unavailable("conversation store unavailable"))?;
        Ok(Response::new(AskResponse {
            user_turn: Some(to_proto(&user)),
            assistant_turn: Some(to_proto(&reply)),
            duplicate: !created,
        }))
    }

    async fn list(
        &self,
        req: Request<ListTurnsRequest>,
    ) -> Result<Response<ListTurnsResponse>, GrpcStatus> {
        let principal = self
            .authorize_principal(&req, |r| r.principal_id.clone(), "conversation.read")
            .await?;
        let r = req.into_inner();
        let conv = Uuid::parse_str(&r.conversation_id)
            .map_err(|_| GrpcStatus::invalid_argument("conversation_id"))?;
        self.0
            .store
            .conversation_class(conv, &principal)
            .await
            .map_err(|_| GrpcStatus::unavailable("conversation store unavailable"))?
            .ok_or_else(|| GrpcStatus::permission_denied("not your conversation"))?;
        let turns = self
            .0
            .store
            .turns_after(
                conv,
                i64::try_from(r.after_seq).unwrap_or(i64::MAX),
                i64::from(if r.limit == 0 { 100 } else { r.limit }),
            )
            .await
            .map_err(|_| GrpcStatus::unavailable("conversation store unavailable"))?;
        let last_seq = turns
            .last()
            .map_or(r.after_seq, |t| u64::try_from(t.seq).unwrap_or(0));
        Ok(Response::new(ListTurnsResponse {
            turns: turns.iter().map(to_proto).collect(),
            last_seq,
        }))
    }
}
