//! 읽기 전용 조회 (XXIV.4.3).
//!
//! [`ProjectSnapshot`] 하나(열기 시점에 고정한 generation)에서 문서 트리 page, node 속성,
//! token·component 목록을 만듭니다. 결과는 출력 형식과 무관한 Rust 값이며 모두 그 snapshot의
//! [`ProjectRevision`]을 함께 담습니다. 이 모듈은 파일을 쓰지 않습니다.
//!
//! ## layout longhand 값과 출처
//!
//! [`node_layout`]은 node의 layout longhand 전부를 활성 기본값 세트로 풀어(문서 crate `style_defaults::resolve`
//! 하나) 값마다 출처 `explicit` 또는 `default(<세트>)`를 붙입니다(ADR-0082 결정 5, ADR-0087 결정 3). 출처는 고정
//! 크기 enum [`LayoutSource`]이고 세트 이름은 결과에 한 번만 둡니다. [`node_detail`]도 같은 결과를 담습니다.
//!
//! 결과에는 scene·내보내기가 실제로 쓰는 배치([`NodeLayout::placement`], `commands::arrange::align::placement`)도
//! 함께 둡니다. 예를 들어 `position`을 명시하지 않은 자유 배치 자식은 풀린 값이 `position: static`이어도 배치가
//! `free`(저장 이동으로 놓임)입니다. ComponentInstance의 `width`·`height`는 scene과 같이 정의 root 크기입니다
//! (ADR-0154 결정 1·3).
//!
//! ## 노드 최종 값
//!
//! [`node_values`]는 node 하나의 최종 값(ADR-0163)을 render·내보내기와 같은 입력([`crate::node_values`])과 같은 함수
//! (`component::final_values`)로 냅니다: scene node(인스턴스 포함)는 기본 Target Profile 환경으로 평가한 Binding 값,
//! 인스턴스는 펼친 정의 node(nested 인스턴스 chain 포함)마다 연결된 Property override 값입니다. 반영하지 못한 값은 같은
//! 이유 code로 함께 냅니다. 저장 View라 활성 Variant는 입력이 아닙니다.
//!
//! ## 문서 트리 page와 cursor
//!
//! - 순서: 정의 순서(페이지 → View)로 각 View root Frame에서 시작하는 깊이 우선 전위 순회.
//!   형제는 (OrderKey, StableId) 오름차순입니다. 같은 generation이면 항상 같은 순서입니다.
//! - 한 page는 최대 [`MAX_PAGE_LIMIT`]개 node입니다. 대형 문서를 한 응답에 모두 담지 않습니다.
//! - cursor는 (문서, 다음 offset, revision)을 담은 문자열입니다([`TreeCursor`]). 다른 문서나 다른
//!   revision에서 만든 cursor는 거부합니다([`QueryError::CursorDocumentMismatch`],
//!   [`QueryError::StaleCursor`]). 그 사이 다른 writer가 저장했다면 처음부터 다시 조회해야 합니다.

use std::collections::{BTreeMap, HashMap};
use std::fmt;
use std::str::FromStr;

use stellar_commands::arrange::align::{instance_layout_record, placement as placement_of};
use stellar_document::css::style_defaults::{resolve, ValueSource};
use stellar_document::definitions::DocumentDefinition;
use stellar_document::layout_record::format_value;
use stellar_document::model::DocumentModel;
use stellar_document::records::NodePayload;
use stellar_semantic_diff::build::project_document_node;
use stellar_semantic_diff::value::SemanticValue;

use crate::core_types::ids::StableId;
use crate::core_types::order_key::OrderKey;
use crate::core_types::property::{PathSegment, PropertyPath};
use crate::error::DocumentReadError;
use crate::revision::ProjectRevision;
use crate::snapshot::ProjectSnapshot;

/// page 크기 기본값.
pub const DEFAULT_PAGE_LIMIT: usize = 1000;
/// page 크기 상한.
pub const MAX_PAGE_LIMIT: usize = 10_000;

/// 조회 실패.
#[derive(Debug)]
pub enum QueryError {
    /// 문서를 읽지 못했습니다.
    Document(DocumentReadError),
    /// 문서에 그 node가 없습니다.
    UnknownNode {
        /// 문서.
        document: StableId,
        /// 요청 node.
        node: StableId,
    },
    /// page 크기가 1..=[`MAX_PAGE_LIMIT`] 밖입니다.
    InvalidLimit {
        /// 요청 값.
        limit: usize,
    },
    /// cursor 형식이 잘못되었습니다.
    InvalidCursor,
    /// cursor가 다른 문서에서 만들어졌습니다.
    CursorDocumentMismatch {
        /// cursor의 문서.
        cursor: StableId,
        /// 요청 문서.
        requested: StableId,
    },
    /// cursor를 만든 뒤 프로젝트 revision이 바뀌었습니다.
    StaleCursor {
        /// cursor의 revision.
        cursor: ProjectRevision,
        /// 현재 revision.
        current: ProjectRevision,
    },
    /// cursor offset이 문서 node 수를 넘습니다.
    CursorOutOfRange {
        /// cursor offset.
        offset: usize,
        /// 문서 node 수.
        total: usize,
    },
    /// 속성 투영 실패(semantic snapshot 구성, XIV.3.1).
    Projection(String),
}

