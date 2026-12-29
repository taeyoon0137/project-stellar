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
//!   없음). binding이 읽는 다른 속성 값과 실패 대체 값은 문서 저장 값입니다(속성 registry 읽기).
//! - **Project tokens (ADR-0219)**: [`view_values_with_tokens`] resolves every token once ([`token_values`]) and puts the
//!   results into the bindings, and the Context values they may read, before evaluation. A token that is missing, defined
//!   twice, on a cycle or not evaluable has no value, so only the bindings that read it follow the evaluation error rule.
//! - **연결**: 정의 node 속성 연결(`PropertyLink`)은 컴포넌트 정의에 저장된 binding에서 옵니다(ADR-0165 결정 1). library의
//!   정의 binding 전체를 `PropertyLinks::from_records`로 넘깁니다. 연결이 아닌 식 binding은 그 모음이 평가하지 않는
//!   binding으로 들고, 인스턴스 안 그 정의 node는 `binding-not-evaluated` 진단입니다(ADR-0163 결정 4).

use std::borrow::Cow;
use std::collections::BTreeMap;

use stellar_commands::change::node_keys;
use stellar_commands::detach::RegistryValues;
use stellar_document::component::definition::ComponentLibrary;
use stellar_document::component::expansion::SceneIndex;
use stellar_document::component::final_values::{
    BaseValues, BindingValues, PropertyLinks, SceneValueIndex, UnappliedReason, UnappliedValue,
    ValueInputs, ValueRegistry, ValueSource,
};
use stellar_document::context::resolve::{ContextInputs, ContextSite};
use stellar_document::expressions::ast::{ExprNode, ExpressionAst, NodePayload, ReferenceTarget};
use stellar_document::expressions::ast_eval::evaluate_ast;
use stellar_document::expressions::environment::{key_info, EvaluationEnvironment, ALL_KEYS};
use stellar_document::expressions::types::{ExpressionType, TypeSpec};
use stellar_document::model::DocumentModel;
use stellar_project::document_io::source_v4::token::{self, ComputedTokenSource, TokenSetSource};
use stellar_prototype::presentation::{
    environment_from_codes, evaluate_scene_bindings, model_bindings, SceneBindingInputs,
};
use stellar_storage::hash::ContentHash;
use stellar_target_profile::environment::ProfileEnvironment;
use stellar_target_profile::spec::TargetProfile;

use crate::core_types::ids::StableId;
use crate::core_types::property::PropertyPath;
use crate::core_types::reference::TokenRef;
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

/// Scope evaluation to binding targets. A View without bindings needs no index of its descendants.
fn in_view(scene: &SceneIndex<'_>, root: StableId, mut node: StableId) -> bool {
    for _ in 0..scene.len() {
        if node == root {
            return true;
        }
        let Some(parent) = scene.parent(node) else {
            return false;
        };
        node = parent;
    }
    false
}

