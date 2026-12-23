//! layout worker result guard (X.7.5).
//!
//! 레이아웃은 worker에서 계산될 수 있고, 그 사이 문서가 바뀌면 늦게 도착한 결과는 현재 문서와 맞지
//! 않습니다. [`LayoutResultGuard`]는 현재 기대 job(= [`DocumentRevision`] + 입력 hash)을 들고 있다가
//! worker 결과의 job이 **둘 다** 일치할 때만 적용합니다. 그 밖의 결과는 이유([`StaleReason`])와 함께
//! 버리며 적용된 결과를 바꾸지 않습니다.
//!
//! - revision이 같아도 입력 hash가 다르면(같은 revision에서 다른 입력으로 계산) 버립니다.
//! - 입력 hash가 같아도 revision이 다르면(이전·미래 revision 결과) 버립니다.
//! - 현재 job의 결과가 이미 적용되었으면 같은 job의 중복 결과도 버립니다.
//! - 기대 revision은 되돌아갈 수 없습니다(역행 갱신은 오류).

use std::fmt;

use stellar_core_types::revision::DocumentRevision;

use crate::cache::{LayoutInputHash, LayoutInputHasher};
use crate::input::LayoutInput;
use crate::output::LayoutResult;
use crate::revision::LayoutRevision;

impl LayoutInput {
    /// canonical bytes의 입력 hash(X.1.4 hasher, X.7.5 job 식별).
    pub fn input_hash(&self) -> LayoutInputHash {
        let mut hasher = LayoutInputHasher::new();
        hasher.write_bytes(&self.encode());
        hasher.finish()
    }
}

/// worker에 보낸 레이아웃 계산 단위 (X.7.5).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct LayoutJob {
    /// 계산 기준 문서 revision.
    pub revision: DocumentRevision,
    /// 계산 기준 입력 hash.
    pub input_hash: LayoutInputHash,
}

impl LayoutJob {
    /// 입력으로부터 job을 만듭니다.
    pub fn for_input(revision: DocumentRevision, input: &LayoutInput) -> LayoutJob {
        LayoutJob {
            revision,
            input_hash: input.input_hash(),
        }
    }
}

/// worker가 돌려준 결과.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LayoutWorkerResult {
    /// 계산한 job.
    pub job: LayoutJob,
    /// 레이아웃 결과.
    pub result: LayoutResult,
}

/// 결과를 버린 이유 (X.7.5).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StaleReason {
    /// 문서 revision이 현재 기대와 다릅니다.
    RevisionMismatch {
        /// 기대 revision.
        expected: DocumentRevision,
        /// 결과 revision.
        actual: DocumentRevision,
    },
    /// revision은 같지만 입력 hash가 다릅니다.
    InputHashMismatch {
        /// 기대 hash.
        expected: LayoutInputHash,
        /// 결과 hash.
        actual: LayoutInputHash,
    },
    /// 현재 job의 결과가 이미 적용되었습니다.
    Duplicate,
}

impl fmt::Display for StaleReason {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            StaleReason::RevisionMismatch { expected, actual } => write!(
                f,
                "레이아웃 결과 revision {}가 기대 revision {}와 다릅니다",
                actual.0, expected.0
            ),
            StaleReason::InputHashMismatch { expected, actual } => {
                write!(
                    f,
                    "레이아웃 결과 입력 hash {actual}가 기대 {expected}와 다릅니다"
                )
            }
            StaleReason::Duplicate => f.write_str("이미 적용한 job의 중복 레이아웃 결과입니다"),
        }
    }
}

/// 결과 제출 결과.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum GuardOutcome {
    /// 적용했습니다(새 layout revision).
    Applied(LayoutRevision),
    /// 버렸습니다.
    Discarded(StaleReason),
}

