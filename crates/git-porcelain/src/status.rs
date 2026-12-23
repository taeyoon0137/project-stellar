//! `git status --porcelain=v2 -z --branch` 해석 (XIV.2.1).
//!
//! machine parse는 porcelain v2 + `-z`(NUL 종료 레코드)만 사용합니다. 경로는 quote 없는 원시
//! 바이트([`GitPath`])로 보존합니다. 레코드 종류:
//!
//! | 첫 글자 | 종류 | 형식 |
//! |---|---|---|
//! | `#` | header | `# branch.oid`, `# branch.head`, `# branch.upstream`, `# branch.ab` |
//! | `1` | ordinary | `1 XY sub mH mI mW hH hI path` |
//! | `2` | rename/copy | `2 XY sub mH mI mW hH hI Xscore path` + 다음 레코드 `origPath` |
//! | `u` | unmerged | `u XY sub m1 m2 m3 mW h1 h2 h3 path` |
//! | `?` | untracked | `? path` |
//! | `!` | ignored | `! path` |
//!
//! Git 문서대로 모르는 header(`# stash` 등)는 무시하되 원시 바이트를 보존합니다. 모르는 레코드
//! 종류나 형식 오류는 추측하지 않고 [`ParseFailure`]로 실패합니다(부분 결과를 성공으로 반환하지
//! 않음). 실행은 trust gate를 거치고, 다른 Git 명령과 index lock이 경합하지 않도록
//! `--no-optional-locks`를 붙입니다.

use std::path::Path;

use crate::decode::{split_nul_terminated, GitPath};
use crate::object::{FileMode, ObjectId};
use crate::ops::{run_ok, GitOpError, ParseFailure};
use crate::runner::argv;
use crate::trust::GatedGitRunner;

const COMMAND: &str = "status --porcelain=v2";

/// index 또는 worktree 쪽 변경 코드(`XY`의 한 글자).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum StatusCode {
    /// `.` 변경 없음.
    Unmodified,
    /// `M` 수정.
    Modified,
    /// `T` 종류 변경(파일↔symlink 등).
    TypeChanged,
    /// `A` 추가.
    Added,
    /// `D` 삭제.
    Deleted,
    /// `R` 이름 변경.
    Renamed,
    /// `C` 복사.
    Copied,
    /// `U` 병합되지 않음(unmerged).
    Unmerged,
}

impl StatusCode {
    /// 상태 글자에서 만듭니다.
    pub fn from_byte(b: u8) -> Option<StatusCode> {
        Some(match b {
            b'.' => StatusCode::Unmodified,
            b'M' => StatusCode::Modified,
            b'T' => StatusCode::TypeChanged,
            b'A' => StatusCode::Added,
            b'D' => StatusCode::Deleted,
            b'R' => StatusCode::Renamed,
            b'C' => StatusCode::Copied,
            b'U' => StatusCode::Unmerged,
            _ => return None,
        })
    }

    /// Git 상태 글자.
    pub fn as_char(self) -> char {
        match self {
            StatusCode::Unmodified => '.',
            StatusCode::Modified => 'M',
            StatusCode::TypeChanged => 'T',
            StatusCode::Added => 'A',
            StatusCode::Deleted => 'D',
            StatusCode::Renamed => 'R',
            StatusCode::Copied => 'C',
            StatusCode::Unmerged => 'U',
        }
    }

    /// 변경이 있는지(`.`가 아님).
    pub fn is_changed(self) -> bool {
        self != StatusCode::Unmodified
    }
}

/// submodule 상태(`sub` 필드).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum SubmoduleState {
    /// submodule이 아님(`N...`).
    NotSubmodule,
    /// submodule(`S<c><m><u>`).
    Submodule {
        /// 기록된 commit과 다른 commit을 가리킴(`C`).
        commit_changed: bool,
        /// tracked 변경이 있음(`M`).
        has_tracked_changes: bool,
        /// untracked 파일이 있음(`U`).
        has_untracked_changes: bool,
    },
}

