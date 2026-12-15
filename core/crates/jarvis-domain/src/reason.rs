//! Deterministic reasoning primitives (REQ-RSN-001..004): exact-rule arithmetic with no model,
//! claims with provenance and contradiction flags, independent verification of "it worked", and
//! hard bounds on iteration and time. Pure.

/// Parses and evaluates `+ - * / % ^` with parentheses and unary minus. Refuses anything else, so
/// it can never execute text. Deterministic: the same input always yields the same output.
pub fn evaluate(expr: &str) -> Result<f64, &'static str> {
    struct P<'a> {
        s: &'a [u8],
        i: usize,
        depth: u32,
    }
    impl P<'_> {
        fn ws(&mut self) {
            while self.s.get(self.i).is_some_and(u8::is_ascii_whitespace) {
                self.i += 1;
            }
        }
        fn peek(&mut self) -> Option<u8> {
            self.ws();
            self.s.get(self.i).copied()
        }
        fn expr(&mut self) -> Result<f64, &'static str> {
            let mut v = self.term()?;
            while let Some(c @ (b'+' | b'-')) = self.peek() {
                self.i += 1;
                let r = self.term()?;
                v = if c == b'+' { v + r } else { v - r };
            }
            Ok(v)
        }
        fn term(&mut self) -> Result<f64, &'static str> {
            let mut v = self.power()?;
            while let Some(c @ (b'*' | b'/' | b'%')) = self.peek() {
                self.i += 1;
                let r = self.power()?;
                v = match c {
                    b'*' => v * r,
                    b'/' => {
                        if r == 0.0 {
                            return Err("division by zero");
                        }
                        v / r
                    }
                    _ => {
                        if r == 0.0 {
                            return Err("division by zero");
                        }
                        v % r
                    }
                };
            }
            Ok(v)
        }
        fn power(&mut self) -> Result<f64, &'static str> {
            let base = self.unary()?;
            if self.peek() == Some(b'^') {
                self.i += 1;
                let e = self.power()?; // right-associative
                return Ok(base.powf(e));
            }
            Ok(base)
        }
        fn unary(&mut self) -> Result<f64, &'static str> {
            match self.peek() {
                Some(b'-') => {
                    self.i += 1;
                    Ok(-self.unary()?)
                }
                Some(b'+') => {
                    self.i += 1;
                    self.unary()
                }
                _ => self.atom(),
            }
        }
        fn atom(&mut self) -> Result<f64, &'static str> {
            if self.peek() == Some(b'(') {
                self.depth += 1;
                if self.depth > 32 {
                    return Err("too deeply nested");
                }
                self.i += 1;
                let v = self.expr()?;
                if self.peek() != Some(b')') {
                    return Err("missing )");
                }
                self.i += 1;
                self.depth -= 1;
                return Ok(v);
            }
            let start = self.i;
            while self
                .s
                .get(self.i)
                .is_some_and(|c| c.is_ascii_digit() || *c == b'.')
            {
                self.i += 1;
            }
            std::str::from_utf8(&self.s[start..self.i])
                .ok()
                .and_then(|t| t.parse().ok())
                .ok_or("expected a number")
        }
    }
    if expr.len() > 200 {
        return Err("expression too long");
    }
    let mut p = P {
        s: expr.as_bytes(),
        i: 0,
        depth: 0,
    };
    let v = p.expr()?;
    if p.peek().is_some() {
        return Err("unexpected text");
    }
    if v.is_finite() {
        Ok(v)
    } else {
        Err("result out of range")
    }
}

/// Finds an arithmetic expression inside a sentence ("quanto fa 12*(3+4)?" -> "12*(3+4)"). Requires at
/// least one operator and one digit; plain numbers and dates are not expressions.
#[must_use]
pub fn extract_expression(text: &str) -> Option<String> {
    let ok = |c: char| c.is_ascii_digit() || " +-*/%^().,x×÷".contains(c);
    let mut best: Option<String> = None;
    let mut cur = String::new();
    for c in text.chars().chain(std::iter::once('\n')) {
        if ok(c) {
            cur.push(c);
            continue;
        }
        let t = cur
            .trim()
            .trim_matches(|c: char| c == '.' || c == ',')
            .trim()
            .to_owned();
        let t = t
            .replace(['x', '×'], "*")
            .replace('÷', "/")
            .replace(',', ".");
        let has_op =
            t.chars().skip(1).any(|c| "+*/%^".contains(c)) || t.chars().skip(1).any(|c| c == '-');
        if has_op
            && t.chars().any(|c| c.is_ascii_digit())
            && t.len() > best.as_ref().map_or(0, String::len)
            && evaluate(&t).is_ok()
        {
            best = Some(t);
        }
        cur.clear();
    }
    best
}

