//! transaction guard (VII.1.5).
//!
//! [`TransactionGuard`]는 [`EditContext`]를 소유하는 RAII guard입니다. 명시적으로
//! [`TransactionGuard::commit`]하지 않고 끝나면 — 오류로 인한 조기 반환이든 unwind든 —
//! journal을 역순으로 재생해 변경 전 의미 상태로 되돌립니다.
//!
//! 되돌리기는 **전체 문서 복제 없이** 바뀐 부분의 역 primitive만으로 수행합니다
//! ([`EditContext`]의 journal). 비용은 문서 크기가 아니라 실행한 primitive 수에 비례합니다.

use stellar_document::model::DocumentModel;

use crate::change::ChangeRecorder;
use crate::edit::{EditContext, RollbackError};

/// 모델 변경을 원자적으로 묶는 guard.
#[derive(Debug)]
pub struct TransactionGuard<'a> {
    ctx: Option<EditContext<'a>>,
}

impl<'a> TransactionGuard<'a> {
    /// 모델 위에서 guard를 엽니다.
    pub fn begin(model: &'a mut DocumentModel) -> TransactionGuard<'a> {
        TransactionGuard {
            ctx: Some(EditContext::new(model)),
        }
    }

    /// 변경 창구. guard가 끝난 뒤에는 호출할 수 없습니다(소비 메서드만 끝냅니다).
    pub fn ctx(&mut self) -> &mut EditContext<'a> {
        // ctx는 commit/rollback(self 소비)에서만 비워지므로 살아 있는 guard에서는 항상 있습니다.
        self.ctx
            .as_mut()
            .expect("TransactionGuard는 commit/rollback 전까지 context를 보유합니다")
    }

    /// 성공을 확정하고 변경 기록을 반환합니다.
    pub fn commit(mut self) -> ChangeRecorder {
        self.ctx.take().map(EditContext::commit).unwrap_or_default()
    }

    /// 변경 전 상태로 되돌립니다.
    pub fn rollback(mut self) -> Result<(), RollbackError> {
        match self.ctx.take() {
            Some(mut ctx) => ctx.rollback(),
            None => Ok(()),
        }
    }
}

impl Drop for TransactionGuard<'_> {
    fn drop(&mut self) {
        if let Some(mut ctx) = self.ctx.take() {
            // drop 경로에는 오류를 돌려줄 곳이 없습니다. 재생 실패는 내부 불일치 신호이므로
            // 테스트 빌드에서만 즉시 드러냅니다.
            let result = ctx.rollback();
            debug_assert!(result.is_ok(), "guard drop rollback 실패: {result:?}");
        }
    }
}
