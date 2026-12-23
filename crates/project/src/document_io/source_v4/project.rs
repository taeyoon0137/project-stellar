//! 프로젝트 전체 의미의 다중 파일 텍스트 원본(V.10.4, ADR-0077 결정 1).
//!
//! `design/` 아래 배치:
//!
//! ```text
//! design/
//!   document.stellar.yaml                                 문서·페이지·View 목록과 참조
//!   pages/<page>/<view>.stellar.yaml                      View 하나와 node
//!   pages/<page>/<view>/<frame>-<hash12>.stellar.yaml     큰 Frame 하위 파일($ref, ADR-0147)
//!   pages/<page>/<view>/<부모>.part-<hash12>[-<hash12>].stellar.yaml  형제 묶음 파일($ref, ADR-0147)
//!   components/<이름>-<hash12>.stellar.yaml               컴포넌트 정의 하나
//!   tokens/<set>.stellar.yaml                             token set 하나
//!   assets/catalog.stellar.yaml                           이미지·글꼴·Text style 표
//!   context.stellar.yaml                                  Component Context(있을 때만, XXX.7·ADR-0099)
//! ```
//!
//! Frame 가이드·레이아웃 그리드는 그 Frame node 항목의 `guides` 목록, View 변수·Variant는 View 파일 `view` mapping의
//! `variables`·`variants`입니다(ADR-0126, [`super::view_data`]).
//!
//! 파일 이름은 slug이고 정체성은 파일 안의 StableId입니다. 결과는 모델만의 함수라 같은 프로젝트는 같은 파일
//! 집합·bytes가 됩니다. reader는 참조하지 않은 파일, 두 번 참조한 파일, 모르는 경로를 거부합니다. 분할 배치는
//! `ViewLayout::plan`, 전체 크기·파일 수 한도는 [`read_dir`]·[`check_write`](ADR-0148)입니다.

use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::fs;
use std::path::{Component, Path};

use stellar_assets::record::AssetRecord;
use stellar_core_types::ids::StableId;
use stellar_document::binding_record::BindingViolation;
use stellar_document::component::definition::ComponentLibrary;
use stellar_document::definitions::{DocumentDefinition, PageDefinition, ViewDefinition};
use stellar_document::layout_record::LayoutRecord;
use stellar_document::model::{DocumentModel, LoadModelError};
use stellar_document::modifier::ModifierStack;
use stellar_document::records::{DocumentRecords, NodePayload, NodeRecord};
use stellar_document::validate::{DocumentViolation, ViolationLocation, MAX_NODE_DEPTH};
use stellar_document::view_variant::commands::ViewVariantModel;
use stellar_storage::hash::ContentHash;
use stellar_storage::source_file;

use super::super::component_source::{self, ComponentSource};
use super::super::text_codec::{field, fields, scalar, text, unknown_key_name};
use super::super::text_source::TextSourceError;
use super::catalog::{self, CATALOG_PATH};
use super::context::{self, CONTEXT_PATH};
use super::css::{self, invalid, unsupported};
use super::slug::{id_suffix, slug};
use super::span::{
    canonical_node_spans, conflict_marker, locate, locate_unknown_key, node_spans, SourceSpan,
    SpanTable, Step,
};
use super::token::{self, TokenSetSource};
use super::{documents, interface, node, VERSION};
use crate::yaml::loader::MAX_INPUT_BYTES;
use crate::yaml::{load_restricted, LoaderError, Position, YamlValue};

/// 문서 파일 경로(`design/` 기준).
pub const DOCUMENT_PATH: &str = "document.stellar.yaml";
/// 파일 하나의 상한(bytes). 쓰기는 이 상한 안에 들도록 Frame 하위 파일과 묶음 파일로 나눕니다.
pub const SPLIT_FILE_BYTES: usize = MAX_INPUT_BYTES;
/// 하위 tree 크기(그 Frame과 모든 자손의 node 크기 합)가 이 값 이상인 Frame(View root 제외)은 자기 하위 파일이
/// 됩니다(ADR-0147 결정 1). 순위가 아니라 Frame마다 따로 정하므로 다른 Frame의 편집이 이 Frame의 파일을 바꾸지
/// 않습니다.
pub const SPLIT_FRAME_BYTES: usize = 64 * 1024;
/// 묶음(part) 파일 하나의 평균 크기 목표(ADR-0147 결정 2). 형제 하나가 새 묶음을 시작할 확률이 `크기 / 이 값`입니다.
pub const PART_TARGET_BYTES: usize = 256 * 1024;
/// 파일을 나누는 크기 세 가지. 제품은 언제나 [`SplitLimits::PRODUCT`]이고, 시험만 작은 문서로 같은 분할을 만들려고 줄입니다.
#[derive(Debug, Clone, Copy)]
pub(super) struct SplitLimits {
    /// [`SPLIT_FILE_BYTES`].
    pub(super) file: usize,
    /// [`SPLIT_FRAME_BYTES`].
    pub(super) frame: usize,
    /// [`PART_TARGET_BYTES`].
    pub(super) part_target: usize,
}

impl SplitLimits {
    pub(super) const PRODUCT: SplitLimits = SplitLimits {
        file: SPLIT_FILE_BYTES,
        frame: SPLIT_FRAME_BYTES,
        part_target: PART_TARGET_BYTES,
    };
}

/// 다중 파일 원본 전체 크기 상한(`design/` 아래 모든 `.stellar.yaml` bytes 합, 1 GiB). 읽기와 쓰기가 같은 값을 씁니다
/// (ADR-0148). 프로젝트 전체 1,000,000 node 규모(아키텍처 §5.3, 실측 project-1m 716,096,461 bytes)가 들어가는 값입니다
/// (ADR-0164 결정 2).
pub const MAX_PROJECT_BYTES: u64 = 1024 * 1024 * 1024;
/// 다중 파일 원본 파일 수 상한(`design/` 아래 모든 `.stellar.yaml`). 읽기와 쓰기가 같은 값을 씁니다(ADR-0148).
pub const MAX_PROJECT_FILES: usize = 32_768;
/// `components/` 바로 아래 컴포넌트 정의 파일 수 상한. 컴포넌트 원본만 읽는 경로(병합 적용, HEAD 컴포넌트 라이브러리,
/// 원본 없는 변환)의 상한과 같은 값이라, 전체 원본이 읽히면 그 경로들도 읽힙니다(ADR-0148 결정 4).
pub const MAX_COMPONENT_FILES: usize = component_source::MAX_COMPONENT_FILES;
/// `components/` 바로 아래 컴포넌트 정의 파일 bytes 합 상한(64 MiB). [`MAX_COMPONENT_FILES`]와 같은 이유입니다.
pub const MAX_COMPONENT_BYTES: u64 = component_source::MAX_PROJECT_SOURCE_BYTES;

pub(super) const EXT: &str = ".stellar.yaml";
pub(super) const REF: &str = "$ref";
/// 하위 파일(Frame·묶음) 형식 이름.
pub(super) const FRAME_FORMAT: &str = "stellar-frame";
pub(super) const PART_FORMAT: &str = "stellar-part";
/// 파일 머리(형식·버전·`frame`·`parent` 줄)와 크기 어림의 여유(bytes).
pub(super) const FILE_MARGIN: usize = 1024;
/// View 파일에서 `$ref`를 따라갈 수 있는 횟수 상한(ADR-0164 결정 4). 하위 파일 root(또는 묶음의 자식)는 참조한 파일
/// node의 자식이라 `$ref` 한 번에 node 깊이가 하나 이상 늘지만, 묶음 파일이 참조한 Frame 하위 파일은 root가 그 묶음의
/// `parent` 자식이라 묶음 자식과 같은 깊이입니다(ADR-0147 결정 2·5). 그래서 `$ref` 두 번에 node 깊이가 하나 이상 늘고,
/// 문서 깊이 상한(View root 0, 상한 64) 안의 문서는 `$ref`를 최대 2 × 64번 따라갑니다(깊이 64 Frame을 묶음 다음 하위
/// 파일로 나눈 경우). reader와 encoder의 파일 사이 확인이 같은 값을 씁니다.
pub(super) const MAX_REF_DEPTH: u32 = 2 * MAX_NODE_DEPTH;
/// `$ref` 항목 하나의 bytes 상한. 경로는 View slug(최대 77자)와 하위 파일 이름(최대 108자: 둘째 이후 묶음 파일)이라
/// 이 안에 듭니다.
pub(super) const REF_BYTES: usize = 256;

// 파일·mapping마다 허용하는 키. 읽기 검사와 오류 위치 찾기(ADR-0149 결정 5)가 같은 목록을 씁니다.
const DOCUMENT_FILE_KEYS: [&str; 4] = ["format", "schema_version", "document", "pages"];
const DOCUMENT_KEYS: [&str; 2] = ["id", "display_name"];
const PAGE_KEYS: [&str; 3] = ["id", "display_name", "views"];
const VIEW_FILE_KEYS: [&str; 4] = ["format", "schema_version", "view", "nodes"];
/// View mapping의 필수 키. 선택 키는 [`super::view_data::VIEW_KEYS`]입니다.
const VIEW_REQUIRED_KEYS: [&str; 3] = ["id", "display_name", "root_frame"];
const FRAME_FILE_KEYS: [&str; 4] = ["format", "schema_version", "frame", "nodes"];
const PART_FILE_KEYS: [&str; 4] = ["format", "schema_version", "parent", "nodes"];

/// 텍스트 원본이 담는 프로젝트 전체 의미.
#[derive(Debug)]
pub struct TextProject {
    /// root 문서 하나.
    pub document: DocumentModel,
    /// 컴포넌트 정의.
    pub components: ComponentLibrary,
    /// token set.
    pub token_sets: Vec<TokenSetSource>,
    /// asset StableId → 이미지 record.
    pub images: BTreeMap<StableId, AssetRecord>,
}

impl TextProject {
    /// 의미 비교용 정규 표현: 문서 레코드(정렬), 컴포넌트 library bytes, token set, catalog.
    pub fn semantic_key(&self) -> Result<SemanticKey, TextSourceError> {
        let mut records = self.document.to_records().map_err(invalid)?;
        records.sort_canonical();
        let mut tokens = self.token_sets.clone();
        tokens.sort_by_key(|set| set.id);
        Ok(SemanticKey {
            records,
            context: self.document.context().live(&self.document).encode(),
            components: self.components.encode(),
            tokens,
            images: self.images.clone(),
        })
    }
}

/// [`TextProject::semantic_key`]의 결과.
#[derive(Debug, Clone, PartialEq)]
pub struct SemanticKey {
    /// 정렬한 문서 레코드.
    pub records: DocumentRecords,
    /// 문서 Component Context canonical bytes(XXX.7).
    pub context: Vec<u8>,
    /// 컴포넌트 library canonical bytes.
    pub components: Vec<u8>,
    /// token set(id 순).
    pub tokens: Vec<TokenSetSource>,
    /// 이미지 record.
    pub images: BTreeMap<StableId, AssetRecord>,
}

/// 쓴 결과: `design/` 기준 경로 → 텍스트, node 위치 표.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EncodedProject {
    /// 파일 내용.
    pub files: BTreeMap<String, String>,
    /// node → 파일·줄 범위(V.10.10).
    pub spans: SpanTable,
}

pub(super) fn line(value: impl Into<String>) -> YamlValue {
    YamlValue::scalar(value.into())
}

pub(super) fn get<'a>(value: &'a YamlValue, key: &str) -> Result<&'a str, TextSourceError> {
    text(field(value, key)?)
}

