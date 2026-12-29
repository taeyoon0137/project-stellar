//! scene primitive → opaque/transparent/effect pass compiler (XI.4.2).
//!
//! [`compile_frame`]는 불변 [`SceneSnapshot`] 하나를 frame [`FramePlan`](render graph + pass별 draw
//! 목록)으로 바꿉니다.
//!
//! ## 분류
//!
//! - **effect**: node와 subtree를 합성한 결과에 효과를 거는 node(합성 불투명도 < 1, Normal이 아닌
//!   blend, layer blur > 0)는 **offscreen layer** 경계 후보입니다. 경계면 node 자기 내용과 자손을
//!   layer texture에 painter 순서로 그리는 effect pass를 따로 만들고, 부모 쪽에는 그 layer를 node z
//!   위치에서 합성하는 draw 하나만 남깁니다. 기본값([`EffectBoundaries::Minimal`], XI.4.4)은 결과가
//!   같음이 보장되는 효과를 layer 없이 draw의 `opacity`·`blend`에 접고 필요한 경계만 둡니다
//!   ([`crate::offscreen`]). 접힌 효과가 걸린 draw는 opaque가 아닙니다.
//! - **opaque**: 그린 pixel이 모두 완전 불투명하고 가장자리 부분 coverage(AA)가 없는 primitive입니다.
//!   모서리 없는 사각형, 최상위 paint layer가 alpha 1 fill, stroke·shadow·합성 효과 없음, world→device
//!   변환이 축을 보존하고 사각형 네 변이 device pixel 경계에 정확히 놓임, clip은 scissor로 정확히
//!   표현되는 것뿐([`ClipAnalysis::is_scissor_exact`](crate::clip_plan::ClipAnalysis::is_scissor_exact))
//!   이어야 합니다.
//! - **transparent**: 나머지 전부(반투명 fill, 모서리·회전·소수 pixel 가장자리, stroke, shadow, text,
//!   image, layer 합성).
//!
//! ## 순서 (painter 의미 보존)
//!
//! main target(surface)은 depth buffer로 두 pass를 겹칩니다. draw마다 main target 안 paint 순서 순위
//! (`depth`, 1부터, 클수록 위)를 줍니다.
//!
//! 1. effect pass들(안쪽 layer 먼저): layer 안은 depth 없이 painter 순서(z 오름차순)로 그립니다.
//! 2. opaque pass: surface·depth를 clear하고 opaque draw를 **앞 → 뒤**(depth 내림차순)로 depth test
//!    (`depth > 저장값`) + write하며 그립니다. 각 pixel에 남는 것은 그 pixel을 덮는 가장 위 opaque draw입니다.
//! 3. transparent pass: surface를 이어 그리며 transparent draw(layer 합성 포함)를 **뒤 → 앞**(depth
//!    오름차순)으로 depth test만 하고(write 없음) blend합니다. 가장 위 opaque보다 아래 draw는 test에서
//!    빠지고 위 draw는 순서대로 쌓이므로 결과는 전체 painter 순서와 같습니다.
//!
//! ## clip (XI.4.3)
//!
//! draw마다 [`ClipPlan`](scissor/stencil/mask, [`crate::clip_plan`])을 붙입니다. 보이는 영역이 없는
//! (`Culled`) draw는 만들지 않습니다. layer 안 draw는 경계 node **안쪽** clip만 담고, 경계 node를
//! 자르는 바깥 clip은 layer 합성 draw가 담습니다(blur 같은 효과 뒤에 바깥 clip을 적용).
//!
//! snapshot은 명시적 stack으로 순회하므로 깊은 tree에서도 호출 stack을 쓰지 않습니다.

use std::cell::Cell;
use std::collections::HashSet;
use std::fmt;
use std::sync::Arc;

use stellar_scene::node::Visibility;
use stellar_scene::stack::{Opacity, Paint, PaintLayer, SceneBlendMode};
use stellar_scene::visibility::{DrawItem, DrawList, Viewport};
use stellar_scene::{SceneContent, SceneNode, SceneSnapshot, ZOrder};

use crate::clip_plan::{
    analyze_clip, axis_aligned_rect, surface_extent, ClipAnalysisMemo, ClipCapabilities, ClipPlan,
};
use crate::offscreen::BoundaryPlan;
use crate::render_graph::{
    ClearColor, CompiledRenderGraph, GraphBuildError, ImportKind, LoadOp, PassId, PassKind,
    RenderGraphBuilder, RenderGraphError, ResourceVersion, StoreOp, TextureDesc, TextureFormat,
};

/// offscreen layer texture format(선형 working space, premultiplied).
pub const LAYER_FORMAT: TextureFormat = TextureFormat::Rgba16Float;

/// main target depth·stencil format.
pub const DEPTH_FORMAT: TextureFormat = TextureFormat::Depth32FloatStencil8;

/// draw의 content 분류.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum PrimitiveClass {
    /// 완전 불투명, 가장자리 AA 없음.
    Opaque,
    /// blend가 필요함.
    Transparent,
}

/// pass 분류.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum PassClass {
    /// main target opaque pass(앞 → 뒤, depth write).
    Opaque,
    /// main target transparent pass(뒤 → 앞, depth test).
    Transparent,
    /// offscreen layer pass(painter 순서).
    Effect,
}

/// offscreen layer 식별자(pre-order 시작 순서, [`FramePlan::layer`]로 조회). 그릴 것이 없어 만들지
/// 않은 layer의 번호는 비어 있을 수 있습니다.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct LayerId(pub u32);

/// draw가 그리는 것.
#[derive(Debug, Clone, PartialEq)]
pub enum DrawSource {
    /// node 자기 내용(paint layer·shadow·image·text).
    Content(Arc<SceneNode>),
    /// offscreen layer를 node 위치에 합성.
    Layer {
        /// 합성할 layer.
        layer: LayerId,
        /// layer 경계 node(합성 opacity·blend·blur 출처).
        node: Arc<SceneNode>,
    },
}

impl DrawSource {
    /// draw를 만든 node.
    pub fn node(&self) -> &Arc<SceneNode> {
        match self {
            DrawSource::Content(node) | DrawSource::Layer { node, .. } => node,
        }
    }
}

/// draw 하나.
#[derive(Debug, Clone, PartialEq)]
pub struct PlannedDraw {
    /// scene paint 순서 key.
    pub z: ZOrder,
    /// 같은 target 안 paint 순위(1부터, 클수록 위). main target에서는 depth 값입니다.
    pub depth: u32,
    /// content 분류.
    pub class: PrimitiveClass,
    /// 그리는 것.
    pub source: DrawSource,
    /// 접어 넣은 합성 불투명도(XI.4.4). 경계를 접지 않으면 1입니다.
    pub opacity: Opacity,
    /// 접어 넣은 blend(XI.4.4). layer 합성 draw는 경계 node 자기 blend가 Normal일 때만 이 값을 씁니다.
    pub blend: SceneBlendMode,
    /// clip 적용 방식(XI.4.3). layer 안 draw는 경계 node 안쪽 clip만 담습니다.
    pub clip: ClipPlan,
}

