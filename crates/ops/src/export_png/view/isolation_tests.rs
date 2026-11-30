//! 저장 View 내보내기의 이미지 asset 해석 위치 시험 (ADR-0160 결정 4·5).
//!
//! worker 자리에는 `/bin/sh` 흉내 worker를 둡니다. 정상 응답은 같은 job의 실제 응답 frame([`respond`])을 미리 만들어
//! 되돌려 주므로 frame codec과 host 해석은 실제 경로입니다. 흉내 worker가 받은 요청 frame(bytes·decoder 상한·메모리
//! 상한)도 확인합니다. 실제 worker 실행 파일과의 결과 동일성은 `tools/stellar-parser-worker/tests/isolation.rs`가
//! 확인합니다.

use std::path::{Path, PathBuf};
use std::time::Duration;

use super::*;
use crate::export_png::fixture::{document_id, save_image_project, solid_png, view_id, Variant};
use crate::export_svg::{render_view_svg_with, ViewSvgError};
use crate::parser_isolation::{worker_failure_hint, ParserIsolation, WorkerFailure, WorkerProcess};
use crate::snapshot::open_snapshot;
use crate::test_support::{scaffold_project, TempDir};
use stellar_assets::isolate::frame::{read_payload, read_request_header, RequestHeader};
use stellar_assets::isolate::{respond, IsolatedJob, ParserKind, WorkerLimits};
use stellar_export::png::{decode_png, DecodeLimits};
use stellar_parser_worker::png::{png_check_memory_bytes, PngCheckJob};

const GREEN: [u8; 4] = [0, 200, 0, 255];

fn image_project(label: &str, png: &[u8]) -> TempDir {
    let dir = TempDir::new(label);
    scaffold_project(&dir.path);
    save_image_project(&dir.path, png);
    dir
}

fn request(dir: &TempDir) -> ViewPngRequest {
    ViewPngRequest {
        document: document_id(),
        view: view_id(),
        scale: 1.0,
        profile: "srgb".into(),
        background: None,
        output: dir.path.join("out.png"),
        accept_issues: false,
        omit_skipped: false,
    }
}

fn svg_request(dir: &TempDir, accept: bool) -> ViewExportRequest {
    let mut request = request(dir).view_request();
    request.output = dir.path.join("out.svg");
    request.accept_issues = accept;
    request.omit_skipped = accept;
    request
}

fn shell(script: &str, args: &[&Path], limits: WorkerLimits) -> ParserIsolation {
    let mut argv = vec!["-c".into(), script.into()];
    argv.extend(args.iter().map(|path| path.as_os_str().to_owned()));
    ParserIsolation::Worker(WorkerProcess {
        program: "/bin/sh".into(),
        args: argv,
        limits,
    })
}

/// 미리 만든 응답 frame을 돌려주는 흉내 worker. 불린 횟수를 `count` 파일에 한 줄씩 남기고, 마지막으로 받은 요청 frame을
/// `request.bin`에 남깁니다([`sent_check`]).
fn replay_worker(dir: &Path, png: &[u8]) -> (ParserIsolation, PathBuf) {
    let reply = respond::<PngCheckJob>(
        PngCheckJob {
            bytes: png.to_vec(),
            limits: DecodeLimits::default(),
        }
        .encode_request(),
    );
    let reply_path = dir.join("reply.bin");
    let mut file = std::fs::File::create(&reply_path).unwrap();
    reply.write_to(&mut file).unwrap();
    let count = dir.join("calls.txt");
    let request = dir.join("request.bin");
    let policy = shell(
        r#"/bin/cat > "$2"; echo call >> "$1"; /bin/cat "$0""#,
        &[&reply_path, &count, &request],
        WorkerLimits::default(),
    );
    (policy, count)
}

/// 흉내 worker가 마지막으로 받은 요청 frame의 header와 PNG 검사 job.
fn sent_check(count: &Path) -> (RequestHeader, PngCheckJob) {
    let sent = std::fs::read(count.with_file_name("request.bin")).unwrap();
    let mut input = &sent[..];
    let header = read_request_header(&mut input).unwrap();
    let payload = read_payload(&mut input, header.payload_len, u64::MAX).unwrap();
    assert!(input.is_empty(), "요청 frame 뒤에 남는 byte");
    (header, PngCheckJob::decode_request(&payload).unwrap())
}

/// 호출 지점은 asset 내용 그대로를 렌더 재해석과 같은 decoder 상한으로 보내고, worker 메모리 상한은 그 상한에서 계산한
/// 검사 상한입니다(ADR-0160 결정 5와 개정).
fn assert_sent_check(count: &Path, png: &[u8]) {
    let (header, job) = sent_check(count);
    assert_eq!(header.kind, ParserKind::PngCheck);
    assert_eq!(job.bytes, png);
    assert_eq!(job.limits, DecodeLimits::default());
    let expected = png_check_memory_bytes(png.len(), DecodeLimits::default())
        .max(WorkerLimits::default().memory_bytes);
    assert_eq!(header.memory_limit, expected);
    assert!(header.memory_limit > WorkerLimits::default().memory_bytes);
}

