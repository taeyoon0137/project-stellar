//! Runs the ADR policy script and the push hook against temporary Git repositories.
#![cfg(unix)]

use std::io::Write;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

const ROOT: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/../..");

struct Repo(PathBuf);

impl Drop for Repo {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

impl Repo {
    fn new(tag: &str) -> Repo {
        let dir = std::env::temp_dir().join(format!("xtask-scripts-{tag}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let repo = Repo(dir);
        repo.git(&["init", "-q", "-b", "feat/x"]);
        repo
    }

    fn git(&self, args: &[&str]) -> String {
        let output = Command::new("git")
            .current_dir(&self.0)
            .args(["-c", "user.name=t", "-c", "user.email=t@example.com"])
            .args([
                "-c",
                "core.hooksPath=/dev/null",
                "-c",
                "commit.gpgsign=false",
            ])
            .args(args)
            .output()
            .unwrap();
        assert!(output.status.success(), "git {args:?}: {output:?}");
        String::from_utf8(output.stdout).unwrap().trim().to_string()
    }

    fn write(&self, path: &str, text: &str) {
        let path = self.0.join(path);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, text).unwrap();
    }

    fn commit(&self, subject: &str) -> String {
        self.git(&["add", "-A"]);
        self.git(&["commit", "-q", "--allow-empty", "-m", subject]);
        self.git(&["rev-parse", "HEAD"])
    }
}

/// Runs the policy script with a stand-in `cargo` that prints the paths it receives.
fn adr_policy(repo: &Repo, base: &str) -> Option<Vec<String>> {
    let bin = repo.0.join(".git/bin");
    std::fs::create_dir_all(&bin).unwrap();
    let cargo = bin.join("cargo");
    std::fs::write(&cargo, "#!/bin/sh\nshift 2\nprintf '%s\\n' \"$@\"\n").unwrap();
    std::fs::set_permissions(&cargo, std::fs::Permissions::from_mode(0o755)).unwrap();
    let path = format!("{}:{}", bin.display(), std::env::var("PATH").unwrap());
    let output = Command::new("bash")
        .arg(Path::new(ROOT).join("scripts/ci/check-adr-policy.sh"))
        .current_dir(&repo.0)
        .env("PATH", path)
        .env("BASELINE_REF", base)
        .env_remove("GITHUB_BASE_REF")
        .output()
        .unwrap();
    let text = String::from_utf8(output.stdout).unwrap();
    output
        .status
        .success()
        .then(|| text.lines().map(str::to_string).collect())
}

#[test]
fn adr_policy_script_sees_every_changed_path_and_stops_when_git_fails() {
    let repo = Repo::new("adr");
    repo.write("crates/storage/a.rs", "same content\n");
    repo.write("docs/adr/ADR-0001-x.md", "old\n");
    repo.write("docs/adr/ADR-0002-y.md", "old\n");
    let base = repo.commit("Docs: Base");
    repo.write("crates/other/a.rs", "same content\n");
    repo.write("crates/ffi/한글.rs", "x\n");
    repo.write("docs/adr/ADR-0002-y.md", "new\n");
    std::fs::remove_file(repo.0.join("crates/storage/a.rs")).unwrap();
    std::fs::remove_file(repo.0.join("docs/adr/ADR-0001-x.md")).unwrap();
    repo.commit("Fix: Change");

    assert_eq!(
        adr_policy(&repo, &base).unwrap(),
        [
            "crates/ffi/한글.rs",
            "crates/other/a.rs",
            "crates/storage/a.rs",
            "docs/adr/ADR-0002-y.md"
        ]
    );
    assert_eq!(adr_policy(&repo, "HEAD").unwrap().len(), 1, "no change");
    assert_eq!(adr_policy(&repo, "does-not-exist"), None);
}

fn push(repo: &Repo, source: &str, target: &str) -> bool {
    let head = repo.git(&["rev-parse", "HEAD"]);
    let mut hook = Command::new("sh")
        .arg(Path::new(ROOT).join(".githooks/pre-push"))
        .current_dir(&repo.0)
        .stdin(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .unwrap();
    let none = "0".repeat(40);
    writeln!(
        hook.stdin.take().unwrap(),
        "{source} {head} {target} {none}"
    )
    .unwrap();
    hook.wait().unwrap().success()
}

#[test]
fn push_hook_reads_head_as_the_current_branch() {
    let repo = Repo::new("push");
    let base = repo.commit("Docs: Base");
    repo.git(&["update-ref", "refs/remotes/origin/develop", &base]);
    repo.commit("Feat: Add x");
    for source in ["HEAD", "@", "refs/heads/feat/x"] {
        assert!(push(&repo, source, "refs/heads/feat/x"), "{source}");
        assert!(!push(&repo, source, "refs/heads/feat/y"), "{source}");
        assert!(!push(&repo, source, "refs/heads/develop"), "{source}");
    }
    repo.git(&["checkout", "-q", "--detach"]);
    assert!(!push(&repo, "HEAD", "refs/heads/feat/x"));
}
