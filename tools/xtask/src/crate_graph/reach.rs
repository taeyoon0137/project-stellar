//! workspace manifest 전체 검사와 전이 도달 금지 규칙 (XXIX.1.1).
//!
//! - 직접 edge: `[dependencies]`뿐 아니라 build·dev·target 한정 표의 내부 의존도
//!   [`super::allowed_edges`] 정책을 따라야 합니다.
//! - 전이 도달: ADR-0005 §8 "전이적으로도 도달 금지" 열을 [`FORBIDDEN_REACH`]로 인코딩합니다.
//!   crate X의 도달 집합은 X 자신의 모든 표(dev 포함) 의존에서 시작해, 그 뒤로는 의존 crate를
//!   빌드할 때 함께 빌드되는 normal·build 의존(target 한정 포함)만 따라갑니다. 의존 crate의
//!   dev 의존은 X를 빌드할 때 빌드되지 않으므로 따라가지 않습니다.
//!
//! 탐색은 방문 집합을 쓰는 반복 BFS이며, 결과는 이름 순으로 정렬해 결정적입니다.

use std::collections::{BTreeMap, BTreeSet, HashMap, VecDeque};

use super::manifest::{ManifestEdge, WorkspaceGraph};
use super::{allowed_edges, GraphViolation};

/// 한 crate가 전이적으로도 도달하면 안 되는 crate 목록.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ReachBan {
    pub from: &'static str,
    pub never_reach: &'static [&'static str],
}

/// ADR-0005 §8 crate 배치 표의 "전이적으로도 도달 금지" 열.
///
/// 아직 workspace에 없는 crate의 규칙은 그 crate가 추가되는 순간부터 적용됩니다.
/// `stellar-ffi`는 이 열 대신 타입 변환 금지 inventory로 보완하므로 규칙이 없습니다.
pub const FORBIDDEN_REACH: &[ReachBan] = &[
    ReachBan {
        from: "stellar-mcp-core",
        never_reach: &[
            "stellar-agent-host",
            "stellar-runtime",
            "stellar-ffi",
            "stellar-agent-edit",
        ],
    },
    ReachBan {
        from: "stellar-ops",
        never_reach: &[
            "stellar-local-ipc",
            "stellar-agent-protocol",
            "stellar-mcp-core",
            "stellar-mcp",
            "stellar-agent-host",
            "stellar-ffi",
            "stellar-agent-edit",
        ],
    },
    ReachBan {
        from: "stellar-cli",
        never_reach: &[
            "stellar-local-ipc",
            "stellar-agent-protocol",
            "stellar-mcp-core",
            "stellar-mcp",
            "stellar-agent-host",
            "stellar-agent-edit",
        ],
    },
    ReachBan {
        from: "stellar-local-ipc",
        never_reach: &[
            "stellar-document",
            "stellar-commands",
            "stellar-ops",
            "stellar-agent-edit",
        ],
    },
    ReachBan {
        from: "stellar-agent-protocol",
        never_reach: &[
            "stellar-commands",
            "stellar-document",
            "stellar-ops",
            "stellar-agent-host",
            "stellar-agent-edit",
        ],
    },
    ReachBan {
        from: "stellar-mcp",
        never_reach: &["stellar-agent-host", "stellar-ffi", "stellar-agent-edit"],
    },
    ReachBan {
        from: "stellar-runtime",
        never_reach: &["stellar-mcp-core"],
    },
    ReachBan {
        from: "stellar-agent-host",
        never_reach: &[
            "stellar-document",
            "stellar-commands",
            "stellar-history",
            "stellar-storage",
            "stellar-ops",
            "stellar-agent-edit",
        ],
    },
    // 앱 쪽 에이전트 편집 crate(ADR-0112): 앱 사용자 UI 전용 상태(권한 응답, 출처 표시 정리, 되돌리기)를 갖습니다.
    // 에이전트 경로 crate(위 행들)는 여기에 닿지 않고, 이 crate도 MCP 브리지·CLI 호스트·runtime·셸 경계에 닿지
    // 않습니다.
    ReachBan {
        from: "stellar-agent-edit",
        never_reach: &[
            "stellar-mcp-core",
            "stellar-mcp",
            "stellar-local-ipc",
            "stellar-agent-host",
            "stellar-runtime",
            "stellar-ffi",
        ],
    },
    // 파일 parser worker(ADR-0143): 신뢰하지 않는 bytes만 받는 process라 프로젝트·저장 진입점·runtime·셸 경계·에이전트
    // 경로 crate를 갖지 않습니다. 문서 model은 PNG decoder(export → scene)를 통해 함께 빌드됩니다.
    ReachBan {
        from: "stellar-parser-worker",
        never_reach: &[
            "stellar-project",
            "stellar-ops",
            "stellar-runtime",
            "stellar-ffi",
            "stellar-local-ipc",
            "stellar-mcp-core",
            "stellar-agent-host",
            "stellar-agent-edit",
        ],
    },
];

/// 저장소 정책(허용 edge + ADR-0005 §8 전이 금지)으로 workspace graph를 검사합니다.
pub fn check_workspace_graph(graph: &WorkspaceGraph) -> Vec<GraphViolation> {
    check_workspace_graph_with(&allowed_edges(), FORBIDDEN_REACH, graph)
}