pub(super) fn sequence<'a>(
    value: &'a YamlValue,
    key: &str,
) -> Result<&'a [YamlValue], TextSourceError> {
    field(value, key)?
        .as_sequence()
        .ok_or_else(|| invalid(format!("{key}는 sequence여야 합니다")))
}

pub(super) fn header(format: &str) -> Vec<(YamlValue, YamlValue)> {
    header_version(format, VERSION)
}

pub(super) fn header_version(format: &str, version: &str) -> Vec<(YamlValue, YamlValue)> {
    vec![
        (scalar("format"), line(format)),
        (scalar("schema_version"), line(version)),
    ]
}

/// 파일 머리(`format`·`schema_version`)를 확인합니다. 오류는 그 키 위치를 붙입니다.
pub(super) fn check_header(
    files: &BTreeMap<String, String>,
    path: &str,
    value: &YamlValue,
    format: &str,
) -> Result<(), TextSourceError> {
    let at = |key, error| locate_error(files, path, &[Step::Key(key)], None, error);
    if get(value, "format").map_err(|e| at("format", e))? != format {
        return Err(at(
            "format",
            unsupported(format!("{format} 파일이 아닙니다")),
        ));
    }
    // View 파일은 Variant override 목록을 쓰면 schema 5입니다(ADR-0161 결정 4). 표기와 버전의 일치는 view_data가 봅니다.
    let version = get(value, "schema_version").map_err(|e| at("schema_version", e))?;
    if version != VERSION && !(format == "stellar-view" && version == super::FORMULA_VERSION) {
        return Err(at("schema_version", unsupported("텍스트 원본 버전")));
    }
    Ok(())
}

/// `dir/name` 형식으로 이어 붙입니다(빈 dir은 name 그대로).
pub(super) fn join(dir: &str, name: &str) -> String {
    if dir.is_empty() {
        name.to_owned()
    } else {
        format!("{dir}/{name}")
    }
}

pub(super) fn parent_dir(path: &str) -> &str {
    path.rsplit_once('/').map_or("", |(dir, _)| dir)
}

/// 참조 파일 기준 상대 `$ref`를 `design/` 기준 경로로 바꿉니다. 아래쪽 상대 경로만 받습니다.
pub(super) fn resolve_ref(from: &str, target: &str) -> Result<String, TextSourceError> {
    if target.is_empty()
        || target.starts_with('/')
        || target.contains('\\')
        || !target.ends_with(EXT)
        || target
            .split('/')
            .any(|part| part.is_empty() || part == "." || part == "..")
    {
        return Err(invalid(format!(
            "$ref는 아래쪽 상대 경로여야 합니다: {target}"
        )));
    }
    Ok(join(parent_dir(from), target))
}

// --- 쓰기 ---

/// 분할 계획의 입력: 문서 node와 그 쓰기 입력(stack·layout·가이드·Binding), 자식 표, node 크기 추정.
pub(super) struct ViewLayout<'a> {
    pub(super) records: &'a BTreeMap<StableId, &'a NodeRecord>,
    pub(super) children: BTreeMap<StableId, Vec<StableId>>,
    pub(super) stacks: &'a BTreeMap<StableId, &'a ModifierStack>,
    pub(super) layouts: &'a BTreeMap<StableId, &'a LayoutRecord>,
    pub(super) guides: &'a BTreeMap<StableId, &'a stellar_document::guides::NodeGuides>,
    pub(super) bindings:
        &'a BTreeMap<StableId, Vec<&'a stellar_document::binding_record::BindingRecord>>,
    /// node → `nodes:` 아래 그 node 항목 하나만 담은 문서의 bytes.
    pub(super) sizes: BTreeMap<StableId, usize>,
    pub(super) limits: SplitLimits,
}

impl ViewLayout<'_> {
    pub(super) fn node_value(&self, id: StableId) -> Result<YamlValue, TextSourceError> {
        node::document_node(
            self.records[&id],
            Some(self.stacks.get(&id).copied()),
            self.layouts.get(&id).copied(),
            self.guides.get(&id).copied(),
            self.bindings.get(&id).map_or(&[][..], Vec::as_slice),
        )
    }

    /// View 하나의 파일 배치(ADR-0147). 모델만의 함수이고 node 수에 대해 선형(자식 정렬만 n log n)입니다.
    ///
    /// 1. View root 아래 node만 봅니다(다른 View의 node는 그 View가 나눕니다).
    /// 2. 하위 tree 크기가 [`SPLIT_FRAME_BYTES`] 이상인 Frame은 자기 하위 파일입니다.
    /// 3. 아래에서 위로 각 node가 들어갈 파일에 차지할 크기(나뉜 Frame은 `$ref` 한 줄)를 셉니다. 한 node의 몫이 파일
    ///    상한을 넘으면 그 node의 자식 목록 전체를 묶음 파일로 나눕니다([`partition`]). 나뉜 Frame 자식은 `$ref` 한 줄로
    ///    묶음에 들어가므로, 그 node의 파일에는 묶음 `$ref`만 남습니다.
    ///
    /// `header_bytes`는 View 파일 머리(View 변수·Variant 포함)의 크기이고 `view_path`는 오류 문장에 씁니다. 결과는 View
    /// tree(node 크기 추정 포함)와 `header_bytes`만의 함수입니다. 증분 인코딩(ADR-0150 결정 1)은 이 성질로 바뀌지 않은
    /// View의 계획을 다시 세우지 않습니다.
    pub(super) fn plan(
        &self,
        view_root: StableId,
        view_path: &str,
        header_bytes: usize,
    ) -> Result<ViewPlan, TextSourceError> {
        let limit = self.limits.file - FILE_MARGIN;
        if header_bytes >= limit {
            return Err(unsupported(format!(
                "{view_path}: View 파일 머리(View 변수·Variant)가 약 {header_bytes} bytes로 1 MiB 파일 상한을 넘습니다"
            )));
        }
        let (order, kids) = view_tree(&self.children, view_root);
        // 전위 순서를 거꾸로 돌면 자식이 부모보다 먼저 나옵니다.
        let mut subtree: HashMap<StableId, usize> = HashMap::with_capacity(order.len());
        for id in order.iter().rev() {
            let below: usize = kids[id].iter().map(|child| subtree[child]).sum();
            subtree.insert(*id, self.sizes[id] + below);
        }
        let frames: BTreeSet<StableId> = order
            .iter()
            .filter(|id| {
                **id != view_root
                    && matches!(self.records[*id].payload, NodePayload::Frame(_))
                    && subtree[*id] >= self.limits.frame
            })
            .copied()
            .collect();
        let mut weight: HashMap<StableId, usize> = HashMap::with_capacity(order.len());
        let mut parts = BTreeMap::new();
        for id in order.iter().rev() {
            let budget = if *id == view_root {
                limit.saturating_sub(header_bytes)
            } else {
                limit
            };
            // 자식의 몫: 나뉜 Frame은 `$ref` 한 줄, 나머지는 그 자식이 이 파일에 차지할 크기입니다.
            let share = |child: &StableId| {
                if frames.contains(child) {
                    REF_BYTES
                } else {
                    weight[child]
                }
            };
            let mut bytes = self.sizes[id] + kids[id].iter().map(share).sum::<usize>();
            if bytes > budget && !kids[id].is_empty() {
                let groups = partition(&kids[id], share, limit, self.limits.part_target);
                bytes = self.sizes[id] + groups.len() * REF_BYTES;
                parts.insert(*id, groups);
            }
            if bytes > budget {
                return Err(self.too_large(view_path, *id, kids[id].len(), bytes, budget));
            }
            weight.insert(*id, bytes);
        }
        Ok(ViewPlan {
            root: view_root,
            kids,
            frames,
            parts,
        })
    }

    /// 나눌 수 없는 내용의 진단: View 파일, 원인 node(StableId·이름), 직계 자식 수, 어림 크기.
    fn too_large(
        &self,
        view_path: &str,
        id: StableId,
        children: usize,
        bytes: usize,
        budget: usize,
    ) -> TextSourceError {
        let record = self.records[&id];
        let reason = if children == 0 || self.sizes[&id] > budget {
            "node 하나가 파일 상한보다 큽니다"
        } else {
            "하위 파일 참조만으로 파일 상한을 넘습니다"
        };
        unsupported(format!(
            "{view_path}: {reason}: node {id}(이름 {:?}, 직계 자식 {children}개)의 몫이 약 {bytes} bytes로 파일 \
             하나에 쓸 수 있는 {budget} bytes(1 MiB 상한)를 넘습니다",
            record.display_name
        ))
    }
}

/// `root`에서 시작한 tree의 전위 순서와 node마다 자식(StableId 순). `children`에 없는 node는 자식이 없습니다.
fn view_tree(
    children: &BTreeMap<StableId, Vec<StableId>>,
    root: StableId,
) -> (Vec<StableId>, HashMap<StableId, Vec<StableId>>) {
    let mut order = Vec::new();
    let mut kids: HashMap<StableId, Vec<StableId>> = HashMap::new();
    let mut pending = vec![root];
    while let Some(id) = pending.pop() {
        order.push(id);
        let mut list = children.get(&id).cloned().unwrap_or_default();
        list.sort();
        pending.extend(list.iter().copied());
        kids.insert(id, list);
    }
    (order, kids)
}

/// View 하나의 파일 배치.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct ViewPlan {
    pub(super) root: StableId,
    /// node → 자식(StableId 순).
    pub(super) kids: HashMap<StableId, Vec<StableId>>,
    /// 자기 하위 파일이 되는 Frame.
    pub(super) frames: BTreeSet<StableId>,
    /// 자식 목록을 묶음 파일로 나눈 node → 묶음마다 자식(StableId 순).
    pub(super) parts: BTreeMap<StableId, Vec<Vec<StableId>>>,
}

/// 계획한 파일 하나의 구성([`ViewPlan::files`]).
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct PlannedFile {
    /// `design/` 기준 경로.
    pub(super) path: String,
    /// View·Frame 파일은 root node, 묶음 파일은 자식들의 부모. 파일 머리는 이 값과 (View 파일이면) View 머리만의
    /// 함수입니다.
    pub(super) root: FileRoot,
    /// 담은 node(StableId 순).
    pub(super) members: Vec<StableId>,
    /// `$ref`로 가리키는 파일(`design/` 기준 경로, 경로 순).
    pub(super) targets: Vec<String>,
}

impl ViewPlan {
    /// 기록한 배치(나뉜 Frame과 묶음마다 첫 자식)를 `children` tree 위에 다시 세웁니다. 기록이 그 tree와 맞지 않으면
    /// (tree 밖 node, View root를 나눔, 묶음 첫 자식이 그 부모의 자식 순서와 맞지 않음) `None`입니다.
    pub(super) fn rebuild(
        children: &BTreeMap<StableId, Vec<StableId>>,
        root: StableId,
        frames: &BTreeSet<StableId>,
        starts: &BTreeMap<StableId, Vec<StableId>>,
    ) -> Option<ViewPlan> {
        let (_, kids) = view_tree(children, root);
        if frames.contains(&root) || frames.iter().any(|id| !kids.contains_key(id)) {
            return None;
        }
        let mut parts = BTreeMap::new();
        for (owner, first) in starts {
            let list = kids.get(owner)?;
            if first.first() != list.first() || list.is_empty() {
                return None;
            }
            let mut groups: Vec<Vec<StableId>> = Vec::with_capacity(first.len());
            let mut next = first.iter().peekable();
            for child in list {
                if next.peek() == Some(&child) {
                    next.next();
                    groups.push(Vec::new());
                }
                groups.last_mut()?.push(*child);
            }
            if next.next().is_some() {
                return None;
            }
            parts.insert(*owner, groups);
        }
        Some(ViewPlan {
            root,
            kids,
            frames: frames.clone(),
            parts,
        })
    }

