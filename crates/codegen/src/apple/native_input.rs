//! 저장 View 투영 → CodegenIR 입력 (ADR-0107 결정 8).
//!
//! 문서 계층(ops)이 저장 View를 Web 투영과 같은 규칙으로 읽어 node마다 [`NativeNodeInput`]을 넘기면, 이 함수가
//! [`CodegenSources`]를 채워 [`build_ir`]를 부릅니다. layout 값은 문서 정규 formatter가 쓴 40개 longhand 선언 목록이고
//! [`stellar_layout::declared::style_from_declarations`]로만 엔진 입력이 됩니다(값 parser를 새로 두지 않음). 접근성은
//! [`stellar_accessibility::generate`]로 만듭니다.
//!
//! IR 입력은 다음을 채웁니다(ADR-0121 결정 3).
//!
//! - CSS 기반 속성 사용(`css_properties`): node마다 값이 엔진 생략값(`LayoutStyle::default()`)과 다른 layout
//!   longhand, 0이 아닌 시각 이동(`frame/transform`). container longhand는 Frame·ComponentInstance만 씁니다. IR이 이
//!   사용마다 XXII.1.4 matrix 판정(IR mapping)을 붙입니다.
//! - 상태·상태 머신·`MotionSpec`·Context(`states`·`machines`·`motions`·`contexts`): 호출자가 [`NativeBehaviors`]로
//!   넘긴 값을 그대로 씁니다. 문서 값 변환은 문서 계층(ops)이 하고(`ops::codegen::motion` 등), 이 함수는 다시 해석하지
//!   않습니다. [`build_native_ir`]는 빈 [`NativeBehaviors`]입니다.
//!
//! 문서가 아직 복원하지 못하는 control contract·token·Variant·target capability 속성은 채우지 않습니다(ADR-0049,
//! XXII.1.1).

use std::collections::{BTreeMap, BTreeSet};
use std::fmt;

use stellar_accessibility::generate::generate;
use stellar_accessibility::snapshot::AccessibilitySnapshot;
use stellar_accessibility::source::{SourceKind, SourceNode, SourceTree};
use stellar_core_types::ids::StableId;
use stellar_core_types::order_key::OrderKey;
use stellar_core_types::property::PropertyPath;
use stellar_core_types::value::Transform2D;
use stellar_layout::declared::style_from_declarations;
use stellar_layout::input::{LayoutInput, LayoutNode};
use stellar_target_profile::builtin;
use stellar_target_profile::capability::{CapabilityPropertyId, ElementKind};
use stellar_target_profile::overrides::VariantLayer;
use stellar_target_profile::spec::TargetProfile;
use stellar_target_profile::validate::{PropertyCapabilityMap, ViewModel, ViewNode};

use crate::ir::context::IrContexts;
use crate::ir::{
    build_ir, CodegenIr, CodegenSources, CssPropertyUse, IrError, IrMotion, IrStateMachine,
    StateDecl,
};
use stellar_layout::style::LayoutStyle;
use stellar_target_profile::css_matrix::MappingInput;

/// node 하나의 입력(문서 preorder, 형제는 문서 순서).
#[derive(Debug, Clone, PartialEq)]
pub struct NativeNodeInput {
    /// StableId.
    pub id: StableId,
    /// 부모(투영 root면 `None`).
    pub parent: Option<StableId>,
    /// element 종류.
    pub element: ElementKind,
    /// 40개 layout longhand의 (이름, 정규 CSS 값). Fragment는 비어 있습니다.
    pub declarations: Vec<(&'static str, String)>,
    /// layout 뒤 시각 이동(px).
    pub translation: (f32, f32),
    /// Text 내용.
    pub text: Option<String>,
    /// 접근성에서 숨김(조상 반영).
    pub hidden: bool,
}

/// 입력 오류.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum NativeInputError {
    /// 입력이 비었습니다.
    Empty,
    /// layout 선언을 엔진 입력으로 바꾸지 못했습니다.
    Declarations {
        /// node.
        node: StableId,
        /// 이유.
        reason: String,
    },
    /// 접근성 tree를 만들지 못했습니다.
    Accessibility(String),
    /// 내장 capability registry를 읽지 못했습니다.
    Registry(String),
    /// IR 변환 실패.
    Ir(IrError),
}

