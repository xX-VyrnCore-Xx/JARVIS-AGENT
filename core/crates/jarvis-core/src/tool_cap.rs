//! Short-lived capability tokens for tool adapters (REQ-TOOL-002).
//!
//! After the Core has authenticated the caller, validated the input, evaluated policy and consumed the
//! bound approval, it mints one token for exactly this run, tool, target and argument set. The adapter
//! refuses to act without a valid token, whatever a model said or asked for: the check lives below the
//! gRPC layer and takes no input from any model. Tokens are keyed with a per-process secret, expire
//! within seconds and can be spent once.

use std::collections::HashMap;
use std::sync::{Mutex, OnceLock};

use hmac::{Hmac, KeyInit, Mac};
use sha2::Sha256;
use uuid::Uuid;

/// Lifetime of a token: long enough to reach the adapter, too short to be kept.
pub const TTL_SECS: i64 = 15;

/// What a token is bound to. A token for one run, tool, target or argument set is useless for another.
#[derive(Debug, Clone, Copy)]
pub struct Binding<'a> {
    /// Calling principal.
    pub principal: &'a str,
    /// Run.
    pub run: Uuid,
    /// Tool name, for example `fs.write`.
    pub tool: &'a str,
    /// Target resource (the workspace-relative path).
    pub target: &'a str,
    /// SHA-256 (hex) of the canonical arguments.
    pub args_sha256: &'a str,
}

/// Why the adapter refused.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Denied {
    /// No token was presented.
    Missing,
    /// Not a token this Core could have issued.
    Malformed,
    /// The signature does not match this Core, run, tool, target or arguments.
    Forged,
    /// Past its short lifetime.
    Expired,
    /// Already spent.
    Replayed,
    /// The Core has no key (no randomness), so nothing can run.
    NoKey,
}

/// Proof that a token was verified. Only [`ToolCaps::verify`] can create it, so an adapter that asks
/// for one cannot be called around the check.
#[derive(Debug)]
pub struct Grant(());

/// Issues and verifies tokens.
#[derive(Default)]
pub struct ToolCaps {
    key: OnceLock<Option<[u8; 32]>>,
    spent: Mutex<HashMap<String, i64>>,
}

impl std::fmt::Debug for ToolCaps {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("ToolCaps(..)")
    }
}

fn mac(key: &[u8; 32], id: &str, exp: i64, b: &Binding<'_>) -> Option<Hmac<Sha256>> {
    let mut m = <Hmac<Sha256> as KeyInit>::new_from_slice(key).ok()?;
    for part in [
        "jarvis.toolcap.v1",
        id,
        &exp.to_string(),
        b.principal,
        &b.run.to_string(),
        b.tool,
        b.target,
        b.args_sha256,
    ] {
        m.update(&u32::try_from(part.len()).unwrap_or(u32::MAX).to_be_bytes());
        m.update(part.as_bytes());
    }
    Some(m)
}

fn hex(bytes: &[u8]) -> String {
    use std::fmt::Write;
    bytes.iter().fold(String::new(), |mut s, b| {
        let _ = write!(s, "{b:02x}");
        s
    })
}

fn unhex(s: &str) -> Option<Vec<u8>> {
    if !s.len().is_multiple_of(2) || !s.is_ascii() {
        return None;
    }
    (0..s.len() / 2)
        .map(|i| u8::from_str_radix(&s[2 * i..2 * i + 2], 16).ok())
        .collect()
}

impl ToolCaps {
    fn key(&self) -> Option<&[u8; 32]> {
        self.key
            .get_or_init(|| {
                let mut k = [0u8; 32];
                getrandom::fill(&mut k).ok().map(|()| k)
            })
            .as_ref()
    }

    /// Mints a token for `b`, valid for [`TTL_SECS`] from `now` (unix seconds).
    #[must_use]
    pub fn issue(&self, b: &Binding<'_>, now: i64) -> Option<String> {
        let key = self.key()?;
        let mut idb = [0u8; 16];
        getrandom::fill(&mut idb).ok()?;
        let id = hex(&idb);
        let exp = now + TTL_SECS;
        let tag = mac(key, &id, exp, b)?.finalize().into_bytes();
        Some(format!("{id}.{exp}.{}", hex(&tag)))
    }