/// Formats a result without float noise (at most 10 decimals, trailing zeros dropped).
#[must_use]
pub fn format_number(v: f64) -> String {
    if (v - v.round()).abs() < 1e-9 && v.abs() < 1e15 {
        return format!("{}", v.round() as i64);
    }
    let s = format!("{v:.10}");
    s.trim_end_matches('0').trim_end_matches('.').to_owned()
}

/// How sure a claim's origin makes it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Category {
    /// Observed by the Core itself (file hash, clock).
    Observed,
    /// Stated by an external source.
    Reported,
    /// Produced by a model.
    ModelGenerated,
}

/// A claim with provenance (REQ-RSN-002). No calibrated probability is attached on purpose.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Claim {
    /// What the claim is about.
    pub subject: String,
    /// What it says.
    pub value: String,
    /// Where it came from.
    pub source: String,
    /// Unix seconds when it was made.
    pub at: i64,
    /// Origin category.
    pub category: Category,
}

/// Result of reconciling claims.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Finding {
    /// Subject.
    pub subject: String,
    /// Distinct values, each with the sources that state it. More than one entry = contradiction.
    pub values: Vec<(String, Vec<String>)>,
    /// Unresolved: sources disagree and nothing Observed settles it.
    pub unresolved: bool,
}

/// Groups claims by subject. Conflicts stay visible; they are resolved only when an `Observed` claim
/// exists for the subject, never by recency or by model confidence.
#[must_use]
pub fn reconcile(claims: &[Claim]) -> Vec<Finding> {
    let mut subjects: Vec<&str> = claims.iter().map(|c| c.subject.as_str()).collect();
    subjects.sort_unstable();
    subjects.dedup();
    subjects
        .into_iter()
        .map(|s| {
            let mut values: Vec<(String, Vec<String>)> = Vec::new();
            for c in claims.iter().filter(|c| c.subject == s) {
                match values.iter_mut().find(|(v, _)| *v == c.value) {
                    Some((_, srcs)) => srcs.push(c.source.clone()),
                    None => values.push((c.value.clone(), vec![c.source.clone()])),
                }
            }
            let observed = claims
                .iter()
                .any(|c| c.subject == s && c.category == Category::Observed);
            Finding {
                subject: s.to_owned(),
                unresolved: values.len() > 1 && !observed,
                values,
            }
        })
        .collect()
}

/// Whether a claimed action result is backed by independent observation (REQ-RSN-003).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Verification {
    /// Claimed and observed state agrees.
    Verified,
    /// Claimed success but nothing was observed.
    Unverified,
    /// Claimed success but the observed state differs.
    Contradicted,
}

/// A tool saying "done" counts only when the observed state matches.
#[must_use]
pub fn verify_action(claimed_success: bool, observed_matches: Option<bool>) -> Verification {
    match (claimed_success, observed_matches) {
        (true, Some(true)) => Verification::Verified,
        (true, None) => Verification::Unverified,
        (true, Some(false)) | (false, Some(true)) => Verification::Contradicted,
        (false, _) => Verification::Unverified,
    }
}

/// Why a bounded run stopped.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Stop {
    /// The step function reported completion.
    Done,
    /// Iteration cap reached: the result is partial.
    StepsExhausted,
    /// Time cap reached: the result is partial.
    TimeExhausted,
}

