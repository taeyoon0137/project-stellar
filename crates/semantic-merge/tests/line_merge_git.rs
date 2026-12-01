//! 줄 단위 3-way 병합을 `git merge-file --diff-algorithm=histogram`과 비교합니다(ADR-0153 개정 1).
//!
//! `git merge`(ort)의 기본 차이 알고리즘이 histogram입니다. 작은 줄 집합으로 만든 임의 입력(같은 줄이 많이 반복됨)에서
//! 충돌 여부와 충돌 없는 결과 bytes가 Git과 같아야 합니다. 입력 파일은 `CARGO_TARGET_TMPDIR/line-merge-git/`에
//! 씁니다. 시스템 Git이 필요합니다.

use std::path::Path;
use std::process::Command;

use stellar_semantic_merge::line_merge::merge_lines;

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

/// base에 삽입·삭제·바꾸기를 0~3번 합니다.
fn mutate(rng: &mut Rng, base: &[u32], alphabet: u64) -> Vec<u32> {
    let mut out = base.to_vec();
    for _ in 0..rng.below(4) {
        let at = rng.below(out.len() as u64 + 1) as usize;
        match rng.below(3) {
            0 => {
                for _ in 0..1 + rng.below(3) {
                    out.insert(at.min(out.len()), rng.below(alphabet) as u32);
                }
            }
            1 if !out.is_empty() => {
                let at = at.min(out.len() - 1);
                let count = (1 + rng.below(3) as usize).min(out.len() - at);
                out.drain(at..at + count);
            }
            _ if !out.is_empty() => {
                let at = at.min(out.len() - 1);
                out[at] = rng.below(alphabet) as u32;
            }
            _ => {}
        }
    }
    out
}

fn bytes(lines: &[u32], final_newline: bool) -> Vec<u8> {
    let mut out = String::new();
    for (index, line) in lines.iter().enumerate() {
        out.push_str(&format!("l{line}"));
        if index + 1 < lines.len() || final_newline {
            out.push('\n');
        }
    }
    out.into_bytes()
}

/// Git 결과: 충돌 없으면 `Some(bytes)`.
fn git_merge(dir: &Path, base: &[u8], ours: &[u8], theirs: &[u8]) -> Option<Vec<u8>> {
    for (name, content) in [("base", base), ("ours", ours), ("theirs", theirs)] {
        std::fs::write(dir.join(name), content).unwrap();
    }
    // 사용자·시스템 Git 설정이 비교에 끼지 않게 합니다.
    let output = Command::new("git")
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .env("GIT_CONFIG_GLOBAL", "/dev/null")
        .args(["merge-file", "-p", "--diff-algorithm=histogram"])
        .arg(dir.join("ours"))
        .arg(dir.join("base"))
        .arg(dir.join("theirs"))
        .output()
        .expect("system Git required");
    match output.status.code() {
        Some(0) => Some(output.stdout),
        Some(code) if code > 0 => None,
        code => panic!("git merge-file 실패: {code:?}"),
    }
}

#[test]
fn line_merge_matches_git_histogram_merge_file() {
    let dir = Path::new(env!("CARGO_TARGET_TMPDIR")).join("line-merge-git");
    std::fs::create_dir_all(&dir).unwrap();
    let mut rng = Rng(0x2545_f491_4f6c_dd1d);
    let mut clean = 0;
    for round in 0..400 {
        let alphabet = 2 + rng.below(8);
        let length = rng.below(if round % 4 == 0 { 200 } else { 30 }) as usize;
        let base: Vec<u32> = (0..length).map(|_| rng.below(alphabet) as u32).collect();
        let ours = mutate(&mut rng, &base, alphabet);
        let theirs = mutate(&mut rng, &base, alphabet);
        let final_newline = rng.below(4) != 0;
        let (b, o, t) = (
            bytes(&base, final_newline),
            bytes(&ours, final_newline),
            bytes(&theirs, final_newline),
        );
        let expected = git_merge(&dir, &b, &o, &t);
        let actual = merge_lines(&b, &o, &t);
        clean += usize::from(expected.is_some());
        assert_eq!(
            actual.clean(),
            expected.as_deref(),
            "round {round}\nbase {base:?}\nours {ours:?}\ntheirs {theirs:?}"
        );
    }
    assert!(
        clean > 100 && clean < 400,
        "충돌·비충돌이 섞여야 함: {clean}"
    );
}
