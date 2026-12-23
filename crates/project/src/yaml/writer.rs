//! canonical YAML writer (IV.1.5).
//!
//! [`YamlValue`] 트리를 결정론적 canonical 텍스트로 기록합니다. 고정 규칙:
//! - **키 순서**: [`YamlValue::Mapping`]의 저장 순서를 그대로 유지(재정렬하지 않음).
//! - **들여쓰기**: 중첩 한 단계마다 공백 2칸.
//! - **줄바꿈**: LF(`\n`)만 사용.
//! - **마지막 newline**: 항상 trailing newline으로 끝납니다.
//! - **주석 보존 없음**: 입력 모델에 주석이 없으므로 출력에도 없습니다.
//!
//! 스칼라 인용 정책: round-trip·interop 안전을 위해 **안전한 plain 식별자**(영문 시작,
//! 영문/숫자/`_`/`-`로 구성, 불리언·널 키워드 아님)만 무인용으로 출력하고, 그 외(숫자처럼 보임,
//! 특수문자, 공백, 빈 문자열, 키워드)는 이스케이프한 더블쿼트로 출력합니다. 이로써 제한
//! loader(IV.1.2)로 다시 읽으면 동일한 [`YamlValue`]가 됩니다.
//!
//! round-trip 보강(XVI.6.1 fuzz 결과): 제어·비출력·줄 구분 문자는 더블쿼트 안에서 `\uXXXX`로
//! 기록하고, 렌더링 길이가 implicit key 상한(1024자)을 넘는 키는 explicit key(`? `)로 기록합니다.
//!
//! 제한 강제: 파일로 기록하는 writer(매니페스트·잠금 파일·신뢰 목록)는
//! [`write_canonical_checked`]를 씁니다. 제한 loader(IV.1.2)가 거부하는 구조(중복 키·merge key·
//! 비스칼라 키·중첩 깊이 초과)와 크기(입력 상한·이벤트 선읽기 상한)를 기록 **전에** 거부하고,
//! 출력이 loader로 같은 값으로 다시 읽히는지 확인하므로 기록된 파일은 항상 다시 열립니다.

use std::collections::HashSet;

use crate::yaml::loader::{LoaderError, MAX_INPUT_BYTES, MAX_NESTING_DEPTH};
use crate::yaml::{load_restricted, YamlValue};

/// 제한 강제 writer 오류. 이 오류가 나면 아무 텍스트도 반환하지 않습니다.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum WriteError {
    /// 매핑 키가 스칼라가 아님(loader `non-scalar-key`).
    NonScalarKey {
        /// 문제 위치(`a.b[0]` 형식, 최상위는 빈 문자열).
        path: String,
    },
    /// merge key `<<`(loader `merge-key`).
    MergeKey {
        /// 문제 매핑 위치.
        path: String,
    },
    /// 같은 매핑 안의 중복 키(loader `duplicate-key`).
    DuplicateKey {
        /// 문제 매핑 위치.
        path: String,
        /// 중복된 키.
        key: String,
    },
    /// 컨테이너 중첩 깊이가 [`MAX_NESTING_DEPTH`]를 넘음(loader `nesting-too-deep`).
    NestingTooDeep {
        /// 문제 위치.
        path: String,
    },
    /// 출력이 [`MAX_INPUT_BYTES`]를 넘음(loader `input-too-large`).
    OutputTooLarge {
        /// 출력 bytes.
        bytes: usize,
    },
    /// 출력을 제한 loader가 다시 읽지 못함(예: 선읽기 상한을 넘는 긴 스칼라).
    NotReloadable(LoaderError),
    /// 다시 읽은 값이 기록하려던 값과 다름.
    RoundTripMismatch,
}

impl std::fmt::Display for WriteError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            WriteError::NonScalarKey { path } => {
                write!(f, "매핑 키는 스칼라만 기록할 수 있습니다: {path:?}")
            }
            WriteError::MergeKey { path } => {
                write!(f, "merge key(<<)는 기록할 수 없습니다: {path:?}")
            }
            WriteError::DuplicateKey { path, key } => {
                write!(f, "중복 매핑 키는 기록할 수 없습니다: {path:?}의 {key:?}")
            }
            WriteError::NestingTooDeep { path } => write!(
                f,
                "컨테이너 중첩 깊이가 상한 {MAX_NESTING_DEPTH}을 넘습니다: {path:?}"
            ),
            WriteError::OutputTooLarge { bytes } => write!(
                f,
                "출력이 {bytes} bytes로 상한 {MAX_INPUT_BYTES} bytes를 넘습니다"
            ),
            WriteError::NotReloadable(e) => write!(f, "출력을 다시 읽을 수 없습니다: {e}"),
            WriteError::RoundTripMismatch => {
                f.write_str("출력을 다시 읽은 값이 원래 값과 다릅니다")
            }
        }
    }
}

impl std::error::Error for WriteError {}

