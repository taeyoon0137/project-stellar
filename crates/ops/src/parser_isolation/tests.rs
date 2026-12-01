//! 정책 결정과 글꼴 검사 시험 (ADR-0160).

use std::path::{Path, PathBuf};

use super::*;
use crate::test_support::{project_id, scaffold_project, TempDir};
use stellar_assets::isolate::{IsolatedJob, ParserKind, ReplyStatus, ResponseFrame, WorkerLimits};
use stellar_parser_worker::font::FontProbeError;
use stellar_parser_worker::font::{FontLoadError, LineMetrics};
use stellar_parser_worker::font::{FontProbeJob, FontProbeReport};

fn shell(script: &str, args: &[&Path]) -> ParserIsolation {
    let mut argv = vec!["-c".into(), script.into()];
    argv.extend(args.iter().map(|path| path.as_os_str().to_owned()));
    ParserIsolation::Worker(WorkerProcess {
        program: "/bin/sh".into(),
        args: argv,
        limits: WorkerLimits::default(),
    })
}

/// 미리 쓴 응답 frame을 돌려주고 받은 요청을 `request` 파일에 남기는 흉내 worker.
fn replay(dir: &Path, reply: ResponseFrame) -> (ParserIsolation, PathBuf) {
    let reply_path = dir.join("reply.bin");
    reply
        .write_to(&mut std::fs::File::create(&reply_path).unwrap())
        .unwrap();
    let request = dir.join("request.bin");
    let policy = shell(
        r#"/bin/cat > "$1"; /bin/cat "$0""#,
        &[&reply_path, &request],
    );
    (policy, request)
}

fn report() -> FontProbeReport {
    FontProbeReport {
        face_index: 1,
        units_per_em: 1000,
        glyph_count: 4,
        line_metrics: LineMetrics {
            ascender: 800,
            descender: -200,
            line_gap: 0,
        },
        missing_chars: 0,
        shaped_glyphs: 10,
        outlined_glyphs: 4,
        outline_failures: 0,
    }
}

#[test]
fn in_process_font_check_never_reads_or_spawns() {
    let check = ParserFontCheck::new(ParserIsolation::InProcess);
    assert!(!check.enabled());
    assert_eq!(check.check(b"not a font", 3), Ok(()));
}

/// worker 정책의 글꼴 검사는 bytes·face index를 worker에 보내고, 통과·typed 거부·worker 실패를 나눠 돌려줍니다.
#[test]
fn worker_font_check_maps_pass_rejection_and_failure() {
    let dir = TempDir::new("font-check-replay");
    let (pass, request) = replay(
        &dir.path,
        ResponseFrame {
            kind: ParserKind::FontProbe,
            status: ReplyStatus::Parsed,
            payload: FontProbeJob::encode_output(&report()),
        },
    );
    let check = ParserFontCheck::new(pass);
    assert!(check.enabled());
    assert_eq!(check.check(b"font bytes", 1), Ok(()));
    // worker가 받은 요청은 같은 bytes·face index의 검사 job입니다.
    let sent = std::fs::read(&request).unwrap();
    let header = stellar_assets::isolate::frame::read_request_header(&mut &sent[..]).unwrap();
    assert_eq!(header.kind, ParserKind::FontProbe);
    let job =
        FontProbeJob::decode_request(&sent[stellar_assets::isolate::frame::HEADER_LEN..]).unwrap();
    assert_eq!(job.0.bytes, b"font bytes");
    assert_eq!(job.0.face_index, 1);

    let rejection = FontProbeError::Load(FontLoadError::NotSfnt);
    let (reject, _) = replay(
        &dir.path,
        ResponseFrame {
            kind: ParserKind::FontProbe,
            status: ReplyStatus::Rejected,
            payload: FontProbeJob::encode_rejection(&rejection),
        },
    );
    assert_eq!(
        ParserFontCheck::new(reject).check(b"x", 0),
        Err(FontCheckFailure::Rejected(rejection))
    );

    let crash = ParserFontCheck::new(shell("kill -SEGV $$", &[]));
    assert!(matches!(
        crash.check(b"x", 0),
        Err(FontCheckFailure::Worker(WorkerDiagnostic {
            failure: WorkerFailure::Crashed,
            ..
        }))
    ));
    let missing = ParserFontCheck::new(ParserIsolation::Worker(WorkerProcess::new(
        "/nonexistent/stellar-parser-worker",
    )));
    assert!(matches!(
        missing.check(b"x", 0),
        Err(FontCheckFailure::Worker(WorkerDiagnostic {
            failure: WorkerFailure::SpawnFailed(_),
            ..
        }))
    ));
}

