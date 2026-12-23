//! bytecode evaluator (VIII.4.1~VIII.4.5).
//!
//! 평가는 [`EvalLimits`]의 instruction budget, frame(공유 block 중첩) 깊이, operand stack 깊이, 보유 값 bytes
//! 안에서만 진행합니다(VIII.4.5). 한도를 넘는 비정상적으로 큰 표현식은 typed 오류로 종료하며 Rust stack을 쓰지
//! 않습니다.
//!
//! `if`·`match`·`and`·`or`는 compiler가 만든 jump로 short-circuit 실행합니다(VIII.4.3). 선택되지 않은 branch의
//! 명령·공유 block은 실행하지 않으므로 그 안의 오류도 발생하지 않습니다.
//!
//! [`Program`]을 operand stack과 명시적 frame stack으로 실행합니다. Rust 재귀를 쓰지 않으며, 공유 block은
//! 처음 [`Instr::Eval`]에서 한 번 평가한 뒤 결과를 캐시합니다. 값 의미는 [`crate::eval`]의 공용 함수를 써서
//! AST 기준 evaluator([`crate::ast_eval`])와 같은 결과를 냅니다.

use stellar_core_types::typed_value::TypedValue;

use crate::bytecode::{Instr, Program};
use crate::eval::{
    apply_binary, apply_unary, load_reference, truth, value_heap_bytes, BoundedStack, EvalError,
    EvalErrorKind, ReferenceValues,
};
use crate::function_eval::apply_function;

/// 평가 실행 기록.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct EvalTrace {
    /// 실행한 명령 수.
    pub instructions: u64,
    /// 실행한 block 수(공유 block 캐시 적중은 제외).
    pub block_runs: u64,
    /// operand stack의 최대 깊이. 항상 [`EvalLimits::max_stack_depth`] 이하입니다.
    pub peak_stack_depth: usize,
    /// stack과 공유 결과 캐시가 동시에 보유한 최대 값 bytes. 항상 [`EvalLimits::max_value_bytes`] 이하입니다.
    pub peak_value_bytes: usize,
}

/// 평가 자원 제한 (VIII.4.5).
///
/// evaluator는 Rust 재귀 없이 명시적 frame stack으로 실행하며, 아래 한도를 넘으면 typed 오류로 즉시 종료합니다.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct EvalLimits {
    /// 한 번의 평가에서 실행할 수 있는 최대 명령 수.
    pub instruction_budget: u64,
    /// 동시에 열 수 있는 최대 frame 수(root block 포함). 공유 block 중첩 깊이 제한입니다.
    pub max_call_depth: usize,
    /// operand stack 최대 깊이.
    pub max_stack_depth: usize,
    /// operand stack과 공유 결과 캐시가 함께 보유할 수 있는 값의 최대 heap bytes
    /// ([`value_heap_bytes`](crate::eval::value_heap_bytes) 합). 공유 문자열의 복제가 stack에 쌓이는 증폭을
    /// 막습니다. 진행 중인 함수 결과 하나([`MAX_STRING_BYTES`](crate::eval::MAX_STRING_BYTES) 이하)는 검사 직전에
    /// 잠시 더 존재할 수 있습니다.
    pub max_value_bytes: usize,
}

impl EvalLimits {
    /// 기본 한도: 명령 1,000,000개, frame 256개, operand 65,536개, 값 16 MiB(문자열 결과 상한의 16배).
    pub const DEFAULT: EvalLimits = EvalLimits {
        instruction_budget: 1_000_000,
        max_call_depth: 256,
        max_stack_depth: 65_536,
        max_value_bytes: 16 * crate::eval::MAX_STRING_BYTES,
    };
}

impl Default for EvalLimits {
    fn default() -> EvalLimits {
        EvalLimits::DEFAULT
    }
}

struct Frame {
    block: usize,
    pc: usize,
}

impl Program {
    /// 기본 한도([`EvalLimits::DEFAULT`])로 program을 평가합니다.
    pub fn evaluate(&self, values: &dyn ReferenceValues) -> Result<Option<TypedValue>, EvalError> {
        self.evaluate_traced(values).map(|(value, _)| value)
    }

    /// 기본 한도로 평가하고 실행 기록을 함께 돌려줍니다.
    pub fn evaluate_traced(
        &self,
        values: &dyn ReferenceValues,
    ) -> Result<(Option<TypedValue>, EvalTrace), EvalError> {
        self.evaluate_with_limits(values, EvalLimits::DEFAULT)
    }

