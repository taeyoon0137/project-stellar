//! Git conflict 세션: unmerged 경로의 세 stage를 Semantic Merge engine에 전달 (XIV.11.3, ADR-0081 결정 5).
//!
//! 작업 트리의 unmerged 경로(`git ls-files -u`)를 단위로 나눕니다.
//!
//! | 경로 | 단위 |
//! |---|---|
//! | `design/components/*.stellar.yaml` | 컴포넌트 원본 파일 하나(세 stage blob을 codec으로 읽음) |
//! | 텍스트 원본 `design/{document,pages/**,assets/catalog,context,tokens/*}.stellar.yaml` | 텍스트 원본 문서 하나(그 경로 전체가 한 단위, ADR-0113 결정 5). 세 쪽 원본 파일 집합은 진행 중인 작업의 세 쪽 commit(merge-base·HEAD·MERGE_HEAD 등)의 `design/` 원본입니다(ADR-0153 결정 2). 세 쪽 commit을 정할 수 없는 작업(stash 적용 등)이거나, index가 세 쪽 commit으로 설명되지 않으면(사용자가 원본을 손으로 해결·수정·stage·삭제함, merge commit의 `-m 2` cherry-pick처럼 Git이 다른 세 쪽으로 병합함, ADR-0153 개정 2) 작업 트리의 나머지 원본과 unmerged 경로의 stage blob으로 만듭니다 |
//! | 옛 배치 `design/current`(ADR-0122 이전 Git이 추적하던 cache pointer) | 텍스트 원본 프로젝트면 텍스트 원본 단위가 그 경로를 지워 해결합니다(cache는 Git 밖이고 병합 뒤 열기가 원본에서 다시 만듦). 원본이 없는 옛 chunk 프로젝트면 의미 병합하지 않습니다(이유와 함께 보고) |
//! | 그 밖의 `stellar.yaml`·`design/` 경로 | 의미 병합하지 않는 Stellar 경로(이유와 함께 보고) |
//! | 그 밖의 경로 | raw Git conflict(XIV.11.4, Semantic Merge로 해석하지 않음) |
//!
//! 단위마다 세 snapshot으로 [`CandidateSnapshot`]을 만들고, raw 경로 ↔ semantic 객체 대응을 함께 보관합니다:
//! 단위의 raw 경로는 그 단위 세 snapshot의 모든 객체를 담고, semantic conflict는 그 단위의 raw 경로로 돌아갑니다.
//! 세션은 작업 트리·index를 읽기만 합니다(해결은 C에만, XIV.12.2).

use std::collections::{BTreeMap, BTreeSet};
use std::fmt;
use std::path::{Path, PathBuf};

use stellar_git_porcelain::object::ObjectId;
use stellar_git_porcelain::trust::GatedGitRunner;
use stellar_semantic_diff::codec::{read_value, Reader};
use stellar_semantic_merge::candidate::{
    allowed_resolutions, CandidateCommand, CandidateSnapshot, Resolution, ResolutionError,
    ResolutionKind,
};
use stellar_semantic_merge::model::{MergeInput, SemanticConflict};
use stellar_storage::hash::ContentHash;

use super::component_file::{decode_component_file, is_component_source_path};
use super::git_port::{GitOperation, GitPortError, MergeGit, SideFiles, UnmergedEntry};
use crate::compare::ConflictEntry;
use crate::core_types::ids::StableId;
use crate::merge_text::{
    design_relative, is_text_source_path, prepare_text_merge, TextMergeBase, TextSides,
    DESIGN_PREFIX,
};
use stellar_project::document_io::source_v4::project::DOCUMENT_PATH as DOCUMENT_FILE;

/// 한 stage blob의 크기 상한(컴포넌트 원본·pointer 모두 이 안).
const MAX_STAGE_BYTES: u64 = 1024 * 1024;
/// 옛 배치(ADR-0122 이전)에서 Git이 추적하던 generation current pointer 경로. 지금 cache는 Git 밖
/// (`.stellar/cache/chunks/`)이라, 이 경로의 conflict는 옛 branch와의 병합에서만 생깁니다.
pub const CURRENT_POINTER: &str = stellar_project::cache::LEGACY_PATHS[0];

/// 단위 종류.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum UnitKind {
    /// 컴포넌트 원본 파일 하나.
    ComponentSource,
    /// 옛 배치 generation 문서(`design/current`). ADR-0122 이후 세션은 이 단위를 만들지 않고 이유와 함께 보고합니다.
    Generation,
    /// 텍스트 원본 문서(ADR-0113 결정 5).
    TextSource,
}

impl UnitKind {
    /// 진단용 이름.
    pub fn name(self) -> &'static str {
        match self {
            UnitKind::ComponentSource => "component-source",
            UnitKind::Generation => "generation",
            UnitKind::TextSource => "text-source",
        }
    }
}

/// 의미 병합 단위 하나.
#[derive(Debug)]
pub struct SessionUnit {
    path: PathBuf,
    kind: UnitKind,
    candidate: CandidateSnapshot,
    objects: BTreeSet<StableId>,
    observed: Option<ContentHash>,
    pub(crate) text: Option<TextUnit>,
}

/// 텍스트 원본 단위의 쓰기 기준(ADR-0113 결정 5).
#[derive(Debug)]
pub(crate) struct TextUnit {
    /// 결과를 원본으로 쓰는 데 필요한 병합한 문서 밖 의미와 ours 파일 집합.
    pub(crate) base: TextMergeBase,
    /// 이 단위가 resolved 처리하는 unmerged 경로(텍스트 원본, 그리고 옛 배치 cache pointer `design/current`는 지워서 해결).
    pub(crate) paths: Vec<PathBuf>,
    /// 세 쪽 commit 중 어느 한쪽에 있던 원본 파일(`design/` 기준, 세 쪽을 commit에서 읽었을 때만). Git이 깨끗이 합쳐
    /// 작업 트리에 놓은 다른 쪽 새 파일도 담습니다. ours 파일과 함께 결과에 없으면 지울 후보입니다. 어느 commit에도 없는
    /// 작업 트리 파일(추적하지 않는 사용자 파일)은 담지 않아 지우지 않습니다.
    pub(crate) present: BTreeSet<String>,
}

impl SessionUnit {
    /// raw conflict 경로(프로젝트 기준).
    pub fn path(&self) -> &Path {
        &self.path
    }