fn calls(count: &Path) -> usize {
    std::fs::read_to_string(count)
        .map(|text| text.lines().count())
        .unwrap_or(0)
}

fn pixel(png: &stellar_export::png::DecodedPng, x: u32, y: u32) -> [u8; 4] {
    let at = ((y * png.width + x) * 4) as usize;
    png.rgba[at..at + 4].try_into().unwrap()
}

/// worker 정책은 이미지 asset을 내보내기 하나에 한 번만 worker에서 검사하고, 결과 PNG는 in-process와 byte 단위로
/// 같습니다.
#[test]
fn image_assets_are_checked_once_in_the_worker_and_render_the_same_bytes() {
    let png = solid_png(4, 2, GREEN);
    let dir = image_project("png-isolation-same", &png);
    let snapshot = open_snapshot(&dir.path).unwrap();

    let local = render_view_png_with(&snapshot, &request(&dir), &ParserIsolation::InProcess)
        .expect("in-process 내보내기");
    let decoded = decode_png(local.file.bytes(), DecodeLimits::default()).unwrap();
    // Image 13은 root 기준 (20, 5)에 4×2로 그립니다.
    assert_eq!(pixel(&decoded, 21, 6), GREEN);
    assert_eq!(pixel(&decoded, 0, 0), [255, 0, 0, 255]);

    let work = TempDir::new("png-isolation-same-worker");
    let (worker, count) = replay_worker(&work.path, &png);
    let remote = render_view_png_with(&snapshot, &request(&dir), &worker).expect("worker 내보내기");
    assert_eq!(remote.file.bytes(), local.file.bytes());
    // 사전 진단·렌더가 같은 asset을 여러 번 묻지만 worker는 한 번만 띄웁니다.
    assert_eq!(calls(&count), 1);
    assert_sent_check(&count, &png);

    // 파일 저장 경로와 SVG도 같은 정책을 씁니다.
    let saved = export_view_png_with(&snapshot, &request(&dir), &worker).unwrap();
    assert_eq!(
        std::fs::read(&saved.saved.path).unwrap(),
        local.file.bytes()
    );
    assert_eq!(calls(&count), 2);
    let svg = render_view_svg_with(&snapshot, &svg_request(&dir, false), &worker).unwrap();
    assert!(svg.document.as_bytes().len() > png.len());
    assert_eq!(calls(&count), 3);
    assert_sent_check(&count, &png);
}

/// worker가 결과를 내지 못하면(crash·worker 없음·시간·메모리 상한) 내보내기는 거부이고 파일을 쓰지 않습니다. 진단 확인
/// (`accept_issues`)으로도 넘기지 않고 in-process로 대신 해석하지 않습니다.
#[test]
fn worker_failures_reject_the_export_without_writing() {
    let png = solid_png(4, 2, GREEN);
    let dir = image_project("png-isolation-fail", &png);
    let snapshot = open_snapshot(&dir.path).unwrap();
    let crash = shell("kill -SEGV $$", &[], WorkerLimits::default());
    let missing = ParserIsolation::Worker(WorkerProcess::new("/nonexistent/stellar-parser-worker"));
    let slow = shell(
        "/bin/sleep 5",
        &[],
        WorkerLimits {
            timeout: Duration::from_millis(200),
            ..WorkerLimits::default()
        },
    );
    let memory = shell(
        "/bin/cat > /dev/null; exit 86",
        &[],
        WorkerLimits::default(),
    );
    for (policy, expected) in [
        (&crash, "비정상 종료"),
        (&missing, "worker를 시작하지 못했습니다"),
        (&slow, "시간 상한"),
        (&memory, "메모리 상한"),
    ] {
        let mut req = request(&dir);
        req.accept_issues = true;
        req.omit_skipped = true;
        let error = export_view_png_with(&snapshot, &req, policy).unwrap_err();
        let ViewPngError::Rejected(message) = &error else {
            panic!("거부여야 합니다: {error:?}");
        };
        assert!(message.contains(&image_asset_text()), "{message}");
        assert!(message.contains(expected), "{message}");
        assert!(!req.output.exists(), "파일을 쓰지 않아야 합니다");
        assert!(matches!(
            render_view_svg_with(&snapshot, &svg_request(&dir, true), policy),
            Err(ViewSvgError::Prepare(ViewExportError::Rejected(_)))
        ));
    }
    // worker 없음·메모리·시간 상한은 설정 값에 맞춘 고치는 방법을 함께 알리고, crash는 앱 안 해석을 권하지 않습니다.
    for (policy, failure) in [
        (
            &missing,
            WorkerFailure::SpawnFailed(std::io::ErrorKind::NotFound),
        ),
        (&memory, WorkerFailure::MemoryLimitExceeded),
        (&slow, WorkerFailure::TimedOut),
    ] {
        let error = render_view_png_with(&snapshot, &request(&dir), policy).unwrap_err();
        if let Some(hint) = worker_failure_hint(&failure) {
            assert!(error.to_string().contains(&format!(" ({hint})")), "{error}");
        }
    }
    let error = render_view_png_with(&snapshot, &request(&dir), &missing).unwrap_err();
    assert!(error
        .to_string()
        .contains("stellar-parser-worker)이 필요합니다"));
    assert_eq!(worker_failure_hint(&WorkerFailure::Crashed), None);
    let error = render_view_png_with(&snapshot, &request(&dir), &crash).unwrap_err();
    assert!(!error.to_string().contains("in-process"), "{error}");
    // 같은 process에서 다음 내보내기는 그대로 동작합니다.
    assert!(render_view_png_with(&snapshot, &request(&dir), &ParserIsolation::InProcess).is_ok());
}

