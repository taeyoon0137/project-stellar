//! 접근성 진단 (IX.8.5).
//!
//! [`diagnose`]는 접근성 트리의 의미 문제를 찾습니다(기술 아키텍처 §18 진단 예). 트리 구조 자체의 유효성
//! (cycle·orphan 등)은 [`AccessibilityTree::validate`]가 맡고, 이 모듈은 root에서 도달하는 node만 봅니다.
//!
//! | 진단 | code | 심각도 | 규칙 |
//! |---|---|---|---|
//! | label 누락 | `missing-label` | 오류 | `Button`·`Radio`·`TextField`·`Image`·`Dialog`에 사용할 수 있는 label이 없음. `Button`·`Radio`는 자손 `StaticText`·`Image`의 label로 이름을 계산할 수 있으면 통과 |
//! | 잘못된 중첩 | `invalid-nesting` | 오류 | 상호작용 역할(`Button`·`TextField`·`Radio`) 안의 상호작용 역할, `List` 밖 `ListItem`, `RadioGroup` 밖 `Radio`(`Generic` 조상은 건너뜀) |
//! | focus 가능하지만 동작 없음 | `focusable-without-action` | 경고 | 상수 `Focusable = true`인데 `Activate`·`SetValue`·`Select`·`Dismiss`가 없음. 탐색 container(`List`·`RadioGroup`·`Dialog`)는 제외 |
//! | 동작이 있지만 focus 불가 | `action-without-focus` | 오류 | `Activate`·`SetValue`가 있는데 `Focusable`이 없거나 상수 `false`(키보드 접근 불가) |
//! | 읽기 순서 중복 | `duplicate-reading-order` | 오류 | 같은 부모(또는 root 목록)의 형제가 같은 명시 읽기 순서를 가짐 |
//!
//! "사용할 수 있는 label"은 비어 있지 않은 상수 문자열이거나, 정적으로 값을 알 수 없는 binding(속성·상태 등)
//! 입니다. 빈·공백 문자열과 문자열이 아닌 상수는 label로 보지 않습니다.
//!
//! 순회는 반복 preorder이며 결과 순서는 root 목록 중복 검사 → node preorder 순(node 자신의 진단 → 그 자식의 읽기
//! 순서 중복 검사)입니다. 같은 tree는 항상 같은 목록을 냅니다.
//!
//! 조상 문맥(가장 가까운 상호작용 조상·비-`Generic` 조상)은 preorder stack으로 물려주고, 내용 이름은 강결합 요소마다
//! 한 번 계산합니다. 따라서 깊은 tree에서도 시간이 node·간선 수에 비례합니다(node마다 조상·자손을 다시 훑지 않음).

use std::collections::{BTreeMap, BTreeSet};
use std::fmt;

use stellar_core_types::ids::StableId;
use stellar_core_types::typed_value::TypedValue;

use crate::node::{
    AccessibilityBinding, AccessibilityNode, AccessibilityRole, ActionKind, StateKind,
};
use crate::tree::{AccessibilityTree, Components};

/// 심각도.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Severity {
    /// 오류.
    Error,
    /// 경고.
    Warning,
}

/// 잘못된 중첩 규칙.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum NestingRule {
    /// 상호작용 역할 안의 상호작용 역할.
    InteractiveInsideInteractive,
    /// `List` 밖의 `ListItem`.
    ListItemOutsideList,
    /// `RadioGroup` 밖의 `Radio`.
    RadioOutsideRadioGroup,
}

/// 진단 문제.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum AccessibilityProblem {
    /// 접근 가능한 이름이 없습니다.
    MissingLabel {
        /// 역할.
        role: AccessibilityRole,
    },
    /// 의미 중첩이 잘못됐습니다.
    InvalidNesting {
        /// 위반 규칙.
        rule: NestingRule,
        /// 문제의 조상(상호작용 조상 또는 가장 가까운 비-`Generic` 조상, 없으면 `None`).
        ancestor: Option<StableId>,
    },
    /// focus 가능하지만 실행할 동작이 없습니다.
    FocusableWithoutAction,
    /// 동작이 있지만 keyboard focus를 받을 수 없습니다.
    ActionWithoutFocus {
        /// 동작.
        action: ActionKind,
    },
    /// 형제가 같은 명시 읽기 순서를 가집니다.
    DuplicateReadingOrder {
        /// 부모(root 목록이면 `None`).
        parent: Option<StableId>,
        /// 중복 순서 값.
        order: u32,
        /// 그 순서를 가진 형제(형제 순서대로).
        nodes: Vec<StableId>,
    },
}

/// 진단 하나.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AccessibilityIssue {
    /// 대상 node(읽기 순서 중복은 그 순서를 가진 첫 형제).
    pub node: StableId,
    /// 문제.
    pub problem: AccessibilityProblem,
}

