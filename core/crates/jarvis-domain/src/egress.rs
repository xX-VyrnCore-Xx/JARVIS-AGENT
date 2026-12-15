//! Outbound data classification and secret screening (REQ-PRV-003, REQ-CTX-003): pure functions.
//!
//! Uncertain means deny: a payload without an explicit label is never sent, a label cannot exceed
//! what the destination is registered for, and secret-looking content is redacted before anything
//! leaves (and the payload is refused if redaction cannot remove it).

/// Sensitivity of a payload, lowest to highest.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum DataClass {
    /// May be published.
    Public,
    /// Private but low-impact (task titles, generic prompts).
    Internal,
    /// Personal or confidential content.
    Sensitive,
    /// Credentials and key material: never leaves the machine.
    Secret,
}

impl DataClass {
    /// Stable lowercase name.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Public => "public",
            Self::Internal => "internal",
            Self::Sensitive => "sensitive",
            Self::Secret => "secret",
        }
    }

    /// Parses a stable name.
    #[must_use]
    pub fn parse(s: &str) -> Option<Self> {
        Some(match s {
            "public" => Self::Public,
            "internal" => Self::Internal,
            "sensitive" => Self::Sensitive,
            "secret" => Self::Secret,
            _ => return None,
        })
    }
}

/// Why a transfer was refused. Stable codes for audit and clients.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DenyReason {
    /// The Core is not READY/online, or network isolation is on.
    EgressBlocked,
    /// Destination is not in the connector registry.
    UnknownDestination,
    /// Connector exists but the owner has not enabled it.
    ConnectorDisabled,
    /// The payload carries no classification.
    Unclassified,
    /// The label exceeds what the connector is registered for.
    ClassNotAllowed,
    /// The stated purpose is not registered for the connector.
    PurposeNotAllowed,
    /// Secret material remains after redaction.
    SecretDetected,
    /// The destination answered with a redirect; it is never followed.
    RedirectBlocked,
    /// A non-loopback destination requires TLS and none is available.
    TlsRequired,
}

impl DenyReason {
    /// Stable code.
    #[must_use]
    pub const fn code(self) -> &'static str {
        match self {
            Self::EgressBlocked => "egress.blocked",
            Self::UnknownDestination => "egress.unknown_destination",
            Self::ConnectorDisabled => "egress.connector_disabled",
            Self::Unclassified => "egress.unclassified",
            Self::ClassNotAllowed => "egress.class_not_allowed",
            Self::PurposeNotAllowed => "egress.purpose_not_allowed",
            Self::SecretDetected => "egress.secret_detected",
            Self::RedirectBlocked => "egress.redirect_blocked",
            Self::TlsRequired => "egress.tls_required",
        }
    }
}

const PREFIXES: [&str; 6] = ["nvapi-", "sk-ant-", "sk-", "ghp_", "xoxb-", "akia"];

fn secret_word(w: &str) -> bool {
    let l = w.to_ascii_lowercase();
    let long_enough = w.len() >= 16;
    (long_enough && PREFIXES.iter().any(|p| l.starts_with(p)))
        || (w.len() >= 40
            && w.chars()
                .all(|c| c.is_ascii_alphanumeric() || "+/=_-".contains(c)))
}

fn assignment_value(line: &str) -> Option<(usize, usize)> {
    let l = line.to_ascii_lowercase();
    for key in [
        "password",
        "passwd",
        "secret",
        "api_key",
        "apikey",
        "token",
        "authorization",
    ] {
        let mut from = 0;
        while let Some(p) = l[from..].find(key) {
            let after = from + p + key.len();
            let rest = &line[after..];
            let skip = rest.len() - rest.trim_start_matches([' ', '"', '\'', ':', '=']).len();
            if skip > 0 && rest[..skip].contains([':', '=']) {
                let val = &rest[skip..];
                let n = val.find([' ', '"', '\'', ',', ';']).unwrap_or(val.len());
                if n >= 6 && !val.starts_with("[REDACTED]") {
                    return Some((after + skip, after + skip + n));
                }
            }
            from = after;
        }
    }
    None
}

/// Names of the secret kinds found in `text`.
#[must_use]
pub fn scan_secrets(text: &str) -> Vec<&'static str> {
    let mut found = Vec::new();
    if text.contains("-----BEGIN") && text.contains("PRIVATE KEY-----") {
        found.push("private_key");
    }
    if text
        .split(|c: char| c.is_whitespace() || "\"',;()[]{}".contains(c))
        .any(secret_word)
    {
        found.push("token");
    }
    if text.lines().any(|l| assignment_value(l).is_some()) {
        found.push("assignment");
    }
    found
}

/// Replaces secret-looking content with `[REDACTED]`; returns the text and how many spans changed.
#[must_use]
pub fn redact(text: &str) -> (String, usize) {
    let mut n = 0;
    let mut body = String::new();
    let mut in_pem = false;
    for line in text.split_inclusive('\n') {
        if line.contains("-----BEGIN") && line.contains("PRIVATE KEY-----") {
            in_pem = true;
            n += 1;
            body.push_str("[REDACTED]\n");
            if line.contains("-----END") {
                in_pem = false;
            }
            continue;
        }
        if in_pem {
            if line.contains("-----END") {
                in_pem = false;
            }
            continue;
        }
        let mut cur = line.to_owned();
        while let Some((a, b)) = assignment_value(&cur) {
            cur.replace_range(a..b, "[REDACTED]");
            n += 1;
        }
        let mut out = String::new();
        let mut word = String::new();
        let flush = |word: &mut String, out: &mut String, n: &mut usize| {
            if secret_word(word) {
                out.push_str("[REDACTED]");
                *n += 1;
            } else {
                out.push_str(word);
            }
            word.clear();
        };
        for c in cur.chars() {
            if c.is_whitespace() || "\"',;()[]{}".contains(c) {
                flush(&mut word, &mut out, &mut n);
                out.push(c);
            } else {
                word.push(c);
            }
        }
        flush(&mut word, &mut out, &mut n);
        body.push_str(&out);
    }
    (body, n)
}

