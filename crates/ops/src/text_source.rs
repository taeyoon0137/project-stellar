//! opt-in 단일 View 텍스트 원본 export·읽기 전용 검사 (ADR-0059).
//!
//! 기존 generation을 변경하지 않습니다. export는 재직렬화한 문서의 chunk 집합이 저장된
//! generation 전체와 정확히 같을 때만 새 파일을 만듭니다. 미지원 chunk를 버리지 않습니다.

use std::fmt;
use std::io::ErrorKind;
use std::path::Path;

use stellar_project::document_io::serialize::serialize_document;
use stellar_project::document_io::text_source::{self, TextSourceError};
use stellar_storage::chunk::pointer::ChunkPointer;
use stellar_storage::hash::ContentHash;

use crate::apply::ApplyError;
use crate::core_types::ids::StableId;
use crate::error::{DocumentReadError, OpenError};
use crate::snapshot::open_snapshot;

/// export·검사 결과. 경로와 프로젝트 내용은 포함하지 않습니다.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct TextSourceOutcome {
    /// 실제 원본 문서의 StableId.
    pub document: StableId,
    /// 파일의 실제 텍스트 bytes hash.
    pub source_hash: ContentHash,
    /// 검증한 문서의 node 수.
    pub node_count: usize,
}

/// 텍스트 원본 작업 실패.
#[derive(Debug)]
pub enum TextSourceOperationError {
    /// 입력 프로젝트 열기 실패.
    Open(OpenError),
    /// 저장 문서 읽기 실패.
    Document(DocumentReadError),
    /// 지원 범위 밖의 프로젝트·문서 의미.
    Unsupported(String),
    /// 문서 또는 텍스트 형식 오류.
    Invalid(String),
    /// 작업 중 파일이 바뀌었습니다.
    Changed,
    /// 파일 접근 실패. 경로는 출력 계층이 별도로 다룹니다.
    Io(ErrorKind),
    /// 텍스트 원본 파일 하나를 읽지 못함. `place`는 `design/` 기준 경로(줄·열을 알면 함께)입니다(ADR-0149 결정 5).
    /// 종료 코드 등 분류는 [`TextSourceOperationError::Io`]와 같습니다.
    SourceIo {
        /// `경로[:줄[:열]]`.
        place: String,
        /// 원인 종류.
        kind: ErrorKind,
    },
    /// 기존 command 검증·실행·저장 잠금 오류.
    Apply(ApplyError),
}

impl fmt::Display for TextSourceOperationError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Open(error) => write!(f, "{error}"),
            Self::Document(error) => write!(f, "{error}"),
            Self::Unsupported(message) => write!(f, "지원하지 않는 텍스트 원본 의미: {message}"),
            Self::Invalid(message) => write!(f, "텍스트 원본 검증: {message}"),
            Self::Changed => f.write_str("작업 중 텍스트 원본이 변경되었습니다"),
            Self::Io(kind) => write!(f, "텍스트 원본 I/O: {kind:?}"),
            Self::SourceIo { place, kind } => write!(f, "텍스트 원본 I/O: {place}: {kind:?}"),
            Self::Apply(error) => write!(f, "{error}"),
        }
    }
}

impl std::error::Error for TextSourceOperationError {}

impl From<ApplyError> for TextSourceOperationError {
    fn from(error: ApplyError) -> Self {
        Self::Apply(error)
    }
}

impl From<TextSourceError> for TextSourceOperationError {
    fn from(error: TextSourceError) -> Self {
        match error {
            TextSourceError::Invalid(message) => Self::Invalid(message),
            TextSourceError::Unsupported(message) => Self::Unsupported(message),
            TextSourceError::Changed => Self::Changed,
            TextSourceError::Io(error) => Self::Io(error.kind()),
            // 원본 위치(ADR-0149 결정 5)는 메시지 앞 `경로:줄:열`로 옮깁니다. 종류는 원인을 따릅니다.
            TextSourceError::Located(located) => {
                let place = located.place();
                match located.cause {
                    TextSourceError::Invalid(message) => {
                        Self::Invalid(format!("{place}: {message}"))
                    }
                    TextSourceError::Unsupported(message) => {
                        Self::Unsupported(format!("{place}: {message}"))
                    }
                    TextSourceError::Io(error) => Self::SourceIo {
                        place,
                        kind: error.kind(),
                    },
                    other => Self::from(other),
                }
            }
        }
    }
}

