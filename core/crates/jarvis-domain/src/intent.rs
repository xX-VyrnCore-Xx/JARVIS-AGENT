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
}