    /// 묶음마다 첫 자식(기록에 남기는 묶음 경계).
    pub(super) fn part_starts(&self) -> BTreeMap<StableId, Vec<StableId>> {
        self.parts
            .iter()
            .map(|(owner, groups)| (*owner, groups.iter().map(|group| group[0]).collect()))
            .collect()
    }

    /// 파일 하나의 node(StableId 순)와 그 파일이 참조할 하위 파일. `starts`는 이 파일에 쓰는 root node이고, `refs`는
    /// 이 파일이 따로 참조할 나뉜 Frame(묶음에 든 나뉜 Frame 자식)입니다.
    fn file_nodes(
        &self,
        starts: &[StableId],
        mut refs: Vec<SubFile>,
    ) -> (Vec<StableId>, Vec<SubFile>) {
        let mut members = Vec::new();
        let mut pending = starts.to_vec();
        while let Some(id) = pending.pop() {
            members.push(id);
            match self.parts.get(&id) {
                // 자식 목록을 나눈 node는 나뉜 Frame 자식도 묶음 파일이 참조합니다.
                Some(groups) => {
                    refs.extend((0..groups.len()).map(|index| SubFile::Part(id, index)))
                }
                None => {
                    for child in &self.kids[&id] {
                        if self.frames.contains(child) {
                            refs.push(SubFile::Frame(*child));
                        } else {
                            pending.push(*child);
                        }
                    }
                }
            }
        }
        members.sort();
        (members, refs)
    }

    /// View 하나의 파일(View 파일, Frame 하위 파일, 묶음 파일)과 그 구성. 첫 항목이 View 파일입니다. 파일 이름은
    /// `records`의 표시 이름과 StableId로 정합니다(ADR-0147 결정 2·4).
    pub(super) fn files(
        &self,
        records: &BTreeMap<StableId, &NodeRecord>,
        view_path: &str,
        view_dir: &str,
    ) -> Vec<PlannedFile> {
        let path_of = |file: SubFile| -> String {
            let name = match file {
                SubFile::Frame(id) => frame_file_name(records[&id]),
                SubFile::Part(owner, index) => {
                    part_file_name(records[&owner], &self.parts[&owner], index)
                }
            };
            join(view_dir, &format!("{name}{EXT}"))
        };
        let mut out = Vec::new();
        let mut pending = vec![(view_path.to_owned(), None)];
        while let Some((path, file)) = pending.pop() {
            let (root, (members, refs)) = match file {
                None => (
                    FileRoot::Node(self.root),
                    self.file_nodes(&[self.root], Vec::new()),
                ),
                Some(SubFile::Frame(id)) => {
                    (FileRoot::Node(id), self.file_nodes(&[id], Vec::new()))
                }
                Some(SubFile::Part(owner, index)) => {
                    // 묶음의 나뉜 Frame 자식은 node가 아니라 `$ref`로 씁니다.
                    let (frames, nodes): (Vec<StableId>, Vec<StableId>) = self.parts[&owner][index]
                        .iter()
                        .copied()
                        .partition(|child| self.frames.contains(child));
                    let frames = frames.into_iter().map(SubFile::Frame).collect();
                    (FileRoot::Part(owner), self.file_nodes(&nodes, frames))
                }
            };
            let mut targets: Vec<(String, SubFile)> =
                refs.into_iter().map(|sub| (path_of(sub), sub)).collect();
            targets.sort();
            pending.extend(
                targets
                    .iter()
                    .rev()
                    .map(|(target, sub)| (target.clone(), Some(*sub))),
            );
            out.push(PlannedFile {
                path,
                root,
                members,
                targets: targets.into_iter().map(|(target, _)| target).collect(),
            });
        }
        out
    }
}

/// View 파일이 아닌 하위 파일.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum SubFile {
    /// Frame 하나와 그 아래(`stellar-frame`).
    Frame(StableId),
    /// node 하나의 자식 묶음 하나(`stellar-part`): 부모와 묶음 순번.
    Part(StableId, usize),
}

/// 나뉜 Frame 하위 파일 이름(확장자 제외): 표시 이름 slug와 StableId 접미사(ADR-0147 결정 4).
fn frame_file_name(record: &NodeRecord) -> String {
    format!(
        "{}-{}",
        slug(&record.display_name, "frame"),
        id_suffix(record.id)
    )
}

/// 묶음 파일 이름(확장자 제외, ADR-0147 결정 2). 첫 묶음은 `<부모 이름 slug>.part-<부모 접미사>`, 나머지는
/// `<부모 이름 slug>.part-<부모 접미사>-<시작 자식 접미사>`입니다.
///
/// - 모든 묶음 이름에 부모 접미사가 있어, 부모와 그 자손이 둘 다 묶음을 가지고 이름 slug가 같아도(한국어 이름은 모두
///   `node`) 경로가 겹치지 않습니다. 같은 부모의 묶음끼리는 시작 자식이 서로 달라 겹치지 않습니다.
/// - 첫 묶음은 부모 접미사만이라 첫 자식을 지우거나 더 작은 StableId의 자식이 들어와도 이름이 그대로입니다.
/// - slug에는 `.`이 없어 Frame 하위 파일 이름(`<slug>-<접미사>`)과 겹치지 않습니다.
fn part_file_name(owner: &NodeRecord, groups: &[Vec<StableId>], index: usize) -> String {
    let name = slug(&owner.display_name, "node");
    let owner_suffix = id_suffix(owner.id);
    if index == 0 {
        format!("{name}.part-{owner_suffix}")
    } else {
        format!("{name}.part-{owner_suffix}-{}", id_suffix(groups[index][0]))
    }
}

/// 묶음 경계 hash의 입력 접두(파일 이름 접미사 hash와 겹치지 않게 나눕니다).
const PART_BOUNDARY_DOMAIN: &[u8] = b"stellar/part-boundary/v1\0";

/// 자식 `id`(몫 `bytes`)가 새 묶음을 시작하는지. `PART_BOUNDARY_DOMAIN`과 StableId 16 bytes를 이은 SHA-256의 앞
/// 8 bytes를 big-endian 수 `u`로 읽어 `u / 2^64 < bytes / part_target`이면 시작합니다. 그 자식의 StableId와
/// 크기만 보므로 다른 형제의 편집이 경계를 옮기지 않습니다.
fn starts_part(id: StableId, bytes: usize, part_target: usize) -> bool {
    let mut input = PART_BOUNDARY_DOMAIN.to_vec();
    input.extend_from_slice(&id.to_bytes());
    let digest = ContentHash::compute(&input);
    let mut head = [0u8; 8];
    head.copy_from_slice(&digest.digest()[..8]);
    let point = u128::from(u64::from_be_bytes(head)) * (part_target as u128);
    point < (bytes as u128) << 64
}

/// 자식 목록(StableId 순)을 묶음으로 나눕니다(ADR-0147 결정 2). 경계는 [`starts_part`]가 정하고, 묶음이 `limit`를
/// 넘게 되면 그 앞에서 한 번 더 자릅니다. 다음 [`starts_part`] 경계부터는 다시 같은 묶음이 됩니다.
fn partition(
    children: &[StableId],
    bytes: impl Fn(&StableId) -> usize,
    limit: usize,
    part_target: usize,
) -> Vec<Vec<StableId>> {
    let mut groups = Vec::new();
    let mut current = Vec::new();
    let mut total = 0;
    for child in children {
        let size = bytes(child);
        if !current.is_empty() && (starts_part(*child, size, part_target) || total + size > limit) {
            groups.push(std::mem::take(&mut current));
            total = 0;
        }
        current.push(*child);
        total += size;
    }
    if !current.is_empty() {
        groups.push(current);
    }
    groups
}

/// 프로젝트 전체 의미를 다중 파일 v4로 씁니다. 정확히 복원할 수 없는 의미가 있으면 거부합니다.
///
/// 본체는 [`super::incremental::encode_files`]이고 기준 없이(모든 파일을 렌더링) 부릅니다. 렌더링한 파일은 모두 다시
/// 읽어 의미가 입력과 같은지 확인합니다(손실 저장 없음, ADR-0150 결정 2).
pub fn encode(project: &TextProject) -> Result<EncodedProject, TextSourceError> {
    use super::incremental::{encode_files, LibraryInput, ProjectInput};
    let records = project.document.to_records().map_err(invalid)?;
    let context = project.document.context().live(&project.document);
    let encoded = encode_files(
        &ProjectInput {
            records: &records,
            context: &context,
            library: Some(LibraryInput {
                components: &project.components,
                token_sets: &project.token_sets,
            }),
            images: &project.images,
        },
        None,
    )?;
    let files = encoded.into_rendered()?;
    Ok(EncodedProject {
        spans: span_table(&files, canonical_node_spans),
        files,
    })
}

/// 파일 집합의 node 위치 표. 손으로 고친 디스크 파일도 그 파일 기준 줄입니다([`node_spans`]).
pub fn spans(files: &BTreeMap<String, String>) -> SpanTable {
    span_table(files, node_spans)
}

/// 파일 집합에서 node 하나의 위치(V.10.10, `--source-span`). node가 한 파일에만 있는 원본(읽기 검증을 통과한 원본)에서는
/// [`spans`]의 그 node 항목과 같습니다.
///
/// 위치 tree 읽기는 파일 bytes에 비례해 비쌉니다(ADR-0149 개정: View 50개·node 45,000개에서 약 0.8~1 s). 그래서 node
/// StableId의 정규 표기(소문자)가 든 파일만 먼저 읽고, 거기서 그 node 항목을 찾지 못하면(대문자·escape 같은 다른
/// 표기로 쓴 손 편집, 없는 node) 나머지 파일을 모두 읽습니다. 같은 node가 여러 파일에 있으면 [`spans`]처럼 경로 순서로
/// 마지막 파일입니다(그런 원본은 읽기가 거부합니다).
pub fn node_span(files: &BTreeMap<String, String>, node: StableId) -> Option<SourceSpan> {
    let needle = node.to_string();
    let find = |candidate: bool| {
        span_files(files)
            .filter(|(_, text)| text.contains(needle.as_str()) == candidate)
            .flat_map(|(path, text)| node_spans(path, text))
            .filter(|(id, _)| *id == node)
            .map(|(_, span)| span)
            .last()
    };
    find(true).or_else(|| find(false))
}

/// node 위치 표가 보는 파일: View·Frame·묶음 파일, 컴포넌트 정의, 추가 root 문서의 View 파일.
fn span_files(
    files: &BTreeMap<String, String>,
) -> impl Iterator<Item = (&String, &String)> + Clone {
    files.iter().filter(|(path, _)| {
        path.starts_with("pages/")
            || path.starts_with("components/")
            || (documents::is_documents_path(path) && path.contains("/pages/"))
    })
}

/// `scan`으로 node가 있는 파일의 위치 표를 만듭니다. [`encode`]는 방금 쓴 canonical 텍스트라 빠른 줄 스캔을 씁니다.
fn span_table(
    files: &BTreeMap<String, String>,
    scan: fn(&str, &str) -> Vec<(StableId, SourceSpan)>,
) -> SpanTable {
    span_files(files)
        .flat_map(|(path, text)| scan(path, text))
        .collect()
}

// --- 읽기 ---

/// 읽는 파일의 root: View·Frame 파일은 root node, 묶음 파일은 자식들의 부모(참조한 파일에 있음).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum FileRoot {
    /// View·Frame 파일의 root node.
    Node(StableId),
    /// 묶음 파일의 `parent`.
    Part(StableId),
}

