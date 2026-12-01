//! 한 컴포넌트 정의와 Free Frame tree를 담는 opt-in YAML 원본.
use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::path::{Path, PathBuf};

use stellar_core_types::{
    color::Color,
    ids::StableId,
    order_key::OrderKey,
    reference::{ComponentRef, NodeRef},
    value::Size2,
};
use stellar_document::component::definition::{
    ComponentDefinition, ComponentLibrary, DefinitionNode, DefinitionTree,
};
use stellar_document::frame::FramePayload;
use stellar_document::record_codec::encode_payload;
use stellar_document::records::{NodePayload, NodeRecord};
use stellar_storage::{hash::ContentHash, source_file};

use super::source_v4::{self, css};
use super::text_codec::{
    field, fields, invalid, mapping, parse, parse_node, scalar, text, Grammar,
};
use super::text_source::TextSourceError;
use crate::folder_name::{collision_key, validate_folder_name};
use crate::path_resolver::ExternalAccess;
use crate::yaml::{load_restricted, loader::MAX_INPUT_BYTES, write_canonical_checked, YamlValue};

pub use super::text_codec::color_source_value;

pub(crate) const EXT: &str = ".stellar.yaml";
/// 컴포넌트 원본의 유일한 쓰기 버전(ADR-0077 결정 2). v1~v3은 읽기 전용입니다.
pub(crate) const COMPONENT_VERSION: &str = "4";
pub(crate) const MAX_COMPONENT_FILES: usize = 4096;
pub(crate) const MAX_PROJECT_SOURCE_BYTES: u64 = 64 * 1024 * 1024;

/// 컴포넌트 조회(CLI·MCP)에서 사용하는 Frame 속성. 조회 JSON 키는 MCP catalog schema가 고정한 v3 한 줄 표현을
/// 유지합니다. registry CSS 이름으로 바꾸는 일은 MCP payload를 맡은 css-registry 작업이 합니다(ADR-0077 결정 2).
pub fn frame_source_properties(frame: &FramePayload) -> YamlValue {
    super::text_codec::frame(frame)
}

/// 기본 앱이 선택된 원본 한 개에 수행하는 root Frame 편집.
#[derive(Clone, Copy)]
pub enum ComponentRootEdit {
    /// 논리 픽셀 크기.
    Size(Size2),
    /// 원본 색 공간과 비연관 RGBA. None이면 배경 없음.
    Background(Option<Color>),
}

/// 빈 공개 인터페이스와 Free Frame tree의 편집 원본.
#[derive(Debug)]
pub struct ComponentSource {
    definition: ComponentDefinition,
    root: NodeRecord,
    children: BTreeMap<StableId, NodeRecord>,
}

/// 정의 root는 Frame이어야 합니다. 자식은 v4가 쓰는 모든 node 종류를 받습니다(ADR-0077 결정 2).
fn check_root(payload: &NodePayload) -> Result<(), TextSourceError> {
    if !matches!(payload, NodePayload::Frame(_)) {
        return Err(TextSourceError::Unsupported(
            "컴포넌트 정의 root는 Frame이어야 합니다".into(),
        ));
    }
    Ok(())
}

impl ComponentSource {
    /// 새 정의와 독립된 root Frame을 만듭니다. ID는 표시 이름과 독립적입니다.
    pub fn new(id: StableId, name: String, root: StableId) -> Result<Self, TextSourceError> {
        let value = Self {
            definition: ComponentDefinition::new(id, name, NodeRef::new(root)),
            children: BTreeMap::new(),
            root: NodeRecord {
                id: root,
                parent: None,
                order_key: OrderKey::between(None, None),
                visible: true,
                locked: false,
                display_name: "Root".into(),
                payload: NodePayload::Frame(FramePayload::default()),
            },
        };
        value.definition_tree()?;
        Ok(value)
    }

    /// 실제 문서 도메인 정의.
    pub fn definition(&self) -> &ComponentDefinition {
        &self.definition
    }

    /// root Frame 레코드.
    pub fn root(&self) -> &NodeRecord {
        &self.root
    }

    /// 정의 tree에 속한 Frame 수(root 포함).
    pub fn node_count(&self) -> usize {
        self.children.len() + 1
    }

    fn record_mut(&mut self, id: StableId) -> Result<&mut NodeRecord, TextSourceError> {
        if self.root.id == id {
            Ok(&mut self.root)
        } else {
            self.children
                .get_mut(&id)
                .ok_or_else(|| invalid("같은 컴포넌트에 Frame이 필요합니다"))
        }
    }

    fn ensure_unlocked(&self, id: StableId) -> Result<(), TextSourceError> {
        let mut current = Some(id);
        while let Some(id) = current {
            let record = if id == self.root.id {
                &self.root
            } else {
                self.children
                    .get(&id)
                    .ok_or_else(|| invalid("같은 컴포넌트에 Frame이 필요합니다"))?
            };
            if record.locked {
                return Err(invalid("대상 또는 조상 Frame이 잠겨 있습니다"));
            }
            current = record.parent;
        }
        Ok(())
    }

    fn edit_frame(
        &mut self,
        id: StableId,
        edit: ComponentRootEdit,
    ) -> Result<bool, TextSourceError> {
        self.ensure_unlocked(id)?;
        let NodePayload::Frame(frame) = &mut self.record_mut(id)?.payload else {
            unreachable!("validated Frame");
        };
        match edit {
            ComponentRootEdit::Size(size) if size != frame.size => frame.size = size,
            ComponentRootEdit::Background(fill) if fill != frame.background => {
                frame.background = fill
            }
            _ => return Ok(false),
        }
        Ok(true)
    }

    /// 직렬화 순서(StableId)와 부모·자식 순서를 분리합니다. 순환·끊긴 부모도 거부합니다.
    fn definition_tree(&self) -> Result<DefinitionTree, TextSourceError> {
        self.filename()?;
        if self.definition.id == StableId::NIL
            || self.root.id != self.definition.root.id()
            || self.root.parent.is_some()
            || self.children.contains_key(&self.root.id)
        {
            return Err(invalid(
                "component/root ID 또는 root parent가 잘못되었습니다",
            ));
        }
        let mut by_parent: BTreeMap<StableId, Vec<&NodeRecord>> = BTreeMap::new();
        for record in self.children.values() {
            let parent = record
                .parent
                .ok_or_else(|| invalid("자식 Frame의 parent가 필요합니다"))?;
            by_parent.entry(parent).or_default().push(record);
        }
        let mut tree = DefinitionTree::new(self.definition.reference());
        let mut pending = vec![&self.root];
        while let Some(record) = pending.pop() {
            if record.id == StableId::NIL || record.id == self.definition.id {
                return Err(invalid(
                    "component와 Frame에는 서로 다른 StableId가 필요합니다",
                ));
            }
            if record.id == self.root.id {
                check_root(&record.payload)?;
            }
            tree.insert(DefinitionNode {
                id: record.id,
                kind: record.kind(),
                parent: record.parent,
                order_key: record.order_key.clone(),
                visible: record.visible,
                locked: record.locked,
                display_name: record.display_name.clone(),
                payload: encode_payload(&record.payload),
            })
            .map_err(invalid)?;
            if let Some(children) = by_parent.remove(&record.id) {
                pending.extend(children);
            }
        }
        if tree.len() != self.node_count() {
            return Err(invalid("root에 연결되지 않은 Frame 또는 순환 parent입니다"));
        }
        Ok(tree)
    }

