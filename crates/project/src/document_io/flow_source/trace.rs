//! Project only the selected route. Expectations are read separately, after
//! resolving the current design. Execution and visit numbers are local to this read.
use super::super::text_codec::{mapping as object, scalar};
use super::*;

impl Flow {
    // Unlike completions, failures can originate in an unhandled nested call.
    pub(super) fn accepts_outcome(&self, library: &Library, code: &str) -> bool {
        if matches!(code, "cancelled" | "crash") || self.outcomes.contains_key(code) {
            return true;
        }
        let mut pending = vec![(self, true)];
        let mut seen = BTreeSet::new();
        while let Some((flow, same_parent)) = pending.pop() {
            if !seen.insert((flow.id, same_parent)) {
                continue;
            }
            if flow
                .outcomes
                .get(code)
                .is_some_and(|kind| kind == "failure")
            {
                return true;
            }
            // A nested call creates a new boundary for its successors.
            if same_parent {
                if records(&flow.source, "routes")
                    .iter()
                    .flat_map(|route| records(route, "steps"))
                    .filter(|step| step.get("forward").and_then(Y::as_scalar) == Some(code))
                    .filter_map(|step| library.get(&identity(step, "handoff").ok()?))
                    .any(|target| {
                        target
                            .flow
                            .outcomes
                            .get(code)
                            .is_some_and(|kind| kind == "completion")
                    })
                {
                    return true;
                }
                pending.extend(
                    design::handoffs(&flow.source)
                        .filter_map(|id| library.get(&id))
                        .map(|source| (&source.flow, true)),
                );
            }
            for call in &flow.calls {
                if !call.handled.iter().any(|name| name == code) {
                    if let Some(target) = library.get(&call.target) {
                        pending.push((&target.flow, false));
                    }
                }
            }
        }
        false
    }
}

fn records<'a>(source: &'a Y, key: &str) -> &'a [Y] {
    source.get(key).and_then(Y::as_sequence).unwrap_or_default()
}

const MAX_ROUTE_STEPS: usize = 4096;

#[derive(Default)]
struct Trace {
    sources: BTreeSet<StableId>,
    indices: BTreeMap<(StableId, &'static str), BTreeMap<StableId, usize>>,
    stack: Vec<StableId>,
    steps: usize,
    actual: Vec<Y>,
    events: Vec<Y>,
    branches: Vec<Y>,
    bytes: usize,
}

type Handler<'a> = dyn FnMut(&mut Trace, &str, Option<&Y>) -> Result<bool, Error> + 'a;

enum Exit<'a> {
    End,
    Failure(&'a str, Option<&'a Y>),
    Handoff(&'a Y, String),
}

struct Outcome<'a> {
    code: &'a str,
    value: Option<&'a Y>,
    failure: bool,
}

impl<'a> Exit<'a> {
    fn outcome(&self, target: &Flow, step: &'a Y) -> Result<Option<Outcome<'a>>, Error> {
        if let Self::Failure(code, value) = *self {
            return Ok(Some(Outcome {
                code,
                value,
                failure: true,
            }));
        }
        let Some(code) = step.get("outcome").and_then(Y::as_scalar) else {
            return Ok(None);
        };
        let failure = match target.outcomes.get(code).map(String::as_str) {
            _ if matches!(code, "cancelled" | "crash") => true,
            Some("completion") => false,
            Some("failure") => true,
            _ => return Err(invalid(format!("Unknown outcome {code} for {}", target.id))),
        };
        if failure && matches!(self, Self::Handoff(..)) {
            return Err(invalid("Only completion can start a handoff"));
        }
        Ok(Some(Outcome {
            code,
            value: step.get("value"),
            failure,
        }))
    }
}

impl Trace {
    // Build each lookup once and only for definitions on the chosen route.
    fn find<'a>(
        &mut self,
        flow: &'a Flow,
        key: &'static str,
        id: StableId,
    ) -> Result<(usize, &'a Y), Error> {
        let items = records(&flow.source, key);
        let index = self.indices.entry((flow.id, key)).or_insert_with(|| {
            items
                .iter()
                .enumerate()
                .filter_map(|(i, item)| identity(item, "id").ok().map(|id| (id, i)))
                .collect()
        });
        let i = *index
            .get(&id)
            .ok_or_else(|| invalid(format!("Missing {key} record {id} in {}", flow.id)))?;
        Ok((i, &items[i]))
    }

