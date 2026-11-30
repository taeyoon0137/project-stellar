//! Rust·C 소스 토큰과 Rust 항목 구조 (XVI.11.8·XVI.11.9, ADR-0144 개정).
//!
//! release 검사가 소스 코드를 읽는 하나뿐인 lexer입니다. 셸 경계 식별자 수집
//! ([`crate::release_inventory::code_identifiers`])과 수용 기준 체크리스트의 시험 링크 검사
//! ([`crate::release_checklist::check_test_link`])가 씁니다.
//!
//! - [`tokenize`]: 주석(Rust는 중첩 block 주석)·문자열(basic·raw·byte·C string)·문자 literal·수 literal을 구분해
//!   식별자·lifetime·literal·구두점 토큰으로 나눕니다. 주석은 버리고, 문자열 토큰은 escape를 푼 값을 담습니다.
//! - [`scan_items`]: 토큰에서 속성(`#[..]`·`#![..]`), module 선언(`mod x;`)·inline module, 함수 항목을 찾습니다.
//!   함수 본문·`impl`·macro 정의·macro 호출 인자(`m!(..)`·`m![..]`·`m! { .. }`) 안 항목은 module 범위가 아니라고
//!   표시합니다. 표현식·타입은 해석하지 않습니다.
//! - [`parse_meta`]·[`parse_cfg`]: 속성 하나를 경로와 인자로, `cfg` 조건을 `all`·`any`·`not` 식으로 읽습니다.
//!
//! 닫히지 않은 주석·문자열·문자 literal·괄호와 형식이 다른 속성·`cfg`는 오류입니다(fail closed).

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

/// 속성 하나(`#[..]` 또는 `#![..]`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Attr {
    /// `#![..]`(감싼 module·파일에 붙는 속성)인지.
    pub inner: bool,
    /// `[` `]` 안 토큰.
    pub tokens: Vec<Token>,
    /// 원문(`#[cfg(test)]`).
    pub text: String,
}

/// module 항목: 선언(`mod x;`) 또는 inline module(`mod x { .. }`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ModItem {
    pub name: String,
    /// 바깥 속성(`#[..]`).
    pub attrs: Vec<Attr>,
    /// inline module 안 첫머리 속성(`#![..]`).
    pub inner_attrs: Vec<Attr>,
    pub inline: bool,
    /// 감싼 inline module([`SourceItems::mods`] index). 파일 최상위면 `None`.
    pub parent: Option<usize>,
    /// 파일과 inline module만 거쳐 닿는 위치인지(함수 본문·`impl`·`macro_rules!` 등 안이면 `false`).
    pub module_scope: bool,
}

/// 함수 항목(`fn 이름`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FnItem {
    pub name: String,
    /// 바깥 속성(`#[..]`).
    pub attrs: Vec<Attr>,
    /// 감싼 inline module([`SourceItems::mods`] index). 파일 최상위면 `None`.
    pub parent: Option<usize>,
    /// [`ModItem::module_scope`]와 같습니다.
    pub module_scope: bool,
}

/// Rust 소스 파일의 속성·module·함수 항목.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct SourceItems {
    /// 파일 첫머리 속성(`#![..]`).
    pub inner_attrs: Vec<Attr>,
    pub mods: Vec<ModItem>,
    pub fns: Vec<FnItem>,
}

/// 감싼 구간. 여는 괄호마다 하나입니다.
enum Frame {
    /// inline module 본문(`mod x { .. }`).
    Mod(usize),
    /// 그 밖의 중괄호 구간(함수 본문·`impl`·macro 정의·중괄호 macro 호출 등).
    Block,
    /// `(`·`[` 구간(매개변수 목록, macro 호출 인자 등). 닫는 문자를 담습니다.
    Group(char),
}

