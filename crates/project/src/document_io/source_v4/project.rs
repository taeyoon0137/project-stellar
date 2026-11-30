//! 프로젝트 전체 의미의 다중 파일 텍스트 원본(V.10.4, ADR-0077 결정 1).
//!
//! `design/` 아래 배치:
//!
//! ```text
//! design/
//!   document.stellar.yaml                       문서·페이지·View 목록과 참조
//!   pages/<page>/<view>.stellar.yaml            View 하나와 node
//!   pages/<page>/<view>/<frame>.stellar.yaml    큰 Frame 하위 파일($ref)
//!   components/<이름>-<hash12>.stellar.yaml     컴포넌트 정의 하나
//!   tokens/<set>.stellar.yaml                   token set 하나
//!   assets/catalog.stellar.yaml                 이미지·글꼴·Text style 표
//!   context.stellar.yaml                        Component Context(있을 때만, XXX.7·ADR-0099)
//! ```
//!
//! Frame 가이드·레이아웃 그리드는 그 Frame node 항목의 `guides` 목록, View 변수·Variant는 View 파일 `view` mapping의
//! `variables`·`variants`입니다(ADR-0126, [`super::view_data`]).
//!
//! 파일 이름은 slug이고 정체성은 파일 안의 StableId입니다. 결과는 모델만의 함수라 같은 프로젝트는 같은 파일
//! 집합·bytes가 됩니다. reader는 참조하지 않은 파일, 두 번 참조한 파일, 모르는 경로를 거부합니다.

use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::path::{Component, Path};

use stellar_assets::record::AssetRecord;
use stellar_core_types::ids::StableId;
use stellar_document::component::definition::ComponentLibrary;
use stellar_document::definitions::{DocumentDefinition, PageDefinition, ViewDefinition};
use stellar_document::layout_record::LayoutRecord;
use stellar_document::model::{DocumentModel, LoadModelError};
use stellar_document::modifier::ModifierStack;
use stellar_document::records::{DocumentRecords, NodePayload, NodeRecord};
use stellar_document::validate::{validate_document, DocumentViolation, ViolationLocation};
use stellar_storage::source_file;

use super::super::component_source::ComponentSource;
use super::super::text_codec::{field, fields, mapping, scalar, text, unknown_key_name};
use super::super::text_source::TextSourceError;
use super::catalog::{self, AssetCatalog, CATALOG_PATH};
use super::context::{self, CONTEXT_PATH};
use super::css::{self, invalid, unsupported};
use super::slug::unique_slugs;
use super::span::{
    canonical_node_spans, conflict_marker, locate, locate_unknown_key, node_spans, SourceSpan,
    SpanTable, Step,
};
use super::token::{self, TokenSetSource};
use super::{documents, interface, node, VERSION};
use crate::yaml::loader::MAX_INPUT_BYTES;
use crate::yaml::{
    load_restricted, write_canonical, write_canonical_checked, LoaderError, Position, YamlValue,
};

/// 문서 파일 경로(`design/` 기준).
pub const DOCUMENT_PATH: &str = "document.stellar.yaml";
/// 직계 자식이 이 수를 넘는 Frame은 하위 파일로 나눕니다.
pub const SPLIT_CHILD_THRESHOLD: usize = 2_000;
/// 파일 하나의 상한(bytes). 넘으면 큰 Frame부터 하위 파일로 나눕니다.
pub const SPLIT_FILE_BYTES: usize = MAX_INPUT_BYTES;
/// 1 MiB 상한 때문에 나누는 Frame의 하위 tree 최소 크기. 작은 Frame을 하나씩 떼어 내 파일이 폭증하지 않게 합니다.
pub const MIN_SPLIT_SUBTREE_BYTES: usize = 64 * 1024;
/// 다중 파일 원본 전체 읽기 상한.
pub const MAX_PROJECT_BYTES: u64 = 64 * 1024 * 1024;
/// 다중 파일 원본 파일 수 상한.
pub const MAX_PROJECT_FILES: usize = 4_096;

const EXT: &str = ".stellar.yaml";
const REF: &str = "$ref";