/// 오류에 `path` 파일 안 `steps` 위치를 붙입니다(ADR-0149 결정 5). 오류는 `steps`가 가리키는 값을 읽다 났고, `keys`는
/// 그 값(mapping)의 직접 키로 허용된 이름입니다(모르면 `None`). 모르는 키 오류는 [`locate_unknown_key`]로 그 키를
/// 찾고, 정할 수 없거나 다른 오류면 `steps` 위치입니다. `steps`가 비었거나 첫 단계도 닿지 못하면 줄 없이 파일만
/// 붙입니다. 파일을 다시 읽는 일은 오류 경로에서만 합니다.
pub(super) fn locate_error(
    files: &BTreeMap<String, String>,
    path: &str,
    steps: &[Step<'_>],
    keys: Option<&[&str]>,
    error: TextSourceError,
) -> TextSourceError {
    if error.location().is_some() {
        return error;
    }
    let position = files.get(path).and_then(|text| {
        unknown_key_name(&error)
            .and_then(|key| locate_unknown_key(text, steps, key, keys))
            .or_else(|| locate(text, steps))
    });
    error.at(path, position, None)
}

/// `nodes`의 `index`번째 항목 `item`을 읽다 난 오류에 그 항목 위치와 node id 문맥을 붙입니다.
fn item_error(
    files: &BTreeMap<String, String>,
    path: &str,
    index: usize,
    item: &YamlValue,
    error: TextSourceError,
) -> TextSourceError {
    if error.location().is_some() {
        return error;
    }
    let context = match item.get("id").and_then(YamlValue::as_scalar) {
        Some(id) => format!("node {id}"),
        None => format!("nodes의 {}번째 항목", index + 1),
    };
    let keys: &[&str] = if item.get(REF).is_some() {
        &[REF]
    } else {
        &node::DOCUMENT_NODE_KEYS
    };
    let mut steps = vec![Step::Key("nodes"), Step::Index(index)];
    // `layout`·`modifiers` 안에서 난 오류는 그 자리와 문맥을 붙입니다(ADR-0149 개정).
    if let Some(place) = node::inner_place(item, &error) {
        steps.extend(place.steps);
        return locate_error(files, path, &steps, place.keys.as_deref(), error)
            .context(place.context)
            .context(context);
    }
    locate_error(files, path, &steps, Some(keys), error).context(context)
}

/// 파일 안 오류 자리: 오류가 난 값까지의 단계와 그 값(mapping)의 허용 키(모르면 `None`).
pub(crate) type ErrorPlace = (Vec<Step<'static>>, Option<&'static [&'static str]>);

/// 파일 하나(`path`, `design/` 기준)의 `text`를 해석하다 난 오류에 위치를 붙입니다. 문법 오류는 그 줄·열과
/// `yaml-syntax` code입니다. 그 밖의 오류는 `place`가 읽은 값에서 고른 자리([`ErrorPlace`])로 [`locate_error`]와 같이
/// 정합니다: 모르는 키는 그 자리의 직접 키이고 허용 키가 아니면 그 줄·열, 아니면 그 자리 아래에 한 번만 있는 같은
/// 이름의 줄·열입니다. 다중 파일 reader와 컴포넌트 원본만 읽는 경로(`component_source`)가 같은 위치를 내게 합니다
/// (ADR-0149 개정, ADR-0165 결정 4). 오류 경로에서만 파일을 다시 읽습니다.
pub(crate) fn locate_file_error(
    path: &str,
    text: &str,
    place: impl FnOnce(&YamlValue, &TextSourceError) -> ErrorPlace,
    error: TextSourceError,
) -> TextSourceError {
    if error.location().is_some() {
        return error;
    }
    let value = match load_restricted(text) {
        Ok(value) => value,
        Err(loader) => return syntax_error(path, loader),
    };
    let (steps, keys) = place(&value, &error);
    let files = BTreeMap::from([(path.to_owned(), text.to_owned())]);
    locate_error(&files, path, &steps, keys, error)
}

/// 제한 loader 문법 오류를 그 파일 위치와 `yaml-syntax` code로 바꿉니다.
fn syntax_error(path: &str, error: LoaderError) -> TextSourceError {
    let position = (error.line > 0).then_some(Position {
        line: error.line,
        col: error.col,
    });
    invalid(format!("{}({})", error.message, error.kind.code())).at(
        path,
        position,
        Some("yaml-syntax"),
    )
}

/// 남은 Git 병합 충돌 표시를 오류로 만듭니다(ADR-0149 결정 6). 경로 순서로 첫 파일의 첫 표시 줄입니다.
pub(crate) fn merge_conflict(files: &BTreeMap<String, String>) -> Option<TextSourceError> {
    files.iter().find_map(|(path, text)| {
        conflict_marker(text).map(|position| {
            invalid(
                "Git 병합 충돌 표시가 남아 있습니다. `stellar merge-driver resolve`로 해결하거나 표시를 지우세요",
            )
            .at(path, Some(position), Some("merge-conflict"))
        })
    })
}

/// node 항목 하나의 원본 위치.
struct NodeOrigin {
    id: StableId,
    /// `Reader::origin_files` 번호.
    file: usize,
    /// `nodes` 항목 번호.
    index: usize,
}

/// node 항목 `bindings` 목록의 항목 하나의 원본 위치.
struct BindingOrigin {
    id: StableId,
    /// `Reader::origin_files` 번호.
    file: usize,
    /// 그 binding을 가진 `nodes` 항목 번호.
    node: usize,
    /// `bindings` 항목 번호.
    index: usize,
}

struct Reader<'a> {
    files: &'a BTreeMap<String, String>,
    /// [`decode_lenient`]: 집합에 없는 참조 대상(View·하위 파일)은 건너뛰고, 참조하지 않은 파일은 거부하지 않습니다.
    lenient: bool,
    used: BTreeSet<String>,
    records: DocumentRecords,
    /// 읽은 View·Frame·묶음 파일(`origins`·`binding_origins`의 파일 번호).
    origin_files: Vec<String>,
    /// `records.nodes` 순서의 원본 위치. validator 위반 위치에 씁니다. 문서 모델을 만들 때 `records`를 넘겨주므로,
    /// StableId로 찾는 위반(modifier·속성·layout·가이드)을 위해 id도 함께 둡니다.
    origins: Vec<NodeOrigin>,
    /// `records.bindings` 순서의 원본 위치. Binding 위반은 binding id만 알려 주므로 id로 찾습니다.
    binding_origins: Vec<BindingOrigin>,
    /// View StableId → View 파일.
    view_paths: BTreeMap<StableId, String>,
    /// 페이지 StableId → `pages` 항목 번호.
    page_indexes: BTreeMap<StableId, usize>,
}

impl Reader<'_> {
    fn load(&mut self, path: &str) -> Result<YamlValue, TextSourceError> {
        let source = self
            .files
            .get(path)
            .ok_or_else(|| invalid(format!("참조한 파일이 없습니다: {path}")))?;
        if !self.used.insert(path.to_owned()) {
            return Err(invalid(format!("같은 파일을 두 번 참조합니다: {path}")));
        }
        load_restricted(source).map_err(|e| syntax_error(path, e))
    }

    /// View·Frame·묶음 파일의 `nodes`를 읽습니다. View·Frame 파일은 root node의 부모가, 묶음 파일은 `parent`가
    /// 참조한 파일(`outer`)에 있어야 합니다. 묶음 파일이 참조한 Frame 하위 파일은 root의 부모가 그 묶음의 `parent`여도
    /// 됩니다(묶음에 든 나뉜 Frame 자식, ADR-0147 결정 2). `depth`는 View 파일에서 몇 번 `$ref`를 따라왔는지입니다.
    fn nodes(
        &mut self,
        path: &str,
        value: &YamlValue,
        root: FileRoot,
        outer: &BTreeSet<StableId>,
        depth: u32,
    ) -> Result<(), TextSourceError> {
        let files = self.files;
        // `$ref` 두 번에 node 깊이가 하나 이상 늘어납니다([`MAX_REF_DEPTH`]). 그보다 깊은 참조는 문서 깊이 상한 안의
        // 문서가 아니므로 재귀 전에 거부합니다.
        if depth > MAX_REF_DEPTH {
            return Err(invalid(format!(
                "$ref를 {depth}번 따라왔습니다(상한 {MAX_REF_DEPTH}: 문서 깊이 상한 {MAX_NODE_DEPTH}의 두 배)"
            ))
            .at(path, None, None));
        }
        let mut ids = BTreeSet::new();
        let mut refs = Vec::new();
        let mut parents = Vec::new();
        let mut last = None;
        let items = sequence(value, "nodes")
            .map_err(|e| locate_error(files, path, &[Step::Key("nodes")], None, e))?;
        let file = self.origin_files.len();
        self.origin_files.push(path.to_owned());
        for (index, item) in items.iter().enumerate() {
            let at = |error| item_error(files, path, index, item, error);
            if item.get(REF).is_some() {
                fields(item, &[REF]).map_err(at)?;
                let target = get(item, REF).and_then(|target| resolve_ref(path, target));
                refs.push((target.map_err(at)?, index));
                continue;
            }
            if !refs.is_empty() {
                return Err(at(invalid("$ref 항목은 node 뒤에 씁니다")));
            }
            let ((record, stack, layout), guides, bindings) =
                node::parse_document_node(item).map_err(at)?;
            if last.is_some_and(|prev| prev >= record.id) {
                return Err(at(invalid("node는 StableId 오름차순, 중복 없이 씁니다")));
            }
            last = Some(record.id);
            ids.insert(record.id);
            parents.push((record.id, record.parent, index));
            self.origins.push(NodeOrigin {
                id: record.id,
                file,
                index,
            });
            self.binding_origins
                .extend(
                    bindings
                        .iter()
                        .enumerate()
                        .map(|(k, binding)| BindingOrigin {
                            id: binding.id,
                            file,
                            node: index,
                            index: k,
                        }),
                );
            self.records.nodes.push(record);
            self.records.modifier_stacks.extend(stack);
            self.records.layout_records.extend(layout);
            self.records.node_guides.extend(guides);
            self.records.bindings.extend(bindings);
        }
        match root {
            FileRoot::Node(root) if !ids.contains(&root) => {
                return Err(locate_error(
                    files,
                    path,
                    &[Step::Key("nodes")],
                    None,
                    invalid(format!("파일 root node {root}가 없습니다")),
                ));
            }
            FileRoot::Part(owner) => {
                if !outer.contains(&owner) || ids.contains(&owner) {
                    return Err(locate_error(
                        files,
                        path,
                        &[Step::Key("parent")],
                        None,
                        invalid(format!(
                            "묶음 파일의 parent {owner}는 참조한 파일에 있어야 합니다"
                        )),
                    ));
                }
                // 자식은 node이거나 Frame `$ref`입니다. `$ref`만 있는 묶음은 대상 Frame root의 부모를 아래에서 봅니다.
                if refs.is_empty() && !parents.iter().any(|(_, parent, _)| *parent == Some(owner)) {
                    return Err(locate_error(
                        files,
                        path,
                        &[Step::Key("nodes")],
                        None,
                        invalid(format!("묶음 파일에 parent {owner}의 자식이 없습니다")),
                    ));
                }
            }
            FileRoot::Node(_) => {}
        }
        for (id, parent, index) in parents {
            let ok = match root {
                FileRoot::Node(root) if id == root => parent.is_none_or(|p| outer.contains(&p)),
                FileRoot::Part(owner) if parent == Some(owner) => true,
                _ => parent.is_some_and(|p| ids.contains(&p)),
            };
            if !ok {
                return Err(item_error(
                    files,
                    path,
                    index,
                    &items[index],
                    invalid("부모가 이 파일(하위 파일 root는 참조한 파일)에 없습니다"),
                ));
            }
        }
        if let Some(pair) = refs.windows(2).find(|w| w[0].0 >= w[1].0) {
            let index = pair[1].1;
            return Err(item_error(
                files,
                path,
                index,
                &items[index],
                invalid("$ref는 경로 오름차순, 중복 없이 씁니다"),
            ));
        }
        // 묶음 파일의 Frame `$ref`는 그 묶음 `parent`의 자식일 수 있습니다. 묶음 `$ref`는 이 파일의 node만 `parent`로
        // 받아, 같은 부모의 묶음이 서로 참조하지 않습니다.
        let frame_outer = match root {
            FileRoot::Part(owner) if !refs.is_empty() => {
                let mut scope = ids.clone();
                scope.insert(owner);
                Some(scope)
            }
            _ => None,
        };
        for (target, index) in refs {
            if self.lenient && !files.contains_key(&target) {
                continue;
            }
            let value = self
                .load(&target)
                .map_err(|e| item_error(files, path, index, &items[index], e))?;
            let root = parse_sub_head(files, &target, &value)?;
            let outer = match root {
                FileRoot::Node(_) => frame_outer.as_ref().unwrap_or(&ids),
                FileRoot::Part(_) => &ids,
            };
            self.nodes(&target, &value, root, outer, depth + 1)?;
        }
        Ok(())
    }

    /// node 하나의 첫 원본 위치. `records`를 문서 모델에 넘긴 뒤에도 찾도록 `origins`의 id로 찾습니다.
    fn origin_of(&self, node: StableId) -> Option<&NodeOrigin> {
        self.origins.iter().find(|origin| origin.id == node)
    }

    /// validator 위반 위치를 원본 파일·줄로 바꿉니다.
    fn violation_place(
        &self,
        location: &ViolationLocation,
    ) -> Option<(String, Vec<Step<'static>>)> {
        let node_item = |origin: Option<&NodeOrigin>| {
            origin.map(|origin| {
                (
                    self.origin_files[origin.file].clone(),
                    vec![Step::Key("nodes"), Step::Index(origin.index)],
                )
            })
        };
        match location {
            ViolationLocation::Node { index, .. } => node_item(self.origins.get(*index)),
            ViolationLocation::ModifierStack { owner: node, .. }
            | ViolationLocation::Modifier { node, .. }
            | ViolationLocation::PathElement { node, .. }
            | ViolationLocation::Property { node, .. } => node_item(self.origin_of(*node)),
            ViolationLocation::View(id) => self
                .view_paths
                .get(id)
                .map(|path| (path.clone(), vec![Step::Key("view")])),
            ViolationLocation::Page(id) => self.page_indexes.get(id).map(|index| {
                (
                    DOCUMENT_PATH.to_owned(),
                    vec![Step::Key("pages"), Step::Index(*index)],
                )
            }),
            ViolationLocation::Document(_) => {
                Some((DOCUMENT_PATH.to_owned(), vec![Step::Key("document")]))
            }
            ViolationLocation::Typography(_) => {
                Some((CATALOG_PATH.to_owned(), vec![Step::Key("text-styles")]))
            }
        }
    }

    /// Binding 위반 위치: 그 binding 항목의 해당 키. 위반의 보고 위치(`ViolationLocation::Property`)에는 node 대신
    /// binding id가 있어 node 원본으로는 찾지 못하므로 binding 원본에서 찾습니다. id가 겹친 위반은 validator가 위반으로
    /// 센 두 번째 항목입니다(하나뿐이면 다른 영속 id와 겹친 그 항목).
    fn binding_place(&self, violation: &BindingViolation) -> Option<(String, Vec<Step<'static>>)> {
        let id = violation.binding();
        let mut found = self.binding_origins.iter().filter(|origin| origin.id == id);
        let first = found.next();
        let (origin, key) = match violation {
            BindingViolation::DuplicateId { .. } => (found.next().or(first)?, "id"),
            BindingViolation::ForeignOwner { .. } => (first?, "owner"),
            BindingViolation::TargetMissing { .. }
            | BindingViolation::EmptyTarget { .. }
            | BindingViolation::DuplicateTarget { .. } => (first?, "property"),
        };
        Some((
            self.origin_files[origin.file].clone(),
            vec![
                Step::Key("nodes"),
                Step::Index(origin.node),
                Step::Key("bindings"),
                Step::Index(origin.index),
                Step::Key(key),
            ],
        ))
    }

    /// 문서 모델을 만들지 못한 오류에 첫 위반의 원본 위치를 붙입니다. id 중복이면 먼저 나온 곳도 적습니다.
    fn model_error(&self, error: LoadModelError) -> TextSourceError {
        let LoadModelError::Invalid(validation) = &error else {
            return invalid(error);
        };
        let Some(first) = validation.violations.first() else {
            return invalid(error);
        };
        let files = self.files;
        let mut message = error.to_string();
        if let DocumentViolation::DuplicateId { first: earlier, .. } = first {
            if let Some((path, steps)) = self.violation_place(earlier) {
                let place = files
                    .get(&path)
                    .and_then(|text| locate(text, &steps))
                    .map_or(path.clone(), |at| format!("{path}:{}:{}", at.line, at.col));
                message.push_str(&format!(" (먼저 나온 곳 {place})"));
            }
        }
        let place = match first {
            DocumentViolation::Binding { violation } => self.binding_place(violation),
            _ => self.violation_place(&first.location()),
        };
        match place {
            Some((path, steps)) => locate_error(files, &path, &steps, None, invalid(message)),
            None => invalid(message),
        }
    }
}

/// 문서 파일(`document.stellar.yaml`)의 키·머리·문서 정의를 읽고 페이지 목록을 돌려줍니다. 오류는 그 위치를 붙입니다
/// (ADR-0149 결정 5). [`decode`]와 쓰기 확인([`super::incremental`])이 함께 씁니다.
pub(super) fn parse_document_head<'v>(
    files: &BTreeMap<String, String>,
    document: &'v YamlValue,
) -> Result<(DocumentDefinition, &'v [YamlValue]), TextSourceError> {
    let at_document =
        |steps: &[Step<'_>], keys, error| locate_error(files, DOCUMENT_PATH, steps, keys, error);
    fields(document, &DOCUMENT_FILE_KEYS)
        .map_err(|e| at_document(&[], Some(&DOCUMENT_FILE_KEYS), e))?;
    check_header(files, DOCUMENT_PATH, document, "stellar-document")?;
    let definition = (|| {
        let doc = field(document, "document")?;
        fields(doc, &DOCUMENT_KEYS)?;
        Ok(DocumentDefinition::new(
            css::parse_id(get(doc, "id")?)?,
            get(doc, "display_name")?.to_owned(),
        ))
    })()
    .map_err(|e| at_document(&[Step::Key("document")], Some(&DOCUMENT_KEYS), e))?;
    let pages =
        sequence(document, "pages").map_err(|e| at_document(&[Step::Key("pages")], None, e))?;
    Ok((definition, pages))
}

/// 문서 파일 `pages`의 `page_index`번째 항목: 페이지 정의와 View 참조 목록.
pub(super) fn parse_page_head<'v>(
    files: &BTreeMap<String, String>,
    page_index: usize,
    page: &'v YamlValue,
) -> Result<(PageDefinition, &'v [YamlValue]), TextSourceError> {
    let page_at = [Step::Key("pages"), Step::Index(page_index)];
    (|| {
        fields(page, &PAGE_KEYS)?;
        Ok((
            PageDefinition::new(
                css::parse_id(get(page, "id")?)?,
                get(page, "display_name")?.to_owned(),
            ),
            sequence(page, "views")?,
        ))
    })()
    .map_err(|e| locate_error(files, DOCUMENT_PATH, &page_at, Some(&PAGE_KEYS), e))
}

