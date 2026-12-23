//! 아직 구현하지 않은 저장 요소의 예약 번호 (IX.12.1, ADR-0075 결정 8).
//!
//! 예약 번호는 다른 용도로 쓰지 않습니다. 이 module은 번호만 고정하며 encoder·decoder 동작은 바꾸지 않습니다.
//! 실제 형식은 해당 구현 행(Component Context: 로드맵 XXX.7)이 같은 번호로 정의합니다. core-types에 두는 이유는
//! expressions·storage·document·semantic-diff가 모두 이 crate에 의존해 같은 상수를 읽을 수 있기 때문입니다.

/// Component Context(ADR-0025 결정 3) 저장 번호.
pub mod context {
    /// `ReferenceTarget`의 Context 참조 tag(`crates/expressions/src/ast.rs`, 기존 tag 0x01\~0x04 다음).
    pub const REFERENCE_TARGET_CONTEXT_TAG: u8 = 0x05;

    /// `ContextKey`·`ContextProvision` record를 담는 chunk kind code. required kind(최상위 bit)이며 번호는 7입니다
    /// (`crates/storage/src/chunk/kinds.rs`의 1\~6 다음). 이 kind를 모르는 reader는 V.2.7 규칙으로 오류를 냅니다.
    pub const CHUNK_KIND_CONTEXT_SET: u32 = 0x8000_0007;
    /// [`CHUNK_KIND_CONTEXT_SET`]의 registry 이름.
    pub const CHUNK_KIND_CONTEXT_SET_NAME: &str = "context-set";

    /// context-set chunk 안 record kind: `ContextKey` 정의(StableId, 이름, 값 타입, 기본값).
    pub const RECORD_CONTEXT_KEY: u8 = 0x01;
    /// context-set chunk 안 record kind: `ContextProvision`(공급 Frame StableId, key StableId, 값 expression).
    pub const RECORD_CONTEXT_PROVISION: u8 = 0x02;

    /// `ComponentDefinition` 공개 인터페이스 확장 section tag: `ContextRequirement` 목록. 정의 인코딩 끝(local
    /// token scope 뒤)의 tag 있는 확장 section 목록에 들어갑니다(지금 인코딩에는 확장 section이 없음).
    pub const COMPONENT_SECTION_CONTEXT_REQUIREMENTS: u8 = 0x01;
    /// Slot 정의 확장 section tag: 공개 Context key 목록(ADR-0025 결정 3.11).
    pub const SLOT_SECTION_CONTEXT_KEYS: u8 = 0x01;

    /// semantic snapshot 속성 key: 컴포넌트의 `ContextRequirement` 목록(`0xE7xx` 컴포넌트 대역의 빈 번호).
    pub const SNAPSHOT_COMPONENT_CONTEXT_REQUIREMENTS: u32 = 0xE705;
    /// semantic snapshot 속성 key: Slot의 공개 Context key 목록.
    pub const SNAPSHOT_SLOT_CONTEXT_KEYS: u32 = 0xE716;
    /// semantic snapshot 대역: `ContextKey`·`ContextProvision` 객체 속성(`0xECxx`).
    pub const SNAPSHOT_CONTEXT_BAND: u32 = 0xEC00;
}

/// 눈금자 가이드·레이아웃 그리드와 View 변수·Variant 저장 번호(XII.10.19·XII.10.20·XVI.11.1, ADR-0117 결정 2.4·ADR-0126).
///
/// 둘 다 View subtree chunk(`KIND_VIEW_TREE` 계열 subtree payload) 끝의 **확장 절**에 담습니다. 확장 절은 tag 오름차순이고,
/// 절 하나는 tag `u8` + record 수 `u32`(1 이상) + (`u32` 길이 + record bytes)*입니다. 이 번호를 모르는 reader는 subtree
/// 끝의 남는 bytes를 형식 오류로 거부합니다(조용히 버리지 않음).
pub mod guides {
    /// subtree 확장 절 tag: Frame 하나의 가이드·레이아웃 그리드 record(`stellar_document::guides::NodeGuides::encode`).
    pub const SUBTREE_SECTION_NODE_GUIDES: u8 = 0x01;
    /// subtree 확장 절 tag: View 하나의 변수·Variant record(`ViewVariantModel::encode`). View root subtree에만 둡니다.
    pub const SUBTREE_SECTION_VIEW_VARIANTS: u8 = 0x02;
    /// subtree 확장 절 tag: node 속성 Binding record(`stellar_document::binding_record::BindingRecord::encode`, ADR-0162).
    /// target root node가 있는 subtree에 binding id 순으로 둡니다.
    pub const SUBTREE_SECTION_NODE_BINDINGS: u8 = 0x03;

    /// semantic snapshot 대역: 가이드·그리드·View 변수·Variant 조건(`0xEDxx`, snapshot 전용 대역의 빈 대역).
    pub const SNAPSHOT_GUIDES_BAND: u32 = 0xED00;
    /// semantic snapshot 속성 key: Frame node 객체의 가이드 하나(경로 tail = 가이드 StableId, 값 = 텍스트 원본 한 줄).
    pub const SNAPSHOT_NODE_GUIDE: u32 = 0xED01;
    /// semantic snapshot 속성 key: Frame node 객체의 레이아웃 그리드 목록(값 = 텍스트 원본 줄 목록, 순서 있는 값 하나).
    pub const SNAPSHOT_NODE_LAYOUT_GRIDS: u32 = 0xED02;
    /// semantic snapshot 속성 key: View 객체의 변수 하나(경로 tail = 변수 StableId, 값 = 변수 canonical bytes).
    pub const SNAPSHOT_VIEW_VARIABLE: u32 = 0xED10;
    /// semantic snapshot 속성 key: Variant 객체의 조건(값 = `VariantCondition` canonical bytes).
    pub const SNAPSHOT_VARIANT_CONDITION: u32 = 0xED11;
    /// semantic snapshot 속성 key: target root node 객체의 Binding 하나(경로 tail = binding StableId, 값 = binding canonical
    /// bytes, ADR-0162).
    pub const SNAPSHOT_NODE_BINDING: u32 = 0xED20;
}
