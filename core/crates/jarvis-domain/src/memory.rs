//! Memory records, validation and lexical ranking (REQ-MEM-001, REQ-LIFE-001, REQ-RET-002..004).
//!
//! A record never exists without provenance and scope. Secrets are not memory: content that looks
//! like a credential is refused, and the `secret` class cannot be stored. Ranking is lexical only
//! (BM25 plus recency and provenance); no embedding model is configured, so no semantic score is
//! ever reported.

use std::collections::HashMap;

/// The nine memory types of the specification.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MemoryType {
    /// Active context and short-lived task state.
    Working,
    /// Past conversations and events.
    Episodic,
    /// Facts and concepts.
    Semantic,
    /// Validated skills and procedures.
    Procedural,
    /// Future intentions and reminders.
    Prospective,
    /// Approved preferences and profile.
    User,
    /// Decisions and project state.
    Project,
    /// Run results, failures and tool evidence.
    Operational,
    /// Feedback and evaluated improvements.
    Reflective,
}

impl MemoryType {
    /// Stable lowercase name.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Working => "working",
            Self::Episodic => "episodic",
            Self::Semantic => "semantic",
            Self::Procedural => "procedural",
            Self::Prospective => "prospective",
            Self::User => "user",
            Self::Project => "project",
            Self::Operational => "operational",
            Self::Reflective => "reflective",
        }
    }

    /// Parses a stable name.
    #[must_use]
    pub fn parse(s: &str) -> Option<Self> {
        Some(match s {
            "working" => Self::Working,
            "episodic" => Self::Episodic,
            "semantic" => Self::Semantic,
            "procedural" => Self::Procedural,
            "prospective" => Self::Prospective,
            "user" => Self::User,
            "project" => Self::Project,
            "operational" => Self::Operational,
            "reflective" => Self::Reflective,
            _ => return None,
        })
    }
}

/// Where a memory came from.
pub const SOURCE_KINDS: [&str; 5] = [
    "owner_stated",
    "conversation",
    "tool_run",
    "inferred",
    "imported",
];
/// Classifications a memory may carry (`secret` is not storable).
pub const STORABLE_CLASSES: [&str; 3] = ["public", "internal", "sensitive"];

/// Rank of a classification for "at most" filters; unknown names rank above everything.
#[must_use]
pub fn class_rank(c: &str) -> u8 {
    match c {
        "public" => 0,
        "internal" => 1,
        "sensitive" => 2,
        _ => 3,
    }
}

/// Longest content, in bytes.
pub const MAX_CONTENT: usize = 8 * 1024;

/// A candidate to be remembered.
#[derive(Debug, Clone)]
pub struct Candidate<'a> {
    /// Type name.
    pub mtype: &'a str,
    /// Scope (`global`, `conversation:<id>`, `project:<name>`, `task:<id>`).
    pub scope: &'a str,
    /// Classification name.
    pub classification: &'a str,
    /// Text.
    pub content: &'a str,
    /// Source kind.
    pub source_kind: &'a str,
    /// Reference to the source (conversation id, run id, "owner").
    pub source_ref: &'a str,
    /// The owner confirmed this fact.
    pub confirmed: bool,
    /// Confidence 0..=1, when stated.
    pub confidence: Option<f32>,
    /// Retention in days, when stated.
    pub retention_days: Option<u32>,
}

