use std::collections::BTreeMap;
use std::io::Write;
use std::os::unix::fs::{OpenOptionsExt, PermissionsExt};
use std::path::Path;

use chacha20poly1305::aead::{Aead, KeyInit, Payload};
use chacha20poly1305::{XChaCha20Poly1305, XNonce};
use zeroize::Zeroizing;

/// Crypto errors. Authentication failures carry no detail on purpose.
#[derive(Debug, thiserror::Error)]
pub enum CryptoError {
    /// Wrong key, wrong context or tampered data (not distinguished).
    #[error("authentication failed")]
    Authentication,
    /// Malformed envelope or key material.
    #[error("format: {0}")]
    Format(&'static str),
    /// The operating system could not provide randomness.
    #[error("random generator unavailable")]
    Rng,
    /// Key file I/O failure.
    #[error("key file: {0}")]
    Io(#[from] std::io::Error),
    /// The key file is readable by other users.
    #[error("key file permissions must be 0600")]
    Permissions,
}

/// Key-encryption keys by id; exactly one is active for new writes.
#[derive(Clone)]
pub struct Keyring {
    active: u32,
    keys: BTreeMap<u32, Zeroizing<[u8; 32]>>,
}

fn random_key() -> Result<Zeroizing<[u8; 32]>, CryptoError> {
    let mut k = Zeroizing::new([0u8; 32]);
    getrandom::fill(k.as_mut_slice()).map_err(|_| CryptoError::Rng)?;
    Ok(k)
}

impl Keyring {
    /// A new keyring holding one fresh random key.
    pub fn generate(id: u32) -> Result<Self, CryptoError> {
        let mut keys = BTreeMap::new();
        keys.insert(id, random_key()?);
        Ok(Self { active: id, keys })
    }

    /// Adds a fresh key with the next id and makes it active. Old keys stay for decryption.
    pub fn rotate(&mut self) -> Result<u32, CryptoError> {
        let next = self.keys.keys().next_back().map_or(1, |k| k + 1);
        self.keys.insert(next, random_key()?);
        self.active = next;
        Ok(next)
    }

    /// Drops a retired key (after all data was re-wrapped). The active key cannot be dropped.
    pub fn retire(&mut self, id: u32) -> bool {
        id != self.active && self.keys.remove(&id).is_some()
    }

    pub(crate) const fn active_id(&self) -> u32 {
        self.active
    }

    pub(crate) fn key(&self, id: u32) -> Option<&Zeroizing<[u8; 32]>> {
        self.keys.get(&id)
    }

    fn encode(&self) -> Zeroizing<String> {
        let mut text = Zeroizing::new(format!("active {}\n", self.active));
        for (id, k) in &self.keys {
            text.push_str(&format!("{id} "));
            for b in k.iter() {
                text.push_str(&format!("{b:02x}"));
            }
            text.push('\n');
        }
        text
    }

    fn decode(text: &str) -> Result<Self, CryptoError> {
        let mut lines = text.lines();
        let active: u32 = lines
            .next()
            .and_then(|l| l.strip_prefix("active "))
            .and_then(|v| v.parse().ok())
            .ok_or(CryptoError::Format("active line"))?;
        let mut keys = BTreeMap::new();
        for line in lines {
            let (id, hex) = line
                .split_once(' ')
                .ok_or(CryptoError::Format("key line"))?;
            let id: u32 = id.parse().map_err(|_| CryptoError::Format("key id"))?;
            if hex.len() != 64 {
                return Err(CryptoError::Format("key length"));
            }
            let mut k = Zeroizing::new([0u8; 32]);
            for (i, b) in k.iter_mut().enumerate() {
                *b = u8::from_str_radix(&hex[2 * i..2 * i + 2], 16)
                    .map_err(|_| CryptoError::Format("key hex"))?;
            }
            keys.insert(id, k);
        }
        if !keys.contains_key(&active) {
            return Err(CryptoError::Format("active key missing"));
        }
        Ok(Self { active, keys })
    }

    /// Writes the keyring atomically with mode 0600 (`active` line, then `id hex` lines), in clear.
    /// Prefer [`Keyring::save_wrapped`] with a key-encryption key from the OS secret store; this is the portable fallback.
    pub fn save(&self, path: &Path) -> Result<(), CryptoError> {
        write_private(path, self.encode().as_bytes())
    }

    /// Loads a plaintext keyring, refusing files accessible to group or others.
    pub fn load(path: &Path) -> Result<Self, CryptoError> {
        if std::fs::metadata(path)?.permissions().mode() & 0o077 != 0 {
            return Err(CryptoError::Permissions);
        }
        let text = Zeroizing::new(std::fs::read_to_string(path)?);
        Self::decode(&text)
    }

    /// True when `path` holds a keyring wrapped under a key-encryption key (see [`Keyring::save_wrapped`]).
    pub fn is_wrapped(path: &Path) -> Result<bool, CryptoError> {
        let mut head = [0u8; WRAP_MAGIC.len()];
        let mut f = std::fs::File::open(path)?;
        Ok(std::io::Read::read_exact(&mut f, &mut head).is_ok() && head == *WRAP_MAGIC)
    }

    /// Like [`Keyring::save`], but the file holds only ciphertext: the keyring sealed with XChaCha20-Poly1305 under `kek`
    /// (kept in the OS secret store, never next to the data), so a copy of the file alone reveals no data key.
    pub fn save_wrapped(&self, path: &Path, kek: &[u8; 32]) -> Result<(), CryptoError> {
        let plain = self.encode();
        let mut nonce = [0u8; 24];
        getrandom::fill(&mut nonce).map_err(|_| CryptoError::Rng)?;
        let cipher = XChaCha20Poly1305::new_from_slice(kek)
            .map_err(|_| CryptoError::Format("kek length"))?;
        let ct = cipher
            .encrypt(
                &XNonce::try_from(&nonce[..]).map_err(|_| CryptoError::Format("nonce"))?,
                Payload {
                    msg: plain.as_bytes(),
                    aad: WRAP_AAD,
                },
            )
            .map_err(|_| CryptoError::Authentication)?;
        let mut out = Vec::with_capacity(WRAP_MAGIC.len() + nonce.len() + ct.len());
        out.extend_from_slice(WRAP_MAGIC);
        out.extend_from_slice(&nonce);
        out.extend_from_slice(&ct);
        write_private(path, &out)
    }

    /// Loads a keyring written by [`Keyring::save_wrapped`]. A wrong `kek` or a modified file is [`CryptoError::Authentication`].
    pub fn load_wrapped(path: &Path, kek: &[u8; 32]) -> Result<Self, CryptoError> {
        if std::fs::metadata(path)?.permissions().mode() & 0o077 != 0 {
            return Err(CryptoError::Permissions);
        }
        let raw = std::fs::read(path)?;
        let body = raw
            .strip_prefix(WRAP_MAGIC)
            .ok_or(CryptoError::Format("not a wrapped keyring"))?;
        if body.len() < 24 + 16 {
            return Err(CryptoError::Format("wrapped keyring truncated"));
        }
        let (nonce, ct) = body.split_at(24);
        let cipher = XChaCha20Poly1305::new_from_slice(kek)
            .map_err(|_| CryptoError::Format("kek length"))?;
        let plain = Zeroizing::new(
            cipher
                .decrypt(
                    &XNonce::try_from(nonce).map_err(|_| CryptoError::Format("nonce"))?,
                    Payload {
                        msg: ct,
                        aad: WRAP_AAD,
                    },
                )
                .map_err(|_| CryptoError::Authentication)?,
        );
        Self::decode(std::str::from_utf8(&plain).map_err(|_| CryptoError::Format("utf8"))?)
    }
}

const WRAP_MAGIC: &[u8] = b"JKR1";
const WRAP_AAD: &[u8] = b"jarvis-keyring-v1";

/// Atomic write (temp file, fsync, rename) with mode 0600.
fn write_private(path: &Path, bytes: &[u8]) -> Result<(), CryptoError> {
    let tmp = path.with_extension("tmp");
    let mut f = std::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(0o600)
        .open(&tmp)?;
    f.write_all(bytes)?;
    f.sync_all()?;
    std::fs::rename(&tmp, path)?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn save_load_round_trip_and_permission_gate() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("keys");
        let mut ring = Keyring::generate(1).unwrap();
        ring.rotate().unwrap();
        ring.save(&path).unwrap();
        assert_eq!(
            std::fs::metadata(&path).unwrap().permissions().mode() & 0o777,
            0o600
        );
        let back = Keyring::load(&path).unwrap();
        assert_eq!(back.active_id(), 2);
        assert_eq!(
            back.key(1).unwrap().as_slice(),
            ring.key(1).unwrap().as_slice()
        );
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o640)).unwrap();
        assert!(matches!(
            Keyring::load(&path),
            Err(CryptoError::Permissions)
        ));
    }

    #[test]
    fn corrupt_files_are_rejected_and_active_key_cannot_be_retired() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("keys");
        for bad in ["", "active x\n", "active 1\n1 zz\n", "active 2\n1 00\n"] {
            std::fs::write(&path, bad).unwrap();
            std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o600)).unwrap();
            assert!(Keyring::load(&path).is_err(), "accepted {bad:?}");
        }
        let mut ring = Keyring::generate(1).unwrap();
        assert!(!ring.retire(1));
        ring.rotate().unwrap();
        assert!(ring.retire(1));
    }

    #[test]
    fn wrapped_keyring_hides_keys_and_rejects_wrong_kek_and_tampering() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("keys");
        let ring = Keyring::generate(1).unwrap();
        let kek = [7u8; 32];
        ring.save_wrapped(&path, &kek).unwrap();
        assert!(Keyring::is_wrapped(&path).unwrap());
        assert_eq!(
            std::fs::metadata(&path).unwrap().permissions().mode() & 0o777,
            0o600
        );
        // The file alone reveals nothing: no key bytes in clear, and the plaintext loader refuses it.
        let raw = std::fs::read(&path).unwrap();
        assert!(
            !raw.windows(32)
                .any(|w| w == ring.key(1).unwrap().as_slice())
        );
        assert!(Keyring::load(&path).is_err());
        let back = Keyring::load_wrapped(&path, &kek).unwrap();
        assert_eq!(
            back.key(1).unwrap().as_slice(),
            ring.key(1).unwrap().as_slice()
        );
        // Wrong KEK and a flipped ciphertext bit are the same opaque failure.
        assert!(matches!(
            Keyring::load_wrapped(&path, &[8u8; 32]),
            Err(CryptoError::Authentication)
        ));
        let mut bad = raw.clone();
        let last = bad.len() - 1;
        bad[last] ^= 1;
        std::fs::write(&path, &bad).unwrap();
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o600)).unwrap();
        assert!(matches!(
            Keyring::load_wrapped(&path, &kek),
            Err(CryptoError::Authentication)
        ));
        // A plaintext keyring is not "wrapped" and wrapped loading refuses it.
        let plain = dir.path().join("plain");
        ring.save(&plain).unwrap();
        assert!(!Keyring::is_wrapped(&plain).unwrap());
        assert!(Keyring::load_wrapped(&plain, &kek).is_err());
    }
}
