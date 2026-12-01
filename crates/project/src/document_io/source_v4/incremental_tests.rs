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
    encode_files, EncodeBase, FileOutput, LayoutRecord, ProjectInput, ENCODER_REVISION,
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

/// View 둘: 첫 View는 root 아래 `groups`개 Frame(각 `per`개 Frame), 둘째 View는 작은 tree. 첫 View는 1 MiB 상한 때문에
/// 하위 파일로 나뉩니다.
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
    let model = split_document(24, 120);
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

/// 다른 View에 직계 자식이 한도를 넘는 Frame이 있어도 원본은 다시 읽을 수 있는 파일 집합이거나 거부입니다. 증분
/// 인코딩도 전체 인코딩과 같은 판정·bytes입니다(분할 계획 함수가 그 Frame을 다른 View의 하위 파일로 고르던 회귀).
/// 넓은 Frame이 없는 첫 View를 고치든 그 Frame이 든 둘째 View를 고치든 같습니다.
#[test]
fn a_wide_frame_in_another_view_is_rejected_or_written_so_that_it_reads_back() {
    let wide = super::project::SPLIT_CHILD_THRESHOLD as u64 + 1;
    let model = two_views_with_wide_frame(wide);
    let previous = match try_encode(&model, None) {
        Ok(files) => {
            let files = rendered(&files);
            assert_reads_back(&model, &files);
            files
        }
        Err(_) => BTreeMap::new(),
    };
    // 기준 기록: 첫 View는 나누지 않고 둘째 View는 Frame 30을 나눔(크기 추정 없음 = 모두 다시 셈). 고치기 전 증분
    // 인코딩이 둘째 View 편집만으로 Frame 30을 넓힌 저장을 받아들였을 때 남긴 기록과 같은 모양입니다.
    let mut layout = LayoutRecord::default();
    layout.views.insert(
        sid(3),
        super::incremental::ViewSplits {
            root: sid(10),
            splits: Default::default(),
        },
    );
    layout.views.insert(
        sid(4),
        super::incremental::ViewSplits {
            root: sid(20),
            splits: [sid(30)].into(),
        },
    );
    let records = model.to_records().unwrap();
    // 첫 View의 잎(11)과 둘째 View의 넓은 Frame 아래 잎(31).
    for node in [sid(11), sid(31)] {
        let mut next = DocumentModel::from_records(records.clone()).unwrap().0;
        next.set_display_name(node, "바뀐 이름".into()).unwrap();
        assert_same_verdict(&next, &records, &layout, &previous);
    }
}

/// 좁은 문서를 전체 인코딩한 기록을 기준으로, 둘째 View의 편집만으로 Frame 하나가 직계 자식 한도를 넘게 넓어져도
/// 증분 인코딩의 판정은 전체 인코딩과 같습니다. 고치기 전에는 첫 View를 "그대로"로 두어 분할 계획을 다시 세우지 않았으므로,
/// 전체 인코딩이 거부하는 원본을 받아들였습니다.
#[test]
fn widening_a_frame_by_an_edit_in_another_view_is_judged_like_the_full_encoding() {
    let threshold = super::project::SPLIT_CHILD_THRESHOLD as u64;
    // 둘째 View: Frame 30은 자식이 딱 한도만큼이고, root 20 바로 아래에 잎 하나(90,001)가 더 있습니다.
    let mut narrow = two_views_with_wide_frame(threshold).to_records().unwrap();
    let leaf = |id: u64, parent: u64, order_key: OrderKey| NodeRecord {
        id: sid(id),
        parent: Some(sid(parent)),
        order_key,
        visible: true,
        locked: false,
        display_name: format!("잎 {id}"),
        payload: NodePayload::Fragment(FragmentPayload),
    };
    let after = |records: &DocumentRecords, parent: u64| {
        let last = records
            .nodes
            .iter()
            .filter(|n| n.parent == Some(sid(parent)))
            .map(|n| n.order_key.clone())
            .max();
        OrderKey::between(last.as_ref(), None)
    };
    let key = after(&narrow, 20);
    narrow.nodes.push(leaf(90_001, 20, key));
    let narrow = DocumentModel::from_records(narrow).unwrap().0;
    let (files, layout) = encode(&narrow, None);
    let previous = rendered(&files);
    assert_reads_back(&narrow, &previous);
    let records = narrow.to_records().unwrap();
    // Frame 30 아래에 잎 하나를 더합니다(둘째 View만 바뀜).
    let mut widened = records.clone();
    let key = after(&widened, 30);
    widened.nodes.push(leaf(90_000, 30, key));
    let widened = DocumentModel::from_records(widened).unwrap().0;
    assert_same_verdict(&widened, &records, &layout, &previous);
    // 둘째 View 안에서 root 아래 잎을 Frame 30으로 옮겨 넓혀도 같습니다(검토 재현의 move-node).
    let mut moved = records.clone();
    let key = after(&moved, 30);
    let node = moved
        .nodes
        .iter_mut()
        .find(|n| n.id == sid(90_001))
        .expect("둘째 View root 아래 잎");
    node.parent = Some(sid(30));
    node.order_key = key;
    let moved = DocumentModel::from_records(moved).unwrap().0;
    assert_same_verdict(&moved, &records, &layout, &previous);
}

