//! 증분 frame compile 테스트 (ADR-0090, ADR-0156).
//!
//! 기준은 한 가지입니다: [`FrameCompiler`]가 어떤 frame 순서로 compile하든 결과는 같은 입력의
//! [`compile_frame`] 결과와 같아야 합니다. 그 위에서 재사용 집계가 바뀐 부분만 다시 처리했는지 확인합니다.

use std::fmt::Write as _;
use std::sync::Arc;

use stellar_scene::spatial::SceneSpatialIndex;
use stellar_scene::visibility::visible_candidates;
use stellar_scene::SceneSnapshot;

use super::super::tests::{input, random_scene, viewport_with, Rng};
use super::super::*;
use crate::test_scene::{
    group, opaque, path_clip, rect, rect_clip, snapshot, ClipFx, NodeFx, IDENTITY,
};

/// plan의 비교용 표현(draw·pass·layer·graph 순서). 같은 snapshot의 node는 z로 식별합니다.
fn fingerprint(plan: &FramePlan) -> String {
    let mut out = String::new();
    let _ = writeln!(out, "order {:?}", plan.graph.order());
    for pass in &plan.passes {
        let _ = writeln!(
            out,
            "pass {:?} {:?} {:?}",
            pass.pass, pass.class, pass.layer
        );
        for draw in &pass.draws {
            let source = match &draw.source {
                DrawSource::Content(node) => format!("content {}", node.z().0),
                DrawSource::Layer { layer, node } => format!("layer {} {}", layer.0, node.z().0),
            };
            let _ = writeln!(
                out,
                "  z={} depth={} {:?} {source} opacity={:08x} {:?} {:?}",
                draw.z.0,
                draw.depth,
                draw.class,
                draw.opacity.get().to_bits(),
                draw.blend,
                draw.clip
            );
        }
    }
    for layer in &plan.layers {
        let _ = writeln!(
            out,
            "layer {} node={} parent={:?} output={:?}",
            layer.id.0,
            layer.node.z().0,
            layer.parent,
            layer.output
        );
    }
    out
}

fn full(scene: &SceneSnapshot, viewport: &Viewport, boundaries: EffectBoundaries) -> String {
    fingerprint(&compile_frame(&input(scene, viewport, boundaries)).unwrap())
}

/// node 위치(최상위 index, 자식 index, …) 목록(pre-order).
fn paths(roots: &[NodeFx]) -> Vec<Vec<usize>> {
    fn walk(node: &NodeFx, path: &mut Vec<usize>, out: &mut Vec<Vec<usize>>) {
        out.push(path.clone());
        for (index, child) in node.children.iter().enumerate() {
            path.push(index);
            walk(child, path, out);
            path.pop();
        }
    }
    let mut out = Vec::new();
    for (index, root) in roots.iter().enumerate() {
        let mut path = vec![index];
        walk(root, &mut path, &mut out);
    }
    out
}

fn node_at<'a>(roots: &'a mut [NodeFx], path: &[usize]) -> &'a mut NodeFx {
    let (first, rest) = path.split_first().unwrap();
    let mut node = &mut roots[*first];
    for index in rest {
        node = &mut node.children[*index];
    }
    node
}

fn node_in<'s>(scene: &'s SceneSnapshot, path: &[usize]) -> &'s Arc<SceneNode> {
    let (first, rest) = path.split_first().unwrap();
    let mut node = scene.root(*first).unwrap();
    for index in rest {
        node = node.child(*index).unwrap();
    }
    node
}

/// `scene`에서 `path` 위치 subtree만 `edited`의 같은 위치 subtree로 바꾼 snapshot. 나머지 node는 `scene`과 같은
/// `Arc`입니다. 바꾼 subtree 안에서도 값이 그대로인 자손 subtree는 `scene`의 `Arc`를 다시 씁니다(scene 증분
/// build가 만드는 공유와 같음: 조상 paint만 바뀌면 자식은 같은 `Arc`로 남고 문맥만 달라짐).
fn replaced(scene: &SceneSnapshot, edited: &SceneSnapshot, path: &[usize]) -> SceneSnapshot {
    let mut out = scene
        .replace_node(
            scene.document_revision(),
            edited.scene_revision(),
            path,
            Arc::clone(node_in(edited, path)),
        )
        .unwrap();
    let mut pending = vec![path.to_vec()];
    while let Some(at) = pending.pop() {
        let count = node_in(&out, &at).child_count();
        for index in 0..count {
            let mut child = at.clone();
            child.push(index);
            let old = node_in(scene, &child);
            if **node_in(&out, &child) == **old {
                out = out
                    .replace_node(
                        out.document_revision(),
                        out.scene_revision(),
                        &child,
                        Arc::clone(old),
                    )
                    .unwrap();
            } else {
                pending.push(child);
            }
        }
    }
    out
}

