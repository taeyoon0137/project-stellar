//! Project Font import와 record (XIII.6.1).
//!
//! 프로젝트 폰트는 일반 에셋처럼 `AssetStore`(XIII.5.2)로 프로젝트 안에 복사하고, 그 content
//! hash를 폰트 파일 hash로 씁니다. [`ProjectFontRecord`]는 에셋 id, 폰트 파일 hash, container
//! 형식, face 수와 face별 이름, 사용자 입력 라이선스 metadata를 기록합니다.
//!
//! # import 순서
//!
//! 1. 원본 header를 probe해 폰트가 아니면 **아무 것도 쓰기 전에** 거부합니다.
//! 2. probe한 형식의 media type이 import 정책(`config/asset-import.yaml`) 허용 목록에 있어야
//!    합니다. 폰트를 binary asset으로 대체 저장하지 않습니다.
//! 3. `AssetStore::import_file`로 streaming hash·복사합니다(dedup·atomic write 포함).
//! 4. 저장된 content 파일을 다시 probe합니다. content 파일은 hash로 검증된 bytes이므로 face 수와
//!    이름은 이 결과를 씁니다. 1과 형식이 다르면(복사 도중 원본 교체) 거부합니다. 이때 이미 쓴
//!    content는 어떤 record도 참조하지 않으므로 asset GC(XIII.5.6)가 회수합니다.
//! 5. 호출자가 넘긴 글꼴 검사([`FontFaceCheck`], ADR-0160)로 저장된 content의 모든 face를 검사합니다. worker 정책이면
//!    shaping parser(face 로드·cmap·shaping·외곽선)를 worker process에서 실행하고, 실패하면 record를 만들지 않습니다
//!    (content는 4와 같이 asset GC가 회수). in-process 정책([`super::check::InProcessFonts`])은 검사하지 않습니다.
//!
//! # binary 형식 (canonical tagged record, R6)
//!
//! | tag | field | mandatory | payload |
//! |---|---|---|---|
//! | 1 | asset id | 예 | 16 bytes raw |
//! | 2 | font file hash | 예 | 길이 프리픽스 UTF-8 `sha256:<hex>` |
//! | 3 | container 형식 | 예 | `u8` ([`FontFileFormat::tag`]) |
//! | 4 | faces | 예 | `u32` LE 개수 + face마다 nested record(1 family, 2 subfamily, 3 PostScript — 모두 optional 문자열) |
//! | 5 | 라이선스 metadata | 아니오 | nested record(1 이름, 2 URL, 3 저작권, 4 메모 — optional 문자열, 5 라이선스·임베딩 상태 — optional `u8` [`FontLicenseState::tag`], `Unknown`이면 생략). 비어 있으면 생략 |
//!
//! decode는 절단·잔여 bytes·tag 중복/역순·unknown mandatory tag·known tag의 mandatory flag
//! 불일치·필수 field 누락·형식과 맞지 않는 face 수·알 수 없는 라이선스 상태 tag·비canonical 값(빈
//! 문자열, 빈 라이선스 record, 명시적 `Unknown` 상태)을 거부합니다. unknown optional field는
//! 무시합니다(R6 허용 정책). 상태 field를 모르는 이전 reader는 상태를 `Unknown`으로 읽으므로 판정이
//! 생기지 않는 쪽으로만 호환됩니다.
//!
//! # 라이선스·임베딩 상태 (XIII.6.6)
//!
//! import는 호출자가 넘긴 라이선스 입력(상태 포함)을 그대로 기록하고 상태를 스스로 정하지 않습니다.
//! 폰트 파일의 OS/2 `fsType` 선언은 [`ImportedProjectFont::embedding`]으로 함께 돌려주지만 참고
//! 정보이며 상태를 바꾸지 않습니다. 상태 변경은
//! [`ProjectFontRecord::change_license_state`]([`FontLicenseState::transition`] 규칙)로만 합니다.

use std::fmt;
use std::fs::File;
use std::io::ErrorKind;
use std::path::Path;

