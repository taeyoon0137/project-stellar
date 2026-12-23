//! 다중 파일 원본의 증분 인코딩(ADR-0150 결정 1·2).
//!
//! [`super::project::encode`]의 본체입니다. 프로젝트 의미를 파일 단위로 렌더링하고, 렌더링한 파일마다 다시 읽어 그
//! 파일이 담은 의미가 입력과 같은지 확인합니다(손실 저장 없음). 확인은 파일 하나씩 하므로 같은 텍스트를 두 번 해석하지
//! 않습니다.
//!
//! 직전 인코딩의 기준([`EncodeBase`]: 그때의 문서 레코드와 [`LayoutRecord`])이 있으면, 의미가 그대로인 파일은 렌더링하지
//! 않고 [`FileOutput::Unchanged`]로 둡니다. 판정은 다음과 같습니다.
//!
//! - node 입력(레코드·modifier stack·layout·가이드·Binding)이 기준과 같으면 "그대로인 node"입니다. 그대로인 node의 크기
//!   추정은 기준 기록의 값을 씁니다.
//! - View의 머리(이름·root·변수·Variant·파일 경로)가 같고 그 View tree 안에 바뀌거나 지운 node가 없으면 View 전체가
//!   그대로입니다. 분할 계획(`ViewLayout::plan`)도 다시 계산하지 않고 기록한 배치를 그 tree 위에 다시 세웁니다.
//! - 바뀐 View는 분할 계획을 새로 세운 뒤 파일마다 기준 배치와 비교합니다. 경로·파일 root(View·Frame root 또는 묶음의
//!   부모)·담은 node·`$ref` 목록·머리가 같고 담은 node가 모두 그대로이면 그 파일은 그대로입니다.
//!
//! 위 두 비교는 View의 분할 계획이 그 View tree(node 크기 추정 포함)와 View 파일 머리만으로 정해지기 때문에 맞습니다
//! (ADR-0147 결정 1·3: View마다 그 View의 node만 나눔). 렌더링한 파일의 bytes는 기준 없이 전체를 인코딩한 결과와 같고,
//! 그대로 둔 파일은 기준 인코딩의 bytes와 같습니다(같은 입력의 같은 함수). 그대로 둔 View·파일의 구성도 전체 인코딩의
//! 구성과 같으므로 끝의 확인도 같은 판정을 냅니다. 그래서 같은 입력이면 증분 결과는 전체 인코딩과 판정(성공·거부와 그
//! 이유)이 같고, 성공하면 byte 단위로 같습니다. 조건은 기준 레코드와 기록이 같은 인코더 판의 같은 인코딩에서 나온
//! 짝이라는 것입니다(호출자 책임, [`crate::document_io::session`]). 기록이 기준 레코드의 tree와 맞지 않으면(tree 밖
//! node, 묶음 첫 자식이 자식 순서와 다름) 그 View의 기록은 쓰지 않고 분할 계획을 새로 세웁니다.
//!
//! 끝에서 파일 사이 규칙을 확인합니다([`verify_file_graph`], ADR-0150 결정 2). View마다 View 파일에서 `$ref`로 닿는
//! 파일 집합이 그 View의 결과 파일 집합(렌더링한 파일과 그대로 둔 파일)과 같아야 하고, 모든 node가 정확히 한 파일에
//! 있어야 하며, reader([`super::project::decode`])의 참조 규칙(ADR-0147 결정 5)을 지켜야 합니다. 그대로 둔 파일의
//! 구성은 기준 기록과 기준 레코드로 셉니다. 어기면 reader가 거부할 배치이므로 아무것도 쓰지 않고 거부합니다.
//!
//! 컴포넌트·token set([`ProjectInput::library`])을 주지 않으면 그 파일(`components/`·`interfaces/`·`tokens/`)은 이
//! 인코딩이 다루지 않습니다([`EncodedFiles::owns`]). 저장은 그 파일을 디스크 그대로 둡니다.

