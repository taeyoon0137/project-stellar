//! 줄 단위 3-way 병합(diff3, ADR-0153 결정 1).
//!
//! Git merge driver가 의미 병합 전에 먼저 시도하는 일반 텍스트 병합입니다. driver는 Git을 실행하지 않으므로 이
//! 병합을 Rust로 둡니다. 결과는 Git 텍스트 병합과 같은 방향입니다: 한쪽만 바꾼 영역은 그쪽을, 두 쪽이 같게 바꾼
//! 영역은 그 값을 받고, 두 쪽이 다르게 바꾼 영역이 하나라도 있으면 충돌입니다.
//!
//! 1. 세 bytes를 줄(끝의 `\n` 포함, 마지막 줄은 `\n`이 없을 수 있음)로 나눕니다. 같은 bytes의 줄은 같은 번호입니다.
//! 2. base↔ours, base↔theirs의 최장 공통 부분열을 Myers 차이(선형 공간 가운데 snake 분할)로 구하고, 바뀐 묶음을 같은 줄이
//!    이어지는 한 아래로 밀어 자리를 정규화합니다(같은 변경이 두 차이에서 같은 자리에 놓임).
//! 3. 두 대응 모두에 짝이 있는 base 줄이 **안정 줄**이고, 안정 줄 사이(또는 앞뒤 끝)의 나머지가 **불안정 영역**입니다.
//!    불안정 영역마다 ours가 base와 같으면 theirs를, theirs가 base와 같으면 ours를, 두 쪽이 같으면 그 값을 받습니다.
//!    아니면 충돌입니다.
//!
//! 두 쪽 변경 사이에 안정 줄이 하나도 없으면(바로 이웃한 줄, 같은 자리 삽입) 한 영역이 되어 충돌입니다. 일반 Git보다
//! 넓게 받아들이지 않는 쪽으로 둡니다.
//!
//! 차이 계산은 편집 거리 상한([`MAX_EDIT_DISTANCE`])과 작업량 상한([`WORK_BUDGET`])을 넘으면 멈추고 충돌로 답합니다.
//! 상한은 결과를 바꾸지 않고(멈추면 충돌), 아주 다른 두 큰 파일에서 시간이 커지지 않게 합니다.
//!
//! 이 모듈은 의미를 모릅니다. 결과가 원본으로 맞는지는 호출자가 확인합니다.

use std::collections::HashMap;

/// 한 차이 계산에서 허용하는 편집 거리 상한. 넘으면 계산을 멈추고 충돌로 답합니다.
pub const MAX_EDIT_DISTANCE: usize = 20_000;

/// 한 병합에서 허용하는 차이 계산 작업량(대각선 방문 수와 snake 길이의 합) 상한.
pub const WORK_BUDGET: u64 = 200_000_000;

/// 줄 단위 3-way 병합 결과.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum LineMerge {
    /// 충돌 없이 합친 bytes(빈 bytes는 파일 없음).
    Clean(Vec<u8>),
    /// 두 쪽이 같은 영역을 다르게 바꿨거나, 차이 계산이 상한을 넘었습니다.
    Conflict,
}

impl LineMerge {
    /// 충돌 없이 합친 bytes.
    pub fn clean(&self) -> Option<&[u8]> {
        match self {
            LineMerge::Clean(bytes) => Some(bytes),
            LineMerge::Conflict => None,
        }
    }
}

/// `base`·`ours`·`theirs` bytes를 줄 단위로 3-way 병합합니다(모듈 문서).
pub fn merge_lines(base: &[u8], ours: &[u8], theirs: &[u8]) -> LineMerge {
    if ours == theirs || base == theirs {
        return LineMerge::Clean(ours.to_vec());
    }
    if base == ours {
        return LineMerge::Clean(theirs.to_vec());
    }
    let base_lines = split_lines(base);
    let ours_lines = split_lines(ours);
    let theirs_lines = split_lines(theirs);
    let mut interner: HashMap<&[u8], u32> = HashMap::new();
    let b = intern(&mut interner, &base_lines);
    let o = intern(&mut interner, &ours_lines);
    let t = intern(&mut interner, &theirs_lines);
    let mut budget = WORK_BUDGET;
    let (Some(to_ours), Some(to_theirs)) = (
        base_matches(&b, &o, &mut budget),
        base_matches(&b, &t, &mut budget),
    ) else {
        return LineMerge::Conflict;
    };
    let mut out = Vec::with_capacity(ours.len().max(theirs.len()));
    let emit = |out: &mut Vec<u8>, lines: &[&[u8]]| {
        for line in lines {
            out.extend_from_slice(line);
        }
    };
    let (mut lb, mut lo, mut lt) = (0usize, 0usize, 0usize);
    loop {
        let stable = (lb..b.len()).find(|&i| to_ours[i].is_some() && to_theirs[i].is_some());
        let (eb, eo, et) = match stable {
            Some(i) => (i, to_ours[i].unwrap_or(0), to_theirs[i].unwrap_or(0)),
            None => (b.len(), o.len(), t.len()),
        };
        let (bc, oc, tc) = (&b[lb..eb], &o[lo..eo], &t[lt..et]);
        if oc == bc {
            emit(&mut out, &theirs_lines[lt..et]);
        } else if tc == bc || oc == tc {
            emit(&mut out, &ours_lines[lo..eo]);
        } else {
            return LineMerge::Conflict;
        }
        match stable {
            Some(i) => {
                out.extend_from_slice(base_lines[i]);
                lb = i + 1;
                lo = eo + 1;
                lt = et + 1;
            }
            None => break,
        }
    }
    LineMerge::Clean(out)
}

