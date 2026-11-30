//! 생성 파일입니다. `schemas/plugin-host-api.idl.json`에서 `stellar-plugin-bindgen`이 만듭니다(ADR-0097).
//! 손으로 고치지 않습니다. IDL을 고친 뒤 `cargo run -p stellar-plugin-host --bin stellar-plugin-bindgen`을 실행합니다.

use crate::idl::{ParamSpec, ParamType};
use crate::permission::Permission;

/// Host API major version.
pub const HOST_API_VERSION: u32 = 1;

/// IDL 형식 버전.
pub const IDL_VERSION: u32 = 1;

/// RPC namespace.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Namespace {
    /// Host 정보. 권한이 필요 없습니다.
    Host,
    /// 문서 snapshot 읽기.
    Document,
    /// 문서 projection 조회.
    Query,
    /// CommandTransaction 적용.
    Command,
    /// Git 상태 읽기.
    Git,
    /// 플러그인 namespace 디렉터리(`plugins/<plugin-id>/`) 파일.
    File,
    /// network 요청. Host가 제공하는 network port로만 보냅니다.
    Network,
    /// 앱 편집 session 상태(현재 문서·선택·커서·viewport) 읽기. 값은 앱이 씁니다.
    Session,
}

impl Namespace {
    /// 모든 namespace(IDL 순).
    pub const ALL: [Namespace; 8] = [Namespace::Host, Namespace::Document, Namespace::Query, Namespace::Command, Namespace::Git, Namespace::File, Namespace::Network, Namespace::Session];

    /// IDL 이름.
    pub fn name(self) -> &'static str {
        match self {
            Namespace::Host => "host",
            Namespace::Document => "document",
            Namespace::Query => "query",
            Namespace::Command => "command",
            Namespace::Git => "git",
            Namespace::File => "file",
            Namespace::Network => "network",
            Namespace::Session => "session",
        }
    }
}

/// Host API method.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Method {
    /// `host.info`: Host API version, 플러그인 id, 유효 권한, RPC 상한.
    HostInfo,
    /// `document.read_snapshot`: 프로젝트 revision과 문서·페이지·View 개요(ops::query::project_structure).
    DocumentReadSnapshot,
    /// `document.watch`: 지금 프로젝트를 이 session의 semantic 기준점으로 잡습니다(ADR-0140 결정 6).
    DocumentWatch,
    /// `document.changes`: 기준점에서 지금까지의 semantic diff(stellar diff와 같은 투영)를 돌려주고 기준점을 지금으로 옮깁니다. 기준점이 없으면 not-watching.
    DocumentChanges,
    /// `query.tree_page`: 문서 트리 page(ops::query::document_tree_page).
    QueryTreePage,
    /// `query.node`: node 공통 필드와 속성(ops::query::node_detail).
    QueryNode,
    /// `query.tokens`: token 정의 집합(ops::query::tokens).
    QueryTokens,
    /// `query.components`: component 정의 집합(ops::query::components).
    QueryComponents,
    /// `command.apply`: stellar apply와 같은 ops::apply::apply. command object는 schemas/command-transaction.schema.json 형식입니다.
    CommandApply,
    /// `git.status`: stellar git status와 같은 ops::git::GitSession::status. index를 바꾸지 않습니다.
    GitStatus,
    /// `file.read`: UTF-8 텍스트 파일 읽기.
    FileRead,
    /// `file.write`: UTF-8 텍스트 파일 쓰기(임시 파일 뒤 rename).
    FileWrite,
    /// `file.list`: namespace 디렉터리의 파일 목록.
    FileList,
    /// `network.fetch`: https GET.
    NetworkFetch,
    /// `session.state`: 현재 문서, 선택(최대 1,000개와 전체 수), 커서(View 좌표), viewport.
    SessionState,
}

impl Method {
    /// 모든 method(IDL 순).
    pub const ALL: [Method; 15] = [
        Method::HostInfo,
        Method::DocumentReadSnapshot,
        Method::DocumentWatch,
        Method::DocumentChanges,
        Method::QueryTreePage,
        Method::QueryNode,
        Method::QueryTokens,
        Method::QueryComponents,
        Method::CommandApply,
        Method::GitStatus,
        Method::FileRead,
        Method::FileWrite,
        Method::FileList,
        Method::NetworkFetch,
        Method::SessionState,
    ];

