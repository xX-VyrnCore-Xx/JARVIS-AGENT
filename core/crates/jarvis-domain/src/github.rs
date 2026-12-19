//! GitHub connector (ADR-045): the pure parts. Validation of what the owner (or the model, as a proposal) may name, the
//! text the owner approves, and the parsing of GitHub's answers. No I/O.
//!
//! Every repository the Core touches must belong to the one login the owner configured; a repository, an issue number or a
//! text that does not pass these checks never reaches the network.

use serde_json::Value;

/// A GitHub login or organisation: ASCII letters, digits and single hyphens, 1-39 characters.
#[must_use]
pub fn valid_owner(s: &str) -> bool {
    let b = s.as_bytes();
    !b.is_empty()
        && b.len() <= 39
        && b[0] != b'-'
        && b[b.len() - 1] != b'-'
        && !s.contains("--")
        && b.iter().all(|c| c.is_ascii_alphanumeric() || *c == b'-')
}

/// A repository name: ASCII letters, digits, `-`, `_`, `.`; 1-100 characters; never `.` or `..`.
#[must_use]
pub fn valid_repo_name(s: &str) -> bool {
    !s.is_empty()
        && s.len() <= 100
        && s != "."
        && s != ".."
        && !s.ends_with(".git")
        && s.bytes()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, b'-' | b'_' | b'.'))
}

/// `owner/name`, both parts valid. Returns them.
#[must_use]
pub fn split_slug(s: &str) -> Option<(&str, &str)> {
    let (o, n) = s.split_once('/')?;
    (valid_owner(o) && valid_repo_name(n)).then_some((o, n))
}

/// Whether `slug` names a repository of `owner` (case-insensitive, like GitHub).
#[must_use]
pub fn belongs_to(slug: &str, owner: &str) -> bool {
    split_slug(slug).is_some_and(|(o, _)| o.eq_ignore_ascii_case(owner))
}

/// An issue or pull request number: 1-9 digits, not zero.
#[must_use]
pub fn valid_number(s: &str) -> bool {
    !s.is_empty()
        && s.len() <= 9
        && s.bytes().all(|c| c.is_ascii_digit())
        && s.bytes().any(|c| c != b'0')
}

/// A one-line title: not empty, at most 256 characters, no control characters.
#[must_use]
pub fn valid_title(s: &str) -> bool {
    let t = s.trim();
    !t.is_empty() && t.chars().count() <= 256 && !t.chars().any(char::is_control)
}

/// Free text (a body or a description): at most 8000 characters; newlines and tabs allowed, other control characters not.
#[must_use]
pub fn valid_text(s: &str) -> bool {
    s.chars().count() <= 8000
        && !s
            .chars()
            .any(|c| c.is_control() && !matches!(c, '\n' | '\t' | '\r'))
}

/// `merge` (default), `squash` or `rebase`.
#[must_use]
pub fn merge_method(s: &str) -> Option<&'static str> {
    match s.trim() {
        "" | "merge" => Some("merge"),
        "squash" => Some("squash"),
        "rebase" => Some("rebase"),
        _ => None,
    }
}

/// Whether GitHub says the pull request was merged.
#[must_use]
pub fn merged(json: &str) -> bool {
    serde_json::from_str::<Value>(json)
        .ok()
        .and_then(|v| v.get("merged").and_then(Value::as_bool))
        .unwrap_or(false)
}

/// `private` (default) or `public`.
#[must_use]
pub fn visibility_is_public(s: &str) -> Option<bool> {
    match s.trim() {
        "" | "private" => Some(false),
        "public" => Some(true),
        _ => None,
    }
}

fn clip(s: &str, n: usize) -> String {
    s.chars()
        .filter(|c| !c.is_control() || *c == '\n')
        .take(n)
        .collect()
}

