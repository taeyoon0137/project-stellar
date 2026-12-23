//! 프로젝트 신뢰 상태 (IV.5.2).
//!
//! 신뢰 상태는 [`ProjectIdentity`]의 **canonical target**(symlink를 모두 해석한 실경로)을 키로
//! 저장합니다. 따라서:
//! - **symlink alias**: 같은 target을 가리키는 서로 다른 symlink 경로는 신뢰를 **공유**합니다.
//! - **root rename/move**: 폴더를 옮기면 canonical target이 달라져 신뢰가 **이어지지 않습니다**
//!   (재신뢰 필요 — 옮겨지거나 복제된 폴더를 자동 신뢰하지 않는 안전 정책).
//!
//! 본 모듈은 **인터페이스**([`TrustStore`])와 in-memory 구현을 정의합니다. OS 사용자 데이터
//! 영역에 영속하는 실제 구현과 UI 연결은 후속에서 합니다.

use std::collections::HashSet;
use std::path::{Path, PathBuf};

use crate::identity::ProjectIdentity;

/// 신뢰 상태.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TrustStatus {
    /// 신뢰됨.
    Trusted,
    /// 신뢰되지 않음(기본값).
    NotTrusted,
}

/// 신뢰 저장 키: identity의 canonical target(실경로).
pub fn trust_key(identity: &ProjectIdentity) -> &Path {
    identity.canonical_target()
}

/// 프로젝트 신뢰 상태 저장 인터페이스.
pub trait TrustStore {
    /// identity의 신뢰 상태(모르면 `NotTrusted`).
    fn status(&self, identity: &ProjectIdentity) -> TrustStatus;
    /// identity의 신뢰 상태를 설정합니다.
    fn set(&mut self, identity: &ProjectIdentity, status: TrustStatus);
    /// identity의 신뢰 기록을 제거합니다(이후 `NotTrusted`).
    fn forget(&mut self, identity: &ProjectIdentity);
}

/// in-memory 신뢰 저장소(신뢰된 canonical target 집합). 테스트·임시용.
#[derive(Debug, Default)]
pub struct InMemoryTrustStore {
    trusted: HashSet<PathBuf>,
}

impl InMemoryTrustStore {
    /// 빈 저장소.
    pub fn new() -> InMemoryTrustStore {
        InMemoryTrustStore {
            trusted: HashSet::new(),
        }
    }
}

impl TrustStore for InMemoryTrustStore {
    fn status(&self, identity: &ProjectIdentity) -> TrustStatus {
        if self.trusted.contains(trust_key(identity)) {
            TrustStatus::Trusted
        } else {
            TrustStatus::NotTrusted
        }
    }

    fn set(&mut self, identity: &ProjectIdentity, status: TrustStatus) {
        let key = trust_key(identity);
        match status {
            TrustStatus::Trusted => {
                self.trusted.insert(key.to_path_buf());
            }
            TrustStatus::NotTrusted => {
                self.trusted.remove(key);
            }
        }
    }

    fn forget(&mut self, identity: &ProjectIdentity) {
        self.trusted.remove(trust_key(identity));
    }
}
