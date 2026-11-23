//! DOM은 JS, 계산은 WASM이라는 책임 경계 권고 lint (XXI.3.4, ADR-0140 결정 5).
//!
//! 실행 중 강제(runtime restriction)는 하지 않습니다. 검증한 package([`PluginPackage`])를 읽어 다음을 지적합니다.
//!
//! | rule | 지적 |
//! |---|---|
//! | `wasm-dom-import` | manifest WASM module이 DOM 단어([`DOM_WORDS`])가 든 이름의 함수를 import(WASM이 DOM을 부름) |
//! | `wasm-malformed` | manifest WASM module의 import section을 읽을 수 없음 |
//! | `wasm-call-in-loop` | JS 반복 본문에서 `.exports.<이름>(` 호출이나 `x = ….exports.<이름>`·`{ … } = ….exports`로 꺼낸 이름의 호출(값마다 JS↔WASM 왕복, batch buffer로 바꿈) |
//! | `host-rpc-in-frame-loop` | `requestAnimationFrame` callback에서 Host client method 호출(frame마다 Host RPC) |
//!
//! JS는 주석·문자열·template·정규식 literal을 같은 길이 공백으로 지운 뒤 봅니다(줄 번호 보존). 구문 분석기가 아니라
//! 휴리스틱이므로 놓치거나 잘못 짚을 수 있고, 그래서 권고입니다. 오류 문구는 고정 문구입니다.

use crate::generated::host_api::Method;
use crate::json::{JsonNumber, JsonValue as J};
use crate::package::PluginPackage;
use crate::wasm::{imports, ImportKind};

/// WASM import 이름(module·field를 단어로 나눈 것)에 있으면 DOM 호출로 보는 단어.
pub const DOM_WORDS: [&str; 16] = [
    "document",
    "window",
    "dom",
    "element",
    "elements",
    "html",
    "queryselector",
    "createelement",
    "appendchild",
    "innerhtml",
    "textcontent",
    "addeventlistener",
    "getelementbyid",
    "classlist",
    "setattribute",
    "navigator",
];

/// 반복으로 보는 배열 method callback.
pub const LOOP_METHODS: [&str; 9] = [
    "forEach",
    "map",
    "reduce",
    "filter",
    "some",
    "every",
    "flatMap",
    "find",
    "findIndex",
];

/// 지적 하나.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Finding {
    /// rule 이름.
    pub rule: &'static str,
    /// package 상대 경로.
    pub path: String,
    /// 1부터 세는 줄(WASM은 0).
    pub line: usize,
    /// 고정 설명.
    pub message: &'static str,
}

impl Finding {
    /// JSON 줄 출력용 object.
    pub fn to_json(&self) -> J {
        J::object(vec![
            ("rule", J::string(self.rule)),
            ("path", J::string(self.path.clone())),
            ("line", J::Number(JsonNumber::from_u64(self.line as u64))),
            ("message", J::string(self.message)),
        ])
    }
}

/// 이름을 소문자 단어로 나눕니다(`_`·`-`·`.`·`$`·camelCase 경계).
fn words(name: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut current = String::new();
    let mut previous_lower = false;
    for c in name.chars() {
        if !c.is_ascii_alphanumeric() {
            if !current.is_empty() {
                out.push(std::mem::take(&mut current));
            }
            previous_lower = false;
            continue;
        }
        if c.is_ascii_uppercase() && previous_lower && !current.is_empty() {
            out.push(std::mem::take(&mut current));
        }
        previous_lower = c.is_ascii_lowercase() || c.is_ascii_digit();
        current.push(c.to_ascii_lowercase());
    }
    if !current.is_empty() {
        out.push(current);
    }
    out
}

/// 이름 전체(구분자 제거)나 단어가 DOM 단어인지.
fn dom_name(name: &str) -> bool {
    let joined: String = name
        .chars()
        .filter(char::is_ascii_alphanumeric)
        .map(|c| c.to_ascii_lowercase())
        .collect();
    DOM_WORDS.contains(&joined.as_str())
        || words(name).iter().any(|w| DOM_WORDS.contains(&w.as_str()))
}