/// 출력이 프로젝트 루트 안에 있는지 실제 경로로 판정합니다. 출력 파일은 아직 없으므로 부모를 해석합니다.
fn inside_project(project: &Path, output: &Path) -> Result<bool, TextSourceOperationError> {
    let io = |error: std::io::Error| TextSourceOperationError::Io(error.kind());
    let root = project.canonicalize().map_err(io)?;
    let parent = output
        .parent()
        .filter(|parent| !parent.as_os_str().is_empty())
        .unwrap_or(Path::new("."));
    Ok(parent.canonicalize().map_err(io)?.starts_with(root))
}

/// 저장된 단일 문서·page·View 프로젝트를 새 텍스트 파일로 내보냅니다.
/// 기존 출력 파일은 덮어쓰지 않습니다. 기본 저장 전환(V.10.7) 전에는 generation이 원본이므로
/// 프로젝트 루트 안으로의 출력은 두 번째 원본이 되어 거부합니다(ADR-0061 결정 5).
pub fn export(
    project: &Path,
    output: &Path,
) -> Result<TextSourceOutcome, TextSourceOperationError> {
    let snapshot = open_snapshot(project).map_err(TextSourceOperationError::Open)?;
    if inside_project(project, output)? {
        return Err(TextSourceOperationError::Unsupported(
            "프로젝트 루트 안으로 내보내면 generation과 함께 두 번째 원본이 됩니다".into(),
        ));
    }
    let generation = snapshot.generation().ok_or_else(|| {
        TextSourceOperationError::Unsupported("저장된 generation이 필요합니다".into())
    })?;
    let [document] = snapshot.documents() else {
        return Err(TextSourceOperationError::Unsupported(
            "정확히 한 문서가 필요합니다".into(),
        ));
    };
    let manifest = generation.manifest();
    if manifest.schema_version != crate::migrate::CURRENT_SCHEMA_VERSION
        || manifest.root_document_ids.as_slice() != [document.id]
    {
        return Err(TextSourceOperationError::Unsupported(
            "지원하는 generation 스키마와 단일 root 문서가 필요합니다".into(),
        ));
    }
    let model = snapshot
        .document_model(document.id)
        .map_err(TextSourceOperationError::Document)?;
    let serialized = serialize_document(&model)
        .map_err(|error| TextSourceOperationError::Invalid(error.to_string()))?;
    let mut expected: Vec<_> = serialized
        .chunks()
        .into_iter()
        .map(|chunk| ChunkPointer {
            chunk_id: chunk.chunk_id,
            content_hash: ContentHash::compute(&chunk.payload),
            kind: chunk.kind,
            schema_version: chunk.schema_version,
        })
        .collect();
    expected.sort();
    let mut saved = manifest.chunk_pointers.clone();
    saved.sort();
    if saved != expected {
        return Err(TextSourceOperationError::Unsupported(
            "문서 밖 chunk 또는 재직렬화로 보존할 수 없는 chunk가 있습니다".into(),
        ));
    }
    stellar_project::fonts::document::verify_document_font_assets(
        project,
        &model.definition().text_styles,
    )
    .map_err(|error| TextSourceOperationError::Invalid(error.to_string()))?;
    Ok(TextSourceOutcome {
        document: model.document_id(),
        source_hash: text_source::save_new(output, &model)?,
        node_count: model.node_count(),
    })
}

/// 다중 파일 원본 export·검사 결과(V.10.4). 경로와 내용은 포함하지 않습니다.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct TextProjectOutcome {
    /// root 문서 StableId.
    pub document: StableId,
    /// 파일 수.
    pub file_count: usize,
    /// 파일 이름·bytes 집합의 hash.
    pub source_hash: ContentHash,
    /// 문서 node 수.
    pub node_count: usize,
    /// 컴포넌트 정의 수.
    pub component_count: usize,
    /// 이미지 asset record 수.
    pub image_count: usize,
}

