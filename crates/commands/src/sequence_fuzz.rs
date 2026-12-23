//! 무작위 command sequence 시험 (XVI.6.7).
//!
//! seed 하나가 결정론적으로 정하는 command sequence를 실행합니다. random valid document(VI.10.5)에서 시작해 단계마다
//! 새 transaction(요청 1~3개), canonical bytes를 변조해 디코딩된 transaction, undo, redo 중 하나를 고릅니다.
//!
//! 단계마다 확인하는 불변식:
//!
//! - 성공한 실행 뒤 문서는 전체 validator(VI.10.1)를 통과하고 revision은 정확히 1 오릅니다.
//! - 거부된 transaction은 문서와 revision을 바꾸지 않습니다(원자성, VII.1.6).
//! - undo는 그 transaction 직전 문서로, redo는 직후 문서로 돌아옵니다.
//!
//! 끝에서 전체 undo가 처음 문서, 이어진 전체 redo가 마지막 문서를 만듭니다. 문서는 영속 레코드 전체로 비교합니다.

use std::collections::BTreeSet;
use std::rc::Rc;

use stellar_core_types::ids::StableId;
use stellar_document::records::DocumentRecords;
use stellar_document::test_support::random_document::{random_valid_document, SplitMix64};
use stellar_document::validate::validate_document;

use crate::id::{CommandId, CommandOrigin};
use crate::kind::CommandKind;
use crate::state::DocumentState;
use crate::test_support::{random_valid_request, FreshIds};
use crate::transaction::CommandTransaction;

/// 시험한 경로별 횟수.
#[derive(Debug, Default)]
struct SequenceStats {
    committed: usize,
    /// 확정된 command 종류.
    kinds: BTreeSet<CommandKind>,
    rejected: usize,
    /// 변조 bytes가 transaction으로 디코딩된 수.
    decoded_mutations: usize,
    undos: usize,
    redos: usize,
    /// 끝에서 되돌린 항목 수.
    final_undo_depth: usize,
}

/// 확정된 transaction 하나: 정방향, 역방향, 직전·직후 문서.
struct Applied {
    forward: CommandTransaction,
    inverse: CommandTransaction,
    before: Rc<DocumentRecords>,
    after: Rc<DocumentRecords>,
}

/// 현재 문서의 영속 레코드. 전체 validator도 통과해야 합니다.
fn valid_records(state: &DocumentState, context: &str) -> Rc<DocumentRecords> {
    let records = records(state, context);
    if let Err(error) = validate_document(&records) {
        panic!("{context}: 문서 불변식 위반: {error}");
    }
    Rc::new(records)
}

fn records(state: &DocumentState, context: &str) -> DocumentRecords {
    state
        .model()
        .to_records()
        .unwrap_or_else(|e| panic!("{context}: 레코드 생성 실패: {e}"))
}

fn transaction_id(seed: u64, step: usize) -> CommandId {
    CommandId::from_stable_id(StableId::new_v7(
        3_000_000_000_000 + seed % 1_000_000_000,
        (step & 0x0FFF) as u16,
        seed,
    ))
}

/// 요청 1~3개짜리 후보 transaction. 각 요청은 현재 문서 기준 유효 후보라 뒤 요청은 앞 요청과 충돌해
/// 거부될 수 있습니다(원자성 확인 대상).
fn candidate(
    state: &DocumentState,
    seed: u64,
    step: usize,
    rng: &mut SplitMix64,
    ids: &mut FreshIds,
) -> Option<CommandTransaction> {
    let mut transaction = CommandTransaction::new(transaction_id(seed, step), CommandOrigin::User);
    for _ in 0..1 + rng.below(3) {
        if let Some(request) = random_valid_request(state, rng, ids, 16) {
            transaction.requests.push(request);
        }
    }
    (!transaction.requests.is_empty()).then_some(transaction)
}

/// canonical bytes를 변조(bit flip·절단)해 디코딩되는 transaction(대부분은 디코딩 실패).
fn mutated(transaction: &CommandTransaction, rng: &mut SplitMix64) -> Option<CommandTransaction> {
    let mut bytes = transaction.encode();
    if bytes.is_empty() {
        return None;
    }
    let at = rng.below(bytes.len() as u64) as usize;
    if rng.one_in(3) {
        bytes.truncate(at);
    } else {
        bytes[at] ^= 1 << rng.below(8);
    }
    CommandTransaction::decode(&bytes).ok()
}

/// 실행 중인 문서와 undo·redo 기록.
struct Session {
    state: DocumentState,
    /// 지금 문서의 레코드.
    current: Rc<DocumentRecords>,
    undo: Vec<Applied>,
    redo: Vec<Applied>,
    stats: SequenceStats,
}

