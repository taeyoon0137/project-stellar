//! Scene primitive별 SVG 요소 표기 (XX.3.1).
//!
//! [`crate::svg::mapping`] 표의 vector row를 실제 요소 문자열로 씁니다. 각 함수는 요소 하나(또는
//! `<clipPath>`·image 묶음 하나)를 줄 단위(`\n` 끝)로 씁니다. 속성 순서는 고정입니다: 기하 →
//! 칠하기 → `transform` → `clip-path`.
//!
//! 이 모듈은 id를 만들지 않습니다. 호출자가 넘긴 id는 [`is_safe_id`]를 통과해야 하며, 아니면
//! [`SvgValueError::UnsafeId`]입니다.

use stellar_core_types::color::{Color, ColorSpace};
use stellar_core_types::value::{Rect, Transform2D};
use stellar_scene::bounds::{path_control_bounds, Aabb};
use stellar_scene::geometry::{FillRule, PathGeometry};
use stellar_scene::node::{
    CornerRadii, ImageCrop, ImageFit, ImagePrimitive, ImageSampling, SceneContent,
};
use stellar_scene::stack::Paint;
use stellar_scene::stack::{ClipShape, Opacity, StrokeAlign, StrokeCap, StrokeLayer};

use crate::capture::EncodedImage;
use crate::svg::format::{
    color_value, is_safe_id, path_data, push_base64, rounded_rect_path_data, transform_value,
    write_number, write_numbers, SvgValueError,
};

/// SVG로 그릴 기하.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum SvgGeometry<'a> {
    /// 직각 사각형(`<rect>`).
    Rect(Rect),
    /// 둥근 모서리 사각형(`<path>` 원호).
    RoundedRect(Rect, CornerRadii),
    /// path(`<path>`).
    Path(&'a PathGeometry, FillRule),
}

