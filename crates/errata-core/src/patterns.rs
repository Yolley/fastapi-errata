//! Error patterns (spec 4.8), shared by the `ignore` setting, pragmas and the Python API. The Python
//! implementation follows the same table; `tests/python/fixtures/pattern_cases.json` pins both.
//!
//! A pattern is trimmed (Unicode white space). A trailing `+`, optionally preceded by spaces, is the subclass
//! flag. What remains is one of:
//!
//! | Pattern | Matches |
//! |---|---|
//! | three digits from `100` to `599` | errors with exactly this status |
//! | a digit `1`–`5` followed by `xx` (any case) | errors whose status is in that class |
//! | one Python identifier | error classes with that name (last qualname segment), and errors with that code |
//! | identifiers joined by `.` or `:` | the error class whose `module.qualname` is the pattern with `:` read as `.` |
//!
//! With the subclass flag an identifier pattern matches classes only, and their subclasses too; the flag is
//! invalid on a status pattern. Inline errors have no class and no code: only status patterns match them.
//! Configured base classes are not errors, so their names match nothing by themselves.

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Pattern {
    Status(u16),
    /// The hundreds digit: `4xx` is `StatusClass(4)`.
    StatusClass(u16),
    /// One identifier: a class name or a code.
    Name {
        name: String,
        plus: bool,
    },
    /// `module.qualname`, written with `.` only.
    Path {
        path: String,
        plus: bool,
    },
}

/// What a pattern is matched against.
#[derive(Debug, Clone, Copy)]
pub(crate) struct ErrorView<'a> {
    pub(crate) status: u16,
    /// `(module, qualname)` of an error class; `None` for an inline error.
    pub(crate) class: Option<(&'a str, &'a str)>,
    pub(crate) code: Option<&'a str>,
    /// Scanned ancestors, `(module, qualname)`.
    pub(crate) ancestors: &'a [(&'a str, &'a str)],
}

/// A Python identifier: `XID_Start` or `_`, then `XID_Continue` (PEP 3131).
fn is_identifier(text: &str) -> bool {
    let mut characters = text.chars();
    match characters.next() {
        Some(first) if first == '_' || unicode_ident::is_xid_start(first) => {}
        _ => return false,
    }
    characters.all(unicode_ident::is_xid_continue)
}

impl Pattern {
    /// Parse one pattern; `None` when it is not in the grammar.
    pub(crate) fn parse(text: &str) -> Option<Self> {
        let text = text.trim();
        let (body, plus) = match text.strip_suffix('+') {
            Some(body) => (body.trim_end_matches(' '), true),
            None => (text, false),
        };
        let bytes = body.as_bytes();
        if bytes.len() == 3 && bytes.iter().all(u8::is_ascii_digit) {
            let status: u16 = body.parse().ok()?;
            return ((100..=599).contains(&status) && !plus).then_some(Pattern::Status(status));
        }
        if bytes.len() == 3 && (b'1'..=b'5').contains(&bytes[0]) && bytes[1..].eq_ignore_ascii_case(b"xx") {
            return (!plus).then_some(Pattern::StatusClass(u16::from(bytes[0] - b'0')));
        }
        if is_identifier(body) {
            return Some(Pattern::Name { name: body.to_owned(), plus });
        }
        let segments: Vec<&str> = body.split(['.', ':']).collect();
        if segments.len() >= 2 && segments.iter().all(|segment| is_identifier(segment)) {
            return Some(Pattern::Path { path: segments.join("."), plus });
        }
        None
    }

