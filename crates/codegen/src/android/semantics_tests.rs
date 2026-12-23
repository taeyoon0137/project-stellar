//! XXII.4.2 검증: control semantics·접근성 Compose 매핑, layout 규칙 완전성과 규칙별 진단(static fixture).

use std::collections::BTreeSet;

use super::tests::{compose, static_check, GOLDEN};
use super::*;
use crate::apple::layout_tests::layout_fixture;
use crate::apple::ui_tests::check_golden;

fn layout_codes(export: &ComposeExport) -> BTreeSet<(u8, &'static str, &'static str)> {
    export
        .notes
        .iter()
        .filter_map(|note| match (&note.subject, note.kind) {
            (AndroidNoteSubject::Node(id), AndroidNoteKind::Layout(finding)) => {
                Some((id.to_bytes()[15], finding.longhand, finding.code))
            }
            _ => None,
        })
        .collect()
}

#[test]
fn layout_findings_follow_compose_rules() {
    // 검증 기준(XXII.4.2): 1:1이 아닌 layout 값은 Compose 규칙의 상태로 진단합니다.
    let export = compose(&layout_fixture());
    let codes = layout_codes(&export);
    let expected: BTreeSet<(u8, &str, &str)> = [
        (1, "flex-shrink", "platform-compression"),
        (1, "justify-content", "spread-gap"),
        (3, "width", "percent-size"),
        (4, "flex-shrink", "shrink-ratio"),
        (4, "min-width", "intrinsic-limit"),
        (5, "flex-direction", "reverse-reading-order"),
        (8, "grid-column-start", "grid-placement"),
        (8, "grid-template-columns", "fr-auto-minimum"),
        (11, "aspect-ratio", "aspect-ratio"),
        (11, "transform", "draw-transform"),
        (16, "position", "static-position"),
    ]
    .into_iter()
    .collect();
    assert_eq!(codes, expected);
    let source = &export.source;
    check_golden(GOLDEN, "layout_compose.kt", source);
    // wrap은 FlowRow(Native), fr 비율은 weight 그대로, reverse는 출력 순서 반전.
    assert!(source.starts_with("@file:OptIn(ExperimentalLayoutApi::class)\n"));
    assert!(source.contains("    FlowRow(\n"));
    assert!(source.contains(".weight(2f)"));
    assert!(source.contains(
        "        Node00000000000000000000000000000007(state, onAction)\n        Node00000000000000000000000000000006(state, onAction)"
    ));
    // content-box는 padding 뒤 크기, absolute 오른쪽·아래 inset은 BottomEnd 정렬과 음수 offset.
    assert!(source.contains(
        "            .padding(start = 16.dp, top = 16.dp, end = 16.dp, bottom = 16.dp)\n            .width(360.dp)\n            .height(640.dp)"
    ));
    assert!(source
        .contains(".align(Alignment.BottomEnd)\n            .offset(x = (-8).dp, y = (-8).dp)"));
    // relative inset offset과 회전 그리기 변환.
    assert!(source.contains(".offset(x = 8.dp, y = 4.dp)"));
    assert!(source.contains(
        "transform(Matrix(floatArrayOf(0f, 1f, 0f, 0f, -1f, 0f, 0f, 0f, 0f, 0f, 1f, 0f, 0f, 0f, 0f, 1f)))"
    ));
    // grid: 고정 열 폭, 행 높이, display none 제외.
    assert!(source.contains(".width(100.dp)"));
    assert!(source.contains("                .height(40.dp)\n                .fillMaxWidth(),"));
    assert!(source.contains("Spacer(Modifier.weight(2f))"));
    assert!(!source.contains("Node0000000000000000000000000000000c"));
    // baseline row는 alignByBaseline.
    assert!(source.contains(".alignByBaseline()"));
    static_check(source);
}