pub(crate) fn slot_projection(
    model: &DocumentModel,
    library: Option<&ComponentLibrary>,
    root: StableId,
    overrides: &stellar_document::component::variant_override::VariantOverrideSet,
) -> stellar_document::component::variant_override::SlotProjection {
    use stellar_document::component::variant_override::SlotProjection;
    let scene = SceneIndex::from_model(model);
    let members = overrides
        .slot_changes()
        .map(|(instance, _, _)| instance)
        .filter(|&id| in_view(&scene, root, id))
        .collect();
    SlotProjection::resolve(Some(overrides), &scene, library, &members)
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

/// Boolean visibility at the View layer is applied before registry writes.
/// A successful binding can still override it. Keep malformed patches for diagnostics.
pub(crate) fn scene_inputs(
    overrides: &stellar_document::component::variant_override::VariantOverrideSet,
    bindings: &BindingValues,
) -> (BTreeMap<StableId, bool>, SceneValueIndex) {
    let mut visibility = BTreeMap::new();
    let changes = overrides.property_patches().filter(|(path, value)| {
        if path.keys() == [node_keys::VISIBLE] && path.tail().is_none() {
            if let TypedValue::Boolean(visible) = value {
                visibility.insert(path.root(), *visible);
                return false;
            }
        }
        true
    });
    let scene = SceneValueIndex::build(changes, Some(bindings), std::iter::empty(), None);
    (visibility, scene)
}

/// Token values by reference. A token without a usable value has no entry.
pub(crate) type TokenValues = BTreeMap<ReferenceTarget, Option<TypedValue>>;

/// Resolves the tokens of `sets` in `environment`. Work starts at tokens that read no other token, so a token on a cycle
/// or below a missing one never becomes ready. An ID defined twice is ambiguous and is left out, whichever set it is in.
fn token_values(sets: &[TokenSetSource], environment: &EvaluationEnvironment) -> TokenValues {
    let mut definitions = BTreeMap::<StableId, usize>::new();
    for id in sets.iter().flat_map(TokenSetSource::token_ids) {
        *definitions.entry(id).or_default() += 1;
    }
    let target = |id: StableId| ReferenceTarget::Token(TokenRef::new(id));
    let mut types = BTreeMap::<ReferenceTarget, TypeSpec>::new();
    let mut values = TokenValues::new();
    for key in ALL_KEYS {
        if let (Some(info), Some(value)) = (key_info(key), environment.value(key)) {
            let key = ReferenceTarget::Environment(key);
            types.insert(key.clone(), TypeSpec::required(info.value_type));
            values.insert(key, Some(value));
        }
    }
    for token in sets.iter().flat_map(|set| &set.tokens) {
        if definitions[&token.id] == 1 {
            let spec = TypeSpec::required(ExpressionType::of(&token.value));
            types.insert(target(token.id), spec);
            values.insert(target(token.id), Some(token.value.clone()));
        }
    }
    let mut ready: Vec<&ComputedTokenSource> = Vec::new();
    let mut waiting = BTreeMap::<StableId, usize>::new();
    let mut readers = BTreeMap::<ReferenceTarget, Vec<&ComputedTokenSource>>::new();
    for computed in sets.iter().flat_map(|set| &set.computed) {
        if definitions[&computed.id] != 1 {
            continue;
        }
        let mut missing = 0;
        for read in computed.default.referenced_targets() {
            if matches!(read, ReferenceTarget::Token(_)) && !values.contains_key(read) {
                readers.entry(read.clone()).or_default().push(computed);
                missing += 1;
            }
        }
        if missing == 0 {
            ready.push(computed);
        } else {
            waiting.insert(computed.id, missing);
        }
    }
    while let Some(computed) = ready.pop() {
        let Ok(Some(value)) = evaluate_ast(&computed.default, &types, &values) else {
            continue;
        };
        let value_type = ExpressionType::of(&value);
        if value_type != computed.value_type.value_type() {
            continue;
        }
        let key = target(computed.id);
        types.insert(key.clone(), TypeSpec::required(value_type));
        values.insert(key.clone(), Some(value));
        for reader in readers.remove(&key).into_iter().flatten() {
            if let Some(missing) = waiting.get_mut(&reader.id) {
                *missing -= 1;
                if *missing == 0 {
                    ready.push(reader);
                }
            }
        }
    }
    values
}

fn reads_token(source: &ExpressionAst) -> bool {
    source
        .referenced_targets()
        .iter()
        .any(|read| matches!(read, ReferenceTarget::Token(_)))
}

/// `source` with each resolved token read replaced by its value. Other reads stay as they are.
fn with_token_values(source: &ExpressionAst, values: &TokenValues) -> Option<ExpressionAst> {
    let nodes = source
        .nodes()
        .iter()
        .map(|node| match node.payload() {
            NodePayload::Reference(read @ ReferenceTarget::Token(_)) => match values.get(read) {
                Some(Some(value)) => ExprNode::literal(node.id(), value.clone()),
                _ => node.clone(),
            },
            _ => node.clone(),
        })
        .collect();
    ExpressionAst::new(source.root(), nodes).ok()
}

/// Token sets of the opened project. A set file that cannot be read is left out, so its tokens count as missing.
fn project_token_sets(snapshot: &ProjectSnapshot) -> Vec<TokenSetSource> {
    if let Some(library) = snapshot.decoded_library() {
        return library.token_sets.clone();
    }
    snapshot
        .source_files()
        .into_iter()
        .flat_map(|source| &source.files)
        .filter(|(path, _)| path.starts_with("tokens/"))
        .filter_map(|(_, text)| token::decode(text).ok())
        .collect()
}

fn reads_any_token(model: &DocumentModel) -> bool {
    let mut provided = model.context().provisions();
    model.all_bindings().any(|b| reads_token(&b.source)) || provided.any(|p| reads_token(p.value()))
}

/// What the saved bindings of a project read outside a document: its tokens and its default Target Profile. The app canvas
/// keeps one copy and evaluates unsaved edits against it.
#[derive(Debug, Clone)]
pub struct ProjectValues {
    tokens: Vec<TokenSetSource>,
    profile: Option<TargetProfile>,
    hash: ContentHash,
}

/// Two copies with the same content give the same values.
impl PartialEq for ProjectValues {
    fn eq(&self, other: &Self) -> bool {
        self.hash == other.hash
    }
}

impl Eq for ProjectValues {}

impl ProjectValues {
    /// Reads the tokens and the profile of `snapshot`. A profile that cannot be used counts as no profile, as in value
    /// queries.
    pub fn read(snapshot: &ProjectSnapshot) -> ProjectValues {
        let tokens = project_token_sets(snapshot);
        let profile = project_profile(snapshot).ok().flatten();
        let hash = ContentHash::compute(format!("{tokens:?}{profile:?}").as_bytes());
        ProjectValues {
            tokens,
            profile,
            hash,
        }
    }

    /// Changes with the content.
    pub fn hash(&self) -> ContentHash {
        self.hash
    }

    /// The binding values of each element below `root`. Empty for a document without bindings.
    pub fn scene_values(
        &self,
        model: &DocumentModel,
        library: Option<&ComponentLibrary>,
        root: StableId,
    ) -> SceneValueIndex {
        if model.all_bindings().next().is_none() {
            return SceneValueIndex::default();
        }
        let profile = self.profile.as_ref();
        view_values_with_tokens(model, library, root, profile, &self.tokens)
            .map(|values| {
                SceneValueIndex::build([], Some(&values.bindings), [], Some(node_keys::VISIBLE))
            })
            .unwrap_or_default()
    }
}

/// Token and environment values for Context queries.
pub struct ContextValues(TokenValues);

impl ContextValues {
    /// The values that the Context of `model` can read in `snapshot`.
    pub fn read(snapshot: &ProjectSnapshot, model: &DocumentModel) -> Self {
        let profile = project_profile(snapshot).ok().flatten();
        let Ok(environment) = profile_environment(profile.as_ref()) else {
            return ContextValues(TokenValues::new());
        };
        let sets = if reads_any_token(model) {
            project_token_sets(snapshot)
        } else {
            Vec::new()
        };
        ContextValues(token_values(&sets, &environment))
    }
}

impl ContextInputs for ContextValues {
    fn input_type(&self, target: &ReferenceTarget, _: &ContextSite) -> Option<TypeSpec> {
        let value = self.0.get(target)?.as_ref()?;
        Some(TypeSpec::required(ExpressionType::of(value)))
    }

    fn input_value(&self, target: &ReferenceTarget, _: &ContextSite) -> Option<Option<TypedValue>> {
        self.0.get(target).cloned()
    }
}

/// [`view_values_with_tokens`] with the tokens of `snapshot`. Token files are read only when a binding or a Context value
/// reads a token.
pub fn snapshot_values(
    snapshot: &ProjectSnapshot,
    model: &DocumentModel,
    library: Option<&ComponentLibrary>,
    root: StableId,
    profile: Option<&TargetProfile>,
) -> Result<ViewValues, String> {
    evaluated_snapshot(snapshot, model, library, root, profile).map(|(view, _, _)| view)
}

/// The exact token inputs used by the binding evaluator, for a saved value trace.
pub(crate) fn evaluated_snapshot(
    snapshot: &ProjectSnapshot,
    model: &DocumentModel,
    library: Option<&ComponentLibrary>,
    root: StableId,
    profile: Option<&TargetProfile>,
) -> Result<(ViewValues, Vec<TokenSetSource>, TokenValues), String> {
    let sets = if reads_any_token(model) {
        project_token_sets(snapshot)
    } else {
        Vec::new()
    };
    let (view, values) = evaluate(model, library, root, profile, &sets)?;
    Ok((view, sets, values))
}

/// [`view_values_with_tokens`] without project tokens, for tests only so that no output can leave the tokens out.
#[cfg(test)]
fn view_values(
    model: &DocumentModel,
    library: Option<&ComponentLibrary>,
    root: StableId,
    profile: Option<&TargetProfile>,
) -> Result<ViewValues, String> {
    view_values_with_tokens(model, library, root, profile, &[])
}

fn profile_environment(profile: Option<&TargetProfile>) -> Result<EvaluationEnvironment, String> {
    environment_from_codes(
        ProfileEnvironment::for_profile(profile)
            .values()
            .iter()
            .map(|(code, value)| (code.0, value.clone())),
    )
    .map_err(|error| {
        format!("Target Profile 환경 값을 Binding 평가 환경으로 만들지 못했습니다: {error}")
    })
}

/// View root `root` subtree의 최종 값 입력을 `profile` 환경으로 만듭니다. 평가 구조 오류(binding cycle, Context 해석
/// 실패)는 View 전체를 거부하지 않고 관련 binding의 평가 실패로 냅니다(ADR-0163 결정 3). 오류는 profile 환경 값을 평가
/// 환경으로 만들지 못한 경우뿐입니다(내장 profile 환경은 key 타입이 맞으므로 생기지 않아야 함).
pub fn view_values_with_tokens(
    model: &DocumentModel,
    library: Option<&ComponentLibrary>,
    root: StableId,
    profile: Option<&TargetProfile>,
    tokens: &[TokenSetSource],
) -> Result<ViewValues, String> {
    evaluate(model, library, root, profile, tokens).map(|(view, _)| view)
}

fn evaluate(
    model: &DocumentModel,
    library: Option<&ComponentLibrary>,
    root: StableId,
    profile: Option<&TargetProfile>,
    tokens: &[TokenSetSource],
) -> Result<(ViewValues, TokenValues), String> {
    let environment = profile_environment(profile)?;
    let (mut bindings, unreadable) = model_bindings(model);
    let mut context = Cow::Borrowed(model.context());
    let mut values = TokenValues::new();
    if !tokens.is_empty() && reads_any_token(model) {
        values = token_values(tokens, &environment);
        let resolved: Vec<_> = bindings
            .iter()
            .filter(|binding| reads_token(binding.source()))
            .filter_map(|binding| {
                let source = with_token_values(binding.source(), &values)?;
                Some(binding.with_source(source, binding.expected_type()))
            })
            .collect();
        for binding in resolved {
            // The ID and target are unchanged, so the replacement cannot clash.
            let _ = bindings.replace(binding);
        }
        for provision in model.context().provisions() {
            if !reads_token(provision.value()) {
                continue;
            }
            let resolved = with_token_values(provision.value(), &values)
                .and_then(|value| provision.with_value(value).ok());
            if let Some(resolved) = resolved {
                // Only the value differs, so the provision keeps its place.
                let _ = context.to_mut().replace_provision(resolved);
            }
        }
    }
    let scene = SceneIndex::from_model(model);
    let empty = ComponentLibrary::new();
    let stored = StoredValues { model };
    let outcomes = evaluate_scene_bindings(
        SceneBindingInputs {
            model,
            library: library.unwrap_or(&empty),
            tokens: None,
            bindings: &bindings,
            context: &context,
            environment: &environment,
            base: Some(&stored),
        },
        |node| in_view(&scene, root, node),
    );
    Ok((
        ViewValues {
            profile: profile.cloned(),
            bindings: outcomes,
            links: library
                .map(|library| {
                    PropertyLinks::from_records(library.iter().flat_map(|entry| entry.bindings()))
                })
                .unwrap_or_default(),
            unreadable_bindings: unreadable,
        },
        values,
    ))
}

#[cfg(test)]
#[path = "node_values_tests.rs"]
mod tests;
