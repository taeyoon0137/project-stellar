//! 후보 원시 bytes를 Git blob으로 기록합니다(XIV.6.1). index·작업 트리는 변경하지 않습니다.

use std::path::Path;

use crate::candidate_delta::{CandidateDelta, FileDelta};
use crate::decode::GitPath;
use crate::object::{FileMode, ObjectId};
use crate::ops::{run_ok_with_input, GitOpError, ParseFailure};
use crate::runner::argv;
use crate::snapshot::IndexSnapshot;
use crate::trust::GatedGitRunner;

/// blob 기록이 끝난 파일 변경. index 반영은 아직 하지 않은 값입니다.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum WrittenFileDelta {
    /// mode와 기록된 blob OID.
    Upsert {
        /// 저장소 상대 경로.
        path: GitPath,
        /// Git mode.
        mode: FileMode,
        /// 검증된 blob OID.
        oid: ObjectId,
    },
    /// 삭제에는 blob 기록이 필요하지 않습니다.
    Remove {
        /// 저장소 상대 경로.
        path: GitPath,
    },
}

/// 실제 index 설치 전 상태. 기준 index를 후속 경합 검사에 넘깁니다.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WrittenCandidate {
    base: IndexSnapshot,
    changes: Vec<WrittenFileDelta>,
}

impl WrittenCandidate {
    #[cfg(test)]
    pub(crate) fn for_test(base: IndexSnapshot, changes: Vec<WrittenFileDelta>) -> Self {
        Self { base, changes }
    }

    pub(crate) fn inverse(&self, installed: IndexSnapshot) -> Self {
        let original: std::collections::BTreeMap<_, _> = self
            .base
            .entries
            .iter()
            .map(|entry| (&entry.path, entry))
            .collect();
        let changes =
            self.changes
                .iter()
                .map(|change| {
                    let path = match change {
                        WrittenFileDelta::Upsert { path, .. }
                        | WrittenFileDelta::Remove { path } => path,
                    };
                    match original.get(path) {
                        Some(entry) => WrittenFileDelta::Upsert {
                            path: path.clone(),
                            mode: entry.mode,
                            oid: entry.oid.clone(),
                        },
                        None => WrittenFileDelta::Remove { path: path.clone() },
                    }
                })
                .collect();
        Self {
            base: installed,
            changes,
        }
    }

    /// 후보 생성 당시의 index.
    pub fn base_index(&self) -> &IndexSnapshot {
        &self.base
    }

    /// 경로 순 변경 목록.
    pub fn changes(&self) -> &[WrittenFileDelta] {
        &self.changes
    }
}

/// 변경된 blob만 기록합니다. 동일 후보와 삭제는 Git object 기록 0회입니다.
/// Git의 index·작업 트리는 변경하지 않습니다. 반환값은 index 설치 승인이나 성공을 뜻하지 않습니다.
/// 도중 실패하면 부분 결과를 반환하지 않지만 이미 기록한 미참조 object는 남을 수 있습니다.
pub fn write_candidate_blobs(
    git: &GatedGitRunner,
    worktree: &Path,
    delta: &CandidateDelta,
) -> Result<WrittenCandidate, GitOpError> {
    git.runner()?;
    let mut changes = Vec::with_capacity(delta.changes().len());
    for change in delta.changes() {
        changes.push(match change {
            FileDelta::Upsert { path, mode, bytes } => WrittenFileDelta::Upsert {
                path: path.clone(),
                mode: *mode,
                oid: write_blob(git, worktree, bytes)?,
            },
            FileDelta::Remove { path } => WrittenFileDelta::Remove { path: path.clone() },
        });
    }
    Ok(WrittenCandidate {
        base: delta.base_index().clone(),
        changes,
    })
}

/// Git이 출력한 단일 object ID를 검증합니다(null·추가 레코드·공백 거부).
pub(crate) fn parse_written_oid(command: &'static str, raw: &[u8]) -> Result<ObjectId, GitOpError> {
    raw.strip_suffix(b"\n")
        .and_then(ObjectId::from_hex_bytes)
        .filter(|oid| !oid.is_null())
        .ok_or_else(|| {
            ParseFailure::new(
                command,
                "단일 non-null object ID가 아닙니다",
                &raw[..raw.len().min(128)],
            )
            .into()
        })
}

/// `hash-object -w --stdin` 1회로 원시 blob을 기록합니다. 경로·filter·shell은 사용하지 않습니다.
/// 실패 전에 쓴 object는 미참조 상태로 남을 수 있으며 삭제하거나 rollback하지 않습니다.
pub fn write_blob(
    git: &GatedGitRunner,
    worktree: &Path,
    bytes: &[u8],
) -> Result<ObjectId, GitOpError> {
    let output = run_ok_with_input(
        git,
        worktree,
        &argv(["hash-object", "-w", "--stdin"]),
        bytes,
    )?;
    parse_written_oid("hash-object -w --stdin", &output.stdout)
}
