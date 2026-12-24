//! Pull requests through the GitHub CLI, signed in as you. ryn never sees
//! a token: `gh` keeps it.
use super::{Result, command, git, run};
use serde::Deserialize;
use std::{collections::HashMap, path::Path};

fn gh(folder: &Path, args: &[&str]) -> Result<String> {
    let mut cmd = command("gh", folder, true);
    cmd.args(args);
    run(cmd, "GitHub CLI").map_err(|e| {
        if e.contains("not installed") {
            "Install the GitHub CLI (gh) and run “gh auth login” to see pull requests.".into()
        } else if e.contains("gh auth login") || e.contains("authentication") {
            "Run “gh auth login” in a terminal to see pull requests.".into()
        } else {
            e
        }
    })
}

/// Whether `origin` is on GitHub.
pub fn hosted(folder: &Path) -> bool {
    git(folder, &["remote", "get-url", "origin"]).is_ok_and(|url| url.contains("github.com"))
}

#[derive(Clone, Debug, Default, Deserialize, PartialEq, Eq)]
pub struct Author {
    #[serde(default)]
    pub login: String,
}

/// A check run or a commit status on a pull request.
#[derive(Clone, Debug, Default, Deserialize, PartialEq, Eq)]
#[serde(default)]
pub struct Check {
    /// A check run's name.
    pub name: Option<String>,
    /// A commit status's name.
    pub context: Option<String>,
    pub status: Option<String>,
    pub conclusion: Option<String>,
    /// Commit statuses report a state instead.
    pub state: Option<String>,
}

impl Check {
    pub fn title(&self) -> &str {
        self.name
            .as_deref()
            .or(self.context.as_deref())
            .unwrap_or("Check")
    }

