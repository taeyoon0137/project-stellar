use std::collections::BTreeMap;

use stellar_semantic_merge::line_merge::{merge_lines, LineMerge};

use super::*;

/// rectangle node 하나(원본 꼴, 같은 줄이 항목마다 반복됨).
#[derive(Debug, Clone, PartialEq, Eq)]
struct Node {
    id: u32,
    name: &'static str,
    visible: bool,
    width: u32,
}

fn render(nodes: &[Node]) -> Vec<u8> {
    let mut nodes = nodes.to_vec();
    nodes.sort_by_key(|node| node.id);
    let mut out = String::from("format: stellar-view\nnodes:\n");
    for node in &nodes {
        out.push_str(&format!(
            "  -\n    id: \"{:04}\"\n    parent: \"0001\"\n    visible: \"{}\"\n    locked: \"false\"\n    \
             display_name: {}\n    kind: rectangle\n    payload:\n      width: \"{}px\"\n      height: \"10px\"\n      \
             border-top-left-radius: \"0px\"\n      border-top-right-radius: \"0px\"\n    modifiers: []\n",
            node.id, node.visible, node.name, node.width
        ));
    }
    out.into_bytes()
}

fn node(id: u32, name: &'static str, width: u32) -> Node {
    Node {
        id,
        name,
        visible: true,
        width,
    }
}

/// 검토가 찾은 경우: theirs가 첫 node를 지우고 새 node를 더했고, ours가 지운 node의 너비를 바꿨습니다. 줄 병합(옛
/// Myers 구현)은 ours의 너비 변경을 이웃 node에 붙인 결과를 충돌 없이 냈습니다. 그 결과는 받지 않습니다.
#[test]
fn a_change_moved_to_a_neighbor_node_is_refused() {
    let base = render(&[node(0, "r1", 10), node(1, "Renamed", 10), node(2, "r0", 10)]);
    let ours = render(&[node(0, "r1", 14), node(1, "Renamed", 10), node(2, "r0", 10)]);
    let theirs = render(&[
        node(1, "Renamed", 10),
        node(2, "r0", 10),
        node(9, "Renamed", 10),
    ]);
    let moved = render(&[
        node(1, "Renamed", 14),
        node(2, "r0", 10),
        node(9, "Renamed", 10),
    ]);
    assert!(!keeps_changes_in_place(&base, &ours, &theirs, &moved));
    // 지운 node를 결과에 남겨도(삭제 대 수정) 맞지 않습니다.
    let kept = render(&[
        node(0, "r1", 14),
        node(1, "Renamed", 10),
        node(2, "r0", 10),
        node(9, "Renamed", 10),
    ]);
    assert!(!keeps_changes_in_place(&base, &ours, &theirs, &kept));
}

#[test]
fn changes_to_different_nodes_and_fields_are_kept() {
    let base = render(&[node(0, "a", 10), node(1, "b", 10), node(2, "c", 10)]);
    // ours: node 0 이름, theirs: node 0 너비와 node 2 삭제, node 5 추가.
    let ours = render(&[node(0, "A", 10), node(1, "b", 10), node(2, "c", 10)]);
    let theirs = render(&[node(0, "a", 12), node(1, "b", 10), node(5, "e", 10)]);
    let merged = render(&[node(0, "A", 12), node(1, "b", 10), node(5, "e", 10)]);
    assert!(keeps_changes_in_place(&base, &ours, &theirs, &merged));
    // 한쪽 변경을 빠뜨리거나 다른 값을 넣으면 맞지 않습니다.
    let missing = render(&[node(0, "A", 10), node(1, "b", 10), node(5, "e", 10)]);
    assert!(!keeps_changes_in_place(&base, &ours, &theirs, &missing));
    // 한쪽만 바뀐 파일은 그 bytes여야 합니다.
    assert!(keeps_changes_in_place(&base, &base, &theirs, &theirs));
    assert!(!keeps_changes_in_place(&base, &base, &theirs, &ours));
}

