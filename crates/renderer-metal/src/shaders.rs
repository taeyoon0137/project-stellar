//! Metal shader 소스와 shader ABI.
//!
//! ## shader ABI(공통 계층 ↔ Metal backend 계약)
//!
//! | slot | 단계 | 내용 |
//! |---|---|---|
//! | buffer 0 | vertex | vertex 배열(`SetVertexBuffer`, program별 layout) |
//! | buffer 1 | vertex·fragment | [`DRAW_UNIFORMS_SIZE`] byte `DrawUniforms`(`SetUniforms`) |
//! | buffer 2 | vertex | backend가 pass마다 넣는 target 크기(`float2`, pixel) |
//! | texture·sampler 0 | fragment | sampling program의 source(`BindTexture { slot: 0 }`) |
//! | texture·sampler 1 | fragment | `LayerComposite`·`BlendComposite`의 coverage mask(`DrawUniforms.mode = 1`일 때만 읽음) |
//!
//! - 좌표는 attachment pixel 좌표(좌상단 원점, y 아래로)입니다. backend가 clip 좌표로 바꿉니다.
//! - 색은 working space 값입니다: surface primaries 선형광, premultiplied alpha
//!   (`stellar_renderer_core::color`, XI.10.1). fragment는 encode하지 않고, attachment format이 저장 방식을
//!   정합니다(`*UnormSrgb`는 하드웨어 transfer encode, 나머지는 선형 그대로).
//! - byte 배치는 공통 ABI(`stellar_renderer_core::effects::abi`)가 소유합니다.
//!   `DrawUniforms { float4 tint; float depth; float mode; float2 param; }` = 32 byte. clip z = depth.
//!
//! | program | vertex layout(stride) | fragment 출력 | texture 0 |
//! |---|---|---|---|
//! | `SolidFill` | position·color(24) | `color × tint` | — |
//! | `Texture` | position·uv(16) | `sample × tint` | 필요 |
//! | `LayerComposite` | position·uv(16) | `sample × tint × mask`(blend는 pipeline premultiplied over) | 필요 |
//! | `BlendComposite(mode)` | position·uv(16) | `composite(mode, sample × tint × mask, backdrop)`(framebuffer fetch, blend `Replace`) | 필요 |
//! | `GlyphMask` | position·uv(16) | `tint × sample.r`(coverage) | 필요 |
//! | `ClipStencil` | position·color(24) | 없음(color write mask 0, stencil만) | — |
//! | `ClipMask` | position·color(24) | `tint.a`(coverage, 모든 채널) | — |
//! | `GaussianBlur` | position·uv(16) | 한 방향 gaussian blur × tint(48 byte `BlurUniforms`) | 필요(`read`, sampler 미사용) |
//!
//! - `mask`는 `DrawUniforms.mode`가 1이면 texture 1의 `.r`, 아니면 1입니다. mask를 쓰지 않는 draw에서도 slot 1이 비지 않도록
//!   backend가 slot 0 texture를 slot 1에 함께 bind합니다(`commands`).
//! - `BlendComposite`는 Apple GPU framebuffer fetch(`[[color(0)]]`, 선형 working 값)로 backdrop을 읽어
//!   `stellar_renderer_core::blend` 식(W3C separable, ADR-0102 결정 3)으로 합성합니다. shader가 합성을 끝내므로 pipeline
//!   blend state는 `Replace`여야 합니다(`PremultipliedOver`는 `InvalidUsage`).
//! - `GaussianBlur`(ADR-0102 결정 5): fragment pixel 좌표에서 `direction` 방향 정수 offset `[−R, R]`(`R = ceil(3σ)`) texel을
//!   `read`로 읽고 가중치 `exp(−i²/(2σ²))`로 평균합니다. texture 밖은 투명, σ = 0이면 texel 하나입니다. `source_alpha`가 1이면 texel
//!   alpha를 모든 채널로 퍼뜨립니다(shadow). source와 target은 같은 크기여야 합니다(harness·pass compiler layer 규칙).

use stellar_renderer_core::backend::ShaderProgram;
use stellar_renderer_core::blend::SceneBlendMode;
use stellar_renderer_core::effects::abi;

/// `DrawUniforms` byte 크기(공통 ABI, `stellar_renderer_core::effects::abi`).
pub(crate) const DRAW_UNIFORMS_SIZE: u32 = abi::DRAW_UNIFORMS_SIZE;

/// uniform 범위 offset 정렬(byte). `float4` 정렬과 같습니다.
pub(crate) const UNIFORM_OFFSET_ALIGNMENT: u64 = abi::UNIFORM_ALIGNMENT;

/// vertex·index buffer offset 정렬(byte).
pub(crate) const VERTEX_OFFSET_ALIGNMENT: u64 = 4;

/// position·color vertex stride(byte).
pub(crate) const SOLID_VERTEX_STRIDE: u32 = abi::SOLID_VERTEX_STRIDE;

