//! CLI for screen-independent Flow definitions in a Stellar project.
use crate::exit::ExitStatus;
use crate::json::JsonValue as J;
use crate::output::{CliError, Success};
use crate::{text_source::operation_error, views};
use std::path::Path;
use stellar_ops::core_types::ids::StableId;
use stellar_ops::flow_source::{self, Library, Source};

fn summary(entry: &Source) -> Vec<(&'static str, J)> {
    vec![
        ("id", views::id(entry.flow.id())),
        ("name", J::string(entry.flow.name())),
        ("path", J::string(format!("design/{}", entry.path))),
        ("hash", J::string(entry.hash.to_string())),
    ]
}

fn detail(library: &Library, id: StableId) -> Result<J, CliError> {
    let entry = library.get(&id).ok_or_else(|| {
        CliError::new(
            ExitStatus::NoInput,
            "flow-not-found",
            format!("Flow {id} was not found"),
        )
    })?;
    let mut result = summary(entry);
    result.push(("source", J::from(entry.flow.source())));
    let targets = entry
        .flow
        .targets(library)
        .into_iter()
        .map(|target| J::object(summary(target)))
        .collect();
    result.push(("targets", J::Array(targets)));
    let issues = entry
        .flow
        .issues(library)
        .into_iter()
        .map(|issue| {
            let code = if issue.outcome.is_some() {
                "not-directly-declared"
            } else {
                "missing-target"
            };
            J::object(vec![
                ("code", J::string(code)),
                ("call", views::id(issue.call)),
                (
                    "source_field",
                    J::string(format!(
                        "calls[{}].{}",
                        issue.index,
                        if issue.outcome.is_some() {
                            "on"
                        } else {
                            "target"
                        }
                    )),
                ),
                ("target", views::id(issue.target)),
                ("outcome", issue.outcome.map_or(J::Null, J::string)),
            ])
        })
        .chain(
            entry
                .flow
                .broken_references(library)
                .into_iter()
                .map(|broken| {
                    J::object(vec![
                        ("code", J::string(broken.code)),
                        ("call", J::Null),
                        ("source_field", J::string(broken.pointer)),
                        ("target", J::string(broken.reference)),
                        ("outcome", J::Null),
                    ])
                }),
        )
        .collect();
    result.push(("issues", J::Array(issues)));
    Ok(J::object(result))
}

