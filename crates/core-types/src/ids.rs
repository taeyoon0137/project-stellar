//! 안정 식별자 `StableId` (III.1.1).
//!
//! `StableId`는 128비트 식별자로, UUIDv7(RFC 9562) 레이아웃을 사용합니다.
//! 상위 48비트가 millisecond timestamp라서 바이트 사전식 정렬이 곧 시간 순 정렬입니다.
//! 직렬화는 16바이트(big-endian)와 표준 소문자 hyphen UUID 문자열을 제공합니다.
//!
//! 생성기는 timestamp와 random 필드를 명시 입력으로 받습니다(시계·엔트로피를 주입할 수
//! 있도록). 결정적 생성기는 [`crate::ids`] 후속 작업(III.1.2)에서 이 생성자를 사용합니다.

use std::collections::HashMap;
use std::fmt;
use std::str::FromStr;

use crate::clock::MonotonicClock;

/// 128비트 안정 식별자(UUIDv7 레이아웃).
///
/// 정렬은 바이트 순서를 따르며, timestamp가 최상위라 시간 순으로 정렬됩니다.
#[derive(Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct StableId([u8; 16]);

impl StableId {
    /// 모든 바이트가 0인 nil 식별자.
    pub const NIL: StableId = StableId([0u8; 16]);

    /// 16바이트(big-endian)로부터 구성합니다.
    pub const fn from_bytes(bytes: [u8; 16]) -> StableId {
        StableId(bytes)
    }

    /// 16바이트(big-endian) 표현을 반환합니다.
    pub const fn to_bytes(&self) -> [u8; 16] {
        self.0
    }

    /// UUIDv7을 생성합니다.
    ///
    /// `unix_ts_ms`는 하위 48비트만 사용하고, `rand_a`는 하위 12비트, `rand_b`는 하위 62비트만
    /// 사용합니다. version(7)과 variant(0b10) 비트는 항상 RFC 9562에 맞게 설정됩니다.
    pub fn new_v7(unix_ts_ms: u64, rand_a: u16, rand_b: u64) -> StableId {
        let ts = unix_ts_ms & 0x0000_FFFF_FFFF_FFFF;
        let ra = rand_a & 0x0FFF;
        let rb = rand_b & 0x3FFF_FFFF_FFFF_FFFF;

        let mut bytes = [0u8; 16];
        bytes[0] = (ts >> 40) as u8;
        bytes[1] = (ts >> 32) as u8;
        bytes[2] = (ts >> 24) as u8;
        bytes[3] = (ts >> 16) as u8;
        bytes[4] = (ts >> 8) as u8;
        bytes[5] = ts as u8;
        // version 7 (상위 nibble) + rand_a 상위 4비트.
        bytes[6] = 0x70 | ((ra >> 8) as u8 & 0x0F);
        bytes[7] = (ra & 0xFF) as u8;
        // variant 0b10 (상위 2비트) + rand_b 상위 6비트.
        bytes[8] = 0x80 | ((rb >> 56) as u8 & 0x3F);
        bytes[9] = (rb >> 48) as u8;
        bytes[10] = (rb >> 40) as u8;
        bytes[11] = (rb >> 32) as u8;
        bytes[12] = (rb >> 24) as u8;
        bytes[13] = (rb >> 16) as u8;
        bytes[14] = (rb >> 8) as u8;
        bytes[15] = rb as u8;
        StableId(bytes)
    }

    /// UUID version nibble(v7이면 7).
    pub const fn version(&self) -> u8 {
        self.0[6] >> 4
    }

    /// UUID variant(RFC 9562이면 0b10 = 2).
    pub const fn variant(&self) -> u8 {
        self.0[8] >> 6
    }

    /// 상위 48비트 timestamp(milliseconds).
    pub const fn timestamp_ms(&self) -> u64 {
        ((self.0[0] as u64) << 40)
            | ((self.0[1] as u64) << 32)
            | ((self.0[2] as u64) << 24)
            | ((self.0[3] as u64) << 16)
            | ((self.0[4] as u64) << 8)
            | (self.0[5] as u64)
    }
}

impl fmt::Display for StableId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let b = &self.0;
        write!(
            f,
            "{:02x}{:02x}{:02x}{:02x}-{:02x}{:02x}-{:02x}{:02x}-{:02x}{:02x}-{:02x}{:02x}{:02x}{:02x}{:02x}{:02x}",
            b[0], b[1], b[2], b[3], b[4], b[5], b[6], b[7], b[8], b[9], b[10], b[11], b[12], b[13],
            b[14], b[15]
        )
    }
}

