//! 의존성 선언 충돌 validation (XV.1.3).
//!
//! 세 가지 충돌을 구분합니다.
//!
//! | 충돌 | 심각도 | 근거 |
//! |---|---|---|
//! | 같은 logical name 중복 | 오류 | logical name은 dependency path·lock key의 식별자 |
//! | 같은 LibraryId, 다른 선택자 | 경고 | 여러 버전 동시 로드 허용(아키텍처 30.3), 자동 통합 금지 |
//! | 같은 LibraryId, 같은 선택자, 다른 이름 | 경고 | 같은 node로 dedup되는 중복 선언 |
//! | 다른 LibraryId, 같은 repository | 오류 | 한 저장소 root는 한 Stellar 프로젝트(아키텍처 19.1) |
//!
//! repository 비교는 [`RepositoryUrl::comparison_key`]로 정규화합니다. 충돌 결과와 메시지에는
//! URL을 담지 않습니다(XV.1.4).

use std::collections::{BTreeMap, BTreeSet};
use std::fmt;

use crate::declaration::{DependencyDeclaration, LibraryId, LogicalName, RepositoryUrl};

impl RepositoryUrl {
    /// 같은 저장소 판정용 비교 키.
    ///
    /// 끝의 `/`와 `.git`을 제거하고, `scheme://[user@]host/...`와 scp 형식 `[user@]host:path`의
    /// scheme·host만 소문자로 바꿉니다. 경로 대소문자는 보존합니다(서버가 구분할 수 있음).
    /// 비교 키도 URL 원문과 같은 민감값입니다(XV.1.4) — 그룹 판정에만 쓰고 출력하지 않습니다.
    pub fn comparison_key(&self) -> String {
        let mut text = self.reveal().trim_end_matches('/');
        if let Some(stripped) = text.strip_suffix(".git") {
            text = stripped.trim_end_matches('/');
        }
        if let Some((scheme, rest)) = text.split_once("://") {
            let (authority, path) = match rest.find('/') {
                Some(i) => rest.split_at(i),
                None => (rest, ""),
            };
            return format!(
                "{}://{}{path}",
                scheme.to_ascii_lowercase(),
                lowercase_host(authority)
            );
        }
        // scp 형식: 첫 ':'이 첫 '/'보다 앞에 있고, host가 한 글자(Windows drive)가 아님.
        if let Some(colon) = text.find(':') {
            let slash = text.find('/').unwrap_or(usize::MAX);
            let authority = &text[..colon];
            if colon < slash && authority.len() > 1 {
                return format!("{}:{}", lowercase_host(authority), &text[colon + 1..]);
            }
        }
        text.to_string()
    }
}

/// `[user@]host[:port]`에서 host 부분만 소문자로 바꿉니다(user는 보존).
fn lowercase_host(authority: &str) -> String {
    match authority.rsplit_once('@') {
        Some((user, host)) => format!("{user}@{}", host.to_ascii_lowercase()),
        None => authority.to_ascii_lowercase(),
    }
}

/// 충돌 종류.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum ConflictKind {
    /// 같은 logical name이 두 번 이상 선언됨.
    DuplicateLogicalName,
    /// 서로 다른 repository를 같은 LibraryId로 선언함.
    DifferentLibrarySameRepository,
    /// 같은 LibraryId를 서로 다른 선택자로 선언함(다중 버전).
    SameLibraryDifferentSelector,
    /// 같은 LibraryId·같은 선택자를 서로 다른 이름으로 선언함.
    RedundantLibraryDeclaration,
}

impl ConflictKind {
    /// 심각도.
    pub fn severity(self) -> ConflictSeverity {
        match self {
            ConflictKind::DuplicateLogicalName | ConflictKind::DifferentLibrarySameRepository => {
                ConflictSeverity::Error
            }
            ConflictKind::SameLibraryDifferentSelector
            | ConflictKind::RedundantLibraryDeclaration => ConflictSeverity::Warning,
        }
    }

    /// 안정 코드(진단·telemetry 카운트용).
    pub fn code(self) -> &'static str {
        match self {
            ConflictKind::DuplicateLogicalName => "dependency-duplicate-name",
            ConflictKind::DifferentLibrarySameRepository => {
                "dependency-different-library-same-repository"
            }
            ConflictKind::SameLibraryDifferentSelector => {
                "dependency-same-library-different-selector"
            }
            ConflictKind::RedundantLibraryDeclaration => "dependency-redundant-library",
        }
    }
}

/// 심각도.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum ConflictSeverity {
    /// 해석을 진행할 수 없음.
    Error,
    /// 해석은 진행하되 사용자에게 알림.
    Warning,
}

/// 선언 충돌 한 건.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DeclarationConflict {
    /// 종류.
    pub kind: ConflictKind,
    /// 관련 logical name(정렬, 중복 제거).
    pub names: Vec<LogicalName>,
    /// 관련 LibraryId(정렬, 중복 제거).
    pub library_ids: Vec<LibraryId>,
}

