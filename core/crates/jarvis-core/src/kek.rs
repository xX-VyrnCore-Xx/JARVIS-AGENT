//! Key-encryption key (KEK) for the keyring file, held in the operating system's secret store (REQ-PRV-001).
//!
//! The keyring file (`--key-file`) can be wrapped under this KEK (`jarvis-core wrap-keys <path>`), so that a copy of the
//! file, or of the data directory it sits beside, reveals no data key. macOS (Keychain) and Windows (DPAPI, user scope,
//! ADR-049) are implemented; on other platforms [`kek`] fails closed and the plaintext 0600 file remains the documented
//! fallback. On Windows the KEK is a random key sealed by DPAPI to the current user and stored in
//! `%LOCALAPPDATA%\Jarvis\kek.dpapi` (or `JARVIS_KEK_FILE`): another Windows user, or a copy of the file on another
//! machine, cannot open it.

use zeroize::Zeroizing;

/// Why no KEK could be provided.
#[derive(Debug, thiserror::Error)]
pub enum KekError {
    /// This platform has no supported secret store.
    #[error(
        "no OS secret store is supported on this platform; keep the keyring file 0600 on an encrypted volume"
    )]
    Unsupported,
    /// The secret store refused or failed.
    #[error("secret store: {0}")]
    Store(String),
}

const SERVICE: &str = "app.jarvis.core";
const ACCOUNT: &str = "keyring-kek";

/// Returns the KEK, creating a random one on first use when `create` is set. Never logged, never written to a file.
pub fn kek(create: bool) -> Result<Zeroizing<[u8; 32]>, KekError> {
    imp::kek(SERVICE, ACCOUNT, create)
}

#[cfg(target_os = "macos")]
mod imp {
    use super::{KekError, Zeroizing};
    use security_framework::passwords::{get_generic_password, set_generic_password};

    const ERR_SEC_ITEM_NOT_FOUND: i32 = -25300;

    pub fn kek(
        service: &str,
        account: &str,
        create: bool,
    ) -> Result<Zeroizing<[u8; 32]>, KekError> {
        match get_generic_password(service, account) {
            Ok(v) => {
                let v = Zeroizing::new(v);
                let mut k = Zeroizing::new([0u8; 32]);
                if v.len() != 32 {
                    return Err(KekError::Store("stored key has the wrong length".into()));
                }
                k.copy_from_slice(&v);
                Ok(k)
            }
            Err(e) if e.code() == ERR_SEC_ITEM_NOT_FOUND && create => {
                let mut k = Zeroizing::new([0u8; 32]);
                getrandom::fill(k.as_mut_slice())
                    .map_err(|_| KekError::Store("random generator unavailable".into()))?;
                set_generic_password(service, account, k.as_slice())
                    .map_err(|e| KekError::Store(e.to_string()))?;
                Ok(k)
            }
            Err(e) => Err(KekError::Store(e.to_string())),
        }
    }
}

#[cfg(windows)]
mod imp {
    use super::{KekError, Zeroizing};
    use std::path::PathBuf;
    use windows_dpapi::{Scope, decrypt_data, encrypt_data};

    /// Binds the blob to this use, so a DPAPI blob of another purpose is never accepted as the KEK.
    const ENTROPY: &[u8] = b"jarvis-core keyring KEK v1";

    fn path() -> Result<PathBuf, KekError> {
        if let Some(p) = std::env::var_os("JARVIS_KEK_FILE") {
            return Ok(PathBuf::from(p));
        }
        let base = std::env::var_os("LOCALAPPDATA")
            .ok_or_else(|| KekError::Store("LOCALAPPDATA is not set".into()))?;
        Ok(PathBuf::from(base).join("Jarvis").join("kek.dpapi"))
    }

    pub fn kek(
        _service: &str,
        _account: &str,
        create: bool,
    ) -> Result<Zeroizing<[u8; 32]>, KekError> {
        let path = path()?;
        match std::fs::read(&path) {
            Ok(blob) => {
                let plain = Zeroizing::new(
                    decrypt_data(&blob, Scope::User, Some(ENTROPY))
                        .map_err(|e| KekError::Store(format!("DPAPI: {e}")))?,
                );
                let mut k = Zeroizing::new([0u8; 32]);
                if plain.len() != 32 {
                    return Err(KekError::Store("stored key has the wrong length".into()));
                }
                k.copy_from_slice(&plain);
                Ok(k)
            }
            Err(e) if e.kind() == std::io::ErrorKind::NotFound && create => {
                let mut k = Zeroizing::new([0u8; 32]);
                getrandom::fill(k.as_mut_slice())
                    .map_err(|_| KekError::Store("random generator unavailable".into()))?;
                let blob = encrypt_data(k.as_slice(), Scope::User, Some(ENTROPY))
                    .map_err(|e| KekError::Store(format!("DPAPI: {e}")))?;
                if let Some(dir) = path.parent() {
                    std::fs::create_dir_all(dir).map_err(|e| KekError::Store(e.to_string()))?;
                }
                std::fs::write(&path, blob).map_err(|e| KekError::Store(e.to_string()))?;
                Ok(k)
            }
            Err(e) => Err(KekError::Store(e.to_string())),
        }
    }
}

#[cfg(not(any(target_os = "macos", windows)))]
mod imp {
    use super::{KekError, Zeroizing};

    pub fn kek(
        _service: &str,
        _account: &str,
        _create: bool,
    ) -> Result<Zeroizing<[u8; 32]>, KekError> {
        Err(KekError::Unsupported)
    }
}

#[cfg(all(test, not(any(target_os = "macos", windows))))]
mod tests {
    #[test]
    fn unsupported_platforms_fail_closed() {
        assert!(matches!(
            super::kek(true),
            Err(super::KekError::Unsupported)
        ));
    }
}
