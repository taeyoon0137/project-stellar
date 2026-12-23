//! `AssetRecord { content_hash, media_type, size, source_metadata }` (XIII.5.1).
//!
//! 한 에셋의 내용 주소(ADR-0004 content hash)와 해석 정보를 담습니다. 같은 content hash를
//! 여러 AssetId가 참조할 수 있으므로(XIII.5.3) AssetId는 record 밖의 key로 둡니다.
//!
//! # binary 형식 (canonical tagged record, R6)
//!
//! `u32` LE field 수 + tag 오름차순 field(`u32` LE tag, `u8` flags, 길이 프리픽스 payload).
//! payload는 각 값의 canonical 인코딩이며, 디코딩 시 payload 끝까지 정확히 소비해야 합니다.
//!
//! | tag | field | mandatory | payload |
//! |---|---|---|---|
//! | 1 | content hash | 예 | 길이 프리픽스 UTF-8 (`sha256:<hex>`, ADR-0004) |
//! | 2 | media type | 예 | 길이 프리픽스 UTF-8 (소문자 `type/subtype`) |
//! | 3 | size | 예 | `u64` LE (byte) |
//! | 4 | source metadata | 아니오 | 아래 nested record. `None`이면 field 생략 |
//!
//! source metadata nested record:
//!
//! | tag | field | mandatory | payload |
//! |---|---|---|---|
//! | 1 | location kind | 예 | `u8` (1 = 프로젝트 내부, 2 = 프로젝트 외부) |
//! | 2 | path | 예 | 길이 프리픽스 UTF-8 — 내부: project root 기준 `/` 상대 경로, 외부: 파일 이름만 |
//! | 3 | origin fingerprint | 예(외부 전용) | 길이 프리픽스 UTF-8 (`hmac-sha256:<key-id hex16>:<mac hex64>`). 내부 kind에는 금지 |
//!
//! # 원본 경로 기록 정책(privacy·이식성)
//!
//! record는 Git에 commit되므로 import한 사용자의 **절대 로컬 경로를 그대로 기록하지
//! 않습니다**(아키텍처 29.1 "clone·worktree·프로젝트 이동에서 재현 가능").
//! - 원본이 프로젝트 안에 있으면 project root 기준 상대 경로(`/` 구분)만 기록합니다.
//! - 프로젝트 밖이면 파일 이름과 출처 지문만 기록합니다. 지문은 프로젝트 밖에 둔 기기별 비밀
//!   key의 HMAC-SHA-256입니다([`crate::origin`]). key가 없는 사람은 지문으로 경로 추측(예:
//!   `/Users/<이름>/Downloads/<파일 이름>`)을 확인할 수 없습니다. 다만 key를 가진 같은 기기
//!   사용자는 확인할 수 있으므로 "경로를 복원할 수 없는 비가역 값"이 아니라 "key 없이 검증할 수
//!   없는 값"입니다. `Update from Source`(XIII.5.5)가 같은 기기에서 후보 경로가 같은 출처인지
//!   확인하는 데만 씁니다.
//!
//! # 엄격한 디코딩
//!
//! 절단·끝 잔여 bytes·tag 중복/역순·정의되지 않은 flags·unknown mandatory tag·필수 field
//! 누락·known tag의 mandatory flag 불일치·비canonical media type은 모두 거부합니다.
//!
//! # 전방 호환(unknown field) 정책 — R6 "보존"
//!
//! - unknown **mandatory** tag: 거부합니다(storage decoder와 같은 `UnknownMandatoryTag`).
//! - unknown **optional** tag: 조용히 버리지 않고 **보존**합니다([`PreservedFields`]).
//!   재기록 시 known field와 함께 tag 오름차순으로 payload를 그대로 다시 씁니다. 따라서
//!   미래 버전이 쓴 record를 이 버전이 decode → encode해도 bytes가 같습니다(결정론 유지).
//!   AssetRecord(최상위)와 SourceMetadata(nested) 모두 같은 정책입니다.
//! - 보존 field는 decode로만 생깁니다. 내용이 바뀌는 연산(import·Update from Source)은
//!   [`AssetRecord::new`]로 새 record를 만들며 이전 record의 보존 field를 이어받지 않습니다
//!   (다른 content에 대한 미래 field 값을 잘못 옮기지 않기 위함).
//! - known field의 정의되지 않은 **값**(예: source location kind 3)은 보존 대상이 아니며
//!   명시 오류로 거부합니다.