/// Why a candidate was refused.
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
pub enum MemoryError {
    /// No source kind or reference.
    #[error("provenance (source kind and reference) is required")]
    MissingProvenance,
    /// No scope.
    #[error("scope is required")]
    MissingScope,
    /// Scope is not one of the accepted shapes.
    #[error("scope must be global or kind:id with kind conversation, project or task")]
    BadScope,
    /// Unknown memory type.
    #[error("unknown memory type")]
    BadType,
    /// Unknown or non-storable classification.
    #[error("classification must be public, internal or sensitive")]
    BadClassification,
    /// Empty content.
    #[error("content is empty")]
    EmptyContent,
    /// Content over the limit.
    #[error("content is too long")]
    TooLong,
    /// Content contains something that looks like a credential.
    #[error("content looks like a credential; secrets are never stored as memory")]
    LooksLikeSecret,
    /// Sensitive information without the owner's explicit approval.
    #[error("sensitive memory needs the owner's explicit approval")]
    UnapprovedSensitive,
    /// An inference cannot be marked as confirmed by itself.
    #[error("an inferred record cannot be confirmed without the owner")]
    InferredConfirmed,
    /// Confidence outside 0..=1.
    #[error("confidence must be between 0 and 1")]
    BadConfidence,
    /// Retention outside 1..=3650 days.
    #[error("retention must be between 1 and 3650 days")]
    BadRetention,
}

/// Whether `scope` has an accepted shape.
#[must_use]
pub fn valid_scope(scope: &str) -> bool {
    if scope == "global" {
        return true;
    }
    let Some((kind, id)) = scope.split_once(':') else {
        return false;
    };
    ["conversation", "project", "task"].contains(&kind)
        && (1..=64).contains(&id.len())
        && id
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'_' | b'-'))
}

/// Validates a candidate. Records missing provenance or scope fail (AT-MEM-001); sensitive or
/// credential-like content is refused unless it is allowed explicitly (AT-LIFE-001).
pub fn validate(c: &Candidate<'_>) -> Result<(), MemoryError> {
    if c.source_kind.is_empty()
        || c.source_ref.trim().is_empty()
        || !SOURCE_KINDS.contains(&c.source_kind)
    {
        return Err(MemoryError::MissingProvenance);
    }
    if c.scope.is_empty() {
        return Err(MemoryError::MissingScope);
    }
    if !valid_scope(c.scope) {
        return Err(MemoryError::BadScope);
    }
    if MemoryType::parse(c.mtype).is_none() {
        return Err(MemoryError::BadType);
    }
    if !STORABLE_CLASSES.contains(&c.classification) {
        return Err(MemoryError::BadClassification);
    }
    if c.content.trim().is_empty() {
        return Err(MemoryError::EmptyContent);
    }
    if c.content.len() > MAX_CONTENT {
        return Err(MemoryError::TooLong);
    }
    if crate::tool::redact(c.content).1 {
        return Err(MemoryError::LooksLikeSecret);
    }
    if c.source_kind == "inferred" && c.confirmed {
        return Err(MemoryError::InferredConfirmed);
    }
    if c.classification == "sensitive" && !c.confirmed {
        return Err(MemoryError::UnapprovedSensitive);
    }
    if c.confidence.is_some_and(|x| !(0.0..=1.0).contains(&x)) {
        return Err(MemoryError::BadConfidence);
    }
    if c.retention_days.is_some_and(|d| !(1..=3650).contains(&d)) {
        return Err(MemoryError::BadRetention);
    }
    Ok(())
}

/// Lowercased, whitespace-collapsed form used to compare contents for duplicates.
#[must_use]
pub fn normalize(s: &str) -> String {
    s.split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
        .to_lowercase()
}

/// Lowercase alphanumeric tokens of at least two characters.
#[must_use]
pub fn tokens(s: &str) -> Vec<String> {
    s.to_lowercase()
        .split(|c: char| !c.is_alphanumeric())
        .filter(|t| t.chars().count() >= 2)
        .map(str::to_owned)
        .collect()
}

