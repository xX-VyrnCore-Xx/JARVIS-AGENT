//! `ConversationService` (REQ-CNV-001, REQ-CNV-002, REQ-PROD-001): one ledger, one policy path.
//!
//! `Ask` appends the user turn exactly once per `client_turn_id`, resolves references against recent
//! turns, answers deterministically when it can (real clock; honest "not available" for tools that
//! do not exist yet), and otherwise goes through the inference gateway. A reply is stored only when
//! final; a stream that did not finish becomes an explicit "unavailable" turn, never a partial one.

use std::sync::Arc;

use jarvis_contracts::v1::{
    ArchiveConversationRequest, ArchiveConversationResponse, AskRequest, AskResponse,
    ConversationSummary, CreateConversationRequest, CreateConversationResponse,
    ListConversationsRequest, ListConversationsResponse, ListTurnsRequest, ListTurnsResponse,
    MarkDeliveredRequest, MarkDeliveredResponse, RenameConversationRequest,
    RenameConversationResponse, Turn, conversation_service_server::ConversationService,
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

fn to_proto(t: &StoredTurn, heard: Option<u32>) -> Turn {
    Turn {
        interrupted: heard.is_some(),
        delivered_chars: heard.unwrap_or(0),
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
        run_id: t.run_id.map(|r| r.to_string()).unwrap_or_default(),
    }
}

/// What the owner actually heard of a reply (REQ-CNV-004). An interrupted reply is cut at the
/// delivered boundary and says so, so the model never treats unheard content as delivered or as
/// something the owner already knows.
pub(crate) fn heard_text(content: &str, delivered: Option<u32>) -> String {
    let Some(n) = delivered else {
        return content.to_owned();
    };
    let kept: String = content.chars().take(n as usize).collect();
    format!("{kept} [interrotto: il resto della risposta non è stato ascoltato]")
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

/// Which connector read a message asks for: "gmail.messages.list" or "calendar.events.list". Plain keywords only.
pub(crate) fn connector_request(text: &str) -> Option<&'static str> {
    let l = text.to_lowercase();
    let has = |ws: &[&str]| ws.iter().any(|w| l.contains(w));
    if has(&[
        "calendario",
        "agenda",
        "appuntament",
        "calendar",
        "impegni",
        "eventi",
    ]) {
        Some("calendar.events.list")
    } else if has(&[
        "mail",
        "gmail",
        "posta in arrivo",
        "la posta",
        "messaggi di posta",
    ]) {
        Some("gmail.messages.list")
    } else {
        None
    }
}

fn say(it: bool, italian_text: String, english_text: String) -> String {
    if it { italian_text } else { english_text }
}

/// Local date and time for a Unix timestamp, as the machine's own `date` prints it (its time zone, DST included). Falls back to UTC.
pub(crate) fn local_time_text(unix: i64) -> String {
    let arg = if cfg!(target_os = "macos") {
        vec!["-r".to_owned(), unix.to_string()]
    } else {
        vec!["-d".to_owned(), format!("@{unix}")]
    };
    std::process::Command::new("/bin/date")
        .args(&arg)
        .arg("+%A %d %B %Y, %H:%M (%Z, UTC%z)")
        .output()
        .ok()
        .filter(|o| o.status.success())
        .and_then(|o| String::from_utf8(o.stdout).ok())
        .map(|t| t.trim().to_owned())
        .filter(|t| !t.is_empty())
        .unwrap_or_else(|| format!("unix time {unix} (UTC)"))
}

/// Told to the model only when the owner has connected Google Calendar with the write permission (ADR-040).
const PROPOSAL_NOTE: &str = "If the owner asks you to add an event to their calendar and you know the title, the start and the end \
    (ask for what is missing, and for the end assume one hour when they gave only a start), finish your reply with exactly one line: \
    [[JARVIS-PROPOSAL calendar.event.create {\"summary\":\"...\",\"start\":\"2026-12-20T20:00:00+01:00\",\"end\":\"2026-12-20T21:00:00+01:00\"}]] \
    Dates are RFC 3339 with the UTC offset shown in the current local time; add \"description\" only if the owner gave one. \
    To change or delete an existing event, name it by its exact title and its start: \
    [[JARVIS-PROPOSAL calendar.event.delete {\"summary\":\"...\",\"start\":\"2026-12-20T20:00:00+01:00\"}]] or \
    [[JARVIS-PROPOSAL calendar.event.update {\"summary\":\"...\",\"start\":\"...\",\"new_summary\":\"...\",\"new_start\":\"...\",\"new_end\":\"...\"}]] \
    (only the new_ fields that change; a new start needs a new end). \
    This only proposes: the owner approves it afterwards, you cannot create, change or delete the event yourself, and you must not say it was done.";

/// Told to the model only when the owner connected Gmail with the permission to store drafts (ADR-040).
const MAIL_NOTE: &str = "If the owner asks you to write an email and you know the recipient's address, the subject and what to say \
    (ask for what is missing), finish your reply with exactly one line: \
    [[JARVIS-PROPOSAL gmail.draft.create {\"to\":\"name@example.com\",\"subject\":\"...\",\"body\":\"...\"}]] \
    One plain address only, a one-line subject, the body in the owner's language. To answer an existing conversation instead, name it by \
    the exact subject of its latest message: [[JARVIS-PROPOSAL gmail.draft.reply {\"subject\":\"...\",\"body\":\"...\"}]] (the draft goes to that \
    sender, in the same thread). This only proposes a draft: nothing is sent, \
    the owner approves it first and sends it from Gmail themselves; you must not say it was sent.";

/// Told to the model only when a GitHub token is configured (ADR-045). Every write is a proposal the owner approves.
const GITHUB_NOTE: &str = "If the owner asks you to act on their GitHub, finish your reply with exactly one line: \
    [[JARVIS-PROPOSAL <tool> {\"field\":\"value\"}]] where <tool> is one of: \
    github.repo.create {\"name\",\"description\" (optional),\"visibility\" (\"private\" unless the owner said public)}; \
    github.issue.create {\"repo\":\"owner/name\",\"title\",\"body\"}; \
    github.issue.comment {\"repo\",\"number\",\"body\"}; \
    github.issue.close {\"repo\",\"number\"} (marks it resolved); \
    github.pull.close {\"repo\",\"number\"} (closes without merging); \
    github.pull.merge {\"repo\",\"number\",\"method\" (\"merge\" unless the owner said squash or rebase)}. \
    All values are strings and the repository must be one of the owner's own. Ask for what is missing. \
    This only proposes: the owner approves it afterwards, you cannot do it yourself, and you must not say it was done. \
    You cannot delete or push.";

/// Told to the model so it can propose folder work in the owner's workspace (ADR-047). Paths are relative to the workspace.
const FOLDER_NOTE: &str = "If the owner asks you to create, move or remove a folder or file in their workspace, finish your reply with exactly one line: \
    [[JARVIS-PROPOSAL <tool> {\"path\":\"relative/path\"}]] where <tool> is fs.mkdir {\"path\"}, fs.move {\"path\",\"to\"} or fs.delete {\"path\"} \
    (delete moves to the workspace trash, it never erases). Paths are relative to the workspace and never start with / or contain ..; ask for what is missing. \
    This only proposes: the owner approves it afterwards and you must not say it was done.";

/// What the assistant is told about itself and the present moment, on every request: identity, local time, and the state of
/// the Core and its network. Only facts the Core really holds; it never claims more.
fn situation_text(now_local: &str, phase: &str, online: bool) -> String {
    format!(
        "You are JARVIS, the private assistant of one owner, running on the owner's own computer. \
         Current local date and time: {now_local}. Core state: {phase}. Network: {}. \
         Answer in the language the owner writes in (Italian when unsure), in at most three short sentences unless the owner asks for detail: no preamble, no lists unless asked, spoken-style plain text. You know the present only through this note, the \
         remembered facts and tool results shown to you: never invent news, weather, calendar or mail contents.",
        if online {
            "connected"
        } else {
            "isolated (no outside calls)"
        }
    )
}

impl Daemon {
    /// The situational note for the next model call.
    fn situation(&self) -> String {
        let s = self.status();
        let phase = format!("{:?}", s.phase);
        situation_text(
            &local_time_text(self.clock.now().unix_timestamp()),
            &phase,
            s.connectivity == jarvis_contracts::v1::Connectivity::Online,
        )
    }

    /// Explicit memory requests ("ricorda che ...", "cosa ricordi di ...") go through the same policy
    /// and validation as `MemoryService`. Returns `None` when the text is not one.
    async fn memory_answer(
        self: &Arc<Self>,
        principal: &str,
        conv: Uuid,
        text: &str,
    ) -> Result<Option<String>, GrpcStatus> {
        use jarvis_domain::intent::{MemoryRequest, memory_request};
        use jarvis_domain::memory::{self, Candidate};
        let Some(req) = memory_request(text) else {
            return Ok(None);
        };
        let it = italian(text);
        match req {
            MemoryRequest::Remember(content) => {
                if crate::stream::authorize(self, principal, "memory.write")
                    .await
                    .is_err()
                {
                    return Ok(Some(say(
                        it,
                        "Non ho il permesso di salvare memorie.".into(),
                        "I am not allowed to store memories.".into(),
                    )));
                }
                let source = format!("conversation:{conv}");
                let cand = Candidate {
                    mtype: "user",
                    scope: "global",
                    classification: "internal",
                    content: &content,
                    source_kind: "owner_stated",
                    source_ref: &source,
                    confirmed: true,
                    confidence: None,
                    retention_days: None,
                };
                if let Err(e) = memory::validate(&cand) {
                    return Ok(Some(say(
                        it,
                        format!("Non l'ho salvato: {e}."),
                        format!("I did not store it: {e}."),
                    )));
                }
                let new = jarvis_store::NewMemory {
                    principal,
                    mtype: "user",
                    scope: "global",
                    classification: "internal",
                    content: &content,
                    source_kind: "owner_stated",
                    source_ref: &source,
                    confirmed: true,
                    confidence: None,
                    retention_days: None,
                    valid_until: None,
                };
                let out = self
                    .store
                    .remember(&new, self.clock.now())
                    .await
                    .map_err(|_| GrpcStatus::unavailable("memory store unavailable"))?;
                self.inc("memory.remembered");
                Ok(Some(if out.duplicate {
                    say(
                        it,
                        "Lo ricordavo già.".into(),
                        "I already remembered that.".into(),
                    )
                } else {
                    say(
                        it,
                        format!("Ricordato: {content}."),
                        format!("Remembered: {content}."),
                    )
                }))
            }
            MemoryRequest::Recall(query) => {
                if crate::stream::authorize(self, principal, "memory.read")
                    .await
                    .is_err()
                {
                    return Ok(Some(say(
                        it,
                        "Non ho il permesso di leggere le memorie.".into(),
                        "I am not allowed to read memories.".into(),
                    )));
                }
                let (hits, _) = self
                    .memory_search(
                        principal,
                        &query,
                        &["global".to_owned(), format!("conversation:{conv}")],
                        1,
                        None,
                        5,
                        600,
                    )
                    .await?;
                if hits.is_empty() {
                    return Ok(Some(say(
                        it,
                        format!("Non ricordo nulla su «{query}»."),
                        format!("I do not remember anything about \"{query}\"."),
                    )));
                }
                let lines: Vec<String> = hits
                    .iter()
                    .map(|h| format!("- {} ({})", h.excerpt, h.source_kind))
                    .collect();
                Ok(Some(say(
                    it,
                    format!("Ricordo:\n{}", lines.join("\n")),
                    format!("I remember:\n{}", lines.join("\n")),
                )))
            }
        }
    }

    /// Memories relevant to a model prompt: only matching, at most `internal`, a handful and a small
    /// budget (REQ-USR-004: minimize context sent to a model). Nothing when policy denies reading.
    async fn memory_context(
        self: &Arc<Self>,
        principal: &str,
        conv: Uuid,
        query: &str,
    ) -> Vec<String> {
        if crate::stream::authorize(self, principal, "memory.read")
            .await
            .is_err()
        {
            return Vec::new();
        }
        self.memory_search(
            principal,
            query,
            &["global".to_owned(), format!("conversation:{conv}")],
            1,
            None,
            3,
            300,
        )
        .await
        .map(|(h, _)| h.into_iter().map(|x| x.excerpt).collect())
        .unwrap_or_default()
    }

    /// A plain request the sub-agents can serve (the clock, an overview of the workspace, a text search): the orchestrator plans
    /// it, hands every step to the narrowest *approved* sub-agent, and the steps run in waves through the same tool path and
    /// policy as a direct call. A step no approved agent may run is run by the Core itself and the reply says so; nothing here
    /// can change a file. Returns `None` when the text is not such a request.
    async fn agent_answer(
        self: &Arc<Self>,
        principal: &str,
        text: &str,
    ) -> Result<Option<String>, GrpcStatus> {
        use jarvis_domain::agent::{AgentManifest, Limits};
        use jarvis_domain::orchestrator;
        use jarvis_domain::plan::{self, Outcome};
        use jarvis_domain::tool;
        let Some(p) = orchestrator::delegation(text) else {
            return Ok(None);
        };
        if self.workspace.get().is_none() || plan::validate(&p).is_err() {
            return Ok(None);
        }
        let it = italian(text);
        let approved: Vec<AgentManifest> = self
            .store
            .list_agents()
            .await
            .map_err(|_| GrpcStatus::unavailable("agent registry unavailable"))?
            .into_iter()
            .filter(|a| a.state == "APPROVED")
            .map(|a| AgentManifest {
                id: a.agent_id,
                version: u32::try_from(a.version).unwrap_or(1),
                purpose: a.purpose,
                tools: a.tools,
                data_scopes: a.scopes,
                model: a.model,
                limits: Limits {
                    tokens: 0,
                    tool_calls: a.tool_calls,
                    nim_attempts: 0,
                    seconds: a.seconds,
                },
                supervisor: a.supervisor,
            })
            .collect();
        // Per step: the narrowest approved agent, or the Core itself when none may run it.
        let mut who: std::collections::BTreeMap<String, String> = std::collections::BTreeMap::new();
        for n in &p.nodes {
            let one = plan::Plan {
                nodes: vec![n.clone()],
                ..p.clone()
            };
            let name = orchestrator::assign(&one, &approved)
                .ok()
                .and_then(|a| a.into_iter().next())
                .map_or_else(|| "core".to_owned(), |a| a.agent);
            who.insert(n.id.clone(), name);
        }
        let assignments: Vec<orchestrator::Assignment> = p
            .nodes
            .iter()
            .map(|n| orchestrator::Assignment {
                node: n.id.clone(),
                agent: who.get(&n.id).cloned().unwrap_or_default(),
                needs_approval: false,
            })
            .collect();
        let mut done = std::collections::BTreeMap::new();
        let mut report: Vec<String> = Vec::new();
        let mut waves = 0;
        loop {
            let wave = orchestrator::next_wave(&p, &assignments, &done);
            if wave.is_empty() || waves > 8 {
                break;
            }
            waves += 1;
            for a in wave {
                let Some(node) = p.nodes.iter().find(|n| n.id == a.node) else {
                    continue;
                };
                let m = tool::manifest(&node.tool)
                    .ok_or_else(|| GrpcStatus::internal("tool manifest"))?;
                let outcome: Result<String, String> = async {
                    crate::stream::authorize(self, principal, &format!("tool.{}", m.name))
                        .await
                        .map_err(|e| e.message().to_owned())?;
                    let proposal = self
                        .propose_tool(principal, m, node.args.clone())
                        .await
                        .map_err(|e| e.message().to_owned())?;
                    let run = Uuid::parse_str(&proposal.run_id)
                        .map_err(|_| "run not recorded".to_owned())?;
                    let row = self
                        .store
                        .get_tool_run(run)
                        .await
                        .ok()
                        .flatten()
                        .ok_or_else(|| "run not recorded".to_owned())?;
                    self.run_audit(principal, run, &format!("by:{}", a.agent))
                        .await;
                    let out = self
                        .run_tool(principal, run, row, m, None)
                        .await
                        .map_err(|e| e.message().to_owned())?;
                    if out.state == "SUCCEEDED" {
                        Ok(out.output)
                    } else {
                        Err(out.detail)
                    }
                }
                .await;
                match outcome {
                    Ok(o) => {
                        done.insert(a.node.clone(), Outcome::Succeeded);
                        report.push(o);
                    }
                    Err(e) => {
                        done.insert(a.node.clone(), Outcome::Failed);
                        report.push(say(
                            it,
                            format!("Non sono riuscito a completare un passaggio: {e}."),
                            format!("I could not complete one step: {e}."),
                        ));
                    }
                }
            }
        }
        Ok(Some(report.join("\n\n")))
    }

    /// File requests found in the text go to the tool gate (REQ-TOOL-002): reads run at once under
    /// policy, writes become a proposal with a diff that waits for the owner's approval. Without a
    /// configured workspace nothing is attempted and the normal path reports the capability as
    /// unavailable. Returns `None` when the text is not a file request.
    /// "Leggi le mie mail", "cosa ho in calendario": read through the owner's connected account under the same policy as `ConnectorService.Read`.
    async fn connector_answer(
        self: &Arc<Self>,
        principal: &str,
        text: &str,
    ) -> Result<Option<String>, GrpcStatus> {
        let Some(op) = connector_request(text) else {
            return Ok(None);
        };
        let it = italian(text);
        if crate::stream::authorize(self, principal, "connector.read")
            .await
            .is_err()
        {
            return Ok(Some(say(
                it,
                "Non ho il permesso di leggere i connettori.".into(),
                "I am not allowed to read connectors.".into(),
            )));
        }
        let what = if op.starts_with("gmail") {
            say(it, "mail".into(), "emails".into())
        } else {
            say(it, "eventi".into(), "events".into())
        };
        match self.read_google(principal, op, 5).await {
            Ok(r) if r.items.is_empty() => Ok(Some(say(
                it,
                format!("Nessun elemento ({what}) da mostrare."),
                format!("Nothing to show ({what})."),
            ))),
            Ok(r) => {
                let lines: Vec<String> = r
                    .items
                    .iter()
                    .enumerate()
                    .map(|(i, x)| {
                        let mut l = format!("{}. {}", i + 1, x.title);
                        if !x.subtitle.is_empty() {
                            l.push_str(&format!(" — {}", x.subtitle));
                        }
                        if !x.when.is_empty() {
                            l.push_str(&format!(" ({})", x.when));
                        }
                        l
                    })
                    .collect();
                Ok(Some(format!(
                    "{}\n{}",
                    say(
                        it,
                        format!("Ecco i tuoi {what} più recenti:"),
                        format!("Your latest {what}:")
                    ),
                    lines.join("\n")
                )))
            }
            Err(e) => Ok(Some(say(
                it,
                format!("Non riesco a leggere il connettore: {}.", e.message()),
                format!("I cannot read the connector: {}.", e.message()),
            ))),
        }
    }

    async fn file_answer(
        self: &Arc<Self>,
        principal: &str,
        text: &str,
    ) -> Result<Option<(String, &'static str, &'static str, Option<Uuid>)>, GrpcStatus> {
        use jarvis_domain::intent::{FileRequest, file_request};
        use jarvis_domain::tool;
        let Some(req) = file_request(text) else {
            return Ok(None);
        };
        if self.workspace.get().is_none() {
            return Ok(None);
        }
        let it = italian(text);
        let refuse = |msg: String| {
            Ok(Some((
                say(
                    it,
                    format!("Non posso farlo: {msg}."),
                    format!("I cannot do that: {msg}."),
                ),
                "unavailable",
                "none",
                None,
            )))
        };
        let (name, args, shown) = match &req {
            FileRequest::List { path } => (
                "fs.list",
                vec![("path".to_owned(), path.clone())],
                path.clone(),
            ),
            FileRequest::Read { path } => (
                "fs.read",
                vec![("path".to_owned(), path.clone())],
                path.clone(),
            ),
            FileRequest::Write { path, content } => {
                let expected = match self.file_state(path) {
                    Ok(e) => e,
                    Err(e) => return refuse(e.message().to_owned()),
                };
                (
                    "fs.write",
                    vec![
                        ("path".to_owned(), path.clone()),
                        ("content".to_owned(), content.clone()),
                        ("expected".to_owned(), expected),
                    ],
                    path.clone(),
                )
            }
        };
        let m = tool::manifest(name).ok_or_else(|| GrpcStatus::internal("tool manifest"))?;
        // The same policy path as a direct ToolService call.
        if let Err(e) = crate::stream::authorize(self, principal, &format!("tool.{name}")).await {
            return refuse(e.message().to_owned());
        }
        let proposal = match self.propose_tool(principal, m, args).await {
            Ok(p) => p,
            Err(e) => return refuse(e.message().to_owned()),
        };
        let run = Uuid::parse_str(&proposal.run_id).ok();
        if proposal.requires_approval {
            let body = say(
                it,
                format!(
                    "Proposta: scrivere {shown} (rischio {}). Modifiche:\n{}\nNon è stato cambiato nulla: serve la tua approvazione.",
                    proposal.risk, proposal.diff
                ),
                format!(
                    "Proposal: write {shown} (risk {}). Changes:\n{}\nNothing was changed: your approval is required.",
                    proposal.risk, proposal.diff
                ),
            );
            return Ok(Some((body, "final", "deterministic", run)));
        }
        let (Some(run_id), Some(row)) = (
            run,
            run.and(
                self.store
                    .get_tool_run(run.unwrap_or_default())
                    .await
                    .ok()
                    .flatten(),
            ),
        ) else {
            return refuse("run not recorded".into());
        };
        match self.run_tool(principal, run_id, row, m, None).await {
            Ok(out) if out.state == "SUCCEEDED" => {
                let mut notes = String::new();
                if out.output_truncated {
                    notes.push_str(&say(it, " (troncato)".into(), " (truncated)".into()));
                }
                if out.output_redacted {
                    notes.push_str(&say(
                        it,
                        " (segreti oscurati)".into(),
                        " (secrets masked)".into(),
                    ));
                }
                let head = say(it, format!("{shown}{notes}:"), format!("{shown}{notes}:"));
                Ok(Some((
                    format!("{head}\n{}", out.output),
                    "final",
                    "deterministic",
                    run,
                )))
            }
            Ok(out) => refuse(out.detail),
            Err(e) => refuse(e.message().to_owned()),
        }
    }

    /// The answer to one user turn plus the run of a proposal the model asked for, if any (ADR-040). The marker never reaches
    /// the owner; only a proposal that passes policy and validation does, and it waits for the owner's approval.
    #[allow(clippy::type_complexity)]
    async fn answer(
        self: &Arc<Self>,
        principal: &str,
        conv: Uuid,
        class: &str,
        user: &StoredTurn,
        restricted: bool,
    ) -> Result<
        (
            String,
            &'static str,
            &'static str,
            Option<(String, String)>,
            Option<Uuid>,
        ),
        GrpcStatus,
    > {
        let (text, status, path, who) = self.answer_inner(principal, conv, class, user).await?;
        if path != "model" || status != "final" {
            return Ok((text, status, path, who, None));
        }
        let (text, run) = self
            .proposal_from_reply(principal, italian(&user.content), &text, !restricted)
            .await;
        Ok((text, status, path, who, run))
    }

    #[doc(hidden)]
    pub async fn proposal_from_reply(
        self: &Arc<Self>,
        principal: &str,
        it: bool,
        reply: &str,
        in_app: bool,
    ) -> (String, Option<Uuid>) {
        use jarvis_domain::{proposal, tool};
        let (mut text, found) = proposal::extract(reply);
        let note = |why: String| {
            say(
                it,
                format!("Non ho potuto preparare la proposta: {why}."),
                format!("I could not prepare the proposal: {why}."),
            )
        };
        let join = |text: &mut String, more: String| {
            if !text.is_empty() {
                text.push_str("\n\n");
            }
            text.push_str(&more);
        };
        let Some(p) = found else {
            if text.is_empty() && reply.contains(proposal::MARKER) {
                text = note(say(
                    it,
                    "la richiesta non era completa".into(),
                    "the request was incomplete".into(),
                ));
            }
            return (text, None);
        };
        // Only tools that act outside the Core (and the three workspace folder tools) can be proposed this way; each goes through policy and validation.
        let Some(m) = tool::manifest(&p.tool).filter(|m| {
            m.side_effect == tool::SideEffect::External
                || matches!(m.name, "fs.mkdir" | "fs.move" | "fs.delete")
        }) else {
            join(
                &mut text,
                note(say(
                    it,
                    "strumento non consentito".into(),
                    "tool not allowed".into(),
                )),
            );
            return (text, None);
        };
        if let Err(e) = crate::stream::authorize(self, principal, &format!("tool.{}", m.name)).await
        {
            join(&mut text, note(e.message().to_owned()));
            return (text, None);
        }
        match self.propose_tool(principal, m, p.args).await {
            Ok(r) => {
                join(
                    &mut text,
                    say(
                        it,
                        format!(
                            "Proposta (rischio {}):\n{}Non ho fatto nulla: serve la tua approvazione{}",
                            r.risk,
                            r.diff,
                            if in_app {
                                "."
                            } else {
                                ", e da qui non si può dare: aprila nell'app JARVIS entro 15 minuti."
                            }
                        ),
                        format!(
                            "Proposal (risk {}):\n{}Nothing was done: your approval is required{}",
                            r.risk,
                            r.diff,
                            if in_app {
                                "."
                            } else {
                                ", and it cannot be given here: open it in the JARVIS app within 15 minutes."
                            }
                        ),
                    ),
                );
                (text, Uuid::parse_str(&r.run_id).ok())
            }
            Err(e) => {
                join(&mut text, note(e.message().to_owned()));
                (text, None)
            }
        }
    }

    /// A read-only lookup the owner asked for in plain words (weather, Wikipedia). Deterministic and never chosen by the
    /// model: the policy gate decides, the egress policy audits, and a refusal is explained, not hidden (ADR-044).
    async fn answer_lookup(
        &self,
        principal: &str,
        it: bool,
        lookup: jarvis_domain::intent::Lookup,
    ) -> (String, &'static str, &'static str, Option<(String, String)>) {
        use jarvis_domain::intent::Lookup;
        let (action, label) = match &lookup {
            Lookup::Weather(_) => ("tool.weather.now", "meteo"),
            Lookup::Wiki(_) => ("tool.wiki.search", "Wikipedia"),
            Lookup::Web(_) => ("tool.web.search", "la ricerca web"),
            Lookup::News => ("tool.news.headlines", "le notizie"),
            Lookup::GithubRepos => ("tool.github.repos.list", "GitHub"),
            Lookup::GithubIssues(_) => ("tool.github.issues.list", "GitHub"),
            Lookup::GithubPulls(_) => ("tool.github.pulls.list", "GitHub"),
        };
        let allowed = match self.store.authorize(principal, action).await {
            Ok(decision) => {
                let _ = self
                    .store
                    .audit_decision(principal, action, decision, self.clock.now())
                    .await;
                decision.is_allowed()
            }
            Err(_) => false,
        };
        if !allowed {
            let m = say(
                it,
                format!("Non ho il permesso di consultare {label}."),
                format!("I am not allowed to look up {label}."),
            );
            return (m, "final", "deterministic", None);
        }
        let result = match &lookup {
            Lookup::Weather(p) => self.weather_now(p).await,
            Lookup::Wiki(q) => self.wiki_now(q).await,
            Lookup::Web(q) => self.web_search_now(q).await,
            Lookup::News => self.news_now().await,
            Lookup::GithubRepos => self.github_read("github.repos.list", &[]).await,
            Lookup::GithubIssues(r) => self.github_read_named("github.issues.list", r).await,
            Lookup::GithubPulls(r) => self.github_read_named("github.pulls.list", r).await,
        };
        let text = match result {
            Ok(t) => t,
            Err("egress_denied") => say(
                it,
                format!("La consultazione di {label} non è attiva: abilitala nelle Impostazioni."),
                format!("Looking up {label} is not enabled: turn it on in Settings."),
            ),
            Err("web_search_not_configured") => say(
                it,
                "La ricerca web non è configurata: inserisci la chiave nelle Impostazioni."
                    .to_owned(),
                "Web search is not configured: add the key in Settings.".to_owned(),
            ),
            Err("web_search_key_rejected") => say(
                it,
                "Il servizio di ricerca ha rifiutato la chiave: controllala nelle Impostazioni."
                    .to_owned(),
                "The search service rejected the key: check it in Settings.".to_owned(),
            ),
            Err("web_search_quota") => say(
                it,
                "Il servizio di ricerca ha esaurito la quota: riprova più tardi.".to_owned(),
                "The search service quota is used up: try again later.".to_owned(),
            ),
            Err("github_not_configured") => say(
                it,
                "GitHub non è collegato: collegalo nelle Impostazioni.".to_owned(),
                "GitHub is not connected: connect it in Settings.".to_owned(),
            ),
            Err("invalid_arguments" | "github_not_found") => say(
                it,
                "Non trovo quel repository tra i tuoi.".to_owned(),
                "I cannot find that repository among yours.".to_owned(),
            ),
            Err("place_not_found" | "no_results") => say(
                it,
                format!("Non ho trovato nulla su {label} per questa richiesta."),
                format!("I found nothing on {label} for this request."),
            ),
            Err(_) => say(
                it,
                format!("Non riesco a consultare {label} adesso."),
                format!("I cannot reach {label} right now."),
            ),
        };
        (text, "final", "deterministic", None)
    }

    /// The answer to one user turn. Never panics, never fabricates: every branch is a real result
    /// or an explicit statement of why there is none.
    async fn answer_inner(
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
        let heard = self
            .store
            .deliveries(conv, &hist.iter().map(|t| t.seq).collect::<Vec<_>>())
            .await
            .map_err(|_| GrpcStatus::unavailable("conversation store unavailable"))?;
        let before: Vec<RefTurn> = hist
            .iter()
            .filter(|t| t.seq < user.seq)
            .map(|t| RefTurn {
                role: t.role.clone(),
                text: heard_text(&t.content, heard.get(&t.seq).copied()),
            })
            .collect();
        let it = italian(&user.content);
        if let Some(lookup) = jarvis_domain::intent::lookup_request(&user.content) {
            return Ok(self.answer_lookup(principal, it, lookup).await);
        }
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
                let known = self.memory_context(principal, conv, &user.content).await;
                let mut messages: Vec<Message> = vec![Message {
                    role: "system",
                    content: self.situation(),
                }];
                if self.calendar_write_enabled(principal).await {
                    messages.push(Message {
                        role: "system",
                        content: PROPOSAL_NOTE.to_owned(),
                    });
                }
                messages.push(Message {
                    role: "system",
                    content: FOLDER_NOTE.to_owned(),
                });
                if self.github_enabled() {
                    messages.push(Message {
                        role: "system",
                        content: GITHUB_NOTE.to_owned(),
                    });
                }
                if self.mail_draft_enabled(principal).await {
                    messages.push(Message {
                        role: "system",
                        content: MAIL_NOTE.to_owned(),
                    });
                }
                if !known.is_empty() {
                    messages.push(Message {
                        role: "system",
                        content: format!(
                            "Facts the owner asked you to remember (use only if relevant):\n- {}",
                            known.join("\n- ")
                        ),
                    });
                }
                messages.extend(before.iter().rev().take(6).rev().map(|t| Message {
                    role: if t.role == "user" {
                        "user"
                    } else {
                        "assistant"
                    },
                    content: t.text.clone(),
                }));
                messages.push(Message {
                    role: "user",
                    content: user.content.clone(),
                });
                let req = InferRequest {
                    request_id: format!("conv-{conv}-{}", user.seq),
                    messages,
                    label,
                    purpose: "inference".into(),
                    // Room for a reasoning model to think and still answer: a tight budget was spent on the reasoning alone and left no reply.
                    max_output_tokens: Some(if user.content.len() > 400 { 3072 } else { 1536 }),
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

/// What one question and its answer left in the ledger.
pub(crate) struct Asked {
    pub(crate) user: StoredTurn,
    pub(crate) reply: StoredTurn,
    /// False when the question was a retry of an earlier one (the stored answer is returned).
    pub(crate) created: bool,
    /// Characters of the stored reply the owner actually heard, when known.
    pub(crate) heard: Option<u32>,
}

impl Daemon {
    /// One question and its answer, in the ledger. The same path serves the gRPC `Ask` and the Telegram adapter.
    /// A `restricted` channel (one that leaves the machine) never gets mail, calendar or file contents: those answers
    /// are skipped, so the text goes only to the memory, agent and model paths.
    pub(crate) async fn converse(
        self: &Arc<Self>,
        principal: &str,
        conv: Uuid,
        client_turn_id: &str,
        text: &str,
        restricted: bool,
    ) -> Result<Asked, GrpcStatus> {
        let unavailable = |_| GrpcStatus::unavailable("conversation store unavailable");
        let class = self
            .store
            .conversation_class(conv, principal)
            .await
            .map_err(unavailable)?
            .ok_or_else(|| GrpcStatus::permission_denied("not your conversation"))?;
        let (user, created) = self
            .store
            .append_user_turn(conv, client_turn_id, text, self.clock.now())
            .await
            .map_err(|_| GrpcStatus::invalid_argument("invalid turn"))?;
        if let Some(existing) = self
            .store
            .reply_to(conv, user.seq)
            .await
            .map_err(unavailable)?
        {
            let heard = self
                .store
                .deliveries(conv, &[existing.seq])
                .await
                .map_err(unavailable)?
                .get(&existing.seq)
                .copied();
            return Ok(Asked {
                user,
                reply: existing,
                created,
                heard,
            });
        }
        let (text, status, path, who, run) =
            if let Some(text) = self.memory_answer(principal, conv, &user.content).await? {
                (text, "final", "deterministic", None, None)
            } else if let Some(text) = self.agent_answer(principal, &user.content).await? {
                (text, "final", "deterministic", None, None)
            } else if let Some(text) = self
                .connector_answer_for(principal, &user.content, restricted)
                .await?
            {
                (text, "final", "deterministic", None, None)
            } else {
                match self
                    .file_answer_for(principal, &user.content, restricted)
                    .await?
                {
                    Some((text, status, path, run)) => (text, status, path, None, run),
                    None => {
                        let a = self
                            .answer(principal, conv, &class, &user, restricted)
                            .await?;
                        (a.0, a.1, a.2, a.3, a.4)
                    }
                }
            };
        let reply = self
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
                    run_id: run,
                },
                self.clock.now(),
            )
            .await
            .map_err(unavailable)?;
        Ok(Asked {
            user,
            reply,
            created,
            heard: None,
        })
    }

    async fn connector_answer_for(
        self: &Arc<Self>,
        principal: &str,
        text: &str,
        restricted: bool,
    ) -> Result<Option<String>, GrpcStatus> {
        if restricted {
            return Ok(None);
        }
        self.connector_answer(principal, text).await
    }

    #[allow(clippy::type_complexity)]
    async fn file_answer_for(
        self: &Arc<Self>,
        principal: &str,
        text: &str,
        restricted: bool,
    ) -> Result<Option<(String, &'static str, &'static str, Option<Uuid>)>, GrpcStatus> {
        if restricted {
            return Ok(None);
        }
        self.file_answer(principal, text).await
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
        let o = self
            .0
            .converse(&principal, conv, &r.client_turn_id, &r.text, false)
            .await?;
        Ok(Response::new(AskResponse {
            user_turn: Some(to_proto(&o.user, None)),
            assistant_turn: Some(to_proto(&o.reply, o.heard)),
            duplicate: !o.created,
        }))
    }

    async fn rename_conversation(
        &self,
        req: Request<RenameConversationRequest>,
    ) -> Result<Response<RenameConversationResponse>, GrpcStatus> {
        let principal = self
            .authorize_principal(&req, |r| r.principal_id.clone(), "conversation.rename")
            .await?;
        let r = req.into_inner();
        let conv = Uuid::parse_str(&r.conversation_id)
            .map_err(|_| GrpcStatus::invalid_argument("conversation_id"))?;
        let done = self
            .0
            .store
            .rename_conversation(conv, &principal, &r.title)
            .await
            .map_err(|e| match e {
                jarvis_store::StoreError::Rejected(_) => {
                    GrpcStatus::invalid_argument("title must be 1-200 characters")
                }
                _ => GrpcStatus::unavailable("conversation store unavailable"),
            })?;
        if !done {
            return Err(GrpcStatus::permission_denied("not your conversation"));
        }
        Ok(Response::new(RenameConversationResponse {}))
    }

    async fn archive_conversation(
        &self,
        req: Request<ArchiveConversationRequest>,
    ) -> Result<Response<ArchiveConversationResponse>, GrpcStatus> {
        let principal = self
            .authorize_principal(&req, |r| r.principal_id.clone(), "conversation.archive")
            .await?;
        let r = req.into_inner();
        let conv = Uuid::parse_str(&r.conversation_id)
            .map_err(|_| GrpcStatus::invalid_argument("conversation_id"))?;
        let done = self
            .0
            .store
            .archive_conversation(conv, &principal, r.archived, self.0.clock.now())
            .await
            .map_err(|_| GrpcStatus::unavailable("conversation store unavailable"))?;
        if !done {
            return Err(GrpcStatus::permission_denied("not your conversation"));
        }
        Ok(Response::new(ArchiveConversationResponse {}))
    }

    async fn list_conversations(
        &self,
        req: Request<ListConversationsRequest>,
    ) -> Result<Response<ListConversationsResponse>, GrpcStatus> {
        use time::format_description::well_known::Rfc3339;
        let principal = self
            .authorize_principal(&req, |r| r.principal_id.clone(), "conversation.read")
            .await?;
        let r = req.into_inner();
        let before = if r.before.is_empty() {
            None
        } else {
            Some(
                time::OffsetDateTime::parse(&r.before, &Rfc3339)
                    .map_err(|_| GrpcStatus::invalid_argument("before must be RFC 3339"))?,
            )
        };
        let limit = i64::from(if r.limit == 0 { 50 } else { r.limit.min(200) });
        let rows = self
            .0
            .store
            .list_conversations(&principal, before, limit, r.include_archived)
            .await
            .map_err(|_| GrpcStatus::unavailable("conversation store unavailable"))?;
        let fmt = |t: time::OffsetDateTime| t.format(&Rfc3339).unwrap_or_default();
        Ok(Response::new(ListConversationsResponse {
            conversations: rows
                .into_iter()
                .map(|c| ConversationSummary {
                    conversation_id: c.conversation_id.to_string(),
                    title: c.title,
                    classification: c.classification,
                    created_at: fmt(c.created_at),
                    last_activity: fmt(c.last_activity),
                    turn_count: u64::try_from(c.turn_count).unwrap_or(0),
                    archived: c.archived,
                })
                .collect(),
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
        let heard = self
            .0
            .store
            .deliveries(conv, &turns.iter().map(|t| t.seq).collect::<Vec<_>>())
            .await
            .map_err(|_| GrpcStatus::unavailable("conversation store unavailable"))?;
        let last_seq = turns
            .last()
            .map_or(r.after_seq, |t| u64::try_from(t.seq).unwrap_or(0));
        Ok(Response::new(ListTurnsResponse {
            turns: turns
                .iter()
                .map(|t| to_proto(t, heard.get(&t.seq).copied()))
                .collect(),
            last_seq,
        }))
    }

    async fn mark_delivered(
        &self,
        req: Request<MarkDeliveredRequest>,
    ) -> Result<Response<MarkDeliveredResponse>, GrpcStatus> {
        let principal = self
            .authorize_principal(&req, |r| r.principal_id.clone(), "conversation.deliver")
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
        let seq = i64::try_from(r.seq).map_err(|_| GrpcStatus::invalid_argument("seq"))?;
        let (delivered, total) = self
            .0
            .store
            .record_delivery(conv, seq, r.delivered_chars, self.0.clock.now())
            .await
            .map_err(|_| GrpcStatus::unavailable("conversation store unavailable"))?
            .ok_or_else(|| {
                GrpcStatus::invalid_argument("only an assistant reply can be interrupted")
            })?;
        let subject = format!("{conv}#{seq}");
        let ev = jarvis_store::AuditEvent {
            actor: &principal,
            action: "conversation.interrupted",
            subject: &subject,
            outcome: "ok",
        };
        if self.0.store.audit(&ev, self.0.clock.now()).await.is_err() {
            return Err(GrpcStatus::unavailable("audit unavailable"));
        }
        Ok(Response::new(MarkDeliveredResponse {
            delivered_chars: delivered,
            total_chars: total,
        }))
    }
}

#[cfg(test)]
mod interruption_tests {
    use super::heard_text;

    #[test]
    fn unheard_text_is_cut_and_marked_so_it_is_never_taken_as_delivered() {
        assert_eq!(heard_text("tutto", None), "tutto");
        let h = heard_text("Ho trovato tre file: a, b, c.", Some(12));
        assert!(h.starts_with("Ho trovato t") && h.contains("interrotto"));
        assert!(!h.contains("file: a"), "{h}");
        assert!(
            heard_text("perché", Some(3)).starts_with("per "),
            "counts characters, not bytes"
        );
        assert!(heard_text("ok", Some(0)).starts_with(" [interrotto"));
        assert!(
            heard_text("ok", Some(99)).starts_with("ok "),
            "never beyond the reply"
        );
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
mod situation_tests {
    use super::*;

    #[test]
    fn connector_questions_are_recognized_in_both_languages() {
        assert_eq!(
            connector_request("Leggi le mie mail"),
            Some("gmail.messages.list")
        );
        assert_eq!(
            connector_request("cosa ho in calendario domani?"),
            Some("calendar.events.list")
        );
        assert_eq!(
            connector_request("what is on my calendar"),
            Some("calendar.events.list")
        );
        assert_eq!(connector_request("che ore sono"), None);
    }

    #[test]
    fn the_note_carries_time_state_and_network_and_forbids_invention() {
        let t = situation_text(
            "Wednesday 16 December 2026, 08:41 (CET, UTC+0100)",
            "Ready",
            true,
        );
        assert!(
            t.contains("Wednesday 16 December 2026, 08:41")
                && t.contains("Ready")
                && t.contains("connected")
        );
        assert!(t.contains("never invent"));
        assert!(situation_text("x", "SafeMode", false).contains("isolated"));
    }

    #[test]
    fn local_time_follows_the_machine_and_names_the_year() {
        // 2026-12-16 00:00:00 UTC is the 15th or 16th depending on the zone, but always December 2026.
        let t = local_time_text(1_797_379_200);
        assert!(t.contains("December 2026"), "{t}");
        assert!(t.contains(':') && t.contains("UTC"), "{t}");
    }
}