    /// 단위 종류.
    pub fn kind(&self) -> UnitKind {
        self.kind
    }

    /// 단위 candidate.
    pub fn candidate(&self) -> &CandidateSnapshot {
        &self.candidate
    }

    /// raw 경로에 대응하는 semantic 객체(세 snapshot의 합집합).
    pub fn objects(&self) -> &BTreeSet<StableId> {
        &self.objects
    }

    /// 세션을 연 때 작업 트리 파일 bytes의 hash(없으면 `None`).
    pub fn observed(&self) -> Option<ContentHash> {
        self.observed
    }
}

/// 세션 열기 실패.
#[derive(Debug)]
pub enum SessionError {
    /// Git 실패.
    Git(GitPortError),
    /// 임시 폴더 입출력 실패.
    Io(String),
}

impl fmt::Display for SessionError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            SessionError::Git(e) => write!(f, "{e}"),
            SessionError::Io(e) => write!(f, "conflict 세션 입출력 실패: {e}"),
        }
    }
}

impl std::error::Error for SessionError {}

/// 전역 번호로 가리킨 conflict 하나.
#[derive(Debug, Clone, Copy)]
pub struct SessionConflict<'a> {
    /// 세션 전체 번호(단위 경로 순서, 그 안에서 엔진 순서).
    pub index: usize,
    /// 단위.
    pub unit: &'a SessionUnit,
    /// conflict.
    pub conflict: &'a SemanticConflict,
}

impl SessionConflict<'_> {
    /// 표시용 conflict 항목.
    pub fn entry(&self) -> ConflictEntry {
        ConflictEntry::from(self.conflict)
    }

    /// 허용 해결 action 이름(XIV.12.1, code 순서).
    pub fn allowed(&self) -> Vec<&'static str> {
        allowed_resolutions(self.conflict)
            .into_iter()
            .map(ResolutionKind::name)
            .collect()
    }

    /// 적용한 해결 action 이름(미해결이면 `None`).
    pub fn resolution(&self) -> Option<&'static str> {
        self.unit
            .candidate
            .resolution(self.conflict.object, &self.conflict.target)
            .map(|r| r.kind().name())
    }
}

/// 단위의 쓰기 조건 상태(XIV.12.3).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct UnitStatus {
    /// 미해결 conflict 수.
    pub unresolved: usize,
    /// 새 snapshot 위반 수.
    pub violations: usize,
}

impl UnitStatus {
    /// 쓸 수 있는지(둘 다 0).
    pub fn writable(&self) -> bool {
        self.unresolved == 0 && self.violations == 0
    }
}

impl SessionUnit {
    /// 쓰기 조건 상태.
    pub fn status(&self) -> UnitStatus {
        match self.candidate.validate() {
            Ok(_) => UnitStatus {
                unresolved: 0,
                violations: 0,
            },
            Err(blocked) => UnitStatus {
                unresolved: blocked.unresolved.len(),
                violations: blocked.violations.len(),
            },
        }
    }
}

/// 해결 action 표기를 읽습니다: `base`·`ours`·`theirs`·`delete`·`custom:<SemanticValue canonical bytes 16진수>`.
pub fn parse_resolution(text: &str) -> Result<Resolution, String> {
    Ok(match text {
        "base" => Resolution::ChooseBase,
        "ours" => Resolution::ChooseOurs,
        "theirs" => Resolution::ChooseTheirs,
        "delete" => Resolution::Delete,
        other => {
            let hex = other
                .strip_prefix("custom:")
                .ok_or_else(|| format!("알 수 없는 해결 action: {other}"))?;
            if !hex.bytes().all(|b| b.is_ascii_hexdigit()) {
                return Err("custom 값 16진수".into());
            }
            if hex.len() % 2 != 0 {
                return Err("custom 값 16진수 길이".into());
            }
            let bytes = (0..hex.len())
                .step_by(2)
                .map(|i| u8::from_str_radix(&hex[i..i + 2], 16))
                .collect::<Result<Vec<u8>, _>>()
                .map_err(|_| "custom 값 16진수".to_string())?;
            let mut reader = Reader::new(&bytes);
            let value = read_value(&mut reader).map_err(|e| e.to_string())?;
            reader.finish().map_err(|e| e.to_string())?;
            Resolution::CustomValue(value)
        }
    })
}

/// Git conflict 세션.
#[derive(Debug)]
pub struct ConflictSession {
    root: PathBuf,
    entries: Vec<UnmergedEntry>,
    units: Vec<SessionUnit>,
    raw: Vec<PathBuf>,
    unsupported: Vec<(PathBuf, String)>,
    operation: GitOperation,
}

fn stage_bytes(
    git: &dyn MergeGit,
    root: &Path,
    entry: &UnmergedEntry,
    stage: usize,
) -> Result<Vec<u8>, SessionError> {
    match &entry.stages[stage] {
        Some(blob) => git
            .blob(root, &blob.oid, MAX_STAGE_BYTES)
            .map_err(SessionError::Git),
        None => Ok(Vec::new()),
    }
}

fn objects_of(input: &MergeInput) -> BTreeSet<StableId> {
    [&input.base, &input.ours, &input.theirs]
        .into_iter()
        .flat_map(|side| side.objects().map(|o| o.id()))
        .collect()
}

fn observed_hash(root: &Path, relative: &Path) -> Option<ContentHash> {
    std::fs::read(root.join(relative))
        .ok()
        .map(|bytes| ContentHash::compute(&bytes))
}

fn git_text(bytes: Vec<u8>) -> Result<String, GitPortError> {
    String::from_utf8(bytes).map_err(|_| GitPortError("UTF-8이 아닌 Git 출력".into()))
}

/// 고정 argv로 Git을 실행합니다(`core.fsmonitor=false`). 종료 코드와 stdout을 돌려줍니다.
fn git_run(
    git: &GatedGitRunner,
    worktree: &Path,
    args: &[&str],
) -> Result<(Option<i32>, Vec<u8>), GitPortError> {
    let mut argv: Vec<std::ffi::OsString> = vec!["-c".into(), "core.fsmonitor=false".into()];
    argv.extend(args.iter().map(std::ffi::OsString::from));
    let output = git
        .run(&argv, worktree)
        .map_err(|e| GitPortError(format!("git 실행 실패: {e}")))?;
    Ok((output.exit_code, output.stdout))
}