    fn add(&mut self, mut fields: Vec<(&str, Y)>, visible: bool) -> Result<(), Error> {
        // A short recursive or highly reused route can expand well beyond a source file.
        fn size(value: &Y) -> usize {
            match value {
                Y::Scalar(s) => s.len(),
                Y::Sequence(items) => items.iter().map(size).sum(),
                Y::Mapping(items) => items.iter().map(|(k, v)| size(k) + size(v)).sum(),
            }
        }
        self.bytes += fields.iter().map(|(k, v)| k.len() + size(v)).sum::<usize>();
        if self.bytes > project::SPLIT_FILE_BYTES {
            return Err(invalid("Route evidence exceeds the source size limit"));
        }
        fields.push(("visit", scalar(self.actual.len())));
        let row = Y::Mapping(
            fields
                .into_iter()
                .map(|(key, value)| (scalar(key), value))
                .collect(),
        );
        if visible {
            self.actual.push(row)
        } else {
            self.events.push(row)
        }
        Ok(())
    }

    // Executions are one-based event positions. A return uses the call
    // that selected its handler, even when the caller itself is nested.
    fn selection(&self, visit: usize, row: &Y) -> Result<Y, Error> {
        let mut properties = Vec::new();
        for (base, keys) in [
            (
                "action_pointer",
                &["name", "kind", "interaction", "changes"][..],
            ),
            ("pointer", &["retain", "notice", "retry"][..]),
        ] {
            let pointer = text(field(row, base)?)?;
            for key in keys {
                if row.get(key).is_some() {
                    properties.push((scalar(key), scalar(format!("{pointer}/{key}"))));
                }
            }
        }
        if let Some(pointer) = row.get("screen_pointer") {
            properties.push((scalar("screen"), pointer.clone()));
        }
        let mut selected = vec![
            (scalar("properties"), Y::Mapping(properties)),
            (scalar("state"), self.state_at(visit)?),
        ];
        for (key, name) in [
            ("execution", "entered_by"),
            ("call_execution", "returned_from"),
        ] {
            let Some(number) = row.get(key).and_then(Y::as_scalar) else {
                continue;
            };
            let index: usize = number.parse().map_err(|_| invalid("Invalid execution"))?;
            if let Some(event) = index.checked_sub(1).and_then(|i| self.events.get(i)) {
                selected.push((scalar(name), event.clone()));
            }
        }
        Ok(Y::Mapping(selected))
    }

    // Events share the index of the next visible Action. Fold them first
    // and keep the latest observation for each Flow and state name.
    fn state_at(&self, visit: usize) -> Result<Y, Error> {
        let mut states = BTreeMap::new();
        let mut events = self.events.iter().peekable();
        for (i, visible) in self.actual.iter().take(visit + 1).enumerate() {
            let index = i.to_string();
            let hidden = std::iter::from_fn(|| {
                events.next_if(|event| {
                    event.get("visit").and_then(Y::as_scalar) == Some(index.as_str())
                })
            });
            for row in hidden.chain(std::iter::once(visible)) {
                let Some(changes) = row.get("changes").and_then(Y::as_mapping) else {
                    continue;
                };
                let flow = text(field(row, "flow")?)?;
                let action = text(field(row, "action_pointer")?)?;
                for (key, value) in changes {
                    let name = text(key)?;
                    let escaped = name.replace('~', "~0").replace('/', "~1");
                    states.insert(
                        (flow, name),
                        object([
                            ("flow", scalar(flow)),
                            ("name", scalar(name)),
                            ("value", value.clone()),
                            ("execution", field(row, "execution")?.clone()),
                            ("pointer", scalar(format!("{action}/changes/{escaped}"))),
                        ]),
                    );
                }
            }
        }
        Ok(Y::Sequence(states.into_values().collect()))
    }