impl SubmoduleState {
    fn parse(raw: &[u8]) -> Option<SubmoduleState> {
        match raw {
            b"N..." => Some(SubmoduleState::NotSubmodule),
            [b'S', c, m, u] => {
                let flag = |b: u8, set: u8| match b {
                    b'.' => Some(false),
                    x if x == set => Some(true),
                    _ => None,
                };
                Some(SubmoduleState::Submodule {
                    commit_changed: flag(*c, b'C')?,
                    has_tracked_changes: flag(*m, b'M')?,
                    has_untracked_changes: flag(*u, b'U')?,
                })
            }
            _ => None,
        }
    }
}

/// ordinary 또는 rename/copy 항목의 공통 필드.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ChangedEntry {
    /// index 쪽(HEAD→index) 변경.
    pub index: StatusCode,
    /// worktree 쪽(index→worktree) 변경.
    pub worktree: StatusCode,
    /// submodule 상태.
    pub submodule: SubmoduleState,
    /// HEAD의 mode.
    pub mode_head: FileMode,
    /// index의 mode.
    pub mode_index: FileMode,
    /// worktree의 mode.
    pub mode_worktree: FileMode,
    /// HEAD의 object ID.
    pub oid_head: ObjectId,
    /// index의 object ID.
    pub oid_index: ObjectId,
    /// 경로(원시 바이트).
    pub path: GitPath,
}

/// rename과 copy 구분.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RenameKind {
    /// `R`.
    Renamed,
    /// `C`.
    Copied,
}

/// rename/copy 항목.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RenamedEntry {
    /// 공통 필드(`path`는 새 경로).
    pub entry: ChangedEntry,
    /// rename 또는 copy.
    pub kind: RenameKind,
    /// 유사도 점수(0~100).
    pub score: u8,
    /// 원래 경로.
    pub original_path: GitPath,
}

/// unmerged 항목의 충돌 종류(`XY`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum UnmergedKind {
    /// `DD` 양쪽 삭제.
    BothDeleted,
    /// `AU` 우리 쪽 추가.
    AddedByUs,
    /// `UD` 상대 쪽 삭제.
    DeletedByThem,
    /// `UA` 상대 쪽 추가.
    AddedByThem,
    /// `DU` 우리 쪽 삭제.
    DeletedByUs,
    /// `AA` 양쪽 추가.
    BothAdded,
    /// `UU` 양쪽 수정.
    BothModified,
}

impl UnmergedKind {
    fn parse(xy: &[u8]) -> Option<UnmergedKind> {
        Some(match xy {
            b"DD" => UnmergedKind::BothDeleted,
            b"AU" => UnmergedKind::AddedByUs,
            b"UD" => UnmergedKind::DeletedByThem,
            b"UA" => UnmergedKind::AddedByThem,
            b"DU" => UnmergedKind::DeletedByUs,
            b"AA" => UnmergedKind::BothAdded,
            b"UU" => UnmergedKind::BothModified,
            _ => return None,
        })
    }

    /// Git `XY` 문자열.
    pub fn as_str(self) -> &'static str {
        match self {
            UnmergedKind::BothDeleted => "DD",
            UnmergedKind::AddedByUs => "AU",
            UnmergedKind::DeletedByThem => "UD",
            UnmergedKind::AddedByThem => "UA",
            UnmergedKind::DeletedByUs => "DU",
            UnmergedKind::BothAdded => "AA",
            UnmergedKind::BothModified => "UU",
        }
    }
}

/// unmerged 항목.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UnmergedEntry {
    /// 충돌 종류.
    pub kind: UnmergedKind,
    /// submodule 상태.
    pub submodule: SubmoduleState,
    /// stage 1(base)·2(ours)·3(theirs)의 mode.
    pub stage_modes: [FileMode; 3],
    /// worktree의 mode.
    pub mode_worktree: FileMode,
    /// stage 1·2·3의 object ID.
    pub stage_oids: [ObjectId; 3],
    /// 경로.
    pub path: GitPath,
}

/// status 항목.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum StatusEntry {
    /// 일반 변경(`1`).
    Ordinary(ChangedEntry),
    /// rename/copy(`2`).
    Renamed(RenamedEntry),
    /// 병합되지 않은 항목(`u`).
    Unmerged(UnmergedEntry),
    /// untracked(`?`).
    Untracked(GitPath),
    /// ignored(`!`).
    Ignored(GitPath),
}

