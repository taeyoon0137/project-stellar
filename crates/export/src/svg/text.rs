//! Text glyph run → outline path 변환 (XX.3.2).
//!
//! 아키텍처 §34 SVG 정책대로 모든 텍스트를 Path로 씁니다. `<text>`·`<tspan>` 요소, font 파일·`@font-face`,
//! SVG font(`<font>`·`<glyph>`)는 만들지 않습니다.
//!
//! - glyph마다 outline([`GlyphOutline::Path`], pen 원점 기준 px)을 pen 원점(1/64 px, layout 상자 좌상단 기준)과
//!   layout 상자 원점(`TextPrimitive::bounds`의 원점, node local)만큼 옮겨 node local 좌표 path로 만듭니다.
//!   크기·variation은 outline key에 이미 들어 있으므로 다시 scale하지 않습니다.
//! - 단 key 크기 상한을 넘는 run은 상한 크기 outline을
//!   [`RunSize::outline_scale`](crate::text::RunSize::outline_scale)배 합니다([`crate::text`] "큰 글자").
//!   상한 이하 run의 배율은 정확히 1이라 결과가 바뀌지 않습니다.
//! - 모든 run의 path를 순서대로 이은 [`TextOutlines::combined`] 하나만 만듭니다. 이것이 Text content의 칠하기
//!   기하이고, paint layer(Fill·Stroke modifier)는 이 기하를 run 색 **위**에 칠합니다(scene builder paint 순서 규칙).
//! - run([`RunOutline`])은 combined 안 command 범위만 가집니다(복제 없음). run 고유 색(`fill`)이 있으면 그 범위를
//!   그 색으로 칠합니다([`TextOutlines::run_geometry`]는 쓸 때만 잠깐 만드는 복사본).
//! - 메모리: command 목록은 Text 하나에 [`MAX_TEXT_OUTLINE_COMMANDS`]개까지입니다(호출자가 넘기는 상한과 별개인
//!   고정 상한). command 하나는 32 byte 이하라 목록은 64 MiB 이하이고, geometry로 옮기는 동안 복사본까지 최대 그
//!   2배입니다.
//! - 채우기 규칙은 non-zero입니다(OpenType outline). 서로 겹치는 glyph도 non-zero 합집합이 됩니다.
//! - 잉크 없는 glyph([`GlyphOutline::Empty`])는 건너뜁니다. outline이 없는 glyph([`GlyphOutline::NoOutline`],
//!   bitmap emoji 등)는 벡터로 쓸 수 없어 [`TextOutlineError::NoOutline`]으로 멈춥니다(조용히 빼지 않음).
//!
//! 같은 key의 outline 조회는 호출자가 cache합니다([`text_outlines`]의 `outline` 인자).

use std::fmt;
use std::ops::Range;

use stellar_core_types::color::Color;
use stellar_core_types::value::Vec2;
use stellar_scene::geometry::{PathCommand, PathGeometry};

use crate::text::{
    ExportFontFace, GlyphOutline, GlyphOutlineError, GlyphOutlineKey, TextGlyphLayout,
};

/// Text 하나의 outline path command 상한(메모리 기준 고정 상수, 2²¹).
///
/// 출력 크기 상한과 별개입니다. 출력 예산이 남아 있어도 command 목록이 이보다 커지면 멈춥니다.
pub const MAX_TEXT_OUTLINE_COMMANDS: usize = 1 << 21;

/// run 하나의 outline.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RunOutline {
    /// run 고유 색.
    pub fill: Option<Color>,
    /// [`TextOutlines::combined`] 안 이 run의 command 범위. 빈 범위거나 MoveTo로 시작합니다.
    pub commands: Range<usize>,
}

/// text layout 전체의 outline.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TextOutlines {
    /// run별 outline(그리는 순서). 잉크가 없는 run도 순서를 유지하려고 빈 범위로 둡니다.
    pub runs: Vec<RunOutline>,
    /// 모든 run의 outline(node local 좌표, paint layer 기하).
    pub combined: PathGeometry,
}

impl TextOutlines {
    /// run의 command(combined의 부분).
    pub fn run_commands(&self, run: &RunOutline) -> &[PathCommand] {
        &self.combined.commands()[run.commands.clone()]
    }

    /// run의 geometry(복사본). 쓸 때만 만들고 바로 버립니다.
    pub fn run_geometry(&self, run: &RunOutline) -> Result<PathGeometry, TextOutlineError> {
        geometry(self.run_commands(run).to_vec())
    }
}

/// outline 변환 오류.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TextOutlineError {
    /// glyph outline 조회 실패.
    Outline {
        /// 폰트 face.
        font: ExportFontFace,
        /// glyph 번호.
        glyph: u32,
        /// 원인.
        error: GlyphOutlineError,
    },
    /// outline이 없는 glyph(bitmap·color 전용)입니다.
    NoOutline {
        /// 폰트 face.
        font: ExportFontFace,
        /// glyph 번호.
        glyph: u32,
    },
    /// 좌표 계산 결과가 유한하지 않습니다.
    NonFinite,
    /// 이어 붙인 path가 subpath 규칙을 어깁니다(입력 outline 불변식 위반).
    InvalidPath,
    /// path command가 상한을 넘습니다.
    TooManyCommands {
        /// 상한.
        limit: usize,
    },
}