/// 주어진 정책으로 workspace graph를 검사합니다(빈 Vec = 통과).
///
/// 보고 순서: 정책에 없는 package(`unknown-crate`), 허용되지 않은 직접 edge(`forbidden-edge`,
/// 선언된 표 표기 포함), 전이 도달 위반(`forbidden-reach`, 경로 포함).
pub fn check_workspace_graph_with(
    allowed: &HashMap<&'static str, Vec<&'static str>>,
    bans: &[ReachBan],
    graph: &WorkspaceGraph,
) -> Vec<GraphViolation> {
    let mut violations = Vec::new();
    for package in &graph.packages {
        if !allowed.contains_key(package.as_str()) {
            violations.push(GraphViolation::new(
                "unknown-crate",
                format!("정책에 없는 crate: {package}"),
            ));
        }
    }
    for edge in &graph.edges {
        let Some(deps) = allowed.get(edge.from.as_str()) else {
            if !graph.packages.contains(&edge.from) {
                violations.push(GraphViolation::new(
                    "unknown-crate",
                    format!("정책에 없는 crate: {}", edge.from),
                ));
            }
            continue;
        };
        if !deps.contains(&edge.to.as_str()) {
            violations.push(GraphViolation::new(
                "forbidden-edge",
                format!(
                    "허용되지 않은 의존 edge: {} -> {} ({})",
                    edge.from,
                    edge.to,
                    edge.table.label()
                ),
            ));
        }
    }
    violations.extend(check_reach(bans, &graph.edges));
    violations
}

/// 전이 도달 금지 규칙을 검사합니다.
pub fn check_reach(bans: &[ReachBan], edges: &[ManifestEdge]) -> Vec<GraphViolation> {
    let mut first_hop: BTreeMap<&str, BTreeSet<&str>> = BTreeMap::new();
    let mut propagating: BTreeMap<&str, BTreeSet<&str>> = BTreeMap::new();
    for edge in edges {
        first_hop
            .entry(edge.from.as_str())
            .or_default()
            .insert(edge.to.as_str());
        if edge.table.kind.propagates() {
            propagating
                .entry(edge.from.as_str())
                .or_default()
                .insert(edge.to.as_str());
        }
    }
    let mut violations = Vec::new();
    for ban in bans {
        let Some(start) = first_hop.get(ban.from) else {
            continue;
        };
        let parents = bfs(ban.from, start, &propagating);
        let mut targets: Vec<&str> = ban.never_reach.to_vec();
        targets.sort_unstable();
        for target in targets {
            if parents.contains_key(target) {
                let path = path_to(ban.from, target, &parents);
                violations.push(GraphViolation::new(
                    "forbidden-reach",
                    format!(
                        "전이 도달 금지 위반: {} (ADR-0005 §8: {}는 {}에 도달할 수 없음)",
                        path.join(" -> "),
                        ban.from,
                        target
                    ),
                ));
            }
        }
    }
    violations
}

/// `from`에서 시작해 도달하는 crate마다 BFS 부모를 기록합니다(`from` 자신은 제외).
fn bfs<'a>(
    from: &'a str,
    start: &BTreeSet<&'a str>,
    propagating: &BTreeMap<&'a str, BTreeSet<&'a str>>,
) -> BTreeMap<&'a str, &'a str> {
    let mut parents: BTreeMap<&str, &str> = BTreeMap::new();
    let mut queue: VecDeque<&str> = VecDeque::new();
    for &dep in start {
        if dep != from && !parents.contains_key(dep) {
            parents.insert(dep, from);
            queue.push_back(dep);
        }
    }
    while let Some(node) = queue.pop_front() {
        let Some(nexts) = propagating.get(node) else {
            continue;
        };
        for &next in nexts {
            if next != from && !parents.contains_key(next) {
                parents.insert(next, node);
                queue.push_back(next);
            }
        }
    }
    parents
}

/// `from`이 실제 graph에서 도달하는 crate와 그 최단 경로(`from -> ... -> crate`). 시작은 `from`의 모든 표,
/// 그 뒤는 normal·build 의존만 따라갑니다([`check_reach`]와 같은 규칙, XXIV.4.7).
pub fn reach_paths(from: &str, edges: &[ManifestEdge]) -> BTreeMap<String, Vec<String>> {
    let mut start: BTreeSet<&str> = BTreeSet::new();
    let mut propagating: BTreeMap<&str, BTreeSet<&str>> = BTreeMap::new();
    for edge in edges {
        if edge.from == from {
            start.insert(edge.to.as_str());
        }
        if edge.table.kind.propagates() {
            propagating
                .entry(edge.from.as_str())
                .or_default()
                .insert(edge.to.as_str());
        }
    }
    let parents = bfs(from, &start, &propagating);
    parents
        .keys()
        .map(|target| {
            (
                (*target).to_string(),
                path_to(from, target, &parents)
                    .into_iter()
                    .map(str::to_string)
                    .collect(),
            )
        })
        .collect()
}

/// BFS 부모 기록으로 `from -> ... -> target` 경로를 복원합니다.
fn path_to<'a>(
    from: &'a str,
    target: &'a str,
    parents: &BTreeMap<&'a str, &'a str>,
) -> Vec<&'a str> {
    let mut path = vec![target];
    let mut node = target;
    // 부모 사슬 길이는 방문한 crate 수를 넘지 않습니다.
    for _ in 0..=parents.len() {
        match parents.get(node) {
            Some(&parent) if parent == from => {
                path.push(from);
                break;
            }
            Some(&parent) => {
                path.push(parent);
                node = parent;
            }
            None => break,
        }
    }
    path.reverse();
    path
}

/// 허용 정책 graph에서 `from`이 도달할 수 있는 crate 집합(정책 자체 검사용).
pub fn policy_reach(
    allowed: &HashMap<&'static str, Vec<&'static str>>,
    from: &str,
) -> BTreeSet<&'static str> {
    let mut seen = BTreeSet::new();
    let mut queue: VecDeque<&str> = VecDeque::from([from]);
    while let Some(node) = queue.pop_front() {
        for &dep in allowed.get(node).map(Vec::as_slice).unwrap_or_default() {
            if seen.insert(dep) {
                queue.push_back(dep);
            }
        }
    }
    seen
}