    /// 표시 이름과 전체 StableId의 SHA-256 앞 12자리(hex)로 만든 파일명.
    pub fn filename(&self) -> Result<String, TextSourceError> {
        source_filename(self.definition.display_name(), self.definition.id)
    }

    /// library 항목을 원본으로 옮깁니다. Property·Slot·상태 머신은 표현식 문법이 정해지기 전이라 거부합니다
    /// (ADR-0077 결정 3).
    pub fn from_entry(
        entry: &stellar_document::component::definition::ComponentEntry,
    ) -> Result<Self, TextSourceError> {
        let definition = entry.definition();
        if !definition.properties().is_empty()
            || !definition.slots().is_empty()
            || entry.slots().next().is_some()
            || !entry.state_machine().is_empty()
        {
            return Err(TextSourceError::Unsupported(format!(
                "컴포넌트 {}의 Property·Slot·상태 머신",
                definition.id
            )));
        }
        let mut root = None;
        let mut children = BTreeMap::new();
        for node in entry.tree().iter() {
            let record = NodeRecord {
                id: node.id,
                parent: node.parent,
                order_key: node.order_key.clone(),
                visible: node.visible,
                locked: node.locked,
                display_name: node.display_name.clone(),
                payload: stellar_document::record_codec::decode_payload(node.kind, &node.payload)
                    .map_err(invalid)?,
            };
            if record.id == definition.root.id() {
                root = Some(record);
            } else {
                children.insert(record.id, record);
            }
        }
        let source = Self {
            definition: definition.clone(),
            root: root.ok_or_else(|| invalid("정의 tree에 root가 없습니다"))?,
            children,
        };
        source.definition_tree()?;
        Ok(source)
    }

    /// 정의와 정의 tree 레코드(root 포함)로 원본을 만듭니다. tree가 정의와 맞지 않으면 거부합니다. semantic merge
    /// 결과처럼 레코드에서 다시 쓸 때 씁니다(ADR-0081 결정 1).
    pub fn from_records(
        definition: ComponentDefinition,
        nodes: impl IntoIterator<Item = NodeRecord>,
    ) -> Result<Self, TextSourceError> {
        let root_id = definition.root.id();
        let mut root = None;
        let mut children = BTreeMap::new();
        for record in nodes {
            if record.id == root_id {
                if root.replace(record).is_some() {
                    return Err(invalid("정의 tree에 root가 둘입니다"));
                }
            } else if let Some(previous) = children.insert(record.id, record) {
                return Err(invalid(format!("중복 node {}", previous.id)));
            }
        }
        let root = root.ok_or_else(|| invalid("정의 tree에 root가 없습니다"))?;
        check_root(&root.payload)?;
        let source = Self {
            definition,
            root,
            children,
        };
        source.definition_tree()?;
        Ok(source)
    }

    /// 유일한 쓰기 버전 v4의 canonical 텍스트(ADR-0077 결정 2).
    pub fn to_text(&self) -> Result<String, TextSourceError> {
        self.to_yaml()
    }

    /// 원본 텍스트를 읽습니다(v1~v4).
    pub(crate) fn from_text(text: &str) -> Result<Self, TextSourceError> {
        let source = Self::decode(text)?;
        source.definition_tree()?;
        Ok(source)
    }

    /// 정의와 tree를 library에 등록합니다.
    pub(crate) fn add_to(&self, library: &mut ComponentLibrary) -> Result<(), TextSourceError> {
        library
            .insert(self.definition.clone(), self.definition_tree()?)
            .map_err(invalid)
    }

    /// 검증한 정의를 유일한 쓰기 버전 v4의 canonical YAML로 직렬화합니다(ADR-0077 결정 2).
    ///
    /// node는 root를 포함해 StableId 오름차순 `nodes` 목록 하나에 씁니다. Frame payload 키는 registry 이름·순서이고
    /// 값은 CSS 문법입니다.
    fn to_yaml(&self) -> Result<String, TextSourceError> {
        let mut records: Vec<&NodeRecord> = self.children.values().collect();
        records.push(&self.root);
        records.sort_by_key(|record| record.id);
        let value = YamlValue::Mapping(vec![
            (scalar("format"), scalar("stellar-component")),
            (scalar("schema_version"), scalar(COMPONENT_VERSION)),
            (
                scalar("component"),
                mapping([
                    ("id", scalar(self.definition.id)),
                    ("name", scalar(self.definition.display_name())),
                    ("root", scalar(self.definition.root.id())),
                    (
                        "local-tokens",
                        scalar(css::id_list(
                            self.definition.local_tokens().iter().map(|t| t.id()),
                        )),
                    ),
                ]),
            ),
            (
                scalar("nodes"),
                YamlValue::Sequence(
                    records
                        .into_iter()
                        .map(|record| source_v4::node::node(record, None, None))
                        .collect::<Result<_, _>>()?,
                ),
            ),
        ]);
        write_canonical_checked(&value).map_err(invalid)
    }

    /// 쓰기 v4 원본을 읽습니다.
    fn decode_v4(v: &YamlValue) -> Result<Self, TextSourceError> {
        fields(v, &["format", "schema_version", "component", "nodes"])?;
        let component = field(v, "component")?;
        fields(component, &["id", "name", "root", "local-tokens"])?;
        let root_id = css::parse_id(text(field(component, "root")?)?)?;
        let mut definition = ComponentDefinition::new(
            css::parse_id(text(field(component, "id")?)?)?,
            text(field(component, "name")?)?.to_owned(),
            NodeRef::new(root_id),
        );
        for token in css::parse_id_list(text(field(component, "local-tokens")?)?)? {
            if !definition
                .local_tokens_mut()
                .insert(stellar_core_types::reference::TokenRef::new(token))
            {
                return Err(invalid("중복 local token"));
            }
        }
        let mut root = None;
        let mut children = BTreeMap::new();
        let mut last = None;
        for item in field(v, "nodes")?
            .as_sequence()
            .ok_or_else(|| invalid("nodes는 sequence여야 합니다"))?
        {
            let (record, _, _) = source_v4::node::parse_node(item, false)?;
            if last.is_some_and(|prev| prev >= record.id) {
                return Err(invalid("node는 StableId 오름차순, 중복 없이 씁니다"));
            }
            last = Some(record.id);
            if record.id == root_id {
                root = Some(record);
            } else {
                children.insert(record.id, record);
            }
        }
        Ok(Self {
            definition,
            root: root.ok_or_else(|| invalid("root node가 nodes에 없습니다"))?,
            children,
        })
    }

