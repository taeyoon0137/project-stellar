//! 원본 삭제·편집 후에도 유지되는 subtree 스냅샷. 플랫폼 pasteboard 접근은 셸의 책임입니다.
use std::collections::BTreeSet;

use stellar_core_types::{
    clock::MonotonicClock,
    ids::{IdRemapTable, StableId, StableIdGenerator},
    order_key::OrderKey,
};
use stellar_document::{model::DocumentModel, modifier::ModifierStack};

use crate::{
    codec::{decode_command, encode_command, CommandCodecError},
    command::{Command, CommandError},
    duplicate::{remap_guides, remap_layout, remap_modifier_payload, remap_payload},
    kind::CommandKind,
    node_ops::{DeleteSubtree, InsertNode},
    tree::path_element_ids,
};

/// v1은 같은 문서의 subtree만 지원합니다. 다른 문서의 asset·Component 참조는 가져오지 않습니다.
#[derive(Debug, Clone)]
pub struct ClipboardSubtree {
    document: StableId,
    snapshot: InsertNode,
}

impl ClipboardSubtree {
    /// 문서를 변경하지 않고 subtree와 modifier, 명시 layout record, Frame 가이드·레이아웃 그리드 기록을 복사합니다.
    /// View root는 거부합니다.
    pub fn capture(model: &DocumentModel, root: StableId) -> Result<Self, CommandError> {
        Ok(Self {
            document: model.document_id(),
            snapshot: DeleteSubtree { root }.invert(model)?,
        })
    }

    /// 버전 header·출처 문서 ID·기존 canonical InsertNode codec을 사용합니다. layout record가 없으면 bytes는
    /// layout record 절이 생기기 전과 같습니다. 절이 있는 데이터를 절을 모르는 옛 앱이 읽으면 InsertNode
    /// decode가 trailing bytes로 거부합니다(조용히 잃지 않음).
    pub fn encode(&self) -> Vec<u8> {
        let mut bytes = b"STELLAR-CLIP\x01".to_vec();
        bytes.extend_from_slice(&self.document.to_bytes());
        bytes.extend(encode_command(&Command::InsertNode(self.snapshot.clone())));
        bytes
    }

    /// 플랫폼에서 읽은 데이터는 크기 제한 후 closed command codec으로 해석합니다.
    pub fn decode(bytes: &[u8]) -> Result<Self, CommandCodecError> {
        let malformed = || CommandCodecError::Malformed {
            reason: "지원하지 않는 subtree 클립보드 형식",
        };
        if bytes.len() > 16 * 1024 * 1024
            || bytes.len() < 29
            || !bytes.starts_with(b"STELLAR-CLIP\x01")
        {
            return Err(malformed());
        }
        let document = StableId::from_bytes(bytes[13..29].try_into().map_err(|_| malformed())?);
        let command = &bytes[29..];
        if !command.starts_with(&CommandKind::InsertNode.as_u16().to_le_bytes()) {
            return Err(malformed());
        }
        let Command::InsertNode(snapshot) = decode_command(command)? else {
            return Err(malformed());
        };
        if snapshot.nodes.is_empty() {
            return Err(malformed());
        }
        Ok(Self { document, snapshot })
    }

    /// 결정적 id 생성기로 [`ClipboardSubtree::plan_with`]를 부릅니다(테스트·fuzz용).
    pub fn plan<C: MonotonicClock>(
        &self,
        model: &DocumentModel,
        parent: StableId,
        order: OrderKey,
        generator: &mut StableIdGenerator,
        clock: &C,
    ) -> Result<InsertNode, CommandError> {
        self.plan_with(model, parent, order, &mut || generator.next_id(clock))
    }

    /// 모든 영속 ID를 `new_id`에서 받아 재발급하고 목적 부모·순서를 지정합니다. 제품 경로는 UUIDv7 생성기를
    /// 넘깁니다. 반환 command는 일반 history로 실행합니다. 창의 선택·잠금 및 View 경계 정책은 호출자가
    /// 검사해야 합니다.
    pub fn plan_with(
        &self,
        model: &DocumentModel,
        parent: StableId,
        order: OrderKey,
        new_id: &mut dyn FnMut() -> StableId,
    ) -> Result<InsertNode, CommandError> {
        if self.document != model.document_id() {
            return Err(CommandError::InvalidRequest {
                reason: "다른 문서에서 복사한 subtree는 아직 지원하지 않습니다",
            });
        }
        let mut ids = BTreeSet::new();
        let mut claim = |id| {
            if id == StableId::NIL {
                return Err(CommandError::NilId);
            }
            if !ids.insert(id) {
                return Err(CommandError::DuplicateId { id });
            }
            Ok(())
        };
        for node in &self.snapshot.nodes {
            claim(node.id)?;
            for id in path_element_ids(&node.payload) {
                claim(id)?;
            }
        }
        for stack in &self.snapshot.modifier_stacks {
            for entry in stack.entries() {
                claim(entry.id.stable_id())?;
            }
        }
        let mut table = IdRemapTable::new();
        for old in ids {
            table.insert(old, new_id());
        }
        let mut insert = self.snapshot.clone();
        for (index, node) in insert.nodes.iter_mut().enumerate() {
            node.id = table.remap(node.id);
            node.parent = if index == 0 {
                Some(parent)
            } else {
                node.parent.map(|id| table.remap(id))
            };
            if index == 0 {
                node.order_key = order.clone();
            }
            node.payload = remap_payload(&table, &node.payload)?;
        }
        for stack in &mut insert.modifier_stacks {
            let mut copy = ModifierStack::new(table.remap(stack.node));
            for entry in stack.entries() {
                let mut entry = entry.clone();
                entry.id =
                    stellar_document::modifier::ModifierId::new(table.remap(entry.id.stable_id()));
                entry.payload = remap_modifier_payload(&table, &entry.payload);
                copy.insert(entry).map_err(|error| CommandError::Modifier {
                    owner: copy.node,
                    error,
                })?;
            }
            *stack = copy;
        }
        // 명시 layout longhand(ADR-0086)는 값에 id가 없어 소유 node만 새 id로 옮깁니다.
        for layout in &mut insert.layout_records {
            *layout = remap_layout(&table, layout);
        }
        insert.layout_records.sort_by_key(|layout| layout.node);
        // 가이드 기록도 소유 Frame만 새 id로 옮깁니다(가이드 id는 Frame 안에서만 유일, ADR-0133 결정 4).
        for guides in &mut insert.node_guides {
            *guides = remap_guides(&table, guides)?;
        }
        insert.node_guides.sort_by_key(|guides| guides.owner());
        insert.validate(model)?;
        Ok(insert)
    }
}