/// `auto`는 신뢰 저장소가 신뢰한 프로젝트만 in-process이고, 저장소·identity를 확인하지 못하면 worker입니다. 다른
/// 설정은 신뢰 저장소를 읽지 않습니다.
#[test]
fn auto_policy_follows_the_trust_store_and_fails_closed() {
    let project = TempDir::new("isolation-trust-project");
    scaffold_project(&project.path);
    let data = TempDir::new("isolation-trust-data");
    let identity = ProjectIdentity::new(project_id(), &project.path).unwrap();
    let trusted = || project_trusted(&project.path, project_id(), Some(data.path.clone()));

    assert!(!trusted(), "등록 전에는 신뢰하지 않음");
    FileTrustStore::open(&data.path)
        .unwrap()
        .grant(&identity)
        .unwrap();
    assert!(trusted());
    // 다른 프로젝트 id·없는 경로·없는 저장소는 신뢰하지 않음입니다.
    let other = crate::export_png::fixture::id(77);
    assert!(!project_trusted(
        &project.path,
        other,
        Some(data.path.clone())
    ));
    assert!(!project_trusted(
        &project.path.join("missing"),
        project_id(),
        Some(data.path.clone())
    ));
    assert!(!project_trusted(&project.path, project_id(), None));

    let worker = || WorkerProcess::new("/opt/worker");
    assert_eq!(
        resolve(IsolationSetting::Auto, trusted, worker),
        ParserIsolation::InProcess
    );
    assert_eq!(
        resolve(IsolationSetting::Auto, || false, worker),
        ParserIsolation::Worker(worker())
    );
    let asked = std::cell::Cell::new(false);
    for (setting, expected) in [
        (IsolationSetting::Worker, ParserIsolation::Worker(worker())),
        (IsolationSetting::InProcess, ParserIsolation::InProcess),
    ] {
        let policy = resolve(
            setting,
            || {
                asked.set(true);
                true
            },
            worker,
        );
        assert_eq!(policy, expected);
    }
    assert!(!asked.get(), "auto가 아니면 신뢰 저장소를 읽지 않습니다");
}

/// `stellar.yaml`을 읽지 못하는 루트는 신뢰하지 않은 프로젝트로 봅니다(설정이 없을 때 worker).
#[test]
fn unreadable_project_roots_are_untrusted() {
    let empty = TempDir::new("isolation-not-a-project");
    std::fs::create_dir_all(&empty.path).unwrap();
    if IsolationSetting::from_env() == IsolationSetting::Auto {
        assert!(matches!(
            root_parser_isolation(&empty.path),
            ParserIsolation::Worker(_)
        ));
    }
}

/// worker 실패 안내는 설정 값에 맞습니다: `auto`(없음·빈 값)만 프로젝트 신뢰를 안내하고, `worker`·모르는 값은 그 값이
/// 신뢰한 프로젝트도 worker로 보낸다고 알립니다. `in-process` 설정에서 worker를 썼다면(호출자가 정책을 직접 넘김) 설정
/// 안내가 없습니다. crash 같은 parser 실패에는 앱 안 해석을 권하지 않습니다.
#[test]
fn failure_hints_follow_the_setting_value() {
    use std::ffi::OsStr;
    let spawn = WorkerFailure::SpawnFailed(std::io::ErrorKind::NotFound);
    let memory = WorkerFailure::MemoryLimitExceeded;
    for auto in [None, Some(OsStr::new("")), Some(OsStr::new("auto"))] {
        let hint = failure_hint(&spawn, auto).unwrap();
        assert!(
            hint.contains("stellar-parser-worker)이 필요합니다"),
            "{hint}"
        );
        assert!(hint.contains("프로젝트를 신뢰하거나"), "{hint}");
        assert!(
            hint.contains("STELLAR_PARSER_ISOLATION=in-process"),
            "{hint}"
        );
        let hint = failure_hint(&memory, auto).unwrap();
        assert!(hint.contains("이 이미지를 믿을 수 있으면"), "{hint}");
        assert!(hint.contains("프로젝트를 신뢰하거나"), "{hint}");
    }
    let worker = failure_hint(&spawn, Some(OsStr::new("worker"))).unwrap();
    assert!(!worker.contains("프로젝트를 신뢰하거나"), "{worker}");
    assert!(
        worker.contains("STELLAR_PARSER_ISOLATION=worker이면 신뢰한 프로젝트도 worker에서"),
        "{worker}"
    );
    assert!(
        worker.contains("STELLAR_PARSER_ISOLATION=in-process로 두면"),
        "{worker}"
    );
    let unknown = failure_hint(&WorkerFailure::TimedOut, Some(OsStr::new("off"))).unwrap();
    assert!(!unknown.contains("프로젝트를 신뢰하거나"), "{unknown}");
    assert!(
        unknown
            .contains("STELLAR_PARSER_ISOLATION 값 \"off\"은(는) 모르는 값이라 worker로 읽으므로"),
        "{unknown}"
    );
    assert_eq!(
        failure_hint(&spawn, Some(OsStr::new("in-process"))).as_deref(),
        Some("parser worker 실행 파일(stellar-parser-worker)이 필요합니다")
    );
    assert_eq!(failure_hint(&memory, Some(OsStr::new("in-process"))), None);
    for failure in [
        WorkerFailure::Crashed,
        WorkerFailure::NoReply,
        WorkerFailure::BadRequest("x".into()),
    ] {
        assert_eq!(failure_hint(&failure, None), None, "{failure}");
    }
}
