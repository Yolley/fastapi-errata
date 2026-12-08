//! Nesting guard: rejects files whose parse could exhaust a worker's stack, computed from the parser's own lexer.
//!
//! There is no second reading of the source here. The guard drives `ruff_python_parser::lexer` (the lexer the
//! parser itself pulls tokens from; it is iterative, a loop over a cursor with explicit stacks) over the file and
//! bounds, from the real token stream, everything that makes the parser, the AST's recursive `Drop` or our
//! walkers recurse. Measured on this parser (release build, per level; debug builds are 2–2.5× larger):
//!
//! | Recursion | Cost | Bounded by |
//! |---|---|---|
//! | bracket / f-string / t-string level (`(`, `[`, `{`, `f"`, format specs) | ≤ 1.8 KiB per opener | [`MAX_BRACKET_DEPTH`] |
//! | right-recursive operator (`yield`, unary `-`/`+`/`~`, `not`, `await`, `lambda`, `**`, conditional `if`, prefix `*`) | ≤ 1.6 KiB | [`MAX_RIGHT_RECURSIVE`] per logical line |
//! | block level (`Indent`) | 1.2 KiB | [`MAX_INDENT_LEVELS`] |
//! | left-deep chain link (`a + b + …`, `a.b.c…`, `f()()…`, `a[0][0]…`), dropped recursively | 64 B | [`MAX_CHAIN`] per logical line |
//!
//! Worst case of all four at once: 200 × 1.8 KiB + 4 000 × 1.6 KiB + (100 + 1 000) × 1.2 KiB + 100 000 × 64 B ≈ 14 MiB,
//! under a quarter of the 64 MiB worker stack (`pipeline::parse::WORKER_STACK_BYTES`); about 28 MiB in a debug build.
//! Comparisons, `and`/`or`, implicit string concatenation, `elif` chains, decorators and compound statements written on
//! one line are flat in this parser and are not counted.
//!
//! The parser's token stream differs from a standalone lexer's only where the parser asks the lexer to *re-lex*
//! while recovering from a syntax error. The guard accounts for each of those, and rejects a file it cannot
//! account for instead of letting it through:
//!
//! - **A recovered unclosed bracket** (`re_lex_logical_token`) turns the line breaks inside the bracket into
//!   logical lines, which then produce block indentation the standalone lexer never saw. The parser's indentation
//!   levels strictly increase in characters, so the leading whitespace of every line that starts inside brackets
//!   is bounded instead ([`MAX_CONTINUATION_INDENT`] bytes).
//! - **Mismatched closing brackets** (`[)`) close nothing for the guard, while the lexer's nesting count drops: the
//!   parser keeps nesting there. Only an exact match closes a level, so the guard's depth is never below the
//!   parser's.
//! - Re-lexing can move the lexer's f-string state. A replacement field the parser recovers inside ends the
//!   f-string early for the parser, after which text the standalone lexer read as a string literal is code. So
//!   every replacement field is checked on its own: its expression, with the contents of every string and comment
//!   in it blanked (nothing can hide there) and at most [`MAX_FIELD_BYTES`] long (so even that parse is bounded),
//!   must parse without a syntax error, and the rest of the field (`=`, `!r`, `:spec`) must have the shape the
//!   grammar allows. Anything else rejects the file, as does any token showing that the lexer's f-string state
//!   disagrees with the guard's (an unclosed string or a lexical error inside an f-string, an f-string end or
//!   literal part where the guard is in code, a field still open at a logical line end or at the end of file).
//! - A lexer that does not reach the end of the file within a token budget rejects the file.

use ruff_python_ast::StringFlags;
use ruff_python_ast::token::{TokenFlags, TokenKind};
use ruff_python_parser::{Mode, lexer};
use ruff_text_size::{TextRange, TextSize};

