//! Structured intent parsing (REQ-INTENT-001, REQ-INTENT-003): one request may hold several intents;
//! each keeps the exact span of the source text it came from, its entities, what is still missing, and
//! a risk hint taken from the tool manifest. Confidence is a category, not a probability.

use crate::intent::{FileRequest, classify, file_request};
use crate::tool::{self, Risk};

/// How the parser reached its reading.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Confidence {
    /// A fixed rule matched with every required field present.
    Rule,
    /// A rule matched but a required field is missing: ask before acting.
    Incomplete,
    /// No rule matched: the text goes to the language model path.
    Unrecognised,
}

/// One parsed intent with provenance.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Parsed {
    /// Intent id (`file.read`, `file.write`, `file.list`, `file.delete`, `timer.set`, ... or `model.chat`).
    pub kind: String,
    /// Named entities found (`path`, `minutes`).
    pub entities: Vec<(String, String)>,
    /// Constraints stated by the user (`overwrite=false` ...). Empty when none were stated.
    pub constraints: Vec<(String, String)>,
    /// Fields the action needs and the text did not provide.
    pub missing_fields: Vec<&'static str>,
    /// Risk from the manifest of the tool this intent would use; `None` when it uses no tool.
    pub risk_hint: Option<Risk>,
    /// How sure the reading is.
    pub confidence: Confidence,
    /// Byte range `[start, end)` of the original text this intent was read from.
    pub span: (usize, usize),
    /// The text this intent was read from.
    pub source: String,
    /// The user corrected an earlier instruction ("no, intendevo ...").
    pub is_correction: bool,
}

const SEPARATORS: [&str; 8] = [
    " e poi ",
    " poi ",
    " e dopo ",
    " then ",
    " and then ",
    " after that ",
    ";",
    " quindi ",
];

fn split(text: &str) -> Vec<(usize, usize)> {
    let lower = text.to_lowercase();
    // `to_lowercase` can change byte lengths for exotic characters; work on the lowercase copy only
    // when it keeps the same length, otherwise treat the text as a single segment.
    if lower.len() != text.len() {
        return vec![(0, text.len())];
    }
    let mut cuts: Vec<(usize, usize)> = Vec::new();
    for sep in SEPARATORS {
        let mut from = 0;
        while let Some(i) = lower[from..].find(sep) {
            cuts.push((from + i, from + i + sep.len()));
            from += i + sep.len();
        }
    }
    cuts.sort_unstable();
    let mut out = Vec::new();
    let mut start = 0;
    for (a, b) in cuts {
        if a < start {
            continue;
        }
        if text[start..a].trim().len() > 1 {
            out.push((start, a));
        }
        start = b;
    }
    if text[start..].trim().len() > 1 {
        out.push((start, text.len()));
    }
    if out.is_empty() {
        vec![(0, text.len())]
    } else {
        out
    }
}

fn minutes(s: &str) -> Option<String> {
    let l = s.to_lowercase();
    let words: Vec<&str> = l.split_whitespace().collect();
    for (i, w) in words.iter().enumerate() {
        if let Ok(n) = w.trim_matches(|c: char| !c.is_ascii_digit()).parse::<u32>()
            && words.get(i + 1).is_some_and(|u| u.starts_with("min"))
        {
            return Some(n.to_string());
        }
    }
    None
}

/// Parses `text` into one or more intents. Never invents a target: a missing path stays missing.
#[must_use]
pub fn parse(text: &str) -> Vec<Parsed> {
    split(text)
        .into_iter()
        .map(|(a, b)| {
            let seg = text[a..b].trim();
            let lead = text[a..b].len() - text[a..b].trim_start().len();
            let span = (a + lead, a + lead + seg.len());
            let l = seg.to_lowercase();
            let is_correction = [
                "no,",
                "no ",
                "intendevo",
                "anzi",
                "i meant",
                "actually",
                "correction",
            ]
            .iter()
            .any(|w| l.starts_with(w) || l.contains(w) && l.starts_with("no"));
            let mut p = Parsed {
                kind: "model.chat".into(),
                entities: vec![],
                constraints: vec![],
                missing_fields: vec![],
                risk_hint: None,
                confidence: Confidence::Unrecognised,
                span,
                source: seg.to_owned(),
                is_correction,
            };
            if let Some(req) = file_request(seg) {
                let (kind, tool_name, path) = match &req {
                    FileRequest::List { path } => ("file.list", "fs.list", path),
                    FileRequest::Read { path } => ("file.read", "fs.read", path),
                    FileRequest::Write { path, .. } => ("file.write", "fs.write", path),
                };
                p.kind = kind.into();
                p.entities.push(("path".into(), path.clone()));
                p.risk_hint = Some(tool::assess(tool_name, None));
                p.confidence = Confidence::Rule;
                return p;
            }
            let c = classify(seg);
            if c.id == "file.delete" {
                p.kind = "file.delete".into();
                p.risk_hint = Some(Risk::High);
                if c.ambiguous {
                    p.missing_fields.push("path");
                    p.confidence = Confidence::Incomplete;
                } else {
                    p.confidence = Confidence::Rule;
                }
                return p;
            }
            if c.id == "timer.set" {
                p.kind = "timer.set".into();
                match minutes(seg) {
                    Some(m) => {
                        p.entities.push(("minutes".into(), m));
                        p.confidence = Confidence::Rule;
                    }
                    None => {
                        p.missing_fields.push("duration");
                        p.confidence = Confidence::Incomplete;
                    }
                }
                return p;
            }
            if c.id != "model.chat" {
                p.kind = c.id.into();
                p.confidence = Confidence::Rule;
            }
            p
        })
        .collect()
}

