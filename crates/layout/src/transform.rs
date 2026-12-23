//! local transform 적용 정책 (X.2.4).
//!
//! # 초기 정책
//!
//! - node의 local transform([`crate::input::LayoutNode::transform`])은 레이아웃 계산에 **참여하지
//!   않습니다**. 크기 해석, 형제 배치(flow), 부모 콘텐츠 기반 크기, overflow bounds는 모두 변환 전 layout
//!   rect로 계산합니다. 따라서 회전·확대된 자식도 형제 flow와 부모 크기를 바꾸지 않습니다.
//! - transform은 layout rect가 확정된 **뒤** 적용합니다. 자식 local 좌표의 점 `p`는 먼저 local
//!   transform `T`(자식 원점 = border box 좌상단 기준)를 거친 뒤 layout rect origin만큼 이동합니다:
//!   `parent = translate(rect.origin) ∘ T`. [`placement_transform`]이 이 합성 결과를 줍니다.
//! - 변환된 시각 bounds(hit test·culling용)는 scene 단계 책임이며 layout overflow bounds에 넣지
//!   않습니다.

use stellar_core_types::value::Transform2D;

use crate::error::LayoutError;
use crate::output::LayoutBox;

/// 자식 local 좌표 → 부모 local 좌표 변환(`translate(rect.origin) ∘ local`)을 만듭니다.
pub fn placement_transform(
    layout_box: &LayoutBox,
    local: &Transform2D,
) -> Result<Transform2D, LayoutError> {
    let rect = layout_box.local_rect();
    let translate = Transform2D::new(
        1.0,
        0.0,
        0.0,
        1.0,
        rect.x().to_px_f32().get(),
        rect.y().to_px_f32().get(),
    )
    .map_err(|_| LayoutError::NonFinite {
        field: "placement translate",
    })?;
    local.then(&translate).map_err(|_| LayoutError::NonFinite {
        field: "placement transform",
    })
}

/// `rotate(<angle>)`의 행렬(속성 모델 15장 O13, IX.11.9 결정).
///
/// 직각 배수(0·90·180·270도와 그 ±360k)는 sin·cos를 정확한 0·±1로 둡니다. 그 밖의 각은 f64 `sin_cos`를 한 번 계산해
/// f32로 반올림합니다. 플랫폼 libm 차이는 f64 결과의 마지막 bit에만 나타나 f32 반올림 뒤 같은 값이 될 가능성이
/// 높지만 보장하지 않으므로, 저장 형식은 회전을 분해하지 않고 `matrix()`로 둡니다(ADR-0024 결정 8).
pub fn rotate_matrix(degrees: f32) -> Result<Transform2D, LayoutError> {
    let non_finite = |_| LayoutError::NonFinite { field: "rotate" };
    let turns = degrees.rem_euclid(360.0);
    let (sin, cos) = if turns == 0.0 {
        (0.0, 1.0)
    } else if turns == 90.0 {
        (1.0, 0.0)
    } else if turns == 180.0 {
        (0.0, -1.0)
    } else if turns == 270.0 {
        (-1.0, 0.0)
    } else {
        let (s, c) = f64::from(degrees).to_radians().sin_cos();
        (s as f32, c as f32)
    };
    Transform2D::new(cos, sin, -sin, cos, 0.0, 0.0).map_err(non_finite)
}

/// node의 CSS 위치와 변형을 부모 좌표 변환 하나로 합성합니다(IX.11.9).
///
/// CSS 순서는 `translate(left, top)`(layout 결과 위치) 뒤 `transform-origin` o에 대해
/// `translate(o) ∘ transform ∘ translate(-o)`입니다. `transform`은 node border box 좌상단 원점의 선형 행렬과 이동을
/// 담은 `matrix(a, b, c, d, e, f)`입니다. o가 0이면 결과는 `translate(position) ∘ transform`입니다.
pub fn css_node_transform(
    position: (f32, f32),
    origin: (f32, f32),
    transform: &Transform2D,
) -> Result<Transform2D, LayoutError> {
    let non_finite = |_| LayoutError::NonFinite {
        field: "css transform",
    };
    let translate = |x: f32, y: f32| Transform2D::new(1.0, 0.0, 0.0, 1.0, x, y).map_err(non_finite);
    let around = if origin == (0.0, 0.0) {
        *transform
    } else {
        translate(-origin.0, -origin.1)?
            .then(transform)
            .and_then(|t| t.then(&Transform2D::new(1.0, 0.0, 0.0, 1.0, origin.0, origin.1)?))
            .map_err(non_finite)?
    };
    around
        .then(&translate(position.0, position.1)?)
        .map_err(non_finite)
}
