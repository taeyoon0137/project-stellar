//! `AssetId` — StableId newtype 에셋 식별자 (XIII.5.1).
//!
//! 에셋의 **논리** 식별자입니다. 같은 content hash를 여러 AssetId가 참조할 수 있으므로
//! (XIII.5.3 dedup) 내용 주소와 별개인 StableId 도메인으로 둡니다. Node·chunk 등 다른
//! StableId 도메인과 섞이지 않도록 core-types [`StableId`]를 newtype으로 감쌉니다
//! (crate 의존 정책상 `assets → core-types` 직접 의존 허용, 2026-11-14).
//!
//! # 표현
//!
//! 내부 값이 [`StableId`]이므로 bytes·정렬·문자열·파싱 오류가 모두 StableId 그대로입니다.
//! - binary·canonical: 16바이트(big-endian, UUIDv7 레이아웃) raw. 이전 표현(`[u8; 16]`)과
//!   **같은 bytes**이므로 기존 인코딩 fixture가 그대로 유효합니다.
//! - 정렬: StableId와 같은 byte 사전식(= UUIDv7 timestamp 순).
//! - 문자열: 표준 소문자 hyphen UUID(StableId `Display`/`FromStr`).
//! - StableId와의 변환: [`AssetId::from_stable_id`]·[`AssetId::stable_id`]와 `From` 구현.

use std::fmt;
use std::str::FromStr;

use stellar_core_types::ids::{ParseStableIdError, StableId};
use stellar_storage::canonical::decode::{CanonicalDecoder, DecodeError};
use stellar_storage::canonical::encode::CanonicalEncoder;

/// `AssetId` 문자열 파싱 오류(StableId 문자열 규칙 그대로).
pub type ParseAssetIdError = ParseStableIdError;

/// StableId newtype 에셋 식별자.
///
/// StableId와는 명시 변환으로만 오갑니다.
///
/// ```
/// use stellar_assets::id::AssetId;
/// use stellar_core_types::ids::StableId;
/// let stable = StableId::new_v7(0x0192_3c4d_5e6f, 0xabc, 0x0123_4567_89ab_cdef);
/// let asset = AssetId::from_stable_id(stable);
/// assert_eq!(asset.stable_id(), stable);
/// assert_eq!(asset.to_string(), stable.to_string());
/// ```
///
/// # 다른 StableId 도메인과 혼용은 컴파일 실패
///
/// `AssetId`를 요구하는 자리에 다른 도메인 식별자(예: [`ChunkId`](stellar_storage::chunk::ChunkId))나
/// 감싸지 않은 [`StableId`]를 넘길 수 없습니다.
///
/// ```compile_fail
/// use stellar_assets::id::AssetId;
/// use stellar_storage::chunk::ChunkId;
/// fn wants_asset(id: AssetId) {}
/// wants_asset(ChunkId::from_bytes([0u8; 16])); // ChunkId ≠ AssetId — 컴파일 실패
/// ```
///
/// ```compile_fail
/// use stellar_assets::id::AssetId;
/// use stellar_core_types::ids::StableId;
/// fn wants_asset(id: AssetId) {}
/// wants_asset(StableId::NIL); // StableId ≠ AssetId — 컴파일 실패(명시 변환 필요)
/// ```
///
/// 반대 방향도 마찬가지입니다.
///
/// ```compile_fail
/// use stellar_assets::id::AssetId;
/// use stellar_storage::chunk::ChunkId;
/// fn wants_chunk(id: ChunkId) {}
/// wants_chunk(AssetId::from_bytes([0u8; 16])); // AssetId ≠ ChunkId — 컴파일 실패
/// ```
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct AssetId(StableId);

impl AssetId {
    /// binary 인코딩 폭(byte). StableId와 같습니다.
    pub const ENCODED_LEN: usize = 16;

    /// nil 식별자(StableId nil).
    pub const NIL: AssetId = AssetId(StableId::NIL);

    /// StableId를 에셋 식별자로 감쌉니다.
    pub const fn from_stable_id(id: StableId) -> AssetId {
        AssetId(id)
    }

    /// 감싼 StableId.
    pub const fn stable_id(&self) -> StableId {
        self.0
    }

    /// StableId 16바이트(big-endian) 표현으로부터 만듭니다.
    pub const fn from_bytes(bytes: [u8; 16]) -> AssetId {
        AssetId(StableId::from_bytes(bytes))
    }

    /// StableId 16바이트(big-endian) 표현을 반환합니다.
    pub const fn to_bytes(&self) -> [u8; 16] {
        self.0.to_bytes()
    }

    /// canonical 인코딩: 16바이트 raw(big-endian, 길이 프리픽스 없음).
    ///
    /// manifest·pointer의 StableId·ChunkId 필드와 같은 규칙입니다.
    pub fn encode_into(&self, enc: &mut CanonicalEncoder) {
        enc.put_fixed_raw(&self.to_bytes());
    }

    /// decoder 현재 위치에서 16바이트 raw를 읽습니다. 입력이 부족하면 오류입니다.
    pub fn decode_from(dec: &mut CanonicalDecoder<'_>) -> Result<AssetId, DecodeError> {
        let mut bytes = [0u8; 16];
        bytes.copy_from_slice(dec.take_raw(Self::ENCODED_LEN)?);
        Ok(AssetId::from_bytes(bytes))
    }
}

impl From<StableId> for AssetId {
    fn from(id: StableId) -> AssetId {
        AssetId(id)
    }
}

impl From<AssetId> for StableId {
    fn from(id: AssetId) -> StableId {
        id.0
    }
}

impl fmt::Display for AssetId {
    /// 표준 소문자 hyphen UUID(StableId 문자열 형식).
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        fmt::Display::fmt(&self.0, f)
    }
}

impl fmt::Debug for AssetId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "AssetId({self})")
    }
}

impl FromStr for AssetId {
    type Err = ParseAssetIdError;

    /// 표준 hyphen UUID(대소문자 무관, StableId 규칙)를 파싱합니다. 출력은 항상 소문자입니다.
    fn from_str(s: &str) -> Result<AssetId, ParseAssetIdError> {
        s.parse::<StableId>().map(AssetId)
    }
}