use stellar_assets::id::AssetId;
use stellar_assets::media_type::{MediaType, MediaTypeError};
use stellar_assets::policy::{AssetImportPolicy, PolicyViolation};
use stellar_assets::store::{AssetStore, ImportError, ImportedAsset};
use stellar_storage::canonical::decode::{CanonicalDecoder, DecodeError};
use stellar_storage::canonical::encode::{CanonicalEncoder, EncodeError, Field};
use stellar_text::font::{FontFaceRef, FontFileHash, FontSource, ParseFontFileHashError};
use stellar_text::registry::{FontFaceKey, FontHandle, FontRegistry, FontRegistryError};

use super::check::{FontCheckFailure, FontFaceCheck};
use super::license::{
    validate_license_field, FontLicenseInfo, FontLicenseState, LicenseChangeOrigin, LicenseField,
    LicenseFieldError, LicenseTransitionError,
};
use super::sfnt::{
    read_font_file, validate_face_name, EmbeddingPermissions, FaceNameError, FontFaceNames,
    FontFileFormat, FontFileInfo, FontParseError, MAX_FACES_PER_FILE,
};

const TAG_ASSET_ID: u32 = 1;
const TAG_FILE_HASH: u32 = 2;
const TAG_FORMAT: u32 = 3;
const TAG_FACES: u32 = 4;
const TAG_LICENSE: u32 = 5;

/// 최상위 known field의 (tag, mandatory).
const RECORD_FIELDS: [(u32, bool); 5] = [
    (TAG_ASSET_ID, true),
    (TAG_FILE_HASH, true),
    (TAG_FORMAT, true),
    (TAG_FACES, true),
    (TAG_LICENSE, false),
];

const FACE_FAMILY: u32 = 1;
const FACE_SUBFAMILY: u32 = 2;
const FACE_POSTSCRIPT: u32 = 3;
const FACE_FIELDS: [(u32, bool); 3] = [
    (FACE_FAMILY, false),
    (FACE_SUBFAMILY, false),
    (FACE_POSTSCRIPT, false),
];

/// 라이선스 nested record의 (tag, field).
const LICENSE_TEXT_FIELDS: [(u32, LicenseField); 4] = [
    (1, LicenseField::Name),
    (2, LicenseField::Url),
    (3, LicenseField::Copyright),
    (4, LicenseField::Notes),
];
/// 라이선스 nested record의 상태 field tag (XIII.6.6).
const LICENSE_STATE: u32 = 5;

/// record 생성·인코딩·디코딩 실패.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ProjectFontRecordError {
    /// canonical 인코딩 실패.
    Encode(EncodeError),
    /// canonical 디코딩 실패.
    Decode(DecodeError),
    /// 필수 field가 없습니다.
    MissingField {
        /// 누락 tag.
        tag: u32,
    },
    /// known tag의 mandatory flag가 형식과 다릅니다.
    MandatoryFlagMismatch {
        /// 문제 tag.
        tag: u32,
    },
    /// 폰트 파일 hash 문자열이 잘못되었습니다.
    InvalidFileHash(ParseFontFileHashError),
    /// 알 수 없는 container 형식 tag입니다.
    UnknownFormat {
        /// 입력 tag.
        tag: u8,
    },
    /// face 수가 형식에 맞지 않거나 범위(1..=[`MAX_FACES_PER_FILE`]) 밖입니다.
    FaceCount {
        /// container 형식.
        format: FontFileFormat,
        /// face 수.
        count: u64,
    },
    /// face 이름 값이 잘못되었습니다.
    InvalidFaceName(FaceNameError),
    /// 라이선스 field 값이 잘못되었습니다.
    InvalidLicense(LicenseFieldError),
    /// 알 수 없는 라이선스·임베딩 상태 tag입니다.
    UnknownLicenseState {
        /// 입력 tag.
        tag: u8,
    },
    /// canonical이 아닌 표현입니다(같은 값의 다른 bytes).
    NonCanonical {
        /// 위반 규칙.
        reason: &'static str,
    },
}