pub(crate) fn run(args: &[String]) -> Result<Success, CliError> {
    const USAGE: &str = "flow-source list <project> | show <project> <id> | compare <project> <id> <scenario> [visit] | compare <project> <id> <scenario>,<scenario>[,...] | edit-visit <project> <flow> <scenario> <visit> <revision> <action-name|branch-notice> <text> | notice <project> <caller> <hash> <call> <outcome> <text> | put <project> <source> [expected-hash]";
    let usage = || CliError::usage(USAGE);
    if matches!(args, [flag] if flag == "--help" || flag == "-h") {
        return Ok(Success {
            result: J::object(vec![
                ("usage", J::string(USAGE)),
                ("edit", J::string("Compare a visit first. Choose one of edit.scopes and pass edit.revision. Reuse undo_args for undo and redo.")),
            ]),
            diagnostics: Vec::new(),
        });
    }
    let [action, project, rest @ ..] = args else {
        return Err(usage());
    };
    let root = Path::new(project);
    let result = match (action.as_str(), rest) {
        ("list", []) => {
            let library = flow_source::read(root).map_err(|e| operation_error(&e))?;
            let flows = library
                .values()
                .map(|entry| J::object(summary(entry)))
                .collect();
            J::object(vec![
                ("count", views::count(library.len())),
                ("flows", J::Array(flows)),
            ])
        }
        ("show", [id]) => {
            let id = id
                .parse()
                .map_err(|_| CliError::usage("Expected a Flow StableId"))?;
            let library = flow_source::read(root).map_err(|e| operation_error(&e))?;
            detail(&library, id)?
        }
        ("compare", [id, selection]) if selection.contains(',') => {
            let flow = id
                .parse()
                .map_err(|_| CliError::usage("Expected a Flow StableId"))?;
            let scenarios = selection
                .split(',')
                .map(str::parse)
                .collect::<Result<Vec<_>, _>>()
                .map_err(|_| CliError::usage("Expected comma-separated Scenario StableIds"))?;
            let library = flow_source::read(root).map_err(|e| operation_error(&e))?;
            J::from(
                &flow_source::trace::UserFlow::default()
                    .overlay(&library, flow, &scenarios)
                    .map_err(|e| operation_error(&e.into()))?,
            )
        }
        ("compare", [id, scenario, visit @ ..]) if visit.len() <= 1 => {
            let id = id
                .parse()
                .map_err(|_| CliError::usage("Expected a Flow StableId"))?;
            let scenario = scenario
                .parse()
                .map_err(|_| CliError::usage("Expected a Scenario StableId"))?;
            let visit = visit
                .first()
                .map(|value| value.parse())
                .transpose()
                .map_err(|_| CliError::usage("Expected a zero-based visit number"))?;
            let library = flow_source::read(root).map_err(|e| operation_error(&e))?;
            let comparison = flow_source::trace::compare(&library, id, scenario, visit)
                .map_err(|e| operation_error(&e.into()))?;
            J::from(&comparison)
        }
        ("edit-visit", [flow, scenario, visit, revision, scope, text]) => {
            let edit = flow_source::VisitEdit {
                flow: flow
                    .parse()
                    .map_err(|_| CliError::usage("Expected a Flow StableId"))?,
                scenario: scenario
                    .parse()
                    .map_err(|_| CliError::usage("Expected a Scenario StableId"))?,
                visit: visit
                    .parse()
                    .map_err(|_| CliError::usage("Expected a zero-based visit number"))?,
                revision: revision.clone(),
                scope: scope.clone(),
                text: text.clone(),
            };
            let (entry, undo) =
                flow_source::edit_visit(root, edit).map_err(|e| operation_error(&e))?;
            let mut fields = summary(&entry);
            fields.push((
                "undo_args",
                J::Array(vec![
                    J::string("flow-source"),
                    J::string("edit-visit"),
                    J::string(project),
                    views::id(undo.flow),
                    views::id(undo.scenario),
                    J::string(undo.visit.to_string()),
                    J::string(undo.revision),
                    J::string(undo.scope),
                    J::string(undo.text),
                ]),
            ));
            J::object(fields)
        }
        ("notice", [caller, hash, call, outcome, text]) => {
            let edit = flow_source::NoticeEdit {
                caller: caller
                    .parse()
                    .map_err(|_| CliError::usage("Expected the caller StableId"))?,
                expected: hash.clone(),
                call: call
                    .parse()
                    .map_err(|_| CliError::usage("Expected the call StableId"))?,
                outcome: outcome.clone(),
                text: text.clone(),
            };
            let (library, undo) =
                flow_source::edit_notice(root, edit).map_err(|e| operation_error(&e))?;
            let mut fields = summary(&library[&undo.caller]);
            // Separate arguments, so that no shell has to interpret the notice.
            fields.push((
                "undo_args",
                J::Array(vec![
                    J::string("flow-source"),
                    J::string("notice"),
                    J::string(project),
                    views::id(undo.caller),
                    J::string(undo.expected),
                    views::id(undo.call),
                    J::string(undo.outcome),
                    J::string(undo.text),
                ]),
            ));
            J::object(fields)
        }
        ("put", [input, hash @ ..]) if hash.len() <= 1 => {
            let (library, id) =
                flow_source::put(root, Path::new(input), hash.first().map(String::as_str))
                    .map_err(|e| operation_error(&e))?;
            detail(&library, id)?
        }
        _ => return Err(usage()),
    };
    Ok(Success {
        result,
        diagnostics: Vec::new(),
    })
}
