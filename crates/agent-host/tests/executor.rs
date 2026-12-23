//! macOS 실행기 (XXIX.2.4): 테스트 대역 세션에서 불변식·흔적·환경.

mod support;

use stellar_agent_host::process::{ProcessEndReason, MCP_CONFIG_FILE};
use support::*;

#[test]
fn double_session_leaves_no_trace_and_changes_nothing_outside_mcp() {
    let probe = TempDir::new("exec-probe");
    let env_dump = probe.join("env.txt");
    let cwd_dump = probe.join("cwd.txt");
    let args_dump = probe.join("args.txt");
    let stdin_dump = probe.join("stdin.txt");
    let scenario = format!(
        "{OK_PROBES}[session]\nread-line\nenv-dump {}\ncwd-dump {}\nargs-dump {}\nstdin-dump {}\ntouch work-file.txt\noutfile {}/tests/fixtures/decoder/claude-stream-json/normal.jsonl\nexit 0\n",
        env_dump.display(),
        cwd_dump.display(),
        args_dump.display(),
        stdin_dump.display(),
        env!("CARGO_MANIFEST_DIR"),
    );
    let s = setup("exec-trace", &scenario);
    let project_before = snapshot(&s.project);
    let home_before = snapshot(&s.home);
    let exe_before = std::fs::read(&s.exe).unwrap();

    let verifier = FixtureVerifier;
    let pass = run_preflight(&s.profile, &s.target, &verifier, &s.home, &s.scratch).unwrap();
    let output = output_for(&s.profile);
    let process = pass
        .launch("레이어를 정리해 줘".into(), Some(mcp()), output.clone())
        .unwrap();
    let scratch_root = process.scratch_root().to_path_buf();
    assert!(scratch_root.join(MCP_CONFIG_FILE).exists() || process.is_finished());
    let end = process.wait();
    assert_eq!(end.reason, ProcessEndReason::Exited);

    // 불변식 1·2: 프로젝트와 사용자 설정이 바뀌지 않음, CLI 실행 파일 쓰기 0.
    assert_eq!(snapshot(&s.project), project_before);
    assert_eq!(snapshot(&s.home), home_before);
    assert_eq!(std::fs::read(&s.exe).unwrap(), exe_before);
    // 실행 흔적 0: scratch(cwd, MCP 설정, CLI가 cwd에 쓴 파일) 전부 사라짐.
    assert!(!scratch_root.exists());
    assert_eq!(std::fs::read_dir(&s.scratch).unwrap().count(), 0);

    // cwd는 scratch의 work, 프로젝트가 아님.
    let cwd = std::fs::read_to_string(&cwd_dump).unwrap();
    assert!(cwd.starts_with(&*scratch_root.to_string_lossy()), "{cwd}");
    assert!(!cwd.starts_with(&*s.project.to_string_lossy()));

    // 허용 목록 밖 환경 변수 전달 0, child 환경 이름 ⊆ profile 목록.
    let names = std::fs::read_to_string(&env_dump).unwrap();
    for name in names.lines() {
        assert!(
            s.profile.env.iter().any(|n| n == name),
            "목록 밖 변수 {name}"
        );
    }
    assert!(names.lines().any(|n| n == "HOME"));
    assert!(!names.contains("SECRET") && !names.contains("API_KEY") && !names.contains("DYLD"));

    // 세션 인자: profile 명령 그대로 + MCP 설정 경로. 첫 메시지는 stdin stream JSON 한 줄.
    let args = std::fs::read_to_string(&args_dump).unwrap();
    assert!(args.lines().any(|a| a == "--strict-mcp-config"));
    assert!(args
        .lines()
        .any(|a| a.ends_with(MCP_CONFIG_FILE) && a.starts_with(&*scratch_root.to_string_lossy())));
    let stdin = std::fs::read_to_string(&stdin_dump).unwrap();
    assert_eq!(
        stdin,
        "{\"type\":\"user\",\"message\":{\"role\":\"user\",\"content\":\"레이어를 정리해 줘\"}}\n"
    );
    assert!(output.chat_items().len() >= 8);
}