/// 같은 bytes의 줄에 같은 번호를 줍니다.
fn intern<'x>(interner: &mut HashMap<&'x [u8], u32>, lines: &[&'x [u8]]) -> Vec<u32> {
    lines
        .iter()
        .map(|line| {
            let next = interner.len() as u32;
            *interner.entry(line).or_insert(next)
        })
        .collect()
}

/// 줄 나누기: 각 줄은 끝의 `\n`을 포함합니다. 마지막 줄은 `\n`이 없을 수 있습니다.
fn split_lines(bytes: &[u8]) -> Vec<&[u8]> {
    let mut lines = Vec::new();
    let mut start = 0;
    for (index, byte) in bytes.iter().enumerate() {
        if *byte == b'\n' {
            lines.push(&bytes[start..=index]);
            start = index + 1;
        }
    }
    if start < bytes.len() {
        lines.push(&bytes[start..]);
    }
    lines
}

/// base 줄 번호마다 대응하는 다른 쪽 줄 번호(최장 공통 부분열). 상한을 넘으면 `None`입니다.
fn base_matches(base: &[u32], other: &[u32], budget: &mut u64) -> Option<Vec<Option<usize>>> {
    let mut pairs = Vec::new();
    let mut diff = Diff {
        a: base,
        b: other,
        forward: Vec::new(),
        backward: Vec::new(),
        budget,
    };
    diff.conquer(0, base.len(), 0, other.len(), &mut pairs)?;
    let mut out = vec![None; base.len()];
    for (i, j) in slide_down(base, other, &pairs) {
        out[i] = Some(j);
    }
    Some(out)
}

/// 바뀐 묶음(hunk)을 같은 줄이 이어지는 한 아래로 밀어 자리를 정규화합니다. 같은 변경은 base↔ours, base↔theirs 차이에서
/// 같은 자리에 놓여, 반복되는 줄 사이에서 한 변경이 두 자리로 나뉘어 두 번 들어가지 않습니다. 묶음 `[sa, ea) × [sb, eb)`
/// 뒤의 대응 쌍 `(ea, eb)`를 묶음 앞으로 옮길 수 있으면(`a[sa] == a[ea]`, `b[sb] == b[eb]`, 빈 쪽은 조건 없음) 옮기고, 뒤
/// 묶음과 닿으면 합칩니다. 대응 수(최장 공통 부분열 길이)와 순서는 그대로입니다.
fn slide_down(a: &[u32], b: &[u32], pairs: &[(usize, usize)]) -> Vec<(usize, usize)> {
    let mut ma = vec![false; a.len()];
    let mut mb = vec![false; b.len()];
    for &(i, j) in pairs {
        ma[i] = true;
        mb[j] = true;
    }
    let next = |flags: &[bool], from: usize| {
        (from..flags.len())
            .find(|&k| flags[k])
            .unwrap_or(flags.len())
    };
    let (mut i, mut j) = (0, 0);
    loop {
        while i < a.len() && j < b.len() && ma[i] && mb[j] {
            i += 1;
            j += 1;
        }
        if i >= a.len() && j >= b.len() {
            break;
        }
        let (mut sa, mut sb) = (i, j);
        let (mut ea, mut eb) = (next(&ma, i), next(&mb, j));
        while ea < a.len()
            && eb < b.len()
            && (sa == ea || a[sa] == a[ea])
            && (sb == eb || b[sb] == b[eb])
        {
            if sa != ea {
                ma[sa] = true;
                ma[ea] = false;
            }
            if sb != eb {
                mb[sb] = true;
                mb[eb] = false;
            }
            sa += 1;
            sb += 1;
            ea = next(&ma, sa);
            eb = next(&mb, sb);
        }
        i = ea;
        j = eb;
    }
    let a_matched = (0..a.len()).filter(|&k| ma[k]);
    let b_matched = (0..b.len()).filter(|&k| mb[k]);
    a_matched.zip(b_matched).collect()
}

/// Myers 차이 계산 상태(선형 공간 가운데 snake 분할).
struct Diff<'a, 'b> {
    a: &'a [u32],
    b: &'a [u32],
    forward: Vec<usize>,
    backward: Vec<usize>,
    budget: &'b mut u64,
}

/// 가운데 snake: 앞 끝 `(x, y)`부터 뒤 끝 `(u, v)`까지 대각선으로 같은 줄이 이어집니다(전체 좌표).
struct Snake {
    x: usize,
    y: usize,
    u: usize,
    v: usize,
}

