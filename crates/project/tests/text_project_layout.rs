//! 다중 파일 텍스트 원본의 분할 배치·파일 이름·크기 한도(ADR-0147, ADR-0148).
//!
//! - View마다 그 View의 node만 나눕니다(View가 둘 이상인 문서).
//! - 하위 tree가 큰 Frame은 자기 파일, 한 파일에 다 들어가지 않는 형제 목록은 묶음(part) 파일로 나눕니다. 직계 자식이
//!   많은 Frame·View root·Fragment도 저장됩니다.
//! - 작은 편집은 그 node가 있는 파일 하나만 바꿉니다(분할 배치가 bytes 순위에 기대지 않음).
//! - ASCII가 아닌 이름의 View·페이지 파일은 처음부터 StableId 접미사를 붙여 브랜치마다 다른 파일이 됩니다.
//! - 쓰기는 읽기와 같은 전체 크기·파일 수 한도를 검사합니다.

mod common;

use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;
use std::process::Command;

use common::TempDir;
use stellar_core_types::ids::StableId;
use stellar_core_types::order_key::OrderKey;
use stellar_core_types::value::Size2;
use stellar_document::definitions::{DocumentDefinition, PageDefinition, ViewDefinition};
use stellar_document::fragment::FragmentPayload;
use stellar_document::frame::{CornerRadius, FramePayload};
use stellar_document::model::DocumentModel;
use stellar_document::records::{DocumentRecords, NodePayload, NodeRecord};
use stellar_document::shape::{RectangleParams, ShapeGeometry};
use stellar_project::document_io::session::{
    commit_files, commit_source_plan, plan_source_save, DocumentSave, SourceBase,
    SourceCommitError, SourceTexts, DESIGN_DIR,
};
use stellar_project::document_io::source_v4::project::{
    check_write, decode, encode, read_dir, write_new, EncodedProject, TextProject,
    MAX_COMPONENT_BYTES, MAX_COMPONENT_FILES, MAX_PROJECT_BYTES, MAX_PROJECT_FILES,
    SPLIT_FILE_BYTES,
};
use stellar_project::document_io::text_source::TextSourceError;
use stellar_project::yaml::loader::MAX_INPUT_BYTES;
use stellar_storage::hash::ContentHash;

fn sid(n: u64) -> StableId {
    StableId::new_v7(7_000_000 + n, 0, n)
}

fn frame() -> NodePayload {
    NodePayload::Frame(FramePayload::default())
}

fn rectangle() -> NodePayload {
    NodePayload::Shape(ShapeGeometry::Rectangle(RectangleParams {
        size: Size2::new(10.0, 10.0).unwrap(),
        corner_radius: CornerRadius::new(0.0, 0.0, 0.0, 0.0).unwrap(),
    }))
}

/// 문서 하나를 조립합니다. `views`는 (View id, 이름, root id), node는 (id, parent, 이름, payload)이고 형제 순서 키는
/// 넣은 순서대로 붙입니다.
struct Doc {
    page: (StableId, String),
    views: Vec<(StableId, String, StableId)>,
    nodes: Vec<Item>,
}

/// node 하나: id, parent, 이름, payload, 고정 형제 순서 키(없으면 넣은 순서대로).
type Item = (
    StableId,
    Option<StableId>,
    String,
    NodePayload,
    Option<OrderKey>,
);

impl Doc {
    fn new(page: &str) -> Doc {
        Doc {
            page: (sid(2), page.into()),
            views: Vec::new(),
            nodes: Vec::new(),
        }
    }

    fn view(mut self, id: StableId, name: &str, root: StableId) -> Doc {
        self.views.push((id, name.into(), root));
        self.nodes
            .push((root, None, format!("{name} root"), frame(), None));
        self
    }

    fn node(mut self, id: StableId, parent: StableId, name: &str, payload: NodePayload) -> Doc {
        self.nodes
            .push((id, Some(parent), name.into(), payload, None));
        self
    }

    /// 형제 순서 키를 `index`로 고정한 node(다른 형제를 더하거나 지워도 키가 그대로).
    fn node_at(
        mut self,
        id: StableId,
        parent: StableId,
        name: &str,
        payload: NodePayload,
        index: u64,
    ) -> Doc {
        let key =
            OrderKey::from_bytes(vec![0x10 + (index / 200) as u8, 0x10 + (index % 200) as u8])
                .unwrap();
        self.nodes
            .push((id, Some(parent), name.into(), payload, Some(key)));
        self
    }

    fn model(&self) -> DocumentModel {
        let mut definition = DocumentDefinition::new(sid(1), "Layout".into());
        let mut page = PageDefinition::new(self.page.0, self.page.1.clone());
        for (id, name, root) in &self.views {
            page.add_view(ViewDefinition::new(*id, name.clone(), *root))
                .unwrap();
        }
        definition.add_page(page).unwrap();
        let mut records = DocumentRecords::new(definition);
        let mut last: BTreeMap<Option<StableId>, OrderKey> = BTreeMap::new();
        for (id, parent, name, payload, fixed) in &self.nodes {
            let key = fixed
                .clone()
                .unwrap_or_else(|| OrderKey::between(last.get(parent), None));
            last.insert(*parent, key.clone());
            records.nodes.push(NodeRecord {
                id: *id,
                parent: *parent,
                order_key: key,
                visible: true,
                locked: false,
                display_name: name.clone(),
                payload: payload.clone(),
            });
        }
        DocumentModel::from_records(records).unwrap().0
    }
}

fn project(document: DocumentModel) -> TextProject {
    TextProject {
        document,
        components: Default::default(),
        token_sets: Vec::new(),
        images: Default::default(),
    }
}

/// 인코딩해 파일 상한과 왕복(다시 읽은 의미가 같음)을 확인하고 파일 집합을 돌려줍니다. 같은 모델이 같은 bytes가
/// 되는지는 같은 모델을 두 번 만들어 비교하는 시험들이 확인합니다.
fn round_trip(document: DocumentModel) -> BTreeMap<String, String> {
    let project = project(document);
    let encoded = match encode(&project) {
        Ok(encoded) => encoded,
        Err(error) => panic!("저장되어야 합니다: {error}"),
    };
    for (path, text) in &encoded.files {
        assert!(
            text.len() <= SPLIT_FILE_BYTES,
            "{path}: {} bytes",
            text.len()
        );
    }
    let decoded = decode(&encoded.files).unwrap();
    assert_eq!(
        decoded.semantic_key().unwrap(),
        project.semantic_key().unwrap()
    );
    encoded.files
}

