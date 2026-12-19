//! Typed tool manifests, workspace path confinement, line diffs and output hygiene
//! (REQ-TOOL-001, REQ-TOOL-005, REQ-EXS-002). Pure: no I/O.

use std::path::{Component, Path, PathBuf};

use sha2::{Digest, Sha256};

/// Risk class; anything above `Low` needs a bound owner approval.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Risk {
    /// Reads inside the workspace.
    Low,
    /// Reversible local writes.
    Medium,
    /// Destructive or outward effects.
    High,
}

/// What a tool does to the world.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SideEffect {
    /// Observes only.
    None,
    /// Reads from a destination registered in the connector registry, through the egress gateway
    /// (ADR-044). Changes nothing anywhere; the query text leaves the machine.
    NetworkRead,
    /// Changes files inside the workspace.
    WorkspaceWrite,
    /// Changes something at an external provider the owner connected (a calendar event). Not undoable by the Core.
    External,
}

/// One declared input field.
#[derive(Debug, Clone, Copy)]
pub struct Field {
    /// Argument name.
    pub name: &'static str,
    /// Must be present.
    pub required: bool,
    /// Maximum length in bytes.
    pub max_len: usize,
}

/// Declarative description of a tool (REQ-TOOL-001).
#[derive(Debug, Clone, Copy)]
pub struct ToolManifest {
    /// Stable name, also the policy action suffix (`tool.<name>`).
    pub name: &'static str,
    /// Manifest version.
    pub version: u32,
    /// Input schema.
    pub inputs: &'static [Field],
    /// Side effect class.
    pub side_effect: SideEffect,
    /// Risk class.
    pub risk: Risk,
    /// Hard runtime limit.
    pub timeout_ms: u64,
    /// Safe to repeat with the same inputs.
    pub idempotent: bool,
    /// Can show what it would do without doing it.
    pub dry_run: bool,
    /// How success is verified.
    pub verification: &'static str,
    /// Output cap in bytes.
    pub max_output_bytes: usize,
}

const PATH: Field = Field {
    name: "path",
    required: true,
    max_len: 1024,
};

const EXPRESSION: Field = Field {
    name: "expression",
    required: true,
    max_len: 200,
};

const PLACE: Field = Field {
    name: "place",
    required: true,
    max_len: 100,
};

const QUERY: Field = Field {
    name: "query",
    required: true,
    max_len: 100,
};

const GH_REPO: Field = Field {
    name: "repo",
    required: true,
    max_len: 140,
};

const GH_NUMBER: Field = Field {
    name: "number",
    required: true,
    max_len: 9,
};

const GH_BODY: Field = Field {
    name: "body",
    required: false,
    max_len: 8000,
};

const OPTIONAL_TEXT: Field = Field {
    name: "description",
    required: false,
    max_len: 2000,
};

/// Whether the tool works on a workspace path (the file tools) or on nothing outside itself (`time.now`, `calc.eval`).
#[must_use]
pub fn takes_path(m: &ToolManifest) -> bool {
    m.inputs.iter().any(|f| f.name == "path")
}

