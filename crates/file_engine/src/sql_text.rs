//! Lexical SQL helpers: tokenizing, statement splitting and identifier quoting.
//!
//! The tokenizer follows each engine's own lexical rules, byte for byte where
//! they matter for finding statement boundaries and the first keyword of a
//! statement. It does not parse SQL. Where the rules differ, they are:
//!
//! | | DuckDB | PostgreSQL | MySQL, MariaDB | SQLite |
//! | --- | --- | --- | --- | --- |
//! | spaces | ASCII, and the Unicode spaces DuckDB turns into spaces | ASCII | ASCII | ASCII but `\v` |
//! | other bytes from 0x80 | word bytes | name bytes | name bytes | name bytes |
//! | `'…'` | doubled `''` | doubled `''`, continued after a newline | doubled `''` and `\'` | doubled `''` |
//! | `"…"` | name | name | string, like `'…'` | name |
//! | `` `…` `` | name | operator | name | name |
//! | `[…]` | operators | operators | operators | name |
//! | `E'…'` | backslash escapes | backslash escapes | – | – |
//! | `$tag$…$tag$` | text | text | – | `$name(…)` parameter |
//! | `/* */` | nested | nested | not nested; `/*!…*/`, `/*M!…*/` are code | not nested |
//! | `--` | to CR or LF | to CR or LF | before a space or control character, to LF | to LF |
//! | `#` | operator | operator | comment to LF | parameter |
//!
//! DuckDB's rules are those of its own tokenizer (DuckDB 2.0, the PEG
//! parser), including the pass that replaces some Unicode spaces with ASCII
//! spaces before it reads the text. MariaDB's `/*M!` comments are read as
//! code on every MySQL-family connection, because a connection set up as
//! MySQL can reach a MariaDB server.
//!
//! Some readings depend on server settings that the text does not show
//! (PostgreSQL's `standard_conforming_strings`, MySQL's `NO_BACKSLASH_ESCAPES`
//! and `ANSI_QUOTES`). Guards that must not be fooled by a lexical difference
//! therefore also ask the engine itself:
//! [`crate::analytics::check_single_statement`] for DuckDB, and a server-side
//! prepare of every statement for PostgreSQL and MySQL. The shared test
//! vectors are in `testdata/sql_lexing_vectors.json`.

/// The SQL dialect whose lexical rules apply.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Dialect {
    #[default]
    DuckDb,
    Postgres,
    /// MySQL and MariaDB.
    MySql,
    Sqlite,
}

/// What a token is.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TokenKind {
    Space,
    LineComment,
    BlockComment,
    /// A string literal: `'…'` (and `"…"` on MySQL).
    Str,
    /// `E'…'` on DuckDB and PostgreSQL: backslash escapes apply.
    EscapeStr,
    /// `$tag$…$tag$` on DuckDB and PostgreSQL.
    DollarStr,
    /// A quoted name: `"…"`, `` `…` `` or `[…]` as the dialect allows.
    QuotedIdent,
    /// A keyword or bare name.
    Word,
    Number,
    Semicolon,
    Open,
    Close,
    /// Any other character, including MySQL's `/*!` and `*/` around
    /// executable comments (their content is code), and SQLite parameters.
    Other,
}

/// A token: its kind, its byte range in the text, and whether a quote or
/// comment that it opens is closed.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Token {
    pub kind: TokenKind,
    pub start: usize,
    pub end: usize,
    pub closed: bool,
}

impl Token {
    pub fn text<'a>(&self, sql: &'a str) -> &'a str {
        &sql[self.start..self.end]
    }

    /// Spaces and comments.
    pub fn is_trivia(&self) -> bool {
        matches!(
            self.kind,
            TokenKind::Space | TokenKind::LineComment | TokenKind::BlockComment
        )
    }
}

/// Split `sql` into tokens. Unclosed quotes and comments run to the end of
/// the text and are marked `closed: false`.
pub fn tokenize(sql: &str, dialect: Dialect) -> Vec<Token> {
    let mut tokens = match dialect {
        Dialect::DuckDb => duckdb::tokenize(sql.as_bytes()),
        Dialect::Postgres | Dialect::MySql | Dialect::Sqlite => {
            server::tokenize(sql.as_bytes(), dialect)
        }
    };
    // The lexers split only at ASCII bytes, so every boundary is a character
    // boundary; this keeps `Token::text` safe should one ever not be.
    for t in &mut tokens {
        while !sql.is_char_boundary(t.start) {
            t.start -= 1;
        }
        while !sql.is_char_boundary(t.end) {
            t.end += 1;
        }
    }
    tokens
}