/// 문서 파일의 View 참조 하나: `pages/` 아래 View 파일 경로(`design/` 기준).
pub(super) fn parse_view_ref(
    files: &BTreeMap<String, String>,
    page_index: usize,
    view_index: usize,
    view_ref: &YamlValue,
) -> Result<String, TextSourceError> {
    let ref_at = [
        Step::Key("pages"),
        Step::Index(page_index),
        Step::Key("views"),
        Step::Index(view_index),
    ];
    (|| {
        let path = text(view_ref)?.to_owned();
        if !path.starts_with("pages/") {
            return Err(invalid(format!(
                "View 파일은 pages/ 아래에 있어야 합니다: {path}"
            )));
        }
        resolve_ref(DOCUMENT_PATH, &path)?;
        Ok(path)
    })()
    .map_err(|e| locate_error(files, DOCUMENT_PATH, &ref_at, None, e))
}

/// View 파일 `path`의 머리: 키·형식·버전, View 정의, 변수·Variant(없으면 `None`). View schema 5(ADR-0161 결정 4)도
/// 받고, 표기와 버전이 맞지 않으면 `schema_version` 줄의 오류입니다.
pub(super) fn parse_view_head(
    files: &BTreeMap<String, String>,
    path: &str,
    value: &YamlValue,
) -> Result<(ViewDefinition, Option<ViewVariantModel>), TextSourceError> {
    let at_view = |steps: &[Step<'_>], keys, error| locate_error(files, path, steps, keys, error);
    fields(value, &VIEW_FILE_KEYS).map_err(|e| at_view(&[], Some(&VIEW_FILE_KEYS), e))?;
    check_header(files, path, value, "stellar-view")?;
    // View mapping의 키: 필수 셋과 있을 때만 쓰는 [`super::view_data::VIEW_KEYS`].
    let view_allowed: Vec<&str> = VIEW_REQUIRED_KEYS
        .into_iter()
        .chain(super::view_data::VIEW_KEYS)
        .collect();
    let at_mapping = |e| at_view(&[Step::Key("view")], Some(&view_allowed), e);
    let view = field(value, "view").map_err(at_mapping)?;
    let mut view_keys = VIEW_REQUIRED_KEYS.to_vec();
    view_keys.extend(
        super::view_data::VIEW_KEYS
            .iter()
            .filter(|k| view.get(k).is_some()),
    );
    fields(view, &view_keys).map_err(at_mapping)?;
    // 값 오류는 그 키 줄입니다(ADR-0149 개정). 고치기 전에는 `view` 줄이었습니다.
    let at_key =
        |key: &'static str| move |e| at_view(&[Step::Key("view"), Step::Key(key)], None, e);
    let root = get(view, "root_frame")
        .and_then(css::parse_id)
        .map_err(at_key("root_frame"))?;
    let view_id = get(view, "id")
        .and_then(css::parse_id)
        .map_err(at_key("id"))?;
    let display_name = get(view, "display_name").map_err(at_key("display_name"))?;
    let view_definition = ViewDefinition::new(view_id, display_name.to_owned(), root);
    let variant_fields = super::view_data::read_variant_fields(view).map_err(at_mapping)?;
    // 표기와 버전이 맞지 않으면 `schema_version` 줄입니다.
    get(value, "schema_version")
        .and_then(|version| variant_fields.check_version(version))
        .map_err(|e| at_view(&[Step::Key("schema_version")], None, e))?;
    let variants = variant_fields
        .into_model(view_definition.id)
        .map_err(|e| at_view(&[Step::Key("view")], None, e))?;
    Ok((view_definition, variants))
}

/// `$ref`로 닿은 하위 파일 `path`의 머리(ADR-0147 결정 5): Frame 하위 파일(`stellar-frame`)이면 root Frame, 묶음
/// 파일(`stellar-part`)이면 `parent`. 그 밖의 형식은 거부합니다.
pub(super) fn parse_sub_head(
    files: &BTreeMap<String, String>,
    path: &str,
    value: &YamlValue,
) -> Result<FileRoot, TextSourceError> {
    let at = |steps: &[Step<'_>], keys, error| locate_error(files, path, steps, keys, error);
    let format = get(value, "format").map_err(|e| at(&[Step::Key("format")], None, e))?;
    match format {
        FRAME_FORMAT => {
            fields(value, &FRAME_FILE_KEYS).map_err(|e| at(&[], Some(&FRAME_FILE_KEYS), e))?;
            check_header(files, path, value, FRAME_FORMAT)?;
            let frame = get(value, "frame")
                .and_then(css::parse_id)
                .map_err(|e| at(&[Step::Key("frame")], None, e))?;
            Ok(FileRoot::Node(frame))
        }
        PART_FORMAT => {
            fields(value, &PART_FILE_KEYS).map_err(|e| at(&[], Some(&PART_FILE_KEYS), e))?;
            check_header(files, path, value, PART_FORMAT)?;
            let owner = get(value, "parent")
                .and_then(css::parse_id)
                .map_err(|e| at(&[Step::Key("parent")], None, e))?;
            Ok(FileRoot::Part(owner))
        }
        other => Err(at(
            &[Step::Key("format")],
            None,
            unsupported(format!(
                "하위 파일 형식(stellar-frame·stellar-part)이 아닙니다: {other}"
            )),
        )),
    }
}

/// `files`의 컴포넌트(interface 포함)·token set 파일을 읽어 library를 만듭니다(다른 경로는 건너뜀). token set은 id
/// 순이고 같은 id가 둘이면 뒤 파일의 `set` 줄 오류입니다. 파일을 읽다 난 오류는 그 파일 위치를 붙입니다.
pub(super) fn decode_library(
    files: &BTreeMap<String, String>,
) -> Result<(ComponentLibrary, Vec<TokenSetSource>), TextSourceError> {
    decode_library_with(files, false)
}

/// 파일 집합의 library 부분(컴포넌트 정의·interface·token set 파일)만 [`decode`]와 같은 규칙으로 읽습니다. 다른 경로는
/// 건너뜁니다. [`decode`]는 library 밖 단계(문서·View·catalog·Context·참조 규칙)가 interface 파일에 기대지 않으므로,
/// interface 파일 하나만 다른 원본 집합들은 "interface 파일을 모두 뺀 집합이 [`decode`]로 읽힘"과 "이 함수가 읽힘"이 함께
/// 참일 때만 [`decode`]로 읽힙니다. merge driver의 interface 판정이 프로젝트 해석을 한 번만 하도록 씁니다(ADR-0164 결정
/// 9).
pub fn decode_library_files(
    files: &BTreeMap<String, String>,
) -> Result<(ComponentLibrary, Vec<TokenSetSource>), TextSourceError> {
    decode_library_with(files, false)
}

/// [`decode_library`]. `lenient`이면 컴포넌트 정의가 집합에 없는 interface 파일은 건너뜁니다([`decode_lenient`]).
fn decode_library_with(
    files: &BTreeMap<String, String>,
    lenient: bool,
) -> Result<(ComponentLibrary, Vec<TokenSetSource>), TextSourceError> {
    let mut components = ComponentLibrary::new();
    let mut token_sets = Vec::new();
    let mut token_paths = Vec::new();
    for (path, source) in files {
        let at_file = |error| locate_error(files, path, &[], None, error);
        if path.starts_with("components/") {
            ComponentSource::from_text(source)
                .map_err(|error| component_source::locate_error(path, source, error))?
                .add_to(&mut components)
                .map_err(at_file)?;
        } else if path.starts_with("tokens/") {
            // 최상위 허용 키를 넘겨, 모르는 최상위 키가 안쪽 정상 키와 이름이 같아도 그 줄을 찾습니다(ADR-0149 개정).
            token_sets.push(
                token::decode(source)
                    .map_err(|e| locate_error(files, path, &[], Some(&token::FILE_KEYS), e))?,
            );
            token_paths.push(path);
        }
    }
    let mut interfaces = false;
    for (path, source) in files {
        if interface::is_interface_path(path) {
            if lenient && !interface::names_known_component(&components, source) {
                continue;
            }
            interface::apply(&mut components, path, source)
                .map_err(|e| locate_error(files, path, &[], Some(&interface::FILE_KEYS), e))?;
            interfaces = true;
        }
    }
    if interfaces {
        components = interface::validate_library(components)?;
    }
    let mut ids = BTreeSet::new();
    if let Some(index) = token_sets.iter().position(|set| !ids.insert(set.id)) {
        return Err(locate_error(
            files,
            token_paths[index],
            &[Step::Key("set")],
            None,
            invalid("중복 token set id"),
        ));
    }
    token_sets.sort_by_key(|set| set.id);
    Ok((components, token_sets))
}

/// 다중 파일 v4를 읽어 프로젝트 의미를 재구축합니다.
///
/// 오류에는 파일·줄·열을 붙입니다(ADR-0149 결정 5). 읽지 못한 원본에 Git 병합 충돌 표시가 남아 있으면 다른 원인보다
/// 그 표시를 먼저 알립니다(결정 6).
pub fn decode(files: &BTreeMap<String, String>) -> Result<TextProject, TextSourceError> {
    decode_files(files, false).map_err(|error| merge_conflict(files).unwrap_or(error))
}

/// 파일 집합의 일부만 아는 문맥에서 읽습니다(Git merge driver의 줄 병합 결과 확인, ADR-0153 개정 3). [`decode`]와
/// 같되 집합에 없는 View·Frame·묶음 참조 대상은 건너뛰고(그 아래 node는 결과에 없음), 어디서도 참조하지 않은 파일과
/// 컴포넌트 정의가 집합에 없는 interface 파일은 거부하지 않습니다. 나머지(문법, 키, 순서, 부모, 같은 속성 binding
/// 중복 같은 문서 검증, schema 표기)는 [`decode`]와 같이 거부합니다. 결과는 원본 전체의 의미가 아니므로 확인에만 씁니다.
pub fn decode_lenient(files: &BTreeMap<String, String>) -> Result<TextProject, TextSourceError> {
    decode_files(files, true).map_err(|error| merge_conflict(files).unwrap_or(error))
}

fn decode_files(
    files: &BTreeMap<String, String>,
    lenient: bool,
) -> Result<TextProject, TextSourceError> {
    for path in files.keys() {
        let known = path == DOCUMENT_PATH
            || path == CATALOG_PATH
            || path == CONTEXT_PATH
            || (path.starts_with("pages/") && path.ends_with(EXT))
            || (path.starts_with("components/")
                && path.ends_with(EXT)
                && path.matches('/').count() == 1)
            || (path.starts_with("tokens/")
                && path.ends_with(EXT)
                && path.matches('/').count() == 1)
            || interface::is_interface_path(path)
            || documents::is_documents_path(path);
        if !known {
            return Err(invalid("텍스트 원본이 모르는 경로의 파일입니다").at(path, None, None));
        }
    }
    let mut reader = Reader {
        files,
        lenient,
        used: BTreeSet::new(),
        records: DocumentRecords::new(DocumentDefinition::new(StableId::NIL, String::new())),
        origin_files: Vec::new(),
        origins: Vec::new(),
        binding_origins: Vec::new(),
        view_paths: BTreeMap::new(),
        page_indexes: BTreeMap::new(),
    };
    let at_document =
        |steps: &[Step<'_>], keys, error| locate_error(files, DOCUMENT_PATH, steps, keys, error);
    let document = reader
        .load(DOCUMENT_PATH)
        .map_err(|e| e.at(DOCUMENT_PATH, None, None))?;
    let (mut definition, pages) = parse_document_head(files, &document)?;
    for (page_index, page) in pages.iter().enumerate() {
        let page_at = [Step::Key("pages"), Step::Index(page_index)];
        let (mut page_definition, view_refs) = parse_page_head(files, page_index, page)?;
        reader.page_indexes.insert(page_definition.id, page_index);
        for (view_index, view_ref) in view_refs.iter().enumerate() {
            let ref_at = [
                Step::Key("pages"),
                Step::Index(page_index),
                Step::Key("views"),
                Step::Index(view_index),
            ];
            let path = parse_view_ref(files, page_index, view_index, view_ref)?;
            if lenient && !files.contains_key(&path) {
                continue;
            }
            let value = reader
                .load(&path)
                .map_err(|e| at_document(&ref_at, None, e))?;
            let at_view =
                |steps: &[Step<'_>], keys, error| locate_error(files, &path, steps, keys, error);
            let (view_definition, variants) = parse_view_head(files, &path, &value)?;
            let root = view_definition.root_frame;
            reader.view_paths.insert(view_definition.id, path.clone());
            page_definition
                .add_view(view_definition)
                .map_err(|e| at_view(&[Step::Key("view")], None, invalid(e)))?;
            reader.records.view_variants.extend(variants);
            reader.nodes(&path, &value, FileRoot::Node(root), &BTreeSet::new(), 0)?;
        }
        definition
            .add_page(page_definition)
            .map_err(|e| at_document(&page_at, None, invalid(e)))?;
    }
    // catalog·token·interface·Context 파일은 해석 함수가 안에서 키를 검사합니다. 오류 위치 찾기에는 그 모듈의 최상위
    // 허용 키(`FILE_KEYS`)를 넘깁니다. 그래서 모르는 최상위 키가 안쪽 정상 키와 이름이 같아도 그 줄입니다(ADR-0149
    // 개정). 안쪽 mapping의 모르는 키는 그 이름이 안쪽 한 곳에만 있을 때 정하고, 아니면 파일만 붙입니다.
    let at_catalog =
        |steps: &[Step<'_>], error| locate_error(files, CATALOG_PATH, steps, None, error);
    let catalog = catalog::decode(
        files
            .get(CATALOG_PATH)
            .ok_or_else(|| invalid("asset catalog가 없습니다").at(CATALOG_PATH, None, None))?,
    )
    .map_err(|e| locate_error(files, CATALOG_PATH, &[], Some(&catalog::FILE_KEYS), e))?;
    reader.used.insert(CATALOG_PATH.to_owned());
    for document_id in catalog.text_styles.keys() {
        if *document_id != definition.id {
            return Err(at_catalog(
                &[Step::Key("text-styles")],
                invalid("catalog의 Text style 표가 다른 문서를 가리킵니다"),
            ));
        }
    }
    if let Some(styles) = catalog.text_styles.get(&definition.id) {
        if styles.is_empty() {
            return Err(at_catalog(
                &[Step::Key("text-styles")],
                invalid("빈 Text style 표는 catalog에 쓰지 않습니다"),
            ));
        }
        definition.text_styles = styles.clone();
    }
    let (components, token_sets) = decode_library_with(files, lenient)?;
    for path in files.keys() {
        // 추가 root 문서는 [`documents::decode`]가 읽습니다. 이 문서 하나의 의미에는 들어가지 않습니다.
        if path.starts_with("components/")
            || path.starts_with("tokens/")
            || interface::is_interface_path(path)
            || documents::is_documents_path(path)
        {
            reader.used.insert(path.clone());
        }
    }
    let context_set = match files.get(CONTEXT_PATH) {
        Some(source) => {
            reader.used.insert(CONTEXT_PATH.to_owned());
            let set = context::decode(source).map_err(|e| {
                locate_error(files, CONTEXT_PATH, &[], Some(&context::FILE_KEYS), e)
            })?;
            if set.is_empty() {
                return Err(invalid("빈 Context 원본은 쓰지 않습니다").at(
                    CONTEXT_PATH,
                    None,
                    None,
                ));
            }
            Some(set)
        }
        None => None,
    };
    if let Some(unused) = files
        .keys()
        .find(|path| !lenient && !reader.used.contains(*path))
    {
        return Err(invalid("어디서도 참조하지 않은 파일입니다").at(unused, None, None));
    }
    let mut records = std::mem::replace(
        &mut reader.records,
        DocumentRecords::new(DocumentDefinition::new(StableId::NIL, String::new())),
    );
    records.definition = definition;
    let (mut document, _) =
        DocumentModel::from_records(records).map_err(|e| reader.model_error(e))?;
    if let Some(set) = context_set {
        document.replace_context(set);
    }
    Ok(TextProject {
        document,
        components,
        token_sets,
        images: catalog.images,
    })
}

// --- 디스크 ---

/// `design/` 아래 `.stellar.yaml` 파일 하나(읽기 전 목록).
struct SourceEntry {
    /// `design/` 기준 경로.
    relative: String,
    /// 실제 경로.
    path: std::path::PathBuf,
    /// 파일 크기(metadata).
    len: u64,
}

/// 목록에서 symlink를 만났을 때.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Symlinks {
    /// 거부합니다(읽기).
    Reject,
    /// 세지 않고 건너뜁니다(쓰기 한도 검사: 그런 원본은 읽기가 어차피 거부합니다). 목록 오류(UTF-8이 아닌 이름 포함)는
    /// I/O 오류입니다.
    Skip,
}

/// 파일 하나를 읽은 실패를 그 경로의 오류로 바꿉니다(ADR-0149 결정 5). `limit`보다 큰 파일은 `file-too-large`
/// 입니다. `limit`이 파일 하나 상한보다 작으면 원본 전체 상한에 걸린 것입니다.
fn read_error(relative: &str, limit: u64, error: std::io::Error) -> TextSourceError {
    if error.kind() != std::io::ErrorKind::FileTooLarge {
        return TextSourceError::from(error).at(relative, None, None);
    }
    let message = if limit < MAX_INPUT_BYTES as u64 {
        format!("텍스트 원본 전체 크기가 상한 {MAX_PROJECT_BYTES} bytes를 넘습니다")
    } else {
        format!("파일 크기가 상한 {MAX_INPUT_BYTES} bytes를 넘습니다")
    };
    invalid(message).at(relative, None, Some("file-too-large"))
}

/// UTF-8이 아닌 원본의 첫 잘못된 byte 위치(줄, 그 줄에서 앞선 문자 수 + 1). 열은 loader와 같이 맨 앞 BOM 다음
/// 문자부터 셉니다(ADR-0149 결정 2).
pub(crate) fn utf8_error(
    relative: &str,
    bytes: &[u8],
    error: &std::str::Utf8Error,
) -> TextSourceError {
    let valid = std::str::from_utf8(&bytes[..error.valid_up_to()]).unwrap_or_default();
    let valid = valid.strip_prefix('\u{feff}').unwrap_or(valid);
    let line = valid.matches('\n').count() + 1;
    let col = valid
        .rsplit('\n')
        .next()
        .map_or(0, |last| last.chars().count())
        + 1;
    invalid("UTF-8이 아닌 텍스트 원본").at(relative, Some(Position { line, col }), None)
}

/// `dir` 아래 `.stellar.yaml` 파일을 내용을 읽지 않고 모읍니다. 읽기는 파일 수 상한을 넘는 순간 멈춥니다.
/// AppleDouble 파일(`._` 이름과 그 머리)은 원본이 아니라 건너뜁니다(ADR-0149 결정 7).
fn collect(
    dir: &Path,
    prefix: &str,
    symlinks: Symlinks,
    out: &mut Vec<SourceEntry>,
) -> Result<(), TextSourceError> {
    let at_dir = |error: std::io::Error| {
        let error = TextSourceError::from(error);
        if prefix.is_empty() {
            error
        } else {
            error.at(prefix, None, None)
        }
    };
    let mut entries: Vec<_> = fs::read_dir(dir)
        .and_then(|entries| entries.collect::<Result<_, _>>())
        .map_err(at_dir)?;
    entries.sort_by_key(|entry| entry.file_name());
    for entry in entries {
        let Ok(name) = entry.file_name().into_string() else {
            let lossy = join(prefix, &entry.file_name().to_string_lossy());
            // 쓰기 한도 검사에서는 문서 내용이 아니라 디스크 목록 문제라 I/O 오류(InvalidData)로 냅니다. 저장은 이것을
            // 쓰기 실패로 분류합니다(`session::write_limit`, ADR-0164 결정 1). 읽기는 원본 오류(Invalid) 그대로입니다.
            let error = match symlinks {
                Symlinks::Reject => invalid("UTF-8이 아닌 파일 이름"),
                Symlinks::Skip => TextSourceError::from(std::io::Error::new(
                    std::io::ErrorKind::InvalidData,
                    "UTF-8이 아닌 파일 이름",
                )),
            };
            return Err(error.at(lossy, None, None));
        };
        let path = entry.path();
        let relative = join(prefix, &name);
        let metadata = fs::symlink_metadata(&path)
            .map_err(|e| TextSourceError::from(e).at(relative.as_str(), None, None))?;
        let kind = metadata.file_type();
        if kind.is_symlink() {
            if symlinks == Symlinks::Skip {
                continue;
            }
            return Err(
                invalid("텍스트 원본 안의 symlink는 따르지 않습니다").at(relative, None, None)
            );
        }
        if kind.is_dir() {
            collect(&path, &relative, symlinks, out)?;
        } else if name.ends_with(EXT) {
            // macOS가 exFAT 같은 볼륨에 만드는 AppleDouble 파일은 원본이 아닙니다(ADR-0149 결정 7).
            if source_file::is_apple_double(&path)
                .map_err(|e| TextSourceError::from(e).at(relative.as_str(), None, None))?
            {
                continue;
            }
            // 읽기는 상한을 넘는 순간 멈추므로 전체 개수는 모릅니다. 넘은 첫 파일 위치와 "몇 개 이상"을 알립니다.
            if symlinks == Symlinks::Reject && out.len() == MAX_PROJECT_FILES {
                return Err(invalid(format!(
                    "텍스트 원본 파일 수가 {}개 이상으로 상한 {MAX_PROJECT_FILES}개를 넘습니다",
                    MAX_PROJECT_FILES + 1
                ))
                .at(relative, None, Some("file-too-large")));
            }
            out.push(SourceEntry {
                relative,
                path,
                len: metadata.len(),
            });
        }
    }
    Ok(())
}

/// 원본 크기: `design/` 아래 `.stellar.yaml` 파일 수와 bytes 합, 그 가운데 `components/` 바로 아래 컴포넌트 정의
/// 파일의 수와 bytes 합. 읽기와 쓰기가 같은 한도로 검사합니다(ADR-0148).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct SourceSize {
    /// 파일 수.
    pub files: usize,
    /// bytes 합.
    pub bytes: u64,
    /// `components/` 바로 아래 파일 수.
    pub component_files: usize,
    /// `components/` 바로 아래 파일 bytes 합.
    pub component_bytes: u64,
}

/// 원본 크기 한도 하나. 검사 순서이기도 합니다.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum SizeLimit {
    Files,
    Bytes,
    ComponentFiles,
    ComponentBytes,
}

impl SourceSize {
    /// `design/` 기준 경로 `relative`(크기 `len`)인 파일 하나를 셉니다.
    fn add(&mut self, relative: &str, len: u64) {
        self.files += 1;
        self.bytes += len;
        // 컴포넌트 원본만 읽는 경로는 `design/components` 바로 아래 `.stellar.yaml`을 셉니다.
        if relative
            .strip_prefix("components/")
            .is_some_and(|name| !name.contains('/') && name.ends_with(EXT))
        {
            self.component_files += 1;
            self.component_bytes += len;
        }
    }

    fn exceeds(&self, limit: SizeLimit) -> bool {
        match limit {
            SizeLimit::Files => self.files > MAX_PROJECT_FILES,
            SizeLimit::Bytes => self.bytes > MAX_PROJECT_BYTES,
            SizeLimit::ComponentFiles => self.component_files > MAX_COMPONENT_FILES,
            SizeLimit::ComponentBytes => self.component_bytes > MAX_COMPONENT_BYTES,
        }
    }

    /// 넘은 첫 한도.
    fn exceeded(&self) -> Option<SizeLimit> {
        [
            SizeLimit::Files,
            SizeLimit::Bytes,
            SizeLimit::ComponentFiles,
            SizeLimit::ComponentBytes,
        ]
        .into_iter()
        .find(|limit| self.exceeds(*limit))
    }

    /// [`MAX_PROJECT_FILES`]·[`MAX_PROJECT_BYTES`]와 컴포넌트 몫의 [`MAX_COMPONENT_FILES`]·[`MAX_COMPONENT_BYTES`]
    /// 안인지 검사합니다. 넘으면 위치 없는 Invalid입니다. [`read_dir`]는 그 한도를 처음 넘긴 파일 위치와
    /// `file-too-large` code를 붙입니다(ADR-0149 결정 5).
    pub fn check(self) -> Result<(), TextSourceError> {
        let Some(limit) = self.exceeded() else {
            return Ok(());
        };
        Err(invalid(match limit {
            SizeLimit::Files => format!(
                "텍스트 원본 파일 수 {}개가 상한 {MAX_PROJECT_FILES}개를 넘습니다",
                self.files
            ),
            SizeLimit::Bytes => format!(
                "텍스트 원본 전체 크기 {} bytes가 전체 상한 {MAX_PROJECT_BYTES} bytes(1 GiB)를 넘습니다",
                self.bytes
            ),
            SizeLimit::ComponentFiles => format!(
                "컴포넌트 원본(components/) 파일 수 {}개가 컴포넌트 상한 {MAX_COMPONENT_FILES}개를 넘습니다",
                self.component_files
            ),
            SizeLimit::ComponentBytes => format!(
                "컴포넌트 원본(components/) 크기 {} bytes가 컴포넌트 상한 {MAX_COMPONENT_BYTES} bytes(64 MiB)를 \
                 넘습니다",
                self.component_bytes
            ),
        }))
    }
}

/// 파일 하나가 1 MiB 상한을 넘는 오류: 그 경로와 `file-too-large` code의 Invalid입니다(ADR-0149 결정 5).
pub(crate) fn file_too_large(path: &str, len: u64) -> TextSourceError {
    invalid(format!(
        "파일 크기 {len} bytes가 파일 하나의 상한 {MAX_INPUT_BYTES} bytes(1 MiB)를 넘습니다"
    ))
    .at(path, None, Some("file-too-large"))
}

/// `design` 폴더의 `.stellar.yaml` 파일을 모두 읽습니다. symlink는 거부합니다. 내용을 읽기 전에 파일 수·파일 하나의
/// 크기·전체 크기·컴포넌트 몫 상한을 먼저 검사하므로, 상한을 넘는 폴더는 읽지 않고 어느 상한인지 알립니다. 한도
/// 오류는 그 파일(합계 한도면 목록 순서로 처음 넘긴 파일) 경로와 `file-too-large` code를 붙입니다(ADR-0149 결정 5).
/// AppleDouble 파일(`._` 이름과 그 머리)은 원본이 아니라 건너뜁니다.
pub fn read_dir(design: &Path) -> Result<BTreeMap<String, String>, TextSourceError> {
    read_matching(design, |_| true)
}

// All tracked sources count toward the project limit, including files owned by
// another editor. Skip their contents before decoding or allocating strings.
pub(crate) fn read_matching(
    design: &Path,
    include: impl Fn(&str) -> bool,
) -> Result<BTreeMap<String, String>, TextSourceError> {
    if fs::symlink_metadata(design)?.file_type().is_symlink() {
        return Err(invalid("design 폴더가 symlink입니다"));
    }
    let mut entries = Vec::new();
    collect(design, "", Symlinks::Reject, &mut entries)?;
    if let Some(entry) = entries.iter().find(|e| e.len > MAX_INPUT_BYTES as u64) {
        return Err(file_too_large(&entry.relative, entry.len));
    }
    let mut size = SourceSize::default();
    for entry in &entries {
        size.add(&entry.relative, entry.len);
    }
    if let Err(error) = size.check() {
        // 넘은 한도를 목록 순서로 처음 넘긴 파일에 붙입니다. 목록은 폴더마다 이름순이고 하위 폴더는 그 이름 자리에서
        // 먼저 훑으므로, 경로 문자열 순서와 달리 `x/` 안 파일이 `x.stellar.yaml`보다 앞입니다.
        let limit = size
            .exceeded()
            .expect("검사가 실패하면 넘은 한도가 있습니다");
        let mut partial = SourceSize::default();
        let at = entries
            .iter()
            .find(|entry| {
                partial.add(&entry.relative, entry.len);
                partial.exceeds(limit)
            })
            .map_or("", |entry| entry.relative.as_str());
        return Err(error.at(at, None, Some("file-too-large")));
    }
    let mut budget = MAX_PROJECT_BYTES;
    let mut files = BTreeMap::new();
    for entry in entries {
        if !include(&entry.relative) {
            budget = budget
                .checked_sub(entry.len)
                .ok_or_else(|| invalid("Project size changed while reading sources"))?;
            continue;
        }
        // 목록 뒤에 파일이 커졌으면 storage의 크기 검사가 거부합니다.
        let limit = budget.min(MAX_INPUT_BYTES as u64);
        let bytes = source_file::read(&entry.path, limit)
            .map_err(|e| read_error(&entry.relative, limit, e))?;
        budget -= bytes.len() as u64;
        let text = match String::from_utf8(bytes) {
            Ok(text) => text,
            Err(error) => {
                return Err(utf8_error(
                    &entry.relative,
                    error.as_bytes(),
                    &error.utf8_error(),
                ))
            }
        };
        files.insert(entry.relative, text);
    }
    Ok(files)
}

/// `design` 폴더에 `files`(`design/` 기준 경로 → 내용)를 쓰고 `removed`를 지운 뒤 [`read_dir`]가 볼 원본이 읽기 한도
/// (컴포넌트 몫 포함) 안인지 검사합니다(ADR-0148). 디스크에 남는 다른 `.stellar.yaml`(기본값 세트·추가 root 문서 등
/// 읽기가 세는 파일)도 셉니다. 새 파일 하나가 1 MiB를 넘어도 오류입니다. 저장(`session::commit_files`)과
/// export([`write_new`])가 쓰기 전에 부릅니다.
pub fn check_write(
    design: &Path,
    files: &BTreeMap<String, String>,
    removed: &BTreeSet<String>,
) -> Result<SourceSize, TextSourceError> {
    let written = files
        .iter()
        .map(|(path, text)| (path.clone(), text.len() as u64))
        .collect();
    check_write_sizes(design, &written, removed)
}

/// [`check_write`]와 같고 쓸 파일을 크기(`design/` 기준 경로 → bytes 수)로 받습니다. 저장 journal 변경 목록으로
/// 검사하는 원본 저장(`session::commit_source_plan`)이 씁니다. 디스크 목록을 읽지 못한 오류는 위치 있는
/// [`TextSourceError::Io`]이고, 한도 초과는 Invalid입니다.
pub fn check_write_sizes(
    design: &Path,
    written: &BTreeMap<String, u64>,
    removed: &BTreeSet<String>,
) -> Result<SourceSize, TextSourceError> {
    let mut size = SourceSize::default();
    for (path, len) in written {
        if *len > MAX_INPUT_BYTES as u64 {
            return Err(file_too_large(path, *len));
        }
        size.add(path, *len);
    }
    match fs::symlink_metadata(design) {
        Ok(metadata) if metadata.is_dir() => {
            let mut entries = Vec::new();
            collect(design, "", Symlinks::Skip, &mut entries)?;
            for entry in entries {
                if !written.contains_key(&entry.relative) && !removed.contains(&entry.relative) {
                    size.add(&entry.relative, entry.len);
                }
            }
        }
        Ok(_) => {}
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
        Err(error) => return Err(error.into()),
    }
    size.check()?;
    Ok(size)
}

/// 다중 파일 원본을 읽고 검증합니다.
pub fn open_dir(design: &Path) -> Result<(TextProject, SpanTable), TextSourceError> {
    let files = read_matching(design, |path| {
        !super::super::flow_source::is_flow_path(path)
    })?;
    let project = decode(&files)?;
    Ok((project, spans(&files)))
}

/// 아직 없는 `design` 폴더에 새 원본을 씁니다. 기존 파일은 덮어쓰지 않습니다.
///
/// 파일마다 temp/fsync/hard link로 게시합니다. 여러 파일의 원자성(저장 journal)은 V.10.5 범위라, 도중에 실패하면
/// 일부 파일만 있는 새 폴더가 남을 수 있습니다. 이 폴더는 원본이 아니며 다시 export하기 전 지웁니다.
pub fn write_new(design: &Path, encoded: &EncodedProject) -> Result<(), TextSourceError> {
    if fs::symlink_metadata(design).is_ok() {
        return Err(std::io::Error::from(std::io::ErrorKind::AlreadyExists).into());
    }
    check_write(design, &encoded.files, &BTreeSet::new())?;
    fs::create_dir_all(design)?;
    for (relative, text) in &encoded.files {
        let relative_path = Path::new(relative);
        if relative_path
            .components()
            .any(|c| !matches!(c, Component::Normal(_)))
        {
            return Err(invalid(format!("잘못된 원본 경로: {relative}")));
        }
        let path = design.join(relative_path);
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent)?;
        }
        source_file::write_checked(&path, text.as_bytes(), None, MAX_INPUT_BYTES as u64)?;
    }
    Ok(())
}