/// pass와 그 draw 목록.
#[derive(Debug, Clone, PartialEq)]
pub struct PassPlan {
    /// graph pass.
    pub pass: PassId,
    /// 분류.
    pub class: PassClass,
    /// effect pass면 그리는 layer.
    pub layer: Option<LayerId>,
    /// 실행 순서의 draw.
    pub draws: Vec<PlannedDraw>,
}

/// offscreen layer.
#[derive(Debug, Clone, PartialEq)]
pub struct EffectLayer {
    /// 식별자.
    pub id: LayerId,
    /// 경계 node.
    pub node: Arc<SceneNode>,
    /// 감싸는 layer(없으면 main target에 합성).
    pub parent: Option<LayerId>,
    /// 이 layer pass가 생산하는 texture version.
    pub output: ResourceVersion,
}

/// compile된 frame.
#[derive(Debug, Clone, PartialEq)]
pub struct FramePlan {
    /// 검증된 graph.
    pub graph: CompiledRenderGraph,
    /// pass별 draw(`PassId` 순서 = graph pass 순서).
    pub passes: Vec<PassPlan>,
    /// offscreen layer.
    pub layers: Vec<EffectLayer>,
    /// 효과 pass(layer blur, shadow 원본·blur, clip mask, 만든 순서, [`effects`]).
    pub effect_passes: Vec<effects::EffectPass>,
    /// draw별 효과와 합성 program(pass·depth 순).
    pub draw_effects: Vec<effects::DrawEffects>,
    /// layer별 효과(layer id 순).
    pub layer_effects: Vec<effects::LayerEffects>,
    /// 지원 목록 밖 blend mode 진단(`render.blend.unsupported_mode`, XI.10.2).
    pub blend_diagnostics: Vec<crate::blend::BlendDiagnostic>,
    /// 효과 근사 진단.
    pub effect_diagnostics: Vec<effects::EffectDiagnostic>,
}

impl FramePlan {
    /// `pass` 안 depth `depth` draw의 효과.
    pub fn draw_effects(&self, pass: PassId, depth: u32) -> Option<&effects::DrawEffects> {
        self.draw_effects
            .binary_search_by_key(&(pass, depth), |effects| (effects.pass, effects.depth))
            .ok()
            .map(|index| &self.draw_effects[index])
    }

    /// layer 효과.
    pub fn layer_effects(&self, layer: LayerId) -> Option<&effects::LayerEffects> {
        self.layer_effects
            .binary_search_by_key(&layer, |effects| effects.layer)
            .ok()
            .map(|index| &self.layer_effects[index])
    }

    /// 효과 pass.
    pub fn effect_pass(&self, pass: PassId) -> Option<&effects::EffectPass> {
        self.effect_passes.iter().find(|effect| effect.pass == pass)
    }

    /// graph 실행 순서의 pass.
    pub fn passes_in_order(&self) -> impl Iterator<Item = &PassPlan> + '_ {
        self.graph
            .order()
            .iter()
            .filter_map(|pass| self.passes.iter().find(|plan| plan.pass == *pass))
    }

    /// 전체 draw 수.
    pub fn draw_count(&self) -> usize {
        self.passes.iter().map(|pass| pass.draws.len()).sum()
    }

    /// layer.
    pub fn layer(&self, id: LayerId) -> Option<&EffectLayer> {
        self.layers
            .binary_search_by_key(&id, |layer| layer.id)
            .ok()
            .map(|index| &self.layers[index])
    }
}

/// compile 오류.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum FrameCompileError {
    /// 한 target의 draw 수가 `u32`를 넘었습니다.
    TooManyDraws,
    /// graph 구성 실패(compiler 버그).
    Build(GraphBuildError),
    /// graph 검증 실패(compiler 버그).
    Graph(RenderGraphError),
}

impl fmt::Display for FrameCompileError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            FrameCompileError::TooManyDraws => f.write_str("draw 수가 상한을 넘었습니다"),
            FrameCompileError::Build(error) => write!(f, "render graph 구성 실패: {error}"),
            FrameCompileError::Graph(error) => write!(f, "render graph 검증 실패: {error}"),
        }
    }
}

impl std::error::Error for FrameCompileError {}

/// effect 경계 결정 방식.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum EffectBoundaries {
    /// 합성 효과가 있는 모든 node를 layer 경계로 둡니다.
    Conservative,
    /// 결과가 같음이 보장되면 효과를 draw에 접고 필요한 최소 경계만 둡니다(XI.4.4,
    /// [`crate::offscreen`]).
    #[default]
    Minimal,
}

/// compile 입력.
#[derive(Debug, Clone, Copy)]
pub struct CompileInput<'a> {
    /// scene.
    pub snapshot: &'a SceneSnapshot,
    /// 화면 크기와 world → device 변환.
    pub viewport: &'a Viewport,
    /// 가시 후보(XI.3.2). `None`이면 숨김이 아닌 모든 node를 그립니다.
    pub visible: Option<&'a DrawList>,
    /// surface format.
    pub surface_format: TextureFormat,
    /// surface clear 색.
    pub clear: ClearColor,
    /// effect 경계 결정 방식.
    pub boundaries: EffectBoundaries,
    /// clip 결정 capability(XI.4.3).
    pub clip_caps: ClipCapabilities,
}

/// node가 합성 효과(layer 경계 후보)를 가지면 참입니다.
pub fn has_compositing_effect(node: &SceneNode) -> bool {
    let paint = node.paint().get();
    paint.opacity < Opacity::OPAQUE
        || paint.blend != SceneBlendMode::Normal
        || paint.layer_blur.get() > 0.0
}

/// node 자기 내용이 무언가를 그리면 참입니다(text·image는 고유 모습이 있어 항상 그림).
pub fn draws_content(node: &SceneNode) -> bool {
    node.draws_content()
}

/// node 자기 내용의 분류(모듈 문서 규칙). `clip_from_depth`부터의 clip만 봅니다(XI.4.3).
pub fn classify_content(
    node: &SceneNode,
    viewport: &Viewport,
    clip_from_depth: usize,
) -> PrimitiveClass {
    classify_with_clip(
        node,
        viewport,
        analyze_clip(node.clip(), clip_from_depth, viewport).is_scissor_exact(),
    )
}

/// [`classify_content`]의 본문. clip 분석 결과(`scissor_exact`)는 호출자가 이미 계산한 값을 받습니다.
fn classify_with_clip(
    node: &SceneNode,
    viewport: &Viewport,
    scissor_exact: bool,
) -> PrimitiveClass {
    if scissor_exact && opaque_shape(node) && device_rect_aligned(node, viewport) {
        PrimitiveClass::Opaque
    } else {
        PrimitiveClass::Transparent
    }
}

