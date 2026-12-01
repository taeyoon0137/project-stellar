//! 다중 파일 원본의 증분 인코딩(ADR-0150 결정 1·2).
//!
//! [`super::project::encode`]의 본체입니다. 프로젝트 의미를 파일 단위로 렌더링하고, 렌더링한 파일마다 다시 읽어 그
//! 파일이 담은 의미가 입력과 같은지 확인합니다(손실 저장 없음). 확인은 파일 하나씩 하므로 같은 텍스트를 두 번 해석하지
//! 않습니다.
//!
//! 직전 인코딩의 기준([`EncodeBase`]: 그때의 문서 레코드와 [`LayoutRecord`])이 있으면, 의미가 그대로인 파일은 렌더링하지
//! 않고 [`FileOutput::Unchanged`]로 둡니다. 판정은 다음과 같습니다.
//!
//! - node 입력(레코드·modifier stack·layout·가이드)이 기준과 같으면 "그대로인 node"입니다. 그대로인 node의 크기 추정은
//!   기준 기록의 값을 씁니다.
//! - View의 머리(이름·root·변수·Variant·파일 경로)가 같고 그 View tree 안에 바뀌거나 지운 node가 없으면 View 전체가
//!   그대로입니다. 분할 계획도 다시 계산하지 않습니다.
//! - 바뀐 View는 분할 계획을 새로 세운 뒤 파일마다 기준과 비교합니다. 경로·담은 node 집합·`$ref` 목록·머리가 같고 담은
//!   node가 모두 그대로이면 그 파일은 그대로입니다.
//! - 위 두 비교는 View의 분할 계획이 그 View tree만으로 정해질 때만 맞습니다. 그런데 분할 계획 함수
//!   ([`ViewLayout::splits`])는 직계 자식이 [`SPLIT_CHILD_THRESHOLD`]를 넘는 Frame을 문서 전체에서 골라 출발합니다.
//!   그래서 그런 Frame이 View tree 밖에 하나라도 있으면 그 View의 계획은 다른 View의 편집에 따라 달라집니다. 그 View는
//!   기록과 비교하지 않고 전체 인코딩과 같이 계획을 새로 세워 모든 파일을 렌더링합니다. 지금의 분할 계획 함수에서는 그
//!   계획이 tree 밖 Frame의 파일을 담으므로 끝의 파일 사이 확인이 거부합니다(전체 인코딩과 같은 판정).
//!
//! 렌더링한 파일의 bytes는 기준 없이 전체를 인코딩한 결과와 같고, 그대로 둔 파일은 기준 인코딩의 bytes와 같습니다(같은
//! 입력의 같은 함수). 그대로 둔 View·파일의 구성도 전체 인코딩의 구성과 같으므로 끝의 확인도 같은 판정을 냅니다. 그래서
//! 같은 입력이면 증분 결과는 전체 인코딩과 판정(성공·거부와 그 이유)이 같고, 성공하면 byte 단위로 같습니다. 조건은
//! 둘입니다. 기준 레코드와 기록이 같은 인코더 판의 같은 인코딩에서 나온 짝이어야 하고(호출자 책임,
//! [`crate::document_io::session`]), View의 분할 계획이 그 View tree와 위 출발 집합만으로 정해져야 합니다. 분할 계획
//! 함수가 다른 입력을 보게 바뀌면 위 비교 조건도 함께 고칩니다. 지금 규칙은
//! `incremental_tests::the_split_plan_seeds_from_the_whole_document`가 고정합니다. 기록이 그 View tree 밖의 Frame을
//! 나눈다고 적고 있으면 그 View의 기록도 쓰지 않고 분할 계획을 새로 세웁니다.
//!
//! 끝에서 파일 사이 규칙을 확인합니다([`verify_file_graph`], ADR-0150 결정 2). View마다 View 파일에서 `$ref`로 닿는
//! 파일 집합이 그 View의 결과 파일 집합(렌더링한 파일과 그대로 둔 파일)과 같아야 하고, 모든 node가 정확히 한 파일에
//! 있어야 하며, 파일 root가 아닌 node의 부모는 같은 파일에, 하위 파일 root의 부모는 참조한 파일에 있어야 합니다. 그대로
//! 둔 파일의 구성은 기준 기록과 기준 레코드로 셉니다. 어기면 reader가 거부할 배치이므로 아무것도 쓰지 않고 거부합니다.
//!
//! 컴포넌트·token set([`ProjectInput::library`])을 주지 않으면 그 파일(`components/`·`interfaces/`·`tokens/`)은 이
//! 인코딩이 다루지 않습니다([`EncodedFiles::owns`]). 저장은 그 파일을 디스크 그대로 둡니다.

use std::collections::{BTreeMap, BTreeSet, HashMap};

