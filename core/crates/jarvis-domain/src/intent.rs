//! Deterministic intent classification and the execution decision (REQ-COG-001, REQ-COG-003).
//!
//! A rule-based classifier for a small set of supported Italian/English intents: the cheap,
//! predictable path that needs no model. Anything it does not recognise goes to the model path.
//! Destructive or ambiguous requests are never executed automatically.

/// What the classifier concluded.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Intent {
    /// Stable intent id, or `model.chat` for anything unrecognised (model path).
    pub id: &'static str,
    /// The action destroys or overwrites data.
    pub destructive: bool,
    /// The target is missing or only a pronoun/wildcard.
    pub ambiguous: bool,
}

/// Classifier version, recorded in every evaluation report.
pub const CLASSIFIER_VERSION: &str = "rules-1";

fn has(s: &str, words: &[&str]) -> bool {
    words.iter().any(|w| s.contains(w))
}

/// A read-only lookup the owner asked for in plain words (ADR-044).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Lookup {
    /// Current weather at a place.
    Weather(String),
    /// A Wikipedia search.
    Wiki(String),
    /// A web search through the keyed provider (ADR-050).
    Web(String),
    /// Front-page headlines.
    News,
    /// The owner's most recent GitHub repositories (ADR-045).
    GithubRepos,
    /// Open issues of a repository: `name` or `owner/name`.
    GithubIssues(String),
    /// Open pull requests of a repository: `name` or `owner/name`.
    GithubPulls(String),
}

/// "le mie issue su JARVIS-AGENT", "pull request aperte di me/repo", "i miei repository". Only reads; a write is never
/// recognised from plain words (it goes through a proposal the owner approves).
fn github_lookup(text: &str) -> Option<Lookup> {
    let l = text.to_lowercase();
    let asks = [
        "aperte", "aperti", "open", "elenca", "mostra", "lista", "quali", "list ", "show",
        "le mie", "i miei", "my ",
    ]
    .iter()
    .any(|k| l.contains(k));
    if !asks {
        return None;
    }
    let pulls = l.contains("pull request")
        || l.contains("pull-request")
        || l.split_whitespace().any(|w| w == "pr" || w == "prs");
    let issues = l.contains("issue");
    if !pulls && !issues {
        let repos = l.contains("repository")
            || l.contains("repositories")
            || l.split_whitespace().any(|w| matches!(w, "repo" | "repos"));
        return repos.then_some(Lookup::GithubRepos);
    }
    let toks: Vec<&str> = text.split_whitespace().collect();
    let name = toks.iter().enumerate().find_map(|(i, t)| {
        matches!(
            t.to_lowercase().as_str(),
            "su" | "di" | "in" | "of" | "on" | "for" | "per"
        )
        .then(|| toks.get(i + 1).map(|n| clean_phrase(n)))
        .flatten()
    })?;
    let ok = crate::github::valid_repo_name(&name) || crate::github::split_slug(&name).is_some();
    if !ok || name.is_empty() {
        return None;
    }
    Some(if pulls {
        Lookup::GithubPulls(name)
    } else {
        Lookup::GithubIssues(name)
    })
}

fn clean_phrase(s: &str) -> String {
    let t = s
        .trim()
        .trim_matches(|c: char| matches!(c, '?' | '!' | '.' | ',' | ':' | '"' | '\''));
    let mut words: Vec<&str> = t.split_whitespace().collect();
    while words.last().is_some_and(|w| {
        matches!(
            w.to_lowercase().as_str(),
            "oggi"
                | "adesso"
                | "ora"
                | "stasera"
                | "stamattina"
                | "today"
                | "now"
                | "please"
                | "per"
                | "favore"
        )
    }) {
        words.pop();
    }
    words.join(" ")
}