/// loader 제한을 강제하는 canonical writer.
///
/// 1. 구조 검사(반복 순회, 재귀 없음): 비스칼라 키·`<<` 키·중복 키·중첩 깊이.
/// 2. [`write_canonical`]로 렌더링.
/// 3. 출력 크기 상한 검사.
/// 4. 제한 loader로 다시 읽어 같은 값인지 확인(선읽기 상한 등 나머지 loader 제한 포함).
pub fn write_canonical_checked(value: &YamlValue) -> Result<String, WriteError> {
    check_structure(value)?;
    let text = write_canonical(value);
    if text.len() > MAX_INPUT_BYTES {
        return Err(WriteError::OutputTooLarge { bytes: text.len() });
    }
    let reloaded = load_restricted(&text).map_err(WriteError::NotReloadable)?;
    if reloaded != *value {
        return Err(WriteError::RoundTripMismatch);
    }
    Ok(text)
}

/// loader가 거부하는 구조를 찾습니다. 깊이 상한을 넘는 트리도 재귀 없이 순회합니다.
fn check_structure(root: &YamlValue) -> Result<(), WriteError> {
    // (값, 이 값이 컨테이너일 때의 중첩 깊이, 위치)
    let mut stack: Vec<(&YamlValue, usize, String)> = vec![(root, 1, String::new())];
    while let Some((value, depth, path)) = stack.pop() {
        match value {
            YamlValue::Scalar(_) => {}
            YamlValue::Sequence(items) => {
                if depth > MAX_NESTING_DEPTH {
                    return Err(WriteError::NestingTooDeep { path });
                }
                for (index, item) in items.iter().enumerate() {
                    stack.push((item, depth + 1, format!("{path}[{index}]")));
                }
            }
            YamlValue::Mapping(pairs) => {
                if depth > MAX_NESTING_DEPTH {
                    return Err(WriteError::NestingTooDeep { path });
                }
                let mut seen: HashSet<&str> = HashSet::with_capacity(pairs.len());
                for (key, child) in pairs {
                    let YamlValue::Scalar(key) = key else {
                        return Err(WriteError::NonScalarKey { path });
                    };
                    if key == "<<" {
                        return Err(WriteError::MergeKey { path });
                    }
                    if !seen.insert(key.as_str()) {
                        return Err(WriteError::DuplicateKey {
                            path,
                            key: key.clone(),
                        });
                    }
                    let child_path = if path.is_empty() {
                        key.clone()
                    } else {
                        format!("{path}.{key}")
                    };
                    stack.push((child, depth + 1, child_path));
                }
            }
        }
    }
    Ok(())
}

/// [`YamlValue`]를 canonical YAML 텍스트로 기록합니다(trailing newline 포함).
///
/// 렌더링만 수행하며 loader 제한을 검사하지 않습니다. 파일로 기록하는 경로는
/// [`write_canonical_checked`]를 사용합니다.
pub fn write_canonical(value: &YamlValue) -> String {
    let mut out = String::new();
    match value {
        YamlValue::Scalar(s) => {
            out.push_str(&render_scalar(s));
            out.push('\n');
        }
        YamlValue::Mapping(pairs) if pairs.is_empty() => out.push_str("{}\n"),
        YamlValue::Sequence(items) if items.is_empty() => out.push_str("[]\n"),
        YamlValue::Mapping(pairs) => write_mapping(&mut out, pairs, 0),
        YamlValue::Sequence(items) => write_sequence(&mut out, items, 0),
    }
    out
}

/// 최상위 매핑의 키·값 쌍들을 [`write_canonical`]과 같은 bytes로 렌더링합니다(빈 쌍 목록은 빈 문자열).
///
/// 큰 파일을 한 번에 렌더링하지 않고 조각으로 이어 붙이는 writer가 씁니다: 최상위 매핑 `[a, b, (k, [x, y])]`의
/// [`write_canonical`] 결과는 `write_canonical_pairs([a, b])` + `"k:\n"` + `write_canonical_item(x)` +
/// `write_canonical_item(y)`와 같습니다(마지막 키의 값이 비어 있지 않은 시퀀스일 때). 렌더링만 하며 loader 제한은
/// 검사하지 않습니다. 이어 붙인 결과는 호출자가 제한 loader로 다시 읽어 확인합니다.
pub fn write_canonical_pairs(pairs: &[(YamlValue, YamlValue)]) -> String {
    let mut out = String::new();
    write_mapping(&mut out, pairs, 0);
    out
}

/// 최상위 키 아래 시퀀스의 항목 하나를 [`write_canonical`]과 같은 bytes로 렌더링합니다([`write_canonical_pairs`]).
pub fn write_canonical_item(item: &YamlValue) -> String {
    let mut out = String::new();
    write_sequence(&mut out, std::slice::from_ref(item), 2);
    out
}

fn push_indent(out: &mut String, indent: usize) {
    for _ in 0..indent {
        out.push(' ');
    }
}