/// position·uv vertex stride(byte).
pub(crate) const TEXTURED_VERTEX_STRIDE: u32 = abi::TEXTURED_VERTEX_STRIDE;

/// fragment texture slot 수.
pub(crate) const MAX_TEXTURE_SLOTS: u8 = 4;

/// 내장 shader library 소스(MSL).
pub(crate) const BUILTIN_SOURCE: &str = include_str!("stellar.metal");

/// program 하나의 shader 변형.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub(crate) struct ProgramLayout {
    /// vertex 함수 이름.
    pub(crate) vertex: &'static str,
    /// fragment 함수 이름.
    pub(crate) fragment: &'static str,
    /// vertex stride(byte).
    pub(crate) stride: u32,
    /// Number of shader vertices backed by each complete record.
    pub(crate) vertices_per_record: u32,
    /// fragment texture slot 0이 필요하면 참.
    pub(crate) needs_texture: bool,
    /// color를 쓰면 참(거짓이면 write mask 0).
    pub(crate) writes_color: bool,
    /// texture slot 1 coverage mask를 선언하면 참(비어 있으면 backend가 slot 0을 함께 bind).
    pub(crate) mask_slot: bool,
    /// uniform 최소 byte 수.
    pub(crate) uniform_size: u32,
    /// shader가 backdrop과 합성을 끝내 pipeline blend가 `Replace`여야 하면 참.
    pub(crate) shader_blend: bool,
}

/// program의 shader 변형. 아직 구현하지 않은 program은 `None`(지금은 모든 program을 구현했습니다).
pub(crate) const fn program_layout(program: ShaderProgram) -> Option<ProgramLayout> {
    const fn solid(fragment: &'static str, writes_color: bool) -> ProgramLayout {
        ProgramLayout {
            vertex: "stellar_solid_vertex",
            fragment,
            stride: SOLID_VERTEX_STRIDE,
            vertices_per_record: 1,
            needs_texture: false,
            writes_color,
            mask_slot: false,
            uniform_size: DRAW_UNIFORMS_SIZE,
            shader_blend: false,
        }
    }
    const fn textured(fragment: &'static str) -> ProgramLayout {
        ProgramLayout {
            vertex: "stellar_textured_vertex",
            fragment,
            stride: TEXTURED_VERTEX_STRIDE,
            vertices_per_record: 1,
            needs_texture: true,
            writes_color: true,
            mask_slot: false,
            uniform_size: DRAW_UNIFORMS_SIZE,
            shader_blend: false,
        }
    }
    const fn layer(fragment: &'static str, shader_blend: bool) -> ProgramLayout {
        ProgramLayout {
            mask_slot: true,
            shader_blend,
            ..textured(fragment)
        }
    }
    match program {
        ShaderProgram::SolidFill => Some(solid("stellar_solid_fragment", true)),
        ShaderProgram::ClipStencil => Some(solid("stellar_clip_stencil_fragment", false)),
        ShaderProgram::ClipMask => Some(solid("stellar_clip_mask_fragment", true)),
        ShaderProgram::Texture => Some(textured("stellar_texture_fragment")),
        ShaderProgram::CanvasCoverage => Some(ProgramLayout {
            vertex: "stellar_coverage_vertex",
            stride: abi::COVERAGE_BAND_STRIDE,
            vertices_per_record: abi::BAND_VERTICES,
            ..solid("stellar_solid_fragment", true)
        }),
        ShaderProgram::Canvas => Some(ProgramLayout {
            vertex: "stellar_canvas_vertex",
            stride: abi::CANVAS_BAND_STRIDE,
            vertices_per_record: abi::BAND_VERTICES,
            ..textured("stellar_canvas_fragment")
        }),
        ShaderProgram::CanvasDevice => Some(ProgramLayout {
            vertex: "stellar_device_vertex",
            stride: abi::DEVICE_BAND_STRIDE,
            vertices_per_record: abi::BAND_VERTICES,
            ..textured("stellar_canvas_fragment")
        }),
        ShaderProgram::LayerComposite => Some(layer("stellar_layer_fragment", false)),
        ShaderProgram::BlendComposite(mode) => Some(layer(
            match mode {
                SceneBlendMode::Normal => "stellar_blend_normal_fragment",
                SceneBlendMode::Multiply => "stellar_blend_multiply_fragment",
                SceneBlendMode::Screen => "stellar_blend_screen_fragment",
                SceneBlendMode::Overlay => "stellar_blend_overlay_fragment",
                SceneBlendMode::Darken => "stellar_blend_darken_fragment",
                SceneBlendMode::Lighten => "stellar_blend_lighten_fragment",
            },
            true,
        )),
        ShaderProgram::GlyphMask => Some(textured("stellar_glyph_fragment")),
        ShaderProgram::GaussianBlur => Some(ProgramLayout {
            uniform_size: abi::BLUR_UNIFORMS_SIZE,
            ..textured("stellar_blur_fragment")
        }),
    }
}
