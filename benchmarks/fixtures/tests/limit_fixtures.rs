//! XVI.3.2 검증: 가시 node 2만, 컴포넌트 인스턴스 5만, 중첩 64 fixture가 각각 validator를
//! 통과하고 목표 수를 정확히 만족합니다. 64 초과는 해당 validator가 거부합니다(음성 대조).

use stellar_bench_fixtures::error::FixtureError;
use stellar_bench_fixtures::limits::{
    component_instances, count_visible_in_viewport, deep_document, deep_document_fixture,
    large_document, nesting_chain, validate_component_fixture, visible_nodes,
    COMPONENT_INSTANCES_TARGET, NESTING_TARGET, VISIBLE_NODES_TARGET,
};
use stellar_document::component::expansion::{ExpansionError, MAX_INSTANCE_NESTING};
use stellar_document::model::LoadModelError;
use stellar_document::records::NodePayload;
use stellar_document::validate::{validate_document, DocumentViolation, MAX_NODE_DEPTH};

#[test]
fn visible_20k_fixture_has_exactly_20k_visible_nodes() {
    let fixture = visible_nodes(1, VISIBLE_NODES_TARGET).expect("fixture 생성");
    let model = &fixture.built.model;
    // 문서 validator 통과, 미해결 참조 없음.
    let diagnostics = validate_document(&model.to_records().unwrap()).expect("validator 통과");
    assert!(diagnostics.unresolved.is_empty());
    // 독립 검산: 유효 가시 + viewport 겹침 node가 정확히 2만.
    assert_eq!(
        count_visible_in_viewport(model, fixture.root, &fixture.viewport).unwrap(),
        VISIBLE_NODES_TARGET
    );
    assert_eq!(fixture.visible_nodes, VISIBLE_NODES_TARGET);
    // 숨김·viewport 밖 subtree가 culling 대상으로 함께 있습니다.
    assert!(fixture.hidden_nodes > 0 && fixture.offscreen_nodes > 0);
    assert_eq!(
        model.node_count(),
        VISIBLE_NODES_TARGET + fixture.hidden_nodes + fixture.offscreen_nodes
    );

    // 재현: 같은 seed 같은 hash, 다른 seed는 내용이 달라도 가시 수는 같습니다.
    assert_eq!(
        visible_nodes(1, VISIBLE_NODES_TARGET).unwrap().content_hash,
        fixture.content_hash
    );
    // 이미 기록한 재생 파일(fixture-hash)이 그대로 읽히도록 seed 1 내용은 바뀌지 않습니다(ADR-0158 fixture 정리 전과 같은 값).
    assert_eq!(
        fixture.content_hash.digest_hex(),
        "90aba7c9bc1032226bd7f65df27a8c44a7cbcb379fc2cbfa8f3a81a2f49a987c"
    );
    // card 목록은 View root 직계 card(card당 5 node)만 담고 숨김·viewport 밖 section은 뺍니다.
    assert_eq!(fixture.cards.len(), (VISIBLE_NODES_TARGET - 1).div_ceil(5));
    let root_children = model.children_in_order(fixture.root);
    assert_eq!(root_children.len(), fixture.cards.len() + 2);
    assert_eq!(
        &root_children[..fixture.cards.len()],
        fixture.cards.as_slice()
    );
    let other = visible_nodes(2, VISIBLE_NODES_TARGET).unwrap();
    assert_ne!(other.content_hash, fixture.content_hash);
    assert_eq!(
        count_visible_in_viewport(&other.built.model, other.root, &other.viewport).unwrap(),
        VISIBLE_NODES_TARGET
    );

    // 경계: card 단위로 나누어떨어지지 않는 목표도 정확합니다.
    let odd = visible_nodes(3, 1_234).unwrap();
    assert_eq!(
        count_visible_in_viewport(&odd.built.model, odd.root, &odd.viewport).unwrap(),
        1_234
    );
    assert!(matches!(
        visible_nodes(1, 0),
        Err(FixtureError::InvalidSpec { .. })
    ));
    assert!(matches!(
        visible_nodes(1, 30_000),
        Err(FixtureError::InvalidSpec { .. })
    ));
}

#[test]
fn component_50k_fixture_expands_every_instance_without_copies() {
    let fixture = component_instances(1, COMPONENT_INSTANCES_TARGET).expect("fixture 생성");
    assert_eq!(fixture.instances.len(), COMPONENT_INSTANCES_TARGET);
    let validation = validate_component_fixture(&fixture).expect("validator 통과");
    assert_eq!(validation.instances, COMPONENT_INSTANCES_TARGET);
    // 정의 node는 한 벌: 가상 node가 참조한 저장소 주소 수 = 정의 node 수.
    assert_eq!(
        validation.distinct_definition_nodes,
        validation.definition_nodes
    );
    assert!(validation.virtual_nodes > COMPONENT_INSTANCES_TARGET * 3);
    // Card → Button → Icon: scene 인스턴스 포함 chain 3.
    assert_eq!(validation.max_instance_chain, 3);
    assert!(validation.property_overrides > 0);
    // scene node: root + section(500 인스턴스씩) + 인스턴스.
    assert_eq!(
        fixture.columns.len(),
        1 + COMPONENT_INSTANCES_TARGET.div_ceil(500) + COMPONENT_INSTANCES_TARGET
    );
    assert_eq!(
        component_instances(1, COMPONENT_INSTANCES_TARGET)
            .unwrap()
            .content_hash,
        fixture.content_hash
    );
    assert_ne!(
        component_instances(2, COMPONENT_INSTANCES_TARGET)
            .unwrap()
            .content_hash,
        fixture.content_hash
    );
    assert!(matches!(
        component_instances(1, 0),
        Err(FixtureError::InvalidSpec { .. })
    ));
}

