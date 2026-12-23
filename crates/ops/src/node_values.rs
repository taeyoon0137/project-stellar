//! 저장 View의 노드 최종 값 입력 (ADR-0163).
//!
//! render(PNG·SVG), web·native 내보내기, 조회가 같은 입력으로 노드 최종 값(`stellar_document::component::final_values`)을
//! 정합니다.
//!
//! - **환경**: 프로젝트 기본 Target Profile([`project_profile`])을 내장 registry catalog로 해석하고, 그 profile 환경 값
//!   (`platform`·`os_version`·`api_level`)을 Binding 평가 환경으로 씁니다. profile이 없으면 profile 없음(generic) 환경입니다.
//!   기본 profile이 없고 옛 형식 항목만 있으면([`ProfileIssue::LegacyOnly`]) 또는 pin한 registry release를 모르면
//!   ([`ProfileIssue::RegistryUnavailable`]) 평가하지 않고 그 이유를 돌려줍니다(호출자가 거부·확인 진단으로 냄).
//! - **Binding**: 문서의 scene node binding(owner node)을 View subtree 안 target만 평가합니다. 함수는 프리뷰와 같은
//!   `stellar_prototype::presentation::evaluate_scene_bindings`이고 Context는 문서 Context입니다(저장 View는 활성 Variant가
//!   없음). 토큰 registry는 아직 제품 경로에 연결되지 않아 비어 있으므로 토큰을 읽는 binding은 평가 오류 규칙(선언 기본값 →
//!   binding 없는 값 + 진단)을 따릅니다. binding이 읽는 다른 속성 값과 실패 대체 값은 문서 저장 값입니다(속성 registry 읽기).
//! - **연결**: 정의 node 속성 연결(`PropertyLink`)은 컴포넌트 정의에 저장된 binding에서 옵니다(ADR-0165 결정 1). library의
//!   정의 binding 전체를 `PropertyLinks::from_records`로 넘깁니다. 연결이 아닌 식 binding은 그 모음이 평가하지 않는
//!   binding으로 들고, 인스턴스 안 그 정의 node는 `binding-not-evaluated` 진단입니다(ADR-0163 결정 4).

use std::collections::BTreeSet;

use stellar_commands::detach::RegistryValues;
use stellar_document::component::definition::ComponentLibrary;
use stellar_document::component::final_values::{
    BaseValues, BindingValues, PropertyLinks, UnappliedReason, UnappliedValue, ValueInputs,
    ValueRegistry, ValueSource,
};
use stellar_document::model::DocumentModel;
use stellar_prototype::presentation::{
    environment_from_codes, evaluate_scene_bindings, model_bindings, SceneBindingInputs,
};
use stellar_target_profile::environment::ProfileEnvironment;
use stellar_target_profile::spec::TargetProfile;

use crate::core_types::ids::StableId;
use crate::core_types::property::PropertyPath;
use crate::core_types::typed_value::TypedValue;
use crate::snapshot::ProjectSnapshot;

/// 프로젝트 Target Profile을 평가 입력으로 쓸 수 없는 이유.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ProfileIssue {
    /// 현재 형식 profile이 없고 옛 형식 항목만 있어 기본 profile이 없습니다(옛 항목은 profile로 해석하지 않음, ADR-0159
    /// 결정 4).
    LegacyOnly,
    /// 기본 profile이 pin한 registry release를 이 Stellar가 모릅니다.
    RegistryUnavailable {
        /// profile id.
        profile: String,
        /// 해석 오류.
        message: String,
    },
}

impl std::fmt::Display for ProfileIssue {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            ProfileIssue::LegacyOnly => f.write_str(
                "옛 형식 Target Profile 항목만 있어 기본 profile이 없습니다(옛 항목은 해석하지 않습니다)",
            ),
            ProfileIssue::RegistryUnavailable { profile, message } => write!(
                f,
                "기본 Target Profile {profile}의 registry를 해석할 수 없습니다: {message}"
            ),
        }
    }
}

/// 프로젝트 기본 Target Profile(`stellar.yaml`의 `default_target_profile`)을 내장 registry catalog로 해석합니다. profile이
/// 하나도 없으면 `Ok(None)`(profile 없음)입니다.
pub fn project_profile(snapshot: &ProjectSnapshot) -> Result<Option<TargetProfile>, ProfileIssue> {
    let profiles = &snapshot.manifest().target_profiles;
    if profiles.is_empty() {
        return Ok(None);
    }
    let Some(profile) = profiles.default_profile() else {
        return Err(ProfileIssue::LegacyOnly);
    };
    let catalog = stellar_target_profile::builtin::catalog().map_err(|error| {
        ProfileIssue::RegistryUnavailable {
            profile: profile.id.as_str().to_owned(),
            message: format!("{error:?}"),
        }
    })?;
    catalog
        .resolve(profile)
        .map_err(|error| ProfileIssue::RegistryUnavailable {
            profile: profile.id.as_str().to_owned(),
            message: format!("{error:?}"),
        })?;
    Ok(Some(profile.clone()))
}