/// 두 파일 집합에서 바뀐 경로(추가·삭제 포함)와, 같은 경로에서 바뀐 줄 수.
fn changes(
    before: &BTreeMap<String, String>,
    after: &BTreeMap<String, String>,
) -> (Vec<String>, usize) {
    let mut paths = Vec::new();
    let mut lines = 0;
    for path in before.keys().chain(after.keys()) {
        if paths.contains(path) || before.get(path) == after.get(path) {
            continue;
        }
        paths.push(path.clone());
        if let (Some(a), Some(b)) = (before.get(path), after.get(path)) {
            let (a, b): (Vec<&str>, Vec<&str>) = (a.lines().collect(), b.lines().collect());
            if a.len() == b.len() {
                lines += a.iter().zip(&b).filter(|(x, y)| x != y).count();
            } else {
                lines += a.len().abs_diff(b.len()).max(1);
            }
        }
    }
    paths.sort();
    (paths, lines)
}

/// View가 둘인 문서에서 한 View에만 직계 자식 2,001개인 Frame이 있어도 저장되고, 다른 View 폴더에는 아무 파일도
/// 생기지 않습니다(지적 S00).
#[test]
fn a_wide_frame_in_one_of_two_views_saves() {
    let mut doc = Doc::new("Page 1")
        .view(sid(10), "View 1", sid(11))
        .view(sid(12), "View 2", sid(13))
        .node(sid(14), sid(11), "Grid", frame());
    for n in 0..2_001 {
        doc = doc.node(
            sid(100_000 + n),
            sid(14),
            "",
            NodePayload::Fragment(FragmentPayload),
        );
    }
    let files = round_trip(doc.model());
    assert!(
        !files
            .keys()
            .any(|path| path.starts_with("pages/page-1/view-2/")),
        "{:?}",
        files.keys()
    );
}

/// 한 부모 아래 잎 node가 많아 파일 하나에 다 들어가지 않으면 형제 목록을 묶음 파일로 나눕니다. View root, 하위 Frame,
/// Fragment 부모 모두 같습니다(지적 S05·I01·P03의 재현 모양).
#[test]
fn wide_child_lists_save_in_part_files() {
    // View root 아래 Rectangle 2,400개.
    let mut flat = Doc::new("Page").view(sid(10), "Main", sid(11));
    for n in 0..2_400 {
        flat = flat.node(sid(100_000 + n), sid(11), &format!("r{n}"), rectangle());
    }
    let files = round_trip(flat.model());
    assert!(
        files
            .values()
            .any(|text| text.starts_with("format: stellar-part\n")),
        "{:?}",
        files.keys()
    );
    // View root 아래 잎 Frame 1,150개.
    let mut wide = Doc::new("Page").view(sid(10), "Main", sid(11));
    for n in 0..1_150 {
        wide = wide.node(sid(100_000 + n), sid(11), &format!("f{n}"), frame());
    }
    round_trip(wide.model());
    // 하위 Frame 하나 아래 잎 Frame 1,900개.
    let mut wrapped =
        Doc::new("Page")
            .view(sid(10), "Main", sid(11))
            .node(sid(12), sid(11), "Wrapper", frame());
    for n in 0..1_900 {
        wrapped = wrapped.node(sid(100_000 + n), sid(12), &format!("f{n}"), frame());
    }
    round_trip(wrapped.model());
    // Fragment 아래 Rectangle 3,000개.
    let mut fragment = Doc::new("Page").view(sid(10), "Main", sid(11)).node(
        sid(12),
        sid(11),
        "Group",
        NodePayload::Fragment(FragmentPayload),
    );
    for n in 0..3_000 {
        fragment = fragment.node(sid(100_000 + n), sid(12), &format!("r{n}"), rectangle());
    }
    round_trip(fragment.model());
    // 잎 Frame 1,080개 가운데 세 이름이 12,000자.
    let mut long = Doc::new("Page").view(sid(10), "Main", sid(11));
    for n in 0..1_080 {
        let name = if n < 3 {
            "x".repeat(12_000)
        } else {
            format!("f{n}")
        };
        long = long.node(sid(100_000 + n), sid(11), &name, frame());
    }
    round_trip(long.model());
}

/// 상호작용 기준 fixture 모양(View root 아래 card 수천 개, card마다 자식 4개)도 저장됩니다. 기준 fixture는 card
/// 4,000개(약 2만 node)이고, 시험 시간을 줄이려고 같은 모양을 card 2,500개로 만듭니다.
#[test]
fn visible_nodes_shape_saves() {
    let mut doc = Doc::new("Dashboard").view(sid(10), "Viewport", sid(11));
    for card in 0..2_500 {
        let id = sid(100_000 + card * 10);
        doc = doc.node(id, sid(11), "card", frame());
        for child in 1..5 {
            doc = doc.node(sid(100_000 + card * 10 + child), id, "", rectangle());
        }
    }
    round_trip(doc.model());
}

/// 크기가 비슷한 Frame이 많아도 node 하나의 이름을 바꾸면 그 node가 있는 파일 한 줄만 바뀝니다(지적 S13).
#[test]
fn renaming_one_node_changes_one_line_of_one_file() {
    let build = |renamed: &str| {
        let mut doc = Doc::new("Page").view(sid(10), "Main", sid(11));
        for group in 0..20 {
            let id = sid(1_000 + group);
            doc = doc.node(id, sid(11), &format!("Group {group:02}"), frame());
            for child in 0..200 {
                let name = if group == 0 && child == 0 {
                    renamed.to_owned()
                } else {
                    format!("Rect {child:03}")
                };
                doc = doc.node(sid(100_000 + group * 1_000 + child), id, &name, rectangle());
            }
        }
        round_trip(doc.model())
    };
    let before = build("Rect 000");
    for renamed in ["R", "Rectangle with a much longer name"] {
        let (paths, lines) = changes(&before, &build(renamed));
        assert_eq!(paths.len(), 1, "{renamed}: {paths:?}");
        assert_eq!(lines, 1, "{renamed}");
    }
}