/// The text the owner reads before approving a write. Every field the effect will carry is shown.
#[must_use]
pub fn preview(tool: &str, a: &dyn Fn(&str) -> String) -> Option<String> {
    Some(match tool {
        "github.repo.create" => {
            let public = visibility_is_public(&a("visibility"))?;
            format!(
                "Nuovo repository GitHub\nNome: {}\nVisibilità: {}\nDescrizione: {}\n{}",
                a("name"),
                if public {
                    "PUBBLICO (visibile a tutti)"
                } else {
                    "privato"
                },
                a("description"),
                if public {
                    "Attenzione: chiunque potrà leggerlo.\n"
                } else {
                    ""
                }
            )
        }
        "github.issue.create" => format!(
            "Nuova issue in {}\nTitolo: {}\nTesto:\n{}\n",
            a("repo"),
            a("title"),
            a("body")
        ),
        "github.issue.comment" => format!(
            "Commento su {}#{}\nTesto:\n{}\n",
            a("repo"),
            a("number"),
            a("body")
        ),
        "github.issue.close" => format!(
            "Chiude come risolta l'issue {}#{} (si può riaprire da GitHub)\n",
            a("repo"),
            a("number")
        ),
        "github.pull.merge" => {
            let method = merge_method(&a("method"))?;
            format!(
                "UNISCE la pull request {}#{} nel ramo di destinazione ({method}). Non si annulla da JARVIS (si può solo ripristinare da GitHub)\n",
                a("repo"),
                a("number")
            )
        }
        "github.pull.close" => format!(
            "Chiude senza unire la pull request {}#{} (si può riaprire da GitHub)\n",
            a("repo"),
            a("number")
        ),
        _ => return None,
    })
}

/// Whether the arguments of a GitHub tool are acceptable. `owner` is the configured login.
#[must_use]
pub fn args_ok(tool: &str, owner: &str, a: &dyn Fn(&str) -> String) -> bool {
    let repo = |a: &dyn Fn(&str) -> String| belongs_to(&a("repo"), owner);
    match tool {
        "github.repos.list" => true,
        "github.issues.list" | "github.pulls.list" => repo(a),
        "github.repo.create" => {
            valid_repo_name(&a("name"))
                && valid_text(&a("description"))
                && a("description").chars().count() <= 350
                && !a("description").contains('\n')
                && visibility_is_public(&a("visibility")).is_some()
        }
        "github.issue.create" => repo(a) && valid_title(&a("title")) && valid_text(&a("body")),
        "github.issue.comment" => {
            repo(a)
                && valid_number(&a("number"))
                && !a("body").trim().is_empty()
                && valid_text(&a("body"))
        }
        "github.issue.close" | "github.pull.close" => repo(a) && valid_number(&a("number")),
        "github.pull.merge" => {
            repo(a) && valid_number(&a("number")) && merge_method(&a("method")).is_some()
        }
        _ => false,
    }
}

/// Up to ten of the owner's repositories, one per line.
#[must_use]
pub fn render_repos(json: &str) -> String {
    let Ok(Value::Array(items)) = serde_json::from_str::<Value>(json) else {
        return String::new();
    };
    let lines: Vec<String> = items
        .iter()
        .filter_map(|r| {
            let name = r.get("full_name")?.as_str()?;
            let private = r.get("private").and_then(Value::as_bool).unwrap_or(true);
            Some(format!(
                "{name} ({})",
                if private { "privato" } else { "pubblico" }
            ))
        })
        .take(10)
        .collect();
    if lines.is_empty() {
        "Nessun repository trovato.".to_owned()
    } else {
        format!("Repository più recenti:\n{}", lines.join("\n"))
    }
}

/// Up to ten open issues or pull requests as `#n title`. Issues listings also carry pull requests: with
/// `skip_pulls` those are left out.
#[must_use]
pub fn render_items(json: &str, skip_pulls: bool, what: &str) -> String {
    let Ok(Value::Array(items)) = serde_json::from_str::<Value>(json) else {
        return String::new();
    };
    let lines: Vec<String> = items
        .iter()
        .filter(|i| !(skip_pulls && i.get("pull_request").is_some()))
        .filter_map(|i| {
            let n = i.get("number")?.as_u64()?;
            let t = i.get("title")?.as_str()?;
            Some(format!("#{n} {}", clip(t, 100).replace('\n', " ")))
        })
        .take(10)
        .collect();
    if lines.is_empty() {
        format!("Nessuna {what} aperta.")
    } else {
        format!("{what} aperte:\n{}", lines.join("\n"))
    }
}

