//! Allow-listed tools that act on a paired device (ADR-035, REQ-TOOL-006..008). Pure: no I/O.
//!
//! The Core decides what a device may be asked to do from this fixed list, never from model output. The device
//! applies the same validation again before it touches the operating system, so a bug or a compromise on one side
//! does not widen what the other accepts.

use crate::tool::Risk;

/// One argument and the values it may take.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Arg {
    /// Integer in `min..=max`, written in plain decimal digits.
    Int {
        /// Argument name.
        name: &'static str,
        /// Smallest accepted value.
        min: u8,
        /// Largest accepted value.
        max: u8,
    },
    /// One of a fixed set of words.
    Word {
        /// Argument name.
        name: &'static str,
        /// The accepted words.
        allowed: &'static [&'static str],
    },
}

impl Arg {
    const fn name(&self) -> &'static str {
        match self {
            Arg::Int { name, .. } | Arg::Word { name, .. } => name,
        }
    }
}

/// A tool a device can run.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct DeviceToolManifest {
    /// Tool and adapter name (`device.<area>.<action>`).
    pub name: &'static str,
    /// Manifest version.
    pub version: u32,
    /// Declared arguments; all are required.
    pub args: &'static [Arg],
    /// Risk from the manifest. `Low` runs without a modal but is always logged.
    pub risk: Risk,
    /// A change that can be undone with the recorded previous value.
    pub reversible: bool,
    /// Hard runtime limit for the adapter.
    pub timeout_ms: u32,
}

/// The first allow-list (REQ-TOOL-007).
pub const MANIFESTS: &[DeviceToolManifest] = &[
    DeviceToolManifest {
        name: "device.volume.get",
        version: 1,
        args: &[],
        risk: Risk::Low,
        reversible: true,
        timeout_ms: 3_000,
    },
    DeviceToolManifest {
        name: "device.volume.set",
        version: 1,
        args: &[Arg::Int {
            name: "level",
            min: 0,
            max: 100,
        }],
        risk: Risk::Low,
        reversible: true,
        timeout_ms: 3_000,
    },
    DeviceToolManifest {
        name: "device.volume.mute",
        version: 1,
        args: &[Arg::Word {
            name: "muted",
            allowed: &["true", "false"],
        }],
        risk: Risk::Low,
        reversible: true,
        timeout_ms: 3_000,
    },
    DeviceToolManifest {
        name: "device.window.layout",
        version: 1,
        args: &[Arg::Word {
            name: "layout",
            allowed: &[
                "snap_left",
                "snap_right",
                "maximize",
                "minimize_all",
                "restore_all",
            ],
        }],
        risk: Risk::Low,
        reversible: true,
        timeout_ms: 5_000,
    },
];

/// Why a device tool use was refused.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum DeviceToolError {
    /// Not in the allow-list.
    #[error("unknown device tool")]
    UnknownTool,
    /// Missing, unknown, duplicated, malformed or out-of-range argument.
    #[error("invalid argument: {0}")]
    Argument(&'static str),
}

/// Looks a device tool up by name.
#[must_use]
pub fn manifest(name: &str) -> Option<&'static DeviceToolManifest> {
    MANIFESTS.iter().find(|m| m.name == name)
}

/// Deterministic risk of a device tool. A model's label can only raise it; an unknown tool is the highest risk (REQ-TOOL-008).
#[must_use]
pub fn assess(name: &str, model_hint: Option<Risk>) -> Risk {
    let base = manifest(name).map_or(Risk::High, |m| m.risk);
    model_hint.map_or(base, |h| h.max(base))
}

/// Validates `args` against the manifest: every declared argument exactly once, nothing else, values inside their range or set.
/// Free text never passes: integers are plain digits (no sign, no spaces, no leading zeros) and words come from a fixed list.
pub fn validate(
    name: &str,
    args: &[(String, String)],
) -> Result<&'static DeviceToolManifest, DeviceToolError> {
    let m = manifest(name).ok_or(DeviceToolError::UnknownTool)?;
    let mut seen = std::collections::BTreeSet::new();
    for (k, _) in args {
        if !m.args.iter().any(|a| a.name() == k) {
            return Err(DeviceToolError::Argument("unknown field"));
        }
        if !seen.insert(k.as_str()) {
            return Err(DeviceToolError::Argument("duplicate field"));
        }
    }
    for a in m.args {
        let (_, v) = args
            .iter()
            .find(|(k, _)| k == a.name())
            .ok_or(DeviceToolError::Argument("missing required field"))?;
        match a {
            Arg::Int { min, max, .. } => {
                let plain = !v.is_empty()
                    && v.len() <= 3
                    && v.bytes().all(|b| b.is_ascii_digit())
                    && (v == "0" || !v.starts_with('0'));
                let n = plain.then(|| v.parse::<u16>().ok()).flatten();
                if !n.is_some_and(|n| n >= u16::from(*min) && n <= u16::from(*max)) {
                    return Err(DeviceToolError::Argument("value out of range"));
                }
            }
            Arg::Word { allowed, .. } => {
                if !allowed.contains(&v.as_str()) {
                    return Err(DeviceToolError::Argument("value not allowed"));
                }
            }
        }
    }
    Ok(m)
}