/// Opening brackets, f-strings and t-strings open at once: CPython's own tokenizer limit for brackets.
pub(crate) const MAX_BRACKET_DEPTH: usize = 200;
/// Block indentation levels: CPython's own limit.
pub(crate) const MAX_INDENT_LEVELS: u32 = 100;
/// Right-recursive operators per logical line.
pub(crate) const MAX_RIGHT_RECURSIVE: u32 = 4_000;
/// Links of left-deep chains (binary operators, attribute accesses, calls, subscripts) per logical line.
pub(crate) const MAX_CHAIN: u32 = 100_000;
/// Bytes of leading whitespace of a line that starts inside brackets.
pub(crate) const MAX_CONTINUATION_INDENT: u32 = 1_000;
/// Bytes of one replacement field's expression. Its own check parses it, and whatever that parse does, it cannot
/// recurse more than once per byte: 4 KiB × 1.8 KiB ≈ 7 MiB of stack at most.
pub(crate) const MAX_FIELD_BYTES: u32 = 4_096;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Opener {
    Paren,
    Square,
    Curly,
    /// An f-string or t-string.
    Interpolated,
}

/// Where a replacement field is, after its expression.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Phase {
    Expression,
    /// After a debug `=`.
    Debug,
    /// After `!`: the conversion name follows.
    Conversion,
    /// After `!r`.
    Converted,
    /// After the `:` of a format spec: literal parts and nested fields.
    Spec,
}

#[derive(Debug, Clone, Copy)]
struct Field {
    /// `stack` length while the field's own `{` is the innermost level.
    depth: usize,
    /// Just after the `{`.
    start: TextSize,
    /// Where the expression ends (`=`, `!`, `:` or `}`).
    expression_end: Option<TextSize>,
    phase: Phase,
}

/// `Ok` when the file is safe to parse, otherwise the reason it is not.
pub(crate) fn check(source: &str) -> Result<(), String> {
    if u32::try_from(source.len()).is_err() {
        return Err("file is larger than 4 GiB".to_owned());
    }
    let mut lexer = lexer::lex(source, Mode::Module);
    // Every token but `Dedent`, the trailing `Newline` and empty f-string parts consumes at least one byte; the
    // exceptions are bounded by the indentation limit and by the tokens around them.
    let budget = source.len().saturating_mul(3).saturating_add(1024);
    let mut guard = Guard { source, ..Guard::default() };
    for _ in 0..budget {
        let kind = lexer.next_token();
        if kind == TokenKind::EndOfFile {
            return guard.finish();
        }
        guard.token(kind, lexer.current_flags(), lexer.current_range())?;
    }
    Err("the lexer did not reach the end of the file".to_owned())
}

#[derive(Debug, Default)]
struct Guard<'s> {
    source: &'s str,
    stack: Vec<Opener>,
    /// f-strings and t-strings on `stack`.
    interpolations: usize,
    /// Open replacement fields, innermost last.
    fields: Vec<Field>,
    /// Ranges inside the open fields whose text a field check blanks: string contents, literal parts, comments.
    blanks: Vec<TextRange>,
    indent: u32,
    right_recursive: u32,
    chain: u32,
    /// The last token that is not trivia ends an operand: a following `-` or `*` is binary, `(` a call.
    after_operand: bool,
    /// End of the last non-logical line break, until the next token shows how far that line is indented.
    line_break: Option<TextSize>,
}

