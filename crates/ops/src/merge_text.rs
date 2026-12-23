//! 텍스트 원본(View·문서·token·catalog·Context 파일)의 3-way semantic merge (ADR-0113 결정 5).
//!
//! 텍스트 원본 파일 하나는 프로젝트 전체 의미의 일부라서 그 파일만으로는 해석할 수 없습니다(View 목록은 문서 파일에,
//! Text style 표는 catalog에 있음). 그래서 병합 입력은 세 쪽의 **원본 파일 집합 전체**입니다([`TextSides`]).
//!
//! 1. 세 쪽을 같은 codec(`source_v4::project::decode`)으로 읽습니다. 한쪽이라도 읽지 못하면 병합하지 않습니다.
//! 2. 문서(레코드와 Component Context)는 semantic snapshot으로 올려 엔진으로 병합합니다(XIV.10). 투영·무손실 검사·
//!    역투영은 창 reconciliation과 같은 함수(`merge_apply::document`의 `lossless_snapshot`·`project_documents`)입니다.
//!    Context는 key·provision 객체와 requirement·Slot 공개 목록 속성 단위로 병합되고 conflict도 엔진 conflict입니다
//!    (Context 병합 경로 하나, ADR-0123 결정 2).
//! 3. 문서 밖 의미는 단위별 3-way입니다. 이미지 record는 id별로 비교해 한쪽만 바뀌었으면 그쪽을, 둘이 같으면 그 값을
//!    받습니다. token set은 set id별로 보고, 두 쪽이 같은 set을 다르게 바꿨으면 set 이름과 token id별로 다시 3-way합니다
//!    (ADR-0153 결정 3: 같은 set에 두 쪽이 token을 하나씩 더하면 둘 다 받음). 같은 단위를 두 쪽이 다르게 바꿨으면(같은
//!    이미지·token·set 이름, 한쪽이 지운 set을 다른 쪽이 바꿈) 병합하지 않습니다([`TextMergeError`]).
//!    컴포넌트 정의는 파일마다 컴포넌트 원본 병합(XXIV.2.1)이 따로 다루므로 이 병합의 쓰기 결과에 넣지 않습니다
//!    ([`TextMergeBase::encode`]는 `components/`·`interfaces/` 파일을 빼고 돌려줌, interface는
//!    [`crate::git_merge_sources`]). 추가 root 문서(`documents.stellar.yaml`·`documents/`)도 이 병합 밖입니다(첫 문서
//!    codec이 건너뜀). 인코딩 검증에는 한쪽만 바뀐 쪽을, 둘 다 바뀌었으면
//!    ours 정의를 씁니다.
//! 4. 결과 snapshot을 문서 레코드로 되돌려 원본 파일 집합으로 인코딩하고, 다시 읽은 의미가 결과와 같을 때만 받습니다.
//!
//! Git merge driver는 한 경로의 세 bytes만 받습니다([`merge_text_file`], ADR-0153 결정 1·개정 1).
//!
//! - 먼저 줄 단위 3-way 병합([`merge_lines`], `git merge`의 기본 histogram 차이와 같은 절차)을 합니다. 충돌이 없으면
//!   그 결과가 두 쪽 변경을 각자 제자리에 담는지 파일 구조로 확인하고([`keeps_changes_in_place`]: 한쪽이 지운 node 안의
//!   다른 쪽 변경이 이웃 node로 옮겨 붙은 결과 등을 거름), 그 결과를 넣은 작업 트리 원본 집합을 한 번 읽어(decode)
//!   맞으면 받습니다. 의미 병합(세 쪽 해석·병합·인코딩)은 하지 않습니다.
//! - 줄 병합이 충돌이거나 구조 확인·읽기를 통과하지 못하면 의미 병합합니다. driver는 저장소 최상위에서 실행되고 그때
//!   작업 트리는 merge 전 ours이므로, 나머지 원본 파일은 작업 트리 것을 세 쪽 공통 문맥으로 씁니다. 결과가 그 경로 밖의
//!   원본 파일까지 바꿔야 하면 driver로 표현할 수 없어 병합하지 않습니다.
//! - 그 문맥은 다른 쪽 원본 파일을 모릅니다. 다른 쪽이 새 원본 파일(View 등)을 더했거나 지웠으면 그쪽을 문맥과 함께 읽을
//!   수 없습니다. 이때 줄 병합이 충돌 없이 끝났고 구조 확인을 통과했으며, 그 결과가 문맥에 없는 참조 대상만 빼고
//!   읽히면(`decode_lenient`: 없는 하위 파일·View는 건너뛰고 참조 없는 파일은 거부하지 않음) 그 결과를 받습니다. 결과
//!   자체의 오류(같은 속성 binding 중복 같은 문서 검증 실패, schema 표기 섞임)가 있으면 받지 않습니다(ADR-0153 개정 3).
//!   줄 병합은 Git과 같은 차이 절차라 받은 bytes는 대부분 Git이 driver 없이 쓰는 bytes와 같습니다. 같지 않을 수 있는
//!   경우(Myers가 도는 영역에서 Git과 다른 짝을 고름, `line_merge` 모듈 문서)에도 구조 확인과 읽기를 통과한 결과만 받습니다
//!   (ADR-0164 결정 10). 구조 확인을 통과하지 못하면 Git은 한쪽 변경이 다른 항목에 붙은 결과를 쓸 수 있지만 driver는
//!   병합하지 않습니다. 이처럼 받을 결과가 없으면 병합하지 않고(Git이 conflict로 남김) conflict 세션이 세 쪽 commit의
//!   원본 전체로 다시 병합합니다.
//! - 한쪽이 Frame을 64 KiB·묶음 경계 너머로 옮기고 다른 쪽이 그 node를 지운 경우는 이 파일만 보면 깨끗한 줄 병합입니다
//!   ([`may_move_across_files`]). 이때는 줄 병합 결과를 빠른 길에서도 물러섬에서도 받지 않아 conflict 세션으로 넘깁니다
//!   (일반 Git은 driver 없이 이 경우 삭제를 잃습니다, ADR-0153 개정 3).
//!
//! 이 모듈은 파일을 쓰지 않습니다.