/// opaque 조건 중 viewport와 무관한 것: 모서리 없는 사각형, 최상위 paint layer가 alpha 1 fill, stroke·shadow·합성
/// 효과 없음. 나머지 조건(device pixel 정렬, scissor 정확)은 viewport마다 [`device_rect_aligned`]와 clip 분석으로
/// 정합니다(ADR-0156).
fn opaque_shape(node: &SceneNode) -> bool {
    let SceneContent::Rect(primitive) = node.content() else {
        return false;
    };
    let paint = node.paint().get();
    let top_is_opaque_fill = matches!(
        paint.layers.last(),
        Some(PaintLayer::Fill(Paint::Solid(color))) if color.alpha() >= 1.0
    );
    let no_strokes = paint
        .layers
        .iter()
        .all(|layer| matches!(layer, PaintLayer::Fill(_)));
    top_is_opaque_fill
        && no_strokes
        && paint.shadows.is_empty()
        && !has_compositing_effect(node)
        && primitive.radii.is_zero()
}

/// 사각형 node를 world → device로 옮긴 결과가 축 정렬이고 네 변이 device pixel 경계에 정확히 놓이면 참입니다.
/// 사각형이 아니면 거짓입니다.
fn device_rect_aligned(node: &SceneNode, viewport: &Viewport) -> bool {
    let SceneContent::Rect(primitive) = node.content() else {
        return false;
    };
    node.world_transform()
        .then(&viewport.view())
        .ok()
        .and_then(|to_device| {
            axis_aligned_rect(
                (
                    primitive.rect.origin().x(),
                    primitive.rect.origin().y(),
                    primitive.rect.size().width(),
                    primitive.rect.size().height(),
                ),
                to_device.components(),
            )
        })
        .is_some_and(|rect| rect.is_pixel_aligned())
}

/// layer 경계로 둘지 결정합니다.
fn is_boundary(node: &SceneNode, plan: Option<&BoundaryPlan>) -> bool {
    match plan {
        None => has_compositing_effect(node),
        Some(plan) => plan.is_boundary(node.z()),
    }
}

/// layer 없이 draw에 접은 효과(XI.4.4).
#[derive(Debug, Clone, Copy)]
struct Fold {
    last_z: ZOrder,
    opacity: f32,
    blend: SceneBlendMode,
}

/// scope 안 접힌 효과의 합(opacity 곱, Normal이 아닌 blend). 분석은 한 scope 안 경로에 Normal 외
/// blend 접기를 하나만 허용합니다.
fn folded(folds: &[Fold]) -> (Opacity, SceneBlendMode) {
    let product = folds.iter().map(|fold| fold.opacity).product::<f32>();
    // [0, 1] 값의 곱이라 항상 범위 안입니다.
    let opacity = Opacity::new(product).unwrap_or(Opacity::OPAQUE);
    let blend = folds
        .iter()
        .map(|fold| fold.blend)
        .find(|blend| *blend != SceneBlendMode::Normal)
        .unwrap_or_default();
    (opacity, blend)
}

/// 순위가 정해지기 전 layer 합성 draw. 효과 node 경로에서만 생기므로 재사용 구간에 들어가지 않습니다.
#[derive(Debug, Clone)]
struct Collected {
    z: ZOrder,
    class: PrimitiveClass,
    source: DrawSource,
    clip: ClipPlan,
    opacity: Opacity,
    blend: SceneBlendMode,
}

/// node 자기 내용 draw 후보 하나(ADR-0156).
///
/// 효과 없는 subtree 구간에 들어가 다음 frame에도 쓰이므로, viewport와 무관한 값(node, 접은 효과, opaque 모양)과
/// 마지막으로 정한 viewport에서의 결과(`drawn`)를 함께 둡니다. viewport·가시 후보가 바뀌면 [`resolve_slot`]으로
/// `drawn`만 다시 정합니다.
#[derive(Debug, Clone)]
struct Slot {
    node: Arc<SceneNode>,
    /// target 안 접힌 효과의 합.
    opacity: Opacity,
    /// target 안 접힌 blend.
    blend: SceneBlendMode,
    /// viewport와 무관한 opaque 조건([`opaque_shape`])을 만족하고 접힌 효과도 없음.
    opaque_shape: bool,
    /// 마지막으로 정한 viewport에서 그리면 그 분류와 clip. 가시 후보 밖이거나 clip이 `Culled`면 `None`.
    drawn: Option<(PrimitiveClass, ClipPlan)>,
}

/// target(main 또는 layer)에 paint 순서로 쌓이는 항목.
#[derive(Debug)]
enum Item {
    /// node 자기 내용 draw 후보.
    Slot(Slot),
    /// layer 합성 draw.
    Composite(Box<Collected>),
    /// 효과 없는 subtree 구간([`cache::Piece`]).
    Piece(cache::PieceId),
}

/// 수집 중인 target(main 또는 layer)의 항목.
struct Scope {
    layer: Option<LayerId>,
    /// 경계 node(main이면 None)와 그 subtree 마지막 z.
    boundary: Option<(Arc<SceneNode>, ZOrder)>,
    /// 이 target 안 draw가 고려할 clip 시작 depth(경계 node 바깥 clip은 합성 단계에서 적용).
    clip_depth: usize,
    /// 이 target 안 현재 경로의 접힌 효과(바깥 → 안).
    folds: Vec<Fold>,
    items: Vec<Item>,
    /// `items`가 이번 viewport에서 그리는 draw 수(구간 안 draw 포함).
    drawn: usize,
}

/// 수집 결과 layer(아직 graph 없음). 그릴 것이 없으면 `drawn`이 0이고 layer를 만들지 않습니다.
struct LayerDraft {
    node: Arc<SceneNode>,
    parent: Option<LayerId>,
    items: Vec<Item>,
    drawn: usize,
}

/// `slot`을 이번 viewport에서 그릴지와 그 분류·clip을 정하고, 그리면 참을 돌려줍니다. 처음 만난 node와 재사용
/// 구간을 다시 정할 때 같은 함수를 씁니다(ADR-0156). `clip_depth`는 target 안 clip 시작 depth입니다.
fn resolve_slot(
    slot: &mut Slot,
    env: &FrameEnv<'_>,
    memo: &mut ClipMemo,
    clip_depth: usize,
) -> bool {
    slot.drawn = None;
    if !env.listed(slot.node.z()) {
        return false;
    }
    let (clip, scissor_exact) = env.clip(memo, &slot.node, clip_depth);
    if clip == ClipPlan::Culled {
        return false;
    }
    let class =
        if slot.opaque_shape && scissor_exact && device_rect_aligned(&slot.node, env.viewport) {
            PrimitiveClass::Opaque
        } else {
            PrimitiveClass::Transparent
        };
    slot.drawn = Some((class, clip));
    true
}

