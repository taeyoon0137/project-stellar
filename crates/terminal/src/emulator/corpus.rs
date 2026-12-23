//! VT sequence corpus (XVIII.4.1): 실제 터미널 출력의 cursor·색·지우기 해석.

use super::*;

fn style(t: &Terminal, row: usize, col: usize) -> Style {
    t.screen().cell(row, col).unwrap().style
}

/// 실제 PTY 출력(ONLCR 변환 포함)과 terminfo `xterm-256color`의 `tput` 출력을 해석합니다.
#[cfg(target_os = "macos")]
#[test]
fn pty_output_with_xterm_256color_terminfo() {
    use crate::launch::TerminalLauncher;
    use crate::pty::tests::{request_with_env, wait_exit, TIMEOUT};
    use crate::pty::PtyLauncher;
    use crate::test_support::{OutputCollector, TempDir};
    use std::ffi::OsString;

    let dir = TempDir::new();
    let script = "printf 'line1\\nline2\\n'; \
        tput cup 4 10; printf X; \
        tput setaf 1; printf R; tput setab 4; printf B; tput sgr0; printf N; \
        tput cup 6 0; printf 'abcdefgh'; tput cup 6 3; tput el; \
        tput cup 7 0; tput bold; printf W; tput sgr0; \
        tput cup 8 2; printf '\\033(0lqk\\033(B'";
    let env = vec![
        (OsString::from("PATH"), OsString::from("/usr/bin:/bin")),
        (OsString::from("TERM"), OsString::from(TERM_NAME)),
    ];
    let request = request_with_env("/bin/sh", &["-c", script], dir.path(), env);
    let mut process = PtyLauncher::with_grace(std::time::Duration::from_millis(500))
        .launch(request)
        .unwrap();
    let output = OutputCollector::start(process.output_reader().unwrap());
    let report = wait_exit(process.as_mut());
    assert_eq!(report.status, crate::state::TerminalExitStatus::Exited(0));
    let bytes = output.wait_eof(TIMEOUT);
    let mut t = Terminal::new(TerminalSize::DEFAULT);
    t.feed(bytes.as_bytes());
    let screen = t.screen();
    let lines = screen.lines();
    assert_eq!(lines[0], "line1");
    assert_eq!(lines[1], "line2");
    assert_eq!(lines[4], format!("{}XRBN", " ".repeat(10)));
    assert_eq!(style(&t, 4, 11).fg, Color::Indexed(1));
    assert_eq!(style(&t, 4, 12).bg, Color::Indexed(4));
    assert_eq!(style(&t, 4, 13), Style::default());
    assert_eq!(lines[6], "abc");
    assert!(style(&t, 7, 0).attrs.contains(Attrs::BOLD));
    assert_eq!(lines[8], "  ┌─┐");
}