impl fmt::Display for QueryError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            QueryError::Document(e) => write!(f, "{e}"),
            QueryError::UnknownNode { document, node } => {
                write!(f, "문서 {document}에 node {node}가 없습니다")
            }
            QueryError::InvalidLimit { limit } => {
                write!(
                    f,
                    "page 크기 {limit}는 1..={MAX_PAGE_LIMIT} 범위여야 합니다"
                )
            }
            QueryError::InvalidCursor => f.write_str("cursor 형식이 올바르지 않습니다"),
            QueryError::CursorDocumentMismatch { cursor, requested } => write!(
                f,
                "cursor는 문서 {cursor}의 것이라 문서 {requested}에 쓸 수 없습니다"
            ),
            QueryError::StaleCursor { cursor, current } => write!(
                f,
                "cursor를 만든 뒤 revision이 바뀌었습니다(cursor {cursor}, 현재 {current})"
            ),
            QueryError::CursorOutOfRange { offset, total } => {
                write!(f, "cursor offset {offset}이 node 수 {total}를 넘습니다")
            }
            QueryError::Projection(e) => write!(f, "속성 투영 실패: {e}"),
        }
    }
}

impl std::error::Error for QueryError {}

impl From<DocumentReadError> for QueryError {
    fn from(e: DocumentReadError) -> QueryError {
        QueryError::Document(e)
    }
}

/// 문서 트리 page cursor.
///
/// 표기: `t1.<offset>.<문서 StableId>.<revision 표기>`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct TreeCursor {
    /// 문서.
    pub document: StableId,
    /// 다음 page의 첫 node 위치(전위 순회 index).
    pub offset: usize,
    /// cursor를 만든 revision.
    pub revision: ProjectRevision,
}

impl fmt::Display for TreeCursor {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "t1.{}.{}.{}", self.offset, self.document, self.revision)
    }
}

impl FromStr for TreeCursor {
    type Err = QueryError;

    fn from_str(text: &str) -> Result<TreeCursor, QueryError> {
        let rest = text.strip_prefix("t1.").ok_or(QueryError::InvalidCursor)?;
        let mut parts = rest.splitn(3, '.');
        let offset = parts.next().ok_or(QueryError::InvalidCursor)?;
        let document = parts.next().ok_or(QueryError::InvalidCursor)?;
        let revision = parts.next().ok_or(QueryError::InvalidCursor)?;
        if offset.is_empty()
            || (offset.len() > 1 && offset.starts_with('0'))
            || !offset.bytes().all(|b| b.is_ascii_digit())
        {
            return Err(QueryError::InvalidCursor);
        }
        Ok(TreeCursor {
            offset: offset.parse().map_err(|_| QueryError::InvalidCursor)?,
            document: document.parse().map_err(|_| QueryError::InvalidCursor)?,
            revision: revision.parse().map_err(|_| QueryError::InvalidCursor)?,
        })
    }
}

/// 문서 트리의 node 한 줄.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TreeNode {
    /// node StableId.
    pub id: StableId,
    /// 부모(`None`이면 View root).
    pub parent: Option<StableId>,
    /// 소속 View.
    pub view: StableId,
    /// View root가 0인 깊이.
    pub depth: u32,
    /// node 종류 이름(`frame`, `text` 등).
    pub kind: &'static str,
    /// 표시 이름(식별에 쓰지 않음).
    pub display_name: String,
    /// 표시 여부.
    pub visible: bool,
    /// 잠금 여부.
    pub locked: bool,
    /// 직접 자식 수.
    pub child_count: usize,
}

/// 문서 트리 page.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TreePage {
    /// 조회한 revision.
    pub revision: ProjectRevision,
    /// 문서.
    pub document: StableId,
    /// 문서 전체 node 수.
    pub total: usize,
    /// 이 page의 첫 node 위치.
    pub offset: usize,
    /// node들(전위 순회 순).
    pub nodes: Vec<TreeNode>,
    /// 다음 page cursor. 마지막 page면 `None`.
    pub next_cursor: Option<TreeCursor>,
}

/// 한 문서의 전위 순회 index. 한 번 만들어 여러 page를 조회합니다.
#[derive(Debug, Clone)]
pub struct DocumentTree {
    revision: ProjectRevision,
    document: StableId,
    nodes: Vec<TreeNode>,
}

impl DocumentTree {
    /// snapshot의 문서 하나를 읽어 순회 index를 만듭니다.
    pub fn load(
        snapshot: &ProjectSnapshot,
        document: StableId,
    ) -> Result<DocumentTree, QueryError> {
        let model = snapshot.document_model(document)?;
        let nodes = preorder(&model);
        Ok(DocumentTree {
            revision: snapshot.revision(),
            document,
            nodes,
        })
    }