    fn action(
        &mut self,
        flow: &Flow,
        execution: usize,
        action: StableId,
        pointer: String,
        step: &Y,
        branch: Option<(StableId, usize, &str, Option<&Y>)>,
    ) -> Result<(), Error> {
        let (index, definition) = self.find(flow, "actions", action)?;
        let mut fields = vec![
            ("flow", scalar(flow.id)),
            ("execution", scalar(execution)),
            ("action", scalar(action)),
            ("name", field(definition, "name")?.clone()),
            ("kind", field(definition, "kind")?.clone()),
            ("pointer", scalar(&pointer)),
            ("action_pointer", scalar(format!("/actions/{index}"))),
        ];
        for key in ["interaction", "changes"] {
            if let Some(value) = definition.get(key) {
                fields.push((key, value.clone()));
            }
        }
        if let Some((site, call_execution, code, value)) = branch {
            if let Some(value) = value {
                fields.push(("value", value.clone()));
            }
            fields.extend([
                ("call", scalar(site)),
                ("call_execution", scalar(call_execution)),
                ("outcome", scalar(code)),
            ]);
            self.branches.push(object([
                ("flow", scalar(flow.id)),
                ("call", scalar(site)),
                ("call_execution", scalar(call_execution)),
                ("outcome", scalar(code)),
                ("pointer", scalar(pointer)),
                ("visit", scalar(self.actual.len())),
            ]));
        }
        if let Some((key, screen)) =
            flow.source
                .get("screens")
                .and_then(Y::as_mapping)
                .and_then(|screens| {
                    // IDs can be written in either letter case.
                    screens.iter().find(|(key, _)| {
                        text(key).ok().and_then(|k| k.parse().ok()) == Some(action)
                    })
                })
        {
            fields.push(("screen", screen.clone()));
            fields.push(("screen_pointer", scalar(format!("/screens/{}", text(key)?))));
        }
        for key in ["retain", "notice", "retry"] {
            if let Some(value) = step.get(key) {
                fields.push((key, value.clone()));
            }
        }
        self.add(fields, text(field(definition, "kind")?)? == "view")
    }

    fn result_event(
        &mut self,
        kind: &str,
        flow: StableId,
        execution: usize,
        pointer: String,
        site: Option<StableId>,
        outcome: (&str, Option<&Y>),
    ) -> Result<(), Error> {
        let (code, value) = outcome;
        let mut fields = vec![
            ("kind", scalar(kind)),
            ("execution", scalar(execution)),
            ("flow", scalar(flow)),
            ("outcome", scalar(code)),
            ("pointer", scalar(pointer)),
        ];
        if let Some(site) = site {
            fields.push(("call", scalar(site)));
        }
        if let Some(value) = value {
            fields.push(("value", value.clone()));
        }
        self.add(fields, false)
    }

