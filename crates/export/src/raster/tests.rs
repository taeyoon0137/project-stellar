//! offscreen target 테스트 (XX.2.1).
//!
//! 크기·배율 fixture, coverage·합성·clip·stroke 정렬·이미지·text·selection·미지원 기능·취소를 CPU target으로 검사합니다.
//! 같은 helper를 PNG 테스트([`crate::png`])가 씁니다.

use std::collections::HashMap;
use std::sync::Arc;

use stellar_core_types::color::Color;
use stellar_core_types::reference::AssetRef;
use stellar_core_types::revision::DocumentRevision;
use stellar_core_types::value::Size2;
use stellar_scene::builder::{FrameClipInput, FrameInput, NodeInput, SceneBuilder, SceneScope};
use stellar_scene::geometry::{PathCommand, PathGeometry};
use stellar_scene::handle::SnapshotHandle;
use stellar_scene::node::{CornerRadii, SceneNode, TextLayoutKey};
use stellar_scene::revision::SceneRevisionMap;

use crate::capture::{
    AssetRevision, EncodedImage, ExportAssetSource, ExportCapture, FontRevision, ImageMedia,
    ResourcePins, SceneSource,
};
use crate::request::{
    ExportBackground, ExportFormat, ExportRequest, ExportScale, ExportSource, OutputPath,
};
use crate::test_fixtures as fx;
use crate::text::{
    ExportFontFace, ExportTextSource, FontFileHash, GlyphOutline, GlyphOutlineError,
    GlyphOutlineKey, GlyphRun, GlyphVariations, PlacedGlyph, RunSize, TextGlyphLayout,
};

pub(crate) const PINS: ResourcePins = ResourcePins {
    fonts: FontRevision(1),
    assets: AssetRevision(3),
};

pub(crate) const FONT: ExportFontFace =
    ExportFontFace::new(FontFileHash::from_sha256_digest([0xA1; 32]), 0);

pub(crate) const LAYOUT: TextLayoutKey = TextLayoutKey::from_bytes([0x51; 16]);

/// 고정 revision의 asset.
#[derive(Default)]
pub(crate) struct Assets(pub(crate) HashMap<AssetRef, EncodedImage>);

impl ExportAssetSource for Assets {
    fn encoded_image(&self, asset: AssetRef, revision: AssetRevision) -> Option<EncodedImage> {
        (revision == PINS.assets)
            .then(|| self.0.get(&asset).cloned())
            .flatten()
    }
}

/// glyph 1 = 0.6em × 0.7em 사각형(baseline 위), glyph 2 = outline 없음(bitmap).
#[derive(Default)]
pub(crate) struct Glyphs(pub(crate) HashMap<TextLayoutKey, Arc<TextGlyphLayout>>);

impl ExportTextSource for Glyphs {
    fn glyph_layout(
        &self,
        layout: TextLayoutKey,
        fonts: FontRevision,
    ) -> Option<Arc<TextGlyphLayout>> {
        (fonts == PINS.fonts)
            .then(|| self.0.get(&layout).cloned())
            .flatten()
    }

    fn glyph_outline(
        &self,
        key: &GlyphOutlineKey,
        _: FontRevision,
    ) -> Result<GlyphOutline, GlyphOutlineError> {
        if key.font != FONT {
            return Err(GlyphOutlineError::FontUnavailable);
        }
        let size = key.size.px();
        match key.glyph {
            1 => Ok(GlyphOutline::Path(
                PathGeometry::new(vec![
                    PathCommand::MoveTo(fx::p(0.0, -0.7 * size)),
                    PathCommand::LineTo(fx::p(0.6 * size, -0.7 * size)),
                    PathCommand::LineTo(fx::p(0.6 * size, 0.0)),
                    PathCommand::LineTo(fx::p(0.0, 0.0)),
                    PathCommand::Close,
                ])
                .unwrap(),
            )),
            2 => Ok(GlyphOutline::NoOutline),
            _ => Ok(GlyphOutline::Empty),
        }
    }
}

/// 한 run(10px, glyph 목록, 색)의 layout.
pub(crate) fn text_layout(glyphs: &[u32], fill: Option<Color>) -> TextGlyphLayout {
    TextGlyphLayout {
        runs: vec![GlyphRun {
            font: FONT,
            size: RunSize::from_px(10.0).unwrap(),
            variations: GlyphVariations::none(),
            fill,
            glyphs: glyphs
                .iter()
                .enumerate()
                .map(|(i, glyph)| PlacedGlyph {
                    glyph: *glyph,
                    x: (i as i32) * 8 * 64,
                    y: 8 * 64,
                })
                .collect(),
        }],
    }
}