    fn decode(src: &str) -> Result<Self, TextSourceError> {
        let v = load_restricted(src).map_err(invalid)?;
        if text(field(&v, "format")?)? != "stellar-component" {
            return Err(TextSourceError::Unsupported("컴포넌트 원본 형식".into()));
        }
        // v1~v3은 커밋된 기존 원본의 읽기 전용 문법입니다. 편집하면 v4로 다시 씁니다.
        let version = text(field(&v, "schema_version")?)?;
        let grammar = match version {
            "1" | "2" => Grammar::Legacy,
            "3" => Grammar::Current,
            COMPONENT_VERSION => return Self::decode_v4(&v),
            _ => return Err(TextSourceError::Unsupported("컴포넌트 원본 버전".into())),
        };
        let mut children = BTreeMap::new();
        if version == "2" || (version == "3" && v.get("children").is_some()) {
            fields(
                &v,
                &[
                    "format",
                    "schema_version",
                    "component",
                    "root_node",
                    "children",
                ],
            )?;
            let records = field(&v, "children")?
                .as_sequence()
                .filter(|records| !records.is_empty())
                .ok_or_else(|| invalid("children에 자식 Frame이 필요합니다"))?;
            for record in records {
                let record = parse_node(record, grammar)?;
                if children.insert(record.id, record).is_some() {
                    return Err(invalid("중복 자식 Frame ID"));
                }
            }
        } else {
            fields(&v, &["format", "schema_version", "component", "root_node"])?;
        }
        let component = field(&v, "component")?;
        fields(component, &["id", "name", "root"])?;
        let value = Self {
            definition: ComponentDefinition::new(
                parse(field(component, "id")?)?,
                text(field(component, "name")?)?.to_owned(),
                NodeRef::new(parse(field(component, "root")?)?),
            ),
            root: parse_node(field(&v, "root_node")?, grammar)?,
            children,
        };
        Ok(value)
    }
}

/// 정확히 하나의 기존 파일. 파일명과 내용에서 같은 StableId·이름을 확인합니다.
pub fn open(path: &Path) -> Result<(ComponentSource, ContentHash), TextSourceError> {
    let (source, hash) = read_source(path)?;
    source.definition_tree()?;
    Ok((source, hash))
}

fn read_source(path: &Path) -> Result<(ComponentSource, ContentHash), TextSourceError> {
    let bytes = source_file::read(path, MAX_INPUT_BYTES as u64)
        .map_err(|e| read_error(path, e, 0, MAX_INPUT_BYTES as u64))?;
    decode_named(path, &bytes)
}

/// 오류 위치에 쓰는 컴포넌트 원본 경로(`components/<파일 이름>`, 다중 파일 reader의 `design/` 기준 경로와 같음).
fn relative_name(path: &Path) -> String {
    format!(
        "components/{}",
        path.file_name().unwrap_or_default().to_string_lossy()
    )
}

/// 파일 하나를 읽은 실패. 1 MiB를 넘는 파일과 합계 상한(`limit`, 원본 합계 `total`)에 걸린 읽기는 다중 파일 reader와
/// 같은 `file-too-large` Invalid(경로·크기·상한)입니다(ADR-0148 개정). 다른 I/O 오류는 그대로입니다.
fn read_error(path: &Path, error: std::io::Error, total: u64, limit: u64) -> TextSourceError {
    if error.kind() != std::io::ErrorKind::FileTooLarge {
        return error.into();
    }
    let len = fs::metadata(path).map_or(MAX_INPUT_BYTES as u64 + 1, |meta| meta.len());
    if len > MAX_INPUT_BYTES as u64 {
        return source_v4::project::file_too_large(&relative_name(path), len);
    }
    total_error(path, total.max(limit.saturating_add(1)), limit)
}

/// 컴포넌트 원본 합계가 `limit`을 넘는 오류. 위치는 읽다가 처음 넘긴 파일입니다.
fn total_error(path: &Path, total: u64, limit: u64) -> TextSourceError {
    let mebibytes = if limit == MAX_PROJECT_SOURCE_BYTES {
        "(64 MiB)"
    } else {
        ""
    };
    invalid(format!(
        "컴포넌트 원본(components/) 크기 {total} bytes가 컴포넌트 상한 {limit} bytes{mebibytes}를 넘습니다"
    ))
    .at(relative_name(path), None, Some("file-too-large"))
}

/// 목록 파일들의 metadata 크기 합(오류 문장의 합계, 읽지 못한 metadata는 0).
fn metadata_total(paths: &[PathBuf]) -> u64 {
    paths
        .iter()
        .filter_map(|path| fs::metadata(path).ok())
        .map(|meta| meta.len())
        .sum()
}

/// 컴포넌트 원본 하나(`dir`의 `filename`, 새 크기 `len`)를 쓰기 전에 읽기 한도를 검사합니다(ADR-0148 개정). 폴더가
/// 프로젝트의 `design/components`이면(프로젝트 root에 `stellar.yaml`) 원본 저장과 같은 `check_write_sizes`로 `design/`
/// 전체(512 MiB·32,768개)와 컴포넌트 몫(64 MiB·4,096개)을, 프로젝트 밖 폴더면 컴포넌트 몫만 셉니다. 같은 이름의 옛
/// 파일은 새 크기로 바꿔 셉니다. 넘으면 쓰지 않습니다.
fn check_write_limit(dir: &Path, filename: &str, len: u64) -> Result<(), TextSourceError> {
    let relative = format!("components/{filename}");
    let folder = dir.canonicalize()?;
    let design = folder.parent().filter(|design| {
        folder.file_name() == Some("components".as_ref())
            && design.file_name() == Some("design".as_ref())
            && design
                .parent()
                .is_some_and(|root| root.join(crate::root::MANIFEST_FILE).is_file())
    });
    if let Some(design) = design {
        let written = BTreeMap::from([(relative.clone(), len)]);
        return source_v4::project::check_write_sizes(design, &written, &BTreeSet::new())
            .map(|_| ())
            .map_err(|error| error.at(relative, None, Some("file-too-large")));
    }
    if len > MAX_INPUT_BYTES as u64 {
        return Err(source_v4::project::file_too_large(&relative, len));
    }
    let mut size = source_v4::project::SourceSize {
        files: 1,
        bytes: len,
        component_files: 1,
        component_bytes: len,
    };
    for path in source_paths(dir)? {
        if path.file_name() == Some(filename.as_ref()) {
            continue;
        }
        let other = fs::metadata(&path)?.len();
        size.files += 1;
        size.bytes += other;
        size.component_files += 1;
        size.component_bytes += other;
    }
    size.check()
        .map_err(|error| error.at(relative, None, Some("file-too-large")))
}

/// 정의 이름과 전체 StableId로 만든 정규 파일명 `<이름>-<SHA-256 앞 12자리 hex>.stellar.yaml`.
pub fn source_filename(name: &str, id: StableId) -> Result<String, TextSourceError> {
    validate_folder_name(name).map_err(invalid)?;
    let filename = format!("{name}{}", id_suffix(id));
    if filename.len() > 255 {
        return Err(invalid("UTF-8 파일명이 255 bytes를 넘습니다"));
    }
    Ok(filename)
}

fn id_suffix(id: StableId) -> String {
    let digest = ContentHash::compute(&id.to_bytes()).digest_hex();
    format!("-{}{EXT}", &digest[..12])
}

