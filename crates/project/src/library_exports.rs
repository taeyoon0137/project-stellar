//! library 텍스트 원본에서 export index 읽기 (XV.5.1 제품 공급자, ADR-0119 결정 2).
//!
//! [`SourceExports`]는 [`LibraryExportSource`]를 library root의 텍스트 원본(ADR-0088 Git 원본)으로 구현합니다.
//! `design/document.stellar.yaml`이 있으면 원본 파일 집합 전체(`session::decode_source`)에서 컴포넌트 정의와
//! token set을, 없으면 컴포넌트 원본(`design/components/`)만 읽습니다. 저장 검증(XV.3.4)과 같은 reader
//! ([`read_library_root`](crate::library_entry::read_library_root))입니다.
//!
//! | export 필드 | 출처 |
//! |---|---|
//! | component id·이름 | `ComponentDefinition` StableId·표시 이름 |
//! | property id·이름·공개 여부 | `ComponentProperty` |
//! | property 타입 표기 | [`type_signature`] (`TypeSpec` 표시 형식) |
//! | property default fingerprint | default 표현식 canonical bytes(`CheckedExpression::canonical_bytes`) |
//! | slot | 정의 slot StableId |
//! | Context 선언 | 컴포넌트가 owner인 Context 선언([`component_context`](crate::library_entry::component_context))의 `ContextSet` canonical bytes, 없으면 빈 bytes |
//! | token id·이름·타입·값(리터럴) | `TokenSource` id·이름·[`value_type_signature`]·`TypedValue::to_bytes` |
//! | token id·이름·타입·값(계산) | `ComputedTokenSource` id·이름·선언 타입 [`type_signature`]·기본 식 canonical AST bytes |
//! | 외부 참조 | 없음(문서 원본이 아직 외부 참조를 저장하지 않음, XV.5.2 차이) |
//!
//! 사용 프로젝트 command 사전 검사(XV.5.3)와 후보 검증(XV.7.3)은 override 값 타입 표기를 같은
//! [`value_type_signature`]로 만들어 export 표기와 같은 규칙으로 비교합니다.
//!
//! 컴포넌트 Context 선언(requirement·component provision·Slot 공개 목록과 그 key)은 library 원본의 문서 Context에서
//! 고릅니다(ADR-0161 결정 7). export index는 컴포넌트마다 그 선언을 bytes로 싣고(ADR-0165 결정 2), 사용 프로젝트는
//! [`exported_context`]로 다시 읽습니다.
//!
//! token set의 export 목록은 리터럴 token과 계산 token(ADR-0131 결정 2)을 합친 id 오름차순입니다
//! ([`TokenSetSource::token_ids`]와 같은 집합, ADR-0145 결정 1). 그래서 계산 token의 이름·선언 타입·기본 식이 바뀌면
//! export index가 바뀌고, library 갱신 diff(XV.7.2)와 후보 검증(XV.7.3)이 그 변경을 봅니다.

use std::path::Path;

use stellar_core_types::reference::TokenRef;
use stellar_core_types::typed_value::TypedValue;
use stellar_dependencies::declaration::LibraryId;
use stellar_dependencies::library_snapshot::{
    ExportFingerprint, ExportReadFailure, ExportVisibility, ExportedComponent, ExportedProperty,
    ExportedToken, ExportedTokenSet, LibraryExportSource, LibraryExports, SnapshotLimits,
};
use stellar_document::component::definition::ComponentLibrary;
use stellar_document::component::property::PropertyVisibility;
use stellar_document::context::set::{ContextSet, ContextSetError};
use stellar_document::expressions::types::{ExpressionType, TypeSpec};

use crate::document_io::source_v4::token::TokenSetSource;
use crate::document_io::text_source::TextSourceError;
use crate::library_entry::{component_contexts, read_library_root, LibraryRoot, LibraryRootError};

/// property 타입 표기(`T` 또는 `Optional<T>`).
pub fn type_signature(spec: TypeSpec) -> String {
    spec.to_string()
}

/// 값의 타입 표기(비-nullable `T`). override 값·token 값에 씁니다.
pub fn value_type_signature(value: &TypedValue) -> String {
    TypeSpec::required(ExpressionType::of(value)).to_string()
}

/// library root 텍스트 원본에서 export를 읽는 공급자.
#[derive(Debug, Clone, Copy, Default)]
pub struct SourceExports;

/// library root의 컴포넌트 정의, token set, library 컴포넌트가 owner인 Context 선언을 읽습니다(검증 포함).
///
/// storage validator와 같은 reader([`read_library_root`])입니다. generation과 텍스트 원본이 둘 다 정의를 담거나
/// generation이 손상이면 [`ExportReadFailure::Corrupt`]입니다. Context 선언([`LibraryRoot::context`])을 버리지 않고
/// 돌려줍니다(ADR-0165 결정 2).
pub fn read_library_resources(
    root: &Path,
    library_id: LibraryId,
) -> Result<LibraryRoot, ExportReadFailure> {
    read_library_root(root, library_id).map_err(|error| match error {
        LibraryRootError::Text(error) => source_failure(error),
        LibraryRootError::Storage(_) | LibraryRootError::Conflict => ExportReadFailure::Corrupt,
    })
}