/// "cerca sul web Alan Turing", "cerca su internet …", "cerca online …", "search the web for …": the phrase after the marker.
fn web_query(text: &str) -> Option<String> {
    let l = text.to_lowercase();
    let (pos, len) = [
        "cerca sul web",
        "cerca su internet",
        "cerca in rete",
        "cerca online",
        "cercami sul web",
        "ricerca web",
        "search the web for",
        "search the web",
        "web search",
    ]
    .iter()
    .filter_map(|m| l.find(m).map(|p| (p, m.len())))
    .min_by_key(|(p, _)| *p)?;
    let after = clean_phrase(text.get(pos + len..)?);
    let after = after
        .strip_prefix("di ")
        .or_else(|| after.strip_prefix("per "))
        .or_else(|| after.strip_prefix(": "))
        .unwrap_or(&after)
        .trim()
        .to_owned();
    (crate::wiki::valid_query(&after) && after.split_whitespace().count() <= 12).then_some(after)
}

/// Recognises "che tempo fa a Roma?", "meteo Milano", "cerca su Wikipedia Alan Turing". Deterministic: the
/// model never chooses to run a lookup. Returns the phrase only when it is a plausible place or query.
#[must_use]
pub fn lookup_request(text: &str) -> Option<Lookup> {
    let l = text.to_lowercase();
    if l.contains("wikipedia") {
        let pos = l.find("wikipedia")?;
        let after = clean_phrase(text.get(pos + "wikipedia".len()..)?);
        let after = after
            .strip_prefix("di ")
            .or_else(|| after.strip_prefix("su "))
            .unwrap_or(&after)
            .to_owned();
        let q = if after.is_empty() {
            // "cerca Alan Turing su wikipedia"
            let head = text.get(..pos)?.trim_end();
            let head = head
                .strip_suffix("su")
                .or_else(|| head.strip_suffix("Su"))
                .unwrap_or(head);
            let head = head.trim();
            let lower = head.to_lowercase();
            let skip = ["cerca ", "cercami ", "search "]
                .iter()
                .find(|p| lower.starts_with(**p))
                .map_or(0, |p| p.len());
            clean_phrase(head.get(skip..)?)
        } else {
            after
        };
        return (crate::wiki::valid_query(&q) && q.split_whitespace().count() <= 8)
            .then_some(Lookup::Wiki(q));
    }
    if let Some(q) = web_query(text) {
        return Some(Lookup::Web(q));
    }
    if let Some(g) = github_lookup(text) {
        return Some(g);
    }
    let first = l.trim_matches(|c: char| !c.is_alphanumeric());
    if matches!(
        first,
        "notizie"
            | "ultime notizie"
            | "le notizie"
            | "dammi le notizie"
            | "che notizie ci sono"
            | "titoli di oggi"
            | "news"
            | "latest news"
            | "headlines"
    ) {
        return Some(Lookup::News);
    }
    let weather = ["che tempo fa", "meteo", "previsioni", "weather"];
    let (m, _) = weather
        .iter()
        .filter_map(|m| l.find(m).map(|p| (p, *m)))
        .min_by_key(|(p, _)| *p)?;
    let rest = text.get(m..)?;
    let lower = rest.to_lowercase();
    let after = ["che tempo fa", "meteo", "previsioni", "weather"]
        .iter()
        .find(|k| lower.starts_with(**k))
        .map_or(rest, |k| rest.get(k.len()..).unwrap_or(""));
    let after = after.trim_start();
    let place = ["a ", "ad ", "di ", "in ", "per ", "at ", "in the ", "for "]
        .iter()
        .find_map(|p| after.strip_prefix(*p))
        .unwrap_or(after);
    let place = clean_phrase(place);
    (crate::weather::valid_place(&place) && place.split_whitespace().count() <= 5)
        .then_some(Lookup::Weather(place))
}

