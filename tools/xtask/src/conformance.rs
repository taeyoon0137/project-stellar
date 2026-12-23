//! `cargo xtask conformance` — 파일 형식 parser·writer conformance runner (XXVIII.2.2, ADR-0144).
//!
//! ```text
//! cargo xtask conformance [--manifest <manifest.yaml>] [--implementation <실행 파일> [--timeout <초>]]
//! cargo xtask conformance [--manifest <manifest.yaml>] --bless
//! cargo xtask conformance --schema
//! ```
//!
//! - corpus(`docs/spec/conformance/manifest.yaml`, XXVIII.2.1)를 기대 결과 schema([`corpus`])로 검사하고, corpus
//!   무결성(파일 hash, 복사 원본 byte 동일, 파일·seed 누락)을 확인한 뒤 모든 항목을 구현으로 실행합니다.
//! - 구현은 기본이 저장소 공식 reader·writer([`official::Official`])이고, `--implementation`이면 외부 실행 파일
//!   규약([`external`])으로 붙인 구현입니다. `--timeout`은 외부 구현의 입력 하나당 시간 제한(초, 1 이상, 기본
//!   [`external::DEFAULT_TIMEOUT`])이며 넘긴 항목은 실패([`Outcome::TimedOut`])입니다.
//! - `--schema`는 기대 결과 JSON Schema를 표준 출력에 씁니다.
//! - `--bless`는 공식 구현 결과로 manifest의 기대 결과(`validity`·`expect`·`canonical`)를 다시 씁니다
//!   ([`bless_manifest`]). 기준 구현의 오류·writer가 바뀐 뒤 corpus 소유 작업이 실행하고, 바뀐 줄을 리뷰합니다.
//! - 종료 코드: 0 통과, 65 판정 실패·corpus 오류, 64 입력 오류.

pub mod corpus;
pub mod error_name;
pub mod external;
pub mod input;
pub mod official;

use std::collections::BTreeSet;
use std::path::{Path, PathBuf};
use std::time::Duration;

use stellar_storage::hash::ContentHash;

use corpus::{
    expected_result_schema, hex_comment_expect, parse_manifest, tree_digest, Corpus, Entry, Expect,
    Origin,
};
use input::PreparedInput;
use official::{Implementation, Official, Outcome};

/// 기본 corpus manifest(저장소 root 기준).
pub const DEFAULT_MANIFEST: &str = "docs/spec/conformance/manifest.yaml";

/// 입력 파일을 두는 corpus 하위 디렉터리.
pub const INPUT_DIRS: [&str; 2] = ["binary", "yaml"];

/// 디렉터리 입력(`text-source`)을 두는 corpus 하위 디렉터리. 바로 아래 항목은 모두 어떤 항목의 입력 디렉터리입니다.
pub const DIRECTORY_INPUT_DIR: &str = "text-source";

/// 항목 하나의 판정.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EntryVerdict {
    pub id: String,
    pub outcome: Outcome,
    /// 실패 사유(빈 Vec = 통과).
    pub failures: Vec<String>,
}

/// 실행 보고서.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Report {
    /// corpus 무결성 오류(schema 통과 뒤 파일 검사).
    pub corpus_errors: Vec<String>,
    pub verdicts: Vec<EntryVerdict>,
}

impl Report {
    /// 판정에 실패한 항목 수.
    pub fn failed(&self) -> usize {
        self.verdicts
            .iter()
            .filter(|v| !v.failures.is_empty())
            .count()
    }

    /// 시간 제한 안에 끝나지 않은 항목 수(실패 수에 들어 있음).
    pub fn timed_out(&self) -> usize {
        self.verdicts
            .iter()
            .filter(|v| matches!(v.outcome, Outcome::TimedOut { .. }))
            .count()
    }

    /// 통과 여부.
    pub fn passed(&self) -> bool {
        self.corpus_errors.is_empty() && self.failed() == 0 && !self.verdicts.is_empty()
    }
}

/// 기대 결과와 구현 결과를 비교합니다.
pub fn judge(entry: &Entry, outcome: &Outcome, strict_error_names: bool) -> Vec<String> {
    let mut failures = Vec::new();
    if let Some(reason) = outcome.undecided_reason() {
        failures.push(reason);
        return failures;
    }
    match (&entry.expect, outcome) {
        (_, Outcome::Failed(_) | Outcome::TimedOut { .. }) => {}
        (Expect::Ok, Outcome::Accepted { canonical }) => {
            if entry.canonical.is_some() && *canonical != entry.canonical {
                failures.push(format!(
                    "canonical 기대 {:?}, 결과 {:?}",
                    entry.canonical, canonical
                ));
            }
        }
        (Expect::Ok, Outcome::Rejected(name)) => {
            failures.push(format!("받아들여야 하는데 거부함: {name}"))
        }
        (Expect::Error(expected), Outcome::Accepted { .. }) => {
            failures.push(format!("거부해야 하는데 받아들임(기대 {expected})"))
        }
        (Expect::Error(expected), Outcome::Rejected(name)) => {
            if strict_error_names && expected != name {
                failures.push(format!("오류 이름 기대 {expected}, 결과 {name}"));
            }
        }
    }
    failures
}