/// The built-in typed tools: file tools and the pathless `time.now` and `calc.eval`.
pub const MANIFESTS: &[ToolManifest] = &[
    ToolManifest {
        name: "time.now",
        version: 1,
        inputs: &[],
        side_effect: SideEffect::None,
        risk: Risk::Low,
        timeout_ms: 2_000,
        idempotent: true,
        dry_run: false,
        verification: "none",
        max_output_bytes: 512,
    },
    ToolManifest {
        name: "calc.eval",
        version: 1,
        inputs: &[EXPRESSION],
        side_effect: SideEffect::None,
        risk: Risk::Low,
        timeout_ms: 2_000,
        idempotent: true,
        dry_run: false,
        verification: "none",
        max_output_bytes: 512,
    },
    ToolManifest {
        name: "weather.now",
        version: 1,
        inputs: &[PLACE],
        side_effect: SideEffect::NetworkRead,
        risk: Risk::Low,
        timeout_ms: 15_000,
        idempotent: true,
        dry_run: false,
        verification: "none",
        max_output_bytes: 1024,
    },
    ToolManifest {
        name: "news.headlines",
        version: 1,
        inputs: &[],
        side_effect: SideEffect::NetworkRead,
        risk: Risk::Low,
        timeout_ms: 15_000,
        idempotent: true,
        dry_run: false,
        verification: "none",
        max_output_bytes: 2048,
    },
    ToolManifest {
        name: "wiki.search",
        version: 1,
        inputs: &[QUERY],
        side_effect: SideEffect::NetworkRead,
        risk: Risk::Low,
        timeout_ms: 15_000,
        idempotent: true,
        dry_run: false,
        verification: "none",
        max_output_bytes: 2048,
    },
    ToolManifest {
        name: "web.search",
        version: 1,
        inputs: &[QUERY],
        side_effect: SideEffect::NetworkRead,
        risk: Risk::Low,
        timeout_ms: 15_000,
        idempotent: true,
        dry_run: false,
        verification: "none",
        max_output_bytes: 2048,
    },
    ToolManifest {
        name: "github.repos.list",
        version: 1,
        inputs: &[],
        side_effect: SideEffect::NetworkRead,
        risk: Risk::Low,
        timeout_ms: 15_000,
        idempotent: true,
        dry_run: false,
        verification: "none",
        max_output_bytes: 2048,
    },
    ToolManifest {
        name: "github.issues.list",
        version: 1,
        inputs: &[GH_REPO],
        side_effect: SideEffect::NetworkRead,
        risk: Risk::Low,
        timeout_ms: 15_000,
        idempotent: true,
        dry_run: false,
        verification: "none",
        max_output_bytes: 2048,
    },
    ToolManifest {
        name: "github.pulls.list",
        version: 1,
        inputs: &[GH_REPO],
        side_effect: SideEffect::NetworkRead,
        risk: Risk::Low,
        timeout_ms: 15_000,
        idempotent: true,
        dry_run: false,
        verification: "none",
        max_output_bytes: 2048,
    },
    ToolManifest {
        name: "github.repo.create",
        version: 1,
        inputs: &[
            Field {
                name: "name",
                required: true,
                max_len: 100,
            },
            Field {
                name: "description",
                required: false,
                max_len: 350,
            },
            Field {
                name: "visibility",
                required: false,
                max_len: 8,
            },
        ],
        side_effect: SideEffect::External,
        risk: Risk::High,
        timeout_ms: 20_000,
        idempotent: false,
        dry_run: true,
        verification: "the provider answers with the address of the new repository",
        max_output_bytes: 2 * 1024,
    },
    ToolManifest {
        name: "github.issue.create",
        version: 1,
        inputs: &[
            GH_REPO,
            Field {
                name: "title",
                required: true,
                max_len: 256,
            },
            GH_BODY,
        ],
        side_effect: SideEffect::External,
        risk: Risk::High,
        timeout_ms: 20_000,
        idempotent: false,
        dry_run: true,
        verification: "the provider answers with the address of the new issue",
        max_output_bytes: 2 * 1024,
    },
    ToolManifest {
        name: "github.issue.comment",
        version: 1,
        inputs: &[
            GH_REPO,
            GH_NUMBER,
            Field {
                name: "body",
                required: true,
                max_len: 8000,
            },
        ],
        side_effect: SideEffect::External,
        risk: Risk::High,
        timeout_ms: 20_000,
        idempotent: false,
        dry_run: true,
        verification: "the provider answers with the address of the comment",
        max_output_bytes: 2 * 1024,
    },
    ToolManifest {
        name: "github.issue.close",
        version: 1,
        inputs: &[GH_REPO, GH_NUMBER],
        side_effect: SideEffect::External,
        risk: Risk::High,
        timeout_ms: 20_000,
        idempotent: true,
        dry_run: true,
        verification: "the provider reports the issue as closed",
        max_output_bytes: 2 * 1024,
    },
    ToolManifest {
        name: "github.pull.close",
        version: 1,
        inputs: &[GH_REPO, GH_NUMBER],
        side_effect: SideEffect::External,
        risk: Risk::High,
        timeout_ms: 20_000,
        idempotent: true,
        dry_run: true,
        verification: "the provider reports the pull request as closed",
        max_output_bytes: 2 * 1024,
    },
    ToolManifest {
        name: "github.pull.merge",
        version: 1,
        inputs: &[
            GH_REPO,
            GH_NUMBER,
            Field {
                name: "method",
                required: false,
                max_len: 8,
            },
        ],
        side_effect: SideEffect::External,
        risk: Risk::High,
        timeout_ms: 20_000,
        idempotent: false,
        dry_run: true,
        verification: "the provider reports the pull request as merged",
        max_output_bytes: 2 * 1024,
    },
    ToolManifest {
        name: "fs.list",
        version: 1,
        inputs: &[PATH],
        side_effect: SideEffect::None,
        risk: Risk::Low,
        timeout_ms: 5_000,
        idempotent: true,
        dry_run: false,
        verification: "none",
        max_output_bytes: 16 * 1024,
    },
    ToolManifest {
        name: "fs.read",
        version: 1,
        inputs: &[PATH],
        side_effect: SideEffect::None,
        risk: Risk::Low,
        timeout_ms: 5_000,
        idempotent: true,
        dry_run: false,
        verification: "none",
        max_output_bytes: 64 * 1024,
    },
    // Folder management inside the workspace (owner request 2026-12-19). Each change waits for the owner's approval of the
    // exact paths. Nothing is ever removed for good: `fs.delete` moves the item into `.cestino/` inside the workspace.
    ToolManifest {
        name: "fs.mkdir",
        version: 1,
        inputs: &[PATH],
        side_effect: SideEffect::WorkspaceWrite,
        risk: Risk::Medium,
        timeout_ms: 5_000,
        idempotent: true,
        dry_run: true,
        verification: "the folder exists afterwards",
        max_output_bytes: 1024,
    },
    ToolManifest {
        name: "fs.move",
        version: 1,
        inputs: &[
            PATH,
            Field {
                name: "to",
                required: true,
                max_len: 1024,
            },
        ],
        side_effect: SideEffect::WorkspaceWrite,
        risk: Risk::Medium,
        timeout_ms: 10_000,
        idempotent: false,
        dry_run: true,
        verification: "the item is at the new path and gone from the old one",
        max_output_bytes: 1024,
    },
    ToolManifest {
        name: "fs.delete",
        version: 1,
        inputs: &[PATH],
        side_effect: SideEffect::WorkspaceWrite,
        risk: Risk::High,
        timeout_ms: 10_000,
        idempotent: false,
        dry_run: true,
        verification: "the item is gone from its path and present in .cestino/",
        max_output_bytes: 1024,
    },
    ToolManifest {
        name: "fs.write",
        version: 1,
        inputs: &[
            PATH,
            Field {
                name: "content",
                required: true,
                max_len: 1024 * 1024,
            },
            // `absent` (must not exist) or the sha256 of the content the author saw.
            Field {
                name: "expected",
                required: true,
                max_len: 64,
            },
        ],
        side_effect: SideEffect::WorkspaceWrite,
        risk: Risk::Medium,
        timeout_ms: 10_000,
        idempotent: true,
        dry_run: true,
        verification: "read-back sha256 equals the approved content",
        max_output_bytes: 8 * 1024,
    },
    // Writes to the owner's Google Calendar. The model may only fill the proposal; nothing is sent before the owner approves
    // the exact fields shown (ADR-040). The event id is derived from the run, so a retried approval cannot create it twice.
    ToolManifest {
        name: "calendar.event.create",
        version: 1,
        inputs: &[
            Field {
                name: "summary",
                required: true,
                max_len: 200,
            },
            Field {
                name: "start",
                required: true,
                max_len: 35,
            },
            Field {
                name: "end",
                required: true,
                max_len: 35,
            },
            OPTIONAL_TEXT,
        ],
        side_effect: SideEffect::External,
        risk: Risk::High,
        timeout_ms: 20_000,
        idempotent: true,
        dry_run: true,
        verification: "the provider answers with the event id derived from the run",
        max_output_bytes: 2 * 1024,
    },
    ToolManifest {
        name: "calendar.event.delete",
        version: 1,
        inputs: &[
            Field {
                name: "summary",
                required: true,
                max_len: 200,
            },
            Field {
                name: "start",
                required: true,
                max_len: 35,
            },
        ],
        side_effect: SideEffect::External,
        risk: Risk::High,
        timeout_ms: 25_000,
        idempotent: true,
        dry_run: true,
        verification: "the provider accepts the deletion of the one event that matched",
        max_output_bytes: 2 * 1024,
    },
    ToolManifest {
        name: "calendar.event.update",
        version: 1,
        inputs: &[
            Field {
                name: "summary",
                required: true,
                max_len: 200,
            },
            Field {
                name: "start",
                required: true,
                max_len: 35,
            },
            Field {
                name: "new_summary",
                required: false,
                max_len: 200,
            },
            Field {
                name: "new_start",
                required: false,
                max_len: 35,
            },
            Field {
                name: "new_end",
                required: false,
                max_len: 35,
            },
        ],
        side_effect: SideEffect::External,
        risk: Risk::High,
        timeout_ms: 25_000,
        idempotent: false,
        dry_run: true,
        verification: "the provider answers with the changed event",
        max_output_bytes: 2 * 1024,
    },
    ToolManifest {
        name: "gmail.draft.reply",
        version: 1,
        inputs: &[
            Field {
                name: "subject",
                required: true,
                max_len: 200,
            },
            Field {
                name: "body",
                required: true,
                max_len: 4000,
            },
        ],
        side_effect: SideEffect::External,
        risk: Risk::High,
        timeout_ms: 30_000,
        idempotent: false,
        dry_run: true,
        verification: "the provider answers with the id of the stored draft",
        max_output_bytes: 2 * 1024,
    },
    // Saves a draft in the owner's Gmail. It never sends: the owner reads and sends it from Gmail (ADR-040). Gmail has no
    // client-chosen id for drafts, so a retry after an unconfirmed answer is reported as UNKNOWN_EFFECT, never repeated.
    ToolManifest {
        name: "gmail.draft.create",
        version: 1,
        inputs: &[
            Field {
                name: "to",
                required: true,
                max_len: 254,
            },
            Field {
                name: "subject",
                required: true,
                max_len: 200,
            },
            Field {
                name: "body",
                required: true,
                max_len: 4000,
            },
        ],
        side_effect: SideEffect::External,
        risk: Risk::High,
        timeout_ms: 20_000,
        idempotent: false,
        dry_run: true,
        verification: "the provider answers with the id of the stored draft",
        max_output_bytes: 2 * 1024,
    },
    ToolManifest {
        name: "fs.stat",
        version: 1,
        inputs: &[PATH],
        side_effect: SideEffect::None,
        risk: Risk::Low,
        timeout_ms: 5_000,
        idempotent: true,
        dry_run: false,
        verification: "none",
        max_output_bytes: 4 * 1024,
    },
    ToolManifest {
        name: "fs.tree",
        version: 1,
        inputs: &[PATH],
        side_effect: SideEffect::None,
        risk: Risk::Low,
        timeout_ms: 10_000,
        idempotent: true,
        dry_run: false,
        verification: "none",
        max_output_bytes: 16 * 1024,
    },
    ToolManifest {
        name: "fs.search",
        version: 1,
        inputs: &[
            PATH,
            Field {
                name: "query",
                required: true,
                max_len: 256,
            },
        ],
        side_effect: SideEffect::None,
        risk: Risk::Low,
        timeout_ms: 15_000,
        idempotent: true,
        dry_run: false,
        verification: "none",
        max_output_bytes: 16 * 1024,
    },
];