impl StatusEntry {
    /// 항목 경로(rename/copy는 새 경로).
    pub fn path(&self) -> &GitPath {
        match self {
            StatusEntry::Ordinary(e) => &e.path,
            StatusEntry::Renamed(e) => &e.entry.path,
            StatusEntry::Unmerged(e) => &e.path,
            StatusEntry::Untracked(p) | StatusEntry::Ignored(p) => p,
        }
    }
}

/// `# branch.oid`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum BranchOid {
    /// 아직 commit이 없음(`(initial)`, unborn branch).
    Initial,
    /// 현재 commit.
    Commit(ObjectId),
}

/// `# branch.head`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum BranchHead {
    /// detached HEAD(`(detached)`).
    Detached,
    /// branch 이름(원시 바이트).
    Branch(Vec<u8>),
}

/// `# branch.ab +<ahead> -<behind>`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct AheadBehind {
    /// upstream보다 앞선 commit 수.
    pub ahead: u64,
    /// upstream보다 뒤처진 commit 수.
    pub behind: u64,
}

/// `--branch` header 묶음.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BranchHeaders {
    /// 현재 commit.
    pub oid: BranchOid,
    /// 현재 branch.
    pub head: BranchHead,
    /// upstream 이름(설정된 경우).
    pub upstream: Option<Vec<u8>>,
    /// ahead/behind(upstream이 없거나 사라졌으면 Git이 생략).
    pub ahead_behind: Option<AheadBehind>,
}

/// 해석한 status 전체.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StatusReport {
    /// branch header(`--branch`로 실행했을 때).
    pub branch: Option<BranchHeaders>,
    /// 항목(Git 출력 순서 유지).
    pub entries: Vec<StatusEntry>,
    /// 해석하지 않은 header 원시 바이트(`# ` 이후).
    pub unknown_headers: Vec<Vec<u8>>,
}

/// `status` 실행 옵션(기본: ignored 제외).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct StatusOptions {
    /// ignored 항목 포함(`--ignored=matching`).
    pub include_ignored: bool,
}

/// status를 실행하는 argv(옵션 반영). untracked는 디렉터리로 접지 않고 파일 단위로 봅니다.
pub fn status_args(options: StatusOptions) -> Vec<std::ffi::OsString> {
    let mut args = argv([
        "--no-optional-locks",
        "status",
        "--porcelain=v2",
        "-z",
        "--branch",
        "--untracked-files=all",
    ]);
    if options.include_ignored {
        args.extend(argv(["--ignored=matching"]));
    }
    args
}

/// worktree에서 status를 실행해 해석합니다(trust gate 적용).
pub fn read_status(
    git: &GatedGitRunner,
    worktree: &Path,
    options: StatusOptions,
) -> Result<StatusReport, GitOpError> {
    let output = run_ok(git, worktree, &status_args(options))?;
    Ok(parse_status_v2(&output.stdout)?)
}

/// 공백으로 나눈 앞쪽 필드와 나머지(경로)를 돌려줍니다.
fn split_fields(record: &[u8], fixed: usize) -> Option<(Vec<&[u8]>, &[u8])> {
    let mut fields = Vec::with_capacity(fixed);
    let mut rest = record;
    for _ in 0..fixed {
        let i = rest.iter().position(|b| *b == b' ')?;
        fields.push(&rest[..i]);
        rest = &rest[i + 1..];
    }
    Some((fields, rest))
}

fn mode(raw: &[u8], record: &[u8], name: &str) -> Result<FileMode, ParseFailure> {
    FileMode::from_octal_bytes(raw)
        .ok_or_else(|| ParseFailure::new(COMMAND, format!("잘못된 mode 필드 {name}"), record))
}

fn oid(raw: &[u8], record: &[u8], name: &str) -> Result<ObjectId, ParseFailure> {
    ObjectId::from_hex_bytes(raw)
        .ok_or_else(|| ParseFailure::new(COMMAND, format!("잘못된 object ID 필드 {name}"), record))
}

fn path_field(raw: &[u8], record: &[u8]) -> Result<GitPath, ParseFailure> {
    if raw.is_empty() {
        return Err(ParseFailure::new(COMMAND, "빈 경로", record));
    }
    Ok(GitPath::from_bytes(raw))
}

