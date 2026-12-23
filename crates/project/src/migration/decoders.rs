//! schema version별 고정 payload decoder (IX.11.21).
//!
//! 현재 decoder(`FramePayload::decode` 등)는 version 없이 잉여 bytes를 거부하므로, 저장 형식이 바뀐 뒤에는
//! 현재 decoder로 옛 bytes를 읽을 수 없습니다. 그래서 migration step은 옛 version의 bytes를 이 모듈의 고정
//! 사본으로 읽어 그 version의 레코드로 만들고, 현재 레코드로 바꾸는 일은 step이 합니다.
//!
//! - schema 1 Frame은 [`FrameV1`] 고정 사본입니다. IX.11.9(transform 분리)·IX.11.10(border 4변)이 바꿀
//!   payload라 현재 타입과 독립된 레코드로 보관합니다.
//! - schema 1의 다른 payload는 현재 decoder와 bytes가 같아 현재 decoder로 읽고, golden bytes 테스트가 그
//!   동일성을 고정합니다. 현재 decoder가 바뀌어 golden이 깨지면 그 kind의 사본을 이 모듈에 둡니다.

use stellar_core_types::color::Color;
use stellar_core_types::ids::StableId;
use stellar_core_types::reference::NodeRef;
use stellar_core_types::value::{Size2, Transform2D};
use stellar_document::frame::{Border, Clipping, CornerRadius, FramePayload};
use stellar_document::node_kind::NodeKind;
use stellar_document::record_codec::decode_payload;
use stellar_document::records::NodePayload;

/// 고정 decoder 실패.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum FixedDecodeError {
    /// 이 schema의 decoder가 없습니다.
    UnknownSchema(u32),
    /// bytes 형식 오류.
    Malformed(String),
}

impl std::fmt::Display for FixedDecodeError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            FixedDecodeError::UnknownSchema(schema) => {
                write!(f, "schema {schema}의 고정 decoder가 없습니다")
            }
            FixedDecodeError::Malformed(reason) => write!(f, "옛 payload 형식 오류: {reason}"),
        }
    }
}

impl std::error::Error for FixedDecodeError {}

fn malformed(reason: impl Into<String>) -> FixedDecodeError {
    FixedDecodeError::Malformed(reason.into())
}

/// schema 1 Frame clipping.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ClippingV1 {
    /// tag 0.
    Disabled,
    /// tag 1.
    FrameBounds,
    /// tag 2 + 대상 StableId.
    Path(StableId),
}

/// schema 1 Frame payload 레코드. 필드 순서가 bytes 순서입니다.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct FrameV1 {
    /// width, height(비음수 유한).
    pub size: [f32; 2],
    /// a, b, c, d, tx, ty(유한).
    pub transform: [f32; 6],
    /// clipping.
    pub clipping: ClippingV1,
    /// 배경색.
    pub background: Option<Color>,
    /// 테두리 색과 두께.
    pub border: Option<(Color, f32)>,
    /// 모서리 반경 tl, tr, br, bl.
    pub corner_radius: [f32; 4],
    /// layout mode 참조.
    pub layout_mode: Option<StableId>,
}

struct Reader<'a> {
    input: &'a [u8],
    pos: usize,
}

impl<'a> Reader<'a> {
    fn take(&mut self, n: usize) -> Result<&'a [u8], FixedDecodeError> {
        if self.input.len() - self.pos < n {
            return Err(malformed("입력 부족"));
        }
        let slice = &self.input[self.pos..self.pos + n];
        self.pos += n;
        Ok(slice)
    }

    fn u8(&mut self) -> Result<u8, FixedDecodeError> {
        Ok(self.take(1)?[0])
    }

    fn f32(&mut self) -> Result<f32, FixedDecodeError> {
        let value = f32::from_le_bytes(self.take(4)?.try_into().expect("4바이트"));
        if !value.is_finite() {
            return Err(malformed("유한하지 않은 float"));
        }
        Ok(value)
    }

    fn id(&mut self) -> Result<StableId, FixedDecodeError> {
        Ok(StableId::from_bytes(
            self.take(16)?.try_into().expect("16바이트"),
        ))
    }

    fn color(&mut self) -> Result<Color, FixedDecodeError> {
        Color::from_bytes(self.take(Color::BYTE_LEN)?.try_into().expect("길이 고정"))
            .map_err(|_| malformed("색"))
    }

    fn flag(&mut self) -> Result<bool, FixedDecodeError> {
        match self.u8()? {
            0 => Ok(false),
            1 => Ok(true),
            _ => Err(malformed("flag")),
        }
    }
}

