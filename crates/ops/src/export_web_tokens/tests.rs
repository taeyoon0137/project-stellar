//! 생성 Web 시험이 함께 쓰는 IR 토큰·노드.

use stellar_codegen::ir::{
    IrColorScheme, IrContrast, IrEnvironmentValue, IrInteractionState, IrNode, IrToken,
    IrTokenVariant,
};
use stellar_target_profile::capability::ElementKind;

use super::*;
use crate::core_types::color::{Color, ColorSpace};
use crate::core_types::value::{FiniteF32, Length};

pub(crate) fn id(n: u8) -> StableId {
    StableId::from_bytes([0, 0, 0, 0, 0, 0, 0x70, 0, 0x80, 0, 0, 0, 0, 0, 0, n])
}

pub(crate) fn node(n: u8, parent: Option<u32>, depth: u32, element: ElementKind) -> IrNode {
    IrNode {
        id: id(n),
        parent,
        depth,
        children: Vec::new(),
        element,
        contracts: Vec::new(),
        layout: None,
        text: None,
        properties: Vec::new(),
        semantics: None,
        capabilities: Vec::new(),
        mappings: Vec::new(),
    }
}

fn rgb(r: u8, g: u8, b: u8) -> TypedValue {
    let c = |v: u8| f32::from(v) / 255.0;
    TypedValue::Color(Color::new(ColorSpace::Srgb, c(r), c(g), c(b), 1.0).expect("color"))
}

fn px(v: f32) -> TypedValue {
    TypedValue::Length(Length::new(v).expect("length"))
}

fn number(v: f32) -> TypedValue {
    TypedValue::Number(FiniteF32::new(v).expect("number"))
}

fn token(n: u8, name: &str, value: TypedValue) -> IrToken {
    IrToken {
        id: id(n),
        name: name.to_string(),
        value,
        alias: None,
        variants: Vec::new(),
    }
}

fn variant(when: &[IrEnvironmentValue], value: TypedValue) -> IrTokenVariant {
    IrTokenVariant {
        when: when.to_vec(),
        value,
    }
}

const DARK: IrEnvironmentValue = IrEnvironmentValue::ColorScheme(IrColorScheme::Dark);
const HIGH: IrEnvironmentValue = IrEnvironmentValue::Contrast(IrContrast::High);
const REDUCED: IrEnvironmentValue = IrEnvironmentValue::ReducedMotion(true);

/// 조건 조합마다 하나씩 둔 토큰.
pub(crate) fn fixture_tokens() -> Vec<IrToken> {
    let mut radius = token(1, "radius.lg", px(8.0));
    radius.variants = vec![variant(&[DARK], px(12.0))];
    let mut accent = token(2, "accent", rgb(10, 132, 255));
    accent.variants = vec![
        variant(&[DARK], rgb(100, 210, 255)),
        variant(&[HIGH], rgb(0, 64, 221)),
        variant(&[DARK, HIGH], rgb(64, 156, 255)),
    ];
    let mut alias = token(3, "accent alias", rgb(10, 132, 255));
    alias.alias = Some(id(2));
    let mut scale = token(4, "motion-scale", number(1.0));
    scale.variants = vec![variant(&[REDUCED], number(0.0))];
    let space = token(5, "Space 2", px(4.0));
    let label = token(6, "label", TypedValue::String("저장".into()));
    let mut hover = token(7, "hover-fill", rgb(255, 255, 255));
    hover.variants = vec![variant(
        &[IrEnvironmentValue::InteractionState(
            IrInteractionState::Hover,
        )],
        rgb(238, 238, 238),
    )];
    let mut viewport = token(8, "viewport-gap", px(10.0));
    viewport.variants = vec![variant(&[IrEnvironmentValue::Other(7)], px(20.0))];
    vec![radius, accent, alias, scale, space, label, hover, viewport]
}