use std::fmt;
use std::path::{Component, Path, PathBuf};

use stellar_storage::canonical::decode::{CanonicalDecoder, DecodeError};
use stellar_storage::canonical::encode::{CanonicalEncoder, EncodeError, Field};
use stellar_storage::hash::{ContentHash, ParseContentHashError};

use crate::media_type::{MediaType, MediaTypeError};
use crate::origin::{
    OriginCheck, OriginFingerprint, OriginKey, OriginKeyError, OriginKeyProvider,
    ParseOriginFingerprintError,
};

/// AssetRecord field tag.
const TAG_CONTENT_HASH: u32 = 1;
const TAG_MEDIA_TYPE: u32 = 2;
const TAG_SIZE: u32 = 3;
const TAG_SOURCE_METADATA: u32 = 4;

/// SourceMetadata field tag.
const TAG_SOURCE_KIND: u32 = 1;
const TAG_SOURCE_PATH: u32 = 2;
const TAG_SOURCE_ORIGIN: u32 = 3;

/// SourceMetadata location kind 값.
const SOURCE_KIND_PROJECT: u8 = 1;
const SOURCE_KIND_EXTERNAL: u8 = 2;

/// known field의 (tag, mandatory flag).
const ASSET_RECORD_FIELDS: [(u32, bool); 4] = [
    (TAG_CONTENT_HASH, true),
    (TAG_MEDIA_TYPE, true),
    (TAG_SIZE, true),
    (TAG_SOURCE_METADATA, false),
];
const SOURCE_METADATA_FIELDS: [(u32, bool); 3] = [
    (TAG_SOURCE_KIND, true),
    (TAG_SOURCE_PATH, true),
    (TAG_SOURCE_ORIGIN, true),
];

/// field flags bit0: mandatory (storage canonical wire 형식과 같은 값, R6).
const FIELD_FLAG_MANDATORY: u8 = 0b0000_0001;

/// 보존한 unknown optional field 하나(R6 보존 정책).
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct PreservedField {
    tag: u32,
    payload: Vec<u8>,
}

impl PreservedField {
    /// field tag.
    pub fn tag(&self) -> u32 {
        self.tag
    }

    /// 해석하지 않은 payload bytes(입력 그대로).
    pub fn payload(&self) -> &[u8] {
        &self.payload
    }
}

/// record가 해석하지 못한 optional field 목록(tag 오름차순, 중복 없음).
///
/// decode로만 채워집니다. 공개 생성자는 빈 목록([`Default`])뿐이므로 known tag와 충돌하는
/// 보존 field를 만들 수 없습니다.
#[derive(Debug, Clone, Default, PartialEq, Eq, Hash)]
pub struct PreservedFields(Vec<PreservedField>);

impl PreservedFields {
    /// 보존 field가 없으면 `true`.
    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }

    /// 보존 field 수.
    pub fn len(&self) -> usize {
        self.0.len()
    }

    /// tag 오름차순 순회.
    pub fn iter(&self) -> std::slice::Iter<'_, PreservedField> {
        self.0.iter()
    }

    /// 재기록용 optional field.
    fn to_fields(&self) -> impl Iterator<Item = Field> + '_ {
        self.0.iter().map(|f| Field {
            tag: f.tag,
            mandatory: false,
            payload: f.payload.clone(),
        })
    }
}

/// 오류가 발생한 record 종류.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RecordKind {
    /// [`AssetRecord`] 최상위 record.
    AssetRecord,
    /// [`SourceMetadata`] nested record.
    SourceMetadata,
}

impl fmt::Display for RecordKind {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            RecordKind::AssetRecord => f.write_str("AssetRecord"),
            RecordKind::SourceMetadata => f.write_str("SourceMetadata"),
        }
    }
}

