//! reader·writer 구현 경계와 공식 구현 (XXVIII.2.2, ADR-0144 결정 1, ADR-0171).
//!
//! [`Implementation`]은 corpus runner가 부르는 경계입니다. 입력 하나([`Input`]: 파일 bytes 또는 디렉터리)를 대상
//! 형식의 reader로 읽고, 받아들였으면 writer로 다시 써서 입력과 같은 bytes인지 돌려줍니다. [`Official`]은 저장소의
//! 제품 reader·writer를 그대로 부릅니다(판정 절차는 `docs/spec/conformance/README.md` §5.1). 다른 구현은
//! [`super::external`]의 실행 파일 규약으로 붙입니다.

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Duration;

use stellar_document::definitions::DocumentDefinition;
use stellar_document::modifier::ModifierStack;
use stellar_document::record_codec::SubtreeRecords;
use stellar_project::document_io::manifest::DocumentManifestChunk;
use stellar_project::document_io::session::{
    decode_source_with_extras, read_source_dir, SourceBase, SourceFiles,
};
use stellar_project::document_io::source_v4::{documents, project};
use stellar_project::document_io::text_source::TextSourceError;
use stellar_project::external_change::source::diagnose;
use stellar_project::lock::Lockfile;
use stellar_project::manifest::Manifest;
use stellar_project::yaml::load_restricted;
use stellar_storage::canonical::decode::CanonicalDecoder;
use stellar_storage::chunk::envelope::ChunkEnvelope;
use stellar_storage::chunk::path::ChunkObjectPath;
use stellar_storage::chunk::pointer::ChunkPointer;
use stellar_storage::chunk::store::ChunkStore;
use stellar_storage::chunk::view_tree::ViewTreeChunk;
use stellar_storage::generation::current::{current_pointer_path, read_current_pointer};
use stellar_storage::generation::manifest::GenerationManifest;

use super::corpus::Target;
use super::error_name::error_name;

/// 입력 하나의 판정 결과.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Outcome {
    /// 받아들임. `canonical`은 writer가 같은 bytes를 냈는지(writer가 없는 대상은 `None`).
    Accepted { canonical: Option<bool> },
    /// 거부. 값은 구현이 보고한 오류 이름.
    Rejected(String),
    /// 구현이 시간 제한 안에 판정을 끝내지 못함(외부 구현, [`super::external`]). corpus 판정에서 항상 실패입니다.
    TimedOut { limit: Duration },
    /// 구현이 판정하지 못함(실행 실패·형식 밖 출력). corpus 판정에서 항상 실패입니다.
    Failed(String),
}

impl Outcome {
    /// 판정하지 못한 결과(`TimedOut`·`Failed`)의 이유. 받아들임·거부는 `None`입니다.
    pub fn undecided_reason(&self) -> Option<String> {
        match self {
            Outcome::Accepted { .. } | Outcome::Rejected(_) => None,
            Outcome::TimedOut { limit } => Some(format!(
                "시간 제한 {} ms 안에 끝나지 않음",
                limit.as_millis()
            )),
            Outcome::Failed(reason) => Some(format!("판정 실패: {reason}")),
        }
    }
}

