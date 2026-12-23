//! 줄 단위 3-way 병합(diff3, ADR-0153 결정 1).
//!
//! Git merge driver가 의미 병합 전에 먼저 시도하는 일반 텍스트 병합입니다. driver는 Git을 실행하지 않으므로 이
//! 병합을 Rust로 둡니다. 차이 계산은 `git merge`(ort)의 기본값인 histogram 차이와 같은 절차를 따릅니다(Git 소스
//! `xdiff/xhistogram.c`·`xdiff/xdiffi.c`의 `xdl_change_compact`·`xdiff/xutils.c`의 `xdl_fall_back_diff`를 읽고 옮김).
//!
//! 1. 세 bytes를 줄(끝의 `\n` 포함, 마지막 줄은 `\n`이 없을 수 있음)로 나눕니다. 같은 bytes의 줄은 같은 번호입니다.
//! 2. base↔ours, base↔theirs 차이를 histogram 방식으로 구합니다. 영역 안에서 나온 횟수가 가장 적은 줄(원본에서는 id
//!    줄처럼 한 번만 나오는 줄)을 기준으로 이어지는 같은 줄 묶음을 찾고, 그 앞뒤를 다시 나눕니다. 영역의 공통 줄이 모두
//!    64번보다 많이 나오면 그 영역은 Myers 차이(선형 공간 가운데 snake 분할)로 구합니다.
//! 3. 바뀐 묶음의 자리를 Git과 같게 정리합니다(`xdl_change_compact`, indent heuristic 없음). 두 파일 쪽 모두에서 묶음을
//!    위로 끝까지, 다시 아래로 끝까지 밀며 이웃 묶음과 합치고, 다른 파일의 바뀐 묶음과 맞닿는 가장 아래 자리로 돌아옵니다.
//!    묶음이 움직였고 다른 파일 쪽 묶음이 비어 있지 않으면 그 두 묶음을 Myers 차이로 다시 나눕니다.
//! 4. 두 차이 모두에서 바뀌지 않은 base 줄이 **안정 줄**이고, 안정 줄 사이(또는 앞뒤 끝)의 나머지가 **불안정 영역**입니다.
//!    불안정 영역마다 ours가 base와 같으면 theirs를, theirs가 base와 같으면 ours를, 두 쪽이 같으면 그 값을 받습니다.
//!    아니면 충돌입니다. 두 쪽 변경 사이에 안정 줄이 하나도 없으면(바로 이웃한 줄, 같은 자리 삽입) 한 영역이 되어
//!    충돌입니다.
//!
//! `git merge-file --diff-algorithm=histogram`(Git 2.54)과 작은 줄 집합으로 만든 임의 입력 수천 쌍을 비교해 충돌 여부와
//! 결과 bytes가 모두 같았습니다(ADR-0153 개정 1). 다만 Myers 부분(2번의 64번 초과 영역과 3번의 compaction 재분할)은 Git의
//! 근사 탐색 규칙(비용 상한, 짝 없는 줄 미리 버리기)을 옮기지 않았으므로, Myers가 도는 영역에서는 Git과 다른 짝을 골라
//! 충돌 여부나 결과가 다를 수 있습니다. 공통 줄이 아주 많이 반복되는 큰 입력만이 아니라, 반복이 15번 정도인 원본 꼴
//! node 목록에서 node 여러 개를 새 node로 바꾸는 블록 교체(묶음을 밀어 재분할함)에서도 다른 예가 있습니다(검토 비교: node
//! 20\~100개 목록 3,000쌍 중 2쌍, 길이 150\~750 반복 입력 1,200쌍 중 4쌍, ADR-0164 결정 10). 그래서 driver는 이 결과를
//! 그대로 받지 않고 파일 구조 확인을 거쳐 받습니다(ops `merge_lines_check`).
//!
//! 차이 계산은 작업량 상한([`WORK_BUDGET`])을 넘으면 멈추고 충돌로 답합니다. 상한은 아주 다른 두 큰 파일에서 시간이
//! 커지지 않게 하고, 멈추면 결과를 내지 않습니다. Myers 탐색 반경 상한([`MAX_EDIT_DISTANCE`])에 닿은 영역(또는 두 쪽 줄
//! 수 차이만으로 닿을 것이 분명한 영역)은 충돌로 답하지 않고 영역 전체를 바뀐 줄로 봅니다(같은 줄을 하나도 맞추지 않음).
//! Git은 같은 경우 비용 상한 heuristic으로 근사 snake를 고르는데, 여기서는 더 거친 차이를 씁니다. 거친 차이는 불안정
//! 영역을 넓히기만 하므로 충돌이 늘 수는 있어도, 충돌 없이 끝난 결과의 bytes는 더 고운 차이의 결과와 같습니다(한 영역을
//! 한쪽만 바꿨으면 그쪽 줄을 그대로 받음). 묶음 경계를 넘는 편집(ADR-0147, 큰 View 파일의 node 약 4만 줄이 묶음 파일로
//! 옮겨 가고 몇 줄만 남음)이 이 경우입니다(ADR-0153 개정 3).
//!
//! 이 모듈은 의미를 모릅니다. 충돌 없는 결과도 한쪽 변경이 다른 항목으로 옮겨 붙었을 수 있으므로(일반 Git도 같음),
//! 결과를 받을지는 호출자가 확인합니다.