impl FrameV1 {
    /// schema 1 Frame bytes를 읽습니다. 잉여 bytes는 거부합니다.
    pub fn decode(bytes: &[u8]) -> Result<FrameV1, FixedDecodeError> {
        let mut reader = Reader {
            input: bytes,
            pos: 0,
        };
        let size = [reader.f32()?, reader.f32()?];
        let mut transform = [0.0; 6];
        for slot in &mut transform {
            *slot = reader.f32()?;
        }
        let clipping = match reader.u8()? {
            0 => ClippingV1::Disabled,
            1 => ClippingV1::FrameBounds,
            2 => ClippingV1::Path(reader.id()?),
            _ => return Err(malformed("알 수 없는 clipping tag")),
        };
        let background = if reader.flag()? {
            Some(reader.color()?)
        } else {
            None
        };
        let border = if reader.flag()? {
            Some((reader.color()?, reader.f32()?))
        } else {
            None
        };
        let mut corner_radius = [0.0; 4];
        for slot in &mut corner_radius {
            *slot = reader.f32()?;
        }
        let layout_mode = if reader.flag()? {
            Some(reader.id()?)
        } else {
            None
        };
        if reader.pos != bytes.len() {
            return Err(malformed("trailing bytes"));
        }
        Ok(FrameV1 {
            size,
            transform,
            clipping,
            background,
            border,
            corner_radius,
            layout_mode,
        })
    }

    /// 현재 Frame 레코드로 바꿉니다. 지금 제품 schema가 1이라 의미 변환이 없습니다.
    pub fn into_current(self) -> Result<FramePayload, FixedDecodeError> {
        let [width, height] = self.size;
        let [a, b, c, d, tx, ty] = self.transform;
        let [tl, tr, br, bl] = self.corner_radius;
        let error = |e: &dyn std::fmt::Display| malformed(e.to_string());
        Ok(FramePayload {
            size: Size2::new(width, height).map_err(|e| error(&e))?,
            transform: Transform2D::new(a, b, c, d, tx, ty).map_err(|e| error(&e))?,
            clipping: match self.clipping {
                ClippingV1::Disabled => Clipping::Disabled,
                ClippingV1::FrameBounds => Clipping::FrameBounds,
                ClippingV1::Path(id) => Clipping::Path(NodeRef::new(id)),
            },
            background: self.background,
            border: self
                .border
                .map(|(color, thickness)| Border::new(color, thickness))
                .transpose()
                .map_err(|e| error(&e))?,
            corner_radius: CornerRadius::new(tl, tr, br, bl).map_err(|e| error(&e))?,
            layout_mode: self.layout_mode,
        })
    }
}

/// `schema` generation에 저장된 `kind` payload bytes를 그 version의 고정 decoder로 읽어 현재 레코드로 돌려줍니다.
pub fn decode_node_payload(
    schema: u32,
    kind: NodeKind,
    bytes: &[u8],
) -> Result<NodePayload, FixedDecodeError> {
    match (schema, kind) {
        (1, NodeKind::Frame) => Ok(NodePayload::Frame(FrameV1::decode(bytes)?.into_current()?)),
        (1, kind) => decode_payload(kind, bytes).map_err(|e| malformed(e.to_string())),
        (schema, _) => Err(FixedDecodeError::UnknownSchema(schema)),
    }
}