/// Italian and English function words that carry no topic: a query word like "è" or "the" must not retrieve a memory.
const STOPWORDS: &[&str] = &[
    "il", "lo", "la", "le", "li", "gli", "un", "uno", "una", "di", "da", "in", "su", "per", "con",
    "tra", "fra", "del", "dei", "della", "delle", "dello", "degli", "al", "ai", "alla", "alle",
    "allo", "agli", "dal", "dai", "dalla", "dalle", "nel", "nei", "nella", "nelle", "sul", "sui",
    "sulla", "sulle", "che", "chi", "cui", "come", "dove", "quando", "quale", "quali", "quanto",
    "quanti", "quanta", "quante", "cosa", "perché", "perche", "mi", "ti", "si", "ci", "vi", "ne",
    "ho", "hai", "ha", "sono", "sei", "è", "e", "ed", "o", "ma", "se", "non", "mio", "mia", "miei",
    "mie", "tuo", "tua", "suo", "sua", "devo", "deve", "devi", "posso", "può", "puoi", "voglio",
    "vuoi", "fare", "faccio", "fa", "essere", "stare", "the", "of", "to", "and", "is", "are", "in",
    "on", "at", "for", "my", "what", "when", "where", "how", "who", "do", "does", "an", "it", "me",
    "be", "we", "you",
];

/// Query tokens without function words (what BM25 matches on). Falls back to every token if the query is only function words.
#[must_use]
pub fn content_tokens(s: &str) -> Vec<String> {
    let all = tokens(s);
    let kept: Vec<String> = all
        .iter()
        .filter(|t| !STOPWORDS.contains(&t.as_str()))
        .cloned()
        .collect();
    if kept.is_empty() { all } else { kept }
}

/// One document offered to the ranker.
#[derive(Debug, Clone)]
pub struct Doc {
    /// Caller's id.
    pub id: String,
    /// Text.
    pub content: String,
    /// Age in days at query time.
    pub age_days: f64,
    /// The owner confirmed it.
    pub confirmed: bool,
    /// Stated confidence, when any.
    pub confidence: Option<f32>,
}

/// Score components of a hit (REQ-RET-004).
#[derive(Debug, Clone, PartialEq)]
pub struct Scored {
    /// Doc id.
    pub id: String,
    /// BM25 over the query tokens.
    pub lexical: f64,
    /// 0..=1, halves every 90 days.
    pub recency: f64,
    /// 0..=1: confirmed counts fully, inferred by its confidence.
    pub provenance: f64,
    /// Combined score.
    pub total: f64,
    /// Short evidence excerpt.
    pub excerpt: String,
}

/// Ranks documents against a query; only documents sharing a token with the query are returned.
/// Candidates are expected to be filtered by policy BEFORE this call (REQ-RET-002).
#[must_use]
pub fn rank(query: &str, docs: &[Doc], excerpt_chars: usize) -> Vec<Scored> {
    let q = content_tokens(query);
    if q.is_empty() || docs.is_empty() {
        return Vec::new();
    }
    let tf: Vec<HashMap<String, f64>> = docs
        .iter()
        .map(|d| {
            let mut m = HashMap::new();
            for t in tokens(&d.content) {
                *m.entry(t).or_insert(0.0) += 1.0;
            }
            m
        })
        .collect();
    #[allow(clippy::cast_precision_loss)]
    let n = docs.len() as f64;
    #[allow(clippy::cast_precision_loss)]
    let avg = (tf.iter().map(|m| m.values().sum::<f64>()).sum::<f64>() / n).max(1.0);
    let mut out = Vec::new();
    for (d, m) in docs.iter().zip(&tf) {
        let len = m.values().sum::<f64>().max(1.0);
        let mut lexical = 0.0;
        for t in &q {
            let f = m.get(t).copied().unwrap_or(0.0);
            if f == 0.0 {
                continue;
            }
            #[allow(clippy::cast_precision_loss)]
            let df = tf.iter().filter(|x| x.contains_key(t)).count() as f64;
            let idf = (1.0 + (n - df + 0.5) / (df + 0.5)).ln();
            lexical += idf * (f * 2.2) / (f + 1.2 * (0.25 + 0.75 * len / avg));
        }
        if lexical <= 0.0 {
            continue;
        }
        let recency = 0.5_f64.powf((d.age_days.max(0.0)) / 90.0);
        let provenance = if d.confirmed {
            1.0
        } else {
            f64::from(d.confidence.unwrap_or(0.5))
        };
        let total = lexical * (1.0 + 0.1 * recency + 0.2 * provenance);
        out.push(Scored {
            id: d.id.clone(),
            lexical,
            recency,
            provenance,
            total,
            excerpt: excerpt(&d.content, &q, excerpt_chars),
        });
    }
    out.sort_by(|a, b| b.total.total_cmp(&a.total).then_with(|| a.id.cmp(&b.id)));
    out
}