/// 묶음 파일 경계는 bytes 순위가 아니라 각 자식의 StableId와 크기로 정합니다. 그래서 묶음 안의 이름 바꾸기는 파일
/// 하나, 자식 하나 더하기·지우기는 많아야 파일 두 개만 바꿉니다.
#[test]
fn part_boundaries_stay_put_under_small_edits() {
    let build = |count: u64, skip: Option<u64>, renamed: Option<u64>| {
        let mut doc = Doc::new("Page").view(sid(10), "Main", sid(11));
        for n in 0..count {
            if Some(n) == skip {
                continue;
            }
            let name = if Some(n) == renamed {
                "renamed".to_owned()
            } else {
                format!("r{n:05}")
            };
            doc = doc.node_at(sid(100_000 + n), sid(11), &name, rectangle(), n);
        }
        round_trip(doc.model())
    };
    let before = build(4_000, None, None);
    let parts = before
        .values()
        .filter(|text| text.starts_with("format: stellar-part\n"))
        .count();
    assert!(parts >= 3, "{:?}", before.keys());
    // 자식을 더하거나 지우면 그 자식의 묶음 하나가 바뀝니다. 그 자식이 묶음 경계였으면 이웃 묶음과 합치거나 나뉘어
    // 묶음 파일 둘과 부모 파일의 `$ref` 목록까지 바뀔 수 있습니다.
    let bounded = |paths: &[String], case: &str| {
        let parts = paths.iter().filter(|p| p.contains(".part-")).count();
        assert!(parts <= 2 && paths.len() <= 3, "{case}: {paths:?}");
    };
    for n in [0, 2_345] {
        let (paths, lines) = changes(&before, &build(4_000, None, Some(n)));
        assert_eq!((paths.len(), lines), (1, 1), "rename {n}: {paths:?}");
    }
    let (paths, _) = changes(&before, &build(4_000, Some(2_345), None));
    bounded(&paths, "delete");
    // 첫 자식을 지워도 첫 묶음 이름은 그대로라 파일 하나만 바뀝니다.
    let (paths, _) = changes(&before, &build(4_000, Some(0), None));
    assert_eq!(paths.len(), 1, "{paths:?}");
    let (paths, _) = changes(&before, &build(4_001, None, None));
    bounded(&paths, "insert");
}

/// 묶음 경계 hash(ADR-0147 결정 2)의 `u / 2^64`. 시험에서 묶음을 시작할 자식을 고르는 데 씁니다.
fn boundary_point(id: StableId) -> f64 {
    let mut input = b"stellar/part-boundary/v1\0".to_vec();
    input.extend_from_slice(&id.to_bytes());
    let digest = ContentHash::compute(&input);
    let mut head = [0u8; 8];
    head.copy_from_slice(&digest.digest()[..8]);
    u64::from_be_bytes(head) as f64 / 2f64.powi(64)
}

/// 파일 이름의 StableId 접미사(SHA-256 앞 12자리).
fn id_suffix(id: StableId) -> String {
    ContentHash::compute(&id.to_bytes()).digest_hex()[..12].to_owned()
}

/// 부모 `outer`의 둘째 이후 묶음이 자식 `inner`로 시작하고 `inner`도 자기 묶음을 가지면, 두 부모의 이름 slug가 같아도
/// (한국어 이름은 모두 `node`, 기본 이름 "Group"은 둘 다 `group`) 묶음 파일 경로가 겹치지 않습니다. 첫 묶음은
/// `<slug>.part-<부모 접미사>`, 나머지는 `<slug>.part-<부모 접미사>-<시작 자식 접미사>`입니다(ADR-0147 결정 2).
#[test]
fn part_files_of_nested_owners_with_the_same_slug_get_distinct_paths() {
    let outer = sid(50);
    // 묶음 경계 hash가 아주 작은 StableId라 몫이 수백 bytes만 되어도 새 묶음을 시작합니다.
    let inner = sid((900_000_u64..)
        .find(|n| boundary_point(sid(*n)) < 0.0005)
        .unwrap());
    for (outer_name, inner_name, slug) in [("목록", "항목", "node"), ("Group", "Group", "group")]
    {
        let mut doc = Doc::new("Page").view(sid(10), "Main", sid(11)).node(
            outer,
            sid(11),
            outer_name,
            NodePayload::Fragment(FragmentPayload),
        );
        for n in 0..3_500 {
            doc = doc.node(sid(100_000 + n), outer, &format!("r{n}"), rectangle());
        }
        doc = doc.node(
            inner,
            outer,
            inner_name,
            NodePayload::Fragment(FragmentPayload),
        );
        for n in 0..3_500 {
            doc = doc.node(sid(2_000_000 + n), inner, &format!("q{n}"), rectangle());
        }
        let files = round_trip(doc.model());
        let parts: Vec<&str> = files
            .keys()
            .filter_map(|path| path.strip_prefix("pages/page/main/"))
            .filter(|name| name.contains(".part-"))
            .collect();
        for expected in [
            format!("{slug}.part-{}.stellar.yaml", id_suffix(outer)),
            format!("{slug}.part-{}.stellar.yaml", id_suffix(inner)),
            format!(
                "{slug}.part-{}-{}.stellar.yaml",
                id_suffix(outer),
                id_suffix(inner)
            ),
        ] {
            assert!(
                parts.contains(&expected.as_str()),
                "{outer_name}: {expected} 없음: {parts:?}"
            );
        }
        // 묶음 파일마다 이름에 자기 부모의 접미사가 있습니다.
        for name in &parts {
            let text = &files[&format!("pages/page/main/{name}")];
            let owner = if text.contains(&format!("parent: \"{outer}\"\n")) {
                outer
            } else {
                inner
            };
            assert!(
                name.starts_with(&format!("{slug}.part-{}", id_suffix(owner))),
                "{name}"
            );
        }
    }
}

/// reader는 묶음 파일의 참조 규칙을 지킵니다: `parent`가 참조한 파일에 없거나, 묶음에 `parent` 자신이 있거나, `parent`의
/// 자식이 없거나, `$ref` 대상 형식을 모르면 거부합니다.
#[test]
fn part_files_follow_reference_rules() {
    let mut doc = Doc::new("Page").view(sid(10), "Main", sid(11));
    for n in 0..3_000 {
        doc = doc.node(sid(100_000 + n), sid(11), &format!("r{n}"), rectangle());
    }
    let files = round_trip(doc.model());
    let (part, text) = files
        .iter()
        .find(|(_, text)| text.starts_with("format: stellar-part\n"))
        .map(|(path, text)| (path.clone(), text.clone()))
        .unwrap();
    let root = format!("parent: \"{}\"\n", sid(11));
    assert!(text.contains(&root), "{text}");
    let broken = |replace: &dyn Fn(&str) -> String| {
        let mut changed = files.clone();
        changed.insert(part.clone(), replace(&text));
        decode(&changed).unwrap_err().to_string()
    };
    // parent가 참조한 View 파일에 없는 node.
    let error = broken(&|t| t.replacen(&root, &format!("parent: \"{}\"\n", sid(999)), 1));
    assert!(error.contains("parent"), "{error}");
    // parent의 자식이 없음: 첫 자식의 StableId를 parent로 삼으면 그 자식이 parent 자신입니다.
    let first = text
        .lines()
        .find_map(|line| line.strip_prefix("    id: "))
        .unwrap()
        .to_owned();
    let error = broken(&|t| t.replacen(&root, &format!("parent: {first}\n"), 1));
    assert!(error.contains("parent"), "{error}");
    // 모르는 하위 파일 형식.
    let error = broken(&|t| t.replacen("format: stellar-part\n", "format: stellar-chunk\n", 1));
    assert!(error.contains("stellar-chunk"), "{error}");
    // 묶음 파일에 frame 키를 쓰면(옛 하위 파일 형식과 섞음) 거부합니다.
    let error = broken(&|t| t.replacen(&root, &format!("frame: \"{}\"\n", sid(11)), 1));
    assert!(!error.is_empty());
}