// 파일·mapping마다 허용하는 키. 읽기 검사와 오류 위치 찾기(ADR-0149 결정 5)가 같은 목록을 씁니다.
const DOCUMENT_FILE_KEYS: [&str; 4] = ["format", "schema_version", "document", "pages"];
const DOCUMENT_KEYS: [&str; 2] = ["id", "display_name"];
const PAGE_KEYS: [&str; 3] = ["id", "display_name", "views"];
const VIEW_FILE_KEYS: [&str; 4] = ["format", "schema_version", "view", "nodes"];
/// View mapping의 필수 키. 선택 키는 [`super::view_data::VIEW_KEYS`]입니다.
const VIEW_REQUIRED_KEYS: [&str; 3] = ["id", "display_name", "root_frame"];
const FRAME_FILE_KEYS: [&str; 4] = ["format", "schema_version", "frame", "nodes"];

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

/// 파일 머리(`format`·`schema_version`)를 확인합니다. 오류는 그 키 위치를 붙입니다.
fn check_header(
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
    if get(value, "schema_version").map_err(|e| at("schema_version", e))? != VERSION {
        return Err(at("schema_version", unsupported("텍스트 원본 버전")));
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

    /// file root `root`가 담는 node(나뉜 하위 Frame과 그 아래는 제외), StableId 순.
    fn members(&self, root: StableId, splits: &BTreeSet<StableId>) -> Vec<StableId> {
        let mut out = Vec::new();
        let mut pending = vec![root];
        while let Some(id) = pending.pop() {
            out.push(id);
            for child in self.children.get(&id).into_iter().flatten() {
                if !splits.contains(child) {
                    pending.push(*child);
                }
            }
        }
        out.sort();
        out
    }

    /// file root 아래에서 바로 나뉜 하위 Frame.
    fn nested_splits(&self, root: StableId, splits: &BTreeSet<StableId>) -> Vec<StableId> {
        let mut out = Vec::new();
        for member in self.members(root, splits) {
            for child in self.children.get(&member).into_iter().flatten() {
                if splits.contains(child) {
                    out.push(*child);
                }
            }
        }
        out.sort();
        out
    }

    fn file_bytes(&self, root: StableId, splits: &BTreeSet<StableId>) -> usize {
        self.members(root, splits)
            .iter()
            .map(|id| self.sizes[id])
            .sum::<usize>()
            + self.nested_splits(root, splits).len() * 128
            + 512
    }

    /// 파일 상한을 지키는 분할 Frame 집합(모델만의 함수).
    fn splits(&self, view_root: StableId) -> Result<BTreeSet<StableId>, TextSourceError> {
        let mut splits: BTreeSet<StableId> = self
            .records
            .values()
            .filter(|record| {
                record.id != view_root
                    && matches!(record.payload, NodePayload::Frame(_))
                    && self
                        .children
                        .get(&record.id)
                        .is_some_and(|c| c.len() > SPLIT_CHILD_THRESHOLD)
            })
            .map(|record| record.id)
            .collect();
        loop {
            let roots: Vec<StableId> = std::iter::once(view_root)
                .chain(splits.iter().copied())
                .collect();
            let Some(&over) = roots
                .iter()
                .find(|root| self.file_bytes(**root, &splits) > SPLIT_FILE_BYTES)
            else {
                return Ok(splits);
            };
            // 그 파일 안에서 하위 tree가 가장 큰 Frame을 나눕니다(같으면 작은 StableId).
            let members = self.members(over, &splits);
            let candidate = members
                .iter()
                .filter(|id| **id != over)
                .filter(|id| matches!(self.records[id].payload, NodePayload::Frame(_)))
                .map(|id| {
                    let size: usize = self
                        .members(*id, &splits)
                        .iter()
                        .map(|m| self.sizes[m])
                        .sum();
                    (std::cmp::Reverse(size), *id)
                })
                .filter(|(std::cmp::Reverse(size), _)| *size >= MIN_SPLIT_SUBTREE_BYTES)
                .min();
            let Some((_, id)) = candidate else {
                return Err(unsupported(
                    "64 KiB 이상인 하위 Frame이 없어 파일 하나가 1 MiB 상한을 넘습니다",
                ));
            };
            splits.insert(id);
        }
    }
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
            let splits = layout.splits(view.root_frame)?;
            let frame_slugs = unique_slugs(
                splits
                    .iter()
                    .map(|id| (*id, by_id[id].display_name.as_str())),
                "frame",
            );
            let path_of = |root: StableId| -> String {
                if root == view.root_frame {
                    view_path.clone()
                } else {
                    join(&view_dir, &format!("{}{EXT}", frame_slugs[&root]))
                }
            };
            for root in std::iter::once(view.root_frame).chain(splits.iter().copied()) {
                let path = path_of(root);
                let mut items = layout
                    .members(root, &splits)
                    .into_iter()
                    .map(|id| layout.node_value(id))
                    .collect::<Result<Vec<_>, _>>()?;
                let mut refs: Vec<String> = layout
                    .nested_splits(root, &splits)
                    .into_iter()
                    .map(|child| {
                        path_of(child)
                            .strip_prefix(&format!("{}/", parent_dir(&path)))
                            .expect("하위 파일은 참조 파일 아래에 있습니다")
                            .to_owned()
                    })
                    .collect();
                refs.sort();
                items.extend(
                    refs.into_iter()
                        .map(|target| YamlValue::Mapping(vec![(scalar(REF), line(target))])),
                );
                let mut content = if root == view.root_frame {
                    let mut fields_ = header("stellar-view");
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
                    fields_.push((scalar("view"), YamlValue::Mapping(view_fields)));
                    fields_
                } else {
                    let mut fields_ = header("stellar-frame");
                    fields_.push((scalar("frame"), line(css::id(root))));
                    fields_
                };
                content.push((scalar("nodes"), YamlValue::Sequence(items)));
                files.insert(path, file_text(content)?);
            }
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
        spans: span_table(&files, canonical_node_spans),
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

/// 파일 집합의 node 위치 표. 손으로 고친 디스크 파일도 그 파일 기준 줄입니다([`node_spans`]).
pub fn spans(files: &BTreeMap<String, String>) -> SpanTable {
    span_table(files, node_spans)
}

/// `scan`으로 node가 있는 파일의 위치 표를 만듭니다. [`encode`]는 방금 쓴 canonical 텍스트라 빠른 줄 스캔을 씁니다.
fn span_table(
    files: &BTreeMap<String, String>,
    scan: fn(&str, &str) -> Vec<(StableId, SourceSpan)>,
) -> SpanTable {
    files
        .iter()
        .filter(|(path, _)| {
            path.starts_with("pages/")
                || path.starts_with("components/")
                || (documents::is_documents_path(path) && path.contains("/pages/"))
        })
        .flat_map(|(path, text)| scan(path, text))
        .collect()
}

// --- 읽기 ---

/// 오류에 `path` 파일 안 `steps` 위치를 붙입니다(ADR-0149 결정 5). 오류는 `steps`가 가리키는 값을 읽다 났고, `keys`는
/// 그 값(mapping)의 직접 키로 허용된 이름입니다(모르면 `None`). 모르는 키 오류는 [`locate_unknown_key`]로 그 키를
/// 찾고, 정할 수 없거나 다른 오류면 `steps` 위치입니다. `steps`가 비었거나 첫 단계도 닿지 못하면 줄 없이 파일만
/// 붙입니다. 파일을 다시 읽는 일은 오류 경로에서만 합니다.
fn locate_error(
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
    locate_error(
        files,
        path,
        &[Step::Key("nodes"), Step::Index(index)],
        Some(keys),
        error,
    )
    .context(context)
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

struct Reader<'a> {
    files: &'a BTreeMap<String, String>,
    used: BTreeSet<String>,
    records: DocumentRecords,
    /// 읽은 View·Frame 파일(`origins`의 파일 번호).
    origin_files: Vec<String>,
    /// `records.nodes` 순서의 원본 위치(파일 번호, `nodes` 항목 번호). validator 위반 위치에 씁니다.
    origins: Vec<(usize, usize)>,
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

    /// View 또는 Frame 파일의 `nodes`를 읽습니다. `root`의 부모는 참조한 파일에 있어야 합니다.
    fn nodes(
        &mut self,
        path: &str,
        value: &YamlValue,
        root: StableId,
        outer: &BTreeSet<StableId>,
    ) -> Result<(), TextSourceError> {
        let files = self.files;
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
            let ((record, stack, layout), guides) = node::parse_document_node(item).map_err(at)?;
            if last.is_some_and(|prev| prev >= record.id) {
                return Err(at(invalid("node는 StableId 오름차순, 중복 없이 씁니다")));
            }
            last = Some(record.id);
            ids.insert(record.id);
            parents.push((record.id, record.parent, index));
            self.origins.push((file, index));
            self.records.nodes.push(record);
            self.records.modifier_stacks.extend(stack);
            self.records.layout_records.extend(layout);
            self.records.node_guides.extend(guides);
        }
        if !ids.contains(&root) {
            return Err(locate_error(
                files,
                path,
                &[Step::Key("nodes")],
                None,
                invalid(format!("파일 root node {root}가 없습니다")),
            ));
        }
        for (id, parent, index) in parents {
            let ok = if id == root {
                parent.is_none_or(|p| outer.contains(&p))
            } else {
                parent.is_some_and(|p| ids.contains(&p))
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
        for (target, index) in refs {
            let value = self
                .load(&target)
                .map_err(|e| item_error(files, path, index, &items[index], e))?;
            let at =
                |steps: &[Step<'_>], keys, error| locate_error(files, &target, steps, keys, error);
            fields(&value, &FRAME_FILE_KEYS).map_err(|e| at(&[], Some(&FRAME_FILE_KEYS), e))?;
            check_header(files, &target, &value, "stellar-frame")?;
            let frame = get(&value, "frame")
                .and_then(css::parse_id)
                .map_err(|e| at(&[Step::Key("frame")], None, e))?;
            self.nodes(&target, &value, frame, &ids)?;
        }
        Ok(())
    }

    /// node 하나의 첫 원본 위치(파일 번호, 항목 번호).
    fn origin_of(&self, node: StableId) -> Option<&(usize, usize)> {
        self.records
            .nodes
            .iter()
            .position(|record| record.id == node)
            .and_then(|index| self.origins.get(index))
    }

    /// validator 위반 위치를 원본 파일·줄로 바꿉니다.
    fn violation_place(
        &self,
        location: &ViolationLocation,
    ) -> Option<(String, Vec<Step<'static>>)> {
        let node_item = |origin: Option<&(usize, usize)>| {
            origin.map(|(file, index)| {
                (
                    self.origin_files[*file].clone(),
                    vec![Step::Key("nodes"), Step::Index(*index)],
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
        match self.violation_place(&first.location()) {
            Some((path, steps)) => locate_error(files, &path, &steps, None, invalid(message)),
            None => invalid(message),
        }
    }
}

/// 다중 파일 v4를 읽어 프로젝트 의미를 재구축합니다.
///
/// 오류에는 파일·줄·열을 붙입니다(ADR-0149 결정 5). 읽지 못한 원본에 Git 병합 충돌 표시가 남아 있으면 다른 원인보다
/// 그 표시를 먼저 알립니다(결정 6).
pub fn decode(files: &BTreeMap<String, String>) -> Result<TextProject, TextSourceError> {
    decode_files(files).map_err(|error| merge_conflict(files).unwrap_or(error))
}

fn decode_files(files: &BTreeMap<String, String>) -> Result<TextProject, TextSourceError> {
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
        used: BTreeSet::new(),
        records: DocumentRecords::new(DocumentDefinition::new(StableId::NIL, String::new())),
        origin_files: Vec::new(),
        origins: Vec::new(),
        view_paths: BTreeMap::new(),
        page_indexes: BTreeMap::new(),
    };
    let at_document =
        |steps: &[Step<'_>], keys, error| locate_error(files, DOCUMENT_PATH, steps, keys, error);
    let document = reader
        .load(DOCUMENT_PATH)
        .map_err(|e| e.at(DOCUMENT_PATH, None, None))?;
    fields(&document, &DOCUMENT_FILE_KEYS)
        .map_err(|e| at_document(&[], Some(&DOCUMENT_FILE_KEYS), e))?;
    check_header(files, DOCUMENT_PATH, &document, "stellar-document")?;
    let mut definition = (|| {
        let doc = field(&document, "document")?;
        fields(doc, &DOCUMENT_KEYS)?;
        Ok(DocumentDefinition::new(
            css::parse_id(get(doc, "id")?)?,
            get(doc, "display_name")?.to_owned(),
        ))
    })()
    .map_err(|e| at_document(&[Step::Key("document")], Some(&DOCUMENT_KEYS), e))?;
    let pages =
        sequence(&document, "pages").map_err(|e| at_document(&[Step::Key("pages")], None, e))?;
    for (page_index, page) in pages.iter().enumerate() {
        let page_at = [Step::Key("pages"), Step::Index(page_index)];
        let (mut page_definition, view_refs) = (|| {
            fields(page, &PAGE_KEYS)?;
            Ok((
                PageDefinition::new(
                    css::parse_id(get(page, "id")?)?,
                    get(page, "display_name")?.to_owned(),
                ),
                sequence(page, "views")?,
            ))
        })()
        .map_err(|e| at_document(&page_at, Some(&PAGE_KEYS), e))?;
        reader.page_indexes.insert(page_definition.id, page_index);
        for (view_index, view_ref) in view_refs.iter().enumerate() {
            let ref_at = [
                Step::Key("pages"),
                Step::Index(page_index),
                Step::Key("views"),
                Step::Index(view_index),
            ];
            let path = (|| {
                let path = text(view_ref)?.to_owned();
                if !path.starts_with("pages/") {
                    return Err(invalid(format!(
                        "View 파일은 pages/ 아래에 있어야 합니다: {path}"
                    )));
                }
                resolve_ref(DOCUMENT_PATH, &path)?;
                Ok(path)
            })()
            .map_err(|e| at_document(&ref_at, None, e))?;
            let value = reader
                .load(&path)
                .map_err(|e| at_document(&ref_at, None, e))?;
            let at_view =
                |steps: &[Step<'_>], keys, error| locate_error(files, &path, steps, keys, error);
            fields(&value, &VIEW_FILE_KEYS).map_err(|e| at_view(&[], Some(&VIEW_FILE_KEYS), e))?;
            check_header(files, &path, &value, "stellar-view")?;
            // View mapping의 키: 필수 셋과 있을 때만 쓰는 [`super::view_data::VIEW_KEYS`].
            let view_allowed: Vec<&str> = VIEW_REQUIRED_KEYS
                .into_iter()
                .chain(super::view_data::VIEW_KEYS)
                .collect();
            let (view_definition, variants) = (|| {
                let view = field(&value, "view")?;
                let mut view_keys = VIEW_REQUIRED_KEYS.to_vec();
                view_keys.extend(
                    super::view_data::VIEW_KEYS
                        .iter()
                        .filter(|k| view.get(k).is_some()),
                );
                fields(view, &view_keys)?;
                let root = css::parse_id(get(view, "root_frame")?)?;
                let view_id = css::parse_id(get(view, "id")?)?;
                Ok((
                    ViewDefinition::new(view_id, get(view, "display_name")?.to_owned(), root),
                    super::view_data::parse_variant_fields(view, view_id)?,
                ))
            })()
            .map_err(|e| at_view(&[Step::Key("view")], Some(&view_allowed), e))?;
            let root = view_definition.root_frame;
            reader.view_paths.insert(view_definition.id, path.clone());
            page_definition
                .add_view(view_definition)
                .map_err(|e| at_view(&[Step::Key("view")], None, invalid(e)))?;
            reader.records.view_variants.extend(variants);
            reader.nodes(&path, &value, root, &BTreeSet::new())?;
        }
        definition
            .add_page(page_definition)
            .map_err(|e| at_document(&page_at, None, invalid(e)))?;
    }
    // catalog·컴포넌트·token·interface·Context 파일은 해석 함수가 안에서 키를 검사하므로 허용 키 목록을 넘기지
    // 않습니다(`None`). 모르는 키 위치는 그 이름이 한 곳에만 있을 때 정하고, 아니면 파일만 붙입니다.
    let at_catalog =
        |steps: &[Step<'_>], error| locate_error(files, CATALOG_PATH, steps, None, error);
    let catalog = catalog::decode(
        files
            .get(CATALOG_PATH)
            .ok_or_else(|| invalid("asset catalog가 없습니다").at(CATALOG_PATH, None, None))?,
    )
    .map_err(|e| at_catalog(&[], e))?;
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
    let mut components = ComponentLibrary::new();
    let mut token_sets = Vec::new();
    let mut token_paths = Vec::new();
    for (path, source) in files {
        let at_file = |error| locate_error(files, path, &[], None, error);
        if path.starts_with("components/") {
            ComponentSource::from_text(source)
                .and_then(|component| component.add_to(&mut components))
                .map_err(at_file)?;
            reader.used.insert(path.clone());
        } else if path.starts_with("tokens/") {
            token_sets.push(token::decode(source).map_err(at_file)?);
            token_paths.push(path);
            reader.used.insert(path.clone());
        } else if documents::is_documents_path(path) {
            // 추가 root 문서는 [`documents::decode`]가 읽습니다. 이 문서 하나의 의미에는 들어가지 않습니다.
            reader.used.insert(path.clone());
        }
    }
    let mut interfaces = false;
    for (path, source) in files {
        if interface::is_interface_path(path) {
            interface::apply(&mut components, path, source)
                .map_err(|e| locate_error(files, path, &[], None, e))?;
            reader.used.insert(path.clone());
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
    let context_set = match files.get(CONTEXT_PATH) {
        Some(source) => {
            reader.used.insert(CONTEXT_PATH.to_owned());
            let set = context::decode(source)
                .map_err(|e| locate_error(files, CONTEXT_PATH, &[], None, e))?;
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
    if let Some(unused) = files.keys().find(|path| !reader.used.contains(*path)) {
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

/// UTF-8이 아닌 원본의 첫 잘못된 byte 위치(줄, 그 줄에서 앞선 문자 수 + 1).
fn utf8_error(relative: &str, bytes: &[u8], error: &std::str::Utf8Error) -> TextSourceError {
    let valid = std::str::from_utf8(&bytes[..error.valid_up_to()]).unwrap_or_default();
    let line = valid.matches('\n').count() + 1;
    let col = valid
        .rsplit('\n')
        .next()
        .map_or(0, |last| last.chars().count())
        + 1;
    invalid("UTF-8이 아닌 텍스트 원본").at(relative, Some(Position { line, col }), None)
}

fn collect(
    root: &Path,
    dir: &Path,
    prefix: &str,
    out: &mut BTreeMap<String, String>,
    budget: &mut u64,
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
            return Err(invalid("UTF-8이 아닌 파일 이름").at(lossy, None, None));
        };
        let path = entry.path();
        let relative = join(prefix, &name);
        let kind = fs::symlink_metadata(&path)
            .map_err(|e| TextSourceError::from(e).at(relative.as_str(), None, None))?
            .file_type();
        if kind.is_symlink() {
            return Err(
                invalid("텍스트 원본 안의 symlink는 따르지 않습니다").at(relative, None, None)
            );
        }
        if kind.is_dir() {
            collect(root, &path, &relative, out, budget)?;
        } else if name.ends_with(EXT) {
            // macOS가 exFAT 같은 볼륨에 만드는 AppleDouble 파일은 원본이 아닙니다(ADR-0149 결정 7).
            if source_file::is_apple_double(&path)
                .map_err(|e| TextSourceError::from(e).at(relative.as_str(), None, None))?
            {
                continue;
            }
            if out.len() == MAX_PROJECT_FILES {
                return Err(invalid(format!(
                    "텍스트 원본 파일 수 상한 {MAX_PROJECT_FILES}개를 넘습니다"
                ))
                .at(relative, None, None));
            }
            let limit = (*budget).min(MAX_INPUT_BYTES as u64);
            let bytes =
                source_file::read(&path, limit).map_err(|e| read_error(&relative, limit, e))?;
            *budget -= bytes.len() as u64;
            let text = match String::from_utf8(bytes) {
                Ok(text) => text,
                Err(error) => {
                    return Err(utf8_error(&relative, error.as_bytes(), &error.utf8_error()))
                }
            };
            out.insert(relative, text);
        }
    }
    let _ = root;
    Ok(())
}

/// `design` 폴더의 `.stellar.yaml` 파일을 모두 읽습니다. symlink는 거부합니다. AppleDouble 파일(`._` 이름과 그 머리)은
/// 원본이 아니라 건너뜁니다.
pub fn read_dir(design: &Path) -> Result<BTreeMap<String, String>, TextSourceError> {
    if fs::symlink_metadata(design)?.file_type().is_symlink() {
        return Err(invalid("design 폴더가 symlink입니다"));
    }
    let mut files = BTreeMap::new();
    let mut budget = MAX_PROJECT_BYTES;
    collect(design, design, "", &mut files, &mut budget)?;
    Ok(files)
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
    use stellar_storage::hash::ContentHash;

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
