//! User profile resolution (REQ-USR-001..004): attributed fields with explicit/inferred status, owner
//! consent for sensitive attributes, and task-relevant selection. Pure rules over plain values.

/// One candidate record for a profile attribute.
#[derive(Debug, Clone, PartialEq)]
pub struct Candidate {
    /// Attribute key, e.g. `language`.
    pub key: String,
    /// Value.
    pub value: String,
    /// `owner_stated`, `conversation`, `tool_run`, `inferred` or `imported`.
    pub source_kind: String,
    /// The owner confirmed or corrected it.
    pub confirmed: bool,
    /// `public`, `internal` or `sensitive`.
    pub classification: String,
    /// Confidence if known.
    pub confidence: Option<f32>,
    /// Last change, unix seconds.
    pub updated_at: i64,
    /// Revision counter.
    pub revision: i64,
    /// Memory id (for inspecting sources).
    pub id: String,
}

/// Status of a resolved field.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Status {
    /// Stated or confirmed by the owner.
    Explicit,
    /// Inferred and not confirmed.
    Inferred,
}

/// A resolved field and the candidates it displaced (kept for inspection).
#[derive(Debug, Clone, PartialEq)]
pub struct Field {
    /// The winning record.
    pub winner: Candidate,
    /// Its status.
    pub status: Status,
    /// Records that lost, never deleted.
    pub overridden: Vec<Candidate>,
}

impl Candidate {
    fn explicit(&self) -> bool {
        self.confirmed || self.source_kind == "owner_stated"
    }
}

/// Whether a candidate may enter a profile at all: a sensitive attribute needs the owner's explicit
/// permission (confirmed or stated by the owner); an inferred one never gets in by inference alone.
#[must_use]
pub fn admissible(c: &Candidate) -> bool {
    c.classification != "sensitive" || c.explicit()
}

/// Resolves candidates into one field per key. An explicit record always beats an inferred one,
/// whatever its confidence or age; among equals the newest wins. Losers are returned, not dropped.
#[must_use]
pub fn resolve(candidates: Vec<Candidate>) -> Vec<Field> {
    let mut keys: Vec<String> = candidates.iter().map(|c| c.key.clone()).collect();
    keys.sort();
    keys.dedup();
    let mut out = Vec::new();
    for k in keys {
        let mut group: Vec<Candidate> = candidates
            .iter()
            .filter(|c| c.key == k && admissible(c))
            .cloned()
            .collect();
        group.sort_by(|a, b| {
            (b.explicit(), b.updated_at, b.revision).cmp(&(a.explicit(), a.updated_at, a.revision))
        });
        if group.is_empty() {
            continue;
        }
        let winner = group.remove(0);
        let status = if winner.explicit() {
            Status::Explicit
        } else {
            Status::Inferred
        };
        out.push(Field {
            winner,
            status,
            overridden: group,
        });
    }
    out
}

/// Keys that shape every answer (communication style) and are always relevant.
const ALWAYS: &[&str] = &["language", "tone"];

/// Fields relevant to a task: communication style always, anything else only if the task text mentions
/// the key or a word of the value. At most `max` fields, so remote context stays minimal.
#[must_use]
pub fn relevant<'a>(fields: &'a [Field], task: &str, max: usize) -> Vec<&'a Field> {
    let t = task.to_lowercase();
    fields
        .iter()
        .filter(|f| {
            ALWAYS.contains(&f.winner.key.as_str())
                || t.contains(&f.winner.key)
                || f.winner
                    .value
                    .to_lowercase()
                    .split_whitespace()
                    .any(|w| w.len() > 3 && t.contains(w))
        })
        .take(max)
        .collect()
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
mod tests {
    use super::*;

    fn c(key: &str, value: &str, kind: &str, confirmed: bool, class: &str, at: i64) -> Candidate {
        Candidate {
            key: key.into(),
            value: value.into(),
            source_kind: kind.into(),
            confirmed,
            classification: class.into(),
            confidence: Some(0.9),
            updated_at: at,
            revision: 1,
            id: format!("{key}{at}"),
        }
    }

    #[test]
    fn an_explicit_record_beats_a_newer_more_confident_inference_and_the_loser_is_kept() {
        let f = resolve(vec![
            c("tone", "formal", "owner_stated", false, "internal", 10),
            c("tone", "casual", "inferred", false, "internal", 99),
        ]);
        assert_eq!(f.len(), 1);
        assert_eq!(
            (f[0].winner.value.as_str(), f[0].status),
            ("formal", Status::Explicit)
        );
        assert_eq!(f[0].overridden.len(), 1);
        let only_inferred = resolve(vec![c("tone", "casual", "inferred", false, "internal", 99)]);
        assert_eq!(only_inferred[0].status, Status::Inferred);
    }

    #[test]
    fn sensitive_attributes_need_the_owners_permission() {
        assert!(
            resolve(vec![c(
                "health",
                "asthma",
                "inferred",
                false,
                "sensitive",
                1
            )])
            .is_empty()
        );
        assert!(
            resolve(vec![c(
                "health",
                "asthma",
                "conversation",
                false,
                "sensitive",
                1
            )])
            .is_empty()
        );
        assert_eq!(
            resolve(vec![c(
                "health",
                "asthma",
                "inferred",
                true,
                "sensitive",
                1
            )])
            .len(),
            1,
            "confirmed by the owner"
        );
        assert_eq!(
            resolve(vec![c(
                "health",
                "asthma",
                "owner_stated",
                false,
                "sensitive",
                1
            )])
            .len(),
            1
        );
    }

    #[test]
    fn only_task_relevant_fields_are_selected_and_capped() {
        let f = resolve(vec![
            c("language", "italian", "owner_stated", false, "internal", 1),
            c(
                "employer",
                "Acme Corporation",
                "owner_stated",
                false,
                "internal",
                1,
            ),
            c("diet", "vegetarian", "owner_stated", false, "internal", 1),
        ]);
        let weather: Vec<_> = relevant(&f, "what is the weather in Rome tomorrow", 5)
            .iter()
            .map(|x| x.winner.key.as_str())
            .collect();
        assert_eq!(weather, ["language"]);
        let dinner: Vec<_> = relevant(&f, "suggest a dinner for my diet", 5)
            .iter()
            .map(|x| x.winner.key.as_str())
            .collect();
        assert_eq!(dinner, ["diet", "language"]);
        assert_eq!(relevant(&f, "diet employer", 1).len(), 1);
    }
}
