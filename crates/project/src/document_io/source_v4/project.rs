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
use stellar_document::component::definition::ComponentLibrary;
use stellar_document::definitions::{DocumentDefinition, PageDefinition, ViewDefinition};
use stellar_document::layout_record::LayoutRecord;
use stellar_document::model::DocumentModel;
use stellar_document::modifier::ModifierStack;
use stellar_document::records::{DocumentRecords, NodePayload, NodeRecord};
use stellar_document::validate::{validate_document, MAX_NODE_DEPTH};
use stellar_storage::hash::ContentHash;
use stellar_storage::source_file;

use super::super::component_source::{self, ComponentSource};
use super::super::text_codec::{field, fields, mapping, scalar, text};
use super::super::text_source::TextSourceError;
use super::catalog::{self, AssetCatalog, CATALOG_PATH};
use super::context::{self, CONTEXT_PATH};
use super::css::{self, invalid, unsupported};
use super::slug::{id_suffix, slug, unique_slugs};
use super::span::{node_spans, SpanTable};
use super::token::{self, TokenSetSource};
use super::{documents, interface, node, VERSION};
use crate::yaml::loader::MAX_INPUT_BYTES;
use crate::yaml::{load_restricted, write_canonical, write_canonical_checked, YamlValue};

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
/// 다중 파일 원본 전체 크기 상한(`design/` 아래 모든 `.stellar.yaml` bytes 합). 읽기와 쓰기가 같은 값을 씁니다
/// (ADR-0148).
pub const MAX_PROJECT_BYTES: u64 = 512 * 1024 * 1024;
/// 다중 파일 원본 파일 수 상한(`design/` 아래 모든 `.stellar.yaml`). 읽기와 쓰기가 같은 값을 씁니다(ADR-0148).
pub const MAX_PROJECT_FILES: usize = 32_768;
/// `components/` 바로 아래 컴포넌트 정의 파일 수 상한. 컴포넌트 원본만 읽는 경로(병합 적용, HEAD 컴포넌트 라이브러리,
/// 원본 없는 변환)의 상한과 같은 값이라, 전체 원본이 읽히면 그 경로들도 읽힙니다(ADR-0148 결정 4).
pub const MAX_COMPONENT_FILES: usize = component_source::MAX_COMPONENT_FILES;
/// `components/` 바로 아래 컴포넌트 정의 파일 bytes 합 상한(64 MiB). [`MAX_COMPONENT_FILES`]와 같은 이유입니다.
pub const MAX_COMPONENT_BYTES: u64 = component_source::MAX_PROJECT_SOURCE_BYTES;

const EXT: &str = ".stellar.yaml";
const REF: &str = "$ref";
/// 하위 파일(Frame·묶음) 형식 이름.
const FRAME_FORMAT: &str = "stellar-frame";
const PART_FORMAT: &str = "stellar-part";
/// 파일 머리(형식·버전·`frame`·`parent` 줄)와 크기 어림의 여유(bytes).
const FILE_MARGIN: usize = 1024;
/// `$ref` 항목 하나의 bytes 상한. 경로는 View slug(최대 77자)와 하위 파일 이름(최대 108자: 둘째 이후 묶음 파일)이라
/// 이 안에 듭니다.
const REF_BYTES: usize = 256;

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

fn line(value: impl Into<String>) -> YamlValue {
    YamlValue::scalar(value.into())
}

fn get<'a>(value: &'a YamlValue, key: &str) -> Result<&'a str, TextSourceError> {
    text(field(value, key)?)
}

fn sequence<'a>(value: &'a YamlValue, key: &str) -> Result<&'a [YamlValue], TextSourceError> {
    field(value, key)?
        .as_sequence()
        .ok_or_else(|| invalid(format!("{key}는 sequence여야 합니다")))
}

fn header(format: &str) -> Vec<(YamlValue, YamlValue)> {
    vec![
        (scalar("format"), line(format)),
        (scalar("schema_version"), line(VERSION)),
    ]
}

fn check_header(value: &YamlValue, format: &str) -> Result<(), TextSourceError> {
    if get(value, "format")? != format {
        return Err(unsupported(format!("{format} 파일이 아닙니다")));
    }
    if get(value, "schema_version")? != VERSION {
        return Err(unsupported("텍스트 원본 버전"));
    }
    Ok(())
}

