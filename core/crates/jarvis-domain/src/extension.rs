//! Extension manifest rules (REQ-EXT-001, REQ-EXT-005): validation, semantic versions, dependency
//! compatibility and cycle detection. Pure functions; installation state lives in `jarvis-store`.

use std::collections::{HashMap, HashSet};

use crate::tool::sha256_hex;

/// The extension API this Core implements.
pub const PLATFORM_API: u32 = 1;

/// A `major.minor.patch` version.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub struct Semver(pub u32, pub u32, pub u32);

impl Semver {
    /// Parses `1.2.3`; anything else is refused.
    #[must_use]
    pub fn parse(s: &str) -> Option<Self> {
        let parts: Vec<&str> = s.split('.').collect();
        if parts.len() != 3
            || parts.iter().any(|p| {
                p.is_empty()
                    || (p.len() > 1 && p.starts_with('0'))
                    || !p.bytes().all(|b| b.is_ascii_digit())
            })
        {
            return None;
        }
        Some(Self(
            parts[0].parse().ok()?,
            parts[1].parse().ok()?,
            parts[2].parse().ok()?,
        ))
    }
}

/// Resource limits an extension asks for.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Limits {
    /// Memory ceiling, MiB.
    pub memory_mb: u32,
    /// CPU time per call, ms.
    pub cpu_ms: u32,
    /// Needs network access.
    pub network: bool,
}

/// An extension manifest.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Manifest {
    /// Id, e.g. `notes-tidy`.
    pub id: String,
    /// Version.
    pub version: String,
    /// Lowest platform API it supports.
    pub api_min: u32,
    /// Highest platform API it supports.
    pub api_max: u32,
    /// sha-256 of the artifact.
    pub artifact_hash: String,
    /// `(extension id, minimum version)`.
    pub deps: Vec<(String, String)>,
    /// Requested permissions.
    pub permissions: Vec<String>,
    /// Limits.
    pub limits: Limits,
    /// Entry point inside the artifact.
    pub entrypoint: String,
    /// Declares that data it writes stays readable by the previous version.
    pub rollback_safe: bool,
}

/// Why a manifest is refused.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ManifestError {
    /// Bad id.
    BadId,
    /// Bad version.
    BadVersion,
    /// API range empty or does not include this platform.
    Incompatible,
    /// Bad hash.
    BadHash,
    /// Bad permission name.
    BadPermission,
    /// Limits out of bounds.
    BadLimits,
    /// Entry point escapes the artifact.
    BadEntrypoint,
    /// Bad or self dependency.
    BadDependency,
    /// The artifact bytes do not match the declared hash.
    Tampered,
}

fn id_ok(s: &str) -> bool {
    (3..=40).contains(&s.len())
        && s.starts_with(|c: char| c.is_ascii_lowercase())
        && s.chars()
            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-')
}

impl Manifest {
    /// Validates the manifest on its own.
    pub fn validate(&self) -> Result<(), ManifestError> {
        if !id_ok(&self.id) {
            return Err(ManifestError::BadId);
        }
        if Semver::parse(&self.version).is_none() {
            return Err(ManifestError::BadVersion);
        }
        if self.api_min > self.api_max || !(self.api_min..=self.api_max).contains(&PLATFORM_API) {
            return Err(ManifestError::Incompatible);
        }
        if self.artifact_hash.len() != 64
            || !self
                .artifact_hash
                .bytes()
                .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
        {
            return Err(ManifestError::BadHash);
        }
        let mut seen = HashSet::new();
        for p in &self.permissions {
            let ok = (3..=48).contains(&p.len())
                && p.starts_with(|c: char| c.is_ascii_lowercase())
                && p.chars()
                    .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '.' || c == '_');
            if !ok || !seen.insert(p) {
                return Err(ManifestError::BadPermission);
            }
        }
        if !(1..=1024).contains(&self.limits.memory_mb)
            || !(1..=600_000).contains(&self.limits.cpu_ms)
        {
            return Err(ManifestError::BadLimits);
        }
        if self.entrypoint.is_empty()
            || self.entrypoint.starts_with('/')
            || self
                .entrypoint
                .split('/')
                .any(|s| s == ".." || s.is_empty())
        {
            return Err(ManifestError::BadEntrypoint);
        }
        let mut deps = HashSet::new();
        for (d, v) in &self.deps {
            if !id_ok(d) || *d == self.id || Semver::parse(v).is_none() || !deps.insert(d) {
                return Err(ManifestError::BadDependency);
            }
        }
        Ok(())
    }

    /// Checks the artifact bytes against the declared hash.
    pub fn verify_artifact(&self, bytes: &[u8]) -> Result<(), ManifestError> {
        if sha256_hex(bytes) == self.artifact_hash {
            Ok(())
        } else {
            Err(ManifestError::Tampered)
        }
    }
}

/// Whether adding `id` with dependencies `deps` to the graph `edges` (`extension → its dependencies`)
/// creates a cycle.
#[must_use]
pub fn creates_cycle(id: &str, deps: &[String], edges: &HashMap<String, Vec<String>>) -> bool {
    let mut stack: Vec<&str> = deps.iter().map(String::as_str).collect();
    let mut seen: HashSet<&str> = HashSet::new();
    while let Some(n) = stack.pop() {
        if n == id {
            return true;
        }
        if seen.insert(n)
            && let Some(next) = edges.get(n)
        {
            stack.extend(next.iter().map(String::as_str));
        }
    }
    false
}

