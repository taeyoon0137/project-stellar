//! 비교·논리·조건식 type rule (VIII.1.3).
//!
//! | 대상 | 규칙 | 결과 |
//! |---|---|---|
//! | `==`, `!=` | 왼쪽은 [`TypeClass::Equatable`](nullable 허용), 오른쪽은 왼쪽과 같은 값 타입(nullable 허용) | `Boolean` |
//! | `<`, `<=`, `>`, `>=` | 양쪽 모두 비-nullable이고 같은 [`TypeClass::Ordered`] 타입 | `Boolean` |
//! | `and`, `or` | 양쪽 모두 비-nullable `Boolean` | `Boolean` |
//! | `not` | 비-nullable `Boolean` | `Boolean` |
//! | `if c then a else b` | `c`는 비-nullable `Boolean`, `a`·`b`는 [`common_type`]이 있어야 함 | 공통 타입 |
//! | `match s { p0 => a0, … } else d` | `s`는 비-nullable [`TypeClass::Matchable`], 모든 `pᵢ`는 `s`와 같은 타입·서로 다른 값, arm 1개 이상, `a0…`·`d`는 공통 타입 | 공통 타입 |
//!
//! **명시적 공통 타입**([`common_type`])은 아래 두 경우만 등록합니다. 수치 승격·단위 변환 같은
//! 암묵 공통 타입은 없습니다.
//!
//! - `T`와 `T` → `T` (nullable 여부까지 같음)
//! - `T`와 `Optional<T>`(순서 무관) → `Optional<T>`
//!
//! 오류 위치: 비교·논리는 산술(VIII.1.2)과 같이 `Lhs`/`Rhs`, `if`는 조건이 틀리면 `Condition`,
//! branch가 맞지 않으면 뒤 branch(`Else`), `match`는 대상(`Scrutinee`), 틀린 pattern
//! (`Pattern(i)`), 앞선 arm들과 공통 타입이 없는 첫 arm(`Arm(i)`) 또는 기본 branch(`Default`)를
//! 보고합니다.

use std::collections::BTreeSet;
use std::fmt;

use stellar_core_types::typed_value::TypedValue;

use crate::rules::{Expectation, OperandPosition, TypeClass, TypeRuleError};
use crate::types::{ExpressionType, TypeSpec};

/// 비교 연산자 (VIII.1.3).
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum ComparisonOp {
    /// `==`.
    Equal,
    /// `!=`.
    NotEqual,
    /// `<`.
    Less,
    /// `<=`.
    LessEqual,
    /// `>`.
    Greater,
    /// `>=`.
    GreaterEqual,
}

impl ComparisonOp {
    /// 모든 비교 연산자(선언 순서).
    pub const ALL: [ComparisonOp; 6] = [
        ComparisonOp::Equal,
        ComparisonOp::NotEqual,
        ComparisonOp::Less,
        ComparisonOp::LessEqual,
        ComparisonOp::Greater,
        ComparisonOp::GreaterEqual,
    ];

    /// 동등 비교(`==`, `!=`)이면 `true`, 순서 비교이면 `false`.
    pub const fn is_equality(&self) -> bool {
        matches!(self, ComparisonOp::Equal | ComparisonOp::NotEqual)
    }

    /// 진단용 기호.
    pub const fn symbol(&self) -> &'static str {
        match self {
            ComparisonOp::Equal => "==",
            ComparisonOp::NotEqual => "!=",
            ComparisonOp::Less => "<",
            ComparisonOp::LessEqual => "<=",
            ComparisonOp::Greater => ">",
            ComparisonOp::GreaterEqual => ">=",
        }
    }
}

impl fmt::Display for ComparisonOp {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.symbol())
    }
}

/// 이항 논리 연산자 (VIII.1.3).
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum LogicalOp {
    /// 논리곱 `and`.
    And,
    /// 논리합 `or`.
    Or,
}

impl LogicalOp {
    /// 모든 논리 연산자.
    pub const ALL: [LogicalOp; 2] = [LogicalOp::And, LogicalOp::Or];

    /// 진단용 기호.
    pub const fn symbol(&self) -> &'static str {
        match self {
            LogicalOp::And => "and",
            LogicalOp::Or => "or",
        }
    }
}

impl fmt::Display for LogicalOp {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.symbol())
    }
}

const BOOLEAN: TypeSpec = TypeSpec::required(ExpressionType::Boolean);

/// 명시적 공통 타입 (VIII.1.3). 모듈 문서의 두 경우가 아니면 `None`입니다.
pub fn common_type(a: TypeSpec, b: TypeSpec) -> Option<TypeSpec> {
    if a == b {
        Some(a)
    } else if a.value_type() == b.value_type() {
        Some(a.to_optional())
    } else {
        None
    }
}

