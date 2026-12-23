//! AssetRecord 참조 변경 command (XIII.5.5, ADR-0119 결정 9).
//!
//! `Update from Source`([`AssetStore::update_from_source`])가 돌려준 [`AssetRecordUpdate`]를 catalog에 적용하는 closed
//! enum command입니다. 문서 component command(IX.2.4 `PropertyOverrideCommand`)와 같은 계약을 따릅니다.
//!
//! - **validate**: 상태를 바꾸지 않습니다. AssetId가 catalog에 있고, 현재 record가 `previous`와 같고(같지 않으면 다른
//!   변경이 먼저 적용된 것), `next` content가 저장소에 실제로 있어야(이름·크기·재hash 확인, [`AssetStore::locate_content`])
//!   합니다. content가 없는 record로 바꾸면 이미지가 사라지므로 거부합니다.
//! - **apply**: 검증 뒤 record를 바꾸고 정확히 되돌리는 **inverse command**를 돌려줍니다(`previous`와 `next`를 바꾼 같은
//!   command). 이전 content 파일은 지우지 않습니다(undo 대상, GC는 참조가 끊긴 뒤, XIII.5.6).
//!
//! 원본이 없으면 `Update from Source`가 [`UpdateFromSourceOutcome::SourceUnavailable`]를 돌려주므로 command가 만들어지지
//! 않고 기존 asset이 그대로 남습니다.
//!
//! Phase VII command 계층(`stellar-commands` closed enum)과 창 history 연결은 그 crate의 등록 작업입니다. 이 enum이 그
//! 갈래의 apply/inverse 본체입니다.
//!
//! [`UpdateFromSourceOutcome::SourceUnavailable`]: crate::update_source::UpdateFromSourceOutcome::SourceUnavailable

use std::fmt;

use crate::catalog::{AssetCatalog, CatalogError};
use crate::store::{AssetStore, ImportError};
use crate::update_source::AssetRecordUpdate;

/// AssetRecord command.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum AssetRecordCommand {
    /// record를 `previous`에서 `next`로 바꿉니다(Update from Source 결과 또는 그 inverse).
    Update(AssetRecordUpdate),
}

/// command 실패.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum AssetCommandError {
    /// catalog 판정 실패(없는 AssetId, 현재 record가 `previous`와 다름).
    Catalog(CatalogError),
    /// `next` record의 content가 저장소에 없음.
    MissingContent,
    /// content 확인 실패.
    Store(ImportError),
}

impl fmt::Display for AssetCommandError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            AssetCommandError::Catalog(e) => write!(f, "{e}"),
            AssetCommandError::MissingContent => {
                f.write_str("바꿀 asset content가 저장소에 없습니다")
            }
            AssetCommandError::Store(e) => write!(f, "asset content 확인 실패: {e}"),
        }
    }
}

impl std::error::Error for AssetCommandError {}

impl AssetRecordCommand {
    /// undo 메뉴 이름.
    pub fn action_name(&self) -> &'static str {
        match self {
            AssetRecordCommand::Update(_) => "원본에서 업데이트",
        }
    }

    /// 적용 가능 여부를 검증합니다. 상태를 바꾸지 않습니다.
    pub fn validate(
        &self,
        catalog: &AssetCatalog,
        store: &AssetStore,
    ) -> Result<(), AssetCommandError> {
        let AssetRecordCommand::Update(update) = self;
        match catalog.get(&update.asset_id) {
            None => {
                return Err(AssetCommandError::Catalog(CatalogError::UnknownAssetId(
                    update.asset_id,
                )))
            }
            Some(current) if *current != update.previous => {
                return Err(AssetCommandError::Catalog(CatalogError::StaleUpdate(
                    update.asset_id,
                )))
            }
            Some(_) => {}
        }
        store
            .locate_content(&update.next.content_hash, update.next.size)
            .map_err(AssetCommandError::Store)?
            .ok_or(AssetCommandError::MissingContent)?;
        Ok(())
    }

    /// 검증 후 적용하고 inverse command를 돌려줍니다. 검증 실패 시 catalog는 바뀌지 않습니다.
    pub fn apply(
        &self,
        catalog: &mut AssetCatalog,
        store: &AssetStore,
    ) -> Result<AssetRecordCommand, AssetCommandError> {
        self.validate(catalog, store)?;
        let AssetRecordCommand::Update(update) = self;
        catalog
            .apply_update(update)
            .map_err(AssetCommandError::Catalog)?;
        Ok(AssetRecordCommand::Update(update.inverted()))
    }
}