impl fmt::Debug for StableId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "StableId({self})")
    }
}

/// `StableId` 문자열 파싱 오류.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ParseStableIdError {
    /// 길이가 36자가 아님.
    Length,
    /// hyphen 위치가 표준과 다르거나 hex 문자가 아님.
    Format,
}

impl fmt::Display for ParseStableIdError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            ParseStableIdError::Length => f.write_str("StableId 문자열 길이는 36이어야 합니다"),
            ParseStableIdError::Format => {
                f.write_str("StableId 문자열 형식이 표준 UUID가 아닙니다")
            }
        }
    }
}

impl std::error::Error for ParseStableIdError {}

fn hex_value(c: u8) -> Option<u8> {
    match c {
        b'0'..=b'9' => Some(c - b'0'),
        b'a'..=b'f' => Some(c - b'a' + 10),
        b'A'..=b'F' => Some(c - b'A' + 10),
        _ => None,
    }
}

impl FromStr for StableId {
    type Err = ParseStableIdError;

    /// 표준 hyphen UUID(대소문자 무관)를 파싱합니다. 출력은 항상 소문자입니다.
    fn from_str(s: &str) -> Result<Self, Self::Err> {
        let bytes = s.as_bytes();
        if bytes.len() != 36 {
            return Err(ParseStableIdError::Length);
        }
        if bytes[8] != b'-' || bytes[13] != b'-' || bytes[18] != b'-' || bytes[23] != b'-' {
            return Err(ParseStableIdError::Format);
        }

        let mut out = [0u8; 16];
        let mut out_idx = 0;
        let mut high: Option<u8> = None;
        for (i, &c) in bytes.iter().enumerate() {
            if i == 8 || i == 13 || i == 18 || i == 23 {
                continue;
            }
            let nibble = hex_value(c).ok_or(ParseStableIdError::Format)?;
            match high {
                None => high = Some(nibble),
                Some(h) => {
                    out[out_idx] = (h << 4) | nibble;
                    out_idx += 1;
                    high = None;
                }
            }
        }
        Ok(StableId(out))
    }
}

/// 결정적 PRNG(SplitMix64). 같은 seed면 항상 같은 수열을 생성합니다.
struct SplitMix64 {
    state: u64,
}

impl SplitMix64 {
    fn new(seed: u64) -> SplitMix64 {
        SplitMix64 { state: seed }
    }

    fn next_u64(&mut self) -> u64 {
        self.state = self.state.wrapping_add(0x9E37_79B9_7F4A_7C15);
        let mut z = self.state;
        z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        z ^ (z >> 31)
    }
}

/// 테스트용 결정적 `StableId` 생성기(III.1.2).
///
/// timestamp는 주입된 [`MonotonicClock`]에서, random 필드는 seed 기반 PRNG에서 가져옵니다.
/// 같은 seed와 같은 수동 시각 수열이면 항상 동일한 ID 시퀀스를 생성합니다.
pub struct StableIdGenerator {
    rng: SplitMix64,
}

impl StableIdGenerator {
    /// seed로 생성기를 만듭니다.
    pub fn new(seed: u64) -> StableIdGenerator {
        StableIdGenerator {
            rng: SplitMix64::new(seed),
        }
    }

    /// 주어진 시계의 현재 시각(ms = nanos / 1_000_000)으로 다음 `StableId`를 생성합니다.
    pub fn next_id<C: MonotonicClock>(&mut self, clock: &C) -> StableId {
        let unix_ts_ms = clock.now_nanos() / 1_000_000;
        let rand_a = (self.rng.next_u64() & 0x0FFF) as u16;
        let rand_b = self.rng.next_u64();
        StableId::new_v7(unix_ts_ms, rand_a, rand_b)
    }
}

/// 창(window) 세션 식별자(V.9.1, VII.1.1).
///
/// 한 창의 편집 세션을 식별하는 [`StableId`] 기반 newtype입니다. 복구 스냅샷
/// 키(V.9)와 창별 undo/redo(Phase VII)가 사용합니다. Node StableId 등 다른
/// 식별자와 타입 수준에서 섞이지 않습니다.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct WindowSessionId(StableId);

impl WindowSessionId {
    /// `StableId`로부터 만듭니다.
    pub const fn from_stable_id(id: StableId) -> WindowSessionId {
        WindowSessionId(id)
    }

    /// 내부 `StableId`.
    pub const fn stable_id(&self) -> StableId {
        self.0
    }
}

impl fmt::Display for WindowSessionId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        self.0.fmt(f)
    }
}