/// source metadata 형식 오류.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SourceMetadataError {
    /// 경로(또는 파일 이름)가 비어 있습니다.
    EmptyPath,
    /// 경로에 NUL 문자가 있습니다.
    ContainsNul,
    /// 프로젝트 상대 경로가 `/`로 시작합니다(절대 경로 기록 금지).
    AbsolutePath,
    /// 프로젝트 상대 경로에 빈 구성 요소·`.`·`..`가 있습니다.
    InvalidComponent {
        /// 위반 구성 요소.
        component: String,
    },
    /// 경로에 `\`가 있습니다(내부 구분자는 `/`만 사용, 아키텍처 19.2).
    Backslash,
    /// 외부 원본 파일 이름에 구분자가 있거나 `.`·`..`입니다.
    InvalidFileName {
        /// 위반 파일 이름.
        name: String,
    },
    /// 경로를 UTF-8로 표현할 수 없습니다(기록하지 않음).
    NonUtf8Path,
    /// 해석된 경로 입력이 절대 경로가 아닙니다.
    NotAbsolute,
    /// 해석된 경로 입력에 `.`·`..` 구성 요소가 남아 있습니다.
    NotNormalized,
    /// 경로 해석(canonicalize)에 실패했습니다.
    Resolve {
        /// I/O 오류 종류.
        kind: std::io::ErrorKind,
    },
    /// 프로젝트 내부 원본이어야 하는 경로가 symlink 등으로 프로젝트 밖으로 해석됩니다.
    OutsideProject,
    /// 외부 원본 출처 지문용 기기 key를 얻을 수 없습니다.
    OriginKey(OriginKeyError),
}

impl fmt::Display for SourceMetadataError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            SourceMetadataError::EmptyPath => f.write_str("source 경로가 비어 있습니다"),
            SourceMetadataError::ContainsNul => f.write_str("source 경로에 NUL 문자가 있습니다"),
            SourceMetadataError::AbsolutePath => {
                f.write_str("source 프로젝트 경로는 상대 경로여야 합니다")
            }
            SourceMetadataError::InvalidComponent { component } => write!(
                f,
                "source 프로젝트 경로에 허용되지 않는 구성 요소가 있습니다: {component:?}"
            ),
            SourceMetadataError::Backslash => f.write_str("source 경로 구분자는 '/'만 허용됩니다"),
            SourceMetadataError::InvalidFileName { name } => {
                write!(f, "source 파일 이름이 잘못되었습니다: {name:?}")
            }
            SourceMetadataError::NonUtf8Path => {
                f.write_str("source 경로를 UTF-8로 표현할 수 없습니다")
            }
            SourceMetadataError::NotAbsolute => {
                f.write_str("해석된 source·project 경로는 절대 경로여야 합니다")
            }
            SourceMetadataError::NotNormalized => {
                f.write_str("해석된 source·project 경로에 '.'·'..'가 남아 있습니다")
            }
            SourceMetadataError::Resolve { kind } => {
                write!(f, "source·project 경로를 해석할 수 없습니다: {kind}")
            }
            SourceMetadataError::OutsideProject => {
                f.write_str("프로젝트 내부 원본이 프로젝트 밖으로 해석됩니다")
            }
            SourceMetadataError::OriginKey(e) => write!(f, "출처 key를 쓸 수 없습니다: {e}"),
        }
    }
}

impl std::error::Error for SourceMetadataError {}

/// AssetRecord 인코딩·디코딩 실패.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum AssetRecordError {
    /// canonical 디코딩 실패(절단·잔여 bytes·tag 중복/역순·unknown mandatory tag 등).
    Decode(DecodeError),
    /// canonical 인코딩 실패.
    Encode(EncodeError),
    /// 필수 field가 없습니다.
    MissingField {
        /// field가 빠진 record.
        record: RecordKind,
        /// 누락된 tag.
        tag: u32,
    },
    /// known tag의 mandatory flag가 형식 정의와 다릅니다(비canonical).
    FlagMismatch {
        /// 위반이 발견된 record.
        record: RecordKind,
        /// 위반 tag.
        tag: u32,
        /// 입력에 기록된 mandatory flag.
        mandatory: bool,
    },
    /// content hash 문자열이 ADR-0004 형식이 아닙니다.
    InvalidContentHash(ParseContentHashError),
    /// 외부 원본 출처 지문 문자열 형식이 잘못되었습니다.
    InvalidOriginFingerprint(ParseOriginFingerprintError),
    /// media type 형식이 잘못되었습니다.
    InvalidMediaType(MediaTypeError),
    /// media type이 canonical(소문자) 형태가 아닙니다.
    NonCanonicalMediaType {
        /// 입력에 기록된 문자열.
        found: String,
    },
    /// source metadata 값이 잘못되었습니다.
    InvalidSourceMetadata(SourceMetadataError),
    /// source metadata location kind 값이 정의되지 않았습니다.
    InvalidSourceKind {
        /// 입력에 기록된 값.
        value: u8,
    },
    /// 현재 값 조합에서 금지된 field가 있습니다(예: 내부 kind의 origin fingerprint).
    UnexpectedField {
        /// 위반이 발견된 record.
        record: RecordKind,
        /// 위반 tag.
        tag: u32,
    },
}