/// 구현에 넘기는 입력 하나.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Input<'a> {
    /// 파일 bytes(binary 대상은 `.hex`를 푼 bytes, YAML 대상은 파일 bytes 그대로).
    Bytes(&'a [u8]),
    /// 디렉터리(`text-source`: `design` 폴더 하나). runner가 만든 임시 사본이라 구현이 바꿔도 corpus는 그대로입니다.
    Directory(&'a Path),
}

/// reader·writer 구현.
pub trait Implementation {
    /// 보고서에 쓰는 이름.
    fn name(&self) -> String;

    /// 오류 이름까지 기준 구현과 같아야 하는지. 공식 구현만 참이고, 다른 구현은 받아들임·거부와 canonical만
    /// 맞으면 됩니다(README §5.2: 이름 자체는 형식 계약이 아님).
    fn strict_error_names(&self) -> bool;

    /// 입력 하나를 대상 형식으로 판정합니다.
    fn run(&self, target: Target, input: Input<'_>) -> Outcome;
}

/// 저장소 제품 reader·writer.
#[derive(Debug, Default)]
pub struct Official;

fn accepted(canonical: bool) -> Outcome {
    Outcome::Accepted {
        canonical: Some(canonical),
    }
}

fn rejected<E: std::fmt::Debug>(error: &E) -> Outcome {
    Outcome::Rejected(error_name(error))
}

/// 파일을 거쳐야 하는 대상(chunk 파일, current pointer)의 임시 프로젝트 root. drop하면 지웁니다.
struct TempRoot(PathBuf);

impl TempRoot {
    fn new() -> std::io::Result<TempRoot> {
        static COUNTER: AtomicU64 = AtomicU64::new(0);
        let dir = std::env::temp_dir().join(format!(
            "stellar-conformance-{}-{}",
            std::process::id(),
            COUNTER.fetch_add(1, Ordering::Relaxed)
        ));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir)?;
        Ok(TempRoot(dir))
    }

    fn path(&self) -> &Path {
        &self.0
    }
}

impl Drop for TempRoot {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn write_file(path: &Path, bytes: &[u8]) -> Result<(), String> {
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent).map_err(|e| e.to_string())?;
    }
    std::fs::write(path, bytes).map_err(|e| e.to_string())
}

impl Official {
    fn chunk_file(input: &[u8]) -> Outcome {
        let mut dec = CanonicalDecoder::new(input);
        let header = match ChunkEnvelope::decode(&mut dec) {
            Ok(header) => header,
            Err(e) => return Outcome::Rejected(format!("Envelope/{}", error_name(&e))),
        };
        let root = match TempRoot::new() {
            Ok(root) => root,
            Err(e) => return Outcome::Failed(e.to_string()),
        };
        let path = root
            .path()
            .join(ChunkObjectPath::for_hash(&header.payload_hash).to_relative_path());
        if let Err(e) = write_file(&path, input) {
            return Outcome::Failed(e);
        }
        match ChunkStore::new(root.path()).read_chunk(&header.payload_hash, header.kind) {
            Ok(payload) => {
                let mut again = match header.encode() {
                    Ok(bytes) => bytes,
                    Err(e) => return Outcome::Failed(format!("header 재인코딩: {e}")),
                };
                again.extend_from_slice(&payload);
                accepted(again == input)
            }
            Err(e) => rejected(&e),
        }
    }

    fn envelope(input: &[u8]) -> Outcome {
        let mut dec = CanonicalDecoder::new(input);
        let header = match ChunkEnvelope::decode(&mut dec) {
            Ok(header) => header,
            Err(e) => return rejected(&e),
        };
        if let Err(e) = dec.expect_end() {
            return rejected(&e);
        }
        match header.encode() {
            Ok(bytes) => accepted(bytes == input),
            Err(e) => Outcome::Failed(format!("재인코딩: {e}")),
        }
    }

    fn pointer(input: &[u8]) -> Outcome {
        let mut dec = CanonicalDecoder::new(input);
        let pointer = match ChunkPointer::decode(&mut dec) {
            Ok(pointer) => pointer,
            Err(e) => return rejected(&e),
        };
        if let Err(e) = dec.expect_end() {
            return rejected(&e);
        }
        match pointer.encode() {
            Ok(bytes) => accepted(bytes == input),
            Err(e) => Outcome::Failed(format!("재인코딩: {e}")),
        }
    }

    fn manifest(input: &[u8]) -> Outcome {
        match GenerationManifest::decode(input) {
            Ok(manifest) => match manifest.encode() {
                Ok(bytes) => accepted(bytes == input),
                Err(e) => Outcome::Failed(format!("재인코딩: {e}")),
            },
            Err(e) => rejected(&e),
        }
    }