    /// Verifies and spends a token. A missing, altered, expired, spent or misdirected token is refused.
    pub fn verify(&self, token: Option<&str>, b: &Binding<'_>, now: i64) -> Result<Grant, Denied> {
        let token = token.ok_or(Denied::Missing)?;
        let mut parts = token.split('.');
        let (Some(id), Some(exp), Some(tag), None) =
            (parts.next(), parts.next(), parts.next(), parts.next())
        else {
            return Err(Denied::Malformed);
        };
        let exp: i64 = exp.parse().map_err(|_| Denied::Malformed)?;
        let tag = unhex(tag).ok_or(Denied::Malformed)?;
        if id.len() != 32 || unhex(id).is_none() {
            return Err(Denied::Malformed);
        }
        let key = self.key().ok_or(Denied::NoKey)?;
        // Constant-time comparison happens inside `verify_slice`.
        mac(key, id, exp, b)
            .ok_or(Denied::NoKey)?
            .verify_slice(&tag)
            .map_err(|_| Denied::Forged)?;
        if exp <= now {
            return Err(Denied::Expired);
        }
        let mut spent = self
            .spent
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        spent.retain(|_, e| *e > now);
        if spent.insert(id.to_owned(), exp).is_some() {
            return Err(Denied::Replayed);
        }
        Ok(Grant(()))
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
mod tests {
    use super::*;

    fn b<'a>(run: Uuid, target: &'a str, args: &'a str) -> Binding<'a> {
        Binding {
            principal: "owner",
            run,
            tool: "fs.write",
            target,
            args_sha256: args,
        }
    }

    #[test]
    fn a_token_works_once_for_exactly_what_it_was_issued_for() {
        let caps = ToolCaps::default();
        let run = Uuid::new_v4();
        let bind = b(run, "notes/a.txt", "aa");
        let t = caps.issue(&bind, 1000).unwrap();
        assert!(caps.verify(Some(&t), &bind, 1001).is_ok());
        assert_eq!(
            caps.verify(Some(&t), &bind, 1002).unwrap_err(),
            Denied::Replayed
        );
    }

    #[test]
    fn missing_malformed_forged_misdirected_and_expired_tokens_are_refused() {
        let caps = ToolCaps::default();
        let run = Uuid::new_v4();
        let bind = b(run, "notes/a.txt", "aa");
        assert_eq!(caps.verify(None, &bind, 1).unwrap_err(), Denied::Missing);
        for junk in ["", "x", "a.b", "zz.1.00", "a.b.c.d"] {
            assert_eq!(
                caps.verify(Some(junk), &bind, 1).unwrap_err(),
                Denied::Malformed,
                "{junk}"
            );
        }
        let t = caps.issue(&bind, 1000).unwrap();
        // Another run, target, tool, argument set or principal cannot use it (and it stays unspent).
        for other in [
            b(Uuid::new_v4(), "notes/a.txt", "aa"),
            b(run, "notes/other.txt", "aa"),
            b(run, "notes/a.txt", "bb"),
            Binding {
                tool: "fs.read",
                ..bind
            },
            Binding {
                principal: "intruder",
                ..bind
            },
        ] {
            assert_eq!(
                caps.verify(Some(&t), &other, 1001).unwrap_err(),
                Denied::Forged
            );
        }
        // Another Core (another key) cannot mint a valid token.
        let other_core = ToolCaps::default();
        assert_eq!(
            other_core.verify(Some(&t), &bind, 1001).unwrap_err(),
            Denied::Forged
        );
        // A flipped bit in the tag.
        let mut bad = t.clone();
        let last = bad.pop().unwrap();
        bad.push(if last == '0' { '1' } else { '0' });
        assert_eq!(
            caps.verify(Some(&bad), &bind, 1001).unwrap_err(),
            Denied::Forged
        );
        // Extending the expiry invalidates the signature; honest expiry is refused.
        let long = t.replacen(".1015.", ".9999.", 1);
        assert_eq!(
            caps.verify(Some(&long), &bind, 1001).unwrap_err(),
            Denied::Forged
        );
        assert_eq!(
            caps.verify(Some(&t), &bind, 1000 + TTL_SECS).unwrap_err(),
            Denied::Expired
        );
        assert!(
            caps.verify(Some(&t), &bind, 1001).is_ok(),
            "the earlier refusals spent nothing"
        );
    }
}