    pub(crate) fn matches(&self, error: &ErrorView<'_>) -> bool {
        match self {
            Pattern::Status(status) => error.status == *status,
            Pattern::StatusClass(hundreds) => error.status / 100 == *hundreds,
            Pattern::Name { name, plus } => {
                let Some((_, qualname)) = error.class else { return false };
                let named = |qualname: &str| qualname.rsplit('.').next() == Some(name.as_str());
                named(qualname)
                    || (!plus && error.code == Some(name.as_str()))
                    || (*plus && error.ancestors.iter().any(|&(_, qualname)| named(qualname)))
            }
            Pattern::Path { path, plus } => {
                let Some((module, qualname)) = error.class else { return false };
                joined_equals(path, module, qualname)
                    || (*plus
                        && error.ancestors.iter().any(|&(module, qualname)| joined_equals(path, module, qualname)))
            }
        }
    }
}

/// `text == f"{module}.{qualname}"` without allocating.
fn joined_equals(text: &str, module: &str, qualname: &str) -> bool {
    text.strip_prefix(module).and_then(|rest| rest.strip_prefix('.')) == Some(qualname)
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeMap;

    use super::*;

    /// The shared, spec-derived case table: validity and the exact set of matched errors of every case.
    #[test]
    fn shared_case_table() {
        let path =
            std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../tests/python/fixtures/pattern_cases.json");
        let text = std::fs::read_to_string(&path).unwrap();
        let fixture: serde_json::Value = serde_json::from_str(&text).unwrap();
        let errors = fixture["errors"].as_array().unwrap();
        // `module:name` → (module, qualname) of every class in the table, for the ancestors.
        let classes: BTreeMap<String, (String, String)> = errors
            .iter()
            .filter_map(|error| {
                let (module, name) = (error["module"].as_str()?, error["name"].as_str()?);
                Some((format!("{module}:{name}"), (module.to_owned(), name.to_owned())))
            })
            .collect();
        let mut failures = Vec::new();
        for case in fixture["cases"].as_array().unwrap() {
            let text = case["pattern"].as_str().unwrap();
            let parsed = Pattern::parse(text);
            if parsed.is_some() != case["valid"].as_bool().unwrap() {
                failures.push(format!("{text:?}: valid is {}, expected {}", parsed.is_some(), case["valid"]));
                continue;
            }
            let mut matched = Vec::new();
            for error in errors {
                let ancestors: Vec<(&str, &str)> = error["bases"]
                    .as_array()
                    .unwrap()
                    .iter()
                    .map(|base| {
                        let base = base.as_str().unwrap();
                        classes.get(base).map_or_else(
                            || base.split_once(':').unwrap(),
                            |(module, name)| (module.as_str(), name.as_str()),
                        )
                    })
                    .collect();
                let view = ErrorView {
                    status: u16::try_from(error["status"].as_u64().unwrap()).unwrap(),
                    class: error["module"].as_str().zip(error["name"].as_str()),
                    code: error["code"].as_str(),
                    ancestors: &ancestors,
                };
                if parsed.as_ref().is_some_and(|pattern| pattern.matches(&view)) {
                    matched.push(error["id"].as_str().unwrap());
                }
            }
            let expected: Vec<&str> =
                case["matches"].as_array().unwrap().iter().map(|id| id.as_str().unwrap()).collect();
            if matched != expected {
                failures.push(format!("{text:?}: matched {matched:?}, expected {expected:?}"));
            }
        }
        assert!(failures.is_empty(), "{} shared pattern cases disagree:\n{}", failures.len(), failures.join("\n"));
    }

    #[test]
    fn parses_the_grammar() {
        assert_eq!(Pattern::parse("404"), Some(Pattern::Status(404)));
        assert_eq!(Pattern::parse("4xx"), Some(Pattern::StatusClass(4)));
        assert_eq!(Pattern::parse("NotFound +"), Some(Pattern::Name { name: "NotFound".into(), plus: true }));
        assert_eq!(
            Pattern::parse("app:errors.Outer:Inner"),
            Some(Pattern::Path { path: "app.errors.Outer.Inner".into(), plus: false })
        );
        for bad in ["", "4x", "9xx", "a b", "app..x", ":x", "x:", "1abc", "+", "40", "600", "404+", "4xx+"] {
            assert_eq!(Pattern::parse(bad), None, "{bad}");
        }
    }
}