fn image_asset_text() -> String {
    crate::export_png::fixture::image_asset_id().to_string()
}

/// parser가 거부한 이미지(잘린 PNG)는 두 정책에서 같은 결과입니다: 이전처럼 읽을 수 없는 이미지 진단이고 확인하면 빼고
/// 그립니다.
#[test]
fn typed_rejections_are_unreadable_images_in_both_policies() {
    let mut png = solid_png(4, 2, GREEN);
    png.truncate(png.len() - 20);
    let dir = image_project("png-isolation-typed", &png);
    let snapshot = open_snapshot(&dir.path).unwrap();
    let work = TempDir::new("png-isolation-typed-worker");
    let (worker, count) = replay_worker(&work.path, &png);
    let local = render_view_png_with(&snapshot, &request(&dir), &ParserIsolation::InProcess);
    let remote = render_view_png_with(&snapshot, &request(&dir), &worker);
    let (Err(ViewPngError::ConfirmationRequired(a)), Err(ViewPngError::ConfirmationRequired(b))) =
        (local, remote)
    else {
        panic!("두 정책 모두 확인이 필요한 진단이어야 합니다");
    };
    assert_eq!(a, b);
    assert_eq!(calls(&count), 1);
    assert_sent_check(&count, &png);
    let mut accepted = request(&dir);
    accepted.accept_issues = true;
    let local = render_view_png_with(&snapshot, &accepted, &ParserIsolation::InProcess).unwrap();
    let remote = render_view_png_with(&snapshot, &accepted, &worker).unwrap();
    assert_eq!(local.file.bytes(), remote.file.bytes());
    assert_eq!(local.accepted, remote.accepted);
}

/// 이미지가 없는 View는 정책과 무관하게 worker를 띄우지 않습니다.
#[test]
fn views_without_images_never_start_a_worker() {
    let dir = TempDir::new("png-isolation-plain");
    scaffold_project(&dir.path);
    crate::test_support::save_documents(
        &dir.path,
        &[&crate::export_png::fixture::document(Variant::Plain)],
    );
    let snapshot = open_snapshot(&dir.path).unwrap();
    let missing = ParserIsolation::Worker(WorkerProcess::new("/nonexistent/stellar-parser-worker"));
    assert!(render_view_png_with(&snapshot, &request(&dir), &missing).is_ok());
}

/// 측정용 프로젝트를 `STELLAR_MEASURE_PROJECT` 폴더에 씁니다(이미지 한 변 `STELLAR_MEASURE_IMAGE_SIZE`, 기본 1024).
/// `STELLAR_MEASURE_IMAGE_FILE`이 있으면 그 PNG 파일을 이미지 asset으로 씁니다(경계 크기 입력 확인).
/// `stellar export png` 실행 시간을 정책별로 잴 때 씁니다(ADR-0160 Performance). 판정하지 않습니다.
#[test]
#[ignore = "측정 전용"]
fn write_measurement_project() {
    let Some(root) = std::env::var_os("STELLAR_MEASURE_PROJECT") else {
        return;
    };
    let size = std::env::var("STELLAR_MEASURE_IMAGE_SIZE")
        .ok()
        .and_then(|text| text.parse().ok())
        .unwrap_or(1024);
    let root = PathBuf::from(root);
    scaffold_project(&root);
    // `STELLAR_MEASURE_PLAIN`이 있으면 이미지가 없는 문서를 씁니다(이미지 없는 내보내기의 비용 비교).
    if std::env::var_os("STELLAR_MEASURE_PLAIN").is_some() {
        crate::test_support::save_documents(
            &root,
            &[&crate::export_png::fixture::document(Variant::Plain)],
        );
    } else if let Some(file) = std::env::var_os("STELLAR_MEASURE_IMAGE_FILE") {
        save_image_project(&root, &std::fs::read(file).unwrap());
    } else {
        save_image_project(&root, &solid_png(size, size, GREEN));
    }
    // `STELLAR_MEASURE_TRUST`가 있으면 현재 사용자 데이터 위치의 신뢰 저장소에 이 프로젝트를 등록합니다.
    if std::env::var_os("STELLAR_MEASURE_TRUST").is_some() {
        let data = crate::trusted::os_trust_data_dir().expect("사용자 데이터 위치");
        let identity = stellar_project::identity::ProjectIdentity::new(
            crate::test_support::project_id(),
            &root,
        )
        .unwrap();
        stellar_project::trust_store::FileTrustStore::open(&data)
            .unwrap()
            .grant(&identity)
            .unwrap();
    }
    println!("{} {}", root.display(), view_id());
}