/// 하위 tree가 64 KiB 이상인 Frame(약 75 KB): Frame과 Rectangle 둘의 이름이 25,000자입니다. 이름 하나는 loader의
/// 스칼라 선읽기 상한(32,768자) 안입니다.
fn big_frame(doc: Doc, id: StableId, parent: StableId, n: u64) -> Doc {
    let long = |tag: &str| format!("{tag}{}", "x".repeat(25_000));
    doc.node(id, parent, &long(&format!("card{n} ")), frame())
        .node(sid(5_000_000 + 2 * n), id, &long("a"), rectangle())
        .node(sid(5_000_001 + 2 * n), id, &long("b"), rectangle())
}

/// 파일 `text`의 `$ref` 대상(참조 파일 기준 상대 경로).
fn refs(text: &str) -> Vec<&str> {
    text.lines()
        .filter_map(|line| line.strip_prefix("    \"$ref\": "))
        .map(|target| target.trim_matches('"'))
        .collect()
}

/// 부모의 자식 목록을 묶음 파일로 나누면 나뉜 Frame 자식의 `$ref`도 묶음 파일에 들어갑니다. 부모 파일에는 묶음 `$ref`만
/// 남아, Frame 자식이 아주 많아도 부모 파일이 `$ref` 줄로 넘치지 않습니다(ADR-0147 결정 2).
#[test]
fn split_frame_refs_go_into_the_parents_part_files() {
    let mut doc = Doc::new("Page").view(sid(10), "Main", sid(11));
    for n in 0..2_400 {
        doc = doc.node(sid(100_000 + n), sid(11), &format!("r{n}"), rectangle());
    }
    for n in 0..3 {
        doc = big_frame(doc, sid(200 + n), sid(11), n);
    }
    let files = round_trip(doc.model());
    let view = refs(&files["pages/page/main.stellar.yaml"]);
    assert!(
        !view.is_empty() && view.iter().all(|target| target.contains(".part-")),
        "{view:?}"
    );
    let in_parts: Vec<&str> = files
        .values()
        .filter(|text| text.starts_with("format: stellar-part\n"))
        .flat_map(|text| refs(text))
        .collect();
    let frames: Vec<&String> = files
        .keys()
        .filter(|path| path.starts_with("pages/page/main/card"))
        .collect();
    assert_eq!(frames.len(), 3, "{:?}", files.keys());
    for path in frames {
        let name = path.strip_prefix("pages/page/main/").unwrap();
        assert!(in_parts.contains(&name), "{name}: {in_parts:?}");
    }
}

/// reader는 node 없이 나뉜 Frame `$ref`만 든 묶음 파일을 읽습니다. 묶음 파일의 Frame `$ref` 대상 root는 묶음 `parent`의
/// 자식(또는 그 묶음 안 node의 자식)이어야 합니다.
#[test]
fn part_files_may_hold_only_split_frame_refs() {
    let view_path = "pages/page/main.stellar.yaml";
    let part_path = "pages/page/main/main-root.part-000000000000.stellar.yaml";
    // Frame `card`의 `$ref`를 View 파일에서 빼 `parent`가 `owner`인 묶음 파일로 옮깁니다.
    let move_into_part = |files: &BTreeMap<String, String>, owner: StableId| {
        let card = files
            .keys()
            .find_map(|path| path.strip_prefix("pages/page/main/card"))
            .map(|rest| format!("card{rest}"))
            .unwrap();
        let mut moved = files.clone();
        let view = files[view_path].replacen(
            &format!("\"$ref\": \"main/{card}\""),
            "\"$ref\": \"main/main-root.part-000000000000.stellar.yaml\"",
            1,
        );
        assert_ne!(view, files[view_path]);
        moved.insert(view_path.into(), view);
        moved.insert(
            part_path.into(),
            format!(
                "format: stellar-part\nschema_version: \"4\"\nparent: \"{owner}\"\nnodes:\n  -\n    \
                 \"$ref\": \"{card}\"\n"
            ),
        );
        moved
    };
    let doc = big_frame(
        Doc::new("Page").view(sid(10), "Main", sid(11)),
        sid(12),
        sid(11),
        0,
    );
    let files = round_trip(doc.model());
    let decoded = decode(&move_into_part(&files, sid(11))).unwrap();
    assert_eq!(
        decoded.semantic_key().unwrap(),
        project(doc.model()).semantic_key().unwrap()
    );
    // Frame의 부모가 묶음 `parent`가 아니면(View 파일의 다른 node) 거부합니다. 부모는 나뉘지 않게 Fragment입니다.
    let nested = big_frame(
        Doc::new("Page").view(sid(10), "Main", sid(11)).node(
            sid(13),
            sid(11),
            "Holder",
            NodePayload::Fragment(FragmentPayload),
        ),
        sid(12),
        sid(13),
        0,
    );
    let files = round_trip(nested.model());
    let error = decode(&move_into_part(&files, sid(11)))
        .unwrap_err()
        .to_string();
    assert!(error.contains("부모"), "{error}");
}