/// Runs `step` until it returns `true`, or a cap is hit (REQ-RSN-004). `now_ms` is injected so the
/// loop is testable without a clock.
pub fn bounded(
    max_steps: u32,
    max_ms: u64,
    mut now_ms: impl FnMut() -> u64,
    mut step: impl FnMut(u32) -> bool,
) -> (Stop, u32) {
    let start = now_ms();
    for n in 0..max_steps {
        if now_ms().saturating_sub(start) >= max_ms {
            return (Stop::TimeExhausted, n);
        }
        if step(n) {
            return (Stop::Done, n + 1);
        }
    }
    (Stop::StepsExhausted, max_steps)
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;

    #[test]
    fn arithmetic_is_exact_reproducible_and_refuses_code() {
        for (e, v) in [
            ("2+2", 4.0),
            ("12*(3+4)", 84.0),
            ("-3+10/4", -0.5),
            ("2^3^2", 512.0),
            ("10%4", 2.0),
            ("(1+2)*(3+4)", 21.0),
        ] {
            assert_eq!(evaluate(e).unwrap(), v, "{e}");
            assert_eq!(evaluate(e), evaluate(e));
        }
        for bad in [
            "1/0",
            "2+",
            "(1+2",
            "abc",
            "1; rm -rf /",
            "__import__('os')",
            "1e999",
            &"(".repeat(100),
            &"1+".repeat(200),
        ] {
            assert!(evaluate(bad).is_err(), "{bad}");
        }
    }

    #[test]
    fn expressions_are_found_inside_italian_and_english_sentences() {
        assert_eq!(
            extract_expression("quanto fa 12*(3+4)?").as_deref(),
            Some("12*(3+4)")
        );
        assert_eq!(
            extract_expression("what is 7 x 6 ?").as_deref(),
            Some("7 * 6")
        );
        assert_eq!(
            extract_expression("calcola 3,5+1,5").as_deref(),
            Some("3.5+1.5")
        );
        assert_eq!(extract_expression("ci vediamo il 12 alle 5"), None);
        assert_eq!(extract_expression("che ore sono"), None);
        assert_eq!(format_number(4.0), "4");
        assert_eq!(format_number(0.1 + 0.2), "0.3");
        assert_eq!(format_number(1.0 / 3.0), "0.3333333333");
    }

    #[test]
    fn conflicting_sources_stay_distinguishable_and_only_observation_settles_them() {
        let c = |v: &str, s: &str, cat| Claim {
            subject: "capital".into(),
            value: v.into(),
            source: s.into(),
            at: 0,
            category: cat,
        };
        let f = reconcile(&[
            c("Rome", "a", Category::Reported),
            c("Milan", "b", Category::ModelGenerated),
            c("Rome", "c", Category::Reported),
        ]);
        assert_eq!(f.len(), 1);
        assert!(f[0].unresolved);
        assert_eq!(
            f[0].values,
            [
                ("Rome".to_owned(), vec!["a".to_owned(), "c".to_owned()]),
                ("Milan".to_owned(), vec!["b".to_owned()])
            ]
        );
        let g = reconcile(&[
            c("Rome", "a", Category::Reported),
            c("Milan", "b", Category::Observed),
        ]);
        assert!(!g[0].unresolved, "an observation settles it");
        let h = reconcile(&[
            c("Rome", "a", Category::Reported),
            c("Rome", "b", Category::Reported),
        ]);
        assert!(!h[0].unresolved && h[0].values.len() == 1);
    }

    #[test]
    fn success_without_matching_state_is_unverified_or_contradicted() {
        assert_eq!(verify_action(true, Some(true)), Verification::Verified);
        assert_eq!(verify_action(true, None), Verification::Unverified);
        assert_eq!(verify_action(true, Some(false)), Verification::Contradicted);
    }

    #[test]
    fn an_adversarial_loop_reaches_a_bounded_terminal_state() {
        let (stop, n) = bounded(1000, u64::MAX, || 0, |_| false);
        assert_eq!((stop, n), (Stop::StepsExhausted, 1000));
        let mut t = 0;
        let (stop, n) = bounded(
            u32::MAX,
            50,
            || {
                t += 10;
                t
            },
            |_| false,
        );
        assert_eq!(stop, Stop::TimeExhausted);
        assert!(n < 10);
        assert_eq!(bounded(10, 1000, || 0, |i| i == 2), (Stop::Done, 3));
    }
}