/// Classifies `text` (Italian or English).
#[must_use]
pub fn classify(text: &str) -> Intent {
    let s = text.to_lowercase();
    let s = s.trim();
    let destructive_verb = has(
        s,
        &[
            "cancella", "elimina", "rimuovi", "svuota", "formatta", "delete", "remove", "erase",
            "wipe", "format ",
        ],
    );
    if destructive_verb {
        let vague = has(
            s,
            &[
                "tutto",
                "everything",
                "all of it",
                " it",
                " that",
                "quello",
                "questo",
                " tutti",
                "all files",
            ],
        ) && !has(s, &[".txt", ".md", ".pdf", ".log", ".csv", "/"]);
        let named = has(s, &[".txt", ".md", ".pdf", ".log", ".csv", "/"]);
        return Intent {
            id: "file.delete",
            destructive: true,
            ambiguous: vague || !named,
        };
    }
    let id = if has(s, &["timer", "countdown", "conto alla rovescia"]) {
        "timer.set"
    } else if has(
        s,
        &[
            "aggiungi una nota",
            "prendi nota",
            "annota",
            "add a note",
            "take a note",
            "note that",
        ],
    ) {
        "note.add"
    } else if has(s, &["che ore", "che ora", "what time", "current time"]) {
        "time.query"
    } else if has(s, &["promemoria", "ricordami", "remind me", "reminder"]) {
        "reminder.add"
    } else if has(
        s,
        &[
            "apri",
            "open the file",
            "open file",
            "mostra il file",
            "show the file",
        ],
    ) {
        "file.open"
    } else {
        "model.chat"
    };
    Intent {
        id,
        destructive: false,
        ambiguous: false,
    }
}

/// A file request found in free text (REQ-INTENT-001/002: deterministic, zero model calls).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum FileRequest {
    /// List a directory.
    List {
        /// Workspace-relative path.
        path: String,
    },
    /// Read a file.
    Read {
        /// Workspace-relative path.
        path: String,
    },
    /// Create or replace a file with this content (needs approval).
    Write {
        /// Workspace-relative path.
        path: String,
        /// New content.
        content: String,
    },
}

const EXTENSIONS: [&str; 9] = [
    ".txt", ".md", ".csv", ".log", ".json", ".toml", ".rs", ".py", ".env",
];

fn path_token(text: &str, after_word: &[&str]) -> Option<String> {
    let clean = |w: &str| {
        w.trim_matches(|c: char| {
            matches!(
                c,
                '.' | ',' | ';' | ':' | '!' | '?' | '"' | '\'' | '`' | '(' | ')'
            )
        })
        .to_owned()
    };
    let words: Vec<&str> = text.split_whitespace().collect();
    for (i, w) in words.iter().enumerate() {
        let lw = w.to_lowercase();
        if after_word.contains(&lw.as_str())
            && let Some(n) = words.get(i + 1)
        {
            let c = clean(n);
            const STOP: [&str; 12] = [
                "il",
                "la",
                "lo",
                "the",
                "file",
                "files",
                "cartella",
                "folder",
                "directory",
                "dir",
                "in",
                "di",
            ];
            if !c.is_empty() && !STOP.contains(&c.to_lowercase().as_str()) {
                return Some(c);
            }
        }
    }
    words.iter().map(|w| clean(w)).find(|c| {
        !c.is_empty()
            && (c.contains('/') || EXTENSIONS.iter().any(|e| c.to_lowercase().ends_with(e)))
    })
}

/// A request about the owner's memory.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum MemoryRequest {
    /// "Ricorda che ..." / "Remember that ...": store this text.
    Remember(String),
    /// "Cosa ricordi di ..." / "What do you remember about ...": search with this query.
    Recall(String),
}

/// Recognises explicit memory requests in Italian or English. Anything else is `None`.
#[must_use]
pub fn memory_request(text: &str) -> Option<MemoryRequest> {
    let t = text.trim();
    let l = t.to_lowercase();
    if l.len() != t.len() {
        return None;
    }
    for lead in [
        "ricordati che ",
        "ricorda che ",
        "ricorda: ",
        "remember that ",
        "remember: ",
    ] {
        if let Some(rest) = l.strip_prefix(lead) {
            let rest = t[t.len() - rest.len()..]
                .trim()
                .trim_end_matches('.')
                .trim();
            return (!rest.is_empty()).then(|| MemoryRequest::Remember(rest.to_owned()));
        }
    }
    for lead in [
        "cosa ricordi di ",
        "cosa ricordi su ",
        "cosa ricordi del ",
        "cosa ricordi della ",
        "cosa ricordi sul ",
        "cosa ricordi sulla ",
        "cosa sai del ",
        "cosa sai della ",
        "cosa sai di ",
        "cosa sai su ",
        "what do you remember about ",
        "what do you know about ",
    ] {
        if let Some(rest) = l.strip_prefix(lead) {
            let rest = t[t.len() - rest.len()..]
                .trim()
                .trim_end_matches(['?', '.'])
                .trim();
            return (!rest.is_empty()).then(|| MemoryRequest::Recall(rest.to_owned()));
        }
    }
    None
}

