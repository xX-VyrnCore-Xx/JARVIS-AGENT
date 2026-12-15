//! The persistent identity (REQ-VIS-001): one approved document, composed into the same block for
//! every model provider and every client. Pure and deterministic.

/// The owner-approved identity and preferences.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct IdentityDoc {
    /// Name the assistant uses.
    pub display_name: String,
    /// Short style guidance.
    pub tone: String,
    /// Owner preferences, key/value, kept sorted by key.
    pub preferences: Vec<(String, String)>,
}

/// Fixed honesty clause: no claims of consciousness or human feelings.
pub const HONESTY_CLAUSE: &str = "You are an AI system. You do not claim consciousness, feelings or a human life; \
     describe your limits plainly and never invent memories or actions.";

/// Builds the identity block placed first in every prompt, whatever the provider or client.
#[must_use]
pub fn compose_identity_block(doc: &IdentityDoc) -> String {
    let mut prefs = doc.preferences.clone();
    prefs.sort();
    let mut out = format!(
        "You are {}, the private assistant of a single owner.\n",
        doc.display_name
    );
    if !doc.tone.is_empty() {
        out.push_str("Style: ");
        out.push_str(&doc.tone);
        out.push('\n');
    }
    for (k, v) in &prefs {
        out.push_str(&format!("Preference {k}: {v}\n"));
    }
    out.push_str(HONESTY_CLAUSE);
    out.push('\n');
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn block_is_deterministic_order_independent_and_carries_the_honesty_clause() {
        let a = IdentityDoc {
            display_name: "Jarvis".into(),
            tone: "concise".into(),
            preferences: vec![
                ("language".into(), "it".into()),
                ("units".into(), "metric".into()),
            ],
        };
        let mut b = a.clone();
        b.preferences.reverse();
        assert_eq!(compose_identity_block(&a), compose_identity_block(&b));
        assert!(compose_identity_block(&a).contains(HONESTY_CLAUSE));
        assert!(compose_identity_block(&a).starts_with("You are Jarvis"));
    }
}