impl fmt::Display for AssetRecordError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            AssetRecordError::Decode(e) => write!(f, "asset record 디코딩 실패: {e}"),
            AssetRecordError::Encode(e) => write!(f, "asset record 인코딩 실패: {e}"),
            AssetRecordError::MissingField { record, tag } => {
                write!(f, "{record}의 필수 field(tag {tag})가 없습니다")
            }
            AssetRecordError::FlagMismatch {
                record,
                tag,
                mandatory,
            } => write!(
                f,
                "{record} field(tag {tag})의 mandatory flag({mandatory})가 형식 정의와 다릅니다"
            ),
            AssetRecordError::InvalidContentHash(e) => {
                write!(f, "content hash 형식이 잘못되었습니다: {e}")
            }
            AssetRecordError::InvalidOriginFingerprint(e) => {
                write!(f, "출처 지문 형식이 잘못되었습니다: {e}")
            }
            AssetRecordError::InvalidMediaType(e) => {
                write!(f, "media type 형식이 잘못되었습니다: {e}")
            }
            AssetRecordError::NonCanonicalMediaType { found } => {
                write!(
                    f,
                    "media type이 canonical(소문자) 형태가 아닙니다: {found:?}"
                )
            }
            AssetRecordError::InvalidSourceMetadata(e) => {
                write!(f, "source metadata가 잘못되었습니다: {e}")
            }
            AssetRecordError::InvalidSourceKind { value } => {
                write!(
                    f,
                    "source metadata location kind 값이 잘못되었습니다: {value}"
                )
            }
            AssetRecordError::UnexpectedField { record, tag } => {
                write!(f, "{record}에 허용되지 않는 field(tag {tag})가 있습니다")
            }
        }
    }
}

impl std::error::Error for AssetRecordError {}

impl From<DecodeError> for AssetRecordError {
    fn from(e: DecodeError) -> AssetRecordError {
        AssetRecordError::Decode(e)
    }
}

impl From<EncodeError> for AssetRecordError {
    fn from(e: EncodeError) -> AssetRecordError {
        AssetRecordError::Encode(e)
    }
}

/// 원본 위치(경로 기록 정책은 모듈 문서 참조).
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub enum SourceLocation {
    /// 프로젝트 안의 원본 — project root 기준 `/` 구분 상대 경로.
    Project {
        /// 상대 경로(예: `images/logo.png`).
        relative_path: String,
    },
    /// 프로젝트 밖의 원본 — 파일 이름과 기기 key 출처 지문만 기록합니다.
    External {
        /// 원본 파일 이름(디렉터리 없음).
        file_name: String,
        /// [`OriginFingerprint::compute`] 값(기기별 key의 HMAC).
        origin: OriginFingerprint,
    },
}

/// 외부 원본 출처 정보(optional).
///
/// import 당시 원본 위치를 기록할 뿐이며, 외부 파일 변경을 자동 반영하지 않습니다
/// (`Update from Source`는 명시 실행, XIII.5.5). 절대 로컬 경로는 기록하지 않습니다.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct SourceMetadata {
    location: SourceLocation,
    preserved: PreservedFields,
}

impl SourceMetadata {
    /// 프로젝트 내부 원본(project root 기준 `/` 상대 경로)으로 만듭니다.
    ///
    /// 빈 경로·NUL·`\`·선행 `/`·빈 구성 요소·`.`·`..`를 거부합니다.
    pub fn project(
        relative_path: impl Into<String>,
    ) -> Result<SourceMetadata, SourceMetadataError> {
        let relative_path = relative_path.into();
        validate_relative_path(&relative_path)?;
        Ok(SourceMetadata {
            location: SourceLocation::Project { relative_path },
            preserved: PreservedFields::default(),
        })
    }