    /// 주어진 한도로 평가하고 실행 기록을 함께 돌려줍니다(VIII.4.5).
    ///
    /// operand stack 깊이와 값 bytes는 push 전에 검사하므로 stack은 어떤 순간에도 `max_stack_depth`개를 넘지 않고,
    /// stack·공유 결과 캐시가 보유한 값은 `max_value_bytes`를 넘지 않습니다.
    pub fn evaluate_with_limits(
        &self,
        values: &dyn ReferenceValues,
        limits: EvalLimits,
    ) -> Result<(Option<TypedValue>, EvalTrace), EvalError> {
        let mut trace = EvalTrace::default();
        let mut stack = BoundedStack::new(limits.max_stack_depth, limits.max_value_bytes);
        let mut cache: Vec<Option<Option<TypedValue>>> = vec![None; self.blocks().len()];
        let mut frames = vec![Frame { block: 0, pc: 0 }];
        trace.block_runs = 1;
        let malformed = |node| EvalError::new(node, EvalErrorKind::MalformedProgram);
        loop {
            let Some(frame) = frames.last_mut() else {
                return Err(malformed(None));
            };
            let block = self
                .blocks()
                .get(frame.block)
                .ok_or_else(|| malformed(None))?;
            let instr = *block.code().get(frame.pc).ok_or_else(|| malformed(None))?;
            let node = block.sources().get(frame.pc).copied();
            if trace.instructions >= limits.instruction_budget {
                return Err(EvalError::new(
                    node,
                    EvalErrorKind::InstructionBudgetExceeded {
                        budget: limits.instruction_budget,
                    },
                ));
            }
            frame.pc += 1;
            trace.instructions += 1;
            let fail = |kind| EvalError::new(node, kind);
            match instr {
                Instr::Const(index) => {
                    let value = self
                        .constants()
                        .get(index as usize)
                        .ok_or_else(|| malformed(node))?;
                    stack.push_clone(value).map_err(fail)?;
                }
                Instr::LoadRef(index) => {
                    let (target, expected) = self
                        .references()
                        .get(index as usize)
                        .ok_or_else(|| malformed(node))?;
                    let value = load_reference(target, *expected, values).map_err(fail)?;
                    stack.push(value).map_err(fail)?;
                }
                Instr::Eval(index) => {
                    let slot = cache.get(index as usize).ok_or_else(|| malformed(node))?;
                    match slot {
                        Some(value) => stack.push_clone(value).map_err(fail)?,
                        None => {
                            if frames.len() >= limits.max_call_depth {
                                return Err(fail(EvalErrorKind::CallDepthExceeded {
                                    limit: limits.max_call_depth,
                                }));
                            }
                            trace.block_runs += 1;
                            frames.push(Frame {
                                block: index as usize,
                                pc: 0,
                            });
                        }
                    }
                }
                Instr::JumpIfFalse(target) => {
                    let condition = stack.pop().ok_or_else(|| malformed(node))?;
                    if !truth(&condition).map_err(fail)? {
                        frame.pc = target as usize;
                    }
                }
                Instr::Jump(target) => frame.pc = target as usize,
                Instr::MatchCase { pattern, miss } => {
                    let pattern = self
                        .constants()
                        .get(pattern as usize)
                        .ok_or_else(|| malformed(node))?;
                    let scrutinee = stack.last().ok_or_else(|| malformed(node))?;
                    if scrutinee.is_some() && scrutinee == pattern {
                        stack.pop();
                    } else {
                        frame.pc = miss as usize;
                    }
                }
                Instr::Pop => {
                    stack.pop().ok_or_else(|| malformed(node))?;
                }
                Instr::Unary(op) => {
                    let operand = stack.pop().ok_or_else(|| malformed(node))?;
                    stack
                        .push(apply_unary(op, &operand).map_err(fail)?)
                        .map_err(fail)?;
                }
                Instr::Binary(op) => {
                    let rhs = stack.pop().ok_or_else(|| malformed(node))?;
                    let lhs = stack.pop().ok_or_else(|| malformed(node))?;
                    stack
                        .push(apply_binary(op, &lhs, &rhs).map_err(fail)?)
                        .map_err(fail)?;
                }
                Instr::Call { function, argc } => {
                    let args = stack
                        .pop_many(usize::from(argc))
                        .ok_or_else(|| malformed(node))?;
                    stack
                        .push(apply_function(function, &args).map_err(fail)?)
                        .map_err(fail)?;
                }
                Instr::Return => {
                    let value = stack.pop().ok_or_else(|| malformed(node))?;
                    let finished = frames.pop().ok_or_else(|| malformed(node))?;
                    if frames.is_empty() {
                        trace.peak_stack_depth = stack.peak_depth();
                        trace.peak_value_bytes = stack.peak_bytes();
                        return if stack.is_empty() {
                            Ok((value, trace))
                        } else {
                            Err(malformed(node))
                        };
                    }
                    if let Some(slot) = cache.get_mut(finished.block) {
                        // 캐시 복제도 같은 값 bytes 한도에 포함합니다(평가가 끝날 때까지 보유).
                        stack.hold(value_heap_bytes(&value)).map_err(fail)?;
                        *slot = Some(value.clone());
                    }
                    stack.push(value).map_err(fail)?;
                }
            }
        }
    }
}