/// package 하나를 검사합니다. 지적은 (경로, 줄) 순입니다.
pub fn lint_package(package: &PluginPackage) -> Vec<Finding> {
    let mut findings = Vec::new();
    for module in &package.manifest().wasm {
        let path = module.path.as_str().to_owned();
        let bytes = std::fs::read(package.root().join(module.path.as_str())).unwrap_or_default();
        match imports(&bytes) {
            Ok(list) => {
                if list.iter().any(|i| {
                    i.kind == ImportKind::Func && (dom_name(&i.module) || dom_name(&i.name))
                }) {
                    findings.push(Finding {
                        rule: "wasm-dom-import",
                        path,
                        line: 0,
                        message: "WASM module이 DOM 함수를 import합니다. DOM 조작은 JS에 두고 WASM은 계산만 합니다",
                    });
                }
            }
            Err(_) => findings.push(Finding {
                rule: "wasm-malformed",
                path,
                line: 0,
                message: "WASM module의 import section을 읽을 수 없습니다",
            }),
        }
    }
    for path in package.files().keys() {
        let name = path.as_str();
        if !(name.ends_with(".js") || name.ends_with(".mjs")) {
            continue;
        }
        let Ok(text) = std::fs::read_to_string(package.root().join(name)) else {
            continue;
        };
        findings.extend(lint_js(name, &text));
    }
    findings.sort_by(|a, b| (&a.path, a.line, a.rule).cmp(&(&b.path, b.line, b.rule)));
    findings
}

/// JS source 하나를 검사합니다.
pub fn lint_js(path: &str, source: &str) -> Vec<Finding> {
    let code = mask(source);
    let bytes = code.as_bytes();
    let mut findings = Vec::new();
    let line_of = |at: usize| bytes[..at].iter().filter(|b| **b == b'\n').count() + 1;

    let aliases = export_aliases(bytes);
    let mut seen = std::collections::BTreeSet::new();
    for (start, end) in loop_bodies(bytes) {
        let region = &bytes[start..end];
        let mut calls = exports_calls(region);
        calls.extend(alias_calls(region, &aliases));
        for at in calls {
            if seen.insert(start + at) {
                findings.push(Finding {
                    rule: "wasm-call-in-loop",
                    path: path.to_owned(),
                    line: line_of(start + at),
                    message: "반복 안에서 WASM export를 값마다 부릅니다. batch buffer로 한 번에 넘기세요",
                });
            }
        }
    }
    let mut seen = std::collections::BTreeSet::new();
    for (start, end) in call_regions(bytes, "requestAnimationFrame") {
        for at in host_calls(&bytes[start..end]) {
            if seen.insert(start + at) {
                findings.push(Finding {
                    rule: "host-rpc-in-frame-loop",
                    path: path.to_owned(),
                    line: line_of(start + at),
                    message: "frame callback에서 Host RPC를 부릅니다. 고빈도 loop 밖에서 batch로 묶으세요",
                });
            }
        }
    }
    findings
}