    /// wire 이름(`namespace.method`).
    pub fn name(self) -> &'static str {
        match self {
            Method::HostInfo => "host.info",
            Method::DocumentReadSnapshot => "document.read_snapshot",
            Method::DocumentWatch => "document.watch",
            Method::DocumentChanges => "document.changes",
            Method::QueryTreePage => "query.tree_page",
            Method::QueryNode => "query.node",
            Method::QueryTokens => "query.tokens",
            Method::QueryComponents => "query.components",
            Method::CommandApply => "command.apply",
            Method::GitStatus => "git.status",
            Method::FileRead => "file.read",
            Method::FileWrite => "file.write",
            Method::FileList => "file.list",
            Method::NetworkFetch => "network.fetch",
            Method::SessionState => "session.state",
        }
    }

    /// namespace.
    pub fn namespace(self) -> Namespace {
        match self {
            Method::HostInfo => Namespace::Host,
            Method::DocumentReadSnapshot => Namespace::Document,
            Method::DocumentWatch => Namespace::Document,
            Method::DocumentChanges => Namespace::Document,
            Method::QueryTreePage => Namespace::Query,
            Method::QueryNode => Namespace::Query,
            Method::QueryTokens => Namespace::Query,
            Method::QueryComponents => Namespace::Query,
            Method::CommandApply => Namespace::Command,
            Method::GitStatus => Namespace::Git,
            Method::FileRead => Namespace::File,
            Method::FileWrite => Namespace::File,
            Method::FileList => Namespace::File,
            Method::NetworkFetch => Namespace::Network,
            Method::SessionState => Namespace::Session,
        }
    }

    /// 필요 권한(`None`이면 권한 없음).
    pub fn permission(self) -> Option<Permission> {
        match self {
            Method::HostInfo => None,
            Method::DocumentReadSnapshot => Some(Permission::DocumentRead),
            Method::DocumentWatch => Some(Permission::DocumentRead),
            Method::DocumentChanges => Some(Permission::DocumentRead),
            Method::QueryTreePage => Some(Permission::DocumentRead),
            Method::QueryNode => Some(Permission::DocumentRead),
            Method::QueryTokens => Some(Permission::DocumentRead),
            Method::QueryComponents => Some(Permission::DocumentRead),
            Method::CommandApply => Some(Permission::DocumentApply),
            Method::GitStatus => Some(Permission::GitRead),
            Method::FileRead => Some(Permission::File),
            Method::FileWrite => Some(Permission::File),
            Method::FileList => Some(Permission::File),
            Method::NetworkFetch => Some(Permission::Network),
            Method::SessionState => Some(Permission::DocumentRead),
        }
    }

    /// 결과 record 이름.
    pub fn result_type(self) -> &'static str {
        match self {
            Method::HostInfo => "HostInfo",
            Method::DocumentReadSnapshot => "ProjectSnapshot",
            Method::DocumentWatch => "DocumentWatch",
            Method::DocumentChanges => "DocumentChanges",
            Method::QueryTreePage => "TreePage",
            Method::QueryNode => "NodeDetail",
            Method::QueryTokens => "DefinitionSet",
            Method::QueryComponents => "DefinitionSet",
            Method::CommandApply => "ApplyResult",
            Method::GitStatus => "GitStatus",
            Method::FileRead => "FileContent",
            Method::FileWrite => "FileWritten",
            Method::FileList => "FileList",
            Method::NetworkFetch => "NetworkResponse",
            Method::SessionState => "SessionState",
        }
    }

    /// 매개변수 표(IDL 순).
    pub fn params(self) -> &'static [ParamSpec] {
        match self {
            Method::HostInfo => &[],
            Method::DocumentReadSnapshot => &[],
            Method::DocumentWatch => &[],
            Method::DocumentChanges => &[],
            Method::QueryTreePage => &[ParamSpec { name: "document", ty: ParamType::Id, required: true }, ParamSpec { name: "cursor", ty: ParamType::String, required: false }, ParamSpec { name: "limit", ty: ParamType::U32, required: false }],
            Method::QueryNode => &[ParamSpec { name: "document", ty: ParamType::Id, required: true }, ParamSpec { name: "node", ty: ParamType::Id, required: true }],
            Method::QueryTokens => &[],
            Method::QueryComponents => &[],
            Method::CommandApply => &[ParamSpec { name: "base_revision", ty: ParamType::Revision, required: true }, ParamSpec { name: "document", ty: ParamType::Id, required: true }, ParamSpec { name: "commands", ty: ParamType::JsonList, required: true }, ParamSpec { name: "dry_run", ty: ParamType::Bool, required: false }],
            Method::GitStatus => &[ParamSpec { name: "cursor", ty: ParamType::String, required: false }, ParamSpec { name: "limit", ty: ParamType::U32, required: false }],
            Method::FileRead => &[ParamSpec { name: "path", ty: ParamType::String, required: true }],
            Method::FileWrite => &[ParamSpec { name: "path", ty: ParamType::String, required: true }, ParamSpec { name: "text", ty: ParamType::String, required: true }],
            Method::FileList => &[],
            Method::NetworkFetch => &[ParamSpec { name: "url", ty: ParamType::String, required: true }],
            Method::SessionState => &[],
        }
    }

    /// wire 이름으로 찾습니다.
    pub fn from_name(name: &str) -> Option<Method> {
        Method::ALL.into_iter().find(|m| m.name() == name)
    }
}

/// Host → 플러그인 event.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Event {
    /// `document.changed`: 프로젝트 revision이 바뀌었습니다. 변경 내용은 document.changes로 가져옵니다.
    DocumentChanged,
    /// `session.changed`: 편집 session 상태가 바뀌었습니다. 100ms 안의 변경은 최신 값 하나로 합칩니다.
    SessionChanged,
}

impl Event {
    /// 모든 event(IDL 순).
    pub const ALL: [Event; 2] = [Event::DocumentChanged, Event::SessionChanged];

    /// wire 이름.
    pub fn name(self) -> &'static str {
        match self {
            Event::DocumentChanged => "document.changed",
            Event::SessionChanged => "session.changed",
        }
    }

    /// 받는 데 필요한 권한(`None`이면 권한 없음).
    pub fn permission(self) -> Option<Permission> {
        match self {
            Event::DocumentChanged => Some(Permission::DocumentRead),
            Event::SessionChanged => Some(Permission::DocumentRead),
        }
    }

    /// payload record 이름.
    pub fn payload_type(self) -> &'static str {
        match self {
            Event::DocumentChanged => "DocumentChangedEvent",
            Event::SessionChanged => "SessionState",
        }
    }

    /// 같은 event를 보내는 최소 간격(ms).
    pub fn min_interval_ms(self) -> u64 {
        match self {
            Event::DocumentChanged => 100,
            Event::SessionChanged => 100,
        }
    }

    /// wire 이름으로 찾습니다.
    pub fn from_name(name: &str) -> Option<Event> {
        Event::ALL.into_iter().find(|e| e.name() == name)
    }
}