    /// 문서 전체 node 수(순회에 닿는 node).
    pub fn total(&self) -> usize {
        self.nodes.len()
    }

    /// 전위 순회 위치의 한 행을 빌립니다. 범위 밖이면 `None`입니다.
    pub fn node(&self, index: usize) -> Option<&TreeNode> {
        self.nodes.get(index)
    }

    /// page 하나를 만듭니다. `cursor`가 없으면 첫 page, `limit`은 1..=[`MAX_PAGE_LIMIT`].
    pub fn page(&self, cursor: Option<&TreeCursor>, limit: usize) -> Result<TreePage, QueryError> {
        if limit == 0 || limit > MAX_PAGE_LIMIT {
            return Err(QueryError::InvalidLimit { limit });
        }
        let offset = match cursor {
            None => 0,
            Some(cursor) => {
                if cursor.document != self.document {
                    return Err(QueryError::CursorDocumentMismatch {
                        cursor: cursor.document,
                        requested: self.document,
                    });
                }
                if cursor.revision != self.revision {
                    return Err(QueryError::StaleCursor {
                        cursor: cursor.revision,
                        current: self.revision,
                    });
                }
                cursor.offset
            }
        };
        let total = self.nodes.len();
        if offset > total || (cursor.is_some() && offset == total) {
            return Err(QueryError::CursorOutOfRange { offset, total });
        }
        let end = offset.saturating_add(limit).min(total);
        let nodes = self.nodes[offset..end].to_vec();
        let next_cursor = (end < total).then_some(TreeCursor {
            document: self.document,
            offset: end,
            revision: self.revision,
        });
        Ok(TreePage {
            revision: self.revision,
            document: self.document,
            total,
            offset,
            nodes,
            next_cursor,
        })
    }
}

/// 문서 트리 page를 조회합니다([`DocumentTree::load`] + [`DocumentTree::page`]).
pub fn document_tree_page(
    snapshot: &ProjectSnapshot,
    document: StableId,
    cursor: Option<&TreeCursor>,
    limit: usize,
) -> Result<TreePage, QueryError> {
    if limit == 0 || limit > MAX_PAGE_LIMIT {
        return Err(QueryError::InvalidLimit { limit });
    }
    if let Some(cursor) = cursor {
        // 문서를 읽기 전에 싸게 거부할 수 있는 cursor는 먼저 거부합니다.
        if cursor.document != document {
            return Err(QueryError::CursorDocumentMismatch {
                cursor: cursor.document,
                requested: document,
            });
        }
        if cursor.revision != snapshot.revision() {
            return Err(QueryError::StaleCursor {
                cursor: cursor.revision,
                current: snapshot.revision(),
            });
        }
    }
    DocumentTree::load(snapshot, document)?.page(cursor, limit)
}

/// 정의 순서 View별 깊이 우선 전위 순회(형제는 (OrderKey, StableId) 순). 반복 구현입니다.
fn preorder(model: &DocumentModel) -> Vec<TreeNode> {
    // 검증된 모델의 공통 필드만 읽습니다. 전체 payload를 영속 레코드로 복제·정렬하지 않습니다.
    let records: Vec<_> = model
        .columns()
        .iter_live()
        .map(|handle| {
            let fields = model.columns().get(handle).expect("live node");
            let parent = fields
                .parent
                .map(|handle| model.stable_id(handle).expect("검증된 부모"));
            (fields, parent)
        })
        .collect();
    let by_id: HashMap<StableId, usize> = records
        .iter()
        .enumerate()
        .map(|(i, (n, _))| (n.stable_id, i))
        .collect();
    let mut children: HashMap<StableId, Vec<(&OrderKey, StableId, usize)>> = HashMap::new();
    for (index, (node, parent)) in records.iter().enumerate() {
        if let Some(parent) = parent {
            children
                .entry(*parent)
                .or_default()
                .push((&node.order_key, node.stable_id, index));
        }
    }
    for list in children.values_mut() {
        list.sort();
    }
    let mut out = Vec::with_capacity(records.len());
    for view in model.definition().pages.iter().flat_map(|page| &page.views) {
        let Some(&root) = by_id.get(&view.root_frame) else {
            continue;
        };
        let mut stack: Vec<(usize, u32)> = vec![(root, 0)];
        while let Some((index, depth)) = stack.pop() {
            let (record, parent) = &records[index];
            let kids = children
                .get(&record.stable_id)
                .map_or(&[][..], Vec::as_slice);
            out.push(TreeNode {
                id: record.stable_id,
                parent: *parent,
                view: view.id,
                depth,
                kind: record.kind.name(),
                display_name: record.display_name.clone(),
                visible: record.visible,
                locked: record.locked,
                child_count: kids.len(),
            });
            for &(_, _, child) in kids.iter().rev() {
                stack.push((child, depth + 1));
            }
        }
    }
    out
}

