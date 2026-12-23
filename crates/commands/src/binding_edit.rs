//! node 속성 Binding 편집 command (ADR-0166 결정 1, ADR-0162).
//!
//! [`EditBinding`] 하나(`CommandKind::EditBinding`, `0x00C0`)가 [`BindingEdit`] 연산 하나를 담습니다.
//!
//! | tag | 연산 | 역 |
//! |---|---|---|
//! | 1 | binding 만들기(record 전체) | 3 |
//! | 2 | binding의 선언 타입·식 바꾸기(target·owner 유지) | 4(바꾸기 전 record) |
//! | 3 | binding 지우기 | 4(지운 record) |
//! | 4 | record 되돌리기(undo 전용: 같은 id면 그 자리에, 없으면 새로) | 4 또는 3 |
//!
//! 만들기·바꾸기 검증은 bindings 계층 `BindingCommand`(VIII.6.6, `stellar_bindings::binding_commands`)와 같은 규칙을 같은
//! 순서로 봅니다. commands crate는 bindings crate에 의존하지 않으므로(crate graph) 같은 규칙을 문서 모델 위에서 다시
//! 씁니다. 두 구현이 같은 판정을 내는지는 두 crate에 모두 의존하는 integrity의 시험(`tests/binding_rule_parity.rs`)이
//! 무작위 사례로 비교합니다.
//!
//! 1. **구조**: id는 NIL이 아니고 문서의 다른 영속 id(View 변수·Variant 포함)·binding id(지운 node에 가려진 binding
//!    포함)와 겹치지 않음, target
//!    root는 살아 있는 node, node owner는 target root 자신(ADR-0162 결정 1), 같은 target 속성에 binding 하나. 바꾸기는
//!    target·owner를 유지합니다. 컴포넌트 owner binding은 컴포넌트 정의 경로 몫이라 이 command가 만들지 않습니다(ADR-0162
//!    결정 7).
//! 2. **target**: 묶음 key(`bundle-key-reference`, ADR-0075 결정 1)를 거부하고, target은 node 속성 하나(key 하나, 끝
//!    index·문자열 key 없음)이며 그 node 종류의 속성 포트(`prototype::socket::property_port`)가 선언 타입을 받아야 합니다.
//!    `BindingCommand`는 묶음 key만 보고, 프로토타입 편집의 `OwnerTargets`는 포트가 있는지만 봅니다. 포트가 선언 타입을
//!    받는지(`binding-target-type`)는 이 command가 더 봅니다.
//! 3. **cycle**: 새 식이 binding 참조 graph에 cycle을 만들면(자기 참조 포함) 거부합니다. 간선은 "속성 → 그 속성
//!    binding 식이 읽는 속성"이고, BFS 순서와 보고 경로는 bindings 계층 graph view(`first_cycle_path`)와 같습니다. 문서
//!    모델에는 token 정의가 없으므로 token 정의를 거쳐 속성으로 돌아오는 cycle은 보지 않습니다(bindings graph view는 token
//!    간선도 따름).
//! 4. **type**: 식 결과 타입이 선언 타입에 대입 가능해야 합니다(`assignable`). 참조 타입은 binding이 있는 속성은 그 binding의
//!    선언 타입, binding 없는 속성은 포트 타입(하나일 때), Context는 key 선언 타입, 환경 입력은 registry 타입입니다.
//!    Component Property는 문서 node binding이 읽을 수 없어 모르는 참조입니다.
//!
//! **token 타입**: token은 프로젝트 단위라 문서 모델에 없습니다. [`EditBinding::check`]는 [`TokenScope`]로 아는 token
//! 타입을 받습니다. 프로젝트의 모든 token을 알면(`Complete`) `BindingCommand`처럼 모르는 token을 거부하고 결과 타입까지
//! 검사합니다. command 자신의 검증([`Command::validate`])은 token을 모르므로(`Unknown`) token 참조 자리의 타입만 미루고
//! 나머지는 모두 봅니다. 프로젝트 token을 아는 호출자가 `check`를 다시 부릅니다(ops `apply`는 결과를 쓰기 전에 결과
//! 문서에서). 외부 library token처럼 일부만 알면(`Partial`) 아는 token은 검사하고 모르는 token 자리만 미룹니다.
//!
//! 되돌리기(tag 4)는 지운 record·바꾸기 전 record를 그대로 돌려놓으므로 구조 규칙만 봅니다. 저장된 binding은 문서 원본에서
//! 읽을 때 type 검사를 거치지 않으므로(ADR-0162 결정 1), 의미 검사를 다시 하면 undo가 실패할 수 있기 때문입니다.
//!
//! [`Command::validate`]: crate::command::Command::validate