use stellar_assets::record::AssetRecord;
use stellar_core_types::ids::StableId;
use stellar_document::component::definition::ComponentLibrary;
use stellar_document::context::set::ContextSet;
use stellar_document::definitions::ViewDefinition;
use stellar_document::guides::NodeGuides;
use stellar_document::layout_record::LayoutRecord as NodeLayout;
use stellar_document::modifier::ModifierStack;
use stellar_document::records::{DocumentRecords, NodePayload, NodeRecord};
use stellar_document::validate::validate_document;
use stellar_document::view_variant::commands::ViewVariantModel;

use super::super::component_source::ComponentSource;
use super::super::text_codec::{fields, mapping, scalar};
use super::super::text_source::TextSourceError;
use super::catalog::{self, AssetCatalog, CATALOG_PATH};
use super::context::{self, CONTEXT_PATH};
use super::css::{self, invalid, unsupported};
use super::project::{
    decode_library, get, header, join, line, parent_dir, parse_document_head, parse_frame_head,
    parse_view_head, resolve_ref, sequence, ViewLayout, DOCUMENT_PATH, EXT,
    MIN_SPLIT_SUBTREE_BYTES, REF, SPLIT_CHILD_THRESHOLD, SPLIT_FILE_BYTES,
};
use super::slug::unique_slugs;
use super::token::{self, TokenSetSource};
use super::{interface, node, VERSION};
use crate::yaml::loader::MAX_INPUT_BYTES;
use crate::yaml::writer::{write_canonical_item, write_canonical_pairs};
use crate::yaml::{load_restricted, write_canonical, WriteError, YamlValue};

/// 다시 읽은 의미가 입력과 다를 때의 이유(옛 전체 확인과 같은 문장).
const LOSSY: &str = "다중 파일 원본으로 정확히 복원할 수 없는 의미가 있습니다";

/// 인코더 판. 같은 입력의 인코딩 결과(파일 배치·이름·bytes)나 [`LayoutRecord`]의 뜻(분할 집합, node 크기 추정)이
/// 바뀌는 변경은 이 값을 올립니다: 분할 규칙, node·파일 writer 출력, 파일 이름 규칙, 크기 추정 방식. 저장 기록은
/// [`encoder_fingerprint`]가 같을 때만 증분 인코딩의 기준이 됩니다(ADR-0150 Compatibility). 출력이 바뀌면
/// `incremental_tests::the_encoder_revision_names_its_output`이 실패해 올릴 때를 알려 줍니다.
pub const ENCODER_REVISION: u32 = 1;

/// 저장 기록을 만든 인코더의 지문: 원본 쓰기 버전, [`ENCODER_REVISION`], 분할 상수. 저장 기록 파일이 이 값을 담고,
/// 읽을 때 지금 값과 다르면 기록 없음으로 봅니다([`crate::document_io::session::SourceLayout`]).
pub fn encoder_fingerprint() -> String {
    format!(
        "v{VERSION} r{ENCODER_REVISION} split-children {SPLIT_CHILD_THRESHOLD} split-file {SPLIT_FILE_BYTES} split-subtree {MIN_SPLIT_SUBTREE_BYTES}"
    )
}

/// 컴포넌트 정의와 token set.
#[derive(Debug, Clone, Copy)]
pub struct LibraryInput<'a> {
    /// 컴포넌트 정의(interface 포함).
    pub components: &'a ComponentLibrary,
    /// token set.
    pub token_sets: &'a [TokenSetSource],
}

/// 인코딩할 문서 하나와 문서 밖 의미.
#[derive(Debug, Clone, Copy)]
pub struct ProjectInput<'a> {
    /// 문서 레코드(순서 무관).
    pub records: &'a DocumentRecords,
    /// 영속 Component Context(살아 있는 요소).
    pub context: &'a ContextSet,
    /// 컴포넌트·token set. `None`이면 그 파일은 다루지 않습니다(모듈 문서).
    pub library: Option<LibraryInput<'a>>,
    /// catalog의 이미지 record.
    pub images: &'a BTreeMap<StableId, AssetRecord>,
}

/// View 하나의 분할 기록.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ViewSplits {
    /// View root Frame.
    pub root: StableId,
    /// 하위 파일로 나눈 Frame.
    pub splits: BTreeSet<StableId>,
}

/// 인코딩이 남기는 기록: View마다 분할 Frame과 node마다 크기 추정값. 다음 인코딩의 기준입니다.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct LayoutRecord {
    /// View StableId → 분할 기록.
    pub views: BTreeMap<StableId, ViewSplits>,
    /// node StableId → 크기 추정에 쓴 렌더링 길이(bytes).
    pub sizes: BTreeMap<StableId, u32>,
}

/// 증분 인코딩의 기준: 직전 인코딩의 문서 레코드와 그 기록(같은 인코딩에서 나온 짝).
#[derive(Debug, Clone, Copy)]
pub struct EncodeBase<'a> {
    /// 직전 인코딩의 문서 레코드.
    pub records: &'a DocumentRecords,
    /// 직전 인코딩의 기록.
    pub layout: &'a LayoutRecord,
}

/// 결과 파일 하나.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum FileOutput {
    /// 새로 렌더링하고 다시 읽어 확인한 텍스트.
    Rendered(String),
    /// 기준 인코딩과 같은 bytes(렌더링하지 않음).
    Unchanged,
}