/// 출력 형식과 무관한 속성 값(semantic snapshot 값 XIV.3.1의 표시용 사본).
#[derive(Debug, Clone, PartialEq)]
pub enum OpsValue {
    /// 불리언.
    Bool(bool),
    /// 부호 없는 정수.
    Uint(u64),
    /// 문자열.
    Text(String),
    /// StableId 참조.
    Id(StableId),
    /// StableId 목록.
    Ids(Vec<StableId>),
    /// 유한 float 목록.
    Floats(Vec<f32>),
    /// core-types 타입드 값: type tag와 canonical bytes(III.3.5).
    Typed {
        /// [`TypedValue::type_tag`](crate::core_types::typed_value::TypedValue::type_tag).
        type_tag: u8,
        /// canonical bytes.
        bytes: Vec<u8>,
    },
    /// 불투명 canonical bytes(path command·text payload 등).
    Bytes(Vec<u8>),
}

impl OpsValue {
    /// 값 종류 이름.
    pub fn type_name(&self) -> &'static str {
        match self {
            OpsValue::Bool(_) => "bool",
            OpsValue::Uint(_) => "uint",
            OpsValue::Text(_) => "text",
            OpsValue::Id(_) => "id",
            OpsValue::Ids(_) => "ids",
            OpsValue::Floats(_) => "floats",
            OpsValue::Typed { .. } => "typed",
            OpsValue::Bytes(_) => "bytes",
        }
    }
}

impl From<&SemanticValue> for OpsValue {
    fn from(value: &SemanticValue) -> OpsValue {
        match value {
            SemanticValue::Bool(v) => OpsValue::Bool(*v),
            SemanticValue::Uint(v) => OpsValue::Uint(*v),
            SemanticValue::Text(v) => OpsValue::Text(v.clone()),
            SemanticValue::Id(v) => OpsValue::Id(*v),
            SemanticValue::Ids(v) => OpsValue::Ids(v.clone()),
            SemanticValue::Floats(v) => OpsValue::Floats(v.iter().map(|f| f.get()).collect()),
            SemanticValue::Typed(v) => OpsValue::Typed {
                type_tag: v.type_tag(),
                bytes: v.to_bytes(),
            },
            SemanticValue::Bytes(v) => OpsValue::Bytes(v.clone()),
        }
    }
}

/// 속성 경로 표기: key마다 문서 registry 이름(CSS longhand 또는 Stellar 이름, `css::registry::name_of`)을 `/`로
/// 연결하고, tail이 있으면 `[index]` 또는 `{key}`입니다. registry에 없는 key(semantic snapshot 전용 `0xE0xx` 등)는
/// 4자리 16진수입니다(ADR-0075 개정).
///
/// 예: `border-top-left-radius`, `border[1]`, `0xe001`. 정확한 numeric key는 [`property_key_label`]입니다. 경로
/// root(소유 객체)는 표기에 넣지 않습니다.
pub fn property_path_label(path: &PropertyPath) -> String {
    label(path, |key| {
        stellar_document::css::registry::name_of(key)
            .map(str::to_owned)
            .unwrap_or_else(|| hex_key(key))
    })
}

/// 속성 경로의 numeric 표기: key를 4자리 16진수로 `/` 연결합니다(예: `0x0101/0x0102[3]`). JSON 출력의 보조
/// 필드(`key`)입니다.
pub fn property_key_label(path: &PropertyPath) -> String {
    label(path, hex_key)
}

fn hex_key(key: crate::core_types::property::PropertyKey) -> String {
    format!("0x{:04x}", key.0)
}

fn label(
    path: &PropertyPath,
    name: impl Fn(crate::core_types::property::PropertyKey) -> String,
) -> String {
    let mut out = path
        .keys()
        .iter()
        .map(|key| name(*key))
        .collect::<Vec<_>>()
        .join("/");
    match path.tail() {
        None => {}
        Some(PathSegment::Index(index)) => out.push_str(&format!("[{index}]")),
        Some(PathSegment::Key(key)) => out.push_str(&format!("{{{key}}}")),
    }
    out
}

/// node 속성 한 개.
#[derive(Debug, Clone, PartialEq)]
pub struct NodeProperty {
    /// [`property_path_label`] 표기(registry 이름).
    pub path: String,
    /// [`property_key_label`] 표기(numeric key, 보조).
    pub key: String,
    /// 값.
    pub value: OpsValue,
}

/// layout longhand 값의 출처(ADR-0082 결정 5). 고정 크기이고 세트 이름은 [`NodeLayout::style_defaults`] 하나입니다.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LayoutSource {
    /// 사용자가 명시한 값(layout record 또는 payload 크기). 세트 값과 같아도 명시입니다.
    Explicit,
    /// 활성 기본값 세트의 값.
    Default,
}

/// node의 layout longhand 값 하나.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LayoutProperty {
    /// CSS longhand 이름.
    pub longhand: &'static str,
    /// 정규 CSS 값 텍스트(`layout_record::format_value`).
    pub value: String,
    /// 출처.
    pub source: LayoutSource,
}