use std::collections::{BTreeMap, BTreeSet};
use std::fmt;

use stellar_core_types::ids::StableId;
use stellar_core_types::property::PropertyPath;
use stellar_document::binding_record::{BindingOwner, BindingRecord};
use stellar_document::component::typed_expr::assignable;
use stellar_document::context::key::{type_spec_bytes, type_spec_from_bytes};
use stellar_document::css::bundle::{bundle_key_reference, BUNDLE_KEY_REFERENCE};
use stellar_document::expressions::ast::{ExpressionAst, ReferenceTarget};
use stellar_document::expressions::environment::EnvironmentTypes;
use stellar_document::expressions::text::path_text;
use stellar_document::expressions::typecheck::{type_check, ReferenceTypes, TypeErrorKind};
use stellar_document::expressions::types::TypeSpec;
use stellar_document::model::DocumentModel;
use stellar_document::modifier_metadata::{InvalidationClass, InvalidationSet};
use stellar_document::prototype::socket::{property_port, PropertyPort, TargetKind};

use crate::codec::{CommandCodecError, Reader, Writer};
use crate::command::CommandError;
use crate::edit::EditContext;

/// binding이 바뀌면 그 속성의 최종 값이 바뀌어 배치·도형·그리기가 모두 달라질 수 있습니다(Context 편집과 같은 무효화).
pub(crate) const BINDING_INVALIDATION: InvalidationSet = InvalidationSet::EMPTY
    .with(InvalidationClass::Layout)
    .with(InvalidationClass::Geometry)
    .with(InvalidationClass::Paint);

/// 진단 코드: target이 node 속성 하나가 아니거나 그 속성 포트가 없습니다.
pub const CODE_TARGET: &str = "binding-target";
/// 진단 코드: 속성 포트가 선언 타입을 받지 않습니다.
pub const CODE_TARGET_TYPE: &str = "binding-target-type";
/// 진단 코드: 같은 target 속성에 binding이 이미 있습니다.
pub const CODE_TARGET_TAKEN: &str = "binding-target-taken";
/// 진단 코드: 소유자가 target node 자신이 아닙니다.
pub const CODE_OWNER: &str = "binding-owner";
/// 진단 코드: 새 식이 binding cycle을 만듭니다.
pub const CODE_CYCLE: &str = "binding-cycle";
/// 진단 코드: 식 type 오류이거나 결과 타입을 선언 타입에 둘 수 없습니다.
pub const CODE_TYPE: &str = "binding-type";

/// Binding 연산 하나.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum BindingEdit {
    /// binding을 만듭니다.
    Create(BindingRecord),
    /// binding의 선언 타입과 식을 바꿉니다(target·owner 유지).
    Replace {
        /// 대상 binding.
        binding: StableId,
        /// 새 선언 타입.
        value_type: TypeSpec,
        /// 새 식.
        source: ExpressionAst,
    },
    /// binding을 지웁니다.
    Delete {
        /// 대상 binding.
        binding: StableId,
    },
    /// record를 그대로 돌려놓습니다(바꾸기·지우기의 역). 구조 규칙만 봅니다.
    Restore(BindingRecord),
}

/// Binding 편집 command.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EditBinding {
    /// 연산.
    pub edit: BindingEdit,
}

/// 검사가 아는 token 타입(모듈 문서).
#[derive(Clone, Copy)]
pub enum TokenScope<'a> {
    /// token 타입을 모름: token 참조 자리의 타입만 미룹니다(command 자신의 검증).
    Unknown,
    /// 프로젝트의 모든 token: 모르는 token은 거부합니다(`BindingCommand`와 같음).
    Complete(&'a dyn ReferenceTypes),
    /// 일부 token만 앎: 아는 token은 검사하고 모르는 token 자리는 미룹니다.
    Partial(&'a dyn ReferenceTypes),
}

impl<'a> TokenScope<'a> {
    fn types(self) -> Option<&'a dyn ReferenceTypes> {
        match self {
            TokenScope::Unknown => None,
            TokenScope::Complete(types) | TokenScope::Partial(types) => Some(types),
        }
    }

    fn defers_unknown(self) -> bool {
        !matches!(self, TokenScope::Complete(_))
    }
}