impl Guard<'_> {
    #[allow(clippy::too_many_lines)] // One arm per token kind; splitting it would only scatter the dispatch.
    fn token(&mut self, kind: TokenKind, flags: TokenFlags, range: TextRange) -> Result<(), String> {
        if let Some(line_break) = self.line_break.take()
            && (range.start() - line_break).to_u32() > MAX_CONTINUATION_INDENT
        {
            return Err(format!(
                "a line inside brackets is indented by more than {MAX_CONTINUATION_INDENT} characters"
            ));
        }
        if !self.fields.is_empty() {
            self.blank(kind, flags, range);
        }
        if self.field_token(kind, range)? {
            self.after_operand = false;
            return Ok(());
        }
        match kind {
            TokenKind::Lpar | TokenKind::Lsqb => {
                if self.after_operand {
                    self.link()?;
                }
                self.open(if kind == TokenKind::Lpar { Opener::Paren } else { Opener::Square })?;
            }
            TokenKind::Lbrace => {
                if self.stack.last() == Some(&Opener::Interpolated) {
                    self.open_field(range)?;
                } else {
                    self.open(Opener::Curly)?;
                }
            }
            TokenKind::FStringStart | TokenKind::TStringStart => {
                self.open(Opener::Interpolated)?;
                self.interpolations += 1;
            }
            TokenKind::Rpar => {
                self.close(Opener::Paren);
            }
            TokenKind::Rsqb => {
                self.close(Opener::Square);
            }
            TokenKind::Rbrace => {
                self.close(Opener::Curly);
            }
            TokenKind::FStringEnd | TokenKind::TStringEnd => {
                if !self.close(Opener::Interpolated) {
                    return Err("an f-string ends where the guard is still inside brackets".to_owned());
                }
                self.interpolations -= 1;
            }
            TokenKind::FStringMiddle | TokenKind::TStringMiddle if self.stack.last() != Some(&Opener::Interpolated) => {
                return Err("f-string text where the guard is inside brackets".to_owned());
            }
            TokenKind::NonLogicalNewline => self.line_break = Some(range.end()),
            TokenKind::Newline => {
                if !self.fields.is_empty() {
                    return Err("an f-string replacement field is still open at the end of a line".to_owned());
                }
                self.end_statement();
            }
            TokenKind::Semi if self.stack.is_empty() => self.end_statement(),
            TokenKind::Indent => {
                self.indent += 1;
                if self.indent > MAX_INDENT_LEVELS {
                    return Err(format!("more than {MAX_INDENT_LEVELS} indentation levels"));
                }
            }
            TokenKind::Dedent => self.indent = self.indent.saturating_sub(1),
            TokenKind::String if flags.is_unclosed() && self.interpolations > 0 => {
                return Err("an unclosed string inside an f-string".to_owned());
            }
            TokenKind::Unknown if self.interpolations > 0 => {
                return Err("a lexical error inside an f-string".to_owned());
            }
            TokenKind::Minus | TokenKind::Plus | TokenKind::Star => {
                if self.after_operand {
                    self.link()?;
                } else {
                    self.right_recursion()?;
                }
            }
            TokenKind::Tilde
            | TokenKind::Not
            | TokenKind::Await
            | TokenKind::Lambda
            | TokenKind::Yield
            | TokenKind::If
            | TokenKind::DoubleStar => self.right_recursion()?,
            TokenKind::Slash
            | TokenKind::DoubleSlash
            | TokenKind::Percent
            | TokenKind::At
            | TokenKind::LeftShift
            | TokenKind::RightShift
            | TokenKind::Amper
            | TokenKind::Vbar
            | TokenKind::CircumFlex
            | TokenKind::Dot => self.link()?,
            _ => {}
        }
        if !kind.is_trivia() {
            self.after_operand = ends_operand(kind);
        }
        Ok(())
    }

    /// Tokens at the top level of the innermost replacement field after its expression. `Ok(true)` when the token
    /// was one of those and is fully handled.
    fn field_token(&mut self, kind: TokenKind, range: TextRange) -> Result<bool, String> {
        let Some(field) = self.fields.last().copied() else { return Ok(false) };
        if self.stack.len() != field.depth || kind.is_trivia() {
            return Ok(false);
        }
        let next = match (field.phase, kind) {
            (_, TokenKind::Rbrace) => {
                self.close_field(field, range.start())?;
                return Ok(true);
            }
            (Phase::Expression, TokenKind::Equal) => Phase::Debug,
            (Phase::Expression | Phase::Debug, TokenKind::Exclamation) => Phase::Conversion,
            (Phase::Expression | Phase::Debug | Phase::Converted, TokenKind::Colon)
            | (Phase::Spec, TokenKind::FStringMiddle | TokenKind::TStringMiddle) => Phase::Spec,
            (Phase::Conversion, TokenKind::Identifier) => Phase::Converted,
            (Phase::Spec, TokenKind::Lbrace) => {
                self.open_field(range)?;
                return Ok(true);
            }
            (Phase::Expression, _) => return Ok(false),
            _ => return Err("an f-string replacement field the guard cannot account for".to_owned()),
        };
        if let Some(open) = self.fields.last_mut() {
            open.expression_end.get_or_insert(range.start());
            open.phase = next;
        }
        Ok(true)
    }

    fn open_field(&mut self, range: TextRange) -> Result<(), String> {
        self.open(Opener::Curly)?;
        self.fields.push(Field {
            depth: self.stack.len(),
            start: range.end(),
            expression_end: None,
            phase: Phase::Expression,
        });
        Ok(())
    }

    /// The field's expression, with strings and comments blanked, must parse on its own.
    fn close_field(&mut self, field: Field, end: TextSize) -> Result<(), String> {
        self.fields.pop();
        self.stack.pop();
        let expression = TextRange::new(field.start, field.expression_end.unwrap_or(end).max(field.start));
        if expression.len().to_u32() > MAX_FIELD_BYTES {
            return Err(format!("an f-string replacement field longer than {MAX_FIELD_BYTES} bytes"));
        }
        let Some(text) = self.source.get(expression.start().to_usize()..expression.end().to_usize()) else {
            return Err("an f-string replacement field the guard cannot read".to_owned());
        };
        let mut bytes = Vec::with_capacity(text.len() + 2);
        bytes.push(b'(');
        bytes.extend_from_slice(text.as_bytes());
        bytes.push(b')');
        for blank in &self.blanks {
            let Some(inside) = blank.intersect(expression) else { continue };
            let from = (inside.start() - expression.start()).to_usize() + 1;
            let to = (inside.end() - expression.start()).to_usize() + 1;
            if let Some(slice) = bytes.get_mut(from..to) {
                slice.fill(b' ');
            }
        }
        if self.fields.is_empty() {
            self.blanks.clear();
        }
        let Ok(text) = String::from_utf8(bytes) else {
            return Err("an f-string replacement field the guard cannot read".to_owned());
        };
        if text[1..text.len() - 1].trim().is_empty() || ruff_python_parser::parse_expression(&text).is_err() {
            return Err("a syntax error inside an f-string replacement field".to_owned());
        }
        Ok(())
    }

    /// Record what a field check blanks: the contents of strings, f-string literal parts, comments.
    fn blank(&mut self, kind: TokenKind, flags: TokenFlags, range: TextRange) {
        let blank = match kind {
            TokenKind::String => {
                let start = range.start() + flags.opener_len();
                let end = if flags.is_unclosed() { range.end() } else { range.end() - flags.closer_len() };
                if start >= end {
                    return;
                }
                TextRange::new(start, end)
            }
            TokenKind::FStringMiddle | TokenKind::TStringMiddle | TokenKind::Comment => range,
            _ => return,
        };
        self.blanks.push(blank);
    }

    fn finish(&self) -> Result<(), String> {
        if self.fields.is_empty() {
            Ok(())
        } else {
            Err("an f-string replacement field is still open at the end of the file".to_owned())
        }
    }

    fn open(&mut self, opener: Opener) -> Result<(), String> {
        self.stack.push(opener);
        if self.stack.len() > MAX_BRACKET_DEPTH {
            return Err(format!("brackets and f-strings nested deeper than {MAX_BRACKET_DEPTH}"));
        }
        Ok(())
    }

    /// Close the innermost level only when it is `opener`: a mismatched closer leaves the parser nested.
    fn close(&mut self, opener: Opener) -> bool {
        if self.stack.last() == Some(&opener) {
            self.stack.pop();
            true
        } else {
            false
        }
    }

    fn right_recursion(&mut self) -> Result<(), String> {
        self.right_recursive += 1;
        if self.right_recursive > MAX_RIGHT_RECURSIVE {
            return Err(format!("more than {MAX_RIGHT_RECURSIVE} nested prefix or right-associative operators"));
        }
        Ok(())
    }

    fn link(&mut self) -> Result<(), String> {
        self.chain += 1;
        if self.chain > MAX_CHAIN {
            return Err(format!("more than {MAX_CHAIN} chained operators in one statement"));
        }
        Ok(())
    }

    fn end_statement(&mut self) {
        self.right_recursive = 0;
        self.chain = 0;
    }
}