/// node 하나의 내용을 바꿉니다(색·불투명도·위치·숨김 중 하나).
fn edit(node: &mut NodeFx, rng: &mut Rng) {
    match rng.below(5) {
        0 => node.paint.fills = vec![[0.9, 0.1, 0.1, 1.0]],
        1 => node.paint.opacity = if node.paint.opacity < 1.0 { 1.0 } else { 0.5 },
        2 => node.transform = [1.0, 0.0, 0.0, 1.0, 0.25, 1.0],
        3 => node.hidden = !node.hidden,
        _ => node.paint.blend = if node.paint.blend == 0 { 2 } else { 0 },
    }
}

#[test]
fn incremental_plans_match_full_compile_on_random_edits() {
    let viewport = viewport_with(16.0, 16.0, IDENTITY);
    let mut rng = Rng(0x1ce5_7a11_0000_0090);
    let mut reused = 0u64;
    for round in 0..300 {
        let boundaries = if round % 2 == 0 {
            EffectBoundaries::Minimal
        } else {
            EffectBoundaries::Conservative
        };
        let roots = random_scene(&mut rng);
        let mut compiler = FrameCompiler::new();
        let mut scene = snapshot(&roots);
        // 문맥이 정해진 뒤 두 번째 frame부터 다음 frame용 상태를 남깁니다.
        for _ in 0..2 {
            let plan = compiler
                .compile(&input(&scene, &viewport, boundaries))
                .unwrap();
            assert_eq!(fingerprint(&plan), full(&scene, &viewport, boundaries));
        }
        let mut current = roots.clone();
        for _ in 0..4 {
            let all = paths(&current);
            let path = all[rng.below(all.len() as u64) as usize].clone();
            let mut edited_roots = current.clone();
            edit(node_at(&mut edited_roots, &path), &mut rng);
            let edited = snapshot(&edited_roots);
            scene = replaced(&scene, &edited, &path);
            current = edited_roots;
            let plan = compiler
                .compile(&input(&scene, &viewport, boundaries))
                .unwrap();
            assert_eq!(
                fingerprint(&plan),
                full(&scene, &viewport, boundaries),
                "round {round} path {path:?}"
            );
            assert!(!compiler.last_reuse().context_changed);
            reused += compiler.last_reuse().reused_subtrees;
        }
    }
    // 무작위 편집이 재사용 경로를 충분히 지납니다.
    assert!(reused > 200, "{reused}");
}

/// 무작위 clip(사각형·둥근 사각형·path).
fn random_clip(rng: &mut Rng) -> ClipFx {
    let x = rng.below(10) as f32;
    let y = rng.below(10) as f32;
    let w = (rng.below(8) + 2) as f32;
    let h = (rng.below(8) + 2) as f32;
    match rng.below(3) {
        0 => rect_clip([x, y, w, h]),
        1 => {
            let mut clip = rect_clip([x, y, w, h]);
            clip.radii = [1.0; 4];
            clip
        }
        _ => path_clip(&[[x, y], [x + w, y], [x, y + h]]),
    }
}

/// 각 node에 자기 clip을 덧붙이고 조상 clip을 물려받게 합니다(scene에서 Frame clip이 자손에 쌓이는 모양).
fn with_inherited_clips(roots: &mut [NodeFx], rng: &mut Rng) {
    fn walk(node: &mut NodeFx, inherited: &[ClipFx], rng: &mut Rng) {
        let mut own: Vec<ClipFx> = inherited.to_vec();
        if rng.below(3) == 0 {
            own.push(random_clip(rng));
        }
        node.clips = own.clone();
        for child in &mut node.children {
            walk(child, &own, rng);
        }
    }
    for root in roots {
        walk(root, &[], rng);
    }
}

/// 자기 clip 하나를 바꾸고 자손에게 같은 변경을 물려줍니다(조상 clip 편집).
fn edit_clip(node: &mut NodeFx, rng: &mut Rng) {
    let depth = node.clips.len();
    let clip = random_clip(rng);
    fn walk(node: &mut NodeFx, depth: usize, clip: &ClipFx) {
        if depth == 0 || node.clips.len() < depth {
            node.clips.push(clip.clone());
        } else {
            node.clips[depth - 1] = clip.clone();
        }
        for child in &mut node.children {
            walk(child, depth, clip);
        }
    }
    walk(node, depth, &clip);
}