/// export된 컴포넌트의 Context 선언([`ExportedComponent::context`])을 읽습니다. 빈 bytes는 선언 없음(빈 set)입니다.
/// 사용 프로젝트가 library 컴포넌트의 requirement·provision·Slot 공개 목록을 Context 해석에 쓸 때 부릅니다.
pub fn exported_context(component: &ExportedComponent) -> Result<ContextSet, ContextSetError> {
    match component.context.as_bytes() {
        [] => Ok(ContextSet::new()),
        bytes => ContextSet::decode(bytes),
    }
}

/// 컴포넌트 하나의 Context 선언 bytes: 선언이 없으면 빈 bytes, 있으면 `ContextSet` canonical bytes.
fn context_fingerprint(context: &ContextSet) -> ExportFingerprint {
    if context.is_empty() {
        ExportFingerprint::default()
    } else {
        ExportFingerprint::new(context.encode())
    }
}

fn source_failure(error: TextSourceError) -> ExportReadFailure {
    // 위치(ADR-0149)는 분류에 쓰지 않고 원인 종류만 봅니다.
    match error.cause() {
        TextSourceError::Io(e) => ExportReadFailure::Io { kind: e.kind() },
        TextSourceError::Unsupported(_) => ExportReadFailure::UnsupportedSchema,
        TextSourceError::Invalid(_) | TextSourceError::Changed | TextSourceError::Located(_) => {
            ExportReadFailure::Corrupt
        }
    }
}

impl LibraryExportSource for SourceExports {
    fn read_exports(
        &mut self,
        root: &Path,
        library: LibraryId,
        limits: &SnapshotLimits,
    ) -> Result<LibraryExports, ExportReadFailure> {
        let resources = read_library_resources(root, library)?;
        exports_of(
            &resources.components,
            &resources.token_sets,
            &resources.context,
            limits,
        )
    }
}

/// 컴포넌트 정의·token set·library Context(컴포넌트 owner 선언, [`LibraryRoot::context`])를 export index로 바꿉니다.
/// 개수 상한은 만드는 동안 확인합니다.
pub fn exports_of(
    library: &ComponentLibrary,
    token_sets: &[TokenSetSource],
    context: &ContextSet,
    limits: &SnapshotLimits,
) -> Result<LibraryExports, ExportReadFailure> {
    let mut exports = LibraryExports::default();
    let contexts = component_contexts(context, library);
    for entry in library.iter() {
        if exports.components.len() == limits.max_components {
            return Err(ExportReadFailure::LimitExceeded);
        }
        let definition = entry.definition();
        let mut properties = Vec::new();
        for id in definition.properties() {
            if properties.len() == limits.max_properties_per_component {
                return Err(ExportReadFailure::LimitExceeded);
            }
            let record = entry.property(*id).ok_or(ExportReadFailure::Corrupt)?;
            properties.push(ExportedProperty {
                id: id.stable_id(),
                name: record.name().to_string(),
                type_signature: type_signature(record.value_type()),
                visibility: match record.visibility() {
                    PropertyVisibility::Public => ExportVisibility::Public,
                    PropertyVisibility::Private => ExportVisibility::Private,
                },
                default: ExportFingerprint::new(
                    record.default_expression().canonical_bytes().to_vec(),
                ),
            });
        }
        if definition.slots().len() > limits.max_slots_per_component {
            return Err(ExportReadFailure::LimitExceeded);
        }
        exports.components.push(ExportedComponent {
            id: definition.reference(),
            name: definition.display_name().to_string(),
            properties,
            slots: definition.slots().iter().map(|s| s.stable_id()).collect(),
            references: Vec::new(),
            context: contexts
                .get(&definition.id)
                .map_or_else(ExportFingerprint::default, context_fingerprint),
        });
    }
    let mut tokens = 0usize;
    for set in token_sets {
        if exports.token_sets.len() == limits.max_token_sets {
            return Err(ExportReadFailure::LimitExceeded);
        }
        let mut out = Vec::new();
        let literal = set.tokens.iter().map(|token| {
            Ok(ExportedToken {
                id: TokenRef::new(token.id),
                name: token.name.clone(),
                type_signature: value_type_signature(&token.value),
                value: ExportFingerprint::new(token.value.to_bytes()),
                references: Vec::new(),
            })
        });
        let computed = set.computed.iter().map(|token| {
            Ok(ExportedToken {
                id: TokenRef::new(token.id),
                name: token.name.clone(),
                type_signature: type_signature(token.value_type),
                value: ExportFingerprint::new(
                    token
                        .default
                        .to_canonical_bytes()
                        .map_err(|_| ExportReadFailure::Corrupt)?,
                ),
                references: Vec::new(),
            })
        });
        for token in literal.chain(computed) {
            if tokens == limits.max_tokens {
                return Err(ExportReadFailure::LimitExceeded);
            }
            tokens += 1;
            out.push(token?);
        }
        out.sort_by_key(|token| token.id);
        exports.token_sets.push(ExportedTokenSet {
            id: set.id,
            tokens: out,
        });
    }
    Ok(exports)
}