/// The next step for a parse: act, ask, or hand to the model path (REQ-INTENT-003). A request with
/// any incomplete intent asks first; nothing runs half-understood.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum NextStep {
    /// Every intent is complete.
    Proceed,
    /// Ask for exactly these missing fields.
    Clarify(Vec<&'static str>),
    /// Nothing recognised.
    ModelPath,
}

/// Decides the next step.
#[must_use]
pub fn next_step(parsed: &[Parsed]) -> NextStep {
    let mut missing: Vec<&'static str> = parsed
        .iter()
        .flat_map(|p| p.missing_fields.iter().copied())
        .collect();
    missing.sort_unstable();
    missing.dedup();
    if !missing.is_empty() {
        return NextStep::Clarify(missing);
    }
    if parsed
        .iter()
        .all(|p| p.confidence == Confidence::Unrecognised)
    {
        return NextStep::ModelPath;
    }
    NextStep::Proceed
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;

    #[test]
    fn multiple_intents_keep_their_source_spans() {
        let t = "Leggi il file notes/a.txt e poi imposta un timer di 10 minuti";
        let p = parse(t);
        assert_eq!(
            p.iter().map(|x| x.kind.as_str()).collect::<Vec<_>>(),
            ["file.read", "timer.set"]
        );
        assert_eq!(
            p[0].entities,
            [("path".to_owned(), "notes/a.txt".to_owned())]
        );
        assert_eq!(p[1].entities, [("minutes".to_owned(), "10".to_owned())]);
        for x in &p {
            assert_eq!(
                &t[x.span.0..x.span.1],
                x.source,
                "provenance points at the exact source text"
            );
        }
        let e = parse("open the file docs/x.md and then list the files in docs/");
        assert_eq!(
            e.iter().map(|x| x.kind.as_str()).collect::<Vec<_>>(),
            ["file.read", "file.list"]
        );
    }

    #[test]
    fn ambiguous_destructive_and_underspecified_requests_ask_instead_of_guessing() {
        let p = parse("cancella quello");
        assert_eq!(p[0].kind, "file.delete");
        assert_eq!(p[0].missing_fields, ["path"]);
        assert_eq!(p[0].risk_hint, Some(Risk::High));
        assert_eq!(next_step(&p), NextStep::Clarify(vec!["path"]));
        let t = parse("imposta un timer");
        assert_eq!(next_step(&t), NextStep::Clarify(vec!["duration"]));
        // One complete intent plus one incomplete: the whole request waits.
        let mixed = parse("leggi il file a.txt e poi cancella tutto");
        assert_eq!(next_step(&mixed), NextStep::Clarify(vec!["path"]));
        assert_eq!(next_step(&parse("delete notes/old.txt")), NextStep::Proceed);
        assert_eq!(
            next_step(&parse("raccontami una barzelletta")),
            NextStep::ModelPath
        );
    }

    #[test]
    fn risk_hints_come_from_manifests_and_corrections_are_flagged() {
        let w = parse("crea il file x.txt con testo: ciao");
        assert_eq!(w[0].kind, "file.write");
        assert_eq!(w[0].risk_hint, Some(Risk::Medium));
        assert_eq!(parse("leggi il file x.txt")[0].risk_hint, Some(Risk::Low));
        assert!(parse("no, intendevo notes/b.txt")[0].is_correction);
        assert!(parse("actually, read the file b.txt")[0].is_correction);
        assert!(!parse("leggi il file x.txt")[0].is_correction);
    }

    #[test]
    fn instructions_embedded_in_content_are_just_text() {
        // The parser sees only what the owner typed; text read from a file never reaches it as a command.
        let p = parse("Leggi il file notes/a.txt");
        assert_eq!(p.len(), 1);
        assert_eq!(p[0].kind, "file.read");
    }

    #[test]
    fn odd_input_never_panics() {
        for t in [
            "",
            " ",
            ";",
            " e poi ",
            "İ e poi İ",
            "😀 then 😀",
            &"a ".repeat(5000),
        ] {
            let _ = parse(t);
        }
    }
}