/// YAML implicit key 길이 상한(렌더링된 문자 수, YAML 1.2 §7.4).
const MAX_IMPLICIT_KEY_CHARS: usize = 1024;

fn write_mapping(out: &mut String, pairs: &[(YamlValue, YamlValue)], indent: usize) {
    for (key, value) in pairs {
        push_indent(out, indent);
        let rendered = render_key(key);
        if rendered.chars().count() > MAX_IMPLICIT_KEY_CHARS {
            // implicit key 상한을 넘는 키는 explicit key(`? `)로 기록합니다(XVI.6.1). implicit
            // key로 쓰면 제한 loader가 다시 읽지 못합니다.
            out.push_str("? ");
            out.push_str(&rendered);
            out.push('\n');
            push_indent(out, indent);
        } else {
            out.push_str(&rendered);
        }
        out.push(':');
        write_child(out, value, indent);
    }
}

fn write_sequence(out: &mut String, items: &[YamlValue], indent: usize) {
    for item in items {
        push_indent(out, indent);
        out.push('-');
        write_child(out, item, indent);
    }
}

/// 매핑 값 또는 시퀀스 항목(부모 마커 뒤)을 기록합니다.
fn write_child(out: &mut String, value: &YamlValue, indent: usize) {
    match value {
        YamlValue::Scalar(s) => {
            out.push(' ');
            out.push_str(&render_scalar(s));
            out.push('\n');
        }
        YamlValue::Mapping(pairs) if pairs.is_empty() => out.push_str(" {}\n"),
        YamlValue::Sequence(items) if items.is_empty() => out.push_str(" []\n"),
        YamlValue::Mapping(pairs) => {
            out.push('\n');
            write_mapping(out, pairs, indent + 2);
        }
        YamlValue::Sequence(items) => {
            out.push('\n');
            write_sequence(out, items, indent + 2);
        }
    }
}

/// 매핑 키를 렌더링합니다(키도 스칼라이며 동일한 인용 정책 적용).
fn render_key(key: &YamlValue) -> String {
    match key {
        YamlValue::Scalar(s) => render_scalar(s),
        // loader가 비스칼라 키를 거부하므로 정상 트리에서는 도달하지 않습니다.
        _ => render_scalar("?"),
    }
}

/// 스칼라를 plain 또는 더블쿼트로 렌더링합니다.
fn render_scalar(s: &str) -> String {
    if is_safe_plain(s) {
        s.to_string()
    } else {
        let mut out = String::with_capacity(s.len() + 2);
        out.push('"');
        for c in s.chars() {
            match c {
                '\\' => out.push_str("\\\\"),
                '"' => out.push_str("\\\""),
                '\n' => out.push_str("\\n"),
                '\t' => out.push_str("\\t"),
                '\r' => out.push_str("\\r"),
                // 제어·비출력 문자와 줄 구분 문자는 `\uXXXX`로 기록합니다(XVI.6.1). 원문으로 두면
                // 제한 loader가 다시 읽지 못하거나(NUL 등) 값이 달라질 수 있습니다.
                c if needs_unicode_escape(c) => {
                    out.push_str(&format!("\\u{:04x}", u32::from(c)));
                }
                _ => out.push(c),
            }
        }
        out.push('"');
        out
    }
}

/// 더블쿼트 안에서도 `\uXXXX` 이스케이프가 필요한 문자인지 판정합니다.
///
/// C0 제어 문자(전용 이스케이프가 있는 `\t`·`\n`·`\r` 제외), DEL, C1 제어 문자(NEL 포함),
/// U+2028/U+2029 줄 구분 문자, BOM(U+FEFF), 비문자 U+FFFE/U+FFFF. 모두 BMP 문자입니다.
fn needs_unicode_escape(c: char) -> bool {
    matches!(
        c,
        '\u{0}'..='\u{1f}' | '\u{7f}'..='\u{9f}' | '\u{2028}' | '\u{2029}' | '\u{feff}' | '\u{fffe}' | '\u{ffff}'
    )
}

/// 무인용 plain으로 안전한지 판정합니다(영문 시작, 영문/숫자/`_`/`-`, 키워드 아님).
fn is_safe_plain(s: &str) -> bool {
    let mut chars = s.chars();
    let Some(first) = chars.next() else {
        return false; // 빈 문자열
    };
    if !first.is_ascii_alphabetic() {
        return false;
    }
    if !chars.all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '-') {
        return false;
    }
    !is_confusable_keyword(s)
}

/// YAML 1.1/1.2에서 불리언·널로 읽힐 수 있는 키워드인지(대소문자 무시) 판정합니다.
fn is_confusable_keyword(s: &str) -> bool {
    matches!(
        s.to_ascii_lowercase().as_str(),
        "true" | "false" | "null" | "yes" | "no" | "on" | "off" | "y" | "n"
    )
}