fn xy(raw: &[u8], record: &[u8]) -> Result<(StatusCode, StatusCode), ParseFailure> {
    match raw {
        [x, y] => match (StatusCode::from_byte(*x), StatusCode::from_byte(*y)) {
            (Some(x), Some(y)) => Ok((x, y)),
            _ => Err(ParseFailure::new(COMMAND, "잘못된 XY 필드", record)),
        },
        _ => Err(ParseFailure::new(COMMAND, "잘못된 XY 필드", record)),
    }
}

fn submodule(raw: &[u8], record: &[u8]) -> Result<SubmoduleState, ParseFailure> {
    SubmoduleState::parse(raw).ok_or_else(|| ParseFailure::new(COMMAND, "잘못된 sub 필드", record))
}

fn changed_entry(
    fields: &[&[u8]],
    path: &[u8],
    record: &[u8],
) -> Result<ChangedEntry, ParseFailure> {
    let (index, worktree) = xy(fields[1], record)?;
    Ok(ChangedEntry {
        index,
        worktree,
        submodule: submodule(fields[2], record)?,
        mode_head: mode(fields[3], record, "mH")?,
        mode_index: mode(fields[4], record, "mI")?,
        mode_worktree: mode(fields[5], record, "mW")?,
        oid_head: oid(fields[6], record, "hH")?,
        oid_index: oid(fields[7], record, "hI")?,
        path: path_field(path, record)?,
    })
}

fn parse_score(raw: &[u8], record: &[u8]) -> Result<(RenameKind, u8), ParseFailure> {
    let bad = || ParseFailure::new(COMMAND, "잘못된 rename score 필드", record);
    let (kind, digits) = match raw.split_first() {
        Some((b'R', rest)) => (RenameKind::Renamed, rest),
        Some((b'C', rest)) => (RenameKind::Copied, rest),
        _ => return Err(bad()),
    };
    if digits.is_empty() || digits.len() > 3 || !digits.iter().all(u8::is_ascii_digit) {
        return Err(bad());
    }
    let score = digits
        .iter()
        .fold(0u32, |acc, d| acc * 10 + u32::from(d - b'0'));
    u8::try_from(score)
        .ok()
        .filter(|s| *s <= 100)
        .map(|s| (kind, s))
        .ok_or_else(bad)
}

fn parse_branch_header(
    body: &[u8],
    record: &[u8],
    oid_h: &mut Option<BranchOid>,
    head_h: &mut Option<BranchHead>,
    upstream: &mut Option<Vec<u8>>,
    ab: &mut Option<AheadBehind>,
) -> Result<bool, ParseFailure> {
    let dup = || ParseFailure::new(COMMAND, "중복된 branch header", record);
    if let Some(value) = body.strip_prefix(b"branch.oid ") {
        let parsed = if value == b"(initial)" {
            BranchOid::Initial
        } else {
            BranchOid::Commit(oid(value, record, "branch.oid")?)
        };
        if oid_h.replace(parsed).is_some() {
            return Err(dup());
        }
    } else if let Some(value) = body.strip_prefix(b"branch.head ") {
        if value.is_empty() {
            return Err(ParseFailure::new(COMMAND, "빈 branch.head", record));
        }
        let parsed = if value == b"(detached)" {
            BranchHead::Detached
        } else {
            BranchHead::Branch(value.to_vec())
        };
        if head_h.replace(parsed).is_some() {
            return Err(dup());
        }
    } else if let Some(value) = body.strip_prefix(b"branch.upstream ") {
        if value.is_empty() || upstream.replace(value.to_vec()).is_some() {
            return Err(dup());
        }
    } else if let Some(value) = body.strip_prefix(b"branch.ab ") {
        let bad = || ParseFailure::new(COMMAND, "잘못된 branch.ab", record);
        let text = std::str::from_utf8(value).map_err(|_| bad())?;
        let (a, b) = text.split_once(' ').ok_or_else(bad)?;
        let ahead = a
            .strip_prefix('+')
            .and_then(|n| n.parse().ok())
            .ok_or_else(bad)?;
        let behind = b
            .strip_prefix('-')
            .and_then(|n| n.parse().ok())
            .ok_or_else(bad)?;
        if ab.replace(AheadBehind { ahead, behind }).is_some() {
            return Err(dup());
        }
    } else {
        return Ok(false);
    }
    Ok(true)
}