impl fmt::Display for DeclarationConflict {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let names: Vec<&str> = self.names.iter().map(LogicalName::as_str).collect();
        let names = names.join(", ");
        match self.kind {
            ConflictKind::DuplicateLogicalName => {
                write!(f, "같은 logical name이 중복 선언되었습니다: {names}")
            }
            ConflictKind::DifferentLibrarySameRepository => write!(
                f,
                "서로 다른 library id가 같은 repository를 가리킵니다: {names}"
            ),
            ConflictKind::SameLibraryDifferentSelector => write!(
                f,
                "같은 library를 서로 다른 버전으로 선언했습니다(다중 버전): {names}"
            ),
            ConflictKind::RedundantLibraryDeclaration => write!(
                f,
                "같은 library·같은 버전이 여러 이름으로 선언되었습니다: {names}"
            ),
        }
    }
}

/// validation 결과.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct DeclarationReport {
    /// 충돌 목록(종류 → 첫 이름 순으로 정렬).
    pub conflicts: Vec<DeclarationConflict>,
}

impl DeclarationReport {
    /// 오류 심각도 충돌이 있는지.
    pub fn has_errors(&self) -> bool {
        self.errors().next().is_some()
    }

    /// 오류 심각도 충돌.
    pub fn errors(&self) -> impl Iterator<Item = &DeclarationConflict> {
        self.conflicts
            .iter()
            .filter(|c| c.kind.severity() == ConflictSeverity::Error)
    }

    /// 경고 심각도 충돌.
    pub fn warnings(&self) -> impl Iterator<Item = &DeclarationConflict> {
        self.conflicts
            .iter()
            .filter(|c| c.kind.severity() == ConflictSeverity::Warning)
    }
}

fn conflict(
    kind: ConflictKind,
    names: BTreeSet<&LogicalName>,
    libraries: BTreeSet<LibraryId>,
) -> DeclarationConflict {
    DeclarationConflict {
        kind,
        names: names.into_iter().cloned().collect(),
        library_ids: libraries.into_iter().collect(),
    }
}

/// 선언 목록의 충돌을 판정합니다. 결과는 선언 순서와 무관하게 결정적입니다.
pub fn validate_declarations(declarations: &[DependencyDeclaration]) -> DeclarationReport {
    let mut conflicts = Vec::new();

    // 1. 같은 logical name.
    let mut by_name: BTreeMap<&LogicalName, BTreeSet<LibraryId>> = BTreeMap::new();
    let mut name_counts: BTreeMap<&LogicalName, usize> = BTreeMap::new();
    for d in declarations {
        by_name.entry(&d.name).or_default().insert(d.library_id);
        *name_counts.entry(&d.name).or_default() += 1;
    }
    for (name, count) in &name_counts {
        if *count > 1 {
            conflicts.push(conflict(
                ConflictKind::DuplicateLogicalName,
                BTreeSet::from([*name]),
                by_name[name].clone(),
            ));
        }
    }

    // 2. 같은 LibraryId: 선택자별로 묶습니다.
    let mut by_library: BTreeMap<LibraryId, BTreeMap<_, BTreeSet<&LogicalName>>> = BTreeMap::new();
    for d in declarations {
        by_library
            .entry(d.library_id)
            .or_default()
            .entry(&d.version)
            .or_default()
            .insert(&d.name);
    }
    for (library, selectors) in &by_library {
        if selectors.len() > 1 {
            let names: BTreeSet<&LogicalName> = selectors.values().flatten().copied().collect();
            conflicts.push(conflict(
                ConflictKind::SameLibraryDifferentSelector,
                names,
                BTreeSet::from([*library]),
            ));
        }
        for names in selectors.values() {
            if names.len() > 1 {
                conflicts.push(conflict(
                    ConflictKind::RedundantLibraryDeclaration,
                    names.clone(),
                    BTreeSet::from([*library]),
                ));
            }
        }
    }

    // 3. 같은 repository(정규화)를 서로 다른 LibraryId가 가리킴.
    let mut by_repository: BTreeMap<String, (BTreeSet<LibraryId>, BTreeSet<&LogicalName>)> =
        BTreeMap::new();
    for d in declarations {
        let slot = by_repository
            .entry(d.repository.comparison_key())
            .or_default();
        slot.0.insert(d.library_id);
        slot.1.insert(&d.name);
    }
    for (libraries, names) in by_repository.into_values() {
        if libraries.len() > 1 {
            conflicts.push(conflict(
                ConflictKind::DifferentLibrarySameRepository,
                names,
                libraries,
            ));
        }
    }

    conflicts.sort_by(|a, b| (a.kind, &a.names).cmp(&(b.kind, &b.names)));
    DeclarationReport { conflicts }
}