/// 비교식의 결과 타입을 검사합니다.
pub fn check_comparison(
    op: ComparisonOp,
    lhs: TypeSpec,
    rhs: TypeSpec,
) -> Result<TypeSpec, TypeRuleError> {
    if op.is_equality() {
        if !TypeClass::Equatable.contains(lhs.value_type()) {
            return Err(TypeRuleError::new(
                OperandPosition::Lhs,
                lhs,
                Expectation::Class(TypeClass::Equatable),
            ));
        }
        if rhs.value_type() != lhs.value_type() {
            return Err(TypeRuleError::one_of(
                OperandPosition::Rhs,
                rhs,
                vec![lhs.value_type()],
            ));
        }
        return Ok(BOOLEAN);
    }
    if lhs.is_optional() || !TypeClass::Ordered.contains(lhs.value_type()) {
        return Err(TypeRuleError::new(
            OperandPosition::Lhs,
            lhs,
            Expectation::Class(TypeClass::Ordered),
        ));
    }
    if rhs != TypeSpec::required(lhs.value_type()) {
        return Err(TypeRuleError::one_of(
            OperandPosition::Rhs,
            rhs,
            vec![lhs.value_type()],
        ));
    }
    Ok(BOOLEAN)
}

/// 이항 논리식의 결과 타입을 검사합니다. 연산자 종류와 무관하게 같은 규칙입니다.
pub fn check_logical(
    _op: LogicalOp,
    lhs: TypeSpec,
    rhs: TypeSpec,
) -> Result<TypeSpec, TypeRuleError> {
    require_boolean(OperandPosition::Lhs, lhs)?;
    require_boolean(OperandPosition::Rhs, rhs)?;
    Ok(BOOLEAN)
}

/// `not`의 결과 타입을 검사합니다.
pub fn check_not(operand: TypeSpec) -> Result<TypeSpec, TypeRuleError> {
    require_boolean(OperandPosition::Operand, operand)?;
    Ok(BOOLEAN)
}

/// `if`의 결과 타입을 검사합니다. 두 branch는 같거나 명시적 공통 타입이어야 합니다.
pub fn check_if(
    condition: TypeSpec,
    then_branch: TypeSpec,
    else_branch: TypeSpec,
) -> Result<TypeSpec, TypeRuleError> {
    require_boolean(OperandPosition::Condition, condition)?;
    common_type(then_branch, else_branch).ok_or(TypeRuleError::new(
        OperandPosition::Else,
        else_branch,
        Expectation::CommonWith(then_branch),
    ))
}

/// `match` arm 하나: pattern 값과 arm 값의 타입.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct MatchArmType<'a> {
    /// arm pattern(리터럴 값).
    pub pattern: &'a TypedValue,
    /// arm 값의 타입.
    pub value: TypeSpec,
}

/// `match`의 결과 타입을 검사합니다.
pub fn check_match(
    scrutinee: TypeSpec,
    arms: &[MatchArmType<'_>],
    default: TypeSpec,
) -> Result<TypeSpec, TypeRuleError> {
    if scrutinee.is_optional() || !TypeClass::Matchable.contains(scrutinee.value_type()) {
        return Err(TypeRuleError::new(
            OperandPosition::Scrutinee,
            scrutinee,
            Expectation::Class(TypeClass::Matchable),
        ));
    }
    if arms.is_empty() {
        return Err(TypeRuleError::new(
            OperandPosition::Scrutinee,
            scrutinee,
            Expectation::AtLeastOneArm,
        ));
    }
    let scrutinee_type = scrutinee.value_type();
    // 앞선 pattern 집합. arm 수에 대해 O(n log n)으로 중복을 찾습니다(이전 선형 재탐색은 arm 수의 제곱 —
    // XVI.6.4 fuzz stress에서 2만 arm 검사가 debug 19 s).
    let mut seen: BTreeSet<&TypedValue> = BTreeSet::new();
    for (index, arm) in arms.iter().enumerate() {
        let position = OperandPosition::Pattern(arm_index(index));
        let pattern_type = ExpressionType::of(arm.pattern);
        if pattern_type != scrutinee_type {
            return Err(TypeRuleError::one_of(
                position,
                TypeSpec::required(pattern_type),
                vec![scrutinee_type],
            ));
        }
        if !seen.insert(arm.pattern) {
            return Err(TypeRuleError::new(
                position,
                TypeSpec::required(pattern_type),
                Expectation::DistinctPattern,
            ));
        }
    }
    let mut result = arms[0].value;
    for (index, arm) in arms.iter().enumerate().skip(1) {
        result = common_type(result, arm.value).ok_or(TypeRuleError::new(
            OperandPosition::Arm(arm_index(index)),
            arm.value,
            Expectation::CommonWith(result),
        ))?;
    }
    common_type(result, default).ok_or(TypeRuleError::new(
        OperandPosition::Default,
        default,
        Expectation::CommonWith(result),
    ))
}

/// arm index를 위치 번호로 바꿉니다. `u16`을 넘는 arm 수는 AST 단계에서 거부되므로 포화합니다.
fn arm_index(index: usize) -> u16 {
    u16::try_from(index).unwrap_or(u16::MAX)
}

fn require_boolean(position: OperandPosition, found: TypeSpec) -> Result<(), TypeRuleError> {
    if found == BOOLEAN {
        Ok(())
    } else {
        Err(TypeRuleError::one_of(
            position,
            found,
            vec![ExpressionType::Boolean],
        ))
    }
}