/// 인코딩 결과.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EncodedFiles {
    /// `design/` 기준 경로 → 결과.
    pub files: BTreeMap<String, FileOutput>,
    /// 다음 인코딩의 기준이 될 기록.
    pub layout: LayoutRecord,
    /// 컴포넌트·token set 파일도 다뤘는지([`ProjectInput::library`]).
    pub library: bool,
}

impl EncodedFiles {
    /// 이 인코딩이 다루는 경로인지. 다루는 경로 가운데 결과에 없는 디스크 파일은 저장이 지웁니다.
    pub fn owns(&self, path: &str) -> bool {
        path == DOCUMENT_PATH
            || path == CATALOG_PATH
            || path == CONTEXT_PATH
            || path.starts_with("pages/")
            || (self.library && is_library_file(path))
    }

    /// 모든 파일을 렌더링한 결과(기준 없는 인코딩)의 파일 집합. 그대로 둔 파일이 있으면 오류입니다.
    pub fn into_rendered(self) -> Result<BTreeMap<String, String>, TextSourceError> {
        self.files
            .into_iter()
            .map(|(path, output)| match output {
                FileOutput::Rendered(text) => Ok((path, text)),
                FileOutput::Unchanged => Err(invalid(format!(
                    "기준 없는 인코딩에 렌더링하지 않은 파일이 있습니다: {path}"
                ))),
            })
            .collect()
    }
}

/// 컴포넌트·interface·token set 파일 경로인지(`design/` 기준).
pub fn is_library_file(path: &str) -> bool {
    path.starts_with("components/")
        || path.starts_with("tokens/")
        || interface::is_interface_path(path)
}

/// node 입력 표(레코드·stack·layout·가이드·자식 목록).
struct Index<'a> {
    by_id: BTreeMap<StableId, &'a NodeRecord>,
    stacks: BTreeMap<StableId, &'a ModifierStack>,
    layouts: BTreeMap<StableId, &'a NodeLayout>,
    guides: BTreeMap<StableId, &'a NodeGuides>,
    children: BTreeMap<StableId, Vec<StableId>>,
}

impl<'a> Index<'a> {
    fn of(records: &'a DocumentRecords) -> Index<'a> {
        let mut children: BTreeMap<StableId, Vec<StableId>> = BTreeMap::new();
        for record in &records.nodes {
            if let Some(parent) = record.parent {
                children.entry(parent).or_default().push(record.id);
            }
        }
        Index {
            by_id: records.nodes.iter().map(|r| (r.id, r)).collect(),
            stacks: records
                .modifier_stacks
                .iter()
                .map(|stack| (stack.node, stack))
                .collect(),
            layouts: records.layout_records.iter().map(|r| (r.node, r)).collect(),
            guides: records.node_guides.iter().map(|r| (r.owner(), r)).collect(),
            children,
        }
    }

    /// 두 표에서 `id`의 node 입력이 같은지.
    fn same_node(&self, other: &Index<'_>, id: StableId) -> bool {
        other.by_id.get(&id).copied() == self.by_id.get(&id).copied()
            && other.stacks.get(&id).copied() == self.stacks.get(&id).copied()
            && other.layouts.get(&id).copied() == self.layouts.get(&id).copied()
            && other.guides.get(&id).copied() == self.guides.get(&id).copied()
    }

    /// `id`가 속한 tree의 root(부모가 없는 node).
    fn root_of(&self, mut id: StableId) -> StableId {
        let mut steps = 0_usize;
        while let Some(parent) = self.by_id.get(&id).and_then(|record| record.parent) {
            id = parent;
            steps += 1;
            if steps > self.by_id.len() {
                break;
            }
        }
        id
    }
}

/// 문서 정의의 View마다 (View 파일 경로, 하위 파일 폴더).
fn view_paths(records: &DocumentRecords) -> BTreeMap<StableId, (String, String)> {
    let definition = &records.definition;
    let page_slugs = unique_slugs(
        definition.pages.iter().map(|p| (p.id, p.display_name())),
        "page",
    );
    let mut out = BTreeMap::new();
    for page in &definition.pages {
        let page_dir = join("pages", &page_slugs[&page.id]);
        let view_slugs = unique_slugs(page.views.iter().map(|v| (v.id, v.display_name())), "view");
        for view in &page.views {
            let slug = &view_slugs[&view.id];
            out.insert(
                view.id,
                (
                    join(&page_dir, &format!("{slug}{EXT}")),
                    join(&page_dir, slug),
                ),
            );
        }
    }
    out
}

/// View 파일 머리의 view mapping 항목.
fn view_fields(view: &ViewDefinition, variants: Option<&ViewVariantModel>) -> YamlValue {
    let mut view_fields = vec![
        (scalar("id"), line(css::id(view.id))),
        (scalar("display_name"), line(view.display_name())),
        (scalar("root_frame"), line(css::id(view.root_frame))),
    ];
    view_fields.extend(
        super::view_data::variant_fields(variants)
            .into_iter()
            .map(|(k, v)| (scalar(k), v)),
    );
    YamlValue::Mapping(view_fields)
}

/// View의 비어 있지 않은 변수·Variant model(빈 model은 파일에 쓰지 않으므로 없는 것과 같음).
fn variants_of(records: &DocumentRecords, view: StableId) -> Option<&ViewVariantModel> {
    records
        .view_variants
        .iter()
        .find(|m| m.variables().view() == view)
        .filter(|m| !m.variables().is_empty() || m.variants().next().is_some())
}

/// 파일 하나의 기대 의미(렌더링한 파일을 다시 읽어 비교).
struct FileExpect<'a> {
    path: &'a str,
    /// View 파일이면 View 정의와 변수·Variant, 하위 파일이면 `None`.
    view: Option<(&'a ViewDefinition, Option<&'a ViewVariantModel>)>,
    root: StableId,
    members: &'a [StableId],
    refs: &'a [String],
}

