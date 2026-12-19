//! Mail drafts (ADR-040): what a draft may contain and how it becomes the message Gmail stores.
//!
//! Pure and deterministic. Headers are built only from values that were validated here, so no field can smuggle another
//! header (`Bcc:`, a second `To:`) into the message: one plain address, a one-line subject, a text body.

use crate::oauth::b64url;

/// A single plain address (`name@host.tld`): no display name, no list, no angle brackets, no control characters.
#[must_use]
pub fn valid_address(a: &str) -> bool {
    let a = a.trim();
    if a.is_empty() || a.len() > 254 || a != a.trim_matches(|c: char| c.is_whitespace()) {
        return false;
    }
    let Some((local, host)) = a.split_once('@') else {
        return false;
    };
    let ok = |c: char| c.is_ascii_alphanumeric() || "._%+-".contains(c);
    !local.is_empty()
        && local.len() <= 64
        && local.chars().all(ok)
        && host.contains('.')
        && !host.starts_with('.')
        && !host.ends_with('.')
        && !host.contains("..")
        && host
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '.' || c == '-')
}

/// Standard base64 (with padding), as RFC 2047 encoded words need.
fn b64_std(bytes: &[u8]) -> String {
    let mut s = b64url(bytes).replace('-', "+").replace('_', "/");
    while !s.len().is_multiple_of(4) {
        s.push('=');
    }
    s
}

/// A subject as a header value: ASCII stays as it is, anything else becomes one RFC 2047 encoded word.
#[must_use]
pub fn encode_subject(subject: &str) -> String {
    if subject.is_ascii() {
        subject.to_owned()
    } else {
        format!("=?UTF-8?B?{}?=", b64_std(subject.as_bytes()))
    }
}

/// The message to store as a draft, base64url-encoded as the Gmail API wants it. `None` when a field is not acceptable
/// (bad address, empty or multi-line subject, empty body).
#[must_use]
pub fn draft_raw(to: &str, subject: &str, body: &str) -> Option<String> {
    build_raw(to, subject, body, None)
}

/// A message id as it appears in `Message-ID:` (`<...>`): one token, no control characters, at most 200 bytes.
#[must_use]
pub fn valid_message_id(id: &str) -> bool {
    id.len() <= 200
        && id.len() > 2
        && id.starts_with('<')
        && id.ends_with('>')
        && id.bytes().all(|b| b.is_ascii_graphic())
}

/// The subject of a reply: `Re: ` is added once.
#[must_use]
pub fn reply_subject(original: &str) -> String {
    let t = original.trim();
    if t.len() >= 3 && t[..3].eq_ignore_ascii_case("re:") {
        t.to_owned()
    } else {
        format!("Re: {t}")
    }
}

/// The subject without a leading `Re:`/`R:`, for matching.
#[must_use]
pub fn base_subject(s: &str) -> String {
    let mut t = s.trim();
    while let Some(rest) = t
        .strip_prefix("Re:")
        .or_else(|| t.strip_prefix("RE:"))
        .or_else(|| t.strip_prefix("re:"))
        .or_else(|| t.strip_prefix("R:"))
    {
        t = rest.trim_start();
    }
    t.to_owned()
}

/// A subject acceptable for finding a conversation: one line, no quotes, at most 200 characters.
#[must_use]
pub fn valid_search_subject(s: &str) -> bool {
    let t = s.trim();
    !t.is_empty()
        && t.chars().count() <= 200
        && !t.chars().any(|c| c.is_control() || c == '"' || c == '\\')
}

/// The first plain address in a `From:` value (`Name <a@b.it>` or `a@b.it`).
#[must_use]
pub fn sender_address(from: &str) -> Option<String> {
    let inner = match (from.rfind('<'), from.rfind('>')) {
        (Some(a), Some(b)) if a < b => &from[a + 1..b],
        _ => from,
    };
    valid_address(inner).then(|| inner.trim().to_owned())
}

/// A reply draft: like [`draft_raw`] plus the headers that keep it in the conversation. `None` when a field is not acceptable.
#[must_use]
pub fn reply_raw(to: &str, subject: &str, body: &str, message_id: &str) -> Option<String> {
    valid_message_id(message_id)
        .then(|| build_raw(to, subject, body, Some(message_id)))
        .flatten()
}