/// 문서 저장 값을 속성 registry로 읽는 source 값 제공자(속성 하나 경로만).
struct StoredValues<'a> {
    model: &'a DocumentModel,
}

impl BaseValues for StoredValues<'_> {
    fn base_value(&self, path: &PropertyPath) -> Option<TypedValue> {
        let ([key], None) = (path.keys(), path.tail()) else {
            return None;
        };
        RegistryValues.read(&self.model.record(path.root())?, *key)
    }
}

/// View 하나의 최종 값 입력.
#[derive(Debug, Clone, Default)]
pub struct ViewValues {
    /// 평가 환경을 정한 profile(없으면 profile 없음).
    pub profile: Option<TargetProfile>,
    /// scene node Binding 결과.
    pub bindings: BindingValues,
    /// 정의 node 속성 연결.
    pub links: PropertyLinks,
    /// bindings 계층이 읽지 못한 binding record(id 순).
    pub unreadable_bindings: Vec<StableId>,
}

impl ViewValues {
    /// scene 변환·내보내기에 넘길 입력.
    pub fn inputs(&self) -> ValueInputs<'_> {
        ValueInputs {
            bindings: Some(&self.bindings),
            links: Some(&self.links),
        }
    }

    /// 읽지 못한 binding record 가운데 target root가 `node`인 것의 진단(id 순). render·web이 같은 binding을
    /// `binding-evaluation-failed`로 내므로 조회도 같은 code로 냅니다(binding 없는 값으로 그림, ADR-0163 결정 7).
    pub fn unreadable_on(&self, model: &DocumentModel, node: StableId) -> Vec<UnappliedValue> {
        self.unreadable_bindings
            .iter()
            .filter_map(|id| {
                let record = model.binding(*id)?;
                (record.target.root() == node).then(|| UnappliedValue {
                    node,
                    definition: None,
                    key: record.target.keys().first().copied(),
                    source: ValueSource::Binding { binding: *id },
                    reason: UnappliedReason::BindingFailed,
                    detail: "binding을 읽지 못했습니다".to_string(),
                })
            })
            .collect()
    }
}

/// View root `root` subtree의 최종 값 입력을 `profile` 환경으로 만듭니다. 평가 구조 오류(binding cycle, Context 해석
/// 실패)는 View 전체를 거부하지 않고 관련 binding의 평가 실패로 냅니다(ADR-0163 결정 3). 오류는 profile 환경 값을 평가
/// 환경으로 만들지 못한 경우뿐입니다(내장 profile 환경은 key 타입이 맞으므로 생기지 않아야 함).
pub fn view_values(
    model: &DocumentModel,
    library: Option<&ComponentLibrary>,
    root: StableId,
    profile: Option<&TargetProfile>,
) -> Result<ViewValues, String> {
    let environment = environment_from_codes(
        ProfileEnvironment::for_profile(profile)
            .values()
            .iter()
            .map(|(code, value)| (code.0, value.clone())),
    )
    .map_err(|error| {
        format!("Target Profile 환경 값을 Binding 평가 환경으로 만들지 못했습니다: {error}")
    })?;
    let (bindings, unreadable) = model_bindings(model);
    let mut members = BTreeSet::new();
    let mut stack = vec![root];
    while let Some(node) = stack.pop() {
        if members.insert(node) {
            stack.extend(model.children_in_order(node));
        }
    }
    let empty = ComponentLibrary::new();
    let stored = StoredValues { model };
    let values = evaluate_scene_bindings(
        SceneBindingInputs {
            model,
            library: library.unwrap_or(&empty),
            tokens: None,
            bindings: &bindings,
            context: model.context(),
            environment: &environment,
            base: Some(&stored),
        },
        |node| members.contains(&node),
    );
    Ok(ViewValues {
        profile: profile.cloned(),
        bindings: values,
        links: library
            .map(|library| {
                PropertyLinks::from_records(library.iter().flat_map(|entry| entry.bindings()))
            })
            .unwrap_or_default(),
        unreadable_bindings: unreadable,
    })
}

#[cfg(test)]
#[path = "node_values_tests.rs"]
mod tests;
