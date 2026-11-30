//! 프리뷰 입력 기록·재생 (XXX.4.2): 입력 재생 파일 형식으로 기록하고 재생해 같은 값 trace를 재현합니다. 기록 파일은
//! 프로젝트 밖 사용자 위치에만 둡니다. 검증 기준: 기록→재생 trace byte-identical, 프로젝트 working tree 변경 0.

mod prototype_common;

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::process::Command;

use prototype_common::*;
use stellar_core_types::typed_value::TypedValue;
use stellar_document::context::fixtures::sid;
use stellar_document::view_variant::condition::Assignment;
use stellar_document::view_variant::variable::{VariableValue, ViewVariableId};
use stellar_prototype::gesture::PointerInput;
use stellar_prototype::presentation::{FixedEnvironment, PresentationInput, PresentationPreview};
use stellar_prototype::recording::{
    record_view, replay_view, subject_bytes, PreviewRecording, RecordingSubject, ReplayError,
    RECORDING_EXTENSION,
};
use stellar_prototype::session::{SessionConfig, TickInput};
use stellar_runtime::preview_recording::{
    default_dir, load, save, save_named, subject_hash, RecordingStoreError, RECORDINGS_DIR,
};

struct TempDir(PathBuf);

impl TempDir {
    fn new(tag: &str) -> TempDir {
        let n = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_nanos())
            .unwrap_or(0);
        let path = std::env::temp_dir().join(format!(
            "stellar-prototype-recording-{tag}-{}-{n}",
            std::process::id()
        ));
        std::fs::create_dir_all(&path).unwrap();
        TempDir(std::fs::canonicalize(&path).unwrap())
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// 프로젝트 폴더 전체(경로 → bytes).
fn snapshot(root: &Path) -> BTreeMap<PathBuf, Vec<u8>> {
    let mut out = BTreeMap::new();
    let mut stack = vec![root.to_path_buf()];
    while let Some(dir) = stack.pop() {
        for entry in std::fs::read_dir(&dir).unwrap() {
            let path = entry.unwrap().path();
            if path.is_dir() {
                stack.push(path);
            } else {
                out.insert(
                    path.strip_prefix(root).unwrap().to_path_buf(),
                    std::fs::read(&path).unwrap(),
                );
            }
        }
    }
    out
}

fn git(root: &Path, args: &[&str]) -> Option<String> {
    let output = Command::new("git")
        .args(args)
        .current_dir(root)
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .env("HOME", root)
        .output()
        .ok()?;
    output
        .status
        .success()
        .then(|| String::from_utf8_lossy(&output.stdout).into_owned())
}

/// 프로젝트 fixture: Git 저장소 하나와 커밋한 원본 파일.
fn project() -> TempDir {
    let dir = TempDir::new("project");
    std::fs::create_dir_all(dir.0.join("design")).unwrap();
    std::fs::write(dir.0.join("stellar.yaml"), "schema: 1\n").unwrap();
    std::fs::write(dir.0.join("design/main.stellar.yaml"), "document: main\n").unwrap();
    if git(&dir.0, &["init", "-q"]).is_some() {
        git(&dir.0, &["add", "-A"]);
        git(
            &dir.0,
            &[
                "-c",
                "user.name=t",
                "-c",
                "user.email=t@example.invalid",
                "commit",
                "-q",
                "-m",
                "init",
            ],
        );
    }
    dir
}

fn alt(on: bool) -> Assignment {
    Assignment::new().with(
        ViewVariableId::new(sid(ALT)),
        VariableValue::Value(TypedValue::Boolean(on)),
    )
}

fn script() -> Vec<Vec<PresentationInput>> {
    let pointer = |instance: u64, source: u64, input| PresentationInput {
        instance: sid(instance),
        input: TickInput::Pointer {
            source: sid(source),
            input,
        },
    };
    let mut s: Vec<Vec<PresentationInput>> = vec![Vec::new(); 90];
    s[0] = vec![
        pointer(
            TOGGLE_INSTANCE,
            TOGGLE_ROOT,
            PointerInput::Down { x: 1.5, y: -0.25 },
        ),
        pointer(
            CARD_INSTANCE,
            CARD_ROOT,
            PointerInput::Down { x: 3.0, y: 3.0 },
        ),
    ];
    s[2] = vec![
        pointer(
            TOGGLE_INSTANCE,
            TOGGLE_ROOT,
            PointerInput::Up { x: 1.5, y: -0.25 },
        ),
        pointer(
            CARD_INSTANCE,
            CARD_ROOT,
            PointerInput::Up { x: 3.0, y: 3.0 },
        ),
    ];
    s[8] = vec![pointer(
        SHEET_INSTANCE,
        HANDLE,
        PointerInput::Down { x: 0.0, y: 0.0 },
    )];
    s[9] = vec![pointer(
        SHEET_INSTANCE,
        HANDLE,
        PointerInput::Move { x: 0.0, y: 33.3 },
    )];
    s[10] = vec![pointer(
        SHEET_INSTANCE,
        HANDLE,
        PointerInput::Up { x: 0.0, y: 33.3 },
    )];
    // 진행 중인 motion 중간에 다시 토글(재지정).
    s[12] = vec![pointer(
        TOGGLE_INSTANCE,
        TOGGLE_ROOT,
        PointerInput::Down { x: 1.5, y: -0.25 },
    )];
    s[13] = vec![pointer(
        TOGGLE_INSTANCE,
        TOGGLE_ROOT,
        PointerInput::Up { x: 1.5, y: -0.25 },
    )];
    s[20] = vec![PresentationInput {
        instance: sid(CHAIN_INSTANCE),
        input: TickInput::InstancePointer {
            instance: leaf_instance(),
            source: sid(level_root(10)),
            input: PointerInput::Down { x: 0.0, y: 0.0 },
        },
    }];
    s[21] = vec![PresentationInput {
        instance: sid(CHAIN_INSTANCE),
        input: TickInput::InstancePointer {
            instance: leaf_instance(),
            source: sid(level_root(10)),
            input: PointerInput::Up { x: 0.0, y: 0.0 },
        },
    }];
    s
}

#[test]
fn recording_outside_the_project_replays_byte_identically() {
    // 검증 기준(XXX.4.2): 기록→재생 trace byte-identical, 프로젝트 working tree 변경 0.
    let world = world();
    let project = project();
    let user = TempDir::new("user-data");
    let before = snapshot(&project.0);
    let status_before = git(&project.0, &["status", "--porcelain", "--ignored"]);

    let mut preview = PresentationPreview::open_assignment(
        world.preview(),
        sid(VIEW),
        None,
        alt(true),
        FixedEnvironment::default(),
        SessionConfig::default(),
    )
    .unwrap();
    for inputs in script() {
        preview.advance(inputs);
    }
    let subject = RecordingSubject::View {
        view: sid(VIEW),
        assignment: vec![(
            ViewVariableId::new(sid(ALT)),
            VariableValue::Value(TypedValue::Boolean(true)),
        )],
    };
    let hash = subject_hash(&subject_bytes(world.preview(), &subject, None));
    let recording = record_view(&preview, &world.model, SessionConfig::default(), hash);
    assert_eq!(recording.subject, subject);
    assert_eq!(recording.ticks, 90);

    // 사용자 위치에 쓰고 다시 읽습니다.
    let dir = user.0.join("xyz.taeyoon.stellar").join(RECORDINGS_DIR);
    let path = save_named(&project.0, &dir, "fixture-run", &recording.to_text()).unwrap();
    assert!(path.starts_with(&user.0));
    assert!(path
        .to_str()
        .unwrap()
        .ends_with(&format!(".{RECORDING_EXTENSION}")));
    let text = load(&path).unwrap();
    let parsed = PreviewRecording::parse(&text).unwrap();
    assert_eq!(parsed, recording);
    let replayed = replay_view(world.preview(), &parsed, hash, None).unwrap();
    assert_eq!(replayed.trace_bytes(), preview.trace_bytes());
    // 두 번 재생해도 같습니다.
    let again = replay_view(world.preview(), &parsed, hash, None).unwrap();
    assert_eq!(again.trace_bytes(), preview.trace_bytes());

    // 프로젝트 안 위치는 거부하고, 프로젝트는 그대로입니다.
    assert!(matches!(
        save(
            &project.0,
            &project.0.join("design").join("run.stellar-preview-replay"),
            &text
        ),
        Err(RecordingStoreError::InsideProject { .. })
    ));
    assert!(matches!(
        save_named(&project.0, &project.0.join(".stellar"), "run", &text),
        Err(RecordingStoreError::InsideProject { .. })
    ));
    assert_eq!(snapshot(&project.0), before);
    assert_eq!(
        git(&project.0, &["status", "--porcelain", "--ignored"]),
        status_before
    );
    if let Some(status) = status_before {
        assert_eq!(status, "", "fixture 저장소는 깨끗해야 합니다");
    }
}

#[test]
fn replay_refuses_a_changed_document() {
    let world = world();
    let mut preview = PresentationPreview::open_assignment(
        world.preview(),
        sid(VIEW),
        None,
        Assignment::new(),
        FixedEnvironment::default(),
        SessionConfig::default(),
    )
    .unwrap();
    for inputs in script().into_iter().take(5) {
        preview.advance(inputs);
    }
    let subject = RecordingSubject::View {
        view: sid(VIEW),
        assignment: Vec::new(),
    };
    let hash = subject_hash(&subject_bytes(world.preview(), &subject, None));
    let recording = record_view(&preview, &world.model, SessionConfig::default(), hash);

    // MotionSpec 하나를 지운 문서는 hash가 달라 재생을 거부합니다.
    let mut changed = prototype_common::world();
    let motion = changed.doc.motions.iter().next().unwrap().id();
    changed.doc.motions.remove(motion).unwrap();
    let current = subject_hash(&subject_bytes(changed.preview(), &subject, None));
    assert_ne!(current, hash);
    assert!(matches!(
        replay_view(changed.preview(), &recording, current, None).err(),
        Some(ReplayError::SubjectChanged { .. })
    ));
}

#[test]
fn default_location_is_in_the_user_data_area() {
    // HOME(macOS)이 있으면 기본 위치는 사용자 데이터 영역 아래 Stellar 폴더입니다.
    if let Ok(dir) = default_dir() {
        assert!(dir.ends_with(Path::new("xyz.taeyoon.stellar").join(RECORDINGS_DIR)));
    }
    // 같은 확장자 상수 두 개(prototype 형식, runtime 저장소)가 같습니다.
    assert_eq!(
        RECORDING_EXTENSION,
        stellar_runtime::preview_recording::RECORDING_EXTENSION
    );
}

#[test]
fn the_override_context_is_part_of_the_subject_hash() {
    // Target Profile override Context는 호출자가 만들어 넘깁니다. 그 Context가 바뀌면(profile override 편집) 같은 profile
    // 이름으로 다시 만들어도 hash가 달라 재생을 거부해야 합니다.
    use stellar_document::context::overrides::{variant_values, with_overrides};
    use stellar_document::context::set::ContextKeys;
    let world = world();
    let base = PresentationPreview::open_assignment(
        world.preview(),
        sid(VIEW),
        None,
        alt(true),
        FixedEnvironment::default(),
        SessionConfig::default(),
    )
    .unwrap();
    let values = variant_values(base.resolution());
    let overridden = with_overrides(
        world.model.context(),
        &ContextKeys::new(world.model.context()),
        values.iter().map(|(path, (_, value))| (path, value)),
    )
    .unwrap();
    assert_ne!(
        &overridden,
        world.model.context(),
        "Variant가 provision 값을 바꿉니다"
    );
    let fixed = FixedEnvironment {
        profile: Some("ios-app".to_owned()),
        context: Some(overridden.clone()),
        ..FixedEnvironment::default()
    };
    let mut preview = PresentationPreview::open_assignment(
        world.preview(),
        sid(VIEW),
        None,
        alt(true),
        fixed,
        SessionConfig::default(),
    )
    .unwrap();
    for inputs in script().into_iter().take(30) {
        preview.advance(inputs);
    }
    let subject = RecordingSubject::View {
        view: sid(VIEW),
        assignment: vec![(
            ViewVariableId::new(sid(ALT)),
            VariableValue::Value(TypedValue::Boolean(true)),
        )],
    };
    let hash = subject_hash(&subject_bytes(world.preview(), &subject, Some(&overridden)));
    assert_ne!(
        hash,
        subject_hash(&subject_bytes(world.preview(), &subject, None)),
        "override Context는 문서 Context와 다른 hash입니다"
    );
    let recording = record_view(&preview, &world.model, SessionConfig::default(), hash);
    let parsed = PreviewRecording::parse(&recording.to_text()).unwrap();
    assert_eq!(parsed.profile.as_deref(), Some("ios-app"));
    let replayed = replay_view(world.preview(), &parsed, hash, Some(overridden.clone())).unwrap();
    assert_eq!(replayed.trace_bytes(), preview.trace_bytes());
    // 다른 Context(override가 빠진 문서 Context)로 다시 만든 hash는 거부합니다.
    let other = world.model.context().clone();
    let current = subject_hash(&subject_bytes(world.preview(), &subject, Some(&other)));
    assert!(matches!(
        replay_view(world.preview(), &parsed, current, Some(other)).err(),
        Some(ReplayError::SubjectChanged { .. })
    ));
}