    /// How this one check went.
    pub fn result(&self) -> Checks {
        let result = self
            .conclusion
            .as_deref()
            .filter(|c| !c.is_empty())
            .or(self.state.as_deref())
            .unwrap_or("");
        match result {
            "FAILURE" | "ERROR" | "TIMED_OUT" | "CANCELLED" | "ACTION_REQUIRED"
            | "STARTUP_FAILURE" => Checks::Failing,
            "SUCCESS" | "NEUTRAL" | "SKIPPED" => Checks::Passing,
            _ => Checks::Pending,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Checks {
    None,
    Pending,
    Passing,
    Failing,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum State {
    Open,
    Draft,
    Merged,
    Closed,
}

impl State {
    pub fn name(self) -> &'static str {
        match self {
            State::Open => "Open",
            State::Draft => "Draft",
            State::Merged => "Merged",
            State::Closed => "Closed",
        }
    }
}

#[derive(Clone, Debug, Default, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase", default)]
pub struct Pull {
    pub number: u64,
    pub title: String,
    state: String,
    is_draft: bool,
    pub head_ref_name: String,
    pub head_ref_oid: String,
    pub base_ref_name: String,
    pub url: String,
    pub author: Author,
    pub updated_at: String,
    pub review_decision: Option<String>,
    pub status_check_rollup: Option<Vec<Check>>,
    pub is_cross_repository: bool,
}

impl Pull {
    pub fn state(&self) -> State {
        match self.state.as_str() {
            "MERGED" => State::Merged,
            "CLOSED" => State::Closed,
            _ if self.is_draft => State::Draft,
            _ => State::Open,
        }
    }

    pub fn open(&self) -> bool {
        matches!(self.state(), State::Open | State::Draft)
    }

    pub fn checks(&self) -> Checks {
        let checks = self.status_check_rollup.as_deref().unwrap_or_default();
        if checks.is_empty() {
            return Checks::None;
        }
        let results: Vec<Checks> = checks.iter().map(Check::result).collect();
        if results.contains(&Checks::Failing) {
            Checks::Failing
        } else if results.contains(&Checks::Pending) {
            Checks::Pending
        } else {
            Checks::Passing
        }
    }

    /// What reviewers decided, in words, when they decided something.
    pub fn review(&self) -> Option<&'static str> {
        match self.review_decision.as_deref()? {
            "APPROVED" => Some("Approved"),
            "CHANGES_REQUESTED" => Some("Changes requested"),
            "REVIEW_REQUIRED" => Some("Review required"),
            _ => None,
        }
    }
}

const FIELDS: &str = "number,title,state,isDraft,headRefName,headRefOid,baseRefName,url,\
                      author,updatedAt,reviewDecision,statusCheckRollup,isCrossRepository";

pub fn parse_pulls(text: &str) -> Result<Vec<Pull>> {
    serde_json::from_str(text).map_err(|e| format!("Unexpected answer from GitHub ({e})"))
}

/// Open pull requests and the most recent closed ones, newest first.
pub fn pulls(folder: &Path) -> Result<Vec<Pull>> {
    parse_pulls(&gh(
        folder,
        &[
            "pr", "list", "--state", "all", "--limit", "40", "--json", FIELDS,
        ],
    )?)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Merge {
    Commit,
    Squash,
    Rebase,
}

impl Merge {
    pub fn name(self) -> &'static str {
        match self {
            Merge::Commit => "Create a merge commit",
            Merge::Squash => "Squash and merge",
            Merge::Rebase => "Rebase and merge",
        }
    }
    fn flag(self) -> &'static str {
        match self {
            Merge::Commit => "--merge",
            Merge::Squash => "--squash",
            Merge::Rebase => "--rebase",
        }
    }
}

#[derive(Clone, Debug, Default, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase", default)]
struct RepoView {
    url: String,
    default_branch_ref: Option<BranchRef>,
    merge_commit_allowed: bool,
    squash_merge_allowed: bool,
    rebase_merge_allowed: bool,
}

#[derive(Clone, Debug, Default, Deserialize, PartialEq, Eq)]
#[serde(default)]
struct BranchRef {
    name: String,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Repository {
    pub url: String,
    /// The branch pull requests merge into unless they say otherwise.
    pub default_branch: Option<String>,
    /// The ways the repository lets pull requests merge.
    pub merges: Vec<Merge>,
}

pub fn parse_repository(text: &str) -> Result<Repository> {
    let view: RepoView =
        serde_json::from_str(text).map_err(|e| format!("Unexpected answer from GitHub ({e})"))?;
    let merges = [
        (view.merge_commit_allowed, Merge::Commit),
        (view.squash_merge_allowed, Merge::Squash),
        (view.rebase_merge_allowed, Merge::Rebase),
    ]
    .into_iter()
    .filter_map(|(allowed, merge)| allowed.then_some(merge))
    .collect();
    Ok(Repository {
        url: view.url,
        default_branch: view
            .default_branch_ref
            .map(|b| b.name)
            .filter(|n| !n.is_empty()),
        merges,
    })
}

pub fn repository(folder: &Path) -> Result<Repository> {
    parse_repository(&gh(
        folder,
        &[
            "repo",
            "view",
            "--json",
            "url,defaultBranchRef,mergeCommitAllowed,squashMergeAllowed,rebaseMergeAllowed",
        ],
    )?)
}

#[derive(Deserialize)]
struct CommitAuthor {
    #[serde(default)]
    email: String,
}

#[derive(Deserialize)]
struct CommitInfo {
    author: Option<CommitAuthor>,
}

#[derive(Deserialize)]
struct ListedCommit {
    commit: CommitInfo,
    /// The GitHub account the commit's email belongs to, when there is one.
    author: Option<Author>,
}

/// GitHub logins by commit email, from a list of commits GitHub returned.
pub fn parse_authors(text: &str) -> Result<HashMap<String, String>> {
    let list: Vec<ListedCommit> =
        serde_json::from_str(text).map_err(|e| format!("Unexpected answer from GitHub ({e})"))?;
    Ok(list
        .into_iter()
        .filter_map(|c| {
            let email = c.commit.author?.email.to_lowercase();
            let login = c.author?.login;
            (!email.is_empty() && !login.is_empty()).then_some((email, login))
        })
        .collect())
}

/// GitHub logins for the emails of the newest 100 commits on the main branch,
/// to show their authors' pictures.
pub fn authors(folder: &Path) -> Result<HashMap<String, String>> {
    parse_authors(&gh(
        folder,
        &["api", "repos/{owner}/{repo}/commits?per_page=100"],
    )?)
}

/// The GitHub login in a no-reply address, such as
/// `123+octocat@users.noreply.github.com`.
pub fn noreply_login(email: &str) -> Option<String> {
    let name = email
        .to_lowercase()
        .strip_suffix("@users.noreply.github.com")?
        .to_owned();
    let login = name.rsplit_once('+').map_or(name.as_str(), |(_, l)| l);
    (!login.is_empty()).then(|| login.to_owned())
}

/// Opens a pull request from `head` into `base` and returns its address.
pub fn create(
    folder: &Path,
    base: &str,
    head: &str,
    title: &str,
    body: &str,
    draft: bool,
) -> Result<String> {
    let mut args = vec![
        "pr", "create", "--base", base, "--head", head, "--title", title, "--body", body,
    ];
    if draft {
        args.push("--draft");
    }
    let out = gh(folder, &args)?;
    Ok(out
        .lines()
        .rev()
        .find(|l| l.starts_with("https://"))
        .unwrap_or_default()
        .trim()
        .to_owned())
}

#[derive(Deserialize)]
struct Body {
    #[serde(default)]
    body: String,
}

/// A pull request's description.
pub fn body(folder: &Path, number: u64) -> Result<String> {
    let text = gh(
        folder,
        &["pr", "view", &number.to_string(), "--json", "body"],
    )?;
    serde_json::from_str::<Body>(&text)
        .map(|b| b.body)
        .map_err(|e| format!("Unexpected answer from GitHub ({e})"))
}

/// Changes a pull request's title, description and base, and asks
/// `reviewers` (GitHub logins) to review it.
pub fn edit(
    folder: &Path,
    number: u64,
    title: &str,
    body: &str,
    base: &str,
    reviewers: &[String],
) -> Result<()> {
    let number = number.to_string();
    let mut args = vec![
        "pr", "edit", &number, "--title", title, "--body", body, "--base", base,
    ];
    let reviewers = reviewers.join(",");
    if !reviewers.is_empty() {
        args.extend(["--add-reviewer", &reviewers]);
    }
    gh(folder, &args).map(drop)
}

/// Marks a pull request ready for review, or turns it back into a draft.
pub fn set_draft(folder: &Path, number: u64, draft: bool) -> Result<()> {
    let number = number.to_string();
    let mut args = vec!["pr", "ready", &number];
    if draft {
        args.push("--undo");
    }
    gh(folder, &args).map(drop)
}

/// Closes a pull request without merging it, or opens it again.
pub fn set_closed(folder: &Path, number: u64, closed: bool) -> Result<()> {
    let action = if closed { "close" } else { "reopen" };
    gh(folder, &["pr", action, &number.to_string()]).map(drop)
}

/// `text` with everything but letters, digits and `-._~` percent-encoded,
/// for a branch name in an API path.
fn encode(text: &str) -> String {
    text.bytes()
        .map(|b| match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'.' | b'_' | b'~' => {
                (b as char).to_string()
            }
            _ => format!("%{b:02X}"),
        })
        .collect()
}

/// Renames a branch on GitHub. Its pull requests follow the new name.
pub fn rename_branch(folder: &Path, from: &str, to: &str) -> Result<()> {
    let path = format!("repos/{{owner}}/{{repo}}/branches/{}/rename", encode(from));
    let name = format!("new_name={to}");
    gh(folder, &["api", "--method", "POST", &path, "-f", &name]).map(drop)
}

/// Merges pull request `number`. Its branch stays: cleaning up the worktree
/// removes the local branch.
pub fn merge(folder: &Path, number: u64, how: Merge) -> Result<()> {
    gh(folder, &["pr", "merge", &number.to_string(), how.flag()]).map(drop)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_pull_requests() {
        let text = r#"[
          {"number":4,"title":"Git view","state":"OPEN","isDraft":true,"headRefName":"feat/git",
           "headRefOid":"abc","baseRefName":"main","url":"https://github.com/o/r/pull/4",
           "author":{"login":"ryan","is_bot":false},"updatedAt":"2026-12-24T10:19:12Z",
           "reviewDecision":"","isCrossRepository":false,
           "statusCheckRollup":[{"__typename":"CheckRun","status":"COMPLETED","conclusion":"SUCCESS"},
                                {"__typename":"StatusContext","state":"PENDING"}]},
          {"number":3,"title":"Older","state":"MERGED","isDraft":false,"headRefName":"feat/a",
           "headRefOid":"def","baseRefName":"main","url":"u","author":{"login":"ryan"},
           "updatedAt":"2026-12-20T10:00:00Z","reviewDecision":"APPROVED","statusCheckRollup":[],
           "isCrossRepository":false}
        ]"#;
        let pulls = parse_pulls(text).unwrap();
        assert_eq!(pulls[0].state(), State::Draft);
        assert!(pulls[0].open());
        assert_eq!(pulls[0].checks(), Checks::Pending);
        assert_eq!(pulls[0].review(), None);
        assert_eq!(pulls[0].author.login, "ryan");
        assert_eq!(pulls[1].state(), State::Merged);
        assert!(!pulls[1].open());
        assert_eq!(pulls[1].checks(), Checks::None);
        assert_eq!(pulls[1].review(), Some("Approved"));
        assert!(parse_pulls("not json").is_err());
    }