#[test]
fn incremental_plans_match_full_compile_with_clips_and_visible_lists() {
    // 조상 clip이 쌓인 scene, 가시 후보 목록, clip 편집에서도 증분 결과가 전체 compile과 같습니다.
    let viewport = viewport_with(12.0, 12.0, [1.0, 0.0, 0.0, 1.0, -1.0, -1.0]);
    let mut rng = Rng(0x1ce5_7a11_c11f_0090);
    let mut reused = 0u64;
    for round in 0..200 {
        let boundaries = if round % 2 == 0 {
            EffectBoundaries::Minimal
        } else {
            EffectBoundaries::Conservative
        };
        let mut current = random_scene(&mut rng);
        with_inherited_clips(&mut current, &mut rng);
        let mut scene = snapshot(&current);
        let mut compiler = FrameCompiler::new();
        for step in 0..7 {
            if step >= 2 {
                let all = paths(&current);
                let path = all[rng.below(all.len() as u64) as usize].clone();
                let mut edited_roots = current.clone();
                let target = node_at(&mut edited_roots, &path);
                if rng.below(2) == 0 {
                    edit_clip(target, &mut rng);
                } else {
                    edit(target, &mut rng);
                }
                let edited = snapshot(&edited_roots);
                scene = replaced(&scene, &edited, &path);
                current = edited_roots;
            }
            let index = SceneSpatialIndex::build(&scene);
            let visible = visible_candidates(&index, &viewport);
            let mut compile = input(&scene, &viewport, boundaries);
            compile.visible = Some(&visible);
            let plan = compiler.compile(&compile).unwrap();
            assert_eq!(
                fingerprint(&plan),
                fingerprint(&compile_frame(&compile).unwrap()),
                "round {round} step {step}"
            );
            reused += compiler.last_reuse().reused_subtrees;
        }
    }
    // 가시 후보가 그대로인 frame에서는 재사용 경로를 지납니다.
    assert!(reused > 100, "{reused}");
}

#[test]
fn shared_child_subtree_is_recollected_when_its_target_context_changes() {
    // 조상 paint만 바뀌면 scene 증분 build는 자식 subtree를 같은 `Arc`로 둡니다. 그 자식의 draw 구간은 접힌
    // opacity(Minimal 접기)나 clip 시작 depth(Conservative layer)가 달라졌으므로 재사용하면 안 됩니다.
    let viewport = viewport_with(40.0, 40.0, IDENTITY);
    // 바깥 clip은 둥근 사각형(복합 clip)이라 clip 시작 depth에 따라 draw의 clip 계획이 달라집니다.
    let mut outer = rect_clip([0.0, 0.0, 30.0, 30.0]);
    outer.radii = [3.0; 4];
    let inner = rect_clip([0.0, 0.0, 20.5, 20.0]);
    let tree = |opacity: f32| {
        vec![group(
            1,
            [0.0, 0.0, 30.0, 30.0],
            vec![group(
                2,
                [0.0, 0.0, 20.0, 20.0],
                vec![
                    rect(3, [0.0, 0.0, 4.0, 4.0], opaque(1.0, 0.0, 0.0))
                        .with_clip(outer.clone())
                        .with_clip(inner.clone()),
                    rect(4, [10.0, 10.0, 4.0, 4.0], opaque(0.0, 1.0, 0.0))
                        .with_clip(outer.clone())
                        .with_clip(inner.clone()),
                ],
            )
            .with_clip(outer.clone())],
        )
        .with_clip(outer.clone())
        .with_opacity(opacity)]
    };
    for boundaries in [EffectBoundaries::Minimal, EffectBoundaries::Conservative] {
        let before = snapshot(&tree(1.0));
        let mut compiler = FrameCompiler::new();
        for _ in 0..2 {
            compiler
                .compile(&input(&before, &viewport, boundaries))
                .unwrap();
        }
        let after = replaced(&before, &snapshot(&tree(0.5)), &[0]);
        // 자식 group 2는 이전 snapshot과 같은 `Arc`입니다.
        assert!(Arc::ptr_eq(
            node_in(&before, &[0, 0]),
            node_in(&after, &[0, 0])
        ));
        let plan = compiler
            .compile(&input(&after, &viewport, boundaries))
            .unwrap();
        assert_eq!(
            fingerprint(&plan),
            full(&after, &viewport, boundaries),
            "{boundaries:?}"
        );
        assert_eq!(compiler.last_reuse().reused_subtrees, 0, "{boundaries:?}");
        // 같은 문맥의 다음 frame은 다시 재사용합니다.
        let plan = compiler
            .compile(&input(&after, &viewport, boundaries))
            .unwrap();
        assert_eq!(fingerprint(&plan), full(&after, &viewport, boundaries));
    }
}