use std::collections::HashMap;

/// Myers 탐색 반경 상한. 앞쪽·뒤쪽 탐색이 각각 이 반경까지 가므로 찾을 수 있는 편집 거리는 이 값의 두 배 가까이입니다.
/// 넘는 영역은 전체를 바뀐 줄로 봅니다(모듈 문서).
pub const MAX_EDIT_DISTANCE: usize = 20_000;

/// 한 병합에서 허용하는 차이 계산 작업량(비교한 줄 수와 탐색 단계 수의 합) 상한.
pub const WORK_BUDGET: u64 = 200_000_000;

/// histogram 차이가 기준 줄로 쓰는 줄의 최대 출현 횟수(Git `max_chain_length`). 영역의 공통 줄이 모두 이보다 많이
/// 나오면 그 영역은 Myers 차이로 구합니다.
const MAX_OCCURRENCES: u32 = 64;

/// 줄 단위 3-way 병합 결과.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum LineMerge {
    /// 충돌 없이 합친 bytes(빈 bytes는 파일 없음).
    Clean(Vec<u8>),
    /// 두 쪽이 같은 영역을 다르게 바꿨거나, 차이 계산이 작업량 상한을 넘었습니다.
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

/// base 줄 번호마다 대응하는 다른 쪽 줄 번호(바뀌지 않은 줄). 상한을 넘으면 `None`입니다.
fn base_matches(base: &[u32], other: &[u32], budget: &mut u64) -> Option<Vec<Option<usize>>> {
    let mut base_changed = vec![false; base.len()];
    let mut other_changed = vec![false; other.len()];
    histogram(
        Sides {
            a: base,
            b: other,
            changed_a: &mut base_changed,
            changed_b: &mut other_changed,
        },
        budget,
    )?;
    // Git `xdl_diff`와 같이 두 파일 쪽을 차례로 정리합니다.
    compact(
        Sides {
            a: base,
            b: other,
            changed_a: &mut base_changed,
            changed_b: &mut other_changed,
        },
        budget,
    )?;
    compact(
        Sides {
            a: other,
            b: base,
            changed_a: &mut other_changed,
            changed_b: &mut base_changed,
        },
        budget,
    )?;
    let mut out = vec![None; base.len()];
    let mut j = 0;
    for (i, changed) in base_changed.iter().enumerate() {
        if *changed {
            continue;
        }
        while other_changed.get(j) == Some(&true) {
            j += 1;
        }
        if j >= other.len() {
            return None;
        }
        out[i] = Some(j);
        j += 1;
    }
    Some(out)
}

fn spend(budget: &mut u64, amount: u64) -> Option<()> {
    *budget = budget.checked_sub(amount)?;
    Some(())
}

/// 두 파일과 줄마다의 "바뀜" 표시.
struct Sides<'a, 'c> {
    a: &'a [u32],
    b: &'a [u32],
    changed_a: &'c mut [bool],
    changed_b: &'c mut [bool],
}

impl Sides<'_, '_> {
    fn mark(&mut self, a: std::ops::Range<usize>, b: std::ops::Range<usize>) {
        self.changed_a[a].iter_mut().for_each(|c| *c = true);
        self.changed_b[b].iter_mut().for_each(|c| *c = true);
    }