    /// 프로젝트 외부 원본(파일 이름 + 출처 지문)으로 만듭니다.
    pub fn external(
        file_name: impl Into<String>,
        origin: OriginFingerprint,
    ) -> Result<SourceMetadata, SourceMetadataError> {
        let file_name = file_name.into();
        validate_file_name(&file_name)?;
        Ok(SourceMetadata {
            location: SourceLocation::External { file_name, origin },
            preserved: PreservedFields::default(),
        })
    }

    /// 이미 해석된(절대·정규화) project root와 원본 경로로 만듭니다.
    ///
    /// 원본이 root 아래면 상대 경로를, 아니면 파일 이름과 출처 지문을 기록합니다. `keys`는
    /// 외부 원본일 때만 호출됩니다(파일 공급원이면 그때 key 파일을 만들 수 있음).
    pub fn from_resolved_paths(
        project_root: &Path,
        source: &Path,
        keys: &dyn OriginKeyProvider,
    ) -> Result<SourceMetadata, SourceMetadataError> {
        for path in [project_root, source] {
            if !path.is_absolute() {
                return Err(SourceMetadataError::NotAbsolute);
            }
            if path
                .components()
                .any(|c| matches!(c, Component::CurDir | Component::ParentDir))
            {
                return Err(SourceMetadataError::NotNormalized);
            }
        }
        match source.strip_prefix(project_root) {
            Ok(relative) => {
                let mut parts: Vec<&str> = Vec::new();
                for component in relative.components() {
                    let Component::Normal(part) = component else {
                        return Err(SourceMetadataError::NotNormalized);
                    };
                    parts.push(part.to_str().ok_or(SourceMetadataError::NonUtf8Path)?);
                }
                SourceMetadata::project(parts.join("/"))
            }
            Err(_) => {
                let name = source.file_name().ok_or(SourceMetadataError::EmptyPath)?;
                let name = name.to_str().ok_or(SourceMetadataError::NonUtf8Path)?;
                validate_file_name(name)?;
                let key = keys.origin_key().map_err(SourceMetadataError::OriginKey)?;
                SourceMetadata::external(name, OriginFingerprint::compute(&key, source))
            }
        }
    }

    /// project root와 원본 경로를 canonicalize(symlink 해석)한 뒤
    /// [`SourceMetadata::from_resolved_paths`]로 만듭니다.
    pub fn from_import_path(
        project_root: &Path,
        source: &Path,
        keys: &dyn OriginKeyProvider,
    ) -> Result<SourceMetadata, SourceMetadataError> {
        let resolve = |p: &Path| {
            std::fs::canonicalize(p).map_err(|e| SourceMetadataError::Resolve { kind: e.kind() })
        };
        SourceMetadata::from_resolved_paths(&resolve(project_root)?, &resolve(source)?, keys)
    }

    /// 원본 위치.
    pub fn location(&self) -> &SourceLocation {
        &self.location
    }

    /// 원본 파일 이름(표시용). 내부 경로는 마지막 구성 요소입니다.
    pub fn file_name(&self) -> &str {
        match &self.location {
            SourceLocation::Project { relative_path } => relative_path
                .rsplit('/')
                .next()
                .unwrap_or(relative_path.as_str()),
            SourceLocation::External { file_name, .. } => file_name,
        }
    }

    /// 내부 원본이면 project root 기준 실제 경로를 만듭니다. 외부면 `None`.
    pub fn project_path(&self, project_root: &Path) -> Option<PathBuf> {
        match &self.location {
            SourceLocation::Project { relative_path } => {
                let mut path = project_root.to_path_buf();
                for part in relative_path.split('/') {
                    path.push(part);
                }
                Some(path)
            }
            SourceLocation::External { .. } => None,
        }
    }

    /// 해석된 절대 경로가 기록된 외부 출처와 같은지 이 기기 key로 판정합니다.
    ///
    /// 다른 기기 key로 기록된 지문은 [`OriginCheck::ForeignKey`]입니다(확인 불가).
    pub fn check_external_origin(&self, key: &OriginKey, resolved_source: &Path) -> OriginCheck {
        match &self.location {
            SourceLocation::External { origin, .. } => origin.check(key, resolved_source),
            SourceLocation::Project { .. } => OriginCheck::NotExternal,
        }
    }

    /// [`SourceMetadata::check_external_origin`]이 [`OriginCheck::Matches`]인지.
    pub fn matches_external_origin(&self, key: &OriginKey, resolved_source: &Path) -> bool {
        self.check_external_origin(key, resolved_source) == OriginCheck::Matches
    }