impl fmt::Display for NativeInputError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            NativeInputError::Empty => f.write_str("내보낼 node가 없습니다"),
            NativeInputError::Declarations { node, reason } => {
                write!(f, "node {node}의 layout 선언을 읽지 못했습니다: {reason}")
            }
            NativeInputError::Accessibility(reason) => {
                write!(f, "접근성 tree를 만들지 못했습니다: {reason}")
            }
            NativeInputError::Registry(reason) => {
                write!(f, "내장 capability registry를 읽지 못했습니다: {reason}")
            }
            NativeInputError::Ir(error) => write!(f, "{error}"),
        }
    }
}

impl std::error::Error for NativeInputError {}

struct NoCapabilities;

impl PropertyCapabilityMap for NoCapabilities {
    fn capability_of(&self, _path: &PropertyPath) -> Option<CapabilityPropertyId> {
        None
    }
}

fn order_key(position: usize) -> OrderKey {
    let [_, hi, mid, lo] = (position as u32 + 1).to_be_bytes();
    OrderKey::from_bytes(vec![hi, mid, lo, 1]).expect("후행 1이라 정규형")
}

fn source_kind(element: ElementKind) -> SourceKind {
    match element {
        ElementKind::FRAME | ElementKind::COMPONENT_INSTANCE => SourceKind::Frame,
        ElementKind::FRAGMENT => SourceKind::Fragment,
        ElementKind::TEXT => SourceKind::Text,
        ElementKind::IMAGE => SourceKind::Image,
        _ => SourceKind::Graphic,
    }
}

/// 상태·상태 머신·`MotionSpec`·Context 입력. 문서 계층이 IR 타입으로 옮긴 값입니다.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct NativeBehaviors {
    /// 상태 변수 선언.
    pub states: Vec<StateDecl>,
    /// 선언형 상태 머신(XXII.1.5).
    pub machines: Vec<IrStateMachine>,
    /// `MotionSpec`(XXII.1.5).
    pub motions: Vec<IrMotion>,
    /// Context 해석 결과(XXII.1.6).
    pub contexts: IrContexts,
}

/// node 하나의 CSS 기반 속성 사용(ADR-0121 결정 3). layout longhand는 CSS longhand 그대로라 매핑 상태가 `exact`입니다.
///
/// 생략값과 다른 longhand는 엔진의 [`LayoutStyle::declarations`]가 정합니다(필드 비교를 다시 두지 않음). 범위는 matrix
/// 항목 표([`crate::matrix::css::find`])에 `node/<이름>` 항목이 있으면 item longhand(`node`), 없으면 container
/// longhand(`frame`)입니다(item·container 목록을 따로 두지 않음).
fn css_uses(
    style: &LayoutStyle,
    element: ElementKind,
    translation: (f32, f32),
) -> Vec<CssPropertyUse> {
    let changed: BTreeSet<&'static str> = style
        .declarations()
        .into_iter()
        .map(|(name, _)| name)
        .collect();
    let container = matches!(
        element,
        ElementKind::FRAME | ElementKind::COMPONENT_INSTANCE
    );
    let mut out: Vec<CssPropertyUse> = stellar_layout::declared::LONGHANDS
        .iter()
        .filter(|name| changed.contains(*name))
        .filter_map(|name| {
            let scope = if crate::matrix::css::find("node", name).is_some() {
                "node"
            } else if container {
                "frame"
            } else {
                return None;
            };
            Some(CssPropertyUse {
                scope,
                name,
                status: MappingInput::Exact,
                path: None,
            })
        })
        .collect();
    if element == ElementKind::FRAME && translation != (0.0, 0.0) {
        out.push(CssPropertyUse {
            scope: "frame",
            name: "transform",
            status: MappingInput::Exact,
            path: None,
        });
    }
    out
}

/// 입력에서 IR을 만듭니다(상태·상태 머신·motion·Context 없음).
pub fn build_native_ir(
    nodes: &[NativeNodeInput],
    profile: &TargetProfile,
) -> Result<CodegenIr, NativeInputError> {
    build_native_view_ir(nodes, &NativeBehaviors::default(), profile)
}