    fn walk<'a>(
        &mut self,
        library: &'a Library,
        id: StableId,
        choice: &Y,
        execution: usize,
        recipient: &mut Handler<'_>,
    ) -> Result<Exit<'a>, Error> {
        if self.stack.len() >= 48 || self.stack.contains(&id) {
            return Err(invalid(format!(
                "Recursive or excessively nested call to {id}"
            )));
        }
        self.stack.push(id);
        let result = self.resolve(library, id, choice, execution, recipient);
        self.stack.pop();
        result
    }

    fn resolve<'a>(
        &mut self,
        library: &'a Library,
        id: StableId,
        choice: &Y,
        execution: usize,
        recipient: &mut Handler<'_>,
    ) -> Result<Exit<'a>, Error> {
        let flow = &library
            .get(&id)
            .ok_or_else(|| invalid(format!("Missing Flow {id}")))?
            .flow;
        self.sources.insert(id);
        let (steps, base) = if choice.get("route").is_some() {
            let (index, route) = self.find(flow, "routes", identity(choice, "route")?)?;
            (records(route, "steps"), format!("/routes/{index}/steps"))
        } else {
            // One Action leaves nothing to choose. Never guess an order for more.
            let actions = records(&flow.source, "actions");
            if actions.len() > 1 {
                return Err(invalid(format!("No route selected for {id}")));
            }
            (actions, "/actions".to_owned())
        };
        let entry = identity(&flow.source, "entry")?;
        let mut current = None;
        let mut previous = None;
        for (i, step) in steps.iter().enumerate() {
            self.steps += 1;
            if self.steps > MAX_ROUTE_STEPS {
                return Err(invalid(format!("Route exceeds {MAX_ROUTE_STEPS} steps")));
            }
            let pointer = format!("{base}/{i}");
            if let Some(code) = step.get("complete") {
                let code = text(code)?;
                if current.is_none()
                    || i + 1 == steps.len()
                    || flow.outcomes.get(code).map(String::as_str) != Some("completion")
                {
                    return Err(invalid(format!(
                        "Expected an intermediate completion at {id}{pointer}"
                    )));
                }
                let value = step.get("value");
                self.result_event("completion", id, execution, pointer, None, (code, value))?;
                if !recipient(self, code, value)? {
                    return Err(invalid(format!("Unhandled completion {code} from {id}")));
                }
                continue;
            }
            if step.get("handoff").is_some() {
                if execution == 0 || current.is_none() || i + 1 != steps.len() {
                    return Err(invalid(format!(
                        "Handoff requires a final nested step at {id}{pointer}"
                    )));
                }
                return Ok(Exit::Handoff(step, pointer));
            }
            if step.get("call").is_none() {
                let action = identity(step, if base == "/actions" { "id" } else { "action" })?;
                if current.is_none() && entry != action {
                    return Err(invalid(format!("Route does not start at {id}/entry")));
                }
                self.action(flow, execution, action, pointer, step, None)?;
                current = Some(action);
                previous = None;
                continue;
            }
            let site = identity(step, "call")?;
            let (index, call) = self.find(flow, "calls", site)?;
            if previous == Some(site) {
                return Err(invalid(format!(
                    "The previous handler does not allow a retry of call {site}"
                )));
            }
            if Some(identity(call, "at")?) != current {
                return Err(invalid(format!(
                    "Call {site} does not start at the current Action"
                )));
            }
            let target = identity(call, "target")?;
            let selected = text(field(step, "outcome")?)?;
            let child = self.events.len() + 1;
            let mut call_event = vec![
                ("kind", scalar("call")),
                ("flow", scalar(id)),
                ("call", scalar(site)),
                ("execution", scalar(child)),
                ("parent", scalar(execution)),
                ("target", scalar(target)),
                ("pointer", scalar(pointer)),
                ("call_pointer", scalar(format!("/calls/{index}"))),
                ("outcome", scalar(selected)),
                ("input", field(call, "input")?.clone()),
            ];
            if let Some(route) = step.get("route") {
                call_event.push(("route", route.clone()));
            }
            self.add(call_event, false)?;
            let mut deliver =
                |trace: &mut Self, code: &str, value: Option<&Y>| -> Result<bool, Error> {
                    let Some(handler) = field(call, "on")?.get(code) else {
                        return Ok(false);
                    };
                    let to = identity(handler, "to")?;
                    let key = code.replace('~', "~0").replace('/', "~1");
                    trace.action(
                        flow,
                        execution,
                        to,
                        format!("/calls/{index}/on/{key}"),
                        handler,
                        Some((site, child, code, value)),
                    )?;
                    current = Some(to);
                    previous = (handler.get("retry").and_then(Y::as_scalar) == Some("none"))
                        .then_some(site);
                    Ok(true)
                };
            let result = self.walk(library, target, step, child, &mut deliver)?;
            let Outcome {
                code,
                value,
                failure,
            } = result
                .outcome(&library[&target].flow, step)?
                .ok_or_else(|| invalid("Missing call outcome"))?;
            if !deliver(self, code, value)? {
                if failure {
                    self.result_event(
                        "propagation",
                        id,
                        execution,
                        format!("/calls/{index}/on"),
                        Some(site),
                        (code, value),
                    )?;
                    return Ok(Exit::Failure(code, value));
                }
                if !matches!(result, Exit::Handoff(..)) {
                    return Err(invalid(format!("Unhandled completion {code} for {site}")));
                }
            }
            let mut result = result;
            let mut from = target;
            while let Exit::Handoff(next, pointer) = result {
                let successor = identity(next, "handoff")?;
                let sibling = self.events.len() + 1;
                let mut handoff_event = vec![
                    ("kind", scalar("handoff")),
                    ("flow", scalar(from)),
                    ("call", scalar(site)),
                    ("execution", scalar(sibling)),
                    ("parent", scalar(execution)),
                    ("target", scalar(successor)),
                    ("pointer", scalar(pointer)),
                ];
                for key in ["route", "outcome", "value", "forward"] {
                    if let Some(value) = next.get(key) {
                        handoff_event.push((key, value.clone()));
                    }
                }
                self.add(handoff_event, false)?;
                // The first Flow keeps its recipient. A successor can stay open,
                // hand off again, or fail to the handlers of the same call.
                let forward = next.get("forward").and_then(Y::as_scalar);
                let mut inherited = |trace: &mut Self, code: &str, value: Option<&Y>| {
                    if forward == Some(code) {
                        deliver(trace, code, value)
                    } else {
                        Ok(true)
                    }
                };
                result = self.walk(library, successor, next, sibling, &mut inherited)?;
                from = successor;
                if let Some(Outcome {
                    code,
                    value,
                    failure,
                }) = result.outcome(&library[&successor].flow, next)?
                {
                    if failure {
                        if !deliver(self, code, value)? {
                            self.result_event(
                                "stopped",
                                id,
                                execution,
                                format!("/calls/{index}/on"),
                                Some(site),
                                (code, value),
                            )?;
                        }
                    } else if !inherited(self, code, value)? {
                        return Err(invalid(format!("Unhandled forwarded completion {code}")));
                    }
                }
            }
        }
        if current.is_none() {
            return Err(invalid(format!("No entry Action selected for {id}")));
        }
        Ok(Exit::End)
    }
}

