//! Review of everything staged and a commit of exactly that review, for one live window.

use super::git::WindowGit;
use stellar_agent_host::json::{self, JsonValue as Json};
use stellar_git_porcelain::snapshot::SnapshotEntry;

fn count(value: u64) -> Json {
    Json::int(i64::try_from(value).unwrap_or(i64::MAX))
}

fn entry(entry: Option<&SnapshotEntry>) -> Json {
    entry.map_or(Json::Null, |entry| {
        Json::object(vec![
            ("mode", Json::string(entry.mode.to_string())),
            ("object", Json::string(entry.oid.as_str())),
        ])
    })
}

impl WindowGit {
    /// Lists everything the next commit would record. Changes nothing.
    pub fn commit_review(&self) -> Result<String, String> {
        let review = self.open()?.1.review_commit()?;
        let files = review
            .files
            .iter()
            .map(|file| {
                Json::object(vec![
                    ("path", Json::string(&file.path)),
                    ("before", entry(file.before.as_ref())),
                    ("after", entry(file.after.as_ref())),
                ])
            })
            .collect();
        let findings = review
            .findings
            .iter()
            .map(|finding| {
                Json::object(vec![
                    ("error", Json::Bool(finding.error)),
                    ("code", Json::string(finding.code)),
                    ("message", Json::string(&finding.message)),
                ])
            })
            .collect();
        Ok(json::write(&Json::object(vec![
            ("revision", Json::string(&review.revision)),
            ("branch", Json::string(&review.branch)),
            (
                "head",
                Json::opt_string(review.head.as_ref().map(|head| head.as_str())),
            ),
            ("files", Json::Array(files)),
            ("unstaged", count(review.unstaged)),
            ("untracked", count(review.untracked)),
            ("findings", Json::Array(findings)),
        ])))
    }

    /// Commits the reviewed files. A successful commit changes the branch, so the same review cannot be used twice.
    pub fn commit(&self, revision: &str, message: &str) -> Result<String, String> {
        let (project, session) = self.open()?;
        let done = session.commit_reviewed(revision, message, || self.is_open(&project))?;
        Ok(json::write(&Json::object(vec![
            ("commit", Json::string(done.commit.as_str())),
            ("message_changed", Json::Bool(done.message_changed)),
        ])))
    }
}
