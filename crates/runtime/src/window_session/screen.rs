//! Adding a screen (View) to the window document, and following it in the tabs on Undo and Redo (ADR-0205).

use super::*;
use stellar_commands::command::Command;
use stellar_commands::id::CommandOrigin;
use stellar_commands::page_view::{AddPage, AddView, ViewContent};
use stellar_core_types::color::{Color, ColorSpace};
use stellar_document::css::style_defaults::ActiveStyleDefaults;
use stellar_document::definitions::DocumentDefinition;
use stellar_document::records::NodePayload;
use stellar_document::text_styles::DocumentTextStyles;

/// Longest screen name in bytes.
pub(crate) const MAX_SCREEN_NAME_BYTES: usize = 1024;

/// Tabs to restore when a screen insertion is replayed.
#[derive(Debug, Clone, Copy)]
pub(super) struct ScreenTab {
    view: StableId,
    previous: Option<StableId>,
}

impl ProjectWindowSession {
    /// Adds an empty screen after the others on the active page and opens it. The first screen of an empty project also
    /// creates the document and its page. The size follows the active screen, or 800 x 600 without one.
    pub(crate) fn create_screen(
        &mut self,
        command: CommandId,
        name: String,
        [view, root, page_id, document, typography]: [StableId; 5],
    ) -> Result<(), String> {
        if name.trim().is_empty()
            || name.len() > MAX_SCREEN_NAME_BYTES
            || name.chars().any(char::is_control)
        {
            return Err("화면 이름은 비어 있지 않은 한 줄이어야 합니다".into());
        }
        if self.edit_in_progress() {
            return Err("진행 중인 편집을 마친 뒤 화면을 추가하세요".into());
        }
        let first = self.document.is_none();
        // Another tool may have saved the first document since this window opened. A second one would conflict with it.
        if first
            && self
                .stale_state()
                .map_err(|error| error.to_string())?
                .is_some()
        {
            return Err(
                "다른 도구가 이 프로젝트에 문서를 저장했습니다. 다시 불러온 뒤 시도하세요".into(),
            );
        }

        let previous = self.tabs().active_view();
        let model = self.document().map(DocumentState::model);
        let page = model.and_then(|model| {
            let pages = &model.definition().pages;
            pages
                .iter()
                .find(|page| previous.is_some_and(|id| page.view(id).is_some()))
                .or_else(|| pages.first())
        });
        let size = previous
            .and_then(|id| model?.payload(page?.view(id)?.root_frame))
            .and_then(|payload| match payload {
                NodePayload::Frame(frame) if !frame.size.is_empty() => Some(frame.size),
                _ => None,
            })
            .unwrap_or_else(|| Size2::new(800.0, 600.0).expect("positive size"));
        let mut content = ViewContent::empty(view, name, root);
        content.nodes[0].display_name = "Frame 1".into();
        if let NodePayload::Frame(frame) = &mut content.nodes[0].payload {
            frame.size = size;
            frame.background =
                Some(Color::new(ColorSpace::Srgb, 1.0, 1.0, 1.0, 1.0).expect("opaque white"));
        }
        let insert = match page {
            Some(page) => Command::AddView(AddView {
                page: page.id,
                index: u32::try_from(page.views.len()).map_err(|error| error.to_string())?,
                content,
            }),
            None => Command::AddPage(AddPage {
                index: 0,
                page: page_id,
                name: "Page 1".into(),
                views: vec![content],
            }),
        };
        let transaction = CommandTransaction::new(command, CommandOrigin::User)
            .with_command(self.revision(), insert);
        if first {
            self.start_document(document, typography);
        }
        if let Err(error) =
            self.apply_and_select(&transaction, Selection::empty(), history_label::INSERT)
        {
            if first {
                self.document = None;
                self.seed_record_snapshot(None);
            }
            return Err(error.to_string());
        }
        self.open_view(view).map_err(|error| error.to_string())?;
        if let Some(entry) = self.history.history().entries().last() {
            let tab = ScreenTab { view, previous };
            self.screen_tabs.insert(entry.sequence, tab);
        }
        Ok(())
    }

    /// The unsaved document that receives the first screen. Same defaults as a new project.
    fn start_document(&mut self, document: StableId, typography: StableId) {
        let mut definition = DocumentDefinition::new(document, "Document".into());
        definition.text_styles = DocumentTextStyles::initial(typography);
        let mut model = DocumentModel::new(definition);
        model.replace_style_defaults(ActiveStyleDefaults::from_read(
            self.style_defaults_base.clone(),
            source::read_user_sets(self.identity.canonical_target()),
        ));
        model.track_record_changes();
        let records = model.to_records().ok().map(std::sync::Arc::new);
        self.document = Some(WindowDocument {
            state: DocumentState::new(model),
            saved_revision: DocumentRevision(0),
            style_revisions: 0,
            owned_chunks: BTreeSet::new(),
        });
        self.seed_record_snapshot(records);
    }

    /// After Undo removed a screen, closes its tab and returns to the tab that was active before. Redo opens it again.
    pub(super) fn follow_screen(&mut self, sequence: HistorySequence, redo: bool) {
        let (Some(tab), Some(document)) = (self.screen_tabs.get(&sequence), &self.document) else {
            return;
        };
        let tabs = self.history.view_mut().tabs_mut();
        if redo {
            let _ = tabs.open(document.state.model(), tab.view);
            return;
        }
        let shown = tabs.active_view() == Some(tab.view);
        let _ = tabs.close(tab.view);
        if let Some(previous) = tab.previous.filter(|_| shown) {
            // The previous tab may have been closed since. The neighbour then stays active.
            let _ = tabs.activate(previous);
        }
    }
}