/// 접힌 효과(`opacity`·`blend`) 아래 `node` 자기 내용이 viewport와 무관한 opaque 조건을 모두 만족하면 참입니다.
/// 접힌 효과가 걸린 draw는 불투명 덮어쓰기가 아닙니다.
fn opaque_candidate(node: &SceneNode, opacity: Opacity, blend: SceneBlendMode) -> bool {
    !(opacity < Opacity::OPAQUE || blend != SceneBlendMode::Normal) && opaque_shape(node)
}

/// 순위를 매긴 draw를 받는 곳.
trait DrawSink {
    /// 지금까지 받은 draw 수.
    fn count(&self) -> usize;
    /// draw 하나를 받습니다.
    fn push(&mut self, draw: PlannedDraw);

    /// paint 순서 다음 draw의 순위(1부터).
    fn next_depth(&self) -> Result<u32, FrameCompileError> {
        u32::try_from(self.count() + 1).map_err(|_| FrameCompileError::TooManyDraws)
    }
}

/// layer target: paint 순서 그대로.
impl DrawSink for Vec<PlannedDraw> {
    fn count(&self) -> usize {
        self.len()
    }

    fn push(&mut self, draw: PlannedDraw) {
        Vec::push(self, draw);
    }
}

/// main target: opaque와 transparent로 나눠 받습니다. 둘 다 순위 오름차순으로 쌓입니다.
struct MainDraws {
    opaque: Vec<PlannedDraw>,
    transparent: Vec<PlannedDraw>,
}

impl DrawSink for MainDraws {
    fn count(&self) -> usize {
        self.opaque.len() + self.transparent.len()
    }

    fn push(&mut self, draw: PlannedDraw) {
        match draw.class {
            PrimitiveClass::Opaque => self.opaque.push(draw),
            PrimitiveClass::Transparent => self.transparent.push(draw),
        }
    }
}

/// target 하나의 항목을 paint 순서 draw로 펼치고 순위를 매겨 `out`에 넣습니다(`items`는 비우고 저장소는 남김).
/// 구간은 그 안 draw를 그대로 펼칩니다. 최상위 구간 index는 `roots`에 더합니다(cache 정리 기준).
fn emit(
    items: &mut Vec<Item>,
    work: &cache::FrameWork<'_>,
    roots: &mut Vec<cache::PieceId>,
    out: &mut impl DrawSink,
) -> Result<(), FrameCompileError> {
    for item in items.drain(..) {
        match item {
            Item::Slot(slot) => {
                if let Some((class, clip)) = slot.drawn {
                    out.push(PlannedDraw {
                        z: slot.node.z(),
                        depth: out.next_depth()?,
                        class,
                        source: DrawSource::Content(slot.node),
                        opacity: slot.opacity,
                        blend: slot.blend,
                        clip,
                    });
                }
            }
            Item::Composite(draw) => {
                let draw = *draw;
                out.push(PlannedDraw {
                    z: draw.z,
                    depth: out.next_depth()?,
                    class: draw.class,
                    source: draw.source,
                    opacity: draw.opacity,
                    blend: draw.blend,
                    clip: draw.clip,
                });
            }
            Item::Piece(id) => {
                roots.push(id);
                work.emit_piece(id, out)?;
            }
        }
    }
    Ok(())
}

/// 구간 안 draw 후보 하나를 draw로 펼칩니다(구간은 다음 frame에도 쓰므로 복제).
fn emit_slot(slot: &Slot, out: &mut impl DrawSink) -> Result<(), FrameCompileError> {
    if let Some((class, clip)) = &slot.drawn {
        out.push(PlannedDraw {
            z: slot.node.z(),
            depth: out.next_depth()?,
            class: *class,
            source: DrawSource::Content(Arc::clone(&slot.node)),
            opacity: slot.opacity,
            blend: slot.blend,
            clip: clip.clone(),
        });
    }
    Ok(())
}

/// snapshot을 frame plan으로 compile합니다.
///
/// 이전 frame을 기억하지 않는 한 번짜리 compile입니다. frame마다 compile하는 쪽은 바뀐 subtree만 다시 보는
/// [`FrameCompiler`]를 씁니다. 두 경로는 같은 함수(`compile_with`)를 실행하고 결과가 같습니다(ADR-0090).
pub fn compile_frame(input: &CompileInput<'_>) -> Result<FramePlan, FrameCompileError> {
    FrameCompiler::one_shot().compile_owned(input)
}

/// 최근 clip 결정을 기억하는 수.
const RECENT_CLIPS: usize = 4;

/// clip memo key: (clip stack 저장소 주소, 고려 시작 depth).
type ClipMemoKey = (usize, usize);

/// clip 결정과 scissor 정확 여부.
type ClipDecision = (ClipPlan, bool);

/// 한 compile 동안의 clip memo. key는 (clip stack 저장소 주소, 고려 시작 depth)이고, snapshot이 stack을 붙잡고
/// 있는 동안만 씁니다.
#[derive(Default)]
struct ClipMemo {
    /// stack prefix 분석과 clip 결정·scissor 정확 여부.
    plans: ClipAnalysisMemo,
    /// Keep recent decisions in place. Siblings tend to share a stack.
    next: usize,
    recent: [Option<(ClipMemoKey, ClipDecision)>; RECENT_CLIPS],
}

/// z 오름차순 가시 후보 z 목록.
enum SortedZ<'i> {
    /// 이미 z 오름차순인 가시 후보 목록(`visible_candidates` 결과, 복사 없음).
    Items(&'i [DrawItem]),
    /// 직접 만든 목록을 정렬한 z.
    Owned(Vec<ZOrder>),
}

impl SortedZ<'_> {
    fn len(&self) -> usize {
        match self {
            SortedZ::Items(items) => items.len(),
            SortedZ::Owned(z) => z.len(),
        }
    }

    fn at(&self, index: usize) -> ZOrder {
        match self {
            SortedZ::Items(items) => items[index].z,
            SortedZ::Owned(z) => z[index],
        }
    }
}

/// node 하나가 가시 후보 목록에 있는지 묻는 색인.
#[derive(Debug)]
enum ZMembership {
    /// z 값 bit 표(z는 scene 안에서 1부터 거의 연속이라 목록 크기와 비슷한 bit 수). frame마다 hash 표를 만들지
    /// 않습니다(ADR-0169).
    Bits(Vec<u64>),
    /// z가 목록 크기보다 훨씬 큰 범위에 흩어진 목록(직접 만든 목록 등).
    Set(HashSet<ZOrder, AddrBuild>),
}

impl ZMembership {
    /// bit 표 word 수가 목록 항목 수의 이 배수(+ 여유)를 넘으면 hash 표를 씁니다.
    const MAX_WORDS_PER_ITEM: usize = 4;

    fn of(list: &DrawList, max_z: Option<ZOrder>) -> ZMembership {
        let words = max_z.and_then(|z| usize::try_from(z.0 / 64 + 1).ok());
        match words {
            Some(words) if words <= list.items.len() * Self::MAX_WORDS_PER_ITEM + 64 => {
                let mut bits = vec![0u64; words];
                for item in &list.items {
                    // max_z 이하라 범위 안입니다.
                    if let Some(word) = bits.get_mut((item.z.0 / 64) as usize) {
                        *word |= 1 << (item.z.0 % 64);
                    }
                }
                ZMembership::Bits(bits)
            }
            _ => ZMembership::Set(list.items.iter().map(|item| item.z).collect()),
        }
    }