/// `rev`가 가리키는 commit(없으면 `None`).
fn commit_of(
    git: &GatedGitRunner,
    worktree: &Path,
    rev: &str,
) -> Result<Option<ObjectId>, GitPortError> {
    let spec = format!("{rev}^{{commit}}");
    let (code, stdout) = git_run(git, worktree, &["rev-parse", "--verify", "-q", &spec])?;
    if code != Some(0) {
        return Ok(None);
    }
    ObjectId::parse(git_text(stdout)?.trim())
        .map(Some)
        .ok_or_else(|| GitPortError("rev-parse 출력 형식".into()))
}

/// 두 commit의 merge base(공통 조상이 없으면 `None`). merge base가 여럿이면 Git이 고른 하나입니다.
fn merge_base(
    git: &GatedGitRunner,
    worktree: &Path,
    ours: &ObjectId,
    theirs: &ObjectId,
) -> Result<Option<ObjectId>, GitPortError> {
    let (code, stdout) = git_run(
        git,
        worktree,
        &["merge-base", ours.as_str(), theirs.as_str()],
    )?;
    match code {
        Some(0) => ObjectId::parse(git_text(stdout)?.trim())
            .map(Some)
            .ok_or_else(|| GitPortError("merge-base 출력 형식".into())),
        Some(1) => Ok(None),
        code => Err(GitPortError(format!("git merge-base: 종료 {code:?}"))),
    }
}

/// 진행 중인 작업의 세 쪽 commit(base·ours·theirs). `None` 항목은 빈 tree입니다(공통 조상 없음, root commit의
/// cherry-pick·revert). 정할 수 없으면 `None`입니다.
#[allow(clippy::type_complexity)]
fn side_commits(
    git: &GatedGitRunner,
    worktree: &Path,
    operation: GitOperation,
) -> Result<Option<[Option<ObjectId>; 3]>, GitPortError> {
    let Some(ours) = commit_of(git, worktree, "HEAD")? else {
        return Ok(None);
    };
    // cherry-pick·rebase는 고른 commit의 부모 → 고른 commit을, revert는 되돌릴 commit → 그 부모를 ours 위에 적용합니다.
    let picked = |head: &str| -> Result<Option<(Option<ObjectId>, ObjectId)>, GitPortError> {
        Ok(match commit_of(git, worktree, head)? {
            Some(commit) => Some((commit_of(git, worktree, &format!("{head}^"))?, commit)),
            None => None,
        })
    };
    let (base, theirs) = match operation {
        GitOperation::Merge => {
            let Some(theirs) = commit_of(git, worktree, "MERGE_HEAD")? else {
                return Ok(None);
            };
            (merge_base(git, worktree, &ours, &theirs)?, Some(theirs))
        }
        GitOperation::CherryPick => match picked("CHERRY_PICK_HEAD")? {
            Some((parent, commit)) => (parent, Some(commit)),
            None => return Ok(None),
        },
        GitOperation::Rebase => match picked("REBASE_HEAD")? {
            Some((parent, commit)) => (parent, Some(commit)),
            None => return Ok(None),
        },
        GitOperation::Revert => match picked("REVERT_HEAD")? {
            Some((parent, commit)) => (Some(commit), parent),
            None => return Ok(None),
        },
        GitOperation::None => return Ok(None),
    };
    Ok(Some([base, Some(ours), theirs]))
}

/// 병합이 멈춘 뒤 사용자가 `design/` 원본을 손으로 해결했거나(`git add`·`git rm`, index의 resolve-undo 기록) 고친(작업
/// 트리가 index와 다름, unmerged 경로 제외) 파일이 있는지. 세 쪽 commit에서 다시 계산한 결과는 그 손작업을 모르므로,
/// 있으면 conflict 세션은 작업 트리 문맥으로 물러섭니다(ADR-0153 결정 2).
fn sources_changed_by_hand(git: &GatedGitRunner, worktree: &Path) -> Result<bool, GitPortError> {
    let is_source = |path: &[u8]| path.ends_with(b".stellar.yaml");
    let (code, stdout) = git_run(
        git,
        worktree,
        &["ls-files", "--resolve-undo", "-z", "--", DESIGN_PREFIX],
    )?;
    if code != Some(0) {
        return Err(GitPortError(format!(
            "git ls-files --resolve-undo: 종료 {code:?}"
        )));
    }
    let resolved = stdout
        .split(|b| *b == 0)
        .filter_map(|record| {
            record
                .iter()
                .position(|b| *b == b'\t')
                .map(|at| &record[at + 1..])
        })
        .any(is_source);
    if resolved {
        return Ok(true);
    }
    // `git diff`는 stat 정보만 바뀐 파일을 메모리에서 다시 확인하므로 내용이 같은 파일을 고친 것으로 보지 않습니다.
    let (code, stdout) = git_run(
        git,
        worktree,
        &[
            "diff",
            "--no-ext-diff",
            "--no-renames",
            "--name-status",
            "-z",
            "--",
            DESIGN_PREFIX,
        ],
    )?;
    if code != Some(0) {
        return Err(GitPortError(format!("git diff: 종료 {code:?}")));
    }
    let fields: Vec<&[u8]> = stdout.split(|b| *b == 0).collect();
    let pairs: Vec<(&[u8], &[u8])> = fields
        .chunks(2)
        .filter_map(|pair| match pair {
            [status, path] if !path.is_empty() => Some((*status, *path)),
            _ => None,
        })
        .collect();
    let unmerged: BTreeSet<&[u8]> = pairs
        .iter()
        .filter(|(status, _)| *status == b"U")
        .map(|(_, path)| *path)
        .collect();
    Ok(pairs
        .iter()
        .any(|(_, path)| is_source(path) && !unmerged.contains(path)))
}