/// 파일 식별은 내용의 전체 StableId와 파일명 접미사로 합니다(ADR-0061 결정 5). 이름 부분만 다른
/// 파일(예: 이름을 고치고 파일명을 아직 바꾸지 않은 경우)은 ID로 조립하고, 조회 계층이 진단을
/// 돌려줍니다. 접미사가 다르면 다른 정의의 파일일 수 있으므로 거부합니다.
///
/// 오류에는 다중 파일 reader와 같이 `components/<파일 이름>` 경로와 (알 수 있으면) 줄·열을 붙입니다(ADR-0149 개정).
fn decode_named(
    path: &Path,
    bytes: &[u8],
) -> Result<(ComponentSource, ContentHash), TextSourceError> {
    let relative = relative_name(path);
    let text = std::str::from_utf8(bytes)
        .map_err(|error| source_v4::project::utf8_error(&relative, bytes, &error))?;
    let source = ComponentSource::decode(text)
        .map_err(|error| source_v4::project::locate_file_error(&relative, text, error))?;
    source
        .filename()
        .map_err(|error| error.at(relative.as_str(), None, None))?;
    let name = path.file_name().and_then(|name| name.to_str());
    if !name.is_some_and(|name| name.ends_with(&id_suffix(source.definition.id))) {
        return Err(
            invalid("파일명의 StableId 접미사가 정의와 일치하지 않습니다").at(relative, None, None),
        );
    }
    Ok((source, ContentHash::compute(bytes)))
}

/// 기존 원본을 대체하지 않고 지정 폴더에 새 컴포넌트를 기록합니다.
///
/// 폴더가 아직 없으면(새 프로젝트에는 `design/components/`가 없음) [`ensure_library_dir`]로 한 단계만 만들고 빈
/// 라이브러리로 시작합니다([`read_project_library`]가 폴더 부재를 빈 집합으로 보는 것과 같음, ADR-0159 결정 2).
pub fn create(
    dir: &Path,
    source: &ComponentSource,
) -> Result<(PathBuf, ContentHash), TextSourceError> {
    ensure_library_dir(dir)?;
    let (library, files) = read_library(dir)?;
    create_in(dir, source, library, files)
}

/// 컴포넌트 원본 폴더가 없으면 만들고 `true`를 돌려줍니다. 이미 있으면 아무것도 하지 않습니다(`false`).
///
/// - 마지막 경로 요소 하나만 만듭니다. 부모 폴더가 없으면 `NotFound`입니다(중간 폴더를 지어내지 않음).
/// - `dir` 자리에 어떤 항목이든(끊긴 symlink 포함) 있으면 만들지 않습니다. 끊긴 symlink를 따라 그 대상을 만들지
///   않으므로 기존 읽기의 symlink 규칙이 그대로 적용됩니다.
/// - 부모는 실제 경로로 해석한 뒤 그 안에 만듭니다. 쓰기([`source_file::write_checked`])가 부모를 실제 경로로 해석하는
///   것과 같은 위치입니다.
pub fn ensure_library_dir(dir: &Path) -> Result<bool, TextSourceError> {
    match fs::symlink_metadata(dir) {
        Ok(_) => return Ok(false),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
        Err(error) => return Err(error.into()),
    }
    let Some(name) = dir.file_name() else {
        return Err(invalid("컴포넌트 폴더 이름이 필요합니다"));
    };
    let parent = dir
        .parent()
        .filter(|parent| !parent.as_os_str().is_empty())
        .unwrap_or(Path::new("."))
        .canonicalize()?;
    match fs::create_dir(parent.join(name)) {
        Ok(()) => Ok(true),
        // 다른 생성자가 먼저 만들었습니다. 만든 항목이 무엇이든 다음 읽기가 같은 규칙으로 판정합니다.
        Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => Ok(false),
        Err(error) => Err(error.into()),
    }
}

fn create_in(
    dir: &Path,
    source: &ComponentSource,
    mut library: ComponentLibrary,
    files: ComponentFiles,
) -> Result<(PathBuf, ContentHash), TextSourceError> {
    let filename = source.filename()?;
    let path = dir.join(&filename);
    if files.len() == MAX_COMPONENT_FILES {
        return Err(invalid("컴포넌트 파일 수 상한 초과"));
    }
    let key = collision_key(&filename);
    if files.values().any(|(p, _)| {
        p.file_name()
            .and_then(|s| s.to_str())
            .is_some_and(|name| collision_key(name) == key)
    }) {
        return Err(std::io::Error::from(std::io::ErrorKind::AlreadyExists).into());
    }
    source.add_to(&mut library)?;
    let encoded = source.to_yaml()?;
    check_write_limit(dir, &filename, encoded.len() as u64)?;
    source_file::write_checked(&path, encoded.as_bytes(), None, MAX_INPUT_BYTES as u64)?;
    Ok((path, ContentHash::compute(encoded.as_bytes())))
}

/// 같은 라이브러리 내 ID를 확인하고 지정한 부모의 마지막 자식으로 Frame을 추가합니다. 부모나 그 조상이 잠겼으면
/// 거부합니다(D8).
pub fn add_frame(
    path: &Path,
    expected: ContentHash,
    parent: StableId,
    id: StableId,
    name: String,
    size: Size2,
) -> Result<(ComponentSource, ContentHash), TextSourceError> {
    let (mut source, hash) = open(path)?;
    if hash != expected {
        return Err(TextSourceError::Changed);
    }
    let folder = path
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or(Path::new("."));
    let (library, _) = read_library(folder)?;
    let entry = library
        .get(source.definition.reference())
        .ok_or_else(|| invalid("컴포넌트 정의 누락"))?;
    let tree = entry.tree();
    if id == StableId::NIL
        || library.owner_of(id).is_some()
        || library.get(ComponentRef::new(id)).is_some()
    {
        return Err(invalid("이미 사용 중이거나 비어 있는 Frame ID"));
    }
    if !tree.contains(parent) {
        return Err(invalid("같은 컴포넌트에 parent Frame이 필요합니다"));
    }
    // 잠긴 Frame이나 잠긴 조상 아래에는 넣지 않습니다(D8, `stellar apply`·앱과 같은 규칙).
    source.ensure_unlocked(parent)?;
    let last = tree.children(parent).last().and_then(|id| tree.node(*id));
    let record = NodeRecord {
        id,
        parent: Some(parent),
        order_key: OrderKey::between(last.map(|n| &n.order_key), None),
        visible: true,
        locked: false,
        display_name: name,
        payload: NodePayload::Frame(FramePayload {
            size,
            ..FramePayload::default()
        }),
    };
    source.children.insert(id, record);
    source.definition_tree()?;
    save_changed(path, hash, source)
}

fn save_changed(
    path: &Path,
    hash: ContentHash,
    source: ComponentSource,
) -> Result<(ComponentSource, ContentHash), TextSourceError> {
    let encoded = source.to_yaml()?;
    let folder = path
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or(Path::new("."));
    let filename = path
        .file_name()
        .and_then(|name| name.to_str())
        .ok_or_else(|| invalid("컴포넌트 파일 이름이 필요합니다"))?;
    check_write_limit(folder, filename, encoded.len() as u64)?;
    source_file::write_checked(path, encoded.as_bytes(), Some(hash), MAX_INPUT_BYTES as u64)?;
    Ok((source, ContentHash::compute(encoded.as_bytes())))
}

fn open_expected(
    path: &Path,
    expected: ContentHash,
) -> Result<(ComponentSource, ContentHash), TextSourceError> {
    let (source, hash) = open(path)?;
    if hash != expected {
        return Err(TextSourceError::Changed);
    }
    Ok((source, hash))
}

