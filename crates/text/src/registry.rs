//! 폰트 face registry (X.8.2).
//!
//! - [`FontFaceKey`]: face 정체성. 폰트 파일 콘텐츠 해시 + face index입니다. 같은 bytes의 파일은
//!   출처(Project·System·External)나 경로와 무관하게 같은 face로 봅니다. variation axes는 face를
//!   바꾸지 않는 instance 설정이라 key에 넣지 않습니다.
//! - [`FontHandle`]: registry가 발급하는 런타임 handle입니다. 저장하지 않으며 같은 registry
//!   안에서만 의미가 있습니다. handle은 발급한 registry의 정체성([`RegistryId`])을 함께 담으므로,
//!   다른 registry(clone 포함)에 넘기면 index가 맞아도 조회되지 않고 `None`이 됩니다.
//! - [`FontRegistry`]: face 등록·조회 인터페이스입니다. 같은 key를 다시 등록하면 기존 handle을
//!   돌려줍니다(dedup). 플랫폼 font discovery(Phase XIII)는 이 인터페이스로 face를 등록합니다.
//! - [`InMemoryFontRegistry`]: 결정론적 기본 구현입니다. handle index는 최초 등록 순서대로 0부터
//!   발급되고, 조회 경로는 `BTreeMap`이라 실행마다 같은 결과를 냅니다. registry 정체성은 process
//!   안에서만 고유한 런타임 값이며 저장·비교 결과(face 순서, index)에 영향을 주지 않습니다.
//!
//! registry는 폰트 bytes를 읽거나 hash를 계산하지 않습니다. 호출자가 계산한 key만 다룹니다.

use std::collections::{BTreeMap, BTreeSet};
use std::fmt;
use std::sync::atomic::{AtomicU64, Ordering};

use crate::font::{FontFaceRef, FontFileHash, FontSource};

/// face 정체성: 폰트 파일 콘텐츠 해시 + face index (X.8.2).
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct FontFaceKey {
    file_hash: FontFileHash,
    face_index: u32,
}

impl FontFaceKey {
    /// file hash와 face index로 key를 만듭니다.
    pub const fn new(file_hash: FontFileHash, face_index: u32) -> FontFaceKey {
        FontFaceKey {
            file_hash,
            face_index,
        }
    }

    /// 폰트 파일 콘텐츠 해시.
    pub const fn file_hash(&self) -> FontFileHash {
        self.file_hash
    }

    /// 파일 안의 face index.
    pub const fn face_index(&self) -> u32 {
        self.face_index
    }
}

impl From<&FontFaceRef> for FontFaceKey {
    fn from(face: &FontFaceRef) -> FontFaceKey {
        FontFaceKey::new(face.file_hash(), face.face_index())
    }
}

impl fmt::Display for FontFaceKey {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}#{}", self.file_hash, self.face_index)
    }
}

/// registry 런타임 정체성. process 안에서 registry 인스턴스마다 고유합니다. 저장하지 않습니다.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct RegistryId(u64);

impl RegistryId {
    /// 새 고유 정체성을 발급합니다. 값은 실행 순서에 따라 달라지므로 저장·golden에 쓰지 않습니다.
    pub fn fresh() -> RegistryId {
        static NEXT: AtomicU64 = AtomicU64::new(1);
        // 정체성은 고유성만 필요하므로 Relaxed로 충분합니다. u64는 실사용에서 넘치지 않습니다.
        RegistryId(NEXT.fetch_add(1, Ordering::Relaxed))
    }
}

/// registry가 발급한 런타임 face handle. 저장하지 않습니다.
///
/// 발급한 registry의 정체성을 포함하므로 다른 registry의 handle과 index가 같아도 같지 않습니다.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct FontHandle {
    registry: RegistryId,
    index: u32,
}

impl FontHandle {
    /// registry 구현이 handle을 만듭니다. `index`는 그 registry 안의 위치입니다.
    pub const fn new(registry: RegistryId, index: u32) -> FontHandle {
        FontHandle { registry, index }
    }

    /// 발급한 registry의 정체성.
    pub const fn registry(&self) -> RegistryId {
        self.registry
    }

    /// registry 안 index(진단·테스트용). 최초 등록 순서대로 0부터입니다.
    pub const fn raw(&self) -> u32 {
        self.index
    }
}

/// 등록된 face 하나.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RegisteredFace {
    key: FontFaceKey,
    sources: BTreeSet<FontSource>,
}

impl RegisteredFace {
    /// face 정체성.
    pub fn key(&self) -> FontFaceKey {
        self.key
    }

    /// 이 face를 제공한다고 등록된 출처(tag 오름차순).
    pub fn sources(&self) -> impl Iterator<Item = FontSource> + '_ {
        self.sources.iter().copied()
    }

    /// `source`가 이 face를 제공하는지.
    pub fn has_source(&self, source: FontSource) -> bool {
        self.sources.contains(&source)
    }
}

/// registry 오류.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FontRegistryError {
    /// 더 이상 새 handle을 발급할 수 없습니다.
    CapacityExceeded {
        /// registry가 담을 수 있는 최대 face 수.
        max_faces: u32,
    },
}

impl fmt::Display for FontRegistryError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            FontRegistryError::CapacityExceeded { max_faces } => {
                write!(f, "font registry가 가득 찼습니다(최대 {max_faces}개 face)")
            }
        }
    }
}