/// Binding 의미 검사 거부(target·cycle·type). `code`는 안정 진단 코드입니다.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BindingRejection {
    /// 안정 진단 코드(`bundle-key-reference`, `binding-*`, 포트 진단 코드).
    pub code: &'static str,
    /// 사람이 읽는 이유.
    pub message: String,
}

impl fmt::Display for BindingRejection {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}: {}", self.code, self.message)
    }
}

fn reject(code: &'static str, message: impl Into<String>) -> CommandError {
    CommandError::Binding(BindingRejection {
        code,
        message: message.into(),
    })
}

fn missing() -> CommandError {
    CommandError::InvalidRequest {
        reason: "binding이 없습니다",
    }
}

/// BFS 단계마다 binding을 훑어 찾는 횟수의 상한. 이보다 깊은 사슬은 남은 탐색을 위해 전체 target 색인을 한 번 만듭니다.
const LEVEL_SCANS: usize = 4;

/// 살아 있는 binding을 target 속성으로 찾는 조회(적용 후 binding `next`가 그 id·target 자리를 대신함).
///
/// 문서 모델에는 target 색인이 없어 찾으려면 binding을 훑어야 합니다. 평소 편집은 식이 읽는 속성이 적고 binding 사슬이
/// 얕으므로, 찾을 target을 모아 cycle BFS 한 단계에 한 번만 훑습니다. [`LEVEL_SCANS`]번을 넘게 훑어야 하는 깊은 사슬은
/// 그때 전체 색인을 한 번 만들어 남은 단계를 찾습니다. 그래서 한 검사의 비용은 binding 수 × 최대 ([`LEVEL_SCANS`] + 1)번
/// 훑기이고, 속성을 읽지 않는 식은 훑지 않습니다(ADR-0166 Performance).
struct TargetLookup<'m> {
    model: &'m DocumentModel,
    next: &'m BindingRecord,
    /// 찾아 본 target → 그 binding(없으면 `None`). `full`이면 모든 살아 있는 binding을 담습니다.
    known: BTreeMap<&'m PropertyPath, Option<&'m BindingRecord>>,
    full: bool,
    scans: usize,
}

impl<'m> TargetLookup<'m> {
    fn new(model: &'m DocumentModel, next: &'m BindingRecord) -> Self {
        TargetLookup {
            model,
            next,
            known: BTreeMap::new(),
            full: false,
            scans: 0,
        }
    }

    /// `targets` 가운데 아직 찾지 않은 것을 한 번 훑어 찾습니다.
    fn load(&mut self, targets: &[&'m PropertyPath]) {
        if self.full {
            return;
        }
        let missing: BTreeSet<&PropertyPath> = targets
            .iter()
            .copied()
            .filter(|target| *target != &self.next.target && !self.known.contains_key(target))
            .collect();
        if missing.is_empty() {
            return;
        }
        let live = self
            .model
            .all_bindings()
            .filter(|binding| binding.id != self.next.id);
        if self.scans == LEVEL_SCANS {
            self.known = live
                .map(|binding| (&binding.target, Some(binding)))
                .collect();
            self.full = true;
            return;
        }
        self.scans += 1;
        for binding in live {
            if missing.contains(&binding.target) {
                self.known.insert(&binding.target, Some(binding));
            }
        }
        for target in missing {
            self.known.entry(target).or_insert(None);
        }
    }

    /// `target`의 binding. [`Self::load`]로 찾은 target만 답합니다.
    fn get(&self, target: &PropertyPath) -> Option<&'m BindingRecord> {
        if target == &self.next.target {
            return Some(self.next);
        }
        self.known.get(target).copied().flatten()
    }
}