/// Rust 소스에서 속성과 module·함수 항목을 찾습니다.
///
/// 바깥 속성은 다음 `fn 이름`·`mod 이름`에 붙고, 그 전에 `;`·`{`·`}`가 오면(다른 항목) 버립니다. 그 사이의
/// 한정어(`pub(crate)`, `async`, `unsafe`, `extern "C"`)는 속성을 끊지 않습니다. 줄바꿈·빈 줄·주석은 Rust처럼 무시합니다.
/// inline module 본문 밖의 괄호(함수 본문·`impl` 등 중괄호, macro 호출 인자 `m!(..)`·`m![..]` 등 소괄호·대괄호) 안
/// 항목은 module 범위가 아닙니다. 괄호 짝이 맞지 않거나 module 범위의 `mod 이름` 뒤에 `;`·`{`가 없으면 오류입니다.
pub fn scan_items(source: &str) -> Result<SourceItems, SourceError> {
    let tokens = tokenize(source, Dialect::Rust)?;
    let error = |offset: usize, message: &str| SourceError {
        line: source[..offset].matches('\n').count() + 1,
        message: message.to_owned(),
    };
    let mut frames: Vec<Frame> = Vec::new();
    let mut pending: Vec<Attr> = Vec::new();
    let mut items = SourceItems::default();
    let mut i = 0;
    while let Some(token) = tokens.get(i) {
        if token.is_punct('#') {
            let inner = tokens.get(i + 1).is_some_and(|t| t.is_punct('!'));
            let open = if inner { i + 2 } else { i + 1 };
            if tokens.get(open).is_some_and(|t| t.is_punct('[')) {
                let close = matching_close(&tokens, open)
                    .filter(|&close| tokens[close].is_punct(']'))
                    .ok_or_else(|| error(token.start, "닫히지 않은 속성"))?;
                let attr = Attr {
                    inner,
                    tokens: tokens[open + 1..close].to_vec(),
                    text: source[token.start..tokens[close].end].to_owned(),
                };
                match (inner, frames.last()) {
                    (false, _) => pending.push(attr),
                    (true, None) => items.inner_attrs.push(attr),
                    (true, Some(Frame::Mod(index))) => items.mods[*index].inner_attrs.push(attr),
                    (true, Some(Frame::Block | Frame::Group(_))) => {}
                }
                i = close + 1;
                continue;
            }
        }
        let keyword = token.is_ident("mod") || token.is_ident("fn");
        let name = tokens
            .get(i + 1)
            .filter(|t| matches!(t.kind, TokenKind::Ident | TokenKind::RawIdent));
        if let (true, Some(name)) = (keyword, name) {
            let module_scope = frames.iter().all(|f| matches!(f, Frame::Mod(_)));
            let parent = frames.iter().rev().find_map(|f| match f {
                Frame::Mod(index) => Some(*index),
                Frame::Block | Frame::Group(_) => None,
            });
            let attrs = std::mem::take(&mut pending);
            if token.is_ident("fn") {
                items.fns.push(FnItem {
                    name: name.text.clone(),
                    attrs,
                    parent,
                    module_scope,
                });
                i += 2;
                continue;
            }
            let inline = match tokens.get(i + 2) {
                Some(t) if t.is_punct(';') => false,
                Some(t) if t.is_punct('{') => true,
                _ if module_scope => {
                    return Err(error(token.start, "`mod 이름` 뒤에 `;`나 `{`가 없습니다"))
                }
                // macro 본문 등 module 범위 밖의 `mod` 조각은 항목이 아닙니다.
                _ => {
                    i += 2;
                    continue;
                }
            };
            items.mods.push(ModItem {
                name: name.text.clone(),
                attrs,
                inner_attrs: Vec::new(),
                inline,
                parent,
                module_scope,
            });
            if inline {
                frames.push(Frame::Mod(items.mods.len() - 1));
            }
            i += 3;
            continue;
        }
        if token.is_punct('{') {
            frames.push(Frame::Block);
            pending.clear();
        } else if token.is_punct('(') {
            // 괄호 안(`pub(crate)`)은 속성을 끊지 않습니다.
            frames.push(Frame::Group(')'));
        } else if token.is_punct('[') {
            frames.push(Frame::Group(']'));
        } else if is_close(token) {
            let matched = match frames.pop() {
                Some(Frame::Mod(_) | Frame::Block) => token.is_punct('}'),
                Some(Frame::Group(close)) => token.is_punct(close),
                None => false,
            };
            if !matched {
                return Err(error(
                    token.start,
                    &format!("짝이 맞지 않는 `{}`", token.text),
                ));
            }
            if token.is_punct('}') {
                pending.clear();
            }
        } else if token.is_punct(';') {
            pending.clear();
        }
        i += 1;
    }
    if !frames.is_empty() {
        return Err(error(source.len(), "닫히지 않은 괄호"));
    }
    Ok(items)
}

