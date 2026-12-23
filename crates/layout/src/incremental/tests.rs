use super::*;
use crate::corpus::generate_corpus;
use crate::engine::compute_layout;
use crate::input::{IntrinsicContent, LayoutChild, LayoutContent};
use crate::intrinsic::DefaultMeasurer;
use crate::style::{
    ContentAlignment, FlexDirection, ItemAlignment, LengthPercentageAuto, MaxSize, Size,
};
use crate::test_support::{finite, fixed, id, key, len};
use std::collections::HashMap;
use stellar_core_types::value::{Insets, Length, Percentage, Transform2D};

/// SplitMix64(테스트 결정적 난수).
struct Rng(u64);

impl Rng {
    fn next(&mut self) -> u64 {
        self.0 = self.0.wrapping_add(0x9e37_79b9_7f4a_7c15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
        z ^ (z >> 31)
    }

    fn below(&mut self, n: usize) -> usize {
        (self.next() % n.max(1) as u64) as usize
    }

    fn length(&mut self, max: u32) -> Length {
        len(self.below(max as usize * 4 + 1) as f32 / 4.0)
    }
}

fn sorted_nodes(input: &LayoutInput) -> Vec<LayoutNode> {
    let mut nodes = input.nodes.clone();
    nodes.sort_by_key(|node| node.id);
    nodes
}

fn apply_model(model: &mut LayoutInput, edits: &[LayoutEdit]) {
    for edit in edits {
        match edit {
            LayoutEdit::Upsert(node) => match model.nodes.iter_mut().find(|n| n.id == node.id) {
                Some(slot) => *slot = (**node).clone(),
                None => model.nodes.push((**node).clone()),
            },
            LayoutEdit::Remove(target) => model.nodes.retain(|n| n.id != *target),
        }
    }
}

fn random_size(rng: &mut Rng) -> Size {
    match rng.below(6) {
        0 | 1 => Size::Length(rng.length(120)),
        2 => Size::FitContent,
        3 => Size::Auto,
        4 => Size::MinContent,
        _ => Size::Percentage(Percentage::new(rng.below(100) as f32).unwrap()),
    }
}

fn random_edits(model: &LayoutInput, rng: &mut Rng, next_id: &mut u64) -> Vec<LayoutEdit> {
    let parents: HashMap<StableId, StableId> = model
        .nodes
        .iter()
        .flat_map(|n| n.children.iter().map(move |c| (c.id, n.id)))
        .collect();
    let by_id: HashMap<StableId, &LayoutNode> = model.nodes.iter().map(|n| (n.id, n)).collect();
    let node = &model.nodes[rng.below(model.nodes.len())];
    let mut new = node.clone();
    let mut edits = Vec::new();
    // 부모를 바꾸는 이동(두 부모가 함께 바뀌는 batch)은 적은 fixture에서도 나오도록 더 자주 고릅니다.
    match rng.below(20) {
        0 => new.style.width = random_size(rng),
        1 => new.style.height = random_size(rng),
        2 => {
            let p = rng.length(8).get();
            new.style.padding = Insets::new(p, p / 2.0, p, 0.0).unwrap();
            // content-box(ADR-0086)에서는 padding이 px 크기 node의 border box도 바꿉니다.
            if rng.below(2) == 0 {
                new.style.box_sizing = match new.style.box_sizing {
                    crate::style::BoxSizing::BorderBox => crate::style::BoxSizing::ContentBox,
                    crate::style::BoxSizing::ContentBox => crate::style::BoxSizing::BorderBox,
                };
            }
        }
        3 => {
            new.style.display = if new.style.display == Display::None {
                Display::Block
            } else {
                Display::None
            }
        }
        4 => {
            new.transform = Transform2D::new(1.0, 0.0, 0.0, 1.0, rng.length(9).get(), 0.0).unwrap();
        }
        5 => {
            new.style.flex_grow = finite(rng.below(3) as f32);
            new.style.flex_shrink = finite(rng.below(3) as f32);
        }
        6 => {
            new.style.position = if rng.below(2) == 0 {
                Position::Absolute
            } else {
                Position::Relative
            };
            new.style.left = LengthPercentageAuto::Length(rng.length(50));
            new.style.top = LengthPercentageAuto::Length(rng.length(50));
        }
        7 => {
            if let LayoutContent::Intrinsic(content) = &mut new.content {
                content.width = rng.length(90);
            } else if new.children.is_empty() {
                new.content = LayoutContent::Intrinsic(IntrinsicContent {
                    width: rng.length(40),
                    height: rng.length(20),
                    baseline: Some(len(8.0)),
                });
            }
        }
        8 => {
            *next_id += 1;
            let child = LayoutNode::new(id(*next_id))
                .with_style(fixed(rng.length(30).get(), rng.length(30).get()));
            if !new.content.is_leaf() {
                new.children.push(LayoutChild {
                    id: child.id,
                    order_key: key(rng.below(5000) as u32),
                });
                edits.push(LayoutEdit::upsert(child));
            }
        }
        9 => {
            let leaves: Vec<StableId> = new
                .children
                .iter()
                .map(|c| c.id)
                .filter(|c| by_id.get(c).is_some_and(|n| n.children.is_empty()))
                .collect();
            if let Some(&leaf) = leaves.get(rng.below(leaves.len().max(1))) {
                new.children.retain(|c| c.id != leaf);
                edits.push(LayoutEdit::Remove(leaf));
            }
        }
        10 => {
            if !new.children.is_empty() {
                let at = rng.below(new.children.len());
                new.children[at].order_key = key(rng.below(5000) as u32);
            }
        }
        11 | 16..=19 => {
            let leaf = &model.nodes[rng.below(model.nodes.len())];
            if leaf.id != node.id && leaf.id != model.root && !new.content.is_leaf() {
                if let Some(&old_parent) = parents.get(&leaf.id) {
                    if old_parent != node.id {
                        let mut old = by_id[&old_parent].clone();
                        old.children.retain(|c| c.id != leaf.id);
                        edits.push(LayoutEdit::upsert(old));
                        new.children.push(LayoutChild {
                            id: leaf.id,
                            order_key: key(rng.below(5000) as u32),
                        });
                    }
                }
            }
        }
        12 => {
            new.style.display = match rng.below(3) {
                0 => Display::Block,
                1 => Display::Grid,
                _ => Display::Flex,
            };
            new.style.grid_template_columns =
                vec![crate::style::TrackSize::fr(finite(1.0)); rng.below(3)];
            new.style.flex_direction = if rng.below(2) == 0 {
                FlexDirection::Row
            } else {
                FlexDirection::Column
            };
            new.style.justify_content = ContentAlignment::Center;
            new.style.align_items = ItemAlignment::FlexEnd;
        }
        13 => {
            let child = if rng.below(2) == 0 {
                id(999_999)
            } else {
                model.root
            };
            new.children.push(LayoutChild {
                id: child,
                order_key: key(1),
            });
        }
        14 => new.style.max_width = MaxSize::Length(rng.length(60)),
        _ => new.style.min_width = Size::Length(rng.length(60)),
    }
    edits.push(LayoutEdit::upsert(new));
    edits
}

#[test]
fn random_edits_match_full_compute_and_reject_invalid_batches() {
    let mut applied = 0;
    let mut rejected = 0;
    let mut reused = 0;
    let mut moved = 0;
    for (n, fixture) in generate_corpus(2).into_iter().enumerate() {
        let mut rng = Rng(0x5eed + n as u64);
        let mut next_id = 1_000_000;
        let mut model = fixture.input.clone();
        let (mut session, _) =
            IncrementalLayout::new(fixture.input.clone(), &DefaultMeasurer).unwrap();
        for step in 0..24 {
            let context = format!("{} step {step}", fixture.name);
            let edits = random_edits(&model, &mut rng, &mut next_id);
            let moves = edits.len() == 2
                && edits
                    .iter()
                    .all(|e| matches!(e, LayoutEdit::Upsert(n) if model.node(n.id).is_some()));
            let mut expected = model.clone();
            apply_model(&mut expected, &edits);
            let valid = expected.validate().is_ok();
            let full = if valid {
                compute_layout(&expected).ok()
            } else {
                None
            };
            let before = session.result().ok();
            let recovering = before.is_none();
            let outcome = session.apply(edits, &DefaultMeasurer);
            if !valid {
                assert!(outcome.is_err(), "{context}: 잘못된 batch를 받아들임");
                assert_eq!(
                    sorted_nodes(session.input()),
                    sorted_nodes(&model),
                    "{context}"
                );
                assert_eq!(session.result().ok(), before, "{context}");
                rejected += 1;
                continue;
            }
            model = expected;
            assert_eq!(
                sorted_nodes(session.input()),
                sorted_nodes(&model),
                "{context}"
            );
            assert_eq!(
                session.tree.depth,
                model.tree().unwrap().depth,
                "{context}: tree 깊이"
            );
            match full {
                Some(full) => {
                    let stats = outcome.unwrap_or_else(|e| panic!("{context}: {e}"));
                    assert_eq!(
                        stats.full_layouts,
                        u64::from(recovering),
                        "{context}: 전체 레이아웃으로 대신함"
                    );
                    assert_eq!(
                        session.result().unwrap().encode(),
                        full.encode(),
                        "{context}"
                    );
                    for node in &model.nodes {
                        let expected = full.get(node.id).copied();
                        assert_eq!(session.layout_box(node.id), expected, "{context}");
                    }
                    reused += stats.reused;
                    applied += 1;
                    moved += usize::from(moves);
                }
                None => {
                    assert!(outcome.is_err(), "{context}");
                    assert_eq!(session.result(), Err(LayoutError::LayoutUnavailable));
                }
            }
        }
    }
    assert!(applied > 100, "{applied}");
    assert!(rejected > 10, "{rejected}");
    assert!(reused > 0);
    assert!(moved > 10, "{moved}");
}