/// 기존 hash로 단일 파일의 Frame 크기를 조건부 저장합니다.
pub fn resize(
    path: &Path,
    expected: ContentHash,
    size: Size2,
) -> Result<(ComponentSource, ContentHash), TextSourceError> {
    edit_root(path, expected, ComponentRootEdit::Size(size))
}

/// 단일 원본의 루트에 앱과 같은 잠금·무변경 판정을 적용합니다.
pub fn edit_root(
    path: &Path,
    expected: ContentHash,
    edit: ComponentRootEdit,
) -> Result<(ComponentSource, ContentHash), TextSourceError> {
    let (source, hash) = open_expected(path, expected)?;
    let id = source.root.id;
    edit_record(path, source, hash, id, edit)
}

fn edit_record(
    path: &Path,
    mut source: ComponentSource,
    hash: ContentHash,
    id: StableId,
    edit: ComponentRootEdit,
) -> Result<(ComponentSource, ContentHash), TextSourceError> {
    if !source.edit_frame(id, edit)? {
        return Ok((source, hash));
    }
    save_changed(path, hash, source)
}

/// 조립할 때 읽은 각 원본 경로와 실제 bytes의 hash. 키는 전체 component ID입니다.
pub type ComponentFiles = BTreeMap<StableId, (PathBuf, ContentHash)>;

/// 같은 폴더의 컴포넌트 정의를 기존 library로 재조립합니다. 참조는 전체 StableId를 사용합니다.
///
/// 읽기 전에 파일 하나 1 MiB와 합계 64 MiB(프로젝트 읽기와 같은 컴포넌트 몫)를 검사합니다(ADR-0148 개정).
pub fn read_library(dir: &Path) -> Result<(ComponentLibrary, ComponentFiles), TextSourceError> {
    assemble_library(dir, read_source)
}

/// 고정 프로젝트의 opt-in 텍스트 라이브러리. 폴더 부재는 빈 집합입니다.
///
/// symlink 읽기는 신뢰 상태에서 얻은 `access` 하나로 정합니다(기술 아키텍처 §19.3, ADR-0061 결정 8).
/// [`ExternalAccess::Allowed`]이면 프로젝트 안·밖 target을 모두 읽고, [`ExternalAccess::MetadataOnly`]이면
/// 프로젝트 밖 target(폴더 또는 파일)의 내용을 읽지 않습니다. 한 요청의 전체 YAML 읽기는 64 MiB입니다.
pub fn read_project_library(
    root: &Path,
    access: ExternalAccess,
) -> Result<(ComponentLibrary, ComponentFiles), TextSourceError> {
    let (library, files, _) = project_library(root, MAX_PROJECT_SOURCE_BYTES, access)?;
    Ok((library, files))
}

fn project_library(
    root: &Path,
    limit: u64,
    access: ExternalAccess,
) -> Result<(ComponentLibrary, ComponentFiles, u64), TextSourceError> {
    let Some(paths) = project_source_paths(root, access)? else {
        return Ok((ComponentLibrary::new(), BTreeMap::new(), limit));
    };
    let mut remaining = limit;
    // 읽기·예산 차감·조립은 정렬된 파일 순서대로 합니다. 앞 파일의 ID 충돌이 뒤 파일의 오류보다 먼저 보고됩니다.
    let (library, files) = assemble(paths.files.iter().map(|path| {
        let bytes = paths.read(path, &mut remaining, limit)?;
        let path = path.clone();
        let (source, hash) = decode_named(&path, &bytes)?;
        Ok((path, source, hash))
    }))?;
    Ok((library, files, remaining))
}

/// 실제 경계 안에서 bytes를 읽어 만든 원본 파일 목록. 읽기 요청 하나에만 유효합니다.
pub struct ProjectSourceIndex {
    root: PathBuf,
    access: ExternalAccess,
    paths: BTreeMap<std::ffi::OsString, (PathBuf, ContentHash)>,
    hash: ContentHash,
}

impl ProjectSourceIndex {
    /// 관측한 파일 이름과 bytes 집합의 결정적 hash.
    pub fn hash(&self) -> ContentHash {
        self.hash
    }

    /// 이 목록을 관측한 실제 프로젝트 루트.
    pub fn project_root(&self) -> &Path {
        &self.root
    }

    /// 비교를 위해 관측한 (파일명, bytes hash) 목록.
    pub fn entries(&self) -> &BTreeMap<std::ffi::OsString, (PathBuf, ContentHash)> {
        &self.paths
    }
    /// 앞서 읽은 파일 하나를 같은 경계·상한·hash로 재검증하여 독립된 정의를 조립합니다.
    pub fn library_for(&self, name: &std::ffi::OsStr) -> Result<ComponentLibrary, TextSourceError> {
        let (path, expected) = self
            .paths
            .get(name)
            .ok_or_else(|| invalid("관측한 컴포넌트 원본이 필요합니다"))?;
        let mut remaining = MAX_INPUT_BYTES as u64;
        let bytes = read_project_source(&self.root, self.access, path, &mut remaining).map_err(
            |error| match error {
                ReadFailure::Io(error) => read_error(path, error, 0, MAX_INPUT_BYTES as u64),
                ReadFailure::Source(error) => error,
            },
        )?;
        let (source, hash) = decode_named(path, &bytes)?;
        if &hash != expected {
            return Err(TextSourceError::Changed);
        }
        let mut library = ComponentLibrary::new();
        source.add_to(&mut library)?;
        Ok(library)
    }
}

/// 원본 전체의 바이트 상한을 확인하면서 개별 파일 hash도 보존합니다.
/// symlink 정책은 [`read_project_library`]와 같습니다.
pub fn project_source_index(
    root: &Path,
    access: ExternalAccess,
) -> Result<ProjectSourceIndex, TextSourceError> {
    let Some(paths) = project_source_paths(root, access)? else {
        return Ok(ProjectSourceIndex {
            root: root.into(),
            access,
            paths: BTreeMap::new(),
            hash: ContentHash::compute(&[]),
        });
    };
    let mut remaining = MAX_PROJECT_SOURCE_BYTES;
    let mut entries = BTreeMap::new();
    for path in &paths.files {
        let bytes = paths.read(path, &mut remaining, MAX_PROJECT_SOURCE_BYTES)?;
        let name = path
            .file_name()
            .ok_or_else(|| invalid("컴포넌트 파일 이름이 필요합니다"))?
            .to_owned();
        entries.insert(name, (path.clone(), ContentHash::compute(&bytes)));
    }
    let hash = source_set_hash(entries.values().cloned())?;
    Ok(ProjectSourceIndex {
        root: paths.root,
        access,
        paths: entries,
        hash,
    })
}

/// 이미 검증한 라이브러리의 원본 파일 집합 hash.
pub fn source_set_hash(
    hashes: impl IntoIterator<Item = (PathBuf, ContentHash)>,
) -> Result<ContentHash, TextSourceError> {
    let mut files: Vec<_> = hashes.into_iter().collect();
    files.sort_unstable_by(|(a, _), (b, _)| a.file_name().cmp(&b.file_name()));
    let mut input = Vec::new();
    for (path, hash) in files {
        let name = path
            .file_name()
            .ok_or_else(|| invalid("컴포넌트 파일 이름이 필요합니다"))?
            .as_encoded_bytes();
        input.extend_from_slice(&(name.len() as u64).to_le_bytes());
        input.extend_from_slice(name);
        input.extend_from_slice(hash.digest());
    }
    Ok(ContentHash::compute(&input))
}