/// Looks a manifest up by name.
#[must_use]
pub fn manifest(name: &str) -> Option<&'static ToolManifest> {
    MANIFESTS.iter().find(|m| m.name == name)
}

/// Why an input was refused.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum ToolError {
    /// Unknown tool.
    #[error("unknown tool")]
    UnknownTool,
    /// Missing, unknown or oversized argument.
    #[error("invalid argument: {0}")]
    Argument(&'static str),
    /// Path leaves the workspace or is not a plain relative path.
    #[error("path is outside the workspace")]
    Escape,
}

/// Validates `args` against the manifest: required present, nothing unknown, length bounded.
pub fn validate(m: &ToolManifest, args: &[(String, String)]) -> Result<(), ToolError> {
    for (k, v) in args {
        let f = m
            .inputs
            .iter()
            .find(|f| f.name == k)
            .ok_or(ToolError::Argument("unknown field"))?;
        if v.len() > f.max_len {
            return Err(ToolError::Argument("field too long"));
        }
        if v.contains('\0') {
            return Err(ToolError::Argument("NUL byte"));
        }
    }
    for f in m.inputs {
        if f.required && !args.iter().any(|(k, _)| k == f.name) {
            return Err(ToolError::Argument("missing required field"));
        }
    }
    let mut seen = std::collections::BTreeSet::new();
    if args.iter().any(|(k, _)| !seen.insert(k.as_str())) {
        return Err(ToolError::Argument("duplicate field"));
    }
    Ok(())
}