/// 식이 읽는 속성(정렬, 중복 없음).
fn property_reads(source: &ExpressionAst) -> BTreeSet<&PropertyPath> {
    source
        .referenced_targets()
        .into_iter()
        .filter_map(|target| match target {
            ReferenceTarget::Property(path) => Some(path),
            _ => None,
        })
        .collect()
}

/// 속성 하나(key 하나, 끝 segment 없음)의 포트.
fn single_port(model: &DocumentModel, path: &PropertyPath) -> Result<PropertyPort, CommandError> {
    let ([key], None) = (path.keys(), path.tail()) else {
        return Err(reject(
            CODE_TARGET,
            format!(
                "binding target은 node 속성 하나(key 하나)입니다: {}",
                path_text(path)
            ),
        ));
    };
    let kind = crate::tree::kind_of(model, path.root())
        .ok_or(CommandError::UnknownNode { id: path.root() })?;
    property_port(TargetKind::Node(kind), *key).map_err(|diag| reject(diag.code, diag.message))
}

/// 문서 모델 위의 참조 타입 view(모듈 문서 4).
struct DocumentTypes<'a> {
    model: &'a DocumentModel,
    bindings: &'a TargetLookup<'a>,
    tokens: TokenScope<'a>,
}

impl ReferenceTypes for DocumentTypes<'_> {
    fn reference_type(&self, target: &ReferenceTarget) -> Option<TypeSpec> {
        match target {
            ReferenceTarget::Token(_) => self.tokens.types()?.reference_type(target),
            ReferenceTarget::Property(path) => match self.bindings.get(path) {
                Some(binding) => Some(binding.value_type),
                None => {
                    let port = single_port(self.model, path).ok()?;
                    let mut types = port.types.iter();
                    match (types.next(), types.next()) {
                        (Some(only), None) => Some(TypeSpec::required(*only)),
                        _ => None,
                    }
                }
            },
            ReferenceTarget::Context(key) => {
                self.model.context().key(*key).map(|key| key.value_type())
            }
            ReferenceTarget::Environment(_) => EnvironmentTypes.reference_type(target),
            ReferenceTarget::ComponentProperty(_) => None,
        }
    }
}

impl EditBinding {
    /// 적용 후 record(만들기·바꾸기·되돌리기)의 구조 검사. 지우기는 `None`입니다.
    fn next(&self, model: &DocumentModel) -> Result<Option<BindingRecord>, CommandError> {
        let fresh = |record: &BindingRecord| -> Result<(), CommandError> {
            if record.id == StableId::NIL {
                return Err(CommandError::NilId);
            }
            // 문서 validator처럼 View 변수·Variant id도 다른 영속 id로 봅니다(ADR-0162 결정 1, 가이드 command와 같은 판정).
            // 지운 node에 가려진 binding의 id도 쓰이는 id입니다. 덮으면 node 지우기의 undo가 그 binding을 되돌리지 못하고,
            // 거래가 실패하면 가려진 record를 target node 없이 되돌릴 수 없습니다(ADR-0166 결정 1).
            if model.contains_persistent_id(record.id)
                || model.has_view_variant_item(record.id)
                || model.stored_binding(record.id).is_some()
            {
                return Err(CommandError::DuplicateId { id: record.id });
            }
            Ok(())
        };
        // `creates`: 이 command가 새로 만드는 binding(컴포넌트 owner는 만들지 않음). 되돌리기는 문서 모델 규칙만 봅니다
        // (원본에서 읽은 컴포넌트 owner binding도 그대로 돌려놓음, ADR-0162 결정 1·7).
        let structure = |record: &BindingRecord, creates: bool| -> Result<(), CommandError> {
            let node = record.node();
            if !model.contains(node) {
                return Err(CommandError::UnknownNode { id: node });
            }
            if record.target.keys().is_empty() {
                return Err(reject(CODE_TARGET, "binding target 경로에 key가 없습니다"));
            }
            let foreign = match record.owner {
                BindingOwner::Node(owner) => owner != node,
                BindingOwner::Component(_) => creates,
            };
            if foreign {
                return Err(reject(
                    CODE_OWNER,
                    format!(
                        "문서 node binding의 소유자는 target node {node} 자신입니다(컴포넌트 정의 binding은 이 command로 만들지 않음)"
                    ),
                ));
            }
            if let Some(other) = model
                .all_bindings()
                .find(|other| other.id != record.id && other.target == record.target)
            {
                return Err(reject(
                    CODE_TARGET_TAKEN,
                    format!(
                        "속성 {}에 binding {}이 이미 있습니다",
                        path_text(&record.target),
                        other.id
                    ),
                ));
            }
            Ok(())
        };
        match &self.edit {
            BindingEdit::Create(record) => {
                fresh(record)?;
                structure(record, true)?;
                Ok(Some(record.clone()))
            }
            BindingEdit::Replace {
                binding,
                value_type,
                source,
            } => {
                let current = model.binding(*binding).ok_or_else(missing)?;
                Ok(Some(BindingRecord {
                    value_type: *value_type,
                    source: source.clone(),
                    ..current.clone()
                }))
            }
            BindingEdit::Delete { binding } => {
                model.binding(*binding).ok_or_else(missing)?;
                Ok(None)
            }
            BindingEdit::Restore(record) => {
                match model.binding(record.id) {
                    Some(current) => {
                        if current.target != record.target || current.owner != record.owner {
                            return Err(CommandError::InvalidRequest {
                                reason: "되돌릴 binding의 target·owner가 지금 binding과 다릅니다",
                            });
                        }
                    }
                    None => fresh(record)?,
                }
                structure(record, false)?;
                Ok(Some(record.clone()))
            }
        }
    }