/// Find the end of a quoted token whose opening quote ends before `from`.
/// A doubled `q` is an escaped quote; with `backslash`, `\` escapes the
/// next byte. Returns the end and whether the quote was closed.
fn scan_quoted(s: &[u8], from: usize, q: u8, backslash: bool) -> (usize, bool) {
    let mut j = from;
    while j < s.len() {
        let c = s[j];
        if backslash && c == b'\\' && j + 1 < s.len() {
            j += 2;
        } else if c == q {
            if s.get(j + 1) == Some(&q) {
                j += 2;
            } else {
                return (j + 1, true);
            }
        } else {
            j += 1;
        }
    }
    (s.len(), false)
}

/// The end of a `$marker$…$marker$` string whose opener ends before `from`.
fn scan_dollar(s: &[u8], from: usize, marker: &[u8]) -> (usize, bool) {
    let mut j = from;
    while j < s.len() {
        if s[j] == b'$'
            && s[j + 1..].starts_with(marker)
            && s.get(j + 1 + marker.len()) == Some(&b'$')
        {
            return (j + 2 + marker.len(), true);
        }
        j += 1;
    }
    (s.len(), false)
}

/// A nested (or, without `nested`, plain) block comment starting at `i`.
fn scan_block_comment(s: &[u8], i: usize, nested: bool) -> (usize, bool) {
    let mut j = i + 2;
    let mut depth = 1;
    while j < s.len() {
        if s[j] == b'*' && s.get(j + 1) == Some(&b'/') {
            j += 2;
            depth -= 1;
            if depth == 0 {
                return (j, true);
            }
        } else if nested && s[j] == b'/' && s.get(j + 1) == Some(&b'*') {
            j += 2;
            depth += 1;
        } else {
            j += 1;
        }
    }
    (s.len(), false)
}

fn single_char_kind(c: u8) -> TokenKind {
    match c {
        b';' => TokenKind::Semicolon,
        b'(' => TokenKind::Open,
        b')' => TokenKind::Close,
        _ => TokenKind::Other,
    }
}

/// DuckDB's tokenizer (`src/parser/peg/tokenizer/base_tokenizer.cpp` and
/// `Parser::StripUnicodeSpaces` in DuckDB 2.0.1).
mod duckdb {
    use super::{Token, TokenKind, scan_block_comment, scan_dollar, scan_quoted, single_char_kind};

    /// `StringUtil::CharacterIsSpace`.
    fn is_space(c: u8) -> bool {
        matches!(c, b' ' | b'\t' | b'\n' | 0x0b | 0x0c | b'\r')
    }

    /// `StringUtil::CharacterIsOperator`: ASCII punctuation but `_`.
    fn is_punct(c: u8) -> bool {
        c.is_ascii_punctuation() && c != b'_'
    }

    /// `Tokenizer::IsSingleByteOperator`.
    fn is_single_byte_operator(c: u8) -> bool {
        matches!(
            c,
            b'(' | b')' | b'{' | b'}' | b'[' | b']' | b',' | b':' | b'?' | b'$' | b'#'
        )
    }

    /// Bytes that continue a word: letters, digits, `_`, `$`, control
    /// characters and every byte from 0x80.
    fn continues_word(c: u8) -> bool {
        c == b'$' || (!is_single_byte_operator(c) && !is_punct(c) && !is_space(c))
    }

    fn is_dollar_tag_byte(c: u8) -> bool {
        c.is_ascii_alphanumeric() || c == b'_' || c >= 0x80
    }

    fn is_dollar_tag_first(c: u8) -> bool {
        c.is_ascii_alphabetic() || c == b'_' || c >= 0x80
    }

