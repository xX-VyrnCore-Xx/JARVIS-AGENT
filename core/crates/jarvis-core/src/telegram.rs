//! Telegram adapter (ADR-041): a bot the owner can talk to from a phone. It long-polls the Bot API (no inbound port),
//! answers only a fixed list of Telegram user ids in private chats and sends their text through the same conversation
//! path as the apps, as the owner principal, under the same policy.
//!
//! Limits by design: the channel leaves the machine, so mail, calendar and file contents are never shown on it
//! (`restricted`), and approvals stay in the app (a remote channel can neither grant nor forward an approval). The bot may show a proposal read-only (C-019): the owner opens the app to approve it.
//! Telegram sees the text exchanged: bots have no end-to-end encryption.

use std::collections::HashMap;
use std::sync::Arc;
use std::time::Duration;

use uuid::Uuid;

use crate::Daemon;
use crate::http::{Endpoint, post_json_text};

/// What the adapter needs. The token is a secret: it is never logged, and `Debug` redacts it.
#[derive(Clone)]
pub struct Config {
    /// Bot token from @BotFather.
    pub token: String,
    /// Telegram user ids allowed to talk to JARVIS. Everybody else is ignored without an answer.
    pub allowed: Vec<i64>,
    /// The principal the messages act as (the owner).
    pub principal: String,
    /// Loopback port of a stand-in Bot API (tests only).
    pub test_port: Option<u16>,
    /// Long-poll seconds (the server holds the request this long when there is nothing new).
    pub poll_secs: u32,
}

impl std::fmt::Debug for Config {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Config")
            .field("token", &"<redacted>")
            .field("allowed", &self.allowed.len())
            .field("principal", &self.principal)
            .finish()
    }
}

fn endpoint(cfg: &Config, method: &str) -> Endpoint {
    let path = format!("/bot{}/{method}", cfg.token);
    match cfg.test_port {
        Some(port) => Endpoint {
            host: "127.0.0.1".into(),
            port,
            path,
            tls: false,
            api_key: None,
        },
        None => Endpoint {
            host: "api.telegram.org".into(),
            port: 443,
            path,
            tls: true,
            api_key: None,
        },
    }
}

/// One text message from an allowed person in a private chat, or nothing.
#[derive(Debug, PartialEq, Eq)]
pub(crate) struct Incoming {
    pub(crate) update_id: i64,
    pub(crate) chat: i64,
    pub(crate) text: String,
}

/// Reads the updates of a `getUpdates` answer. Returns the next offset and the messages of allowed users only.
pub(crate) fn parse_updates(body: &str, allowed: &[i64]) -> Option<(i64, Vec<Incoming>)> {
    let v: serde_json::Value = serde_json::from_str(body).ok()?;
    if v["ok"] != true {
        return None;
    }
    let mut next = 0;
    let mut out = Vec::new();
    for u in v["result"].as_array()? {
        let id = u["update_id"].as_i64()?;
        next = next.max(id + 1);
        let m = &u["message"];
        let (from, chat) = (m["from"]["id"].as_i64(), m["chat"]["id"].as_i64());
        let private = m["chat"]["type"] == "private";
        if let (Some(from), Some(chat), true, Some(text)) =
            (from, chat, private, m["text"].as_str())
            && allowed.contains(&from)
        {
            out.push(Incoming {
                update_id: id,
                chat,
                text: text.chars().take(4000).collect(),
            });
        }
    }
    Some((next, out))
}

/// Telegram refuses messages over 4096 characters.
fn clip(text: &str) -> String {
    let t: String = text.chars().take(4000).collect();
    if t.trim().is_empty() {
        "(nessuna risposta)".to_owned()
    } else {
        t
    }
}

/// Sends one message (also used for the proactive notices). Failures are silent: a notice that cannot be delivered is not retried.
pub(crate) async fn send(cfg: &Config, chat: i64, text: &str) {
    let body = serde_json::json!({ "chat_id": chat, "text": clip(text) }).to_string();
    let _ = post_json_text(&endpoint(cfg, "sendMessage"), &body, 64 * 1024).await;
}