/// guard 오류.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum GuardError {
    /// 기대 revision을 이전 값으로 되돌리려 했습니다.
    RevisionRegressed {
        /// 현재 기대 revision.
        current: DocumentRevision,
        /// 시도한 revision.
        attempted: DocumentRevision,
    },
    /// layout revision 카운터가 범위를 넘었습니다.
    LayoutRevisionOverflow,
}

impl fmt::Display for GuardError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            GuardError::RevisionRegressed { current, attempted } => write!(
                f,
                "기대 문서 revision을 {}에서 {}로 되돌릴 수 없습니다",
                current.0, attempted.0
            ),
            GuardError::LayoutRevisionOverflow => {
                f.write_str("layout revision이 범위를 넘었습니다")
            }
        }
    }
}

impl std::error::Error for GuardError {}

/// 적용·폐기 집계.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct GuardStats {
    /// 적용한 결과 수.
    pub applied: u64,
    /// 버린 결과 수.
    pub discarded: u64,
}

/// stale 결과를 버리는 worker result guard (X.7.5).
#[derive(Debug, Clone)]
pub struct LayoutResultGuard {
    expected: LayoutJob,
    expected_applied: bool,
    applied: Option<(LayoutJob, LayoutResult)>,
    layout_revision: LayoutRevision,
    stats: GuardStats,
}

impl LayoutResultGuard {
    /// 처음 기대 job으로 guard를 만듭니다.
    pub fn new(expected: LayoutJob) -> LayoutResultGuard {
        LayoutResultGuard {
            expected,
            expected_applied: false,
            applied: None,
            layout_revision: LayoutRevision::INITIAL,
            stats: GuardStats::default(),
        }
    }

    /// 문서가 바뀌어 기대 job을 갱신합니다. revision 역행은 오류입니다(같은 revision은 허용).
    pub fn expect(&mut self, job: LayoutJob) -> Result<(), GuardError> {
        if job.revision < self.expected.revision {
            return Err(GuardError::RevisionRegressed {
                current: self.expected.revision,
                attempted: job.revision,
            });
        }
        if job != self.expected {
            self.expected = job;
            self.expected_applied = false;
        }
        Ok(())
    }

    /// 현재 기대 job.
    pub const fn expected(&self) -> LayoutJob {
        self.expected
    }

    /// worker 결과를 제출합니다. 기대 job과 정확히 같을 때만 적용합니다.
    pub fn submit(&mut self, result: LayoutWorkerResult) -> Result<GuardOutcome, GuardError> {
        let outcome = if result.job.revision != self.expected.revision {
            Some(StaleReason::RevisionMismatch {
                expected: self.expected.revision,
                actual: result.job.revision,
            })
        } else if result.job.input_hash != self.expected.input_hash {
            Some(StaleReason::InputHashMismatch {
                expected: self.expected.input_hash,
                actual: result.job.input_hash,
            })
        } else if self.expected_applied {
            Some(StaleReason::Duplicate)
        } else {
            None
        };
        if let Some(reason) = outcome {
            self.stats.discarded = self.stats.discarded.saturating_add(1);
            return Ok(GuardOutcome::Discarded(reason));
        }
        let next = self
            .layout_revision
            .checked_next()
            .ok_or(GuardError::LayoutRevisionOverflow)?;
        self.layout_revision = next;
        self.expected_applied = true;
        self.applied = Some((result.job, result.result));
        self.stats.applied = self.stats.applied.saturating_add(1);
        Ok(GuardOutcome::Applied(next))
    }

    /// 마지막으로 적용한 (job, 결과).
    pub fn applied(&self) -> Option<(&LayoutJob, &LayoutResult)> {
        self.applied.as_ref().map(|(job, result)| (job, result))
    }

    /// 마지막으로 적용한 결과의 layout revision.
    pub const fn layout_revision(&self) -> LayoutRevision {
        self.layout_revision
    }

    /// 적용·폐기 집계.
    pub const fn stats(&self) -> GuardStats {
        self.stats
    }
}
