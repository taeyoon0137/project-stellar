//! conformance runner 시험 (XXVIII.2.2).

use std::path::{Path, PathBuf};
use std::time::Duration;

use super::corpus::{expected_result_schema, parse_manifest, Target};
use super::external::parse_output;
use super::official::{Implementation, Official, Outcome};
use super::*;

fn repo_root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .and_then(Path::parent)
        .unwrap()
        .to_path_buf()
}

fn official_report() -> Report {
    let root = repo_root();
    run_manifest(&root.join(DEFAULT_MANIFEST), &root, &Official).expect("schema 통과")
}

/// 저장소 corpus에서 기대 결과가 공식 구현과 어긋난 항목(corpus 기준 commit 뒤 기준 구현이 바뀜). 비어 있어야
/// 합니다.
///
/// 기준 구현이 바뀌어 항목이 어긋나면 이 목록에 넣지 말고, 그 변경이 명세와 맞는지 먼저 봅니다. 명세가 바뀐 동작을
/// 적고 있지 않으면 명세와 corpus 항목을 함께 고친 뒤 `cargo xtask conformance --bless`로 기대 결과를 갱신합니다
/// (ADR-0144 결정 4와 그 개정). 이전 항목 `document-definition-trailing`은 의미 명세 §2.5에 문서 정의 뒤 선택
/// Text style 표를 적고 그 항목들을 corpus에 더한 뒤 갱신해 닫았습니다.
const KNOWN_DRIFT: [&str; 0] = [];

fn failing_ids(report: &Report) -> Vec<String> {
    report
        .verdicts
        .iter()
        .filter(|v| !v.failures.is_empty())
        .map(|v| v.id.clone())
        .collect()
}

/// 저장소 corpus의 어긋남은 정확히 [`KNOWN_DRIFT`]이고, 그 밖의 항목은 모두 통과합니다. corpus 무결성 오류 0.
#[test]
fn on_disk_corpus_drift_is_exactly_known() {
    let report = official_report();
    assert!(
        report.corpus_errors.is_empty(),
        "{:?}",
        report.corpus_errors
    );
    let detail: Vec<String> = report
        .verdicts
        .iter()
        .filter(|v| !v.failures.is_empty())
        .map(|v| format!("{}: {:?} {:?}", v.id, v.outcome, v.failures))
        .collect();
    assert_eq!(failing_ids(&report), KNOWN_DRIFT, "{detail:#?}");
}

fn blessed_corpus() -> (String, Vec<String>, PathBuf) {
    let root = repo_root();
    let manifest = root.join(DEFAULT_MANIFEST);
    let dir = manifest.parent().unwrap().to_path_buf();
    let text = std::fs::read_to_string(&manifest).unwrap();
    let (written, changed) = bless_manifest(&text, &dir).unwrap();
    (written, changed, dir)
}

/// 갱신 절차가 닫혀 있습니다: 공식 구현으로 갱신한 manifest는 schema를 통과하고, 그 manifest로 다시 판정하면 공식
/// 구현이 전 항목을 통과합니다(갱신 뒤 판정하지 못하는 항목 없음).
///
/// 갱신 결과를 같은 구현으로 다시 판정하므로 이 시험은 공식 구현의 형식 준수 근거가 아닙니다. 저장소 corpus에 대한
/// 판정은 [`on_disk_corpus_drift_is_exactly_known`]과 `cargo xtask conformance`입니다.
#[test]
fn bless_result_passes_schema_and_is_judged_consistently() {
    let (written, changed, dir) = blessed_corpus();
    assert_eq!(changed, KNOWN_DRIFT);
    let corpus = parse_manifest(&written, &dir).expect("갱신 결과도 schema 통과");
    let verdicts = run_corpus(&corpus, &Official);
    assert!(
        verdicts.iter().all(|v| v.failures.is_empty()),
        "{verdicts:#?}"
    );
    assert_eq!(verdicts.len(), corpus.entries.len());
    assert!(verdicts.len() >= 68);
}

/// 저장소 manifest는 기준 writer 출력 그대로이고, 기대 결과가 최신이라 갱신해도 바뀌지 않습니다.
#[test]
fn bless_of_current_corpus_is_identity() {
    let root = repo_root();
    let original = std::fs::read_to_string(root.join(DEFAULT_MANIFEST)).unwrap();
    let reloaded = stellar_project::yaml::load_restricted(&original).unwrap();
    assert_eq!(stellar_project::yaml::write_canonical(&reloaded), original);
    let (written, changed, _) = blessed_corpus();
    assert!(changed.is_empty(), "{changed:?}");
    assert_eq!(written, original);
}