impl fmt::Display for TextOutlineError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            TextOutlineError::Outline { font, glyph, error } => {
                write!(f, "폰트 {font}의 glyph {glyph}: {error}")
            }
            TextOutlineError::NoOutline { font, glyph } => write!(
                f,
                "폰트 {font}의 glyph {glyph}는 outline이 없어 벡터로 쓸 수 없습니다"
            ),
            TextOutlineError::NonFinite => {
                f.write_str("glyph outline 좌표 계산 결과가 유한하지 않습니다")
            }
            TextOutlineError::InvalidPath => {
                f.write_str("glyph outline path가 subpath 규칙을 어깁니다")
            }
            TextOutlineError::TooManyCommands { limit } => {
                write!(f, "text outline path command가 {limit}개 상한을 넘습니다")
            }
        }
    }
}

impl std::error::Error for TextOutlineError {}

/// 1/64 px 정수를 px로 옮깁니다(|값| < 2²⁴이면 정확).
fn px(subpixels: i32) -> f32 {
    subpixels as f32 / 64.0
}

/// glyph 배치: outline 배율과 pen 원점 이동.
#[derive(Clone, Copy)]
struct Placement {
    scale: f32,
    dx: f32,
    dy: f32,
}

impl Placement {
    /// `p × scale + (dx, dy)`. `scale`이 1이면 곱셈이 정확해 이동만 한 값과 같습니다.
    fn apply(self, p: Vec2) -> Result<Vec2, TextOutlineError> {
        Vec2::new(p.x() * self.scale + self.dx, p.y() * self.scale + self.dy)
            .map_err(|_| TextOutlineError::NonFinite)
    }
}

/// `outline` command를 `placement`로 옮겨 `out`에 덧붙입니다.
fn push_placed(
    out: &mut Vec<PathCommand>,
    outline: &PathGeometry,
    placement: Placement,
    limit: usize,
) -> Result<(), TextOutlineError> {
    if out.len().saturating_add(outline.commands().len()) > limit {
        return Err(TextOutlineError::TooManyCommands { limit });
    }
    for command in outline.commands() {
        out.push(match *command {
            PathCommand::MoveTo(p) => PathCommand::MoveTo(placement.apply(p)?),
            PathCommand::LineTo(p) => PathCommand::LineTo(placement.apply(p)?),
            PathCommand::CubicTo { c1, c2, to } => PathCommand::CubicTo {
                c1: placement.apply(c1)?,
                c2: placement.apply(c2)?,
                to: placement.apply(to)?,
            },
            PathCommand::Close => PathCommand::Close,
        });
    }
    Ok(())
}

/// 이어 붙인 command를 geometry로 검증합니다. 각 outline이 이미 검증된 geometry(빈 것이거나 MoveTo로
/// 시작)라 실패하지 않지만, 실패를 조용히 빈 path로 바꾸지 않고 오류로 돌려줍니다.
fn geometry(commands: Vec<PathCommand>) -> Result<PathGeometry, TextOutlineError> {
    PathGeometry::new(commands).map_err(|_| TextOutlineError::InvalidPath)
}

/// glyph layout을 outline path로 바꿉니다.
///
/// `origin`은 layout 상자 좌상단(node local 좌표, `TextPrimitive::bounds`의 원점)입니다. `outline`은 key의
/// outline을 돌려줍니다(호출자 cache). `max_commands`는 combined path의 command 상한이며
/// [`MAX_TEXT_OUTLINE_COMMANDS`]보다 크면 그 값으로 줄입니다.
pub fn text_outlines(
    layout: &TextGlyphLayout,
    origin: Vec2,
    outline: &mut dyn FnMut(&GlyphOutlineKey) -> Result<GlyphOutline, GlyphOutlineError>,
    max_commands: usize,
) -> Result<TextOutlines, TextOutlineError> {
    let max_commands = max_commands.min(MAX_TEXT_OUTLINE_COMMANDS);
    let mut commands: Vec<PathCommand> = Vec::new();
    let mut runs = Vec::with_capacity(layout.runs.len());
    for run in &layout.runs {
        let scale = run.size.outline_scale();
        let start = commands.len();
        for placed in &run.glyphs {
            let key = run.key(placed.glyph);
            let glyph = outline(&key).map_err(|error| TextOutlineError::Outline {
                font: run.font,
                glyph: placed.glyph,
                error,
            })?;
            match glyph {
                GlyphOutline::Empty => {}
                GlyphOutline::Path(path) => {
                    let placement = Placement {
                        scale,
                        dx: origin.x() + px(placed.x),
                        dy: origin.y() + px(placed.y),
                    };
                    push_placed(&mut commands, &path, placement, max_commands)?;
                }
                GlyphOutline::NoOutline => {
                    return Err(TextOutlineError::NoOutline {
                        font: run.font,
                        glyph: placed.glyph,
                    });
                }
            }
        }
        runs.push(RunOutline {
            fill: run.fill,
            commands: start..commands.len(),
        });
    }
    Ok(TextOutlines {
        runs,
        combined: geometry(commands)?,
    })
}