/// 기록이 다른 View의 Frame을 이 View의 하위 파일로 적고 있으면(옛 판·잘못된 기록) 그 기록을 따라 참조 없는 파일을
/// 남기지 않습니다. 결과는 거부이거나 전체 인코딩과 같습니다.
#[test]
fn a_record_that_splits_a_frame_of_another_view_never_leaves_an_unreferenced_file() {
    let model = two_views_with_wide_frame(3);
    let previous = rendered(&try_encode(&model, None).unwrap());
    let mut layout = LayoutRecord::default();
    layout.views.insert(
        sid(3),
        super::incremental::ViewSplits {
            root: sid(10),
            splits: [sid(30)].into(),
        },
    );
    layout.views.insert(
        sid(4),
        super::incremental::ViewSplits {
            root: sid(20),
            splits: Default::default(),
        },
    );
    let records = model.to_records().unwrap();
    let mut next = DocumentModel::from_records(records.clone()).unwrap().0;
    next.set_display_name(sid(31), "바뀐 이름".into()).unwrap();
    let full = rendered(&try_encode(&next, None).unwrap());
    assert_reads_back(&next, &full);
    if let Ok(incremental) = try_encode(&next, Some((&records, &layout))) {
        let paths: Vec<&String> = incremental.keys().collect();
        let expected: Vec<&String> = full.keys().collect();
        assert_eq!(paths, expected, "증분 결과의 파일 집합");
        assert_eq!(resolve(&incremental, &previous), full);
    }
}

/// 증분 인코딩의 "View tree 밖 넓은 Frame" 조건(모듈 문서)은 지금 분할 계획 함수가 출발 집합을 문서 전체에서 고르는
/// 규칙을 따릅니다. 분할 계획 함수가 View마다 자기 tree만 보게 바뀌면 이 시험이 실패합니다. 그때 증분 인코딩의 그
/// 조건(`encode_files`의 `foreign_split`)을 새 규칙에 맞추고(필요 없으면 지우고) 이 시험을 새 규칙으로 고칩니다.
#[test]
fn the_split_plan_seeds_from_the_whole_document() {
    use super::project::{ViewLayout, SPLIT_CHILD_THRESHOLD};
    let model = two_views_with_wide_frame(SPLIT_CHILD_THRESHOLD as u64 + 1);
    let records = model.to_records().unwrap();
    let by_id: BTreeMap<StableId, &NodeRecord> = records.nodes.iter().map(|r| (r.id, r)).collect();
    let mut children: BTreeMap<StableId, Vec<StableId>> = BTreeMap::new();
    for record in &records.nodes {
        if let Some(parent) = record.parent {
            children.entry(parent).or_default().push(record.id);
        }
    }
    let (stacks, layouts, guides) = (BTreeMap::new(), BTreeMap::new(), BTreeMap::new());
    let layout = ViewLayout {
        records: &by_id,
        children,
        stacks: &stacks,
        layouts: &layouts,
        guides: &guides,
        sizes: by_id.keys().map(|id| (*id, 1)).collect(),
    };
    assert_eq!(
        layout.splits(sid(10)).unwrap(),
        [sid(30)].into(),
        "첫 View의 계획이 둘째 View의 넓은 Frame을 고릅니다"
    );
    assert_eq!(layout.splits(sid(20)).unwrap(), [sid(30)].into());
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
/// 묶음은 분할 문서·두 View 문서·무작위 문서와, 무작위 문서가 만들지 않는 출력(컴포넌트 instance·auto layout·가이드·
/// View 변수와 Variant)을 담은 [`rich_document`]입니다. 묶음에 문서를 더할 때는 더하기 전 묶음이 옛 digest와 같은지
/// (출력이 그대로인지) 먼저 확인한 뒤 판은 그대로 두고 digest만 바꿉니다.
#[test]
fn the_encoder_revision_names_its_output() {
    use stellar_storage::hash::ContentHash;
    let mut models = vec![split_document(24, 120), two_views_with_wide_frame(3)];
    models.extend((0..4).map(random_valid_document));
    models.push(rich_document());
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
            1,
            "sha256:f6f4df49097e66f1dc3c0fd5e8dc7dbad8c144cf5b70354acd594e995f446788"
        ),
        "인코더 출력이 바뀌었습니다. ENCODER_REVISION을 올리고 이 시험의 판·digest를 바꿉니다"
    );
}

#[test]
fn a_rename_inside_one_split_file_renders_only_that_file() {
    let model = split_document(24, 120);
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
