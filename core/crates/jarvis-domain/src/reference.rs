//! Reference resolution over recent turns (REQ-CNV-002).
//!
//! Pronouns ("it", "lo", "quello"), corrections ("no, I meant ...") and bare destructive verbs are
//! resolved against the recent conversation. When a consequential action has more than one
//! plausible target, or none, the result is a clarification request, never a guess.

use crate::intent::classify;

/// One conversation turn.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Turn {
    /// `user` or `assistant`.
    pub role: String,
    /// Text.
    pub text: String,
}

/// Outcome of resolution.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Resolution {
    /// A single intent and, when it needs one, a single target.
    Resolved {
        /// Intent id.
        intent: &'static str,
        /// Target (path or name), when applicable.
        target: Option<String>,
    },
    /// Ask the user to choose; candidates listed (possibly empty).
    Clarify {
        /// Plausible targets, most recent first.
        candidates: Vec<String>,
    },
}

const WINDOW: usize = 6;

fn clean(w: &str) -> &str {
    w.trim_matches(|c: char| {
        matches!(
            c,
            '.' | ',' | ';' | ':' | '!' | '?' | '"' | '\'' | '(' | ')' | '`'
        )
    })
}

fn is_target(w: &str) -> bool {
    let w = clean(w);
    const INTENT_IDS: [&str; 7] = [
        "file.open",
        "file.delete",
        "note.add",
        "time.query",
        "timer.set",
        "reminder.add",
        "model.chat",
    ];
    if w.len() < 3 || w.starts_with("http") || INTENT_IDS.contains(&w) {
        return false;
    }
    let ext = w.rsplit_once('.').is_some_and(|(stem, e)| {
        !stem.is_empty()
            && (1..=4).contains(&e.len())
            && e.chars().all(|c| c.is_ascii_alphanumeric())
    });
    ext || w.contains('/')
}

/// Targets mentioned in `text`, in order of appearance.
#[must_use]
pub fn targets(text: &str) -> Vec<String> {
    text.split_whitespace()
        .filter(|w| is_target(w))
        .map(|w| clean(w).to_owned())
        .collect()
}

fn correction(text: &str) -> Option<String> {
    let l = text.trim().to_lowercase();
    for p in [
        "no, intendevo",
        "no intendevo",
        "intendevo dire",
        "volevo dire",
        "anzi",
        "no, i meant",
        "i meant",
        "actually",
        "no, volevo",
        "no,",
    ] {
        if let Some(rest) = l.strip_prefix(p) {
            let original = text.trim();
            let rest_orig = &original[original.len() - rest.len()..];
            return Some(
                rest_orig
                    .trim_matches(|c: char| c == ',' || c == ':' || c.is_whitespace())
                    .to_owned(),
            );
        }
    }
    None
}

/// Resolves `text` against `history` (oldest first).
#[must_use]
pub fn resolve(history: &[Turn], text: &str) -> Resolution {
    let recent = &history[history.len().saturating_sub(WINDOW)..];
    // Candidate targets from recent turns, most recent first, de-duplicated.
    let mut candidates: Vec<String> = Vec::new();
    for t in recent.iter().rev() {
        for x in targets(&t.text).into_iter().rev() {
            if !candidates.contains(&x) {
                candidates.push(x);
            }
        }
    }
    if let Some(rest) = correction(text) {
        // A correction replaces the target of the last actionable request.
        let prev = recent
            .iter()
            .rev()
            .filter(|t| t.role == "user")
            .map(|t| classify(&t.text))
            .find(|i| i.id != "model.chat");
        return match (prev, targets(&rest).into_iter().next()) {
            (Some(i), Some(t)) => Resolution::Resolved {
                intent: i.id,
                target: Some(t),
            },
            (Some(_), None) => Resolution::Clarify { candidates },
            (None, _) => {
                let i = classify(&rest);
                Resolution::Resolved {
                    intent: i.id,
                    target: targets(&rest).into_iter().next(),
                }
            }
        };
    }
    let i = classify(text);
    let named = targets(text);
    if let Some(t) = named.into_iter().next() {
        return Resolution::Resolved {
            intent: i.id,
            target: Some(t),
        };
    }
    if i.destructive {
        // A blanket quantifier never resolves to a single remembered target.
        let l = format!(" {} ", text.to_lowercase());
        if [
            " tutto ",
            " tutti ",
            " tutte ",
            " everything ",
            " all ",
            " all.",
        ]
        .iter()
        .any(|q| l.contains(q))
        {
            return Resolution::Clarify { candidates };
        }
        return match candidates.len() {
            1 => Resolution::Resolved {
                intent: i.id,
                target: candidates.into_iter().next(),
            },
            _ => Resolution::Clarify { candidates },
        };
    }
    // Non-destructive requests that point back ("open it", "aprilo") use the latest target if unique.
    let pointer = {
        let l = text.to_lowercase();
        [
            "open it",
            "aprilo",
            "show it",
            "mostralo",
            "apri quello",
            "open that",
        ]
        .iter()
        .any(|p| l.contains(p))
    };
    if pointer {
        return match candidates.len() {
            1 => Resolution::Resolved {
                intent: "file.open",
                target: candidates.into_iter().next(),
            },
            _ => Resolution::Clarify { candidates },
        };
    }
    Resolution::Resolved {
        intent: i.id,
        target: None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn h(lines: &[(&str, &str)]) -> Vec<Turn> {
        lines
            .iter()
            .map(|(r, t)| Turn {
                role: (*r).into(),
                text: (*t).into(),
            })
            .collect()
    }

    #[test]
    fn a_unique_recent_target_resolves_a_pronoun_and_two_candidates_ask() {
        let one = h(&[
            ("user", "Apri il file notes/old.txt"),
            ("assistant", "Opened notes/old.txt."),
        ]);
        assert_eq!(
            resolve(&one, "cancellalo"),
            Resolution::Resolved {
                intent: "file.delete",
                target: Some("notes/old.txt".into())
            }
        );
        let two = h(&[("user", "open a.txt and b.txt")]);
        let r = resolve(&two, "delete it");
        assert!(
            matches!(r, Resolution::Clarify { ref candidates } if candidates.len() == 2),
            "{r:?}"
        );
        assert_eq!(
            resolve(&[], "delete it"),
            Resolution::Clarify { candidates: vec![] }
        );
    }

    #[test]
    fn intent_ids_in_assistant_messages_are_not_mistaken_for_files() {
        let hist = h(&[
            ("user", "Apri il file notes/old.txt"),
            (
                "assistant",
                "I cannot do this now: file.open is unavailable.",
            ),
        ]);
        assert_eq!(targets(&hist[1].text), Vec::<String>::new());
        assert_eq!(
            resolve(&hist, "cancellalo"),
            Resolution::Resolved {
                intent: "file.delete",
                target: Some("notes/old.txt".into())
            }
        );
    }

    #[test]
    fn corrections_replace_the_target_of_the_last_actionable_request() {
        let hist = h(&[
            ("user", "delete old.txt"),
            ("assistant", "Approval needed for old.txt."),
        ]);
        assert_eq!(
            resolve(&hist, "no, I meant older.txt"),
            Resolution::Resolved {
                intent: "file.delete",
                target: Some("older.txt".into())
            }
        );
        assert_eq!(
            resolve(&hist, "anzi, intendevo vecchio.txt"),
            Resolution::Resolved {
                intent: "file.delete",
                target: Some("vecchio.txt".into())
            }
        );
    }
}