impl fmt::Display for ProjectFontRecordError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            ProjectFontRecordError::Encode(e) => write!(f, "프로젝트 폰트 record 인코딩 실패: {e}"),
            ProjectFontRecordError::Decode(e) => write!(f, "프로젝트 폰트 record 디코딩 실패: {e}"),
            ProjectFontRecordError::MissingField { tag } => {
                write!(f, "프로젝트 폰트 record 필수 field {tag}가 없습니다")
            }
            ProjectFontRecordError::MandatoryFlagMismatch { tag } => {
                write!(
                    f,
                    "프로젝트 폰트 record field {tag}의 mandatory flag가 다릅니다"
                )
            }
            ProjectFontRecordError::InvalidFileHash(e) => {
                write!(f, "프로젝트 폰트 파일 hash가 잘못되었습니다: {e}")
            }
            ProjectFontRecordError::UnknownFormat { tag } => {
                write!(f, "알 수 없는 폰트 container 형식 tag입니다: {tag}")
            }
            ProjectFontRecordError::FaceCount { format, count } => {
                write!(f, "{format} 형식에 맞지 않는 face 수입니다: {count}")
            }
            ProjectFontRecordError::InvalidFaceName(e) => write!(f, "{e}"),
            ProjectFontRecordError::InvalidLicense(e) => write!(f, "{e}"),
            ProjectFontRecordError::UnknownLicenseState { tag } => {
                write!(f, "알 수 없는 폰트 라이선스 상태 tag입니다: {tag}")
            }
            ProjectFontRecordError::NonCanonical { reason } => {
                write!(f, "프로젝트 폰트 record가 canonical이 아닙니다: {reason}")
            }
        }
    }
}

impl std::error::Error for ProjectFontRecordError {}

impl From<EncodeError> for ProjectFontRecordError {
    fn from(e: EncodeError) -> ProjectFontRecordError {
        ProjectFontRecordError::Encode(e)
    }
}

impl From<DecodeError> for ProjectFontRecordError {
    fn from(e: DecodeError) -> ProjectFontRecordError {
        ProjectFontRecordError::Decode(e)
    }
}

/// 프로젝트 폰트 record (XIII.6.1).
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct ProjectFontRecord {
    asset_id: AssetId,
    file_hash: FontFileHash,
    format: FontFileFormat,
    faces: Vec<FontFaceNames>,
    license: FontLicenseInfo,
}

impl ProjectFontRecord {
    /// record를 만듭니다. `faces`의 index가 face index이고, 길이가 face 수입니다.
    pub fn new(
        asset_id: AssetId,
        file_hash: FontFileHash,
        format: FontFileFormat,
        faces: Vec<FontFaceNames>,
        license: FontLicenseInfo,
    ) -> Result<ProjectFontRecord, ProjectFontRecordError> {
        check_face_count(format, faces.len() as u64)?;
        Ok(ProjectFontRecord {
            asset_id,
            file_hash,
            format,
            faces,
            license,
        })
    }

    /// 폰트 파일 content를 담은 에셋 id.
    pub fn asset_id(&self) -> AssetId {
        self.asset_id
    }

    /// 폰트 파일 hash(= 에셋 content hash).
    pub fn file_hash(&self) -> FontFileHash {
        self.file_hash
    }

    /// container 형식.
    pub fn format(&self) -> FontFileFormat {
        self.format
    }

    /// face 수.
    pub fn face_count(&self) -> u32 {
        // 생성 경로상 MAX_FACES_PER_FILE 이하입니다.
        u32::try_from(self.faces.len()).unwrap_or(u32::MAX)
    }

    /// face별 이름(index = face index).
    pub fn faces(&self) -> &[FontFaceNames] {
        &self.faces
    }

    /// face 하나의 이름.
    pub fn face_names(&self, face_index: u32) -> Option<&FontFaceNames> {
        self.faces.get(face_index as usize)
    }

    /// face 하나의 참조(source = Project, variation 없음).
    pub fn face_ref(&self, face_index: u32) -> Option<FontFaceRef> {
        (face_index < self.face_count())
            .then(|| FontFaceRef::new(FontSource::Project, self.file_hash, face_index, Vec::new()))
    }

