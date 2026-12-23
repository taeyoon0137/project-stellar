//! Path point 편집 command (XII.10.28, ADR-0079).
//!
//! [`EditPathPoint`]는 Path node 하나에 [`PathEdit`] 연산 하나를 적용합니다. 연산은 closed enum이며 point·
//! handle을 StableId로 가리킵니다. 편집하지 않은 point·handle의 id와 handle mode는 그대로입니다(point 삽입
//! 뒤에도 기존 point id 유지). 연산 의미는 문서 모델의 [`IdentifiedPath::edited`]가 정합니다.
//!
//! 역은 원래 node 레코드를 되돌리는 [`RestoreNodeRecords`]입니다. 지운 point·handle의 id와 좌표, 합쳐진
//! segment 모양을 정확히 되살리기 위해서입니다.

use stellar_core_types::ids::StableId;
use stellar_core_types::value::{FiniteF32, Vec2};
use stellar_document::model::DocumentModel;
use stellar_document::path::{
    HandleMode, IdentifiedPath, PathEdit, PathError, PathHandleId, PathPointId,
};
use stellar_document::records::NodePayload;

use crate::codec::{CommandCodecError, Reader, Writer};
use crate::command::CommandError;
use crate::convert::RestoreNodeRecords;
use crate::edit::EditContext;

/// Path node 하나의 point 편집.
#[derive(Debug, Clone, PartialEq)]
pub struct EditPathPoint {
    /// 대상 Path node.
    pub node: StableId,
    /// 편집 연산.
    pub edit: PathEdit,
}

fn path_error(error: PathError) -> CommandError {
    match error {
        PathError::UnknownElement { id } => CommandError::UnknownNode { id },
        PathError::DuplicateId { id } => CommandError::DuplicateId { id },
        PathError::InvalidEdit { reason } => CommandError::InvalidRequest { reason },
        PathError::NonFinite => CommandError::InvalidRequest {
            reason: "path 편집 결과 좌표가 유한하지 않습니다",
        },
        _ => CommandError::InvalidRequest {
            reason: "path 편집 결과가 유효하지 않습니다",
        },
    }
}