    /// DuckDB replaces these Unicode spaces with ASCII spaces (as many as
    /// they have bytes) before it tokenizes, except where its simple pass
    /// takes them to be inside quotes, dollar quotes or `--` comments.
    /// That pass does not know block comments or E-strings; neither does
    /// this port of it.
    pub(super) fn normalize(q: &[u8]) -> Option<Vec<u8>> {
        if q.is_ascii() {
            return None;
        }
        let n = q.len();
        let mut found: Vec<(usize, usize)> = Vec::new();
        enum State {
            Regular,
            Quotes(u8),
            Dollar(usize, usize),
            Comment,
        }
        let mut state = State::Regular;
        let mut pos = 0;
        'outer: loop {
            match state {
                State::Regular => {
                    while pos + 2 < n {
                        let c = q[pos];
                        if c == 0xC2 && q[pos + 1] == 0xA0 {
                            found.push((pos, 2));
                        }
                        if c == 0xE2 {
                            let (b1, b2) = (q[pos + 1], q[pos + 2]);
                            if (b1 == 0x80 && ((0x80..=0x8B).contains(&b2) || b2 == 0xAF))
                                || (b1 == 0x81 && (b2 == 0x9F || b2 == 0xA0))
                            {
                                found.push((pos, 3));
                            }
                        } else if c == 0xE3 {
                            if q[pos + 1] == 0x80 && q[pos + 2] == 0x80 {
                                found.push((pos, 3));
                            }
                        } else if c == 0xEF {
                            if q[pos + 1] == 0xBB && q[pos + 2] == 0xBF {
                                found.push((pos, 3));
                            }
                        } else if c == b'"' || c == b'\'' {
                            pos += 1;
                            state = State::Quotes(c);
                            continue 'outer;
                        } else if c == b'$'
                            && (q[pos + 1] == b'$' || is_dollar_tag_first(q[pos + 1]))
                        {
                            pos += 1;
                            let start = pos;
                            while pos + 2 < n {
                                if q[pos] == b'$' {
                                    state = State::Dollar(start, pos);
                                    continue 'outer;
                                }
                                if !is_dollar_tag_byte(q[pos]) {
                                    continue 'outer;
                                }
                                pos += 1;
                            }
                            break 'outer;
                        } else if c == b'-' && q[pos + 1] == b'-' {
                            state = State::Comment;
                            continue 'outer;
                        }
                        pos += 1;
                    }
                    break 'outer;
                }
                State::Quotes(quote) => {
                    while pos + 1 < n {
                        if q[pos] == quote {
                            if q[pos + 1] == quote {
                                pos += 2;
                                continue;
                            }
                            pos += 1;
                            state = State::Regular;
                            continue 'outer;
                        }
                        pos += 1;
                    }
                    break 'outer;
                }
                State::Dollar(start, end) => {
                    let tag = &q[start..end];
                    while pos + 2 < n {
                        if q[pos] == b'$'
                            && n - (pos + 1) > tag.len()
                            && q[pos + tag.len() + 1] == b'$'
                            && &q[pos + 1..pos + 1 + tag.len()] == tag
                        {
                            pos += tag.len() + 1;
                            state = State::Regular;
                            continue 'outer;
                        }
                        pos += 1;
                    }
                    break 'outer;
                }
                State::Comment => {
                    while pos < n {
                        if q[pos] == b'\n' || q[pos] == b'\r' {
                            state = State::Regular;
                            continue 'outer;
                        }
                        pos += 1;
                    }
                    break 'outer;
                }
            }
        }
        if found.is_empty() {
            return None;
        }
        let mut out = q.to_vec();
        for (at, len) in found {
            out[at..at + len].fill(b' ');
        }
        Some(out)
    }

    pub(super) fn tokenize(original: &[u8]) -> Vec<Token> {
        let normalized = normalize(original);
        let s: &[u8] = normalized.as_deref().unwrap_or(original);
        let n = s.len();
        let mut out = Vec::new();
        let mut i = 0;
        while i < n {
            let c = s[i];
            let start = i;
            let mut closed = true;
            let kind = if c == b'\'' {
                (i, closed) = scan_quoted(s, i + 1, b'\'', false);
                TokenKind::Str
            } else if c == b'"' || c == b'`' {
                (i, closed) = scan_quoted(s, i + 1, c, false);
                TokenKind::QuotedIdent
            } else if c == b';' {
                i += 1;
                TokenKind::Semicolon
            } else if c == b'$' {
                let close = if i + 1 < n && !s[i + 1].is_ascii_digit() {
                    s[i + 1..]
                        .iter()
                        .position(|&b| b == b'$' || !is_dollar_tag_byte(b))
                        .map(|p| i + 1 + p)
                        .filter(|&p| s[p] == b'$')
                } else {
                    None
                };
                match close {
                    Some(close) => {
                        (i, closed) = scan_dollar(s, close + 1, &s[i + 1..close]);
                        TokenKind::DollarStr
                    }
                    None => {
                        i += 1;
                        TokenKind::Other
                    }
                }
            } else if c == b'-' && s.get(i + 1) == Some(&b'-') {
                i = s[i..]
                    .iter()
                    .position(|&b| b == b'\n' || b == b'\r')
                    .map_or(n, |p| i + p);
                TokenKind::LineComment
            } else if c == b'/' && s.get(i + 1) == Some(&b'*') {
                (i, closed) = scan_block_comment(s, i, true);
                TokenKind::BlockComment
            } else if is_space(c) {
                while i < n && is_space(s[i]) {
                    i += 1;
                }
                TokenKind::Space
            } else if is_single_byte_operator(c) {
                i += 1;
                single_char_kind(c)
            } else if c.is_ascii_digit()
                || (c == b'.' && s.get(i + 1).is_some_and(u8::is_ascii_digit))
            {
                i = number_end(s, i);
                TokenKind::Number
            } else if matches!(c, b'N' | b'n' | b'X' | b'x' | b'E' | b'e' | b'B' | b'b')
                && s.get(i + 1) == Some(&b'\'')
            {
                let escape = matches!(c, b'E' | b'e');
                (i, closed) = scan_quoted(s, i + 2, b'\'', escape);
                if escape {
                    TokenKind::EscapeStr
                } else {
                    TokenKind::Str
                }
            } else if is_punct(c) {
                // Operators, `.` and any other punctuation: one byte each
                // (DuckDB groups operator bytes, which moves no boundary
                // that matters here).
                i += 1;
                TokenKind::Other
            } else {
                i += 1;
                while i < n && continues_word(s[i]) {
                    i += 1;
                }
                TokenKind::Word
            };
            out.push(Token {
                kind,
                start,
                end: i,
                closed,
            });
        }
        out
    }

    /// The end of the number starting at `start` (DuckDB's NUMERIC state).
    fn number_end(s: &[u8], start: usize) -> usize {
        let is_exp = |c: u8| c == b'e' || c == b'E';
        let mut j = start + 1;
        while j < s.len() {
            let c = s[j];
            let prev = s[j - 1];
            let more = c.is_ascii_digit()
                || c == b'.'
                || (c == b'_'
                    && prev.is_ascii_digit()
                    && s.get(j + 1).is_some_and(u8::is_ascii_digit))
                || (is_exp(c)
                    && !is_exp(prev)
                    && (s[start].is_ascii_digit() || prev.is_ascii_digit()))
                || ((c == b'+' || c == b'-') && is_exp(prev));
            if !more {
                while !(s[j - 1].is_ascii_digit() || s[j - 1] == b'.') {
                    j -= 1;
                }
                return j;
            }
            j += 1;
        }
        s.len()
    }
}