/// Runs until `stop` completes.
pub async fn run(daemon: Arc<Daemon>, cfg: Config, stop: impl std::future::Future<Output = ()>) {
    tokio::pin!(stop);
    let mut offset = 0i64;
    let mut conversations: HashMap<i64, Uuid> = HashMap::new();
    let mut failures = 0u32;
    register_commands(&cfg).await;
    loop {
        let body = serde_json::json!({
            "offset": offset, "timeout": cfg.poll_secs, "allowed_updates": ["message"]
        })
        .to_string();
        let poll_ep = endpoint(&cfg, "getUpdates");
        let polled = tokio::select! {
            r = post_json_text(&poll_ep, &body, 1 << 20) => r,
            () = &mut stop => return,
        };
        let parsed = match polled {
            Ok((200, text)) => parse_updates(&text, &cfg.allowed),
            _ => None,
        };
        let Some((next, messages)) = parsed else {
            failures = failures.saturating_add(1);
            let wait = Duration::from_secs(u64::from(failures.min(6)) * 5);
            tokio::select! {
                () = tokio::time::sleep(wait) => {}
                () = &mut stop => return,
            }
            continue;
        };
        failures = 0;
        offset = offset.max(next);
        for m in messages {
            daemon.inc("telegram.messages");
            let reply = answer(&daemon, &cfg, &mut conversations, &m).await;
            send(&cfg, m.chat, &reply).await;
        }
    }
}

/// The commands the bot offers (name, what it does): shown by `/aiuto` and registered with Telegram so they appear in its menu.
pub(crate) const COMMANDS: &[(&str, &str)] = &[
    ("aiuto", "Elenco dei comandi"),
    ("stato", "Stato del Core e della rete"),
    ("nuova", "Inizia una nuova conversazione"),
    ("ora", "Data e ora"),
    ("meteo", "Meteo: /meteo Roma"),
    ("notizie", "Ultime notizie"),
    ("wiki", "Cerca su Wikipedia: /wiki Alan Turing"),
    ("web", "Cerca sul web: /web ricetta carbonara"),
    ("repo", "I tuoi repository GitHub"),
    ("issue", "Issue aperte: /issue nome-repo"),
    ("pr", "Pull request aperte: /pr nome-repo"),
    ("proposte", "Azioni in attesa della tua approvazione"),
    (
        "codice",
        "Aiuto di programmazione: /codice scrivi una funzione che…",
    ),
    ("spiega", "Spiega in modo semplice: /spiega i mutex"),
    ("riassumi", "Riassume un testo: /riassumi <testo>"),
    ("traduci", "Traduce italiano ⇄ inglese: /traduci <testo>"),
    ("agenti", "Gli assistenti specializzati di JARVIS"),
];

