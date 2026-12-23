//! Review and download the locked libraries of a project window (ADR-0222).
//!
//! These calls read the disk and may wait for the network, so the shell calls them from a worker thread.

use stellar_agent_host::json::{self, JsonValue as Json};
use stellar_ops::library::{now_unix_ms, LibraryCache};
use stellar_ops::library_materialize::{restore_reviewed, review_restore, LibraryTools};

use super::*;

const ACCESS: &str = "라이브러리를 받으려면 열린 프로젝트를 신뢰해야 합니다";

/// Library access of one window. The window, its folder and its trust are checked again on every use.
pub struct WindowLibraryRestore {
    session: WindowSessionHandle,
    shared: Arc<AppShared>,
}

impl fmt::Debug for WindowLibraryRestore {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_tuple("WindowLibraryRestore")
            .field(&self.session)
            .finish()
    }
}

impl AppRuntime {
    /// Selects the window without waiting.
    pub fn library_restore(&self, session: WindowSessionHandle) -> WindowLibraryRestore {
        WindowLibraryRestore {
            session,
            shared: Arc::clone(&self.shared),
        }
    }
}

impl WindowLibraryRestore {
    fn root(&self) -> Result<PathBuf, String> {
        let state = self.shared.current_state();
        let project = state
            .window(self.session)
            .and_then(|window| state.project(window.project))
            .ok_or(ACCESS)?;
        project.verify_trust().map_err(|_| ACCESS)?;
        Ok(project.canonical_root.clone())
    }

    /// The locked libraries as JSON: `{"revision","libraries":[{"path","repository","commit","available"}]}`. Reads this
    /// computer only.
    pub fn review(&self) -> Result<String, String> {
        let root = self.root()?;
        let cache = LibraryCache::os_default();
        let review =
            review_restore(&root, cache.as_ref(), now_unix_ms()).map_err(|e| e.to_string())?;
        let rows = review.libraries.into_iter().map(|library| {
            Json::object(vec![
                ("path", Json::string(library.path)),
                ("repository", Json::string(library.repository)),
                ("commit", Json::string(library.commit)),
                ("available", Json::Bool(library.available)),
            ])
        });
        Ok(json::write(&Json::object(vec![
            ("revision", Json::string(review.revision)),
            ("libraries", Json::Array(rows.collect())),
        ])))
    }

    /// Downloads what the review with this `revision` listed as missing and checks every locked library. The lock stays as
    /// it is. Open windows load the libraries on their next use.
    pub fn restore(&self, revision: &str) -> Result<(), String> {
        let root = self.root()?;
        let mut tools = LibraryTools::os_default().map_err(|e| e.to_string())?;
        restore_reviewed(&root, &mut tools, revision, now_unix_ms()).map_err(|e| e.to_string())?;
        Ok(())
    }
}