/// The lexers of the database servers (PostgreSQL's `scan.l`, MySQL and
/// MariaDB's `sql_lex.cc`, SQLite's `tokenize.c`).
mod server {
    use super::{
        Dialect, Token, TokenKind, scan_block_comment, scan_dollar, scan_quoted, single_char_kind,
    };

    fn is_space(c: u8, d: Dialect) -> bool {
        match d {
            // SQLite reads a vertical tab as an illegal character.
            Dialect::Sqlite => matches!(c, b' ' | b'\t' | b'\n' | 0x0c | b'\r'),
            _ => matches!(c, b' ' | b'\t' | b'\n' | 0x0b | 0x0c | b'\r'),
        }
    }

    fn starts_name(c: u8) -> bool {
        c.is_ascii_alphabetic() || c == b'_' || c >= 0x80
    }

    fn continues_name(c: u8) -> bool {
        c.is_ascii_alphanumeric() || c == b'_' || c == b'$' || c >= 0x80
    }

    /// The end of a `--` or `#` comment starting at `i`.
    fn line_comment_end(s: &[u8], i: usize, d: Dialect) -> usize {
        let ends = |b: u8| b == b'\n' || (d == Dialect::Postgres && b == b'\r');
        s[i..]
            .iter()
            .position(|&b| ends(b))
            .map_or(s.len(), |p| i + p)
    }

    fn is_line_comment(s: &[u8], i: usize, d: Dialect) -> bool {
        match (s[i], d) {
            (b'#', Dialect::MySql) => true,
            (b'-', _) if s.get(i + 1) == Some(&b'-') => {
                // MySQL: only before an ASCII space or control character.
                d != Dialect::MySql
                    || s.get(i + 2)
                        .is_none_or(|&c| c == b' ' || c.is_ascii_control())
            }
            _ => false,
        }
    }

    /// PostgreSQL continues a string literal after whitespace that holds a
    /// newline (`'a'\n'b'` is `'ab'`). Returns where the next part's opening
    /// quote is.
    fn pg_continuation(s: &[u8], from: usize) -> Option<usize> {
        let n = s.len();
        let mut k = from;
        let comment_end = |k: usize| {
            s[k..]
                .iter()
                .position(|&b| b == b'\n' || b == b'\r')
                .map_or(n, |p| k + p)
        };
        loop {
            if k < n && matches!(s[k], b' ' | b'\t' | 0x0b | 0x0c) {
                k += 1;
            } else if s[k..].starts_with(b"--") {
                k = comment_end(k);
            } else {
                break;
            }
        }
        if !(k < n && (s[k] == b'\n' || s[k] == b'\r')) {
            return None;
        }
        k += 1;
        loop {
            if k < n && is_space(s[k], Dialect::Postgres) {
                k += 1;
            } else if s[k..].starts_with(b"--") {
                k = comment_end(k);
                if k == n {
                    return None;
                }
                k += 1;
            } else {
                break;
            }
        }
        (k < n && s[k] == b'\'').then_some(k)
    }