#[test]
fn the_same_field_changed_differently_is_refused() {
    let base = render(&[node(0, "a", 10)]);
    let ours = render(&[node(0, "a", 12)]);
    let theirs = render(&[node(0, "a", 14)]);
    assert!(!keeps_changes_in_place(&base, &ours, &theirs, &ours));
    assert!(!keeps_changes_in_place(&base, &ours, &theirs, &theirs));
}

#[test]
fn list_order_and_items_without_identity() {
    let text = |body: &str| body.as_bytes().to_vec();
    // scalar 목록: 두 쪽이 서로 다른 자리에 더한 항목은 둘 다, 각 쪽 순서대로.
    let base = text("views:\n  - a\n  - c\n  - e\n");
    let ours = text("views:\n  - a\n  - b\n  - c\n  - e\n");
    let theirs = text("views:\n  - a\n  - c\n  - d\n  - e\n");
    assert!(keeps_changes_in_place(
        &base,
        &ours,
        &theirs,
        &text("views:\n  - a\n  - b\n  - c\n  - d\n  - e\n")
    ));
    assert!(!keeps_changes_in_place(
        &base,
        &ours,
        &theirs,
        &text("views:\n  - a\n  - c\n  - b\n  - d\n  - e\n")
    ));
    // 정체성 없는 매핑 항목 목록을 두 쪽이 모두 바꾸면 맞지 않습니다.
    let base = text("faces:\n  -\n    family: A\n  -\n    family: B\n");
    let ours = text("faces:\n  -\n    family: X\n  -\n    family: B\n");
    let theirs = text("faces:\n  -\n    family: A\n  -\n    family: Y\n");
    let merged = text("faces:\n  -\n    family: X\n  -\n    family: Y\n");
    assert!(!keeps_changes_in_place(&base, &ours, &theirs, &merged));
    // `$ref` 항목과 node 항목이 섞인 목록도 항목별로 봅니다.
    let base = text("nodes:\n  -\n    id: \"1\"\n    w: a\n  -\n    \"$ref\": g.stellar.yaml\n");
    let ours = text("nodes:\n  -\n    id: \"1\"\n    w: b\n  -\n    \"$ref\": g.stellar.yaml\n");
    let theirs = text("nodes:\n  -\n    id: \"1\"\n    w: a\n  -\n    \"$ref\": h.stellar.yaml\n");
    let merged = text("nodes:\n  -\n    id: \"1\"\n    w: b\n  -\n    \"$ref\": h.stellar.yaml\n");
    assert!(keeps_changes_in_place(&base, &ours, &theirs, &merged));
    // 읽을 수 없는 결과는 받지 않습니다.
    assert!(!keeps_changes_in_place(
        &base,
        &ours,
        &theirs,
        b"nodes: [\n"
    ));
}

/// 작은 결정론 난수(xorshift).
struct Rng(u64);

impl Rng {
    fn next(&mut self) -> u64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        self.0
    }

    fn below(&mut self, n: u64) -> u64 {
        self.next() % n
    }
}

const NAMES: [&str; 4] = ["r0", "r1", "r2", "Renamed"];

/// base에서 node 추가·삭제·표시 전환·이름·너비 변경을 1~2번 합니다.
fn edit(rng: &mut Rng, base: &[Node], new_id: u32) -> Vec<Node> {
    let mut nodes: BTreeMap<u32, Node> = base.iter().map(|n| (n.id, n.clone())).collect();
    for _ in 0..1 + rng.below(2) {
        let ids: Vec<u32> = nodes.keys().copied().collect();
        let pick = |rng: &mut Rng| ids[rng.below(ids.len() as u64) as usize];
        match rng.below(5) {
            0 => {
                let name = NAMES[rng.below(4) as usize];
                nodes.insert(new_id, node(new_id, name, 10));
            }
            _ if ids.is_empty() => {}
            1 => {
                let id = pick(rng);
                nodes.remove(&id);
            }
            2 => {
                let id = pick(rng);
                let n = nodes.get_mut(&id).unwrap();
                n.visible = !n.visible;
            }
            3 => {
                let id = pick(rng);
                nodes.get_mut(&id).unwrap().name = NAMES[rng.below(4) as usize];
            }
            _ => {
                let id = pick(rng);
                nodes.get_mut(&id).unwrap().width = 10 + 2 * rng.below(3) as u32;
            }
        }
    }
    nodes.into_values().collect()
}