    /// nested record payload bytes.
    fn encode_payload(&self) -> Result<Vec<u8>, AssetRecordError> {
        let (kind, path, origin) = match &self.location {
            SourceLocation::Project { relative_path } => {
                (SOURCE_KIND_PROJECT, relative_path.as_str(), None)
            }
            SourceLocation::External { file_name, origin } => {
                (SOURCE_KIND_EXTERNAL, file_name.as_str(), Some(origin))
            }
        };
        let mut fields = vec![
            Field {
                tag: TAG_SOURCE_KIND,
                mandatory: true,
                payload: vec![kind],
            },
            Field {
                tag: TAG_SOURCE_PATH,
                mandatory: true,
                payload: string_payload(path)?,
            },
        ];
        if let Some(origin) = origin {
            fields.push(Field {
                tag: TAG_SOURCE_ORIGIN,
                mandatory: true,
                payload: string_payload(&origin.to_string())?,
            });
        }
        fields.extend(self.preserved.to_fields());
        let mut enc = CanonicalEncoder::new();
        enc.put_fields(&fields)?;
        Ok(enc.into_bytes())
    }

    /// decode 시 보존한 unknown optional field(R6 보존 정책).
    pub fn preserved_fields(&self) -> &PreservedFields {
        &self.preserved
    }

    /// nested record payload를 끝까지 엄격히 디코딩합니다.
    fn decode_payload(payload: &[u8]) -> Result<SourceMetadata, AssetRecordError> {
        let mut dec = CanonicalDecoder::new(payload);
        let (fields, preserved) = take_record_fields(
            &mut dec,
            RecordKind::SourceMetadata,
            &SOURCE_METADATA_FIELDS,
        )?;
        dec.expect_end()?;
        let mut source = SourceMetadata::from_known_fields(&fields)?;
        source.preserved = preserved;
        Ok(source)
    }

    /// known field 값을 해석·검증합니다.
    fn from_known_fields(fields: &[Field]) -> Result<SourceMetadata, AssetRecordError> {
        let kind = RecordKind::SourceMetadata;

        let mut kind_dec = CanonicalDecoder::new(required_payload(fields, kind, TAG_SOURCE_KIND)?);
        let location_kind = kind_dec.take_u8()?;
        kind_dec.expect_end()?;
        let path = take_string_payload(required_payload(fields, kind, TAG_SOURCE_PATH)?)?;
        let origin = find_payload(fields, TAG_SOURCE_ORIGIN);

        match location_kind {
            SOURCE_KIND_PROJECT => {
                if origin.is_some() {
                    return Err(AssetRecordError::UnexpectedField {
                        record: kind,
                        tag: TAG_SOURCE_ORIGIN,
                    });
                }
                SourceMetadata::project(path).map_err(AssetRecordError::InvalidSourceMetadata)
            }
            SOURCE_KIND_EXTERNAL => {
                let origin = origin.ok_or(AssetRecordError::MissingField {
                    record: kind,
                    tag: TAG_SOURCE_ORIGIN,
                })?;
                let origin: OriginFingerprint = take_string_payload(origin)?
                    .parse()
                    .map_err(AssetRecordError::InvalidOriginFingerprint)?;
                SourceMetadata::external(path, origin)
                    .map_err(AssetRecordError::InvalidSourceMetadata)
            }
            value => Err(AssetRecordError::InvalidSourceKind { value }),
        }
    }
}

fn check_common(text: &str) -> Result<(), SourceMetadataError> {
    if text.is_empty() {
        return Err(SourceMetadataError::EmptyPath);
    }
    if text.contains('\0') {
        return Err(SourceMetadataError::ContainsNul);
    }
    if text.contains('\\') {
        return Err(SourceMetadataError::Backslash);
    }
    Ok(())
}

fn validate_relative_path(path: &str) -> Result<(), SourceMetadataError> {
    check_common(path)?;
    if path.starts_with('/') {
        return Err(SourceMetadataError::AbsolutePath);
    }
    for component in path.split('/') {
        if component.is_empty() || component == "." || component == ".." {
            return Err(SourceMetadataError::InvalidComponent {
                component: component.to_string(),
            });
        }
    }
    Ok(())
}

