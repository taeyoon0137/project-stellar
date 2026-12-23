//! Restore the locked libraries after the user has seen what will be downloaded (ADR-0222).
//!
//! The review reads the lock and the cache on this computer and never connects. The restore accepts only the revision of
//! that review, so a lock that changed in between downloads nothing. It uses the same steps as `stellar library fetch`.

use std::path::Path;

use stellar_dependencies::lock::LockDocument;
use stellar_git_porcelain::remote::{credentials::CredentialDelegation, redact_credentials};
use stellar_storage::hash::ContentHash;

use super::{
    check_cache_location, check_lock_matches, fetch_lock, fetch_settings, read_previous_lock,
    FetchReport, LibraryCommandError, LibraryTools,
};
use crate::library::{open_libraries, LibraryCache, LibraryCacheError};
use stellar_project::library_git::SystemGitCommands;

/// Settings that can send a request to another place than the reviewed address.
const REDIRECTING: [&str; 4] = [
    "url.*.insteadof",
    "core.sshcommand",
    "http.followredirects",
    "http.*.followredirects",
];

/// One locked library to show before a restore.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ReviewedLibrary {
    /// Dependency names from this project down to the library.
    pub path: String,
    /// Repository address. `***` replaces credentials, and a query is left out because it can hold a token.
    pub repository: String,
    /// Exact commit.
    pub commit: String,
    /// The library is already usable on this computer and needs no download.
    pub available: bool,
}

/// Every library that the lock names, with an ID for this exact list.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RestoreReview {
    /// ID of the reviewed list. It changes with the lock.
    pub revision: String,
    /// Libraries in lock order.
    pub libraries: Vec<ReviewedLibrary>,
}

/// Why a reviewed restore did not finish. The lock and `stellar.yaml` are never changed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RestoreError {
    /// The lock is not the one that was reviewed. Nothing was downloaded.
    Changed,
    /// These Git settings can replace the reviewed addresses. Nothing was downloaded.
    Redirected(Vec<String>),
    /// Git could not read its settings, so they could not be checked. Nothing was downloaded.
    SettingsUnreadable,
    /// The usual reasons of a fetch.
    Command(LibraryCommandError),
}

impl std::fmt::Display for RestoreError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            RestoreError::Changed => {
                f.write_str("확인한 뒤 라이브러리 lock이 바뀌었습니다. 목록을 다시 확인하세요")
            }
            RestoreError::Redirected(settings) => write!(
                f,
                "Git 설정이 확인한 주소를 다른 곳으로 바꿀 수 있어 받지 않았습니다: {}. 설정을 확인하거나 터미널에서 stellar library fetch를 쓰세요",
                settings.join(", ")
            ),
            RestoreError::SettingsUnreadable => {
                f.write_str("Git 설정을 읽지 못해 받을 주소를 확인할 수 없습니다. 받지 않았습니다")
            }
            RestoreError::Command(error) => write!(f, "{error}"),
        }
    }
}

impl std::error::Error for RestoreError {}

impl From<LibraryCommandError> for RestoreError {
    fn from(error: LibraryCommandError) -> RestoreError {
        RestoreError::Command(error)
    }
}

fn read(root: &Path) -> Result<LockDocument, LibraryCommandError> {
    let lock = read_previous_lock(root)?.ok_or(LibraryCommandError::NotLocked)?;
    check_lock_matches(root, &lock)?;
    Ok(lock)
}

fn revision(lock: &LockDocument) -> String {
    let mut bytes = Vec::new();
    for entry in lock.entries() {
        for part in [
            entry.dependency_path.to_string().as_str(),
            entry.repository.reveal(),
            &entry.key().to_string(),
            entry.content_hash.as_str(),
        ] {
            bytes.extend_from_slice(part.as_bytes());
            bytes.push(0);
        }
    }
    ContentHash::compute(&bytes).to_string()
}

/// Lists the locked libraries. Does not run Git, connect or write.
pub fn review_restore(
    root: &Path,
    cache: Result<&LibraryCache, &LibraryCacheError>,
    now_unix_ms: u64,
) -> Result<RestoreReview, LibraryCommandError> {
    let lock = read(root)?;
    let opened = open_libraries(root, cache, now_unix_ms).instance();
    Ok(RestoreReview {
        revision: revision(&lock),
        libraries: lock
            .entries()
            .iter()
            .map(|entry| ReviewedLibrary {
                path: entry.dependency_path.to_string(),
                repository: redact_credentials(entry.repository.reveal()),
                commit: entry.exact_commit.to_string(),
                available: opened.snapshot(&entry.key()).is_some(),
            })
            .collect(),
    })
}