impl std::error::Error for FontRegistryError {}

/// 폰트 face 등록·조회 인터페이스 (X.8.2).
///
/// 구현은 같은 [`FontFaceKey`]에 대해 항상 같은 [`FontHandle`]을 돌려줘야 합니다. 출처가 달라도
/// 파일 hash와 face index가 같으면 같은 face이며, 추가 출처만 기록합니다.
pub trait FontRegistry {
    /// `source`가 제공하는 face `key`를 등록하고 handle을 돌려줍니다. 이미 있으면 기존 handle입니다.
    fn register(
        &mut self,
        source: FontSource,
        key: FontFaceKey,
    ) -> Result<FontHandle, FontRegistryError>;

    /// key에 해당하는 handle. 등록되지 않았으면 `None`.
    fn lookup(&self, key: FontFaceKey) -> Option<FontHandle>;

    /// handle에 해당하는 face. 이 registry가 발급하지 않은 handle이면 `None`.
    fn face(&self, handle: FontHandle) -> Option<&RegisteredFace>;

    /// 등록된 고유 face 수.
    fn len(&self) -> usize;

    /// 등록된 face가 없는지.
    fn is_empty(&self) -> bool {
        self.len() == 0
    }

    /// face 참조가 가리키는 등록 face의 handle. variation axes와 요청 출처는 face 정체성에 영향을
    /// 주지 않습니다.
    fn resolve(&self, face: &FontFaceRef) -> Option<FontHandle> {
        self.lookup(FontFaceKey::from(face))
    }
}

/// 결정론적 메모리 registry (X.8.2 기본 구현).
///
/// `Clone`은 내용을 복사하고 **새 정체성**을 줍니다. 원본과 clone은 이후 따로 등록할 수 있으므로,
/// 한쪽 handle이 다른 쪽의 다른 face를 가리키지 않게 합니다. `PartialEq`는 내용(face 순서·출처·
/// 용량)만 비교합니다.
#[derive(Debug)]
pub struct InMemoryFontRegistry {
    id: RegistryId,
    faces: Vec<RegisteredFace>,
    index: BTreeMap<FontFaceKey, u32>,
    max_faces: u32,
}

impl Clone for InMemoryFontRegistry {
    fn clone(&self) -> InMemoryFontRegistry {
        InMemoryFontRegistry {
            id: RegistryId::fresh(),
            faces: self.faces.clone(),
            index: self.index.clone(),
            max_faces: self.max_faces,
        }
    }
}

impl PartialEq for InMemoryFontRegistry {
    fn eq(&self, other: &InMemoryFontRegistry) -> bool {
        self.faces == other.faces && self.max_faces == other.max_faces
    }
}

impl Eq for InMemoryFontRegistry {}

impl Default for InMemoryFontRegistry {
    fn default() -> InMemoryFontRegistry {
        InMemoryFontRegistry::new()
    }
}

impl InMemoryFontRegistry {
    /// 빈 registry를 만듭니다. handle 공간(`u32`) 전체를 사용할 수 있습니다.
    pub fn new() -> InMemoryFontRegistry {
        InMemoryFontRegistry::with_max_faces(u32::MAX)
    }

    /// 최대 face 수를 제한한 빈 registry를 만듭니다.
    pub fn with_max_faces(max_faces: u32) -> InMemoryFontRegistry {
        InMemoryFontRegistry {
            id: RegistryId::fresh(),
            faces: Vec::new(),
            index: BTreeMap::new(),
            max_faces,
        }
    }

    /// 이 registry의 정체성.
    pub fn id(&self) -> RegistryId {
        self.id
    }

    /// 등록된 face를 handle 순서(최초 등록 순서)로 순회합니다.
    pub fn iter(&self) -> impl Iterator<Item = (FontHandle, &RegisteredFace)> + '_ {
        // face 수는 등록 경로에서 u32 범위로 제한됩니다.
        self.faces
            .iter()
            .enumerate()
            .map(|(i, face)| (FontHandle::new(self.id, i as u32), face))
    }
}

impl FontRegistry for InMemoryFontRegistry {
    fn register(
        &mut self,
        source: FontSource,
        key: FontFaceKey,
    ) -> Result<FontHandle, FontRegistryError> {
        if let Some(&index) = self.index.get(&key) {
            self.faces[index as usize].sources.insert(source);
            return Ok(FontHandle::new(self.id, index));
        }
        let next = u32::try_from(self.faces.len())
            .ok()
            .filter(|n| *n < self.max_faces)
            .ok_or(FontRegistryError::CapacityExceeded {
                max_faces: self.max_faces,
            })?;
        self.faces.push(RegisteredFace {
            key,
            sources: BTreeSet::from([source]),
        });
        self.index.insert(key, next);
        Ok(FontHandle::new(self.id, next))
    }

    fn lookup(&self, key: FontFaceKey) -> Option<FontHandle> {
        self.index
            .get(&key)
            .map(|&index| FontHandle::new(self.id, index))
    }

    fn face(&self, handle: FontHandle) -> Option<&RegisteredFace> {
        if handle.registry != self.id {
            return None;
        }
        self.faces.get(handle.index as usize)
    }

    fn len(&self) -> usize {
        self.faces.len()
    }
}