/// node 하나의 풀린 layout longhand 전체.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NodeLayout {
    /// 활성 기본값 세트 이름. `default` 출처의 세트입니다.
    pub style_defaults: String,
    /// 기본값 구획 이름(`frame`·`text`·`image`·`shape`).
    pub class: &'static str,
    /// scene·내보내기가 쓰는 배치(`root`·`flow`·`inset`·`free`, ADR-0154 결정 1).
    pub placement: &'static str,
    /// longhand 순서(`LayoutLonghand::ALL`)의 값.
    pub values: Vec<LayoutProperty>,
}

impl NodeLayout {
    /// 출처 표기: `explicit` 또는 `default(<세트 이름>)`.
    pub fn source_label(&self, source: LayoutSource) -> String {
        match source {
            LayoutSource::Explicit => "explicit".to_string(),
            LayoutSource::Default => format!("default({})", self.style_defaults),
        }
    }
}

/// [`node_layout`]을 풀 수 없는 이유.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum LayoutUnavailable {
    /// 상자가 없는 node(Fragment)라 layout longhand가 없습니다.
    NoBox,
    /// 문서 모델의 활성 기본값 세트 거울을 풀지 못했습니다(고른 사용자 세트의 파일을 읽지 못함, 없는 세트, 순환).
    /// 자세한 진단은 `stellar style-defaults show`가 냅니다. 결과에는 프로젝트 문자열 없이 안정 code만 둡니다.
    StyleDefaults {
        /// 안정 진단 code(`StyleDefaultsError::code`). 고른 사용자 세트의 파일을 읽지 못했으면
        /// `style-defaults-user-sets-unreadable`입니다.
        code: &'static str,
    },
}

impl LayoutUnavailable {
    /// 고정 설명 문구(프로젝트 문자열 없음).
    pub fn message(&self) -> &'static str {
        match self {
            LayoutUnavailable::NoBox => "상자가 없는 node라 layout longhand가 없습니다",
            LayoutUnavailable::StyleDefaults { .. } => "활성 기본값 세트를 풀 수 없습니다",
        }
    }
}

/// ComponentInstance 정의 root Frame 크기. 정의 원본을 읽지 못하거나 정의가 없으면 `None`입니다(그때 크기는 record·세트
/// 값이고, scene도 그 인스턴스를 그리지 못합니다).
fn definition_size(
    snapshot: &ProjectSnapshot,
    instance: &stellar_document::component::instance::ComponentInstancePayload,
) -> Option<(f32, f32)> {
    let (library, _) = crate::component_source::project_library(snapshot).ok()?;
    let entry = library.get(instance.component())?;
    let tree = entry.tree();
    let root = tree.node(tree.tree_root()?)?;
    stellar_document::component::instance::placed_free_frame(root, None)
        .map(|frame| (frame.size.width(), frame.size.height()))
}

/// 이미 읽은 문서 모델에서 node의 layout longhand를 그 모델의 활성 세트 거울로 풉니다(scene·`render`·내보내기와 같은
/// 값, ADR-0154 결정 2). node가 없으면 `None`입니다.
fn resolve_layout(
    snapshot: &ProjectSnapshot,
    model: &DocumentModel,
    node: StableId,
) -> Option<Result<NodeLayout, LayoutUnavailable>> {
    let payload = model.payload(node)?;
    let set = match model.style_set() {
        Ok(set) => set,
        Err(e) => return Some(Err(LayoutUnavailable::StyleDefaults { code: e.code() })),
    };
    let instance;
    let record = match payload {
        // 인스턴스 상자 크기는 정의 root 크기입니다(scene·내보내기와 같은 규칙).
        NodePayload::ComponentInstance(instance_payload) => {
            instance = instance_layout_record(
                node,
                model.layout_record(node),
                definition_size(snapshot, instance_payload),
            );
            instance.as_ref()
        }
        _ => model.layout_record(node),
    };
    let Some(resolved) = resolve(set, payload, record) else {
        return Some(Err(LayoutUnavailable::NoBox));
    };
    let has_parent = model
        .runtime_id(node)
        .and_then(|r| model.columns().get(r))
        .is_some_and(|fields| fields.parent.is_some());
    let root = if has_parent { StableId::NIL } else { node };
    Some(Ok(NodeLayout {
        style_defaults: set.name().to_string(),
        class: resolved.class.name(),
        placement: placement_of(model, set, root, node).name(),
        values: resolved
            .values
            .iter()
            .map(|v| LayoutProperty {
                longhand: v.longhand.name(),
                value: format_value(&v.value),
                source: match v.source {
                    ValueSource::Explicit => LayoutSource::Explicit,
                    ValueSource::Default => LayoutSource::Default,
                },
            })
            .collect(),
    }))
}

/// node 하나의 layout longhand 값과 출처를 조회합니다(ADR-0082 결정 5). 바깥 `Err`는 문서·node 오류이고, 안쪽
/// `Err`는 이 node에 layout 값을 풀 수 없는 이유입니다.
pub fn node_layout(
    snapshot: &ProjectSnapshot,
    document: StableId,
    node: StableId,
) -> Result<Result<NodeLayout, LayoutUnavailable>, QueryError> {
    let model = snapshot.document_model(document)?;
    resolve_layout(snapshot, &model, node).ok_or(QueryError::UnknownNode { document, node })
}