fn validate_file_name(name: &str) -> Result<(), SourceMetadataError> {
    check_common(name)?;
    if name.contains('/') || name == "." || name == ".." {
        return Err(SourceMetadataError::InvalidFileName {
            name: name.to_string(),
        });
    }
    Ok(())
}

/// 에셋 record.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct AssetRecord {
    /// 에셋 content hash (ADR-0004). `assets/` 저장 경로의 주소입니다.
    pub content_hash: ContentHash,
    /// media type.
    pub media_type: MediaType,
    /// content 크기(byte).
    pub size: u64,
    /// 외부 원본 출처 정보(optional).
    pub source_metadata: Option<SourceMetadata>,
    /// decode 시 보존한 unknown optional field(R6 보존 정책, decode로만 채워짐).
    preserved: PreservedFields,
}

impl AssetRecord {
    /// 보존 field 없이 새 record를 만듭니다(import·Update from Source 등 새 content).
    pub fn new(
        content_hash: ContentHash,
        media_type: MediaType,
        size: u64,
        source_metadata: Option<SourceMetadata>,
    ) -> AssetRecord {
        AssetRecord {
            content_hash,
            media_type,
            size,
            source_metadata,
            preserved: PreservedFields::default(),
        }
    }

    /// decode 시 보존한 unknown optional field(R6 보존 정책).
    pub fn preserved_fields(&self) -> &PreservedFields {
        &self.preserved
    }

    /// encoder 현재 위치에 record를 canonical 인코딩합니다.
    ///
    /// 보존 field는 known field와 함께 tag 오름차순으로 payload 그대로 다시 씁니다.
    pub fn encode_into(&self, enc: &mut CanonicalEncoder) -> Result<(), AssetRecordError> {
        let mut size = CanonicalEncoder::new();
        size.put_u64(self.size);
        let mut fields = vec![
            Field {
                tag: TAG_CONTENT_HASH,
                mandatory: true,
                payload: string_payload(&self.content_hash.to_string())?,
            },
            Field {
                tag: TAG_MEDIA_TYPE,
                mandatory: true,
                payload: string_payload(self.media_type.as_str())?,
            },
            Field {
                tag: TAG_SIZE,
                mandatory: true,
                payload: size.into_bytes(),
            },
        ];
        if let Some(source) = &self.source_metadata {
            fields.push(Field {
                tag: TAG_SOURCE_METADATA,
                mandatory: false,
                payload: source.encode_payload()?,
            });
        }
        fields.extend(self.preserved.to_fields());
        enc.put_fields(&fields)?;
        Ok(())
    }

    /// 단독 bytes로 인코딩합니다. 같은 record는 항상 같은 bytes를 만듭니다.
    pub fn encode(&self) -> Result<Vec<u8>, AssetRecordError> {
        let mut enc = CanonicalEncoder::new();
        self.encode_into(&mut enc)?;
        Ok(enc.into_bytes())
    }

    /// decoder 현재 위치에서 record 하나를 엄격히 디코딩합니다.
    ///
    /// record 뒤에 다른 값이 이어질 수 있으므로 끝 검사는 호출자가 합니다
    /// (단독 bytes는 [`AssetRecord::decode`]).
    pub fn decode_from(dec: &mut CanonicalDecoder<'_>) -> Result<AssetRecord, AssetRecordError> {
        let kind = RecordKind::AssetRecord;
        let (fields, preserved) = take_record_fields(dec, kind, &ASSET_RECORD_FIELDS)?;

        let hash_text = take_string_payload(required_payload(&fields, kind, TAG_CONTENT_HASH)?)?;
        let content_hash: ContentHash = hash_text
            .parse()
            .map_err(AssetRecordError::InvalidContentHash)?;

        let media_text = take_string_payload(required_payload(&fields, kind, TAG_MEDIA_TYPE)?)?;
        let media_type = MediaType::new(media_text).map_err(AssetRecordError::InvalidMediaType)?;
        if media_type.as_str() != media_text {
            return Err(AssetRecordError::NonCanonicalMediaType {
                found: media_text.to_string(),
            });
        }

        let mut size_dec = CanonicalDecoder::new(required_payload(&fields, kind, TAG_SIZE)?);
        let size = size_dec.take_u64()?;
        size_dec.expect_end()?;

        let source_metadata = match find_payload(&fields, TAG_SOURCE_METADATA) {
            Some(payload) => Some(SourceMetadata::decode_payload(payload)?),
            None => None,
        };

        Ok(AssetRecord {
            content_hash,
            media_type,
            size,
            source_metadata,
            preserved,
        })
    }