impl AccessibilityIssue {
    /// 안정 code.
    pub fn code(&self) -> &'static str {
        match self.problem {
            AccessibilityProblem::MissingLabel { .. } => "missing-label",
            AccessibilityProblem::InvalidNesting { .. } => "invalid-nesting",
            AccessibilityProblem::FocusableWithoutAction => "focusable-without-action",
            AccessibilityProblem::ActionWithoutFocus { .. } => "action-without-focus",
            AccessibilityProblem::DuplicateReadingOrder { .. } => "duplicate-reading-order",
        }
    }

    /// 심각도.
    pub fn severity(&self) -> Severity {
        match self.problem {
            AccessibilityProblem::FocusableWithoutAction => Severity::Warning,
            _ => Severity::Error,
        }
    }
}

impl fmt::Display for AccessibilityIssue {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let node = self.node;
        match &self.problem {
            AccessibilityProblem::MissingLabel { role } => {
                write!(f, "{role} {node}에 접근 가능한 이름이 없습니다")
            }
            AccessibilityProblem::InvalidNesting { rule, .. } => match rule {
                NestingRule::InteractiveInsideInteractive => {
                    write!(f, "상호작용 node {node}가 다른 상호작용 node 안에 있습니다")
                }
                NestingRule::ListItemOutsideList => {
                    write!(f, "목록 항목 {node}가 목록 밖에 있습니다")
                }
                NestingRule::RadioOutsideRadioGroup => {
                    write!(f, "radio {node}가 radio group 밖에 있습니다")
                }
            },
            AccessibilityProblem::FocusableWithoutAction => {
                write!(f, "node {node}는 focus를 받지만 실행할 동작이 없습니다")
            }
            AccessibilityProblem::ActionWithoutFocus { action } => {
                write!(
                    f,
                    "node {node}의 {action} 동작은 keyboard로 접근할 수 없습니다"
                )
            }
            AccessibilityProblem::DuplicateReadingOrder { order, nodes, .. } => {
                write!(
                    f,
                    "형제 {}개가 같은 읽기 순서 {order}를 가집니다",
                    nodes.len()
                )
            }
        }
    }
}

const fn is_interactive(role: AccessibilityRole) -> bool {
    matches!(
        role,
        AccessibilityRole::Button | AccessibilityRole::TextField | AccessibilityRole::Radio
    )
}

const fn requires_label(role: AccessibilityRole) -> bool {
    matches!(
        role,
        AccessibilityRole::Button
            | AccessibilityRole::Radio
            | AccessibilityRole::TextField
            | AccessibilityRole::Image
            | AccessibilityRole::Dialog
    )
}

const fn name_from_content(role: AccessibilityRole) -> bool {
    matches!(role, AccessibilityRole::Button | AccessibilityRole::Radio)
}

const fn is_navigation_container(role: AccessibilityRole) -> bool {
    matches!(
        role,
        AccessibilityRole::List | AccessibilityRole::RadioGroup | AccessibilityRole::Dialog
    )
}

const USER_ACTIONS: [ActionKind; 4] = [
    ActionKind::Activate,
    ActionKind::SetValue,
    ActionKind::Select,
    ActionKind::Dismiss,
];

/// 사용할 수 있는 label인지(비어 있지 않은 상수 문자열 또는 정적으로 알 수 없는 binding).
fn usable_label(label: Option<&AccessibilityBinding>) -> bool {
    match label {
        None => false,
        Some(AccessibilityBinding::Constant(TypedValue::String(text))) => !text.trim().is_empty(),
        Some(AccessibilityBinding::Constant(_)) => false,
        Some(_) => true,
    }
}

/// 자손(간선 하나 이상으로 도달하는 node) `StaticText`·`Image`의 label로 이름을 계산할 수 있는 node 집합.
///
/// 강결합 요소를 역위상 순서로 한 번씩 계산하므로 node·간선 수에 비례하고, cycle이 있어도 자손 전체를 봅니다.
fn content_named(tree: &AccessibilityTree) -> BTreeSet<StableId> {
    let Components {
        ids,
        adjacency,
        component,
        members,
    } = tree.components();
    let named_leaf: Vec<bool> = ids
        .iter()
        .map(|id| {
            tree.node(*id).is_some_and(|node| {
                matches!(
                    node.role,
                    AccessibilityRole::StaticText | AccessibilityRole::Image
                ) && usable_label(node.label.as_ref())
            })
        })
        .collect();
    // 요소에서 도달하는 다른 요소는 역위상 순서상 먼저 계산되어 있습니다.
    let mut named = vec![false; members.len()];
    for (number, group) in members.iter().enumerate() {
        let value = group.iter().any(|member| {
            adjacency[*member].iter().any(|child| {
                named_leaf[*child] || (component[*child] != number && named[component[*child]])
            })
        });
        named[number] = value;
    }
    ids.iter()
        .enumerate()
        .filter(|(index, _)| named[component[*index]])
        .map(|(_, id)| *id)
        .collect()
}

/// preorder 경로에서 물려받는 조상 문맥.
#[derive(Debug, Clone, Copy, Default)]
struct Ancestry {
    /// 가장 가까운 상호작용 조상.
    interactive: Option<StableId>,
    /// 가장 가까운 비-`Generic` 조상과 그 역할.
    semantic: Option<(StableId, AccessibilityRole)>,
}

