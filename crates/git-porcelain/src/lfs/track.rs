//! 사용자 승인 후 Git LFS 추적 적용 — `git lfs track` (XIII.7.3).
//!
//! `.gitattributes`는 Stellar가 직접 쓰지 않습니다. 사용자가 미리보기([`LfsTrackRequest::preview`])를
//! 보고 승인([`LfsTrackApproval::approve`])한 요청만 시스템 Git LFS 명령
//! `git lfs track [--filename] -- <pattern>`으로 적용합니다. 패턴 escape·줄 형식·중복 처리는
//! git-lfs가 맡습니다(파일 문법 재구현 없음).
//!
//! - **승인 없음 → 변경 0**: [`apply_lfs_track`]은 승인 증표를 타입으로 요구하며, 증표는 요청의
//!   argv digest에 묶입니다. 다른 요청의 증표면 프로세스를 하나도 만들지 않고
//!   [`LfsTrackError::ApprovalMismatch`]입니다. 증표는 crate 밖에서 조립할 수 없습니다.
//! - **LFS 설치 확인**: 실행 전에 중립 디렉터리에서 `git lfs version`(XIII.7.1)을 확인합니다. LFS가
//!   없으면 저장소 안에서 `git lfs`를 실행하지 않습니다(저장소 `alias.lfs` 실행 방지).
//! - **결과 검증**: 실행 후 `git check-attr filter`(Git이 해석한 결과)로 검증 경로가 `filter=lfs`인지
//!   확인합니다. 아니면 [`LfsTrackError::NotApplied`]입니다.
//! - **부수 효과**: git-lfs는 `track` 실행 시 저장소에 LFS hook(`pre-push` 등)을 설치할 수 있습니다.
//!   LFS object 업로드에 필요한 표준 동작이므로 막지 않고 미리보기 설명에 포함합니다.
//!
//! 기존 이력의 LFS 변환(`git lfs migrate`)은 지원하지 않습니다(XIII.7.4).

use std::ffi::OsString;
use std::path::Path;

use super::advice::valid_extension;
use super::attr::{check_attribute, AttrError, AttrValue};
use super::{probe_lfs, LfsInstallation};
use crate::decode::GitPath;
use crate::ops::{run_ok, GitOpError};
use crate::runner::{argv, GitRunError};
use crate::snapshot::materialize::validate_snapshot_path;
use crate::trust::{GatedGitRunner, GatedRunError};

/// LFS로 추적할 대상.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum LfsTrackTarget {
    /// 저장 확장자 전체(`*.<ext>`). 확장자는 소문자 ASCII 영숫자.
    Extension(String),
    /// 파일 하나(`--filename`: glob 문자를 literal로 escape).
    File(GitPath),
}

/// 승인 대기 중인 LFS 추적 요청(미리보기 가능한 argv).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LfsTrackRequest {
    target: LfsTrackTarget,
    verify_path: GitPath,
    args: Vec<OsString>,
}

/// 사용자가 특정 [`LfsTrackRequest`]를 승인했다는 증표(crate 밖에서 조립 불가).
///
/// ```compile_fail
/// use stellar_git_porcelain::lfs::track::LfsTrackApproval;
/// let _forged = LfsTrackApproval { digest: 0 };
/// ```
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct LfsTrackApproval {
    digest: u64,
}

/// LFS 추적 적용 결과.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LfsTrackOutcome {
    /// 실행 전 검증 경로가 이미 `filter=lfs`였는지.
    pub was_tracked: bool,
    /// 실행 후 Git이 해석한 검증 경로의 `filter` 값(항상 `lfs`).
    pub filter: AttrValue,
}

