//! Authenticated encryption for data at rest (REQ-PRV-001).
//!
//! No custom primitives: XChaCha20-Poly1305 (RustCrypto) with random 192-bit nonces, HKDF-SHA256 for
//! per-purpose key separation, and a versioned envelope that names the key used, so keys can be
//! rotated and old ciphertext stays readable until it is re-wrapped.
//!
//! Envelope: `version(1) || key_id(4, BE) || nonce(24) || ciphertext || tag(16)`. The header, the
//! purpose label and caller-supplied context are authenticated as associated data, so a ciphertext
//! cannot be moved to another row, purpose or key id without failing authentication.

#![cfg_attr(test, allow(clippy::unwrap_used, clippy::expect_used, clippy::panic))]

pub mod fsperm;
mod keyring;
mod stream;

pub use keyring::{CryptoError, Keyring};
pub use stream::{CHUNK, open_stream, seal_stream};

use chacha20poly1305::aead::{Aead, KeyInit, Payload};
use chacha20poly1305::{XChaCha20Poly1305, XNonce};
use hkdf::Hkdf;
use sha2::Sha256;
use zeroize::Zeroizing;

const VERSION: u8 = 1;
const NONCE_LEN: usize = 24;
const HEADER_LEN: usize = 1 + 4;
const TAG_LEN: usize = 16;

/// Encrypts and decrypts under a [`Keyring`].
pub struct Cipher {
    ring: Keyring,
}

impl Cipher {
    /// Wraps a keyring.
    #[must_use]
    pub const fn new(ring: Keyring) -> Self {
        Self { ring }
    }

    /// Id of the key new ciphertext is written under.
    #[must_use]
    pub const fn active_key_id(&self) -> u32 {
        self.ring.active_id()
    }

    fn dek(&self, key_id: u32, purpose: &str) -> Result<Zeroizing<[u8; 32]>, CryptoError> {
        let kek = self.ring.key(key_id).ok_or(CryptoError::Authentication)?;
        let hk = Hkdf::<Sha256>::new(None, kek.as_slice());
        let mut okm = Zeroizing::new([0u8; 32]);
        let mut info = Vec::with_capacity(16 + purpose.len());
        info.extend_from_slice(b"jarvis.dek.v1|");
        info.extend_from_slice(purpose.as_bytes());
        hk.expand(&info, okm.as_mut_slice())
            .map_err(|_| CryptoError::Format("key derivation"))?;
        Ok(okm)
    }

    fn aad(header: &[u8], purpose: &str, context: &[u8]) -> Vec<u8> {
        let mut a = Vec::with_capacity(header.len() + purpose.len() + context.len() + 8);
        a.extend_from_slice(header);
        a.extend_from_slice(
            &u32::try_from(purpose.len())
                .unwrap_or(u32::MAX)
                .to_be_bytes(),
        );
        a.extend_from_slice(purpose.as_bytes());
        a.extend_from_slice(context);
        a
    }

    /// Encrypts `plaintext` under the active key. `purpose` selects an independent derived key;
    /// `context` (e.g. row identifiers) is authenticated but not stored.
    pub fn seal(
        &self,
        purpose: &str,
        context: &[u8],
        plaintext: &[u8],
    ) -> Result<Vec<u8>, CryptoError> {
        let key_id = self.ring.active_id();
        let dek = self.dek(key_id, purpose)?;
        let cipher = XChaCha20Poly1305::new_from_slice(dek.as_slice())
            .map_err(|_| CryptoError::Format("key length"))?;
        let mut nonce = [0u8; NONCE_LEN];
        getrandom::fill(&mut nonce).map_err(|_| CryptoError::Rng)?;
        let mut out = Vec::with_capacity(HEADER_LEN + NONCE_LEN + plaintext.len() + TAG_LEN);
        out.push(VERSION);
        out.extend_from_slice(&key_id.to_be_bytes());
        let aad = Self::aad(&out[..HEADER_LEN], purpose, context);
        let ct = cipher
            .encrypt(
                &XNonce::try_from(&nonce[..]).map_err(|_| CryptoError::Format("nonce"))?,
                Payload {
                    msg: plaintext,
                    aad: &aad,
                },
            )
            .map_err(|_| CryptoError::Authentication)?;
        out.extend_from_slice(&nonce);
        out.extend_from_slice(&ct);
        Ok(out)
    }

