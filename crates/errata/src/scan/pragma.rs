//! `# errata: ignore` and `# errata: ignore[Pattern, …]` comments (spec 4.8).
//!
//! Only called for files whose bytes contain `errata:`; the comments then come from the parser's token stream,
//! so a string that merely contains the text is never mistaken for a pragma.

use ruff_python_ast::token::{TokenKind, Tokens};
use ruff_text_size::Ranged;

use crate::model::{Diagnostic, DiagnosticKind};
use crate::patterns::Pattern;
use crate::scan::extract::LineIndex;
use crate::scan::facts::{FileFacts, Pragma};

const MARKER: &str = "errata:";

pub(crate) fn scan(source: &str, tokens: &Tokens, lines: &LineIndex, display: &str, facts: &mut FileFacts) {
    for token in &**tokens {
        if token.kind() != TokenKind::Comment {
            continue;
        }
        let Some(text) = source.get(token.range().start().to_usize()..token.range().end().to_usize()) else {
            continue;
        };
        let Some(position) = text.find(MARKER) else { continue };
        let line = lines.line(token.start());
        let (pragma, problems) = parse(&text[position + MARKER.len()..]);
        for problem in problems {
            facts.diagnostics.push(Diagnostic {
                kind: DiagnosticKind::Pattern,
                path: Some(display.to_owned()),
                line: Some(line),
                message: problem,
            });
        }
        if let Some(pragma) = pragma {
            facts.pragmas.push((line, pragma));
        }
    }
    facts.pragmas.sort_by_key(|(line, _)| *line);
    // Two pragmas cannot start on one line (a line has one comment), but stay safe: keep the first.
    facts.pragmas.dedup_by_key(|(line, _)| *line);
}

/// Parse what follows `errata:`. Unparseable patterns are reported and dropped; they match nothing.
pub(crate) fn parse(text: &str) -> (Option<Pragma>, Vec<String>) {
    let mut problems = Vec::new();
    let Some(rest) = text.trim_start().strip_prefix("ignore") else {
        problems.push(format!("unknown errata pragma `{}`", text.trim()));
        return (None, problems);
    };
    let Some(list) = rest.strip_prefix('[') else {
        // `ignore` must end the directive: `# errata: ignore  # other tool` is fine, `ignoreX` is not.
        if rest.chars().next().is_some_and(|character| character.is_alphanumeric() || character == '_') {
            problems.push(format!("unknown errata pragma `{}`", text.trim()));
            return (None, problems);
        }
        return (Some(Pragma::All), problems);
    };
    let Some((inside, _)) = list.split_once(']') else {
        problems.push("unterminated `ignore[` pragma".to_owned());
        return (Some(Pragma::Patterns(Vec::new())), problems);
    };
    let mut patterns = Vec::new();
    for item in inside.split(',') {
        let item = item.trim();
        match Pattern::parse(item) {
            Some(pattern) => patterns.push(pattern),
            None => problems.push(format!("invalid error pattern `{item}`")),
        }
    }
    (Some(Pragma::Patterns(patterns)), problems)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_pragma_forms() {
        assert!(matches!(parse(" ignore"), (Some(Pragma::All), problems) if problems.is_empty()));
        assert!(matches!(parse(" ignore  # noqa"), (Some(Pragma::All), problems) if problems.is_empty()));
        let (pragma, problems) = parse(" ignore[NotFound, 4xx]");
        assert_eq!(problems, Vec::<String>::new());
        assert!(matches!(pragma, Some(Pragma::Patterns(patterns)) if patterns.len() == 2));
        let (pragma, problems) = parse(" ignore[NotFound, bad pattern]");
        assert_eq!(problems.len(), 1);
        assert!(matches!(pragma, Some(Pragma::Patterns(patterns)) if patterns.len() == 1));
        assert!(matches!(parse(" ignore[]"), (Some(Pragma::Patterns(patterns)), problems)
            if patterns.is_empty() && problems.len() == 1));
        assert!(matches!(parse(" frobnicate"), (None, problems) if problems.len() == 1));
        assert!(matches!(parse(" ignored"), (None, problems) if problems.len() == 1));
        assert!(matches!(parse(" ignore[NotFound"), (Some(_), problems) if problems.len() == 1));
    }
}
