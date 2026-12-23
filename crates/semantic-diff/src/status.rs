//! Semantic Status 분류 (XIV.4.1~).
//!
//! Git 변경은 편집 이벤트가 아니라 세 snapshot의 의미 차이입니다(아키텍처 §26.1).
//!
//! | 영역 | 비교 | 뜻 |
//! |---|---|---|
//! | [`StatusArea::Staged`] | HEAD → Index | 다음 commit에 들어갈 변경 |
//! | [`StatusArea::Unstaged`] | Index → WorkingTree | 디스크에 저장했지만 아직 stage하지 않은 변경 |
//!
//! - 기준은 HEAD와 Index이고, 둘 다 Git이 가진 상태입니다. Git index가 staged 상태의 유일한
//!   원본이므로(§26.3) staged 목록은 Index snapshot에서만 계산합니다. UI cache를 원본으로 쓰지
//!   않습니다.
//! - WorkingTree snapshot은 디스크에 **저장된** 파일 기준입니다(XIV.2.7). 편집기의 저장 대기 상태는
//!   입력이 아닙니다.
//! - HEAD가 없으면(unborn branch) 호출자가 빈 snapshot을 넘깁니다. 그러면 Index의 모든 객체가
//!   staged 추가입니다.
//! - 두 영역은 각각 [`diff`]의 결과라 같은 결정론(XIV.3.8)과 적용 가능성(XIV.3.9)을 가집니다:
//!   `apply(staged, HEAD) == Index`, `apply(unstaged, Index) == WorkingTree`.
//!
//! **세 값 보존(XIV.4.2)**: 같은 `StableId + PropertyPath`를 staged와 unstaged에서 연속으로 바꾸면
//! (예: HEAD=1, Index=2, WorkingTree=3) 두 영역의 변경만으로는 한 영역에 한 쌍씩만 보입니다. 그래서
//! 어느 영역에서든 바뀐 모든 속성 경로에 대해 HEAD·Index·WorkingTree 세 값을 [`PropertyLayers`]로
//! 함께 보존합니다. 값은 snapshot에서 직접 읽으므로 객체 추가·삭제와 겹쳐도(객체 없음 =
//! [`LayerValue::NoObject`]) 정확합니다.
//!
//! **untracked Stellar 파일(XIV.4.3)**: Git이 추적하지 않는 새 chunk·asset 파일은 WorkingTree
//! snapshot에는 들어가고(XIV.2.7) Index snapshot에는 없습니다. 그 안의 객체는 unstaged
//! AddObject/AddToken이며 [`SemanticStatus::working_tree_additions`]로 모아 봅니다. 파일 단위
//! 표시(`Untracked` file change)는 git-porcelain `file_status`가 담당합니다.
//!
//! **손상된 snapshot(XIV.4.5)**: 어느 snapshot이든 읽지 못하면(예: 손상된 WorkingTree chunk) 일부
//! 영역만 계산해 내놓지 않고 [`SemanticStatus::try_classify`]가 실패한 쪽과 원인을 모두
//! [`StatusFailure`]로 돌려줍니다. raw Git status는 이와 별개로 계속 제공되며(git-porcelain
//! `project_status`), 이 모듈은 snapshot을 고치지 않습니다.

use std::collections::BTreeMap;

use stellar_core_types::property::PropertyPath;

use crate::change::{SemanticChange, SemanticChangeKind};
use crate::diff::{diff, SemanticDiff};
use crate::snapshot::SemanticSnapshot;
use crate::value::SemanticValue;

/// status 영역.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum StatusArea {
    /// HEAD → Index.
    Staged,
    /// Index → WorkingTree.
    Unstaged,
}

impl StatusArea {
    /// 안정 numeric code.
    pub fn code(self) -> u8 {
        match self {
            StatusArea::Staged => 1,
            StatusArea::Unstaged => 2,
        }
    }

    /// code에서 복원합니다.
    pub fn from_code(code: u8) -> Option<StatusArea> {
        match code {
            1 => Some(StatusArea::Staged),
            2 => Some(StatusArea::Unstaged),
            _ => None,
        }
    }
}

