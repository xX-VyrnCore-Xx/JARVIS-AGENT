//! Capability scopes (REQ-IAM-003): pure set algebra, no I/O.
//!
//! A scope is a set of exact action names plus a resource prefix. Delegation can only narrow:
//! the child scope is the intersection of what the parent holds and what was requested.

use std::collections::BTreeSet;

/// A set of permitted actions on resources under a prefix.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Scope {
    actions: BTreeSet<String>,
    prefix: String,
}

impl Scope {
    /// Builds a scope. Empty action names are dropped.
    #[must_use]
    pub fn new<I: IntoIterator<Item = S>, S: Into<String>>(
        actions: I,
        prefix: impl Into<String>,
    ) -> Self {
        Self {
            actions: actions
                .into_iter()
                .map(Into::into)
                .filter(|a: &String| !a.is_empty())
                .collect(),
            prefix: prefix.into(),
        }
    }

    /// Permitted actions.
    #[must_use]
    pub fn actions(&self) -> &BTreeSet<String> {
        &self.actions
    }

    /// Resource prefix (an empty prefix covers every resource).
    #[must_use]
    pub fn prefix(&self) -> &str {
        &self.prefix
    }

    /// Whether `action` on `resource` is inside the scope. Matching is exact for actions and
    /// path-segment aware for resources (`a/b` is not under `a/bc`).
    #[must_use]
    pub fn covers(&self, action: &str, resource: &str) -> bool {
        self.actions.contains(action) && under(&self.prefix, resource)
    }

    /// Intersection of two scopes; `None` when nothing remains (so a delegation can never widen).
    #[must_use]
    pub fn intersect(&self, other: &Self) -> Option<Self> {
        let actions: BTreeSet<String> =
            self.actions.intersection(&other.actions).cloned().collect();
        let prefix = if under(&self.prefix, &other.prefix) {
            other.prefix.clone()
        } else if under(&other.prefix, &self.prefix) {
            self.prefix.clone()
        } else {
            return None;
        };
        if actions.is_empty() {
            None
        } else {
            Some(Self { actions, prefix })
        }
    }
}

/// `resource` equals `prefix` or lies below it on a `/` boundary; an empty prefix covers everything.
fn under(prefix: &str, resource: &str) -> bool {
    prefix.is_empty()
        || resource == prefix
        || resource
            .strip_prefix(prefix)
            .is_some_and(|rest| prefix.ends_with('/') || rest.starts_with('/'))
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;

    #[test]
    fn covers_is_exact_on_actions_and_segment_aware_on_resources() {
        let s = Scope::new(["fs.read"], "home/docs");
        assert!(s.covers("fs.read", "home/docs"));
        assert!(s.covers("fs.read", "home/docs/a.txt"));
        assert!(!s.covers("fs.read", "home/docs-private/a.txt"));
        assert!(!s.covers("fs.write", "home/docs/a.txt"));
        assert!(!s.covers("fs.read", "home"));
        assert!(Scope::new(["x"], "").covers("x", "anything"));
    }

    #[test]
    fn intersection_only_narrows_and_never_widens() {
        let parent = Scope::new(["fs.read", "fs.list"], "home/docs");
        let ask = Scope::new(["fs.read", "fs.write"], "home");
        let child = parent.intersect(&ask).unwrap();
        assert_eq!(child.actions().iter().collect::<Vec<_>>(), ["fs.read"]);
        assert_eq!(child.prefix(), "home/docs");
        // Asking for a deeper prefix narrows further; a sibling prefix leaves nothing.
        let deeper = parent
            .intersect(&Scope::new(["fs.read"], "home/docs/a"))
            .unwrap();
        assert_eq!(deeper.prefix(), "home/docs/a");
        assert!(
            parent
                .intersect(&Scope::new(["fs.read"], "home/other"))
                .is_none()
        );
        assert!(
            parent
                .intersect(&Scope::new(["net.send"], "home/docs"))
                .is_none()
        );
        // Intersection is commutative.
        assert_eq!(parent.intersect(&ask), ask.intersect(&parent));
    }
}