/// node 하나의 공통 필드와 속성.
#[derive(Debug, Clone, PartialEq)]
pub struct NodeDetail {
    /// 조회한 revision.
    pub revision: ProjectRevision,
    /// 문서.
    pub document: StableId,
    /// node.
    pub id: StableId,
    /// 부모(`None`이면 View root).
    pub parent: Option<StableId>,
    /// 형제 순서 키(bytes 16진수).
    pub order_key_hex: String,
    /// node 종류 이름.
    pub kind: &'static str,
    /// 표시 이름.
    pub display_name: String,
    /// 표시 여부.
    pub visible: bool,
    /// 잠금 여부.
    pub locked: bool,
    /// 자식 StableId((OrderKey, StableId) 순).
    pub children: Vec<StableId>,
    /// semantic snapshot 속성(XIV.3.1 투영, 경로 canonical 순).
    pub properties: Vec<NodeProperty>,
    /// 이 node가 소유한 modifier 수.
    pub modifier_count: usize,
    /// layout longhand 값과 출처([`node_layout`]과 같음).
    pub layout: Result<NodeLayout, LayoutUnavailable>,
}

/// node 하나의 공통 필드와 속성을 조회합니다.
pub fn node_detail(
    snapshot: &ProjectSnapshot,
    document: StableId,
    node: StableId,
) -> Result<NodeDetail, QueryError> {
    let model = snapshot.document_model(document)?;
    let record = model
        .record(node)
        .ok_or(QueryError::UnknownNode { document, node })?;
    let object = project_document_node(document, &record)
        .map_err(|e| QueryError::Projection(e.to_string()))?;
    let properties = object
        .properties()
        .iter()
        .map(|(path, value)| NodeProperty {
            path: property_path_label(path),
            key: property_key_label(path),
            value: OpsValue::from(value),
        })
        .collect();
    let modifier_count = model
        .modifier_stack(node)
        .map_or(0, |stack| stack.entries().len());
    Ok(NodeDetail {
        revision: snapshot.revision(),
        document,
        id: record.id,
        parent: record.parent,
        order_key_hex: record
            .order_key
            .as_bytes()
            .iter()
            .map(|b| format!("{b:02x}"))
            .collect(),
        kind: record.kind().name(),
        display_name: record.display_name.clone(),
        visible: record.visible,
        locked: record.locked,
        children: model.children_in_order(node),
        properties,
        modifier_count,
        layout: resolve_layout(snapshot, &model, node)
            .ok_or(QueryError::UnknownNode { document, node })?,
    })
}

/// 노드 최종 값 한 줄(ADR-0163).
#[derive(Debug, Clone, PartialEq)]
pub struct FinalValue {
    /// 값을 받는 인스턴스 안 정의 node(scene node 값이면 `None`).
    pub definition: Option<StableId>,
    /// 정의 node 값이면 인스턴스 chain(바깥 scene 인스턴스 → 그 정의 node를 펼친 nested 인스턴스). scene node 값이면 빈
    /// 목록입니다.
    pub chain: Vec<StableId>,
    /// 속성 경로 표기([`property_path_label`]).
    pub path: String,
    /// numeric key 표기([`property_key_label`]).
    pub key: String,
    /// 값.
    pub value: OpsValue,
    /// 출처: `variant`, `override`, `binding`.
    pub source: &'static str,
    /// 출처 id(binding, override한 Property, Variant면 NIL).
    pub origin: StableId,
}

/// node 하나의 최종 값과 반영하지 못한 값.
#[derive(Debug, Clone, PartialEq)]
pub struct NodeFinalValues {
    /// 조회한 revision.
    pub revision: ProjectRevision,
    /// 문서.
    pub document: StableId,
    /// node.
    pub node: StableId,
    /// 값을 평가한 기본 Target Profile id(없으면 profile 없음).
    pub profile: Option<String>,
    /// 기본 Target Profile을 해석하지 못한 이유(그때 값은 profile 없음 환경으로 평가).
    pub profile_issue: Option<String>,
    /// 저장 값 위에 얹은 값(node 자신, 그다음 인스턴스 안 정의 node를 펼친 순서로).
    pub values: Vec<FinalValue>,
    /// 반영하지 못한 값(같은 순서).
    pub unapplied: Vec<stellar_document::component::final_values::UnappliedValue>,
}

fn final_value(
    node: StableId,
    chain: &[StableId],
    definition: Option<StableId>,
    patch: &stellar_document::component::final_values::ValuePatch,
) -> FinalValue {
    use stellar_document::component::final_values::ValueSource;
    let path = PropertyPath::with_keys(definition.unwrap_or(node), vec![patch.key]);
    let (source, origin) = match patch.source {
        ValueSource::Stored => ("stored", StableId::NIL),
        ValueSource::Variant => ("variant", StableId::NIL),
        ValueSource::Override { property, .. } => ("override", property.stable_id()),
        ValueSource::Binding { binding } => ("binding", binding),
    };
    FinalValue {
        definition,
        chain: chain.to_vec(),
        path: property_path_label(&path),
        key: property_key_label(&path),
        value: OpsValue::Typed {
            type_tag: patch.value.type_tag(),
            bytes: patch.value.to_bytes(),
        },
        source,
        origin,
    }
}