/// 입력과 상태·상태 머신·motion·Context에서 IR을 만듭니다.
pub fn build_native_view_ir(
    nodes: &[NativeNodeInput],
    behaviors: &NativeBehaviors,
    profile: &TargetProfile,
) -> Result<CodegenIr, NativeInputError> {
    let root = nodes.first().ok_or(NativeInputError::Empty)?.id;
    let mut children: BTreeMap<StableId, Vec<StableId>> = BTreeMap::new();
    let elements: BTreeMap<StableId, ElementKind> =
        nodes.iter().map(|node| (node.id, node.element)).collect();
    for node in nodes {
        if let Some(parent) = node.parent {
            children.entry(parent).or_default().push(node.id);
        }
    }
    // layout 자식은 Fragment를 펼친 자식 목록입니다(문서 순서).
    let flattened = |parent: StableId| -> Vec<StableId> {
        let mut out = Vec::new();
        let mut stack: Vec<StableId> = children.get(&parent).cloned().unwrap_or_default();
        stack.reverse();
        while let Some(id) = stack.pop() {
            if elements.get(&id) == Some(&ElementKind::FRAGMENT) {
                let mut inner = children.get(&id).cloned().unwrap_or_default();
                inner.reverse();
                stack.extend(inner);
            } else {
                out.push(id);
            }
        }
        out
    };
    let mut layout_nodes = Vec::new();
    let mut source = SourceTree::new();
    source.push_root(root);
    let mut texts = BTreeMap::new();
    let mut css_properties: BTreeMap<StableId, Vec<CssPropertyUse>> = BTreeMap::new();
    for node in nodes {
        let mut source_node = SourceNode::new(node.id, source_kind(node.element))
            .with_children(children.get(&node.id).cloned().unwrap_or_default());
        source_node.hidden = node.hidden;
        source
            .insert(source_node)
            .map_err(|e| NativeInputError::Accessibility(e.to_string()))?;
        if let Some(text) = &node.text {
            texts.insert(node.id, text.clone());
        }
        if node.element == ElementKind::FRAGMENT {
            continue;
        }
        let declarations: Vec<(&str, &str)> = node
            .declarations
            .iter()
            .map(|(name, value)| (*name, value.as_str()))
            .collect();
        let style =
            style_from_declarations(&declarations).map_err(|e| NativeInputError::Declarations {
                node: node.id,
                reason: e.to_string(),
            })?;
        let uses = css_uses(&style, node.element, node.translation);
        if !uses.is_empty() {
            css_properties.insert(node.id, uses);
        }
        let (tx, ty) = node.translation;
        let mut layout = LayoutNode::new(node.id).with_style(style).with_transform(
            Transform2D::new(1.0, 0.0, 0.0, 1.0, tx, ty).map_err(|_| {
                NativeInputError::Declarations {
                    node: node.id,
                    reason: "이동 값이 유한하지 않습니다".to_string(),
                }
            })?,
        );
        for (position, child) in flattened(node.id).into_iter().enumerate() {
            layout = layout.with_child(child, order_key(position));
        }
        layout_nodes.push(layout);
    }
    let tree = generate(&source).map_err(|e| NativeInputError::Accessibility(e.to_string()))?;
    let accessibility = AccessibilitySnapshot::from_tree(&tree)
        .map_err(|e| NativeInputError::Accessibility(e.to_string()))?;
    let view = ViewModel {
        nodes: nodes
            .iter()
            .map(|node| ViewNode {
                id: node.id,
                parent: node.parent,
                element: node.element,
                contracts: Vec::new(),
            })
            .collect(),
        ..ViewModel::default()
    };
    let layout = LayoutInput::new(root, layout_nodes);
    let catalog = builtin::catalog().map_err(|e| NativeInputError::Registry(format!("{e:?}")))?;
    let sources = CodegenSources {
        view: &view,
        capability_map: &NoCapabilities,
        variants: &VariantLayer::none(),
        layout: &layout,
        accessibility: &accessibility,
        texts: &texts,
        states: &behaviors.states,
        tokens: &[],
        token_bindings: &BTreeMap::new(),
        css_properties: &css_properties,
        machines: &behaviors.machines,
        motions: &behaviors.motions,
        contexts: &behaviors.contexts,
    };
    build_ir(&sources, profile, &catalog).map_err(NativeInputError::Ir)
}