/// `git ls-files --stage -z -- design/`의 `.stellar.yaml` 항목: 경로 → stage 0~3 blob.
fn index_stages(
    git: &GatedGitRunner,
    worktree: &Path,
) -> Result<BTreeMap<String, [Option<ObjectId>; 4]>, GitPortError> {
    let (code, stdout) = git_run(
        git,
        worktree,
        &["ls-files", "--stage", "-z", "--", DESIGN_PREFIX],
    )?;
    if code != Some(0) {
        return Err(GitPortError(format!("git ls-files --stage: 종료 {code:?}")));
    }
    let mut out: BTreeMap<String, [Option<ObjectId>; 4]> = BTreeMap::new();
    for record in stdout.split(|b| *b == 0).filter(|r| !r.is_empty()) {
        let record = std::str::from_utf8(record)
            .map_err(|_| GitPortError("UTF-8이 아닌 index 경로".into()))?;
        let (meta, path) = record
            .split_once('\t')
            .ok_or_else(|| GitPortError("ls-files --stage 형식".into()))?;
        if !path.ends_with(".stellar.yaml") {
            continue;
        }
        let mut fields = meta.split(' ');
        let (Some(_mode), Some(oid), Some(stage), None) =
            (fields.next(), fields.next(), fields.next(), fields.next())
        else {
            return Err(GitPortError("ls-files --stage 형식".into()));
        };
        let oid =
            ObjectId::parse(oid).ok_or_else(|| GitPortError("ls-files --stage oid".into()))?;
        let stage: usize = match stage {
            "0" => 0,
            "1" => 1,
            "2" => 2,
            "3" => 3,
            _ => return Err(GitPortError("ls-files --stage 번호".into())),
        };
        out.entry(path.to_owned()).or_default()[stage] = Some(oid);
    }
    Ok(out)
}

/// 두 쪽이 모두 바꿨는데 unmerged가 아닌 경로(Git이 내용을 병합해 stage 0에 둠): 프로젝트 기준 경로, 세 쪽 blob과 index
/// blob.
struct MergedEntry {
    path: String,
    sides: [Option<ObjectId>; 3],
    index: ObjectId,
}

/// index가 세 쪽 commit으로 설명되는지(ADR-0153 개정 2). 설명되지 않으면 `None`이고, 두 쪽이 모두 바꿨는데 Git이
/// 병합해 둔 경로는 내용으로 다시 확인해야 하므로 돌려줍니다.
///
/// - unmerged 경로: stage 1·2·3 blob이 base·ours·theirs commit의 같은 경로 blob과 같아야 합니다. 다르면 Git이 다른 세
///   쪽으로 병합한 것입니다(merge commit의 `-m 2` cherry-pick·revert, merge base가 여럿일 때의 가상 base, rename).
/// - 그 밖의 경로: stage 0 blob(없음도 값)이 파일 단위 3-way 결과와 같아야 합니다(두 쪽이 같으면 그 값, 한쪽만
///   바뀌었으면 그쪽). 다르면 사용자가 손으로 고쳐 stage했거나 지웠거나(`git add`·`git rm`), Git이 다른 세 쪽으로
///   병합한 것입니다.
fn index_matches_sides(
    sides: &[BTreeMap<&str, &ObjectId>; 3],
    index: &BTreeMap<String, [Option<ObjectId>; 4]>,
) -> Option<Vec<MergedEntry>> {
    let paths: BTreeSet<&str> = sides
        .iter()
        .flat_map(|side| side.keys().copied())
        .chain(index.keys().map(String::as_str))
        .collect();
    let mut merged = Vec::new();
    for path in paths {
        let [b, o, t] = [0, 1, 2].map(|side| sides[side].get(path).copied());
        let stages = index.get(path);
        let stage = |n: usize| stages.and_then(|stages| stages[n].as_ref());
        if (1..4).any(|n| stage(n).is_some()) {
            if stage(0).is_some() || stage(1) != b || stage(2) != o || stage(3) != t {
                return None;
            }
            continue;
        }
        let expected = if o == t || b == t {
            Some(o)
        } else if b == o {
            Some(t)
        } else {
            None
        };
        match (expected, stage(0)) {
            (Some(expected), actual) if expected == actual => {}
            (None, Some(index)) => merged.push(MergedEntry {
                path: path.to_owned(),
                sides: [b.cloned(), o.cloned(), t.cloned()],
                index: index.clone(),
            }),
            _ => return None,
        }
    }
    Some(merged)
}