/// `$ref`를 문서 깊이 상한(64) + 1보다 깊게 따라가야 하는 원본은 재귀하기 전에 거부합니다.
#[test]
fn reference_chains_deeper_than_the_document_depth_are_rejected() {
    let doc =
        Doc::new("Page")
            .view(sid(10), "Main", sid(11))
            .node(sid(12), sid(11), "Child", frame());
    let files = encode(&project(doc.model())).unwrap().files;
    let view_path = "pages/page/main.stellar.yaml";
    let view = files[view_path].clone();
    let child = format!("    id: \"{}\"\n", sid(12));
    let start = view.find(&child).unwrap() - "  -\n".len();
    let item = view[start..].to_owned();
    let mut chain = files.clone();
    chain.insert(
        view_path.into(),
        format!(
            "{}  -\n    \"$ref\": main/c1.stellar.yaml\n",
            &view[..start]
        ),
    );
    let depth = 80;
    for level in 1..=depth {
        let (id, parent) = (
            sid(1_000 + level),
            if level == 1 {
                sid(11)
            } else {
                sid(999 + level)
            },
        );
        let node = item
            .replacen(&child, &format!("    id: \"{id}\"\n"), 1)
            .replacen(
                &format!("    parent: \"{}\"\n", sid(11)),
                &format!("    parent: \"{parent}\"\n"),
                1,
            );
        let next = if level < depth {
            format!("  -\n    \"$ref\": c{}.stellar.yaml\n", level + 1)
        } else {
            String::new()
        };
        chain.insert(
            format!("pages/page/main/c{level}.stellar.yaml"),
            format!(
                "format: stellar-frame\nschema_version: \"4\"\nframe: \"{id}\"\nnodes:\n{node}{next}"
            ),
        );
    }
    let error = decode(&chain).unwrap_err().to_string();
    assert!(error.contains("$ref를"), "{error}");
}

/// 이름이 ASCII가 아닌 페이지·View 파일은 처음부터 StableId 접미사가 붙습니다. 그래서 다른 View를 더해도 기존 파일
/// 이름이 바뀌지 않고, 두 브랜치가 각각 더한 View는 다른 파일입니다(지적 S04).
#[test]
fn non_ascii_view_names_get_stable_distinct_paths() {
    let base = || Doc::new("홈").view(sid(10), "Main", sid(11));
    let view_paths = |files: &BTreeMap<String, String>| -> Vec<String> {
        files
            .keys()
            .filter(|path| path.starts_with("pages/") && path.matches('/').count() == 2)
            .cloned()
            .collect()
    };
    let settings = round_trip(base().view(sid(20), "설정", sid(21)).model());
    let list = round_trip(base().view(sid(30), "목록", sid(31)).model());
    let both = round_trip(
        base()
            .view(sid(20), "설정", sid(21))
            .view(sid(30), "목록", sid(31))
            .model(),
    );
    let (settings, list, both) = (view_paths(&settings), view_paths(&list), view_paths(&both));
    assert_eq!(settings.len(), 2);
    let added_a: Vec<&String> = settings
        .iter()
        .filter(|p| !p.ends_with("main.stellar.yaml"))
        .collect();
    let added_b: Vec<&String> = list
        .iter()
        .filter(|p| !p.ends_with("main.stellar.yaml"))
        .collect();
    assert_ne!(added_a, added_b, "두 브랜치의 View 파일이 같은 경로");
    // 둘을 함께 더해도 각자의 경로가 그대로입니다.
    assert!(
        both.contains(added_a[0]) && both.contains(added_b[0]),
        "{both:?}"
    );
    // 페이지 폴더도 ASCII가 아니어서 접미사가 붙습니다.
    assert!(!added_a[0].starts_with("pages/page/"), "{added_a:?}");
}

fn git(repo: &Path, args: &[&str]) -> std::process::Output {
    Command::new("git")
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .env("GIT_CONFIG_GLOBAL", "/dev/null")
        .args([
            "-c",
            "user.name=Fixture",
            "-c",
            "user.email=fixture@example.invalid",
            "-c",
            "commit.gpgsign=false",
            "-c",
            "core.hooksPath=/dev/null",
        ])
        .args(args)
        .current_dir(repo)
        .output()
        .unwrap()
}

fn git_ok(repo: &Path, args: &[&str]) -> String {
    let out = git(repo, args);
    assert!(
        out.status.success(),
        "{args:?}: {}{}",
        String::from_utf8_lossy(&out.stdout),
        String::from_utf8_lossy(&out.stderr)
    );
    String::from_utf8(out.stdout).unwrap()
}

/// 두 브랜치가 같은 페이지에 한국어 이름 View를 하나씩 더해 병합하면, View 파일은 충돌 없이 둘 다 들어오고 문서
/// 파일의 View 목록만 충돌합니다. 그 충돌을 한쪽으로 풀면 참조하지 않은 View 파일이 남아 원본 읽기가 거부합니다(한
/// View가 소리 없이 사라지지 않음).
#[test]
fn merging_two_branches_that_add_korean_views_never_loses_one_silently() {
    if Command::new("git").arg("--version").output().is_err() {
        return;
    }
    let dir = TempDir::new("layout-git-views");
    let repo = dir.path.join("repo");
    std::fs::create_dir_all(&repo).unwrap();
    let base = || Doc::new("Page 1").view(sid(10), "View 1", sid(11));
    let write = |doc: Doc| {
        let files = encode(&project(doc.model())).unwrap().files;
        let design = repo.join("design");
        let _ = std::fs::remove_dir_all(&design);
        for (path, text) in files {
            let path = design.join(path);
            std::fs::create_dir_all(path.parent().unwrap()).unwrap();
            std::fs::write(path, text).unwrap();
        }
    };
    write(base());
    git_ok(&repo, &["init", "-q", "-b", "main"]);
    git_ok(&repo, &["add", "-A"]);
    git_ok(&repo, &["commit", "-qm", "base"]);
    for (branch, name, view, root) in [("a", "설정", 20, 21), ("b", "목록", 30, 31)] {
        git_ok(&repo, &["switch", "-qc", branch, "main"]);
        write(base().view(sid(view), name, sid(root)));
        git_ok(&repo, &["add", "-A"]);
        git_ok(&repo, &["commit", "-qm", branch]);
    }
    git_ok(&repo, &["switch", "-q", "a"]);
    let merged = git(&repo, &["merge", "--no-edit", "b"]);
    let unmerged = git_ok(&repo, &["diff", "--name-only", "--diff-filter=U"]);
    assert!(
        merged.status.success() || unmerged.trim() == "design/document.stellar.yaml",
        "View 파일끼리 충돌하면 안 됩니다: {unmerged}"
    );
    if !merged.status.success() {
        git_ok(
            &repo,
            &["checkout", "--ours", "design/document.stellar.yaml"],
        );
        let files = read_dir(&repo.join("design")).unwrap();
        let error = decode(&files).unwrap_err().to_string();
        assert!(error.contains("참조하지 않은 파일"), "{error}");
    }
}

