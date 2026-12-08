//! `code-style = "screaming-snake"`: byte-for-byte `humps.decamelize(name).upper()` (pyhumps 3.8).
//!
//! ```python
//! ACRONYM_RE = re.compile(r"([A-Z\d]+)(?=[A-Z\d]|$)")
//! SPLIT_RE = re.compile(r"([\-_]*[A-Z][^A-Z]*[\-_]*)")
//! def decamelize(s):
//!     if s.isupper() or s.isnumeric(): return s
//!     fixed = ACRONYM_RE.sub(lambda m: m.group(0).title(), s)
//!     return "_".join(part for part in SPLIT_RE.split(fixed) if part).lower()
//! ```
//!
//! The two regular expressions are simulated directly; `\d` is taken as ASCII digits (class names with other
//! Unicode digits do not occur in practice).

/// `humps.decamelize(name).upper()`.
pub(crate) fn screaming_snake(name: &str) -> String {
    decamelize(name).to_uppercase()
}

fn is_upper_or_digit(byte: u8) -> bool {
    byte.is_ascii_uppercase() || byte.is_ascii_digit()
}

/// Python's `str.isupper()`: at least one cased character and no lowercase one.
fn py_isupper(text: &str) -> bool {
    let mut cased = false;
    for character in text.chars() {
        if character.is_lowercase() {
            return false;
        }
        if character.is_uppercase() {
            cased = true;
        }
    }
    cased
}

/// Python's `str.isnumeric()`.
fn py_isnumeric(text: &str) -> bool {
    !text.is_empty() && text.chars().all(char::is_numeric)
}

pub(crate) fn decamelize(name: &str) -> String {
    if py_isupper(name) || py_isnumeric(name) {
        return name.to_owned();
    }
    let fixed = fix_acronyms(name);
    let mut joined = String::with_capacity(fixed.len() + 8);
    for part in split_words(&fixed) {
        if part.is_empty() {
            continue;
        }
        if !joined.is_empty() {
            joined.push('_');
        }
        joined.push_str(part);
    }
    joined.to_lowercase()
}

/// `ACRONYM_RE.sub(lambda m: m.group(0).title(), s)`.
///
/// For every maximal run of `[A-Z0-9]`: a run that reaches the end of the string matches whole; otherwise the
/// lookahead forces the greedy match to give back its last character, so a run of `n >= 2` matches its first
/// `n - 1` characters and a run of one does not match.
fn fix_acronyms(name: &str) -> String {
    let bytes = name.as_bytes();
    let mut out = String::with_capacity(name.len());
    let mut index = 0;
    while index < bytes.len() {
        if !is_upper_or_digit(bytes[index]) {
            // Copy one whole UTF-8 character.
            let width = name[index..].chars().next().map_or(1, char::len_utf8);
            out.push_str(&name[index..index + width]);
            index += width;
            continue;
        }
        let start = index;
        while index < bytes.len() && is_upper_or_digit(bytes[index]) {
            index += 1;
        }
        let matched_end = if index == bytes.len() { index } else { index - 1 };
        if matched_end > start {
            title_ascii(&name[start..matched_end], &mut out);
        }
        out.push_str(&name[matched_end..index]);
    }
    out
}

/// Python's `str.title()` restricted to the ASCII letters and digits the acronym regex matches.
fn title_ascii(text: &str, out: &mut String) {
    let mut previous_cased = false;
    for byte in text.bytes() {
        let character = if previous_cased { byte.to_ascii_lowercase() } else { byte.to_ascii_uppercase() };
        out.push(char::from(character));
        previous_cased = byte.is_ascii_alphabetic();
    }
}

/// `SPLIT_RE.split(fixed)`: the text between matches and the matches themselves, in order.
fn split_words(text: &str) -> Vec<&str> {
    let bytes = text.as_bytes();
    let mut parts = Vec::new();
    let mut last_end = 0;
    let mut position = 0;
    while position < bytes.len() {
        // `[\-_]*` (greedy; giving characters back cannot help `[A-Z]` match a dash or underscore).
        let mut cursor = position;
        while cursor < bytes.len() && matches!(bytes[cursor], b'-' | b'_') {
            cursor += 1;
        }
        if cursor >= bytes.len() || !bytes[cursor].is_ascii_uppercase() {
            position += 1;
            continue;
        }
        cursor += 1;
        // `[^A-Z]*` then `[\-_]*` (the latter always empty: the former already took any dashes).
        while cursor < bytes.len() && !bytes[cursor].is_ascii_uppercase() {
            cursor += 1;
        }
        parts.push(&text[last_end..position]);
        parts.push(&text[position..cursor]);
        last_end = cursor;
        position = cursor;
    }
    parts.push(&text[last_end..]);
    parts
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Ground truth produced by `humps.decamelize(name).upper()` with pyhumps 3.8.
    #[test]
    fn matches_pyhumps() {
        let cases = [
            ("OAuthFailed", "O_AUTH_FAILED"),
            ("HTTPError", "HTTP_ERROR"),
            ("Sha256Mismatch", "SHA256_MISMATCH"),
            ("KYCNotApproved", "KYC_NOT_APPROVED"),
            ("Proxy2FARequired", "PROXY2_FA_REQUIRED"),
            ("Invalid_Name", "INVALID__NAME"),
            ("notFound", "NOT_FOUND"),
            ("X509Error", "X509_ERROR"),
            ("S3UploadFailed", "S3_UPLOAD_FAILED"),
            ("IPBlocked", "IP_BLOCKED"),
            ("UserIDMissing", "USER_ID_MISSING"),
            ("A", "A"),
            ("ABC", "ABC"),
            ("ListingNotFound", "LISTING_NOT_FOUND"),
            ("NotFound", "NOT_FOUND"),
            ("TooManyRequests", "TOO_MANY_REQUESTS"),
        ];
        for (name, expected) in cases {
            assert_eq!(screaming_snake(name), expected, "{name}");
        }
    }

    #[test]
    fn edge_cases_follow_the_regexes() {
        assert_eq!(screaming_snake("GetHTTP"), "GET_HTTP");
        assert_eq!(screaming_snake("_Private"), "_PRIVATE");
        assert_eq!(screaming_snake("123"), "123");
        assert_eq!(screaming_snake("HTTP_ERROR"), "HTTP_ERROR");
        assert_eq!(screaming_snake("already_snake"), "ALREADY_SNAKE");
        assert_eq!(screaming_snake(""), "");
        assert_eq!(decamelize("Foo-Bar"), "foo-_bar");
    }
}