    fn contains(&self, z: ZOrder) -> bool {
        match self {
            ZMembership::Bits(bits) => usize::try_from(z.0 / 64)
                .ok()
                .and_then(|word| bits.get(word))
                .is_some_and(|word| word & (1 << (z.0 % 64)) != 0),
            ZMembership::Set(set) => set.contains(&z),
        }
    }
}

/// 가시 후보 z(XI.3.2).
struct VisibleZ<'i> {
    /// node 하나를 묻는 색인.
    set: ZMembership,
    /// z 범위를 묻는 오름차순 목록.
    sorted: SortedZ<'i>,
    /// 마지막 범위 조회가 찾은 위치. compile은 구간을 paint 순서(z 오름차순)로 물으므로 보통 앞으로만 움직입니다.
    cursor: Cell<usize>,
}

impl<'i> VisibleZ<'i> {
    fn of(list: &'i DrawList) -> VisibleZ<'i> {
        // `visible_candidates`는 z 오름차순으로 돌려주지만, 직접 만든 목록도 받습니다.
        let sorted = if list.items.is_sorted_by_key(|item| item.z) {
            SortedZ::Items(&list.items)
        } else {
            let mut z = list.z_orders();
            z.sort_unstable();
            SortedZ::Owned(z)
        };
        let max_z = sorted.len().checked_sub(1).map(|last| sorted.at(last));
        VisibleZ {
            set: ZMembership::of(list, max_z),
            sorted,
            cursor: Cell::new(0),
        }
    }

    /// The first listed z in the inclusive range, if any.
    fn first_in(&self, first: ZOrder, last: ZOrder) -> Option<ZOrder> {
        // Most small subtrees fit in one word of the membership table.
        if let ZMembership::Bits(bits) = &self.set {
            let word = first.0 / 64;
            if word == last.0 / 64 {
                let mask = (u64::MAX << (first.0 % 64)) & (u64::MAX >> (63 - last.0 % 64));
                let hits = bits.get(usize::try_from(word).ok()?)? & mask;
                return (hits != 0).then(|| ZOrder(word * 64 + u64::from(hits.trailing_zeros())));
            }
        }
        let len = self.sorted.len();
        let cursor = self.cursor.get().min(len);
        // `first` 이상인 첫 위치를 [low, high) 안에서 찾습니다. high는 목록 끝이거나 z가 `first` 이상인 위치입니다.
        let (mut low, mut high) = if cursor > 0 && self.sorted.at(cursor - 1) >= first {
            // 앞 조회보다 앞 범위: 앞 조회 위치 앞에서 찾습니다.
            (0, cursor - 1)
        } else {
            // paint 순서 조회: 앞 조회 위치부터 간격을 두 배씩 늘려 `first` 이상인 위치를 넘습니다.
            let (mut low, mut high, mut step) = (cursor, cursor, 1usize);
            while high < len && self.sorted.at(high) < first {
                low = high + 1;
                high = high.saturating_add(step);
                step = step.saturating_mul(2);
            }
            (low, high.min(len))
        };
        while low < high {
            let mid = low + (high - low) / 2;
            if self.sorted.at(mid) < first {
                low = mid + 1;
            } else {
                high = mid;
            }
        }
        self.cursor.set(low);
        (low < len)
            .then(|| self.sorted.at(low))
            .filter(|&z| z <= last)
    }
}

/// compile 한 번의 고정 입력.
struct FrameEnv<'i> {
    viewport: &'i Viewport,
    surface_width: u32,
    surface_height: u32,
    clip_caps: ClipCapabilities,
    /// 가시 후보 z(XI.3.2). `None`이면 숨김이 아닌 모든 node를 그립니다.
    visible: Option<VisibleZ<'i>>,
}

impl FrameEnv<'_> {
    /// 가시 후보 목록이 `z`를 포함하면(목록이 없으면 항상) 참입니다.
    fn listed(&self, z: ZOrder) -> bool {
        self.visible
            .as_ref()
            .is_none_or(|visible| visible.set.contains(z))
    }

    /// 가시 후보 목록이 `node` subtree의 z 범위(`z..=last_z`) 안 node를 하나라도 담으면(목록이 없으면 항상)
    /// 참입니다. 거짓이면 subtree 안 draw 후보는 모두 [`listed`](Self::listed)가 거짓입니다(subtree z는 그 범위
    /// 안에 있음, scene z-order 불변식).
    fn lists_any_in(&self, node: &SceneNode) -> bool {
        self.visible
            .as_ref()
            .is_none_or(|visible| visible.first_in(node.z(), node.last_z()).is_some())
    }

    /// `node`의 clip을 `from_depth`부터 계획하고, scissor로 정확한지도 돌려줍니다. 같은 clip stack(구조 공유)과
    /// 시작 depth는 결과가 같으므로 memo합니다.
    fn clip(&self, memo: &mut ClipMemo, node: &SceneNode, from_depth: usize) -> ClipDecision {
        if node.clip().depth() <= from_depth {
            // 고려할 clip이 없습니다(decision table 첫 행).
            return (ClipPlan::None, true);
        }
        let key: ClipMemoKey = (node.clip().storage_addr(), from_depth);
        for (recent, value) in memo.recent.iter().flatten() {
            if *recent == key {
                return value.clone();
            }
        }
        let value = memo.plans.plan(
            node.clip(),
            from_depth,
            self.viewport,
            (self.surface_width, self.surface_height),
            self.clip_caps,
        );
        memo.recent[memo.next] = Some((key, value.clone()));
        memo.next = (memo.next + 1) % RECENT_CLIPS;
        value
    }
}

/// 끝난 layer scope를 닫고 부모 target에 합성 draw를 남깁니다.
fn close_scope(
    scopes: &mut Vec<Scope>,
    layers: &mut [LayerDraft],
    env: &FrameEnv<'_>,
    memo: &mut ClipMemo,
) {
    let Some(scope) = scopes.pop() else {
        return;
    };
    let (Some(layer), Some((node, _))) = (scope.layer, scope.boundary) else {
        return;
    };
    let Some(parent) = scopes.last_mut() else {
        return;
    };
    // 경계 node 바깥 clip은 합성 draw에 적용합니다. 보이는 곳이 없으면 layer도 만들지 않습니다.
    let (clip, _) = env.clip(memo, &node, parent.clip_depth);
    let draft = &mut layers[layer.0 as usize];
    // 그리지 않는 layer도 항목은 남깁니다(그 안 구간을 다음 frame에 다시 쓰도록 cache 정리 기준에 넣음).
    draft.items = scope.items;
    if scope.drawn == 0 || clip == ClipPlan::Culled {
        // 그릴 것이 없는 layer는 만들지 않습니다(id는 비워 둠).
        draft.drawn = 0;
        return;
    }
    draft.drawn = scope.drawn;
    // 경계 node를 감싸는 접힌 효과(부모 target 쪽)는 합성 draw에 접습니다.
    let (opacity, blend) = folded(&parent.folds);
    parent.items.push(Item::Composite(Box::new(Collected {
        z: node.z(),
        class: PrimitiveClass::Transparent,
        source: DrawSource::Layer {
            layer,
            node: Arc::clone(&node),
        },
        clip,
        opacity,
        blend,
    })));
    parent.drawn += 1;
}

