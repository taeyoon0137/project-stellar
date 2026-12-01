use super::*;

fn text(lines: &[&str]) -> Vec<u8> {
    lines
        .iter()
        .map(|l| format!("{l}\n"))
        .collect::<String>()
        .into_bytes()
}

fn clean(base: &[&str], ours: &[&str], theirs: &[&str]) -> Vec<u8> {
    match merge_lines(&text(base), &text(ours), &text(theirs)) {
        LineMerge::Clean(bytes) => bytes,
        LineMerge::Conflict => panic!("충돌이 아니어야 합니다: {base:?} {ours:?} {theirs:?}"),
    }
}

fn conflict(base: &[&str], ours: &[&str], theirs: &[&str]) {
    assert_eq!(
        merge_lines(&text(base), &text(ours), &text(theirs)),
        LineMerge::Conflict,
        "{base:?} {ours:?} {theirs:?}"
    );
}

#[test]
fn edits_separated_by_an_unchanged_line_merge() {
    let base = ["a", "b", "c", "d", "e"];
    assert_eq!(
        clean(
            &base,
            &["A", "b", "c", "d", "e"],
            &["a", "b", "c", "d", "E"]
        ),
        text(&["A", "b", "c", "d", "E"])
    );
    // 삭제와 다른 곳의 수정, 삽입과 다른 곳의 수정.
    assert_eq!(
        clean(&base, &["a", "c", "d", "e"], &["a", "b", "c", "d", "E"]),
        text(&["a", "c", "d", "E"])
    );
    assert_eq!(
        clean(
            &base,
            &["a", "x", "b", "c", "d", "e"],
            &["a", "b", "c", "D", "e"]
        ),
        text(&["a", "x", "b", "c", "D", "e"])
    );
}

#[test]
fn the_same_change_on_both_sides_is_taken_once() {
    let base = ["a", "b", "c"];
    assert_eq!(
        clean(&base, &["a", "B", "c"], &["a", "B", "c"]),
        text(&["a", "B", "c"])
    );
    assert_eq!(
        clean(&base, &["a", "B", "c", "z"], &["a", "B", "c"]),
        text(&["a", "B", "c", "z"])
    );
}

#[test]
fn overlapping_adjacent_and_same_point_changes_conflict() {
    let base = ["a", "b", "c", "d"];
    conflict(&base, &["a", "X", "c", "d"], &["a", "Y", "c", "d"]);
    // 바로 이웃한 줄: 사이에 안정 줄이 없습니다.
    conflict(&base, &["a", "B", "c", "d"], &["a", "b", "C", "d"]);
    // 같은 자리 삽입(파일 끝에 붙는 새 항목).
    conflict(
        &base,
        &["a", "b", "c", "d", "x"],
        &["a", "b", "c", "d", "y"],
    );
    // 삭제 대 수정.
    conflict(&base, &["a", "d"], &["a", "b", "C", "d"]);
}

#[test]
fn missing_files_and_final_lines_without_newline() {
    // 빈 bytes는 파일 없음: 두 쪽이 다르게 더하면 충돌, 같으면 그 값.
    assert_eq!(merge_lines(b"", b"x\n", b"y\n"), LineMerge::Conflict);
    assert_eq!(
        merge_lines(b"", b"x\n", b"x\n"),
        LineMerge::Clean(b"x\n".to_vec())
    );
    // 한쪽 삭제, 다른 쪽 그대로.
    assert_eq!(
        merge_lines(b"a\nb\n", b"", b"a\nb\n"),
        LineMerge::Clean(Vec::new())
    );
    assert_eq!(merge_lines(b"a\nb\n", b"", b"a\nB\n"), LineMerge::Conflict);
    // 마지막 줄 끝 `\n`이 다르면 다른 줄입니다.
    assert_eq!(
        merge_lines(b"a\nb\nc", b"A\nb\nc", b"a\nb\nc\n"),
        LineMerge::Clean(b"A\nb\nc\n".to_vec())
    );
}

#[test]
fn work_over_the_budget_is_a_conflict() {
    let base: Vec<String> = (0..3000).map(|i| format!("b{i}")).collect();
    let ours: Vec<String> = (0..3000).map(|i| format!("o{i}")).collect();
    let mut theirs = base.clone();
    theirs[10] = "T".into();
    let join = |lines: &[String]| -> Vec<u8> {
        lines
            .iter()
            .map(|l| format!("{l}\n"))
            .collect::<String>()
            .into_bytes()
    };
    let (b, o) = (join(&base), join(&ours));
    let mut interner = HashMap::new();
    let bi = intern(&mut interner, &split_lines(&b));
    let oi = intern(&mut interner, &split_lines(&o));
    let mut small = 1000;
    assert!(
        base_matches(&bi, &oi, &mut small).is_none(),
        "상한을 넘으면 멈춤"
    );
    // 전부 다른 두 쪽과 한 줄 바꾼 쪽은 넓은 한 영역이 되어 충돌입니다(상한 안).
    assert_eq!(merge_lines(&b, &o, &join(&theirs)), LineMerge::Conflict);
}