struct ProjectSourcePaths {
    root: PathBuf,
    access: ExternalAccess,
    files: Vec<PathBuf>,
}

impl ProjectSourcePaths {
    /// 파일 하나를 남은 예산 안에서 읽습니다. 예산(`limit`에서 시작)에 걸리면 합계 오류입니다.
    fn read(
        &self,
        path: &Path,
        remaining: &mut u64,
        limit: u64,
    ) -> Result<Vec<u8>, TextSourceError> {
        read_project_source(&self.root, self.access, path, remaining).map_err(|error| match error {
            ReadFailure::Io(error) => read_error(path, error, metadata_total(&self.files), limit),
            ReadFailure::Source(error) => error,
        })
    }
}

/// [`read_project_source`]의 실패: 파일 읽기 I/O(크기 상한 포함)와 그 밖의 원본 오류.
enum ReadFailure {
    Io(std::io::Error),
    Source(TextSourceError),
}

fn external_not_trusted() -> TextSourceError {
    invalid("신뢰하지 않은 프로젝트는 프로젝트 밖 컴포넌트 원본의 내용을 읽지 않습니다")
}

fn project_source_paths(
    root: &Path,
    access: ExternalAccess,
) -> Result<Option<ProjectSourcePaths>, TextSourceError> {
    use crate::path_resolver::{PathResolver, ResolveError, TargetKind, TargetLocation};
    let resolver = PathResolver::new(root)?;
    let folder = match resolver.resolve("design/components") {
        Ok(target) if target.kind != TargetKind::Directory => {
            return Err(invalid("컴포넌트 원본 경로가 폴더가 아닙니다"))
        }
        Ok(target)
            if target.location == TargetLocation::External
                && access == ExternalAccess::MetadataOnly =>
        {
            return Err(external_not_trusted())
        }
        Ok(target) => target,
        Err(ResolveError::Io {
            kind: std::io::ErrorKind::NotFound,
            ..
        }) => return Ok(None),
        Err(_) => return Err(invalid("컴포넌트 폴더를 해석할 수 없습니다")),
    };
    Ok(Some(ProjectSourcePaths {
        root: resolver.canonical_root().to_owned(),
        access,
        files: source_paths(&folder.target)?,
    }))
}

fn read_project_source(
    root: &Path,
    access: ExternalAccess,
    path: &Path,
    remaining: &mut u64,
) -> Result<Vec<u8>, ReadFailure> {
    let target = path
        .canonicalize()
        .map_err(|e| ReadFailure::Source(e.into()))?;
    if !target.starts_with(root) && access == ExternalAccess::MetadataOnly {
        return Err(ReadFailure::Source(external_not_trusted()));
    }
    let bytes = source_file::read_resolved(&target, (*remaining).min(MAX_INPUT_BYTES as u64))
        .map_err(ReadFailure::Io)?;
    *remaining -= bytes.len() as u64;
    Ok(bytes)
}

fn assemble_library(
    dir: &Path,
    mut read: impl FnMut(&Path) -> Result<(ComponentSource, ContentHash), TextSourceError>,
) -> Result<(ComponentLibrary, ComponentFiles), TextSourceError> {
    let paths = source_paths(dir)?;
    let total = metadata_total(&paths);
    let mut read_bytes = 0u64;
    assemble(paths.into_iter().map(|path| {
        let (source, hash) = read(&path)?;
        // 프로젝트 읽기와 같은 합계 상한(컴포넌트 몫 64 MiB)입니다. 파일 순서대로 읽다가 넘긴 파일 위치입니다.
        read_bytes += fs::metadata(&path).map_or(0, |meta| meta.len());
        if read_bytes > MAX_PROJECT_SOURCE_BYTES {
            return Err(total_error(&path, total, MAX_PROJECT_SOURCE_BYTES));
        }
        Ok((path, source, hash))
    }))
}

fn source_paths(dir: &Path) -> Result<Vec<PathBuf>, TextSourceError> {
    let mut paths = Vec::new();
    for entry in fs::read_dir(dir)? {
        let entry = entry?;
        // macOS가 exFAT 같은 볼륨에 만드는 AppleDouble 파일은 원본이 아닙니다(ADR-0149 결정 7).
        if entry
            .file_name()
            .as_encoded_bytes()
            .ends_with(EXT.as_bytes())
            && !source_file::is_apple_double(&entry.path())?
        {
            if paths.len() == MAX_COMPONENT_FILES {
                return Err(invalid(format!(
                    "컴포넌트 원본(components/) 파일 수가 컴포넌트 상한 {MAX_COMPONENT_FILES}개를 넘습니다"
                ))
                .at(relative_name(&entry.path()), None, Some("file-too-large")));
            }
            paths.push(entry.path());
        }
    }
    paths.sort();
    Ok(paths)
}

pub(crate) fn library_from_blobs(
    sources: Vec<(PathBuf, Vec<u8>)>,
) -> Result<(ComponentLibrary, ComponentFiles), TextSourceError> {
    assemble(sources.into_iter().map(|(path, bytes)| {
        let (source, hash) = decode_named(&path, &bytes)?;
        Ok((path, source, hash))
    }))
}

fn assemble(
    sources: impl IntoIterator<Item = Result<(PathBuf, ComponentSource, ContentHash), TextSourceError>>,
) -> Result<(ComponentLibrary, ComponentFiles), TextSourceError> {
    let mut lib = ComponentLibrary::new();
    let mut index = BTreeMap::new();
    let mut filenames = BTreeSet::new();
    for item in sources {
        let (path, source, hash) = item?;
        if !filenames.insert(collision_key(&source.filename()?)) {
            return Err(invalid("대소문자 무시 파일명 충돌"));
        }
        source.add_to(&mut lib)?;
        index.insert(source.definition.id, (path, hash));
    }
    Ok((lib, index))
}

#[cfg(test)]
mod tests {
    use super::*;
    use stellar_core_types::color::{Color, ColorSpace};
    use stellar_core_types::value::Transform2D;
    use stellar_document::frame::{Border, Clipping, CornerRadius};