/// Resolves `rel` under `root` lexically. Absolute paths, `..`, prefixes and empty paths are refused;
/// the caller must still resolve symlinks before touching the file system.
pub fn confine(root: &Path, rel: &str) -> Result<PathBuf, ToolError> {
    let p = Path::new(rel);
    if rel.is_empty() || p.is_absolute() {
        return Err(ToolError::Escape);
    }
    let mut out = root.to_path_buf();
    for c in p.components() {
        match c {
            Component::Normal(s) => out.push(s),
            Component::CurDir => {}
            _ => return Err(ToolError::Escape),
        }
    }
    if out == root {
        Err(ToolError::Escape)
    } else {
        Ok(out)
    }
}

/// Deterministic risk of using `name`. A model's own label can only raise it, never lower it
/// (REQ-EXS-001); an unknown tool is the highest risk.
#[must_use]
pub fn assess(name: &str, model_hint: Option<Risk>) -> Risk {
    let base = manifest(name).map_or(Risk::High, |m| m.risk);
    model_hint.map_or(base, |h| h.max(base))
}

/// Lower-case hex sha256.
#[must_use]
pub fn sha256_hex(data: &[u8]) -> String {
    use std::fmt::Write;
    Sha256::digest(data).iter().fold(String::new(), |mut s, b| {
        let _ = write!(s, "{b:02x}");
        s
    })
}