    /// catalog의 asset id/hash와 저장 객체의 실제 bytes를 검증한 뒤 shaping용 기본 face를 엽니다.
    /// 요청한 face의 axes는 style과 합쳐 shaping할 때 적용합니다.
    ///
    /// 앱 process가 bytes를 shaping parser로 열기 전에 `check`(ADR-0160)를 거칩니다. 검사가 실패하면 열지 않습니다.
    pub fn load_face(
        &self,
        reference: &FontFaceRef,
        catalog: &stellar_assets::catalog::AssetCatalog,
        store: &AssetStore,
        policy: &AssetImportPolicy,
        check: &dyn FontFaceCheck,
    ) -> Result<stellar_text::shaping::FontFace, ProjectFaceError> {
        if reference.source() != FontSource::Project
            || reference.file_hash() != self.file_hash
            || reference.face_index() >= self.face_count()
        {
            return Err(ProjectFaceError::ReferenceMismatch);
        }
        let asset = catalog
            .get(&self.asset_id)
            .ok_or(ProjectFaceError::MissingAsset)?;
        if asset.content_hash.digest() != self.file_hash.sha256_digest()
            || asset.media_type.as_str() != self.format.media_type()
        {
            return Err(ProjectFaceError::ReferenceMismatch);
        }
        let bytes = store
            .read_content(
                &asset.content_hash,
                asset.size,
                policy.max_file_size_bytes(),
            )
            .map_err(ProjectFaceError::Store)?
            .ok_or(ProjectFaceError::MissingAsset)?;
        check
            .check(&bytes, reference.face_index())
            .map_err(ProjectFaceError::Check)?;
        stellar_text::shaping::FontFace::from_bytes(bytes, reference.face_index())
            .map_err(ProjectFaceError::Font)
    }