fn is_open(token: &Token) -> bool {
    token.is_punct('(') || token.is_punct('[') || token.is_punct('{')
}

fn is_close(token: &Token) -> bool {
    token.is_punct(')') || token.is_punct(']') || token.is_punct('}')
}

/// `open`의 여는 괄호와 짝인 닫는 괄호 index(괄호 종류는 섞여도 깊이로 셈). 닫히지 않으면 `None`.
fn matching_close(tokens: &[Token], open: usize) -> Option<usize> {
    let mut depth = 0usize;
    for (index, token) in tokens.iter().enumerate().skip(open) {
        if is_open(token) {
            depth += 1;
        } else if is_close(token) {
            depth = depth.checked_sub(1)?;
            if depth == 0 {
                return Some(index);
            }
        }
    }
    None
}

/// 괄호 밖 `,`로 나눈 조각(마지막 쉼표 뒤 빈 조각은 버림).
pub fn split_commas(tokens: &[Token]) -> Vec<&[Token]> {
    let mut parts = Vec::new();
    let mut depth = 0usize;
    let mut start = 0;
    for (index, token) in tokens.iter().enumerate() {
        if is_open(token) {
            depth += 1;
        } else if is_close(token) {
            depth = depth.saturating_sub(1);
        } else if depth == 0 && token.is_punct(',') {
            parts.push(&tokens[start..index]);
            start = index + 1;
        }
    }
    if start < tokens.len() {
        parts.push(&tokens[start..]);
    }
    parts
}

/// 속성 내용 하나: 경로와 인자.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Meta<'a> {
    /// `::`로 이은 경로(`test`, `cfg_attr`, `tokio::test`).
    pub path: Vec<&'a str>,
    pub args: MetaArgs<'a>,
}

/// 속성 인자.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum MetaArgs<'a> {
    /// `#[test]`
    None,
    /// `#[cfg(..)]`의 괄호 안 토큰.
    List(&'a [Token]),
    /// `#[ignore = ".."]`의 `=` 뒤 토큰.
    Value(&'a [Token]),
}

/// 속성 내용(`[`·`]` 안 토큰)을 경로와 인자로 읽습니다. 형식이 다르면 오류입니다.
pub fn parse_meta(tokens: &[Token]) -> Result<Meta<'_>, String> {
    let leading = tokens.first().is_some_and(|t| t.is_punct(':'))
        && tokens.get(1).is_some_and(|t| t.is_punct(':'));
    let mut i = if leading { 2 } else { 0 };
    let mut path = Vec::new();
    loop {
        match tokens.get(i) {
            Some(t) if matches!(t.kind, TokenKind::Ident | TokenKind::RawIdent) => {
                path.push(t.text.as_str());
                i += 1;
            }
            _ => return Err("속성 경로가 없습니다".to_owned()),
        }
        if tokens.get(i).is_some_and(|t| t.is_punct(':'))
            && tokens.get(i + 1).is_some_and(|t| t.is_punct(':'))
        {
            i += 2;
            continue;
        }
        break;
    }
    let args = match tokens.get(i) {
        None => MetaArgs::None,
        Some(t) if t.is_punct('(') && matching_close(tokens, i) == Some(tokens.len() - 1) => {
            MetaArgs::List(&tokens[i + 1..tokens.len() - 1])
        }
        Some(t) if t.is_punct('=') && i + 1 < tokens.len() => MetaArgs::Value(&tokens[i + 1..]),
        _ => return Err("속성 인자 형식이 아닙니다".to_owned()),
    };
    Ok(Meta { path, args })
}

/// `cfg` 조건.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Cfg {
    Bool(bool),
    /// `unix`, `test`
    Name(String),
    /// `feature = "x"`, `target_os = "macos"`
    KeyValue(String, String),
    All(Vec<Cfg>),
    Any(Vec<Cfg>),
    Not(Box<Cfg>),
}

/// cfg 조건 중첩 상한(입력 길이와 별도로 재귀 깊이를 묶음).
const MAX_CFG_DEPTH: usize = 64;