/// pre-order 순회 단계.
enum Visit<'a> {
    /// node에 들어감.
    Enter(&'a Arc<SceneNode>),
    /// 자식이 있는 node의 subtree가 끝남. subtree가 효과 node 없이 한 target에만 항목을 남겼으면 그 항목을
    /// 다음 frame용 구간([`cache::Piece`])으로 옮기고 그 자리에 구간 하나를 둡니다.
    Exit {
        node: &'a Arc<SceneNode>,
        key: cache::SegmentKey,
        /// subtree 시작 때 target 항목 수.
        start: usize,
        /// subtree 시작 때 target이 그리는 draw 수.
        drawn: usize,
        /// subtree 시작 때까지 들어간 효과 node 수.
        barriers: usize,
    },
}

// A validated, flat draw list has no boundary decisions, folded
// effects, or hidden nodes. Resolve its clips in paint order without a
// second descent through projected child lists or a cache of unique poses.
fn compile_visible(
    input: &CompileInput<'_>,
    work: &mut cache::FrameWork<'_>,
    visible: &DrawList,
    prior: &[PlannedDraw],
    paint: Option<&[u32]>,
) -> Result<FramePlan, FrameCompileError> {
    let (surface_width, surface_height) = surface_extent(input.viewport);
    let env = FrameEnv {
        viewport: input.viewport,
        surface_width,
        surface_height,
        clip_caps: input.clip_caps,
        visible: None,
    };
    let mut memo = ClipMemo::default();
    let mut draws = MainDraws {
        opaque: Vec::new(),
        transparent: Vec::with_capacity(paint.map_or(visible.items.len(), <[u32]>::len)),
    };
    work.reuse.visited_nodes = visible.items.len() as u64;
    // The transparent pass and the visible list both follow z order.
    // Previous depth is not stable when an earlier item enters or leaves.
    // Reused draws come from a frame without effect passes. Check new
    // nodes while their paints and clip decisions are still available.
    let mut plain = true;
    let mut previous = prior.iter().peekable();
    let count = paint.map_or(visible.items.len(), <[u32]>::len);
    for i in 0..count {
        let item = &visible.items[paint.map_or(i, |indices| indices[i] as usize)];
        let node = &item.node;
        while previous.next_if(|old| old.z < item.z).is_some() {}
        if let Some(draw) = previous
            .next_if(|old| old.z == item.z)
            .filter(|old| Arc::ptr_eq(old.source.node(), node))
        {
            let mut draw = draw.clone();
            draw.depth = draws.next_depth()?;
            draws.transparent.push(draw);
            work.reuse.reused_draws += 1;
            continue;
        }
        if paint.is_none() && !draws_content(node) {
            continue;
        }
        work.resolved += 1;
        let (clip, exact) = env.clip(&mut memo, node, 0);
        if clip == ClipPlan::Culled {
            continue;
        }
        plain &= node.paint().get().shadows.is_empty() && !matches!(clip, ClipPlan::Mask { .. });
        draws.push(PlannedDraw {
            z: item.z,
            depth: draws.next_depth()?,
            class: classify_with_clip(node, input.viewport, exact),
            source: DrawSource::Content(Arc::clone(node)),
            opacity: Opacity::OPAQUE,
            blend: SceneBlendMode::Normal,
            clip,
        });
    }
    let target = if plain && draws.opaque.is_empty() {
        MainTarget::Plain(draws)
    } else {
        MainTarget::Ready(draws)
    };
    assemble(input, work, Vec::new(), target)
}