    /// 모든 face 참조(face index 오름차순).
    pub fn face_refs(&self) -> impl Iterator<Item = FontFaceRef> + '_ {
        (0..self.face_count())
            .map(|i| FontFaceRef::new(FontSource::Project, self.file_hash, i, Vec::new()))
    }

    /// 모든 face를 `FontSource::Project`로 registry에 등록합니다. handle은 face index 순서입니다.
    ///
    /// 같은 hash+index가 이미 있으면 registry가 기존 handle을 돌려줍니다(X.8.2 dedup).
    pub fn register_faces<R: FontRegistry + ?Sized>(
        &self,
        registry: &mut R,
    ) -> Result<Vec<FontHandle>, FontRegistryError> {
        (0..self.face_count())
            .map(|i| registry.register(FontSource::Project, FontFaceKey::new(self.file_hash, i)))
            .collect()
    }

    /// 사용자 입력 라이선스 metadata.
    pub fn license(&self) -> &FontLicenseInfo {
        &self.license
    }

    /// 라이선스 metadata를 바꿉니다(사용자 편집).
    pub fn set_license(&mut self, license: FontLicenseInfo) {
        self.license = license;
    }

    /// 라이선스·임베딩 상태 (XIII.6.6).
    pub fn license_state(&self) -> FontLicenseState {
        self.license.state()
    }

    /// 라이선스·임베딩 상태를 바꿉니다. 자동 경로는 `Unknown`으로만 바꿀 수 있습니다.
    pub fn change_license_state(
        &mut self,
        to: FontLicenseState,
        origin: LicenseChangeOrigin,
    ) -> Result<(), LicenseTransitionError> {
        self.license.change_state(to, origin)
    }

    /// canonical bytes.
    pub fn encode(&self) -> Result<Vec<u8>, ProjectFontRecordError> {
        let mut asset_id = CanonicalEncoder::new();
        self.asset_id.encode_into(&mut asset_id);
        let mut format = CanonicalEncoder::new();
        format.put_u8(self.format.tag());
        let mut faces = CanonicalEncoder::new();
        faces.put_u32(self.face_count());
        for names in &self.faces {
            let fields: Vec<Field> = [
                (FACE_FAMILY, names.family()),
                (FACE_SUBFAMILY, names.subfamily()),
                (FACE_POSTSCRIPT, names.postscript()),
            ]
            .into_iter()
            .filter_map(|(tag, value)| value.map(|v| (tag, v)))
            .map(|(tag, value)| optional_string(tag, value))
            .collect::<Result<_, _>>()?;
            faces.put_fields(&fields)?;
        }
        let mut fields = vec![
            Field {
                tag: TAG_ASSET_ID,
                mandatory: true,
                payload: asset_id.into_bytes(),
            },
            Field {
                tag: TAG_FILE_HASH,
                mandatory: true,
                payload: string_payload(&self.file_hash.to_string())?,
            },
            Field {
                tag: TAG_FORMAT,
                mandatory: true,
                payload: format.into_bytes(),
            },
            Field {
                tag: TAG_FACES,
                mandatory: true,
                payload: faces.into_bytes(),
            },
        ];
        if !self.license.is_empty() {
            fields.push(Field {
                tag: TAG_LICENSE,
                mandatory: false,
                payload: encode_license(&self.license)?,
            });
        }
        let mut enc = CanonicalEncoder::new();
        enc.put_fields(&fields)?;
        Ok(enc.into_bytes())
    }

    /// canonical bytes에서 복원합니다. 끝에 남은 bytes가 있으면 거부합니다.
    pub fn decode(bytes: &[u8]) -> Result<ProjectFontRecord, ProjectFontRecordError> {
        let mut dec = CanonicalDecoder::new(bytes);
        let fields = take_known_fields(&mut dec, &RECORD_FIELDS)?;
        dec.expect_end()?;

        let mut asset_dec = CanonicalDecoder::new(required(&fields, TAG_ASSET_ID)?);
        let asset_id = AssetId::decode_from(&mut asset_dec)?;
        asset_dec.expect_end()?;

        let hash_text = take_string_payload(required(&fields, TAG_FILE_HASH)?)?;
        let file_hash: FontFileHash = hash_text
            .parse()
            .map_err(ProjectFontRecordError::InvalidFileHash)?;

        let mut format_dec = CanonicalDecoder::new(required(&fields, TAG_FORMAT)?);
        let tag = format_dec.take_u8()?;
        format_dec.expect_end()?;
        let format =
            FontFileFormat::from_tag(tag).ok_or(ProjectFontRecordError::UnknownFormat { tag })?;

        let mut faces_dec = CanonicalDecoder::new(required(&fields, TAG_FACES)?);
        let count = faces_dec.take_u32()?;
        check_face_count(format, u64::from(count))?;
        let mut faces = Vec::with_capacity(count as usize);
        for _ in 0..count {
            let face_fields = take_known_fields(&mut faces_dec, &FACE_FIELDS)?;
            let text = |tag| -> Result<Option<String>, ProjectFontRecordError> {
                find(&face_fields, tag)
                    .map(|payload| {
                        let value = take_string_payload(payload)?;
                        validate_face_name(value)
                            .map_err(ProjectFontRecordError::InvalidFaceName)?;
                        Ok(value.to_string())
                    })
                    .transpose()
            };
            faces.push(
                FontFaceNames::new(
                    text(FACE_FAMILY)?,
                    text(FACE_SUBFAMILY)?,
                    text(FACE_POSTSCRIPT)?,
                )
                .map_err(ProjectFontRecordError::InvalidFaceName)?,
            );
        }
        faces_dec.expect_end()?;

        let license = match find(&fields, TAG_LICENSE) {
            Some(payload) => decode_license(payload)?,
            None => FontLicenseInfo::new(),
        };

        Ok(ProjectFontRecord {
            asset_id,
            file_hash,
            format,
            faces,
            license,
        })
    }
}

fn check_face_count(format: FontFileFormat, count: u64) -> Result<(), ProjectFontRecordError> {
    let valid = if format.is_single_face() {
        count == 1
    } else {
        (1..=u64::from(MAX_FACES_PER_FILE)).contains(&count)
    };
    if valid {
        Ok(())
    } else {
        Err(ProjectFontRecordError::FaceCount { format, count })
    }
}

fn string_payload(value: &str) -> Result<Vec<u8>, EncodeError> {
    let mut enc = CanonicalEncoder::new();
    enc.put_string(value)?;
    Ok(enc.into_bytes())
}

fn optional_string(tag: u32, value: &str) -> Result<Field, EncodeError> {
    Ok(Field {
        tag,
        mandatory: false,
        payload: string_payload(value)?,
    })
}

fn take_string_payload(payload: &[u8]) -> Result<&str, ProjectFontRecordError> {
    let mut dec = CanonicalDecoder::new(payload);
    let value = dec.take_string()?;
    dec.expect_end()?;
    Ok(value)
}