/// 항목 입력: binary는 `.hex`를 푼 bytes, YAML은 파일 bytes, 디렉터리 대상은 `generate`까지 만든 임시 사본
/// ([`input::prepare`]).
pub fn entry_input(corpus: &Corpus, entry: &Entry) -> Result<PreparedInput, String> {
    input::prepare(corpus, entry)
}

/// corpus 파일 무결성(README §7의 3~6)을 검사합니다.
pub fn check_corpus_files(corpus: &Corpus, repo_root: &Path) -> Vec<String> {
    let mut errors = Vec::new();
    let mut referenced = BTreeSet::new();
    let mut copied_sources = BTreeSet::new();
    for entry in &corpus.entries {
        referenced.insert(PathBuf::from(&entry.file));
        let path = corpus.dir.join(&entry.file);
        if entry.target.is_directory() {
            match tree_digest(&path) {
                Ok(digest) if digest == entry.sha256 => {}
                Ok(_) => errors.push(format!("{}: sha256이 디렉터리 digest와 다름", entry.id)),
                Err(e) => errors.push(format!("{}: 입력 디렉터리를 읽지 못함({e})", entry.id)),
            }
            continue;
        }
        let bytes = match std::fs::read(&path) {
            Ok(bytes) => bytes,
            Err(e) => {
                errors.push(format!("{}: 입력 파일을 읽지 못함({e})", entry.id));
                continue;
            }
        };
        if ContentHash::compute(&bytes).to_string() != entry.sha256 {
            errors.push(format!("{}: sha256이 파일 bytes와 다름", entry.id));
        }
        if let Origin::Copied(source) = &entry.origin {
            copied_sources.insert(source.clone());
            match std::fs::read(repo_root.join(source)) {
                Ok(original) if original == bytes => {}
                Ok(_) => errors.push(format!("{}: 복사 원본 {source}와 bytes가 다름", entry.id)),
                Err(e) => errors.push(format!("{}: 복사 원본 {source}를 읽지 못함({e})", entry.id)),
            }
        }
        if entry.target.is_binary() {
            if let Some(comment) = std::str::from_utf8(&bytes)
                .ok()
                .and_then(hex_comment_expect)
            {
                let comment_accepts = comment == "ok";
                if comment_accepts != entry.expect.accepts() {
                    errors.push(format!(
                        "{}: `# expect: {comment}` 주석과 manifest expect `{}`가 다름",
                        entry.id,
                        entry.expect.to_text()
                    ));
                }
            }
        }
    }
    // 입력 디렉터리의 모든 파일이 어떤 항목에 있음.
    for dir in INPUT_DIRS {
        let Ok(read) = std::fs::read_dir(corpus.dir.join(dir)) else {
            continue;
        };
        let mut names: Vec<String> = read
            .filter_map(Result::ok)
            .filter(|e| e.path().is_file())
            .map(|e| e.file_name().to_string_lossy().into_owned())
            .collect();
        names.sort();
        for name in names {
            let relative = PathBuf::from(dir).join(&name);
            if !referenced.contains(&relative) {
                errors.push(format!(
                    "{}: 어떤 항목에도 없는 입력 파일",
                    relative.display()
                ));
            }
        }
    }
    // 디렉터리 입력 폴더 바로 아래 항목은 모두 어떤 항목의 입력 디렉터리임.
    if let Ok(read) = std::fs::read_dir(corpus.dir.join(DIRECTORY_INPUT_DIR)) {
        let mut names: Vec<(String, bool)> = read
            .filter_map(Result::ok)
            .map(|e| {
                let is_dir = e.file_type().is_ok_and(|t| t.is_dir());
                (e.file_name().to_string_lossy().into_owned(), is_dir)
            })
            .collect();
        names.sort();
        for (name, is_dir) in names {
            let relative = PathBuf::from(DIRECTORY_INPUT_DIR).join(&name);
            if !is_dir {
                errors.push(format!("{}: 디렉터리가 아닌 항목", relative.display()));
            } else if !referenced.contains(&relative) {
                errors.push(format!(
                    "{}: 어떤 항목에도 없는 입력 디렉터리",
                    relative.display()
                ));
            }
        }
    }
    // seed 디렉터리(`fuzz_corpus/` 아래)의 모든 파일은 복사했거나 excluded에 있음.
    let excluded: BTreeSet<String> = corpus.excluded.iter().map(|e| e.source.clone()).collect();
    for source in &excluded {
        if !repo_root.join(source).is_file() {
            errors.push(format!("excluded {source}: 파일이 없음"));
        }
    }
    let seed_dirs: BTreeSet<PathBuf> = copied_sources
        .iter()
        .chain(&excluded)
        .filter(|s| s.contains("/fuzz_corpus/"))
        .filter_map(|s| Path::new(s).parent().map(Path::to_path_buf))
        .collect();
    for dir in seed_dirs {
        let Ok(read) = std::fs::read_dir(repo_root.join(&dir)) else {
            errors.push(format!("seed 디렉터리 {}를 읽지 못함", dir.display()));
            continue;
        };
        let mut names: Vec<String> = read
            .filter_map(Result::ok)
            .filter(|e| e.path().is_file())
            .map(|e| e.file_name().to_string_lossy().into_owned())
            .collect();
        names.sort();
        for name in names {
            let source = format!("{}/{name}", dir.display());
            if !copied_sources.contains(&source) && !excluded.contains(&source) {
                errors.push(format!("seed {source}: 복사하지도 excluded에 두지도 않음"));
            }
        }
    }
    errors
}