#[test]
fn nesting_64_fixtures_sit_exactly_at_the_limit() {
    assert_eq!(NESTING_TARGET, MAX_INSTANCE_NESTING);
    assert_eq!(NESTING_TARGET as u32, MAX_NODE_DEPTH);

    // 컴포넌트 인스턴스 chain 64: expansion 통과, chain 길이 정확히 64.
    let chain = nesting_chain(1, NESTING_TARGET).expect("fixture 생성");
    assert_eq!(chain.library.len(), NESTING_TARGET);
    let validation = validate_component_fixture(&chain).expect("validator 통과");
    assert_eq!(validation.max_instance_chain, NESTING_TARGET);
    assert_eq!(
        nesting_chain(1, NESTING_TARGET).unwrap().content_hash,
        chain.content_hash
    );
    // 음성 대조: 65는 중첩 상한 초과로 거부됩니다.
    let over = nesting_chain(1, NESTING_TARGET + 1).expect("fixture 생성");
    assert_eq!(
        validate_component_fixture(&over),
        Err(FixtureError::Expansion(ExpansionError::NestingTooDeep {
            depth: NESTING_TARGET + 1
        }))
    );

    // 문서 node depth 64: validator 통과, 가장 깊은 node의 조상 수 = 64.
    let deep = deep_document(1, MAX_NODE_DEPTH).expect("fixture 생성");
    let model = &deep.built.model;
    validate_document(&model.to_records().unwrap()).expect("validator 통과");
    let mut depth = 0u32;
    let mut current = model.record(deep.deepest).and_then(|r| r.parent);
    while let Some(parent) = current {
        depth += 1;
        current = model.record(parent).and_then(|r| r.parent);
    }
    assert_eq!(depth, MAX_NODE_DEPTH);
    assert_eq!(
        deep_document(1, MAX_NODE_DEPTH).unwrap().content_hash,
        deep.content_hash
    );
    // 음성 대조: depth 65는 문서 validator가 거부합니다.
    match deep_document(1, MAX_NODE_DEPTH + 1) {
        Err(FixtureError::Load(LoadModelError::Invalid(error))) => {
            assert!(error
                .violations
                .iter()
                .any(|v| matches!(v, DocumentViolation::DepthExceeded { depth: 65, .. })));
        }
        other => panic!("depth 65가 거부되지 않았습니다: {other:?}"),
    }
}

#[test]
fn large_document_has_exact_active_and_visible_counts() {
    // §5.3 활성 문서 node(ADR-0158): 가시 node는 목표의 10분의 1(최대 20,000)이고 나머지는 숨김·viewport 밖 subtree입니다.
    let fixture = large_document(4, 30_000).expect("fixture 생성");
    let model = &fixture.built.model;
    let diagnostics = validate_document(&model.to_records().unwrap()).expect("validator 통과");
    assert!(diagnostics.unresolved.is_empty());
    assert_eq!(model.node_count(), 30_000);
    assert_eq!(fixture.visible_nodes, 3_000);
    assert_eq!(
        count_visible_in_viewport(model, fixture.root, &fixture.viewport).unwrap(),
        3_000
    );
    assert_eq!(
        model.node_count(),
        fixture.visible_nodes + fixture.hidden_nodes + fixture.offscreen_nodes
    );
    assert_eq!(fixture.cards.len(), (3_000 - 1usize).div_ceil(5));
    // 재현과 이름 구분: 같은 seed는 같은 hash이고, 같은 seed의 visible-nodes와는 다른 fixture입니다.
    assert_eq!(
        large_document(4, 30_000).unwrap().content_hash,
        fixture.content_hash
    );
    assert_ne!(
        visible_nodes(4, 3_000).unwrap().content_hash,
        fixture.content_hash
    );
    // 기본 목표 이상(가시 상한 20,000에서 멈춤)과 너무 작은 목표.
    let capped = large_document(4, 250_000).expect("fixture 생성");
    assert_eq!(capped.visible_nodes, VISIBLE_NODES_TARGET);
    assert_eq!(capped.built.model.node_count(), 250_000);
    assert!(matches!(
        large_document(4, 1_000),
        Err(FixtureError::InvalidSpec { .. })
    ));
    assert!(matches!(
        large_document(4, 2_000_000),
        Err(FixtureError::InvalidSpec { .. })
    ));
}

#[test]
fn deep_document_fixture_wraps_the_depth_chain_for_replay() {
    // 깊이 64 재생 fixture(ADR-0158): 문서와 hash는 deep_document 그대로이고, card는 View root 직계 Frame 하나입니다.
    let fixture = deep_document_fixture(1, MAX_NODE_DEPTH).expect("fixture 생성");
    let deep = deep_document(1, MAX_NODE_DEPTH).unwrap();
    assert_eq!(fixture.content_hash, deep.content_hash);
    let model = &fixture.built.model;
    assert_eq!(fixture.cards.len(), 1);
    assert!(matches!(
        model.payload(fixture.cards[0]),
        Some(NodePayload::Frame(_))
    ));
    assert_eq!(
        model.record(fixture.cards[0]).and_then(|r| r.parent),
        Some(fixture.root)
    );
    assert_eq!(
        fixture.visible_nodes,
        count_visible_in_viewport(model, fixture.root, &fixture.viewport).unwrap()
    );
    assert!(fixture.visible_nodes > MAX_NODE_DEPTH as usize);
}