/// View·Frame 파일을 다시 읽어 담은 의미가 기대와 같은지 확인합니다. 해석 오류는 그대로, 의미 차이는 [`LOSSY`]입니다.
fn verify_nodes_file(
    text: &str,
    expect: &FileExpect<'_>,
    index: &Index<'_>,
) -> Result<(), TextSourceError> {
    let value = load_restricted(text).map_err(|e| invalid(format!("{}: {e}", expect.path)))?;
    let mut same = match expect.view {
        Some((view, variants)) => {
            let (parsed, parsed_variants) = parse_view_head(&value)?;
            parsed == *view && parsed_variants.as_ref() == variants
        }
        None => parse_frame_head(&value)? == expect.root,
    };
    let mut refs: Vec<&str> = Vec::new();
    let mut count = 0_usize;
    for item in sequence(&value, "nodes")? {
        if item.get(REF).is_some() {
            fields(item, &[REF])?;
            let target = get(item, REF)?;
            resolve_ref(expect.path, target)?;
            refs.push(target);
            continue;
        }
        if !refs.is_empty() {
            return Err(invalid("$ref 항목은 node 뒤에 씁니다"));
        }
        let ((record, stack, layout), guides) = node::parse_document_node(item)?;
        let Some(&id) = expect.members.get(count) else {
            return Err(unsupported(LOSSY));
        };
        count += 1;
        same = same
            && index.by_id.get(&id).is_some_and(|r| **r == record)
            && stack.as_ref()
                == index
                    .stacks
                    .get(&id)
                    .copied()
                    .filter(|s| !s.entries().is_empty())
            && layout.as_ref() == index.layouts.get(&id).copied().filter(|r| !r.is_empty())
            && guides.as_ref() == index.guides.get(&id).copied().filter(|g| !g.is_empty());
    }
    if !same
        || count != expect.members.len()
        || refs.len() != expect.refs.len()
        || refs.iter().zip(expect.refs).any(|(a, b)| *a != b.as_str())
    {
        return Err(unsupported(LOSSY));
    }
    Ok(())
}

/// 렌더링한 파일의 크기 상한(읽기 상한과 같음).
fn check_size(text: &str) -> Result<(), TextSourceError> {
    if text.len() > MAX_INPUT_BYTES {
        return Err(invalid(WriteError::OutputTooLarge { bytes: text.len() }));
    }
    Ok(())
}

/// 파일 사이 규칙 확인에 쓰는 파일 하나의 구성.
struct FileShape {
    /// 파일 root node.
    root: StableId,
    /// 담은 node(순서 무관).
    members: Vec<StableId>,
    /// `$ref`로 가리키는 파일(`design/` 기준 경로).
    refs: Vec<String>,
}

/// View 하나의 결과 파일: View 파일 경로와 경로마다 구성.
struct ViewShapes {
    view_path: String,
    files: BTreeMap<String, FileShape>,
}

/// `root` 파일이 담는 node와 바로 나뉜 하위 Frame(정렬하지 않음). `children`은 그 파일을 만든 레코드의 자식 표입니다.
fn file_shape(
    children: &BTreeMap<StableId, Vec<StableId>>,
    root: StableId,
    splits: &BTreeSet<StableId>,
) -> (Vec<StableId>, Vec<StableId>) {
    let mut members = Vec::new();
    let mut nested = Vec::new();
    let mut pending = vec![root];
    while let Some(id) = pending.pop() {
        members.push(id);
        for child in children.get(&id).into_iter().flatten() {
            if splits.contains(child) {
                nested.push(*child);
            } else {
                pending.push(*child);
            }
        }
    }
    (members, nested)
}

/// 결과에 파일 하나를 넣습니다. 같은 경로가 이미 있으면 두 파일이 한 경로를 다투므로 거부합니다.
fn put_file(
    files: &mut BTreeMap<String, FileOutput>,
    path: String,
    output: FileOutput,
) -> Result<(), TextSourceError> {
    if files.contains_key(&path) {
        return Err(unsupported(format!(
            "{LOSSY}: 같은 경로에 파일이 둘입니다: {path}"
        )));
    }
    files.insert(path, output);
    Ok(())
}