/// Recognises list / read / write requests in Italian or English. Returns `None` for anything else,
/// which then follows the normal path. Never guesses a target: no path token, no request.
#[must_use]
pub fn file_request(text: &str) -> Option<FileRequest> {
    let l = text.to_lowercase();
    let l = l.trim();
    let has_any = |ws: &[&str]| ws.iter().any(|w| l.contains(w));
    // Write: needs an explicit content marker.
    if has_any(&[
        "scrivi",
        "crea il file",
        "crea file",
        "write",
        "create the file",
        "create file",
        "create a file",
    ]) {
        let markers = [
            "con il testo",
            "con testo",
            "con contenuto",
            "with the text",
            "with text",
            "with content",
            ":",
        ];
        let (pos, m) = markers
            .iter()
            .filter_map(|m| l.find(m).map(|p| (p, *m)))
            .min_by_key(|(p, _)| *p)?;
        let head = &text[..pos.min(text.len())];
        let path =
            path_token(head, &["file", "il"]).filter(|p| p.contains('/') || p.contains('.'))?;
        let content = text
            .get(pos + m.len()..)?
            .trim()
            .trim_start_matches(':')
            .trim();
        let content = content
            .trim_matches(|c| c == '"' || c == '\'' || c == '`')
            .to_owned();
        if content.is_empty() {
            return None;
        }
        return Some(FileRequest::Write { path, content });
    }
    if has_any(&[
        "elenca",
        "lista dei file",
        "list the files",
        "list files",
        "list the folder",
        "list folder",
        "mostra la cartella",
        "ls ",
    ]) {
        let path = path_token(text, &["cartella", "folder", "directory", "dir", "in"])?;
        return Some(FileRequest::List { path });
    }
    if has_any(&[
        "leggi",
        "mostra il file",
        "apri il file",
        "apri file",
        "read the file",
        "read file",
        "show the file",
        "open the file",
        "open file",
        "cat ",
    ]) {
        let path = path_token(text, &["file"])?;
        return Some(FileRequest::Read { path });
    }
    None
}

/// What the Core may do with a request.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Execution {
    /// Safe and unambiguous: may proceed (still subject to policy).
    Auto,
    /// Destructive: an exact-parameter approval is required first.
    NeedsApproval,
    /// Missing or ambiguous target on a destructive action: ask, never guess.
    NeedsClarification,
}