    /// `a[a_lo..a_hi]`·`b[b_lo..b_hi]`를 Myers 차이로 나눠 표시합니다(Git `xdl_fall_back_diff`).
    fn classic(
        &mut self,
        (a_lo, a_hi): (usize, usize),
        (b_lo, b_hi): (usize, usize),
        budget: &mut u64,
    ) -> Option<()> {
        let mut pairs = Vec::new();
        let mut diff = Diff {
            a: self.a,
            b: self.b,
            forward: Vec::new(),
            backward: Vec::new(),
            budget,
        };
        diff.conquer(a_lo, a_hi, b_lo, b_hi, &mut pairs)?;
        self.mark(a_lo..a_hi, b_lo..b_hi);
        for (i, j) in pairs {
            self.changed_a[i] = false;
            self.changed_b[j] = false;
        }
        Some(())
    }
}

/// histogram 차이가 찾은 같은 줄 묶음 `a[begin_a..=end_a]` = `b[begin_b..=end_b]`.
#[derive(Clone, Copy)]
struct Run {
    begin_a: usize,
    end_a: usize,
    begin_b: usize,
    end_b: usize,
}

/// 한 영역의 기준 묶음 찾기 결과.
enum Found {
    Run(Run),
    /// 공통 줄이 없습니다.
    Nothing,
    /// 공통 줄이 모두 [`MAX_OCCURRENCES`]보다 많이 나옵니다(Myers로 물러섬).
    Classic,
}

/// histogram 차이: 영역을 기준 묶음으로 나누며 바뀐 줄을 표시합니다(Git `histogram_diff`). 왼쪽 영역은 작업 목록에
/// 넣고 오른쪽 영역은 바로 이어서 처리합니다(재귀 깊이 없음).
fn histogram(mut sides: Sides<'_, '_>, budget: &mut u64) -> Option<()> {
    let mut pending = vec![(0usize, sides.a.len(), 0usize, sides.b.len())];
    while let Some((mut a_lo, a_hi, mut b_lo, b_hi)) = pending.pop() {
        loop {
            if a_lo == a_hi || b_lo == b_hi {
                sides.mark(a_lo..a_hi, b_lo..b_hi);
                break;
            }
            spend(budget, (a_hi - a_lo + b_hi - b_lo) as u64)?;
            match find_run(sides.a, sides.b, (a_lo, a_hi), (b_lo, b_hi), budget)? {
                Found::Classic => {
                    sides.classic((a_lo, a_hi), (b_lo, b_hi), budget)?;
                    break;
                }
                Found::Nothing => {
                    sides.mark(a_lo..a_hi, b_lo..b_hi);
                    break;
                }
                Found::Run(run) => {
                    pending.push((a_lo, run.begin_a, b_lo, run.begin_b));
                    a_lo = run.end_a + 1;
                    b_lo = run.end_b + 1;
                }
            }
        }
    }
    Some(())
}