/// 화면을 채우는 card 50개(card마다 사각형 clip 안 사각형 4개).
fn cards() -> Vec<NodeFx> {
    let mut roots = Vec::new();
    let mut id = 0u8;
    for card in 0..50u8 {
        let x = f32::from(card % 10) * 10.0;
        let y = f32::from(card / 10) * 10.0;
        let clip = rect_clip([x, y, 9.0, 9.0]);
        let mut children = Vec::new();
        for leaf in 0..4u8 {
            id = id.wrapping_add(1);
            children.push(
                rect(
                    id,
                    [x + f32::from(leaf) * 2.0, y, 2.0, 2.0],
                    opaque(0.1, 0.2, 0.3),
                )
                .with_clip(clip.clone()),
            );
        }
        id = id.wrapping_add(1);
        roots.push(group(id, [x, y, 9.0, 9.0], children));
    }
    roots
}

#[test]
fn single_leaf_edit_revisits_only_its_card() {
    // 검증 기준(XI.2.5와 같은 방식): 단일 property 편집의 재처리 수가 예상과 같습니다.
    let viewport = viewport_with(100.0, 50.0, IDENTITY);
    let roots = cards();
    let before = snapshot(&roots);
    let mut compiler = FrameCompiler::new();
    compiler
        .compile(&input(&before, &viewport, EffectBoundaries::Minimal))
        .unwrap();
    assert!(compiler.last_reuse().context_changed);
    compiler
        .compile(&input(&before, &viewport, EffectBoundaries::Minimal))
        .unwrap();
    assert_eq!(compiler.last_reuse().reused_subtrees, 0);
    assert!(compiler.last_reuse().reused_plan);

    // card 7의 둘째 사각형 색만 바꿉니다.
    let mut edited_roots = roots.clone();
    edited_roots[7].children[1].paint.fills = vec![opaque(0.9, 0.0, 0.0)];
    let after = replaced(&before, &snapshot(&edited_roots), &[7, 1]);
    let plan = compiler
        .compile(&input(&after, &viewport, EffectBoundaries::Minimal))
        .unwrap();
    assert_eq!(
        fingerprint(&plan),
        full(&after, &viewport, EffectBoundaries::Minimal)
    );
    let reuse = compiler.last_reuse();
    // 나머지 card 49개는 재사용하고, card 7은 자신과 자식 4개만 다시 처리합니다.
    assert_eq!(reuse.reused_subtrees, 49);
    assert_eq!(reuse.reused_draws, 49 * 4);
    assert_eq!(reuse.visited_nodes, 49 + 1 + 4);
    assert!(!reuse.context_changed);

    // 바뀌지 않은 frame은 직전 plan을 그대로 돌려줍니다.
    let again = compiler
        .compile(&input(&after, &viewport, EffectBoundaries::Minimal))
        .unwrap();
    assert!(Arc::ptr_eq(&plan, &again));
    assert!(compiler.last_reuse().reused_plan);
    assert_eq!(compiler.last_reuse().visited_nodes, 0);

    // scene이 같고 clear 색만 다르면 graph만 다시 만들고 최상위 card 50개를 모두 재사용합니다.
    let cleared = CompileInput {
        clear: clear_gray(),
        ..input(&after, &viewport, EffectBoundaries::Minimal)
    };
    let plan = compiler.compile(&cleared).unwrap();
    assert_eq!(
        format!("{plan:?}"),
        format!("{:?}", compile_frame(&cleared).unwrap())
    );
    assert!(!compiler.last_reuse().reused_plan);
    assert_eq!(compiler.last_reuse().reused_subtrees, 50);
    assert_eq!(compiler.last_reuse().visited_nodes, 50);
}

/// 회색 clear 색(plan 재사용을 피하는 다른 입력).
fn clear_gray() -> ClearColor {
    let half = stellar_scene::FiniteF32::new(0.5).unwrap();
    ClearColor {
        r: half,
        g: half,
        b: half,
        a: stellar_scene::FiniteF32::new(1.0).unwrap(),
    }
}

