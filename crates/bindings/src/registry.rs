//! 프로젝트·라이브러리·문서 scope 토큰 registry (VIII.5.2).
//!
//! 토큰은 세 종류의 scope 중 하나에 속하는 [`TokenSet`]에 정의됩니다.
//!
//! | scope | 볼 수 있는 scope(우선순위 순) |
//! |---|---|
//! | [`TokenScope::Document`] | 같은 문서 → 프로젝트 → 모든 라이브러리 |
//! | [`TokenScope::Project`] | 프로젝트 → 모든 라이브러리 |
//! | [`TokenScope::Library`] | 같은 라이브러리만(외부 라이브러리는 사용 프로젝트를 모릅니다) |
//!
//! **resolution 규칙**
//!
//! 1. **ID 우선**: 표현식의 토큰 참조는 [`TokenRef`]이며 [`TokenRegistry::resolve`]로 scope·이름과 무관하게
//!    정확히 한 정의로 해석됩니다. 하나의 `TokenRef`는 registry 전체에서 한 scope에만 존재합니다.
//! 2. **같은 이름 허용 여부**: 한 scope(TokenSet) 안에서는 이름이 유일해야 합니다(VIII.5.1). 서로 다른 scope는
//!    같은 이름을 가질 수 있습니다.
//! 3. **이름 resolution(shadowing)**: 이름은 GUI 검색·작성 보조에만 씁니다. [`TokenRegistry::resolve_name`]은 위
//!    표의 우선순위대로 scope 계층을 보고 이름이 있는 첫 계층의 토큰을 고릅니다. 문서가 프로젝트를, 프로젝트가
//!    라이브러리를 가립니다. 라이브러리들은 같은 계층이라 두 라이브러리에 같은 이름이 있으면
//!    [`NameResolution::Ambiguous`]입니다. 이름 resolution 결과를 저장할 때는 ID로 기록합니다.
//! 4. **참조 가시성**: 토큰 default expression이 참조하는 토큰은 그 토큰 scope에서 볼 수 있는 scope에 있어야
//!    합니다([`TokenRegistry::reference_issues`]).

use std::collections::{BTreeMap, BTreeSet};
use std::fmt;

use stellar_core_types::ids::StableId;
use stellar_core_types::reference::TokenRef;
use stellar_expressions::ast::ExpressionAst;

use crate::token::{TokenDefinition, TokenName, TokenSet, TokenSetError, TokenType, TokenTypes};

/// 토큰이 속한 scope.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum TokenScope {
    /// 프로젝트 공통 토큰.
    Project,
    /// 외부 라이브러리 토큰. 값은 dependencies의 LibraryId와 같은 `StableId`입니다.
    Library(StableId),
    /// 문서 전용 토큰. 값은 문서 `StableId`입니다.
    Document(StableId),
}

impl TokenScope {
    /// 이름 resolution 계층(작을수록 우선, 라이브러리들은 같은 계층).
    const fn tier(&self) -> u8 {
        match self {
            TokenScope::Document(_) => 0,
            TokenScope::Project => 1,
            TokenScope::Library(_) => 2,
        }
    }
}

impl fmt::Display for TokenScope {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            TokenScope::Project => f.write_str("project"),
            TokenScope::Library(id) => write!(f, "library {id}"),
            TokenScope::Document(id) => write!(f, "document {id}"),
        }
    }
}

/// registry 편집 오류.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub enum RegistryError {
    /// 같은 scope가 이미 등록되어 있습니다.
    DuplicateScope(TokenScope),
    /// scope가 등록되어 있지 않습니다.
    UnknownScope(TokenScope),
    /// 같은 토큰 ID가 다른 scope에 이미 있습니다(ID는 registry 전체에서 유일).
    IdInOtherScope {
        /// 토큰.
        token: TokenRef,
        /// 이미 정의된 scope.
        existing: TokenScope,
    },
    /// scope 안 TokenSet 편집 오류.
    Set(TokenSetError),
}

impl fmt::Display for RegistryError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            RegistryError::DuplicateScope(scope) => write!(f, "scope가 이미 있습니다: {scope}"),
            RegistryError::UnknownScope(scope) => write!(f, "scope가 없습니다: {scope}"),
            RegistryError::IdInOtherScope { token, existing } => {
                write!(f, "토큰 {}가 이미 {existing}에 있습니다", token.id())
            }
            RegistryError::Set(error) => write!(f, "{error}"),
        }
    }
}

impl std::error::Error for RegistryError {}

impl From<TokenSetError> for RegistryError {
    fn from(error: TokenSetError) -> RegistryError {
        RegistryError::Set(error)
    }
}