/// node 하나의 최종 값을 조회합니다(모듈 문서 "노드 최종 값"). scene 변환·web 투영과 같은 함수로 값을 얹습니다: node
/// 자신(인스턴스 포함)은 `apply_scene_values`, 인스턴스면 반영할 곳 없는 override(`instance_unapplied`)와 펼친 정의
/// node마다 `apply_expanded_values`(nested 인스턴스 chain 포함)입니다. 그 node가 target인 읽지 못한 binding record는
/// render·web과 같은 `binding-evaluation-failed`입니다. 인스턴스가 소유한 Slot content는 자기 scene node로 조회합니다.
pub fn node_values(
    snapshot: &ProjectSnapshot,
    document: StableId,
    node: StableId,
) -> Result<NodeFinalValues, QueryError> {
    use stellar_commands::change::node_keys;
    use stellar_commands::detach::RegistryValues;
    use stellar_document::component::expansion::{ExpandedNodeId, InstanceExpansion, SceneIndex};
    use stellar_document::component::final_values::{
        apply_expanded_values, apply_scene_values, expanded_record, instance_unapplied,
        SceneValueIndex,
    };
    let model = snapshot.document_model(document)?;
    let record = model
        .record(node)
        .ok_or(QueryError::UnknownNode { document, node })?;
    let mut root = node;
    while let Some(parent) = model.record(root).and_then(|r| r.parent) {
        root = parent;
    }
    let (profile, profile_issue) = match crate::node_values::project_profile(snapshot) {
        Ok(profile) => (profile, None),
        Err(issue) => (None, Some(issue.to_string())),
    };
    let library = crate::component_source::resolved_library(snapshot)
        .ok()
        .map(|(library, _)| library);
    let inputs = crate::node_values::snapshot_values(
        snapshot,
        &model,
        library.as_ref(),
        root,
        profile.as_ref(),
    )
    .map_err(QueryError::Projection)?;
    let scene = SceneValueIndex::build(
        std::iter::empty(),
        Some(&inputs.bindings),
        std::iter::empty(),
        Some(node_keys::VISIBLE),
    );
    let mut values = Vec::new();
    let mut unapplied = Vec::new();
    let mut own = record.clone();
    let applied = apply_scene_values(&mut own, scene.node(node), &RegistryValues);
    values.extend(
        applied
            .applied
            .iter()
            .map(|patch| final_value(node, &[], None, patch)),
    );
    unapplied.extend(applied.unapplied);
    // render·web이 같은 code로 내는 읽지 못한 binding(그 node가 target)입니다.
    unapplied.extend(inputs.unreadable_on(&model, node));
    if matches!(record.payload, NodePayload::ComponentInstance(_)) {
        let index = SceneIndex::from_model(&model);
        let expansion = library
            .as_ref()
            .and_then(|library| InstanceExpansion::new(library, &index, node).ok());
        if let Some(expansion) = expansion {
            unapplied.extend(instance_unapplied(
                expansion.entry(),
                node,
                expansion.payload(),
                &inputs.links,
                node,
            ));
            for id in expansion.walk().unwrap_or_default() {
                let ExpandedNodeId::Virtual { instances, source } = &id else {
                    continue;
                };
                let Some(mut value) = expansion.node(&id).ok().and_then(|expanded| {
                    expanded
                        .payload_value()
                        .map(|payload| expanded_record(&expanded, payload.into_owned()))
                }) else {
                    continue;
                };
                let applied = apply_expanded_values(
                    &expansion,
                    &id,
                    &mut value,
                    &inputs.links,
                    Some(&scene),
                    &RegistryValues,
                );
                values.extend(
                    applied
                        .applied
                        .iter()
                        .map(|patch| final_value(node, instances, Some(*source), patch)),
                );
                unapplied.extend(applied.unapplied);
            }
        }
    }
    Ok(NodeFinalValues {
        revision: snapshot.revision(),
        document,
        node,
        profile: profile.map(|p| p.id.as_str().to_owned()),
        profile_issue,
        values,
        unapplied,
    })
}

/// 문서 정의의 페이지·View 개요.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DocumentOutline {
    /// 문서.
    pub id: StableId,
    /// 표시 이름.
    pub display_name: String,
    /// 페이지(표시 순).
    pub pages: Vec<PageOutline>,
}

/// 페이지 개요.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PageOutline {
    /// 페이지.
    pub id: StableId,
    /// 표시 이름.
    pub display_name: String,
    /// View(표시 순).
    pub views: Vec<ViewOutline>,
}

/// View 개요.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ViewOutline {
    /// View.
    pub id: StableId,
    /// 표시 이름.
    pub display_name: String,
    /// root Frame.
    pub root_frame: StableId,
}