/// status 계산에 쓰는 세 snapshot 중 하나.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum SnapshotSide {
    /// HEAD commit.
    Head,
    /// Git index(stage 0).
    Index,
    /// 디스크에 저장된 작업 트리.
    WorkingTree,
}

/// 한 snapshot에서 본 속성 상태(XIV.4.2).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum LayerValue {
    /// 속성을 가진 객체가 그 snapshot에 없음.
    NoObject,
    /// 객체는 있으나 속성이 없음.
    Unset,
    /// 속성 값.
    Value(SemanticValue),
}

impl LayerValue {
    /// snapshot에서 경로의 상태를 읽습니다.
    pub fn read(snapshot: &SemanticSnapshot, path: &PropertyPath) -> LayerValue {
        match snapshot.get(path.root()) {
            None => LayerValue::NoObject,
            Some(object) => match object.property(path) {
                None => LayerValue::Unset,
                Some(value) => LayerValue::Value(value.clone()),
            },
        }
    }

    /// 값(없으면 `None`).
    pub fn value(&self) -> Option<&SemanticValue> {
        match self {
            LayerValue::Value(value) => Some(value),
            _ => None,
        }
    }

    /// canonical 비교(float bit 단위, XIV.3.4).
    pub fn canonical_eq(&self, other: &LayerValue) -> bool {
        match (self, other) {
            (LayerValue::Value(a), LayerValue::Value(b)) => a.canonical_eq(b),
            (LayerValue::NoObject, LayerValue::NoObject)
            | (LayerValue::Unset, LayerValue::Unset) => true,
            _ => false,
        }
    }
}

/// 속성 하나의 HEAD·Index·WorkingTree 세 값(XIV.4.2).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PropertyLayers {
    /// 속성 경로.
    pub path: PropertyPath,
    /// HEAD 값(base).
    pub head: LayerValue,
    /// Index 값(staged).
    pub index: LayerValue,
    /// WorkingTree 값.
    pub working: LayerValue,
}

impl PropertyLayers {
    /// 세 snapshot에서 경로의 값을 읽습니다.
    pub fn read(
        path: &PropertyPath,
        head: &SemanticSnapshot,
        index: &SemanticSnapshot,
        working: &SemanticSnapshot,
    ) -> PropertyLayers {
        PropertyLayers {
            path: path.clone(),
            head: LayerValue::read(head, path),
            index: LayerValue::read(index, path),
            working: LayerValue::read(working, path),
        }
    }

    /// 한 쪽 값.
    pub fn side(&self, side: SnapshotSide) -> &LayerValue {
        match side {
            SnapshotSide::Head => &self.head,
            SnapshotSide::Index => &self.index,
            SnapshotSide::WorkingTree => &self.working,
        }
    }

    /// HEAD와 Index가 다른지(staged 변경).
    pub fn is_staged(&self) -> bool {
        !self.head.canonical_eq(&self.index)
    }

    /// Index와 WorkingTree가 다른지(unstaged 변경).
    pub fn is_unstaged(&self) -> bool {
        !self.index.canonical_eq(&self.working)
    }

    /// staged와 unstaged에서 연속 수정됐는지.
    pub fn is_layered(&self) -> bool {
        self.is_staged() && self.is_unstaged()
    }
}

/// semantic status 계산 실패(XIV.4.5): 읽지 못한 snapshot 쪽과 원인.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StatusFailure<E> {
    /// 실패한 쪽과 원인(Head → Index → WorkingTree 순, 하나 이상).
    pub failures: Vec<(SnapshotSide, E)>,
}

impl<E> StatusFailure<E> {
    /// 그 쪽이 실패했는지.
    pub fn failed(&self, side: SnapshotSide) -> bool {
        self.failures.iter().any(|(s, _)| *s == side)
    }
}

/// 세 snapshot의 semantic status.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct SemanticStatus {
    staged: SemanticDiff,
    unstaged: SemanticDiff,
    properties: BTreeMap<PropertyPath, PropertyLayers>,
}