/// `git status --porcelain=v2 -z [--branch]` 출력 전체를 해석합니다.
pub fn parse_status_v2(stdout: &[u8]) -> Result<StatusReport, ParseFailure> {
    let records = split_nul_terminated(stdout)
        .map_err(|e| ParseFailure::new(COMMAND, e.to_string(), stdout))?;
    let mut entries = Vec::new();
    let mut unknown_headers = Vec::new();
    let (mut b_oid, mut b_head, mut b_up, mut b_ab) = (None, None, None, None);
    let mut seen_branch_header = false;

    let mut iter = records.into_iter();
    while let Some(record) = iter.next() {
        match record.first() {
            Some(b'#') => {
                let body = record
                    .strip_prefix(b"# ")
                    .ok_or_else(|| ParseFailure::new(COMMAND, "잘못된 header", record))?;
                if parse_branch_header(body, record, &mut b_oid, &mut b_head, &mut b_up, &mut b_ab)?
                {
                    seen_branch_header = true;
                } else {
                    unknown_headers.push(body.to_vec());
                }
            }
            Some(b'1') => {
                let (fields, path) = split_fields(record, 8)
                    .ok_or_else(|| ParseFailure::new(COMMAND, "ordinary 필드 부족", record))?;
                if fields[0] != b"1" {
                    return Err(ParseFailure::new(COMMAND, "알 수 없는 레코드", record));
                }
                entries.push(StatusEntry::Ordinary(changed_entry(&fields, path, record)?));
            }
            Some(b'2') => {
                let (fields, path) = split_fields(record, 9)
                    .ok_or_else(|| ParseFailure::new(COMMAND, "rename 필드 부족", record))?;
                if fields[0] != b"2" {
                    return Err(ParseFailure::new(COMMAND, "알 수 없는 레코드", record));
                }
                let (kind, score) = parse_score(fields[8], record)?;
                let original = iter.next().ok_or_else(|| {
                    ParseFailure::new(COMMAND, "rename 원래 경로 레코드 없음", record)
                })?;
                entries.push(StatusEntry::Renamed(RenamedEntry {
                    entry: changed_entry(&fields, path, record)?,
                    kind,
                    score,
                    original_path: path_field(original, record)?,
                }));
            }
            Some(b'u') => {
                let (fields, path) = split_fields(record, 10)
                    .ok_or_else(|| ParseFailure::new(COMMAND, "unmerged 필드 부족", record))?;
                if fields[0] != b"u" {
                    return Err(ParseFailure::new(COMMAND, "알 수 없는 레코드", record));
                }
                let kind = UnmergedKind::parse(fields[1])
                    .ok_or_else(|| ParseFailure::new(COMMAND, "잘못된 unmerged XY", record))?;
                entries.push(StatusEntry::Unmerged(UnmergedEntry {
                    kind,
                    submodule: submodule(fields[2], record)?,
                    stage_modes: [
                        mode(fields[3], record, "m1")?,
                        mode(fields[4], record, "m2")?,
                        mode(fields[5], record, "m3")?,
                    ],
                    mode_worktree: mode(fields[6], record, "mW")?,
                    stage_oids: [
                        oid(fields[7], record, "h1")?,
                        oid(fields[8], record, "h2")?,
                        oid(fields[9], record, "h3")?,
                    ],
                    path: path_field(path, record)?,
                }));
            }
            Some(b'?') | Some(b'!') => {
                let path = record
                    .get(2..)
                    .filter(|_| record.get(1) == Some(&b' '))
                    .ok_or_else(|| ParseFailure::new(COMMAND, "잘못된 경로 레코드", record))?;
                let path = path_field(path, record)?;
                entries.push(if record[0] == b'?' {
                    StatusEntry::Untracked(path)
                } else {
                    StatusEntry::Ignored(path)
                });
            }
            _ => return Err(ParseFailure::new(COMMAND, "알 수 없는 레코드 종류", record)),
        }
    }

    let branch = if seen_branch_header {
        match (b_oid, b_head) {
            (Some(oid), Some(head)) => Some(BranchHeaders {
                oid,
                head,
                upstream: b_up,
                ahead_behind: b_ab,
            }),
            _ => {
                return Err(ParseFailure::new(
                    COMMAND,
                    "branch.oid 또는 branch.head header 누락",
                    stdout,
                ))
            }
        }
    } else {
        None
    };
    Ok(StatusReport {
        branch,
        entries,
        unknown_headers,
    })
}