use std::collections::BTreeMap;
use std::fmt;
use std::path::Path;

use stellar_project::document_io::session::{SourceLibrary, STYLE_DEFAULTS_PREFIX};
use stellar_project::document_io::source_v4::documents::is_documents_path;
use stellar_project::document_io::source_v4::interface;
use stellar_project::document_io::source_v4::project::{
    decode, decode_lenient, encode, TextProject,
};
use stellar_project::document_io::source_v4::token::{
    self, ComputedTokenSource, TokenSetSource, TokenSource,
};
use stellar_semantic_diff::snapshot::SemanticSnapshot;
use stellar_semantic_merge::apply::{reconcile, Reconciliation};
use stellar_semantic_merge::line_merge::{merge_lines, LineMerge};
use stellar_semantic_merge::model::MergeInput;

use crate::candidate::file_merge::FileMergeOutcome;
use crate::compare::ConflictEntry;
use crate::core_types::ids::StableId;
use crate::diff::DocumentSource;
use crate::merge_apply::document::{lossless_snapshot, project_documents, DocumentMergeError};
use crate::merge_lines_check::{keeps_changes_in_place, may_move_across_files};

/// 텍스트 원본 폴더(프로젝트 기준).
pub const DESIGN_PREFIX: &str = "design/";
const EXT: &str = ".stellar.yaml";

/// merge driver 등록이 `.gitattributes`에 쓰는 텍스트 원본 경로 pattern([`is_text_source_path`]와 같은 집합).
pub const ATTRIBUTE_PATTERNS: [&str; 5] = [
    "design/document.stellar.yaml",
    "design/pages/**/*.stellar.yaml",
    "design/assets/catalog.stellar.yaml",
    "design/context.stellar.yaml",
    "design/tokens/*.stellar.yaml",
];

/// `design/` 기준 경로 → 원본 텍스트.
pub type Files = BTreeMap<String, String>;

/// `design/` 기준 경로가 컴포넌트 원본 병합이 맡는 파일(정의 `components/`, interface `interfaces/`)인지. 이 병합의
/// 쓰기 결과에 넣지 않습니다(ADR-0145 결정 4).
pub fn is_component_file(relative: &str) -> bool {
    relative.starts_with("components/") || interface::is_interface_path(relative)
}

