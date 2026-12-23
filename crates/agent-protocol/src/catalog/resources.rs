//! MCP read resource 정의 (XIX.2.1, XIX.9.2).
//!
//! 아키텍처 §31.2 대표 Resources(프로젝트 구조, 현재 문서와 선택 영역, 컴포넌트, 토큰, Target
//! Profile, Git 상태)를 MCP 명세 2025-11-25 "Resources"의 resource·resource template 형태로 정의합니다.
//! 모든 내용은 `application/json` 한 개 text content이고, 내용 JSON Schema(draft 2020-12)를 함께 둡니다.
//!
//! - URI scheme은 `stellar`이며 프로젝트를 고르는 segment가 없습니다. 모든 resource는 세션에 결합된
//!   승인 프로젝트 하나 범위입니다(XIX.2.5).
//! - `availability`는 backend(ADR-0005 §3)별 제공 여부입니다. 선택 영역과 현재 문서는 창 세션이
//!   있어야 하므로 attached 전용입니다. `All`인 resource는 headless 읽기 backend가 모두 구현합니다.
//! - 큰 내용(문서 트리)은 page 단위입니다(XIX.2.2). 모든 내용에는 revision이 있습니다.
//!
//! JSON 목록(`resources/list`·`resources/templates/list`)은 mcp-core가 이 정의에서 생성합니다.

/// resource 내용 MIME type.
pub const MIME_JSON: &str = "application/json";

/// resource를 제공하는 backend.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Availability {
    /// headless 읽기 backend와 attached backend 모두.
    All,
    /// attached backend(실행 중 앱의 창 세션)만.
    AttachedOnly,
    /// headless 읽기 backend만.
    HeadlessOnly,
}

impl Availability {
    /// 고정 이름.
    pub fn name(self) -> &'static str {
        match self {
            Availability::All => "all",
            Availability::AttachedOnly => "attached-only",
            Availability::HeadlessOnly => "headless-only",
        }
    }

    /// `backend`에서 제공하는지.
    pub fn includes(self, backend: Backend) -> bool {
        match self {
            Availability::All => true,
            Availability::AttachedOnly => backend == Backend::Attached,
            Availability::HeadlessOnly => backend == Backend::Headless,
        }
    }
}

/// 세션 backend(ADR-0005 §3, 세션 시작 시 고정).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Backend {
    /// 앱 없이 실행한 headless 읽기 backend.
    Headless,
    /// 실행 중 앱에 붙은 attached backend.
    Attached,
}

/// resource 정의 하나.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ResourceDef {
    /// MCP `name`(목록 안에서 고유).
    pub name: &'static str,
    /// MCP `title`.
    pub title: &'static str,
    /// MCP `description`.
    pub description: &'static str,
    /// 고정 URI(`template`이 거짓) 또는 RFC 6570 URI template.
    pub uri: &'static str,
    /// URI template인지(`resources/templates/list`).
    pub template: bool,
    /// 제공 backend.
    pub availability: Availability,
    /// page 단위 내용인지(XIX.2.2).
    pub paginated: bool,
    /// 내용 JSON Schema(draft 2020-12) 원문.
    pub content_schema: &'static str,
}

/// 공통 revision schema 조각(XXIV.4.2 revision 표기).
macro_rules! revision_schema {
    () => {
        r#"{"type":"object","additionalProperties":false,"required":["token","generation","hash"],"properties":{"token":{"type":"string","pattern":"^g(0|(0|[1-9][0-9]*):sha256:[0-9a-f]{64})$"},"generation":{"type":"integer","minimum":0},"hash":{"type":["string","null"]}}}"#
    };
}