/// 갱신은 어긋난 항목의 기대 결과 줄만 바꿉니다. 저장소 manifest에서 `document-definition-trailing`의 기대
/// 결과를 Text style 표 반영 전 값으로 되돌린 사본을 갱신하면 그 한 줄만 바뀌어 저장소 manifest와 같아집니다.
#[test]
fn bless_changes_only_drifted_lines() {
    let root = repo_root();
    let manifest = root.join(DEFAULT_MANIFEST);
    let dir = manifest.parent().unwrap();
    let original = std::fs::read_to_string(&manifest).unwrap();
    let current = "    expect: \"error:Malformed[Text style 표 형식]\"\n";
    let old = "    expect: \"error:Malformed[trailing bytes]\"\n";
    let entry = original
        .find("    id: document-definition-trailing\n")
        .expect("항목");
    let at = entry + original[entry..].find(current).expect("기대 결과 줄");
    let stale = format!(
        "{}{old}{}",
        &original[..at],
        &original[at + current.len()..]
    );
    let (written, changed) = bless_manifest(&stale, dir).unwrap();
    assert_eq!(changed, ["document-definition-trailing"]);
    assert_eq!(written, original);
    let diff: Vec<(&str, &str)> = stale
        .lines()
        .zip(written.lines())
        .filter(|(a, b)| a != b)
        .collect();
    assert_eq!(diff, [(old.trim_end(), current.trim_end())]);
}

/// 13개 대상이 모두 corpus에 있고 valid·invalid 항목이 모두 있습니다.
#[test]
fn corpus_covers_every_target() {
    let root = repo_root();
    let manifest = root.join(DEFAULT_MANIFEST);
    let corpus = parse_manifest(
        &std::fs::read_to_string(&manifest).unwrap(),
        manifest.parent().unwrap(),
    )
    .unwrap();
    for target in Target::ALL {
        assert!(
            corpus.entries.iter().any(|e| e.target == target),
            "{}",
            target.as_str()
        );
    }
    assert!(corpus.entries.iter().any(|e| e.valid));
    assert!(corpus.entries.iter().any(|e| !e.valid));
}

/// 모든 것을 받아들이는 구현과 오류 이름이 다른 구현은 실패합니다.
#[test]
fn broken_implementations_fail() {
    struct AcceptAll;
    impl Implementation for AcceptAll {
        fn name(&self) -> String {
            "accept-all".into()
        }
        fn strict_error_names(&self) -> bool {
            false
        }
        fn run(&self, target: Target, _input: &[u8]) -> Outcome {
            Outcome::Accepted {
                canonical: target.has_writer().then_some(true),
            }
        }
    }
    struct RenamedErrors;
    impl Implementation for RenamedErrors {
        fn name(&self) -> String {
            "renamed".into()
        }
        fn strict_error_names(&self) -> bool {
            true
        }
        fn run(&self, target: Target, input: &[u8]) -> Outcome {
            match Official.run(target, input) {
                Outcome::Rejected(_) => Outcome::Rejected("Other".into()),
                other => other,
            }
        }
    }
    struct NonCanonicalWriter;
    impl Implementation for NonCanonicalWriter {
        fn name(&self) -> String {
            "non-canonical".into()
        }
        fn strict_error_names(&self) -> bool {
            false
        }
        fn run(&self, target: Target, input: &[u8]) -> Outcome {
            match Official.run(target, input) {
                Outcome::Accepted { canonical: Some(_) } => Outcome::Accepted {
                    canonical: Some(false),
                },
                other => other,
            }
        }
    }
    let (written, _, dir) = blessed_corpus();
    let corpus = parse_manifest(&written, &dir).unwrap();
    let invalid = corpus.entries.iter().filter(|e| !e.valid).count();
    let canonical_true = corpus
        .entries
        .iter()
        .filter(|e| e.canonical == Some(true))
        .count();
    let canonical_false = corpus
        .entries
        .iter()
        .filter(|e| e.canonical == Some(false))
        .count();
    let failed = |implementation: &dyn Implementation| {
        run_corpus(&corpus, implementation)
            .iter()
            .filter(|v| !v.failures.is_empty())
            .count()
    };
    // 거부 항목 전부와 canonical false 항목이 실패.
    assert_eq!(failed(&AcceptAll), invalid + canonical_false);
    assert_eq!(failed(&RenamedErrors), invalid);
    assert_eq!(failed(&NonCanonicalWriter), canonical_true);
    assert!(invalid > 0 && canonical_true > 0 && canonical_false > 0);
}