#[test]
fn viewport_change_reuses_subtrees_and_redecides_only_device_values() {
    // Pan·Zoom·크기 변경은 node를 다시 걷지 않고 재사용한 구간 안 draw 후보의 clip·분류만 다시 정합니다(ADR-0156).
    let roots = cards();
    let scene = snapshot(&roots);
    let mut compiler = FrameCompiler::new();
    let views: Vec<Viewport> = (0..4)
        .map(|step| viewport_with(100.0, 50.0, [1.0, 0.0, 0.0, 1.0, step as f32 * 0.5, 0.0]))
        .chain([
            viewport_with(100.0, 50.0, [1.5, 0.0, 0.0, 1.5, 0.25, -3.0]),
            viewport_with(60.0, 70.0, [1.5, 0.0, 0.0, 1.5, 0.25, -3.0]),
        ])
        .collect();
    for (step, viewport) in views.iter().enumerate() {
        let plan = compiler
            .compile(&input(&scene, viewport, EffectBoundaries::Minimal))
            .unwrap();
        assert_eq!(
            format!("{plan:?}"),
            format!(
                "{:?}",
                compile_frame(&input(&scene, viewport, EffectBoundaries::Minimal)).unwrap()
            ),
            "step {step}"
        );
        let reuse = compiler.last_reuse();
        assert!(reuse.view_changed, "step {step}");
        if step == 0 {
            // 첫 frame은 전체 compile이고 구간을 남깁니다.
            assert!(reuse.context_changed);
            assert_eq!(reuse.reused_subtrees, 0);
            assert_eq!(reuse.visited_nodes, 250);
        } else {
            // 최상위 card 50개를 재사용하고, 그 안 draw 후보 200개의 clip·분류만 다시 정합니다.
            assert!(!reuse.context_changed, "step {step}");
            assert_eq!(reuse.reused_subtrees, 50, "step {step}");
            assert_eq!(reuse.visited_nodes, 50, "step {step}");
            assert_eq!(reuse.refreshed_draws, 200, "step {step}");
        }
    }
    // 멈추면 직전 plan을 그대로 씁니다.
    let last = &views[views.len() - 1];
    compiler
        .compile(&input(&scene, last, EffectBoundaries::Minimal))
        .unwrap();
    assert!(compiler.last_reuse().reused_plan);
    // 경계 방식이 바뀌면 재사용 없이 전체 compile합니다.
    compiler
        .compile(&input(&scene, last, EffectBoundaries::Conservative))
        .unwrap();
    assert!(compiler.last_reuse().context_changed);
    assert_eq!(compiler.last_reuse().reused_subtrees, 0);
}

#[test]
fn effect_subtree_boundary_plans_are_reused_by_identity() {
    let viewport = viewport_with(100.0, 50.0, IDENTITY);
    let mut roots = cards();
    // card 0·1을 겹치는 자식을 가진 반투명 group으로 만듭니다(layer 경계), card 2는 접힘.
    roots[0].paint.opacity = 0.5;
    roots[0].children[1] = rect(240, [0.0, 0.0, 4.0, 4.0], opaque(0.0, 1.0, 0.0))
        .with_clip(rect_clip([0.0, 0.0, 9.0, 9.0]));
    roots[1].paint.opacity = 0.5;
    roots[2].paint.opacity = 0.25;
    let scene = snapshot(&roots);
    let mut compiler = FrameCompiler::new();
    compiler
        .compile(&input(&scene, &viewport, EffectBoundaries::Minimal))
        .unwrap();
    // scene이 같으면 직전 plan을 그대로 쓰므로, clear 색만 바꿔 다시 compile합니다.
    let cleared = CompileInput {
        clear: clear_gray(),
        ..input(&scene, &viewport, EffectBoundaries::Minimal)
    };
    let plan = compiler.compile(&cleared).unwrap();
    assert_eq!(
        fingerprint(&plan),
        fingerprint(&compile_frame(&cleared).unwrap())
    );
    assert!(!plan.layers.is_empty());
    let reuse = compiler.last_reuse();
    // 효과 card 3개의 결정은 재사용하고, 효과 없는 card 47개는 draw 구간을 재사용합니다.
    assert_eq!(reuse.reused_boundary_plans, 3);
    assert_eq!(reuse.reused_subtrees, 47);
}

#[test]
fn reset_drops_the_reuse_state() {
    let viewport = viewport_with(100.0, 50.0, IDENTITY);
    let scene = snapshot(&cards());
    let mut compiler = FrameCompiler::new();
    for _ in 0..2 {
        compiler
            .compile(&input(&scene, &viewport, EffectBoundaries::Minimal))
            .unwrap();
    }
    compiler.reset();
    compiler
        .compile(&input(&scene, &viewport, EffectBoundaries::Minimal))
        .unwrap();
    assert!(compiler.last_reuse().context_changed);
    assert_eq!(compiler.last_reuse().reused_subtrees, 0);
}

/// 자식이 있는 node 수(구간이 생길 수 있는 node).
fn parents(roots: &[NodeFx]) -> usize {
    fn walk(node: &NodeFx) -> usize {
        usize::from(!node.children.is_empty()) + node.children.iter().map(walk).sum::<usize>()
    }
    roots.iter().map(walk).sum()
}

