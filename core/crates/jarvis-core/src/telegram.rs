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

async fn answer(
    daemon: &Arc<Daemon>,
    cfg: &Config,
    conversations: &mut HashMap<i64, Uuid>,
    m: &Incoming,
) -> String {
    let cmd = m.text.trim();
    if cmd == "/start" || cmd == "/aiuto" {
        return "Sono JARVIS. Scrivimi come nell'app. Comandi: /stato, /nuova (nuova conversazione). Mail, calendario e file non si vedono qui, e le approvazioni restano nell'app.".into();
    }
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
            &m.text,
            true,
        )
        .await
    {
        Ok(o) => o.reply.content,
        Err(_) => "Non sono riuscito a rispondere.".into(),
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;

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