/// 오류 이름을 다르게 쓰는 외부 구현은 strict가 아니므로 받아들임·거부만 맞으면 통과합니다.
#[test]
fn lenient_names_pass_when_acceptance_matches() {
    struct Lenient;
    impl Implementation for Lenient {
        fn name(&self) -> String {
            "lenient".into()
        }
        fn strict_error_names(&self) -> bool {
            false
        }
        fn run(&self, target: Target, input: &[u8]) -> Outcome {
            match Official.run(target, input) {
                Outcome::Rejected(_) => Outcome::Rejected("E".into()),
                other => other,
            }
        }
    }
    // 거부 항목의 오류 이름이 모두 기준 구현과 달라도 strict가 아닌 구현에서는 실패가 아닙니다.
    let root = repo_root();
    let report = run_manifest(&root.join(DEFAULT_MANIFEST), &root, &Lenient).unwrap();
    assert!(report.passed(), "{:?}", failing_ids(&report));
}

#[test]
fn external_output_protocol() {
    assert_eq!(
        parse_output(Target::Envelope, "ok\ncanonical:true\n"),
        Outcome::Accepted {
            canonical: Some(true)
        }
    );
    assert_eq!(
        parse_output(Target::RestrictedYaml, "ok\n"),
        Outcome::Accepted { canonical: None }
    );
    assert_eq!(
        parse_output(Target::Envelope, "error:BadMagic\n"),
        Outcome::Rejected("BadMagic".into())
    );
    for bad in [
        "",
        "ok\n",
        "error:\n",
        "maybe\n",
        "ok\ncanonical:yes\n",
        "ok\ncanonical:true\nmore\n",
    ] {
        assert!(
            matches!(parse_output(Target::Envelope, bad), Outcome::Failed(_)),
            "{bad:?}"
        );
    }
}