/// 작은 결정론 난수(xorshift).
struct Rng(u64);

impl Rng {
    fn next(&mut self) -> u64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        self.0
    }

    fn below(&mut self, n: u64) -> u64 {
        self.next() % n
    }
}

#[test]
fn the_matching_pairs_equal_lines_in_order() {
    let mut rng = Rng(0x9e37_79b9_7f4a_7c15);
    for _ in 0..2000 {
        let a: Vec<u32> = (0..rng.below(14)).map(|_| rng.below(4) as u32).collect();
        let b: Vec<u32> = (0..rng.below(14)).map(|_| rng.below(4) as u32).collect();
        let mut budget = WORK_BUDGET;
        let matches = base_matches(&a, &b, &mut budget).unwrap();
        let pairs: Vec<(usize, usize)> = matches
            .iter()
            .enumerate()
            .filter_map(|(i, j)| j.map(|j| (i, j)))
            .collect();
        for window in pairs.windows(2) {
            assert!(
                window[0].0 < window[1].0 && window[0].1 < window[1].1,
                "{a:?} {b:?}"
            );
        }
        for (i, j) in &pairs {
            assert_eq!(a[*i], b[*j], "{a:?} {b:?}");
        }
    }
}

/// 원본 꼴: id 줄만 다르고 나머지 줄이 반복되는 항목 묶음.
fn blocks(items: &[(u32, &str)]) -> Vec<String> {
    let mut lines = vec!["nodes:".to_owned()];
    for (id, width) in items {
        lines.push("  -".into());
        lines.push(format!("    id: \"{id:04}\""));
        lines.push("    locked: \"false\"".into());
        lines.push("    payload:".into());
        lines.push(format!("      width: \"{width}\""));
        lines.push("      height: \"10px\"".into());
        lines.push("    modifiers: []".into());
    }
    lines
}

/// 한쪽이 지운 항목 안을 다른 쪽이 고치면, 같은 줄이 반복되어도 이웃 항목으로 옮겨 붙지 않고 충돌입니다. 차이를 최소
/// 편집 거리(Myers)로 구하면 지운 항목을 이웃 항목들이 한 칸씩 당겨진 것으로 맞춰, 고친 줄이 다음 항목에 들어갔습니다
/// (`git merge-file`의 기본 Myers도 같음). histogram은 한 번만 나오는 id 줄을 기준으로 맞춥니다.
#[test]
fn a_change_inside_a_block_deleted_on_the_other_side_conflicts() {
    let join = |lines: Vec<String>| -> Vec<u8> {
        lines
            .iter()
            .map(|l| format!("{l}\n"))
            .collect::<String>()
            .into_bytes()
    };
    let base = join(blocks(&[(0, "10px"), (1, "10px"), (2, "10px")]));
    let ours = join(blocks(&[(0, "14px"), (1, "10px"), (2, "10px")]));
    let theirs = join(blocks(&[(1, "10px"), (2, "10px"), (9, "10px")]));
    assert_eq!(merge_lines(&base, &ours, &theirs), LineMerge::Conflict);
    assert_eq!(merge_lines(&base, &theirs, &ours), LineMerge::Conflict);
    // 지우지 않은 항목을 고치면 병합됩니다.
    let edited = join(blocks(&[(0, "10px"), (1, "14px"), (2, "10px")]));
    assert_eq!(
        merge_lines(&base, &edited, &theirs),
        LineMerge::Clean(join(blocks(&[(1, "14px"), (2, "10px"), (9, "10px")])))
    );
}

/// 반복되는 줄 사이의 삽입과 삭제가 맞닿으면 Git(histogram)과 같이 충돌입니다. 옛 구현(Myers)은 받아들였습니다.
#[test]
fn touching_insert_and_delete_among_repeated_lines_conflict() {
    assert_eq!(
        merge_lines(b"l0\nl1\n", b"l0\n", b"l1\nl0\nl0\n"),
        LineMerge::Conflict
    );
}

