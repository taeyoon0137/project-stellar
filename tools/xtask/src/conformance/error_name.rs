//! 기준 구현 오류 값 → corpus 오류 표기 (XXVIII.2.2, ADR-0144 결정 3).
//!
//! corpus manifest의 `expect: error:<이름>`은 기준 구현 오류 값의 variant 이름을 바깥부터 `/`로 이은 문자열입니다
//! (`docs/spec/conformance/README.md` §5.2). 이 모듈은 오류 값의 `Debug` 표현을 읽어 그 이름을 만듭니다.
//!
//! 규칙(오류 enum마다 따로 대응표를 두지 않고 하나의 규칙으로 만듭니다):
//!
//! 1. 대문자로 시작하는 식별자(variant 또는 값 타입 이름)가 이름 조각입니다.
//! 2. tuple variant의 인자 가운데 대문자 식별자로 시작하는 값은 `/` + 그 값의 이름, 문자열은 `[문자열]`입니다.
//! 3. struct variant의 field 가운데 `reason`·`path` 문자열은 `[문자열]`, 대문자 식별자로 시작하는 값은 `/` + 그
//!    값의 이름입니다. 다른 문자열 field(`message` 등)와 수·bool·배열은 버립니다.
//! 4. 수 같은 값만 감싼 안쪽 tuple(`StableId(…)`, `ChunkKindCode(1)`)은 값 wrapper라 이름 조각이 아닙니다.
//!    `Some(x)`는 `x`로 봅니다. `None`·`true`·`false`는 이름 조각이 아닙니다.
//! 5. 문자열은 `Debug` escape 그대로 씁니다(예: `\u{feff}`).

/// `Debug` 표현 한 개를 corpus 오류 이름으로 바꿉니다. 해석할 수 없으면 `Debug` 표현 그대로입니다.
pub fn error_name<E: std::fmt::Debug>(error: &E) -> String {
    let text = format!("{error:?}");
    let mut parser = Parser::new(&text);
    match parser.value() {
        Some(value) => match value.name() {
            Some(name) => name,
            None => text,
        },
        None => text,
    }
}

/// `Debug` 문법의 값.
#[derive(Debug, Clone, PartialEq, Eq)]
enum Value {
    /// 식별자와 선택 인자.
    Named { ident: String, body: Body },
    /// 문자열 literal(escape 그대로).
    Str(String),
    /// 수·문자·배열처럼 이름에 쓰지 않는 값.
    Other,
}

#[derive(Debug, Clone, PartialEq, Eq)]
enum Body {
    Unit,
    Tuple(Vec<Value>),
    Struct(Vec<(String, Value)>),
}

impl Value {
    /// 안쪽 값의 이름 조각. 수 같은 값만 감싼 tuple(`StableId(…)`, `ChunkKindCode(1)`)은 값 wrapper라 조각이
    /// 아닙니다.
    fn inner_name(&self) -> Option<String> {
        if let Value::Named {
            ident,
            body: Body::Tuple(items),
        } = self
        {
            if ident != "Some" && items.iter().all(|item| *item == Value::Other) {
                return None;
            }
        }
        self.name()
    }

    fn name(&self) -> Option<String> {
        let Value::Named { ident, body } = self else {
            return None;
        };
        if ident == "Some" {
            if let Body::Tuple(items) = body {
                return items.first().and_then(Value::name);
            }
        }
        if !ident.starts_with(|c: char| c.is_ascii_uppercase()) || ident == "None" {
            return None;
        }
        let mut out = ident.clone();
        match body {
            Body::Unit => {}
            Body::Tuple(items) => {
                for item in items {
                    match item {
                        Value::Str(s) => out.push_str(&format!("[{s}]")),
                        other => {
                            if let Some(inner) = other.inner_name() {
                                out.push('/');
                                out.push_str(&inner);
                            }
                        }
                    }
                }
            }
            Body::Struct(fields) => {
                for (field, item) in fields {
                    match item {
                        Value::Str(s) if field == "reason" || field == "path" => {
                            out.push_str(&format!("[{s}]"));
                        }
                        Value::Str(_) => {}
                        other => {
                            if let Some(inner) = other.inner_name() {
                                out.push('/');
                                out.push_str(&inner);
                            }
                        }
                    }
                }
            }
        }
        Some(out)
    }
}

struct Parser {
    chars: Vec<char>,
    pos: usize,
}

impl Parser {
    fn new(text: &str) -> Parser {
        Parser {
            chars: text.chars().collect(),
            pos: 0,
        }
    }

    fn peek(&self) -> Option<char> {
        self.chars.get(self.pos).copied()
    }

    fn skip_ws(&mut self) {
        while self.peek().is_some_and(char::is_whitespace) {
            self.pos += 1;
        }
    }

    fn eat(&mut self, c: char) -> bool {
        self.skip_ws();
        if self.peek() == Some(c) {
            self.pos += 1;
            true
        } else {
            false
        }
    }