fn build_raw(to: &str, subject: &str, body: &str, reply_to: Option<&str>) -> Option<String> {
    if !valid_address(to)
        || subject.trim().is_empty()
        || subject.contains(['\r', '\n'])
        || body.trim().is_empty()
    {
        return None;
    }
    let body = body
        .replace("\r\n", "\n")
        .replace('\r', "\n")
        .replace('\n', "\r\n");
    let threading = reply_to.map_or_else(String::new, |id| {
        format!("In-Reply-To: {id}\r\nReferences: {id}\r\n")
    });
    let msg = format!(
        "To: {}\r\nSubject: {}\r\n{threading}MIME-Version: 1.0\r\nContent-Type: text/plain; charset=UTF-8\r\nContent-Transfer-Encoding: 8bit\r\n\r\n{body}\r\n",
        to.trim(),
        encode_subject(subject.trim())
    );
    Some(b64url(msg.as_bytes()))
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::chunks_exact_to_as_chunks)]
mod tests {
    use super::*;

    #[test]
    fn replies_keep_the_thread_and_cannot_smuggle_headers() {
        assert_eq!(reply_subject("Cena"), "Re: Cena");
        assert_eq!(reply_subject("RE: Cena"), "RE: Cena");
        assert_eq!(base_subject("Re: R: Cena"), "Cena");
        assert_eq!(
            sender_address("Anna Rossi <anna@example.it>").as_deref(),
            Some("anna@example.it")
        );
        assert_eq!(
            sender_address("anna@example.it").as_deref(),
            Some("anna@example.it")
        );
        assert!(sender_address("Anna <a@b.it\r\nBcc: x@y.it>").is_none());
        assert!(
            valid_message_id("<abc@mail.example>")
                && !valid_message_id("<a b>")
                && !valid_message_id("abc")
        );
        assert!(reply_raw("a@b.it", "Re: x", "testo", "<id@x>\r\nBcc: y@z.it").is_none());
        assert!(reply_raw("a@b.it", "Re: x", "testo", "<id@x>").is_some());
        assert!(
            valid_search_subject("Cena di sabato")
                && !valid_search_subject("a\"b")
                && !valid_search_subject("")
        );
    }

    #[test]
    fn only_one_plain_address_is_accepted() {
        assert!(valid_address("mario.rossi+x@example.it"));
        for bad in [
            "",
            "a@b",
            "a@b.c, d@e.f",
            "Mario <a@b.it>",
            "a@b.it\r\nBcc: x@y.it",
            "a b@c.it",
            "@c.it",
            "a@.it",
            "a@b..it",
            "a@b.it;c@d.it",
        ] {
            assert!(!valid_address(bad), "{bad:?}");
        }
    }

    #[test]
    fn the_subject_cannot_add_a_header_and_non_ascii_is_encoded() {
        assert!(draft_raw("a@b.it", "ciao\r\nBcc: x@y.it", "testo").is_none());
        assert!(draft_raw("a@b.it", "ciao", "  ").is_none());
        assert_eq!(encode_subject("Riunione"), "Riunione");
        assert_eq!(encode_subject("Caffè"), "=?UTF-8?B?Q2FmZsOo?=");
    }

    #[test]
    fn the_draft_has_exactly_the_validated_headers() {
        let raw = draft_raw("a@b.it", "Ciao", "riga 1\nriga 2").unwrap();
        assert!(!raw.contains(['=', '+', '/']), "base64url without padding");
        // Decode with the inverse of the alphabet used by `b64url`.
        let alphabet = "ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789-_";
        let mut bits = String::new();
        for c in raw.chars() {
            bits.push_str(&format!("{:06b}", alphabet.find(c).unwrap()));
        }
        let bytes: Vec<u8> = bits
            .as_bytes()
            .chunks_exact(8)
            .map(|b| u8::from_str_radix(std::str::from_utf8(b).unwrap(), 2).unwrap())
            .collect();
        let text = String::from_utf8(bytes).unwrap();
        assert!(text.starts_with("To: a@b.it\r\nSubject: Ciao\r\nMIME-Version: 1.0\r\n"));
        assert!(text.ends_with("\r\n\r\nriga 1\r\nriga 2\r\n"));
        assert_eq!(
            text.matches("\r\nTo:").count() + text.matches("Bcc").count(),
            0
        );
    }
}
