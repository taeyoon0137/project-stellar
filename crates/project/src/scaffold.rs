//! 기본 프로젝트 scaffold 생성 (IV.4.3).
//!
//! staging 디렉터리에 새 프로젝트의 기본 파일·폴더를 생성합니다:
//! - `stellar.yaml`: 기본 매니페스트(IV.1.5 canonical writer).
//! - `stellar.lock.yaml`: 빈 잠금 파일(IV.1.7 lock writer).
//! - `.gitignore`, `.gitattributes`: 고정 기본 내용.
//! - `design/`, `assets/`: 빈 디렉터리.
//!
//! 같은 입력이면 byte-identical 결과를 만듭니다(결정론적).

use std::io;
use std::path::Path;

use crate::lock::{Lockfile, CURRENT_LOCK_SCHEMA_VERSION};
use crate::manifest::{Manifest, ProjectMeta, ProjectTargetProfiles, CURRENT_SCHEMA_VERSION};
#[cfg(test)]
use crate::yaml::write_canonical;

/// 기본 `.gitignore` 내용(고정). `._*`는 exFAT 같은 볼륨에서 macOS가 만드는 AppleDouble 파일입니다(원본이 아님, ADR-0149
/// 결정 7 개정).
pub const DEFAULT_GITIGNORE: &str = "\
.DS_Store
._*
Thumbs.db
";

