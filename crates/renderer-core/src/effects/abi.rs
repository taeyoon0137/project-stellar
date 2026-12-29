//! 공통 shader ABI의 byte 배치 (ADR-0102 결정 5).
//!
//! backend shader(Metal `renderer-metal` `shaders`, 후속 D3D12)는 이 배치를 따릅니다. 공통 계층과 harness는 이
//! 모듈의 함수로 vertex·uniform byte를 만듭니다.
//!
//! | 구조 | byte | 배치(little-endian `f32`) |
//! |---|---|---|
//! | `SolidVertex` | [`SOLID_VERTEX_STRIDE`] | position(x, y), color(r, g, b, a) |
//! | `TexturedVertex` | [`TEXTURED_VERTEX_STRIDE`] | position(x, y), uv(u, v) |
//! | `DrawUniforms` | [`DRAW_UNIFORMS_SIZE`] | tint(4), depth, mode, param(2) |
//! | `BlurUniforms` | [`BLUR_UNIFORMS_SIZE`] | tint(4), depth, sigma, direction(2), source_alpha, pad(3) |
//!
//! - 좌표는 attachment pixel 좌표(좌상단 원점, y 아래로)이고 색은 working 값([`crate::color`])입니다.
//! - `DrawUniforms.mode`: `LayerComposite`·`BlendComposite`에서 [`MODE_MASKED`]이면 texture slot 1의 coverage(`.r`)를
//!   곱합니다. A directly clipped texture uses [`MODE_LAYER_SAMPLE`] to preserve the original
//!   RGBA16Float intermediate precision. Canvas selects sparse style overrides with [`MODE_CANVAS_STYLE`].
//!   Other draws use [`MODE_PLAIN`].
//! - `BlurUniforms`: `GaussianBlur` 전용. `direction`은 단위 texel 방향(가로 `(1, 0)`, 세로 `(0, 1)`), `sigma`는 표준편차
//!   (pixel), `source_alpha`가 1이면 texel alpha를 모든 채널로 퍼뜨린 뒤 blur합니다. 출력은 blur 결과 × tint입니다.

/// position·color vertex stride(byte).
pub const SOLID_VERTEX_STRIDE: u32 = 24;

/// position·uv vertex stride(byte).
pub const TEXTURED_VERTEX_STRIDE: u32 = 16;

/// Each primitive begins with a color, clip, packed mask/material and a style byte.
/// Following records store a trapezoid or image and a distance to that header.
/// Translatable bands retain six whole-pixel terms alongside the residuals.
pub const CANVAS_BAND_STRIDE: u32 = 40;
/// Device-space bands store the six final floating point coordinates directly.
pub const DEVICE_BAND_STRIDE: u32 = 28;
/// The high bit distinguishes headers from distances (six vertices per record).
pub(super) const STYLE_ORIGINAL: u8 = 0x80;
pub(super) const STYLE_TINT: u8 = 0x81;
pub(super) const STYLE_HIDDEN: u8 = 0xff;

pub(super) const fn canvas_stride(translatable: bool) -> u32 {
    if translatable {
        CANVAS_BAND_STRIDE
    } else {
        DEVICE_BAND_STRIDE
    }
}

/// The vertex shader expands a band into two triangles.
pub const BAND_VERTICES: u32 = 6;

/// Four x coordinates, two y coordinates and a 24-bit clip ID.
pub const COVERAGE_BAND_STRIDE: u32 = 28;

/// `DrawUniforms` byte 크기.
pub const DRAW_UNIFORMS_SIZE: u32 = 32;

/// `BlurUniforms` byte 크기.
pub const BLUR_UNIFORMS_SIZE: u32 = 48;

/// uniform 범위 offset 정렬(byte).
pub const UNIFORM_ALIGNMENT: u64 = 16;

/// `DrawUniforms.mode`: mask 없음.
pub const MODE_PLAIN: f32 = 0.0;

/// `DrawUniforms.mode`: texture slot 1 coverage mask를 곱함.
pub const MODE_MASKED: f32 = 1.0;

/// Enable hide and recolor marks on a stationary canvas stream.
pub const MODE_CANVAS_STYLE: f32 = 1.0;

/// Round a single texture sample to the precision of a transparent RGBA16Float layer.
pub const MODE_LAYER_SAMPLE: f32 = 2.0;

/// 기본 clip z(depth 미사용 pass).
pub const DEFAULT_DEPTH: f32 = 0.5;

fn push(out: &mut Vec<u8>, values: &[f32]) {
    for value in values {
        out.extend_from_slice(&value.to_le_bytes());
    }
}

/// `SolidVertex` 하나를 덧붙입니다.
#[inline]
pub fn push_solid_vertex(out: &mut Vec<u8>, [x, y]: [f32; 2], [r, g, b, a]: [f32; 4]) {
    out.extend_from_slice([x, y, r, g, b, a].map(f32::to_le_bytes).as_flattened());
}

/// `TexturedVertex` 하나를 덧붙입니다.
#[inline]
pub fn push_textured_vertex(out: &mut Vec<u8>, [x, y]: [f32; 2], [u, v]: [f32; 2]) {
    out.extend_from_slice([x, y, u, v].map(f32::to_le_bytes).as_flattened());
}

/// `DrawUniforms` byte.
pub fn draw_uniforms(tint: [f32; 4], depth: f32, mode: f32, param: [f32; 2]) -> Vec<u8> {
    let mut out = Vec::with_capacity(DRAW_UNIFORMS_SIZE as usize);
    push(&mut out, &tint);
    push(&mut out, &[depth, mode, param[0], param[1]]);
    out
}

/// `BlurUniforms` byte.
pub fn blur_uniforms(
    tint: [f32; 4],
    sigma: f32,
    direction: [f32; 2],
    source_alpha: bool,
) -> Vec<u8> {
    let mut out = Vec::with_capacity(BLUR_UNIFORMS_SIZE as usize);
    push(&mut out, &tint);
    push(
        &mut out,
        &[DEFAULT_DEPTH, sigma, direction[0], direction[1]],
    );
    push(
        &mut out,
        &[f32::from(u8::from(source_alpha)), 0.0, 0.0, 0.0],
    );
    out
}