/// known field만 읽고 mandatory flag를 검사합니다. unknown optional field는 무시합니다.
fn take_known_fields(
    dec: &mut CanonicalDecoder<'_>,
    known: &[(u32, bool)],
) -> Result<Vec<Field>, ProjectFontRecordError> {
    let tags: Vec<u32> = known.iter().map(|(tag, _)| *tag).collect();
    let fields = dec.take_fields(&tags)?;
    for field in &fields {
        let expected = known
            .iter()
            .find(|(tag, _)| *tag == field.tag)
            .map(|(_, mandatory)| *mandatory);
        if expected != Some(field.mandatory) {
            return Err(ProjectFontRecordError::MandatoryFlagMismatch { tag: field.tag });
        }
    }
    Ok(fields)
}

fn find(fields: &[Field], tag: u32) -> Option<&[u8]> {
    fields
        .iter()
        .find(|f| f.tag == tag)
        .map(|f| f.payload.as_slice())
}

fn required(fields: &[Field], tag: u32) -> Result<&[u8], ProjectFontRecordError> {
    find(fields, tag).ok_or(ProjectFontRecordError::MissingField { tag })
}

fn encode_license(license: &FontLicenseInfo) -> Result<Vec<u8>, ProjectFontRecordError> {
    let mut fields: Vec<Field> = LICENSE_TEXT_FIELDS
        .iter()
        .filter_map(|(tag, field)| license.get(*field).map(|v| (*tag, v)))
        .map(|(tag, value)| optional_string(tag, value))
        .collect::<Result<_, _>>()?;
    if license.state() != FontLicenseState::Unknown {
        fields.push(Field {
            tag: LICENSE_STATE,
            mandatory: false,
            payload: vec![license.state().tag()],
        });
    }
    let mut enc = CanonicalEncoder::new();
    enc.put_fields(&fields)?;
    Ok(enc.into_bytes())
}

fn decode_license(payload: &[u8]) -> Result<FontLicenseInfo, ProjectFontRecordError> {
    let known: Vec<(u32, bool)> = LICENSE_TEXT_FIELDS
        .iter()
        .map(|(tag, _)| (*tag, false))
        .chain([(LICENSE_STATE, false)])
        .collect();
    let mut dec = CanonicalDecoder::new(payload);
    let fields = take_known_fields(&mut dec, &known)?;
    dec.expect_end()?;
    let mut license = FontLicenseInfo::new();
    for (tag, field) in LICENSE_TEXT_FIELDS {
        if let Some(payload) = find(&fields, tag) {
            let value = take_string_payload(payload)?;
            validate_license_field(field, value).map_err(ProjectFontRecordError::InvalidLicense)?;
            license
                .set(field, Some(value.to_string()))
                .map_err(ProjectFontRecordError::InvalidLicense)?;
        }
    }
    if let Some(payload) = find(&fields, LICENSE_STATE) {
        let mut state_dec = CanonicalDecoder::new(payload);
        let tag = state_dec.take_u8()?;
        state_dec.expect_end()?;
        let state = FontLicenseState::from_tag(tag)
            .ok_or(ProjectFontRecordError::UnknownLicenseState { tag })?;
        if state == FontLicenseState::Unknown {
            return Err(ProjectFontRecordError::NonCanonical {
                reason: "Unknown 라이선스 상태는 field를 생략해야 합니다",
            });
        }
        // 저장된 값은 이전에 기록된 결정을 복원하는 것이므로 새 판정이 아닙니다.
        license
            .change_state(state, LicenseChangeOrigin::User)
            .map_err(|_| ProjectFontRecordError::UnknownLicenseState { tag })?;
    }
    if license.is_empty() {
        return Err(ProjectFontRecordError::NonCanonical {
            reason: "빈 라이선스 record는 field를 생략해야 합니다",
        });
    }
    Ok(license)
}