/// 파일 사이 규칙(모듈 문서, reader [`super::project::decode`]가 거부하는 배치): View마다 View 파일에서 `$ref`로 닿는
/// 파일이 그 View의 결과 파일과 정확히 같고 한 번씩만 닿으며, 모든 node가 정확히 한 파일에 있고, 파일 root가 아닌 node의
/// 부모는 같은 파일에, 하위 파일 root의 부모는 참조한 파일에, View root의 부모는 없어야 합니다. O(node)입니다.
fn verify_file_graph(
    views: &[ViewShapes],
    by_id: &BTreeMap<StableId, &NodeRecord>,
) -> Result<(), TextSourceError> {
    let fail = |what: String| Err(unsupported(format!("{LOSSY}: {what}")));
    let mut owner: HashMap<StableId, &str> = HashMap::with_capacity(by_id.len());
    // 파일 → 그 파일을 참조한 파일(View 파일은 `None`).
    let mut referrer: HashMap<&str, Option<&str>> = HashMap::new();
    for view in views {
        let mut reached = 0_usize;
        let mut pending: Vec<(&str, Option<&str>)> = vec![(view.view_path.as_str(), None)];
        while let Some((path, from)) = pending.pop() {
            let Some(shape) = view.files.get(path) else {
                return fail(format!("참조한 파일을 쓰지 않습니다: {path}"));
            };
            if referrer.insert(path, from).is_some() {
                return fail(format!("같은 파일을 두 번 참조합니다: {path}"));
            }
            reached += 1;
            for id in &shape.members {
                if !by_id.contains_key(id) {
                    return fail(format!("{path}: 문서에 없는 node {id}"));
                }
                if let Some(other) = owner.insert(*id, path) {
                    return fail(format!("node {id}가 두 파일에 있습니다: {other}, {path}"));
                }
            }
            pending.extend(
                shape
                    .refs
                    .iter()
                    .map(|target| (target.as_str(), Some(path))),
            );
        }
        if reached != view.files.len() {
            if let Some(unused) = view
                .files
                .keys()
                .find(|path| !referrer.contains_key(path.as_str()))
            {
                return fail(format!("어디서도 참조하지 않은 파일: {unused}"));
            }
        }
    }
    if owner.len() != by_id.len() {
        if let Some(id) = by_id.keys().find(|id| !owner.contains_key(id)) {
            return fail(format!("어느 파일에도 들어가지 않은 node: {id}"));
        }
    }
    for view in views {
        for (path, shape) in &view.files {
            let mut has_root = false;
            for id in &shape.members {
                let parent_file = by_id[id].parent.map(|parent| owner.get(&parent).copied());
                let ok = if *id == shape.root {
                    has_root = true;
                    match referrer.get(path.as_str()).copied().flatten() {
                        None => parent_file.is_none(),
                        Some(from) => parent_file == Some(Some(from)),
                    }
                } else {
                    parent_file == Some(Some(path.as_str()))
                };
                if !ok {
                    return fail(format!(
                        "{path}: node {id}의 부모가 이 파일(하위 파일 root는 참조한 파일)에 없습니다"
                    ));
                }
            }
            if !has_root {
                return fail(format!("{path}: 파일 root node가 없습니다"));
            }
        }
    }
    Ok(())
}