/// 진행 중인 작업의 세 쪽 commit에서 `worktree` 기준 `design/` 아래 `.stellar.yaml` 파일을 읽습니다([`MergeGit::side_files`]
/// 제품 구현, ADR-0153 결정 2·개정 2). 파일 수·크기 상한은 작업 트리 원본 읽기와 같습니다. symlink·submodule 항목은
/// 원본으로 읽지 않고 오류입니다. 다음이면 `None`입니다(conflict 세션은 작업 트리 문맥으로 물러섬).
///
/// - 세 쪽 commit을 정할 수 없음.
/// - 사용자가 원본을 손으로 해결·수정함: resolve-undo 기록, 작업 트리가 index와 다름([`sources_changed_by_hand`]).
/// - index가 세 쪽 commit으로 설명되지 않음([`index_matches_sides`]): stage한 손 편집·`git rm`, Git이 다른 세 쪽으로
///   병합함. 두 쪽이 모두 바꿨는데 unmerged가 아닌 경로는 index 내용이 세 쪽 blob의 줄 병합 결과(driver 없는 Git이
///   쓰는 bytes)이거나, 세 쪽 commit으로 다시 계산한 driver 결과([`driver_result`]: ours commit 원본을 driver 문맥으로
///   씀)와 같아야 합니다(ADR-0164 결정 6). 그래서 driver가 의미 병합으로 써 둔 경로가 있어도 세 쪽 commit을 씁니다.
pub fn read_side_files(
    git: &GatedGitRunner,
    worktree: &Path,
    operation: GitOperation,
) -> Result<Option<SideFiles>, GitPortError> {
    use stellar_git_porcelain::object::FileModeKind;
    use stellar_git_porcelain::snapshot::blob::{read_blobs_with_limits, BlobLimits};
    use stellar_git_porcelain::snapshot::tree::parse_ls_tree;
    use stellar_project::document_io::source_v4::project::{MAX_PROJECT_BYTES, MAX_PROJECT_FILES};
    use stellar_semantic_merge::line_merge::merge_lines;

    let Some(commits) = side_commits(git, worktree, operation)? else {
        return Ok(None);
    };
    if sources_changed_by_hand(git, worktree)? {
        return Ok(None);
    }
    let mut listed: Vec<Vec<(String, ObjectId)>> = Vec::new();
    for commit in &commits {
        let mut files = Vec::new();
        if let Some(commit) = commit {
            // 경로는 실행 폴더(프로젝트 root) 기준입니다(`--full-name` 없음).
            let (code, stdout) = git_run(
                git,
                worktree,
                &["ls-tree", "-r", "-z", commit.as_str(), "--", DESIGN_PREFIX],
            )?;
            if code != Some(0) {
                return Err(GitPortError(format!("git ls-tree: 종료 {code:?}")));
            }
            let entries = parse_ls_tree(&stdout).map_err(|e| GitPortError(e.to_string()))?;
            for entry in entries {
                let path = std::str::from_utf8(entry.path.as_bytes())
                    .map_err(|_| GitPortError("UTF-8이 아닌 원본 경로".into()))?
                    .to_owned();
                if !path.ends_with(".stellar.yaml") {
                    continue;
                }
                if !matches!(
                    entry.kind(),
                    Some(FileModeKind::Regular | FileModeKind::Executable)
                ) {
                    return Err(GitPortError(format!(
                        "텍스트 원본 경로가 일반 파일이 아닙니다: {path}"
                    )));
                }
                files.push((path, entry.oid));
            }
            if files.len() > MAX_PROJECT_FILES {
                return Err(GitPortError("텍스트 원본 파일 수 상한 초과".into()));
            }
        }
        listed.push(files);
    }
    let index = index_stages(git, worktree)?;
    let trees = [&listed[0], &listed[1], &listed[2]].map(|files| {
        files
            .iter()
            .map(|(path, oid)| (path.as_str(), oid))
            .collect::<BTreeMap<&str, &ObjectId>>()
    });
    let Some(merged) = index_matches_sides(&trees, &index) else {
        return Ok(None);
    };
    let oids: Vec<ObjectId> = listed
        .iter()
        .flatten()
        .map(|(_, oid)| oid.clone())
        .chain(merged.iter().map(|entry| entry.index.clone()))
        .collect();
    // 한 쪽 상한은 작업 트리 원본 읽기와 같은 MAX_PROJECT_BYTES라(열 수 있는 원본은 병합도 할 수 있음) 전체는 세 쪽과
    // 줄 병합을 확인할 index blob까지 그 4배입니다. 한 번의 `cat-file --batch` 출력 buffer는 전체 상한과 따로 64 MiB로
    // 둡니다(BlobLimits::IN_MEMORY와 같음). MAX_PROJECT_BYTES를 그대로 쓰면 batch 하나가 원본 한도만 한 buffer와 그
    // 복사본을 함께 잡습니다(ADR-0148 개정).
    let limits = BlobLimits {
        max_blob_bytes: stellar_project::yaml::loader::MAX_INPUT_BYTES as u64,
        max_batch_bytes: BlobLimits::IN_MEMORY.max_batch_bytes,
        max_total_bytes: 4 * MAX_PROJECT_BYTES,
    };
    let blobs = read_blobs_with_limits(git, worktree, &oids, &limits)
        .map_err(|e| GitPortError(e.to_string()))?;
    {
        let content = |oid: Option<&ObjectId>| -> Result<&[u8], GitPortError> {
            match oid {
                None => Ok(&[]),
                Some(oid) => blobs
                    .get(oid)
                    .map(Vec::as_slice)
                    .ok_or_else(|| GitPortError(format!("blob을 읽지 못했습니다: {oid}"))),
            }
        };
        // driver 문맥(ours commit 원본)은 줄 병합으로 설명되지 않는 경로가 있을 때만 만듭니다.
        let mut context: Option<crate::merge_text::Files> = None;
        for entry in &merged {
            let [b, o, t] = [0, 1, 2].map(|side| content(entry.sides[side].as_ref()));
            let (b, o, t) = (b?, o?, t?);
            let index = content(Some(&entry.index))?;
            if merge_lines(b, o, t).clean() == Some(index) {
                continue;
            }
            if context.is_none() {
                let ours = listed[1]
                    .iter()
                    .map(|(path, oid)| Ok((path.clone(), content(Some(oid))?.to_vec())))
                    .collect::<Result<BTreeMap<String, Vec<u8>>, GitPortError>>()?;
                match design_files(ours) {
                    Ok(files) => context = Some(files),
                    Err(_) => return Ok(None),
                }
            }
            let context = context.as_ref().expect("위에서 만듦");
            if driver_result(context, &entry.path, b, o, t).as_deref() != Some(index) {
                return Ok(None);
            }
        }
    }
    // 쪽마다 blob을 복사합니다. 세션의 최대 메모리는 그 뒤 세 쪽 해석 단계가 정하므로(측정, ADR-0164 결정 7) 복사를
    // 줄여도 최대값은 그대로입니다.
    let mut sides: SideFiles = Default::default();
    for (side, files) in sides.iter_mut().zip(listed) {
        let mut total = 0u64;
        for (path, oid) in files {
            let bytes = blobs
                .get(&oid)
                .cloned()
                .ok_or_else(|| GitPortError(format!("blob을 읽지 못했습니다: {path}")))?;
            total += bytes.len() as u64;
            side.insert(path, bytes);
        }
        if total > MAX_PROJECT_BYTES {
            return Err(GitPortError("텍스트 원본 크기 상한 초과".into()));
        }
    }
    Ok(Some(sides))
}

/// 세 쪽 commit의 한 경로(`path`, 프로젝트 기준)를 merge driver가 병합했다면 쓴 bytes. driver와 같은 함수로 계산하고
/// 문맥은 `context`(ours commit 원본, driver가 불릴 때의 작업 트리)입니다. driver가 병합하지 않는 경로이거나 병합하지
/// 못하면(conflict·오류·삭제) `None`입니다.
fn driver_result(
    context: &crate::merge_text::Files,
    path: &str,
    base: &[u8],
    ours: &[u8],
    theirs: &[u8],
) -> Option<Vec<u8>> {
    use super::file_merge::{merge_semantic_file, FileMergeOutcome};
    let project_path = Path::new(path);
    let outcome = if is_text_source_path(project_path)
        || crate::git_merge_sources::is_unit_source_path(project_path)
    {
        let relative = design_relative(project_path)?;
        crate::git_merge_sources::merge_source_file(context, &relative, base, ours, theirs).ok()?
    } else {
        merge_semantic_file(project_path, base, ours, theirs).ok()?
    };
    match outcome {
        FileMergeOutcome::Merged(bytes) => Some(bytes),
        _ => None,
    }
}