    fn view_tree(input: &[u8]) -> Outcome {
        match ViewTreeChunk::decode(input) {
            Ok(tree) => match tree.encode() {
                Ok(bytes) => accepted(bytes == input),
                Err(e) => Outcome::Failed(format!("재인코딩: {e}")),
            },
            Err(e) => rejected(&e),
        }
    }

    fn current_pointer(input: &[u8]) -> Outcome {
        let root = match TempRoot::new() {
            Ok(root) => root,
            Err(e) => return Outcome::Failed(e.to_string()),
        };
        if let Err(e) = write_file(&current_pointer_path(root.path()), input) {
            return Outcome::Failed(e);
        }
        match read_current_pointer(root.path()) {
            Ok(hash) => accepted(format!("{hash}\n").as_bytes() == input),
            Err(e) => rejected(&e),
        }
    }

    fn document_definition(input: &[u8]) -> Outcome {
        match DocumentDefinition::decode(input) {
            Ok(definition) => accepted(definition.encode() == input),
            Err(e) => rejected(&e),
        }
    }

    fn document_manifest(input: &[u8]) -> Outcome {
        match DocumentManifestChunk::decode(input) {
            Ok(manifest) => match manifest.encode() {
                Ok(bytes) => accepted(bytes == input),
                Err(e) => Outcome::Failed(format!("재인코딩: {e}")),
            },
            Err(e) => rejected(&e),
        }
    }

    fn subtree(input: &[u8]) -> Outcome {
        match SubtreeRecords::decode_with_sections(input) {
            Ok((records, sections)) => accepted(records.encode_with(&sections) == input),
            Err(e) => rejected(&e),
        }
    }

    fn modifier_stack(input: &[u8]) -> Outcome {
        match ModifierStack::decode(input) {
            Ok(stack) => accepted(stack.encode() == input),
            Err(e) => rejected(&e),
        }
    }

    fn yaml_text(input: &[u8]) -> Result<&str, Outcome> {
        std::str::from_utf8(input).map_err(|_| Outcome::Rejected("NotUtf8".to_owned()))
    }

    fn restricted_yaml(input: &[u8]) -> Outcome {
        let text = match Official::yaml_text(input) {
            Ok(text) => text,
            Err(outcome) => return outcome,
        };
        match load_restricted(text) {
            Ok(_) => Outcome::Accepted { canonical: None },
            Err(e) => Outcome::Rejected(format!("{}@{}:{}", e.kind.code(), e.line, e.col)),
        }
    }

    fn stellar_yaml(input: &[u8]) -> Outcome {
        let text = match Official::yaml_text(input) {
            Ok(text) => text,
            Err(outcome) => return outcome,
        };
        let value = match load_restricted(text) {
            Ok(value) => value,
            Err(e) => {
                return Outcome::Rejected(format!("loader:{}@{}:{}", e.kind.code(), e.line, e.col))
            }
        };
        match Manifest::from_yaml(&value) {
            Ok(manifest) => match manifest.write() {
                Ok(written) => accepted(written.as_bytes() == input),
                Err(e) => Outcome::Failed(format!("writer: {e}")),
            },
            Err(e) => Outcome::Rejected(format!("Manifest/{}", error_name(&e))),
        }
    }

    fn stellar_lock_yaml(input: &[u8]) -> Outcome {
        let text = match Official::yaml_text(input) {
            Ok(text) => text,
            Err(outcome) => return outcome,
        };
        let value = match load_restricted(text) {
            Ok(value) => value,
            Err(e) => {
                return Outcome::Rejected(format!("loader:{}@{}:{}", e.kind.code(), e.line, e.col))
            }
        };
        match Lockfile::from_yaml(&value) {
            Ok(lock) => match lock.write_checked() {
                Ok(written) => accepted(written.as_bytes() == input),
                Err(e) => Outcome::Failed(format!("writer: {e}")),
            },
            Err(e) => Outcome::Rejected(format!("Lock/{}", error_name(&e))),
        }
    }
}