/// Project Font import 실패.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ProjectFontImportError {
    /// 원본을 열거나 읽을 수 없습니다.
    Source {
        /// I/O 오류 종류.
        kind: ErrorKind,
        /// 원인 메시지.
        message: String,
    },
    /// 원본이 일반 파일이 아닙니다.
    NotAFile,
    /// 원본이 지원하는 폰트 container가 아닙니다. 아무 것도 쓰지 않았습니다.
    NotAFont(FontParseError),
    /// media type 생성 실패(발생하지 않아야 함).
    MediaType(MediaTypeError),
    /// 폰트 media type이 import 정책 허용 목록에 없습니다. 아무 것도 쓰지 않았습니다.
    MediaTypeNotAllowed {
        /// probe한 형식의 media type.
        media_type: MediaType,
    },
    /// import 정책 위반.
    Policy(PolicyViolation),
    /// 에셋 import 실패.
    Import(ImportError),
    /// 저장된 content 파일을 다시 probe하지 못했습니다.
    StoredContent(FontParseError),
    /// probe 뒤 복사 전에 원본 형식이 바뀌었습니다.
    SourceChanged {
        /// 처음 probe한 형식.
        probed: FontFileFormat,
        /// 저장된 content의 형식.
        stored: FontFileFormat,
    },
    /// record 생성 실패.
    Record(ProjectFontRecordError),
    /// 저장된 content의 face가 글꼴 검사(ADR-0160)를 통과하지 못했습니다. record를 만들지 않았습니다.
    FaceCheck {
        /// 검사한 face index.
        face_index: u32,
        /// 실패.
        failure: FontCheckFailure,
    },
}

impl fmt::Display for ProjectFontImportError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            ProjectFontImportError::Source { message, .. } => {
                write!(f, "폰트 원본을 읽을 수 없습니다: {message}")
            }
            ProjectFontImportError::NotAFile => f.write_str("폰트 원본이 일반 파일이 아닙니다"),
            ProjectFontImportError::NotAFont(e) => write!(f, "지원하는 폰트 파일이 아닙니다: {e}"),
            ProjectFontImportError::MediaType(e) => write!(f, "{e}"),
            ProjectFontImportError::MediaTypeNotAllowed { media_type } => {
                write!(f, "폰트 media type이 import 정책에 없습니다: {media_type}")
            }
            ProjectFontImportError::Policy(e) => write!(f, "{e}"),
            ProjectFontImportError::Import(e) => write!(f, "{e}"),
            ProjectFontImportError::StoredContent(e) => {
                write!(f, "저장된 폰트 content를 읽을 수 없습니다: {e}")
            }
            ProjectFontImportError::SourceChanged { probed, stored } => write!(
                f,
                "import 도중 폰트 원본이 바뀌었습니다: {probed} → {stored}"
            ),
            ProjectFontImportError::Record(e) => write!(f, "{e}"),
            ProjectFontImportError::FaceCheck {
                face_index,
                failure,
            } => write!(f, "폰트 face {face_index}: {failure}"),
        }
    }
}

impl std::error::Error for ProjectFontImportError {}

/// 프로젝트 font 해석 오류.
#[derive(Debug)]
pub enum ProjectFaceError {
    /// 출처·hash·face index 또는 media type 불일치.
    ReferenceMismatch,
    /// 등록된 asset이 없거나 검증된 contents가 없습니다.
    MissingAsset,
    /// 저장소에 접근할 수 없습니다.
    Store(ImportError),
    /// bytes가 shaping 가능한 SFNT가 아닙니다.
    Font(stellar_text::shaping::FontLoadError),
    /// 글꼴 검사(ADR-0160)가 실패해 열지 않았습니다.
    Check(FontCheckFailure),
}

impl fmt::Display for ProjectFaceError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::ReferenceMismatch => f.write_str("프로젝트 글꼴 참조가 일치하지 않습니다"),
            Self::MissingAsset => f.write_str("검증된 프로젝트 글꼴 파일이 없습니다"),
            Self::Store(e) => write!(f, "{e}"),
            Self::Font(e) => write!(f, "{e}"),
            Self::Check(e) => write!(f, "{e}"),
        }
    }
}

impl std::error::Error for ProjectFaceError {}

/// Project Font import 결과.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ImportedProjectFont {
    /// 폰트 record.
    pub font: ProjectFontRecord,
    /// 에셋 import 결과(`AssetCatalog`에 `font.asset_id()`로 넣을 record 포함).
    pub asset: ImportedAsset,
    /// face별 OS/2 `fsType` 임베딩 권한 선언(index = face index). 참고 정보이며 라이선스 상태를
    /// 바꾸지 않습니다(XIII.6.6).
    pub embedding: Vec<Option<EmbeddingPermissions>>,
}

