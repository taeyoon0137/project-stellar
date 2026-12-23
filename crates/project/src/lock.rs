//! `stellar.lock.yaml` 잠금 파일 데이터 모델 (IV.1.6).
//!
//! 매니페스트([`crate::manifest`])와 **별도**로, resolver가 확정한 의존성 해석 결과를
//! 표현합니다. `resolved`는 **시퀀스**라 같은 라이브러리가 서로 다른 경로/버전으로 여러 번 등장할 수
//! 있습니다(다중 버전).
//!
//! 잠금 파일 형식은 하나뿐입니다(ADR-0021). resolved entry의 스키마와 값 규칙은 의존성 모델
//! [`stellar_dependencies::lock`](XV.4.1·XV.4.2)이 정의하고, 이 모듈은 제한 YAML 텍스트와 그 모델
//! 사이를 연결합니다([`crate::manifest_node`]). IV.1.6의 여섯 필드(logical ID, source, exact
//! commit, content hash, schema version, dependency path)는 같은 이름으로 유지하고, resolver가
//! 기록하는 `library_id`·`repository`·`requested`·`dependencies`를 더한 열 개 필드가 모두
//! 필수입니다.
//!
//! ```yaml
//! schema_version: 1
//! resolved:
//!   - logical_id: c
//!     library_id: <uuid>
//!     source: git
//!     repository: https://example.com/c.git
//!     requested: v1
//!     exact_commit: <40/64 hex>
//!     content_hash: sha256:<64 hex>
//!     schema_version: 4
//!     dependency_path: [a, c]
//!     dependencies: []
//! ```
//!
//! 잠금 파일은 전부 resolver 결과에서 생성됩니다(사용자 편집 필드 금지는 IV.1.7). entry는
//! LibraryId → commit → dependency path 순 canonical 순서여야 하며, 알 수 없는 키·누락 필드·값
//! 규칙 위반·비 canonical 순서를 거부합니다.

use std::fmt;

use stellar_dependencies::lock::{LockDocument, LockEntry, LOCK_SCHEMA_VERSION};
use stellar_dependencies::node::{DeclNode, SchemaError, ValueError};

use crate::manifest_node::{node_to_yaml, yaml_to_node, NodeConversionError};
use crate::yaml::{WriteError, YamlValue};

/// 해석된 의존성 한 건(의존성 모델의 lock entry, XV.4.1·XV.4.2).
pub use stellar_dependencies::lock::LockEntry as ResolvedDependency;

/// 현재 잠금 파일 스키마 버전.
pub const CURRENT_LOCK_SCHEMA_VERSION: u32 = LOCK_SCHEMA_VERSION;

/// 잠금 파일 파싱 오류. 입력 값은 담지 않고 경로만 담습니다(URL 민감값, XV.1.4).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum LockError {
    /// 필수 필드 누락.
    MissingField {
        /// 누락된 필드 경로.
        path: String,
    },
    /// 타입 불일치.
    WrongType {
        /// 필드 경로.
        path: String,
        /// 기대 종류(`mapping`/`sequence`/`scalar`).
        expected: &'static str,
    },
    /// 알 수 없는 키(제한 스키마).
    UnknownKey {
        /// 키 경로.
        path: String,
    },
    /// 값 규칙 위반(정수·UUID·commit·content hash 형식, 지원하지 않는 schema version, 필드 모순,
    /// 비 canonical entry 순서).
    InvalidValue {
        /// 필드 경로.
        path: String,
        /// 위반한 규칙.
        error: ValueError,
    },
    /// 컨테이너 중첩 깊이 초과.
    TooDeep {
        /// 상한을 넘은 위치.
        path: String,
    },
}

impl fmt::Display for LockError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            LockError::MissingField { path } => write!(f, "필수 필드 누락: {path}"),
            LockError::WrongType { path, expected } => {
                write!(f, "타입 불일치: {path}는 {expected}여야 합니다")
            }
            LockError::UnknownKey { path } => write!(f, "알 수 없는 키: {path}"),
            LockError::InvalidValue { path, error } => write!(f, "잘못된 값({path}): {error}"),
            LockError::TooDeep { path } => write!(f, "중첩 깊이 상한 초과: {path}"),
        }
    }
}

impl std::error::Error for LockError {}

impl From<SchemaError> for LockError {
    fn from(error: SchemaError) -> LockError {
        match error {
            SchemaError::MissingField { path } => LockError::MissingField { path },
            SchemaError::WrongType { path, expected } => LockError::WrongType { path, expected },
            SchemaError::UnknownKey { path } => LockError::UnknownKey { path },
            SchemaError::InvalidValue { path, error } => LockError::InvalidValue { path, error },
        }
    }
}