    #[test]
    fn summarizes_checks() {
        let pull = |checks: &[(Option<&str>, Option<&str>, Option<&str>)]| Pull {
            status_check_rollup: Some(
                checks
                    .iter()
                    .map(|(status, conclusion, state)| Check {
                        status: status.map(Into::into),
                        conclusion: conclusion.map(Into::into),
                        state: state.map(Into::into),
                        ..Default::default()
                    })
                    .collect(),
            ),
            ..Default::default()
        };
        let done = Some("COMPLETED");
        assert_eq!(
            pull(&[(done, Some("SUCCESS"), None), (None, None, Some("SUCCESS"))]).checks(),
            Checks::Passing
        );
        assert_eq!(
            pull(&[(done, Some("SUCCESS"), None), (done, Some("FAILURE"), None)]).checks(),
            Checks::Failing
        );
        assert_eq!(
            pull(&[(Some("IN_PROGRESS"), None, None)]).checks(),
            Checks::Pending
        );
    }

    #[test]
    fn finds_authors_logins() {
        let text = r#"[
            {"commit":{"author":{"email":"Ryan@Example.com"}},"author":{"login":"ryan"}},
            {"commit":{"author":{"email":"ghost@example.com"}},"author":null}
        ]"#;
        let authors = parse_authors(text).unwrap();
        assert_eq!(authors.len(), 1);
        assert_eq!(authors["ryan@example.com"], "ryan");
        assert_eq!(
            noreply_login("123+Octocat@users.noreply.github.com").as_deref(),
            Some("octocat")
        );
        assert_eq!(
            noreply_login("hubot@users.noreply.github.com").as_deref(),
            Some("hubot")
        );
        assert_eq!(noreply_login("me@example.com"), None);
    }

    #[test]
    fn names_checks_and_encodes_branches() {
        let run = Check {
            name: Some("build".into()),
            status: Some("COMPLETED".into()),
            conclusion: Some("FAILURE".into()),
            ..Default::default()
        };
        assert_eq!((run.title(), run.result()), ("build", Checks::Failing));
        let status = Check {
            context: Some("ci/lint".into()),
            state: Some("SUCCESS".into()),
            ..Default::default()
        };
        assert_eq!(
            (status.title(), status.result()),
            ("ci/lint", Checks::Passing)
        );
        assert_eq!(Check::default().result(), Checks::Pending);
        assert_eq!(encode("feat/git view"), "feat%2Fgit%20view");
    }

    #[test]
    fn reads_merge_settings() {
        let repo = parse_repository(
            r#"{"url":"https://github.com/o/r","defaultBranchRef":{"name":"trunk"},"mergeCommitAllowed":true,
                "squashMergeAllowed":false,"rebaseMergeAllowed":true}"#,
        )
        .unwrap();
        assert_eq!(repo.url, "https://github.com/o/r");
        assert_eq!(repo.merges, [Merge::Commit, Merge::Rebase]);
        assert_eq!(repo.default_branch.as_deref(), Some("trunk"));
        assert_eq!(parse_repository("{}").unwrap(), Repository::default());
    }
}
