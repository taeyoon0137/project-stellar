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