/// 프로젝트 기준 `path`가 이 병합이 다루는 텍스트 원본 파일인지(문서·View·Frame 하위 파일·catalog·Context·token).
/// 컴포넌트 원본(`design/components/`)과 기본값 세트(`design/style-defaults/`)는 아닙니다.
pub fn is_text_source_path(path: &Path) -> bool {
    design_relative(path).is_some_and(|relative| {
        !relative.starts_with("components/")
            && !relative.starts_with(STYLE_DEFAULTS_PREFIX)
            && (relative == "document.stellar.yaml"
                || relative == "assets/catalog.stellar.yaml"
                || relative == "context.stellar.yaml"
                || relative.starts_with("pages/")
                || (relative.starts_with("tokens/") && relative.matches('/').count() == 1))
    })
}

/// 프로젝트 기준 `path`의 `design/` 기준 경로(`.stellar.yaml` 파일만).
pub fn design_relative(path: &Path) -> Option<String> {
    let text = path.to_str()?.replace('\\', "/");
    let relative = text.strip_prefix(DESIGN_PREFIX)?;
    (relative.ends_with(EXT)
        && !relative
            .split('/')
            .any(|part| part.is_empty() || part == ".."))
    .then(|| relative.to_owned())
}

/// 세 쪽 원본 파일 집합.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct TextSides {
    /// base.
    pub base: Files,
    /// ours.
    pub ours: Files,
    /// theirs.
    pub theirs: Files,
}

/// 병합하지 못한 이유.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TextMergeError {
    /// 한쪽 원본을 읽을 수 없습니다.
    Decode {
        /// `base`·`ours`·`theirs`.
        side: &'static str,
        /// 원인.
        reason: String,
    },
    /// 세 쪽 root 문서가 다릅니다.
    DocumentMismatch,
    /// 한쪽 문서를 snapshot으로 무손실 왕복할 수 없습니다.
    Lossy {
        /// `base`·`ours`·`theirs`·`result`.
        side: &'static str,
    },
    /// 문서 밖 의미를 두 쪽이 다르게 바꿨습니다.
    Library {
        /// 단위 이름(`image`·`token-set`·`token`).
        unit: &'static str,
    },
    /// 결과를 원본으로 쓸 수 없습니다.
    Encode(String),
    /// 병합 엔진 실패.
    Merge(String),
    /// driver: 결과가 이 경로 밖의 원본 파일도 바꿔야 합니다.
    OtherFiles(Vec<String>),
}

impl fmt::Display for TextMergeError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            TextMergeError::Decode { side, reason } => {
                write!(f, "{side} 텍스트 원본을 읽을 수 없습니다: {reason}")
            }
            TextMergeError::DocumentMismatch => f.write_str("세 쪽의 root 문서가 다릅니다"),
            TextMergeError::Lossy { side } => write!(
                f,
                "{side} 문서를 semantic snapshot으로 무손실 왕복할 수 없어 병합하지 않습니다"
            ),
            TextMergeError::Library { unit } => {
                write!(f, "문서 밖 의미({unit})를 두 쪽이 다르게 바꿨습니다")
            }
            TextMergeError::Encode(e) => {
                write!(f, "병합 결과를 텍스트 원본으로 쓸 수 없습니다: {e}")
            }
            TextMergeError::Merge(e) => write!(f, "semantic merge 실패: {e}"),
            TextMergeError::OtherFiles(paths) => write!(
                f,
                "병합 결과가 이 파일 밖의 원본도 바꿔야 해 driver로 쓸 수 없습니다: {}",
                paths.join(", ")
            ),
        }
    }
}

impl std::error::Error for TextMergeError {}

/// 3-way 값 하나: 한쪽만 바뀌었으면 그쪽, 같으면 그 값, 둘 다 다르게 바뀌었으면 `None`.
fn three_way<T: PartialEq + Clone>(base: &T, ours: &T, theirs: &T) -> Option<T> {
    if ours == theirs || theirs == base {
        Some(ours.clone())
    } else if ours == base {
        Some(theirs.clone())
    } else {
        None
    }
}

