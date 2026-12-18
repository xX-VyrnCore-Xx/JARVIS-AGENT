//! News headlines (read-only connector, ADR-044): the pure parts. No I/O.

/// Titles of the first `n` `<item>` entries of an RSS 2.0 document. CDATA and the five basic entities are handled; markup
/// inside a title is dropped.
#[must_use]
pub fn parse_titles(xml: &str, n: usize) -> Vec<String> {
    let mut out = Vec::new();
    for item in xml.split("<item>").skip(1) {
        let Some(t) = item
            .split("<title>")
            .nth(1)
            .and_then(|r| r.split("</title>").next())
        else {
            continue;
        };
        let t = t.trim();
        let t = t
            .strip_prefix("<![CDATA[")
            .and_then(|r| r.strip_suffix("]]>"))
            .unwrap_or(t);
        let mut clean = String::new();
        let mut inside = false;
        for c in t.chars() {
            match c {
                '<' => inside = true,
                '>' => inside = false,
                _ if !inside && !c.is_control() => clean.push(c),
                _ => {}
            }
        }
        let clean = clean
            .replace("&quot;", "\"")
            .replace("&apos;", "'")
            .replace("&lt;", "<")
            .replace("&gt;", ">")
            .replace("&amp;", "&");
        let clean: String = clean.trim().chars().take(160).collect();
        if !clean.is_empty() {
            out.push(clean);
        }
        if out.len() == n {
            break;
        }
    }
    out
}

/// The text the owner reads.
#[must_use]
pub fn render(titles: &[String], source: &str) -> String {
    let mut out = String::new();
    for t in titles {
        out.push_str(&format!("- {t}\n"));
    }
    out.push_str(&format!("Fonte: {source}."));
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn titles_are_extracted_from_rss() {
        let xml = "<rss><channel><title>Feed</title><item><title><![CDATA[Uno &amp; due]]></title></item>\
                   <item><title>Tre &quot;q&quot; <b>x</b></title></item><item><title></title></item>\
                   <item><title><![CDATA[Quattro]]></title></item></channel></rss>";
        let t = parse_titles(xml, 5);
        assert_eq!(t, ["Uno & due", "Tre \"q\" x", "Quattro"]);
        assert_eq!(parse_titles(xml, 1).len(), 1);
        assert!(parse_titles("not xml", 3).is_empty());
        assert!(render(&t, "ANSA").ends_with("Fonte: ANSA."));
    }
}
