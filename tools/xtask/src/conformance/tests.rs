//! conformance runner 시험 (XXVIII.2.2).

use std::path::{Path, PathBuf};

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

/// 저장소 corpus에서 기대 결과가 공식 구현과 어긋난 항목(corpus 기준 commit 뒤 기준 구현이 바뀜).
///
/// `document-definition-trailing`: 문서 정의 뒤 bytes를 Text style 표로 읽게 된 뒤(text_styles) 오류 이유가
/// `trailing bytes`에서 `Text style 표 형식`으로 바뀌었습니다. 거부 판정은 같습니다. 다만 의미 명세 §2.5는
/// 아직 "끝 잔여 bytes는 거부"라고만 적고 있어, 기준 구현이 문서 정의 뒤 유효한 Text style 표를 받아들이는 것은
/// 명세와 다릅니다. 이름만 갱신(`--bless`)하면 이 차이가 가려지므로, corpus·명세 소유 작업이 §2.5와 corpus
/// 항목(Text style 표가 붙은 정의 등)을 함께 고친 뒤 이 목록을 비웁니다(ADR-0144 결정 4).
const KNOWN_DRIFT: [&str; 1] = ["document-definition-trailing"];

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
    assert!(verdicts.len() >= 61);
}

/// 갱신은 어긋난 항목의 기대 결과 줄만 바꿉니다. 같은 manifest를 기준 writer로 다시 쓰면 bytes가 같습니다.
#[test]
fn bless_changes_only_drifted_lines() {
    let root = repo_root();
    let original = std::fs::read_to_string(root.join(DEFAULT_MANIFEST)).unwrap();
    let reloaded = stellar_project::yaml::load_restricted(&original).unwrap();
    assert_eq!(stellar_project::yaml::write_canonical(&reloaded), original);
    let (written, _, _) = blessed_corpus();
    let before: Vec<&str> = original.lines().collect();
    let after: Vec<&str> = written.lines().collect();
    assert_eq!(before.len(), after.len());
    let diff: Vec<(&str, &str)> = before
        .iter()
        .zip(&after)
        .filter(|(a, b)| a != b)
        .map(|(a, b)| (*a, *b))
        .collect();
    assert_eq!(
        diff,
        [(
            "    expect: \"error:Malformed[trailing bytes]\"",
            "    expect: \"error:Malformed[Text style 표 형식]\""
        )]
    );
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
    // 이름만 다른 어긋남(KNOWN_DRIFT)은 strict가 아닌 구현에서 실패가 아닙니다.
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
