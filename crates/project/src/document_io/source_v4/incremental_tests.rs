//! 증분 인코딩 시험(ADR-0150 결정 1): 무작위 편집을 이어 가며 증분 결과가 전체 인코딩과 byte 단위로 같은지, 그리고
//! 바뀌지 않은 파일은 렌더링하지 않는지 봅니다.
#![cfg(test)]

use std::collections::BTreeMap;

use stellar_core_types::ids::StableId;
use stellar_core_types::order_key::OrderKey;
use stellar_document::definitions::{DocumentDefinition, PageDefinition, ViewDefinition};
use stellar_document::fragment::FragmentPayload;
use stellar_document::frame::FramePayload;
use stellar_document::model::DocumentModel;
use stellar_document::records::{DocumentRecords, NodePayload, NodeRecord};
use stellar_document::test_support::random_document::random_valid_document;

use super::incremental::{
    encode_files, EncodeBase, FileOutput, LayoutRecord, ProjectInput, ViewSplits, ENCODER_REVISION,
};

/// 결정론적 난수(SplitMix64).
struct Rng(u64);

impl Rng {
    fn next(&mut self) -> u64 {
        self.0 = self.0.wrapping_add(0x9E37_79B9_7F4A_7C15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        z ^ (z >> 31)
    }

    fn below(&mut self, n: usize) -> usize {
        (self.next() % n as u64) as usize
    }
}

fn sid(n: u64) -> StableId {
    StableId::new_v7(4_200_000_000 + n, 0x0123, n)
}

/// View 둘: 첫 View는 root 아래 `groups`개 Frame(각 `per`개 Frame), 둘째 View는 작은 tree. `per`가 300이면 그룹 Frame마다
/// 하위 tree가 64 KiB를 넘어 자기 하위 파일이 됩니다(ADR-0147 결정 1).
fn split_document(groups: u64, per: u64) -> DocumentModel {
    let frame = |id: u64, parent: Option<u64>, index: usize, count: usize| NodeRecord {
        id: sid(id),
        parent: parent.map(sid),
        order_key: OrderKey::evenly_spaced(count)[index].clone(),
        visible: true,
        locked: false,
        display_name: format!("node {id}"),
        payload: NodePayload::Frame(FramePayload::default()),
    };
    let mut definition = DocumentDefinition::new(sid(1), "분할 문서".into());
    let mut page = PageDefinition::new(sid(2), "페이지".into());
    page.add_view(ViewDefinition::new(sid(3), "큰 화면".into(), sid(10)))
        .unwrap();
    page.add_view(ViewDefinition::new(sid(4), "작은 화면".into(), sid(20)))
        .unwrap();
    definition.add_page(page).unwrap();
    let mut model = DocumentModel::new(definition);
    model.insert_node(frame(10, None, 0, 2)).unwrap();
    model.insert_node(frame(20, None, 1, 2)).unwrap();
    for g in 0..groups {
        let group = 1_000 + g;
        model
            .insert_node(frame(group, Some(10), g as usize, groups as usize))
            .unwrap();
        for c in 0..per {
            model
                .insert_node(frame(
                    100_000 + g * 1_000 + c,
                    Some(group),
                    c as usize,
                    per as usize,
                ))
                .unwrap();
        }
    }
    for c in 0..5 {
        model
            .insert_node(frame(21 + c, Some(20), c as usize, 5))
            .unwrap();
    }
    model
}

fn encode(
    model: &DocumentModel,
    base: Option<(&DocumentRecords, &LayoutRecord)>,
) -> (BTreeMap<String, FileOutput>, LayoutRecord) {
    let records = model.to_records().unwrap();
    let context = model.context().live(model);
    let images = BTreeMap::new();
    let encoded = encode_files(
        &ProjectInput {
            records: &records,
            context: &context,
            library: None,
            images: &images,
        },
        base.map(|(records, layout)| EncodeBase { records, layout })
            .as_ref(),
    )
    .unwrap();
    (encoded.files, encoded.layout)
}

/// 무작위 편집 하나: 이름 바꾸기, 잎 지우기, Frame 더하기, 잎 옮기기, View 이름 바꾸기 가운데 하나. 결과가 유효한
/// 문서가 아니면 편집하지 않습니다.
fn edit(model: &DocumentModel, rng: &mut Rng, step: u64) -> DocumentModel {
    let mut records = model.to_records().unwrap();
    let ids: Vec<StableId> = records.nodes.iter().map(|n| n.id).collect();
    if ids.is_empty() || records.definition.pages.is_empty() {
        return DocumentModel::from_records(records).unwrap().0;
    }
    let pick = ids[rng.below(ids.len())];
    let leaves: Vec<StableId> = ids
        .iter()
        .copied()
        .filter(|id| !records.nodes.iter().any(|n| n.parent == Some(*id)))
        .filter(|id| {
            records
                .nodes
                .iter()
                .any(|n| n.id == *id && n.parent.is_some())
        })
        .collect();
    let frames: Vec<StableId> = records
        .nodes
        .iter()
        .filter(|n| matches!(n.payload, NodePayload::Frame(_)))
        .map(|n| n.id)
        .collect();
    let last_key = |records: &DocumentRecords, parent: StableId| {
        records
            .nodes
            .iter()
            .filter(|n| n.parent == Some(parent))
            .map(|n| n.order_key.clone())
            .max()
    };
    match rng.below(5) {
        0 => {
            let node = records.nodes.iter_mut().find(|n| n.id == pick).unwrap();
            node.display_name = format!("편집 {step}");
        }
        1 if !leaves.is_empty() => {
            let leaf = leaves[rng.below(leaves.len())];
            records.nodes.retain(|n| n.id != leaf);
            records.modifier_stacks.retain(|s| s.node != leaf);
            records.layout_records.retain(|r| r.node != leaf);
            records.node_guides.retain(|g| g.owner() != leaf);
        }
        2 if !frames.is_empty() => {
            let parent = frames[rng.below(frames.len())];
            let key = OrderKey::between(last_key(&records, parent).as_ref(), None);
            records.nodes.push(NodeRecord {
                id: sid(50_000_000 + step),
                parent: Some(parent),
                order_key: key,
                visible: true,
                locked: false,
                display_name: format!("추가 {step}"),
                payload: NodePayload::Frame(FramePayload::default()),
            });
        }
        3 if !leaves.is_empty() && !frames.is_empty() => {
            let leaf = leaves[rng.below(leaves.len())];
            let parent = frames[rng.below(frames.len())];
            if parent != leaf {
                let key = OrderKey::between(last_key(&records, parent).as_ref(), None);
                let node = records.nodes.iter_mut().find(|n| n.id == leaf).unwrap();
                node.parent = Some(parent);
                node.order_key = key;
            }
        }
        _ => {
            let pages = records.definition.pages.len();
            let page = &mut records.definition.pages[rng.below(pages)];
            if !page.views.is_empty() {
                let index = rng.below(page.views.len());
                page.views[index].rename(format!("화면 {step}"));
            }
        }
    }
    let context = model.context().live(model);
    match DocumentModel::from_records(records) {
        Ok((mut next, _)) => {
            next.replace_context(context);
            next
        }
        Err(_) => {
            DocumentModel::from_records(model.to_records().unwrap())
                .unwrap()
                .0
        }
    }
}

/// 증분 결과의 그대로인 파일을 직전 전체 결과 bytes로 채웁니다.
fn resolve(
    incremental: &BTreeMap<String, FileOutput>,
    previous: &BTreeMap<String, String>,
) -> BTreeMap<String, String> {
    incremental
        .iter()
        .map(|(path, output)| {
            let text = match output {
                FileOutput::Rendered(text) => text.clone(),
                FileOutput::Unchanged => previous
                    .get(path)
                    .unwrap_or_else(|| panic!("그대로인 파일이 직전 결과에 없습니다: {path}"))
                    .clone(),
            };
            (path.clone(), text)
        })
        .collect()
}

fn rendered(files: &BTreeMap<String, FileOutput>) -> BTreeMap<String, String> {
    resolve(files, &BTreeMap::new())
}

/// 편집을 이어 가며 매 단계 증분 인코딩(직전 기준)과 전체 인코딩이 같은 파일 집합·bytes·기록인지 확인합니다.
fn assert_incremental_matches_full(mut model: DocumentModel, seed: u64, steps: u64) -> usize {
    let mut rng = Rng(seed);
    let (full, mut layout) = encode(&model, None);
    let mut previous = rendered(&full);
    let mut records = model.to_records().unwrap();
    let mut skipped = 0;
    for step in 0..steps {
        model = edit(&model, &mut rng, step);
        let (incremental, incremental_layout) = encode(&model, Some((&records, &layout)));
        let (full, full_layout) = encode(&model, None);
        let full = rendered(&full);
        assert_eq!(
            resolve(&incremental, &previous),
            full,
            "seed {seed} step {step}: 증분 결과가 전체 인코딩과 다릅니다"
        );
        assert_eq!(
            incremental_layout, full_layout,
            "seed {seed} step {step}: 기록"
        );
        skipped += incremental
            .values()
            .filter(|o| matches!(o, FileOutput::Unchanged))
            .count();
        previous = full;
        layout = full_layout;
        records = model.to_records().unwrap();
    }
    skipped
}

#[test]
fn incremental_encoding_equals_full_encoding_after_random_edits() {
    for seed in 0..12 {
        assert_incremental_matches_full(random_valid_document(seed), seed, 6);
    }
}

#[test]
fn incremental_encoding_of_split_views_equals_full_and_skips_untouched_files() {
    let model = split_document(24, 300);
    let (full, _) = encode(&model, None);
    let frame_files = full
        .keys()
        .filter(|path| path.starts_with("pages/") && path.matches('/').count() == 3)
        .count();
    assert!(
        frame_files > 2,
        "큰 View가 하위 파일로 나뉘어야 합니다: {frame_files}"
    );
    let skipped = assert_incremental_matches_full(model, 7, 10);
    assert!(skipped > 0, "그대로인 파일은 렌더링하지 않아야 합니다");
}

/// View 둘: 첫 View는 root 10 아래 잎 11·12, 둘째 View는 root 20 아래 Frame 30과 그 자식 Fragment `children`개
/// (31부터).
fn two_views_with_wide_frame(children: u64) -> DocumentModel {
    let frame = |id: u64, parent: Option<u64>, index: usize, count: usize| NodeRecord {
        id: sid(id),
        parent: parent.map(sid),
        order_key: OrderKey::evenly_spaced(count)[index].clone(),
        visible: true,
        locked: false,
        display_name: format!("node {id}"),
        payload: NodePayload::Frame(FramePayload::default()),
    };
    let mut definition = DocumentDefinition::new(sid(1), "두 화면".into());
    let mut page = PageDefinition::new(sid(2), "페이지".into());
    page.add_view(ViewDefinition::new(sid(3), "첫 화면".into(), sid(10)))
        .unwrap();
    page.add_view(ViewDefinition::new(sid(4), "둘째 화면".into(), sid(20)))
        .unwrap();
    definition.add_page(page).unwrap();
    let mut records = DocumentRecords::new(definition);
    records.nodes.push(frame(10, None, 0, 2));
    records.nodes.push(frame(20, None, 1, 2));
    records.nodes.push(frame(11, Some(10), 0, 2));
    records.nodes.push(frame(12, Some(10), 1, 2));
    records.nodes.push(frame(30, Some(20), 0, 1));
    let keys = OrderKey::evenly_spaced(children as usize);
    for c in 0..children {
        let mut node = frame(31 + c, Some(30), 0, 1);
        node.order_key = keys[c as usize].clone();
        node.payload = NodePayload::Fragment(FragmentPayload);
        records.nodes.push(node);
    }
    DocumentModel::from_records(records).unwrap().0
}

fn try_encode(
    model: &DocumentModel,
    base: Option<(&DocumentRecords, &LayoutRecord)>,
) -> Result<BTreeMap<String, FileOutput>, super::super::text_source::TextSourceError> {
    let records = model.to_records().unwrap();
    let context = model.context().live(model);
    let images = BTreeMap::new();
    encode_files(
        &ProjectInput {
            records: &records,
            context: &context,
            library: None,
            images: &images,
        },
        base.map(|(records, layout)| EncodeBase { records, layout })
            .as_ref(),
    )
    .map(|encoded| encoded.files)
}

/// 전체 인코딩이 성공했으면 그 파일 집합을 reader가 다시 읽어 같은 문서가 됩니다.
fn assert_reads_back(model: &DocumentModel, files: &BTreeMap<String, String>) {
    let decoded = super::project::decode(files).expect("쓴 원본은 다시 읽혀야 합니다");
    let mut expected = model.to_records().unwrap();
    expected.sort_canonical();
    let mut actual = decoded.document.to_records().unwrap();
    actual.sort_canonical();
    assert_eq!(actual, expected);
}

/// 같은 문서를 기준(직전 레코드와 기록) 있이 인코딩하든 없이 인코딩하든 판정과 결과가 같은지 확인합니다. 둘 다
/// 성공이면 증분 결과의 그대로인 파일을 `previous`(기준 인코딩의 파일)로 채운 것이 전체 결과와 같고 reader가 다시
/// 읽습니다. 둘 다 거부면 이유 문장도 같습니다.
fn assert_same_verdict(
    next: &DocumentModel,
    records: &DocumentRecords,
    layout: &LayoutRecord,
    previous: &BTreeMap<String, String>,
) {
    let full = try_encode(next, None);
    let incremental = try_encode(next, Some((records, layout)));
    match (full, incremental) {
        (Ok(full), Ok(incremental)) => {
            let full = rendered(&full);
            assert_reads_back(next, &full);
            assert_eq!(resolve(&incremental, previous), full);
        }
        (Err(full), Err(incremental)) => assert_eq!(incremental.to_string(), full.to_string()),
        (full, incremental) => panic!(
            "증분과 전체의 판정이 다릅니다: 전체 {:?}, 증분 {:?}",
            full.err(),
            incremental.err()
        ),
    }
}

/// 한 View에 하위 tree가 큰 Frame(자식 수천 개)이 있어도 다른 View의 파일은 그 View 폴더에 생기지 않고(ADR-0147 결정 1),
/// 어느 View를 고치든 증분 인코딩이 전체 인코딩과 같은 판정·bytes입니다. 옛 분할 규칙에서는 첫 View의 계획이 다른 View의
/// 넓은 Frame을 골라 저장 전체가 거부되었습니다(S00).
#[test]
fn a_wide_frame_in_one_of_two_views_encodes_incrementally_like_the_full_encoding() {
    let model = two_views_with_wide_frame(4_500);
    let (files, layout) = encode(&model, None);
    let previous = rendered(&files);
    assert_reads_back(&model, &previous);
    let first_view_dir = previous
        .keys()
        .find(|path| path.ends_with(".stellar.yaml") && previous[*path].contains(&css_id(10)))
        .map(|path| path.trim_end_matches(".stellar.yaml").to_owned())
        .expect("첫 View 파일");
    assert!(
        !previous
            .keys()
            .any(|path| path.starts_with(&format!("{first_view_dir}/"))),
        "첫 View 폴더에 하위 파일이 없어야 합니다: {:?}",
        previous.keys()
    );
    assert!(
        previous
            .values()
            .any(|text| text.starts_with("format: stellar-part\n")),
        "둘째 View의 넓은 Frame은 묶음 파일로 나뉩니다: {:?}",
        previous.keys()
    );
    let records = model.to_records().unwrap();
    // 첫 View의 잎(11)과 둘째 View의 넓은 Frame 아래 잎(31).
    for node in [sid(11), sid(31)] {
        let mut next = DocumentModel::from_records(records.clone()).unwrap().0;
        next.set_display_name(node, "바뀐 이름".into()).unwrap();
        assert_same_verdict(&next, &records, &layout, &previous);
    }
}

fn css_id(n: u64) -> String {
    super::css::id(sid(n))
}

/// 편집 하나가 Frame 분할 임계값(64 KiB)이나 묶음 경계(파일 하나의 몫)를 넘나들어도 증분 인코딩은 전체 인코딩과 같은
/// bytes입니다. Frame 30 아래 잎을 600개씩 더해 가며 두 경계를 넘고, 다시 지워 되돌아옵니다.
#[test]
fn crossing_the_split_thresholds_by_an_edit_equals_the_full_encoding() {
    // 잎 5,000개의 순서 키 가운데 앞 `count`개만 남긴 문서(남긴 키는 그대로 오름차순).
    let all = two_views_with_wide_frame(5_000).to_records().unwrap();
    let with_leaves = |count: u64| {
        let mut records = all.clone();
        records
            .nodes
            .retain(|n| n.parent != Some(sid(30)) || n.id < sid(31 + count));
        DocumentModel::from_records(records).unwrap().0
    };
    let counts: Vec<u64> = (0..9)
        .map(|k| 100 + 600 * k)
        .chain((0..8).rev().map(|k| 100 + 600 * k))
        .collect();
    let mut model = with_leaves(counts[0]);
    let (files, mut layout) = encode(&model, None);
    let mut previous = rendered(&files);
    let mut records = model.to_records().unwrap();
    let (mut saw_frame_file, mut saw_part_file) = (false, false);
    for count in &counts[1..] {
        let next = with_leaves(*count);
        assert_same_verdict(&next, &records, &layout, &previous);
        let (files, next_layout) = encode(&next, None);
        previous = rendered(&files);
        saw_frame_file |= previous
            .values()
            .any(|text| text.starts_with("format: stellar-frame\n"));
        saw_part_file |= previous
            .values()
            .any(|text| text.starts_with("format: stellar-part\n"));
        layout = next_layout;
        records = next.to_records().unwrap();
        model = next;
    }
    assert!(
        saw_frame_file && saw_part_file,
        "두 경계를 넘어야 합니다(Frame 파일 {saw_frame_file}, 묶음 파일 {saw_part_file})"
    );
    assert!(
        !previous
            .values()
            .any(|text| text.starts_with("format: stellar-part\n")),
        "되돌아오면 묶음이 없습니다"
    );
    assert_reads_back(&model, &previous);
}

/// 기록이 다른 View의 Frame을 이 View의 하위 파일로 적고 있거나 기준 tree와 맞지 않는 묶음 경계를 적고 있으면(옛 판·잘못된
/// 기록) 그 기록을 따라 참조 없는 파일을 남기지 않습니다. 결과는 거부이거나 전체 인코딩과 같습니다.
#[test]
fn a_record_that_does_not_match_the_tree_never_leaves_an_unreferenced_file() {
    let model = two_views_with_wide_frame(3);
    let previous = rendered(&try_encode(&model, None).unwrap());
    let records = model.to_records().unwrap();
    let mut next = DocumentModel::from_records(records.clone()).unwrap().0;
    next.set_display_name(sid(31), "바뀐 이름".into()).unwrap();
    let full = rendered(&try_encode(&next, None).unwrap());
    assert_reads_back(&next, &full);
    let bad_records = [
        // 첫 View가 둘째 View의 Frame 30을 나눈다고 적음.
        (
            ViewSplits {
                root: sid(10),
                frames: [sid(30)].into(),
                parts: Default::default(),
            },
            ViewSplits {
                root: sid(20),
                frames: Default::default(),
                parts: Default::default(),
            },
        ),
        // 둘째 View의 묶음 첫 자식이 그 부모의 첫 자식이 아님.
        (
            ViewSplits {
                root: sid(10),
                frames: Default::default(),
                parts: Default::default(),
            },
            ViewSplits {
                root: sid(20),
                frames: Default::default(),
                parts: [(sid(30), vec![sid(32)])].into(),
            },
        ),
        // 둘째 View의 묶음 경계가 다른 부모의 자식.
        (
            ViewSplits {
                root: sid(10),
                frames: Default::default(),
                parts: [(sid(10), vec![sid(11), sid(31)])].into(),
            },
            ViewSplits {
                root: sid(20),
                frames: Default::default(),
                parts: Default::default(),
            },
        ),
    ];
    for (first, second) in bad_records {
        let mut layout = LayoutRecord::default();
        layout.views.insert(sid(3), first);
        layout.views.insert(sid(4), second);
        for target in [&model, &next] {
            if let Ok(incremental) = try_encode(target, Some((&records, &layout))) {
                let expected = if std::ptr::eq(target, &model) {
                    &previous
                } else {
                    &full
                };
                let paths: Vec<&String> = incremental.keys().collect();
                let expected_paths: Vec<&String> = expected.keys().collect();
                assert_eq!(paths, expected_paths, "증분 결과의 파일 집합");
                assert_eq!(resolve(&incremental, &previous), *expected);
            }
        }
    }
}

/// 분할 계획은 View마다 그 View tree만 봅니다(ADR-0147 결정 1). 증분 인코딩은 이 성질로 바뀌지 않은 View의 계획을 다시
/// 세우지 않습니다(모듈 문서). 다른 View의 Frame이 아무리 커도 이 View의 계획은 그대로이고, 이 View의 계획에 다른 View의
/// node가 나오지 않습니다. 옛 규칙(직계 자식이 많은 Frame을 문서 전체에서 골라 출발)으로 돌아가면 이 시험이 실패합니다.
#[test]
fn the_split_plan_of_a_view_depends_only_on_its_own_tree() {
    use super::project::ViewLayout;
    let plan_of = |model: &DocumentModel, root: u64| {
        let records = model.to_records().unwrap();
        let by_id: BTreeMap<StableId, &NodeRecord> =
            records.nodes.iter().map(|r| (r.id, r)).collect();
        let mut children: BTreeMap<StableId, Vec<StableId>> = BTreeMap::new();
        for record in &records.nodes {
            if let Some(parent) = record.parent {
                children.entry(parent).or_default().push(record.id);
            }
        }
        let (stacks, layouts, guides, bindings) = (
            BTreeMap::new(),
            BTreeMap::new(),
            BTreeMap::new(),
            BTreeMap::new(),
        );
        // 모든 node를 크게(70,000 bytes) 셉니다: 어느 Frame이든 자기 하위 파일이 될 만큼입니다.
        let layout = ViewLayout {
            records: &by_id,
            children,
            stacks: &stacks,
            layouts: &layouts,
            guides: &guides,
            bindings: &bindings,
            sizes: by_id.keys().map(|id| (*id, 70_000)).collect(),
        };
        let plan = layout.plan(sid(root), "view", 0).unwrap();
        (plan.frames.clone(), plan.part_starts(), plan.kids.len())
    };
    let small = two_views_with_wide_frame(3);
    let large = two_views_with_wide_frame(40);
    let first = plan_of(&small, 10);
    assert_eq!(
        first,
        plan_of(&large, 10),
        "다른 View의 크기가 계획을 바꿉니다"
    );
    // 첫 View의 Frame 11·12만 나뉘고 묶음은 없습니다(node 셋).
    assert_eq!(first.0, [sid(11), sid(12)].into());
    assert!(first.1.is_empty() && first.2 == 3, "{first:?}");
    let second = plan_of(&large, 20);
    assert!(second.0.contains(&sid(30)), "{second:?}");
    assert!(
        second.1.contains_key(&sid(30)),
        "자식 목록이 묶음으로 나뉩니다: {second:?}"
    );
    assert!(!second.0.contains(&sid(11)) && !second.0.contains(&sid(12)));
}

/// node 속성 Binding을 담은 node 하나의 Binding만 바꾸면(더하기·바꾸기·지우기) 그 node가 든 파일은 다시 렌더링되고
/// 증분 결과가 전체 인코딩과 같습니다. node 입력 비교가 Binding을 보지 않으면 그 파일이 "그대로"로 남아 편집이 소리
/// 없이 사라집니다(ADR-0162).
#[test]
fn a_binding_only_edit_rewrites_the_file_of_that_node() {
    let model = mixed_document();
    let (files, mut layout) = encode(&model, None);
    let mut previous = rendered(&files);
    let mut records = model.to_records().unwrap();
    // 묶음 파일 안 잎, 나뉜 Frame 안 node, 작은 View의 node.
    for (node, id) in [
        (sid(30_017), 900_000),
        (sid(101_005), 900_010),
        (sid(21), 900_020),
    ] {
        let edits: [&dyn Fn(&mut DocumentRecords); 3] = [
            &|r| r.bindings.push(binding(id, node, 12.0)),
            &|r| {
                let b = r.bindings.iter_mut().find(|b| b.id == sid(id)).unwrap();
                *b = binding(id, node, 24.0);
            },
            &|r| r.bindings.retain(|b| b.id != sid(id)),
        ];
        for edit in edits {
            let mut edited = records.clone();
            edit(&mut edited);
            let next = DocumentModel::from_records(edited).unwrap().0;
            let (incremental, _) = encode(&next, Some((&records, &layout)));
            let (full, next_layout) = encode(&next, None);
            let full = rendered(&full);
            assert_eq!(resolve(&incremental, &previous), full);
            let rewritten: Vec<&String> = incremental
                .iter()
                .filter(|(path, output)| match output {
                    FileOutput::Rendered(text) => {
                        path.starts_with("pages/") && previous.get(*path) != Some(text)
                    }
                    FileOutput::Unchanged => false,
                })
                .map(|(path, _)| path)
                .collect();
            assert_eq!(
                rewritten.len(),
                1,
                "Binding만 바꾼 node의 파일 하나가 다시 써져야 합니다: {rewritten:?}"
            );
            assert!(full[rewritten[0]].contains(&super::css::id(node)));
            assert_reads_back(&next, &full);
            previous = full;
            layout = next_layout;
            records = next.to_records().unwrap();
        }
    }
}

/// node `node`의 Length 속성(0x0108) Binding 하나(리터럴 식).
fn binding(id: u64, node: StableId, value: f32) -> stellar_document::binding_record::BindingRecord {
    use stellar_core_types::property::{PropertyKey, PropertyPath};
    use stellar_core_types::typed_value::TypedValue;
    use stellar_core_types::value::Length;
    use stellar_document::binding_record::{BindingOwner, BindingRecord};
    use stellar_document::expressions::ast::{ExprNode, ExprNodeId, ExpressionAst};
    use stellar_document::expressions::types::{ExpressionType, TypeSpec};
    let root = ExprNodeId::new(sid(id + 1));
    BindingRecord {
        id: sid(id),
        target: PropertyPath::with_keys(node, vec![PropertyKey(0x0108)]),
        value_type: TypeSpec::required(ExpressionType::Length),
        owner: BindingOwner::Node(node),
        source: ExpressionAst::new(
            root,
            vec![ExprNode::literal(
                root,
                TypedValue::Length(Length::new(value).unwrap()),
            )],
        )
        .unwrap(),
    }
}

/// 여러 모양을 한 문서에 담습니다. [`rich_document`](컴포넌트 instance·auto layout·가이드·View schema 5 Variant)의
/// 페이지에 더해 한국어 이름 페이지 하나와 View 둘을 둡니다.
///
/// - "큰 화면"(root 10): 하위 tree가 64 KiB를 넘는 Frame 1,000·1,001·1,002(각 Frame 자식 260개)와, 잎 4,400개를 가진
///   Frame 3,000(자기 하위 파일이고 자식 목록은 묶음 파일).
/// - "설정"(root 20): 작은 tree, root에 Binding 하나.
/// - golden View root에 Binding 하나.
fn mixed_document() -> DocumentModel {
    let mut records = rich_document().to_records().unwrap();
    let node = |id: u64, parent: u64, key: OrderKey, payload: NodePayload| NodeRecord {
        id: sid(id),
        parent: Some(sid(parent)),
        order_key: key,
        visible: true,
        locked: false,
        display_name: format!("이름 {id}"),
        payload,
    };
    let frame = || NodePayload::Frame(FramePayload::default());
    let mut page = PageDefinition::new(sid(2), "둘째 페이지".into());
    page.add_view(ViewDefinition::new(sid(3), "큰 화면".into(), sid(10)))
        .unwrap();
    page.add_view(ViewDefinition::new(sid(4), "설정".into(), sid(20)))
        .unwrap();
    records.definition.add_page(page).unwrap();
    let root_keys = OrderKey::evenly_spaced(2);
    for (index, id) in [10_u64, 20].into_iter().enumerate() {
        let mut root = node(id, 0, root_keys[index].clone(), frame());
        root.parent = None;
        records.nodes.push(root);
    }
    let groups = OrderKey::evenly_spaced(4);
    for g in 0..3_u64 {
        let group = 1_000 + g;
        records
            .nodes
            .push(node(group, 10, groups[g as usize].clone(), frame()));
        let keys = OrderKey::evenly_spaced(260);
        for c in 0..260_u64 {
            records.nodes.push(node(
                100_000 + g * 1_000 + c,
                group,
                keys[c as usize].clone(),
                frame(),
            ));
        }
    }
    records
        .nodes
        .push(node(3_000, 10, groups[3].clone(), frame()));
    let keys = OrderKey::evenly_spaced(4_400);
    for c in 0..4_400_u64 {
        records.nodes.push(node(
            30_000 + c,
            3_000,
            keys[c as usize].clone(),
            NodePayload::Fragment(FragmentPayload),
        ));
    }
    let keys = OrderKey::evenly_spaced(3);
    for c in 0..3_u64 {
        records
            .nodes
            .push(node(21 + c, 20, keys[c as usize].clone(), frame()));
    }
    records.bindings.push(binding(800_000, sid(20), 8.0));
    records
        .bindings
        .push(binding(800_010, super::tests::sid(10), 16.0));
    records.sort_canonical();
    DocumentModel::from_records(records).unwrap().0
}

/// 묶음 파일·64 KiB 분할 Frame·한국어 이름·Binding·View schema 5·여러 View가 있는 문서에 편집 여러 종류를 이어 하며 매번
/// 증분 결과가 전체 인코딩과 bytes까지 같은지 봅니다(ADR-0150 결정 1). 편집은 이름 바꾸기(나뉜 Frame 안·묶음 안), 순서만
/// 바꾸기, 다른 View로 옮기기, 묶음 안 잎 지우기, Binding 더하기·지우기, View 이름 바꾸기, Variant 지우기(schema 5 → 4),
/// 나뉜 Frame 하나와 그 아래 지우기입니다. 그 뒤 무작위 편집도 이어 합니다.
#[test]
fn incremental_encoding_of_a_mixed_document_equals_the_full_encoding_after_each_kind_of_edit() {
    let model = mixed_document();
    let (files, mut layout) = encode(&model, None);
    let mut previous = rendered(&files);
    assert_reads_back(&model, &previous);
    for (kind, header) in [
        ("묶음", "format: stellar-part\n"),
        ("Frame", "format: stellar-frame\n"),
        (
            "View schema 5",
            "format: stellar-view\nschema_version: \"5\"\n",
        ),
    ] {
        assert!(
            previous.values().any(|text| text.starts_with(header)),
            "{kind} 파일이 있어야 합니다: {:?}",
            previous.keys()
        );
    }
    assert!(previous.values().any(|text| text.contains("bindings:")));
    let mut records = model.to_records().unwrap();
    let find = |records: &mut DocumentRecords, id: u64| -> usize {
        records.nodes.iter().position(|n| n.id == sid(id)).unwrap()
    };
    type Edit = Box<dyn Fn(&mut DocumentRecords)>;
    let edits: Vec<(&str, Edit)> = vec![
        (
            "나뉜 Frame 안 이름",
            Box::new(move |r| {
                let i = find(r, 101_007);
                r.nodes[i].display_name = "바뀐 이름".into();
            }),
        ),
        (
            "묶음 안 이름",
            Box::new(move |r| {
                let i = find(r, 31_234);
                r.nodes[i].display_name = "묶음 안 바뀐 이름".into();
            }),
        ),
        (
            "순서만 바꾸기",
            Box::new(move |r| {
                let last = r
                    .nodes
                    .iter()
                    .filter(|n| n.parent == Some(sid(3_000)))
                    .map(|n| n.order_key.clone())
                    .max();
                let i = find(r, 30_005);
                r.nodes[i].order_key = OrderKey::between(last.as_ref(), None);
            }),
        ),
        (
            "다른 View로 옮기기",
            Box::new(move |r| {
                let i = find(r, 30_010);
                r.nodes[i].parent = Some(sid(21));
                r.nodes[i].order_key = OrderKey::evenly_spaced(1)[0].clone();
            }),
        ),
        (
            "묶음 안 잎 지우기",
            Box::new(|r| r.nodes.retain(|n| n.id != sid(30_011))),
        ),
        (
            "Binding 더하기",
            Box::new(|r| r.bindings.push(binding(810_000, sid(102_003), 4.0))),
        ),
        (
            "Binding 지우기",
            Box::new(|r| r.bindings.retain(|b| b.id != sid(800_000))),
        ),
        (
            "View 이름 바꾸기",
            Box::new(|r| {
                let page = r
                    .definition
                    .pages
                    .iter_mut()
                    .find(|p| p.id == sid(2))
                    .unwrap();
                page.views[0].rename("아주 큰 화면".into());
            }),
        ),
        ("Variant 지우기", Box::new(|r| r.view_variants.clear())),
        (
            "나뉜 Frame 지우기",
            Box::new(|r| {
                r.bindings.retain(|b| b.node() != sid(102_003));
                r.nodes
                    .retain(|n| n.id != sid(1_002) && n.parent != Some(sid(1_002)));
            }),
        ),
    ];
    let mut skipped = 0;
    for (name, edit) in &edits {
        let mut edited = records.clone();
        edit(&mut edited);
        let next = DocumentModel::from_records(edited)
            .unwrap_or_else(|e| panic!("{name}: {e:?}"))
            .0;
        let (incremental, incremental_layout) = encode(&next, Some((&records, &layout)));
        let (full, full_layout) = encode(&next, None);
        let full = rendered(&full);
        assert_eq!(
            resolve(&incremental, &previous),
            full,
            "{name}: 증분 결과가 전체 인코딩과 다릅니다"
        );
        assert_eq!(incremental_layout, full_layout, "{name}: 기록");
        skipped += incremental
            .values()
            .filter(|o| matches!(o, FileOutput::Unchanged))
            .count();
        assert_reads_back(&next, &full);
        previous = full;
        layout = full_layout;
        records = next.to_records().unwrap();
    }
    assert!(skipped > 0, "그대로인 파일은 렌더링하지 않아야 합니다");
    let model = DocumentModel::from_records(records).unwrap().0;
    assert_incremental_matches_full(model, 77, 6);
}

/// 원본 저장(`session::plan_source_save`)도 Binding만 바꾼 편집에서 그 node가 든 View 파일 하나를 씁니다. 저장 기록이
/// 있는 증분 저장에서도 같습니다.
#[test]
fn saving_a_binding_only_edit_writes_that_view_file() {
    use crate::document_io::session::{
        commit_source_plan, plan_source_save, read_layout, DocumentSave, SourceBase, SourceTexts,
        DESIGN_DIR,
    };
    let dir = std::env::temp_dir().join(format!(
        "stellar-binding-save-{}-{:?}",
        std::process::id(),
        std::thread::current().id()
    ));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let model = two_views_with_wide_frame(3);
    let save = |records: &DocumentRecords,
                before: Option<&DocumentRecords>,
                base: &SourceBase|
     -> crate::document_io::session::SourcePlan {
        let context = model.context().live(&model);
        let images = BTreeMap::new();
        plan_source_save(
            base,
            read_layout(&dir).as_ref(),
            Some(&DocumentSave {
                records,
                context: &context,
                library: None,
                images: &images,
                before,
            }),
            None,
            SourceTexts::Disk(&dir),
        )
        .unwrap()
    };
    let records = model.to_records().unwrap();
    let first = save(&records, None, &SourceBase::default());
    let mut base = commit_source_plan(&dir, &first).unwrap().base;
    assert!(read_layout(&dir).is_some_and(|layout| layout.describes(&base)));
    let mut before = records;
    for value in [Some(12.0), Some(24.0), None] {
        let mut edited = before.clone();
        edited.bindings.retain(|b| b.node() != sid(31));
        if let Some(value) = value {
            edited.bindings.push(binding(700_000, sid(31), value));
        }
        let plan = save(&edited, Some(&before), &base);
        let written: Vec<&str> = plan
            .changes
            .iter()
            .map(stellar_storage::journal::JournalChange::path)
            .collect();
        assert_eq!(written.len(), 1, "{value:?}: {written:?}");
        assert!(
            written[0].starts_with(&format!("{DESIGN_DIR}/pages/")),
            "{written:?}"
        );
        let commit = commit_source_plan(&dir, &plan).unwrap();
        base = commit.base;
        let disk = super::project::read_dir(&dir.join(DESIGN_DIR)).unwrap();
        let decoded = super::project::decode(&disk).unwrap();
        let mut expected = edited.clone();
        expected.sort_canonical();
        let mut actual = decoded.document.to_records().unwrap();
        actual.sort_canonical();
        assert_eq!(actual, expected, "{value:?}");
        before = edited;
    }
    std::fs::remove_dir_all(&dir).unwrap();
}

/// 컴포넌트 instance·modifier·도형·글·경로·이미지(`tests::golden_model`)에 auto layout(layout record)·가이드와 그리드·
/// View 변수와 Variant를 더한 한 View 문서. 무작위 문서([`random_valid_document`])가 만들지 않는 node writer 출력을
/// 인코더 판 digest가 덮게 합니다.
fn rich_document() -> DocumentModel {
    use super::tests::{golden_model, sid as gsid};
    use stellar_core_types::property::{PropertyKey, PropertyPath};
    use stellar_core_types::typed_value::{EnumValue, TypedValue};
    use stellar_document::component::variant_override::VariantOverrideSet;
    use stellar_document::expressions::types::{EnumTypeId, ExpressionType, TypeSpec};
    use stellar_document::guides::{GuideAxis, GuideEdit, LayoutGrid, NodeGuides, RulerGuide};
    use stellar_document::layout_record::{LayoutLonghand, LayoutRecord as NodeLayout};
    use stellar_document::view_variant::commands::{ViewVariantCommand, ViewVariantModel};
    use stellar_document::view_variant::condition::{ConditionTerm, VariantCondition};
    use stellar_document::view_variant::resolver::{ViewVariant, ViewVariantId};
    use stellar_document::view_variant::variable::{VariableValue, ViewVariable, ViewVariableId};

    let mut records = golden_model().to_records().unwrap();
    let mut root = NodeLayout::new(gsid(10));
    for (longhand, text) in [
        (LayoutLonghand::Display, "flex"),
        (LayoutLonghand::FlexDirection, "column"),
        (LayoutLonghand::RowGap, "8px"),
    ] {
        root.set(longhand, longhand.parse(text).unwrap()).unwrap();
    }
    records.layout_records.push(root);
    let mut guides = NodeGuides::new(gsid(10));
    for (n, axis, position) in [(100, GuideAxis::X, 120.0), (101, GuideAxis::Y, 64.25)] {
        guides
            .apply(&GuideEdit::Add(
                RulerGuide::new(gsid(n), axis, position).unwrap(),
            ))
            .unwrap();
    }
    guides
        .apply(&GuideEdit::SetGrids(vec![LayoutGrid::columns(
            12, 20.0, 32.0,
        )
        .unwrap()]))
        .unwrap();
    records.node_guides.push(guides);
    let device = ViewVariable::new(
        ViewVariableId::new(gsid(200)),
        "device".into(),
        TypeSpec::required(ExpressionType::Enum(EnumTypeId::new(3329))),
        VariableValue::Value(TypedValue::Enum(EnumValue::new(3329, 0))),
        [EnumValue::new(3329, 0), EnumValue::new(3329, 1)],
    )
    .unwrap();
    let dark = ViewVariable::new(
        ViewVariableId::new(gsid(201)),
        "dark".into(),
        TypeSpec::optional(ExpressionType::Boolean),
        VariableValue::ExplicitNull,
        [],
    )
    .unwrap();
    let mut overrides = VariantOverrideSet::new();
    overrides.set_property(
        PropertyPath::with_keys(gsid(10), vec![PropertyKey(0x0110)]),
        TypedValue::Boolean(true),
    );
    let compact = ViewVariant::new(
        ViewVariantId::new(gsid(300)),
        VariantCondition::new()
            .equals(
                ViewVariableId::new(gsid(200)),
                VariableValue::Value(TypedValue::Enum(EnumValue::new(3329, 1))),
            )
            .with(ViewVariableId::new(gsid(201)), ConditionTerm::Any),
        overrides,
    );
    let mut variants = ViewVariantModel::new(gsid(3));
    for command in [
        ViewVariantCommand::CreateVariable(device),
        ViewVariantCommand::CreateVariable(dark),
        ViewVariantCommand::CreateVariant(compact),
    ] {
        command.apply(&mut variants).unwrap();
    }
    records.view_variants.push(variants);
    records.sort_canonical();
    DocumentModel::from_records(records).unwrap().0
}

/// 고정 문서([`rich_document`])의 다중 파일 인코딩이 그 의미를 모두 담고 다시 읽히며, 그 위의 무작위 편집에서도 증분
/// 결과가 전체 인코딩과 같습니다.
#[test]
fn a_document_with_instances_layout_guides_and_variants_encodes_incrementally() {
    let model = rich_document();
    let files = rendered(&encode(&model, None).0);
    let view = files
        .iter()
        .find(|(path, _)| path.starts_with("pages/"))
        .map(|(_, text)| text.as_str())
        .expect("View 파일");
    for key in [
        "kind: component-instance",
        "layout:",
        "guides:",
        "variables:",
        "variants:",
    ] {
        assert!(view.contains(key), "{key}: {view}");
    }
    assert_reads_back(&model, &files);
    for seed in 0..4 {
        assert_incremental_matches_full(rich_document(), 100 + seed, 6);
    }
}

/// 인코더 출력이 바뀌면 저장 기록의 인코더 판([`ENCODER_REVISION`])도 올립니다(ADR-0150 Compatibility). 옛 판의
/// 기록(분할 집합, node 크기 추정)을 새 인코더가 믿으면 증분 결과가 전체 인코딩과 달라지기 때문입니다. 이 시험이
/// 실패하면 출력 변경이 의도한 것인지 확인하고, `ENCODER_REVISION`을 하나 올린 뒤 아래 판·digest를 새 값으로 바꿉니다.
/// 묶음은 분할 문서·두 View 문서(묶음 파일 포함)·무작위 문서와, 무작위 문서가 만들지 않는 출력(컴포넌트 instance·auto
/// layout·가이드·View 변수와 Variant·schema 5 View·node Binding·한국어 이름)을 담은 [`rich_document`]·
/// [`mixed_document`]입니다. 묶음에 문서를 더할 때는 더하기 전 묶음이 옛 digest와 같은지(출력이 그대로인지) 먼저 확인한
/// 뒤 판은 그대로 두고 digest만 바꿉니다.
///
/// 판 2: 분할 규칙(ADR-0147)·Binding(ADR-0162)·View schema 5(ADR-0161)를 합친 인코더입니다. 판 1 기록(옛 큰 Frame 우선
/// 분할)은 기록 없음으로 읽힙니다.
#[test]
fn the_encoder_revision_names_its_output() {
    use stellar_storage::hash::ContentHash;
    let mut models = vec![
        split_document(24, 300),
        two_views_with_wide_frame(3),
        two_views_with_wide_frame(4_500),
    ];
    models.extend((0..4).map(random_valid_document));
    models.push(rich_document());
    models.push(mixed_document());
    let mut bytes = Vec::new();
    for model in &models {
        for (path, text) in rendered(&encode(model, None).0) {
            bytes.extend_from_slice(path.as_bytes());
            bytes.push(0);
            bytes.extend_from_slice(text.as_bytes());
            bytes.push(0);
        }
    }
    let digest = ContentHash::compute(&bytes).to_string();
    assert_eq!(
        (ENCODER_REVISION, digest.as_str()),
        (
            2,
            "sha256:9b08831943b3502b45a157283cfb897ba3ab9b7ba606c2d4199ab918fc86d3c5"
        ),
        "인코더 출력이 바뀌었습니다. ENCODER_REVISION을 올리고 이 시험의 판·digest를 바꿉니다"
    );
}

#[test]
fn a_rename_inside_one_split_file_renders_only_that_file() {
    let model = split_document(24, 300);
    let (full, layout) = encode(&model, None);
    let records = model.to_records().unwrap();
    let mut next = DocumentModel::from_records(records.clone()).unwrap().0;
    next.set_display_name(sid(100_000 + 5 * 1_000 + 7), "바뀐 이름".into())
        .unwrap();
    let (incremental, _) = encode(&next, Some((&records, &layout)));
    let previous = rendered(&full);
    let changed: Vec<&String> = incremental
        .iter()
        .filter(|(path, output)| match output {
            FileOutput::Rendered(text) => previous.get(*path) != Some(text),
            FileOutput::Unchanged => false,
        })
        .map(|(path, _)| path)
        .collect();
    assert_eq!(changed.len(), 1, "바뀐 파일: {changed:?}");
    let rendered_views = incremental
        .iter()
        .filter(|(path, output)| {
            path.starts_with("pages/") && matches!(output, FileOutput::Rendered(_))
        })
        .count();
    assert_eq!(
        rendered_views, 1,
        "같은 View의 다른 하위 파일과 다른 View는 렌더링하지 않습니다"
    );
}

/// 컴포넌트·token 파일만 바뀐 원본(CLI 컴포넌트 쓰기 뒤, 디스크 기록은 옮기지 않음)에서도 다음 저장은 디스크 기록을
/// 써서 바뀐 파일 수 수준만 렌더링합니다(ADR-0150 교차 검토 개정). 고치기 전에는 기록이 원본 전체 digest로 묶여 모든 문서
/// 파일을 렌더링했습니다.
#[test]
fn a_save_after_a_library_only_change_still_uses_the_disk_record() {
    use crate::document_io::session::{
        commit_source_plan, plan_source_save, read_layout, DocumentSave, SourceBase, SourceTexts,
    };
    let dir = std::env::temp_dir().join(format!(
        "stellar-library-only-{}-{:?}",
        std::process::id(),
        std::thread::current().id()
    ));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let model = two_views_with_wide_frame(3);
    let context = model.context().live(&model);
    let images = BTreeMap::new();
    let save = |records: &DocumentRecords,
                before: Option<&DocumentRecords>,
                base: &SourceBase|
     -> crate::document_io::session::SourcePlan {
        plan_source_save(
            base,
            read_layout(&dir).as_ref(),
            Some(&DocumentSave {
                records,
                context: &context,
                library: None,
                images: &images,
                before,
            }),
            None,
            SourceTexts::Disk(&dir),
        )
        .unwrap()
    };
    let records = model.to_records().unwrap();
    let first = save(&records, None, &SourceBase::default());
    let base = commit_source_plan(&dir, &first).unwrap().base;
    let mut renamed = DocumentModel::from_records(records.clone()).unwrap().0;
    renamed
        .set_display_name(sid(31), "바뀐 이름".into())
        .unwrap();
    let renamed = renamed.to_records().unwrap();
    let with_record = save(&renamed, Some(&records), &base);
    // 컴포넌트 원본 하나가 디스크에서 바뀌었습니다(기록은 그대로).
    let component = "components/Card-000000000000.stellar.yaml".to_owned();
    let changed = base.applied(
        [(
            &component,
            stellar_storage::hash::ContentHash::compute(b"card"),
        )],
        std::iter::empty::<&String>(),
    );
    assert!(read_layout(&dir).is_some_and(|layout| !layout.describes(&changed)));
    let after_library = save(&renamed, Some(&records), &changed);
    assert_eq!(after_library.rendered, with_record.rendered);
    assert!(
        after_library.rendered < first.rendered,
        "{} < {}",
        after_library.rendered,
        first.rendered
    );
    assert!(after_library.layout.describes(&after_library.next));
    let _ = std::fs::remove_dir_all(&dir);
}