/// 쓰기는 읽기와 같은 파일 수 한도를 지킵니다. 넘으면 폴더를 만들기 전에 거부합니다.
#[test]
fn write_new_refuses_more_files_than_the_reader_accepts() {
    let dir = TempDir::new("layout-write-limit");
    let design = dir.path.join("design");
    let files: BTreeMap<String, String> = (0..=MAX_PROJECT_FILES)
        .map(|n| (format!("tokens/t{n}.stellar.yaml"), String::new()))
        .collect();
    let encoded = EncodedProject {
        files,
        spans: Default::default(),
    };
    let error = write_new(&design, &encoded).unwrap_err().to_string();
    assert!(error.contains("파일 수"), "{error}");
    assert!(!design.exists(), "아무것도 쓰지 않습니다");
}

/// 원본 저장(commit_files)은 디스크에 남을 다른 원본 파일(기본값 세트 등 읽기가 세는 파일)까지 더해 전체 크기 한도를
/// 넘으면 아무것도 쓰지 않고 거부합니다. 같은 폴더를 읽으면 남은 예산이 아니라 전체 한도를 넘었다고 알리고, 목록 순서로
/// 한도를 처음 넘긴 파일 위치와 `file-too-large` code(Invalid)를 붙입니다(ADR-0149 결정 5).
#[test]
fn saving_past_the_total_read_limit_is_refused_and_reading_names_the_limit() {
    let dir = TempDir::new("layout-total-limit");
    let root = dir.path.as_path();
    let filler = root.join("design/style-defaults");
    std::fs::create_dir_all(filler.join("x")).unwrap();
    // 1 MiB sparse 파일로 `x/` 안에서 전체 한도를 정확히 채우고(디스크를 거의 쓰지 않음), 옆의 `x.stellar.yaml` 1 byte가
    // 한도를 넘깁니다. 목록은 폴더마다 이름순이고 하위 폴더는 그 이름 자리에서 먼저 훑으므로 `x/` 안 파일이 먼저입니다.
    let count = MAX_PROJECT_BYTES / MAX_INPUT_BYTES as u64;
    for n in 0..count {
        let file = std::fs::File::create(filler.join(format!("x/f{n:04}.stellar.yaml"))).unwrap();
        file.set_len(MAX_INPUT_BYTES as u64).unwrap();
    }
    std::fs::write(filler.join("x.stellar.yaml"), "x").unwrap();
    let doc = Doc::new("Page").view(sid(10), "Main", sid(11));
    let files = encode(&project(doc.model())).unwrap().files;
    let error = commit_files(root, &SourceBase::default(), &files)
        .unwrap_err()
        .to_string();
    assert!(error.contains("전체"), "{error}");
    assert!(!root.join("design/document.stellar.yaml").exists());
    let error = read_dir(&root.join("design")).unwrap_err();
    assert!(error.to_string().contains("전체"), "{error}");
    assert!(
        matches!(error.cause(), TextSourceError::Invalid(_)),
        "{error}"
    );
    let at = error.location().unwrap();
    assert_eq!(
        (at.path.as_str(), at.line, at.code),
        (
            "style-defaults/x.stellar.yaml",
            None,
            Some("file-too-large")
        )
    );
}

/// 앱 창 자동 저장·CLI·MCP·엔진 session이 모두 거치는 원본 저장(`plan_source_save` → `commit_source_plan`)도 쓴 뒤의
/// `design/`이 읽기 한도를 넘으면 아무것도 쓰지 않고 거부합니다(ADR-0148). 디스크에 남는 다른 원본 파일(기본값 세트·
/// 이번 저장이 다루지 않는 컴포넌트 파일)까지 셉니다. 전체 크기(512 MiB)·파일 수(32,768개)·컴포넌트 몫(64 MiB)을 각각
/// 넘깁니다. 디스크 목록을 읽지 못하면 원본으로 쓸 수 없는 의미(Encode)가 아니라 쓰기 실패(journal I/O)입니다.
#[test]
fn source_saves_past_the_read_limits_are_refused_before_writing() {
    let doc = Doc::new("Page").view(sid(10), "Main", sid(11));
    let model = doc.model();
    let records = model.to_records().unwrap();
    let context = model.context().live(&model);
    let images = BTreeMap::new();
    // 문서 밖 의미(컴포넌트·token)는 다루지 않는 저장(앱 창·CLI·MCP와 같음).
    let save = |root: &Path| {
        let plan = plan_source_save(
            &SourceBase::default(),
            None,
            Some(&DocumentSave {
                records: &records,
                context: &context,
                library: None,
                images: &images,
                before: None,
            }),
            None,
            SourceTexts::Disk(root),
        )
        .unwrap();
        assert!(plan.writes >= 3, "{}", plan.writes);
        commit_source_plan(root, &plan)
    };
    let refused = |root: &Path, expected: &str| {
        match save(root) {
            Err(SourceCommitError::Encode(error)) => {
                assert!(error.to_string().contains(expected), "{error}")
            }
            other => panic!("{expected}: 거부되어야 합니다: {other:?}"),
        }
        assert!(!root.join(DESIGN_DIR).join("document.stellar.yaml").exists());
    };

    // 전체 크기: 기본값 세트 폴더의 1 MiB sparse 파일로 한도를 정확히 채웁니다.
    let dir = TempDir::new("layout-plan-total-limit");
    let filler = dir.path.join(DESIGN_DIR).join("style-defaults");
    std::fs::create_dir_all(&filler).unwrap();
    for n in 0..MAX_PROJECT_BYTES / MAX_INPUT_BYTES as u64 {
        let file = std::fs::File::create(filler.join(format!("f{n:04}.stellar.yaml"))).unwrap();
        file.set_len(MAX_INPUT_BYTES as u64).unwrap();
    }
    refused(&dir.path, "전체 상한");

    // 파일 수: 빈 기본값 세트 파일로 한도보다 하나 적게 채웁니다. 저장은 파일 셋 이상을 씁니다.
    let dir = TempDir::new("layout-plan-file-limit");
    let filler = dir.path.join(DESIGN_DIR).join("style-defaults");
    std::fs::create_dir_all(&filler).unwrap();
    for n in 0..MAX_PROJECT_FILES - 1 {
        std::fs::File::create(filler.join(format!("f{n:05}.stellar.yaml"))).unwrap();
    }
    refused(&dir.path, "파일 수");

    // 컴포넌트 몫: 이 저장이 다루지 않는 컴포넌트 파일이 이미 64 MiB를 넘습니다.
    let dir = TempDir::new("layout-plan-component-limit");
    let components = dir.path.join(DESIGN_DIR).join("components");
    std::fs::create_dir_all(&components).unwrap();
    for n in 0..=MAX_COMPONENT_BYTES / MAX_INPUT_BYTES as u64 {
        let file =
            std::fs::File::create(components.join(format!("c{n:03}-000000000000.stellar.yaml")))
                .unwrap();
        file.set_len(MAX_INPUT_BYTES as u64).unwrap();
    }
    refused(&dir.path, "컴포넌트 상한");

    // 같은 폴더에서 한도 안이면 씁니다(위 거부가 한도 때문임을 확인).
    let dir = TempDir::new("layout-plan-within-limit");
    let commit = save(&dir.path).unwrap();
    assert!(commit.written >= 3);
    assert!(dir
        .path
        .join(DESIGN_DIR)
        .join("document.stellar.yaml")
        .exists());

    // 목록을 읽지 못한 폴더: I/O 쓰기 실패로 분류하고 아무것도 쓰지 않습니다.
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let dir = TempDir::new("layout-plan-unlistable");
        let closed = dir.path.join(DESIGN_DIR).join("style-defaults");
        std::fs::create_dir_all(&closed).unwrap();
        std::fs::set_permissions(&closed, std::fs::Permissions::from_mode(0o000)).unwrap();
        let result = save(&dir.path);
        std::fs::set_permissions(&closed, std::fs::Permissions::from_mode(0o755)).unwrap();
        // 권한을 무시하는 실행(root)에서는 목록을 읽으므로 저장이 성공합니다.
        if std::fs::read_dir(&closed).is_ok() && result.is_ok() {
            return;
        }
        match result {
            Err(SourceCommitError::Journal(stellar_storage::journal::JournalError::Io {
                path,
                ..
            })) => assert!(path.ends_with("style-defaults"), "{}", path.display()),
            other => panic!("I/O 쓰기 실패여야 합니다: {other:?}"),
        }
        assert!(!dir
            .path
            .join(DESIGN_DIR)
            .join("document.stellar.yaml")
            .exists());
    }
}