/// Tokens after which `-`, `+` and `*` are binary and `(` / `[` are a call or a subscript.
fn ends_operand(kind: TokenKind) -> bool {
    matches!(
        kind,
        TokenKind::Identifier
            | TokenKind::Int
            | TokenKind::Float
            | TokenKind::Complex
            | TokenKind::String
            | TokenKind::FStringEnd
            | TokenKind::TStringEnd
            | TokenKind::Rpar
            | TokenKind::Rsqb
            | TokenKind::Rbrace
            | TokenKind::None
            | TokenKind::True
            | TokenKind::False
            | TokenKind::Ellipsis
            | TokenKind::Match
            | TokenKind::Case
            | TokenKind::Type
    )
}

#[cfg(test)]
pub(crate) mod adversarial {
    /// Inputs that overflowed (or would overflow) a 64 MiB worker without the guard, and inputs at the guard's
    /// limits that must still parse. `(name, source, rejected)`. Everything is generated: nothing is checked in.
    #[allow(clippy::too_many_lines)] // One line per case.
    pub(crate) fn cases() -> Vec<(&'static str, String, bool)> {
        const N: usize = 50_000;
        let parens = format!("{}1{}", "(".repeat(N), ")".repeat(N));
        let open = "(".repeat(N);
        let triple = "\"\"\"";
        let mut cases = vec![
            // Safety review: a lone `\r` ends a line (and a comment, and a single-quoted string) for the lexer.
            ("cr_comment", format!("# hi\rx = {parens}\r"), true),
            ("cr_minimal", format!("# \r{}", "(".repeat(40_000)), true),
            ("cr_string", format!("x = 'a\ry = {parens}\rz = 'b'\n"), true),
            ("cr_unary", format!("# c\rx = {}1\r", "-".repeat(200_000)), true),
            ("crlf_comment", format!("# c\r\nx = {parens}\r\n"), true),
            ("formfeed_comment", format!("# c\x0c\rx = {parens}\n"), true),
            ("backslash_paren", format!("x = {}1{}\n", "\\(".repeat(N), ")".repeat(N)), true),
            // Safety review: a stray closer inside an f-string replacement field.
            ("fstr_desync", format!("x = f\"{{)\" + {parens}\n"), true),
            ("fstr_desync2", format!("x = f'{{]' + {parens}\n"), true),
            ("fstr_small", format!("x = f\"{{)\" + {}", "(".repeat(40_000)), true),
            ("tstr_desync", format!("x = t\"{{)\" + {parens}\n"), true),
            // The parser recovers inside a field and leaves the f-string early: the string after it is code.
            ("fstr_recover_lambda", format!("x = f{triple}{{lambda a def{triple}{open}1{triple}\n"), true),
            ("fstr_recover_list", format!("x = f{triple}{{[a def ]{triple}{open}1{triple}\n"), true),
            ("fstr_raw_spec", format!("x = f\"{{test!r\"\n{parens}\n"), true),
            ("fstr_unclosed_string", format!("x = f'{{'\n}}{open}'\n"), true),
            ("fstr_open_at_eof", format!("x = f{triple}{{a\n{parens}"), true),
            // Mismatched closers: the lexer's nesting drops, the parser keeps nesting.
            ("mismatch", format!("x = {}1\n", "[)".repeat(N)), true),
            ("mismatch_lines", "x = [)\n".repeat(N), true),
            // Recovered unclosed brackets turn bracketed lines into indented blocks.
            (
                "relex_indent",
                {
                    let mut source = String::from("x = (\n");
                    for level in 1..1_100 {
                        source.push_str(&" ".repeat(level));
                        source.push_str("if a:\n");
                    }
                    source.push_str(")\n");
                    source
                },
                true,
            ),
            // Right-recursive and chain limits.
            ("unary", format!("x = {}1\n", "-".repeat(N)), true),
            ("not", format!("x = {}1\n", "not ".repeat(N)), true),
            ("await", format!("async def f():\n    x = {}1\n", "await ".repeat(N)), true),
            ("lambda", format!("x = {}1\n", "lambda: ".repeat(N)), true),
            ("pow", format!("x = {}1\n", "a ** ".repeat(N)), true),
            ("conditional", format!("x = {}1\n", "a if b else ".repeat(N)), true),
            ("yield", format!("def f():\n    x = {}1\n", "yield ".repeat(N)), true),
            ("star", format!("x = [{}a]\n", "*".repeat(N)), true),
            ("chain_add", format!("x = {}a\n", "a + ".repeat(150_000)), true),
            ("chain_attr", format!("x = a{}\n", ".b".repeat(150_000)), true),
            ("chain_call", format!("x = f{}\n", "()".repeat(150_000)), true),
            ("chain_subscript", format!("x = a{}\n", "[0]".repeat(150_000)), true),
            ("fstring_nesting", format!("x = {}1{}\n", "f'{".repeat(150), "}'".repeat(150)), true),
            ("format_spec_nesting", format!("x = f'{}{}'\n", "{a:".repeat(250), "}".repeat(250)), true),
            ("dict_nesting", format!("x = {}1{}\n", "{1:".repeat(N), "}".repeat(N)), true),
            (
                "pattern_nesting",
                format!("match x:\n    case {}1{}:\n        pass\n", "[".repeat(N), "]".repeat(N)),
                true,
            ),
            ("field_too_long", format!("x = f'{{{}a}}'\n", "a + ".repeat(2_000)), true),
            ("lexer_garbage", "\u{0}\u{1}$?`".repeat(N), false),
            // Valid code the guard must let through, also with old-Mac line endings and multi-line fields.
            ("cr_only_code", "def f(x):\r    if x:\r        return -x\r    return f'{x!r:>{10}}'\r".repeat(100), false),
            ("multiline_field", "x = f'''{\n    a(\n        b,  # c\n    )\n}'''\n".to_owned(), false),
            ("debug_field", "x = f'{a = !r:^{w}}' + t'{b}' + f'{x:{y}.{z}}' + f\"{d['k']!s}\"\n".to_owned(), false),
            ("comment_parens", format!("x = 1  # {}\n", "(".repeat(N)), false),
            ("string_parens", format!("x = '{}'\n", "(".repeat(N)), false),
        ];
        // Everything at its limit at once, inside a function: must parse within the worker stack.
        let mut worst = String::from("async def f():\n");
        let mut indent = 4;
        for _ in 1..super::MAX_INDENT_LEVELS {
            worst.push_str(&" ".repeat(indent));
            worst.push_str("if a:\n");
            indent += 1;
        }
        let depth = super::MAX_BRACKET_DEPTH - 1;
        let right = super::MAX_RIGHT_RECURSIVE as usize - 1;
        let chain = super::MAX_CHAIN as usize - 1;
        worst.push_str(&" ".repeat(indent));
        worst.push_str(&"(".repeat(depth));
        worst.push_str(&"yield ".repeat(right));
        worst.push('a');
        worst.push_str(&".b".repeat(chain));
        worst.push_str(&")".repeat(depth));
        worst.push('\n');
        cases.push(("all_limits_at_once", worst, false));
        cases
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ordinary_code_passes() {
        let source = r#"
import os

def f(x: int = -1) -> int:
    """Docstring with ((( brackets."""
    y = f"{x:>10} {{literal}} {g(x)['k']}" + 'it''s' + r"\d("
    if not x:
        return -x ** -2
    return [i for i in range(10) if i % 2]  # comment (((
"#;
        assert_eq!(check(source), Ok(()));
    }

    #[test]
    fn deep_brackets_are_rejected() {
        let source = format!("x = {}1{}\n", "(".repeat(201), ")".repeat(201));
        assert!(check(&source).is_err());
        let source = format!("x = {}1{}\n", "(".repeat(200), ")".repeat(200));
        assert_eq!(check(&source), Ok(()));
    }

    #[test]
    fn brackets_inside_fstring_fields_count() {
        let inner = format!("{}1{}", "(".repeat(250), ")".repeat(250));
        let source = format!("x = f\"{{{inner}}}\"\n");
        assert!(check(&source).is_err());
        // Brackets in plain strings and comments do not.
        let source = format!("x = \"{}\"  # {}\n", "(".repeat(1000), "[".repeat(1000));
        assert_eq!(check(&source), Ok(()));
    }

    #[test]
    fn prefix_operator_chains_are_rejected() {
        let source = format!("x = {}1\n", "-".repeat(5_000));
        assert!(check(&source).is_err());
        let source = format!("x = {}1\n", "not ".repeat(5_000));
        assert!(check(&source).is_err());
        // Binary chains of moderate length are fine; counters reset per logical line.
        let source = format!("x = {}1\n", "a - ".repeat(20_000));
        assert_eq!(check(&source), Ok(()));
        let source = "x = -1\n".repeat(20_000);
        assert_eq!(check(&source), Ok(()));
    }

    #[test]
    fn long_chains_are_rejected() {
        let source = format!("x = {}a\n", "a + ".repeat(150_000));
        assert!(check(&source).is_err());
        let source = format!("x = a{}\n", ".b".repeat(150_000));
        assert!(check(&source).is_err());
    }

    #[test]
    fn deep_indentation_is_rejected() {
        let mut source = String::new();
        for level in 0..120 {
            source.push_str(&"\t".repeat(level));
            source.push_str("if x:\n");
        }
        assert!(check(&source).is_err());
        let mut source = String::new();
        for level in 0..50 {
            source.push_str(&" ".repeat(level));
            source.push_str("if x:\n");
        }
        source.push_str(&" ".repeat(50));
        source.push_str("pass\n");
        assert_eq!(check(&source), Ok(()));
    }

    #[test]
    fn adversarial_inputs() {
        for (name, source, rejected) in adversarial::cases() {
            assert_eq!(check(&source).is_err(), rejected, "{name}: {:?}", check(&source));
        }
    }

    #[test]
    fn garbage_does_not_panic() {
        let bytes: Vec<u8> = (0..=255u8).cycle().take(10_000).collect();
        let _ = check(&String::from_utf8_lossy(&bytes));
        for source in ["f'{", "'''", "\\", "}}}}))))", "f'{x!r'", "f'{'\n}'", "\r\r\r", "\x0c(\x0c", "t'{a:{b:{"] {
            let _ = check(source);
        }
    }
}

#[cfg(test)]
mod survey {
    /// `ERRATA_GUARD_SURVEY=dir cargo test --release -p errata guard_survey -- --ignored --nocapture`
    #[test]
    #[ignore = "survey tool"]
    fn guard_survey() {
        let Some(root) = std::env::var_os("ERRATA_GUARD_SURVEY") else { return };
        let mut stack = vec![std::path::PathBuf::from(root)];
        let (mut files, mut rejected) = (0, 0);
        while let Some(dir) = stack.pop() {
            let Ok(entries) = std::fs::read_dir(&dir) else { continue };
            for entry in entries.flatten() {
                let path = entry.path();
                let Ok(kind) = entry.file_type() else { continue };
                if kind.is_dir() {
                    stack.push(path);
                } else if path.extension().is_some_and(|e| e == "py") {
                    let Ok(text) = std::fs::read_to_string(&path) else { continue };
                    files += 1;
                    if let Err(reason) = super::check(&text) {
                        rejected += 1;
                        println!("{}: {reason}", path.display());
                    }
                }
            }
        }
        println!("{files} files, {rejected} rejected");
    }
}
