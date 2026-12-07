/// What the user typed, after prefixes and filters are pulled out.
///
/// * `= 2 * 3` is the calculator.
/// * `> sleep` searches system commands only.
/// * `ext:pdf report` keeps only files with that extension.
/// * Anything else searches apps, settings, commands, folders and files together.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Query {
    Empty,
    Calc(String),
    Commands(String),
    Search { text: String, ext: Option<String> },
}

impl Query {
    pub fn parse(raw: &str) -> Query {
        let t = raw.trim();
        if t.is_empty() {
            return Query::Empty;
        }
        if let Some(rest) = t.strip_prefix('=') {
            return Query::Calc(rest.trim().to_string());
        }
        if let Some(rest) = t.strip_prefix('>') {
            return Query::Commands(rest.trim().to_string());
        }
        let mut ext = None;
        let mut words = Vec::new();
        for w in t.split_whitespace() {
            match w.strip_prefix("ext:") {
                Some(e) if !e.is_empty() => ext = Some(e.trim_start_matches('.').to_lowercase()),
                _ => words.push(w),
            }
        }
        Query::Search {
            text: words.join(" "),
            ext,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn prefixes() {
        assert_eq!(Query::parse("  "), Query::Empty);
        assert_eq!(Query::parse("= 1+2"), Query::Calc("1+2".into()));
        assert_eq!(Query::parse(">sl"), Query::Commands("sl".into()));
    }

    #[test]
    fn extension_filter() {
        assert_eq!(
            Query::parse("ext:.PDF starfall notes"),
            Query::Search {
                text: "starfall notes".into(),
                ext: Some("pdf".into())
            }
        );
        assert_eq!(
            Query::parse("ext:"),
            Query::Search {
                text: "ext:".into(),
                ext: None
            }
        );
    }
}