/// What the registry says about a destination.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ConnectorPolicy {
    /// Owner enabled it after seeing the retention notice.
    pub enabled: bool,
    /// Highest class the destination may receive.
    pub max_class: DataClass,
    /// Registered purposes.
    pub purposes: Vec<String>,
}

/// Verdict of [`decide`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Verdict {
    /// Send this (possibly redacted) payload.
    Allow {
        /// The text to transmit.
        payload: String,
        /// Spans redacted.
        redactions: usize,
    },
    /// Do not send.
    Deny(DenyReason),
}

/// Decides one transfer. `policy = None` means the destination is not in the registry.
#[must_use]
pub fn decide(
    egress_open: bool,
    policy: Option<&ConnectorPolicy>,
    label: Option<DataClass>,
    purpose: &str,
    payload: &str,
) -> Verdict {
    if !egress_open {
        return Verdict::Deny(DenyReason::EgressBlocked);
    }
    let Some(p) = policy else {
        return Verdict::Deny(DenyReason::UnknownDestination);
    };
    if !p.enabled {
        return Verdict::Deny(DenyReason::ConnectorDisabled);
    }
    let Some(label) = label else {
        return Verdict::Deny(DenyReason::Unclassified);
    };
    if label > p.max_class || label == DataClass::Secret {
        return Verdict::Deny(DenyReason::ClassNotAllowed);
    }
    if !p.purposes.iter().any(|x| x == purpose) {
        return Verdict::Deny(DenyReason::PurposeNotAllowed);
    }
    let (clean, redactions) = redact(payload);
    if !scan_secrets(&clean).is_empty() {
        return Verdict::Deny(DenyReason::SecretDetected);
    }
    Verdict::Allow {
        payload: clean,
        redactions,
    }
}

#[cfg(test)]
#[allow(clippy::panic)]
mod tests {
    use super::*;

    fn pol(enabled: bool, max: DataClass) -> ConnectorPolicy {
        ConnectorPolicy {
            enabled,
            max_class: max,
            purposes: vec!["inference".into()],
        }
    }

    #[test]
    fn deny_by_default_in_every_uncertain_case() {
        let ok = pol(true, DataClass::Internal);
        let d = |e, p: Option<&ConnectorPolicy>, l, pu| decide(e, p, l, pu, "hello");
        assert_eq!(
            d(false, Some(&ok), Some(DataClass::Public), "inference"),
            Verdict::Deny(DenyReason::EgressBlocked)
        );
        assert_eq!(
            d(true, None, Some(DataClass::Public), "inference"),
            Verdict::Deny(DenyReason::UnknownDestination)
        );
        assert_eq!(
            d(
                true,
                Some(&pol(false, DataClass::Internal)),
                Some(DataClass::Public),
                "inference"
            ),
            Verdict::Deny(DenyReason::ConnectorDisabled)
        );
        assert_eq!(
            d(true, Some(&ok), None, "inference"),
            Verdict::Deny(DenyReason::Unclassified)
        );
        assert_eq!(
            d(true, Some(&ok), Some(DataClass::Sensitive), "inference"),
            Verdict::Deny(DenyReason::ClassNotAllowed)
        );
        assert_eq!(
            d(
                true,
                Some(&pol(true, DataClass::Secret)),
                Some(DataClass::Secret),
                "inference"
            ),
            Verdict::Deny(DenyReason::ClassNotAllowed)
        );
        assert_eq!(
            d(true, Some(&ok), Some(DataClass::Public), "analytics"),
            Verdict::Deny(DenyReason::PurposeNotAllowed)
        );
        assert!(matches!(
            d(true, Some(&ok), Some(DataClass::Internal), "inference"),
            Verdict::Allow { redactions: 0, .. }
        ));
    }

    #[test]
    fn secrets_are_redacted_before_anything_leaves() {
        let ok = pol(true, DataClass::Internal);
        let text = "use key nvapi-AbCdEfGhIjKlMnOpQrStUv and password=hunter2hunter2 now\n-----BEGIN PRIVATE KEY-----\nMIIabc\n-----END PRIVATE KEY-----\nbye";
        let Verdict::Allow {
            payload,
            redactions,
        } = decide(
            true,
            Some(&ok),
            Some(DataClass::Internal),
            "inference",
            text,
        )
        else {
            panic!("expected allow");
        };
        assert!(redactions >= 3, "{redactions}");
        for leak in ["nvapi-AbCd", "hunter2", "MIIabc", "PRIVATE KEY"] {
            assert!(!payload.contains(leak), "leaked {leak}: {payload}");
        }
        assert!(payload.contains("bye") && payload.contains("[REDACTED]"));
        assert!(scan_secrets(&payload).is_empty());
    }

    #[test]
    fn ordinary_text_is_not_mangled() {
        let t = "Summarize the meeting notes about the Q3 roadmap, token budget is a concept here.";
        assert_eq!(redact(t), (t.to_owned(), 0));
        assert!(scan_secrets(t).is_empty());
    }
}
