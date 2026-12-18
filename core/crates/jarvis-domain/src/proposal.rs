//! Tool proposals written by the model inside its reply (ADR-040). Pure: no I/O.
//!
//! The model has no tool calling. When the owner asks for something that acts outside the Core (a calendar event) it may end
//! its reply with one marker line, `[[JARVIS-PROPOSAL <tool> {"field":"value",...}]]`. The marker is only a request to
//! *propose*: the Core strips it from the visible text, validates the fields against the tool manifest, applies policy and
//! shows the owner every field. Nothing happens before the owner approves, whatever the model wrote.

/// What the marker asked for. Not yet validated against any manifest.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Proposal {
    /// Tool name as written by the model.
    pub tool: String,
    /// Fields, strings only, sorted by name.
    pub args: Vec<(String, String)>,
}

/// The text that starts a marker.
pub const MARKER: &str = "[[JARVIS-PROPOSAL ";

/// Longest marker body read; a longer one is dropped from the visible text and ignored.
const MAX_BODY: usize = 8 * 1024;

/// Splits a model reply into the text the owner reads and the first well-formed proposal. Every marker is removed from the
/// text, well-formed or not, so a raw marker is never shown.
#[must_use]
pub fn extract(reply: &str) -> (String, Option<Proposal>) {
    let mut visible = String::new();
    let mut found = None;
    let mut rest = reply;
    while let Some(at) = rest.find(MARKER) {
        visible.push_str(&rest[..at]);
        let body = &rest[at + MARKER.len()..];
        let (consumed, parsed) = parse_body(body);
        if found.is_none() {
            found = parsed;
        }
        rest = &body[consumed..];
    }
    visible.push_str(rest);
    (visible.trim().to_owned(), found)
}

/// Bytes of `body` the marker used (all of it when it never closes) and the proposal, when well formed.
fn parse_body(body: &str) -> (usize, Option<Proposal>) {
    let window = &body[..body.len().min(MAX_BODY)];
    let Some((tool, json)) = window.split_once(char::is_whitespace) else {
        return (body.len(), None);
    };
    let mut de = serde_json::Deserializer::from_str(json).into_iter::<serde_json::Value>();
    let Some(Ok(value)) = de.next() else {
        // Not valid JSON: drop everything up to the closing brackets when there are some, else the rest.
        return (body.find("]]").map_or(body.len(), |i| i + 2), None);
    };
    let used = tool.len() + 1 + de.byte_offset();
    let after = body[used..].trim_start();
    let end = if after.starts_with("]]") {
        body.len() - after.len() + 2
    } else {
        return (body.find("]]").map_or(body.len(), |i| i + 2), None);
    };
    let args: Option<Vec<(String, String)>> = value.as_object().and_then(|o| {
        o.iter()
            .map(|(k, v)| v.as_str().map(|s| (k.clone(), s.to_owned())))
            .collect()
    });
    let proposal = args
        .filter(|_| {
            !tool.is_empty() && tool.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'.')
        })
        .map(|args| Proposal {
            tool: tool.to_owned(),
            args,
        });
    (end, proposal)
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;

    #[test]
    fn a_marker_is_removed_from_the_text_and_returned_as_a_proposal() {
        let r = "Ti preparo l'evento. [[JARVIS-PROPOSAL calendar.event.create {\"summary\":\"Cena\",\"start\":\"2026-12-20T20:00:00+01:00\",\"end\":\"2026-12-20T22:00:00+01:00\"}]]";
        let (text, p) = extract(r);
        assert_eq!(text, "Ti preparo l'evento.");
        let p = p.unwrap();
        assert_eq!(p.tool, "calendar.event.create");
        assert!(p.args.contains(&("summary".into(), "Cena".into())));
        assert_eq!(p.args.len(), 3);
    }

    #[test]
    fn brackets_and_markers_inside_strings_do_not_end_the_marker_early() {
        let r = "ok [[JARVIS-PROPOSAL calendar.event.create {\"summary\":\"a]] b [[JARVIS-PROPOSAL x\"}]] fine";
        let (text, p) = extract(r);
        assert_eq!(text, "ok  fine");
        assert_eq!(
            p.unwrap().args,
            vec![("summary".to_owned(), "a]] b [[JARVIS-PROPOSAL x".to_owned())]
        );
    }

    #[test]
    fn malformed_markers_are_hidden_and_never_become_proposals() {
        for r in [
            "a [[JARVIS-PROPOSAL calendar.event.create {not json}] b",
            "a [[JARVIS-PROPOSAL calendar.event.create {\"n\":1}]] b",
            "a [[JARVIS-PROPOSAL calendar.event.create [\"x\"]]] b",
            "a [[JARVIS-PROPOSAL ../x {\"a\":\"b\"}]] b",
            "a [[JARVIS-PROPOSAL calendar.event.create {\"a\":\"b\"} trailing]] b",
            "a [[JARVIS-PROPOSAL calendar.event.create",
        ] {
            let (text, p) = extract(r);
            assert!(p.is_none(), "{r}");
            assert!(!text.contains("JARVIS-PROPOSAL"), "{r} -> {text}");
            assert!(text.starts_with('a'));
        }
    }

    #[test]
    fn only_the_first_proposal_counts_and_plain_text_is_untouched() {
        let r = "x [[JARVIS-PROPOSAL a.b {\"k\":\"1\"}]] y [[JARVIS-PROPOSAL c.d {\"k\":\"2\"}]]";
        let (text, p) = extract(r);
        assert_eq!(text, "x  y");
        assert_eq!(p.unwrap().tool, "a.b");
        assert_eq!(
            extract("niente da proporre"),
            ("niente da proporre".into(), None)
        );
    }
}