/// 파일 하나를 열어 probe합니다.
pub(super) fn probe_file(
    path: &Path,
) -> Result<Result<FontFileInfo, FontParseError>, std::io::Error> {
    let mut file = File::open(path)?;
    let metadata = file.metadata()?;
    if !metadata.is_file() {
        return Err(std::io::Error::other("not a file"));
    }
    Ok(read_font_file(&mut file, metadata.len()))
}

/// 외부 폰트 파일을 Project Font로 import합니다(모듈 문서의 순서).
///
/// `asset_id`는 호출자가 발급한 새 에셋 id입니다. `license`는 사용자 입력을 그대로 기록합니다. `check`는 가져올
/// 프로젝트의 격리 정책에 맞는 글꼴 검사입니다(ADR-0160).
pub fn import_project_font(
    store: &AssetStore,
    policy: &AssetImportPolicy,
    asset_id: AssetId,
    source: &Path,
    license: FontLicenseInfo,
    check: &dyn FontFaceCheck,
) -> Result<ImportedProjectFont, ProjectFontImportError> {
    let metadata = std::fs::metadata(source).map_err(|e| ProjectFontImportError::Source {
        kind: e.kind(),
        message: e.to_string(),
    })?;
    if !metadata.is_file() {
        return Err(ProjectFontImportError::NotAFile);
    }
    let probed = probe_file(source)
        .map_err(|e| ProjectFontImportError::Source {
            kind: e.kind(),
            message: e.to_string(),
        })?
        .map_err(ProjectFontImportError::NotAFont)?;

    let media_type =
        MediaType::new(probed.format.media_type()).map_err(ProjectFontImportError::MediaType)?;
    let decision = policy
        .decide(&media_type)
        .map_err(ProjectFontImportError::Policy)?;
    if decision.fallback_to_binary {
        return Err(ProjectFontImportError::MediaTypeNotAllowed { media_type });
    }
    let request = policy
        .request(source, &media_type)
        .map_err(ProjectFontImportError::Policy)?;
    let asset = store
        .import_file(&request)
        .map_err(ProjectFontImportError::Import)?;

    let stored = probe_file(&store.content_path(&asset.object_path))
        .map_err(|e| {
            ProjectFontImportError::StoredContent(FontParseError::Io {
                kind: e.kind(),
                message: e.to_string(),
            })
        })?
        .map_err(ProjectFontImportError::StoredContent)?;
    if stored.format != probed.format {
        return Err(ProjectFontImportError::SourceChanged {
            probed: probed.format,
            stored: stored.format,
        });
    }
    if check.enabled() {
        // hash로 검증한 저장 content를 검사합니다(복사 뒤 원본이 바뀌어도 record가 가리키는 bytes를 봄).
        let record = &asset.record;
        let bytes = store
            .read_content(
                &record.content_hash,
                record.size,
                policy.max_file_size_bytes(),
            )
            .map_err(ProjectFontImportError::Import)?
            .ok_or(ProjectFontImportError::StoredContent(FontParseError::Io {
                kind: ErrorKind::NotFound,
                message: "저장된 폰트 content가 없습니다".into(),
            }))?;
        for face_index in 0..stored.faces.len() as u32 {
            check.check(&bytes, face_index).map_err(|failure| {
                ProjectFontImportError::FaceCheck {
                    face_index,
                    failure,
                }
            })?;
        }
    }

    let file_hash = FontFileHash::from_sha256_digest(*asset.record.content_hash.digest());
    let embedding = stored.faces.iter().map(|face| face.embedding).collect();
    let faces = stored.faces.into_iter().map(|face| face.names).collect();
    // 라이선스 입력(상태 포함)은 그대로 기록합니다. fsType 선언으로 상태를 정하지 않습니다.
    let font = ProjectFontRecord::new(asset_id, file_hash, stored.format, faces, license)
        .map_err(ProjectFontImportError::Record)?;
    Ok(ImportedProjectFont {
        font,
        asset,
        embedding,
    })
}
