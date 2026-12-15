use std::collections::BTreeMap;
use std::io::Write;
use std::os::unix::fs::{OpenOptionsExt, PermissionsExt};
use std::path::Path;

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

    /// Writes the keyring atomically with mode 0600 (`active` line, then `id hex` lines).
    /// Bootstrap secrets belong in the OS secret store (Keychain/DPAPI); this file store is the
    /// portable fallback (no OS secret store integration exists yet).
    pub fn save(&self, path: &Path) -> Result<(), CryptoError> {
        let mut text = Zeroizing::new(format!("active {}\n", self.active));
        for (id, k) in &self.keys {
            text.push_str(&format!("{id} "));
            for b in k.iter() {
                text.push_str(&format!("{b:02x}"));
            }
            text.push('\n');
        }
        let tmp = path.with_extension("tmp");
        let mut f = std::fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .mode(0o600)
            .open(&tmp)?;
        f.write_all(text.as_bytes())?;
        f.sync_all()?;
        std::fs::rename(&tmp, path)?;
        Ok(())
    }

    /// Loads a keyring, refusing files accessible to group or others.
    pub fn load(path: &Path) -> Result<Self, CryptoError> {
        if std::fs::metadata(path)?.permissions().mode() & 0o077 != 0 {
            return Err(CryptoError::Permissions);
        }
        let text = Zeroizing::new(std::fs::read_to_string(path)?);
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
}