fn set_hash(files: &std::collections::BTreeMap<String, String>) -> ContentHash {
    let mut input = Vec::new();
    for (path, text) in files {
        for part in [path.as_bytes(), text.as_bytes()] {
            input.extend_from_slice(&(part.len() as u64).to_le_bytes());
            input.extend_from_slice(part);
        }
    }
    ContentHash::compute(&input)
}

fn project_outcome(
    project: &stellar_project::document_io::source_v4::project::TextProject,
    files: &std::collections::BTreeMap<String, String>,
) -> TextProjectOutcome {
    TextProjectOutcome {
        document: project.document.document_id(),
        file_count: files.len(),
        source_hash: set_hash(files),
        node_count: project.document.node_count(),
        component_count: project.components.len(),
        image_count: project.images.len(),
    }
}

/// 저장된 프로젝트 전체(문서·컴포넌트·이미지·Text style 표)를 새 `design` 폴더의 다중 파일 원본으로 내보냅니다.
///
/// generation의 모든 chunk를 소비하고, 다시 읽은 의미가 원본과 같을 때만 씁니다. 기본 저장 전환(V.10.7) 전에는
/// generation이 원본이므로 프로젝트 루트 안으로의 출력은 두 번째 원본이 되어 거부합니다. 원본 generation은 바꾸지
/// 않습니다.
pub fn export_project(
    project: &Path,
    output: &Path,
) -> Result<TextProjectOutcome, TextSourceOperationError> {
    use stellar_project::document_io::source_v4::project as text_project;
    let snapshot = open_snapshot(project).map_err(TextSourceOperationError::Open)?;
    if inside_project(project, output)? {
        return Err(TextSourceOperationError::Unsupported(
            "프로젝트 루트 안으로 내보내면 generation과 함께 두 번째 원본이 됩니다".into(),
        ));
    }
    let generation = snapshot.generation().ok_or_else(|| {
        TextSourceOperationError::Unsupported("저장된 generation이 필요합니다".into())
    })?;
    if generation.manifest().schema_version != crate::migrate::CURRENT_SCHEMA_VERSION {
        return Err(TextSourceOperationError::Unsupported(
            "지원하는 generation 스키마가 필요합니다".into(),
        ));
    }
    let [document] = snapshot.documents() else {
        return Err(TextSourceOperationError::Unsupported(
            "정확히 한 문서가 필요합니다".into(),
        ));
    };
    let model = snapshot
        .document_model(document.id)
        .map_err(TextSourceOperationError::Document)?;
    // catalog가 등록 글꼴 record를 담으므로, 단일 View export와 같이 각 글꼴 객체의 hash·크기를 프로젝트
    // asset 저장소에서 확인한 뒤에만 씁니다(맞지 않는 record를 원본으로 옮기지 않음).
    stellar_project::fonts::document::verify_document_font_assets(
        project,
        &model.definition().text_styles,
    )
    .map_err(|error| TextSourceOperationError::Invalid(error.to_string()))?;
    let (yaml, _) = crate::component_source::project_library(&snapshot)?;
    let text = text_project::from_saved(generation, model, yaml)?;
    let encoded = text_project::encode(&text)?;
    text_project::write_new(output, &encoded)?;
    Ok(project_outcome(&text, &encoded.files))
}

/// `design` 폴더를 프로젝트 열기와 같은 원본 집합으로 읽고 같은 검증으로 해석합니다(ADR-0152 결정 7): 기본값 세트 파일
/// (`style-defaults/`, ADR-0082 결정 4)은 원본 집합에서 빼고, 추가 root 문서(ADR-0131 결정 3)도 검사합니다.
fn read_design(
    design: &Path,
) -> Result<
    (
        stellar_project::document_io::session::SourceFiles,
        stellar_project::document_io::source_v4::project::TextProject,
    ),
    TextSourceOperationError,
> {
    use stellar_project::document_io::session::{
        decode_source, read_source_dir, SourceBase, SourceFiles,
    };
    let files = read_source_dir(design)?;
    let files = SourceFiles {
        base: SourceBase::of(&files),
        files,
    };
    let project = decode_source(&files)?;
    Ok((files, project))
}

