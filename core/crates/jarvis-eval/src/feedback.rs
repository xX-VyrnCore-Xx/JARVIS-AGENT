//! Controlled collection of user feedback (local-first, opt-in, quarantined).
//!
//! Feedback is never added to a dataset automatically: it needs explicit consent, is redacted, checked for personal data and kept
//! in a quarantine file that is not part of any registered dataset. Promoting it to training data is a separate, owner-driven import
//! (and never into validation or test, so feedback cannot contaminate the measurements).

use jarvis_domain::dataset::personal_data_kinds;
use jarvis_domain::redact;
use serde_json::{Value, json};
use sha2::{Digest, Sha256};

/// Why feedback was not stored.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Refusal {
    /// The user did not consent to storing this text.
    NoConsent,
    /// Empty after redaction.
    Empty,
    /// Personal data remains after redaction; the entry is refused rather than stored.
    PersonalData(Vec<&'static str>),
}

/// Builds a quarantine entry, or refuses.
pub fn admit(text: &str, verdict: &str, consent: bool, now_unix: i64) -> Result<Value, Refusal> {
    if !consent {
        return Err(Refusal::NoConsent);
    }
    let (clean, _) = redact(text);
    let clean = clean.trim().to_owned();
    if clean.is_empty() {
        return Err(Refusal::Empty);
    }
    let kinds: Vec<&'static str> = personal_data_kinds(&clean)
        .into_iter()
        .filter(|k| *k != "secret")
        .collect();
    if !kinds.is_empty() {
        return Err(Refusal::PersonalData(kinds));
    }
    let id = Sha256::digest(clean.as_bytes())
        .iter()
        .take(6)
        .map(|b| format!("{b:02x}"))
        .collect::<String>();
    Ok(json!({
        "id": format!("FB-{id}"), "created_unix": now_unix, "text": clean,
        "verdict": if verdict == "up" { "up" } else { "down" },
        "consent": true, "source": "user_feedback", "status": "quarantined",
        "may_become": "training only, after an explicit owner import",
    }))
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;

    #[test]
    fn feedback_needs_consent_and_never_stores_personal_data() {
        assert_eq!(
            admit("risposta sbagliata", "down", false, 0).unwrap_err(),
            Refusal::NoConsent
        );
        assert_eq!(admit("   ", "down", true, 0).unwrap_err(), Refusal::Empty);
        assert!(matches!(
            admit("scrivi a mario@example.com", "down", true, 0).unwrap_err(),
            Refusal::PersonalData(_)
        ));
        let e = admit("Ha capito male: password=hunter2 non va", "down", true, 5).unwrap();
        assert!(!e.to_string().contains("hunter2"));
        assert_eq!(e["status"], "quarantined");
        assert_eq!(
            e["id"],
            admit("Ha capito male: password=hunter2 non va", "up", true, 9).unwrap()["id"]
        );
    }
}