/// Which documents the embedding may add to (or promote in) the ranking. e5 cosines are compressed (see ADR-037), so an
/// absolute threshold alone is unreliable: a document must clear `floor` AND sit within `margin` of the best cosine.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct SemanticGate {
    /// Minimum cosine to be considered at all.
    pub floor: f32,
    /// Maximum distance below the best cosine of this query.
    pub margin: f32,
}

/// Reciprocal-rank fusion constant.
const RRF_K: f64 = 60.0;

/// BM25 fused with an embedding ranking (`cosines[i]` belongs to `docs[i]`; `NaN` or a missing value means "no embedding").
/// A document enters from either list; `Scored::lexical` stays the BM25 part (0 for a semantic-only hit), so the lexical
/// evidence is never hidden. Policy filtering is still the caller's job and happens BEFORE this call (REQ-RET-002).
#[must_use]
pub fn rank_hybrid(
    query: &str,
    docs: &[Doc],
    cosines: &[f32],
    gate: SemanticGate,
    excerpt_chars: usize,
) -> Vec<Scored> {
    let lex = rank(query, docs, excerpt_chars);
    let best = cosines
        .iter()
        .copied()
        .filter(|c| c.is_finite())
        .fold(f32::MIN, f32::max);
    let mut sem: Vec<(usize, f32)> = cosines
        .iter()
        .copied()
        .enumerate()
        .filter(|(i, c)| {
            *i < docs.len() && c.is_finite() && *c >= gate.floor && *c >= best - gate.margin
        })
        .collect();
    sem.sort_by(|a, b| b.1.total_cmp(&a.1).then(a.0.cmp(&b.0)));
    let mut fused: HashMap<&str, (f64, Option<Scored>)> = HashMap::new();
    for (r, s) in lex.into_iter().enumerate() {
        #[allow(clippy::cast_precision_loss)]
        let part = 1.0 / (RRF_K + r as f64 + 1.0);
        let id = docs.iter().find(|d| d.id == s.id).map(|d| d.id.as_str());
        if let Some(id) = id {
            fused.insert(id, (part, Some(s)));
        }
    }
    for (r, (i, _)) in sem.iter().enumerate() {
        #[allow(clippy::cast_precision_loss)]
        let part = 1.0 / (RRF_K + r as f64 + 1.0);
        let d = &docs[*i];
        fused.entry(d.id.as_str()).or_insert((0.0, None)).0 += part;
    }
    let q = content_tokens(query);
    let mut out: Vec<Scored> = docs
        .iter()
        .filter_map(|d| {
            let (rrf, lexical_hit) = fused.get(d.id.as_str())?.clone();
            let recency = 0.5_f64.powf(d.age_days.max(0.0) / 90.0);
            let provenance = if d.confirmed {
                1.0
            } else {
                f64::from(d.confidence.unwrap_or(0.5))
            };
            let total = rrf * (1.0 + 0.1 * recency + 0.2 * provenance);
            Some(match lexical_hit {
                Some(mut s) => {
                    s.total = total;
                    s
                }
                None => Scored {
                    id: d.id.clone(),
                    lexical: 0.0,
                    recency,
                    provenance,
                    total,
                    excerpt: excerpt(&d.content, &q, excerpt_chars),
                },
            })
        })
        .collect();
    out.sort_by(|a, b| b.total.total_cmp(&a.total).then_with(|| a.id.cmp(&b.id)));
    out
}

