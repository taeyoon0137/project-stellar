//! XXII.3.2 검증: layout 규칙 완전성, 규칙별 진단 fixture, layout fixture golden과 `swiftc -typecheck` compile fixture.

use std::collections::BTreeMap;

use stellar_accessibility::node::{AccessibilityNode, AccessibilityRole};
use stellar_accessibility::snapshot::AccessibilitySnapshot;
use stellar_accessibility::tree::AccessibilityTree;
use stellar_core_types::value::{FiniteF32, Transform2D};
use stellar_layout::input::{IntrinsicContent, LayoutContent, LayoutInput, LayoutNode};
use stellar_layout::style::{
    AspectRatio, BoxSizing, ContentAlignment, Display, FlexBasis, FlexDirection, FlexWrap,
    GridLine, ItemAlignment, LayoutStyle, LengthPercentageAuto, Position, Size, TrackSize,
};
use stellar_target_profile::builtin;
use stellar_target_profile::capability::ElementKind;
use stellar_target_profile::overrides::VariantLayer;
use stellar_target_profile::validate::{ViewModel, ViewNode};

use super::ui_tests::{check_golden, ui, GOLDEN};
use super::*;
use crate::fixture::{self as fx, key, len, sid, Fixture};

fn css(f: impl FnOnce(&mut LayoutStyle)) -> LayoutStyle {
    let mut style = LayoutStyle::default();
    f(&mut style);
    style
}

fn text_content(width: f32, height: f32) -> LayoutContent {
    LayoutContent::Intrinsic(IntrinsicContent {
        width: len(width),
        height: len(height),
        baseline: Some(len(height * 0.75)),
    })
}

fn node(id: u8, parent: Option<u8>, element: ElementKind) -> ViewNode {
    ViewNode {
        id: sid(id),
        parent: parent.map(sid),
        element,
        contracts: Vec::new(),
    }
}

fn finite(value: f32) -> FiniteF32 {
    FiniteF32::new(value).expect("유한")
}