/// id별 3-way(없음도 값).
fn three_way_map<K: Ord + Clone, V: PartialEq + Clone>(
    base: &BTreeMap<K, V>,
    ours: &BTreeMap<K, V>,
    theirs: &BTreeMap<K, V>,
    unit: &'static str,
) -> Result<BTreeMap<K, V>, TextMergeError> {
    let mut keys: Vec<&K> = base
        .keys()
        .chain(ours.keys())
        .chain(theirs.keys())
        .collect();
    keys.sort();
    keys.dedup();
    let mut out = BTreeMap::new();
    for key in keys {
        match three_way(&base.get(key), &ours.get(key), &theirs.get(key)) {
            Some(Some(value)) => {
                out.insert(key.clone(), value.clone());
            }
            Some(None) => {}
            None => return Err(TextMergeError::Library { unit }),
        }
    }
    Ok(out)
}

/// token 하나(리터럴·계산). token id별 3-way의 값입니다.
#[derive(Debug, Clone, PartialEq)]
enum TokenEntry {
    Literal(TokenSource),
    Computed(ComputedTokenSource),
}

fn token_entries(set: Option<&TokenSetSource>) -> BTreeMap<StableId, TokenEntry> {
    let Some(set) = set else {
        return BTreeMap::new();
    };
    set.tokens
        .iter()
        .map(|token| (token.id, TokenEntry::Literal(token.clone())))
        .chain(
            set.computed
                .iter()
                .map(|token| (token.id, TokenEntry::Computed(token.clone()))),
        )
        .collect()
}

/// 두 쪽이 다르게 바꾼 token set 하나: set 이름과 token id별 3-way(ADR-0153 결정 3). 결과 set은 원본 encoder 검증
/// (id 순서, set 안 이름 유일)을 통과해야 합니다. 두 쪽이 서로 다른 token에 같은 이름을 붙이면 여기서 거부합니다.
fn merge_token_set(
    base: Option<&TokenSetSource>,
    ours: &TokenSetSource,
    theirs: &TokenSetSource,
) -> Result<TokenSetSource, TextMergeError> {
    let name = match base {
        Some(base) => three_way(&base.name, &ours.name, &theirs.name),
        None => (ours.name == theirs.name).then(|| ours.name.clone()),
    }
    .ok_or(TextMergeError::Library { unit: "token-set" })?;
    let entries = three_way_map(
        &token_entries(base),
        &token_entries(Some(ours)),
        &token_entries(Some(theirs)),
        "token",
    )?;
    let mut set = TokenSetSource {
        id: ours.id,
        name,
        tokens: Vec::new(),
        computed: Vec::new(),
    };
    // BTreeMap 순서가 id 오름차순이라 두 목록도 id 오름차순입니다.
    for entry in entries.into_values() {
        match entry {
            TokenEntry::Literal(token) => set.tokens.push(token),
            TokenEntry::Computed(token) => set.computed.push(token),
        }
    }
    token::encode(&set).map_err(|_| TextMergeError::Library { unit: "token" })?;
    Ok(set)
}

/// token set 목록의 3-way: set id별로 한쪽만 바뀌었으면 그쪽, 같으면 그 값, 두 쪽이 모두 set을 두고 다르게 바꿨으면
/// [`merge_token_set`]입니다. 한쪽이 지운 set을 다른 쪽이 바꿨으면 병합하지 않습니다. 결과는 set id 순서입니다.
fn merge_token_sets(
    base: &[TokenSetSource],
    ours: &[TokenSetSource],
    theirs: &[TokenSetSource],
) -> Result<Vec<TokenSetSource>, TextMergeError> {
    let by_id = |sets: &[TokenSetSource]| -> BTreeMap<StableId, TokenSetSource> {
        sets.iter().map(|set| (set.id, set.clone())).collect()
    };
    let (base, ours, theirs) = (by_id(base), by_id(ours), by_id(theirs));
    let mut ids: Vec<&StableId> = base
        .keys()
        .chain(ours.keys())
        .chain(theirs.keys())
        .collect();
    ids.sort();
    ids.dedup();
    let mut out = Vec::new();
    for id in ids {
        let (b, o, t) = (base.get(id), ours.get(id), theirs.get(id));
        match three_way(&b, &o, &t) {
            Some(Some(set)) => out.push(set.clone()),
            Some(None) => {}
            None => match (o, t) {
                (Some(o), Some(t)) => out.push(merge_token_set(b, o, t)?),
                _ => return Err(TextMergeError::Library { unit: "token-set" }),
            },
        }
    }
    Ok(out)
}