// --- 저장된 세대에서 옮기기(V.10.7) ---

/// 컴포넌트 정의 tree를 node 레코드로 풉니다(root 포함).
pub(crate) fn definition_records(
    entry: &stellar_document::component::definition::ComponentEntry,
) -> Result<Vec<NodeRecord>, TextSourceError> {
    entry
        .tree()
        .iter()
        .map(|node| {
            Ok(NodeRecord {
                id: node.id,
                parent: node.parent,
                order_key: node.order_key.clone(),
                visible: node.visible,
                locked: node.locked,
                display_name: node.display_name.clone(),
                payload: stellar_document::record_codec::decode_payload(node.kind, &node.payload)
                    .map_err(invalid)?,
            })
        })
        .collect()
}

/// 저장된 generation 하나를 텍스트 원본 의미로 옮깁니다. root 문서는 하나여야 합니다
/// ([`from_saved_documents`]의 한 문서 형태).
pub fn from_saved(
    saved: &stellar_storage::generation::lazy::LazyGeneration,
    document: DocumentModel,
    yaml_components: ComponentLibrary,
) -> Result<TextProject, TextSourceError> {
    if saved.manifest().root_document_ids.as_slice() != [document.document_id()] {
        return Err(unsupported(
            "이 경로는 root 문서 하나만 옮깁니다(root 문서가 둘 이상이면 추가 root 문서와 함께 옮김)",
        ));
    }
    from_saved_documents(saved, vec![document], yaml_components).map(|(project, _)| project)
}