    /// A PostgreSQL string from its opening quote at `quote`, continued
    /// across newlines; `escape` for E-strings.
    fn pg_string(s: &[u8], quote: usize, escape: bool) -> (usize, bool) {
        let mut at = quote;
        loop {
            let (end, closed) = scan_quoted(s, at + 1, b'\'', escape);
            if !closed {
                return (end, false);
            }
            match pg_continuation(s, end) {
                Some(next) => at = next,
                None => return (end, true),
            }
        }
    }

    /// Length of a PostgreSQL `$tag$` opener at `i`, if there is one.
    fn pg_dollar_tag(s: &[u8], i: usize) -> Option<usize> {
        let mut j = i + 1;
        if s.get(j).is_some_and(|&c| starts_name(c)) {
            j += 1;
            while s
                .get(j)
                .is_some_and(|&c| c.is_ascii_alphanumeric() || c == b'_' || c >= 0x80)
            {
                j += 1;
            }
        }
        (s.get(j) == Some(&b'$')).then_some(j + 1 - i)
    }

    /// The end of a SQLite parameter (`$name`, `@name`, `:name`, `#name`,
    /// with TCL's `::` and `(…)` forms) starting at `i`.
    fn sqlite_parameter_end(s: &[u8], i: usize) -> usize {
        let n = s.len();
        let mut j = i + 1;
        let mut name_bytes = 0;
        while j < n {
            let c = s[j];
            if continues_name(c) {
                name_bytes += 1;
                j += 1;
            } else if c == b'(' && name_bytes > 0 {
                j += 1;
                while j < n && !is_space(s[j], Dialect::Sqlite) && s[j] != b')' {
                    j += 1;
                }
                if j < n && s[j] == b')' {
                    j += 1;
                }
                break;
            } else if c == b':' && s.get(j + 1) == Some(&b':') {
                j += 2;
            } else {
                break;
            }
        }
        j
    }

    fn number_end(s: &[u8], start: usize) -> usize {
        let n = s.len();
        let mut i = start;
        while i < n && (s[i].is_ascii_digit() || s[i] == b'_') {
            i += 1;
        }
        if i + 1 < n && s[i] == b'.' && s[i + 1].is_ascii_digit() {
            i += 1;
            while i < n && (s[i].is_ascii_digit() || s[i] == b'_') {
                i += 1;
            }
        }
        // An exponent only when digits follow; otherwise `1E'…'` is the
        // number 1 followed by an escape string, as the engines read it.
        if i < n && (s[i] == b'e' || s[i] == b'E') {
            let digits_at = if matches!(s.get(i + 1), Some(b'+' | b'-')) {
                i + 2
            } else {
                i + 1
            };
            if s.get(digits_at).is_some_and(u8::is_ascii_digit) {
                i = digits_at;
                while i < n && s[i].is_ascii_digit() {
                    i += 1;
                }
            }
        }
        i
    }