/// 무작위 viewport(이동·배율·크기, 소수 pixel 포함).
fn random_viewport(rng: &mut Rng) -> Viewport {
    let scale = [1.0, 1.5, 2.0, 0.75][rng.below(4) as usize];
    let tx = rng.below(9) as f32 * 0.375 - 1.0;
    let ty = rng.below(9) as f32 * 0.25 - 1.0;
    let side = [12.0, 16.0, 20.5][rng.below(3) as usize];
    viewport_with(side, 16.0, [scale, 0.0, 0.0, scale, tx, ty])
}

#[test]
fn incremental_plans_match_full_compile_across_viewport_and_visibility_changes() {
    // Pan·Zoom·크기 변경, 가시 후보 목록 변경, node 편집이 섞여도 증분 결과는 전체 compile과 모든 값이 같습니다
    // (ADR-0156). 비교는 plan 전체(draw·pass·layer·효과·진단)의 Debug 출력입니다.
    let mut rng = Rng(0x1ce5_7a11_0156_0001);
    let mut refreshed = 0u64;
    let mut reused_on_view_change = 0u64;
    for round in 0..160 {
        let boundaries = if round % 2 == 0 {
            EffectBoundaries::Minimal
        } else {
            EffectBoundaries::Conservative
        };
        let mut current = random_scene(&mut rng);
        with_inherited_clips(&mut current, &mut rng);
        let mut scene = snapshot(&current);
        let mut viewport = random_viewport(&mut rng);
        let mut listed = false;
        let mut compiler = FrameCompiler::new();
        for step in 0..10 {
            match rng.below(4) {
                0 if step > 0 => {
                    let all = paths(&current);
                    let path = all[rng.below(all.len() as u64) as usize].clone();
                    let mut edited_roots = current.clone();
                    let target = node_at(&mut edited_roots, &path);
                    if rng.below(2) == 0 {
                        edit_clip(target, &mut rng);
                    } else {
                        edit(target, &mut rng);
                    }
                    let edited = snapshot(&edited_roots);
                    scene = replaced(&scene, &edited, &path);
                    current = edited_roots;
                }
                1 => viewport = random_viewport(&mut rng),
                2 => listed = !listed,
                _ => {}
            }
            let visible = listed.then(|| {
                let index = SceneSpatialIndex::build(&scene);
                visible_candidates(&index, &viewport)
            });
            let mut compile = input(&scene, &viewport, boundaries);
            compile.visible = visible.as_ref();
            let plan = compiler.compile(&compile).unwrap();
            assert_eq!(
                format!("{plan:?}"),
                format!("{:?}", compile_frame(&compile).unwrap()),
                "round {round} step {step}"
            );
            let reuse = compiler.last_reuse();
            refreshed += reuse.refreshed_draws;
            if reuse.view_changed {
                reused_on_view_change += reuse.reused_subtrees;
            }
            // 남는 구간은 지금 scene의 자식 있는 node 수를 넘지 않습니다(이전 frame 구간이 쌓이지 않음).
            assert!(
                compiler.live_pieces() <= parents(&current),
                "round {round} step {step}: {} > {}",
                compiler.live_pieces(),
                parents(&current)
            );
        }
    }
    // viewport·가시 후보가 바뀐 frame도 구간을 재사용하고 그 안 draw 후보를 다시 정합니다.
    assert!(reused_on_view_change > 100, "{reused_on_view_change}");
    assert!(refreshed > 500, "{refreshed}");
}