/// Canonical bytes the approval digest binds: sorted `name=value` pairs, length-prefixed.
#[must_use]
pub fn canonical_args(args: &[(String, String)]) -> Vec<u8> {
    let mut v: Vec<&(String, String)> = args.iter().collect();
    v.sort();
    let mut out = Vec::new();
    for (k, val) in v {
        for part in [k.as_bytes(), val.as_bytes()] {
            out.extend_from_slice(&u64::try_from(part.len()).unwrap_or(u64::MAX).to_be_bytes());
            out.extend_from_slice(part);
        }
    }
    out
}

/// Unified-style line diff (longest common subsequence). Capped so a huge file cannot stall the Core.
#[must_use]
pub fn line_diff(old: &str, new: &str) -> String {
    let (a, b): (Vec<&str>, Vec<&str>) = (old.lines().collect(), new.lines().collect());
    if a.len().saturating_mul(b.len()) > 4_000_000 {
        return format!(
            "(diff omitted: {} -> {} lines is too large to compare)",
            a.len(),
            b.len()
        );
    }
    let mut t = vec![vec![0u32; b.len() + 1]; a.len() + 1];
    for i in (0..a.len()).rev() {
        for j in (0..b.len()).rev() {
            t[i][j] = if a[i] == b[j] {
                t[i + 1][j + 1] + 1
            } else {
                t[i + 1][j].max(t[i][j + 1])
            };
        }
    }
    let (mut i, mut j, mut out) = (0, 0, String::new());
    while i < a.len() || j < b.len() {
        if i < a.len() && j < b.len() && a[i] == b[j] {
            out.push_str(&format!(" {}\n", a[i]));
            i += 1;
            j += 1;
        } else if i < a.len() && (j == b.len() || t[i + 1][j] >= t[i][j + 1]) {
            out.push_str(&format!("-{}\n", a[i]));
            i += 1;
        } else {
            out.push_str(&format!("+{}\n", b[j]));
            j += 1;
        }
    }
    out
}