impl Diff<'_, '_> {
    fn spend(&mut self, amount: u64) -> Option<()> {
        *self.budget = self.budget.checked_sub(amount)?;
        Some(())
    }

    /// `a[a_lo..a_hi]`와 `b[b_lo..b_hi]`의 최장 공통 부분열을 `pairs`에 오름차순으로 더합니다.
    fn conquer(
        &mut self,
        mut a_lo: usize,
        mut a_hi: usize,
        mut b_lo: usize,
        mut b_hi: usize,
        pairs: &mut Vec<(usize, usize)>,
    ) -> Option<()> {
        while a_lo < a_hi && b_lo < b_hi && self.a[a_lo] == self.b[b_lo] {
            pairs.push((a_lo, b_lo));
            a_lo += 1;
            b_lo += 1;
        }
        let mut suffix = 0;
        while a_lo < a_hi && b_lo < b_hi && self.a[a_hi - 1] == self.b[b_hi - 1] {
            a_hi -= 1;
            b_hi -= 1;
            suffix += 1;
        }
        self.spend((a_hi - a_lo + b_hi - b_lo) as u64 + 1)?;
        if a_lo < a_hi && b_lo < b_hi {
            let snake = self.middle_snake(a_lo, a_hi, b_lo, b_hi)?;
            self.conquer(a_lo, snake.x, b_lo, snake.y, pairs)?;
            for step in 0..snake.u - snake.x {
                pairs.push((snake.x + step, snake.y + step));
            }
            self.conquer(snake.u, a_hi, snake.v, b_hi, pairs)?;
        }
        for step in 0..suffix {
            pairs.push((a_hi + step, b_hi + step));
        }
        Some(())
    }

    /// 가운데 snake를 찾습니다. 앞쪽 대각선 `k = x - y`, 뒤쪽은 뒤집은 좌표(`x' = n - x`)의 대각선
    /// `k' = x' - y'`이며 앞쪽 `k`는 뒤쪽 `delta - k`와 같은 대각선입니다(`delta = n - m`).
    fn middle_snake(
        &mut self,
        a_lo: usize,
        a_hi: usize,
        b_lo: usize,
        b_hi: usize,
    ) -> Option<Snake> {
        let n = (a_hi - a_lo) as isize;
        let m = (b_hi - b_lo) as isize;
        let delta = n - m;
        let odd = delta.rem_euclid(2) == 1;
        let max = ((n + m + 1) / 2).min(MAX_EDIT_DISTANCE as isize);
        // 대각선 범위 [-max-1, max+1]을 담습니다.
        let offset = max + 1;
        let size = (2 * offset + 1) as usize;
        self.forward.clear();
        self.forward.resize(size, 0);
        self.backward.clear();
        self.backward.resize(size, 0);
        let at = |k: isize| (k + offset) as usize;
        for d in 0..=max {
            self.spend(d as u64 + 1)?;
            let mut k = -d;
            while k <= d {
                let mut x =
                    if k == -d || (k != d && self.forward[at(k - 1)] < self.forward[at(k + 1)]) {
                        self.forward[at(k + 1)] as isize
                    } else {
                        self.forward[at(k - 1)] as isize + 1
                    };
                let mut y = x - k;
                let (x0, y0) = (x, y);
                while x < n && y < m && self.a[a_lo + x as usize] == self.b[b_lo + y as usize] {
                    x += 1;
                    y += 1;
                }
                self.spend((x - x0) as u64)?;
                self.forward[at(k)] = x as usize;
                let back = delta - k;
                if odd && back.abs() < d && x + self.backward[at(back)] as isize >= n {
                    return Some(Snake {
                        x: a_lo + x0 as usize,
                        y: b_lo + y0 as usize,
                        u: a_lo + x as usize,
                        v: b_lo + y as usize,
                    });
                }
                k += 2;
            }
            let mut k = -d;
            while k <= d {
                let mut x =
                    if k == -d || (k != d && self.backward[at(k - 1)] < self.backward[at(k + 1)]) {
                        self.backward[at(k + 1)] as isize
                    } else {
                        self.backward[at(k - 1)] as isize + 1
                    };
                let mut y = x - k;
                let (x0, y0) = (x, y);
                while x < n
                    && y < m
                    && self.a[a_hi - 1 - x as usize] == self.b[b_hi - 1 - y as usize]
                {
                    x += 1;
                    y += 1;
                }
                self.spend((x - x0) as u64)?;
                self.backward[at(k)] = x as usize;
                let ahead = delta - k;
                if !odd && ahead.abs() <= d && x + self.forward[at(ahead)] as isize >= n {
                    // 뒤집은 좌표의 snake (x0, y0)→(x, y)는 전체 좌표의 (n - x, m - y)→(n - x0, m - y0)입니다.
                    return Some(Snake {
                        x: a_lo + (n - x) as usize,
                        y: b_lo + (m - y) as usize,
                        u: a_lo + (n - x0) as usize,
                        v: b_lo + (m - y0) as usize,
                    });
                }
                k += 2;
            }
        }
        None
    }
}

#[cfg(test)]
#[path = "line_merge_tests.rs"]
mod tests;