impl<'a> SvgGeometry<'a> {
    /// content의 칠하기 기하. Image는 배치 상자입니다. Text는 glyph outline이 text source에서 오므로
    /// `None`이고, writer가 outline 기하([`crate::svg::text`])를 넘깁니다.
    pub fn of_content(content: &'a SceneContent) -> Option<SvgGeometry<'a>> {
        match content {
            SceneContent::Rect(rect) => Some(if rect.radii.is_zero() {
                SvgGeometry::Rect(rect.rect)
            } else {
                SvgGeometry::RoundedRect(rect.rect, rect.radii)
            }),
            SceneContent::Path(path) => Some(SvgGeometry::Path(&path.geometry, path.fill_rule)),
            SceneContent::Text(_) => None,
            SceneContent::Image(image) => Some(SvgGeometry::Rect(image.bounds)),
        }
    }

    /// clip 기하와 clip world transform.
    pub fn of_clip(clip: &'a ClipShape) -> (SvgGeometry<'a>, Transform2D) {
        match clip {
            ClipShape::Rect {
                rect,
                radii,
                transform,
            } => (
                if radii.is_zero() {
                    SvgGeometry::Rect(*rect)
                } else {
                    SvgGeometry::RoundedRect(*rect, *radii)
                },
                *transform,
            ),
            ClipShape::Path {
                geometry,
                fill_rule,
                transform,
            } => (SvgGeometry::Path(geometry, *fill_rule), *transform),
        }
    }

    /// 아무것도 덮지 않는 빈 path면 참입니다.
    pub fn is_empty_path(&self) -> bool {
        matches!(self, SvgGeometry::Path(geometry, _) if geometry.is_empty())
    }

    fn is_even_odd(&self) -> bool {
        matches!(self, SvgGeometry::Path(_, FillRule::EvenOdd))
    }
}

fn attr(out: &mut String, name: &str, value: &str) {
    out.push(' ');
    out.push_str(name);
    out.push_str("=\"");
    out.push_str(value);
    out.push('"');
}

fn attr_number(out: &mut String, name: &str, value: f32) -> Result<(), SvgValueError> {
    out.push(' ');
    out.push_str(name);
    out.push_str("=\"");
    write_number(out, value)?;
    out.push('"');
    Ok(())
}

fn attr_url(out: &mut String, name: &str, id: &str) -> Result<(), SvgValueError> {
    if !is_safe_id(id) {
        return Err(SvgValueError::UnsafeId);
    }
    out.push(' ');
    out.push_str(name);
    out.push_str("=\"url(#");
    out.push_str(id);
    out.push_str(")\"");
    Ok(())
}

fn attr_id(out: &mut String, id: &str) -> Result<(), SvgValueError> {
    if !is_safe_id(id) {
        return Err(SvgValueError::UnsafeId);
    }
    attr(out, "id", id);
    Ok(())
}

fn attr_transform(out: &mut String, transform: &Transform2D) -> Result<(), SvgValueError> {
    if let Some(value) = transform_value(transform)? {
        attr(out, "transform", &value);
    }
    Ok(())
}

fn attr_rect(out: &mut String, rect: Rect) -> Result<(), SvgValueError> {
    attr_number(out, "x", rect.origin().x())?;
    attr_number(out, "y", rect.origin().y())?;
    attr_number(out, "width", rect.size().width())?;
    attr_number(out, "height", rect.size().height())
}

/// 요소 이름과 기하 속성까지 씁니다(`<rect x y width height` 또는 `<path d`).
fn open_shape(out: &mut String, geometry: &SvgGeometry<'_>) -> Result<(), SvgValueError> {
    match geometry {
        SvgGeometry::Rect(rect) => {
            out.push_str("<rect");
            attr_rect(out, *rect)
        }
        SvgGeometry::RoundedRect(rect, radii) => {
            out.push_str("<path");
            attr(out, "d", &rounded_rect_path_data(*rect, *radii)?);
            Ok(())
        }
        SvgGeometry::Path(path, _) => {
            out.push_str("<path");
            attr(out, "d", &path_data(path)?);
            Ok(())
        }
    }
}

fn attr_color(
    out: &mut String,
    paint_attr: &str,
    opacity_attr: &str,
    color: Color,
) -> Result<(), SvgValueError> {
    let value = color_value(color)?;
    attr(out, paint_attr, &value.paint);
    if let Some(opacity) = value.opacity {
        attr_number(out, opacity_attr, opacity)?;
    }
    Ok(())
}

/// 채우기 layer 하나. 빈 path는 아무것도 쓰지 않습니다.
pub fn write_fill(
    out: &mut String,
    geometry: &SvgGeometry<'_>,
    transform: &Transform2D,
    paint: Paint,
) -> Result<(), SvgValueError> {
    if geometry.is_empty_path() {
        return Ok(());
    }
    let mut element = String::new();
    open_shape(&mut element, geometry)?;
    match paint {
        Paint::Solid(color) => attr_color(&mut element, "fill", "fill-opacity", color)?,
    }
    if geometry.is_even_odd() {
        attr(&mut element, "fill-rule", "evenodd");
    }
    attr_transform(&mut element, transform)?;
    element.push_str("/>\n");
    out.push_str(&element);
    Ok(())
}

/// stroke를 geometry 경계 한쪽으로 자르는 수단.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StrokeMask<'a> {
    /// 자르지 않음(Center).
    None,
    /// 자기 기하 `<clipPath>` id(Inside, [`write_geometry_clip_def`]).
    InsideClip(&'a str),
    /// geometry 밖만 남기는 `<mask>` id(Outside, [`write_outside_mask_def`]).
    OutsideMask(&'a str),
}

/// stroke layer 하나. 빈 path는 아무것도 쓰지 않습니다.
///
/// Center는 [`StrokeMask::None`]이어야 합니다. Inside는 폭을 두 배로 그리고 자기 기하 clip으로 바깥 절반을,
/// Outside는 폭을 두 배로 그리고 geometry 밖 mask로 안쪽 절반을 자릅니다(XX.3.4). 정렬과 수단이 맞지 않으면
/// [`SvgValueError::Unrepresentable`]입니다.
pub fn write_stroke(
    out: &mut String,
    geometry: &SvgGeometry<'_>,
    transform: &Transform2D,
    stroke: &StrokeLayer,
    mask: StrokeMask<'_>,
) -> Result<(), SvgValueError> {
    let width = match (stroke.align(), mask) {
        (StrokeAlign::Center, StrokeMask::None) => stroke.width(),
        (StrokeAlign::Inside, StrokeMask::InsideClip(_))
        | (StrokeAlign::Outside, StrokeMask::OutsideMask(_)) => stroke.width() * 2.0,
        _ => return Err(SvgValueError::Unrepresentable),
    };
    if geometry.is_empty_path() {
        return Ok(());
    }
    let mut element = String::new();
    open_shape(&mut element, geometry)?;
    attr(&mut element, "fill", "none");
    match stroke.paint() {
        Paint::Solid(color) => attr_color(&mut element, "stroke", "stroke-opacity", color)?,
    }
    attr_number(&mut element, "stroke-width", width)?;
    match stroke.cap() {
        StrokeCap::Butt => {}
        StrokeCap::Round => attr(&mut element, "stroke-linecap", "round"),
        StrokeCap::Square => attr(&mut element, "stroke-linecap", "square"),
    }
    attr_transform(&mut element, transform)?;
    match mask {
        StrokeMask::None => {}
        StrokeMask::InsideClip(clip) => attr_url(&mut element, "clip-path", clip)?,
        StrokeMask::OutsideMask(id) => attr_url(&mut element, "mask", id)?,
    }
    element.push_str("/>\n");
    out.push_str(&element);
    Ok(())
}

/// geometry 기하의 node local 경계 상자(path는 control point 볼록 껍질 상자라 실제보다 넓을 수 있음).
fn local_bounds(geometry: &SvgGeometry<'_>) -> Option<Aabb> {
    match geometry {
        SvgGeometry::Rect(rect) | SvgGeometry::RoundedRect(rect, _) => Some(Aabb::from_rect(*rect)),
        SvgGeometry::Path(path, _) => path_control_bounds(path),
    }
}

/// Outside stroke용 mask 영역 여유(stroke 폭 배수).
///
/// SVG stroke는 폭 `2w`로 그리므로 중심선에서 `w`까지 퍼지고, miter join(SVG 기본 limit 4)은 중심선에서
/// `4 × 2w / 2 = 4w`까지 뻗습니다. 그래서 경계 상자를 `4w`만큼 넓히면 그린 stroke 전체가 mask 영역 안입니다.
pub const OUTSIDE_MASK_MARGIN: f32 = 4.0;

/// Outside stroke용 `<mask>`: 영역 전체 흰색 위에 geometry를 검은색(자기 채우기 규칙)으로 칠해 geometry 밖만
/// 남깁니다. 좌표는 참조 요소의 user space(그 요소의 `transform` 적용 전, node local)입니다. 흰색·검은색의
/// luminance는 색공간과 무관하게 1·0이라 mask 값은 정확합니다. 빈 path는 호출하지 않습니다.
pub fn write_outside_mask_def(
    out: &mut String,
    id: &str,
    geometry: &SvgGeometry<'_>,
    stroke_width: f32,
) -> Result<(), SvgValueError> {
    let bounds = local_bounds(geometry)
        .ok_or(SvgValueError::Unrepresentable)?
        .expanded(stroke_width * OUTSIDE_MASK_MARGIN);
    let region = [
        bounds.min_x(),
        bounds.min_y(),
        bounds.width(),
        bounds.height(),
    ];
    let mut element = String::from("<mask");
    attr_id(&mut element, id)?;
    attr(&mut element, "maskUnits", "userSpaceOnUse");
    let mut rect = String::from("<rect");
    for (name, value) in ["x", "y", "width", "height"].iter().zip(region) {
        attr_number(&mut element, name, value)?;
        attr_number(&mut rect, name, value)?;
    }
    element.push_str(">\n");
    attr_color(&mut rect, "fill", "fill-opacity", mask_gray(1.0)?)?;
    rect.push_str("/>\n");
    element.push_str(&rect);
    open_shape(&mut element, geometry)?;
    attr_color(&mut element, "fill", "fill-opacity", mask_gray(0.0)?)?;
    if geometry.is_even_odd() {
        attr(&mut element, "fill-rule", "evenodd");
    }
    element.push_str("/>\n</mask>\n");
    out.push_str(&element);
    Ok(())
}

/// mask 회색조 값(sRGB 불투명). 입력이 항상 유효해 실패하지 않습니다.
fn mask_gray(level: f32) -> Result<Color, SvgValueError> {
    Color::new(ColorSpace::Srgb, level, level, level, 1.0).map_err(|_| SvgValueError::NonFinite)
}

fn write_clip_body(
    out: &mut String,
    geometry: &SvgGeometry<'_>,
    transform: &Transform2D,
) -> Result<(), SvgValueError> {
    // 빈 path clip은 자식 없는 clipPath(모두 가림)입니다.
    if geometry.is_empty_path() {
        return Ok(());
    }
    open_shape(out, geometry)?;
    if geometry.is_even_odd() {
        attr(out, "clip-rule", "evenodd");
    }
    attr_transform(out, transform)?;
    out.push_str("/>\n");
    Ok(())
}

/// Inside stroke용 자기 기하 `<clipPath>`(node local 좌표, 참조 요소의 transform을 따름).
pub fn write_geometry_clip_def(
    out: &mut String,
    id: &str,
    geometry: &SvgGeometry<'_>,
) -> Result<(), SvgValueError> {
    let mut element = String::from("<clipPath");
    attr_id(&mut element, id)?;
    element.push_str(">\n");
    write_clip_body(&mut element, geometry, &Transform2D::identity())?;
    element.push_str("</clipPath>\n");
    out.push_str(&element);
    Ok(())
}

/// scene clip 하나의 `<clipPath>`(world 좌표). `parent`가 있으면 그 clip과 교집합입니다.
pub fn write_clip_def(
    out: &mut String,
    id: &str,
    clip: &ClipShape,
    parent: Option<&str>,
) -> Result<(), SvgValueError> {
    let (geometry, transform) = SvgGeometry::of_clip(clip);
    let mut element = String::from("<clipPath");
    attr_id(&mut element, id)?;
    if let Some(parent) = parent {
        attr_url(&mut element, "clip-path", parent)?;
    }
    element.push_str(">\n");
    write_clip_body(&mut element, &geometry, &transform)?;
    element.push_str("</clipPath>\n");
    out.push_str(&element);
    Ok(())
}

/// node 그룹을 엽니다. opacity 1은 생략합니다.
pub fn write_group_open(
    out: &mut String,
    id: &str,
    clip: Option<&str>,
    opacity: Opacity,
) -> Result<(), SvgValueError> {
    let mut element = String::from("<g");
    attr_id(&mut element, id)?;
    if let Some(clip) = clip {
        attr_url(&mut element, "clip-path", clip)?;
    }
    if opacity != Opacity::OPAQUE {
        attr_number(&mut element, "opacity", opacity.get())?;
    }
    element.push_str(">\n");
    out.push_str(&element);
    Ok(())
}

/// node 그룹을 닫습니다.
pub fn write_group_close(out: &mut String) {
    out.push_str("</g>\n");
}

/// 내보내기 영역 전체를 덮는 배경 사각형(world 좌표).
pub fn write_background(out: &mut String, bounds: Aabb, color: Color) -> Result<(), SvgValueError> {
    let mut element = String::from("<rect");
    attr_number(&mut element, "x", bounds.min_x())?;
    attr_number(&mut element, "y", bounds.min_y())?;
    attr_number(&mut element, "width", bounds.width())?;
    attr_number(&mut element, "height", bounds.height())?;
    attr_color(&mut element, "fill", "fill-opacity", color)?;
    element.push_str("/>\n");
    out.push_str(&element);
    Ok(())
}

/// 래스터 경계 PNG(XX.4.2). `rect`는 영역 pixel 상자의 world 상자 `[x, y, 너비, 높이]`이고 PNG pixel 하나가 내보내기
/// device pixel 하나에 대응하므로 비율을 바꾸지 않습니다.
pub fn write_raster_image(
    out: &mut String,
    rect: [f32; 4],
    encoded: &EncodedImage,
) -> Result<(), SvgValueError> {
    let mut element = String::from("<image");
    for (name, value) in ["x", "y", "width", "height"].iter().zip(rect) {
        attr_number(&mut element, name, value)?;
    }
    attr(&mut element, "preserveAspectRatio", "none");
    element.push_str(" href=\"data:");
    element.push_str(encoded.media().mime());
    element.push_str(";base64,");
    push_base64(&mut element, encoded.bytes());
    element.push_str("\"/>\n");
    out.push_str(&element);
    Ok(())
}

/// image content(픽셀). 칠하기 layer는 호출자가 이 뒤(위)에 씁니다.
///
/// 바깥 `<svg>`가 배치 상자이고 viewBox는 image pixel 좌표입니다. crop이 전체가 아니면 안쪽
/// `<svg>`가 crop 영역 밖 pixel을 자릅니다(Contain 여백·None 여백에 crop 밖이 보이지 않게).
/// 색공간 override는 표현할 수 없어(래스터화 대상) 이 함수가 반영하지 않습니다.
pub fn write_image(
    out: &mut String,
    image: &ImagePrimitive,
    transform: &Transform2D,
    encoded: &EncodedImage,
) -> Result<(), SvgValueError> {
    let width = encoded.pixel_width() as f32;
    let height = encoded.pixel_height() as f32;
    let (cx, cy, cw, ch) = image.crop.components();
    let (px, py, pw, ph) = (cx * width, cy * height, cw * width, ch * height);
    let bounds = image.bounds;
    let (bw, bh) = (bounds.size().width(), bounds.size().height());
    let (view_box, aspect) = match image.fit {
        ImageFit::Fill => ([px, py, pw, ph], "none"),
        ImageFit::Contain => ([px, py, pw, ph], "xMidYMid meet"),
        ImageFit::Cover => ([px, py, pw, ph], "xMidYMid slice"),
        ImageFit::None => (
            [px + pw / 2.0 - bw / 2.0, py + ph / 2.0 - bh / 2.0, bw, bh],
            "none",
        ),
    };
    let mut element = String::new();
    let transform_attr = transform_value(transform)?;
    if let Some(value) = &transform_attr {
        element.push_str("<g");
        attr(&mut element, "transform", value);
        element.push_str(">\n");
    }
    element.push_str("<svg");
    attr_rect(&mut element, bounds)?;
    element.push_str(" viewBox=\"");
    write_numbers(&mut element, &view_box)?;
    element.push('"');
    attr(&mut element, "preserveAspectRatio", aspect);
    attr(&mut element, "overflow", "hidden");
    element.push_str(">\n");
    let cropped = image.crop != ImageCrop::FULL;
    if cropped {
        element.push_str("<svg");
        attr_number(&mut element, "x", px)?;
        attr_number(&mut element, "y", py)?;
        attr_number(&mut element, "width", pw)?;
        attr_number(&mut element, "height", ph)?;
        element.push_str(" viewBox=\"");
        write_numbers(&mut element, &[px, py, pw, ph])?;
        element.push('"');
        attr(&mut element, "overflow", "hidden");
        element.push_str(">\n");
    }
    element.push_str("<image");
    attr_number(&mut element, "width", width)?;
    attr_number(&mut element, "height", height)?;
    attr(&mut element, "preserveAspectRatio", "none");
    match image.sampling {
        ImageSampling::Linear => {}
        ImageSampling::Nearest => attr(&mut element, "style", "image-rendering:pixelated"),
    }
    element.push_str(" href=\"data:");
    element.push_str(encoded.media().mime());
    element.push_str(";base64,");
    push_base64(&mut element, encoded.bytes());
    element.push_str("\"/>\n");
    if cropped {
        element.push_str("</svg>\n");
    }
    element.push_str("</svg>\n");
    if transform_attr.is_some() {
        element.push_str("</g>\n");
    }
    out.push_str(&element);
    Ok(())
}