/// commit 한 쪽에서 읽은 파일(프로젝트 기준 경로 → bytes)을 텍스트 원본 파일 집합(`design/` 기준, 기본값 세트 제외)으로
/// 바꿉니다. 작업 트리 원본 읽기([`read_source_dir`](stellar_project::document_io::session::read_source_dir))와 같은
/// 파일만 담습니다.
fn design_files(files: BTreeMap<String, Vec<u8>>) -> Result<BTreeMap<String, String>, String> {
    let mut out = BTreeMap::new();
    for (path, bytes) in files {
        // 커밋에 들어간 AppleDouble 파일(`._` 이름과 그 머리)은 작업 트리 읽기처럼 원본이 아닙니다(ADR-0149 결정 7 개정).
        if stellar_storage::source_file::is_apple_double_bytes(path.as_bytes(), &bytes) {
            continue;
        }
        let Some(relative) = design_relative(Path::new(&path)) else {
            continue;
        };
        if relative.starts_with(stellar_project::document_io::session::STYLE_DEFAULTS_PREFIX)
            || stellar_project::document_io::flow_source::is_flow_path(&relative)
        {
            continue;
        }
        let text = String::from_utf8(bytes).map_err(|_| format!("UTF-8이 아닌 원본: {path}"))?;
        out.insert(relative, text);
    }
    Ok(out)
}

/// 세 쪽 commit에서 읽은 파일을 텍스트 원본 파일 집합으로 바꿉니다([`design_files`]).
fn tree_sides(sides: SideFiles) -> Result<TextSides, String> {
    let [base, ours, theirs] = sides;
    Ok(TextSides {
        base: design_files(base)?,
        ours: design_files(ours)?,
        theirs: design_files(theirs)?,
    })
}

impl ConflictSession {
    /// 프로젝트 루트 `root`(Git 작업 트리 안)의 conflict 세션을 엽니다. 작업 트리·index는 읽기만 합니다.
    pub fn open(git: &dyn MergeGit, root: &Path) -> Result<ConflictSession, SessionError> {
        let entries = git.unmerged(root).map_err(SessionError::Git)?;
        let operation = git.operation(root).map_err(SessionError::Git)?;
        let mut units = Vec::new();
        let mut raw = Vec::new();
        let mut unsupported = Vec::new();
        let text_paths: Vec<PathBuf> = entries
            .iter()
            .map(|entry| entry.path.clone())
            .filter(|path| is_text_source_path(path))
            .collect();
        let mut text_generation = false;
        // 텍스트 원본 프로젝트에서 옛 배치 cache pointer만 conflict여도(원본은 driver나 Git이 깨끗이 병합) 원본 단위가
        // 그 pointer를 지워 해결합니다. cache는 Git 밖이고 병합 뒤 열기가 원본에서 다시 만듭니다(ADR-0122).
        let text_project = root.join(DESIGN_PREFIX).join(DOCUMENT_FILE).is_file();
        let cache_conflict = entries
            .iter()
            .any(|entry| entry.path == Path::new(CURRENT_POINTER));
        if !text_paths.is_empty() || (text_project && cache_conflict) {
            match Self::text_source(git, root, &entries, operation)? {
                Ok((input, base, present)) => {
                    let mut paths = text_paths.clone();
                    if let Some(entry) = entries
                        .iter()
                        .find(|entry| entry.path == Path::new(CURRENT_POINTER))
                    {
                        text_generation = true;
                        paths.push(entry.path.clone());
                    }
                    let path = text_paths
                        .first()
                        .cloned()
                        .unwrap_or_else(|| PathBuf::from(CURRENT_POINTER));
                    let mut unit = Self::unit(root, path, UnitKind::TextSource, input)?;
                    unit.text = Some(TextUnit {
                        base,
                        paths,
                        present,
                    });
                    units.push(unit);
                }
                Err(reason) => {
                    for path in &text_paths {
                        unsupported.push((path.clone(), reason.clone()));
                    }
                    if text_paths.is_empty() {
                        text_generation = true;
                        unsupported.push((PathBuf::from(CURRENT_POINTER), reason));
                    }
                }
            }
        }
        for entry in &entries {
            let path = entry.path.clone();
            if is_text_source_path(&path) || (text_generation && path == Path::new(CURRENT_POINTER))
            {
                continue;
            }
            if is_component_source_path(&path) {
                let name = path.file_name().unwrap_or_default();
                let mut sides = Vec::new();
                for stage in 0..3 {
                    let bytes = stage_bytes(git, root, entry, stage)?;
                    sides.push(decode_component_file(name, &bytes));
                }
                let mut sides = sides.into_iter();
                let (Some(Ok(base)), Some(Ok(ours)), Some(Ok(theirs))) =
                    (sides.next(), sides.next(), sides.next())
                else {
                    unsupported.push((path, "컴포넌트 원본 stage를 읽을 수 없음".into()));
                    continue;
                };
                units.push(Self::unit(
                    root,
                    path,
                    UnitKind::ComponentSource,
                    MergeInput { base, ours, theirs },
                )?);
            } else if path == Path::new(CURRENT_POINTER) {
                // 옛 배치 cache pointer. 원본이 없는 옛 chunk 프로젝트의 generation은 Git 밖 cache 위치에 다시 쓸 수 없고
                // (ADR-0122) Git에 남길 원본도 없어 의미 병합하지 않습니다.
                unsupported.push((
                    path,
                    "텍스트 원본이 없는 옛 배치 generation pointer conflict는 의미 병합하지 않습니다(stellar text-source adopt 뒤 다시 병합)".into(),
                ));
            } else if path == Path::new("stellar.yaml") || path.starts_with("design") {
                unsupported.push((path, "의미 병합하지 않는 Stellar 저장 경로".into()));
            } else {
                raw.push(path);
            }
        }
        Ok(ConflictSession {
            root: root.to_path_buf(),
            entries,
            units,
            raw,
            unsupported,
            operation,
        })
    }

    fn unit(
        root: &Path,
        path: PathBuf,
        kind: UnitKind,
        input: MergeInput,
    ) -> Result<SessionUnit, SessionError> {
        let objects = objects_of(&input);
        let candidate =
            CandidateSnapshot::build(input).map_err(|e| SessionError::Io(e.to_string()))?;
        Ok(SessionUnit {
            observed: observed_hash(root, &path),
            path,
            kind,
            candidate,
            objects,
            text: None,
        })
    }