/// layout 규칙 진단 fixture(XXII.3.2·XXII.4.2 공용).
///
/// ```text
/// 1 Frame(flex column, content-box, 360×640, padding 16, space-between)
/// ├ 2 Frame(flex row wrap, baseline) ─ 3 Text(width 50%), 4 Text(min-width min-content, shrink 0)
/// ├ 5 Frame(flex row-reverse, space-around) ─ 6 Frame(grow 2, basis 0), 7 Frame(grow 1, basis 0)
/// ├ 8 Frame(grid 100px 1fr 2fr / 40px) ─ 9 Text(1 / 1, span 2), 10 Text(자동 배치)
/// ├ 11 Frame(160px, aspect-ratio 16 / 9, relative top 4 left 8, 90° 회전)
/// ├ 12 Frame(display none) ─ 13 Text
/// └ 14 Frame(200×100) ─ 15 Frame(absolute right 8 bottom 8, 20×20), 16 Frame(absolute, inset 모두 auto)
/// ```
pub(crate) fn layout_fixture() -> Fixture {
    let view = ViewModel {
        nodes: vec![
            node(1, None, ElementKind::FRAME),
            node(2, Some(1), ElementKind::FRAME),
            node(3, Some(2), ElementKind::TEXT),
            node(4, Some(2), ElementKind::TEXT),
            node(5, Some(1), ElementKind::FRAME),
            node(6, Some(5), ElementKind::FRAME),
            node(7, Some(5), ElementKind::FRAME),
            node(8, Some(1), ElementKind::FRAME),
            node(9, Some(8), ElementKind::TEXT),
            node(10, Some(8), ElementKind::TEXT),
            node(11, Some(1), ElementKind::FRAME),
            node(12, Some(1), ElementKind::FRAME),
            node(13, Some(12), ElementKind::TEXT),
            node(14, Some(1), ElementKind::FRAME),
            node(15, Some(14), ElementKind::FRAME),
            node(16, Some(14), ElementKind::FRAME),
        ],
        ..ViewModel::default()
    };
    let px = |v: f32| Size::Length(len(v));
    let children = |node: LayoutNode, ids: &[u8]| {
        ids.iter().enumerate().fold(node, |node, (order, child)| {
            node.with_child(sid(*child), key(order as u32 + 1))
        })
    };
    let half = stellar_core_types::value::Percentage::new(50.0).expect("%");
    let nodes = vec![
        children(
            LayoutNode::new(sid(1)).with_style(css(|s| {
                s.display = Display::Flex;
                s.flex_direction = FlexDirection::Column;
                s.box_sizing = BoxSizing::ContentBox;
                s.width = px(360.0);
                s.height = px(640.0);
                s.padding = fx::inset(16.0, 16.0, 16.0, 16.0);
                s.justify_content = ContentAlignment::SpaceBetween;
                s.row_gap = len(8.0);
            })),
            &[2, 5, 8, 11, 12, 14],
        ),
        children(
            LayoutNode::new(sid(2)).with_style(css(|s| {
                s.display = Display::Flex;
                s.flex_wrap = FlexWrap::Wrap;
                s.align_items = ItemAlignment::Baseline;
                s.column_gap = len(4.0);
            })),
            &[3, 4],
        ),
        LayoutNode::new(sid(3))
            .with_style(css(|s| s.width = Size::Percentage(half)))
            .with_content(text_content(20.0, 16.0)),
        LayoutNode::new(sid(4))
            .with_style(css(|s| {
                s.min_width = Size::MinContent;
                s.flex_shrink = FiniteF32::ZERO;
            }))
            .with_content(text_content(20.0, 16.0)),
        children(
            LayoutNode::new(sid(5)).with_style(css(|s| {
                s.display = Display::Flex;
                s.flex_direction = FlexDirection::RowReverse;
                s.justify_content = ContentAlignment::SpaceAround;
                s.height = px(40.0);
            })),
            &[6, 7],
        ),
        LayoutNode::new(sid(6)).with_style(css(|s| {
            s.flex_grow = finite(2.0);
            s.flex_basis = FlexBasis::Length(len(0.0));
        })),
        LayoutNode::new(sid(7)).with_style(css(|s| {
            s.flex_grow = finite(1.0);
            s.flex_basis = FlexBasis::Length(len(0.0));
        })),
        children(
            LayoutNode::new(sid(8)).with_style(css(|s| {
                s.display = Display::Grid;
                s.grid_template_columns = vec![
                    TrackSize::length(len(100.0)),
                    TrackSize::fr(finite(1.0)),
                    TrackSize::fr(finite(2.0)),
                ];
                s.grid_template_rows = vec![TrackSize::length(len(40.0))];
                s.column_gap = len(8.0);
            })),
            &[9, 10],
        ),
        LayoutNode::new(sid(9))
            .with_style(css(|s| {
                s.grid_column_start = GridLine::Line(1);
                s.grid_row_start = GridLine::Line(1);
                s.grid_column_end = GridLine::Span(2);
            }))
            .with_content(text_content(30.0, 16.0)),
        LayoutNode::new(sid(10)).with_content(text_content(30.0, 16.0)),
        LayoutNode::new(sid(11))
            .with_style(css(|s| {
                s.width = px(160.0);
                s.aspect_ratio = AspectRatio::new(16.0, 9.0);
                s.position = Position::Relative;
                s.top = LengthPercentageAuto::Length(len(4.0));
                s.left = LengthPercentageAuto::Length(len(8.0));
            }))
            .with_transform(Transform2D::new(0.0, 1.0, -1.0, 0.0, 0.0, 0.0).expect("회전")),
        children(
            LayoutNode::new(sid(12)).with_style(css(|s| s.display = Display::None)),
            &[13],
        ),
        LayoutNode::new(sid(13)).with_content(text_content(10.0, 10.0)),
        children(
            LayoutNode::new(sid(14)).with_style(css(|s| {
                s.width = px(200.0);
                s.height = px(100.0);
            })),
            &[15, 16],
        ),
        LayoutNode::new(sid(15)).with_style(css(|s| {
            s.position = Position::Absolute;
            s.right = LengthPercentageAuto::Length(len(8.0));
            s.bottom = LengthPercentageAuto::Length(len(8.0));
            s.width = px(20.0);
            s.height = px(20.0);
        })),
        LayoutNode::new(sid(16)).with_style(css(|s| {
            s.position = Position::Absolute;
            s.width = px(10.0);
            s.height = px(10.0);
        })),
    ];
    let mut tree = AccessibilityTree::new();
    tree.insert(AccessibilityNode::new(sid(1), AccessibilityRole::Generic))
        .expect("root");
    tree.push_root(sid(1));
    let texts = [
        (3, "가"),
        (4, "나"),
        (9, "넓은 칸"),
        (10, "자동"),
        (13, "숨김"),
    ]
    .into_iter()
    .map(|(id, value)| (sid(id), value.to_string()))
    .collect();
    Fixture {
        view,
        variants: VariantLayer::none(),
        layout: LayoutInput::new(sid(1), nodes),
        accessibility: AccessibilitySnapshot::from_tree(&tree).expect("snapshot"),
        texts,
        states: Vec::new(),
        tokens: Vec::new(),
        token_bindings: BTreeMap::new(),
        css_properties: BTreeMap::new(),
        machines: Vec::new(),
        motions: Vec::new(),
        contexts: Default::default(),
        catalog: builtin::catalog().expect("catalog"),
    }
}

#[test]
fn layout_sources_match_golden_static_fixtures() {
    let layout = layout_fixture();
    for (name, profile, dialect) in [
        (
            "layout_ios_swiftui.swift",
            fx::ios_profile(),
            AppleDialect::SwiftUi,
        ),
        (
            "layout_mac_appkit.swift",
            fx::mac_profile(),
            AppleDialect::AppKit,
        ),
    ] {
        let first = ui(&layout, &profile, dialect);
        assert_eq!(first, ui(&layout, &profile, dialect), "{name} 결정론");
        check_golden(GOLDEN, name, &first.source);
    }
}