fn difference(expected: &[Y], actual: &[Y]) -> Option<(usize, &'static str)> {
    if expected.is_empty() {
        return None;
    }
    for (i, (want, got)) in expected.iter().zip(actual).enumerate() {
        if identity(want, "action").ok() != identity(got, "action").ok() {
            return Some((i, "action"));
        }
        // Retained inputs are a set. Omission still differs from an empty list.
        let retained = |row: &Y| {
            row.get("retain").and_then(Y::as_sequence).map(|names| {
                names
                    .iter()
                    .filter_map(|name| name.as_scalar().map(str::to_owned))
                    .collect::<BTreeSet<_>>()
            })
        };
        if retained(want) != retained(got) {
            return Some((i, "retain"));
        }
        if want.get("notice") != got.get("notice") {
            return Some((i, "notice"));
        }
        // Older Scenarios recorded no retry expectation. Do not infer one
        // from the current handler when comparing an earlier observation.
        if let Some(retry) = want.get("retry") {
            if got.get("retry") != Some(retry) {
                return Some((i, "retry"));
            }
        }
    }
    (expected.len() != actual.len()).then_some((expected.len().min(actual.len()), "visit"))
}

fn source_rows(library: &Library, sources: &BTreeSet<StableId>) -> Y {
    Y::Sequence(
        sources
            .iter()
            .map(|id| {
                let entry = &library[id];
                object([
                    ("flow", scalar(id)),
                    ("path", scalar(format!("design/{}", entry.path))),
                    ("hash", scalar(entry.hash)),
                ])
            })
            .collect(),
    )
}

#[derive(Debug)]
struct VisibleVisit {
    node: Y,
    key: String,
    execution: Y,
    pointer: Y,
}

#[derive(Debug)]
struct VisiblePath {
    route: StableId,
    sources: BTreeMap<StableId, ContentHash>,
    steps: usize,
    bytes: usize,
    visits: Vec<VisibleVisit>,
}

/// One reader's selected paths. Reuse requires the saved hash of every
/// Flow on the individual path, including the Scenario owner.
#[derive(Debug, Default)]
pub struct UserFlow {
    paths: BTreeMap<StableId, VisiblePath>,
}

impl Trace {
    fn visible_path(
        &mut self,
        library: &Library,
        flow: StableId,
        design: &Y,
    ) -> Result<VisiblePath, Error> {
        self.sources.clear();
        self.events.clear();
        self.branches.clear();
        self.steps = 0;
        self.bytes = 0;
        match self.walk(library, flow, design, 0, &mut |_, _, _| Ok(false))? {
            Exit::End => {}
            Exit::Failure(code, _) => {
                return Err(invalid(format!("Unhandled application failure {code}")))
            }
            Exit::Handoff(..) => return Err(invalid("The application has no parent for handoff")),
        }
        let mut visits = Vec::new();
        for row in self.actual.drain(..) {
            let execution = field(&row, "execution")?;
            let mut visible = Vec::new();
            for key in [
                "flow",
                "action",
                "name",
                "screen",
                "interaction",
                "changes",
                "call",
                "outcome",
                "value",
                "retain",
                "notice",
                "retry",
            ] {
                if let Some(value) = row.get(key) {
                    visible.push((scalar(key), value.clone()));
                }
            }
            // A shared definition reached from different call sites is not
            // the same visit. Ignore route offsets and local execution numbers.
            let number = text(execution)?
                .parse::<usize>()
                .map_err(|_| invalid("Invalid execution"))?;
            if let Some(event) = number.checked_sub(1).and_then(|i| self.events.get(i)) {
                visible.push((scalar("entered_by"), field(event, "call")?.clone()));
            }
            let node = Y::Mapping(visible);
            visits.push(VisibleVisit {
                key: crate::yaml::write_canonical(&node),
                node,
                execution: execution.clone(),
                pointer: field(&row, "pointer")?.clone(),
            });
        }
        Ok(VisiblePath {
            route: identity(design, "route")?,
            sources: self
                .sources
                .iter()
                .map(|id| (*id, library[id].hash))
                .collect(),
            steps: self.steps,
            bytes: self.bytes,
            visits,
        })
    }
}

