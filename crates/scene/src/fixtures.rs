//! 테스트 전용 scene fixture 생성기 (XI.1.2).
//!
//! 고정 seed의 결정론적 난수(SplitMix64)로 world transform·layout rect·clip stack·paint
//! stack·z-order·hit-test metadata를 모두 채운 scene을 만듭니다. 같은 설정은 항상 같은
//! snapshot을 만듭니다.

use stellar_core_types::color::{Color, ColorSpace};
use stellar_core_types::ids::StableId;
use stellar_core_types::value::{Rect, Size2, Transform2D, Vec2};

use crate::node::{HitTestMeta, SceneContent, SceneNodeSpec, ZOrder};
use crate::stack::{ClipStackRef, Paint, PaintStackRef};

pub(crate) fn id(n: u64) -> StableId {
    let mut bytes = [0u8; 16];
    bytes[8..].copy_from_slice(&n.to_be_bytes());
    StableId::from_bytes(bytes)
}

pub(crate) fn p(x: f32, y: f32) -> Vec2 {
    Vec2::new(x, y).expect("finite point")
}

pub(crate) fn rect(x: f32, y: f32, w: f32, h: f32) -> Rect {
    Rect::new(p(x, y), Size2::new(w, h).expect("non-negative size"))
}

pub(crate) fn solid(r: f32, g: f32, b: f32, a: f32) -> Paint {
    Paint::Solid(Color::new(ColorSpace::Srgb, r, g, b, a).expect("valid color"))
}

/// 항등 변환·content 상자 layout·clip 없음·빈 paint·interactive 기본 spec.
pub(crate) fn spec(source: u64, content: SceneContent, z: u64) -> SceneNodeSpec {
    let layout_rect = match &content {
        SceneContent::Rect(r) => r.rect,
        SceneContent::Text(t) => t.bounds,
        SceneContent::Image(i) => i.bounds,
        SceneContent::Path(_) => rect(0.0, 0.0, 0.0, 0.0),
    };
    SceneNodeSpec {
        source: id(source),
        content,
        world_transform: Transform2D::identity(),
        layout_rect,
        clip: ClipStackRef::none(),
        paint: PaintStackRef::empty(),
        z: ZOrder(z),
        hit: HitTestMeta::INTERACTIVE,
    }
}