/// ID로 해석한 토큰.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ResolvedToken<'a> {
    /// 정의된 scope.
    pub scope: TokenScope,
    /// 정의.
    pub definition: &'a TokenDefinition,
}

/// 이름 resolution 결과.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum NameResolution {
    /// 우선순위가 가장 높은 계층의 유일한 토큰.
    Found {
        /// 토큰.
        token: TokenRef,
        /// 정의된 scope.
        scope: TokenScope,
    },
    /// 같은 계층(라이브러리들)에 같은 이름이 둘 이상 있습니다(scope 순).
    Ambiguous(Vec<(TokenScope, TokenRef)>),
    /// 볼 수 있는 scope에 그 이름이 없습니다.
    NotFound,
}

/// 토큰 참조 검사 결과 하나.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum ReferenceIssue {
    /// 참조한 토큰이 registry에 없습니다.
    Dangling {
        /// 참조하는 토큰.
        token: TokenRef,
        /// 없는 대상.
        target: TokenRef,
    },
    /// 참조한 토큰이 참조하는 토큰의 scope에서 보이지 않습니다.
    NotVisible {
        /// 참조하는 토큰.
        token: TokenRef,
        /// 참조하는 토큰의 scope.
        from: TokenScope,
        /// 대상 토큰.
        target: TokenRef,
        /// 대상 토큰의 scope.
        target_scope: TokenScope,
    },
    /// 참조한 토큰이 orphan plan(VIII.5.5)으로 삭제되어 참조가 orphan 상태입니다. 의도한 상태이므로 저장을
    /// 막지 않습니다([`crate::token_graph::validate_for_save`]).
    Orphaned {
        /// 참조하는 토큰.
        token: TokenRef,
        /// 삭제된 대상.
        target: TokenRef,
    },
}

/// orphan plan으로 삭제된 토큰의 기록(VIII.5.5). 참조를 지우지 않고 원래 ID·scope·이름·마지막 유효 타입을
/// 보존합니다(아키텍처 §14.4). 참조하는 토큰은 [`TokenRegistry::referrers`]로 언제든 다시 구합니다. 같은 ID를 같은
/// scope·이름·타입으로 다시 만들면 기록이 사라지고 참조가 다시 연결됩니다.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TokenTombstone {
    /// 삭제된 토큰.
    pub token: TokenRef,
    /// 정의되어 있던 scope.
    pub scope: TokenScope,
    /// 마지막 이름.
    pub name: TokenName,
    /// 마지막 유효 타입. 참조하는 표현식은 계속 이 타입으로 type 검사됩니다.
    pub token_type: TokenType,
}

/// scope별 TokenSet registry (VIII.5.2).
///
/// 토큰마다 값 revision(VIII.5.4)을 둡니다. 정의 추가와 default expression 교체는 그 토큰의 revision을 새 값으로
/// 올리고, rename은 값에 영향이 없으므로 올리지 않습니다. revision은 registry 안에서 단조 증가하며 저장하지 않습니다.
/// 동등성(`PartialEq`)은 revision과 무관하게 scope별 TokenSet 내용과 orphan 기록(tombstone)만 비교합니다.
#[derive(Debug, Clone, Default)]
pub struct TokenRegistry {
    sets: BTreeMap<TokenScope, TokenSet>,
    owners: BTreeMap<TokenRef, TokenScope>,
    tombstones: BTreeMap<TokenRef, TokenTombstone>,
    revisions: BTreeMap<TokenRef, u64>,
    last_revision: u64,
}

impl PartialEq for TokenRegistry {
    fn eq(&self, other: &TokenRegistry) -> bool {
        self.sets == other.sets && self.tombstones == other.tombstones
    }
}

impl Eq for TokenRegistry {}

impl TokenRegistry {
    /// 빈 registry.
    pub fn new() -> TokenRegistry {
        TokenRegistry::default()
    }

    /// scope에 TokenSet을 등록합니다. 같은 scope가 있거나, set의 토큰 ID가 다른 scope에 있으면 거부합니다.
    pub fn add_scope(&mut self, scope: TokenScope, set: TokenSet) -> Result<(), RegistryError> {
        if self.sets.contains_key(&scope) {
            return Err(RegistryError::DuplicateScope(scope));
        }
        for definition in set.iter() {
            if let Some(existing) = self.owners.get(&definition.id()) {
                return Err(RegistryError::IdInOtherScope {
                    token: definition.id(),
                    existing: *existing,
                });
            }
        }
        for definition in set.iter() {
            self.owners.insert(definition.id(), scope);
            self.bump(definition.id());
        }
        self.sets.insert(scope, set);
        Ok(())
    }