impl Session {
    /// transaction을 실행하고 불변식을 확인합니다.
    fn execute(&mut self, transaction: CommandTransaction, context: &str) {
        let revision = self.state.revision();
        match self.state.execute_transaction(&transaction) {
            Ok(applied) => {
                assert_eq!(
                    self.state.revision().0,
                    revision.0 + 1,
                    "{context}: revision은 transaction당 1"
                );
                self.stats
                    .kinds
                    .extend(transaction.requests.iter().map(|r| r.command.kind()));
                let after = valid_records(&self.state, context);
                let before = std::mem::replace(&mut self.current, after.clone());
                self.undo.push(Applied {
                    forward: transaction,
                    inverse: applied.inverse,
                    before,
                    after,
                });
                self.redo.clear();
                self.stats.committed += 1;
            }
            Err(_) => {
                assert_eq!(
                    self.state.revision(),
                    revision,
                    "{context}: 거부는 revision 유지"
                );
                assert!(
                    records(&self.state, context) == *self.current,
                    "{context}: 거부는 문서 불변(원자성)"
                );
                self.stats.rejected += 1;
            }
        }
    }

    /// 기록된 transaction을 현재 revision으로 rebase해 다시 실행하고 결과 문서가 `expected`인지 봅니다.
    fn replay(
        &mut self,
        transaction: &CommandTransaction,
        expected: &Rc<DocumentRecords>,
        context: &str,
    ) {
        let rebased = transaction.rebased(self.state.revision());
        if let Err(error) = self.state.execute_transaction(&rebased) {
            panic!("{context}: 재실행 실패: {error}");
        }
        self.current = valid_records(&self.state, context);
        assert!(self.current == *expected, "{context}: 결과 문서가 다름");
    }

    fn undo_one(&mut self, context: &str) -> bool {
        let Some(applied) = self.undo.pop() else {
            return false;
        };
        self.replay(&applied.inverse, &applied.before, context);
        self.redo.push(applied);
        true
    }

    fn redo_one(&mut self, context: &str) -> bool {
        let Some(applied) = self.redo.pop() else {
            return false;
        };
        self.replay(&applied.forward, &applied.after, context);
        self.undo.push(applied);
        true
    }
}

/// seed 하나의 command sequence를 실행합니다. 불변식을 어기면 panic합니다.
fn run_sequence(seed: u64, steps: usize) -> SequenceStats {
    let state = DocumentState::new(random_valid_document(seed));
    let mut rng = SplitMix64::new(seed ^ 0x16_6700_5EED);
    let mut ids = FreshIds::new(seed ^ 0x16_6701);
    let current = valid_records(&state, &format!("seed {seed} 시작"));
    let mut session = Session {
        state,
        current,
        undo: Vec::new(),
        redo: Vec::new(),
        stats: SequenceStats::default(),
    };
    for step in 0..steps {
        let context = format!("seed {seed} step {step}");
        match rng.below(10) {
            action @ 0..=6 => {
                let Some(transaction) = candidate(&session.state, seed, step, &mut rng, &mut ids)
                else {
                    continue;
                };
                if action <= 4 {
                    session.execute(transaction, &context);
                } else if let Some(decoded) = mutated(&transaction, &mut rng) {
                    session.stats.decoded_mutations += 1;
                    let decoded = decoded.rebased(session.state.revision());
                    session.execute(decoded, &context);
                }
            }
            7 | 8 => {
                session.stats.undos += usize::from(session.undo_one(&format!("{context} undo")));
            }
            _ => {
                session.stats.redos += usize::from(session.redo_one(&format!("{context} redo")));
            }
        }
    }
    // 끝: 남은 redo까지 모두 적용한 뒤 전체 undo → 처음, 전체 redo → 마지막. 단계마다 기록한 문서와 비교합니다.
    while session.redo_one(&format!("seed {seed} 마무리 redo")) {}
    session.stats.final_undo_depth = session.undo.len();
    while session.undo_one(&format!("seed {seed} 전체 undo")) {}
    while session.redo_one(&format!("seed {seed} 전체 redo")) {}
    session.stats
}

mod tests {
    use super::*;

    #[test]
    fn smoke_command_sequence_fuzz_is_crash_free() {
        // 문서가 작으면서 생성기의 모든 command 종류와 확정·거부·변조·undo·redo 경로를 함께 지나는 고정 seed입니다.
        let mut total = SequenceStats::default();
        for seed in [0, 3, 8, 27, 34] {
            let stats = run_sequence(seed, 32);
            total.committed += stats.committed;
            total.kinds.extend(stats.kinds);
            total.rejected += stats.rejected;
            total.decoded_mutations += stats.decoded_mutations;
            total.undos += stats.undos;
            total.redos += stats.redos;
            total.final_undo_depth += stats.final_undo_depth;
        }
        assert!(total.committed > 50, "{total:?}");
        assert_eq!(total.kinds.len(), 28, "{total:?}");
        assert!(total.rejected > 10, "{total:?}");
        assert!(total.decoded_mutations > 10, "{total:?}");
        assert!(total.undos > 15 && total.redos > 0, "{total:?}");
        assert!(total.final_undo_depth > 30, "{total:?}");
    }
}