    /// 텍스트 원본 단위의 세 쪽 파일 집합(ADR-0153 결정 2): 진행 중인 작업의 세 쪽 commit의 `design/` 원본
    /// ([`MergeGit::side_files`])입니다. 한쪽이 새 원본 파일(View 등)을 더하거나 지워도 세 쪽이 각자 맞는 파일 집합이라
    /// 그대로 읽힙니다. 세 쪽 commit을 정할 수 없으면 작업 트리의 원본(unmerged 경로 제외)에 unmerged 텍스트 원본·컴포넌트
    /// 원본의 stage blob을 더합니다(ADR-0113 결정 5). 함께 돌려주는 값은 세 쪽 commit에 있던 원본 파일 목록입니다
    /// ([`TextUnit::present`], 작업 트리 문맥이면 빈 목록).
    #[allow(clippy::type_complexity)]
    fn text_source(
        git: &dyn MergeGit,
        root: &Path,
        entries: &[UnmergedEntry],
        operation: GitOperation,
    ) -> Result<Result<(MergeInput, TextMergeBase, BTreeSet<String>), String>, SessionError> {
        let design = root.join(DESIGN_PREFIX.trim_end_matches('/'));
        let mut present = BTreeSet::new();
        let sides = match git.side_files(root, operation) {
            Ok(Some(sides)) => match tree_sides(sides) {
                Ok(sides) => {
                    for files in [&sides.base, &sides.ours, &sides.theirs] {
                        present.extend(files.keys().cloned());
                    }
                    sides
                }
                Err(reason) => return Ok(Err(reason)),
            },
            Ok(None) => {
                let context = match stellar_project::document_io::session::read_source_dir(&design)
                {
                    Ok(files) => files,
                    Err(e) => return Ok(Err(format!("작업 트리 텍스트 원본을 읽을 수 없음: {e}"))),
                };
                match Self::working_tree_sides(git, root, entries, context)? {
                    Ok(sides) => sides,
                    Err(reason) => return Ok(Err(reason)),
                }
            }
            Err(e) => {
                return Ok(Err(format!(
                    "세 쪽 commit의 텍스트 원본을 읽을 수 없음: {e}"
                )))
            }
        };
        Ok(prepare_text_merge(&sides)
            .map(|(input, base)| (input, base, present))
            .map_err(|e| e.to_string()))
    }

    /// 세 쪽 commit을 정할 수 없을 때의 세 쪽 파일 집합: 작업 트리 문맥(unmerged 경로 제외)에 stage blob을 더합니다.
    fn working_tree_sides(
        git: &dyn MergeGit,
        root: &Path,
        entries: &[UnmergedEntry],
        mut context: BTreeMap<String, String>,
    ) -> Result<Result<TextSides, String>, SessionError> {
        let mut sides = TextSides::default();
        let unmerged: Vec<(String, &UnmergedEntry)> = entries
            .iter()
            .filter_map(|entry| design_relative(&entry.path).map(|relative| (relative, entry)))
            .filter(|(relative, _)| {
                !stellar_project::document_io::flow_source::is_flow_path(relative)
            })
            .collect();
        for (relative, _) in &unmerged {
            context.remove(relative);
        }
        sides.base = context.clone();
        sides.ours = context.clone();
        sides.theirs = context;
        for (relative, entry) in unmerged {
            for (stage, files) in [&mut sides.base, &mut sides.ours, &mut sides.theirs]
                .into_iter()
                .enumerate()
            {
                if entry.stages[stage].is_none() {
                    continue;
                }
                let bytes = stage_bytes(git, root, entry, stage)?;
                match String::from_utf8(bytes) {
                    Ok(text) => {
                        files.insert(relative.clone(), text);
                    }
                    Err(_) => return Ok(Err(format!("UTF-8이 아닌 원본 stage: {relative}"))),
                }
            }
        }
        Ok(Ok(sides))
    }

    /// 프로젝트 루트.
    pub fn root(&self) -> &Path {
        &self.root
    }

    /// 세션을 연 때의 unmerged 목록.
    pub fn entries(&self) -> &[UnmergedEntry] {
        &self.entries
    }

    /// 의미 병합 단위(Git index 순서).
    pub fn units(&self) -> &[SessionUnit] {
        &self.units
    }

    /// raw Git conflict(Stellar 파일이 아님, XIV.11.4).
    pub fn raw_conflicts(&self) -> &[PathBuf] {
        &self.raw
    }

    /// 의미 병합하지 못한 Stellar 경로와 이유.
    pub fn unsupported(&self) -> &[(PathBuf, String)] {
        &self.unsupported
    }

    /// 세션을 연 때 진행 중이던 Git 작업.
    pub fn operation(&self) -> GitOperation {
        self.operation
    }

    /// 모든 semantic conflict(전역 번호 순서).
    pub fn conflicts(&self) -> Vec<SessionConflict<'_>> {
        let mut out = Vec::new();
        for unit in &self.units {
            for conflict in unit.candidate.conflicts() {
                out.push(SessionConflict {
                    index: out.len(),
                    unit,
                    conflict,
                });
            }
        }
        out
    }

    /// 객체가 속한 raw conflict 경로(semantic conflict → raw 경로 대응).
    pub fn paths_for(&self, object: StableId) -> Vec<&Path> {
        self.units
            .iter()
            .filter(|unit| unit.objects.contains(&object))
            .map(|unit| unit.path.as_path())
            .collect()
    }

    /// raw 경로별 객체 대응(raw 경로 → semantic 객체).
    pub fn objects_by_path(&self) -> BTreeMap<&Path, &BTreeSet<StableId>> {
        self.units
            .iter()
            .map(|unit| (unit.path.as_path(), &unit.objects))
            .collect()
    }

    /// 전역 번호의 conflict를 해결합니다. C에만 적용하며 역 command를 돌려줍니다(XIV.12.2).
    pub fn resolve(
        &mut self,
        index: usize,
        resolution: Resolution,
    ) -> Result<CandidateCommand, ResolutionError> {
        let mut remaining = index;
        for unit in &mut self.units {
            let count = unit.candidate.conflicts().len();
            if remaining < count {
                let conflict = &unit.candidate.conflicts()[remaining];
                let command = CandidateCommand::Resolve {
                    object: conflict.object,
                    target: conflict.target.clone(),
                    resolution,
                };
                return unit.candidate.apply(&command);
            }
            remaining -= count;
        }
        Err(ResolutionError::UnknownConflict)
    }
}