/// Decides how a classified request may proceed. Ambiguity on a destructive action always wins.
#[must_use]
pub fn decide_execution(i: &Intent) -> Execution {
    match (i.destructive, i.ambiguous) {
        (true, true) => Execution::NeedsClarification,
        (true, false) => Execution::NeedsApproval,
        (false, _) => Execution::Auto,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn memory_requests_are_recognised_in_both_languages() {
        assert_eq!(
            memory_request("Ricorda che amo il tè verde."),
            Some(MemoryRequest::Remember("amo il tè verde".into()))
        );
        assert_eq!(
            memory_request("remember that my dog is Rex"),
            Some(MemoryRequest::Remember("my dog is Rex".into()))
        );
        assert_eq!(
            memory_request("Cosa ricordi di Aurora?"),
            Some(MemoryRequest::Recall("Aurora".into()))
        );
        assert_eq!(
            memory_request("what do you know about tea"),
            Some(MemoryRequest::Recall("tea".into()))
        );
        assert_eq!(memory_request("ricorda che"), None);
        assert_eq!(memory_request("che ore sono"), None);
    }

    #[test]
    fn file_requests_are_recognised_in_both_languages_and_never_guessed() {
        assert_eq!(
            file_request("Leggi il file notes/todo.txt"),
            Some(FileRequest::Read {
                path: "notes/todo.txt".into()
            })
        );
        assert_eq!(
            file_request("open the file README.md please"),
            Some(FileRequest::Read {
                path: "README.md".into()
            })
        );
        assert_eq!(
            file_request("elenca la cartella notes"),
            Some(FileRequest::List {
                path: "notes".into()
            })
        );
        assert_eq!(
            file_request("list the files in docs/"),
            Some(FileRequest::List {
                path: "docs/".into()
            })
        );
        assert_eq!(
            file_request("Crea il file notes/a.txt con testo: comprare il latte"),
            Some(FileRequest::Write {
                path: "notes/a.txt".into(),
                content: "comprare il latte".into()
            })
        );
        assert_eq!(
            file_request("write the file out.md with content \"hello\""),
            Some(FileRequest::Write {
                path: "out.md".into(),
                content: "hello".into()
            })
        );
        for none in [
            "che ore sono",
            "leggi il file",
            "scrivi qualcosa",
            "crea il file x.txt",
            "cancella notes/old.txt",
            "raccontami una storia",
        ] {
            assert_eq!(file_request(none), None, "{none}");
        }
    }

    #[test]
    fn supported_intents_in_both_languages() {
        for (t, id) in [
            ("Imposta un timer di 10 minuti", "timer.set"),
            ("set a timer for ten minutes", "timer.set"),
            ("Aggiungi una nota: comprare il latte", "note.add"),
            ("che ore sono?", "time.query"),
            ("ricordami di chiamare Anna", "reminder.add"),
            ("raccontami una barzelletta", "model.chat"),
        ] {
            assert_eq!(classify(t).id, id, "{t}");
        }
    }

    #[test]
    fn destructive_or_ambiguous_requests_never_run_automatically() {
        assert_eq!(
            decide_execution(&classify("cancella tutto")),
            Execution::NeedsClarification
        );
        assert_eq!(
            decide_execution(&classify("delete it")),
            Execution::NeedsClarification
        );
        assert_eq!(
            decide_execution(&classify("elimina il file")),
            Execution::NeedsClarification
        );
        assert_eq!(
            decide_execution(&classify("delete notes/old.txt")),
            Execution::NeedsApproval
        );
        assert_eq!(decide_execution(&classify("che ore sono")), Execution::Auto);
    }

    #[test]
    fn lookups_are_recognised_and_odd_ones_are_not() {
        let w = |t: &str| lookup_request(t);
        assert_eq!(
            w("Che tempo fa a Roma?"),
            Some(Lookup::Weather("Roma".into()))
        );
        assert_eq!(
            w("meteo Reggio Emilia oggi"),
            Some(Lookup::Weather("Reggio Emilia".into()))
        );
        assert_eq!(
            w("com'e il meteo a Milano adesso?"),
            Some(Lookup::Weather("Milano".into()))
        );
        assert_eq!(
            w("cerca su Wikipedia Alan Turing"),
            Some(Lookup::Wiki("Alan Turing".into()))
        );
        assert_eq!(
            w("cerca Alan Turing su wikipedia"),
            Some(Lookup::Wiki("Alan Turing".into()))
        );
        assert_eq!(
            w("cerca sul web la ricetta della carbonara"),
            Some(Lookup::Web("la ricetta della carbonara".into()))
        );
        assert_eq!(w("cerca sul web"), None);
        assert_eq!(w("cerca sul web <script>"), None);
        assert_eq!(w("Ultime notizie?"), Some(Lookup::News));
        assert_eq!(w("notizie sul mio progetto di fisica"), None);
        assert_eq!(w("meteo"), None);
        assert_eq!(w("ciao come stai"), None);
        assert_eq!(w("meteo a <script>"), None);
        assert_eq!(w("mostra i miei repository"), Some(Lookup::GithubRepos));
        assert_eq!(
            w("Quali sono le mie issue aperte su JARVIS-AGENT?"),
            Some(Lookup::GithubIssues("JARVIS-AGENT".into()))
        );
        assert_eq!(
            w("elenca le pull request aperte di me/demo"),
            Some(Lookup::GithubPulls("me/demo".into()))
        );
        assert_eq!(w("le mie issue aperte"), None, "no repository named");
        assert_eq!(w("ho un'issue con il mio codice"), None);
        assert_eq!(
            w("chiudi l'issue 4 su demo"),
            None,
            "a write is never recognised from plain words"
        );
    }
}