impl UserFlow {
    /// Project only the selected Scenarios. Keep the previous selection
    /// intact if an incomplete route or a mixed task prevents an update.
    pub fn overlay(
        &mut self,
        library: &Library,
        flow: StableId,
        scenarios: &[StableId],
    ) -> Result<Y, Error> {
        let source = &library
            .get(&flow)
            .ok_or_else(|| invalid("Missing task Flow"))?
            .flow;
        let mut trace = Trace::default();
        let mut selected = BTreeSet::new();
        let mut task = None;
        let mut refreshed = BTreeMap::new();
        let mut steps = 0;
        let mut bytes = 0;
        for &scenario in scenarios {
            if !selected.insert(scenario) {
                return Err(invalid("Select each Scenario only once"));
            }
            let (_, design) = trace.find(source, "scenarios", scenario)?;
            let name = design
                .get("task")
                .and_then(Y::as_scalar)
                .unwrap_or(source.name());
            if task.replace(name).is_some_and(|previous| previous != name) {
                return Err(invalid("Select Scenarios for the same task"));
            }
            let path = match self.paths.get(&scenario) {
                Some(path)
                    if path.sources.iter().all(|(id, hash)| {
                        library.get(id).is_some_and(|entry| entry.hash == *hash)
                    }) =>
                {
                    path
                }
                _ => refreshed
                    .entry(scenario)
                    .or_insert(trace.visible_path(library, flow, design)?),
            };
            steps += path.steps;
            bytes += path.bytes;
            if steps > MAX_ROUTE_STEPS || bytes > project::SPLIT_FILE_BYTES {
                return Err(invalid("Selected routes exceed the evidence limit"));
            }
        }
        let task = task.ok_or_else(|| invalid("Select a Scenario"))?;
        self.paths.retain(|id, _| selected.contains(id));
        self.paths.append(&mut refreshed);
        let mut sources = BTreeSet::new();
        let mut nodes = Vec::new();
        let mut paths = Vec::new();
        let mut prefixes = BTreeMap::new();
        for scenario in scenarios {
            let path = &self.paths[scenario];
            sources.extend(path.sources.keys().copied());
            let mut parent = None;
            let mut visits = Vec::with_capacity(path.visits.len());
            for visit in &path.visits {
                let id = *prefixes.entry((parent, &visit.key)).or_insert_with(|| {
                    let index = nodes.len();
                    nodes.push(visit.node.clone());
                    index
                });
                visits.push(object([
                    ("node", scalar(id)),
                    ("execution", visit.execution.clone()),
                    ("pointer", visit.pointer.clone()),
                ]));
                parent = Some(id);
            }
            paths.push(object([
                ("scenario", scalar(scenario)),
                ("route", scalar(path.route)),
                ("visits", Y::Sequence(visits)),
            ]));
        }
        Ok(object([
            ("flow", scalar(flow)),
            ("task", scalar(task)),
            ("nodes", Y::Sequence(nodes)),
            ("paths", Y::Sequence(paths)),
            ("sources", source_rows(library, &sources)),
        ]))
    }
}