    #[test]
    fn project_read_preserves_budget_and_first_error() {
        let temp = crate::saved_project::tests::TempDir::new();
        let root = temp.path.canonicalize().unwrap();
        let dir = root.join("design/components");
        fs::create_dir_all(&dir).unwrap();
        let id = |n| StableId::new_v7(1, 0, n);
        let mut length = 0;
        let mut files = Vec::new();
        for n in 0..40 {
            let source =
                ComponentSource::new(id(2 * n + 1), format!("Card {n:02}"), id(2 * n + 2)).unwrap();
            let bytes = source.to_yaml().unwrap();
            let path = dir.join(source.filename().unwrap());
            fs::write(&path, &bytes).unwrap();
            length += bytes.len() as u64;
            files.push(path);
        }
        let (_, index, remaining) =
            project_library(&root, length, ExternalAccess::Allowed).unwrap();
        assert_eq!((index.len(), remaining), (40, 0));
        // 합계 상한은 다중 파일 reader와 같은 `file-too-large` Invalid이고 처음 넘긴 파일 위치입니다(ADR-0148 개정).
        let error = project_library(&root, length - 1, ExternalAccess::Allowed).unwrap_err();
        let located = error.location().expect("위치");
        assert_eq!(located.code, Some("file-too-large"));
        assert!(
            matches!(located.cause, TextSourceError::Invalid(_)),
            "{error}"
        );
        assert_eq!(
            located.path,
            format!(
                "components/{}",
                files.last().unwrap().file_name().unwrap().to_str().unwrap()
            )
        );
        assert!(
            error.to_string().contains(&format!("크기 {length} bytes")),
            "{error}"
        );

        // 파일 간 ID 충돌이 뒤쪽 파일의 구문 오류·읽기 상한보다 먼저 보고되어야 합니다.
        let duplicate = ComponentSource::new(id(5), "Card 02".into(), id(2)).unwrap();
        fs::write(&files[2], duplicate.to_yaml().unwrap()).unwrap();
        let collision = read_library(&dir).unwrap_err().to_string();
        fs::write(&files[3], b"invalid").unwrap();
        fs::write(&files[4], vec![0; MAX_INPUT_BYTES + 1]).unwrap();
        assert_eq!(
            project_library(&root, MAX_PROJECT_SOURCE_BYTES, ExternalAccess::Allowed)
                .unwrap_err()
                .to_string(),
            collision
        );
    }

    /// 컴포넌트 원본 직접 쓰기(create·add_frame)도 원본 저장과 같은 읽기 한도를 쓰기 전에 검사합니다(ADR-0148 개정).
    /// 한도를 넘게 쓰면 다시 열 수 없는 프로젝트가 되므로 거부하고 파일을 만들거나 바꾸지 않습니다.
    #[test]
    fn direct_component_writes_respect_the_project_read_limits() {
        use super::source_v4::project::MAX_PROJECT_BYTES;
        let temp = crate::saved_project::tests::TempDir::new();
        let root = temp.path.canonicalize().unwrap();
        fs::write(
            root.join(crate::root::MANIFEST_FILE),
            "format: stellar-project\n",
        )
        .unwrap();
        let dir = root.join("design/components");
        fs::create_dir_all(&dir).unwrap();
        let id = |n| StableId::new_v7(1, 0, n);
        let (card, card_hash) = create(
            &dir,
            &ComponentSource::new(id(1), "Card".into(), id(2)).unwrap(),
        )
        .unwrap();
        let card_len = fs::metadata(&card).unwrap().len();
        // 디스크의 다른 원본(기본값 세트 폴더, sparse 파일)으로 전체 512 MiB에 100 bytes 못 미치게 채웁니다.
        let filler = root.join("design/style-defaults");
        fs::create_dir_all(&filler).unwrap();
        let mut left = MAX_PROJECT_BYTES - card_len - 100;
        let mut index = 0;
        while left > 0 {
            let len = left.min(MAX_INPUT_BYTES as u64);
            fs::File::create(filler.join(format!("f{index}.stellar.yaml")))
                .unwrap()
                .set_len(len)
                .unwrap();
            left -= len;
            index += 1;
        }
        let error = create(
            &dir,
            &ComponentSource::new(id(3), "Badge".into(), id(4)).unwrap(),
        )
        .unwrap_err();
        assert_eq!(
            error.location().and_then(|l| l.code),
            Some("file-too-large")
        );
        assert!(error.to_string().contains("전체 상한"), "{error}");
        assert_eq!(
            read_library(&dir).unwrap().1.len(),
            1,
            "새 파일을 만들지 않음"
        );
        let before = fs::read(&card).unwrap();
        let grown = add_frame(
            &card,
            card_hash,
            id(2),
            id(5),
            "a frame with a name long enough to cross the limit".into(),
            Size2::new(10.0, 10.0).unwrap(),
        )
        .unwrap_err();
        assert_eq!(
            grown.location().and_then(|l| l.code),
            Some("file-too-large")
        );
        assert_eq!(fs::read(&card).unwrap(), before, "원본을 바꾸지 않음");
        // 줄이는 편집(같은 크기 이하)은 그대로 됩니다.
        fs::remove_file(filler.join("f0.stellar.yaml")).unwrap();
        add_frame(
            &card,
            card_hash,
            id(2),
            id(5),
            "Inner".into(),
            Size2::new(10.0, 10.0).unwrap(),
        )
        .unwrap();

        // 프로젝트 밖 폴더는 컴포넌트 몫(64 MiB)만 셉니다.
        let outside = root.join("loose");
        fs::create_dir_all(&outside).unwrap();
        let mut left = MAX_PROJECT_SOURCE_BYTES - 100;
        let mut index = 0;
        while left > 0 {
            let len = left.min(MAX_INPUT_BYTES as u64);
            fs::File::create(outside.join(format!("c{index}-000000000000.stellar.yaml")))
                .unwrap()
                .set_len(len)
                .unwrap();
            left -= len;
            index += 1;
        }
        let error = check_write_limit(&outside, "New-000000000000.stellar.yaml", 200).unwrap_err();
        assert!(error.to_string().contains("컴포넌트 상한"), "{error}");
        check_write_limit(&outside, "New-000000000000.stellar.yaml", 100).unwrap();
    }

    /// 컴포넌트 원본만 읽는 경로(component-source check, query components)의 해석 오류도 다중 파일 reader와 같이
    /// `components/<파일>`과 줄·열을 붙이고, 1 MiB를 넘는 파일은 같은 `file-too-large` Invalid입니다(ADR-0149·0148 개정).
    #[test]
    fn component_only_reads_locate_errors_like_the_project_reader() {
        let temp = crate::saved_project::tests::TempDir::new();
        let dir = temp.path.canonicalize().unwrap().join("components");
        fs::create_dir_all(&dir).unwrap();
        let id = |n| StableId::new_v7(1, 0, n);
        let (button, _) = create(
            &dir,
            &ComponentSource::new(id(1), "Button".into(), id(2)).unwrap(),
        )
        .unwrap();
        let (card, _) = create(
            &dir,
            &ComponentSource::new(id(3), "Card".into(), id(4)).unwrap(),
        )
        .unwrap();
        let text = fs::read_to_string(&card).unwrap();
        let name = card.file_name().unwrap().to_str().unwrap().to_owned();
        // 모르는 키: 그 키의 줄·열.
        let broken = text.replacen("  name: Card\n", "  name: Card\n  colour: red\n", 1);
        assert_ne!(broken, text);
        fs::write(&card, &broken).unwrap();
        let line = broken.lines().position(|l| l.contains("colour")).unwrap() + 1;
        let error = read_library(&dir).unwrap_err();
        let located = error.location().expect("위치");
        assert_eq!(located.path, format!("components/{name}"));
        assert_eq!(
            (located.line, located.column),
            (Some(line), Some(3)),
            "{error}"
        );
        // 문법 오류(중복 키): 줄·열과 yaml-syntax code.
        fs::write(
            &card,
            text.replacen("  name: Card\n", "  name: Card\n  name: Card\n", 1),
        )
        .unwrap();
        let error = read_library(&dir).unwrap_err();
        let located = error.location().expect("위치");
        assert_eq!(located.path, format!("components/{name}"));
        assert_eq!(located.code, Some("yaml-syntax"));
        assert!(located.line.is_some(), "{error}");
        // 1 MiB를 넘는 파일.
        fs::File::create(&button)
            .unwrap()
            .set_len(MAX_INPUT_BYTES as u64 + 10)
            .unwrap();
        fs::write(&card, &text).unwrap();
        let error = read_library(&dir).unwrap_err();
        let located = error.location().expect("위치");
        assert_eq!(located.code, Some("file-too-large"));
        assert!(matches!(located.cause, TextSourceError::Invalid(_)));
        assert!(
            error
                .to_string()
                .contains(&format!("{}", MAX_INPUT_BYTES + 10)),
            "{error}"
        );
    }