/// 컴포넌트 원본만 읽는 경로(병합 적용, HEAD 컴포넌트 라이브러리, 원본 없는 변환)의 한도(`components/` 바로 아래 파일
/// 4,096개·64 MiB)도 읽기와 쓰기가 함께 검사합니다. 전체 한도(512 MiB) 안이어도 컴포넌트 몫이 넘으면 저장하지 않고 열지
/// 않습니다. 정확히 상한이면 통과합니다(ADR-0148 결정 4).
#[test]
fn component_sources_past_the_component_reader_limit_are_refused() {
    let dir = TempDir::new("layout-component-limit");
    let design = dir.path.join("design");
    let components = design.join("components");
    std::fs::create_dir_all(&components).unwrap();
    // 1 MiB sparse 파일로 컴포넌트 한도를 1 MiB 넘깁니다(전체 한도보다는 훨씬 작음).
    let count = MAX_COMPONENT_BYTES / MAX_INPUT_BYTES as u64 + 1;
    for n in 0..count {
        let file =
            std::fs::File::create(components.join(format!("c{n:03}-000000000000.stellar.yaml")))
                .unwrap();
        file.set_len(MAX_INPUT_BYTES as u64).unwrap();
    }
    let none = BTreeSet::new();
    let error = check_write(&design, &BTreeMap::new(), &none)
        .unwrap_err()
        .to_string();
    assert!(error.contains("컴포넌트 상한"), "{error}");
    let error = read_dir(&design).unwrap_err();
    assert!(error.to_string().contains("컴포넌트 상한"), "{error}");
    assert!(
        matches!(error.cause(), TextSourceError::Invalid(_)),
        "{error}"
    );
    let at = error.location().unwrap();
    assert_eq!(
        (at.path.as_str(), at.code),
        (
            format!("components/c{:03}-000000000000.stellar.yaml", count - 1).as_str(),
            Some("file-too-large")
        )
    );
    // 이번 저장이 하나를 지우면 정확히 64 MiB라 통과합니다.
    let removed = BTreeSet::from(["components/c000-000000000000.stellar.yaml".to_owned()]);
    let size = check_write(&design, &BTreeMap::new(), &removed).unwrap();
    assert_eq!(size.component_bytes, MAX_COMPONENT_BYTES);
    // 다른 폴더의 파일과 `components/` 아래 폴더의 파일은 컴포넌트 몫에 넣지 않습니다.
    let elsewhere: BTreeMap<String, String> =
        ["tokens/c.stellar.yaml", "components/nested/c.stellar.yaml"]
            .into_iter()
            .map(|path| (path.to_owned(), "x".repeat(10)))
            .collect();
    let size = check_write(&design, &elsewhere, &removed).unwrap();
    assert_eq!(
        (size.component_files, size.component_bytes),
        (count as usize - 1, MAX_COMPONENT_BYTES)
    );
    // 파일 수: 새로 쓸 컴포넌트 파일이 4,096개를 넘으면 거부합니다.
    let files: BTreeMap<String, String> = (0..=MAX_COMPONENT_FILES)
        .map(|n| (format!("components/c{n}.stellar.yaml"), String::new()))
        .collect();
    let error = check_write(&dir.path.join("absent"), &files, &none)
        .unwrap_err()
        .to_string();
    assert!(
        error.contains("컴포넌트 원본(components/) 파일 수"),
        "{error}"
    );
}

/// 한 부모 아래 하위 tree가 64 KiB 이상인 Frame 자식이 수천 개인 문서(Frame마다 약 75 KB)가 저장되고 다시 읽히는지
/// 실측합니다. 나뉜 Frame의 `$ref`가 부모 파일에만 들어가면 `$ref` 한 줄을 256 bytes로 어림한 몫이 약 4,088개에서 파일
/// 상한을 넘어 저장을 거부했습니다(ADR-0147 결정 2). 6,850개는 전체 한도(512 MiB) 바로 아래입니다. 300 MB가 넘는
/// 원본이라 기본 시험에서는 빼고 release로 실행합니다.
///
/// ```text
/// cargo test -p stellar-project --release --test text_project_layout measure_many_split_frames_under_one_parent -- --ignored --nocapture
/// ```
#[test]
#[ignore = "실측(release로 실행)"]
fn measure_many_split_frames_under_one_parent() {
    for count in [4_080_u64, 4_100, 6_850] {
        let mut doc = Doc::new("Page").view(sid(10), "Main", sid(11));
        for n in 0..count {
            doc = big_frame(doc, sid(1_000_000 + n), sid(11), n);
        }
        let project = project(doc.model());
        let started = std::time::Instant::now();
        let result = encode(&project);
        let encode_ms = started.elapsed().as_secs_f64() * 1_000.0;
        match result {
            Ok(encoded) => {
                let bytes: usize = encoded.files.values().map(String::len).sum();
                let largest = encoded.files.values().map(String::len).max().unwrap();
                let started = std::time::Instant::now();
                let decoded = decode(&encoded.files).unwrap();
                let decode_ms = started.elapsed().as_secs_f64() * 1_000.0;
                assert_eq!(
                    decoded.semantic_key().unwrap(),
                    project.semantic_key().unwrap()
                );
                println!(
                    "frames={count}: OK files={} bytes={bytes} ({:.1}% of limit) largest={largest} \
                     encode={encode_ms:.0}ms decode={decode_ms:.0}ms",
                    encoded.files.len(),
                    bytes as f64 * 100.0 / MAX_PROJECT_BYTES as f64
                );
            }
            Err(error) => println!("frames={count}: ERR {error}"),
        }
    }
}

