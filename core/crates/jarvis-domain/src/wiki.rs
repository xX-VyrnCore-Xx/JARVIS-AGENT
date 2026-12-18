//! Wikipedia search (read-only connector, ADR-044): the pure parts. No I/O.

use serde_json::Value;

/// Whether `q` is acceptable as a search phrase: letters, digits, spaces and `' - , . ?`.
#[must_use]
pub fn valid_query(q: &str) -> bool {
    let t = q.trim();
    !t.is_empty()
        && t.chars().count() <= 100
        && t.chars()
            .all(|c| c.is_alphanumeric() || matches!(c, ' ' | '\'' | '-' | ',' | '.' | '?'))
}

fn strip_tags(s: &str) -> String {
    let mut out = String::new();
    let mut inside = false;
    for c in s.chars() {
        match c {
            '<' => inside = true,
            '>' => inside = false,
            _ if !inside && !c.is_control() => out.push(c),
            _ => {}
        }
    }
    out.replace("&quot;", "\"")
        .replace("&amp;", "&")
        .replace("&#039;", "'")
        .trim()
        .to_owned()
}

/// Up to three results as `(title, snippet)`.
#[must_use]
pub fn parse_results(json: &str) -> Vec<(String, String)> {
    let Ok(v) = serde_json::from_str::<Value>(json) else {
        return Vec::new();
    };
    let Some(items) = v.pointer("/query/search").and_then(Value::as_array) else {
        return Vec::new();
    };
    items
        .iter()
        .filter_map(|r| {
            let title = strip_tags(r.get("title")?.as_str()?);
            let snippet = strip_tags(r.get("snippet")?.as_str()?);
            (!title.is_empty()).then(|| {
                (
                    title.chars().take(100).collect(),
                    snippet.chars().take(240).collect(),
                )
            })
        })
        .take(3)
        .collect()
}

/// The text the owner reads.
#[must_use]
pub fn render(results: &[(String, String)]) -> String {
    let mut out = String::new();
    for (t, s) in results {
        out.push_str(&format!("- {t}: {s}\n"));
    }
    out.push_str("Fonte: Wikipedia.");
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn queries_and_answers() {
        assert!(valid_query("Alan Turing?"));
        assert!(!valid_query("a&b") && !valid_query("") && !valid_query("x\ny"));
        let j = r#"{"query":{"search":[{"title":"Alan Turing","snippet":"<span class=\"x\">Alan</span> Turing &quot;fu&quot; un matematico"}]}}"#;
        let r = parse_results(j);
        assert_eq!(r.len(), 1);
        assert_eq!(r[0].1, "Alan Turing \"fu\" un matematico");
        assert!(render(&r).ends_with("Fonte: Wikipedia."));
        assert!(parse_results("nope").is_empty());
    }
}
