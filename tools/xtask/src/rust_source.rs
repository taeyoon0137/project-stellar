//! Rust·C 소스 토큰 (XVI.11.8·XVI.11.9, ADR-0144 개정).
//!
//! release 검사가 소스 코드를 읽는 하나뿐인 lexer입니다. 셸 경계 식별자 수집
//! ([`crate::release_inventory::code_identifiers`])이 씁니다.
//!
//! [`tokenize`]는 주석(Rust는 중첩 block 주석)·문자열(basic·raw·byte·C string)·문자 literal·수 literal을 구분해
//! 식별자·lifetime·literal·구두점 토큰으로 나눕니다. 주석은 버리고, 문자열 토큰은 escape를 푼 값을 담습니다. 닫히지
//! 않은 주석·문자열·문자 literal은 오류입니다(fail closed). 문법(항목·표현식)은 해석하지 않습니다.

/// 소스 언어. C는 block 주석이 중첩되지 않고 문자열 접두어(`r`·`b`·`c`)와 lifetime이 없습니다.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Dialect {
    Rust,
    C,
}

/// 토큰 종류.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TokenKind {
    /// 식별자·keyword(`fn`, `mod`도 여기).
    Ident,
    /// raw 식별자(`r#fn`). keyword가 아닙니다.
    RawIdent,
    /// lifetime·label(`'a`).
    Lifetime,
    /// 문자열 literal(basic·raw·byte·C string).
    Str,
    /// 문자 literal(`'x'`, `b'x'`).
    Char,
    /// 수 literal(접미사 포함, `0x1Fu8`).
    Number,
    /// 그 밖의 문자 하나.
    Punct,
}

/// 토큰 하나.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Token {
    pub kind: TokenKind,
    /// 식별자·lifetime은 이름(`'`·`r#` 제외), 문자열·문자 literal은 escape를 푼 값, 그 밖은 원문입니다.
    pub text: String,
    /// 원문 byte 범위.
    pub start: usize,
    pub end: usize,
}

impl Token {
    /// keyword나 식별자 `word`인지(raw 식별자는 keyword가 아님).
    pub fn is_ident(&self, word: &str) -> bool {
        self.kind == TokenKind::Ident && self.text == word
    }

    /// 구두점 `c`인지.
    pub fn is_punct(&self, c: char) -> bool {
        self.kind == TokenKind::Punct && self.text.len() == c.len_utf8() && self.text.starts_with(c)
    }
}

/// lexer 오류.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SourceError {
    pub line: usize,
    pub message: String,
}

impl std::fmt::Display for SourceError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{}행: {}", self.line, self.message)
    }
}

/// 소스를 토큰으로 나눕니다.
pub fn tokenize(source: &str, dialect: Dialect) -> Result<Vec<Token>, SourceError> {
    Lexer {
        source,
        chars: source.char_indices().collect(),
        dialect,
    }
    .run()
}

fn is_ident_start(c: char) -> bool {
    c == '_' || c.is_alphabetic()
}

fn is_ident_continue(c: char) -> bool {
    c == '_' || c.is_alphanumeric()
}

struct Lexer<'a> {
    source: &'a str,
    chars: Vec<(usize, char)>,
    dialect: Dialect,
}

/// 토큰 하나의 (종류, text, 끝 문자 index).
type Lexed = (TokenKind, String, usize);