/// A window of `max` characters around the first query token found, on char boundaries.
#[must_use]
pub fn excerpt(content: &str, q: &[String], max: usize) -> String {
    let lower = content.to_lowercase();
    let at = q
        .iter()
        .filter_map(|t| lower.find(t.as_str()))
        .min()
        .unwrap_or(0);
    // `to_lowercase` may shift offsets for exotic text; fall back to the start when it does.
    let at = if lower.len() == content.len() { at } else { 0 };
    let chars: Vec<char> = content.chars().collect();
    let before = content[..at.min(content.len())].chars().count();
    let start = before.saturating_sub(max / 4);
    let end = (start + max).min(chars.len());
    let mut s: String = chars[start..end].iter().collect();
    if start > 0 {
        s.insert(0, '…');
    }
    if end < chars.len() {
        s.push('…');
    }
    s
}

/// Keeps leading hits while their excerpts fit `budget_tokens` (about four characters per token).
#[must_use]
pub fn fit_budget(hits: Vec<Scored>, budget_tokens: usize) -> Vec<Scored> {
    let mut used = 0;
    let mut out = Vec::new();
    for h in hits {
        let cost = h.excerpt.chars().count().div_ceil(4).max(1);
        if used + cost > budget_tokens {
            break;
        }
        used += cost;
        out.push(h);
    }
    out
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;

    fn cand<'a>() -> Candidate<'a> {
        Candidate {
            mtype: "user",
            scope: "global",
            classification: "internal",
            content: "Preferisco il caffè senza zucchero",
            source_kind: "owner_stated",
            source_ref: "owner",
            confirmed: true,
            confidence: None,
            retention_days: None,
        }
    }

    #[test]
    fn records_without_provenance_or_scope_are_refused() {
        assert_eq!(validate(&cand()), Ok(()));
        assert_eq!(
            validate(&Candidate {
                source_ref: " ",
                ..cand()
            }),
            Err(MemoryError::MissingProvenance)
        );
        assert_eq!(
            validate(&Candidate {
                source_kind: "",
                ..cand()
            }),
            Err(MemoryError::MissingProvenance)
        );
        assert_eq!(
            validate(&Candidate {
                source_kind: "guess",
                ..cand()
            }),
            Err(MemoryError::MissingProvenance)
        );
        assert_eq!(
            validate(&Candidate {
                scope: "",
                ..cand()
            }),
            Err(MemoryError::MissingScope)
        );
        for bad in [
            "everything",
            "project:",
            "project:a b",
            "../x",
            "conversation:é",
            "user:me",
        ] {
            assert_eq!(
                validate(&Candidate {
                    scope: bad,
                    ..cand()
                }),
                Err(MemoryError::BadScope),
                "{bad}"
            );
        }
        assert_eq!(
            validate(&Candidate {
                mtype: "gossip",
                ..cand()
            }),
            Err(MemoryError::BadType)
        );
    }

    #[test]
    fn sensitive_secret_and_inferred_candidates_need_the_owner() {
        let sens = Candidate {
            classification: "sensitive",
            confirmed: false,
            source_kind: "conversation",
            ..cand()
        };
        assert_eq!(validate(&sens), Err(MemoryError::UnapprovedSensitive));
        assert_eq!(
            validate(&Candidate {
                confirmed: true,
                ..sens.clone()
            }),
            Ok(())
        );
        assert_eq!(
            validate(&Candidate {
                classification: "secret",
                ..cand()
            }),
            Err(MemoryError::BadClassification)
        );
        assert_eq!(
            validate(&Candidate {
                content: "la password = hunter2",
                ..cand()
            }),
            Err(MemoryError::LooksLikeSecret)
        );
        assert_eq!(
            validate(&Candidate {
                source_kind: "inferred",
                confirmed: true,
                ..cand()
            }),
            Err(MemoryError::InferredConfirmed)
        );
        assert_eq!(
            validate(&Candidate {
                source_kind: "inferred",
                confirmed: false,
                confidence: Some(0.4),
                ..cand()
            }),
            Ok(())
        );
        assert_eq!(
            validate(&Candidate {
                confidence: Some(1.5),
                ..cand()
            }),
            Err(MemoryError::BadConfidence)
        );
        assert_eq!(
            validate(&Candidate {
                retention_days: Some(0),
                ..cand()
            }),
            Err(MemoryError::BadRetention)
        );
        assert_eq!(
            validate(&Candidate {
                content: "  ",
                ..cand()
            }),
            Err(MemoryError::EmptyContent)
        );
        let long = "a".repeat(MAX_CONTENT + 1);
        assert_eq!(
            validate(&Candidate {
                content: &long,
                ..cand()
            }),
            Err(MemoryError::TooLong)
        );
    }

    fn doc(id: &str, content: &str, age: f64, confirmed: bool) -> Doc {
        Doc {
            id: id.into(),
            content: content.into(),
            age_days: age,
            confirmed,
            confidence: Some(0.5),
        }
    }

    #[test]
    fn ranking_prefers_relevant_confirmed_recent_and_stays_in_budget() {
        let docs = [
            doc("a", "il progetto Aurora usa Rust e PostgreSQL", 10.0, true),
            doc("b", "ricetta della torta di mele", 1.0, true),
            doc("c", "Aurora è anche il nome del gatto", 400.0, false),
        ];
        let r = rank("quale database usa Aurora", &docs, 60);
        assert_eq!(
            r.iter().map(|h| h.id.as_str()).collect::<Vec<_>>(),
            ["a", "c"],
            "b shares no token"
        );
        assert!(
            r[0].lexical > 0.0 && r[0].recency > r[1].recency && r[0].provenance > r[1].provenance
        );
        assert!(rank("   ", &docs, 60).is_empty() && rank("zzzz", &docs, 60).is_empty());
        let capped = fit_budget(rank("aurora", &docs, 200), 1);
        assert!(capped.len() <= 1);
        assert!(fit_budget(rank("aurora", &docs, 200), 0).is_empty());
    }

    #[test]
    fn excerpts_respect_character_boundaries() {
        let text = "è".repeat(50) + " aurora " + &"ü".repeat(50);
        let r = rank("aurora", &[doc("x", &text, 0.0, true)], 20);
        assert!(r[0].excerpt.contains("aurora") && r[0].excerpt.chars().count() <= 22);
        assert_eq!(normalize("  A   b\nC "), "a b c");
    }

    #[test]
    fn hybrid_adds_paraphrases_but_only_within_the_gate() {
        let docs = [
            doc("lex", "il caffè del mattino", 0.0, true),
            doc("para", "sono allergico alle arachidi", 0.0, true),
            doc("far", "la password del wifi", 0.0, true),
        ];
        let gate = SemanticGate {
            floor: 0.80,
            margin: 0.03,
        };
        // "para" shares no word with the query but is the semantic best; "far" is below the floor/margin.
        let h = rank_hybrid("caffè", &docs, &[0.85, 0.90, 0.79], gate, 40);
        let ids: Vec<&str> = h.iter().map(|s| s.id.as_str()).collect();
        assert!(ids.contains(&"lex") && ids.contains(&"para") && !ids.contains(&"far"));
        let para = h.iter().find(|s| s.id == "para").unwrap();
        assert!(
            para.lexical == 0.0 && para.total > 0.0,
            "semantic-only hit keeps lexical = 0"
        );
        // Nothing clears the floor and nothing matches lexically: no result, never a forced answer.
        assert!(rank_hybrid("zzz", &docs, &[0.70, 0.71, 0.72], gate, 40).is_empty());
        // Missing embeddings degrade to pure BM25.
        let nan = [f32::NAN; 3];
        assert_eq!(
            rank_hybrid("caffè", &docs, &nan, gate, 40)
                .iter()
                .map(|s| s.id.clone())
                .collect::<Vec<_>>(),
            rank("caffè", &docs, 40)
                .iter()
                .map(|s| s.id.clone())
                .collect::<Vec<_>>()
        );
    }
}