/// 런타임 전용 엔티티 핸들(III.1.3).
///
/// `slot`/`generation`은 crate 내부에서만 접근 가능합니다(`pub(crate)`). 저장(persist)과
/// FFI 경계에는 노출되지 않습니다 — 외부에서는 불투명 핸들로만 다룹니다. 직렬화하지 않습니다.
///
/// slot이 재사용되면 generation이 증가하므로, 삭제된 핸들(옛 generation)로는 lookup이 실패합니다.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct RuntimeEntityId {
    pub(crate) slot: u32,
    pub(crate) generation: u32,
}

/// `RuntimeEntityId`의 slot/generation 할당기(generational index).
///
/// `deallocate` 시 해당 slot의 generation을 올려 옛 핸들을 무효화하고, slot을 재사용 풀에 넣습니다.
#[derive(Debug, Default)]
pub struct RuntimeEntityAllocator {
    generations: Vec<u32>,
    free: Vec<u32>,
}

impl RuntimeEntityAllocator {
    /// 빈 할당기를 만듭니다.
    pub fn new() -> RuntimeEntityAllocator {
        RuntimeEntityAllocator {
            generations: Vec::new(),
            free: Vec::new(),
        }
    }

    /// 새 핸들을 할당합니다. 재사용 가능한 slot이 있으면 그 slot을(증가된 generation으로) 씁니다.
    pub fn allocate(&mut self) -> RuntimeEntityId {
        if let Some(slot) = self.free.pop() {
            let generation = self.generations[slot as usize];
            RuntimeEntityId { slot, generation }
        } else {
            let slot = self.generations.len() as u32;
            self.generations.push(0);
            RuntimeEntityId {
                slot,
                generation: 0,
            }
        }
    }

    /// 핸들이 현재 살아 있는지(generation 일치) 확인합니다.
    pub fn is_live(&self, id: RuntimeEntityId) -> bool {
        self.generations.get(id.slot as usize) == Some(&id.generation)
            && !self.free.contains(&id.slot)
    }

    /// 살아 있는 핸들이면 storage 인덱스(slot)를, 죽은(stale) 핸들이면 `None`을 반환합니다.
    ///
    /// generation 일치 검사만 수행하는 O(1) 접근자입니다(해제 시 generation을 올리므로 옛
    /// 핸들의 generation은 절대 일치하지 않습니다). 반환한 slot은 **in-process storage 인덱싱**
    /// 용도이며 직렬화·FFI에 노출하지 않습니다. generation은 노출하지 않습니다. arena/SoA
    /// column이 이 인덱스로 자료를 찾습니다(III.6).
    pub fn live_slot(&self, id: RuntimeEntityId) -> Option<usize> {
        if self.generations.get(id.slot as usize) == Some(&id.generation) {
            Some(id.slot as usize)
        } else {
            None
        }
    }

    /// 핸들을 해제합니다. generation을 올려 옛 핸들을 무효화하고 slot을 재사용 풀에 넣습니다.
    ///
    /// 이미 죽은 핸들이면 아무 것도 하지 않고 `false`를 반환합니다.
    pub fn deallocate(&mut self, id: RuntimeEntityId) -> bool {
        if !self.is_live(id) {
            return false;
        }
        let slot = id.slot as usize;
        self.generations[slot] = self.generations[slot].wrapping_add(1);
        self.free.push(id.slot);
        true
    }
}

/// `IdRegistry` 삽입 오류(III.1.4).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RegistryError {
    /// 같은 `StableId`가 이미 등록되어 있음.
    DuplicateStableId,
    /// 같은 `RuntimeEntityId`가 이미 등록되어 있음.
    DuplicateRuntimeId,
}

impl fmt::Display for RegistryError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            RegistryError::DuplicateStableId => f.write_str("StableId가 이미 등록되어 있습니다"),
            RegistryError::DuplicateRuntimeId => {
                f.write_str("RuntimeEntityId가 이미 등록되어 있습니다")
            }
        }
    }
}

impl std::error::Error for RegistryError {}

/// `StableId ↔ RuntimeEntityId` 양방향 registry(III.1.4).
///
/// 두 방향 lookup을 제공하고, 두 맵의 일관성을 유지합니다. 같은 `StableId`(또는
/// 같은 `RuntimeEntityId`) 중복 삽입은 오류입니다. 삭제 후 같은 `StableId` 재삽입은 허용됩니다.
#[derive(Debug, Default)]
pub struct IdRegistry {
    by_stable: HashMap<StableId, RuntimeEntityId>,
    by_runtime: HashMap<RuntimeEntityId, StableId>,
}

