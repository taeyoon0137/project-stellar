//! 명시적 font fallback chain (X.8.3).
//!
//! fallback은 사용자가 기록한 순서만 따릅니다(아키텍처 11.1 "명시적 fallback").
//!
//! - [`FontFallbackChain`]: 비어 있지 않은 [`FontFaceRef`] 목록입니다. 첫 항목이 primary이고 나머지는
//!   기록 순서대로 시도합니다. 같은 face instance(file hash + face index + variation axes가 같음,
//!   출처는 무관)를 두 번 넣을 수 없습니다 — registry가 출처와 무관하게 dedup하므로 두 번째 항목은
//!   항상 첫 항목과 같은 결과가 되어 의미가 없습니다.
//! - [`FontFallbackChain::resolve`]: registry에 등록된 항목만 사용 가능으로 표시합니다. **누락된
//!   face를 체인 밖의 임의 시스템 font로 바꾸지 않습니다.** registry에 다른 face가 있어도 체인에
//!   없으면 결과에 나타나지 않습니다.
//! - [`ResolvedFallbackChain::select`]: 사용 가능한 항목을 체인 순서로 검사해 처음으로 조건(예:
//!   glyph coverage — X.9.5)을 만족하는 face를 고릅니다. 아무것도 없으면
//!   [`FallbackSelection::NoFace`]이며, 호출자는 missing glyph로 처리합니다.
//!
//! canonical binary: `u32 LE 항목 수` + 항목마다 [`FontFaceRef`] canonical bytes(X.8.1).

use std::collections::BTreeMap;
use std::fmt;

use crate::font::{ByteReader, FontFaceRef, FontRecordError, FontVariation};
use crate::registry::{FontFaceKey, FontHandle, FontRegistry};

/// fallback chain 생성·decode 실패.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum FallbackChainError {
    /// 항목이 하나도 없습니다(primary가 필요).
    Empty,
    /// 같은 face instance가 두 번 이상 나옵니다.
    DuplicateFace {
        /// 처음 나온 위치.
        first: usize,
        /// 중복된 위치.
        duplicate: usize,
    },
    /// 항목 레코드 decode 실패.
    Record(FontRecordError),
}

impl fmt::Display for FallbackChainError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            FallbackChainError::Empty => f.write_str("font fallback chain이 비어 있습니다"),
            FallbackChainError::DuplicateFace { first, duplicate } => write!(
                f,
                "font fallback chain의 {duplicate}번 항목이 {first}번 항목과 같은 face입니다"
            ),
            FallbackChainError::Record(err) => write!(f, "font fallback chain 항목 오류: {err}"),
        }
    }
}

impl std::error::Error for FallbackChainError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            FallbackChainError::Record(err) => Some(err),
            _ => None,
        }
    }
}

impl From<FontRecordError> for FallbackChainError {
    fn from(err: FontRecordError) -> FallbackChainError {
        FallbackChainError::Record(err)
    }
}

/// 명시적 font fallback chain (X.8.3). 첫 항목이 primary입니다.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct FontFallbackChain {
    faces: Vec<FontFaceRef>,
}

impl FontFallbackChain {
    /// 기록 순서 그대로 chain을 만듭니다. 비어 있거나 같은 face instance가 중복되면 거부합니다.
    pub fn new(faces: Vec<FontFaceRef>) -> Result<FontFallbackChain, FallbackChainError> {
        if faces.is_empty() {
            return Err(FallbackChainError::Empty);
        }
        let mut seen: BTreeMap<(FontFaceKey, &[FontVariation]), usize> = BTreeMap::new();
        for (i, face) in faces.iter().enumerate() {
            let identity = (FontFaceKey::from(face), face.variations());
            if let Some(&first) = seen.get(&identity) {
                return Err(FallbackChainError::DuplicateFace {
                    first,
                    duplicate: i,
                });
            }
            seen.insert(identity, i);
        }
        Ok(FontFallbackChain { faces })
    }

    /// primary face(첫 항목).
    pub fn primary(&self) -> &FontFaceRef {
        // 생성 경로가 빈 chain을 거부하므로 첫 항목이 항상 있습니다.
        &self.faces[0]
    }