    #[test]
    fn locked_root_rejects_fill_even_if_unchanged() {
        let temp = crate::saved_project::tests::TempDir::new();
        let root = temp.path.canonicalize().unwrap();
        let dir = root.join("design/components");
        std::fs::create_dir_all(&dir).unwrap();
        let id = |n| StableId::new_v7(1, 0, n);
        let mut component = ComponentSource::new(id(1), "Card".into(), id(2)).unwrap();
        component.root.locked = true;
        let (file, hash) = create(&dir, &component).unwrap();
        let original = std::fs::read(&file).unwrap();
        let NodePayload::Frame(frame) = &component.root.payload else {
            unreachable!()
        };
        let result = edit_root(&file, hash, ComponentRootEdit::Background(frame.background));
        assert!(matches!(result, Err(TextSourceError::Invalid(_))));
        assert_eq!(std::fs::read(file).unwrap(), original);
    }

    #[test]
    fn locked_parent_or_ancestor_rejects_add_frame() {
        let temp = crate::saved_project::tests::TempDir::new();
        let root = temp.path.canonicalize().unwrap();
        let dir = root.join("design/components");
        std::fs::create_dir_all(&dir).unwrap();
        let id = |n| StableId::new_v7(1, 0, n);
        let mut component = ComponentSource::new(id(1), "Card".into(), id(2)).unwrap();
        component.root.locked = true;
        component.children.insert(
            id(3),
            NodeRecord {
                id: id(3),
                parent: Some(id(2)),
                order_key: OrderKey::between(None, None),
                visible: true,
                locked: false,
                display_name: "Inner".into(),
                payload: NodePayload::Frame(FramePayload::default()),
            },
        );
        let (file, hash) = create(&dir, &component).unwrap();
        let original = std::fs::read(&file).unwrap();
        let size = Size2::new(10., 10.).unwrap();
        for parent in [id(2), id(3)] {
            let result = add_frame(&file, hash, parent, id(9), "New".into(), size);
            assert!(
                matches!(result, Err(TextSourceError::Invalid(_))),
                "{result:?}"
            );
        }
        assert_eq!(std::fs::read(file).unwrap(), original);
    }

    #[test]
    fn frame_and_component_library_bytes_survive_a_source_round_trip() {
        let mut source = ComponentSource::new(
            StableId::new_v7(10, 0, 1),
            "버튼".into(),
            StableId::new_v7(10, 0, 2),
        )
        .unwrap();
        source.root.visible = false;
        source.root.locked = true;
        source.root.display_name = "영역 #1".into();
        let NodePayload::Frame(frame) = &mut source.root.payload else {
            unreachable!()
        };
        frame.size = Size2::new(92.25, 17.75).unwrap();
        frame.transform = Transform2D::new(0.0, 1.0, -1.0, 0.0, 2.5, -3.25).unwrap();
        frame.corner_radius = CornerRadius::new(1.0, 2.25, 3.5, 4.75).unwrap();
        frame.clipping = Clipping::Disabled;
        let color = Color::new(ColorSpace::DisplayP3, 0.7, 0.2, 0.3, 0.5).unwrap();
        frame.background = Some(color);
        frame.border = Some(Border::new(color, 1.25).unwrap());
        // root의 색·geometry와 같은 payload를 가진 손자. StableId 정렬에서 부모보다 앞에 둡니다.
        let id = |n| StableId::new_v7(10, 0, n);
        for (child, parent, order, name) in [
            (id(9), source.root.id, 0x40, "그룹"),
            (id(7), source.root.id, 0x80, "다음 형제"),
            (id(3), id(9), 0x80, "손자 #1"),
        ] {
            source.children.insert(
                child,
                NodeRecord {
                    id: child,
                    parent: Some(parent),
                    order_key: OrderKey::from_bytes(vec![order]).unwrap(),
                    display_name: name.into(),
                    ..source.root.clone()
                },
            );
        }
        let text = source.to_yaml().unwrap();
        let reopened = ComponentSource::decode(&text).unwrap();
        let disconnected = text.replace(
            &format!("parent: \"{}\"", id(9)),
            &format!("parent: \"{}\"", id(3)),
        );
        assert_ne!(disconnected, text);
        assert!(ComponentSource::decode(&disconnected)
            .unwrap()
            .definition_tree()
            .is_err());
        let mut duplicate_order = ComponentSource::decode(&text).unwrap();
        duplicate_order.children.get_mut(&id(7)).unwrap().order_key =
            OrderKey::from_bytes(vec![0x40]).unwrap();
        assert!(duplicate_order.definition_tree().is_err());
        assert_eq!(reopened.to_yaml().unwrap(), text);
        let mut before = ComponentLibrary::new();
        let mut after = ComponentLibrary::new();
        source.add_to(&mut before).unwrap();
        reopened.add_to(&mut after).unwrap();
        assert_eq!(before.encode(), after.encode());

        // 같은 정의를 참조하는 두 실제 scene 인스턴스가 고유한 가상 주소로 같은 tree를 사용합니다.
        use stellar_document::component::{
            expansion::{ExpandedNodeId, InstanceExpansion, SceneIndex, ScenePayloads},
            instance::ComponentInstancePayload,
        };
        use stellar_document::node_columns::{NodeColumns, NodeFields};
        use stellar_document::node_kind::NodeKind;
        let mut columns = NodeColumns::new();
        let mut payloads = ScenePayloads::new();
        for instance in [id(20), id(21)] {
            columns.insert(NodeFields {
                stable_id: instance,
                kind: NodeKind::ComponentInstance,
                parent: None,
                order_key: OrderKey::between(None, None),
                visible: true,
                locked: false,
                display_name: "Instance".into(),
            });
            payloads.insert(
                instance,
                ComponentInstancePayload::new(source.definition.reference()).encode(),
            );
        }
        let scene = SceneIndex::build(&columns, &payloads);
        for instance in [id(20), id(21)] {
            let expansion = InstanceExpansion::new(&after, &scene, instance).unwrap();
            let at = |node| ExpandedNodeId::virtual_node(vec![instance], node);
            assert_eq!(
                expansion.children(&expansion.root()).unwrap(),
                [at(id(9)), at(id(7))]
            );
            assert_eq!(expansion.children(&at(id(9))).unwrap(), [at(id(3))]);
            let leaf = expansion.node(&at(id(3))).unwrap();
            assert_eq!(leaf.display_name(), "손자 #1");
            assert_eq!(
                leaf.payload(),
                Some(encode_payload(&source.root.payload).as_slice())
            );
        }
    }
}