impl Cfg {
    /// 조건을 `env`(이름, 값) → 참·거짓으로 판정합니다.
    pub fn eval(&self, env: &dyn Fn(&str, Option<&str>) -> bool) -> bool {
        match self {
            Cfg::Bool(value) => *value,
            Cfg::Name(name) => env(name, None),
            Cfg::KeyValue(name, value) => env(name, Some(value)),
            Cfg::All(items) => items.iter().all(|c| c.eval(env)),
            Cfg::Any(items) => items.iter().any(|c| c.eval(env)),
            Cfg::Not(item) => !item.eval(env),
        }
    }
}

/// `cfg(..)` 괄호 안 조건 하나를 읽습니다(`all`·`any`·`not`, `이름`, `이름 = "값"`, `true`·`false`). 형식이 다르면
/// 오류입니다.
pub fn parse_cfg(tokens: &[Token]) -> Result<Cfg, String> {
    parse_cfg_at(tokens, 0)
}

fn parse_cfg_at(tokens: &[Token], depth: usize) -> Result<Cfg, String> {
    if depth > MAX_CFG_DEPTH {
        return Err("cfg 조건 중첩이 너무 깊습니다".to_owned());
    }
    let invalid = || "cfg 조건 형식이 아닙니다".to_owned();
    let [first, rest @ ..] = tokens else {
        return Err("빈 cfg 조건".to_owned());
    };
    if first.kind != TokenKind::Ident {
        return Err(invalid());
    }
    match rest {
        [] => Ok(match first.text.as_str() {
            "true" => Cfg::Bool(true),
            "false" => Cfg::Bool(false),
            name => Cfg::Name(name.to_owned()),
        }),
        [eq, value] if eq.is_punct('=') && value.kind == TokenKind::Str => {
            Ok(Cfg::KeyValue(first.text.clone(), value.text.clone()))
        }
        [open, inner @ .., _]
            if open.is_punct('(') && matching_close(tokens, 1) == Some(tokens.len() - 1) =>
        {
            let items = split_commas(inner)
                .into_iter()
                .map(|part| parse_cfg_at(part, depth + 1))
                .collect::<Result<Vec<_>, _>>()?;
            match (first.text.as_str(), items.len()) {
                ("all", _) => Ok(Cfg::All(items)),
                ("any", _) => Ok(Cfg::Any(items)),
                ("not", 1) => {
                    let item = items.into_iter().next().ok_or_else(invalid)?;
                    Ok(Cfg::Not(Box::new(item)))
                }
                _ => Err(invalid()),
            }
        }
        _ => Err(invalid()),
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
    fn items_attach_attributes_like_rust() {
        let source = "#![cfg(unix)]\n\
                      #[cfg(test)]\n\
                      mod tests;\n\
                      #[test]\n\n// 주석\n#[cfg_attr(\n    not(feature = \"x\"),\n    ignore\n)]\n\
                      pub(crate) async unsafe fn spaced() {}\n\
                      #[test]\nstruct S;\nfn plain() {}\n\
                      #[cfg(feature = \"slow\")]\nmod slow {\n    #![cfg(unix)]\n    #[test]\n    fn inner() {}\n}\n\
                      impl S {\n    #[test]\n    fn in_impl() {}\n}\n\
                      macro_rules! m { ($n:ident) => { mod $n { fn x() {} } }; }\n";
        let items = scan_items(source).unwrap();
        assert_eq!(items.inner_attrs.len(), 1);
        assert_eq!(items.inner_attrs[0].text, "#![cfg(unix)]");
        let mods: Vec<(&str, bool, usize, usize, bool)> = items
            .mods
            .iter()
            .map(|m| {
                (
                    m.name.as_str(),
                    m.inline,
                    m.attrs.len(),
                    m.inner_attrs.len(),
                    m.module_scope,
                )
            })
            .collect();
        assert_eq!(
            mods,
            [("tests", false, 1, 0, true), ("slow", true, 1, 1, true)]
        );
        let fns: Vec<(&str, Vec<&str>, Option<usize>, bool)> = items
            .fns
            .iter()
            .map(|f| {
                (
                    f.name.as_str(),
                    f.attrs.iter().map(|a| a.text.as_str()).collect(),
                    f.parent,
                    f.module_scope,
                )
            })
            .collect();
        assert_eq!(
            fns,
            [
                (
                    "spaced",
                    vec![
                        "#[test]",
                        "#[cfg_attr(\n    not(feature = \"x\"),\n    ignore\n)]"
                    ],
                    None,
                    true
                ),
                ("plain", vec![], None, true),
                ("inner", vec!["#[test]"], Some(1), true),
                ("in_impl", vec!["#[test]"], None, false),
                ("x", vec![], None, false),
            ]
        );
        for bad in ["fn a() {", "}", "mod a b", "#[test fn a() {}"] {
            assert!(scan_items(bad).is_err(), "{bad:?}");
        }
    }

    /// macro 호출 인자(`m!(..)`·`m![..]`) 안의 `fn`·`mod`는 macro가 무엇을 만들지 모르므로 module 범위 항목이 아닙니다.
    /// 중괄호 호출(`m! { .. }`)과 같습니다. 괄호 안 한정어(`pub(crate)`)는 속성을 끊지 않고, 짝이 다른 괄호는 오류입니다.
    #[test]
    fn items_inside_macro_call_arguments_are_not_module_items() {
        let source = "skip!(\n    #[test]\n    fn in_call() {}\n    mod in_call_mod;\n);\n\
                      skip![#[test] fn in_brackets() {}];\n\
                      #[test]\npub(crate) fn after(x: [u8; 2]) {}\n";
        let items = scan_items(source).unwrap();
        let fns: Vec<(&str, usize, bool)> = items
            .fns
            .iter()
            .map(|f| (f.name.as_str(), f.attrs.len(), f.module_scope))
            .collect();
        assert_eq!(
            fns,
            [
                ("in_call", 1, false),
                ("in_brackets", 1, false),
                ("after", 1, true)
            ]
        );
        let mods: Vec<(&str, bool)> = items
            .mods
            .iter()
            .map(|m| (m.name.as_str(), m.module_scope))
            .collect();
        assert_eq!(mods, [("in_call_mod", false)]);
        for bad in ["skip!(]", "fn a() { ( }", "m![)", "(", ")"] {
            assert!(scan_items(bad).is_err(), "{bad:?}");
        }
    }

    fn attr_tokens(text: &str) -> Vec<Token> {
        let items = scan_items(&format!("{text}\nfn f() {{}}")).unwrap();
        items.fns[0].attrs[0].tokens.clone()
    }

    #[test]
    fn meta_and_cfg_forms() {
        let tokens = attr_tokens("#[test]");
        assert_eq!(
            parse_meta(&tokens).unwrap(),
            Meta {
                path: vec!["test"],
                args: MetaArgs::None
            }
        );
        let tokens = attr_tokens("#[ignore = \"느림\"]");
        let meta = parse_meta(&tokens).unwrap();
        assert_eq!(meta.path, ["ignore"]);
        assert!(matches!(meta.args, MetaArgs::Value([t]) if t.text == "느림"));
        let tokens = attr_tokens("#[::tokio::test(flavor = \"x\")]");
        let meta = parse_meta(&tokens).unwrap();
        assert_eq!(meta.path, ["tokio", "test"]);
        assert!(matches!(meta.args, MetaArgs::List(_)));
        for bad in ["#[= 1]", "#[a b]", "#[a(b) c]", "#[a =]"] {
            assert!(parse_meta(&attr_tokens(bad)).is_err(), "{bad}");
        }
        let env = |name: &str, value: Option<&str>| {
            matches!((name, value), ("unix", None) | ("target_os", Some("macos")))
        };
        let cfg = |text: &str| {
            let tokens = attr_tokens(&format!("#[cfg({text})]"));
            let MetaArgs::List(inner) = parse_meta(&tokens).unwrap().args else {
                panic!("{text}");
            };
            parse_cfg(inner).map(|c| c.eval(&env))
        };
        for (text, want) in [
            ("unix", true),
            ("windows", false),
            ("target_os = \"macos\"", true),
            ("feature = \"x\"", false),
            ("not(feature = \"x\")", true),
            ("all(unix, not(windows),)", true),
            ("all()", true),
            ("any()", false),
            ("any(windows, target_os = \"macos\")", true),
            ("all(unix, feature = \"x\")", false),
            ("true", true),
            ("false", false),
        ] {
            assert_eq!(cfg(text), Ok(want), "{text}");
        }
        for bad in [
            "",
            "not(a, b)",
            "not()",
            "feature = x",
            "foo(a)",
            "\"s\"",
            "a = \"x\" b",
            "any(a b)",
        ] {
            assert!(cfg(bad).is_err(), "{bad}");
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