/// Permissions in `requested` that `granted` does not cover.
#[must_use]
pub fn new_permissions<'a>(requested: &'a [String], granted: &[String]) -> Vec<&'a str> {
    requested
        .iter()
        .filter(|p| !granted.contains(p))
        .map(String::as_str)
        .collect()
}

/// A sample manifest for SDK examples and conformance tests (fixtures only, never a real extension).
#[must_use]
pub fn sample_manifest(artifact: &[u8]) -> Manifest {
    Manifest {
        id: "sample-echo".into(),
        version: "0.1.0".into(),
        api_min: PLATFORM_API,
        api_max: PLATFORM_API,
        artifact_hash: sha256_hex(artifact),
        deps: Vec::new(),
        permissions: vec!["fs.read".into()],
        limits: Limits {
            memory_mb: 32,
            cpu_ms: 500,
            network: false,
        },
        entrypoint: "bin/echo".into(),
        rollback_safe: true,
    }
}

/// Conformance checks every extension must pass before it is staged: a valid manifest, an artifact that
/// matches it, no network without a stated permission, and no wildcard permissions.
#[must_use]
pub fn conformance(m: &Manifest, artifact: &[u8]) -> Vec<&'static str> {
    let mut out = Vec::new();
    if m.validate().is_err() {
        out.push("manifest_invalid");
    }
    if m.verify_artifact(artifact).is_err() {
        out.push("artifact_hash_mismatch");
    }
    if m.limits.network && !m.permissions.iter().any(|p| p.starts_with("net.")) {
        out.push("network_without_permission");
    }
    if m.permissions.iter().any(|p| p.contains('*')) {
        out.push("wildcard_permission");
    }
    out
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
mod tests {
    use super::*;

    fn m() -> Manifest {
        Manifest {
            id: "notes-tidy".into(),
            version: "1.2.0".into(),
            api_min: 1,
            api_max: 1,
            artifact_hash: sha256_hex(b"artifact"),
            deps: vec![("base-lib".into(), "1.0.0".into())],
            permissions: vec!["fs.read".into()],
            limits: Limits {
                memory_mb: 64,
                cpu_ms: 1000,
                network: false,
            },
            entrypoint: "bin/run".into(),
            rollback_safe: true,
        }
    }

    #[test]
    fn a_valid_manifest_passes_and_each_defect_is_named() {
        assert_eq!(m().validate(), Ok(()));
        let bad = |f: &dyn Fn(&mut Manifest)| {
            let mut x = m();
            f(&mut x);
            x.validate().unwrap_err()
        };
        assert_eq!(bad(&|x| x.id = "X".into()), ManifestError::BadId);
        assert_eq!(
            bad(&|x| x.version = "1.2".into()),
            ManifestError::BadVersion
        );
        assert_eq!(bad(&|x| x.api_min = 2), ManifestError::Incompatible);
        assert_eq!(
            bad(&|x| {
                x.api_min = 2;
                x.api_max = 3;
            }),
            ManifestError::Incompatible
        );
        assert_eq!(
            bad(&|x| x.artifact_hash = "abc".into()),
            ManifestError::BadHash
        );
        assert_eq!(
            bad(&|x| x.permissions.push("fs.read".into())),
            ManifestError::BadPermission
        );
        assert_eq!(bad(&|x| x.limits.memory_mb = 0), ManifestError::BadLimits);
        assert_eq!(
            bad(&|x| x.entrypoint = "../evil".into()),
            ManifestError::BadEntrypoint
        );
        assert_eq!(
            bad(&|x| x.entrypoint = "/bin/sh".into()),
            ManifestError::BadEntrypoint
        );
        assert_eq!(
            bad(&|x| x.deps.push(("notes-tidy".into(), "1.0.0".into()))),
            ManifestError::BadDependency
        );
    }

    #[test]
    fn the_sample_extension_passes_conformance_and_defective_ones_fail() {
        let art = b"sample artifact";
        assert!(conformance(&sample_manifest(art), art).is_empty());
        assert_eq!(
            conformance(&sample_manifest(art), b"other"),
            ["artifact_hash_mismatch"]
        );
        let mut n = sample_manifest(art);
        n.limits.network = true;
        assert_eq!(conformance(&n, art), ["network_without_permission"]);
        n.permissions.push("net.*".into());
        assert!(conformance(&n, art).contains(&"manifest_invalid"));
    }

    #[test]
    fn tampering_and_cycles_are_detected() {
        assert_eq!(m().verify_artifact(b"artifact"), Ok(()));
        assert_eq!(
            m().verify_artifact(b"artifact!"),
            Err(ManifestError::Tampered)
        );
        let edges: HashMap<String, Vec<String>> = [
            ("b".to_owned(), vec!["c".to_owned()]),
            ("c".to_owned(), vec!["a".to_owned()]),
        ]
        .into();
        assert!(
            creates_cycle("a", &["b".to_owned()], &edges),
            "a -> b -> c -> a"
        );
        assert!(!creates_cycle("d", &["b".to_owned()], &edges));
        assert!(Semver::parse("1.10.0").unwrap() > Semver::parse("1.9.9").unwrap());
        assert!(
            Semver::parse("01.0.0").is_none()
                && Semver::parse("1.0.0.0").is_none()
                && Semver::parse("1.0.0+x").is_none()
        );
        assert_eq!(
            new_permissions(&["a.b".to_owned(), "c.d".to_owned()], &["a.b".to_owned()]),
            ["c.d"]
        );
    }
}