/// 다중 파일 원본 `design` 폴더를 읽기 전용으로 검사합니다. 검사 범위는 프로젝트 열기와 같습니다([`read_design`]).
pub fn check_project(design: &Path) -> Result<TextProjectOutcome, TextSourceOperationError> {
    let (files, project) = read_design(design)?;
    Ok(project_outcome(&project, &files.files))
}

/// 다중 파일 원본에서 node의 파일·줄 범위(V.10.10). 원본 집합과 검증은 프로젝트 열기와 같습니다([`read_design`]).
pub fn source_span(
    design: &Path,
    node: StableId,
) -> Result<
    Option<stellar_project::document_io::source_v4::span::SourceSpan>,
    TextSourceOperationError,
> {
    let (files, _) = read_design(design)?;
    let spans = stellar_project::document_io::source_v4::project::spans(&files.files);
    Ok(spans.get(&node).cloned())
}

/// 텍스트 원본을 읽기 전용으로 열고 문서 불변식을 검사합니다.
pub fn check(path: &Path) -> Result<TextSourceOutcome, TextSourceOperationError> {
    let opened = text_source::open(path)?;
    Ok(TextSourceOutcome {
        document: opened.model.document_id(),
        source_hash: opened.source_hash,
        node_count: opened.model.node_count(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::core_types::ids::StableId;
    use crate::test_support::{
        file_digest, large_document, project_id, save_documents, scaffold_project, TempDir,
    };
    use stellar_storage::chunk::envelope::ChunkKindCode;
    use stellar_storage::chunk::id::ChunkId;
    use stellar_storage::chunk::kinds::{KIND_DOCUMENT_MANIFEST, KIND_VIEW_TREE};
    use stellar_storage::chunk::store::ChunkStore;
    use stellar_storage::generation::current::write_current_pointer;
    use stellar_storage::generation::loader::{load_current_generation, write_manifest_file};

    #[cfg(unix)]
    #[test]
    fn export_into_the_project_root_is_rejected_without_writing() {
        use std::os::unix::fs::symlink;
        let dir = TempDir::new("text-source-inside");
        let outside = TempDir::new("text-source-outside");
        scaffold_project(&dir.path);
        save_documents(&dir.path, &[&large_document(4)]);
        std::fs::create_dir(dir.path.join("exports")).unwrap();
        symlink(dir.path.join("exports"), outside.path.join("alias")).unwrap();
        let before = file_digest(&dir.path);
        for output in [
            dir.path.join("view.stellar.yaml"),
            dir.path.join("exports/view.stellar.yaml"),
            outside.path.join("alias/view.stellar.yaml"),
        ] {
            assert!(matches!(
                export(&dir.path, &output),
                Err(TextSourceOperationError::Unsupported(_))
            ));
            assert!(!output.exists());
        }
        assert_eq!(file_digest(&dir.path), before);
        let output = outside.path.join("view.stellar.yaml");
        export(&dir.path, &output).unwrap();
        assert_eq!(check(&output).unwrap().node_count, 4);
        assert_eq!(file_digest(&dir.path), before);
    }

    #[test]
    fn located_io_errors_keep_the_source_path() {
        // 고치기 전에는 원인이 I/O면 위치를 버려 `텍스트 원본 I/O: PermissionDenied`만 남았습니다.
        let located = TextSourceError::from(std::io::Error::from(ErrorKind::PermissionDenied)).at(
            "pages/p/v.stellar.yaml",
            None,
            None,
        );
        let error = TextSourceOperationError::from(located);
        assert!(
            matches!(
                &error,
                TextSourceOperationError::SourceIo {
                    place,
                    kind: ErrorKind::PermissionDenied
                } if place == "pages/p/v.stellar.yaml"
            ),
            "{error:?}"
        );
        assert_eq!(
            error.to_string(),
            "텍스트 원본 I/O: pages/p/v.stellar.yaml: PermissionDenied"
        );
    }

    #[test]
    fn export_rejects_unconsumed_chunks_and_changed_pointer_metadata_without_writing() {
        let dir = TempDir::new("text-source-chunks");
        let exports = TempDir::new("text-source-chunks-output");
        scaffold_project(&dir.path);
        save_documents(&dir.path, &[&large_document(4)]);
        let original = load_current_generation(&dir.path, project_id()).unwrap();
        let output = exports.path.join("view.stellar.yaml");
        for case in 0..6 {
            let mut manifest = original.manifest.clone();
            match case {
                0 | 1 => {
                    let mut extra = *manifest
                        .chunk_pointers
                        .iter()
                        .find(|p| p.kind == KIND_VIEW_TREE)
                        .unwrap();
                    extra.chunk_id = ChunkId::from_stable_id(StableId::new_v7(99, 0, 99));
                    if case == 0 {
                        extra.kind = ChunkKindCode(999);
                        let payload = b"unconsumed optional project data";
                        ChunkStore::new(&dir.path)
                            .write_chunk(extra.kind, payload)
                            .unwrap();
                        extra.content_hash = ContentHash::compute(payload);
                    }
                    manifest.chunk_pointers.push(extra);
                }
                2 => manifest.chunk_pointers[0].schema_version += 1,
                3 => manifest.root_document_ids.clear(),
                4 => manifest.schema_version += 1,
                5 => {
                    manifest
                        .chunk_pointers
                        .iter_mut()
                        .find(|p| p.kind == KIND_DOCUMENT_MANIFEST)
                        .unwrap()
                        .chunk_id = ChunkId::from_stable_id(StableId::new_v7(99, 0, 99))
                }
                _ => unreachable!(),
            }
            let hash = write_manifest_file(&dir.path, &manifest).unwrap();
            write_current_pointer(&dir.path, &hash).unwrap();
            let before = file_digest(&dir.path);
            assert!(export(&dir.path, &output).is_err(), "case {case}");
            assert!(!output.exists(), "case {case}");
            assert_eq!(file_digest(&dir.path), before, "case {case}");
        }
    }

    #[test]
    fn export_project_rejects_font_records_that_do_not_match_the_asset_store() {
        use stellar_document::text_styles::{DocumentFontAsset, DocumentTextStyles};
        // 문서 style 표의 등록 글꼴이 프로젝트 asset 저장소의 객체와 맞지 않으면 catalog로 옮기지 않습니다.
        let dir = TempDir::new("text-project-fonts");
        let exports = TempDir::new("text-project-fonts-output");
        scaffold_project(&dir.path);
        let mut document = large_document(4);
        let mut styles = DocumentTextStyles::initial(StableId::new_v7(77, 0, 77));
        styles.fonts.insert(
            crate::core_types::font::FontFileHash::from_sha256_digest([7; 32]),
            DocumentFontAsset {
                font_record: vec![1, 2, 3],
                asset_record: vec![4, 5, 6],
            },
        );
        document.replace_text_styles(styles);
        save_documents(&dir.path, &[&document]);
        let before = file_digest(&dir.path);
        let output = exports.path.join("design");
        assert!(matches!(
            export_project(&dir.path, &output),
            Err(TextSourceOperationError::Invalid(_))
        ));
        assert!(!output.exists());
        assert_eq!(file_digest(&dir.path), before);
    }

    #[test]
    fn check_project_and_source_span_read_the_same_source_set_as_opening() {
        // ADR-0152 결정 7: 기본값 세트 파일은 원본 집합 밖이고(ADR-0082 결정 4), 추가 root 문서 목록은 열기처럼 검사합니다.
        let dir = TempDir::new("text-source-set");
        scaffold_project(&dir.path);
        let model = large_document(4);
        crate::test_support::save_text_document(&dir.path, &model);
        let design = dir.path.join("design");
        let sets = design.join("style-defaults");
        std::fs::create_dir_all(&sets).unwrap();
        std::fs::write(
            sets.join("dense.stellar.yaml"),
            "extends: css\nrow-gap: \"4px\"\n",
        )
        .unwrap();
        let checked = check_project(&design).unwrap();
        assert_eq!(checked.document, model.document_id());
        let root_frame = model.definition().pages[0].views[0].root_frame;
        let span = source_span(&design, root_frame)
            .unwrap()
            .expect("root Frame 범위");
        assert!(span.file.starts_with("pages/"), "{span:?}");

        std::fs::write(design.join("documents.stellar.yaml"), "garbage: [\n").unwrap();
        assert!(
            check_project(&design).is_err(),
            "추가 root 문서 목록도 검사"
        );
    }
}