/// 주석·문자열·template·정규식 literal을 공백으로 바꿉니다(개행 보존).
fn mask(source: &str) -> String {
    let bytes = source.as_bytes();
    let mut out = bytes.to_vec();
    let blank = |out: &mut Vec<u8>, from: usize, to: usize| {
        for b in &mut out[from..to] {
            if *b != b'\n' {
                *b = b' ';
            }
        }
    };
    let mut i = 0;
    let mut last_significant = b'\n';
    while i < bytes.len() {
        let b = bytes[i];
        let next = bytes.get(i + 1).copied();
        if b == b'/' && next == Some(b'/') {
            let end = bytes[i..]
                .iter()
                .position(|c| *c == b'\n')
                .map_or(bytes.len(), |p| i + p);
            blank(&mut out, i, end);
            i = end;
            continue;
        }
        if b == b'/' && next == Some(b'*') {
            let end = bytes[i + 2..]
                .windows(2)
                .position(|w| w == b"*/")
                .map_or(bytes.len(), |p| i + 2 + p + 2);
            blank(&mut out, i, end);
            i = end;
            continue;
        }
        let regex = b == b'/' && b"(,=:[!&|?{};+-*%<>~^\n".contains(&last_significant);
        if b == b'"' || b == b'\'' || b == b'`' || regex {
            let quote = b;
            let mut j = i + 1;
            let mut class = false;
            while j < bytes.len() {
                let c = bytes[j];
                if c == b'\\' {
                    j += 2;
                    continue;
                }
                if regex && c == b'[' {
                    class = true;
                } else if regex && c == b']' {
                    class = false;
                } else if (c == quote && !class) || (c == b'\n' && quote != b'`') {
                    break;
                }
                j += 1;
            }
            let end = (j + 1).min(bytes.len());
            blank(&mut out, i, end);
            i = end;
            last_significant = b'"';
            continue;
        }
        if !b.is_ascii_whitespace() {
            last_significant = b;
        }
        i += 1;
    }
    String::from_utf8(out).unwrap_or_default()
}

fn ident_byte(b: u8) -> bool {
    b.is_ascii_alphanumeric() || b == b'_' || b == b'$'
}

fn skip_ws(bytes: &[u8], mut i: usize) -> usize {
    while i < bytes.len() && bytes[i].is_ascii_whitespace() {
        i += 1;
    }
    i
}

/// `open` 위치의 괄호와 짝인 닫는 괄호 다음 위치.
fn matching(bytes: &[u8], open: usize) -> usize {
    let (o, c) = match bytes[open] {
        b'(' => (b'(', b')'),
        b'{' => (b'{', b'}'),
        _ => (b'[', b']'),
    };
    let mut depth = 0usize;
    for (k, b) in bytes.iter().enumerate().skip(open) {
        if *b == o {
            depth += 1;
        } else if *b == c {
            depth -= 1;
            if depth == 0 {
                return k + 1;
            }
        }
    }
    bytes.len()
}

/// `word`가 식별자 경계에 있는 위치들.
fn keyword_positions<'a>(bytes: &'a [u8], word: &'a str) -> impl Iterator<Item = usize> + 'a {
    let w = word.as_bytes();
    (0..bytes.len().saturating_sub(w.len() - 1)).filter(move |&i| {
        bytes[i..].starts_with(w)
            && (i == 0 || !ident_byte(bytes[i - 1]))
            && bytes.get(i + w.len()).is_none_or(|b| !ident_byte(*b))
    })
}

/// 반복 본문 범위들: `for (…) 본문`, `while (…) 본문`, `do 본문`, `.forEach(…)` 등의 인자.
fn loop_bodies(bytes: &[u8]) -> Vec<(usize, usize)> {
    let mut out = Vec::new();
    let body = |from: usize| -> (usize, usize) {
        let s = skip_ws(bytes, from);
        if s < bytes.len() && bytes[s] == b'{' {
            (s, matching(bytes, s))
        } else {
            let end = bytes[s..]
                .iter()
                .position(|b| *b == b';' || *b == b'\n')
                .map_or(bytes.len(), |p| s + p);
            (s, end)
        }
    };
    for word in ["for", "while"] {
        for at in keyword_positions(bytes, word) {
            let mut p = skip_ws(bytes, at + word.len());
            // `for await (…)`.
            if word == "for" && bytes[p..].starts_with(b"await") {
                p = skip_ws(bytes, p + 5);
            }
            if p < bytes.len() && bytes[p] == b'(' {
                let close = matching(bytes, p);
                out.push((p, close));
                out.push(body(close));
            }
        }
    }
    for at in keyword_positions(bytes, "do") {
        out.push(body(at + 2));
    }
    for method in LOOP_METHODS {
        for (at, open, end) in calls_named(bytes, method) {
            if at > 0 && bytes[at - 1] == b'.' {
                out.push((open, end));
            }
        }
    }
    out
}