/// LFS 추적 실패.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum LfsTrackError {
    /// 잘못된 대상(Git 실행 전 거부).
    InvalidTarget(&'static str),
    /// 승인 증표가 이 요청의 것이 아님(프로세스 생성 0).
    ApprovalMismatch,
    /// trust gate 거부(프로세스 생성 0).
    Gate(GatedRunError),
    /// `git lfs version` probe 실행 실패.
    Probe(GitRunError),
    /// Git LFS가 설치되어 있지 않음(저장소 안 `git lfs` 실행 0).
    LfsNotInstalled(LfsInstallation),
    /// 속성 확인 실패.
    Attr(AttrError),
    /// `git lfs track` 실행 실패·비영 종료(Git 결과 보존).
    Op(GitOpError),
    /// 실행 후에도 검증 경로가 `filter=lfs`가 아님.
    NotApplied {
        /// Git이 해석한 `filter` 값.
        filter: AttrValue,
    },
}

impl std::fmt::Display for LfsTrackError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            LfsTrackError::InvalidTarget(what) => write!(f, "잘못된 LFS 추적 대상: {what}"),
            LfsTrackError::ApprovalMismatch => {
                f.write_str("이 LFS 추적 요청에 대한 승인이 아닙니다")
            }
            LfsTrackError::Gate(e) => write!(f, "{e}"),
            LfsTrackError::Probe(e) => write!(f, "{e}"),
            LfsTrackError::LfsNotInstalled(_) => f.write_str("Git LFS가 설치되어 있지 않습니다"),
            LfsTrackError::Attr(e) => write!(f, "{e}"),
            LfsTrackError::Op(e) => write!(f, "{e}"),
            LfsTrackError::NotApplied { .. } => {
                f.write_str("git lfs track 실행 후에도 LFS 추적이 적용되지 않았습니다")
            }
        }
    }
}

impl std::error::Error for LfsTrackError {}

/// `--filename` 대상 경로 검증: snapshot 경로 규칙 + UTF-8 + 제어 문자 없음 + 줄 시작 특수 문자 없음.
fn valid_file_target(path: &GitPath) -> bool {
    if validate_snapshot_path(path.as_bytes()).is_err() {
        return false;
    }
    let Ok(text) = std::str::from_utf8(path.as_bytes()) else {
        return false;
    };
    !text.chars().any(char::is_control) && !text.starts_with(['#', '!', '"', '-'])
}

/// 마지막 component가 `.<ext>`로 끝나는지(대소문자 구분: `*.<ext>` 패턴과 같은 기준).
fn has_extension(path: &GitPath, ext: &str) -> bool {
    let name = path
        .as_bytes()
        .rsplit(|b| *b == b'/')
        .next()
        .unwrap_or_default();
    let suffix = format!(".{ext}");
    name.len() > suffix.len() && name.ends_with(suffix.as_bytes())
}

impl LfsTrackRequest {
    /// 요청을 만듭니다. `verify_path`는 적용 후 `filter=lfs`를 확인할 경로입니다(확장자 대상이면 그
    /// 확장자의 파일, 파일 대상이면 그 파일과 같아야 함).
    pub fn new(
        target: LfsTrackTarget,
        verify_path: GitPath,
    ) -> Result<LfsTrackRequest, LfsTrackError> {
        if validate_snapshot_path(verify_path.as_bytes()).is_err() {
            return Err(LfsTrackError::InvalidTarget("검증 경로"));
        }
        let mut args = argv(["lfs", "track"]);
        match &target {
            LfsTrackTarget::Extension(ext) => {
                if !valid_extension(ext) {
                    return Err(LfsTrackError::InvalidTarget("확장자"));
                }
                if !has_extension(&verify_path, ext) {
                    return Err(LfsTrackError::InvalidTarget("검증 경로가 확장자와 다름"));
                }
                args.push(OsString::from("--"));
                args.push(OsString::from(format!("*.{ext}")));
            }
            LfsTrackTarget::File(path) => {
                if !valid_file_target(path) {
                    return Err(LfsTrackError::InvalidTarget("파일 경로"));
                }
                if path != &verify_path {
                    return Err(LfsTrackError::InvalidTarget("검증 경로가 대상 파일과 다름"));
                }
                let text = String::from_utf8_lossy(path.as_bytes()).into_owned();
                args.extend(argv(["--filename", "--"]));
                args.push(OsString::from(text));
            }
        }
        Ok(LfsTrackRequest {
            target,
            verify_path,
            args,
        })
    }