/// 프로젝트 의미를 다중 파일 v4 파일로 인코딩합니다(모듈 문서). `base`가 없으면 모든 파일을 렌더링합니다.
pub fn encode_files(
    input: &ProjectInput<'_>,
    base: Option<&EncodeBase<'_>>,
) -> Result<EncodedFiles, TextSourceError> {
    let records = input.records;
    validate_document(records).map_err(invalid)?;
    let definition = &records.definition;
    let mut index = Index::of(records);
    let children = std::mem::take(&mut index.children);
    let index = index;
    // 분할 계획의 출발 집합은 문서 전체에서 고릅니다: 직계 자식이 한도를 넘는 Frame(그 View root만 뺌,
    // [`ViewLayout::splits`]). (Frame, 그 Frame이 속한 tree root) 목록입니다. O(node)입니다.
    let wide: Vec<(StableId, StableId)> = children
        .iter()
        .filter(|(id, list)| {
            list.len() > SPLIT_CHILD_THRESHOLD
                && index
                    .by_id
                    .get(*id)
                    .is_some_and(|record| matches!(record.payload, NodePayload::Frame(_)))
        })
        .map(|(id, _)| (*id, index.root_of(*id)))
        .collect();
    // stack·layout·가이드는 있는 node의 것이어야 하고 View 변수 model은 있는 View의 것이어야 합니다. 아니면 파일에 쓰지
    // 못하는 의미입니다.
    let views: BTreeSet<StableId> = records.views().map(|v| v.id).collect();
    let mut variant_views = BTreeSet::new();
    if index
        .stacks
        .keys()
        .chain(index.layouts.keys())
        .chain(index.guides.keys())
        .any(|id| !index.by_id.contains_key(id))
        || records.view_variants.iter().any(|m| {
            let view = m.variables().view();
            !views.contains(&view) || !variant_views.insert(view)
        })
    {
        return Err(unsupported(LOSSY));
    }

    // 기준과 비교: 바뀐 node와, 바뀌거나 지운 node가 속한 tree root.
    let mut old = base.map(|base| (base, Index::of(base.records)));
    let old_children = old
        .as_mut()
        .map(|(_, old)| std::mem::take(&mut old.children));
    let old = old;
    let changed: BTreeSet<StableId> = match &old {
        Some((_, old)) => index
            .by_id
            .keys()
            .filter(|id| !index.same_node(old, **id))
            .copied()
            .collect(),
        None => index.by_id.keys().copied().collect(),
    };
    let mut touched: BTreeSet<StableId> = BTreeSet::new();
    if let Some((_, old)) = &old {
        for id in &changed {
            touched.insert(index.root_of(*id));
            if old.by_id.contains_key(id) {
                touched.insert(old.root_of(*id));
            }
        }
        for id in old.by_id.keys().filter(|id| !index.by_id.contains_key(id)) {
            touched.insert(old.root_of(*id));
        }
    }

    // node 크기 추정(렌더링 길이). 그대로인 node는 기준 값을 씁니다. 렌더링한 항목은 파일 본문에 다시 씁니다.
    let mut layout = ViewLayout {
        records: &index.by_id,
        children,
        stacks: &index.stacks,
        layouts: &index.layouts,
        guides: &index.guides,
        sizes: BTreeMap::new(),
    };
    let mut items: BTreeMap<StableId, String> = BTreeMap::new();
    let mut sizes: BTreeMap<StableId, usize> = BTreeMap::new();
    for id in index.by_id.keys() {
        let known = old
            .as_ref()
            .filter(|_| !changed.contains(id))
            .and_then(|(base, _)| base.layout.sizes.get(id));
        let size = match known {
            Some(size) => *size as usize,
            None => {
                let item = write_canonical_item(&layout.node_value(*id)?);
                // 크기 추정은 `nodes:` 아래 항목 하나짜리 문서의 길이입니다.
                let size = "nodes:\n".len() + item.len();
                items.insert(*id, item);
                size
            }
        };
        sizes.insert(*id, size);
    }
    layout.sizes = sizes;
    let layout = layout;
    let render = |id: StableId| -> Result<String, TextSourceError> {
        Ok(write_canonical_item(&layout.node_value(id)?))
    };
    let new_paths = view_paths(records);
    let old_paths = old.as_ref().map(|(base, _)| view_paths(base.records));
    let old_views: BTreeMap<StableId, &ViewDefinition> = old
        .as_ref()
        .map(|(base, _)| base.records.views().map(|v| (v.id, v)).collect())
        .unwrap_or_default();
    let old_layout = old
        .as_ref()
        .zip(old_children)
        .map(|((_, old), children)| ViewLayout {
            records: &old.by_id,
            children,
            stacks: &old.stacks,
            layouts: &old.layouts,
            guides: &old.guides,
            sizes: BTreeMap::new(),
        });

    let mut files: BTreeMap<String, FileOutput> = BTreeMap::new();
    let mut record = LayoutRecord::default();
    let mut shapes: Vec<ViewShapes> = Vec::new();
    for view in records.views() {
        let (view_path, view_dir) = &new_paths[&view.id];
        let variants = variants_of(records, view.id);
        // 이 View의 분할 계획이 View tree 밖의 넓은 Frame을 고르면 계획이 다른 View의 편집에 따라 달라지므로, 기록과
        // 비교하지 않고 전체 인코딩과 같이 계획을 새로 세웁니다(모듈 문서).
        let foreign_split = wide
            .iter()
            .any(|(id, root)| *id != view.root_frame && *root != view.root_frame);
        // 기준에 같은 머리·경로·root의 View가 있고 그 분할 기록이 있으면 비교할 수 있습니다.
        let previous = old.as_ref().and_then(|(base, _)| {
            if foreign_split {
                return None;
            }
            let old_view = old_views.get(&view.id)?;
            let splits = base.layout.views.get(&view.id)?;
            let paths = old_paths.as_ref()?.get(&view.id)?;
            let (_, old_index) = old.as_ref()?;
            // 기록이 기준 레코드와 맞지 않으면(없는 node나 이 View tree 밖의 Frame을 가리킴) 비교하지 않고 새로 씁니다.
            let consistent = splits.splits.iter().all(|id| {
                old_index.by_id.contains_key(id)
                    && index.by_id.contains_key(id)
                    && *id != old_view.root_frame
                    && old_index.root_of(*id) == old_view.root_frame
            });
            (consistent
                && splits.root == view.root_frame
                && old_view.root_frame == view.root_frame
                && paths.0 == *view_path
                && paths.1 == *view_dir)
                .then_some((base, *old_view, splits))
        });
        let head_same = previous.is_some_and(|(base, old_view, _)| {
            old_view == view && variants_of(base.records, view.id) == variants
        });
        let frame_slugs = |splits: &BTreeSet<StableId>, by_id: &BTreeMap<StableId, &NodeRecord>| {
            unique_slugs(
                splits
                    .iter()
                    .map(|id| (*id, by_id[id].display_name.as_str())),
                "frame",
            )
        };
        let path_of = |root: StableId, slugs: &BTreeMap<StableId, String>| -> String {
            if root == view.root_frame {
                view_path.clone()
            } else {
                join(view_dir, &format!("{}{EXT}", slugs[&root]))
            }
        };

        if let Some((_, _, splits)) =
            previous.filter(|_| head_same && !touched.contains(&view.root_frame))
        {
            // View 전체가 그대로: 분할 계획을 다시 세우지 않고 기준 파일을 그대로 둡니다. 파일 사이 규칙 확인에 쓸
            // 구성은 기준 레코드와 기록으로 셉니다(디스크에 남는 것은 기준 인코딩의 파일입니다).
            let Some(old_layout) = old_layout.as_ref() else {
                return Err(invalid("기준 레코드 없이 그대로인 View가 있습니다"));
            };
            let slugs = frame_slugs(&splits.splits, &index.by_id);
            let mut view_files = BTreeMap::new();
            for root in std::iter::once(view.root_frame).chain(splits.splits.iter().copied()) {
                let path = path_of(root, &slugs);
                let (members, nested) = file_shape(&old_layout.children, root, &splits.splits);
                let refs = nested
                    .into_iter()
                    .map(|child| path_of(child, &slugs))
                    .collect();
                put_file(&mut files, path.clone(), FileOutput::Unchanged)?;
                view_files.insert(
                    path,
                    FileShape {
                        root,
                        members,
                        refs,
                    },
                );
            }
            shapes.push(ViewShapes {
                view_path: view_path.clone(),
                files: view_files,
            });
            record.views.insert(view.id, splits.clone());
            continue;
        }

        let splits = layout.splits(view.root_frame)?;
        let slugs = frame_slugs(&splits, &index.by_id);
        // 기준 분할 계획(같은 머리·경로일 때만 파일 단위로 비교).
        let old_plan = previous.and_then(|(_, _, old_splits)| {
            let (_, old_index) = old.as_ref()?;
            let old_layout = old_layout.as_ref()?;
            let old_slugs = frame_slugs(&old_splits.splits, &old_index.by_id);
            Some((old_layout, old_splits, old_slugs))
        });
        let mut view_files = BTreeMap::new();
        for root in std::iter::once(view.root_frame).chain(splits.iter().copied()) {
            let path = path_of(root, &slugs);
            let members = layout.members(root, &splits);
            let nested = layout.nested_splits(root, &splits);
            let mut targets: Vec<String> =
                nested.iter().map(|child| path_of(*child, &slugs)).collect();
            targets.sort();
            let refs: Vec<String> = targets
                .iter()
                .map(|target| {
                    target
                        .strip_prefix(&format!("{}/", parent_dir(&path)))
                        .expect("하위 파일은 참조 파일 아래에 있습니다")
                        .to_owned()
                })
                .collect();
            let unchanged = old_plan
                .as_ref()
                .is_some_and(|(old_layout, old_splits, old_slugs)| {
                    (root == view.root_frame || old_splits.splits.contains(&root))
                        && (root != view.root_frame || head_same)
                        && path_of(root, old_slugs) == path
                        && members.iter().all(|id| !changed.contains(id))
                        && old_layout.members(root, &old_splits.splits) == members
                        && {
                            let mut old_refs: Vec<String> = old_layout
                                .nested_splits(root, &old_splits.splits)
                                .into_iter()
                                .map(|child| path_of(child, old_slugs))
                                .collect();
                            old_refs.sort();
                            old_refs == targets
                        }
                });
            if unchanged {
                // 경로·담은 node·참조가 기준과 같으므로 기준 파일의 구성도 이것과 같습니다.
                put_file(&mut files, path.clone(), FileOutput::Unchanged)?;
                view_files.insert(
                    path,
                    FileShape {
                        root,
                        members,
                        refs: targets,
                    },
                );
                continue;
            }
            let head = if root == view.root_frame {
                let mut fields_ = header("stellar-view");
                fields_.push((scalar("view"), view_fields(view, variants)));
                fields_
            } else {
                let mut fields_ = header("stellar-frame");
                fields_.push((scalar("frame"), line(css::id(root))));
                fields_
            };
            let mut text = write_canonical_pairs(&head);
            text.push_str("nodes:\n");
            for id in &members {
                match items.get(id) {
                    Some(item) => text.push_str(item),
                    None => {
                        let item = render(*id)?;
                        text.push_str(&item);
                    }
                }
            }
            for target in &refs {
                text.push_str(&write_canonical_item(&YamlValue::Mapping(vec![(
                    scalar(REF),
                    line(target.clone()),
                )])));
            }
            check_size(&text)?;
            verify_nodes_file(
                &text,
                &FileExpect {
                    path: &path,
                    view: (root == view.root_frame).then_some((view, variants)),
                    root,
                    members: &members,
                    refs: &refs,
                },
                &index,
            )?;
            put_file(&mut files, path.clone(), FileOutput::Rendered(text))?;
            view_files.insert(
                path,
                FileShape {
                    root,
                    members,
                    refs: targets,
                },
            );
        }
        shapes.push(ViewShapes {
            view_path: view_path.clone(),
            files: view_files,
        });
        record.views.insert(
            view.id,
            ViewSplits {
                root: view.root_frame,
                splits,
            },
        );
    }
    verify_file_graph(&shapes, &index.by_id)?;
    drop(shapes);

    // 문서 파일: 페이지·View 목록과 참조.
    let mut pages = Vec::new();
    for page in &definition.pages {
        pages.push(mapping([
            ("id", line(css::id(page.id))),
            ("display_name", line(page.display_name())),
            (
                "views",
                YamlValue::Sequence(
                    page.views
                        .iter()
                        .map(|view| line(new_paths[&view.id].0.clone()))
                        .collect(),
                ),
            ),
        ]));
    }
    let mut document = header("stellar-document");
    document.push((
        scalar("document"),
        mapping([
            ("id", line(css::id(definition.id))),
            ("display_name", line(definition.display_name())),
        ]),
    ));
    document.push((scalar("pages"), YamlValue::Sequence(pages)));
    let document_text = write_canonical(&YamlValue::Mapping(document));
    check_size(&document_text)?;
    {
        let value = load_restricted(&document_text)
            .map_err(|e| invalid(format!("{DOCUMENT_PATH}: {e}")))?;
        let head = parse_document_head(&value)?;
        let same = head.id == definition.id
            && head.display_name == definition.display_name()
            && head.pages.len() == definition.pages.len()
            && head.pages.iter().zip(&definition.pages).all(|(a, b)| {
                a.id == b.id
                    && a.display_name == b.display_name()
                    && a.views.len() == b.views.len()
                    && a.views
                        .iter()
                        .zip(&b.views)
                        .all(|(path, view)| *path == new_paths[&view.id].0)
            });
        if !same {
            return Err(unsupported(LOSSY));
        }
    }
    files.insert(
        DOCUMENT_PATH.to_owned(),
        FileOutput::Rendered(document_text),
    );

    // 컴포넌트: 정의 하나 = 파일 하나. 파일 이름은 컴포넌트 원본 규칙(이름과 StableId 접미사)입니다. Property·Slot·
    // 상태 머신은 같은 이름의 interface 파일에 씁니다(ADR-0131 결정 1).
    if let Some(library) = input.library {
        let mut library_files = BTreeMap::new();
        for entry in library.components.iter() {
            let source = ComponentSource::from_records(
                entry.definition().clone(),
                super::project::definition_records(entry)?,
            )?;
            library_files.insert(
                format!("components/{}", source.filename()?),
                source.to_text()?,
            );
            if let Some(text) = interface::encode(entry)? {
                library_files.insert(interface::interface_path(entry.definition())?, text);
            }
        }
        let token_slugs = unique_slugs(
            library
                .token_sets
                .iter()
                .map(|set| (set.id, set.name.as_str())),
            "tokens",
        );
        if token_slugs.len() != library.token_sets.len() {
            return Err(invalid("중복 token set id"));
        }
        for set in library.token_sets {
            library_files.insert(
                format!("tokens/{}{EXT}", token_slugs[&set.id]),
                token::encode(set)?,
            );
        }
        let (components, token_sets) = decode_library(library_files.iter())?;
        let mut expected = library.token_sets.to_vec();
        expected.sort_by_key(|set| set.id);
        if components.encode() != library.components.encode() || token_sets != expected {
            return Err(unsupported(LOSSY));
        }
        files.extend(
            library_files
                .into_iter()
                .map(|(path, text)| (path, FileOutput::Rendered(text))),
        );
    }

    let mut catalog_value = AssetCatalog {
        images: input.images.clone(),
        ..AssetCatalog::default()
    };
    if !definition.text_styles.is_empty() {
        catalog_value
            .text_styles
            .insert(definition.id, definition.text_styles.clone());
    }
    let catalog_text = catalog::encode(&catalog_value)?;
    if catalog::decode(&catalog_text)? != catalog_value {
        return Err(unsupported(LOSSY));
    }
    files.insert(CATALOG_PATH.to_owned(), FileOutput::Rendered(catalog_text));
    if !input.context.is_empty() {
        let context_text = context::encode(input.context)?;
        if context::decode(&context_text)?.encode() != input.context.encode() {
            return Err(unsupported(LOSSY));
        }
        files.insert(CONTEXT_PATH.to_owned(), FileOutput::Rendered(context_text));
    }

    record.sizes = layout
        .sizes
        .iter()
        .map(|(id, size)| (*id, u32::try_from(*size).unwrap_or(u32::MAX)))
        .collect();
    Ok(EncodedFiles {
        files,
        layout: record,
        library: input.library.is_some(),
    })
}