    /// 검증합니다(모듈 문서). `tokens`는 아는 token 타입입니다. 문서를 바꾸지 않습니다.
    pub fn check(&self, model: &DocumentModel, tokens: TokenScope<'_>) -> Result<(), CommandError> {
        self.checked(model, tokens).map(|_| ())
    }

    /// 검증하고 적용 후 record(지우기는 `None`)를 돌려줍니다. 살아 있는 binding을 훑는 일은 구조 검사의 target 중복 확인
    /// 한 번과, 식이 속성을 읽을 때 cycle BFS 단계마다 한 번([`TargetLookup`])입니다(ADR-0166 Performance).
    fn checked(
        &self,
        model: &DocumentModel,
        tokens: TokenScope<'_>,
    ) -> Result<Option<BindingRecord>, CommandError> {
        let Some(next) = self.next(model)? else {
            return Ok(None);
        };
        if !matches!(self.edit, BindingEdit::Restore(_)) {
            check_semantics(model, &next, tokens)?;
        }
        Ok(Some(next))
    }

    /// 식에 token 참조가 있는 만들기·바꾸기인지(프로젝트 token 타입으로 다시 볼 대상).
    pub fn reads_tokens(&self) -> bool {
        let source = match &self.edit {
            BindingEdit::Create(record) => &record.source,
            BindingEdit::Replace { source, .. } => source,
            BindingEdit::Delete { .. } | BindingEdit::Restore(_) => return false,
        };
        source
            .referenced_targets()
            .into_iter()
            .any(|target| matches!(target, ReferenceTarget::Token(_)))
    }

    /// 새로 들어오는 식(만들기·바꾸기·되돌리기). 입력 단계 확인(식 문장으로 쓸 수 있는지)에 씁니다.
    pub fn source(&self) -> Option<&ExpressionAst> {
        match &self.edit {
            BindingEdit::Create(record) | BindingEdit::Restore(record) => Some(&record.source),
            BindingEdit::Replace { source, .. } => Some(source),
            BindingEdit::Delete { .. } => None,
        }
    }

    pub(crate) fn validate(&self, model: &DocumentModel) -> Result<(), CommandError> {
        self.check(model, TokenScope::Unknown)
    }