    pub(super) fn tokenize(s: &[u8], d: Dialect) -> Vec<Token> {
        let n = s.len();
        let mysql = d == Dialect::MySql;
        let mut out = Vec::new();
        let mut i = 0;
        let mut in_exec_comment = false;
        while i < n {
            let c = s[i];
            let next = s.get(i + 1).copied();
            let start = i;
            let mut closed = true;
            let kind = if is_space(c, d) {
                while i < n && is_space(s[i], d) {
                    i += 1;
                }
                TokenKind::Space
            } else if is_line_comment(s, i, d) {
                i = line_comment_end(s, i, d);
                TokenKind::LineComment
            } else if c == b'/' && next == Some(b'*') {
                let exec = if !mysql {
                    None
                } else if s.get(i + 2) == Some(&b'!') {
                    Some(3)
                } else if s.get(i + 2) == Some(&b'M') && s.get(i + 3) == Some(&b'!') {
                    Some(4)
                } else {
                    None
                };
                if let Some(marker) = exec {
                    // Executable comment: `/*!` or MariaDB's `/*M!`, an
                    // optional version, then code.
                    i += marker;
                    while i < n && s[i].is_ascii_digit() {
                        i += 1;
                    }
                    in_exec_comment = true;
                    TokenKind::Other
                } else {
                    (i, closed) = scan_block_comment(s, i, d == Dialect::Postgres);
                    TokenKind::BlockComment
                }
            } else if c == b'*' && next == Some(b'/') && in_exec_comment {
                in_exec_comment = false;
                i += 2;
                TokenKind::Other
            } else if c == b'\'' || (c == b'"' && mysql) {
                (i, closed) = if d == Dialect::Postgres {
                    pg_string(s, i, false)
                } else {
                    scan_quoted(s, i + 1, c, mysql)
                };
                TokenKind::Str
            } else if c == b'"' || (c == b'`' && matches!(d, Dialect::MySql | Dialect::Sqlite)) {
                (i, closed) = scan_quoted(s, i + 1, c, false);
                TokenKind::QuotedIdent
            } else if c == b'[' && d == Dialect::Sqlite {
                match s[i..].iter().position(|&b| b == b']') {
                    Some(p) => i += p + 1,
                    None => {
                        i = n;
                        closed = false;
                    }
                }
                TokenKind::QuotedIdent
            } else if let Some(len) = (c == b'$' && d == Dialect::Postgres)
                .then(|| pg_dollar_tag(s, i))
                .flatten()
            {
                (i, closed) = scan_dollar(s, i + len, &s[i + 1..i + len - 1]);
                TokenKind::DollarStr
            } else if d == Dialect::Sqlite && matches!(c, b'$' | b'@' | b':' | b'#') {
                i = sqlite_parameter_end(s, i);
                TokenKind::Other
            } else if starts_name(c) {
                i += 1;
                while i < n && continues_name(s[i]) {
                    i += 1;
                }
                if d == Dialect::Postgres
                    && i == start + 1
                    && matches!(c, b'e' | b'E')
                    && s.get(i) == Some(&b'\'')
                {
                    (i, closed) = pg_string(s, i, true);
                    TokenKind::EscapeStr
                } else {
                    TokenKind::Word
                }
            } else if c.is_ascii_digit() {
                i = number_end(s, i);
                TokenKind::Number
            } else {
                i += 1;
                single_char_kind(c)
            };
            out.push(Token {
                kind,
                start,
                end: i,
                closed,
            });
        }
        out
    }
}

/// Quote an identifier for DuckDB/PostgreSQL-style SQL.
pub fn quote_ident(name: &str) -> String {
    format!("\"{}\"", name.replace('"', "\"\""))
}

/// Quote a string literal.
pub fn quote_literal(value: &str) -> String {
    format!("'{}'", value.replace('\'', "''"))
}

/// Split a DuckDB script into statements; see [`split_statements_in`].
pub fn split_statements(sql: &str) -> Vec<String> {
    split_statements_in(sql, Dialect::DuckDb)
}

/// Split a script into statements (without trailing semicolons), following
/// `dialect`'s lexical rules. Empty statements and statements containing
/// only comments are dropped.
pub fn split_statements_in(sql: &str, dialect: Dialect) -> Vec<String> {
    let mut out = Vec::new();
    let mut from = 0;
    let mut has_code = false;
    for t in tokenize(sql, dialect) {
        if t.kind == TokenKind::Semicolon {
            if has_code {
                out.push(sql[from..t.start].trim().to_string());
            }
            from = t.end;
            has_code = false;
        } else if !t.is_trivia() {
            has_code = true;
        }
    }
    if has_code {
        out.push(sql[from..].trim().to_string());
    }
    out
}

/// First keyword of a DuckDB statement; see [`leading_keyword_in`].
pub fn leading_keyword(stmt: &str) -> String {
    leading_keyword_in(stmt, Dialect::DuckDb)
}

/// First keyword of a statement, lower-cased, skipping comments and `(`.
/// Empty when the statement does not start with a word (for example with
/// MySQL's `/*!` executable comment).
pub fn leading_keyword_in(stmt: &str, dialect: Dialect) -> String {
    leading_word(stmt, dialect)
        .map(|t| {
            t.text(stmt)
                .chars()
                .take_while(|c| c.is_ascii_alphabetic())
                .collect::<String>()
                .to_ascii_lowercase()
        })
        .unwrap_or_default()
}

/// The token of the first keyword, after comments and `(`.
pub fn leading_word(stmt: &str, dialect: Dialect) -> Option<Token> {
    tokenize(stmt, dialect)
        .into_iter()
        .find(|t| !t.is_trivia() && t.kind != TokenKind::Open)
        .filter(|t| t.kind == TokenKind::Word)
}

/// Whether the statement produces rows and can safely be wrapped in a
/// `SELECT * FROM (...) LIMIT n` to bound memory.
pub fn is_row_returning(stmt: &str) -> bool {
    matches!(
        leading_keyword(stmt).as_str(),
        "select" | "with" | "from" | "values" | "table"
    )
}