    /// 대상.
    pub fn target(&self) -> &LfsTrackTarget {
        &self.target
    }

    /// 적용 후 확인할 경로.
    pub fn verify_path(&self) -> &GitPath {
        &self.verify_path
    }

    /// Git에 넘길 argv.
    pub fn args(&self) -> &[OsString] {
        &self.args
    }

    /// 사용자에게 보여 줄 명령 미리보기(`git lfs track -- '*.bin'`).
    pub fn preview(&self) -> String {
        let mut out = String::from("git");
        for arg in &self.args {
            let text = arg.to_string_lossy();
            out.push(' ');
            if text
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || "-_./".contains(c))
            {
                out.push_str(&text);
            } else {
                out.push('\'');
                out.push_str(&text.replace('\'', "'\\''"));
                out.push('\'');
            }
        }
        out
    }

    /// 승인 시 사용자에게 알릴 부수 효과.
    pub fn effects(&self) -> &'static [&'static str] {
        &[
            "저장소 루트 .gitattributes에 LFS 추적 줄을 추가합니다(git-lfs가 작성).",
            "git-lfs가 저장소에 LFS hook(pre-push 등)을 설치할 수 있습니다.",
            "기존 커밋 이력은 바꾸지 않습니다. 이미 커밋된 파일은 다음 커밋부터 LFS로 저장됩니다.",
        ]
    }

    /// argv에 묶인 digest(FNV-1a 64, 승인 대조용).
    fn digest(&self) -> u64 {
        let mut hash: u64 = 0xcbf2_9ce4_8422_2325;
        let mut feed = |bytes: &[u8]| {
            for b in bytes {
                hash ^= u64::from(*b);
                hash = hash.wrapping_mul(0x0100_0000_01b3);
            }
        };
        for arg in &self.args {
            feed(arg.as_encoded_bytes());
            feed(&[0]);
        }
        feed(self.verify_path.as_bytes());
        hash
    }
}

impl LfsTrackApproval {
    /// UI가 미리보기·부수 효과를 보여 주고 사용자가 승인했을 때 만듭니다.
    pub fn approve(request: &LfsTrackRequest) -> LfsTrackApproval {
        LfsTrackApproval {
            digest: request.digest(),
        }
    }
}

fn filter_of(
    git: &GatedGitRunner,
    worktree_root: &Path,
    path: &GitPath,
) -> Result<AttrValue, LfsTrackError> {
    let mut values = check_attribute(git, worktree_root, "filter", std::slice::from_ref(path))
        .map_err(LfsTrackError::Attr)?;
    Ok(values
        .pop()
        .map(|(_, value)| value)
        .unwrap_or(AttrValue::Unspecified))
}

/// 승인된 요청을 `git lfs track`으로 적용하고 Git 결과로 검증합니다.
///
/// `worktree_root`는 저장소 worktree root(`--show-toplevel`)입니다. 승인이 맞지 않거나 신뢰되지 않은
/// 프로젝트면 프로세스를 만들지 않습니다.
pub fn apply_lfs_track(
    git: &GatedGitRunner,
    worktree_root: &Path,
    request: &LfsTrackRequest,
    approval: &LfsTrackApproval,
) -> Result<LfsTrackOutcome, LfsTrackError> {
    if approval.digest != request.digest() {
        return Err(LfsTrackError::ApprovalMismatch);
    }
    let runner = git.runner().map_err(LfsTrackError::Gate)?;
    let installation = probe_lfs(runner).map_err(LfsTrackError::Probe)?;
    if !installation.is_installed() {
        return Err(LfsTrackError::LfsNotInstalled(installation));
    }
    let was_tracked = filter_of(git, worktree_root, &request.verify_path)?.is_value(b"lfs");
    run_ok(git, worktree_root, request.args()).map_err(LfsTrackError::Op)?;
    let filter = filter_of(git, worktree_root, &request.verify_path)?;
    if !filter.is_value(b"lfs") {
        return Err(LfsTrackError::NotApplied { filter });
    }
    Ok(LfsTrackOutcome {
        was_tracked,
        filter,
    })
}