/// Downloads the missing libraries of the review with this `revision` and checks every locked library.
pub fn restore_reviewed(
    root: &Path,
    tools: &mut LibraryTools,
    reviewed: &str,
    now_unix_ms: u64,
) -> Result<FetchReport, RestoreError> {
    check_cache_location(tools, root)?;
    let lock = read(root)?;
    if revision(&lock) != reviewed {
        return Err(RestoreError::Changed);
    }
    let settings: Vec<String> = fetch_settings(tools)
        .ok_or(RestoreError::SettingsUnreadable)?
        .into_iter()
        .filter(|name| REDIRECTING.contains(&name.to_ascii_lowercase().as_str()))
        .collect();
    if !settings.is_empty() {
        return Err(RestoreError::Redirected(settings));
    }
    // An app has no terminal in which Git could ask for a password.
    tools.git = SystemGitCommands(CredentialDelegation::system_git().apply(&tools.git.0));
    Ok(fetch_lock(tools, &lock, now_unix_ms)?)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_support::{scaffold_project, TempDir};
    use stellar_dependencies::content_hash::ContentHashText;
    use stellar_dependencies::declaration::{
        LibraryId, LogicalName, RepositoryUrl, SourceKind, VersionSelector,
    };
    use stellar_dependencies::graph::DependencyPath;
    use stellar_dependencies::lock::LockEntry;
    use stellar_dependencies::node::DeclNode;
    use stellar_project::lockfile_write::write_resolved_lockfile;

    /// Without this check a pull between the review and the approval would download a commit nobody saw.
    #[test]
    fn a_lock_changed_after_the_review_downloads_nothing() {
        let (project, data) = (
            TempDir::new("restore-project"),
            TempDir::new("restore-data"),
        );
        scaffold_project(&project.path);
        let library = crate::export_png::fixture::id(900);
        let manifest = project.path.join("stellar.yaml");
        let text = std::fs::read_to_string(&manifest).unwrap();
        let declared = format!(
            "dependencies:\n  kit:\n    source: git\n    library_id: \"{library}\"\n    repository: \"https://name:secret@example.invalid/kit.git\"\n    version:\n      branch: main\n"
        );
        std::fs::write(&manifest, text.replace("dependencies: {}\n", &declared)).unwrap();
        let lock = |commit: &str| {
            let entry = LockEntry {
                library_id: LibraryId::from_stable_id(library),
                source: SourceKind::Git,
                repository: RepositoryUrl::new("https://name:secret@example.invalid/kit.git")
                    .unwrap(),
                requested: VersionSelector::Branch(super::super::RefName::new("main").unwrap()),
                exact_commit: commit.repeat(20).parse().unwrap(),
                content_hash: ContentHashText::from_sha256_digest([1; 32]),
                schema_version: 1,
                dependency_path: DependencyPath::from_names(vec![LogicalName::new("kit").unwrap()]),
                dependencies: Vec::new(),
            };
            let document = LockDocument::from_node(&DeclNode::Mapping(vec![
                ("schema_version".into(), DeclNode::scalar("1")),
                ("resolved".into(), DeclNode::Sequence(vec![entry.to_node()])),
            ]))
            .unwrap();
            write_resolved_lockfile(&project.path, &document).unwrap();
        };
        lock("a1");
        let cache = LibraryCache::in_app_data(&data.path);
        let review = review_restore(&project.path, cache.as_ref(), 0).unwrap();
        let [shown] = review.libraries.as_slice() else {
            panic!("one library");
        };
        assert_eq!(shown.repository, "https://***@example.invalid/kit.git");
        assert!(!shown.available);
        assert_eq!(
            std::fs::read_dir(&data.path).unwrap().count(),
            0,
            "review writes nothing"
        );

        lock("b2");
        let mut tools = LibraryTools::in_app_data(&data.path).unwrap();
        let result = restore_reviewed(&project.path, &mut tools, &review.revision, 0);
        assert_eq!(result, Err(RestoreError::Changed));
    }
}