/// 부모 몫이 파일 한 개 크기 경계를 넘을 때 옮겨지는 양을 실측합니다. View root 아래 Rectangle을 하나씩 늘려 묶음
/// 파일이 처음 생기는 곳에서 파일 수와 바뀐 파일·줄 수를 찍습니다(ADR-0147 Consequences). 기본 시험에서는 빼고 release로
/// 실행합니다.
///
/// ```text
/// cargo test -p stellar-project --release --test text_project_layout measure_part_threshold_crossing -- --ignored --nocapture
/// ```
#[test]
#[ignore = "실측(release로 실행)"]
fn measure_part_threshold_crossing() {
    let build = |count: u64| {
        let mut doc = Doc::new("Page").view(sid(10), "Main", sid(11));
        for n in 0..count {
            doc = doc.node_at(
                sid(100_000 + n),
                sid(11),
                &format!("r{n:05}"),
                rectangle(),
                n,
            );
        }
        round_trip(doc.model())
    };
    let mut before = build(2_000);
    for count in 2_001..3_000 {
        let after = build(count);
        if after.len() != before.len() {
            let (paths, lines) = changes(&before, &after);
            let moved: usize = after
                .iter()
                .filter(|(path, _)| path.contains(".part-"))
                .map(|(_, text)| text.len())
                .sum();
            println!(
                "children {} -> {count}: files {} -> {}, changed files={} changed lines={lines}, part bytes={moved}",
                count - 1,
                before.len(),
                after.len(),
                paths.len()
            );
            return;
        }
        before = after;
    }
    panic!("3,000개까지 묶음 파일이 생기지 않았습니다");
}

/// 분할 계획 비용 실측(지적 P05·I07). View 하나에 node를 몰아 넣은 문서(root 아래 Frame 묶음, 묶음마다 Frame 249개)의
/// encode·decode 시간을 잽니다. 기본 시험에서는 빼고 release로 실행합니다.
///
/// ```text
/// cargo test -p stellar-project --release --test text_project_layout measure_encode_scaling -- --ignored --nocapture
/// ```
#[test]
#[ignore = "실측(release로 실행)"]
fn measure_encode_scaling() {
    for nodes in [12_500_u64, 25_000, 50_000, 100_000] {
        let groups = nodes / 250;
        let mut doc = Doc::new("Page").view(sid(10), "Main", sid(11));
        for group in 0..groups {
            let id = sid(1_000 + group);
            doc = doc.node(id, sid(11), &format!("n{group}"), frame());
            for child in 0..249 {
                doc = doc.node(
                    sid(10_000_000 + group * 1_000 + child),
                    id,
                    &format!("n{group}-{child}"),
                    frame(),
                );
            }
        }
        let project = project(doc.model());
        let started = std::time::Instant::now();
        let encoded = encode(&project).unwrap();
        let encode_ms = started.elapsed().as_secs_f64() * 1_000.0;
        let started = std::time::Instant::now();
        decode(&encoded.files).unwrap();
        let decode_ms = started.elapsed().as_secs_f64() * 1_000.0;
        let bytes: usize = encoded.files.values().map(String::len).sum();
        println!(
            "nodes={} files={} bytes={bytes} encode={encode_ms:.0}ms decode={decode_ms:.0}ms",
            project.document.node_count(),
            encoded.files.len()
        );
    }
}

/// 성능 계약 규모(활성 문서 200,000 node, 아키텍처 §5.3)의 원본이 쓰기·읽기 한도 안에 드는지 실측합니다(ADR-0148).
/// 기본 node 가운데 가장 큰 Frame만으로 만든 문서와 Rectangle 묶음 문서를 디스크에 쓰고 다시 읽습니다. 기본 시험에서는
/// 빼고 release로 실행합니다.
///
/// ```text
/// cargo test -p stellar-project --release --test text_project_layout measure_two_hundred_thousand_nodes -- --ignored --nocapture
/// ```
#[test]
#[ignore = "실측(release로 실행)"]
fn measure_two_hundred_thousand_nodes() {
    for (label, groups, per, leaf) in [
        ("frames", 800_u64, 249_u64, frame as fn() -> NodePayload),
        ("rectangles", 400, 499, rectangle as fn() -> NodePayload),
    ] {
        let mut doc = Doc::new("Page").view(sid(10), "Main", sid(11));
        for group in 0..groups {
            let id = sid(1_000 + group);
            doc = doc.node(id, sid(11), &format!("Group {group}"), frame());
            for child in 0..per {
                doc = doc.node(
                    sid(10_000_000 + group * 1_000 + child),
                    id,
                    &format!("Item {child}"),
                    leaf(),
                );
            }
        }
        let project = project(doc.model());
        let nodes = project.document.node_count();
        let started = std::time::Instant::now();
        let encoded = encode(&project).unwrap();
        let encode_ms = started.elapsed().as_secs_f64() * 1_000.0;
        let bytes: usize = encoded.files.values().map(String::len).sum();
        let dir = TempDir::new("layout-200k");
        let design = dir.path.join("design");
        write_new(&design, &encoded).unwrap();
        let started = std::time::Instant::now();
        let files = read_dir(&design).unwrap();
        let read_ms = started.elapsed().as_secs_f64() * 1_000.0;
        let started = std::time::Instant::now();
        decode(&files).unwrap();
        let decode_ms = started.elapsed().as_secs_f64() * 1_000.0;
        assert!(bytes as u64 <= MAX_PROJECT_BYTES && files.len() <= MAX_PROJECT_FILES);
        println!(
            "{label}: nodes={nodes} files={} bytes={bytes} ({:.1}% of limit) encode={encode_ms:.0}ms \
             read_dir={read_ms:.0}ms decode={decode_ms:.0}ms",
            files.len(),
            bytes as f64 * 100.0 / MAX_PROJECT_BYTES as f64
        );
    }
}