/// frame 하나를 compile합니다. `work`가 이전 frame의 재사용 가능한 결과를 들고 있으며, 비어 있으면 전체 compile과
/// 같습니다.
fn compile_with(
    input: &CompileInput<'_>,
    work: &mut cache::FrameWork<'_>,
) -> Result<FramePlan, FrameCompileError> {
    // 0. 효과 경계 결정(XI.4.4): 접을 수 있는 효과는 layer 없이 draw에 접습니다. 결정은 효과 node subtree만
    //    보므로 바깥 효과 node를 처음 만날 때 그 subtree만 계획합니다(offscreen::plan_subtree_boundaries).
    let minimal = input.boundaries == EffectBoundaries::Minimal;
    let mut boundary_plan = BoundaryPlan::default();

    // 1. pre-order 순회로 draw 후보를 target별로 모읍니다.
    let (surface_width, surface_height) = surface_extent(input.viewport);
    let env = FrameEnv {
        viewport: input.viewport,
        surface_width,
        surface_height,
        clip_caps: input.clip_caps,
        visible: input.visible.map(VisibleZ::of),
    };
    let is_visible =
        |node: &SceneNode| node.hit().visibility == Visibility::Visible && env.listed(node.z());
    let mut memo = ClipMemo::default();
    let mut layers: Vec<LayerDraft> = Vec::new();
    let mut scopes: Vec<Scope> = vec![Scope {
        layer: None,
        boundary: None,
        clip_depth: 0,
        folds: Vec::new(),
        // main target 항목 저장소는 frame 사이에 다시 씁니다(큰 frame에서 frame마다 키우지 않음, ADR-0169).
        items: work.take_scratch_items(),
        drawn: 0,
    }];
    // A reusable piece must include every candidate for a future viewport.
    // Both layer effects and omitted offscreen ranges prevent that.
    let mut cache_barriers = 0usize;

    // 최상위 node는 하나씩 꺼냅니다(최상위 node가 많아도 순회 stack을 그만큼 만들지 않음). 순서는 pre-order 그대로입니다.
    let mut stack: Vec<Visit<'_>> = Vec::new();
    let mut top_level = input.snapshot.roots();
    loop {
        let visit = match stack.pop() {
            Some(visit) => visit,
            None => match top_level.next() {
                Some(root) => Visit::Enter(root),
                None => break,
            },
        };
        let node = match visit {
            Visit::Enter(node) => node,
            Visit::Exit {
                node,
                key,
                start,
                drawn,
                barriers,
            } => {
                if barriers == cache_barriers {
                    if let Some(scope) = scopes.last_mut() {
                        // subtree 항목을 구간으로 옮깁니다. target 처음부터면 목록을 통째로 넘깁니다(복사 없음). 다만
                        // 다시 쓰는 큰 저장소(main target)를 작은 구간에 넘기지는 않습니다.
                        let whole =
                            start == 0 && scope.items.capacity() <= 2 * scope.items.len() + 16;
                        let items = if whole {
                            std::mem::take(&mut scope.items)
                        } else {
                            scope.items.split_off(start)
                        };
                        let id = work.store_piece(key, node, items, scope.drawn - drawn);
                        scope.items.push(Item::Piece(id));
                    }
                }
                continue;
            }
        };
        work.reuse.visited_nodes += 1;
        // 이 node 앞에서 끝난 layer scope를 닫습니다(subtree 마지막 z < 현재 z).
        while scopes
            .last()
            .and_then(|scope| scope.boundary.as_ref())
            .is_some_and(|(_, last_z)| *last_z < node.z())
        {
            close_scope(&mut scopes, &mut layers, &env, &mut memo);
        }
        // 현재 target에서 끝난 접힌 효과를 뺍니다.
        if let Some(scope) = scopes.last_mut() {
            while scope
                .folds
                .last()
                .is_some_and(|fold| fold.last_z < node.z())
            {
                scope.folds.pop();
            }
        }
        // Nothing in an effect-free, unlisted branch can affect a layer.
        // An enclosing piece must not cache the omission: a later pan can
        // bring this branch back without changing any node identities.
        if node.child_count() > 0 && node.known_effect_free() && !env.lists_any_in(node) {
            cache_barriers += 1;
            continue;
        }
        // 이전 frame과 같은 subtree(같은 `Arc`)를 같은 target 문맥(clip 시작 depth, 접힌 효과)에서 다시 만나면
        // 이전 구간을 그대로 씁니다. viewport·가시 후보가 바뀌었으면 구간 안 draw 후보의 clip·분류만 다시
        // 정합니다(ADR-0156). 효과 node가 없는 subtree만 구간이 있습니다.
        let segment_key = (work.records() && node.child_count() > 0)
            .then(|| scopes.last())
            .flatten()
            .map(|scope| {
                let (opacity, blend) = folded(&scope.folds);
                cache::SegmentKey::new(node, scope.clip_depth, opacity, blend)
            });
        if let Some(key) = &segment_key {
            if let Some(id) = work.reuse_piece(key, node) {
                let drawn = work.resolve_piece(id, &env, &mut memo);
                if let Some(scope) = scopes.last_mut() {
                    scope.items.push(Item::Piece(id));
                    scope.drawn += drawn;
                }
                continue;
            }
        }
        let start = scopes.last().map_or(0, |scope| scope.items.len());
        let drawn_before = scopes.last().map_or(0, |scope| scope.drawn);
        let barriers_before = cache_barriers;
        let shown = node.hit().visibility == Visibility::Visible;
        let effect = shown && has_compositing_effect(node);
        if effect {
            work.capture = None;
            cache_barriers += 1;
            if minimal && boundary_plan.decision(node.z()).is_none() {
                let decisions = work.subtree_boundaries(node, input.viewport, &is_visible);
                boundary_plan.extend(&decisions);
            }
        }
        if effect && is_boundary(node, minimal.then_some(&boundary_plan)) {
            let id = LayerId(layers.len() as u32);
            layers.push(LayerDraft {
                node: Arc::clone(node),
                parent: scopes.last().and_then(|scope| scope.layer),
                items: Vec::new(),
                drawn: 0,
            });
            scopes.push(Scope {
                layer: Some(id),
                boundary: Some((Arc::clone(node), node.last_z())),
                clip_depth: node.clip().depth(),
                folds: Vec::new(),
                items: Vec::new(),
                drawn: 0,
            });
        } else if effect {
            // 접힌 효과: subtree draw에 opacity·blend를 곱해 넣습니다.
            let paint = node.paint().get();
            if let Some(scope) = scopes.last_mut() {
                scope.folds.push(Fold {
                    last_z: node.last_z(),
                    opacity: paint.opacity.get(),
                    blend: paint.blend,
                });
            }
        }
        if shown && draws_content(node) {
            if let Some(scope) = scopes.last_mut() {
                let (opacity, blend) = folded(&scope.folds);
                let mut slot = Slot {
                    node: Arc::clone(node),
                    opacity,
                    blend,
                    opaque_shape: opaque_candidate(node, opacity, blend),
                    drawn: None,
                };
                work.resolved += 1;
                if let Some(candidates) = &mut work.capture {
                    if env.listed(node.z()) {
                        candidates.push(node, slot.opaque_shape);
                    }
                }
                if resolve_slot(&mut slot, &env, &mut memo, scope.clip_depth) {
                    scope.items.push(Item::Slot(slot));
                    scope.drawn += 1;
                } else if work.records() {
                    // 지금은 그리지 않아도 viewport·가시 후보가 바뀌면 그릴 수 있으므로 구간에 남깁니다.
                    scope.items.push(Item::Slot(slot));
                }
            }
        }
        if let Some(key) = segment_key {
            stack.push(Visit::Exit {
                node,
                key,
                start,
                drawn: drawn_before,
                barriers: barriers_before,
            });
        }
        let first = stack.len();
        if let Some(visible) = env
            .visible
            .as_ref()
            .filter(|_| node.has_projected_children())
        {
            // Panning into a moved group must not place its offscreen children.
            // Follow the snapshot by z, not the caller's draw item pointers.
            cache_barriers += 1;
            let mut after = node.z();
            while after < node.last_z() {
                let Some(z) = visible.first_in(ZOrder(after.0 + 1), node.last_z()) else {
                    break;
                };
                if let Some(child) = node.child_covering(z) {
                    stack.push(Visit::Enter(child));
                    after = child.last_z();
                } else {
                    after = z;
                }
            }
        } else {
            stack.extend(node.children().map(Visit::Enter));
        }
        stack[first..].reverse();
    }
    while scopes.len() > 1 {
        close_scope(&mut scopes, &mut layers, &env, &mut memo);
    }
    let main = scopes
        .pop()
        .map_or((Vec::new(), 0), |scope| (scope.items, scope.drawn));

    assemble(input, work, layers, MainTarget::Collected(main))
}

enum MainTarget {
    Collected((Vec<Item>, usize)),
    Ready(MainDraws),
    Plain(MainDraws),
}

