//! 에셋 import 정책 (XIII.5.7).
//!
//! 허용 media type(과 저장 확장자), 최대 단일 파일 크기, unknown type 처리를 코드에
//! 하드코딩하지 않고 `config/asset-import.yaml`에서 읽습니다.
//!
//! - **크기**: `size <= max_file_size_bytes`만 허용합니다(경계값 포함, 1 byte 초과 거부).
//!   import는 원본 메타데이터 크기로 먼저 거부하고, 읽는 도중 파일이 커져도 상한을 넘는
//!   순간 멈춥니다([`ImportError::TooLarge`]) — 아무 것도 쓰지 않습니다.
//! - **허용 목록**: 목록의 media type은 그 type 그대로, 표의 확장자로 저장합니다(원본 파일
//!   확장자와 무관 — 같은 content는 media type이 같으면 같은 경로).
//! - **unknown type**: `store_as_binary`면 binary asset(`application/octet-stream`, 확장자
//!   `bin`)으로 저장하고([`ImportDecision::fallback_to_binary`]), `reject`면 거부합니다.
//! - **강제**: crate 밖에서 import 요청([`ImportRequest`])은 [`AssetImportPolicy::request`]로만
//!   만들 수 있고, `Update from Source`도 정책 인자를 요구합니다. 정책 없는 요청·확장자/크기
//!   덮어쓰기는 crate 내부 전용입니다(opt-in이 아님).

use std::collections::BTreeMap;
use std::fmt;
use std::path::{Path, PathBuf};

use crate::media_type::MediaType;
use crate::path::SafeExtension;
use crate::store::ImportRequest;

/// binary asset fallback media type.
pub const BINARY_MEDIA_TYPE: &str = "application/octet-stream";

/// 허용 목록 밖 media type 처리.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum UnknownMediaTypePolicy {
    /// binary asset(`application/octet-stream`, `bin`)으로 저장합니다.
    StoreAsBinary,
    /// import를 거부합니다.
    Reject,
}

/// 정책 config 파싱 오류.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PolicyConfigError {
    /// 필수 key가 없습니다.
    MissingKey {
        /// 없는 key.
        key: &'static str,
    },
    /// 단일 값 key가 두 번 나옵니다.
    DuplicateKey {
        /// 중복 key.
        key: &'static str,
    },
    /// 값이 잘못되었습니다.
    InvalidValue {
        /// 해당 key.
        key: &'static str,
        /// 원본 값.
        value: String,
    },
    /// 알 수 없는 key(또는 `key: value` 형식이 아닌 줄)입니다.
    UnknownKey {
        /// 해당 key 또는 줄.
        key: String,
    },
    /// 같은 media type이 두 번 나옵니다(정규화 후 비교).
    DuplicateMediaType {
        /// 중복 media type.
        media_type: String,
    },
    /// 파일을 읽을 수 없습니다.
    Io {
        /// 원인 메시지.
        message: String,
    },
}

impl fmt::Display for PolicyConfigError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            PolicyConfigError::MissingKey { key } => {
                write!(f, "asset-import config에 {key}가 없습니다")
            }
            PolicyConfigError::DuplicateKey { key } => {
                write!(f, "asset-import config에 {key}가 두 번 있습니다")
            }
            PolicyConfigError::InvalidValue { key, value } => {
                write!(
                    f,
                    "asset-import config {key} 값이 잘못되었습니다: {value:?}"
                )
            }
            PolicyConfigError::UnknownKey { key } => {
                write!(f, "asset-import config에 알 수 없는 key: {key}")
            }
            PolicyConfigError::DuplicateMediaType { media_type } => {
                write!(
                    f,
                    "asset-import config에 media type이 중복됩니다: {media_type}"
                )
            }
            PolicyConfigError::Io { message } => write!(f, "config 읽기 실패: {message}"),
        }
    }
}

impl std::error::Error for PolicyConfigError {}

/// 정책 위반.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PolicyViolation {
    /// 허용 목록 밖 media type이고 unknown 정책이 `reject`입니다.
    MediaTypeNotAllowed {
        /// 요청 media type.
        media_type: MediaType,
    },
    /// 최대 단일 파일 크기를 넘습니다.
    FileTooLarge {
        /// 크기(byte).
        size: u64,
        /// 허용 최대 크기(byte).
        max: u64,
    },
}

impl fmt::Display for PolicyViolation {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            PolicyViolation::MediaTypeNotAllowed { media_type } => {
                write!(f, "import가 허용되지 않은 media type입니다: {media_type}")
            }
            PolicyViolation::FileTooLarge { size, max } => {
                write!(
                    f,
                    "최대 단일 파일 크기를 넘습니다: {size} bytes > {max} bytes"
                )
            }
        }
    }
}

impl std::error::Error for PolicyViolation {}

/// media type 판정 결과.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ImportDecision {
    /// record에 기록할 media type.
    pub media_type: MediaType,
    /// 저장 확장자.
    pub extension: SafeExtension,
    /// unknown type을 binary asset으로 바꿔 저장하면 `true`.
    pub fallback_to_binary: bool,
}

/// 에셋 import 정책.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AssetImportPolicy {
    max_file_size_bytes: u64,
    unknown_media_type: UnknownMediaTypePolicy,
    allowed: BTreeMap<MediaType, SafeExtension>,
    /// binary fallback media type(파싱 시 한 번 검증해 보관 — 프로덕션 경로 panic 없음).
    binary: MediaType,
}