/// `dir/name` 형식으로 이어 붙입니다(빈 dir은 name 그대로).
fn join(dir: &str, name: &str) -> String {
    if dir.is_empty() {
        name.to_owned()
    } else {
        format!("{dir}/{name}")
    }
}

fn parent_dir(path: &str) -> &str {
    path.rsplit_once('/').map_or("", |(dir, _)| dir)
}

/// 참조 파일 기준 상대 `$ref`를 `design/` 기준 경로로 바꿉니다. 아래쪽 상대 경로만 받습니다.
fn resolve_ref(from: &str, target: &str) -> Result<String, TextSourceError> {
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

struct ViewLayout<'a> {
    records: &'a BTreeMap<StableId, &'a NodeRecord>,
    children: BTreeMap<StableId, Vec<StableId>>,
    stacks: &'a BTreeMap<StableId, &'a ModifierStack>,
    layouts: &'a BTreeMap<StableId, &'a LayoutRecord>,
    guides: &'a BTreeMap<StableId, &'a stellar_document::guides::NodeGuides>,
    sizes: BTreeMap<StableId, usize>,
}

impl ViewLayout<'_> {
    fn node_value(&self, id: StableId) -> Result<YamlValue, TextSourceError> {
        node::document_node(
            self.records[&id],
            Some(self.stacks.get(&id).copied()),
            self.layouts.get(&id).copied(),
            self.guides.get(&id).copied(),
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
    /// `header_bytes`는 View 파일 머리(View 변수·Variant 포함)의 크기이고 `view_path`는 오류 문장에 씁니다.
    fn plan(
        &self,
        view_root: StableId,
        view_path: &str,
        header_bytes: usize,
    ) -> Result<ViewPlan, TextSourceError> {
        let limit = SPLIT_FILE_BYTES - FILE_MARGIN;
        if header_bytes >= limit {
            return Err(unsupported(format!(
                "{view_path}: View 파일 머리(View 변수·Variant)가 약 {header_bytes} bytes로 1 MiB 파일 상한을 넘습니다"
            )));
        }
        let mut order = Vec::new();
        let mut kids: HashMap<StableId, Vec<StableId>> = HashMap::new();
        let mut pending = vec![view_root];
        while let Some(id) = pending.pop() {
            order.push(id);
            let mut children = self.children.get(&id).cloned().unwrap_or_default();
            children.sort();
            pending.extend(children.iter().copied());
            kids.insert(id, children);
        }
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
                    && subtree[*id] >= SPLIT_FRAME_BYTES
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
                let groups = partition(&kids[id], share, limit);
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

    /// 파일 하나의 node(StableId 순)와 그 파일이 참조할 하위 파일. `starts`는 이 파일에 쓰는 root node이고, `refs`는
    /// 이 파일이 따로 참조할 나뉜 Frame(묶음에 든 나뉜 Frame 자식)입니다.
    fn file_nodes(
        &self,
        plan: &ViewPlan,
        starts: &[StableId],
        mut refs: Vec<SubFile>,
    ) -> (Vec<StableId>, Vec<SubFile>) {
        let mut members = Vec::new();
        let mut pending = starts.to_vec();
        while let Some(id) = pending.pop() {
            members.push(id);
            match plan.parts.get(&id) {
                // 자식 목록을 나눈 node는 나뉜 Frame 자식도 묶음 파일이 참조합니다.
                Some(groups) => {
                    refs.extend((0..groups.len()).map(|index| SubFile::Part(id, index)))
                }
                None => {
                    for child in &plan.kids[&id] {
                        if plan.frames.contains(child) {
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

    /// View 하나의 파일(View 파일, Frame 하위 파일, 묶음 파일)을 `files`에 더합니다. `head`는 View 파일의 `nodes`
    /// 앞 항목입니다.
    fn write_view(
        &self,
        view_root: StableId,
        view_path: &str,
        view_dir: &str,
        head: Vec<(YamlValue, YamlValue)>,
        files: &mut BTreeMap<String, String>,
    ) -> Result<(), TextSourceError> {
        let head_bytes = write_canonical(&YamlValue::Mapping(head.clone())).len();
        let plan = self.plan(view_root, view_path, head_bytes)?;
        let path_of = |file: SubFile| -> String {
            let name = match file {
                SubFile::Frame(id) => frame_file_name(self.records[&id]),
                SubFile::Part(owner, index) => {
                    part_file_name(self.records[&owner], &plan.parts[&owner], index)
                }
            };
            join(view_dir, &format!("{name}{EXT}"))
        };
        let mut pending = vec![(view_path.to_owned(), None)];
        while let Some((path, file)) = pending.pop() {
            let (members, refs, mut content) = match file {
                None => {
                    let (members, refs) = self.file_nodes(&plan, &[plan.root], Vec::new());
                    (members, refs, head.clone())
                }
                Some(SubFile::Frame(id)) => {
                    let (members, refs) = self.file_nodes(&plan, &[id], Vec::new());
                    let mut content = header(FRAME_FORMAT);
                    content.push((scalar("frame"), line(css::id(id))));
                    (members, refs, content)
                }
                Some(SubFile::Part(owner, index)) => {
                    // 묶음의 나뉜 Frame 자식은 node가 아니라 `$ref`로 씁니다.
                    let (frames, nodes): (Vec<StableId>, Vec<StableId>) = plan.parts[&owner][index]
                        .iter()
                        .copied()
                        .partition(|child| plan.frames.contains(child));
                    let frames = frames.into_iter().map(SubFile::Frame).collect();
                    let (members, refs) = self.file_nodes(&plan, &nodes, frames);
                    let mut content = header(PART_FORMAT);
                    content.push((scalar("parent"), line(css::id(owner))));
                    (members, refs, content)
                }
            };
            let mut items = members
                .into_iter()
                .map(|id| self.node_value(id))
                .collect::<Result<Vec<_>, _>>()?;
            let prefix = format!("{}/", parent_dir(&path));
            let mut targets: Vec<(String, SubFile)> =
                refs.into_iter().map(|sub| (path_of(sub), sub)).collect();
            targets.sort();
            items.extend(targets.iter().map(|(target, _)| {
                let relative = target
                    .strip_prefix(&prefix)
                    .expect("하위 파일은 참조 파일 아래에 있습니다");
                YamlValue::Mapping(vec![(scalar(REF), line(relative))])
            }));
            content.push((scalar("nodes"), YamlValue::Sequence(items)));
            if files.insert(path.clone(), file_text(content)?).is_some() {
                return Err(invalid(format!("두 파일의 경로가 같습니다: {path}")));
            }
            pending.extend(targets.into_iter().map(|(target, sub)| (target, Some(sub))));
        }
        Ok(())
    }
}

/// View 하나의 파일 배치.
struct ViewPlan {
    root: StableId,
    /// node → 자식(StableId 순).
    kids: HashMap<StableId, Vec<StableId>>,
    /// 자기 하위 파일이 되는 Frame.
    frames: BTreeSet<StableId>,
    /// 자식 목록을 묶음 파일로 나눈 node → 묶음마다 자식(StableId 순).
    parts: BTreeMap<StableId, Vec<Vec<StableId>>>,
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
/// 8 bytes를 big-endian 수 `u`로 읽어 `u / 2^64 < bytes / PART_TARGET_BYTES`이면 시작합니다. 그 자식의 StableId와
/// 크기만 보므로 다른 형제의 편집이 경계를 옮기지 않습니다.
fn starts_part(id: StableId, bytes: usize) -> bool {
    let mut input = PART_BOUNDARY_DOMAIN.to_vec();
    input.extend_from_slice(&id.to_bytes());
    let digest = ContentHash::compute(&input);
    let mut head = [0u8; 8];
    head.copy_from_slice(&digest.digest()[..8]);
    let point = u128::from(u64::from_be_bytes(head)) * (PART_TARGET_BYTES as u128);
    point < (bytes as u128) << 64
}

/// 자식 목록(StableId 순)을 묶음으로 나눕니다(ADR-0147 결정 2). 경계는 [`starts_part`]가 정하고, 묶음이 `limit`를
/// 넘게 되면 그 앞에서 한 번 더 자릅니다. 다음 [`starts_part`] 경계부터는 다시 같은 묶음이 됩니다.
fn partition(
    children: &[StableId],
    bytes: impl Fn(&StableId) -> usize,
    limit: usize,
) -> Vec<Vec<StableId>> {
    let mut groups = Vec::new();
    let mut current = Vec::new();
    let mut total = 0;
    for child in children {
        let size = bytes(child);
        if !current.is_empty() && (starts_part(*child, size) || total + size > limit) {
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

fn file_text(fields_: Vec<(YamlValue, YamlValue)>) -> Result<String, TextSourceError> {
    write_canonical_checked(&YamlValue::Mapping(fields_)).map_err(invalid)
}

/// 프로젝트 전체 의미를 다중 파일 v4로 씁니다. 정확히 복원할 수 없는 의미가 있으면 거부합니다.
pub fn encode(project: &TextProject) -> Result<EncodedProject, TextSourceError> {
    let records = project.document.to_records().map_err(invalid)?;
    validate_document(&records).map_err(invalid)?;
    let definition = &records.definition;
    let mut files = BTreeMap::new();

    let by_id: BTreeMap<StableId, &NodeRecord> = records
        .nodes
        .iter()
        .map(|record| (record.id, record))
        .collect();
    let stacks: BTreeMap<StableId, &ModifierStack> = records
        .modifier_stacks
        .iter()
        .map(|stack| (stack.node, stack))
        .collect();
    let layouts: BTreeMap<StableId, &LayoutRecord> = records
        .layout_records
        .iter()
        .map(|record| (record.node, record))
        .collect();
    let guides: BTreeMap<StableId, &stellar_document::guides::NodeGuides> = records
        .node_guides
        .iter()
        .map(|record| (record.owner(), record))
        .collect();
    let mut children: BTreeMap<StableId, Vec<StableId>> = BTreeMap::new();
    for record in &records.nodes {
        if let Some(parent) = record.parent {
            children.entry(parent).or_default().push(record.id);
        }
    }
    let mut sizes = BTreeMap::new();
    for record in &records.nodes {
        let value = node::document_node(
            record,
            Some(stacks.get(&record.id).copied()),
            layouts.get(&record.id).copied(),
            guides.get(&record.id).copied(),
        )?;
        let text = write_canonical(&YamlValue::Mapping(vec![(
            scalar("nodes"),
            YamlValue::Sequence(vec![value]),
        )]));
        sizes.insert(record.id, text.len());
    }
    let layout = ViewLayout {
        records: &by_id,
        children,
        stacks: &stacks,
        layouts: &layouts,
        guides: &guides,
        sizes,
    };

    let page_slugs = unique_slugs(
        definition.pages.iter().map(|p| (p.id, p.display_name())),
        "page",
    );
    let mut pages = Vec::new();
    for page in &definition.pages {
        let page_dir = join("pages", &page_slugs[&page.id]);
        let view_slugs = unique_slugs(page.views.iter().map(|v| (v.id, v.display_name())), "view");
        let mut view_refs = Vec::new();
        for view in &page.views {
            let view_path = join(&page_dir, &format!("{}{EXT}", view_slugs[&view.id]));
            let view_dir = join(&page_dir, &view_slugs[&view.id]);
            let mut head = header("stellar-view");
            let mut view_fields = vec![
                (scalar("id"), line(css::id(view.id))),
                (scalar("display_name"), line(view.display_name())),
                (scalar("root_frame"), line(css::id(view.root_frame))),
            ];
            view_fields.extend(
                super::view_data::variant_fields(
                    records
                        .view_variants
                        .iter()
                        .find(|m| m.variables().view() == view.id),
                )
                .into_iter()
                .map(|(k, v)| (scalar(k), v)),
            );
            head.push((scalar("view"), YamlValue::Mapping(view_fields)));
            layout.write_view(view.root_frame, &view_path, &view_dir, head, &mut files)?;
            view_refs.push(line(view_path));
        }
        pages.push(mapping([
            ("id", line(css::id(page.id))),
            ("display_name", line(page.display_name())),
            ("views", YamlValue::Sequence(view_refs)),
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
    files.insert(DOCUMENT_PATH.to_owned(), file_text(document)?);

    // 컴포넌트: 정의 하나 = 파일 하나. 파일 이름은 컴포넌트 원본 규칙(이름과 StableId 접미사)입니다. Property·Slot·
    // 상태 머신은 같은 이름의 interface 파일에 씁니다(ADR-0131 결정 1).
    for entry in project.components.iter() {
        let source =
            ComponentSource::from_records(entry.definition().clone(), definition_records(entry)?)?;
        files.insert(
            format!("components/{}", source.filename()?),
            source.to_text()?,
        );
        if let Some(text) = interface::encode(entry)? {
            files.insert(interface::interface_path(entry.definition())?, text);
        }
    }
    let token_slugs = unique_slugs(
        project
            .token_sets
            .iter()
            .map(|set| (set.id, set.name.as_str())),
        "tokens",
    );
    if token_slugs.len() != project.token_sets.len() {
        return Err(invalid("중복 token set id"));
    }
    for set in &project.token_sets {
        files.insert(
            format!("tokens/{}{EXT}", token_slugs[&set.id]),
            token::encode(set)?,
        );
    }
    let mut catalog_value = AssetCatalog {
        images: project.images.clone(),
        ..AssetCatalog::default()
    };
    if !definition.text_styles.is_empty() {
        catalog_value
            .text_styles
            .insert(definition.id, definition.text_styles.clone());
    }
    files.insert(CATALOG_PATH.to_owned(), catalog::encode(&catalog_value)?);
    let context_set = project.document.context().live(&project.document);
    if !context_set.is_empty() {
        files.insert(CONTEXT_PATH.to_owned(), context::encode(&context_set)?);
    }

    let encoded = EncodedProject {
        spans: spans(&files),
        files,
    };
    // 다시 읽은 의미가 같아야 씁니다(손실 저장 없음).
    if decode(&encoded.files)?.semantic_key()? != project.semantic_key()? {
        return Err(unsupported(
            "다중 파일 원본으로 정확히 복원할 수 없는 의미가 있습니다",
        ));
    }
    Ok(encoded)
}

/// 파일 집합의 node 위치 표.
pub fn spans(files: &BTreeMap<String, String>) -> SpanTable {
    files
        .iter()
        .filter(|(path, _)| {
            path.starts_with("pages/")
                || path.starts_with("components/")
                || (documents::is_documents_path(path) && path.contains("/pages/"))
        })
        .flat_map(|(path, text)| node_spans(path, text))
        .collect()
}

// --- 읽기 ---

/// 읽는 파일의 root: View·Frame 파일은 root node, 묶음 파일은 자식들의 부모(참조한 파일에 있음).
#[derive(Debug, Clone, Copy)]
enum FileRoot {
    Node(StableId),
    Part(StableId),
}

struct Reader<'a> {
    files: &'a BTreeMap<String, String>,
    used: BTreeSet<String>,
    records: DocumentRecords,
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
        load_restricted(source).map_err(|e| invalid(format!("{path}: {e}")))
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
        // 하위 파일 root(또는 묶음의 자식)는 참조한 파일 node의 자식이라 한 번 따라갈 때마다 node 깊이가 하나 이상
        // 늘어납니다. 문서 깊이 상한보다 깊은 참조는 올바른 문서가 아니므로 재귀 전에 거부합니다.
        if depth > MAX_NODE_DEPTH + 1 {
            return Err(invalid(format!(
                "{path}: $ref를 {depth}번 따라왔습니다(문서 깊이 상한 {MAX_NODE_DEPTH})"
            )));
        }
        let mut ids = BTreeSet::new();
        let mut refs = Vec::new();
        let mut parents = Vec::new();
        let mut last = None;
        for item in sequence(value, "nodes")? {
            if item.get(REF).is_some() {
                fields(item, &[REF])?;
                refs.push(resolve_ref(path, get(item, REF)?)?);
                continue;
            }
            if !refs.is_empty() {
                return Err(invalid("$ref 항목은 node 뒤에 씁니다"));
            }
            let ((record, stack, layout), guides) = node::parse_document_node(item)?;
            if last.is_some_and(|prev| prev >= record.id) {
                return Err(invalid("node는 StableId 오름차순, 중복 없이 씁니다"));
            }
            last = Some(record.id);
            ids.insert(record.id);
            parents.push((record.id, record.parent));
            self.records.nodes.push(record);
            self.records.modifier_stacks.extend(stack);
            self.records.layout_records.extend(layout);
            self.records.node_guides.extend(guides);
        }
        match root {
            FileRoot::Node(root) if !ids.contains(&root) => {
                return Err(invalid(format!("{path}: 파일 root node가 없습니다")));
            }
            FileRoot::Part(owner) => {
                if !outer.contains(&owner) || ids.contains(&owner) {
                    return Err(invalid(format!(
                        "{path}: 묶음 파일의 parent {owner}는 참조한 파일에 있어야 합니다"
                    )));
                }
                // 자식은 node이거나 Frame `$ref`입니다. `$ref`만 있는 묶음은 대상 Frame root의 부모를 아래에서 봅니다.
                if refs.is_empty() && !parents.iter().any(|(_, parent)| *parent == Some(owner)) {
                    return Err(invalid(format!(
                        "{path}: 묶음 파일에 parent {owner}의 자식이 없습니다"
                    )));
                }
            }
            FileRoot::Node(_) => {}
        }
        for (id, parent) in parents {
            let ok = match root {
                FileRoot::Node(root) if id == root => parent.is_none_or(|p| outer.contains(&p)),
                FileRoot::Part(owner) if parent == Some(owner) => true,
                _ => parent.is_some_and(|p| ids.contains(&p)),
            };
            if !ok {
                return Err(invalid(format!(
                    "{path}: node {id}의 부모가 이 파일(하위 파일 root는 참조한 파일)에 없습니다"
                )));
            }
        }
        if refs.windows(2).any(|w| w[0] >= w[1]) {
            return Err(invalid("$ref는 경로 오름차순, 중복 없이 씁니다"));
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
        for target in refs {
            let value = self.load(&target)?;
            let (root, outer) = match get(&value, "format")? {
                FRAME_FORMAT => {
                    fields(&value, &["format", "schema_version", "frame", "nodes"])?;
                    check_header(&value, FRAME_FORMAT)?;
                    let root = FileRoot::Node(css::parse_id(get(&value, "frame")?)?);
                    (root, frame_outer.as_ref().unwrap_or(&ids))
                }
                PART_FORMAT => {
                    fields(&value, &["format", "schema_version", "parent", "nodes"])?;
                    check_header(&value, PART_FORMAT)?;
                    (FileRoot::Part(css::parse_id(get(&value, "parent")?)?), &ids)
                }
                other => {
                    return Err(unsupported(format!(
                        "{target}: 하위 파일 형식(stellar-frame·stellar-part)이 아닙니다: {other}"
                    )))
                }
            };
            self.nodes(&target, &value, root, outer, depth + 1)?;
        }
        Ok(())
    }
}

/// 다중 파일 v4를 읽어 프로젝트 의미를 재구축합니다.
pub fn decode(files: &BTreeMap<String, String>) -> Result<TextProject, TextSourceError> {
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
            return Err(invalid(format!(
                "텍스트 원본에 모르는 파일이 있습니다: {path}"
            )));
        }
    }
    let mut reader = Reader {
        files,
        used: BTreeSet::new(),
        records: DocumentRecords::new(DocumentDefinition::new(StableId::NIL, String::new())),
    };
    let document = reader.load(DOCUMENT_PATH)?;
    fields(
        &document,
        &["format", "schema_version", "document", "pages"],
    )?;
    check_header(&document, "stellar-document")?;
    let doc = field(&document, "document")?;
    fields(doc, &["id", "display_name"])?;
    let mut definition = DocumentDefinition::new(
        css::parse_id(get(doc, "id")?)?,
        get(doc, "display_name")?.to_owned(),
    );
    for page in sequence(&document, "pages")? {
        fields(page, &["id", "display_name", "views"])?;
        let mut page_definition = PageDefinition::new(
            css::parse_id(get(page, "id")?)?,
            get(page, "display_name")?.to_owned(),
        );
        for view_ref in sequence(page, "views")? {
            let path = text(view_ref)?.to_owned();
            if !path.starts_with("pages/") {
                return Err(invalid(format!(
                    "View 파일은 pages/ 아래에 있어야 합니다: {path}"
                )));
            }
            resolve_ref(DOCUMENT_PATH, &path)?;
            let value = reader.load(&path)?;
            fields(&value, &["format", "schema_version", "view", "nodes"])?;
            check_header(&value, "stellar-view")?;
            let view = field(&value, "view")?;
            let mut view_keys = vec!["id", "display_name", "root_frame"];
            view_keys.extend(
                super::view_data::VIEW_KEYS
                    .iter()
                    .filter(|k| view.get(k).is_some()),
            );
            fields(view, &view_keys)?;
            let root = css::parse_id(get(view, "root_frame")?)?;
            let view_id = css::parse_id(get(view, "id")?)?;
            page_definition
                .add_view(ViewDefinition::new(
                    view_id,
                    get(view, "display_name")?.to_owned(),
                    root,
                ))
                .map_err(invalid)?;
            reader
                .records
                .view_variants
                .extend(super::view_data::parse_variant_fields(view, view_id)?);
            reader.nodes(&path, &value, FileRoot::Node(root), &BTreeSet::new(), 0)?;
        }
        definition.add_page(page_definition).map_err(invalid)?;
    }
    let catalog = catalog::decode(
        files
            .get(CATALOG_PATH)
            .ok_or_else(|| invalid("asset catalog가 없습니다"))?,
    )?;
    reader.used.insert(CATALOG_PATH.to_owned());
    for document_id in catalog.text_styles.keys() {
        if *document_id != definition.id {
            return Err(invalid("catalog의 Text style 표가 다른 문서를 가리킵니다"));
        }
    }
    if let Some(styles) = catalog.text_styles.get(&definition.id) {
        if styles.is_empty() {
            return Err(invalid("빈 Text style 표는 catalog에 쓰지 않습니다"));
        }
        definition.text_styles = styles.clone();
    }
    let mut components = ComponentLibrary::new();
    let mut token_sets = Vec::new();
    for (path, source) in files {
        if path.starts_with("components/") {
            ComponentSource::from_text(source)?.add_to(&mut components)?;
            reader.used.insert(path.clone());
        } else if path.starts_with("tokens/") {
            token_sets.push(token::decode(source)?);
            reader.used.insert(path.clone());
        } else if documents::is_documents_path(path) {
            // 추가 root 문서는 [`documents::decode`]가 읽습니다. 이 문서 하나의 의미에는 들어가지 않습니다.
            reader.used.insert(path.clone());
        }
    }
    let mut interfaces = false;
    for (path, source) in files {
        if interface::is_interface_path(path) {
            interface::apply(&mut components, path, source)?;
            reader.used.insert(path.clone());
            interfaces = true;
        }
    }
    if interfaces {
        components = interface::validate_library(components)?;
    }
    let mut ids = BTreeSet::new();
    if token_sets.iter().any(|set| !ids.insert(set.id)) {
        return Err(invalid("중복 token set id"));
    }
    token_sets.sort_by_key(|set| set.id);
    let context_set = match files.get(CONTEXT_PATH) {
        Some(source) => {
            reader.used.insert(CONTEXT_PATH.to_owned());
            let set = context::decode(source)?;
            if set.is_empty() {
                return Err(invalid("빈 Context 원본은 쓰지 않습니다"));
            }
            Some(set)
        }
        None => None,
    };
    if let Some(unused) = files.keys().find(|path| !reader.used.contains(*path)) {
        return Err(invalid(format!("어디서도 참조하지 않은 파일: {unused}")));
    }
    let mut records = reader.records;
    records.definition = definition;
    let (mut document, _) = DocumentModel::from_records(records).map_err(invalid)?;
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
    /// 세지 않고 건너뜁니다(쓰기 한도 검사: 그런 원본은 읽기가 어차피 거부합니다).
    Skip,
}

/// `dir` 아래 `.stellar.yaml` 파일을 내용을 읽지 않고 모읍니다. 읽기는 파일 수 상한을 넘는 순간 멈춥니다.
fn collect(
    dir: &Path,
    prefix: &str,
    symlinks: Symlinks,
    out: &mut Vec<SourceEntry>,
) -> Result<(), TextSourceError> {
    let mut entries: Vec<_> = fs::read_dir(dir)?.collect::<Result<_, _>>()?;
    entries.sort_by_key(|entry| entry.file_name());
    for entry in entries {
        let name = entry
            .file_name()
            .into_string()
            .map_err(|_| invalid("UTF-8이 아닌 파일 이름"))?;
        let path = entry.path();
        let metadata = fs::symlink_metadata(&path)?;
        let kind = metadata.file_type();
        let relative = join(prefix, &name);
        if kind.is_symlink() {
            if symlinks == Symlinks::Skip {
                continue;
            }
            return Err(invalid(format!(
                "텍스트 원본 안의 symlink는 따르지 않습니다: {relative}"
            )));
        }
        if kind.is_dir() {
            collect(&path, &relative, symlinks, out)?;
        } else if name.ends_with(EXT) {
            if symlinks == Symlinks::Reject && out.len() == MAX_PROJECT_FILES {
                return Err(too_large(format!(
                    "텍스트 원본 파일 수가 상한 {MAX_PROJECT_FILES}개를 넘습니다"
                )));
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

    /// [`MAX_PROJECT_FILES`]·[`MAX_PROJECT_BYTES`]와 컴포넌트 몫의 [`MAX_COMPONENT_FILES`]·[`MAX_COMPONENT_BYTES`]
    /// 안인지 검사합니다.
    pub fn check(self) -> Result<(), TextSourceError> {
        if self.files > MAX_PROJECT_FILES {
            return Err(too_large(format!(
                "텍스트 원본 파일 수 {}개가 상한 {MAX_PROJECT_FILES}개를 넘습니다",
                self.files
            )));
        }
        if self.bytes > MAX_PROJECT_BYTES {
            return Err(too_large(format!(
                "텍스트 원본 전체 크기 {} bytes가 전체 상한 {MAX_PROJECT_BYTES} bytes(512 MiB)를 넘습니다",
                self.bytes
            )));
        }
        if self.component_files > MAX_COMPONENT_FILES {
            return Err(too_large(format!(
                "컴포넌트 원본(components/) 파일 수 {}개가 컴포넌트 상한 {MAX_COMPONENT_FILES}개를 넘습니다",
                self.component_files
            )));
        }
        if self.component_bytes > MAX_COMPONENT_BYTES {
            return Err(too_large(format!(
                "컴포넌트 원본(components/) 크기 {} bytes가 컴포넌트 상한 {MAX_COMPONENT_BYTES} bytes(64 MiB)를 \
                 넘습니다",
                self.component_bytes
            )));
        }
        Ok(())
    }
}

fn too_large(message: String) -> TextSourceError {
    TextSourceError::Io(std::io::Error::new(
        std::io::ErrorKind::FileTooLarge,
        message,
    ))
}

fn file_too_large(path: &str, len: u64) -> TextSourceError {
    too_large(format!(
        "{path}: 파일 크기 {len} bytes가 파일 하나의 상한 {MAX_INPUT_BYTES} bytes(1 MiB)를 넘습니다"
    ))
}

/// `design` 폴더의 `.stellar.yaml` 파일을 모두 읽습니다. symlink는 거부합니다. 내용을 읽기 전에 파일 수·파일 하나의
/// 크기·전체 크기·컴포넌트 몫 상한을 먼저 검사하므로, 상한을 넘는 폴더는 읽지 않고 어느 상한인지 알립니다.
pub fn read_dir(design: &Path) -> Result<BTreeMap<String, String>, TextSourceError> {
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
    size.check()?;
    let mut budget = MAX_PROJECT_BYTES;
    let mut files = BTreeMap::new();
    for entry in entries {
        // 목록 뒤에 파일이 커졌으면 storage의 크기 검사가 거부합니다.
        let bytes = source_file::read(&entry.path, budget.min(MAX_INPUT_BYTES as u64))?;
        budget -= bytes.len() as u64;
        files.insert(
            entry.relative,
            String::from_utf8(bytes).map_err(|_| invalid("UTF-8이 아닌 텍스트 원본"))?,
        );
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
    let mut size = SourceSize::default();
    for (path, text) in files {
        let len = text.len() as u64;
        if len > MAX_INPUT_BYTES as u64 {
            return Err(file_too_large(path, len));
        }
        size.add(path, len);
    }
    match fs::symlink_metadata(design) {
        Ok(metadata) if metadata.is_dir() => {
            let mut entries = Vec::new();
            collect(design, "", Symlinks::Skip, &mut entries)?;
            for entry in entries {
                if !files.contains_key(&entry.relative) && !removed.contains(&entry.relative) {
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
    let files = read_dir(design)?;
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
