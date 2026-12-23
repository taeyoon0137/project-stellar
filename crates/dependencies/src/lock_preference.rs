//! lockfile가 있으면 선택자가 바뀌지 않은 의존성은 network 없이 lock commit을 씁니다 (XV.4.3, ADR-0137 결정 3).
//!
//! [`LockPreferringResolver`]는 다른 [`SelectorResolver`](시스템 Git 구현, XV.2.4)를 감쌉니다. resolver가
//! `(repository, 선택자)`를 물으면 기존 lock entry 가운데 **같은 repository 비교 키와 같은 선언 선택자**를 기록한 entry의
//! exact commit을 돌려주고, 안쪽 resolver(= `ls-remote`·fetch)를 부르지 않습니다. 선택자가 바뀌었거나(lock entry의
//! `requested`와 다름) lock에 없는 의존성만 안쪽 resolver가 해석합니다.
//!
//! - 같은 `(repository, 선택자)`를 기록한 entry들이 서로 다른 commit을 가리키면(손상된 lock) 어느 것도 고르지 않고 안쪽
//!   resolver에 맡깁니다(fail closed: 임의의 commit을 고르지 않음).
//! - update처럼 같은 선택자를 다시 해석해야 하는 경우(branch 이동 확인)는 [`LockPreferringResolver::refresh`]로 그
//!   `(repository, 선택자)`의 lock 우선을 끕니다.
//! - 이 해석기는 commit만 정합니다. 해석한 commit의 매니페스트·cache entry도 network 없이 읽으려면 호출자가 cache를 먼저
//!   보는 공급자를 씁니다(project `library_resolve`).

use std::collections::{BTreeMap, BTreeSet};

use crate::declaration::{CommitId, RepositoryUrl, VersionSelector};
use crate::lock::LockDocument;
use crate::selection::{SelectorError, SelectorResolver};

/// lock pin 표의 key: (repository 비교 키, 선언 선택자).
type PinKey = (String, VersionSelector);

/// lock commit을 먼저 쓰는 선택자 해석기.
pub struct LockPreferringResolver<S> {
    inner: S,
    pins: BTreeMap<PinKey, CommitId>,
    refreshed: BTreeSet<PinKey>,
    pinned_hits: usize,
}

impl<S: SelectorResolver> LockPreferringResolver<S> {
    /// `lock`(없으면 pin 없음)의 entry로 pin 표를 만듭니다.
    pub fn new(lock: Option<&LockDocument>, inner: S) -> LockPreferringResolver<S> {
        let mut pins: BTreeMap<PinKey, CommitId> = BTreeMap::new();
        let mut conflicting: BTreeSet<PinKey> = BTreeSet::new();
        for entry in lock.map(LockDocument::entries).unwrap_or_default() {
            let key = (entry.repository.comparison_key(), entry.requested.clone());
            match pins.get(&key) {
                Some(commit) if commit != &entry.exact_commit => {
                    conflicting.insert(key);
                }
                Some(_) => {}
                None => {
                    pins.insert(key, entry.exact_commit.clone());
                }
            }
        }
        for key in conflicting {
            pins.remove(&key);
        }
        LockPreferringResolver {
            inner,
            pins,
            refreshed: BTreeSet::new(),
            pinned_hits: 0,
        }
    }

    /// `(repository, selector)`는 lock commit을 쓰지 않고 다시 해석합니다(update).
    pub fn refresh(mut self, repository: &RepositoryUrl, selector: &VersionSelector) -> Self {
        self.refreshed
            .insert((repository.comparison_key(), selector.clone()));
        self
    }

    /// lock commit으로 답한 횟수.
    pub fn pinned_hits(&self) -> usize {
        self.pinned_hits
    }

    /// 안쪽 해석기.
    pub fn inner(&self) -> &S {
        &self.inner
    }

    /// 안쪽 해석기를 돌려받습니다.
    pub fn into_inner(self) -> S {
        self.inner
    }
}

impl<S: SelectorResolver> SelectorResolver for LockPreferringResolver<S> {
    fn resolve(
        &mut self,
        repository: &RepositoryUrl,
        selector: &VersionSelector,
    ) -> Result<CommitId, SelectorError> {
        let key = (repository.comparison_key(), selector.clone());
        if !self.refreshed.contains(&key) {
            if let Some(commit) = self.pins.get(&key) {
                self.pinned_hits += 1;
                return Ok(commit.clone());
            }
        }
        self.inner.resolve(repository, selector)
    }
}
