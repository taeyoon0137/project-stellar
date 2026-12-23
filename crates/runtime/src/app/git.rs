//! Git work for the project of one live window. Every call blocks, so the shell runs it on a worker thread.
//!
//! The window is the only selector: no folder crosses the shell boundary. Error text is fixed because Git
//! diagnostics can contain credentials or local paths.

use super::{AppRuntime, AppShared, ProjectSummary, WindowSessionHandle};
use std::sync::Arc;
use stellar_agent_host::json::{self, JsonValue as Json};
use stellar_git_porcelain::remote::connect::{
    connect_empty_github_remote, ConnectError, ConnectRemoteRequest, DEFAULT_REMOTE_NAME,
};
use stellar_git_porcelain::remote::credentials::CredentialDelegation;
use stellar_git_porcelain::remote::{list_remotes, RemoteError, RemoteUrl};
use stellar_git_porcelain::trust::{GatedGitRunner, GatedRunError};
use stellar_ops::git::GitSession;
use stellar_project::trust::TrustStatus;

const ACCESS: &str = "Open and trust this project before using Git.";
const CLOSED: &str = "The window closed or the project changed. Nothing was changed.";
const WORKTREE: &str = "Could not open the project folder as a Git worktree.";
const INVALID_URL: &str = "Enter a GitHub HTTPS or SSH repository URL without credentials.";

/// Git access of one window. The window, folder, project ID and user trust are checked again on every use.
pub struct WindowGit {
    shared: Arc<AppShared>,
    session: WindowSessionHandle,
}

impl std::fmt::Debug for WindowGit {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_tuple("WindowGit").field(&self.session).finish()
    }
}

impl AppRuntime {
    /// Selects the window without waiting. The first Git operation checks that it is open.
    pub fn window_git(&self, session: WindowSessionHandle) -> WindowGit {
        WindowGit {
            shared: Arc::clone(&self.shared),
            session,
        }
    }
}

impl WindowGit {
    fn project(&self) -> Option<ProjectSummary> {
        let state = self.shared.current_state();
        let project = state.project(state.window(self.session)?.project)?;
        (project.trust == TrustStatus::Trusted && project.verify_trust().is_ok())
            .then(|| project.clone())
    }

    pub(super) fn is_open(&self, project: &ProjectSummary) -> bool {
        self.project()
            .is_some_and(|now| now.project == project.project)
    }

    pub(super) fn open(&self) -> Result<(ProjectSummary, GitSession), String> {
        let project = self.project().ok_or(ACCESS)?;
        let git = GitSession::open_for_os_user(&project.canonical_root).map_err(|_| WORKTREE)?;
        Ok((project, git))
    }

    /// Reads the local `origin` setting without contacting the remote: `{"connected":bool,"url":string|null}`.
    ///
    /// `url` is null when the address is not a plain GitHub URL or when fetch and push use different addresses.
    pub fn origin(&self) -> Result<String, String> {
        origin(&self.open()?.1)
    }

    /// Adds an existing, empty GitHub repository as `origin` and returns the same value as [`Self::origin`].
    /// An existing `origin` is never replaced.
    pub fn connect(&self, url: &str) -> Result<String, String> {
        let url = RemoteUrl::new(url);
        if url.github_url().is_none() {
            return Err(INVALID_URL.into());
        }
        let (project, session) = self.open()?;
        let runner = session.git().runner().map_err(|_| ACCESS)?;
        let remote = GatedGitRunner::new(
            CredentialDelegation::system_git().apply(runner),
            session.git().trust(),
        );
        let request = ConnectRemoteRequest { name: None, url };
        connect_empty_github_remote(&remote, session.root(), &request, || self.is_open(&project))
            .map_err(connect_error)?;
        origin(&session)
            .map_err(|_| "Origin was added but could not be read. Refresh the connection.".into())
    }
}

fn origin(session: &GitSession) -> Result<String, String> {
    let remotes = list_remotes(session.git(), session.root())
        .map_err(|_| "Could not read the Git remotes of this project.")?;
    let origin = remotes.iter().find(|r| r.name == DEFAULT_REMOTE_NAME);
    let url = origin.and_then(|entry| {
        let fetch = entry.fetch_url.as_ref()?;
        (entry.push_urls.as_slice() == std::slice::from_ref(fetch))
            .then(|| fetch.github_url())
            .flatten()
    });
    Ok(json::write(&Json::object(vec![
        ("connected", Json::Bool(origin.is_some())),
        ("url", Json::opt_string(url)),
    ])))
}

fn connect_error(error: ConnectError) -> &'static str {
    match error {
        ConnectError::NotGitHub | ConnectError::InvalidGitHubUrl(_) => INVALID_URL,
        ConnectError::RemoteNameTaken { .. } => "This project already has an origin.",
        ConnectError::RemoteHasHistory { .. } => {
            "This repository is not empty. Clone it instead of connecting it."
        }
        ConnectError::Remote(RemoteError::Gate(GatedRunError::ProjectNotTrusted)) => CLOSED,
        ConnectError::Remote(_) | ConnectError::InvalidRemoteName => {
            "Could not connect this repository. Check the address and your Git access."
        }
    }
}