impl SemanticStatus {
    /// 세 snapshot 읽기 결과로 status를 분류합니다(XIV.4.5).
    ///
    /// 하나라도 실패하면 일부 영역만 계산하지 않고 실패한 모든 쪽을 돌려줍니다. 손상을 고치거나
    /// 빈 snapshot으로 대체하지 않습니다.
    pub fn try_classify<E>(
        head: Result<&SemanticSnapshot, E>,
        index: Result<&SemanticSnapshot, E>,
        working: Result<&SemanticSnapshot, E>,
    ) -> Result<SemanticStatus, StatusFailure<E>> {
        match (head, index, working) {
            (Ok(head), Ok(index), Ok(working)) => {
                Ok(SemanticStatus::classify(head, index, working))
            }
            (head, index, working) => {
                let failures = [
                    (SnapshotSide::Head, head.err()),
                    (SnapshotSide::Index, index.err()),
                    (SnapshotSide::WorkingTree, working.err()),
                ]
                .into_iter()
                .filter_map(|(side, error)| error.map(|e| (side, e)))
                .collect();
                Err(StatusFailure { failures })
            }
        }
    }

    /// HEAD → Index를 staged, Index → WorkingTree를 unstaged로 분류합니다. 어느 영역에서든 바뀐
    /// 속성 경로는 세 값을 함께 보존합니다(XIV.4.2).
    pub fn classify(
        head: &SemanticSnapshot,
        index: &SemanticSnapshot,
        working: &SemanticSnapshot,
    ) -> SemanticStatus {
        let staged = diff(head, index);
        let unstaged = diff(index, working);
        let mut properties = BTreeMap::new();
        for change in staged.iter().chain(unstaged.iter()) {
            if let Some(path) = change.property_path() {
                if !properties.contains_key(path) {
                    let layers = PropertyLayers::read(path, head, index, working);
                    properties.insert(path.clone(), layers);
                }
            }
        }
        SemanticStatus {
            staged,
            unstaged,
            properties,
        }
    }

    /// staged 변경(HEAD → Index, canonical 순서).
    pub fn staged(&self) -> &SemanticDiff {
        &self.staged
    }

    /// unstaged 변경(Index → WorkingTree, canonical 순서).
    pub fn unstaged(&self) -> &SemanticDiff {
        &self.unstaged
    }

    /// 영역의 변경.
    pub fn area(&self, area: StatusArea) -> &SemanticDiff {
        match area {
            StatusArea::Staged => &self.staged,
            StatusArea::Unstaged => &self.unstaged,
        }
    }

    /// 두 영역 모두 변경이 없는지.
    pub fn is_clean(&self) -> bool {
        self.staged.is_empty() && self.unstaged.is_empty()
    }

    /// 어느 영역에서든 속성 변경이 있는 경로의 세 값(경로 오름차순).
    pub fn properties(&self) -> impl Iterator<Item = &PropertyLayers> + '_ {
        self.properties.values()
    }

    /// 경로의 세 값. 어느 영역에서도 그 경로의 속성 변경이 없으면 `None`.
    pub fn property(&self, path: &PropertyPath) -> Option<&PropertyLayers> {
        self.properties.get(path)
    }

    /// staged와 unstaged에서 연속 수정된 속성(경로 오름차순).
    pub fn layered_properties(&self) -> impl Iterator<Item = &PropertyLayers> + '_ {
        self.properties.values().filter(|p| p.is_layered())
    }

    /// WorkingTree에만 있고 Index에는 없는 객체의 추가(unstaged AddObject·AddToken, canonical 순서).
    ///
    /// untracked Stellar 파일의 객체가 여기에 나옵니다(XIV.4.3). 같은 StableId를 다른 종류로 바꾼
    /// 교체(삭제 + 추가)의 추가 쪽은 Index에도 객체가 있으므로 포함하지 않습니다.
    pub fn working_tree_additions(&self) -> impl Iterator<Item = &SemanticChange> + '_ {
        let removed: std::collections::BTreeSet<_> = self
            .unstaged
            .iter()
            .filter(|c| {
                matches!(
                    c.kind(),
                    SemanticChangeKind::RemoveObject | SemanticChangeKind::RemoveToken
                )
            })
            .map(SemanticChange::object_id)
            .collect();
        self.unstaged.iter().filter(move |c| {
            matches!(
                c.kind(),
                SemanticChangeKind::AddObject | SemanticChangeKind::AddToken
            ) && !removed.contains(&c.object_id())
        })
    }
}