/// 영역의 기준 묶음(Git `find_lcs`·`scanA`·`try_lcs`): `a` 영역의 줄마다 출현 횟수를 세고, `b` 영역을 앞에서부터 보며
/// 같은 줄에서 앞뒤로 이어지는 묶음을 넓힙니다. 묶음 안 줄의 최소 출현 횟수가 더 작거나, 같은 조건에서 더 긴 묶음을
/// 고릅니다.
fn find_run(
    a: &[u32],
    b: &[u32],
    (a_lo, a_hi): (usize, usize),
    (b_lo, b_hi): (usize, usize),
    budget: &mut u64,
) -> Option<Found> {
    const NONE: usize = usize::MAX;
    let len = a_hi - a_lo;
    // 같은 줄의 다음 위치(오름차순), 위치 → 줄 기록 번호, 줄 기록(첫 위치, 출현 횟수).
    let mut next = vec![NONE; len];
    let mut record_of = vec![0usize; len];
    let mut records: Vec<(usize, u32)> = Vec::new();
    let mut table: HashMap<u32, usize> = HashMap::with_capacity(len);
    for at in (a_lo..a_hi).rev() {
        match table.get(&a[at]) {
            Some(&r) => {
                next[at - a_lo] = records[r].0;
                records[r].0 = at;
                records[r].1 = records[r].1.saturating_add(1);
                record_of[at - a_lo] = r;
            }
            None => {
                table.insert(a[at], records.len());
                record_of[at - a_lo] = records.len();
                records.push((at, 1));
            }
        }
    }
    let count = |at: usize| records[record_of[at - a_lo]].1;
    let mut lowest = MAX_OCCURRENCES + 1;
    let mut has_common = false;
    let mut best: Option<Run> = None;
    let mut b_at = b_lo;
    while b_at < b_hi {
        let mut b_next = b_at + 1;
        if let Some(&r) = table.get(&b[b_at]) {
            has_common = true;
            let (first, occurrences) = records[r];
            if occurrences <= lowest {
                let mut a_at = first;
                loop {
                    let following = next[a_at - a_lo];
                    let (mut begin_a, mut begin_b, mut end_a, mut end_b) = (a_at, b_at, a_at, b_at);
                    let mut run_count = occurrences;
                    while a_lo < begin_a && b_lo < begin_b && a[begin_a - 1] == b[begin_b - 1] {
                        begin_a -= 1;
                        begin_b -= 1;
                        if 1 < run_count {
                            run_count = run_count.min(count(begin_a));
                        }
                    }
                    while end_a + 1 < a_hi && end_b + 1 < b_hi && a[end_a + 1] == b[end_b + 1] {
                        end_a += 1;
                        end_b += 1;
                        if 1 < run_count {
                            run_count = run_count.min(count(end_a));
                        }
                    }
                    spend(budget, (end_a - begin_a) as u64 + 1)?;
                    if b_next <= end_b {
                        b_next = end_b + 1;
                    }
                    let best_span = best.map_or(0, |run| run.end_a - run.begin_a);
                    if best_span < end_a - begin_a || run_count < lowest {
                        best = Some(Run {
                            begin_a,
                            end_a,
                            begin_b,
                            end_b,
                        });
                        lowest = run_count;
                    }
                    // 같은 줄의 다음 위치 중 지금 묶음 뒤의 것으로 넘어갑니다.
                    let mut candidate = following;
                    while candidate != NONE && candidate <= end_a {
                        candidate = next[candidate - a_lo];
                    }
                    if candidate == NONE {
                        break;
                    }
                    a_at = candidate;
                }
            }
        }
        b_at = b_next;
    }
    Some(if has_common && MAX_OCCURRENCES < lowest {
        Found::Classic
    } else {
        best.map_or(Found::Nothing, Found::Run)
    })
}

/// 바뀐 줄 묶음(`start..end`, 빈 묶음은 바뀌지 않은 줄 사이의 자리).
#[derive(Clone, Copy, PartialEq, Eq)]
struct Group {
    start: usize,
    end: usize,
}

impl Group {
    fn first(changed: &[bool]) -> Group {
        let mut end = 0;
        while changed.get(end) == Some(&true) {
            end += 1;
        }
        Group { start: 0, end }
    }

    fn is_empty(self) -> bool {
        self.start == self.end
    }

    fn next(&mut self, changed: &[bool]) -> bool {
        if self.end == changed.len() {
            return false;
        }
        self.start = self.end + 1;
        self.end = self.start;
        while changed.get(self.end) == Some(&true) {
            self.end += 1;
        }
        true
    }

    fn previous(&mut self, changed: &[bool]) -> bool {
        if self.start == 0 {
            return false;
        }
        self.end = self.start - 1;
        self.start = self.end;
        while self.start > 0 && changed[self.start - 1] {
            self.start -= 1;
        }
        true
    }

    /// 묶음 첫 줄이 바로 뒤 바뀌지 않은 줄과 같으면 한 줄 아래로 밀고 뒤 묶음과 합칩니다.
    fn slide_down(&mut self, lines: &[u32], changed: &mut [bool]) -> bool {
        if self.end < lines.len() && lines[self.start] == lines[self.end] {
            changed[self.start] = false;
            changed[self.end] = true;
            self.start += 1;
            self.end += 1;
            while changed.get(self.end) == Some(&true) {
                self.end += 1;
            }
            true
        } else {
            false
        }
    }

    /// 묶음 끝 줄이 바로 앞 바뀌지 않은 줄과 같으면 한 줄 위로 밀고 앞 묶음과 합칩니다.
    fn slide_up(&mut self, lines: &[u32], changed: &mut [bool]) -> bool {
        if self.start > 0 && lines[self.start - 1] == lines[self.end - 1] {
            self.start -= 1;
            changed[self.start] = true;
            self.end -= 1;
            changed[self.end] = false;
            while self.start > 0 && changed[self.start - 1] {
                self.start -= 1;
            }
            true
        } else {
            false
        }
    }
}