impl EditPathPoint {
    fn source<'a>(&self, model: &'a DocumentModel) -> Result<&'a IdentifiedPath, CommandError> {
        match model.payload(self.node) {
            Some(NodePayload::Path(path)) => Ok(path),
            None => Err(CommandError::UnknownNode { id: self.node }),
            Some(_) => Err(CommandError::InvalidRequest {
                reason: "point 편집은 Path node에서만 할 수 있습니다",
            }),
        }
    }

    /// 새로 만드는 point·handle id.
    fn new_ids(&self) -> Vec<StableId> {
        match self.edit {
            PathEdit::InsertPoint { point, handles, .. } => {
                let mut ids = vec![point.0];
                if let Some((left, right)) = handles {
                    ids.extend([left.0, right.0]);
                }
                ids
            }
            _ => Vec::new(),
        }
    }

    fn result(&self, model: &DocumentModel) -> Result<IdentifiedPath, CommandError> {
        let path = self.source(model)?;
        for id in self.new_ids() {
            if id == StableId::NIL {
                return Err(CommandError::NilId);
            }
            if model.contains_persistent_id(id) {
                return Err(CommandError::DuplicateId { id });
            }
        }
        path.edited(&self.edit).map_err(path_error)
    }

    pub(crate) fn validate(&self, model: &DocumentModel) -> Result<(), CommandError> {
        self.result(model).map(|_| ())
    }

    pub(crate) fn invert(&self, model: &DocumentModel) -> Result<RestoreNodeRecords, CommandError> {
        let record = model
            .record(self.node)
            .ok_or(CommandError::UnknownNode { id: self.node })?;
        Ok(RestoreNodeRecords {
            records: vec![record],
        })
    }

    pub(crate) fn apply(&self, ctx: &mut EditContext<'_>) -> Result<(), CommandError> {
        let path = self.result(ctx.model())?;
        ctx.set_payload(self.node, NodePayload::Path(path))?;
        ctx.changes().structure(self.node);
        Ok(())
    }

    pub(crate) fn encode_into(&self, out: &mut Writer) {
        out.id(self.node);
        let vec2 = |out: &mut Writer, v: Vec2| {
            out.f32(v.x());
            out.f32(v.y());
        };
        match self.edit {
            PathEdit::InsertPoint {
                segment,
                t,
                point,
                handles,
            } => {
                out.u8(TAG_INSERT);
                out.id(segment.0);
                out.f32(t.get());
                out.id(point.0);
                match handles {
                    None => out.u8(0),
                    Some((left, right)) => {
                        out.u8(1);
                        out.id(left.0);
                        out.id(right.0);
                    }
                }
            }
            PathEdit::MovePoint { point, to } => {
                out.u8(TAG_MOVE_POINT);
                out.id(point.0);
                vec2(out, to);
            }
            PathEdit::DeletePoint { point } => {
                out.u8(TAG_DELETE);
                out.id(point.0);
            }
            PathEdit::MoveHandle { handle, to } => {
                out.u8(TAG_MOVE_HANDLE);
                out.id(handle.0);
                vec2(out, to);
            }
            PathEdit::SetHandleMode { point, mode } => {
                out.u8(TAG_HANDLE_MODE);
                out.id(point.0);
                out.u8(mode as u8);
            }
            PathEdit::CloseSubpath { start } => {
                out.u8(TAG_CLOSE);
                out.id(start.0);
            }
            PathEdit::OpenSubpath { start } => {
                out.u8(TAG_OPEN);
                out.id(start.0);
            }
        }
    }

    pub(crate) fn decode_from(input: &mut Reader<'_>) -> Result<EditPathPoint, CommandCodecError> {
        let node = input.id()?;
        let vec2 = |input: &mut Reader<'_>| -> Result<Vec2, CommandCodecError> {
            Vec2::new(input.f32()?, input.f32()?).map_err(|_| CommandCodecError::Malformed {
                reason: "유한하지 않은 좌표",
            })
        };
        let edit = match input.u8()? {
            TAG_INSERT => PathEdit::InsertPoint {
                segment: PathPointId(input.id()?),
                t: FiniteF32::new(input.f32()?).map_err(|_| CommandCodecError::Malformed {
                    reason: "유한하지 않은 t",
                })?,
                point: PathPointId(input.id()?),
                handles: if input.bool()? {
                    Some((PathHandleId(input.id()?), PathHandleId(input.id()?)))
                } else {
                    None
                },
            },
            TAG_MOVE_POINT => PathEdit::MovePoint {
                point: PathPointId(input.id()?),
                to: vec2(input)?,
            },
            TAG_DELETE => PathEdit::DeletePoint {
                point: PathPointId(input.id()?),
            },
            TAG_MOVE_HANDLE => PathEdit::MoveHandle {
                handle: PathHandleId(input.id()?),
                to: vec2(input)?,
            },
            TAG_HANDLE_MODE => PathEdit::SetHandleMode {
                point: PathPointId(input.id()?),
                mode: HandleMode::from_tag(input.u8()?).ok_or(CommandCodecError::Malformed {
                    reason: "알 수 없는 handle mode",
                })?,
            },
            TAG_CLOSE => PathEdit::CloseSubpath {
                start: PathPointId(input.id()?),
            },
            TAG_OPEN => PathEdit::OpenSubpath {
                start: PathPointId(input.id()?),
            },
            _ => {
                return Err(CommandCodecError::Malformed {
                    reason: "알 수 없는 path 편집 tag",
                })
            }
        };
        Ok(EditPathPoint { node, edit })
    }
}

// 연산 tag. command 직렬화 계약이라 바꾸거나 재사용하지 않습니다.
const TAG_INSERT: u8 = 1;
const TAG_MOVE_POINT: u8 = 2;
const TAG_DELETE: u8 = 3;
const TAG_MOVE_HANDLE: u8 = 4;
const TAG_HANDLE_MODE: u8 = 5;
const TAG_CLOSE: u8 = 6;
const TAG_OPEN: u8 = 7;