/// `name(` 호출들: (이름 위치, 여는 괄호 위치, 닫는 괄호 다음 위치). 이름 앞뒤는 식별자 경계입니다.
fn calls_named(bytes: &[u8], name: &str) -> Vec<(usize, usize, usize)> {
    keyword_positions(bytes, name)
        .filter_map(|at| {
            let p = skip_ws(bytes, at + name.len());
            (p < bytes.len() && bytes[p] == b'(').then(|| (at, p, matching(bytes, p)))
        })
        .collect()
}

/// `name(` 호출의 인자 범위(괄호 포함)들.
fn call_regions(bytes: &[u8], name: &str) -> Vec<(usize, usize)> {
    calls_named(bytes, name)
        .into_iter()
        .map(|(_, open, end)| (open, end))
        .collect()
}

/// `.exports.<이름>(` 위치들.
fn exports_calls(region: &[u8]) -> Vec<usize> {
    let needle = b".exports.";
    let mut out = Vec::new();
    let mut i = 0;
    while let Some(p) = region[i..].windows(needle.len()).position(|w| w == needle) {
        let at = i + p;
        let mut j = at + needle.len();
        while j < region.len() && ident_byte(region[j]) {
            j += 1;
        }
        let k = skip_ws(region, j);
        if j > at + needle.len() && k < region.len() && region[k] == b'(' {
            out.push(at);
        }
        i = at + needle.len();
    }
    out
}

/// export를 지역 이름으로 꺼낸 것들: `name = ….exports.<export>`(호출 아님)와 `{ a, b: c } = ….exports`.
fn export_aliases(bytes: &[u8]) -> std::collections::BTreeSet<String> {
    let needle = b".exports";
    let mut out = std::collections::BTreeSet::new();
    let mut i = 0;
    while let Some(p) = bytes[i..].windows(needle.len()).position(|w| w == needle) {
        let at = i + p;
        i = at + needle.len();
        // `.exports` 뒤가 식별자 글자이면(`.exportsFoo`) 다른 이름입니다.
        if bytes.get(i).is_some_and(|b| ident_byte(*b)) {
            continue;
        }
        // 오른쪽: `.exports.<이름>`이고 호출이 아니어야 합니다(호출은 `exports_calls`가 봄).
        let mut j = i;
        let field = if bytes.get(j) == Some(&b'.') {
            j += 1;
            let from = j;
            while j < bytes.len() && ident_byte(bytes[j]) {
                j += 1;
            }
            if j == from || bytes.get(skip_ws(bytes, j)) == Some(&b'(') {
                continue;
            }
            true
        } else {
            false
        };
        // 왼쪽: 이 식의 시작(식별자·`.`·공백을 거슬러 감) 앞의 `=`, 그 앞의 이름이나 `{…}`.
        let mut k = at;
        while k > 0 && (ident_byte(bytes[k - 1]) || bytes[k - 1] == b'.') {
            k -= 1;
        }
        while k > 0 && bytes[k - 1].is_ascii_whitespace() {
            k -= 1;
        }
        if k == 0 || bytes[k - 1] != b'=' || (k >= 2 && b"=!<>".contains(&bytes[k - 2])) {
            continue;
        }
        k -= 1;
        while k > 0 && bytes[k - 1].is_ascii_whitespace() {
            k -= 1;
        }
        if field {
            let end = k;
            while k > 0 && ident_byte(bytes[k - 1]) {
                k -= 1;
            }
            if k < end {
                out.insert(String::from_utf8_lossy(&bytes[k..end]).into_owned());
            }
        } else if k > 0 && bytes[k - 1] == b'}' {
            let Some(open) = bytes[..k - 1].iter().rposition(|b| *b == b'{') else {
                continue;
            };
            for part in bytes[open + 1..k - 1].split(|b| *b == b',') {
                // `a`, `a: b`, `a = 기본값`에서 지역 이름.
                let part = part.split(|b| *b == b'=').next().unwrap_or_default();
                let local = part.rsplit(|b| *b == b':').next().unwrap_or_default();
                let local = String::from_utf8_lossy(local).trim().to_owned();
                if !local.is_empty() && local.bytes().all(ident_byte) {
                    out.insert(local);
                }
            }
        }
    }
    out
}

