//! 자식 순서 키 `OrderKey` (III.5).
//!
//! 자식 순서는 배열 인덱스가 아니라 결정론적 [`OrderKey`]로 결정합니다(기술 아키텍처 12.7).
//! 요구사항은 `docs/architecture/order-key-requirements.md`에 정의되어 있습니다.
//!
//! 알고리즘은 **결정론적 fractional indexing**입니다(III.5.2, ADR-0003): 키를 base-256 소수
//! byte string으로 보고, [`OrderKey::between`]이 좌/우 이웃 사이의 결정론적 중간값을
//! 생성합니다(난수 미사용). 동일 키 충돌은 상위 정렬에서 `StableId`로 tie-break 합니다.
//! 재균형은 III.5.3입니다.

use std::fmt;

use crate::ids::StableId;

/// `OrderKey` 생성·검증 오류.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum OrderKeyError {
    /// 빈 키(비어 있을 수 없음).
    Empty,
    /// `0x00`으로 끝나는 비정규 키(후행 0 금지).
    TrailingZero,
}

impl fmt::Display for OrderKeyError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            OrderKeyError::Empty => f.write_str("OrderKey는 비어 있을 수 없습니다"),
            OrderKeyError::TrailingZero => f.write_str("OrderKey는 0x00으로 끝날 수 없습니다"),
        }
    }
}

impl std::error::Error for OrderKeyError {}

/// 자식 순서 키. 비교 가능한 byte sequence이며 사전식 순서가 곧 시각 순서입니다(III.5).
///
/// 0~1 사이 base-256 소수로 해석되며, 정규형은 비어 있지 않고 `0x00`으로 끝나지 않습니다.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct OrderKey(Vec<u8>);

impl OrderKey {
    /// 키 길이가 이 값을 넘으면 부모 재균형이 필요합니다(III.5.3).
    pub const REBALANCE_THRESHOLD: usize = 16;

    /// 좌/우 이웃 사이의 키를 결정론적으로 생성합니다(난수 미사용). `left`/`right`가 `None`
    /// 이면 각각 하한(0.0)/상한(1.0)입니다. `left < right`(존재 시)를 가정합니다.
    ///
    /// 결과는 `left < 결과 < right`를 만족하는 정규형 키입니다(비어 있지 않고 `0x00` 미종료).
    pub fn between(left: Option<&OrderKey>, right: Option<&OrderKey>) -> OrderKey {
        let lower: &[u8] = left.map_or(&[], |k| k.0.as_slice());
        let upper: Option<&[u8]> = right.map(|k| k.0.as_slice());
        OrderKey(between_bytes(lower, upper))
    }

    /// byte sequence로부터 키를 검증·생성합니다(비어 있거나 `0x00`으로 끝나면 거부).
    pub fn from_bytes(bytes: Vec<u8>) -> Result<OrderKey, OrderKeyError> {
        match bytes.last() {
            None => Err(OrderKeyError::Empty),
            Some(0) => Err(OrderKeyError::TrailingZero),
            Some(_) => Ok(OrderKey(bytes)),
        }
    }

    /// 키의 byte sequence.
    pub fn as_bytes(&self) -> &[u8] {
        &self.0
    }

    /// 키 길이(byte).
    pub fn byte_len(&self) -> usize {
        self.0.len()
    }

    /// 키가 임계 길이를 넘어 재균형이 필요한지 여부.
    pub fn needs_rebalance(&self) -> bool {
        self.0.len() > Self::REBALANCE_THRESHOLD
    }

    /// `(0, 1)` 구간에 균등 분포한 `count`개의 키를 오름차순으로 생성합니다(III.5.3).
    ///
    /// 키 `i`는 소수 `(i+1)/(count+1)`의 base-256 전개를 정규화한 값입니다. 결정론적이고
    /// strictly increasing이며, 재균형에 쓰기 좋게 짧습니다(난수 미사용). `count == 0`이면 빈
    /// 목록입니다.
    pub fn evenly_spaced(count: usize) -> Vec<OrderKey> {
        if count == 0 {
            return Vec::new();
        }
        let den = count as u128 + 1;
        // den보다 큰 최소 256^d. 자릿수 d로 균등 분할 키를 표현합니다.
        let mut d = 1usize;
        let mut pow = 256u128;
        while pow <= den {
            pow *= 256;
            d += 1;
        }
        (0..count)
            .map(|i| {
                // m = floor((i+1) * 256^d / (count+1)). 1 <= m < 256^d, strictly increasing.
                let m = ((i as u128 + 1) * pow) / den;
                let mut bytes = Vec::with_capacity(d);
                for shift in (0..d).rev() {
                    bytes.push(((m >> (8 * shift)) & 0xFF) as u8);
                }
                // 후행 0 제거(정규형). m >= 1이라 비어 있지 않습니다.
                while bytes.last() == Some(&0) {
                    bytes.pop();
                }
                OrderKey(bytes)
            })
            .collect()
    }
}