use std::collections::{BTreeMap, BTreeSet, HashMap};

use stellar_assets::record::AssetRecord;
use stellar_core_types::ids::StableId;
use stellar_document::binding_record::BindingRecord;
use stellar_document::component::definition::ComponentLibrary;
use stellar_document::context::set::ContextSet;
use stellar_document::definitions::ViewDefinition;
use stellar_document::guides::NodeGuides;
use stellar_document::layout_record::LayoutRecord as NodeLayout;
use stellar_document::modifier::ModifierStack;
use stellar_document::records::{DocumentRecords, NodeRecord};
use stellar_document::validate::validate_document;
use stellar_document::view_variant::commands::ViewVariantModel;

use super::super::component_source::ComponentSource;
use super::super::text_codec::{fields, mapping, scalar};
use super::super::text_source::TextSourceError;
use super::catalog::{self, AssetCatalog, CATALOG_PATH};
use super::context::{self, CONTEXT_PATH};
use super::css::{self, invalid, unsupported};
use super::project::{
    decode_library, get, header, header_version, join, line, parent_dir, parse_document_head,
    parse_page_head, parse_sub_head, parse_view_head, parse_view_ref, resolve_ref, sequence,
    FileRoot, PlannedFile, SplitLimits, ViewLayout, ViewPlan, DOCUMENT_PATH, EXT, FILE_MARGIN,
    FRAME_FORMAT, MAX_REF_DEPTH, PART_FORMAT, PART_TARGET_BYTES, REF, REF_BYTES, SPLIT_FILE_BYTES,
    SPLIT_FRAME_BYTES,
};
use super::slug::unique_slugs;
use super::token::{self, TokenSetSource};
use super::{interface, node, VERSION};
use crate::yaml::loader::MAX_INPUT_BYTES;
use crate::yaml::writer::{write_canonical_item, write_canonical_pairs};
use crate::yaml::{load_restricted, write_canonical, WriteError, YamlValue};

/// 다시 읽은 의미가 입력과 다를 때의 이유(옛 전체 확인과 같은 문장).
const LOSSY: &str = "다중 파일 원본으로 정확히 복원할 수 없는 의미가 있습니다";

/// 인코더 판. 같은 입력의 인코딩 결과(파일 배치·이름·bytes)나 [`LayoutRecord`]의 뜻(분할 배치, node 크기 추정)이
/// 바뀌는 변경은 이 값을 올립니다: 분할 규칙, node·파일 writer 출력, 파일 이름 규칙, 크기 추정 방식. 저장 기록은
/// [`encoder_fingerprint`]가 같을 때만 증분 인코딩의 기준이 됩니다(ADR-0150 Compatibility). 이 값이 출력과 맞는지
/// 확인하는 테스트는 없으므로 출력을 바꿀 때 함께 올립니다.
///
/// - 1: 첫 판(ADR-0077 결정 1의 큰 Frame 우선 분할).
/// - 2: View별 분할·64 KiB Frame·묶음 파일·StableId 접미사 이름(ADR-0147), node `bindings`(ADR-0162), View schema
///   5(ADR-0161).
pub const ENCODER_REVISION: u32 = 2;