/// Masks well-known secret shapes in tool output (REQ-TOOL-005). Conservative by construction: it may
/// over-mask, it must never leave a recognizable credential.
#[must_use]
pub fn redact(text: &str) -> (String, bool) {
    let mut changed = false;
    let mut out = String::with_capacity(text.len());
    let mut in_key_block = false;
    for line in text.split_inclusive('\n') {
        let l = line.trim_end();
        if l.contains("-----BEGIN") && l.contains("PRIVATE KEY") {
            in_key_block = true;
        }
        if in_key_block {
            changed = true;
            if l.contains("-----END") {
                in_key_block = false;
            }
            out.push_str("[REDACTED private key]\n");
            continue;
        }
        let masked = mask_line(line);
        changed |= masked != line;
        out.push_str(&masked);
    }
    (out, changed)
}

fn mask_line(line: &str) -> String {
    const WORD_KEYS: [&str; 6] = ["password", "passwd", "secret", "token", "api_key", "apikey"];
    let lower = line.to_ascii_lowercase();
    let mut s = line.to_owned();
    for k in WORD_KEYS {
        if let Some(pos) = lower.find(k) {
            let rest = &line[pos + k.len()..];
            if let Some(sep) = rest.find(['=', ':'])
                && rest[..sep].trim().is_empty()
            {
                let cut = pos + k.len() + sep + 1;
                let tail = if line.ends_with('\n') { "\n" } else { "" };
                return format!("{} [REDACTED]{tail}", &line[..cut]);
            }
        }
    }
    // Provider-style tokens: long runs after a known prefix.
    for prefix in ["nvapi-", "sk-", "ghp_", "gho_", "AKIA", "xox"] {
        while let Some(i) = s.find(prefix) {
            let end = s[i..]
                .find(|c: char| !(c.is_ascii_alphanumeric() || c == '-' || c == '_'))
                .map_or(s.len(), |e| i + e);
            if end - i < prefix.len() + 8 {
                break;
            }
            s.replace_range(i..end, "[REDACTED]");
        }
    }
    s
}