/// The lower-cased words of a statement in order, skipping spaces and
/// comments but not the code inside MySQL executable comments.
pub fn words_in(stmt: &str, dialect: Dialect) -> Vec<String> {
    tokenize(stmt, dialect)
        .into_iter()
        .filter(|t| t.kind == TokenKind::Word)
        .map(|t| t.text(stmt).to_lowercase())
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn splits_respecting_quotes_and_comments() {
        let sql = "SELECT ';' AS a; -- comment; here\nSELECT \"x;y\" FROM t /* ; */;\n\n;  SELECT $$a;b$$";
        let parts = split_statements(sql);
        assert_eq!(parts.len(), 3, "{parts:?}");
        assert_eq!(parts[0], "SELECT ';' AS a");
        assert!(parts[1].ends_with("/* ; */"));
        assert_eq!(parts[2], "SELECT $$a;b$$");
    }

    #[test]
    fn comment_only_statements_are_dropped() {
        assert!(split_statements("-- nothing\n;/* x */;").is_empty());
        assert_eq!(split_statements("select 1").len(), 1);
        assert_eq!(
            split_statements("select 'it''s;fine'")[0],
            "select 'it''s;fine'"
        );
    }

    /// Payloads from the security audit: each hides statements from a
    /// splitter that does not read SQL the way the engine does.
    #[test]
    fn duckdb_and_postgres_rules() {
        // Nested comments: the `'` and `;` are inside the comment.
        let nested = "SELECT 1 AS a /* /* */ ' */ ; COPY (SELECT 'x') TO 'f'; SELECT 2";
        assert_eq!(split_statements(nested).len(), 3);
        assert_eq!(split_statements_in(nested, Dialect::Postgres).len(), 3);
        // SQLite and MySQL do not nest: the first `*/` closes the comment.
        assert_eq!(
            split_statements_in("SELECT 1 /* /* */ ; SELECT 2", Dialect::Sqlite).len(),
            2
        );
        // E-strings take backslash escapes, also straight after a number.
        let e = "SELECT E'\\''; COMMIT; BEGIN READ WRITE; DROP TABLE t; COMMIT; -- '";
        assert_eq!(split_statements_in(e, Dialect::Postgres).len(), 5);
        // After a number too: DuckDB reads one statement (one string) here,
        // where a reader without E-strings sees a hidden DROP.
        let after_number = "SELECT 1E'\\'; DROP TABLE t; --'";
        assert_eq!(split_statements(after_number).len(), 1);
        assert_eq!(split_statements_in(after_number, Dialect::Sqlite).len(), 2);
        // A real exponent is a number, and `name'…'` is not an E-string.
        assert_eq!(split_statements("SELECT 1e5, abe'x\\'; SELECT 2").len(), 2);
        // `$1` is a parameter, not a dollar quote.
        assert_eq!(split_statements("SELECT $1; SELECT $2").len(), 2);
        assert_eq!(split_statements("SELECT $tag$ ; $x$ ; $tag$").len(), 1);
    }

    #[test]
    fn mysql_rules() {
        let m = |s| split_statements_in(s, Dialect::MySql);
        // Backslash escapes in strings.
        let payload =
            "SELECT 'a\\''; COMMIT; SET SESSION TRANSACTION READ WRITE; DROP TABLE t; -- '";
        assert_eq!(m(payload).len(), 4);
        assert_eq!(
            split_statements(payload).len(),
            1,
            "standard SQL reads one string"
        );
        // `#` comments, and `--` only before a space.
        assert_eq!(m("SELECT 1 # ; hidden\n; SELECT 2").len(), 2);
        assert_eq!(m("SELECT 1--1; SELECT 2").len(), 2);
        // Double quotes are strings; backticks are names.
        assert_eq!(m("SELECT \"a\\\";\" ; SELECT `x;y`").len(), 2);
        // Executable comments are code: their `;` splits and they are no keyword.
        assert_eq!(m("/*!50000 SELECT 1; DROP TABLE t */").len(), 2);
        assert_eq!(
            leading_keyword_in("/*!50000 DROP TABLE t */", Dialect::MySql),
            ""
        );
        assert_eq!(
            leading_keyword_in("/* x */ # y\n SELECT 1", Dialect::MySql),
            "select"
        );
        assert!(
            words_in("SELECT 1 INTO/**/OUTFILE 'f'", Dialect::MySql)
                .contains(&"outfile".to_string())
        );
    }

    #[test]
    fn sqlite_rules() {
        let s = |q| split_statements_in(q, Dialect::Sqlite);
        assert_eq!(s("SELECT [a;b], `c;d` FROM t; SELECT 2").len(), 2);
        assert_eq!(s("SELECT 'a\\'; SELECT 2").len(), 2, "no backslash escapes");
    }

    #[test]
    fn tokens_report_unclosed_text() {
        for (sql, d) in [
            ("SELECT 'x", Dialect::DuckDb),
            ("SELECT /* /* */", Dialect::DuckDb),
            ("SELECT $a$ x", Dialect::Postgres),
            ("SELECT `x", Dialect::MySql),
            ("SELECT [x", Dialect::Sqlite),
            ("SELECT E'\\'", Dialect::DuckDb),
        ] {
            let tokens = tokenize(sql, d);
            assert!(tokens.iter().any(|t| !t.closed), "{sql}");
            assert_eq!(tokens.last().map(|t| t.end), Some(sql.len()), "{sql}");
        }
        let t = tokenize("SELECT 'é' -- ü", Dialect::DuckDb);
        assert!(t.iter().all(|t| t.closed));
        assert_eq!(
            t.iter()
                .map(|t| t.text("SELECT 'é' -- ü"))
                .collect::<String>(),
            "SELECT 'é' -- ü"
        );
    }

    #[test]
    fn keywords() {
        assert_eq!(leading_keyword("  -- c\n /* d */ (SELECT 1)"), "select");
        assert_eq!(leading_keyword("/* /* */ */ DROP TABLE t"), "drop");
        assert_eq!(
            leading_keyword("/*€*/WITH a AS (SELECT 1) SELECT 1"),
            "with"
        );
        assert!(is_row_returning("WITH a AS (SELECT 1) SELECT * FROM a"));
        assert!(is_row_returning("FROM 'x.parquet'"));
        assert!(!is_row_returning("CREATE TABLE t AS SELECT 1"));
        assert!(!is_row_returning("DESCRIBE t"));
        assert!(!is_row_returning("/* /* */ SELECT */ DROP TABLE t"));
    }

    /// The shared lexing vectors (`testdata/sql_lexing_vectors.json`).
    #[test]
    fn shared_lexing_vectors() {
        let raw = include_str!("../../../testdata/sql_lexing_vectors.json");
        let doc: serde_json::Value = serde_json::from_str(raw).expect("vectors parse");
        let vectors = doc["vectors"].as_array().expect("vectors");
        assert!(vectors.len() >= 30);
        let mut failures = Vec::new();
        for v in vectors {
            let id = v["id"].as_str().expect("id");
            let sql = v["sql"].as_str().expect("sql");
            let dialect = vector_dialect(v["dialect"].as_str().expect("dialect"));
            let want: Vec<String> = v["statements"]
                .as_array()
                .expect("statements")
                .iter()
                .map(|s| s.as_str().expect("statement").to_string())
                .collect();
            let got = statement_texts(sql, dialect);
            if got != want {
                failures.push(format!("{id}: got {got:?}, want {want:?}"));
            }
            assert_eq!(
                split_statements_in(sql, dialect).len(),
                got.len(),
                "{id}: split and comment-free statements agree"
            );
        }
        assert!(failures.is_empty(), "{}", failures.join("\n"));
    }

    pub(crate) fn vector_dialect(name: &str) -> Dialect {
        match name {
            "duckdb" => Dialect::DuckDb,
            "postgres" => Dialect::Postgres,
            "mysql" | "mariadb" => Dialect::MySql,
            "sqlite" => Dialect::Sqlite,
            other => panic!("unknown dialect {other}"),
        }
    }

    /// Each statement as comment-free text: comments dropped, every run of
    /// spaces and comments between two tokens one space, trimmed.
    pub(crate) fn statement_texts(sql: &str, dialect: Dialect) -> Vec<String> {
        let mut out = Vec::new();
        let mut current = String::new();
        let mut gap = false;
        let mut has_code = false;
        for t in tokenize(sql, dialect) {
            if t.kind == TokenKind::Semicolon {
                if has_code {
                    out.push(current.trim().to_string());
                }
                current.clear();
                gap = false;
                has_code = false;
            } else if t.is_trivia() {
                gap = true;
            } else {
                if gap && !current.is_empty() {
                    current.push(' ');
                }
                gap = false;
                current.push_str(t.text(sql));
                has_code = true;
            }
        }
        if has_code {
            out.push(current.trim().to_string());
        }
        out
    }

    #[test]
    fn quoting() {
        assert_eq!(quote_ident("a\"b"), "\"a\"\"b\"");
        assert_eq!(quote_literal("o'neil"), "'o''neil'");
    }
}