impl Lexer<'_> {
    fn at(&self, i: usize) -> Option<char> {
        self.chars.get(i).map(|&(_, c)| c)
    }

    fn offset(&self, i: usize) -> usize {
        self.chars.get(i).map_or(self.source.len(), |&(o, _)| o)
    }

    fn slice(&self, from: usize, to: usize) -> String {
        self.source[self.offset(from)..self.offset(to)].to_owned()
    }

    fn error(&self, i: usize, message: &str) -> SourceError {
        SourceError {
            line: self.source[..self.offset(i)].matches('\n').count() + 1,
            message: message.to_owned(),
        }
    }

    fn run(&self) -> Result<Vec<Token>, SourceError> {
        let mut out = Vec::new();
        let mut i = 0;
        while let Some(c) = self.at(i) {
            let next = self.at(i + 1);
            if c.is_whitespace() {
                i += 1;
                continue;
            }
            if c == '/' && next == Some('/') {
                while self.at(i).is_some_and(|c| c != '\n') {
                    i += 1;
                }
                continue;
            }
            if c == '/' && next == Some('*') {
                i = self.block_comment_end(i)?;
                continue;
            }
            let (kind, text, end) = if c == '"' {
                let (end, value) = self.quoted(i + 1, '"')?;
                (TokenKind::Str, value, end)
            } else if c == '\'' {
                self.quote(i)?
            } else if c.is_ascii_digit() {
                let end = self.number_end(i);
                (TokenKind::Number, self.slice(i, end), end)
            } else if is_ident_start(c) {
                self.word(i)?
            } else {
                (TokenKind::Punct, c.to_string(), i + 1)
            };
            out.push(Token {
                kind,
                text,
                start: self.offset(i),
                end: self.offset(end),
            });
            i = end;
        }
        Ok(out)
    }

    /// `/*`에서 시작한 block 주석이 끝난 다음 index. Rust는 중첩을 셉니다.
    fn block_comment_end(&self, start: usize) -> Result<usize, SourceError> {
        let mut depth = 1usize;
        let mut j = start + 2;
        loop {
            match (self.at(j), self.at(j + 1)) {
                (None, _) => return Err(self.error(start, "닫히지 않은 block 주석")),
                (Some('*'), Some('/')) => {
                    depth -= 1;
                    j += 2;
                    if depth == 0 {
                        return Ok(j);
                    }
                }
                (Some('/'), Some('*')) if self.dialect == Dialect::Rust => {
                    depth += 1;
                    j += 2;
                }
                _ => j += 1,
            }
        }
    }

    /// 여는 따옴표 다음(`start`)부터 `quote`로 닫히는 literal: (닫는 따옴표 다음 index, escape를 푼 값).
    fn quoted(&self, start: usize, quote: char) -> Result<(usize, String), SourceError> {
        let mut value = String::new();
        let mut j = start;
        loop {
            let Some(c) = self.at(j) else {
                return Err(self.error(start, "닫히지 않은 문자열·문자 literal"));
            };
            if c == quote {
                return Ok((j + 1, value));
            }
            if c != '\\' {
                value.push(c);
                j += 1;
                continue;
            }
            let Some(escape) = self.at(j + 1) else {
                return Err(self.error(start, "닫히지 않은 문자열·문자 literal"));
            };
            j += 2;
            match escape {
                'n' => value.push('\n'),
                't' => value.push('\t'),
                'r' => value.push('\r'),
                '0' => value.push('\0'),
                'x' => {
                    let hex = self.slice(j, j + 2);
                    match u8::from_str_radix(&hex, 16) {
                        Ok(byte) if hex.len() == 2 => {
                            value.push(char::from(byte));
                            j += 2;
                        }
                        _ => value.push('x'),
                    }
                }
                'u' if self.at(j) == Some('{') => {
                    let close = (j..self.chars.len()).find(|&k| self.at(k) == Some('}'));
                    let decoded = close.and_then(|close| {
                        u32::from_str_radix(&self.slice(j + 1, close).replace('_', ""), 16)
                            .ok()
                            .and_then(char::from_u32)
                            .map(|c| (close, c))
                    });
                    match decoded {
                        Some((close, c)) => {
                            value.push(c);
                            j = close + 1;
                        }
                        None => value.push('u'),
                    }
                }
                // 줄 끝 `\`: 다음 줄 앞 공백까지 건너뜁니다.
                '\n' => {
                    while self.at(j).is_some_and(char::is_whitespace) {
                        j += 1;
                    }
                }
                // `\\`, `\"`, `\'`와 C의 다른 escape(`\a` 등)는 그 문자로 둡니다.
                other => value.push(other),
            }
        }
    }

    /// `'`로 시작하는 토큰: 문자 literal 또는 Rust lifetime.
    fn quote(&self, i: usize) -> Result<Lexed, SourceError> {
        let next = self.at(i + 1);
        if self.dialect == Dialect::Rust && next != Some('\\') && self.at(i + 2) != Some('\'') {
            if next.is_some_and(is_ident_start) {
                let mut j = i + 1;
                while self.at(j).is_some_and(is_ident_continue) {
                    j += 1;
                }
                return Ok((TokenKind::Lifetime, self.slice(i + 1, j), j));
            }
            return Err(self.error(i, "잘못된 문자 literal"));
        }
        let (end, value) = self.quoted(i + 1, '\'')?;
        Ok((TokenKind::Char, value, end))
    }

    /// 수 literal 끝: 숫자·영문자·`_`(접미사·16진 포함)와 소수점 뒤 숫자.
    fn number_end(&self, i: usize) -> usize {
        let mut j = i;
        loop {
            while self
                .at(j)
                .is_some_and(|c| c.is_ascii_alphanumeric() || c == '_')
            {
                j += 1;
            }
            if self.at(j) == Some('.') && self.at(j + 1).is_some_and(|c| c.is_ascii_digit()) {
                j += 1;
                continue;
            }
            return j;
        }
    }

    /// 식별자와, Rust에서 식별자처럼 시작하는 literal(`r"…"`, `r#"…"#`, `b"…"`, `br"…"`, `c"…"`, `b'x'`)과
    /// raw 식별자(`r#name`).
    fn word(&self, i: usize) -> Result<Lexed, SourceError> {
        let mut j = i;
        while self.at(j).is_some_and(is_ident_continue) {
            j += 1;
        }
        let word = self.slice(i, j);
        if self.dialect == Dialect::Rust {
            let after = self.at(j);
            if matches!(word.as_str(), "r" | "br" | "cr") && matches!(after, Some('"' | '#')) {
                if let Some(raw) = self.raw_string(j)? {
                    return Ok(raw);
                }
            }
            if matches!(word.as_str(), "b" | "c") && after == Some('"') {
                let (end, value) = self.quoted(j + 1, '"')?;
                return Ok((TokenKind::Str, value, end));
            }
            if word == "b" && after == Some('\'') {
                let (end, value) = self.quoted(j + 1, '\'')?;
                return Ok((TokenKind::Char, value, end));
            }
            if word == "r" && after == Some('#') && self.at(j + 1).is_some_and(is_ident_start) {
                let mut k = j + 1;
                while self.at(k).is_some_and(is_ident_continue) {
                    k += 1;
                }
                return Ok((TokenKind::RawIdent, self.slice(j + 1, k), k));
            }
        }
        Ok((TokenKind::Ident, word, j))
    }

    /// 접두어 다음(`start`)이 `#`* `"`이면 raw 문자열(같은 수의 `#`로 닫힘). 아니면 `None`.
    fn raw_string(&self, start: usize) -> Result<Option<Lexed>, SourceError> {
        let mut open = start;
        while self.at(open) == Some('#') {
            open += 1;
        }
        if self.at(open) != Some('"') {
            return Ok(None);
        }
        let hashes = open - start;
        let mut j = open + 1;
        loop {
            match self.at(j) {
                None => return Err(self.error(start, "닫히지 않은 raw 문자열")),
                Some('"') if (1..=hashes).all(|k| self.at(j + k) == Some('#')) => {
                    return Ok(Some((
                        TokenKind::Str,
                        self.slice(open + 1, j),
                        j + 1 + hashes,
                    )));
                }
                _ => j += 1,
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn kinds(source: &str, dialect: Dialect) -> Vec<(TokenKind, String)> {
        tokenize(source, dialect)
            .unwrap()
            .into_iter()
            .map(|t| (t.kind, t.text))
            .collect()
    }

    fn idents(source: &str, dialect: Dialect) -> Vec<String> {
        tokenize(source, dialect)
            .unwrap()
            .into_iter()
            .filter(|t| t.kind == TokenKind::Ident)
            .map(|t| t.text)
            .collect()
    }

    #[test]
    fn comments_strings_and_literals_hide_their_contents() {
        let source = "/* a /* nested agent */ still comment */ // export\n\
                      fn real() { let s = \"terminal \\\" mcp\"; let r = r#\"plugin \"# ; \
                      let b = b\"wasm\"; let br = br##\"chat\"##; let c = c\"prompt\"; \
                      let ch = '\\''; let u = '\\u{61}'; let x = b'q'; let n = 0x1Fu8 + 1.5e3; }";
        assert_eq!(
            idents(source, Dialect::Rust),
            [
                "fn", "real", "let", "s", "let", "r", "let", "b", "let", "br", "let", "c", "let",
                "ch", "let", "u", "let", "x", "let", "n"
            ]
        );
        let strings: Vec<String> = tokenize(source, Dialect::Rust)
            .unwrap()
            .into_iter()
            .filter(|t| t.kind == TokenKind::Str)
            .map(|t| t.text)
            .collect();
        assert_eq!(
            strings,
            ["terminal \" mcp", "plugin ", "wasm", "chat", "prompt"]
        );
    }

    #[test]
    fn lifetimes_chars_and_raw_identifiers() {
        assert_eq!(
            kinds("fn f<'a>(x: &'a str) -> char { 'x' } r#fn", Dialect::Rust)
                .into_iter()
                .filter(|(k, _)| *k != TokenKind::Punct)
                .collect::<Vec<_>>(),
            [
                (TokenKind::Ident, "fn".to_owned()),
                (TokenKind::Ident, "f".to_owned()),
                (TokenKind::Lifetime, "a".to_owned()),
                (TokenKind::Ident, "x".to_owned()),
                (TokenKind::Lifetime, "a".to_owned()),
                (TokenKind::Ident, "str".to_owned()),
                (TokenKind::Ident, "char".to_owned()),
                (TokenKind::Char, "x".to_owned()),
                (TokenKind::RawIdent, "fn".to_owned()),
            ]
        );
    }

    #[test]
    fn c_block_comments_do_not_nest() {
        // C에서는 첫 `*/`가 주석을 닫으므로 뒤 식별자가 보입니다(Rust에서는 중첩 주석 안).
        let source = "/* a /* b */ visible */";
        assert_eq!(idents(source, Dialect::C), ["visible"]);
        assert!(idents(source, Dialect::Rust).is_empty());
        assert_eq!(
            idents("char c = 'a'; int x = 'ab';", Dialect::C),
            ["char", "c", "int", "x"]
        );
    }

    #[test]
    fn unterminated_literals_and_comments_fail_closed() {
        for source in ["\"open", "/* open", "r#\"open\"", "'\\", "b\"x", "/* /* */"] {
            assert!(tokenize(source, Dialect::Rust).is_err(), "{source:?}");
        }
    }

    #[test]
    fn spans_cover_the_source_text() {
        let source = "가 #[cfg(test)] r#\"x\"#";
        let tokens = tokenize(source, Dialect::Rust).unwrap();
        let texts: Vec<&str> = tokens.iter().map(|t| &source[t.start..t.end]).collect();
        assert_eq!(
            texts,
            ["가", "#", "[", "cfg", "(", "test", ")", "]", "r#\"x\"#"]
        );
    }
}