    fn ident(&mut self) -> Option<String> {
        self.skip_ws();
        let start = self.pos;
        loop {
            while self.peek().is_some_and(|c| c.is_alphanumeric() || c == '_') {
                self.pos += 1;
            }
            // 경로 식별자(`a::B`)는 이어 읽습니다. field 이름 뒤 `:`는 식별자가 아닙니다.
            if self.peek() == Some(':') && self.chars.get(self.pos + 1) == Some(&':') {
                self.pos += 2;
            } else {
                break;
            }
        }
        (self.pos > start).then(|| self.chars[start..self.pos].iter().collect())
    }

    fn quoted(&mut self, quote: char) -> Option<String> {
        // 여는 따옴표는 이미 소비했습니다.
        let mut out = String::new();
        loop {
            let c = self.peek()?;
            self.pos += 1;
            if c == '\\' {
                out.push(c);
                out.push(self.peek()?);
                self.pos += 1;
            } else if c == quote {
                return Some(out);
            } else {
                out.push(c);
            }
        }
    }

    fn value(&mut self) -> Option<Value> {
        self.skip_ws();
        let c = self.peek()?;
        if c == '"' {
            self.pos += 1;
            return self.quoted('"').map(Value::Str);
        }
        if c == '\'' {
            self.pos += 1;
            self.quoted('\'')?;
            return Some(Value::Other);
        }
        if c == '[' || c == '(' {
            let close = if c == '[' { ']' } else { ')' };
            self.pos += 1;
            self.list(close)?;
            return Some(Value::Other);
        }
        if c.is_alphabetic() || c == '_' {
            let ident = self.ident()?;
            self.skip_ws();
            let body = match self.peek() {
                Some('(') => {
                    self.pos += 1;
                    Body::Tuple(self.list(')')?)
                }
                Some('{') => {
                    self.pos += 1;
                    Body::Struct(self.fields()?)
                }
                _ => Body::Unit,
            };
            return Some(Value::Named { ident, body });
        }
        // 수와 그 밖의 token: 구분자 전까지 건너뜁니다.
        while self
            .peek()
            .is_some_and(|c| !matches!(c, ',' | ')' | ']' | '}') && !c.is_whitespace())
        {
            self.pos += 1;
        }
        Some(Value::Other)
    }

    fn list(&mut self, close: char) -> Option<Vec<Value>> {
        let mut items = Vec::new();
        loop {
            if self.eat(close) {
                return Some(items);
            }
            items.push(self.value()?);
            if !self.eat(',') {
                return self.eat(close).then_some(items);
            }
        }
    }

    fn fields(&mut self) -> Option<Vec<(String, Value)>> {
        let mut fields = Vec::new();
        loop {
            if self.eat('}') {
                return Some(fields);
            }
            if self.eat('.') {
                // `..`(finish_non_exhaustive)
                self.eat('.');
                continue;
            }
            let name = self.ident()?;
            if !self.eat(':') {
                return None;
            }
            let value = self.value()?;
            fields.push((name, value));
            if !self.eat(',') {
                return self.eat('}').then_some(fields);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[derive(Debug)]
    #[allow(dead_code)]
    enum Inner {
        TrailingBytes { remaining: usize },
        LeadingDash,
    }

    #[derive(Debug)]
    #[allow(dead_code)]
    struct ObjectPath {
        prefix: String,
    }

    #[derive(Debug)]
    #[allow(dead_code)]
    enum Outer {
        Decode(Inner),
        Malformed { reason: &'static str },
        InvalidFormat { message: String },
        InvalidValue { path: String, reason: Inner },
        Hash { path: ObjectPath },
        Unknown(Option<Inner>),
        BadMagic { found: [u8; 2] },
        Tuple(&'static str),
        Wrapped { id: Id },
    }

    #[derive(Debug)]
    #[allow(dead_code)]
    struct Id(u32);

    #[test]
    fn names_follow_corpus_rules() {
        let cases = [
            (
                Outer::Decode(Inner::TrailingBytes { remaining: 3 }),
                "Decode/TrailingBytes",
            ),
            (
                Outer::Malformed {
                    reason: "trailing bytes",
                },
                "Malformed[trailing bytes]",
            ),
            (
                Outer::InvalidFormat {
                    message: "마지막 LF".into(),
                },
                "InvalidFormat",
            ),
            (
                Outer::InvalidValue {
                    path: "a.b".into(),
                    reason: Inner::LeadingDash,
                },
                "InvalidValue[a.b]/LeadingDash",
            ),
            (
                Outer::Hash {
                    path: ObjectPath {
                        prefix: "ab".into(),
                    },
                },
                "Hash/ObjectPath",
            ),
            (
                Outer::Unknown(Some(Inner::LeadingDash)),
                "Unknown/LeadingDash",
            ),
            (Outer::Unknown(None), "Unknown"),
            (Outer::BadMagic { found: [1, 2] }, "BadMagic"),
            (Outer::Tuple("x \"y\""), "Tuple[x \\\"y\\\"]"),
            (Outer::Wrapped { id: Id(5) }, "Wrapped"),
        ];
        for (value, expected) in cases {
            assert_eq!(error_name(&value), expected);
        }
    }

    #[test]
    fn escapes_are_kept_verbatim() {
        let value = Outer::Malformed {
            reason: "\u{feff}key",
        };
        assert_eq!(error_name(&value), "Malformed[\\u{feff}key]");
    }
}