/// Compare a saved Scenario against its selected route. A visit filter narrows
/// the visible rows only. The verdict always covers the complete selection.
pub fn compare(
    library: &Library,
    flow: StableId,
    scenario: StableId,
    visit: Option<usize>,
) -> Result<Y, Error> {
    let source = &library
        .get(&flow)
        .ok_or_else(|| invalid("Missing task Flow"))?
        .flow;
    let mut trace = Trace::default();
    let (index, design) = trace.find(source, "scenarios", scenario)?;
    let problem = match trace.walk(library, flow, design, 0, &mut |_, _, _| Ok(false)) {
        Ok(Exit::End) => None,
        Ok(Exit::Failure(code, _)) => Some(format!("Unhandled application failure {code}")),
        Ok(Exit::Handoff(..)) => Some("The application has no parent for handoff".to_string()),
        Err(Error::Invalid(reason)) => Some(reason),
        Err(error) => Some(error.to_string()),
    };
    let expected = records(design, "expected");
    if visit.is_some_and(|i| i >= expected.len().max(trace.actual.len())) {
        return Err(invalid("Visit is outside the selected path"));
    }
    let diff = difference(expected, &trace.actual);
    let undecided = expected
        .iter()
        .chain(&trace.actual)
        .any(|row| row.get("notice").and_then(Y::as_scalar) == Some(""));
    let status = if problem.is_some() {
        "unresolved"
    } else if diff.is_some() {
        "different"
    } else if undecided || expected.is_empty() {
        "undecided"
    } else {
        "match"
    };
    let rows = |items: &[Y]| {
        Y::Sequence(match visit {
            None => items.to_vec(),
            Some(i) => items.get(i).cloned().into_iter().collect(),
        })
    };
    let selected = visit
        .and_then(|i| trace.actual.get(i).map(|row| trace.selection(i, row)))
        .transpose()?;
    let mut output = vec![
        (scalar("flow"), scalar(flow)),
        (
            scalar("task"),
            design
                .get("task")
                .cloned()
                .unwrap_or_else(|| scalar(source.name())),
        ),
        (
            scalar("task_pointer"),
            match design.get("task") {
                Some(_) => scalar(format!("/scenarios/{index}/task")),
                None => scalar("/name"),
            },
        ),
        (scalar("scenario"), scalar(scenario)),
        (scalar("scenario_name"), field(design, "name")?.clone()),
        (scalar("route"), field(design, "route")?.clone()),
        (
            scalar("scenario_pointer"),
            scalar(format!("/scenarios/{index}")),
        ),
        (scalar("status"), scalar(status)),
        (
            scalar("package"),
            object([("status", scalar("unverified"))]),
        ),
        (scalar("expected"), rows(expected)),
        (scalar("actual"), rows(&trace.actual)),
        (scalar("events"), Y::Sequence(trace.events)),
        (scalar("branches"), Y::Sequence(trace.branches)),
        (scalar("sources"), source_rows(library, &trace.sources)),
    ];
    if let Some(selected) = selected {
        output.push((scalar("selection"), selected));
    }
    if let Some(i) = visit {
        output.push((scalar("visit"), scalar(i)));
        if let Some(row) = trace.actual.get(i).filter(|_| problem.is_none()) {
            // The same visit number can resolve to a different call after
            // an edit in any of the Flows used to reach it.
            let mut key = format!("{flow}/{scenario}/{i}");
            for id in &trace.sources {
                key.push_str(&format!("/{id}/{}", library[id].hash));
            }
            let mut scopes = vec![scalar("action-name")];
            if row.get("call").is_some() && row.get("notice").is_some() {
                scopes.push(scalar("branch-notice"));
            }
            output.push((
                scalar("edit"),
                object([
                    ("revision", scalar(ContentHash::compute(key.as_bytes()))),
                    ("scopes", Y::Sequence(scopes)),
                ]),
            ));
        }
    }
    if let Some(issue) = problem {
        output.push((scalar("problem"), scalar(issue)));
    } else if let Some((i, key)) = diff {
        let mut fields = vec![(scalar("visit"), scalar(i)), (scalar("field"), scalar(key))];
        if i < expected.len() {
            fields.push((
                scalar("expected_pointer"),
                scalar(format!("/scenarios/{index}/expected/{i}")),
            ));
        }
        if let Some(row) = trace.actual.get(i) {
            for key in ["flow", "action", "call", "outcome", "pointer"] {
                if let Some(value) = row.get(key) {
                    fields.push((scalar(key), value.clone()));
                }
            }
        }
        output.push((scalar("first_difference"), Y::Mapping(fields)));
    }
    Ok(Y::Mapping(output))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn id(n: u32) -> String {
        format!("00000000-0001-7000-8000-{n:012}")
    }

    fn library(sources: &[String]) -> Library {
        sources
            .iter()
            .map(|yaml| {
                let flow = Flow::decode(yaml).unwrap();
                let source = Source {
                    path: format!("flows/{}.stellar.yaml", flow.id()),
                    hash: ContentHash::compute(yaml.as_bytes()),
                    flow,
                };
                (source.flow.id(), source)
            })
            .collect()
    }

    /// Sign-up (1) calls PASS (2). PASS completes and hands off to a receipt (3).
    fn flows(steps: &str, handlers: &str, pass_steps: &str) -> Library {
        let head = |n: u32, name: &str, entry: u32, outcomes: &str| {
            format!(
                "format: stellar-flow\nschema_version: \"1\"\nid: {}\nname: {name}\nfeature: account\nentry: {}\noutcomes: {outcomes}\n",
                id(n), id(entry)
            )
        };
        library(&[
            format!(
                "{}calls:\n  - {{id: {call}, at: {form}, target: {pass}, input: {{}}, on: {{{handlers}}}}}\nactions:\n  - {{id: {form}, name: Form, kind: view}}\n  - {{id: {done}, name: Done, kind: view}}\nroutes:\n  - {{id: {route}, steps: [{{action: {form}}}, {steps}]}}\nscenarios:\n  - {{id: {scenario}, name: Path, route: {route}, expected: [{{action: {form}}}]}}\n",
                head(1, "Sign up", 10, "{}"),
                call = id(20), form = id(10), done = id(11), pass = id(2), route = id(30), scenario = id(40)
            ),
            format!(
                "{}calls: []\nactions:\n  - {{id: {view}, name: PASS, kind: view}}\n  - {{id: {check}, name: Check, kind: system}}\nroutes:\n  - {{id: {route}, steps: [{{action: {view}}}{pass_steps}]}}\n",
                head(2, "PASS", 12, "{verified: completion}"),
                view = id(12), check = id(13), route = id(31)
            ),
            format!(
                "{}calls: []\nactions:\n  - {{id: {view}, name: Receipt, kind: view}}\n",
                head(3, "Receipt", 14, "{undelivered: failure}"),
                view = id(14)
            ),
        ])
    }

    fn compare_path(library: &Library) -> (String, Vec<String>, Option<String>) {
        let out = compare(
            library,
            id(1).parse().unwrap(),
            id(40).parse().unwrap(),
            None,
        )
        .unwrap();
        let get = |v: &Y, key: &str| v.get(key).and_then(Y::as_scalar).map(str::to_owned);
        let names = records(&out, "actual")
            .iter()
            .filter_map(|row| get(row, "name"))
            .collect();
        (get(&out, "status").unwrap(), names, get(&out, "problem"))
    }

    #[test]
    fn a_successor_can_stay_open_and_its_failure_reaches_the_first_caller() {
        let verified = format!("{{call: {}, outcome: verified, route: {}}}", id(20), id(31));
        let handoff = format!(", {{handoff: {}}}", id(3));
        let handlers = format!("verified: {{to: {0}}}, undelivered: {{to: {0}}}", id(11));
        let library = flows(&verified, &handlers, &handoff);
        let (status, names, problem) = compare_path(&library);
        assert_eq!(problem, None);
        assert_eq!(names, ["Form", "PASS", "Done", "Receipt"]);
        assert_eq!(status, "different");
        let caller = &library[&id(1).parse().unwrap()].flow;
        assert!(
            caller.issues(&library).is_empty(),
            "the relayed failure has a valid handler"
        );
        assert!(caller.broken_references(&library).is_empty());
    }

    #[test]
    fn an_impossible_or_undecided_route_is_never_reported_as_a_path() {
        let call =
            |outcome: &str, route: &str| format!("{{call: {}, outcome: {outcome}{route}}}", id(20));
        let route = format!(", route: {}", id(31));
        let cancelled = call("cancelled", &route);
        let handler = format!("cancelled: {{to: {}, retry: none}}", id(10));
        let twice = flows(&format!("{cancelled}, {cancelled}"), &handler, "");
        let unchosen = flows(&call("cancelled", ""), &handler, "");
        for (library, reason) in [
            (twice, "does not allow a retry"),
            (unchosen, "No route selected"),
        ] {
            let (status, _, problem) = compare_path(&library);
            assert_eq!(status, "unresolved");
            assert!(problem.unwrap().contains(reason));
        }
    }

    #[test]
    fn a_reference_left_behind_by_a_deletion_is_located() {
        let verified = format!("{{call: {}, outcome: verified, route: {}}}", id(20), id(99));
        let handlers = format!("verified: {{to: {}}}", id(98));
        let library = flows(&verified, &handlers, "");
        let broken: Vec<_> = library[&id(1).parse().unwrap()]
            .flow
            .broken_references(&library)
            .into_iter()
            .map(|b| (b.pointer, b.code))
            .collect();
        assert_eq!(
            broken,
            [
                ("/calls/0/on/verified/to".to_owned(), "missing-action"),
                ("/routes/0/steps/1/route".to_owned(), "missing-route"),
            ]
        );
    }
}