/// base를 안정 줄로 나눈 영역마다 한쪽만 바꾸면 늘 두 변경이 모두 들어간 결과입니다.
#[test]
fn independent_region_edits_always_merge_to_both_edits() {
    let mut rng = Rng(0x2545_f491_4f6c_dd1d);
    for round in 0..500 {
        let regions = 2 + rng.below(6) as usize;
        let mut base = Vec::new();
        let mut ours = Vec::new();
        let mut theirs = Vec::new();
        let mut expected = Vec::new();
        for region in 0..regions {
            let original: Vec<String> = (0..rng.below(3))
                .map(|i| format!("r{region}-{i}"))
                .collect();
            let edited: Vec<String> = (0..rng.below(3))
                .map(|i| format!("r{region}-{i}-{round}-edit"))
                .collect();
            let (o, t) = match rng.below(3) {
                0 => (edited.clone(), original.clone()),
                1 => (original.clone(), edited.clone()),
                _ => (original.clone(), original.clone()),
            };
            let taken = if o != original { &o } else { &t };
            base.extend(original.clone());
            ours.extend(o.clone());
            theirs.extend(t.clone());
            expected.extend(taken.clone());
            // 영역 사이의 안정 줄(유일한 줄).
            let stable = format!("stable-{region}");
            base.push(stable.clone());
            ours.push(stable.clone());
            theirs.push(stable.clone());
            expected.push(stable);
        }
        let refs = |lines: &[String]| -> Vec<u8> {
            lines
                .iter()
                .map(|l| format!("{l}\n"))
                .collect::<String>()
                .into_bytes()
        };
        assert_eq!(
            merge_lines(&refs(&base), &refs(&ours), &refs(&theirs)),
            LineMerge::Clean(refs(&expected)),
            "round {round}"
        );
    }
}

/// 반복되는 줄 사이에서 두 쪽이 같은 줄 하나를 지우면 한 번만 지웁니다. 두 차이가 같은 변경을 다른 자리에 두면(자리 정리
/// 없이) 사이의 안정 줄 때문에 두 영역으로 나뉘어 두 줄이 지워졌습니다.
#[test]
fn the_same_deletion_inside_repeated_lines_is_applied_once() {
    let base = ["e", "a", "c", "e", "c", "a", "a", "a", "z"];
    let ours = ["e", "a", "c", "e", "c", "a", "a", "z"];
    let theirs = ["e", "n", "a", "c", "e", "c", "a", "a", "z"];
    assert_eq!(
        clean(&base, &ours, &theirs),
        text(&["e", "n", "a", "c", "e", "c", "a", "a", "z"])
    );
}

/// Myers 탐색 반경 상한에 닿는 영역(큰 View 파일의 node 줄 수만 줄이 묶음 파일로 옮겨 가고 몇 줄만 남는 편집, ADR-0147)은
/// 충돌로 답하지 않고 영역 전체를 바뀐 줄로 봅니다. 다른 쪽이 그 영역 밖만 바꿨으면 Git과 같이 두 변경을 모두 받습니다
/// (ADR-0153 개정 2). 그 영역 안을 다른 쪽도 바꿨으면 충돌입니다.
#[test]
fn a_region_beyond_the_myers_radius_is_one_changed_block() {
    let repeated = 2 * MAX_EDIT_DISTANCE + 5_000;
    let mut base = String::from("head\nsep\n");
    base.push_str(&"x\n".repeat(repeated));
    base.push_str("tail\n");
    // 반복 줄(64번 넘게 나옴)만 공통이라 histogram이 Myers로 넘기는 영역입니다.
    let ours = "head\nsep\ny\nx\ny\ntail\n";
    let theirs = base.replacen("head\n", "HEAD\n", 1);
    let started = std::time::Instant::now();
    assert_eq!(
        merge_lines(base.as_bytes(), ours.as_bytes(), theirs.as_bytes()),
        LineMerge::Clean(b"HEAD\nsep\ny\nx\ny\ntail\n".to_vec())
    );
    assert_eq!(
        merge_lines(base.as_bytes(), theirs.as_bytes(), ours.as_bytes()),
        LineMerge::Clean(b"HEAD\nsep\ny\nx\ny\ntail\n".to_vec())
    );
    // 줄 수 차이로 반경을 넘는 것이 분명하면 탐색하지 않습니다(debug에서도 짧음).
    assert!(started.elapsed() < std::time::Duration::from_secs(5));
    // 그 영역 안을 다른 쪽도 바꾸면 충돌입니다.
    let inside = base.replacen("x\n", "z\n", 1);
    assert_eq!(
        merge_lines(base.as_bytes(), ours.as_bytes(), inside.as_bytes()),
        LineMerge::Conflict
    );
}