/// 부모 단위 재균형(III.5.3).
///
/// 자식들을 현재 시각 순서(현재 키, 동일 키는 `StableId` tie-break)로 정렬한 뒤, 균등 분포
/// 키를 그 순서대로 재배치합니다. 따라서 **시각 순서(= `StableId` 순서)를 보존**하며,
/// 결정론적이라 같은 입력에 두 번 실행해도 동일한 결과를 만듭니다. 각 자식의 새 키
/// `(StableId, OrderKey)`를 시각 순서대로 반환합니다.
pub fn rebalance(children: &[(OrderKey, StableId)]) -> Vec<(StableId, OrderKey)> {
    let mut ordered = children.to_vec();
    ordered.sort_by(|a, b| a.0.cmp(&b.0).then(a.1.cmp(&b.1)));
    let keys = OrderKey::evenly_spaced(ordered.len());
    ordered
        .into_iter()
        .zip(keys)
        .map(|((_, id), key)| (id, key))
        .collect()
}

/// `lower`(빈 슬라이스=0.0)와 `upper`(`None`=1.0) 소수 사이의 결정론적 중간값 byte열.
///
/// 자릿수를 앞에서부터 비교합니다. 두 자릿수 사이에 간격(≥2)이 있으면 그 중간 자릿수로
/// 종료하고, 간격이 1이면 좌측 자릿수를 따라 내려가며 상한 제약을 풉니다(이후 상한은 1.0).
/// 항상 0이 아닌 자릿수로 끝나 정규형(후행 0 없음)을 유지합니다. `lower < upper`를 가정합니다.
fn between_bytes(lower: &[u8], mut upper: Option<&[u8]>) -> Vec<u8> {
    let mut result = Vec::new();
    let mut i = 0;
    loop {
        let l = u16::from(lower.get(i).copied().unwrap_or(0));
        // 상한 자릿수. None(=1.0)이면 256 sentinel. `lower < upper` 가정하에 항상 l <= u.
        let u = match upper {
            Some(up) => up.get(i).copied().map_or(256, u16::from),
            None => 256,
        };
        if u - l >= 2 {
            // 간격이 있으면 중간 자릿수(>l, <u, 따라서 ≥1)로 종료.
            result.push((l + (u - l) / 2) as u8);
            return result;
        }
        // 간격이 없음(u == l 또는 u == l+1): 좌측 자릿수를 따라 내려간다.
        result.push(l as u8);
        i += 1;
        if u == l + 1 {
            // 이 자릿수에서 이미 상한보다 작아졌으므로 이후 상한은 1.0.
            upper = None;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    // 아래 fixture는 요구사항(R1~R5)을 인코딩합니다. III.5.1 시점에는 생성 API가 미구현이라
    // 모두 실패(red)합니다. III.5.2 구현이 green으로 만듭니다.

    // --- III.5.2 구현 검증 ---

    #[test]
    fn between_handles_tight_neighbors() {
        // 인접 byte 차이가 1인 이웃 사이에도 키를 만들 수 있음(자릿수 확장).
        let a = OrderKey::from_bytes(vec![0x10]).unwrap();
        let b = OrderKey::from_bytes(vec![0x11]).unwrap();
        let mid = OrderKey::between(Some(&a), Some(&b));
        assert!(a < mid && mid < b, "{:?} < {:?} < {:?}", a, mid, b);

        // 동일 prefix + 인접: [5,3] 과 [5,3,1] 사이.
        let c = OrderKey::from_bytes(vec![5, 3]).unwrap();
        let d = OrderKey::from_bytes(vec![5, 3, 1]).unwrap();
        let mid2 = OrderKey::between(Some(&c), Some(&d));
        assert!(c < mid2 && mid2 < d);
    }

    // --- III.5.3 재균형 ---
}