    /// 역을 만듭니다. 역에 필요한 것(바꾸기·지우기 대상 binding이 있는지)만 봅니다. 나머지 검사는 실행기가 같은 문서에서
    /// 바로 앞뒤로 부르는 `validate`·`apply`가 하므로 여기서 다시 하지 않습니다(binding을 훑는 일을 한 편집에서 줄임,
    /// ADR-0166 Performance). 검사를 통과하지 못한 command의 역은 `apply`가 거부하므로 쓰이지 않습니다.
    pub(crate) fn invert(&self, model: &DocumentModel) -> Result<EditBinding, CommandError> {
        let edit = match &self.edit {
            BindingEdit::Create(record) => BindingEdit::Delete { binding: record.id },
            BindingEdit::Replace { binding, .. } | BindingEdit::Delete { binding } => {
                BindingEdit::Restore(model.binding(*binding).ok_or_else(missing)?.clone())
            }
            BindingEdit::Restore(record) => match model.binding(record.id) {
                Some(current) => BindingEdit::Restore(current.clone()),
                None => BindingEdit::Delete { binding: record.id },
            },
        };
        Ok(EditBinding { edit })
    }

    pub(crate) fn apply(&self, ctx: &mut EditContext<'_>) -> Result<(), CommandError> {
        let next = self.checked(ctx.model(), TokenScope::Unknown)?;
        let target = match (&self.edit, next) {
            (BindingEdit::Delete { binding }, _) => {
                let removed = ctx.remove_binding(*binding)?.ok_or_else(missing)?;
                removed.target
            }
            (_, Some(next)) => {
                let target = next.target.clone();
                // `next`가 가려진 binding을 덮는 일은 없습니다(`fresh`가 가려진 id를 거부함).
                ctx.set_binding(next)?;
                target
            }
            (_, None) => unreachable!("만들기·바꾸기·되돌리기는 적용 후 record가 있습니다"),
        };
        ctx.changes()
            .property(target.root(), target, BINDING_INVALIDATION);
        Ok(())
    }

    pub(crate) fn encode_into(&self, out: &mut Writer) {
        match &self.edit {
            BindingEdit::Create(record) => {
                out.u8(1);
                out.bytes(&record.encode());
            }
            BindingEdit::Replace {
                binding,
                value_type,
                source,
            } => {
                out.u8(2);
                out.id(*binding);
                out.bytes(&type_spec_bytes(*value_type));
                out.bytes(&source.to_canonical_bytes().unwrap_or_default());
            }
            BindingEdit::Delete { binding } => {
                out.u8(3);
                out.id(*binding);
            }
            BindingEdit::Restore(record) => {
                out.u8(4);
                out.bytes(&record.encode());
            }
        }
    }

    pub(crate) fn decode_from(input: &mut Reader<'_>) -> Result<EditBinding, CommandCodecError> {
        let malformed = |reason| CommandCodecError::Malformed { reason };
        let record = |bytes: &[u8]| {
            BindingRecord::decode(bytes).map_err(|_| malformed("BindingRecord bytes"))
        };
        let edit = match input.u8()? {
            1 => BindingEdit::Create(record(input.bytes()?)?),
            2 => BindingEdit::Replace {
                binding: input.id()?,
                value_type: type_spec_from_bytes(input.bytes()?)
                    .ok_or(malformed("TypeSpec bytes"))?,
                source: ExpressionAst::from_canonical_bytes(input.bytes()?)
                    .map_err(|_| malformed("expression bytes"))?,
            },
            3 => BindingEdit::Delete {
                binding: input.id()?,
            },
            4 => BindingEdit::Restore(record(input.bytes()?)?),
            _ => return Err(malformed("모르는 Binding 연산 tag")),
        };
        Ok(EditBinding { edit })
    }
}

/// 만들기·바꾸기의 의미 검사(모듈 문서 2~4). cycle BFS가 식이 읽는 속성의 binding을 찾아 두므로 type 검사는 다시 훑지
/// 않습니다. 속성을 읽지 않는 식(리터럴·token·Context·환경 입력)은 binding을 훑지 않습니다.
fn check_semantics(
    model: &DocumentModel,
    next: &BindingRecord,
    tokens: TokenScope<'_>,
) -> Result<(), CommandError> {
    check_target(model, next)?;
    let mut bindings = TargetLookup::new(model, next);
    check_cycle(next, &mut bindings)?;
    check_type(model, next, &bindings, tokens)
}