/// 한쪽 해석 결과.
struct Side {
    document: DocumentSource,
    library: SourceLibrary,
}

fn side(files: &Files, name: &'static str) -> Result<Side, TextMergeError> {
    let project = decode(files).map_err(|e| TextMergeError::Decode {
        side: name,
        reason: e.to_string(),
    })?;
    let (model, library) = SourceLibrary::split(project);
    let document = DocumentSource::of_model(&model).map_err(|e| TextMergeError::Decode {
        side: name,
        reason: e.0,
    })?;
    Ok(Side { document, library })
}

fn merge_error(error: DocumentMergeError) -> TextMergeError {
    match error {
        DocumentMergeError::Lossy { side } => TextMergeError::Lossy { side },
        other => TextMergeError::Merge(other.to_string()),
    }
}

/// 결과를 원본으로 쓰는 데 필요한 문서 밖 의미(병합한 값).
#[derive(Debug, Clone)]
pub struct TextMergeBase {
    document: StableId,
    library: SourceLibrary,
    ours: Files,
}

impl TextMergeBase {
    /// root 문서.
    pub fn document(&self) -> StableId {
        self.document
    }

    /// ours 원본 파일 집합.
    pub fn ours(&self) -> &Files {
        &self.ours
    }

    /// 결과 snapshot을 원본 파일 집합으로 인코딩합니다. `components/` 파일은 뺍니다(모듈 문서 3번). 다시 읽은 의미가
    /// 결과와 다르면 거부합니다.
    pub fn encode(&self, merged: &SemanticSnapshot) -> Result<Files, TextMergeError> {
        let mut documents = project_documents(merged).map_err(merge_error)?;
        let source = match (documents.pop(), documents.is_empty()) {
            (Some(source), true) if source.records.definition.id == self.document => source,
            _ => return Err(TextMergeError::DocumentMismatch),
        };
        let model = source
            .into_model()
            .map_err(|e| TextMergeError::Encode(e.0))?;
        let project: TextProject = self.library.join(model);
        let key = project
            .semantic_key()
            .map_err(|e| TextMergeError::Encode(e.to_string()))?;
        let encoded = encode(&project).map_err(|e| TextMergeError::Encode(e.to_string()))?;
        let back = decode(&encoded.files)
            .and_then(|project| project.semantic_key())
            .map_err(|e| TextMergeError::Encode(e.to_string()))?;
        if back != key {
            return Err(TextMergeError::Lossy { side: "result" });
        }
        let mut files = encoded.files;
        files.retain(|path, _| !is_component_file(path));
        Ok(files)
    }
}

/// 세 쪽 원본을 읽어 문서 병합 입력과 문서 밖 의미 병합 결과를 만듭니다(모듈 문서 1~3번).
pub fn prepare_text_merge(
    sides: &TextSides,
) -> Result<(MergeInput, TextMergeBase), TextMergeError> {
    let base = side(&sides.base, "base")?;
    let ours = side(&sides.ours, "ours")?;
    let theirs = side(&sides.theirs, "theirs")?;
    let document = base.document.records.definition.id;
    if ours.document.records.definition.id != document
        || theirs.document.records.definition.id != document
    {
        return Err(TextMergeError::DocumentMismatch);
    }
    let images = three_way_map(
        &base.library.images,
        &ours.library.images,
        &theirs.library.images,
        "image",
    )?;
    let token_sets = merge_token_sets(
        &base.library.token_sets,
        &ours.library.token_sets,
        &theirs.library.token_sets,
    )?;
    let components = if ours.library.components.encode() == base.library.components.encode() {
        theirs.library.components.clone()
    } else {
        ours.library.components.clone()
    };
    let input = MergeInput {
        base: lossless_snapshot(&base.document, "base").map_err(merge_error)?,
        ours: lossless_snapshot(&ours.document, "ours").map_err(merge_error)?,
        theirs: lossless_snapshot(&theirs.document, "theirs").map_err(merge_error)?,
    };
    Ok((
        input,
        TextMergeBase {
            document,
            library: SourceLibrary {
                components,
                token_sets,
                images,
            },
            ours: sides.ours.clone(),
        },
    ))
}

