//! 재생 layout 단계: 문서 scene source의 layout 결과를 그대로 씁니다 (ADR-0084 결정 9, ADR-0125, ADR-0134 결정 5).
//!
//! layout 계산은 scene 문서 변환의 [`DocumentLayout`](stellar_scene::document::layout::DocumentLayout) 하나입니다.
//! `scene_edits`가 같은 change set으로 증분 layout을 갱신하고, 재생은 그 갱신에서 위치·크기가 바뀐 상자를 scene
//! 무효화(`LayoutRect`)로 옮깁니다. 재생이 scene source에서 layout 입력을 따로 만들지 않습니다(이전의 Free node →
//! absolute box 변환은 지웠습니다).

use stellar_scene::dirty::SceneInvalidation;
use stellar_scene::document::DocumentSceneSource;

/// 마지막 `scene_edits`의 layout rect 무효화. 문서를 다시 열 때(cold, ADR-0170 결정 3)는 layout을 scene 변환과 함께
/// 처음부터 계산하므로 무효화를 쓰지 않습니다.
pub fn invalidations(source: &DocumentSceneSource) -> Vec<SceneInvalidation> {
    source.layout().rect_invalidations()
}