/// 기본 `.gitattributes` 내용(고정). 텍스트는 LF로 정규화하고 흔한 에셋은 binary로 표시합니다.
///
/// 마지막 줄 [`ASSETS_ATTRIBUTE_LINE`]은 `assets/` 아래 파일의 줄 끝 변환을 끕니다. 에셋 파일 이름은 원본 bytes의
/// content hash라서(SVG처럼 텍스트로 보이는 형식, 모르는 형식의 `.bin` 포함) Git이 CRLF를 LF로 바꾸면 clone한 쪽
/// 파일이 자기 이름의 hash와 달라집니다(ADR-0159 결정 1). 뒤의 줄이 앞의 줄을 덮으므로 `*` 줄보다 뒤에 둡니다.
pub const DEFAULT_GITATTRIBUTES: &str = "\
* text=auto eol=lf
*.png binary
*.jpg binary
*.jpeg binary
*.gif binary
*.webp binary
assets/** -text
";

/// `.gitattributes`에서 `assets/` 아래 파일의 줄 끝 변환을 끄는 줄(ADR-0159 결정 1).
pub const ASSETS_ATTRIBUTE_LINE: &str = "assets/** -text";

/// 기본 매니페스트(빈 target_profiles·dependencies, 기본 Target Profile 없음).
pub fn default_manifest(project_name: &str, project_id: &str) -> Manifest {
    Manifest {
        schema_version: CURRENT_SCHEMA_VERSION,
        project: ProjectMeta {
            id: project_id.to_string(),
            name: project_name.to_string(),
        },
        target_profiles: ProjectTargetProfiles::empty(),
        dependencies: Vec::new(),
        style_defaults: None,
    }
}

/// 빈 잠금 파일.
pub fn empty_lockfile() -> Lockfile {
    Lockfile {
        schema_version: CURRENT_LOCK_SCHEMA_VERSION,
        resolved: Vec::new(),
    }
}

/// staging 디렉터리에 기본 scaffold를 생성합니다(staging은 이미 존재해야 함).
///
/// 매니페스트·잠금 파일은 loader 제한을 강제하는 writer로 만듭니다. 제한 loader가 다시 읽지 못할
/// 내용(예: 선읽기 상한을 넘는 프로젝트 이름)이면 파일을 쓰지 않고 `InvalidData` 오류를 반환합니다.
pub fn write_default_scaffold(
    staging: &Path,
    project_name: &str,
    project_id: &str,
) -> io::Result<()> {
    let manifest_text = default_manifest(project_name, project_id)
        .write()
        .map_err(|e| io::Error::new(io::ErrorKind::InvalidData, e))?;
    let lock_text = empty_lockfile()
        .write_checked()
        .map_err(|e| io::Error::new(io::ErrorKind::InvalidData, e))?;
    std::fs::write(staging.join("stellar.yaml"), manifest_text)?;
    std::fs::write(staging.join("stellar.lock.yaml"), lock_text)?;
    std::fs::write(staging.join(".gitignore"), DEFAULT_GITIGNORE)?;
    std::fs::write(staging.join(".gitattributes"), DEFAULT_GITATTRIBUTES)?;
    std::fs::create_dir(staging.join("design"))?;
    std::fs::create_dir(staging.join("assets"))?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::PathBuf;
    use std::sync::atomic::{AtomicUsize, Ordering};

    struct TempDir {
        path: PathBuf,
    }
    impl TempDir {
        fn new() -> TempDir {
            static COUNTER: AtomicUsize = AtomicUsize::new(0);
            let n = COUNTER.fetch_add(1, Ordering::Relaxed);
            let path = std::env::temp_dir()
                .join(format!("stellar-scaffold-test-{}-{n}", std::process::id()));
            std::fs::create_dir_all(&path).unwrap();
            TempDir { path }
        }
    }
    impl Drop for TempDir {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.path);
        }
    }

    const NAME: &str = "My Project";
    const ID: &str = "0195c530-3acd-7bc1-8414-c213f61cb965";

    #[test]
    fn scaffold_matches_golden_bytes() {
        let dir = TempDir::new();
        write_default_scaffold(&dir.path, NAME, ID).unwrap();

        // stellar.yaml = canonical(manifest).
        let expected_manifest = write_canonical(&default_manifest(NAME, ID).to_yaml());
        assert_eq!(
            std::fs::read(dir.path.join("stellar.yaml")).unwrap(),
            expected_manifest.into_bytes()
        );
        // stellar.lock.yaml = 빈 잠금 파일 canonical.
        assert_eq!(
            std::fs::read(dir.path.join("stellar.lock.yaml")).unwrap(),
            empty_lockfile().write().into_bytes()
        );
        // .gitignore / .gitattributes 고정 내용.
        assert_eq!(
            std::fs::read(dir.path.join(".gitignore")).unwrap(),
            DEFAULT_GITIGNORE.as_bytes()
        );
        assert_eq!(
            std::fs::read(dir.path.join(".gitattributes")).unwrap(),
            DEFAULT_GITATTRIBUTES.as_bytes()
        );
        // 디렉터리.
        assert!(dir.path.join("design").is_dir());
        assert!(dir.path.join("assets").is_dir());
    }

    /// 시스템 Git을 전역·시스템 config 없이 실행합니다(사용자 `core.autocrlf` 등이 결과를 바꾸지 않게).
    fn git(dir: &Path, args: &[&str]) -> Option<std::process::Output> {
        let output = std::process::Command::new("git")
            .args(args)
            .current_dir(dir)
            .env("GIT_CONFIG_GLOBAL", "/dev/null")
            .env("GIT_CONFIG_NOSYSTEM", "1")
            .env("GIT_AUTHOR_NAME", "Scaffold Test")
            .env("GIT_AUTHOR_EMAIL", "scaffold@stellar.invalid")
            .env("GIT_COMMITTER_NAME", "Scaffold Test")
            .env("GIT_COMMITTER_EMAIL", "scaffold@stellar.invalid")
            .output()
            .ok()?;
        assert!(
            output.status.success(),
            "git {args:?}: {}",
            String::from_utf8_lossy(&output.stderr)
        );
        Some(output)
    }

    #[test]
    fn assets_line_is_last_so_it_overrides_text_normalization() {
        // 뒤의 줄이 앞의 줄을 덮습니다. `* text=auto` 뒤에 있어야 에셋 줄 끝 변환이 꺼집니다.
        assert_eq!(
            DEFAULT_GITATTRIBUTES.lines().last(),
            Some(ASSETS_ATTRIBUTE_LINE)
        );
        assert_eq!(
            DEFAULT_GITATTRIBUTES.lines().next(),
            Some("* text=auto eol=lf")
        );
    }

    #[test]
    fn committed_text_like_asset_keeps_original_bytes_after_clone() {
        // S06: CRLF SVG를 content hash 이름으로 commit한 뒤 clone해도 bytes가 같아야 합니다.
        let dir = TempDir::new();
        let repo = dir.path.join("repo");
        std::fs::create_dir(&repo).unwrap();
        write_default_scaffold(&repo, NAME, ID).unwrap();
        if git(&repo, &["init", "-q", "-b", "main"]).is_none() {
            return; // 시스템 Git 없음.
        }
        let svg = b"<svg xmlns=\"http://www.w3.org/2000/svg\">\r\n<rect/>\r\n</svg>\r\n";
        let unknown = b"line one\r\nline two\r\n";
        let mut paths = Vec::new();
        for (bytes, ext) in [(&svg[..], "svg"), (&unknown[..], "bin")] {
            let hex = stellar_storage::hash::ContentHash::compute(bytes).digest_hex();
            let relative = format!("assets/{}/sha256-{hex}.{ext}", &hex[..2]);
            std::fs::create_dir_all(repo.join(&relative).parent().unwrap()).unwrap();
            std::fs::write(repo.join(&relative), bytes).unwrap();
            paths.push((relative, bytes));
        }
        git(&repo, &["add", "-A"]).unwrap();
        git(&repo, &["commit", "-q", "-m", "assets"]).unwrap();
        git(&dir.path, &["clone", "-q", "repo", "clone"]).unwrap();
        for (relative, bytes) in paths {
            assert_eq!(
                std::fs::read(dir.path.join("clone").join(&relative)).unwrap(),
                bytes,
                "{relative}: clone한 에셋 bytes가 원본(파일 이름의 hash)과 다름"
            );
        }
    }

    #[test]
    fn scaffold_is_deterministic() {
        let a = TempDir::new();
        let b = TempDir::new();
        write_default_scaffold(&a.path, NAME, ID).unwrap();
        write_default_scaffold(&b.path, NAME, ID).unwrap();
        for file in [
            "stellar.yaml",
            "stellar.lock.yaml",
            ".gitignore",
            ".gitattributes",
        ] {
            assert_eq!(
                std::fs::read(a.path.join(file)).unwrap(),
                std::fs::read(b.path.join(file)).unwrap(),
                "{file} 결정론 위반"
            );
        }
    }

    #[test]
    fn manifest_and_lock_round_trip_from_scaffold() {
        // 기록한 scaffold가 loader로 다시 읽혀 동일 모델로 복원되는지.
        let dir = TempDir::new();
        write_default_scaffold(&dir.path, NAME, ID).unwrap();

        let manifest_text = std::fs::read_to_string(dir.path.join("stellar.yaml")).unwrap();
        let value = crate::yaml::load_restricted(&manifest_text).unwrap();
        let manifest = Manifest::from_yaml(&value).unwrap();
        assert_eq!(manifest, default_manifest(NAME, ID));

        let lock_text = std::fs::read_to_string(dir.path.join("stellar.lock.yaml")).unwrap();
        let lock_value = crate::yaml::load_restricted(&lock_text).unwrap();
        let lock = Lockfile::from_yaml(&lock_value).unwrap();
        assert_eq!(lock, empty_lockfile());
    }

    #[test]
    fn scaffold_refuses_content_the_loader_cannot_reload() {
        let dir = TempDir::new();
        let name = "n".repeat(crate::yaml::loader::MAX_EVENT_LOOKAHEAD_CHARS + 1);
        let err = write_default_scaffold(&dir.path, &name, ID).unwrap_err();
        assert_eq!(err.kind(), io::ErrorKind::InvalidData);
        // 다시 열 수 없는 매니페스트를 남기지 않음(아무 파일도 쓰지 않음).
        assert_eq!(std::fs::read_dir(&dir.path).unwrap().count(), 0);
    }
}
