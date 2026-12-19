//! Owner-only file permissions, one implementation per platform (ADR-049).
//!
//! On Unix the owner-only rule is enforced with file modes (0600 files, 0700 directories) and verified on load.
//! On Windows a file created under the user's profile (`%LocalAppData%`) inherits an ACL that grants access only to
//! that user, SYSTEM and Administrators; mode bits do not exist, so [`is_exposed`] cannot inspect them and reports
//! `false`. That is a weaker, documented guarantee: the Core on Windows must keep its data directory inside the
//! user profile (residual risk recorded in THREAT_MODEL_DELTAS slice 59).

use std::fs::OpenOptions;
use std::io;
use std::path::Path;

/// Makes `options` create files readable and writable by the owner only (0600 on Unix; inherited profile ACL on Windows).
pub fn owner_only(options: &mut OpenOptions) -> &mut OpenOptions {
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600);
    }
    options
}

/// Restricts an existing directory to the owner (0700 on Unix; no-op on Windows, see the module note).
pub fn restrict_dir(path: &Path) -> io::Result<()> {
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o700))?;
    }
    #[cfg(not(unix))]
    let _ = path;
    Ok(())
}

/// Restricts an existing file to the owner (0600 on Unix; no-op on Windows).
pub fn restrict_file(path: &Path) -> io::Result<()> {
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o600))?;
    }
    #[cfg(not(unix))]
    let _ = path;
    Ok(())
}

/// True when `path` is accessible to group or others (any of 0o077 on Unix). Always `false` on Windows.
pub fn is_exposed(path: &Path) -> io::Result<bool> {
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        Ok(std::fs::metadata(path)?.permissions().mode() & 0o077 != 0)
    }
    #[cfg(not(unix))]
    {
        std::fs::metadata(path).map(|_| false)
    }
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;

    #[test]
    fn exposure_follows_the_mode_bits() {
        let dir = tempfile::tempdir().unwrap();
        let p = dir.path().join("f");
        let mut o = OpenOptions::new();
        o.write(true).create_new(true);
        owner_only(&mut o).open(&p).unwrap();
        assert!(!is_exposed(&p).unwrap());
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(&p, std::fs::Permissions::from_mode(0o640)).unwrap();
        assert!(is_exposed(&p).unwrap());
        restrict_file(&p).unwrap();
        assert!(!is_exposed(&p).unwrap());
    }
}