    /// 모든 항목(기록 순서).
    pub fn faces(&self) -> &[FontFaceRef] {
        &self.faces
    }

    /// canonical bytes.
    pub fn encode(&self) -> Vec<u8> {
        let mut buf = Vec::new();
        // 항목은 서로 다른 face instance이며 실제 문서 크기상 u32 범위를 넘지 않습니다.
        buf.extend_from_slice(&(self.faces.len() as u32).to_le_bytes());
        for face in &self.faces {
            face.encode_into(&mut buf);
        }
        buf
    }

    /// canonical bytes에서 복원하고 검증합니다.
    pub fn decode(bytes: &[u8]) -> Result<FontFallbackChain, FallbackChainError> {
        let mut reader = ByteReader::new(bytes);
        let count = reader.take_u32()? as usize;
        // 항목 하나는 최소 41 bytes입니다. 악성 개수로 큰 할당을 만들지 않습니다.
        let mut faces = Vec::with_capacity(count.min(reader.remaining() / 41));
        for _ in 0..count {
            faces.push(FontFaceRef::decode_from(&mut reader)?);
        }
        reader.finish()?;
        FontFallbackChain::new(faces)
    }

    /// registry 기준으로 각 항목의 사용 가능 여부를 계산합니다. 체인 밖 face는 고려하지 않습니다.
    pub fn resolve<R: FontRegistry + ?Sized>(&self, registry: &R) -> ResolvedFallbackChain<'_> {
        ResolvedFallbackChain {
            chain: self,
            handles: self.faces.iter().map(|f| registry.resolve(f)).collect(),
        }
    }
}

/// fallback 선택 결과.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FallbackSelection {
    /// 체인 `chain_index`번 항목이 선택되었습니다.
    Face {
        /// 체인 안 위치(variation axes는 이 항목의 것을 씁니다).
        chain_index: usize,
        /// 등록 face handle.
        handle: FontHandle,
    },
    /// 체인 안 어느 사용 가능 face도 조건을 만족하지 않습니다. 임의 시스템 font로 대체하지
    /// 않으며 호출자는 missing glyph로 처리합니다.
    NoFace,
}

/// registry에 대해 해석한 fallback chain.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ResolvedFallbackChain<'a> {
    chain: &'a FontFallbackChain,
    handles: Vec<Option<FontHandle>>,
}

impl<'a> ResolvedFallbackChain<'a> {
    /// 원본 chain.
    pub fn chain(&self) -> &'a FontFallbackChain {
        self.chain
    }

    pub(crate) fn face_for_handle(&self, index: usize, handle: FontHandle) -> Option<&FontFaceRef> {
        if self.handles.get(index) != Some(&Some(handle)) {
            return None;
        }
        self.chain.faces().get(index)
    }

    /// 사용 가능한 항목을 체인 순서로 (위치, handle) 반환합니다.
    pub fn available(&self) -> impl Iterator<Item = (usize, FontHandle)> + '_ {
        self.handles
            .iter()
            .enumerate()
            .filter_map(|(i, handle)| handle.map(|h| (i, h)))
    }

    /// registry에 없는 항목을 체인 순서로 (위치, 요청 face) 반환합니다.
    pub fn missing(&self) -> impl Iterator<Item = (usize, &'a FontFaceRef)> + '_ {
        let faces = self.chain.faces();
        self.handles
            .iter()
            .enumerate()
            .filter(|(_, handle)| handle.is_none())
            .map(move |(i, _)| (i, &faces[i]))
    }

    /// 모든 항목이 등록되어 있는지.
    pub fn is_fully_available(&self) -> bool {
        self.handles.iter().all(Option::is_some)
    }

    /// 사용 가능한 항목을 체인 순서로 검사해 `accepts`를 처음 만족하는 face를 고릅니다.
    pub fn select(&self, mut accepts: impl FnMut(FontHandle) -> bool) -> FallbackSelection {
        self.available()
            .find(|(_, handle)| accepts(*handle))
            .map_or(FallbackSelection::NoFace, |(chain_index, handle)| {
                FallbackSelection::Face {
                    chain_index,
                    handle,
                }
            })
    }
}