/// `sides.a` 쪽 바뀐 묶음의 자리를 정리합니다(Git `xdl_change_compact`, indent heuristic 없음, 모듈 문서 3번).
/// `sides.b` 쪽 묶음은 같은 순번으로 따라 움직입니다.
fn compact(mut sides: Sides<'_, '_>, budget: &mut u64) -> Option<()> {
    let mut g = Group::first(sides.changed_a);
    let mut other = Group::first(sides.changed_b);
    loop {
        if !g.is_empty() {
            let original = g;
            let mut earliest_end;
            let mut matches_other;
            loop {
                let size = g.end - g.start;
                matches_other = false;
                while g.slide_up(sides.a, sides.changed_a) {
                    spend(budget, 1)?;
                    if !other.previous(sides.changed_b) {
                        return None;
                    }
                }
                earliest_end = g.end;
                if !other.is_empty() {
                    matches_other = true;
                }
                while g.slide_down(sides.a, sides.changed_a) {
                    spend(budget, 1)?;
                    if !other.next(sides.changed_b) {
                        return None;
                    }
                    if !other.is_empty() {
                        matches_other = true;
                    }
                }
                if size == g.end - g.start {
                    break;
                }
            }
            if g.end != earliest_end && matches_other {
                while other.is_empty() {
                    if !g.slide_up(sides.a, sides.changed_a) || !other.previous(sides.changed_b) {
                        return None;
                    }
                }
            }
            if !other.is_empty() && g != original {
                sides.classic((g.start, g.end), (other.start, other.end), budget)?;
            }
        }
        if !g.next(sides.changed_a) {
            break;
        }
        if !other.next(sides.changed_b) {
            return None;
        }
    }
    Some(())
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
        // 편집 거리는 두 쪽 줄 수 차이 이상이고, 두 방향 탐색이 찾을 수 있는 거리는 반경 상한의 두 배까지입니다.
        let reachable = (a_hi - a_lo).abs_diff(b_hi - b_lo) <= 2 * MAX_EDIT_DISTANCE;
        if a_lo < a_hi && b_lo < b_hi && reachable {
            // 반경 상한에 닿으면(`None`) 이 영역은 같은 줄을 맞추지 않습니다(모듈 문서).
            if let Some(snake) = self.middle_snake(a_lo, a_hi, b_lo, b_hi)? {
                self.conquer(a_lo, snake.x, b_lo, snake.y, pairs)?;
                for step in 0..snake.u - snake.x {
                    pairs.push((snake.x + step, snake.y + step));
                }
                self.conquer(snake.u, a_hi, snake.v, b_hi, pairs)?;
            }
        }
        for step in 0..suffix {
            pairs.push((a_hi + step, b_hi + step));
        }
        Some(())
    }

    /// 가운데 snake를 찾습니다. 앞쪽 대각선 `k = x - y`, 뒤쪽은 뒤집은 좌표(`x' = n - x`)의 대각선
    /// `k' = x' - y'`이며 앞쪽 `k`는 뒤쪽 `delta - k`와 같은 대각선입니다(`delta = n - m`). 두 탐색이 각각 반경
    /// [`MAX_EDIT_DISTANCE`]까지 갑니다. 작업량 상한을 넘으면 `None`, 반경 안에서 찾지 못하면 `Some(None)`입니다.
    fn middle_snake(
        &mut self,
        a_lo: usize,
        a_hi: usize,
        b_lo: usize,
        b_hi: usize,
    ) -> Option<Option<Snake>> {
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
                    return Some(Some(Snake {
                        x: a_lo + x0 as usize,
                        y: b_lo + y0 as usize,
                        u: a_lo + x as usize,
                        v: b_lo + y as usize,
                    }));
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
                    return Some(Some(Snake {
                        x: a_lo + (n - x) as usize,
                        y: b_lo + (m - y) as usize,
                        u: a_lo + (n - x0) as usize,
                        v: b_lo + (m - y0) as usize,
                    }));
                }
                k += 2;
            }
        }
        Some(None)
    }
}