/// corpus 전체를 구현으로 실행합니다.
pub fn run_corpus(corpus: &Corpus, implementation: &dyn Implementation) -> Vec<EntryVerdict> {
    corpus
        .entries
        .iter()
        .map(|entry| {
            let outcome = match entry_input(corpus, entry) {
                Ok(input) => implementation.run(entry.target, input.as_input()),
                Err(e) => Outcome::Failed(e),
            };
            let failures = judge(entry, &outcome, implementation.strict_error_names());
            EntryVerdict {
                id: entry.id.clone(),
                outcome,
                failures,
            }
        })
        .collect()
}

/// manifest를 읽어 검사·실행합니다. schema 위반이면 `Err`(위반 목록)입니다.
pub fn run_manifest(
    manifest: &Path,
    repo_root: &Path,
    implementation: &dyn Implementation,
) -> Result<Report, Vec<String>> {
    let text = std::fs::read_to_string(manifest)
        .map_err(|e| vec![format!("{}: {e}", manifest.display())])?;
    let dir = manifest.parent().unwrap_or(Path::new("."));
    let corpus = parse_manifest(&text, dir).map_err(|violations| {
        violations
            .iter()
            .map(ToString::to_string)
            .collect::<Vec<_>>()
    })?;
    Ok(Report {
        corpus_errors: check_corpus_files(&corpus, repo_root),
        verdicts: run_corpus(&corpus, implementation),
    })
}

/// 공식 구현 결과로 manifest의 `validity`·`expect`·`canonical`을 다시 씁니다(기대 결과 갱신, ADR-0144 결정 4).
///
/// 기준 구현의 오류 enum·writer가 바뀌어 corpus 기대 결과가 낡았을 때 쓰는 절차입니다. 입력 파일·hash·출처는
/// 바꾸지 않습니다. 결과 텍스트는 기준 canonical writer 출력이며, 바뀐 항목 id 목록을 함께 돌려줍니다. 판정하지
/// 못한 항목(`Outcome::Failed`)이 있으면 쓰지 않고 오류입니다.
pub fn bless_manifest(text: &str, dir: &Path) -> Result<(String, Vec<String>), Vec<String>> {
    use stellar_project::yaml::{load_restricted, write_canonical_checked, YamlValue};

    let corpus = parse_manifest(text, dir).map_err(|violations| {
        violations
            .iter()
            .map(ToString::to_string)
            .collect::<Vec<_>>()
    })?;
    let mut root = load_restricted(text).map_err(|e| vec![e.to_string()])?;
    let YamlValue::Mapping(top) = &mut root else {
        return Err(vec!["최상위가 mapping이 아닙니다".to_owned()]);
    };
    let Some((_, YamlValue::Sequence(items))) = top
        .iter_mut()
        .find(|(k, _)| k.as_scalar() == Some("entries"))
    else {
        return Err(vec!["entries가 없습니다".to_owned()]);
    };
    let mut changed = Vec::new();
    let mut errors = Vec::new();
    for (entry, item) in corpus.entries.iter().zip(items.iter_mut()) {
        let outcome = match entry_input(&corpus, entry) {
            Ok(input) => Official.run(entry.target, input.as_input()),
            Err(e) => Outcome::Failed(e),
        };
        if let Some(reason) = outcome.undecided_reason() {
            errors.push(format!("{}: {reason}", entry.id));
            continue;
        }
        let (expect, canonical) = match outcome {
            Outcome::Accepted { canonical } => (Expect::Ok, canonical),
            Outcome::Rejected(name) => (Expect::Error(name), None),
            Outcome::Failed(_) | Outcome::TimedOut { .. } => continue,
        };
        if expect == entry.expect && canonical == entry.canonical {
            continue;
        }
        changed.push(entry.id.clone());
        let YamlValue::Mapping(fields) = item else {
            continue;
        };
        let validity = if expect.accepts() { "valid" } else { "invalid" };
        let mut next = Vec::with_capacity(fields.len() + 1);
        for (key, value) in fields.drain(..) {
            match key.as_scalar() {
                Some("canonical") => {}
                Some("validity") => next.push((key, YamlValue::scalar(validity))),
                Some("expect") => {
                    next.push((key, YamlValue::scalar(expect.to_text())));
                    if let Some(canonical) = canonical {
                        next.push((
                            YamlValue::scalar("canonical"),
                            YamlValue::scalar(canonical.to_string()),
                        ));
                    }
                }
                _ => next.push((key, value)),
            }
        }
        *fields = next;
    }
    if !errors.is_empty() {
        return Err(errors);
    }
    let written = write_canonical_checked(&root).map_err(|e| vec![e.to_string()])?;
    Ok((written, changed))
}