impl Ancestry {
    /// `node`의 자식이 물려받는 문맥.
    fn below(self, node: &AccessibilityNode) -> Ancestry {
        Ancestry {
            interactive: if is_interactive(node.role) {
                Some(node.source)
            } else {
                self.interactive
            },
            semantic: if node.role == AccessibilityRole::Generic {
                self.semantic
            } else {
                Some((node.source, node.role))
            },
        }
    }
}

fn duplicate_orders(
    tree: &AccessibilityTree,
    parent: Option<StableId>,
    siblings: &[StableId],
    issues: &mut Vec<AccessibilityIssue>,
) {
    let mut by_order: BTreeMap<u32, Vec<StableId>> = BTreeMap::new();
    let mut first_seen: Vec<u32> = Vec::new();
    for sibling in siblings {
        let Some(order) = tree.node(*sibling).and_then(|node| node.reading_order) else {
            continue;
        };
        let nodes = by_order.entry(order).or_default();
        if nodes.is_empty() {
            first_seen.push(order);
        }
        nodes.push(*sibling);
    }
    for order in first_seen {
        let nodes = by_order.remove(&order).unwrap_or_default();
        if nodes.len() > 1 {
            issues.push(AccessibilityIssue {
                node: nodes[0],
                problem: AccessibilityProblem::DuplicateReadingOrder {
                    parent,
                    order,
                    nodes,
                },
            });
        }
    }
}

fn node_issues(
    node: &AccessibilityNode,
    ancestry: Ancestry,
    content_named: &BTreeSet<StableId>,
    issues: &mut Vec<AccessibilityIssue>,
) {
    let mut push = |problem| {
        issues.push(AccessibilityIssue {
            node: node.source,
            problem,
        })
    };
    // label 누락.
    if requires_label(node.role)
        && !usable_label(node.label.as_ref())
        && !(name_from_content(node.role) && content_named.contains(&node.source))
    {
        push(AccessibilityProblem::MissingLabel { role: node.role });
    }
    // 잘못된 중첩.
    if is_interactive(node.role) {
        if let Some(ancestor) = ancestry.interactive {
            push(AccessibilityProblem::InvalidNesting {
                rule: NestingRule::InteractiveInsideInteractive,
                ancestor: Some(ancestor),
            });
        }
    }
    let semantic_parent = ancestry.semantic.map(|(id, _)| id);
    let parent_role = ancestry.semantic.map(|(_, role)| role);
    if node.role == AccessibilityRole::ListItem && parent_role != Some(AccessibilityRole::List) {
        push(AccessibilityProblem::InvalidNesting {
            rule: NestingRule::ListItemOutsideList,
            ancestor: semantic_parent,
        });
    }
    if node.role == AccessibilityRole::Radio && parent_role != Some(AccessibilityRole::RadioGroup) {
        push(AccessibilityProblem::InvalidNesting {
            rule: NestingRule::RadioOutsideRadioGroup,
            ancestor: semantic_parent,
        });
    }
    // focus와 동작.
    let has_user_action = USER_ACTIONS
        .iter()
        .any(|action| node.actions.contains_key(action));
    if node.is_state_constant_true(StateKind::Focusable)
        && !has_user_action
        && !is_navigation_container(node.role)
    {
        push(AccessibilityProblem::FocusableWithoutAction);
    }
    let may_focus = match node.states.get(&StateKind::Focusable) {
        None => false,
        Some(AccessibilityBinding::Constant(TypedValue::Boolean(value))) => *value,
        Some(_) => true,
    };
    if !may_focus {
        if let Some(action) = [ActionKind::Activate, ActionKind::SetValue]
            .into_iter()
            .find(|action| node.actions.contains_key(action))
        {
            push(AccessibilityProblem::ActionWithoutFocus { action });
        }
    }
}

/// 접근성 트리를 진단합니다. root에서 도달하는 node만 봅니다(cycle에도 종료).
pub fn diagnose(tree: &AccessibilityTree) -> Vec<AccessibilityIssue> {
    let mut issues = Vec::new();
    let content_named = content_named(tree);
    duplicate_orders(tree, None, tree.roots(), &mut issues);
    let mut visited = BTreeSet::new();
    let mut stack: Vec<(StableId, Ancestry)> = tree
        .roots()
        .iter()
        .rev()
        .map(|root| (*root, Ancestry::default()))
        .collect();
    while let Some((source, ancestry)) = stack.pop() {
        if !visited.insert(source) {
            continue;
        }
        let Some(node) = tree.node(source) else {
            continue;
        };
        node_issues(node, ancestry, &content_named, &mut issues);
        let children = tree.children(source);
        duplicate_orders(tree, Some(source), children, &mut issues);
        let below = ancestry.below(node);
        stack.extend(children.iter().rev().map(|child| (*child, below)));
    }
    issues
}
