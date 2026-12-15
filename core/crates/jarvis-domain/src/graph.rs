//! Knowledge graph rules (REQ-KNW-001..004): ontology, access scopes, temporal validity, traversal bounds.
//! Pure functions; storage and queries live in `jarvis-store`.

/// Entity types of the ontology.
pub const ENTITY_TYPES: &[&str] = &[
    "person",
    "organization",
    "place",
    "project",
    "document",
    "concept",
    "event",
];

/// Access scopes from least to most private.
pub const SCOPES: &[&str] = &["public", "workspace", "memory", "private"];

/// Deepest traversal a retrieval may ask for.
pub const MAX_DEPTH: u32 = 3;
/// Most entities one expansion may return.
pub const MAX_NODES: usize = 100;

/// A relation type: which entity types it connects, and whether an entity can have only one at a time.
#[derive(Debug, Clone, Copy)]
pub struct Predicate {
    /// Name.
    pub name: &'static str,
    /// Allowed subject types.
    pub domain: &'static [&'static str],
    /// Allowed object types.
    pub range: &'static [&'static str],
    /// At most one object at any moment (a second one is a contradiction).
    pub functional: bool,
}

const ANY: &[&str] = ENTITY_TYPES;

/// The ontology.
pub const PREDICATES: &[Predicate] = &[
    Predicate {
        name: "works_at",
        domain: &["person"],
        range: &["organization"],
        functional: true,
    },
    Predicate {
        name: "located_in",
        domain: &["organization", "place", "project", "event"],
        range: &["place"],
        functional: true,
    },
    Predicate {
        name: "part_of",
        domain: &["project", "document", "concept", "place", "organization"],
        range: &["project", "organization", "place", "concept"],
        functional: false,
    },
    Predicate {
        name: "authored",
        domain: &["person"],
        range: &["document"],
        functional: false,
    },
    Predicate {
        name: "knows",
        domain: &["person"],
        range: &["person"],
        functional: false,
    },
    Predicate {
        name: "about",
        domain: &["document", "event", "project"],
        range: ANY,
        functional: false,
    },
    Predicate {
        name: "related_to",
        domain: ANY,
        range: ANY,
        functional: false,
    },
];

/// Why a graph write is refused.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum GraphError {
    /// Unknown entity type.
    BadType,
    /// Unknown scope.
    BadScope,
    /// Unknown predicate.
    BadPredicate,
    /// Subject or object type not allowed by the predicate.
    BadEndpoint,
    /// Confidence outside 0..=1.
    BadConfidence,
    /// Interval is empty or reversed.
    BadInterval,
}

/// The predicate by name.
#[must_use]
pub fn predicate(name: &str) -> Option<&'static Predicate> {
    PREDICATES.iter().find(|p| p.name == name)
}

/// Checks a relation against the ontology.
pub fn check_relation(
    pred: &str,
    subject_type: &str,
    object_type: &str,
) -> Result<&'static Predicate, GraphError> {
    let p = predicate(pred).ok_or(GraphError::BadPredicate)?;
    if p.domain.contains(&subject_type) && p.range.contains(&object_type) {
        Ok(p)
    } else {
        Err(GraphError::BadEndpoint)
    }
}

/// Privacy rank of a scope (higher = more private).
#[must_use]
pub fn rank(scope: &str) -> Option<usize> {
    SCOPES.iter().position(|s| *s == scope)
}

/// Whether the reader's allowed scopes include `scope`.
#[must_use]
pub fn permitted(scope: &str, allowed: &[&str]) -> bool {
    allowed.contains(&scope)
}

/// Whether a claim valid over `[from, to)` holds at `t` (unix seconds).
#[must_use]
pub fn valid_at(from: i64, to: Option<i64>, t: i64) -> bool {
    from <= t && to.is_none_or(|e| t < e)
}

/// Whether two validity intervals overlap.
#[must_use]
pub fn overlaps(a: (i64, Option<i64>), b: (i64, Option<i64>)) -> bool {
    a.1.is_none_or(|e| b.0 < e) && b.1.is_none_or(|e| a.0 < e)
}

/// Marks generated text so it is never mistaken for a recorded fact.
#[must_use]
pub fn label_inference(text: &str) -> String {
    format!("[inference, not a recorded fact] {text}")
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
mod tests {
    use super::*;

    #[test]
    fn the_ontology_rejects_wrong_endpoints_and_unknown_relations() {
        assert!(check_relation("works_at", "person", "organization").is_ok());
        assert_eq!(
            check_relation("works_at", "organization", "person").unwrap_err(),
            GraphError::BadEndpoint
        );
        assert_eq!(
            check_relation("works_at", "person", "place").unwrap_err(),
            GraphError::BadEndpoint
        );
        assert_eq!(
            check_relation("owns", "person", "place").unwrap_err(),
            GraphError::BadPredicate
        );
        assert!(check_relation("related_to", "event", "concept").is_ok());
        assert!(
            predicate("works_at").unwrap().functional && !predicate("knows").unwrap().functional
        );
    }

    #[test]
    fn validity_is_half_open_and_overlap_is_symmetric() {
        assert!(
            valid_at(10, Some(20), 10)
                && valid_at(10, Some(20), 19)
                && !valid_at(10, Some(20), 20)
                && !valid_at(10, None, 9)
        );
        assert!(valid_at(10, None, 1_000_000));
        assert!(overlaps((0, Some(10)), (5, None)) && overlaps((5, None), (0, Some(10))));
        assert!(
            !overlaps((0, Some(10)), (10, None)),
            "touching intervals do not overlap"
        );
        assert_eq!(rank("public"), Some(0));
        assert!(rank("private") > rank("memory") && rank("nope").is_none());
        assert!(
            permitted("memory", &["public", "memory"])
                && !permitted("private", &["public", "memory"])
        );
        assert!(label_inference("x").starts_with("[inference"));
    }
}