/// 세 쪽 원본을 병합합니다. conflict가 없으면 결과 원본 파일 집합(`components/` 제외), 있으면 conflict 목록입니다.
pub fn merge_text(sides: &TextSides) -> Result<TextMerge, TextMergeError> {
    let (input, base) = prepare_text_merge(sides)?;
    let decision = reconcile(input).map_err(|e| TextMergeError::Merge(e.to_string()))?;
    match &decision {
        Reconciliation::Conflicted(candidate) => Ok(TextMerge::Conflicts(
            candidate
                .conflicts()
                .iter()
                .map(ConflictEntry::from)
                .collect(),
        )),
        Reconciliation::Blocked { blocked, .. } => Err(TextMergeError::Merge(format!(
            "병합 결과가 새 snapshot 위반 {}건을 만듭니다",
            blocked.violations.len()
        ))),
        _ => {
            let snapshot = decision.result().expect("쓸 수 있는 결과");
            Ok(TextMerge::Merged(base.encode(snapshot)?))
        }
    }
}

/// [`merge_text`] 결과.
#[derive(Debug, Clone, PartialEq)]
pub enum TextMerge {
    /// 결과 원본 파일 집합(`components/` 제외).
    Merged(Files),
    /// 자동 병합하지 못한 conflict(엔진 순서).
    Conflicts(Vec<ConflictEntry>),
}

/// 프로젝트 `root`의 작업 트리 텍스트 원본 파일 집합(기본값 세트 제외, driver 문맥).
pub fn read_context(root: &Path) -> Result<Files, String> {
    stellar_project::document_io::session::read_source_dir(
        &root.join(DESIGN_PREFIX.trim_end_matches('/')),
    )
    .map_err(|e| e.to_string())
}

fn with_side(context: &Files, relative: &str, bytes: &[u8]) -> Result<Files, TextMergeError> {
    let mut files = context.clone();
    files.remove(relative);
    if !bytes.is_empty() {
        let text = String::from_utf8(bytes.to_vec()).map_err(|_| TextMergeError::Decode {
            side: "input",
            reason: "UTF-8이 아닌 텍스트 원본".into(),
        })?;
        files.insert(relative.to_owned(), text);
    }
    Ok(files)
}

/// 바이트 결과: 빈 bytes는 파일 없음입니다.
fn file_outcome(bytes: &[u8]) -> FileMergeOutcome {
    if bytes.is_empty() {
        FileMergeOutcome::Deleted
    } else {
        FileMergeOutcome::Merged(bytes.to_vec())
    }
}

/// 줄 병합 결과를 넣은 원본 집합을 읽을 수 있는지(driver 빠른 길의 검증, 모듈 문서).
pub(crate) fn reads_with(context: &Files, relative: &str, bytes: &[u8]) -> bool {
    with_side(context, relative, bytes).is_ok_and(|files| decode(&files).is_ok())
}

/// `context`에서 library 파일(컴포넌트 정의·interface·token set)만 고른 집합. [`library_reads_with`]의 입력입니다.
pub(crate) fn library_files(context: &Files) -> Files {
    context
        .iter()
        .filter(|(path, _)| {
            path.starts_with("components/")
                || path.starts_with("tokens/")
                || interface::is_interface_path(path)
        })
        .map(|(path, text)| (path.clone(), text.clone()))
        .collect()
}

/// library 파일 집합(`library`, [`library_files`])에서 `relative` 파일을 `bytes`로 바꾼 library가 원본 reader 규칙으로
/// 읽히는지. 나머지 원본이 interface 파일 없이 읽힐 때 이것이 [`reads_with`]와 같은 판정입니다
/// ([`decode_library_files`](stellar_project::document_io::source_v4::project::decode_library_files)).
pub(crate) fn library_reads_with(library: &Files, relative: &str, bytes: &[u8]) -> bool {
    with_side(library, relative, bytes).is_ok_and(|files| {
        stellar_project::document_io::source_v4::project::decode_library_files(&files).is_ok()
    })
}

