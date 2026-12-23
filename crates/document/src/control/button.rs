//! Button 계약 (IX.6.2).
//!
//! `Button = Frame + Action Semantic + Activate/Focus Contract`(기술 아키텍처 12.5).
//!
//! | field | id | 값 | 필수 |
//! |---|---|---|---|
//! | activate | 1 | semantic action(활성화 시 의미) | 예(없으면 진단) |
//! | focused | 2 | Boolean(상수·Property·상태) | 아니오 |
//! | disabled | 3 | Boolean(상수·Property·상태) | 아니오 |
//! | pressed | 4 | Boolean(상수·Property·상태) | 아니오 |
//!
//! 상호작용 계약은 focus 가능하고 `Activate`를 처리해야 합니다(아니면 진단).

use stellar_core_types::ids::StableId;
use stellar_expressions::types::ExpressionType;

use super::{
    ContractField, ContractIssue, ContractKind, ContractProblem, ContractScope, ContractValue,
    ControlContract, FieldChecker, InteractionContract, SemanticContract,
};
use crate::component::event::EventKind;
use crate::component::state_machine::SemanticActionId;

/// Button 계약 종류.
pub const BUTTON: ContractKind = ContractKind(0x0001);

/// Button field.
pub mod fields {
    use super::ContractField;

    /// 활성화 시 의미(semantic action).
    pub const ACTIVATE: ContractField = ContractField(1);
    /// focus 상태(Boolean).
    pub const FOCUSED: ContractField = ContractField(2);
    /// 비활성 상태(Boolean).
    pub const DISABLED: ContractField = ContractField(3);
    /// 눌림 상태(Boolean).
    pub const PRESSED: ContractField = ContractField(4);

    /// 알려진 field 전체.
    pub const ALL: [ContractField; 4] = [ACTIVATE, FOCUSED, DISABLED, PRESSED];
}

/// 기본 Button 계약: `activate` action, focus 가능, Activate·Focus·Blur 처리.
pub fn button_contract(activate: SemanticActionId) -> ControlContract {
    ControlContract::new(
        SemanticContract::new(BUTTON).with(fields::ACTIVATE, ContractValue::Action(activate)),
        InteractionContract::new(
            true,
            [EventKind::Activate, EventKind::Focus, EventKind::Blur],
        ),
    )
}

/// Button 계약을 검사합니다.
pub fn validate_button(
    frame: StableId,
    contract: &ControlContract,
    scope: &dyn ContractScope,
) -> Vec<ContractIssue> {
    let mut checker = FieldChecker::new(frame, contract, scope);
    if contract.kind() != BUTTON {
        checker.push(None, ContractProblem::UnknownKind);
        return checker.finish();
    }
    checker.action(fields::ACTIVATE, true);
    for field in [fields::FOCUSED, fields::DISABLED, fields::PRESSED] {
        checker.value(field, false, ExpressionType::Boolean, false);
    }
    checker.requires_focus();
    checker.requires_event(EventKind::Activate);
    checker.unknown_fields(&fields::ALL);
    checker.finish()
}