    /// Decrypts an envelope. Tampering, a wrong key, a wrong purpose and a wrong context are
    /// indistinguishable ([`CryptoError::Authentication`]).
    pub fn open(
        &self,
        purpose: &str,
        context: &[u8],
        envelope: &[u8],
    ) -> Result<Zeroizing<Vec<u8>>, CryptoError> {
        if envelope.len() < HEADER_LEN + NONCE_LEN + TAG_LEN {
            return Err(CryptoError::Format("envelope too short"));
        }
        if envelope[0] != VERSION {
            return Err(CryptoError::Format("unsupported envelope version"));
        }
        let key_id = u32::from_be_bytes([envelope[1], envelope[2], envelope[3], envelope[4]]);
        let dek = self.dek(key_id, purpose)?;
        let cipher = XChaCha20Poly1305::new_from_slice(dek.as_slice())
            .map_err(|_| CryptoError::Format("key length"))?;
        let nonce = &envelope[HEADER_LEN..HEADER_LEN + NONCE_LEN];
        let aad = Self::aad(&envelope[..HEADER_LEN], purpose, context);
        let pt = cipher
            .decrypt(
                &XNonce::try_from(nonce).map_err(|_| CryptoError::Format("nonce"))?,
                Payload {
                    msg: &envelope[HEADER_LEN + NONCE_LEN..],
                    aad: &aad,
                },
            )
            .map_err(|_| CryptoError::Authentication)?;
        Ok(Zeroizing::new(pt))
    }

    /// True when the envelope was written under a key other than the active one.
    #[must_use]
    pub fn needs_rewrap(&self, envelope: &[u8]) -> bool {
        envelope.len() >= HEADER_LEN
            && u32::from_be_bytes([envelope[1], envelope[2], envelope[3], envelope[4]])
                != self.ring.active_id()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn cipher() -> Cipher {
        Cipher::new(Keyring::generate(1).unwrap())
    }

    #[test]
    fn round_trip_and_nonce_uniqueness() {
        let c = cipher();
        let a = c.seal("p", b"ctx", b"hello").unwrap();
        let b = c.seal("p", b"ctx", b"hello").unwrap();
        assert_ne!(a, b, "nonces must differ");
        assert_eq!(c.open("p", b"ctx", &a).unwrap().as_slice(), b"hello");
        assert!(!a.windows(5).any(|w| w == b"hello"));
        assert_eq!(a[0], 1);
    }

    #[test]
    fn every_single_byte_flip_fails_authentication() {
        let c = cipher();
        let env = c.seal("p", b"ctx", b"sensitive payload").unwrap();
        for i in 0..env.len() {
            let mut t = env.clone();
            t[i] ^= 0x01;
            assert!(
                c.open("p", b"ctx", &t).is_err(),
                "flip at byte {i} was accepted"
            );
        }
        // Truncation and extension.
        assert!(c.open("p", b"ctx", &env[..env.len() - 1]).is_err());
        let mut longer = env.clone();
        longer.push(0);
        assert!(c.open("p", b"ctx", &longer).is_err());
        assert!(c.open("p", b"ctx", &[]).is_err());
    }

    #[test]
    fn wrong_key_purpose_or_context_fail_identically() {
        let c = cipher();
        let env = c.seal("p", b"ctx", b"x").unwrap();
        let other = Cipher::new(Keyring::generate(1).unwrap());
        let errs = [
            other.open("p", b"ctx", &env).unwrap_err().to_string(),
            c.open("other-purpose", b"ctx", &env)
                .unwrap_err()
                .to_string(),
            c.open("p", b"other-ctx", &env).unwrap_err().to_string(),
        ];
        assert!(
            errs.iter().all(|e| e == &errs[0]),
            "errors must not form an oracle"
        );
    }

    #[test]
    fn rotation_keeps_old_data_readable_until_rewrapped() {
        let mut ring = Keyring::generate(1).unwrap();
        let old = Cipher::new(ring.clone()).seal("p", b"c", b"data").unwrap();
        let new_id = ring.rotate().unwrap();
        assert_eq!(new_id, 2);
        let c = Cipher::new(ring);
        assert_eq!(c.active_key_id(), 2);
        assert!(c.needs_rewrap(&old));
        let pt = c.open("p", b"c", &old).unwrap();
        let rewrapped = c.seal("p", b"c", &pt).unwrap();
        assert!(!c.needs_rewrap(&rewrapped));
        assert_eq!(c.open("p", b"c", &rewrapped).unwrap().as_slice(), b"data");
    }

    #[test]
    fn purposes_use_independent_keys() {
        let c = cipher();
        assert_ne!(
            c.dek(1, "a").unwrap().as_slice(),
            c.dek(1, "b").unwrap().as_slice()
        );
    }
}