pub(crate) fn srgb(r: f32, g: f32, b: f32, a: f32) -> Color {
    fx::srgb(r, g, b, a)
}

/// 요청(View 전체).
pub(crate) fn request(scale: f32, background: ExportBackground) -> ExportRequest {
    request_for(
        ExportSource::view(fx::view_id()).unwrap(),
        scale,
        background,
    )
}

pub(crate) fn request_for(
    source: ExportSource,
    scale: f32,
    background: ExportBackground,
) -> ExportRequest {
    ExportRequest::new(
        source,
        fx::profile(),
        ExportScale::new(scale).unwrap(),
        background,
        OutputPath::new("/tmp/stellar-export/out.png").unwrap(),
        ExportFormat::Png,
    )
    .unwrap()
}

pub(crate) fn capture_of(roots: Vec<Arc<SceneNode>>, request: ExportRequest) -> ExportCapture {
    let snapshot = SceneRevisionMap::new()
        .generate(DocumentRevision(1), roots)
        .unwrap();
    ExportCapture::new(
        request,
        SceneSource {
            view: fx::view_id(),
            target_profile: fx::profile(),
            snapshot: SnapshotHandle::new(snapshot),
        },
        PINS,
    )
    .unwrap()
}

/// 단색 사각형 Frame(배경만) 입력.
pub(crate) fn frame(id: u64, x: f32, y: f32, w: f32, h: f32, color: Color) -> FrameInput {
    FrameInput {
        node: NodeInput::new(fx::node_id(id), fx::translate(x, y)),
        size: Size2::new(w, h).unwrap(),
        corner_radii: CornerRadii::ZERO,
        background: Some(color),
        border: None,
        clip: FrameClipInput::None,
    }
}

/// 자식 없는 Frame을 scope에 넣습니다.
pub(crate) fn leaf_frame(builder: &mut SceneBuilder, scope: &mut SceneScope, input: &FrameInput) {
    let frame = builder.begin_frame(scope, input).unwrap();
    builder.finish_frame(scope, frame).unwrap();
}

/// root 하나(Frame `input`) 아래 자식을 `children`이 만드는 scene.
pub(crate) fn scene(
    input: &FrameInput,
    children: impl FnOnce(&mut SceneBuilder, &mut SceneScope),
) -> Vec<Arc<SceneNode>> {
    let mut builder = SceneBuilder::new();
    let mut root = builder.root_scope();
    let mut frame = builder.begin_frame(&root, input).unwrap();
    children(&mut builder, frame.scope_mut());
    builder.finish_frame(&mut root, frame).unwrap();
    builder.finish(root)
}

/// 2×2 PNG(왼쪽 위 빨강, 오른쪽 위 초록, 왼쪽 아래 파랑, 오른쪽 아래 반투명 흰색). 참조 구현(Python zlib + 손 PNG
/// writer)이 만든 bytes입니다.
const QUAD_PNG: &[u8] = &[
    0x89, 0x50, 0x4E, 0x47, 0x0D, 0x0A, 0x1A, 0x0A, 0x00, 0x00, 0x00, 0x0D, 0x49, 0x48, 0x44, 0x52,
    0x00, 0x00, 0x00, 0x02, 0x00, 0x00, 0x00, 0x02, 0x08, 0x06, 0x00, 0x00, 0x00, 0x72, 0xB6, 0x0D,
    0x24, 0x00, 0x00, 0x00, 0x13, 0x49, 0x44, 0x41, 0x54, 0x78, 0xDA, 0x63, 0xF8, 0xCF, 0xC0, 0xF0,
    0x1F, 0x0C, 0x81, 0x34, 0x08, 0x34, 0x00, 0x00, 0x49, 0x49, 0x09, 0x78, 0x9C, 0x51, 0x17, 0x92,
    0x00, 0x00, 0x00, 0x00, 0x49, 0x45, 0x4E, 0x44, 0xAE, 0x42, 0x60, 0x82,
];

pub(crate) fn quad_png() -> EncodedImage {
    EncodedImage::new(ImageMedia::Png, Arc::from(QUAD_PNG.to_vec()), 2, 2).unwrap()
}