fn assemble(
    input: &CompileInput<'_>,
    work: &mut cache::FrameWork<'_>,
    mut layers: Vec<LayerDraft>,
    main: MainTarget,
) -> Result<FramePlan, FrameCompileError> {
    // 2. graph: layer pass(안쪽 먼저) → opaque → transparent.
    let mut builder = RenderGraphBuilder::new();
    let surface = builder.import(
        "surface",
        TextureDesc::surface(input.surface_format),
        ImportKind::Surface,
    );
    let depth = builder.transient("main depth", TextureDesc::surface(DEPTH_FORMAT));
    let mut passes: Vec<PassPlan> = Vec::new();
    let mut outputs: Vec<Option<ResourceVersion>> = vec![None; layers.len()];
    let mut effect_layers: Vec<EffectLayer> = Vec::new();
    let graph_error = FrameCompileError::Build;
    let mut effect_builder = effects::EffectBuilder::new(input.viewport);

    // 최상위 구간 index(cache 정리 기준).
    let mut roots: Vec<cache::PieceId> = Vec::new();
    // layer는 시작 순서(pre-order)로 id가 붙었으므로 역순이면 자식 layer가 부모보다 먼저입니다.
    for index in (0..layers.len()).rev() {
        let mut items = std::mem::take(&mut layers[index].items);
        if layers[index].drawn == 0 {
            // 만들지 않는 layer 안 구간도 다음 frame에 다시 쓸 수 있게 남깁니다.
            roots.extend(items.iter().filter_map(|item| match item {
                Item::Piece(id) => Some(*id),
                _ => None,
            }));
            continue;
        }
        let mut draws: Vec<PlannedDraw> = Vec::with_capacity(layers[index].drawn);
        emit(&mut items, work, &mut roots, &mut draws)?;
        let draft = &layers[index];
        let texture = builder.transient("effect layer", TextureDesc::surface(LAYER_FORMAT));
        let pass = builder.pass("effect layer", PassKind::Raster);
        let output = builder
            .color(
                pass,
                texture,
                LoadOp::Clear,
                ClearColor::TRANSPARENT,
                StoreOp::Store,
            )
            .map_err(graph_error)?;
        for draw in &draws {
            if let DrawSource::Layer { layer, .. } = draw.source {
                if let Some(child) = outputs[layer.0 as usize] {
                    builder.read(pass, child).map_err(graph_error)?;
                }
            }
        }
        effect_builder
            .draws(&mut builder, pass, &draws)
            .map_err(graph_error)?;
        // layer blur가 있으면 부모는 blur 결과를 합성합니다(ADR-0116 결정 3).
        outputs[index] = Some(
            effect_builder
                .layer(&mut builder, LayerId(index as u32), &draft.node, output)
                .map_err(graph_error)?,
        );
        passes.push(PassPlan {
            pass,
            class: PassClass::Effect,
            layer: Some(LayerId(index as u32)),
            draws,
        });
        effect_layers.push(EffectLayer {
            id: LayerId(index as u32),
            node: Arc::clone(&draft.node),
            parent: draft.parent,
            output,
        });
    }
    effect_layers.sort_by_key(|layer| layer.id);

    // main target은 opaque(앞 → 뒤, 순위 내림차순)와 transparent(뒤 → 앞, 순위 오름차순)로 나눕니다. 둘 다 순위
    // 오름차순으로 받았으므로 opaque만 뒤집으면 됩니다(순위는 모두 다름).
    let plain = matches!(main, MainTarget::Plain(_));
    let main_draws = match main {
        MainTarget::Ready(draws) | MainTarget::Plain(draws) => draws,
        MainTarget::Collected((mut items, count)) => {
            let mut draws = MainDraws {
                opaque: Vec::new(),
                transparent: Vec::with_capacity(count),
            };
            emit(&mut items, work, &mut roots, &mut draws)?;
            work.put_scratch_items(items);
            work.roots = roots;
            draws
        }
    };
    let MainDraws {
        mut opaque,
        transparent,
    } = main_draws;
    opaque.reverse();

    let opaque_pass = builder.pass("opaque", PassKind::Raster);
    let surface_after_opaque = builder
        .color(
            opaque_pass,
            surface,
            LoadOp::Clear,
            input.clear,
            StoreOp::Store,
        )
        .map_err(graph_error)?;
    let depth_after_opaque = builder
        .depth_stencil(opaque_pass, depth, LoadOp::Clear, StoreOp::Store)
        .map_err(graph_error)?;
    effect_builder
        .draws(&mut builder, opaque_pass, &opaque)
        .map_err(graph_error)?;
    passes.push(PassPlan {
        pass: opaque_pass,
        class: PassClass::Opaque,
        layer: None,
        draws: opaque,
    });
    let mut output = surface_after_opaque;
    if !transparent.is_empty() {
        let transparent_pass = builder.pass("transparent", PassKind::Raster);
        output = builder
            .color(
                transparent_pass,
                surface_after_opaque,
                LoadOp::Load,
                ClearColor::TRANSPARENT,
                StoreOp::Store,
            )
            .map_err(graph_error)?;
        builder
            .depth_stencil(
                transparent_pass,
                depth_after_opaque,
                LoadOp::Load,
                StoreOp::Discard,
            )
            .map_err(graph_error)?;
        if plain {
            work.plain_effects = true;
            let mut effects = std::mem::take(&mut work.recycled);
            if effects
                .first()
                .is_some_and(|item| item.pass != transparent_pass)
            {
                effects.clear();
            }
            effects.truncate(transparent.len());
            let keep = effects.len();
            if keep < transparent.len() {
                effects.extend(
                    effects::transparent_effects(transparent_pass, transparent.len()).skip(keep),
                );
            }
            effect_builder.draws = effects;
        } else {
            for draw in &transparent {
                if let DrawSource::Layer { layer, .. } = draw.source {
                    if let Some(version) = outputs[layer.0 as usize] {
                        builder
                            .read(transparent_pass, version)
                            .map_err(graph_error)?;
                    }
                }
            }
            effect_builder
                .draws(&mut builder, transparent_pass, &transparent)
                .map_err(graph_error)?;
        }
        passes.push(PassPlan {
            pass: transparent_pass,
            class: PassClass::Transparent,
            layer: None,
            draws: transparent,
        });
    }
    builder.set_output(output);
    // 직전 plan과 graph가 같으면(Pan처럼 그리는 draw의 구성이 그대로인 frame) 검증·실행 순서·수명을 다시 쓰지
    // 않습니다(ADR-0169).
    let (graph, reused_graph) =
        CompiledRenderGraph::compile_like(builder.finish(), work.previous_graph())
            .map_err(FrameCompileError::Graph)?;
    work.reuse.reused_graph = reused_graph;
    passes.sort_by_key(|plan| plan.pass);
    let effects::EffectBuilder {
        passes: effect_passes,
        draws: mut draw_effects,
        layers: mut layer_effects,
        blend_diagnostics,
        diagnostics: effect_diagnostics,
        ..
    } = effect_builder;
    if !plain {
        draw_effects.sort_by_key(|effects| (effects.pass, effects.depth));
    }
    layer_effects.sort_by_key(|effects| effects.layer);
    Ok(FramePlan {
        graph,
        passes,
        layers: effect_layers,
        effect_passes,
        draw_effects,
        layer_effects,
        blend_diagnostics,
        effect_diagnostics,
    })
}

/// 효과 pass(layer blur, drop shadow, clip mask)와 합성 program (ADR-0116 결정 3).
pub mod effects;

/// 증분 frame compile 상태(ADR-0090, ADR-0156).
mod cache;
mod viewport;

pub(crate) use cache::AddrBuild;
pub use cache::{CompileReuse, FrameCompiler, FrameReclaimer};