/// Whether the value read back from the device proves the request (REQ-TOOL-006 postcondition).
/// `get` tools have nothing to compare; setters compare the requested value with what the device reports.
#[must_use]
pub fn postcondition_ok(name: &str, args: &[(String, String)], observed: &str) -> bool {
    let want = |field: &str| {
        args.iter()
            .find(|(k, _)| k == field)
            .map(|(_, v)| v.as_str())
    };
    match name {
        "device.volume.get" => !observed.is_empty(),
        "device.volume.set" => want("level").is_some_and(|l| l == observed),
        "device.volume.mute" => want("muted").is_some_and(|m| m == observed),
        "device.window.layout" => want("layout").is_some_and(|l| l == observed),
        _ => false,
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::expect_used)]
mod tests {
    use super::*;

    fn a(pairs: &[(&str, &str)]) -> Vec<(String, String)> {
        pairs
            .iter()
            .map(|(k, v)| ((*k).to_owned(), (*v).to_owned()))
            .collect()
    }

    #[test]
    fn the_allow_list_is_exactly_the_documented_one() {
        let names: Vec<_> = MANIFESTS.iter().map(|m| m.name).collect();
        assert_eq!(
            names,
            [
                "device.volume.get",
                "device.volume.set",
                "device.volume.mute",
                "device.window.layout"
            ]
        );
        assert!(
            MANIFESTS
                .iter()
                .all(|m| m.risk == Risk::Low && m.reversible)
        );
    }

    #[test]
    fn an_unknown_tool_is_refused_and_assessed_as_the_highest_risk() {
        assert_eq!(
            validate("device.power.shutdown", &[]),
            Err(DeviceToolError::UnknownTool)
        );
        assert_eq!(assess("device.power.shutdown", None), Risk::High);
        assert_eq!(assess("fs.read", None), Risk::High);
    }

    #[test]
    fn a_model_label_can_raise_the_risk_but_never_lower_it() {
        assert_eq!(assess("device.volume.set", Some(Risk::Low)), Risk::Low);
        assert_eq!(assess("device.volume.set", Some(Risk::High)), Risk::High);
        assert_eq!(assess("device.volume.set", None), Risk::Low);
    }

    #[test]
    fn volume_level_accepts_only_plain_digits_inside_the_range() {
        for ok in ["0", "7", "42", "100"] {
            assert!(
                validate("device.volume.set", &a(&[("level", ok)])).is_ok(),
                "{ok}"
            );
        }
        for bad in [
            "",
            "101",
            "-1",
            "+5",
            " 5",
            "5 ",
            "05",
            "1e2",
            "٣",
            "50; rm -rf",
            "1000",
            "9999999999",
        ] {
            assert!(
                validate("device.volume.set", &a(&[("level", bad)])).is_err(),
                "{bad:?}"
            );
        }
    }

    #[test]
    fn words_come_from_a_fixed_list() {
        assert!(validate("device.window.layout", &a(&[("layout", "snap_left")])).is_ok());
        for bad in ["SNAP_LEFT", "snap_left ", "close_all", "", "notepad.exe"] {
            assert!(
                validate("device.window.layout", &a(&[("layout", bad)])).is_err(),
                "{bad:?}"
            );
        }
        assert!(validate("device.volume.mute", &a(&[("muted", "true")])).is_ok());
        assert!(validate("device.volume.mute", &a(&[("muted", "yes")])).is_err());
    }

    #[test]
    fn missing_unknown_and_duplicate_arguments_are_refused() {
        assert!(validate("device.volume.set", &[]).is_err());
        assert!(validate("device.volume.set", &a(&[("level", "5"), ("extra", "x")])).is_err());
        assert!(validate("device.volume.set", &a(&[("level", "5"), ("level", "6")])).is_err());
        assert!(validate("device.volume.get", &a(&[("level", "5")])).is_err());
        assert!(validate("device.volume.get", &[]).is_ok());
    }

    #[test]
    fn the_postcondition_compares_the_read_back_with_the_request() {
        let args = a(&[("level", "30")]);
        assert!(postcondition_ok("device.volume.set", &args, "30"));
        assert!(!postcondition_ok("device.volume.set", &args, "31"));
        assert!(!postcondition_ok("device.volume.set", &args, ""));
        assert!(postcondition_ok("device.volume.get", &[], "55"));
        assert!(!postcondition_ok("device.volume.get", &[], ""));
        assert!(!postcondition_ok("device.unknown", &[], "x"));
    }
}