/// The address of the thing GitHub answered with, only when it really is on github.com.
#[must_use]
pub fn html_url(json: &str) -> Option<String> {
    let v: Value = serde_json::from_str(json).ok()?;
    let u = v.get("html_url")?.as_str()?;
    (u.starts_with("https://github.com/") && !u.contains(char::is_whitespace)).then(|| u.to_owned())
}

/// The `state` GitHub reports for an issue or pull request.
#[must_use]
pub fn state_of(json: &str) -> Option<String> {
    let v: Value = serde_json::from_str(json).ok()?;
    v.get("state")?.as_str().map(str::to_owned)
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;

    fn args<'a>(p: &'a [(&'a str, &'a str)]) -> impl Fn(&str) -> String + 'a {
        move |n| {
            p.iter()
                .find(|(k, _)| *k == n)
                .map_or(String::new(), |(_, v)| (*v).to_owned())
        }
    }

    #[test]
    fn owners_repos_and_numbers_are_checked_strictly() {
        assert!(
            valid_owner("xX-VyrnCore-Xx")
                && !valid_owner("-a")
                && !valid_owner("a--b")
                && !valid_owner("")
        );
        assert!(
            valid_repo_name("JARVIS-AGENT")
                && valid_repo_name("a.b_c")
                && !valid_repo_name("..")
                && !valid_repo_name("a/b")
        );
        assert!(
            !valid_repo_name("x.git")
                && !valid_repo_name("a b")
                && !valid_repo_name(&"a".repeat(101))
        );
        assert_eq!(split_slug("me/repo"), Some(("me", "repo")));
        assert_eq!(split_slug("me/repo/extra"), None);
        assert!(
            belongs_to("Me/repo", "me")
                && !belongs_to("other/repo", "me")
                && !belongs_to("repo", "me")
        );
        assert!(
            valid_number("12")
                && !valid_number("0")
                && !valid_number("1a")
                && !valid_number("")
                && !valid_number("1234567890")
        );
    }

    #[test]
    fn a_tool_only_accepts_repositories_of_the_configured_owner() {
        let ok = [("repo", "me/x"), ("number", "3")];
        assert!(args_ok("github.issue.close", "me", &args(&ok)));
        let other = [("repo", "evil/x"), ("number", "3")];
        assert!(!args_ok("github.issue.close", "me", &args(&other)));
        let bad_n = [("repo", "me/x"), ("number", "3; rm")];
        assert!(!args_ok("github.pull.close", "me", &args(&bad_n)));
        assert!(
            !args_ok("github.repo.delete", "me", &args(&ok)),
            "there is no delete tool"
        );
    }

    #[test]
    fn repo_creation_is_private_unless_the_owner_says_public_and_sees_it() {
        let p = [("name", "demo"), ("description", "prova")];
        assert!(args_ok("github.repo.create", "me", &args(&p)));
        let text = preview("github.repo.create", &args(&p)).unwrap();
        assert!(text.contains("privato") && !text.contains("PUBBLICO"));
        let q = [("name", "demo"), ("visibility", "public")];
        assert!(
            preview("github.repo.create", &args(&q))
                .unwrap()
                .contains("PUBBLICO")
        );
        let bad = [("name", "demo"), ("visibility", "internal")];
        assert!(!args_ok("github.repo.create", "me", &args(&bad)));
        assert!(preview("github.repo.create", &args(&bad)).is_none());
    }

    #[test]
    fn answers_are_rendered_and_urls_must_be_on_github() {
        let repos = r#"[{"full_name":"me/a","private":true},{"full_name":"me/b","private":false}]"#;
        assert_eq!(
            render_repos(repos),
            "Repository più recenti:\nme/a (privato)\nme/b (pubblico)"
        );
        let issues = r#"[{"number":4,"title":"Bug"},{"number":5,"title":"PR","pull_request":{}}]"#;
        assert_eq!(render_items(issues, true, "Issue"), "Issue aperte:\n#4 Bug");
        assert_eq!(render_items("[]", true, "Issue"), "Nessuna Issue aperta.");
        assert_eq!(
            html_url(r#"{"html_url":"https://github.com/me/a"}"#).as_deref(),
            Some("https://github.com/me/a")
        );
        assert!(html_url(r#"{"html_url":"https://evil.example/me/a"}"#).is_none());
        assert_eq!(state_of(r#"{"state":"closed"}"#).as_deref(), Some("closed"));
    }
}