#[test]
fn plan_is_reused_only_when_scene_and_every_input_match() {
    let viewport = viewport_with(100.0, 50.0, IDENTITY);
    let roots = cards();
    let scene = snapshot(&roots);
    let mut compiler = FrameCompiler::new();
    let first = compiler
        .compile(&input(&scene, &viewport, EffectBoundaries::Minimal))
        .unwrap();
    assert!(!compiler.last_reuse().reused_plan);

    // 같은 최상위 node(같은 `Arc`)를 가진 다른 snapshot 값도 같은 scene입니다.
    let same = scene.clone();
    let again = compiler
        .compile(&input(&same, &viewport, EffectBoundaries::Minimal))
        .unwrap();
    assert!(Arc::ptr_eq(&first, &again));
    assert_eq!(
        compiler.last_reuse(),
        CompileReuse {
            reused_plan: true,
            ..CompileReuse::default()
        }
    );

    // surface format이 다르면 graph가 달라 다시 compile합니다.
    let srgb = CompileInput {
        surface_format: TextureFormat::Rgba16Float,
        ..input(&scene, &viewport, EffectBoundaries::Minimal)
    };
    let plan = compiler.compile(&srgb).unwrap();
    assert!(!Arc::ptr_eq(&first, &plan));
    assert!(!compiler.last_reuse().reused_plan);
    assert_eq!(
        format!("{plan:?}"),
        format!("{:?}", compile_frame(&srgb).unwrap())
    );

    // 같은 모양이라도 다른 `Arc`(다시 만든 scene)면 다시 compile합니다.
    let rebuilt = snapshot(&roots);
    let plan = compiler
        .compile(&input(&rebuilt, &viewport, EffectBoundaries::Minimal))
        .unwrap();
    assert!(!compiler.last_reuse().reused_plan);
    assert_eq!(
        format!("{plan:?}"),
        format!(
            "{:?}",
            compile_frame(&input(&rebuilt, &viewport, EffectBoundaries::Minimal)).unwrap()
        )
    );

    // 가시 후보 목록이 생기면 다시 compile합니다.
    let index = SceneSpatialIndex::build(&rebuilt);
    let visible = visible_candidates(&index, &viewport);
    let mut listed = input(&rebuilt, &viewport, EffectBoundaries::Minimal);
    listed.visible = Some(&visible);
    compiler.compile(&listed).unwrap();
    assert!(!compiler.last_reuse().reused_plan);
    assert!(compiler.last_reuse().view_changed);
}

/// 깊이 `depth`의 group 사슬. 단계마다 사각형 하나와 다음 group을 담습니다.
fn chain(depth: u8) -> Vec<NodeFx> {
    let mut inner = rect(200, [0.0, 0.0, 2.0, 2.0], opaque(0.1, 0.2, 0.3));
    for level in (0..depth).rev() {
        let x = f32::from(level);
        inner = group(
            level * 2 + 1,
            [0.0, 0.0, 40.0, 40.0],
            vec![
                rect(level * 2 + 2, [x, x, 2.0, 2.0], opaque(0.5, 0.5, 0.5)),
                inner,
            ],
        );
    }
    vec![inner]
}

#[test]
fn pieces_hold_each_draw_candidate_once_across_nested_subtrees() {
    // 바깥 subtree 구간은 안쪽 구간을 가리킬 뿐 draw를 복사하지 않습니다. 그래서 남긴 draw 후보 수는 subtree 깊이와
    // 무관하게 draw 후보 수와 같고, 바뀐 경로를 매 frame 새로 남겨도 늘지 않습니다(ADR-0156).
    let viewport = viewport_with(40.0, 40.0, IDENTITY);
    let depth = 24u8;
    let mut roots = chain(depth);
    let mut scene = snapshot(&roots);
    let mut compiler = FrameCompiler::new();
    compiler
        .compile(&input(&scene, &viewport, EffectBoundaries::Minimal))
        .unwrap();
    // 사각형 depth + 1개가 draw 후보입니다.
    let candidates = usize::from(depth) + 1;
    assert_eq!(compiler.stored_slots(), candidates);
    assert_eq!(compiler.live_pieces(), usize::from(depth));

    // 가장 안쪽 사각형 색을 frame마다 바꿉니다(drag처럼 root까지 경로가 매 frame 새 `Arc`).
    let mut path = vec![0usize];
    path.extend(std::iter::repeat_n(1usize, usize::from(depth) - 1));
    path.push(1);
    for frame in 0..20u8 {
        let mut edited = roots.clone();
        let leaf = node_at(&mut edited, &path);
        leaf.paint.fills = vec![[f32::from(frame) / 20.0, 0.0, 0.0, 1.0]];
        scene = replaced(&scene, &snapshot(&edited), &path);
        roots = edited;
        let plan = compiler
            .compile(&input(&scene, &viewport, EffectBoundaries::Minimal))
            .unwrap();
        assert_eq!(
            fingerprint(&plan),
            full(&scene, &viewport, EffectBoundaries::Minimal)
        );
        assert_eq!(compiler.stored_slots(), candidates, "frame {frame}");
        assert_eq!(compiler.live_pieces(), usize::from(depth), "frame {frame}");
    }
}

#[test]
fn frame_compiler_moves_between_threads() {
    // 앱 render thread가 compiler를 들고 갈 수 있어야 합니다.
    fn send<T: Send>() {}
    send::<FrameCompiler>();
    send::<Arc<FramePlan>>();
}