impl From<NodeConversionError> for LockError {
    fn from(error: NodeConversionError) -> LockError {
        match error {
            NodeConversionError::NonScalarKey { path } => LockError::WrongType {
                path: format!("{path} 키"),
                expected: "scalar",
            },
            NodeConversionError::TooDeep { path } => LockError::TooDeep { path },
        }
    }
}

/// 잠금 파일 기록 실패. 이 오류가 나면 텍스트를 만들지 않습니다.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum LockWriteError {
    /// 모델이 lock 규칙을 위반함(지원하지 않는 schema version, 비 canonical entry 순서 등).
    Invalid(LockError),
    /// 제한 loader가 다시 읽지 못할 출력(크기 상한 초과 등).
    Yaml(WriteError),
}

impl fmt::Display for LockWriteError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            LockWriteError::Invalid(e) => write!(f, "잠금 파일 모델 오류: {e}"),
            LockWriteError::Yaml(e) => write!(f, "잠금 파일 기록 실패: {e}"),
        }
    }
}

impl std::error::Error for LockWriteError {}

/// `stellar.lock.yaml` 잠금 파일.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Lockfile {
    /// 잠금 파일 스키마 버전.
    pub schema_version: u32,
    /// 해석된 의존성(canonical 순서, 같은 라이브러리 다중 등장 가능).
    pub resolved: Vec<ResolvedDependency>,
}

impl Lockfile {
    /// resolver 결과 문서([`LockDocument::from_graph`])에서 잠금 파일을 만듭니다.
    pub fn from_document(document: LockDocument) -> Lockfile {
        Lockfile {
            schema_version: LOCK_SCHEMA_VERSION,
            resolved: document.into_entries(),
        }
    }

    /// 형식 중립 트리(키 순서 고정).
    fn to_node(&self) -> DeclNode {
        DeclNode::Mapping(vec![
            (
                "schema_version".to_string(),
                DeclNode::scalar(self.schema_version.to_string()),
            ),
            (
                "resolved".to_string(),
                DeclNode::Sequence(self.resolved.iter().map(LockEntry::to_node).collect()),
            ),
        ])
    }

    /// 잠금 파일을 [`YamlValue`] 트리로 변환합니다(키 순서 고정).
    pub fn to_yaml(&self) -> YamlValue {
        node_to_yaml(&self.to_node())
    }

    /// 잠금 파일을 canonical 텍스트로 기록합니다.
    ///
    /// 입력은 resolver 결과를 담은 [`Lockfile`]뿐이며, 사용자 편집 필드를 받는 경로가 없습니다.
    /// 고정 필드 모델만 직렬화하므로 알려진 필드 외에는 기록될 수 없습니다(IV.1.7).
    /// 모델 규칙·loader 제한은 검사하지 않으므로 파일로 기록할 때는 [`Lockfile::write_checked`]를
    /// 씁니다.
    pub fn write(&self) -> String {
        crate::yaml::write_canonical(&self.to_yaml())
    }

    /// 잠금 파일을 모델 규칙과 loader 제한을 강제하며 canonical 텍스트로 기록합니다.
    ///
    /// 파일로 기록하는 경로는 이 함수를 씁니다. 다시 읽으면 거부될 모델(지원하지 않는 schema
    /// version, 비 canonical entry 순서 등)과 제한 loader가 다시 읽지 못할 출력(크기 상한 초과
    /// 등)은 텍스트를 만들지 않고 [`LockWriteError`]로 거부합니다.
    pub fn write_checked(&self) -> Result<String, LockWriteError> {
        let node = self.to_node();
        LockDocument::from_node(&node).map_err(|e| LockWriteError::Invalid(LockError::from(e)))?;
        crate::yaml::write_canonical_checked(&node_to_yaml(&node)).map_err(LockWriteError::Yaml)
    }

    /// [`YamlValue`] 트리에서 잠금 파일을 만듭니다. 알 수 없는 키·누락 필드·타입 불일치·값 규칙
    /// 위반·비 canonical entry 순서를 거부합니다(XV.4.2 validator).
    pub fn from_yaml(value: &YamlValue) -> Result<Lockfile, LockError> {
        let node = yaml_to_node(value, "")?;
        let document = LockDocument::from_node(&node)?;
        Ok(Lockfile::from_document(document))
    }

    /// 의존성 모델 문서로 바꿉니다(검증 포함).
    pub fn to_document(&self) -> Result<LockDocument, LockError> {
        Ok(LockDocument::from_node(&self.to_node())?)
    }
}