/// Cuts `text` to at most `max` bytes on a char boundary; the flag says whether anything was dropped.
#[must_use]
pub fn cap(text: &str, max: usize) -> (String, bool) {
    if text.len() <= max {
        return (text.to_owned(), false);
    }
    let mut end = max;
    while !text.is_char_boundary(end) {
        end -= 1;
    }
    (text[..end].to_owned(), true)
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;

    fn a(k: &str, v: &str) -> (String, String) {
        (k.into(), v.into())
    }

    #[test]
    fn a_network_read_is_never_a_pure_observation() {
        // Automations and goals accept only `SideEffect::None` + `Low`: a tool that sends a query out must not qualify.
        let w = manifest("weather.now").unwrap();
        assert_eq!(w.side_effect, SideEffect::NetworkRead);
        assert_ne!(w.side_effect, SideEffect::None);
    }

    #[test]
    fn validation_refuses_unknown_missing_duplicate_and_oversized() {
        let w = manifest("fs.write").unwrap();
        let ok = [
            a("path", "a.txt"),
            a("content", "x"),
            a("expected", "absent"),
        ];
        assert!(validate(w, &ok).is_ok());
        assert!(validate(w, &[a("path", "a.txt")]).is_err());
        assert!(
            validate(
                w,
                &[
                    a("path", "a"),
                    a("content", "x"),
                    a("expected", "absent"),
                    a("mode", "777")
                ]
            )
            .is_err()
        );
        assert!(
            validate(
                w,
                &[
                    a("path", "a"),
                    a("path", "b"),
                    a("content", "x"),
                    a("expected", "absent")
                ]
            )
            .is_err()
        );
        assert!(
            validate(
                w,
                &[
                    a("path", &"p".repeat(2000)),
                    a("content", "x"),
                    a("expected", "absent")
                ]
            )
            .is_err()
        );
        assert!(
            validate(
                w,
                &[
                    a("path", "a\0b"),
                    a("content", "x"),
                    a("expected", "absent")
                ]
            )
            .is_err()
        );
    }

    #[test]
    fn confinement_refuses_every_escape_shape() {
        let root = Path::new("/ws");
        assert_eq!(confine(root, "a/b.txt").unwrap(), Path::new("/ws/a/b.txt"));
        assert_eq!(confine(root, "./a.txt").unwrap(), Path::new("/ws/a.txt"));
        for bad in ["", "/etc/passwd", "../x", "a/../../x", "a/..", ".", "./"] {
            assert_eq!(confine(root, bad), Err(ToolError::Escape), "{bad}");
        }
    }

    #[test]
    fn diff_marks_additions_removals_and_context() {
        let d = line_diff("a\nb\nc\n", "a\nB\nc\nd\n");
        assert_eq!(d, " a\n-b\n+B\n c\n+d\n");
        assert_eq!(line_diff("same\n", "same\n"), " same\n");
        assert_eq!(line_diff("", "x\n"), "+x\n");
    }

    #[test]
    fn redaction_masks_credentials_and_reports_it() {
        let (o, ch) = redact("user=bob\npassword = hunter2\nkey nvapi-abcdefghijklmnop1234 end\n");
        assert!(ch);
        assert!(o.contains("user=bob"));
        assert!(
            !o.contains("hunter2") && !o.contains("abcdefghijklmnop"),
            "{o}"
        );
        let (o, ch) = redact(
            "-----BEGIN OPENSSH PRIVATE KEY-----\nAAAA\n-----END OPENSSH PRIVATE KEY-----\nafter\n",
        );
        assert!(ch && !o.contains("AAAA") && o.contains("after"));
        assert!(!redact("nothing here\n").1);
    }

    #[test]
    fn a_misleading_model_risk_label_cannot_lower_risk() {
        assert_eq!(assess("fs.write", Some(Risk::Low)), Risk::Medium);
        assert_eq!(assess("fs.read", Some(Risk::High)), Risk::High);
        assert_eq!(assess("fs.read", None), Risk::Low);
        assert_eq!(assess("unknown.tool", Some(Risk::Low)), Risk::High);
    }

    #[test]
    fn cap_cuts_on_char_boundaries() {
        assert_eq!(cap("héllo", 2), ("h".into(), true));
        assert_eq!(cap("abc", 10), ("abc".into(), false));
    }

    #[test]
    fn canonical_args_ignore_order_but_not_content() {
        let x = canonical_args(&[a("b", "2"), a("a", "1")]);
        assert_eq!(x, canonical_args(&[a("a", "1"), a("b", "2")]));
        assert_ne!(x, canonical_args(&[a("a", "1"), a("b", "3")]));
        assert_ne!(
            canonical_args(&[a("ab", "c")]),
            canonical_args(&[a("a", "bc")])
        );
    }
}