#[test]
fn inner_subtrees_stay_reusable_after_a_frame_that_reused_their_parent() {
    // 바깥 구간을 통째로 재사용한 frame(여기서는 Pan) 뒤에도 안쪽 구간이 남아, 바깥 node가 바뀐 첫 frame이 안쪽
    // subtree를 재사용합니다(ADR-0156 결정 3).
    let roots = vec![group(251, [0.0, 0.0, 100.0, 50.0], cards())];
    let scene = snapshot(&roots);
    let mut compiler = FrameCompiler::new();
    let still = viewport_with(100.0, 50.0, IDENTITY);
    let panned = viewport_with(100.0, 50.0, [1.0, 0.0, 0.0, 1.0, 0.5, 0.25]);
    compiler
        .compile(&input(&scene, &still, EffectBoundaries::Minimal))
        .unwrap();
    compiler
        .compile(&input(&scene, &panned, EffectBoundaries::Minimal))
        .unwrap();
    // Pan frame은 root 구간 하나만 재사용합니다.
    assert_eq!(compiler.last_reuse().visited_nodes, 1);
    assert_eq!(compiler.last_reuse().reused_subtrees, 1);

    // card 7의 둘째 사각형 색만 바꿉니다(root·card 7 경로가 새 `Arc`).
    let mut edited_roots = roots.clone();
    edited_roots[0].children[7].children[1].paint.fills = vec![opaque(0.9, 0.0, 0.0)];
    let after = replaced(&scene, &snapshot(&edited_roots), &[0, 7, 1]);
    let plan = compiler
        .compile(&input(&after, &panned, EffectBoundaries::Minimal))
        .unwrap();
    assert_eq!(
        fingerprint(&plan),
        full(&after, &panned, EffectBoundaries::Minimal)
    );
    let reuse = compiler.last_reuse();
    // root, card 7과 그 자식 4개만 다시 처리하고 나머지 card 49개는 재사용합니다.
    assert_eq!(reuse.reused_subtrees, 49);
    assert_eq!(reuse.visited_nodes, 1 + 49 + 1 + 4);
}

#[test]
fn pieces_outside_the_visible_list_skip_their_draw_candidates() {
    // 가시 후보 목록이 구간 subtree의 z 범위 안 node를 하나도 담지 않으면 그 구간은 draw 후보를 하나씩 다시 정하지
    // 않습니다. 결과는 전체 compile과 같고, 건너뛴 구간은 화면에 다시 들어오면 다시 정합니다.
    let roots = vec![group(251, [0.0, 0.0, 100.0, 50.0], cards())];
    let mut scene = snapshot(&roots);
    let mut compiler = FrameCompiler::new();
    // world x 범위 [dx, dx + 30]을 보는 viewport(card 열은 x = 0, 10, …, 90이고 폭 9).
    let at = |dx: f32| viewport_with(30.0, 50.0, [1.0, 0.0, 0.0, 1.0, -dx, 0.0]);
    let mut check = |scene: &SceneSnapshot, viewport: &Viewport, step: &str| {
        let index = SceneSpatialIndex::build(scene);
        let visible = visible_candidates(&index, viewport);
        let mut compile = input(scene, viewport, EffectBoundaries::Minimal);
        compile.visible = Some(&visible);
        let plan = compiler.compile(&compile).unwrap();
        assert_eq!(
            format!("{plan:?}"),
            format!("{:?}", compile_frame(&compile).unwrap()),
            "{step}"
        );
        compiler.last_reuse()
    };
    let first = check(&scene, &at(0.0), "first");
    assert!(first.context_changed);
    // 열 0~3(card 20개)만 보입니다. 나머지 card 30개 구간은 건너뛰고 보이는 card의 사각형 80개만 다시 정합니다.
    let left = check(&scene, &at(5.0), "left");
    assert!(left.view_changed);
    assert_eq!(left.reused_subtrees, 1);
    assert_eq!(left.refreshed_draws, 80);
    // 열 4~7: 앞 frame에서 건너뛴 card를 다시 정합니다.
    let right = check(&scene, &at(45.0), "right");
    assert_eq!(right.refreshed_draws, 80);
    // 같은 viewport에서 보이는 card 5의 사각형 하나만 바꿉니다. 건너뛴 card도 이번 세대 값(그리는 것 0)으로 재사용합니다.
    let mut edited_roots = roots.clone();
    edited_roots[0].children[5].children[1].paint.fills = vec![opaque(0.9, 0.0, 0.0)];
    scene = replaced(&scene, &snapshot(&edited_roots), &[0, 5, 1]);
    let edited = check(&scene, &at(45.0), "edited");
    assert!(!edited.view_changed);
    assert_eq!(edited.reused_subtrees, 49);
    assert_eq!(edited.refreshed_draws, 0);
    // 왼쪽으로 돌아가면 그 사이 건너뛴 card를 다시 정합니다.
    let back = check(&scene, &at(5.0), "back");
    assert_eq!(back.refreshed_draws, 80);
}
