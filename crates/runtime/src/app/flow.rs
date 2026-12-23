//! Saved Flows of the project of one live window. Every call blocks, so the shell runs it on a worker thread.
//!
//! The window is the only selector: no file path crosses the shell boundary.

use super::{autosave, AppRuntime, AppShared, DocumentSender, ProjectSummary, WindowSessionHandle};
use crate::document_thread::DocumentContext;
use std::sync::Arc;
use std::time::Duration;
use stellar_agent_host::json::{self, JsonLimits, JsonValue as Json};
use stellar_ops::flow_source::{self, FlowBatch, FlowEdit};
use stellar_ops::text_source::TextSourceOperationError;
use stellar_project::identity::ProjectIdentity;
use stellar_project::yaml::{write_canonical_checked, YamlValue as Yaml};

/// Largest save request in bytes. It holds a shared Flow of the largest size and several of its callers.
pub const MAX_SAVE_BYTES: usize = stellar_project::yaml::loader::MAX_INPUT_BYTES * 8;

const CLOSED: &str = "The project window is no longer open.";

/// Flow access of one window. The window, folder and project ID are checked again on every use.
pub struct WindowFlows {
    session: WindowSessionHandle,
    sender: DocumentSender,
    shared: Arc<AppShared>,
}

impl std::fmt::Debug for WindowFlows {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_tuple("WindowFlows").field(&self.session).finish()
    }
}

impl AppRuntime {
    /// Selects the window without waiting. The first operation checks that it is open.
    pub fn window_flows(&self, session: WindowSessionHandle) -> WindowFlows {
        WindowFlows {
            session,
            sender: self.sender.clone(),
            shared: Arc::clone(&self.shared),
        }
    }
}

/// Reason for the person who made the edit. A changed file needs another action than a wrong edit.
pub(crate) fn refusal(error: &TextSourceOperationError) -> String {
    match error {
        TextSourceOperationError::Changed => {
            "A Flow or the project changed on disk. Read the Flows again, then repeat the edit."
                .into()
        }
        other => other.to_string(),
    }
}

/// A decoded save request.
#[derive(Debug)]
pub struct FlowSave {
    batch: FlowBatch,
    edits: usize,
}

impl FlowSave {
    /// Reads a list of `{"source":{...},"expected":"sha256:..."}` and `{"remove":"<Flow ID>","expected":"sha256:..."}`.
    /// Only a new Flow leaves `expected` out. `source` is the Flow file as JSON, with strings as its only scalars.
    pub fn parse(input: &str) -> Result<Self, String> {
        let limits = JsonLimits {
            max_bytes: MAX_SAVE_BYTES,
            max_nodes: 524_288,
            ..JsonLimits::default()
        };
        let Json::Array(rows) = json::parse(input, limits).map_err(|e| e.to_string())? else {
            return Err("Expected a list of Flow edits.".into());
        };
        let (mut edits, mut removals) = (Vec::new(), Vec::new());
        for row in rows {
            let Json::Object(fields) = row else {
                return Err("Expected a Flow edit.".into());
            };
            let (mut source, mut remove, mut expected) = (None, None, None);
            for (key, value) in fields {
                match (key.as_str(), value) {
                    ("source", value) => source = Some(to_yaml(value)?),
                    ("remove", Json::String(id)) => {
                        remove = Some(id.parse().map_err(|_| "Invalid Flow ID.")?);
                    }
                    ("expected", Json::String(hash)) => {
                        expected = Some(hash.parse().map_err(|_| "Invalid Flow hash.")?);
                    }
                    (key, _) => return Err(format!("Unexpected field in a Flow edit: {key:.64}")),
                }
            }
            match (source, remove, expected) {
                (Some(source), None, expected) => {
                    let text = write_canonical_checked(&source).map_err(|e| e.to_string())?;
                    let flow = flow_source::Flow::decode(&text).map_err(|e| e.to_string())?;
                    edits.push(FlowEdit { flow, expected });
                }
                (None, Some(id), Some(expected)) => removals.push((id, expected)),
                _ => return Err("Expected one source, or one removal with its hash.".into()),
            }
        }
        if edits.is_empty() && removals.is_empty() {
            return Err("Expected at least one Flow edit.".into());
        }
        Ok(Self {
            edits: edits.len(),
            batch: FlowBatch::new(edits, removals),
        })
    }

    /// Upper bound of the result in bytes, so that a caller can make room before anything is written.
    pub fn result_bytes(&self) -> usize {
        // An ID has 36 characters and a hash 71. The rest is punctuation.
        2 + self.edits * 120
    }
}

impl WindowFlows {
    fn project(&self) -> Result<ProjectSummary, String> {
        let state = self.shared.current_state();
        let project = state
            .window(self.session)
            .and_then(|window| state.project(window.project))
            .ok_or(CLOSED)?;
        project.verify_location()?;
        Ok(project.clone())
    }

    /// Every saved Flow and the hash of its file: `[{"hash":"sha256:...","source":{...}}]`.
    pub fn list(&self) -> Result<String, String> {
        let root = self.project()?.canonical_root;
        let mut tries = 0;
        let library = loop {
            match flow_source::read(&root) {
                // An autosave can be publishing its files at this moment.
                Err(TextSourceOperationError::Changed) if tries < 20 => {
                    tries += 1;
                    std::thread::sleep(Duration::from_millis(5));
                }
                read => break read.map_err(|e| refusal(&e))?,
            }
        };
        let rows = library.values().map(|entry| {
            Json::object(vec![
                ("hash", Json::string(entry.hash.to_string())),
                ("source", to_json(entry.flow.source())),
            ])
        });
        Ok(json::write(&Json::Array(rows.collect())))
    }

