//! Tessera lexer.
//!
//! Produces a flat token stream with byte [`Span`]s. Line/column mapping is done
//! by the consumer via [`tessera_diag::SourceFile`]. Newlines are not significant
//! (statements are `;`/`}`-terminated), so they are treated as whitespace.

/// Byte range `[lo, hi)` into the source.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Span {
    pub lo: usize,
    pub hi: usize,
}

impl Span {
    pub fn new(lo: usize, hi: usize) -> Self {
        Span { lo, hi }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Tok {
    // Trivia-free tokens
    Ident,
    Keyword, // text is src[span]; matched against KEYWORDS
    Int,
    Float,
    Str,          // raw slice includes surrounding quotes
    Char,         // raw slice includes surrounding single quotes

    // Arithmetic / bitwise
    Plus,
    Minus,
    Star,
    Slash,
    Percent,
    Amp,
    Pipe,
    Caret,
    Tilde,
    Bang,
    Shl,
    Shr,
    ShlEq,
    ShrEq,

    // Comparison / equality
    Eq,
    EqEq,
    Ne,
    Lt,
    Le,
    Gt,
    Ge,
    AndAnd,
    OrOr,

    // Assignment
    PlusEq,
    MinusEq,
    StarEq,
    SlashEq,
    PercentEq,
    AmpEq,
    PipeEq,
    CaretEq,

    // Punctuation
    Dot,
    DotDot,
    Colon,
    ColonColon,
    Semi,
    Comma,
    Arrow, // ->
    Question,

    // Grouping
    LParen,
    RParen,
    LBracket,
    RBracket,
    LBrace,
    RBrace,

    Eof,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Token {
    pub tok: Tok,
    pub span: Span,
}

impl Token {
    pub fn text<'a>(&self, src: &'a str) -> &'a str {
        &src[self.span.lo..self.span.hi]
    }

    /// Value of a well-formed `Tok::Char`. A byte literal holds exactly one byte.
    pub fn byte_value(&self, src: &str) -> Option<u8> {
        match self.text(src).as_bytes() {
            [b'\'', c, b'\''] if c.is_ascii() && !matches!(c, b'\\' | b'\r' | b'\n' | b'\'') => Some(*c),
            [b'\'', b'\\', c, b'\''] => escaped_byte(*c),
            _ => None,
        }
    }
}

fn escaped_byte(c: u8) -> Option<u8> {
    match c {
        b'n' => Some(b'\n'),
        b'r' => Some(b'\r'),
        b't' => Some(b'\t'),
        b'0' => Some(0),
        b'\\' | b'\'' | b'"' => Some(c),
        _ => None,
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LexError {
    pub span: Span,
    pub message: String,
    pub help: Option<String>,
}

/// Maximum number of source errors to report per file before a final notice.
pub const MAX_ERRORS: usize = 100;
pub const ERRORS_OMITTED: &str = "too many errors in this file, further diagnostics omitted";

pub const KEYWORDS: &[&str] = &[
    "as", "asm", "break", "const", "continue", "else", "enum", "false", "fn", "for", "if", "import",
    "in", "let", "loop", "return", "static", "struct", "true", "type", "var", "while",
];

fn is_keyword(s: &str) -> bool {
    KEYWORDS.contains(&s)
}

struct Lexer<'a> {
    src: &'a str,
    b: &'a [u8],
    i: usize,
    errors: Vec<LexError>,
}

fn is_id_start(c: u8) -> bool {
    c == b'_' || c.is_ascii_alphabetic()
}
fn is_id_continue(c: u8) -> bool {
    c == b'_' || c.is_ascii_alphanumeric()
}

/// UTF-8 sequence length from a lead byte (1 for ASCII/invalid, guaranteeing progress).
#[inline]
fn utf8_len(byte: u8) -> usize {
    if byte < 0x80 {
        1
    } else if byte >> 5 == 0b110 {
        2
    } else if byte >> 4 == 0b1110 {
        3
    } else if byte >> 3 == 0b11110 {
        4
    } else {
        1
    }
}

/// If `pat` occurs at `i`, return the index just past it.
fn eat(b: &[u8], i: usize, pat: &[u8]) -> Option<usize> {
    if b.len() >= i + pat.len() && &b[i..i + pat.len()] == pat {
        Some(i + pat.len())
    } else {
        None
    }
}

fn scan_op(b: &[u8], i: usize) -> Option<(Tok, usize)> {
    use Tok::*;
    // 3-char
    if let Some(j) = eat(b, i, b"<<=") {
        return Some((ShlEq, j));
    }
    if let Some(j) = eat(b, i, b">>=") {
        return Some((ShrEq, j));
    }
    // 2-char
    if let Some(j) = eat(b, i, b"<<") {
        return Some((Shl, j));
    }
    if let Some(j) = eat(b, i, b">>") {
        return Some((Shr, j));
    }
    if let Some(j) = eat(b, i, b"==") {
        return Some((EqEq, j));
    }
    if let Some(j) = eat(b, i, b"!=") {
        return Some((Ne, j));
    }
    if let Some(j) = eat(b, i, b"<=") {
        return Some((Le, j));
    }
    if let Some(j) = eat(b, i, b">=") {
        return Some((Ge, j));
    }
    if let Some(j) = eat(b, i, b"&&") {
        return Some((AndAnd, j));
    }
    if let Some(j) = eat(b, i, b"||") {
        return Some((OrOr, j));
    }
    if let Some(j) = eat(b, i, b"+=") {
        return Some((PlusEq, j));
    }
    if let Some(j) = eat(b, i, b"-=") {
        return Some((MinusEq, j));
    }
    if let Some(j) = eat(b, i, b"*=") {
        return Some((StarEq, j));
    }
    if let Some(j) = eat(b, i, b"/=") {
        return Some((SlashEq, j));
    }
    if let Some(j) = eat(b, i, b"%=") {
        return Some((PercentEq, j));
    }
    if let Some(j) = eat(b, i, b"&=") {
        return Some((AmpEq, j));
    }
    if let Some(j) = eat(b, i, b"|=") {
        return Some((PipeEq, j));
    }
    if let Some(j) = eat(b, i, b"^=") {
        return Some((CaretEq, j));
    }
    if let Some(j) = eat(b, i, b"->") {
        return Some((Arrow, j));
    }
    if let Some(j) = eat(b, i, b"::") {
        return Some((ColonColon, j));
    }
    if let Some(j) = eat(b, i, b"..") {
        return Some((DotDot, j));
    }
    // 1-char
    let c = b[i];
    let single = match c {
        b'+' => Plus,
        b'-' => Minus,
        b'*' => Star,
        b'/' => Slash,
        b'%' => Percent,
        b'&' => Amp,
        b'|' => Pipe,
        b'^' => Caret,
        b'~' => Tilde,
        b'!' => Bang,
        b'<' => Lt,
        b'>' => Gt,
        b'=' => Eq,
        b'.' => Dot,
        b':' => Colon,
        b';' => Semi,
        b',' => Comma,
        b'(' => LParen,
        b')' => RParen,
        b'[' => LBracket,
        b']' => RBracket,
        b'{' => LBrace,
        b'}' => RBrace,
        b'?' => Question,
        _ => return None,
    };
    Some((single, i + 1))
}

impl<'a> Lexer<'a> {
    fn tok(&self, tok: Tok, lo: usize, hi: usize) -> Token {
        Token { tok, span: Span { lo, hi } }
    }

    fn error(&mut self, mut err: LexError) {
        if self.errors.len() > MAX_ERRORS {
            return;
        }
        if self.errors.len() == MAX_ERRORS {
            err.message = ERRORS_OMITTED.into();
            err.help = None;
        }
        self.errors.push(err);
    }

    fn skip_trivia(&mut self) {
        loop {
            let len = self.b.len();
            while self.i < len
                && matches!(self.b[self.i], b' ' | b'\t' | b'\r' | b'\n')
            {
                self.i += 1;
            }
            // line comment
            if self.i + 1 < len && self.b[self.i] == b'/' && self.b[self.i + 1] == b'/' {
                self.i += 2;
                while self.i < len && self.b[self.i] != b'\n' {
                    self.i += 1;
                }
                continue;
            }
            // block comment (non-nested)
            if self.i + 1 < len && self.b[self.i] == b'/' && self.b[self.i + 1] == b'*' {
                let start = self.i;
                self.i += 2;
                let mut closed = false;
                while self.i < len {
                    if self.i + 1 < len && self.b[self.i] == b'*' && self.b[self.i + 1] == b'/' {
                        self.i += 2;
                        closed = true;
                        break;
                    }
                    self.i += 1;
                }
                if !closed {
                    self.error(LexError {
                        span: Span { lo: start, hi: self.i },
                        message: "unterminated block comment".into(),
                        help: None,
                    });
                }
                continue;
            }
            break;
        }
    }

    fn scan_ident(&mut self, start: usize) -> Token {
        while self.i < self.b.len() && is_id_continue(self.b[self.i]) {
            self.i += 1;
        }
        let text = &self.src[start..self.i];
        let kind = if is_keyword(text) { Tok::Keyword } else { Tok::Ident };
        self.tok(kind, start, self.i)
    }

    // Each part of a number (including the exponent) is a fresh run of digits.
    fn scan_digits(&mut self, radix: u32, missing: &'static str) -> Option<&'static str> {
        let start = self.i;
        let mut bad_separator = false;
        while let Some(&c) = self.b.get(self.i) {
            if c == b'_' {
                bad_separator |= self.i == start || self.b[self.i - 1] == b'_';
            } else if !(c as char).is_digit(radix) {
                break;
            }
            self.i += 1;
        }
        if self.i == start {
            Some(missing)
        } else if bad_separator || self.b[self.i - 1] == b'_' {
            Some("numeric separator `_` must be between digits")
        } else {
            None
        }
    }

    fn scan_number(&mut self, start: usize) -> Token {
        let b = self.b;
        let mut kind = Tok::Int;
        let mut error = match &b[start..] {
            [b'0', b'x' | b'X', ..] => {
                self.i += 2;
                self.scan_digits(16, "expected hexadecimal digits after `0x`")
            }
            [b'0', b'b' | b'B', ..] => {
                self.i += 2;
                self.scan_digits(2, "expected binary digits after `0b`")
            }
            _ => {
                let mut error = self.scan_digits(10, "expected decimal digits");
                // Keep `1..8` a range and `1.field` a field access.
                if matches!(&b[self.i..], [b'.', b'0'..=b'9', ..] | [b'.', b'_', b'0'..=b'9', ..]) {
                    kind = Tok::Float;
                    self.i += 1;
                    error = error.or(self.scan_digits(10, "expected fractional digits"));
                }
                if matches!(b.get(self.i), Some(b'e' | b'E')) {
                    kind = Tok::Float;
                    self.i += 1;
                    if matches!(b.get(self.i), Some(b'+' | b'-')) {
                        self.i += 1;
                    }
                    error = error.or(self.scan_digits(10, "expected digits in exponent"));
                }
                error
            }
        };
        // Keep bad digits/suffixes with the number for a single precise diagnostic.
        while self.i < b.len() && is_id_continue(b[self.i]) {
            error.get_or_insert("invalid digit or suffix in numeric literal");
            self.i += 1;
        }
        if let Some(message) = error {
            self.error(LexError { span: Span::new(start, self.i), message: message.into(), help: None });
        }
        self.tok(kind, start, self.i)
    }

    fn scan_quoted(&mut self, start: usize, import_path: bool) -> Token {
        let quote = self.b[start];
        let kind = if quote == b'"' { Tok::Str } else { Tok::Char };
        self.i += 1;
        while self.i < self.b.len() {
            let c = self.b[self.i];
            if c == quote {
                self.i += 1;
                let token = self.tok(kind, start, self.i);
                if kind == Tok::Char && token.byte_value(self.src).is_none() {
                    self.error(LexError {
                        span: token.span,
                        message: "char literal must contain a single byte or a valid escape".into(),
                        help: Some("use double quotes for a UTF-8 string".into()),
                    });
                }
                return token;
            }
            if kind == Tok::Char && matches!(c, b'\r' | b'\n') {
                break;
            }
            if c == b'\\' {
                let escape = self.i;
                self.i += 1;
                let Some(&next) = self.b.get(self.i) else { break };
                self.i += utf8_len(next);
                // Import paths are raw, including Windows path separators.
                if kind == Tok::Str && !import_path && escaped_byte(next).is_none() {
                    self.error(LexError {
                        span: Span::new(escape, self.i),
                        message: format!("unknown string escape `{}`", &self.src[escape..self.i]),
                        help: Some(r"use `\\` for a literal backslash".into()),
                    });
                }
            } else {
                self.i += utf8_len(c);
            }
        }
        let name = if kind == Tok::Str { "string" } else { "char" };
        self.error(LexError {
            span: Span::new(start, self.i),
            message: format!("unterminated {name} literal"),
            help: Some(format!("add a closing {}", quote as char)),
        });
        self.tok(kind, start, self.i)
    }

    fn next_token(&mut self, import_path: bool) -> Token {
        loop {
            self.skip_trivia();
            let start = self.i;
            if self.i >= self.b.len() {
                return self.tok(Tok::Eof, start, start);
            }
            let c = self.b[self.i];
            if is_id_start(c) {
                return self.scan_ident(start);
            }
            if c.is_ascii_digit() {
                return self.scan_number(start);
            }
            if matches!(c, b'"' | b'\'') {
                return self.scan_quoted(start, import_path);
            }
            if let Some((tok, j)) = scan_op(self.b, self.i) {
                self.i = j;
                return self.tok(tok, start, j);
            }
            // Skip one whole scalar, keeping the following token on a UTF-8 boundary.
            self.i += utf8_len(c);
            self.error(LexError {
                span: Span::new(start, self.i),
                message: format!("unexpected character `{}`", &self.src[start..self.i]),
                help: None,
            });
        }
    }
}

/// Tokenize `src` into a stream (terminated by [`Tok::Eof`]) plus any lexical errors.
pub fn tokenize(src: &str) -> (Vec<Token>, Vec<LexError>) {
    let mut lexer = Lexer { src, b: src.as_bytes(), i: 0, errors: Vec::new() };
    let mut toks = Vec::new();
    let mut import_path = false;
    loop {
        let t = lexer.next_token(import_path);
        import_path = t.tok == Tok::Keyword && t.text(src) == "import";
        let is_eof = t.tok == Tok::Eof;
        toks.push(t);
        if is_eof {
            break;
        }
    }
    (toks, lexer.errors)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn kinds(s: &str) -> Vec<Tok> {
        let (toks, errs) = tokenize(s);
        assert!(errs.is_empty(), "unexpected errors: {errs:?}");
        toks.into_iter().filter(|t| t.tok != Tok::Eof).map(|t| t.tok).collect()
    }

    #[test]
    fn empty_is_eof() {
        let (toks, errs) = tokenize("");
        assert!(errs.is_empty());
        assert_eq!(toks.len(), 1);
        assert_eq!(toks[0].tok, Tok::Eof);
    }

    #[test]
    fn idents_and_keywords() {
        assert_eq!(kinds("let x = 1;"), vec![Tok::Keyword, Tok::Ident, Tok::Eq, Tok::Int, Tok::Semi]);
        assert_eq!(kinds("letx"), vec![Tok::Ident]); // keyword prefix is still an ident
        for kw in KEYWORDS {
            assert_eq!(kinds(kw), vec![Tok::Keyword], "keyword {kw} not recognized");
        }
    }

    #[test]
    fn operators_longest_match() {
        assert_eq!(kinds("<<="), vec![Tok::ShlEq]);
        assert_eq!(kinds(">>="), vec![Tok::ShrEq]);
        assert_eq!(kinds("<< >>"), vec![Tok::Shl, Tok::Shr]);
        assert_eq!(kinds("<<= <="), vec![Tok::ShlEq, Tok::Le]);
        assert_eq!(kinds("-> : ::"), vec![Tok::Arrow, Tok::Colon, Tok::ColonColon]);
        assert_eq!(kinds("a::b"), vec![Tok::Ident, Tok::ColonColon, Tok::Ident]);
        assert_eq!(kinds("+= -= *= /= %= &= |= ^="),
            vec![Tok::PlusEq, Tok::MinusEq, Tok::StarEq, Tok::SlashEq, Tok::PercentEq, Tok::AmpEq, Tok::PipeEq, Tok::CaretEq]);
        assert_eq!(kinds("&& || == != <= >="),
            vec![Tok::AndAnd, Tok::OrOr, Tok::EqEq, Tok::Ne, Tok::Le, Tok::Ge]);
    }

    #[test]
    fn integer_literals() {
        assert_eq!(kinds("123 0x1F 0b1010"), vec![Tok::Int, Tok::Int, Tok::Int]);
        assert_eq!(kinds("1_000"), vec![Tok::Int]);
        let (toks, _) = tokenize("0x1F");
        assert_eq!(toks[0].text("0x1F"), "0x1F");
    }

    #[test]
    fn float_literals() {
        assert_eq!(kinds("1.5 2e10 3.14e-2"), vec![Tok::Float, Tok::Float, Tok::Float]);
    }

    #[test]
    fn exponent_signs_and_separators_preserve_tokens() {
        let src = "-1_2.3_4E-5_6+2e+3..0XDe_ad-0B10_01";
        let (tokens, errors) = tokenize(src);
        assert!(errors.is_empty(), "{errors:?}");
        let parts: Vec<_> = tokens.iter().map(|t| (t.tok, t.text(src))).collect();
        assert_eq!(parts, [
            (Tok::Minus, "-"), (Tok::Float, "1_2.3_4E-5_6"), (Tok::Plus, "+"),
            (Tok::Float, "2e+3"), (Tok::DotDot, ".."), (Tok::Int, "0XDe_ad"),
            (Tok::Minus, "-"), (Tok::Int, "0B10_01"), (Tok::Eof, ""),
        ]);
    }

    #[test]
    fn malformed_numbers_report_one_error_and_leave_the_delimiter() {
        for number in [
            "1_", "1__2", "1_.2", "1._2", "1.2_", "1.2__3", "2_e4", "1e", "2E+", "1.2e-",
            "3e_4", "2E+_4", "4e5__6", "7e8_", "1e2e3", "0b", "0B_01", "0b102", "0x",
            "0x_", "0x_G", "0Xff_", "0xF__f", "0x1g", "123abc",
        ] {
            let src = format!("{number};3");
            let (tokens, errors) = tokenize(&src);
            assert_eq!(errors.len(), 1, "{number}: {errors:?}");
            assert_eq!(tokens[0].text(&src), number);
            assert_eq!(tokens[1].tok, Tok::Semi, "{number}");
            assert_eq!(tokens[2].text(&src), "3");
            assert!(errors[0].span.hi <= number.len() && errors[0].span.lo < errors[0].span.hi);
        }
    }

    #[test]
    fn range_vs_float() {
        // `1..8` must be Int DotDot Int, not a float `1.`
        assert_eq!(kinds("1..8"), vec![Tok::Int, Tok::DotDot, Tok::Int]);
        assert_eq!(kinds("0..64"), vec![Tok::Int, Tok::DotDot, Tok::Int]);
    }

    #[test]
    fn comments_are_trivia() {
        assert_eq!(kinds("a // line comment\nb /* block */ c"),
            vec![Tok::Ident, Tok::Ident, Tok::Ident]);
    }

    #[test]
    fn strings_and_escapes() {
        let (toks, errs) = tokenize("\"he\\\"llo\"");
        assert!(errs.is_empty());
        assert_eq!(toks[0].tok, Tok::Str);
    }

    #[test]
    fn unknown_escapes_are_local_to_strings_and_import_paths_are_raw() {
        let src = r#"import "dir\file.ter"; "ok\n\0\\\"" "\λ" "\z" "#;
        let (_, errors) = tokenize(src);
        let invalid: Vec<_> = errors.iter().map(|e| &src[e.span.lo..e.span.hi]).collect();
        assert_eq!(invalid, [r"\λ", r"\z"]);
    }

    #[test]
    fn byte_literals_reject_empty_extra_and_multibyte_characters() {
        for raw in ["''", "'ab'", "'é'", "'🦀'", r"'\z'", r"'\☃'", "'é", "'\\"] {
            let (tokens, errors) = tokenize(raw);
            assert_eq!(errors.len(), 1, "{raw}: {errors:?}");
            assert!(errors[0].message.contains("char") || errors[0].message.contains("escape"));
            assert_eq!(tokens.last().unwrap().span, Span::new(raw.len(), raw.len()));
        }
    }

    #[test]
    fn error_unterminated_string() {
        let (_, errs) = tokenize("\"oops");
        assert_eq!(errs.len(), 1);
        assert!(errs[0].message.contains("unterminated string"));
    }

    #[test]
    fn error_unexpected_char() {
        let (_, errs) = tokenize("1 @ 2");
        assert_eq!(errs.len(), 1);
        assert!(errs[0].message.contains("unexpected character"));
        assert_eq!(errs[0].span.lo, 2);
    }

    #[test]
    fn unexpected_unicode_reports_the_whole_character_and_resumes() {
        let src = "/* ☃ */🎲\"café\"λ+1";
        let (tokens, errs) = tokenize(src);
        assert_eq!(errs.len(), 2);
        for (e, text) in errs.iter().zip(["🎲", "λ"]) {
            assert_eq!(&src[e.span.lo..e.span.hi], text);
            assert!(e.message.contains(text), "{}", e.message);
        }
        assert_eq!(tokens.iter().map(|t| t.text(src)).collect::<Vec<_>>(), ["\"café\"", "+", "1", ""]);
        assert_eq!(tokens.last().unwrap().span, Span::new(src.len(), src.len()));
    }

    #[test]
    fn many_errors_still_produce_the_following_tokens() {
        let src = format!("{}1", "@".repeat(1_000));
        let (tokens, errors) = tokenize(&src);
        assert!(errors.len() < 1_000);
        assert!(errors.last().unwrap().message.contains("omitted"));
        assert_eq!(tokens[0].text(&src), "1");
        assert_eq!(tokens[1].tok, Tok::Eof);
    }

    #[test]
    fn error_unterminated_block_comment() {
        let (_, errs) = tokenize("a /* never ends");
        assert_eq!(errs.len(), 1);
        assert!(errs[0].message.contains("unterminated block comment"));
    }
}