/// 꺼낸 export 이름의 호출(`name(`, 앞이 `.`가 아님) 위치들.
fn alias_calls(region: &[u8], aliases: &std::collections::BTreeSet<String>) -> Vec<usize> {
    let mut out = Vec::new();
    for alias in aliases {
        for (at, _, _) in calls_named(region, alias) {
            if at == 0 || region[at - 1] != b'.' {
                out.push(at);
            }
        }
    }
    out
}

/// Host client method 호출(`.<namespace>.<method>(`, IDL 표의 이름) 위치들.
fn host_calls(region: &[u8]) -> Vec<usize> {
    let mut out = Vec::new();
    for method in Method::ALL {
        let (ns, name) = method.name().split_once('.').expect("ns.name");
        let camel = crate::bindgen::camel(name);
        let needle = format!(".{ns}.{camel}");
        let n = needle.as_bytes();
        let mut i = 0;
        while let Some(p) = region[i..].windows(n.len()).position(|w| w == n) {
            let at = i + p;
            let k = skip_ws(region, at + n.len());
            if k < region.len() && region[k] == b'(' {
                out.push(at);
            }
            i = at + n.len();
        }
    }
    out.sort_unstable();
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn splits_words_and_detects_dom_names() {
        assert_eq!(words("getElementById"), ["get", "element", "by", "id"]);
        assert_eq!(
            words("document_query_selector"),
            ["document", "query", "selector"]
        );
        assert!(dom_name("querySelector"));
        assert!(dom_name("__wbg_document_abc"));
        assert!(dom_name("innerHTML"));
        assert!(!dom_name("sum_f32"));
        assert!(!dom_name("node_count"));
    }

    #[test]
    fn masks_comments_strings_and_regex() {
        let source =
            "a = \"x.exports.f(\"; // for (;;) { y.exports.g(); }\nb = /for\\(/g; c = `t`;";
        let masked = mask(source);
        assert_eq!(masked.len(), source.len());
        assert!(!masked.contains("exports"));
        assert!(!masked.contains("for"));
        assert!(masked.contains('\n'));
    }

    #[test]
    fn finds_loop_calls_through_local_export_names() {
        let source = "\
const add = wasm.exports.add;\n\
const { sum_f32: sum, scale_f32 } = instance.exports;\n\
const total = sum(p, n);\n\
for (let i = 0; i < n; i++) {\n\
  acc = add(acc, 1);\n\
  obj.add(1);\n\
}\n\
values.map((v) => scale_f32(v, n, 2));\n\
if (a == b.exports.x) { for (;;) x(); }\n";
        let found: Vec<(&str, usize)> = lint_js("ui/main.js", source)
            .iter()
            .map(|f| (f.rule, f.line))
            .collect();
        assert_eq!(found, [("wasm-call-in-loop", 5), ("wasm-call-in-loop", 8)]);
    }

    #[test]
    fn finds_loop_and_frame_calls_only_in_code() {
        let source = "\
const s = wasm.exports.sum_f32(p, n);\n\
for (let i = 0; i < n; i++) {\n\
  acc = wasm.exports.add_f32(acc, v[i]);\n\
}\n\
values.forEach((v) => wasm.exports.add(v, 1));\n\
// for (;;) wasm.exports.add(1, 2);\n\
requestAnimationFrame(() => { client.document.readSnapshot({}); draw(); });\n\
requestAnimationFrame(() => { window.document.querySelector('x'); });\n";
        let found = lint_js("ui/main.js", source);
        let summary: Vec<(&str, usize)> = found.iter().map(|f| (f.rule, f.line)).collect();
        assert_eq!(
            summary,
            [
                ("wasm-call-in-loop", 3),
                ("wasm-call-in-loop", 5),
                ("host-rpc-in-frame-loop", 7)
            ]
        );
    }
}