    /// Saves all edits or none, and returns the new hash of each edited Flow by ID.
    ///
    /// `with_screen` puts the unsaved changes of the window's document into the same transaction. An edit can then
    /// link a screen that was never saved.
    pub fn save(&self, save: FlowSave, with_screen: bool) -> Result<String, String> {
        let project = self.project()?;
        let identity = ProjectIdentity::new(project.project_id, &project.canonical_root)
            .map_err(|e| e.to_string())?;
        let (session, shared) = (self.session, Arc::clone(&self.shared));
        let expected = identity.clone();
        let mut batch = save.batch;
        let (batch, saved) = self
            .sender
            .submit(move |ctx| {
                let result =
                    save_screen(ctx, session, &expected, with_screen.then_some(&mut batch));
                // Publishes the finished autosave, the save and any outside change that waited for them.
                autosave::publish_failed_save(ctx, &shared);
                result.map(|saved| (batch, saved))
            })
            .map_err(|e| e.to_string())?
            .wait()
            .map_err(|e| e.to_string())??;
        let hashes = if saved {
            batch.into_hashes()
        } else {
            batch.save(&identity).map_err(|e| refusal(&e))?
        };
        Ok(json::write(&Json::Object(
            hashes
                .into_iter()
                .map(|(id, hash)| (id.to_string(), Json::string(hash.to_string())))
                .collect(),
        )))
    }
}

/// Finishes a running autosave, which holds the project lock, and then saves the document with `flows`. `false` means
/// that the document has nothing to save, so the Flows are still unsaved.
fn save_screen(
    ctx: &mut DocumentContext,
    session: WindowSessionHandle,
    expected: &ProjectIdentity,
    flows: Option<&mut FlowBatch>,
) -> Result<bool, String> {
    autosave::settle(ctx, session).map_err(|e| e.to_string())?;
    let entry = ctx
        .app_sessions_mut()
        .windows
        .get_mut(&session)
        .ok_or(CLOSED)?;
    let identity = entry.session.identity();
    if identity.project_id() != expected.project_id() || !identity.same_target(expected) {
        return Err(CLOSED.into());
    }
    let Some(flows) = flows else {
        return Ok(false);
    };
    if entry.text.is_some() || entry.session.edit_in_progress() {
        return Err("Finish the current edit before saving.".into());
    }
    match entry.session.save_with_flows(flows) {
        Ok(outcome) => Ok(outcome.is_some()),
        Err(error) => {
            if error.is_stale() {
                autosave::mark_stale(entry);
            }
            Err(error.to_string())
        }
    }
}

fn to_json(value: &Yaml) -> Json {
    match value {
        Yaml::Scalar(text) => Json::string(text),
        Yaml::Sequence(items) => Json::Array(items.iter().map(to_json).collect()),
        // The Flow reader accepts text keys only.
        Yaml::Mapping(pairs) => Json::Object(
            pairs
                .iter()
                .map(|(key, value)| {
                    let key = key.as_scalar().unwrap_or_default().to_owned();
                    (key, to_json(value))
                })
                .collect(),
        ),
    }
}

fn to_yaml(value: Json) -> Result<Yaml, String> {
    Ok(match value {
        Json::String(text) => Yaml::Scalar(text),
        Json::Array(items) => {
            Yaml::Sequence(items.into_iter().map(to_yaml).collect::<Result<_, _>>()?)
        }
        Json::Object(pairs) => Yaml::Mapping(
            pairs
                .into_iter()
                .map(|(key, value)| Ok((Yaml::Scalar(key), to_yaml(value)?)))
                .collect::<Result<_, String>>()?,
        ),
        _ => return Err("Every value in a Flow is text.".into()),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::app_window_tests::{open_project, open_window};
    use crate::window_session::test_fixtures::{rename, saved_project, sid};

    #[test]
    fn a_refused_flow_keeps_the_screen_unsaved_and_an_accepted_one_saves_both() {
        let project = saved_project("flow-with-screen");
        let app = AppRuntime::start().unwrap();
        let owner = open_project(&app, project.path());
        let (session, _, _) = open_window(&app, owner);
        app.sender
            .submit(move |ctx| {
                let window = &mut ctx
                    .app_sessions_mut()
                    .windows
                    .get_mut(&session)
                    .unwrap()
                    .session;
                let edit = rename(window.document().unwrap(), 1, 11, "Renamed");
                window.apply(&edit, 0).unwrap();
            })
            .unwrap()
            .wait()
            .unwrap();
        let screen_saved = || {
            let files = stellar_project::document_io::session::read_source(project.path());
            let files = files.unwrap().unwrap().files;
            files.values().any(|text| text.contains("Renamed"))
        };
        let request = |screen: u64| {
            let source = format!(
                r#"{{"format":"stellar-flow","schema_version":"1","id":"{}","name":"Sign up","feature":"account","entry":"form","screens":{{"form":"{}"}},"outcomes":{{}},"calls":[]}}"#,
                sid(900),
                sid(screen)
            );
            FlowSave::parse(&format!(r#"[{{"source":{source}}}]"#)).unwrap()
        };
        let flows = app.window_flows(session);

        let refused = flows.save(request(999), true).unwrap_err();
        assert!(refused.contains(&sid(999).to_string()), "{refused}");
        assert!(!screen_saved());
        assert_eq!(flows.list().unwrap(), "[]");

        let save = request(3);
        let room = save.result_bytes();
        let saved = flows.save(save, true).unwrap();
        assert!(saved.len() <= room);
        assert!(screen_saved());
        let listed = flows.list().unwrap();
        assert!(listed.contains(&saved[saved.find("sha256").unwrap()..saved.len() - 1]));
        assert!(!app.state().window(session).unwrap().has_unsaved_changes);
    }
}