impl AssetImportPolicy {
    /// `key: value` 한 줄 형식의 config 텍스트에서 정책을 읽습니다.
    pub fn from_config_str(text: &str) -> Result<AssetImportPolicy, PolicyConfigError> {
        let mut max: Option<u64> = None;
        let mut unknown: Option<UnknownMediaTypePolicy> = None;
        let mut allowed: BTreeMap<MediaType, SafeExtension> = BTreeMap::new();
        for raw in text.lines() {
            let line = raw.trim();
            if line.is_empty() || line.starts_with('#') {
                continue;
            }
            let Some((key, value)) = line.split_once(':') else {
                return Err(PolicyConfigError::UnknownKey {
                    key: line.to_string(),
                });
            };
            let value = value.trim();
            match key.trim() {
                "max_file_size_bytes" => {
                    let key = "max_file_size_bytes";
                    if max.is_some() {
                        return Err(PolicyConfigError::DuplicateKey { key });
                    }
                    let parsed = value.parse::<u64>().ok().filter(|v| *v >= 1).ok_or(
                        PolicyConfigError::InvalidValue {
                            key,
                            value: value.to_string(),
                        },
                    )?;
                    max = Some(parsed);
                }
                "unknown_media_type" => {
                    let key = "unknown_media_type";
                    if unknown.is_some() {
                        return Err(PolicyConfigError::DuplicateKey { key });
                    }
                    unknown = Some(match value {
                        "store_as_binary" => UnknownMediaTypePolicy::StoreAsBinary,
                        "reject" => UnknownMediaTypePolicy::Reject,
                        other => {
                            return Err(PolicyConfigError::InvalidValue {
                                key,
                                value: other.to_string(),
                            })
                        }
                    });
                }
                "media_type" => {
                    let invalid = || PolicyConfigError::InvalidValue {
                        key: "media_type",
                        value: value.to_string(),
                    };
                    let mut parts = value.split_whitespace();
                    let (Some(media), Some(ext), None) = (parts.next(), parts.next(), parts.next())
                    else {
                        return Err(invalid());
                    };
                    let media = MediaType::new(media).map_err(|_| invalid())?;
                    let ext = SafeExtension::new(ext).map_err(|_| invalid())?;
                    if allowed.contains_key(&media) {
                        return Err(PolicyConfigError::DuplicateMediaType {
                            media_type: media.to_string(),
                        });
                    }
                    allowed.insert(media, ext);
                }
                other => {
                    return Err(PolicyConfigError::UnknownKey {
                        key: other.to_string(),
                    })
                }
            }
        }
        if allowed.is_empty() {
            return Err(PolicyConfigError::MissingKey { key: "media_type" });
        }
        let binary =
            MediaType::new(BINARY_MEDIA_TYPE).map_err(|_| PolicyConfigError::InvalidValue {
                key: "unknown_media_type",
                value: BINARY_MEDIA_TYPE.to_string(),
            })?;
        Ok(AssetImportPolicy {
            binary,
            max_file_size_bytes: max.ok_or(PolicyConfigError::MissingKey {
                key: "max_file_size_bytes",
            })?,
            unknown_media_type: unknown.ok_or(PolicyConfigError::MissingKey {
                key: "unknown_media_type",
            })?,
            allowed,
        })
    }

    /// config 파일에서 정책을 읽습니다.
    pub fn from_config_file(path: &Path) -> Result<AssetImportPolicy, PolicyConfigError> {
        let text = std::fs::read_to_string(path).map_err(|e| PolicyConfigError::Io {
            message: format!("{}: {e}", path.display()),
        })?;
        AssetImportPolicy::from_config_str(&text)
    }

    /// 최대 단일 파일 크기(byte, 이 값까지 허용).
    pub fn max_file_size_bytes(&self) -> u64 {
        self.max_file_size_bytes
    }

    /// unknown media type 처리.
    pub fn unknown_media_type(&self) -> UnknownMediaTypePolicy {
        self.unknown_media_type
    }

    /// 허용 목록 media type의 저장 확장자.
    pub fn extension_for(&self, media_type: &MediaType) -> Option<&SafeExtension> {
        self.allowed.get(media_type)
    }

    /// 허용 media type 목록(정렬 순).
    pub fn allowed_media_types(&self) -> impl Iterator<Item = &MediaType> {
        self.allowed.keys()
    }

    /// 크기 판정(`size <= max`만 허용).
    pub fn check_size(&self, size: u64) -> Result<(), PolicyViolation> {
        if size > self.max_file_size_bytes {
            return Err(PolicyViolation::FileTooLarge {
                size,
                max: self.max_file_size_bytes,
            });
        }
        Ok(())
    }

    /// media type 판정.
    pub fn decide(&self, declared: &MediaType) -> Result<ImportDecision, PolicyViolation> {
        if let Some(extension) = self.allowed.get(declared) {
            return Ok(ImportDecision {
                media_type: declared.clone(),
                extension: extension.clone(),
                fallback_to_binary: false,
            });
        }
        match self.unknown_media_type {
            UnknownMediaTypePolicy::StoreAsBinary => Ok(ImportDecision {
                media_type: self.binary.clone(),
                extension: SafeExtension::binary(),
                fallback_to_binary: true,
            }),
            UnknownMediaTypePolicy::Reject => Err(PolicyViolation::MediaTypeNotAllowed {
                media_type: declared.clone(),
            }),
        }
    }

    /// 정책을 적용한 import 요청(판정된 media type·확장자, 최대 크기)을 만듭니다.
    ///
    /// 크기는 파일을 열 때 검사되므로 여기서는 media type만 거부될 수 있습니다.
    pub fn request(
        &self,
        source: impl Into<PathBuf>,
        declared: &MediaType,
    ) -> Result<ImportRequest, PolicyViolation> {
        let decision = self.decide(declared)?;
        Ok(ImportRequest::new(source, decision.media_type)
            .with_extension(decision.extension)
            .with_max_size(self.max_file_size_bytes))
    }
}