/// 저장된 generation 하나를 텍스트 원본 의미로 옮깁니다(ADR-0131 결정 3).
///
/// `documents`는 generation의 root 문서 전부이고 순서도 manifest의 `root_document_ids`와 같아야 합니다. 첫 문서가
/// [`TextProject::document`], 나머지가 추가 root 문서([`super::documents`])입니다.
///
/// generation의 chunk pointer 전체를 소비해야 합니다: 문서마다 DocumentManifest·ViewTree·subtree·Context(다시
/// 직렬화한 집합과 ChunkId·hash·kind·schema가 정확히 같아야 함), component library chunk 0~1개, asset metadata
/// chunk. 알 수 없거나 남는 chunk가 하나라도 있으면 거부합니다. `yaml_components`는 프로젝트 `design/`의 기존 컴포넌트
/// 원본에서 조립한 정의입니다. generation에도 library chunk가 있으면 두 정의가 같아야 합니다(같지 않으면 어느 쪽이
/// 맞는지 정할 수 없어 거부).
pub fn from_saved_documents(
    saved: &stellar_storage::generation::lazy::LazyGeneration,
    documents: Vec<DocumentModel>,
    yaml_components: ComponentLibrary,
) -> Result<(TextProject, Vec<DocumentModel>), TextSourceError> {
    use stellar_storage::chunk::kinds::{KIND_ASSET_METADATA, KIND_COMPONENT_LIBRARY};
    use stellar_storage::chunk::pointer::ChunkPointer;
    use stellar_storage::generation::lazy::NoopRecorder;

    let manifest = saved.manifest();
    let ids: Vec<StableId> = documents.iter().map(DocumentModel::document_id).collect();
    if ids.is_empty() || manifest.root_document_ids != ids {
        return Err(unsupported(
            "옮길 문서가 generation의 root 문서 목록(순서 포함)과 다릅니다",
        ));
    }
    let mut expected: Vec<ChunkPointer> = Vec::new();
    for document in &documents {
        let serialized = super::super::serialize::serialize_document(document).map_err(invalid)?;
        expected.extend(serialized.chunks().into_iter().map(|chunk| ChunkPointer {
            chunk_id: chunk.chunk_id,
            content_hash: ContentHash::compute(&chunk.payload),
            kind: chunk.kind,
            schema_version: chunk.schema_version,
        }));
    }
    let mut components = yaml_components;
    let mut images = BTreeMap::new();
    let read = |pointer: &ChunkPointer| {
        saved
            .read_chunk_payload(pointer.chunk_id, &mut NoopRecorder)
            .map_err(invalid)
    };
    let mut library_seen = false;
    for pointer in &manifest.chunk_pointers {
        if pointer.kind == KIND_COMPONENT_LIBRARY && pointer.schema_version == 1 && !library_seen {
            library_seen = true;
            let stored = ComponentLibrary::decode(&read(pointer)?).map_err(invalid)?;
            if components.is_empty() {
                components = stored;
            } else if components.encode() != stored.encode() {
                return Err(unsupported(
                    "generation component library와 컴포넌트 원본의 정의가 다릅니다",
                ));
            }
            expected.push(*pointer);
        } else if pointer.kind == KIND_ASSET_METADATA && pointer.schema_version == 1 {
            let record = AssetRecord::decode(&read(pointer)?).map_err(invalid)?;
            images.insert(pointer.chunk_id.stable_id(), record);
            expected.push(*pointer);
        }
    }
    expected.sort();
    let mut stored = manifest.chunk_pointers.clone();
    stored.sort();
    if stored != expected {
        return Err(unsupported(
            "텍스트 원본이 소비하지 않는 chunk 또는 다시 직렬화로 같아지지 않는 chunk가 있습니다",
        ));
    }
    let mut documents = documents.into_iter();
    let document = documents.next().expect("문서가 하나 이상");
    Ok((
        TextProject {
            document,
            components,
            token_sets: Vec::new(),
            images,
        },
        documents.collect(),
    ))
}