    /// 단독 bytes에서 record를 디코딩합니다. 끝에 남은 bytes가 있으면 거부합니다.
    pub fn decode(bytes: &[u8]) -> Result<AssetRecord, AssetRecordError> {
        let mut dec = CanonicalDecoder::new(bytes);
        let record = AssetRecord::decode_from(&mut dec)?;
        dec.expect_end()?;
        Ok(record)
    }
}

/// 문자열 값의 canonical payload(`u32` LE 길이 프리픽스 + UTF-8).
fn string_payload(value: &str) -> Result<Vec<u8>, EncodeError> {
    let mut enc = CanonicalEncoder::new();
    enc.put_string(value)?;
    Ok(enc.into_bytes())
}

/// 문자열 payload를 끝까지 정확히 읽습니다.
fn take_string_payload(payload: &[u8]) -> Result<&str, DecodeError> {
    let mut dec = CanonicalDecoder::new(payload);
    let value = dec.take_string()?;
    dec.expect_end()?;
    Ok(value)
}

/// record를 읽어 known field와 보존할 unknown optional field로 나눕니다(R6 보존 정책).
///
/// wire 형식·구조 검사는 storage [`CanonicalDecoder::take_fields`]와 같습니다(같은 순서로
/// `InvalidFlags`·`DuplicateTag`·`MisorderedTag`·`UnknownMandatoryTag`를 냅니다). storage
/// decoder는 unknown optional field를 버리므로 보존을 위해 같은 규칙을 여기서 읽습니다
/// (`record_reader_agrees_with_storage_take_fields` 테스트로 일치를 고정). 구조 검사를
/// 통과한 뒤 known tag의 mandatory flag가 형식 정의와 같은지 검사합니다.
fn take_record_fields(
    dec: &mut CanonicalDecoder<'_>,
    record: RecordKind,
    specs: &[(u32, bool)],
) -> Result<(Vec<Field>, PreservedFields), AssetRecordError> {
    let count = dec.take_u32()?;
    let mut known: Vec<Field> = Vec::new();
    let mut preserved: Vec<PreservedField> = Vec::new();
    let mut last_tag: Option<u32> = None;
    for _ in 0..count {
        let tag = dec.take_u32()?;
        let flags = dec.take_u8()?;
        if flags & !FIELD_FLAG_MANDATORY != 0 {
            return Err(DecodeError::InvalidFlags { value: flags }.into());
        }
        let mandatory = flags & FIELD_FLAG_MANDATORY != 0;
        let payload = dec.take_bytes()?.to_vec();
        if let Some(last) = last_tag {
            match tag.cmp(&last) {
                std::cmp::Ordering::Equal => return Err(DecodeError::DuplicateTag { tag }.into()),
                std::cmp::Ordering::Less => return Err(DecodeError::MisorderedTag { tag }.into()),
                std::cmp::Ordering::Greater => {}
            }
        }
        last_tag = Some(tag);
        if specs.iter().any(|(known_tag, _)| *known_tag == tag) {
            known.push(Field {
                tag,
                mandatory,
                payload,
            });
        } else if mandatory {
            return Err(DecodeError::UnknownMandatoryTag { tag }.into());
        } else {
            preserved.push(PreservedField { tag, payload });
        }
    }
    for field in &known {
        let expected = specs
            .iter()
            .find(|(tag, _)| *tag == field.tag)
            .map(|(_, mandatory)| *mandatory);
        if expected != Some(field.mandatory) {
            return Err(AssetRecordError::FlagMismatch {
                record,
                tag: field.tag,
                mandatory: field.mandatory,
            });
        }
    }
    Ok((known, PreservedFields(preserved)))
}

fn find_payload(fields: &[Field], tag: u32) -> Option<&[u8]> {
    fields
        .iter()
        .find(|f| f.tag == tag)
        .map(|f| f.payload.as_slice())
}

fn required_payload(
    fields: &[Field],
    record: RecordKind,
    tag: u32,
) -> Result<&[u8], AssetRecordError> {
    find_payload(fields, tag).ok_or(AssetRecordError::MissingField { record, tag })
}