/// CLI 실행. 오류는 (종료 코드, 메시지)입니다.
pub fn run_cli(args: &[String], repo_root: &Path) -> Result<(), (i32, String)> {
    const USAGE: i32 = 64;
    const POLICY: i32 = 65;
    let usage = || {
        (
            USAGE,
            "사용법: cargo xtask conformance [--manifest <manifest.yaml>] [--implementation <실행 파일> [--timeout <초>]]\n\
             \x20      cargo xtask conformance [--manifest <manifest.yaml>] --bless\n\
             \x20      cargo xtask conformance --schema"
                .to_owned(),
        )
    };
    let mut manifest = repo_root.join(DEFAULT_MANIFEST);
    let mut external = None;
    let mut timeout = None;
    let mut bless = false;
    let mut i = 0;
    while i < args.len() {
        match args[i].as_str() {
            "--schema" if args.len() == 1 => {
                print!("{}", expected_result_schema());
                return Ok(());
            }
            "--bless" => bless = true,
            "--manifest" => {
                i += 1;
                manifest = PathBuf::from(args.get(i).ok_or_else(usage)?);
            }
            "--implementation" => {
                i += 1;
                external = Some(external::External::new(args.get(i).ok_or_else(usage)?));
            }
            "--timeout" => {
                i += 1;
                let seconds = args
                    .get(i)
                    .and_then(|s| s.parse::<u64>().ok())
                    .filter(|&s| s > 0)
                    .ok_or_else(usage)?;
                timeout = Some(Duration::from_secs(seconds));
            }
            _ => return Err(usage()),
        }
        i += 1;
    }
    // 시간 제한은 외부 구현에만 있습니다(공식 구현은 같은 프로세스 안에서 실행).
    let external = match (external, timeout) {
        (Some(external), Some(timeout)) => Some(external.with_timeout(timeout)),
        (None, Some(_)) => return Err(usage()),
        (external, None) => external,
    };
    if bless {
        if external.is_some() {
            return Err(usage());
        }
        let text = std::fs::read_to_string(&manifest)
            .map_err(|e| (USAGE, format!("{}: {e}", manifest.display())))?;
        let dir = manifest.parent().unwrap_or(Path::new("."));
        let (written, changed) = bless_manifest(&text, dir).map_err(|e| (POLICY, e.join("\n")))?;
        std::fs::write(&manifest, written)
            .map_err(|e| (70, format!("{}: {e}", manifest.display())))?;
        println!(
            "기대 결과 갱신: {}개 항목 {}",
            changed.len(),
            changed.join(", ")
        );
        return Ok(());
    }
    let implementation: Box<dyn Implementation> = match external {
        Some(external) => Box::new(external),
        None => Box::new(Official),
    };
    let report = run_manifest(&manifest, repo_root, implementation.as_ref()).map_err(|v| {
        (
            POLICY,
            format!("기대 결과 schema 위반 {}건:\n  {}", v.len(), v.join("\n  ")),
        )
    })?;
    for error in &report.corpus_errors {
        eprintln!("corpus 오류: {error}");
    }
    for verdict in &report.verdicts {
        for failure in &verdict.failures {
            eprintln!("실패 {}: {failure}", verdict.id);
        }
    }
    println!(
        "conformance {}: {} 항목 중 {} 통과, {} 실패(시간 제한 초과 {}), corpus 오류 {}",
        implementation.name(),
        report.verdicts.len(),
        report.verdicts.len() - report.failed(),
        report.failed(),
        report.timed_out(),
        report.corpus_errors.len()
    );
    if report.passed() {
        Ok(())
    } else {
        Err((POLICY, "conformance 실패".to_owned()))
    }
}