/// 텍스트 원본 읽기 오류의 corpus 이름(README §5.2): 진단 code와 위치 `<code>@<경로>[:<줄>[:<열>]]`, 위치가 없으면
/// code만. 진단은 열기·외부 변경과 같은 함수(`external_change::source::diagnose`)로 만듭니다. `files`는 읽은 원본 파일
/// 집합이고, 목록·크기 단계에서 읽기가 실패했으면 비어 있습니다.
pub fn text_source_error_name(files: &BTreeMap<String, String>, error: &TextSourceError) -> String {
    let diagnostic = diagnose(files, &BTreeSet::new(), error);
    let mut name = diagnostic.code.to_owned();
    if let Some(path) = &diagnostic.path {
        name.push('@');
        name.push_str(path);
        if let Some(line) = diagnostic.line {
            name.push_str(&format!(":{line}"));
            if let Some(column) = diagnostic.column {
                name.push_str(&format!(":{column}"));
            }
        }
    }
    name
}

impl Official {
    /// `design` 폴더 하나(README §5.1 `text-source`): `stellar text-source check-project`와 같은 원본 집합
    /// (`style-defaults/`·AppleDouble 파일 제외)과 검증으로 읽고, 받아들였으면 첫 문서·프로젝트 의미와 추가 root 문서를
    /// 다시 써서 읽은 원본 파일 집합과 경로·bytes가 모두 같은지 봅니다. 프로젝트 열기(`session::read_source`)가 그 앞에
    /// 하는 문서 파일 없음 판정(ADR-0152 결정 4)은 하지 않습니다(ADR-0171 결정 1).
    fn text_source(design: &Path) -> Outcome {
        let empty = BTreeMap::new();
        let files = match read_source_dir(design) {
            Ok(files) => files,
            Err(e) => return Outcome::Rejected(text_source_error_name(&empty, &e)),
        };
        let source = SourceFiles {
            base: SourceBase::of(&files),
            files,
        };
        let (decoded, extras) = match decode_source_with_extras(&source) {
            Ok(decoded) => decoded,
            Err(e) => return Outcome::Rejected(text_source_error_name(&source.files, &e)),
        };
        let mut written = match project::encode(&decoded) {
            Ok(encoded) => encoded.files,
            Err(e) => return Outcome::Failed(format!("재인코딩: {e}")),
        };
        match documents::encode(decoded.document.document_id(), &extras) {
            Ok(more) => written.extend(more),
            Err(e) => return Outcome::Failed(format!("추가 root 문서 재인코딩: {e}")),
        }
        accepted(written == source.files)
    }
}

impl Implementation for Official {
    fn name(&self) -> String {
        "official".to_owned()
    }

    fn strict_error_names(&self) -> bool {
        true
    }

    fn run(&self, target: Target, input: Input<'_>) -> Outcome {
        let input = match (target.is_directory(), input) {
            (true, Input::Directory(dir)) => return Official::text_source(dir),
            (false, Input::Bytes(bytes)) => bytes,
            (_, input) => {
                return Outcome::Failed(format!(
                    "{} 대상에 맞지 않는 입력 {input:?}",
                    target.as_str()
                ))
            }
        };
        match target {
            Target::ChunkFile => Official::chunk_file(input),
            Target::Envelope => Official::envelope(input),
            Target::Pointer => Official::pointer(input),
            Target::Manifest => Official::manifest(input),
            Target::ViewTree => Official::view_tree(input),
            Target::CurrentPointer => Official::current_pointer(input),
            Target::DocumentDefinition => Official::document_definition(input),
            Target::DocumentManifest => Official::document_manifest(input),
            Target::Subtree => Official::subtree(input),
            Target::ModifierStack => Official::modifier_stack(input),
            Target::RestrictedYaml => Official::restricted_yaml(input),
            Target::StellarYaml => Official::stellar_yaml(input),
            Target::StellarLockYaml => Official::stellar_lock_yaml(input),
            Target::TextSource => unreachable!("디렉터리 대상은 위에서 판정합니다"),
        }
    }
}