/// target 검사(모듈 문서 2).
fn check_target(model: &DocumentModel, next: &BindingRecord) -> Result<(), CommandError> {
    if let Some(reference) = bundle_key_reference(&next.target) {
        let message = reference.to_string();
        let message = message
            .strip_prefix(&format!("{BUNDLE_KEY_REFERENCE}: "))
            .unwrap_or(&message)
            .to_owned();
        return Err(reject(BUNDLE_KEY_REFERENCE, message));
    }
    let port = single_port(model, &next.target)?;
    if !port.accepts(next.value_type.value_type()) {
        let accepted: Vec<String> = port.types.iter().map(|t| t.to_string()).collect();
        return Err(reject(
            CODE_TARGET_TYPE,
            format!(
                "속성 {}({})은 {}를 받습니다(선언 타입 {})",
                port.name,
                path_text(&next.target),
                accepted.join(" | "),
                next.value_type
            ),
        ));
    }
    Ok(())
}

/// cycle 검사(모듈 문서 3). 경로는 `[target, …, target]`이며 bindings 계층 graph view와 같은 BFS 순서입니다. 한 단계씩
/// 처리하는 BFS는 FIFO queue BFS와 방문·부모 순서가 같습니다(단계 k를 모두 꺼낸 뒤에야 단계 k+1을 꺼냄).
fn check_cycle<'m>(
    next: &'m BindingRecord,
    bindings: &mut TargetLookup<'m>,
) -> Result<(), CommandError> {
    let target = &next.target;
    let starts = property_reads(&next.source);
    let found = if starts.contains(target) {
        Some(vec![target, target])
    } else {
        let mut parent: BTreeMap<&PropertyPath, Option<&PropertyPath>> = BTreeMap::new();
        let mut level: Vec<&PropertyPath> = Vec::new();
        for start in starts {
            parent.insert(start, None);
            level.push(start);
        }
        let mut found = None;
        'search: while !level.is_empty() {
            bindings.load(&level);
            let mut deeper = Vec::new();
            for current in level {
                let Some(binding) = bindings.get(current) else {
                    continue;
                };
                for dep in property_reads(&binding.source) {
                    if dep == target {
                        let mut chain = vec![current];
                        let mut at = current;
                        while let Some(Some(up)) = parent.get(at) {
                            chain.push(up);
                            at = up;
                        }
                        chain.reverse();
                        let mut path = vec![target];
                        path.extend(chain);
                        path.push(target);
                        found = Some(path);
                        break 'search;
                    }
                    if let std::collections::btree_map::Entry::Vacant(slot) = parent.entry(dep) {
                        slot.insert(Some(current));
                        deeper.push(dep);
                    }
                }
            }
            level = deeper;
        }
        found
    };
    match found {
        None => Ok(()),
        Some(path) => {
            let steps: Vec<String> = path.iter().map(|p| path_text(p)).collect();
            Err(reject(
                CODE_CYCLE,
                format!("binding 참조 cycle: {}", steps.join(" → ")),
            ))
        }
    }
}

/// type 검사(모듈 문서 4).
fn check_type(
    model: &DocumentModel,
    next: &BindingRecord,
    bindings: &TargetLookup<'_>,
    tokens: TokenScope<'_>,
) -> Result<(), CommandError> {
    let types = DocumentTypes {
        model,
        bindings,
        tokens,
    };
    let report = type_check(&next.source, &types);
    let is_deferred = |kind: &TypeErrorKind| {
        tokens.defers_unknown()
            && matches!(
                kind,
                TypeErrorKind::UnknownReference(ReferenceTarget::Token(_))
            )
    };
    let deferred = report.errors().iter().any(|error| is_deferred(&error.kind));
    if let Some(error) = report
        .errors()
        .iter()
        .find(|error| !is_deferred(&error.kind))
    {
        return Err(reject(
            CODE_TYPE,
            format!("식 node {}: {}", error.node.stable_id(), error.kind),
        ));
    }
    match report.root_type() {
        Some(actual) if assignable(actual, next.value_type) => Ok(()),
        Some(actual) => Err(reject(
            CODE_TYPE,
            format!(
                "식 결과 {actual}를 선언 타입 {} 속성에 둘 수 없습니다",
                next.value_type
            ),
        )),
        // token 참조 자리의 타입을 미뤄 결과 타입을 모름(프로젝트 token을 아는 호출자가 다시 검사).
        None if deferred => Ok(()),
        None => Err(reject(CODE_TYPE, "식 결과 타입을 알 수 없습니다")),
    }
}