/// 외부 실행 파일 규약으로 붙인 구현도 같은 runner로 판정합니다(셸 스크립트 구현).
#[test]
fn external_program_is_judged_by_protocol() {
    let dir = std::env::temp_dir().join(format!("stellar-conformance-ext-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let script = dir.join("impl.sh");
    std::fs::write(&script, "#!/bin/sh\necho error:Nope\n").unwrap();
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(&script, std::fs::Permissions::from_mode(0o755)).unwrap();
    }
    let ext = external::External::new(&script);
    assert_eq!(
        ext.run(Target::Envelope, b"\x00"),
        Outcome::Rejected("Nope".into())
    );
    let root = repo_root();
    let report = run_manifest(&root.join(DEFAULT_MANIFEST), &root, &ext).unwrap();
    // 모든 항목을 거부하므로 받아들여야 하는 항목만 실패합니다.
    let accepting = report
        .verdicts
        .iter()
        .zip(official_report().verdicts)
        .filter(|(_, official)| matches!(official.outcome, Outcome::Accepted { .. }))
        .count();
    assert_eq!(report.failed(), accepting);
    let _ = std::fs::remove_dir_all(&dir);
}

/// 셸 스크립트 외부 구현. 시험마다 다른 임시 디렉터리를 씁니다(같은 프로세스에서 병렬 실행).
#[cfg(unix)]
fn script_implementation(name: &str, body: &str) -> (PathBuf, PathBuf) {
    use std::os::unix::fs::PermissionsExt;
    let dir =
        std::env::temp_dir().join(format!("stellar-conformance-{name}-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let script = dir.join("impl.sh");
    std::fs::write(&script, format!("#!/bin/sh\n{body}")).unwrap();
    std::fs::set_permissions(&script, std::fs::Permissions::from_mode(0o755)).unwrap();
    (dir, script)
}

/// 끝나지 않는 외부 구현은 시간 제한에서 강제 종료되고 `TimedOut`입니다. runner가 그 구현을 기다리며 멈추지
/// 않습니다.
#[cfg(unix)]
#[test]
fn external_program_past_time_limit_times_out() {
    let (dir, script) = script_implementation("hang", "exec sleep 30\n");
    let limit = Duration::from_millis(300);
    let ext = external::External::new(&script).with_timeout(limit);
    let started = std::time::Instant::now();
    assert_eq!(
        ext.run(Target::Envelope, b"\x00"),
        Outcome::TimedOut { limit }
    );
    assert!(
        started.elapsed() < Duration::from_secs(10),
        "{:?}",
        started.elapsed()
    );
    let _ = std::fs::remove_dir_all(&dir);
}

/// 출력하고 끝났어도 자손이 표준 출력을 잡고 있으면 끝나지 않은 것입니다. runner는 자손이 끝날 때까지 기다리지
/// 않고 시간 제한에서 `TimedOut`으로 끝냅니다.
#[cfg(unix)]
#[test]
fn descendant_holding_stdout_times_out() {
    let (dir, script) = script_implementation("descendant", "echo error:Nope\nsleep 5 &\n");
    let limit = Duration::from_millis(300);
    let ext = external::External::new(&script).with_timeout(limit);
    let started = std::time::Instant::now();
    assert_eq!(
        ext.run(Target::Envelope, b"\x00"),
        Outcome::TimedOut { limit }
    );
    assert!(
        started.elapsed() < Duration::from_secs(4),
        "{:?}",
        started.elapsed()
    );
    let _ = std::fs::remove_dir_all(&dir);
}

/// 시계로 나타낼 수 없을 만큼 긴 시간 제한(`--timeout`의 큰 초 값)은 제한이 없는 것과 같습니다. runner가 마감
/// 시각을 계산하다 panic하지 않고 구현의 결과를 판정합니다.
#[cfg(unix)]
#[test]
fn time_limit_beyond_clock_range_means_no_limit() {
    let (dir, script) = script_implementation("huge-timeout", "printf 'ok\\ncanonical:true\\n'\n");
    let ext = external::External::new(&script).with_timeout(Duration::MAX);
    assert_eq!(
        ext.run(Target::Envelope, b"\x00"),
        Outcome::Accepted {
            canonical: Some(true)
        }
    );
    std::fs::create_dir_all(dir.join("binary")).unwrap();
    std::fs::write(dir.join("binary/a.hex"), "00\n").unwrap();
    let manifest = dir.join("manifest.yaml");
    let text = minimal_entry("    validity: valid\n    expect: ok\n    canonical: \"true\"\n")
        .replace(
            &format!("sha256:{}", "0".repeat(64)),
            &ContentHash::compute(b"00\n").to_string(),
        );
    std::fs::write(&manifest, text).unwrap();
    let args = cli_args(&[
        "--manifest",
        manifest.to_str().unwrap(),
        "--implementation",
        script.to_str().unwrap(),
        "--timeout",
        &u64::MAX.to_string(),
    ]);
    assert_eq!(run_cli(&args, &dir), Ok(()));
    let _ = std::fs::remove_dir_all(&dir);
}

/// 표준 출력이 상한을 넘으면 더 읽지 않고 강제 종료한 뒤 판정 실패입니다.
#[cfg(unix)]
#[test]
fn external_output_over_limit_fails() {
    let (dir, script) = script_implementation("flood", "exec yes error:Nope\n");
    let ext = external::External::new(&script);
    let outcome = ext.run(Target::Envelope, b"\x00");
    assert!(
        matches!(&outcome, Outcome::Failed(reason) if reason.contains("bytes를 넘습니다")),
        "{outcome:?}"
    );
    let _ = std::fs::remove_dir_all(&dir);
}

/// 시간 제한을 넘긴 항목은 판정 실패이고 보고서가 따로 셉니다.
#[test]
fn timed_out_entries_fail_and_are_counted() {
    struct Hangs;
    impl Implementation for Hangs {
        fn name(&self) -> String {
            "hangs".into()
        }
        fn strict_error_names(&self) -> bool {
            false
        }
        fn run(&self, _target: Target, _input: &[u8]) -> Outcome {
            Outcome::TimedOut {
                limit: Duration::from_millis(5),
            }
        }
    }
    let root = repo_root();
    let report = run_manifest(&root.join(DEFAULT_MANIFEST), &root, &Hangs).unwrap();
    assert!(!report.verdicts.is_empty());
    assert_eq!(report.failed(), report.verdicts.len());
    assert_eq!(report.timed_out(), report.verdicts.len());
    assert!(!report.passed());
    assert!(report
        .verdicts
        .iter()
        .all(|v| v.failures == ["시간 제한 5 ms 안에 끝나지 않음"]));
}

fn cli_args(args: &[&str]) -> Vec<String> {
    args.iter().map(|s| (*s).to_owned()).collect()
}

/// `--timeout`은 외부 구현에만 쓰고 1 이상의 초입니다. 그 밖은 입력 오류(64)이며 아무것도 실행하지 않습니다.
#[test]
fn timeout_flag_needs_external_implementation_and_positive_seconds() {
    let root = repo_root();
    for bad in [
        &["--timeout", "5"][..],
        &["--bless", "--timeout", "5"],
        &["--implementation", "impl", "--timeout", "0"],
        &["--implementation", "impl", "--timeout", "abc"],
        &["--implementation", "impl", "--timeout"],
    ] {
        assert_eq!(run_cli(&cli_args(bad), &root).unwrap_err().0, 64, "{bad:?}");
    }
}

/// `--timeout`이 외부 구현의 실행마다 적용됩니다. 기본 제한(10초)이면 끝나지 않을 시간 안에 끝납니다.
#[cfg(unix)]
#[test]
fn timeout_flag_limits_each_external_run() {
    let (dir, script) = script_implementation("cli-timeout", "exec sleep 30\n");
    std::fs::create_dir_all(dir.join("binary")).unwrap();
    std::fs::write(dir.join("binary/a.hex"), "00\n").unwrap();
    let manifest = dir.join("manifest.yaml");
    std::fs::write(
        &manifest,
        minimal_entry("    validity: valid\n    expect: ok\n    canonical: \"true\"\n"),
    )
    .unwrap();
    let started = std::time::Instant::now();
    let args = cli_args(&[
        "--manifest",
        manifest.to_str().unwrap(),
        "--implementation",
        script.to_str().unwrap(),
        "--timeout",
        "1",
    ]);
    assert_eq!(run_cli(&args, &dir).unwrap_err().0, 65);
    assert!(
        started.elapsed() < Duration::from_secs(8),
        "{:?}",
        started.elapsed()
    );
    let _ = std::fs::remove_dir_all(&dir);
}

fn minimal_entry(extra: &str) -> String {
    format!(
        "schema_version: \"1\"\nname: t\nlicense:\n  status: undecided\ncontent: synthetic\nbaseline_commit: x\nentries:\n  -\n    id: a\n    file: \"binary/a.hex\"\n    target: envelope\n{extra}    spec: s\n    description: d\n    origin: generated\n    sha256: \"sha256:{}\"\n",
        "0".repeat(64)
    )
}

#[test]
fn schema_rejects_inconsistent_entries() {
    let dir = Path::new(".");
    let ok = minimal_entry("    validity: valid\n    expect: ok\n    canonical: \"true\"\n");
    assert!(parse_manifest(&ok, dir).is_ok());
    let cases = [
        // valid인데 거부 기대.
        "    validity: valid\n    expect: \"error:X\"\n",
        // writer 있는 대상의 받아들임 항목에 canonical 없음.
        "    validity: valid\n    expect: ok\n",
        // 거부 항목에 canonical.
        "    validity: invalid\n    expect: \"error:X\"\n    canonical: \"true\"\n",
        // expect 형식.
        "    validity: invalid\n    expect: \"err\"\n",
        // 알 수 없는 키.
        "    validity: invalid\n    expect: \"error:X\"\n    note: n\n",
    ];
    for extra in cases {
        assert!(
            parse_manifest(&minimal_entry(extra), dir).is_err(),
            "{extra}"
        );
    }
    let bad_target = ok.replace("target: envelope", "target: png");
    assert!(parse_manifest(&bad_target, dir).is_err());
    let escaping = ok.replace("binary/a.hex", "../a.hex");
    assert!(parse_manifest(&escaping, dir).is_err());
    let copied_without_source = ok.replace("origin: generated", "origin: copied");
    assert!(parse_manifest(&copied_without_source, dir).is_err());
}

#[test]
fn json_schema_lists_every_target() {
    let schema = expected_result_schema();
    for target in Target::ALL {
        assert!(schema.contains(&format!("\"{}\"", target.as_str())));
    }
    assert!(schema.contains("stellar.conformance-expected-result.v1"));
    // 중괄호 균형(형식 깨짐 방지).
    let open = schema.matches('{').count();
    let close = schema.matches('}').count();
    assert_eq!(open, close);
}