/// 저장 기록을 만든 인코더의 지문: 원본 쓰기 버전, [`ENCODER_REVISION`], 분할 상수(파일 상한·머리 여유·`$ref` 한 줄
/// 어림·Frame 분할 임계값·묶음 목표 크기). 저장 기록 파일이 이 값을 담고, 읽을 때 지금 값과 다르면 기록 없음으로
/// 봅니다([`crate::document_io::session::SourceLayout`]).
pub fn encoder_fingerprint() -> String {
    format!(
        "v{VERSION} r{ENCODER_REVISION} split-file {SPLIT_FILE_BYTES} file-margin {FILE_MARGIN} ref {REF_BYTES} \
         split-frame {SPLIT_FRAME_BYTES} part-target {PART_TARGET_BYTES}"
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

/// View 하나의 분할 기록(ADR-0147의 배치).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ViewSplits {
    /// View root Frame.
    pub root: StableId,
    /// 자기 하위 파일로 나눈 Frame.
    pub frames: BTreeSet<StableId>,
    /// 자식 목록을 묶음 파일로 나눈 node → 묶음마다 첫 자식(StableId 순). 묶음은 그 node의 자식(StableId 순)을 이
    /// 경계로 자른 것입니다.
    pub parts: BTreeMap<StableId, Vec<StableId>>,
}

impl ViewSplits {
    fn of(plan: &ViewPlan) -> ViewSplits {
        ViewSplits {
            root: plan.root,
            frames: plan.frames.clone(),
            parts: plan.part_starts(),
        }
    }
}

/// 인코딩이 남기는 기록: View마다 분할 배치와 node마다 크기 추정값. 다음 인코딩의 기준입니다.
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

/// node 입력 표(레코드·stack·layout·가이드·Binding·자식 목록).
struct Index<'a> {
    by_id: BTreeMap<StableId, &'a NodeRecord>,
    stacks: BTreeMap<StableId, &'a ModifierStack>,
    layouts: BTreeMap<StableId, &'a NodeLayout>,
    guides: BTreeMap<StableId, &'a NodeGuides>,
    /// node → 그 node의 Binding(binding StableId 순, 파일에 쓰는 순서).
    bindings: BTreeMap<StableId, Vec<&'a BindingRecord>>,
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
        let mut bindings: BTreeMap<StableId, Vec<&BindingRecord>> = BTreeMap::new();
        for binding in &records.bindings {
            bindings.entry(binding.node()).or_default().push(binding);
        }
        for list in bindings.values_mut() {
            list.sort_by_key(|binding| binding.id);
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
            bindings,
            children,
        }
    }

    /// 두 표에서 `id`의 node 입력이 같은지. Binding도 node 항목(`bindings`)에 쓰므로 함께 비교합니다(ADR-0162).
    fn same_node(&self, other: &Index<'_>, id: StableId) -> bool {
        other.by_id.get(&id).copied() == self.by_id.get(&id).copied()
            && other.stacks.get(&id).copied() == self.stacks.get(&id).copied()
            && other.layouts.get(&id).copied() == self.layouts.get(&id).copied()
            && other.guides.get(&id).copied() == self.guides.get(&id).copied()
            && other.bindings.get(&id) == self.bindings.get(&id)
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

/// View 파일의 `nodes` 앞 머리: 형식·버전(Variant override 목록·새 값 문장이 있으면 schema 5, ADR-0161 결정 4)과
/// view mapping.
fn view_head(
    view: &ViewDefinition,
    variants: Option<&ViewVariantModel>,
) -> Result<Vec<(YamlValue, YamlValue)>, TextSourceError> {
    let mut head = header_version("stellar-view", super::view_data::view_version(variants));
    let mut view_fields = vec![
        (scalar("id"), line(css::id(view.id))),
        (scalar("display_name"), line(view.display_name())),
        (scalar("root_frame"), line(css::id(view.root_frame))),
    ];
    view_fields.extend(
        super::view_data::variant_fields(variants)?
            .into_iter()
            .map(|(k, v)| (scalar(k), v)),
    );
    head.push((scalar("view"), YamlValue::Mapping(view_fields)));
    Ok(head)
}

/// 하위 파일의 `nodes` 앞 머리: Frame 하위 파일은 `frame`, 묶음 파일은 `parent`(ADR-0147 결정 2).
fn sub_head(root: FileRoot) -> Vec<(YamlValue, YamlValue)> {
    match root {
        FileRoot::Node(frame) => {
            let mut head = header(FRAME_FORMAT);
            head.push((scalar("frame"), line(css::id(frame))));
            head
        }
        FileRoot::Part(owner) => {
            let mut head = header(PART_FORMAT);
            head.push((scalar("parent"), line(css::id(owner))));
            head
        }
    }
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
    root: FileRoot,
    members: &'a [StableId],
    /// `$ref` 항목 텍스트(참조 파일 기준 상대 경로).
    refs: &'a [String],
}

/// View·Frame·묶음 파일을 다시 읽어 담은 의미가 기대와 같은지 확인합니다. 해석 오류는 그대로, 의미 차이는
/// [`LOSSY`]입니다.
fn verify_nodes_file(
    text: &str,
    expect: &FileExpect<'_>,
    index: &Index<'_>,
) -> Result<(), TextSourceError> {
    // 위치를 붙일 원본 표 없이 읽습니다(오류에는 파일 경로만 붙음).
    let none = BTreeMap::new();
    let value = load_restricted(text).map_err(|e| invalid(format!("{}: {e}", expect.path)))?;
    let mut same = match expect.view {
        Some((view, variants)) => {
            let (parsed, parsed_variants) = parse_view_head(&none, expect.path, &value)?;
            parsed == *view && parsed_variants.as_ref() == variants
        }
        None => parse_sub_head(&none, expect.path, &value)? == expect.root,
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
        let ((record, stack, layout), guides, bindings) = node::parse_document_node(item)?;
        let Some(&id) = expect.members.get(count) else {
            return Err(unsupported(LOSSY));
        };
        count += 1;
        let expected_bindings = index.bindings.get(&id).map_or(&[][..], Vec::as_slice);
        same = same
            && index.by_id.get(&id).is_some_and(|r| **r == record)
            && stack.as_ref()
                == index
                    .stacks
                    .get(&id)
                    .copied()
                    .filter(|s| !s.entries().is_empty())
            && layout.as_ref() == index.layouts.get(&id).copied().filter(|r| !r.is_empty())
            && guides.as_ref() == index.guides.get(&id).copied().filter(|g| !g.is_empty())
            && bindings.len() == expected_bindings.len()
            && bindings
                .iter()
                .zip(expected_bindings)
                .all(|(parsed, expected)| parsed == *expected);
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

/// View 하나의 결과 파일: View 파일 경로와 경로마다 구성.
struct ViewShapes {
    view_path: String,
    files: BTreeMap<String, PlannedFile>,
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

/// 파일 사이 규칙(모듈 문서): reader [`super::project::decode`]가 거부하는 배치를 쓰지 않습니다. O(node)입니다.
///
/// - View마다 View 파일에서 `$ref`로 닿는 파일이 그 View의 결과 파일과 정확히 같고 한 번씩만 닿습니다. `$ref`를 따라가는
///   깊이는 reader의 재귀 상한([`MAX_REF_DEPTH`]) 이하입니다.
/// - 모든 node가 정확히 한 파일에 있습니다.
/// - View·Frame 파일: root가 그 파일에 있고, View root의 부모는 없고, 하위 파일 root의 부모는 참조한 파일에 있거나
///   (참조한 파일이 묶음이면) 그 묶음의 부모입니다. 다른 node의 부모는 같은 파일에 있습니다.
/// - 묶음 파일: 부모는 참조한 파일에 있고, node의 부모는 묶음의 부모이거나 같은 파일에 있으며, 부모의 자식 node나
///   `$ref`가 하나 이상 있습니다.
fn verify_file_graph(
    views: &[ViewShapes],
    by_id: &BTreeMap<StableId, &NodeRecord>,
) -> Result<(), TextSourceError> {
    let fail = |what: String| Err(unsupported(format!("{LOSSY}: {what}")));
    let mut owner: HashMap<StableId, &str> = HashMap::with_capacity(by_id.len());
    // 파일 → 그 파일을 참조한 파일(View 파일은 `None`).
    let mut referrer: HashMap<&str, Option<&str>> = HashMap::new();
    let reach_limit = MAX_REF_DEPTH as usize;
    for view in views {
        let mut reached = 0_usize;
        let mut pending: Vec<(&str, Option<&str>, usize)> =
            vec![(view.view_path.as_str(), None, 0)];
        while let Some((path, from, depth)) = pending.pop() {
            let Some(shape) = view.files.get(path) else {
                return fail(format!("참조한 파일을 쓰지 않습니다: {path}"));
            };
            if depth > reach_limit {
                return fail(format!(
                    "{path}: $ref를 {depth}번 따라와야 닿습니다(상한 {MAX_REF_DEPTH})"
                ));
            }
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
                    .targets
                    .iter()
                    .map(|target| (target.as_str(), Some(path), depth + 1)),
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
    let file_of = |id: StableId| owner.get(&id).copied();
    for view in views {
        for (path, shape) in &view.files {
            let from = referrer.get(path.as_str()).copied().flatten();
            match shape.root {
                FileRoot::Node(root) => {
                    let mut has_root = false;
                    for id in &shape.members {
                        let parent = by_id[id].parent;
                        let ok = if *id == root {
                            has_root = true;
                            match (from, parent) {
                                (None, parent) => parent.is_none(),
                                (Some(_), None) => false,
                                (Some(from), Some(parent)) => {
                                    file_of(parent) == Some(from)
                                        || view.files.get(from).is_some_and(|referring| {
                                            referring.root == FileRoot::Part(parent)
                                        })
                                }
                            }
                        } else {
                            parent.is_some_and(|parent| file_of(parent) == Some(path.as_str()))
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
                FileRoot::Part(parent_of_part) => {
                    if from.is_none() || file_of(parent_of_part) != from {
                        return fail(format!(
                            "{path}: 묶음 파일의 parent {parent_of_part}가 참조한 파일에 없습니다"
                        ));
                    }
                    let mut has_child = !shape.targets.is_empty();
                    for id in &shape.members {
                        let parent = by_id[id].parent;
                        let ok = if parent == Some(parent_of_part) {
                            has_child = true;
                            true
                        } else {
                            parent.is_some_and(|parent| file_of(parent) == Some(path.as_str()))
                        };
                        if !ok {
                            return fail(format!(
                                "{path}: node {id}의 부모가 이 파일(하위 파일 root는 참조한 파일)에 없습니다"
                            ));
                        }
                    }
                    if !has_child {
                        return fail(format!(
                            "{path}: 묶음 파일에 parent {parent_of_part}의 자식이 없습니다"
                        ));
                    }
                }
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
    encode_files_with(input, base, SplitLimits::PRODUCT)
}

/// [`encode_files`]의 본체. 분할 크기만 받습니다.
pub(super) fn encode_files_with(
    input: &ProjectInput<'_>,
    base: Option<&EncodeBase<'_>>,
    limits: SplitLimits,
) -> Result<EncodedFiles, TextSourceError> {
    let records = input.records;
    validate_document(records).map_err(invalid)?;
    let definition = &records.definition;
    let mut index = Index::of(records);
    let children = std::mem::take(&mut index.children);
    let index = index;
    // stack·layout·가이드·Binding은 있는 node의 것이어야 하고 View 변수 model은 있는 View의 것이어야 합니다. 아니면
    // 파일에 쓰지 못하는 의미입니다.
    let views: BTreeSet<StableId> = records.views().map(|v| v.id).collect();
    let mut variant_views = BTreeSet::new();
    if index
        .stacks
        .keys()
        .chain(index.layouts.keys())
        .chain(index.guides.keys())
        .chain(index.bindings.keys())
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
        // Without a base every file is rendered, so nothing asks which nodes changed.
        None => BTreeSet::new(),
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
        bindings: &index.bindings,
        sizes: BTreeMap::new(),
        limits,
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
                // 크기 추정은 `nodes:` 아래 항목 하나짜리 문서의 길이입니다(ADR-0147 결정 1).
                let size = "nodes:\n".len() + item.len();
                items.insert(*id, item);
                size
            }
        };
        sizes.insert(*id, size);
    }
    layout.sizes = sizes;
    let layout = layout;
    let new_paths = view_paths(records);
    let old_paths = old.as_ref().map(|(base, _)| view_paths(base.records));
    let old_views: BTreeMap<StableId, &ViewDefinition> = old
        .as_ref()
        .map(|(base, _)| base.records.views().map(|v| (v.id, v)).collect())
        .unwrap_or_default();

    let mut files: BTreeMap<String, FileOutput> = BTreeMap::new();
    let mut record = LayoutRecord::default();
    let mut shapes: Vec<ViewShapes> = Vec::new();
    for view in records.views() {
        let (view_path, view_dir) = &new_paths[&view.id];
        let variants = variants_of(records, view.id);
        let head = view_head(view, variants)?;
        // 기준에 같은 경로·root의 View가 있고 그 분할 기록을 기준 tree 위에 다시 세울 수 있으면 비교할 수 있습니다.
        let previous = old.as_ref().zip(old_children.as_ref()).and_then(
            |((base, old_index), old_children)| {
                let old_view = old_views.get(&view.id)?;
                let splits = base.layout.views.get(&view.id)?;
                let paths = old_paths.as_ref()?.get(&view.id)?;
                if splits.root != view.root_frame
                    || old_view.root_frame != view.root_frame
                    || paths.0 != *view_path
                    || paths.1 != *view_dir
                {
                    return None;
                }
                // 기록이 기준 tree와 맞지 않으면(옛 판·잘못된 기록) 비교하지 않고 새로 씁니다.
                let plan = ViewPlan::rebuild(
                    old_children,
                    view.root_frame,
                    &splits.frames,
                    &splits.parts,
                )?;
                let old_files = plan.files(&old_index.by_id, view_path, view_dir);
                Some((base, *old_view, splits, old_files))
            },
        );
        let head_same = previous.as_ref().is_some_and(|(base, old_view, _, _)| {
            *old_view == view && variants_of(base.records, view.id) == variants
        });

        if let Some((_, _, splits, old_files)) = previous
            .as_ref()
            .filter(|_| head_same && !touched.contains(&view.root_frame))
        {
            // View 전체가 그대로: 분할 계획을 다시 세우지 않고 기준 파일을 그대로 둡니다. 파일 사이 규칙 확인에 쓸
            // 구성은 기준 레코드와 기록으로 셉니다(디스크에 남는 것은 기준 인코딩의 파일입니다).
            let mut view_files = BTreeMap::new();
            for file in old_files {
                put_file(&mut files, file.path.clone(), FileOutput::Unchanged)?;
                view_files.insert(file.path.clone(), file.clone());
            }
            shapes.push(ViewShapes {
                view_path: view_path.clone(),
                files: view_files,
            });
            record.views.insert(view.id, (*splits).clone());
            continue;
        }

        let head_bytes = write_canonical_pairs(&head).len();
        let plan = layout.plan(view.root_frame, view_path, head_bytes)?;
        let planned = plan.files(&index.by_id, view_path, view_dir);
        // 기준 배치의 파일(같은 머리·경로일 때만 파일 단위로 비교).
        let old_files: BTreeMap<&str, &PlannedFile> = previous
            .as_ref()
            .map(|(_, _, _, old_files)| {
                old_files
                    .iter()
                    .map(|file| (file.path.as_str(), file))
                    .collect()
            })
            .unwrap_or_default();
        let mut view_files = BTreeMap::new();
        for file in planned {
            let is_view_file = file.root == FileRoot::Node(view.root_frame);
            let unchanged = old_files.get(file.path.as_str()).is_some_and(|old| {
                (!is_view_file || head_same)
                    && old.root == file.root
                    && old.members == file.members
                    && old.targets == file.targets
                    && file.members.iter().all(|id| !changed.contains(id))
            });
            if unchanged {
                // 경로·파일 root·담은 node·참조가 기준과 같고 담은 node가 그대로이므로 기준 파일의 bytes와 같습니다.
                put_file(&mut files, file.path.clone(), FileOutput::Unchanged)?;
                view_files.insert(file.path.clone(), file);
                continue;
            }
            let prefix = format!("{}/", parent_dir(&file.path));
            let refs: Vec<String> = file
                .targets
                .iter()
                .map(|target| {
                    target
                        .strip_prefix(&prefix)
                        .expect("하위 파일은 참조 파일 아래에 있습니다")
                        .to_owned()
                })
                .collect();
            let mut text = if is_view_file {
                write_canonical_pairs(&head)
            } else {
                write_canonical_pairs(&sub_head(file.root))
            };
            text.push_str("nodes:\n");
            for id in &file.members {
                // Each node belongs to one file, so its text is no longer needed after this.
                match items.remove(id) {
                    Some(item) => text.push_str(&item),
                    None => text.push_str(&write_canonical_item(&layout.node_value(*id)?)),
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
                    path: &file.path,
                    view: is_view_file.then_some((view, variants)),
                    root: file.root,
                    members: &file.members,
                    refs: &refs,
                },
                &index,
            )?;
            put_file(&mut files, file.path.clone(), FileOutput::Rendered(text))?;
            view_files.insert(file.path.clone(), file);
        }
        shapes.push(ViewShapes {
            view_path: view_path.clone(),
            files: view_files,
        });
        record.views.insert(view.id, ViewSplits::of(&plan));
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
    verify_document_file(&document_text, records, &new_paths)?;
    files.insert(
        DOCUMENT_PATH.to_owned(),
        FileOutput::Rendered(document_text),
    );

    // 컴포넌트: 정의 하나 = 파일 하나. 파일 이름은 컴포넌트 원본 규칙(이름과 StableId 접미사)입니다. Property·Slot·
    // 상태 머신은 같은 이름의 interface 파일에 씁니다(ADR-0131 결정 1).
    if let Some(library) = input.library {
        let mut library_files = BTreeMap::new();
        for entry in library.components.iter() {
            let source = ComponentSource::from_library_entry(entry)?;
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
        let (components, token_sets) = decode_library(&library_files)?;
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

/// 문서 파일을 다시 읽어 문서 id·이름, 페이지 id·이름, View 파일 경로 목록이 입력과 같은지 확인합니다.
fn verify_document_file(
    text: &str,
    records: &DocumentRecords,
    paths: &BTreeMap<StableId, (String, String)>,
) -> Result<(), TextSourceError> {
    let none = BTreeMap::new();
    let definition = &records.definition;
    let value = load_restricted(text).map_err(|e| invalid(format!("{DOCUMENT_PATH}: {e}")))?;
    let (parsed, pages) = parse_document_head(&none, &value)?;
    let mut same = parsed.id == definition.id
        && parsed.display_name() == definition.display_name()
        && pages.len() == definition.pages.len();
    for (page_index, (page, expected)) in pages.iter().zip(&definition.pages).enumerate() {
        let (parsed_page, view_refs) = parse_page_head(&none, page_index, page)?;
        same = same
            && parsed_page.id == expected.id
            && parsed_page.display_name() == expected.display_name()
            && view_refs.len() == expected.views.len();
        for (view_index, (view_ref, view)) in view_refs.iter().zip(&expected.views).enumerate() {
            let path = parse_view_ref(&none, page_index, view_index, view_ref)?;
            same = same && path == paths[&view.id].0;
        }
    }
    if !same {
        return Err(unsupported(LOSSY));
    }
    Ok(())
}