    /// 토큰 값 revision을 새 값으로 올립니다.
    fn bump(&mut self, token: TokenRef) {
        self.last_revision += 1;
        self.revisions.insert(token, self.last_revision);
    }

    /// 토큰 값 revision(VIII.5.4). 정의 추가·default expression 교체 때 바뀌고 rename에는 그대로입니다.
    pub fn value_revision(&self, token: TokenRef) -> Option<u64> {
        self.revisions.get(&token).copied()
    }

    /// scope를 제거하고 TokenSet을 돌려줍니다.
    pub fn remove_scope(&mut self, scope: TokenScope) -> Option<TokenSet> {
        let set = self.sets.remove(&scope)?;
        for definition in set.iter() {
            self.owners.remove(&definition.id());
            self.revisions.remove(&definition.id());
        }
        Some(set)
    }

    /// 등록된 scope(정렬).
    pub fn scopes(&self) -> impl Iterator<Item = TokenScope> + '_ {
        self.sets.keys().copied()
    }

    /// scope의 TokenSet.
    pub fn set(&self, scope: TokenScope) -> Option<&TokenSet> {
        self.sets.get(&scope)
    }

    /// 토큰이 정의된 scope.
    pub fn scope_of(&self, token: TokenRef) -> Option<TokenScope> {
        self.owners.get(&token).copied()
    }

    /// ID로 토큰을 해석합니다(이름·shadowing과 무관).
    pub fn resolve(&self, token: TokenRef) -> Option<ResolvedToken<'_>> {
        let scope = self.scope_of(token)?;
        let definition = self.sets.get(&scope)?.get(token)?;
        Some(ResolvedToken { scope, definition })
    }

    /// 모든 토큰(scope 순, scope 안에서는 ID 순).
    pub fn tokens(&self) -> impl Iterator<Item = (TokenScope, &TokenDefinition)> {
        self.sets
            .iter()
            .flat_map(|(scope, set)| set.iter().map(move |definition| (*scope, definition)))
    }

    /// 토큰 수.
    pub fn len(&self) -> usize {
        self.owners.len()
    }

    /// 토큰이 없으면 `true`.
    pub fn is_empty(&self) -> bool {
        self.owners.is_empty()
    }

    /// `from` scope에서 볼 수 있는 등록된 scope(우선순위 순, 같은 계층은 scope 순).
    pub fn visible_from(&self, from: TokenScope) -> Vec<TokenScope> {
        let mut visible = Vec::new();
        match from {
            TokenScope::Library(_) => {
                if self.sets.contains_key(&from) {
                    visible.push(from);
                }
            }
            TokenScope::Document(_) | TokenScope::Project => {
                if matches!(from, TokenScope::Document(_)) && self.sets.contains_key(&from) {
                    visible.push(from);
                }
                if self.sets.contains_key(&TokenScope::Project) {
                    visible.push(TokenScope::Project);
                }
                visible.extend(
                    self.sets
                        .keys()
                        .filter(|scope| matches!(scope, TokenScope::Library(_)))
                        .copied(),
                );
            }
        }
        visible
    }

    /// `from` scope에서 `target` scope의 토큰이 보이는지 여부.
    pub fn is_visible(&self, from: TokenScope, target: TokenScope) -> bool {
        match (from, target) {
            (TokenScope::Library(a), TokenScope::Library(b)) => a == b,
            (TokenScope::Library(_), _) => false,
            (TokenScope::Project, TokenScope::Document(_)) => false,
            (TokenScope::Project, _) => true,
            (TokenScope::Document(a), TokenScope::Document(b)) => a == b,
            (TokenScope::Document(_), _) => true,
        }
    }

    /// 이름으로 토큰을 찾습니다(shadowing 규칙은 모듈 문서 3번).
    pub fn resolve_name(&self, from: TokenScope, name: &str) -> NameResolution {
        let Ok(name) = TokenName::new(name) else {
            return NameResolution::NotFound;
        };
        let mut tier: Option<u8> = None;
        let mut found: Vec<(TokenScope, TokenRef)> = Vec::new();
        for scope in self.visible_from(from) {
            if tier.is_some_and(|tier| tier != scope.tier()) {
                break;
            }
            let hit = self
                .sets
                .get(&scope)
                .and_then(|set| set.by_name(name.as_str()));
            if let Some(definition) = hit {
                tier = Some(scope.tier());
                found.push((scope, definition.id()));
            }
        }
        match found.as_slice() {
            [] => NameResolution::NotFound,
            [(scope, token)] => NameResolution::Found {
                token: *token,
                scope: *scope,
            },
            _ => NameResolution::Ambiguous(found),
        }
    }

    /// 모든 토큰의 토큰 참조를 검사합니다(없는 대상, 보이지 않는 scope). 결과는 정렬되어 있습니다.
    pub fn reference_issues(&self) -> BTreeSet<ReferenceIssue> {
        let mut issues = BTreeSet::new();
        for (from, definition) in self.tokens() {
            for target in definition.referenced_tokens() {
                match self.scope_of(target) {
                    None if self.tombstones.contains_key(&target) => {
                        issues.insert(ReferenceIssue::Orphaned {
                            token: definition.id(),
                            target,
                        });
                    }
                    None => {
                        issues.insert(ReferenceIssue::Dangling {
                            token: definition.id(),
                            target,
                        });
                    }
                    Some(target_scope) if !self.is_visible(from, target_scope) => {
                        issues.insert(ReferenceIssue::NotVisible {
                            token: definition.id(),
                            from,
                            target,
                            target_scope,
                        });
                    }
                    Some(_) => {}
                }
            }
        }
        issues
    }

    /// scope에 토큰을 추가합니다. ID는 registry 전체에서 유일해야 합니다.
    pub fn insert(
        &mut self,
        scope: TokenScope,
        definition: TokenDefinition,
    ) -> Result<(), RegistryError> {
        if let Some(existing) = self.owners.get(&definition.id()) {
            return Err(RegistryError::IdInOtherScope {
                token: definition.id(),
                existing: *existing,
            });
        }
        let set = self
            .sets
            .get_mut(&scope)
            .ok_or(RegistryError::UnknownScope(scope))?;
        let id = definition.id();
        set.insert(definition)?;
        self.owners.insert(id, scope);
        self.bump(id);
        Ok(())
    }

    /// 토큰을 제거하고 scope와 정의를 돌려줍니다.
    pub fn remove(&mut self, token: TokenRef) -> Option<(TokenScope, TokenDefinition)> {
        let scope = self.owners.remove(&token)?;
        self.revisions.remove(&token);
        let definition = self.sets.get_mut(&scope)?.remove(token)?;
        Some((scope, definition))
    }

    /// 토큰 이름을 바꾸고 이전 이름을 돌려줍니다(같은 scope 안 이름 유일성 검사).
    pub fn rename(&mut self, token: TokenRef, name: TokenName) -> Result<TokenName, RegistryError> {
        let set = self.set_of_mut(token)?;
        Ok(set.rename(token, name)?)
    }

    /// default expression을 바꾸고 이전 표현식을 돌려줍니다.
    pub fn replace_expression(
        &mut self,
        token: TokenRef,
        expression: ExpressionAst,
    ) -> Result<ExpressionAst, RegistryError> {
        let set = self.set_of_mut(token)?;
        let previous = set.replace_expression(token, expression)?;
        self.bump(token);
        Ok(previous)
    }

    /// `token`을 default expression에서 참조하는 모든 토큰(ID 순).
    pub fn referrers(&self, token: TokenRef) -> BTreeSet<TokenRef> {
        self.sets
            .values()
            .flat_map(|set| set.referrers(token))
            .collect()
    }

    /// orphan plan으로 삭제된 토큰의 기록.
    pub fn tombstone(&self, token: TokenRef) -> Option<&TokenTombstone> {
        self.tombstones.get(&token)
    }

    /// 모든 orphan 기록(ID 순).
    pub fn tombstones(&self) -> impl Iterator<Item = &TokenTombstone> {
        self.tombstones.values()
    }

    pub(crate) fn insert_tombstone(&mut self, tombstone: TokenTombstone) {
        self.tombstones.insert(tombstone.token, tombstone);
    }

    pub(crate) fn remove_tombstone(&mut self, token: TokenRef) -> Option<TokenTombstone> {
        self.tombstones.remove(&token)
    }

    fn set_of_mut(&mut self, token: TokenRef) -> Result<&mut TokenSet, RegistryError> {
        let scope = self
            .scope_of(token)
            .ok_or(RegistryError::Set(TokenSetError::UnknownToken(token)))?;
        self.sets
            .get_mut(&scope)
            .ok_or(RegistryError::UnknownScope(scope))
    }
}

impl TokenTypes for TokenRegistry {
    /// 정의된 토큰의 타입. orphan 기록만 남은 토큰은 마지막 유효 타입입니다.
    fn token_type_of(&self, id: TokenRef) -> Option<TokenType> {
        self.resolve(id)
            .map(|resolved| resolved.definition.token_type())
            .or_else(|| {
                self.tombstones
                    .get(&id)
                    .map(|tombstone| tombstone.token_type)
            })
    }
}