/// 줄 병합 결과를 넣은 원본 집합이 문맥에 없는 참조 대상만 빼고 읽히는지(driver 물러섬의 검증, 모듈 문서).
pub(crate) fn reads_leniently_with(context: &Files, relative: &str, bytes: &[u8]) -> bool {
    with_side(context, relative, bytes).is_ok_and(|files| decode_lenient(&files).is_ok())
}

/// 충돌 없고 두 쪽 변경을 각자 제자리에 담은 줄 병합 결과(모듈 문서). 아니면 `None`입니다.
pub fn checked_line_merge(base: &[u8], ours: &[u8], theirs: &[u8]) -> Option<Vec<u8>> {
    match merge_lines(base, ours, theirs) {
        LineMerge::Clean(merged) if keeps_changes_in_place(base, ours, theirs, &merged) => {
            Some(merged)
        }
        _ => None,
    }
}

/// Git merge driver 한 경로(`relative`, `design/` 기준)의 세 bytes를 병합합니다(모듈 문서). `context`는 작업 트리의
/// 나머지 원본 파일입니다(그 경로가 들어 있으면 무시함). 빈 bytes는 그쪽에 파일이 없음입니다.
///
/// 줄 병합이 충돌 없이 끝나고 구조 확인([`checked_line_merge`])과 문맥과 함께 읽기를 통과하면 그 결과입니다. 아니면
/// 의미 병합 결과이고, 의미 병합이 한쪽을 문맥과 함께 읽지 못했거나(`Decode`) 결과가 이 경로 밖 원본도 바꿔야 하면
/// (`OtherFiles`) 구조 확인을 통과하고 문맥에 없는 참조 대상만 빼고 읽히는 줄 병합 결과로 물러섭니다(대부분 일반 Git과
/// 같은 bytes, 모듈 문서). 한쪽의 파일 경계 이동과 다른 쪽 삭제가 겹쳤을 수 있으면([`may_move_across_files`]) 줄 병합 결과를 받지
/// 않습니다.
pub fn merge_text_file(
    context: &Files,
    relative: &str,
    base: &[u8],
    ours: &[u8],
    theirs: &[u8],
) -> Result<FileMergeOutcome, TextMergeError> {
    let lines = checked_line_merge(base, ours, theirs)
        .filter(|_| !may_move_across_files(base, ours, theirs));
    if let Some(merged) = &lines {
        if reads_with(context, relative, merged) {
            return Ok(file_outcome(merged));
        }
    }
    match merge_text_file_semantic(context, relative, base, ours, theirs) {
        Err(error @ (TextMergeError::Decode { .. } | TextMergeError::OtherFiles(_))) => match lines
        {
            Some(merged) if reads_leniently_with(context, relative, &merged) => {
                Ok(file_outcome(&merged))
            }
            _ => Err(error),
        },
        other => other,
    }
}

/// driver 한 경로의 의미 병합: 문맥에 세 쪽 bytes를 넣은 원본 집합 셋을 병합합니다.
fn merge_text_file_semantic(
    context: &Files,
    relative: &str,
    base: &[u8],
    ours: &[u8],
    theirs: &[u8],
) -> Result<FileMergeOutcome, TextMergeError> {
    let sides = TextSides {
        base: with_side(context, relative, base)?,
        ours: with_side(context, relative, ours)?,
        theirs: with_side(context, relative, theirs)?,
    };
    let files = match merge_text(&sides)? {
        TextMerge::Conflicts(conflicts) => return Ok(FileMergeOutcome::Conflicts(conflicts)),
        TextMerge::Merged(files) => files,
    };
    let mut others: Vec<String> = files
        .keys()
        .chain(sides.ours.keys())
        .filter(|path| {
            path.as_str() != relative && !is_component_file(path) && !is_documents_path(path)
        })
        .filter(|path| files.get(*path) != sides.ours.get(*path))
        .cloned()
        .collect();
    others.sort();
    others.dedup();
    if !others.is_empty() {
        return Err(TextMergeError::OtherFiles(others));
    }
    Ok(match files.get(relative) {
        Some(text) => FileMergeOutcome::Merged(text.clone().into_bytes()),
        None => FileMergeOutcome::Deleted,
    })
}