/// 의미 정답: node id별, 필드별 3-way. 두 쪽이 다르게 바꾼 필드나 삭제 대 수정이 있으면 `None`.
fn expected(base: &[Node], ours: &[Node], theirs: &[Node]) -> Option<Vec<Node>> {
    let by_id = |nodes: &[Node]| -> BTreeMap<u32, Node> {
        nodes.iter().map(|n| (n.id, n.clone())).collect()
    };
    let (b, o, t) = (by_id(base), by_id(ours), by_id(theirs));
    let ids: std::collections::BTreeSet<u32> =
        b.keys().chain(o.keys()).chain(t.keys()).copied().collect();
    let mut out = Vec::new();
    for id in ids {
        let (bn, on, tn) = (b.get(&id), o.get(&id), t.get(&id));
        let merged = if on == tn || bn == tn {
            on.cloned()
        } else if bn == on {
            tn.cloned()
        } else {
            let (Some(bn), Some(on), Some(tn)) = (bn, on, tn) else {
                return None;
            };
            fn field<T: PartialEq + Clone>(b: &T, o: &T, t: &T) -> Option<T> {
                if o == t || b == t {
                    Some(o.clone())
                } else if b == o {
                    Some(t.clone())
                } else {
                    None
                }
            }
            Some(Node {
                id,
                name: field(&bn.name, &on.name, &tn.name)?,
                visible: field(&bn.visible, &on.visible, &tn.visible)?,
                width: field(&bn.width, &on.width, &tn.width)?,
            })
        };
        out.extend(merged);
    }
    Some(out)
}

/// 원본 꼴 node 목록의 임의 3-way 입력에서, 줄 병합이 충돌 없이 끝나고 이 확인을 통과한 결과는 늘 의미 정답과
/// 같습니다. 확인 없이는 histogram 줄 병합도 의미상 틀린 결과를 냅니다(일반 Git과 같음).
#[test]
fn accepted_line_merges_always_match_the_field_level_merge() {
    let mut rng = Rng(0x9e37_79b9_7f4a_7c15);
    let (mut accepted, mut wrong_without_check) = (0, 0);
    for round in 0..1500u32 {
        let count = 1 + rng.below(5) as u32;
        let base: Vec<Node> = (0..count)
            .map(|id| node(id, NAMES[rng.below(4) as usize], 10))
            .collect();
        let ours = edit(&mut rng, &base, 100 + 2 * round);
        let theirs = edit(&mut rng, &base, 101 + 2 * round);
        let (b, o, t) = (render(&base), render(&ours), render(&theirs));
        let LineMerge::Clean(merged) = merge_lines(&b, &o, &t) else {
            continue;
        };
        let want = expected(&base, &ours, &theirs).map(|nodes| render(&nodes));
        if keeps_changes_in_place(&b, &o, &t, &merged) {
            accepted += 1;
            assert_eq!(
                Some(&merged),
                want.as_ref(),
                "round {round}\nbase {base:?}\nours {ours:?}\ntheirs {theirs:?}"
            );
        } else if want.as_ref() != Some(&merged) {
            wrong_without_check += 1;
        }
    }
    assert!(accepted > 500, "{accepted}");
    assert!(wrong_without_check > 0, "확인이 거르는 경우가 있어야 함");
}