impl IdRegistry {
    /// 빈 registry를 만듭니다.
    pub fn new() -> IdRegistry {
        IdRegistry {
            by_stable: HashMap::new(),
            by_runtime: HashMap::new(),
        }
    }

    /// 매핑을 추가합니다. 어느 한쪽이라도 이미 등록되어 있으면 오류이며, 이때 registry는 변경되지 않습니다.
    pub fn insert(
        &mut self,
        stable: StableId,
        runtime: RuntimeEntityId,
    ) -> Result<(), RegistryError> {
        if self.by_stable.contains_key(&stable) {
            return Err(RegistryError::DuplicateStableId);
        }
        if self.by_runtime.contains_key(&runtime) {
            return Err(RegistryError::DuplicateRuntimeId);
        }
        self.by_stable.insert(stable, runtime);
        self.by_runtime.insert(runtime, stable);
        Ok(())
    }

    /// `StableId`로 `RuntimeEntityId`를 조회합니다.
    pub fn runtime_for(&self, stable: StableId) -> Option<RuntimeEntityId> {
        self.by_stable.get(&stable).copied()
    }

    /// `RuntimeEntityId`로 `StableId`를 조회합니다.
    pub fn stable_for(&self, runtime: RuntimeEntityId) -> Option<StableId> {
        self.by_runtime.get(&runtime).copied()
    }

    /// `StableId` 매핑을 제거하고 연결됐던 `RuntimeEntityId`를 반환합니다(양방향 제거).
    pub fn remove_by_stable(&mut self, stable: StableId) -> Option<RuntimeEntityId> {
        let runtime = self.by_stable.remove(&stable)?;
        self.by_runtime.remove(&runtime);
        Some(runtime)
    }

    /// 등록된 매핑 수.
    pub fn len(&self) -> usize {
        self.by_stable.len()
    }

    /// 비어 있는지 여부.
    pub fn is_empty(&self) -> bool {
        self.by_stable.is_empty()
    }
}

/// 하위 그래프 복제용 id 재매핑 테이블(III.1.5).
///
/// 복제 대상(하위 그래프)에 속한 old `StableId`마다 새 `StableId`를 등록합니다.
/// 참조를 재매핑할 때 테이블에 있는 id(내부 참조)는 새 id로 바꾸고, 없는 id(외부 참조)는
/// 원본을 그대로 둡니다.
#[derive(Debug, Default, Clone)]
pub struct IdRemapTable {
    map: HashMap<StableId, StableId>,
}

impl IdRemapTable {
    /// 빈 테이블을 만듭니다.
    pub fn new() -> IdRemapTable {
        IdRemapTable {
            map: HashMap::new(),
        }
    }

    /// old id에 새 id를 등록합니다(직접 지정).
    pub fn insert(&mut self, old: StableId, new: StableId) {
        self.map.insert(old, new);
    }

    /// 주어진 old id들에 generator로 새 id를 생성·등록한 테이블을 만듭니다.
    pub fn clone_ids<C: MonotonicClock>(
        olds: &[StableId],
        generator: &mut StableIdGenerator,
        clock: &C,
    ) -> IdRemapTable {
        let mut map = HashMap::with_capacity(olds.len());
        for &old in olds {
            map.insert(old, generator.next_id(clock));
        }
        IdRemapTable { map }
    }

    /// old id에 대응하는 새 id(등록돼 있으면).
    pub fn mapped(&self, old: StableId) -> Option<StableId> {
        self.map.get(&old).copied()
    }

    /// 참조를 재매핑합니다: 내부 참조면 새 id, 외부 참조면 원본을 그대로 반환합니다.
    pub fn remap(&self, id: StableId) -> StableId {
        self.map.get(&id).copied().unwrap_or(id)
    }

    /// 등록 수.
    pub fn len(&self) -> usize {
        self.map.len()
    }

    /// 비어 있는지 여부.
    pub fn is_empty(&self) -> bool {
        self.map.is_empty()
    }
}

/// `RuntimeEntityId`의 slot/generation은 crate 외부에서 접근할 수 없습니다(컴파일 실패).
///
/// ```compile_fail
/// use stellar_core_types::ids::RuntimeEntityAllocator;
/// let mut alloc = RuntimeEntityAllocator::new();
/// let id = alloc.allocate();
/// let _ = id.slot; // pub(crate) 필드 — 외부 접근 불가
/// ```
#[cfg(doctest)]
struct RuntimeEntityIdVisibilityDocs;
