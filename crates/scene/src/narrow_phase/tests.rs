//! narrow-phase hit test 테스트 (XI.3.4).

use std::sync::Arc;

use super::*;
use crate::fixtures::{self, p, solid};
use crate::node::PathPrimitive;
use crate::snapshot::SceneSnapshot;
use crate::stack::{PaintStack, PaintStackRef};
use stellar_core_types::revision::{DocumentRevision, SceneRevision};

fn fill() -> PaintLayer {
    PaintLayer::Fill(solid(0.2, 0.4, 0.6, 1.0))
}

fn stroke(width: f32, align: StrokeAlign, cap: StrokeCap) -> PaintLayer {
    PaintLayer::Stroke(StrokeLayer::new(solid(0.0, 0.0, 0.0, 1.0), width, align, cap).unwrap())
}

fn node(
    source: u64,
    z: u64,
    content: SceneContent,
    transform: Transform2D,
    layers: Vec<PaintLayer>,
) -> Arc<SceneNode> {
    let mut spec = fixtures::spec(source, content, z);
    spec.world_transform = transform;
    spec.paint = PaintStackRef::new(PaintStack {
        layers,
        ..PaintStack::empty()
    });
    Arc::new(SceneNode::leaf(spec))
}

fn index_of(nodes: Vec<Arc<SceneNode>>) -> SceneSpatialIndex {
    SceneSpatialIndex::build(
        &SceneSnapshot::new(DocumentRevision(1), SceneRevision(1), nodes).unwrap(),
    )
}

fn narrow(index: &SceneSpatialIndex, x: f32, y: f32) -> HitResult {
    hit_test(index, p(x, y), &NarrowPhaseOptions::EXACT, &LayoutBoxesOnly)
}

fn path(commands: Vec<PathCommand>, fill_rule: FillRule) -> SceneContent {
    SceneContent::Path(PathPrimitive {
        geometry: PathGeometry::new(commands).unwrap(),
        fill_rule,
    })
}

/// `(x0, y0)`~`(x1, y1)` 사각형 subpath(`clockwise`면 화면 기준 시계 방향).
fn square(x0: f32, y0: f32, x1: f32, y1: f32, clockwise: bool) -> Vec<PathCommand> {
    let corners = if clockwise {
        [(x0, y0), (x1, y0), (x1, y1), (x0, y1)]
    } else {
        [(x0, y0), (x0, y1), (x1, y1), (x1, y0)]
    };
    let mut commands = vec![PathCommand::MoveTo(p(corners[0].0, corners[0].1))];
    commands.extend(
        corners[1..]
            .iter()
            .map(|&(x, y)| PathCommand::LineTo(p(x, y))),
    );
    commands.push(PathCommand::Close);
    commands
}

#[test]
fn path_fill_rules_and_stroke_alignment() {
    // 검증 기준(XI.3.4): Path — fill rule과 stroke 정렬별 띠.
    let mut nested = square(0.0, 0.0, 100.0, 100.0, true);
    nested.extend(square(25.0, 25.0, 75.0, 75.0, true));
    let mut reversed = square(0.0, 0.0, 100.0, 100.0, true);
    reversed.extend(square(25.0, 25.0, 75.0, 75.0, false));
    for (commands, fill_rule, hole_hit) in [
        (nested.clone(), FillRule::EvenOdd, false),
        (nested, FillRule::NonZero, true),
        (reversed, FillRule::NonZero, false),
    ] {
        let index = index_of(vec![node(
            1,
            1,
            path(commands, fill_rule),
            Transform2D::identity(),
            vec![fill()],
        )]);
        assert_eq!(
            !narrow(&index, 50.0, 50.0).hits.is_empty(),
            hole_hit,
            "{fill_rule:?}"
        );
        assert!(!narrow(&index, 10.0, 10.0).hits.is_empty());
    }

    // 사각형 20~80, stroke 폭 6, fill 없음.
    let cases = [
        // (x, center, inside, outside)
        (21.0, true, true, false),
        (24.0, false, true, false),
        (27.0, false, false, false),
        (19.0, true, false, true),
        (17.5, true, false, true),
        (16.5, false, false, true),
        (15.0, false, false, true),
        (13.0, false, false, false),
    ];
    for (align, column) in [
        (StrokeAlign::Center, 0usize),
        (StrokeAlign::Inside, 1),
        (StrokeAlign::Outside, 2),
    ] {
        let index = index_of(vec![node(
            1,
            1,
            path(square(20.0, 20.0, 80.0, 80.0, true), FillRule::NonZero),
            Transform2D::identity(),
            vec![stroke(6.0, align, StrokeCap::Butt)],
        )]);
        for (x, center, inside, outside) in cases {
            let expected = [center, inside, outside][column];
            assert_eq!(
                !narrow(&index, x, 50.0).hits.is_empty(),
                expected,
                "{align:?} x={x}"
            );
        }
        // fill이 없으므로 중앙은 통과합니다.
        assert!(narrow(&index, 50.0, 50.0).hits.is_empty());
    }

    // paint layer가 없는 path는 fill 영역으로 판정합니다(선택 불가 node 방지).
    let index = index_of(vec![node(
        1,
        1,
        path(square(20.0, 20.0, 80.0, 80.0, true), FillRule::NonZero),
        Transform2D::identity(),
        Vec::new(),
    )]);
    assert!(!narrow(&index, 50.0, 50.0).hits.is_empty());
    assert!(narrow(&index, 10.0, 50.0).hits.is_empty());
}