/// What a slash command asks for.
#[derive(Debug, PartialEq, Eq)]
pub(crate) enum Command {
    /// Not a command: the text goes to the conversation as written.
    None,
    /// An answer needing no model: the text is the reply.
    Reply(String),
    /// A plain-words request handed to the conversation (the same deterministic lookups as typed text).
    Ask(String),
    /// Needs the Core (state of the Core, pending proposals, a new conversation).
    Core(&'static str),
}

/// Reads a slash command (`/meteo Roma`, `/meteo@MioBot Roma`). Pure.
pub(crate) fn command(text: &str) -> Command {
    let t = text.trim();
    let Some(rest) = t.strip_prefix('/') else {
        return Command::None;
    };
    let (head, arg) = rest.split_once(char::is_whitespace).unwrap_or((rest, ""));
    let name = head.split('@').next().unwrap_or(head).to_lowercase();
    let arg = arg.trim();
    let need = |what: &str, make: &dyn Fn(&str) -> String| {
        if arg.is_empty() {
            Command::Reply(format!("Manca {what}. Esempio: /{name} …"))
        } else {
            Command::Ask(make(arg))
        }
    };
    match name.as_str() {
        "start" | "aiuto" | "help" => {
            let list: Vec<String> = COMMANDS
                .iter()
                .map(|(n, d)| format!("/{n} — {d}"))
                .collect();
            Command::Reply(format!(
                "Sono JARVIS. Scrivimi come nell'app, oppure usa:\n{}\n\nMail, calendario e file non si vedono qui, e le approvazioni restano nell'app.",
                list.join("\n")
            ))
        }
        "stato" => Command::Core("stato"),
        "nuova" => Command::Core("nuova"),
        "proposte" => Command::Core("proposte"),
        "ora" => Command::Ask("che ore sono".into()),
        "notizie" => Command::Ask("ultime notizie".into()),
        "meteo" => need("il luogo", &|a| format!("che tempo fa a {a}")),
        "wiki" => need("cosa cercare", &|a| format!("cerca su Wikipedia {a}")),
        "web" => need("cosa cercare", &|a| format!("cerca sul web {a}")),
        "repo" => Command::Ask("mostra i miei repository".into()),
        "issue" => need("il nome del repository", &|a| {
            format!("le mie issue aperte su {a}")
        }),
        "pr" => need("il nome del repository", &|a| {
            format!("pull request aperte di {a}")
        }),
        "codice" => need("la richiesta di programmazione", &|a| {
            format!(
                "Aiutami con la programmazione. Dai prima il codice in un blocco, poi al massimo tre frasi di spiegazione. Richiesta: {a}"
            )
        }),
        "spiega" => need("l'argomento", &|a| {
            format!("Spiegami in modo semplice e breve: {a}")
        }),
        "riassumi" => need("il testo", &|a| format!("Riassumi in poche righe: {a}")),
        "traduci" => need("il testo", &|a| {
            format!(
                "Traduci in inglese se è italiano, in italiano altrimenti, e rispondi solo con la traduzione: {a}"
            )
        }),
        "agenti" => Command::Reply(format!(
            "Assistenti specializzati: {}.",
            jarvis_domain::orchestrator::builtin_agents()
                .iter()
                .map(|a| a.id.clone())
                .collect::<Vec<_>>()
                .join(", ")
        )),
        _ => Command::Reply("Comando sconosciuto. Scrivi /aiuto per l'elenco.".into()),
    }
}

/// Registers the command list with Telegram so it shows in the bot's menu. Best effort: a failure changes nothing.
pub(crate) async fn register_commands(cfg: &Config) {
    let list: Vec<serde_json::Value> = COMMANDS
        .iter()
        .map(|(c, d)| serde_json::json!({"command": c, "description": d}))
        .collect();
    let body = serde_json::json!({"commands": list}).to_string();
    let _ = post_json_text(&endpoint(cfg, "setMyCommands"), &body, 16 * 1024).await;
}

async fn answer(
    daemon: &Arc<Daemon>,
    cfg: &Config,
    conversations: &mut HashMap<i64, Uuid>,
    m: &Incoming,
) -> String {
    let mut text = m.text.clone();
    match command(&m.text) {
        Command::None => {}
        Command::Reply(r) => return r,
        Command::Ask(t) => text = t,
        Command::Core("proposte") => return pending_proposals(daemon, cfg).await,
        Command::Core(_) => {}
    }
    let cmd = m.text.trim().split('@').next().unwrap_or("");
    if cmd == "/stato" {
        let s = daemon.status();
        return format!("Core: {:?}. Rete: {:?}.", s.phase, s.connectivity);
    }
    if cmd == "/nuova" {
        conversations.remove(&m.chat);
        return "Nuova conversazione.".into();
    }
    if crate::stream::authorize(daemon, &cfg.principal, "conversation.ask")
        .await
        .is_err()
    {
        return "Non sono autorizzato a rispondere.".into();
    }
    let conv = match conversations.get(&m.chat) {
        Some(c) => *c,
        None => match daemon
            .store
            .create_conversation(&cfg.principal, "Telegram", "internal", daemon.clock.now())
            .await
        {
            Ok(c) => {
                conversations.insert(m.chat, c);
                c
            }
            Err(_) => return "Archivio non disponibile.".into(),
        },
    };
    // The update id makes a retry after a crash return the stored answer instead of asking twice.
    match daemon
        .converse(
            &cfg.principal,
            conv,
            &format!("tg-{}", m.update_id),
            &text,
            true,
        )
        .await
    {
        Ok(o) => o.reply.content,
        Err(_) => "Non sono riuscito a rispondere.".into(),
    }
}

/// The actions waiting in the app for the owner's approval. Names only: no field of a proposal is sent here.
async fn pending_proposals(daemon: &Arc<Daemon>, cfg: &Config) -> String {
    let Ok(runs) = daemon.store.list_tool_runs(&cfg.principal, 20).await else {
        return "Archivio non disponibile.".into();
    };
    let waiting: Vec<String> = runs
        .iter()
        .filter(|r| r.state == "WAITING_APPROVAL")
        .map(|r| format!("• {}", r.tool))
        .collect();
    if waiting.is_empty() {
        "Nessuna azione in attesa.".into()
    } else {
        format!(
            "In attesa della tua approvazione nell'app (entro 15 minuti):\n{}",
            waiting.join("\n")
        )
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;

    #[test]
    fn commands_expand_to_plain_requests_and_ask_for_what_is_missing() {
        assert_eq!(command("ciao"), Command::None);
        assert_eq!(
            command("/meteo Roma"),
            Command::Ask("che tempo fa a Roma".into())
        );
        assert_eq!(
            command("/meteo@MioBot  Reggio Emilia"),
            Command::Ask("che tempo fa a Reggio Emilia".into())
        );
        assert!(matches!(command("/meteo"), Command::Reply(r) if r.contains("Manca il luogo")));
        assert_eq!(
            command("/issue demo"),
            Command::Ask("le mie issue aperte su demo".into())
        );
        assert_eq!(
            command("/pr me/demo"),
            Command::Ask("pull request aperte di me/demo".into())
        );
        assert_eq!(command("/Stato"), Command::Core("stato"));
        assert!(
            matches!(command("/aiuto"), Command::Reply(r) if r.contains("/meteo") && r.contains("/proposte"))
        );
        assert!(matches!(command("/boh"), Command::Reply(r) if r.contains("sconosciuto")));
        // Every registered command is understood.
        for (n, _) in COMMANDS {
            assert!(!matches!(command(&format!("/{n} x")), Command::None), "{n}");
        }
        // The expanded requests are the ones the deterministic lookups recognise.
        use jarvis_domain::intent::{Lookup, lookup_request};
        assert!(matches!(
            lookup_request("che tempo fa a Roma"),
            Some(Lookup::Weather(_))
        ));
        assert!(matches!(
            lookup_request("ultime notizie"),
            Some(Lookup::News)
        ));
        assert!(matches!(
            lookup_request("cerca su Wikipedia Alan Turing"),
            Some(Lookup::Wiki(_))
        ));
        assert!(matches!(
            lookup_request("mostra i miei repository"),
            Some(Lookup::GithubRepos)
        ));
        assert!(matches!(
            lookup_request("le mie issue aperte su demo"),
            Some(Lookup::GithubIssues(_))
        ));
        assert!(matches!(
            lookup_request("pull request aperte di me/demo"),
            Some(Lookup::GithubPulls(_))
        ));
    }

    #[test]
    fn only_allowed_people_in_private_chats_get_through_and_the_offset_moves_past_everything() {
        let body = r#"{"ok":true,"result":[
          {"update_id":10,"message":{"from":{"id":7},"chat":{"id":7,"type":"private"},"text":"ciao"}},
          {"update_id":11,"message":{"from":{"id":99},"chat":{"id":99,"type":"private"},"text":"intruso"}},
          {"update_id":12,"message":{"from":{"id":7},"chat":{"id":-5,"type":"group"},"text":"in gruppo"}},
          {"update_id":13,"message":{"from":{"id":7},"chat":{"id":7,"type":"private"}}}
        ]}"#;
        let (next, msgs) = parse_updates(body, &[7]).unwrap();
        assert_eq!(
            next, 14,
            "rejected updates are acknowledged too, never re-read"
        );
        assert_eq!(
            msgs,
            vec![Incoming {
                update_id: 10,
                chat: 7,
                text: "ciao".into()
            }]
        );
        assert!(parse_updates("not json", &[7]).is_none());
        assert!(parse_updates(r#"{"ok":false}"#, &[7]).is_none());
    }

    #[test]
    fn replies_are_never_empty_and_never_over_the_limit() {
        assert_eq!(clip("  "), "(nessuna risposta)");
        assert_eq!(clip(&"x".repeat(9000)).chars().count(), 4000);
    }

    #[test]
    fn the_token_never_shows_in_debug_output() {
        let c = Config {
            token: "123:SECRET".into(),
            allowed: vec![1],
            principal: "owner".into(),
            test_port: None,
            poll_secs: 25,
        };
        assert!(!format!("{c:?}").contains("SECRET"));
    }
}