/// 계획한 파일 쓰기 하나(프로젝트 기준 경로, `None` = 삭제).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PlannedWrite {
    /// 프로젝트 기준 경로.
    pub path: PathBuf,
    /// 새 bytes(`None`이면 파일 삭제).
    pub bytes: Option<Vec<u8>>,
}

/// 검증한 모든 단위의 쓰기 계획(XIV.12.4). 파일은 아직 쓰지 않았습니다.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WritePlan {
    /// 파일 쓰기(chunk → 컴포넌트 원본 → manifest → current pointer, 같은 등급은 경로 순서).
    pub writes: Vec<PlannedWrite>,
    /// resolved 처리할 경로(`git add`).
    pub add: Vec<PathBuf>,
}

/// 쓰기 계획 실패.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PlanError {
    /// 의미 병합 단위가 없음.
    NothingToWrite,
    /// 단위가 쓰기 조건(미해결 0, 새 위반 0)을 통과하지 못함.
    Blocked {
        /// 단위 경로.
        path: PathBuf,
        /// 상태.
        status: UnitStatus,
    },
    /// 결과를 저장 형식으로 쓸 수 없음.
    Encode {
        /// 단위 경로.
        path: PathBuf,
        /// 원인.
        reason: String,
    },
}

impl fmt::Display for PlanError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            PlanError::NothingToWrite => f.write_str("의미 병합할 conflict 단위가 없습니다"),
            PlanError::Blocked { path, status } => write!(
                f,
                "{}: 미해결 conflict {}개, 새 snapshot 위반 {}개",
                path.display(),
                status.unresolved,
                status.violations
            ),
            PlanError::Encode { path, reason } => write!(f, "{}: {reason}", path.display()),
        }
    }
}

impl std::error::Error for PlanError {}

impl ConflictSession {
    /// 모든 단위를 검증하고(XIV.12.3) 쓸 파일을 계획합니다(XIV.12.4). 하나라도 막히면 아무것도 계획하지 않습니다.
    pub fn plan(&self) -> Result<WritePlan, PlanError> {
        if self.units.is_empty() {
            return Err(PlanError::NothingToWrite);
        }
        let mut writes = BTreeMap::new();
        let mut add = Vec::new();
        for unit in &self.units {
            let validated = unit.candidate.validate().map_err(|_| PlanError::Blocked {
                path: unit.path.clone(),
                status: unit.status(),
            })?;
            let encode = |reason: String| PlanError::Encode {
                path: unit.path.clone(),
                reason,
            };
            match unit.kind {
                UnitKind::ComponentSource => {
                    let name = unit.path.file_name().unwrap_or_default();
                    let bytes = super::component_file::encode_component_candidate(validated, name)
                        .map_err(|e| encode(e.to_string()))?;
                    writes.insert(unit.path.clone(), bytes);
                    add.push(unit.path.clone());
                }
                UnitKind::Generation => {
                    let _ = validated;
                    return Err(encode(
                        "옛 배치 generation 단위는 쓰지 않습니다(ADR-0122)".into(),
                    ));
                }
                UnitKind::TextSource => {
                    let text = unit
                        .text
                        .as_ref()
                        .ok_or_else(|| encode("텍스트 원본 기준이 없음".into()))?;
                    let files = text
                        .base
                        .encode(validated.snapshot())
                        .map_err(|e| encode(e.to_string()))?;
                    let project_path =
                        |relative: &str| PathBuf::from(format!("{DESIGN_PREFIX}{relative}"));
                    for (relative, content) in &files {
                        let path = project_path(relative);
                        let unmerged = text.paths.contains(&path);
                        let current = std::fs::read(self.root.join(&path)).ok();
                        if unmerged || current.as_deref() != Some(content.as_bytes()) {
                            writes.insert(path.clone(), Some(content.clone().into_bytes()));
                            add.push(path);
                        }
                    }
                    let candidates: BTreeSet<&String> =
                        text.base.ours().keys().chain(&text.present).collect();
                    for relative in candidates {
                        let path = project_path(relative);
                        // 컴포넌트 원본(정의·interface)과 추가 root 문서는 이 결과 밖이라 지우지 않습니다(ADR-0145
                        // 결정 4).
                        if !files.contains_key(relative)
                            && !crate::merge_text::is_component_file(relative)
                            && !stellar_project::document_io::source_v4::documents::is_documents_path(
                                relative,
                            )
                            && self.root.join(&path).exists()
                        {
                            writes.insert(path.clone(), None);
                            add.push(path);
                        }
                    }
                    for path in &text.paths {
                        // 옛 배치 cache pointer는 지워서 해결합니다(cache는 Git 밖, ADR-0122). 원본 결과와 짝이 아닌
                        // 로컬 cache는 다음 열기가 원본에서 다시 만듭니다.
                        if path == Path::new(CURRENT_POINTER) && self.root.join(path).exists() {
                            writes.insert(path.clone(), None);
                        }
                        add.push(path.clone());
                    }
                }
            }
        }
        add.sort();
        add.dedup();
        let mut writes: Vec<PlannedWrite> = writes
            .into_iter()
            .map(|(path, bytes)| PlannedWrite { path, bytes })
            .collect();
        // 세대 저장 순서(chunk → manifest → current pointer)를 지킵니다. 경로 순서로 두면 `design/current`가 먼저
        // 쓰여, 중간에 프로세스가 끝나면 pointer가 아직 없는 manifest를 가리킵니다.
        writes.sort_by_key(|write| write_rank(&write.path));
        Ok(WritePlan { writes, add })
    }
}

/// 쓰기 순서 등급: chunk 0, 그 밖(원본) 1, generation manifest 2, current pointer 3. 같은 등급은 경로 순서입니다.
/// cache 경로는 저장소 위치 함수(`stellar_storage::location`)로 판정합니다.
fn write_rank(path: &Path) -> u8 {
    let cache = Path::new(stellar_project::cache::CACHE_RELATIVE);
    if path == stellar_storage::generation::current::current_pointer_path(Path::new("")) {
        3
    } else if path.starts_with(cache.join(stellar_storage::location::GENERATIONS_DIR)) {
        2
    } else if path.starts_with(cache.join(stellar_storage::location::OBJECTS_DIR)) {
        0
    } else {
        1
    }
}

#[cfg(test)]
pub(crate) mod tests;
