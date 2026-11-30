//! 증분 인코딩 시험(ADR-0150 결정 1): 무작위 편집을 이어 가며 증분 결과가 전체 인코딩과 byte 단위로 같은지, 그리고
//! 바뀌지 않은 파일은 렌더링하지 않는지 봅니다.
#![cfg(test)]

use std::collections::BTreeMap;

use stellar_core_types::ids::StableId;
use stellar_core_types::order_key::OrderKey;
use stellar_document::definitions::{DocumentDefinition, PageDefinition, ViewDefinition};
use stellar_document::frame::FramePayload;
use stellar_document::model::DocumentModel;
use stellar_document::records::{DocumentRecords, NodePayload, NodeRecord};
use stellar_document::test_support::random_document::random_valid_document;

use super::incremental::{encode_files, EncodeBase, FileOutput, LayoutRecord, ProjectInput};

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