impl From<&DocumentDefinition> for DocumentOutline {
    fn from(definition: &DocumentDefinition) -> DocumentOutline {
        DocumentOutline {
            id: definition.id,
            display_name: definition.display_name().to_string(),
            pages: definition
                .pages
                .iter()
                .map(|page| PageOutline {
                    id: page.id,
                    display_name: page.display_name().to_string(),
                    views: page
                        .views
                        .iter()
                        .map(|view| ViewOutline {
                            id: view.id,
                            display_name: view.display_name().to_string(),
                            root_frame: view.root_frame,
                        })
                        .collect(),
                })
                .collect(),
        }
    }
}

/// 프로젝트 구조: 문서 개요와 저장 chunk 요약.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProjectStructure {
    /// 조회한 revision.
    pub revision: ProjectRevision,
    /// 문서 개요(snapshot 문서 순).
    pub documents: Vec<DocumentOutline>,
    /// chunk kind별 개수(kind code 순, 이름 없는 kind 포함).
    pub chunk_kinds: Vec<(Option<&'static str>, u32, usize)>,
    /// 프로젝트를 연 일의 진단(원본을 읽을 수 없음·cache 손상·복구한 저장, ADR-0152 결정 3). 원본을 읽을 수 없어
    /// 문서 목록이 비었으면 그 이유가 여기에 있습니다.
    pub issues: Vec<crate::snapshot::SnapshotIssue>,
}

/// 프로젝트 구조를 조회합니다.
///
/// 문서를 원본에서 읽는 snapshot(FromText)이면 chunk 개수도 원본을 cache와 같은 방법으로 직렬화한 값입니다
/// ([`ProjectSnapshot::read_chunk_kinds`], `stellar cache rebuild`가 만들 generation과 같음). 원본보다 뒤처진 cache의 값을
/// 원본 revision과 함께 내지 않습니다(ADR-0152 개정). 원본을 읽을 수 없으면 문서 개요와 chunk 개수는 비고 그 이유가
/// `issues`에 있습니다. cache가 있든 없든 같은 원본에는 같은 결과입니다.
pub fn project_structure(snapshot: &ProjectSnapshot) -> ProjectStructure {
    let broken = snapshot.source_diagnostic().is_some();
    ProjectStructure {
        revision: snapshot.revision(),
        documents: if broken {
            Vec::new()
        } else {
            snapshot
                .documents()
                .iter()
                .map(DocumentOutline::from)
                .collect()
        },
        chunk_kinds: read_chunk_kinds(snapshot)
            .iter()
            .map(|k| (k.name, k.code, k.count))
            .collect(),
        issues: snapshot.issues(),
    }
}

/// 문서를 읽는 곳의 chunk kind별 개수([`ProjectSnapshot::read_chunk_kinds`]). 원본을 읽을 수 없으면 비어 있습니다.
fn read_chunk_kinds(snapshot: &ProjectSnapshot) -> Vec<crate::snapshot::ChunkKindCount> {
    snapshot.read_chunk_kinds().unwrap_or_default()
}

/// token·component 같은 정의 집합 조회 결과.
///
/// 문서를 읽는 곳(cache, 원본에서 읽으면 원본을 직렬화한 chunk)의 token·component chunk pointer를 셉니다. 별도로 저장한 컴포넌트 YAML의
/// 프로젝트 수준 조회는 [`crate::component_source::query`]로 수행합니다.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DefinitionSet {
    /// 조회한 revision.
    pub revision: ProjectRevision,
    /// chunk kind 이름.
    pub chunk_kind: &'static str,
    /// generation에 있는 해당 kind chunk 수.
    pub chunk_count: usize,
    /// 해석한 항목 이름(현재 저장 포맷 없음 → 비어 있음).
    pub entries: Vec<String>,
}

fn definition_set(snapshot: &ProjectSnapshot, kind: &'static str) -> DefinitionSet {
    DefinitionSet {
        revision: snapshot.revision(),
        chunk_kind: kind,
        chunk_count: read_chunk_kinds(snapshot)
            .iter()
            .find(|k| k.name == Some(kind))
            .map_or(0, |k| k.count),
        entries: Vec::new(),
    }
}

/// token 집합을 조회합니다([`DefinitionSet`] 한계 참조).
pub fn tokens(snapshot: &ProjectSnapshot) -> DefinitionSet {
    definition_set(snapshot, "token-set")
}

/// generation에 저장된 component-library chunk 개요. 프로젝트 원본은 [`crate::component_source::query`]로 조회합니다.
pub fn components(snapshot: &ProjectSnapshot) -> DefinitionSet {
    definition_set(snapshot, "component-library")
}

/// 문서별 node 수(snapshot의 모든 문서를 읽습니다).
pub fn document_node_counts(
    snapshot: &ProjectSnapshot,
) -> Result<BTreeMap<StableId, usize>, QueryError> {
    let mut out = BTreeMap::new();
    for document in snapshot.documents() {
        let records = snapshot.document_records(document.id)?;
        out.insert(document.id, records.nodes.len());
    }
    Ok(out)
}
