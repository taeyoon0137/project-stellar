//! 증분 인코딩 시험(ADR-0150 결정 1): 편집을 이어 가며 증분 결과가 전체 인코딩과 byte 단위로 같은지, 그리고 바뀌지
//! 않은 파일은 렌더링하지 않는지 봅니다.

use std::collections::BTreeMap;

use stellar_core_types::ids::StableId;
use stellar_core_types::order_key::OrderKey;
use stellar_document::definitions::{PageDefinition, ViewDefinition};
use stellar_document::fragment::FragmentPayload;
use stellar_document::frame::FramePayload;
use stellar_document::model::DocumentModel;
use stellar_document::records::{DocumentRecords, NodePayload, NodeRecord};

use super::incremental::{encode_files_with, EncodeBase, FileOutput, LayoutRecord, ProjectInput};
use super::project::SplitLimits;

/// 제품 분할 크기(파일 1 MiB, Frame 64 KiB, 묶음 256 KiB)를 줄인 값. node 수십 개로 Frame 하위 파일과 묶음 파일이
/// 생깁니다.
const LIMITS: SplitLimits = SplitLimits {
    file: 5 * 1024,
    frame: 1024,
    part_target: 2 * 1024,
};

fn sid(n: u64) -> StableId {
    StableId::new_v7(4_200_000_000 + n, 0x0123, n)
}

fn encode(
    model: &DocumentModel,
    base: Option<(&DocumentRecords, &LayoutRecord)>,
) -> (BTreeMap<String, FileOutput>, LayoutRecord) {
    let records = model.to_records().unwrap();
    let context = model.context().live(model);
    let images = BTreeMap::new();
    let encoded = encode_files_with(
        &ProjectInput {
            records: &records,
            context: &context,
            library: None,
            images: &images,
        },
        base.map(|(records, layout)| EncodeBase { records, layout })
            .as_ref(),
        LIMITS,
    )
    .unwrap();
    (encoded.files, encoded.layout)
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

/// 전체 인코딩이 성공했으면 그 파일 집합을 reader가 다시 읽어 같은 문서가 됩니다.
fn assert_reads_back(model: &DocumentModel, files: &BTreeMap<String, String>) {
    let decoded = super::project::decode(files).expect("쓴 원본은 다시 읽혀야 합니다");
    let mut expected = model.to_records().unwrap();
    expected.sort_canonical();
    let mut actual = decoded.document.to_records().unwrap();
    actual.sort_canonical();
    assert_eq!(actual, expected);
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
/// - "큰 화면"(root 10): 하위 tree가 [`LIMITS`]의 Frame 크기를 넘는 Frame 1,000·1,001·1,002(각 Frame 자식 5개)와,
///   잎 26개를 가진 Frame 3,000(자기 하위 파일이고 자식 목록은 묶음 파일).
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
        let keys = OrderKey::evenly_spaced(5);
        for c in 0..5_u64 {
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
    let keys = OrderKey::evenly_spaced(26);
    for c in 0..26_u64 {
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

/// 묶음 파일·분할 Frame·한국어 이름·Binding·View schema 5·여러 View가 있는 문서에 편집 여러 종류를 이어 하며 매번
/// 증분 결과가 전체 인코딩과 bytes까지 같은지 봅니다(ADR-0150 결정 1). 편집은 이름 바꾸기(나뉜 Frame 안·묶음 안), 순서만
/// 바꾸기, 다른 View로 옮기기, 묶음 안 잎 지우기, Frame 더하기, Binding 더하기·지우기, View 이름 바꾸기, Variant
/// 지우기(schema 5 → 4), 나뉜 Frame 하나와 그 아래 지우기입니다.
#[test]
fn incremental_encoding_of_a_mixed_document_equals_the_full_encoding_after_each_kind_of_edit() {
    let model = mixed_document();
    let (files, mut layout) = encode(&model, None);
    let mut previous = rendered(&files);
    assert_reads_back(&model, &previous);
    // Frame 하위 파일은 1,000·1,001·1,002·3,000, 묶음 파일은 3,000의 자식입니다.
    for (kind, header, least) in [
        ("묶음", "format: stellar-part\n", 2),
        ("Frame", "format: stellar-frame\n", 4),
        (
            "View schema 5",
            "format: stellar-view\nschema_version: \"5\"\n",
            1,
        ),
    ] {
        let count = previous
            .values()
            .filter(|text| text.starts_with(header))
            .count();
        assert!(
            count >= least,
            "{kind} 파일이 {least}개 이상이어야 합니다: {:?}",
            previous.keys()
        );
    }
    assert!(previous.values().any(|text| text.contains("bindings:")));
    let mut records = model.to_records().unwrap();
    let find = |records: &DocumentRecords, id: u64| -> usize {
        records.nodes.iter().position(|n| n.id == sid(id)).unwrap()
    };
    type Edit = Box<dyn Fn(&mut DocumentRecords)>;
    let edits: Vec<(&str, Edit)> = vec![
        (
            "나뉜 Frame 안 이름",
            Box::new(move |r| {
                let i = find(r, 101_003);
                r.nodes[i].display_name = "바뀐 이름".into();
            }),
        ),
        (
            "묶음 안 이름",
            Box::new(move |r| {
                let i = find(r, 30_020);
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
            "Frame 더하기",
            Box::new(move |r| {
                let mut added = r.nodes[find(r, 101_003)].clone();
                added.id = sid(200_000);
                added.parent = Some(sid(22));
                r.nodes.push(added);
            }),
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
        previous = full;
        layout = full_layout;
        records = next.to_records().unwrap();
    }
    assert!(skipped > 0, "그대로인 파일은 렌더링하지 않아야 합니다");
    assert_reads_back(&DocumentModel::from_records(records).unwrap().0, &previous);
}

/// 컴포넌트 instance·modifier·도형·글·경로·이미지(`tests::golden_model`)에 auto layout(layout record)·가이드와 그리드·
/// View 변수와 Variant를 더한 한 View 문서.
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
