//! XXII.4.1 검증: Compose golden source(static fixture), 정적 구조 검사, 옵션 오류.
//!
//! Kotlin 컴파일러가 DEV-MAC에 없어 compile fixture 대신 정적 검사를 씁니다. 괄호 짝, Kotlin 문법 검사기
//! ([`super::kotlin_check`]), import 표 검사(import가 표의 정규 경로이고 표의 package가 Compose artifact에 있음), import한
//! 이름이 모두 본문에 쓰였는지, 본문이 쓴 Compose 이름(import 표에 있는 이름)이 모두 import되었는지 확인합니다.

use std::collections::BTreeSet;

use super::*;
use crate::apple::ui_tests::check_golden;
use crate::fixture::{self as fx, Fixture};

pub(crate) const GOLDEN: &str = "src/android/golden";

pub(crate) fn compose(fixture: &Fixture) -> ComposeExport {
    export_compose(
        &fixture.ir(&fx::android_profile()),
        &ComposeOptions::default(),
    )
    .expect("export")
}

/// 문자열 literal 밖에서 괄호 짝이 맞는지.
fn balanced(source: &str) -> bool {
    let mut stack = Vec::new();
    let mut in_string = false;
    let mut escaped = false;
    for ch in source.chars() {
        if in_string {
            match (escaped, ch) {
                (true, _) => escaped = false,
                (false, '\\') => escaped = true,
                (false, '"') => in_string = false,
                _ => {}
            }
            continue;
        }
        match ch {
            '"' => in_string = true,
            '(' | '{' | '[' => stack.push(ch),
            ')' | '}' | ']' => {
                let open = match ch {
                    ')' => '(',
                    '}' => '{',
                    _ => '[',
                };
                if stack.pop() != Some(open) {
                    return false;
                }
            }
            _ => {}
        }
    }
    stack.is_empty() && !in_string
}

/// 문자열 literal을 지운 본문의 식별자 집합.
fn identifiers_outside_strings(source: &str) -> BTreeSet<String> {
    let mut out = BTreeSet::new();
    let mut current = String::new();
    let mut in_string = false;
    let mut escaped = false;
    for ch in source.chars() {
        if in_string {
            match (escaped, ch) {
                (true, _) => escaped = false,
                (false, '\\') => escaped = true,
                (false, '"') => in_string = false,
                _ => {}
            }
            continue;
        }
        if ch.is_ascii_alphanumeric() || ch == '_' {
            current.push(ch);
        } else {
            if !current.is_empty() {
                out.insert(std::mem::take(&mut current));
            }
            if ch == '"' {
                in_string = true;
            }
        }
    }
    if !current.is_empty() {
        out.insert(current);
    }
    out
}

/// 정적 검사: 괄호 짝, import 이름 사용, 사용 이름 import.
pub(crate) fn static_check(source: &str) {
    assert!(balanced(source), "괄호 짝이 맞지 않습니다:\n{source}");
    // compile fixture 대체(ADR-0121 결정 6): 문법 검사기와 import 표 검사.
    if let Err(error) = super::kotlin_check::check_syntax(source) {
        panic!("Kotlin 문법 오류 {error:?}:\n{source}");
    }
    if let Err(error) = super::kotlin_check::check_imports(source) {
        panic!("import 표 검사 실패 {error}:\n{source}");
    }
    let imports: BTreeSet<&str> = source
        .lines()
        .filter_map(|line| line.strip_prefix("import "))
        .map(|path| path.rsplit('.').next().expect("이름"))
        .collect();
    let body: String = source
        .lines()
        .filter(|line| !line.starts_with("import ") && !line.starts_with("package "))
        .collect::<Vec<_>>()
        .join("\n");
    let mut used = identifiers_outside_strings(&body);
    // `by` 위임 속성은 getValue·setValue import를 이름 없이 씁니다.
    if used.contains("by") {
        used.insert("getValue".to_string());
        used.insert("setValue".to_string());
    }
    for name in &imports {
        assert!(
            used.contains(*name),
            "import한 {name}을 쓰지 않습니다:\n{source}"
        );
    }
    for (name, _) in compose::IMPORTS {
        // scope 멤버(weight 등)는 import 표에 없습니다. 표에 있는 이름을 쓰면 import가 있어야 합니다. `role`·`selected`는
        // `clickable`·`selectable`의 이름 있는 인자와 철자가 같아 이 방향 검사에서 뺍니다.
        if matches!(*name, "role" | "selected") {
            continue;
        }
        if used.contains(*name) {
            assert!(
                imports.contains(name),
                "{name}을 import하지 않았습니다:\n{source}"
            );
        }
    }
}

#[test]
fn compose_source_matches_golden_static_fixture() {
    // 검증 기준(XXII.4.1) golden source: 같은 IR·옵션의 Compose 소스가 golden과 byte 단위로 같습니다.
    let fixture = Fixture::new();
    let first = compose(&fixture);
    assert_eq!(first, compose(&fixture), "결정론");
    check_golden(GOLDEN, "android_compose.kt", &first.source);
    static_check(&first.source);
}