/// 정의된 read resource(고정 순서).
pub const RESOURCES: &[ResourceDef] = &[
    ResourceDef {
        name: "project-structure",
        title: "Project structure",
        description: "문서·페이지·View 개요와 저장 chunk 요약",
        uri: "stellar://project/structure",
        template: false,
        availability: Availability::All,
        paginated: false,
        content_schema: concat!(
            r#"{"$schema":"https://json-schema.org/draft/2020-12/schema","type":"object","additionalProperties":false,"required":["revision","documents","chunks","issues"],"properties":{"revision":"#,
            revision_schema!(),
            r#","documents":{"type":"array","items":{"type":"object","required":["id","name","pages"],"properties":{"id":{"type":"string"},"name":{"type":"string"},"pages":{"type":"array"}}}},"chunks":{"type":"array","items":{"type":"object","required":["kind","code","count"]}},"issues":{"type":"array","items":{"type":"object","additionalProperties":false,"required":["severity","code","message","path","line","column"],"properties":{"severity":{"type":"string"},"code":{"type":"string"},"message":{"type":"string"},"path":{"type":["string","null"]},"line":{"type":["integer","null"]},"column":{"type":["integer","null"]}}}}}}"#
        ),
    },
    ResourceDef {
        name: "current-document",
        title: "Current document",
        description: "결합된 창의 현재 문서 트리 한 page(깊이 우선, cursor 분할)",
        uri: "stellar://document/current{?cursor,limit}",
        template: true,
        availability: Availability::AttachedOnly,
        paginated: true,
        content_schema: concat!(
            r#"{"$schema":"https://json-schema.org/draft/2020-12/schema","type":"object","additionalProperties":false,"required":["revision","document","total","offset","limit","items","next_cursor"],"properties":{"revision":"#,
            revision_schema!(),
            r#","document":{"type":"string"},"total":{"type":"integer","minimum":0},"offset":{"type":"integer","minimum":0},"limit":{"type":"integer","minimum":1},"items":{"type":"array","items":{"type":"object","required":["id","parent","depth","kind"]}},"next_cursor":{"type":["string","null"]}}}"#
        ),
    },
    ResourceDef {
        name: "document",
        title: "Document",
        description: "문서 하나의 트리 한 page(깊이 우선, cursor 분할)",
        uri: "stellar://documents/{document}{?cursor,limit}",
        template: true,
        availability: Availability::All,
        paginated: true,
        content_schema: concat!(
            r#"{"$schema":"https://json-schema.org/draft/2020-12/schema","type":"object","additionalProperties":false,"required":["revision","document","total","offset","limit","items","next_cursor"],"properties":{"revision":"#,
            revision_schema!(),
            r#","document":{"type":"string"},"total":{"type":"integer","minimum":0},"offset":{"type":"integer","minimum":0},"limit":{"type":"integer","minimum":1},"items":{"type":"array","items":{"type":"object","required":["id","parent","depth","kind"]}},"next_cursor":{"type":["string","null"]}}}"#
        ),
    },
    ResourceDef {
        name: "selection",
        title: "Selection",
        description: "결합된 창의 현재 선택 node 목록",
        uri: "stellar://selection",
        template: false,
        availability: Availability::AttachedOnly,
        paginated: false,
        content_schema: concat!(
            r#"{"$schema":"https://json-schema.org/draft/2020-12/schema","type":"object","additionalProperties":false,"required":["revision","document","nodes"],"properties":{"revision":"#,
            revision_schema!(),
            r#","document":{"type":["string","null"]},"nodes":{"type":"array","items":{"type":"string"}}}}"#
        ),
    },
    ResourceDef {
        name: "components",
        title: "Components",
        description: "컴포넌트 원본 요약. 다음 페이지는 응답의 next_cursor로 읽습니다.",
        uri: "stellar://components",
        template: false,
        availability: Availability::All,
        paginated: true,
        content_schema: concat!(
            r#"{"$schema":"https://json-schema.org/draft/2020-12/schema","type":"object","additionalProperties":false,"required":["revision","chunk_count","component_source_hash","total","offset","limit","entries","next_cursor"],"properties":{"revision":"#,
            revision_schema!(),
            r#","chunk_count":{"type":"integer","minimum":0},"component_source_hash":{"type":"string","pattern":"^sha256:[0-9a-f]{64}$"},"total":{"type":"integer","minimum":0},"offset":{"type":"integer","minimum":0},"limit":{"type":"integer","minimum":1},"next_cursor":{"type":["string","null"]},"entries":{"type":"array","items":{"type":"object","additionalProperties":false,"required":["id","root","node_count","name","width","height","background","source_hash"],"properties":{"id":{"type":"string"},"root":{"type":"string"},"node_count":{"type":"integer","minimum":1},"name":{"type":"string"},"width":{"type":"string"},"height":{"type":"string"},"background":{"type":["string","null"]},"source_hash":{"type":"string","pattern":"^sha256:[0-9a-f]{64}$"}}}}}}"#
        ),
    },
    ResourceDef {
        name: "component",
        title: "Component definition",
        description: "ID로 선택한 공유 정의의 node 트리 한 페이지와 종류별 저장 속성·Binding",
        uri: "stellar://components/{component}{?cursor,limit}",
        template: true,
        availability: Availability::All,
        paginated: true,
        content_schema: concat!(
            r#"{"$schema":"https://json-schema.org/draft/2020-12/schema","type":"object","additionalProperties":false,"required":["revision","component","root","name","source_hash","component_source_hash","total","offset","limit","nodes","next_cursor"],"properties":{"revision":"#,
            revision_schema!(),
            r#","component":{"type":"string"},"root":{"type":"string"},"name":{"type":"string"},"source_hash":{"type":"string","pattern":"^sha256:[0-9a-f]{64}$"},"component_source_hash":{"type":"string","pattern":"^sha256:[0-9a-f]{64}$"},"total":{"type":"integer","minimum":0},"offset":{"type":"integer","minimum":0},"limit":{"type":"integer","minimum":1},"nodes":{"type":"array","items":{"type":"object","additionalProperties":false,"required":["id","parent","order_key","display_name","kind","visible","locked","payload","bindings"],"properties":{"id":{"type":"string"},"parent":{"type":["string","null"]},"order_key":{"type":"string"},"display_name":{"type":"string"},"kind":{"type":"string"},"visible":{"type":"boolean"},"locked":{"type":"boolean"},"payload":true,"bindings":{"type":["array","null"],"items":{"type":"object","required":["id","property","value_type","owner"]}}},"oneOf":[{"properties":{"kind":{"const":"frame"},"payload":{"type":"object","additionalProperties":false,"required":["width","height","border-top-left-radius","border-top-right-radius","border-bottom-right-radius","border-bottom-left-radius","transform","clipping","background","border-color","border-width","layout-mode"],"properties":{"width":{"type":"string"},"height":{"type":"string"},"border-top-left-radius":{"type":"string"},"border-top-right-radius":{"type":"string"},"border-bottom-right-radius":{"type":"string"},"border-bottom-left-radius":{"type":"string"},"transform":{"type":"string"},"background":{"type":"string"},"border-color":{"type":"string"},"border-width":{"type":"string"},"clipping":{"pattern":"^(disabled|frame-bounds|path [0-9a-f]{8}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{12})$","type":"string"},"layout-mode":{"pattern":"^(none|[0-9a-f]{8}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{12})$","type":"string"}}}}},{"properties":{"kind":{"const":"fragment"},"payload":{"const":"none"}}},{"properties":{"kind":{"const":"rectangle"},"payload":{"type":"object","maxProperties":6,"additionalProperties":{"type":"string"},"required":["width","height","border-top-left-radius","border-top-right-radius","border-bottom-right-radius","border-bottom-left-radius"]}}},{"properties":{"kind":{"const":"ellipse"},"payload":{"type":"object","maxProperties":4,"additionalProperties":{"type":"string"},"required":["width","height","origin-x","origin-y"]}}},{"properties":{"kind":{"const":"line"},"payload":{"type":"object","maxProperties":5,"additionalProperties":{"type":"string"},"required":["x1","y1","x2","y2","stroke-linecap"]}}},{"properties":{"kind":{"const":"polygon"},"payload":{"type":"object","maxProperties":7,"additionalProperties":{"type":"string"},"required":["width","height","polygon-sides","polygon-rotation","polygon-corner-radius","origin-x","origin-y"]}}},{"properties":{"kind":{"const":"path"},"payload":{"type":"object","additionalProperties":false,"required":["fill-rule","commands"],"properties":{"fill-rule":{"enum":["nonzero","evenodd"]},"commands":{"type":"array","items":{"type":"string"}}}}}},{"properties":{"kind":{"const":"text"},"payload":{"type":"object","additionalProperties":false,"required":["content","paragraphs","style-runs"],"properties":{"content":{"type":"string"},"paragraphs":{"type":"array","items":{"type":"string"}},"style-runs":{"type":"array","items":{"type":"string"}}}}}},{"properties":{"kind":{"const":"image"},"payload":{"type":"object","maxProperties":7,"additionalProperties":{"type":"string"},"required":["image-asset","width","height","object-fit","image-rendering","image-crop","image-color-space"]}}},{"properties":{"kind":{"const":"component-instance"},"payload":{"type":"object","additionalProperties":false,"required":["component","property-overrides","slot-overrides"],"properties":{"component":{"type":"string"},"property-overrides":{"type":"array","items":{"type":"object","maxProperties":4,"additionalProperties":{"type":"string"},"required":["path","property","type","value"]}},"slot-overrides":{"type":"array","items":{"type":"object","maxProperties":2,"additionalProperties":{"type":"string"},"required":["slot","content"]}}}}}}]}},"next_cursor":{"type":["string","null"]}}}"#
        ),
    },
    ResourceDef {
        name: "tokens",
        title: "Tokens",
        description: "token 집합 항목",
        uri: "stellar://tokens",
        template: false,
        availability: Availability::All,
        paginated: false,
        content_schema: concat!(
            r#"{"$schema":"https://json-schema.org/draft/2020-12/schema","type":"object","additionalProperties":false,"required":["revision","chunk_count","entries"],"properties":{"revision":"#,
            revision_schema!(),
            r#","chunk_count":{"type":"integer","minimum":0},"entries":{"type":"array"}}}"#
        ),
    },
    ResourceDef {
        name: "target-profiles",
        title: "Target profiles",
        description: "stellar.yaml의 Target Profile 목록",
        uri: "stellar://target-profiles",
        template: false,
        availability: Availability::All,
        paginated: false,
        content_schema: concat!(
            r#"{"$schema":"https://json-schema.org/draft/2020-12/schema","type":"object","additionalProperties":false,"required":["revision","profiles"],"properties":{"revision":"#,
            revision_schema!(),
            r#","profiles":{"type":"array","items":{"type":"object","required":["id","platform","minimum_os","baseline","legacy","default","profile_schema_version","registry_version","apple_platform","api_level","ui_system_version","capability_set_version"]}}}}"#
        ),
    },
    ResourceDef {
        name: "component-uses",
        title: "Component uses",
        description: "저장된 텍스트 프로젝트에서 컴포넌트의 공개 속성, 직접 배치한 인스턴스와 맞지 않는 override의 위치",
        uri: "stellar://component-uses/{component}{?cursor,limit}",
        template: true,
        availability: Availability::HeadlessOnly,
        paginated: true,
        content_schema: concat!(
            r#"{"$schema":"https://json-schema.org/draft/2020-12/schema","type":"object","additionalProperties":false,"required":["revision","component","source_digest","total","offset","limit","entries","next_cursor"],"properties":{"revision":"#,
            revision_schema!(),
            r#","component":{"type":"string"},"source_digest":{"type":"string","pattern":"^sha256:[0-9a-f]{64}$"},"total":{"type":"integer","minimum":1},"offset":{"type":"integer","minimum":0},"limit":{"type":"integer","minimum":1},"next_cursor":{"type":["string","null"]},"entries":{"type":"array","items":{"type":"object","required":["kind"],"properties":{"file":{"type":"string"},"line":{"type":"string","pattern":"^[1-9][0-9]*$"}},"oneOf":[{"required":["node","name"],"properties":{"kind":{"const":"definition"},"node":{"type":"string"},"name":{"type":"string"}}},{"required":["property","declaration","file","line"],"properties":{"kind":{"const":"public-property"},"property":{"type":"string"},"declaration":{"type":"object","required":["id","name","visibility","value_type"],"oneOf":[{"required":["default_expression","default_type","default"]},{"required":["default_expression","default_formula"]},{"required":["default_ast"]}],"properties":{"visibility":{"const":"public"}},"additionalProperties":{"type":"string"}}}},{"required":["node","overrides"],"oneOf":[{"required":["document"]},{"required":["owner_component"]}],"properties":{"kind":{"const":"instance"},"node":{"type":"string"},"document":{"type":"string"},"owner_component":{"type":"string"},"overrides":{"type":"array","items":{"type":"object","additionalProperties":false,"required":["property","value"],"properties":{"property":{"type":"string"},"value":{"type":"string"},"diagnostic":{"enum":["nested-access","unknown-property","private-property","value-type-mismatch"]},"path":{"type":"array","items":{"type":"string"}}}}}}}],"unevaluatedProperties":false}}}}"#
        ),
    },
    ResourceDef {
        name: "git-status",
        title: "Git status",
        description: "작업 트리 Git 상태 요약(경로·URL 없이 semantic 변경 수)",
        uri: "stellar://git/status",
        template: false,
        availability: Availability::All,
        paginated: false,
        content_schema: concat!(
            r#"{"$schema":"https://json-schema.org/draft/2020-12/schema","type":"object","additionalProperties":false,"required":["revision","branch","clean","staged","unstaged","conflicted"],"properties":{"revision":"#,
            revision_schema!(),
            r#","branch":{"type":["string","null"]},"clean":{"type":"boolean"},"staged":{"type":"integer","minimum":0},"unstaged":{"type":"integer","minimum":0},"conflicted":{"type":"integer","minimum":0}}}"#
        ),
    },
];

/// 이름으로 정의를 찾습니다.
pub fn resource(name: &str) -> Option<&'static ResourceDef> {
    RESOURCES.iter().find(|r| r.name == name)
}
