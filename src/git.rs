//! Git for a project folder: its worktrees, their state and its history.
//!
//! Everything here runs `git` and waits for it, so the window calls it from a
//! background thread. `github` does the same with the GitHub CLI.
pub mod github;
pub mod graph;

use std::{
    collections::BTreeMap,
    io,
    path::{Path, PathBuf},
    process::{Command, Stdio},
    sync::RwLock,
};

pub type Result<T> = std::result::Result<T, String>;

/// Network commands give up after this many seconds instead of hanging.
const NETWORK_TIMEOUT: &str = "90";

/// The project that owns each linked worktree that ryn knows about. Project
/// settings, memory and the sidebar follow a worktree to its project.
static OWNERS: RwLock<BTreeMap<PathBuf, PathBuf>> = RwLock::new(BTreeMap::new());

/// Records the linked worktrees of `project`, replacing those recorded before.
pub fn set_owner(project: &Path, worktrees: impl IntoIterator<Item = PathBuf>) {
    let mut owners = OWNERS.write().unwrap_or_else(|e| e.into_inner());
    owners.retain(|_, owner| owner != project);
    for path in worktrees {
        if path != project {
            owners.insert(path, project.to_owned());
        }
    }
}

/// The project that owns the linked worktree at `path`, if ryn knows of one.
pub fn owner(path: &Path) -> Option<PathBuf> {
    OWNERS
        .read()
        .unwrap_or_else(|e| e.into_inner())
        .get(path)
        .cloned()
}

/// `path`'s project: the project that owns it when it is a linked worktree,
/// otherwise `path` itself.
pub fn project_of(path: &Path) -> PathBuf {
    owner(path).unwrap_or_else(|| path.to_owned())
}

pub(crate) fn command(program: &str, dir: &Path, network: bool) -> Command {
    let mut cmd = if network {
        let mut cmd = Command::new("/usr/bin/timeout");
        cmd.args([NETWORK_TIMEOUT, program]);
        cmd
    } else {
        Command::new(program)
    };
    cmd.current_dir(dir)
        // Fail instead of waiting for a password nobody can type.
        .env("GIT_TERMINAL_PROMPT", "0")
        // Reading status mustn't lock the index of a worktree an agent is using.
        .env("GIT_OPTIONAL_LOCKS", "0")
        .env("GH_PROMPT_DISABLED", "1")
        .env("GH_NO_UPDATE_NOTIFIER", "1")
        .env("GH_PAGER", "cat")
        .env("NO_COLOR", "1")
        .stdin(Stdio::null());
    cmd
}

pub(crate) fn run(mut cmd: Command, what: &str) -> Result<String> {
    let out = cmd.output().map_err(|e| {
        if e.kind() == io::ErrorKind::NotFound {
            format!("{what} is not installed.")
        } else {
            format!("Could not run {what} ({e})")
        }
    })?;
    if out.status.success() {
        return Ok(String::from_utf8_lossy(&out.stdout).into_owned());
    }
    match out.status.code() {
        Some(124) => return Err(format!("{what} timed out.")),
        Some(127) => return Err(format!("{what} is not installed.")),
        _ => {}
    }
    let error = String::from_utf8_lossy(&out.stderr);
    let lines = error
        .lines()
        .map(str::trim)
        .filter(|l| !l.is_empty() && !l.starts_with("hint:"))
        .take(6)
        .collect::<Vec<_>>();
    Err(if lines.is_empty() {
        format!("{what} failed.")
    } else {
        lines.join("\n")
    })
}

pub fn git(dir: &Path, args: &[&str]) -> Result<String> {
    let mut cmd = command("git", dir, false);
    cmd.args(args);
    run(cmd, "Git")
}

fn git_network(dir: &Path, args: &[&str]) -> Result<String> {
    let mut cmd = command("git", dir, true);
    cmd.args(args);
    run(cmd, "Git")
}

fn verify(dir: &Path, reference: &str) -> bool {
    git(dir, &["rev-parse", "--verify", "--quiet", reference]).is_ok()
}

/// Whether `folder` is the top folder of a Git worktree. A project inside
/// a repository's subfolder isn't treated as a repository.
pub fn is_repository(folder: &Path) -> bool {
    let Ok(top) = git(folder, &["rev-parse", "--show-toplevel"]) else {
        return false;
    };
    let top = PathBuf::from(top.trim_end_matches('\n'));
    let same = |a: &Path, b: &Path| match (a.canonicalize(), b.canonicalize()) {
        (Ok(a), Ok(b)) => a == b,
        _ => a == b,
    };
    same(&top, folder)
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Worktree {
    pub path: PathBuf,
    pub head: String,
    /// The branch checked out, without `refs/heads/`. None when detached.
    pub branch: Option<String>,
    pub bare: bool,
    pub locked: bool,
    /// Git says the folder is gone and the worktree can be pruned.
    pub prunable: bool,
}

impl Worktree {
    /// The branch, or the commit when detached.
    pub fn name(&self) -> String {
        match &self.branch {
            Some(branch) => branch.clone(),
            None if self.head.len() >= 7 => format!("Detached at {}", &self.head[..7]),
            None => "Detached".into(),
        }
    }
}

/// Reads `git worktree list --porcelain -z`.
pub fn parse_worktrees(text: &str) -> Vec<Worktree> {
    let mut out = Vec::new();
    let mut current: Option<Worktree> = None;
    for field in text.split('\0') {
        if field.is_empty() {
            out.extend(current.take());
            continue;
        }
        let (key, value) = field.split_once(' ').unwrap_or((field, ""));
        if key == "worktree" {
            out.extend(current.take());
            current = Some(Worktree {
                path: PathBuf::from(value),
                ..Default::default()
            });
            continue;
        }
        let Some(tree) = current.as_mut() else {
            continue;
        };
        match key {
            "HEAD" => tree.head = value.into(),
            "branch" => {
                tree.branch = Some(value.strip_prefix("refs/heads/").unwrap_or(value).into())
            }
            "bare" => tree.bare = true,
            "locked" => tree.locked = true,
            "prunable" => tree.prunable = true,
            _ => {}
        }
    }
    out.extend(current);
    out
}

/// Every worktree of the repository at `folder`, the main one first.
pub fn worktrees(folder: &Path) -> Result<Vec<Worktree>> {
    Ok(parse_worktrees(&git(
        folder,
        &["worktree", "list", "--porcelain", "-z"],
    )?))
}

/// A file with uncommitted changes.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Change {
    /// `M`, `A`, `D`, `R`, `C`, `T`, `U` (conflicted) or `?` (new to Git).
    pub code: char,
    pub path: String,
}

/// Files listed in a status at most, so a huge change stays quick to show.
const MAX_FILES: usize = 200;

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Status {
    pub upstream: Option<String>,
    /// The first files with changes.
    pub files: Vec<Change>,
    pub ahead: u32,
    pub behind: u32,
    /// Tracked files with changes, staged or not.
    pub changed: u32,
    pub untracked: u32,
    pub conflicts: u32,
}

impl Status {
    pub fn clean(&self) -> bool {
        self.changed == 0 && self.untracked == 0 && self.conflicts == 0
    }
}

/// Reads `git status --porcelain=v2 --branch`.
pub fn parse_status(text: &str) -> Status {
    let mut s = Status::default();
    for line in text.lines() {
        if let Some(upstream) = line.strip_prefix("# branch.upstream ") {
            s.upstream = Some(upstream.into());
        } else if let Some(counts) = line.strip_prefix("# branch.ab ") {
            for count in counts.split_whitespace() {
                if let Some(n) = count.strip_prefix('+') {
                    s.ahead = n.parse().unwrap_or_default();
                } else if let Some(n) = count.strip_prefix('-') {
                    s.behind = n.parse().unwrap_or_default();
                }
            }
        } else {
            let (fields, kind) = match line.as_bytes().first() {
                Some(b'1') => (9, 'M'),
                Some(b'2') => (10, 'R'),
                Some(b'u') => (11, 'U'),
                Some(b'?') => (2, '?'),
                _ => continue,
            };
            match kind {
                'U' => s.conflicts += 1,
                '?' => s.untracked += 1,
                _ => s.changed += 1,
            }
            let parts: Vec<&str> = line.splitn(fields, ' ').collect();
            let Some(path) = parts.last().filter(|_| parts.len() == fields) else {
                continue;
            };
            let code = match kind {
                'U' | '?' => kind,
                _ => parts[1].chars().find(|c| *c != '.').unwrap_or(kind),
            };
            if s.files.len() < MAX_FILES {
                s.files.push(Change {
                    code,
                    // A rename lists its new path, then a tab and its old one.
                    path: path.split('\t').next().unwrap_or(path).to_owned(),
                });
            }
        }
    }
    s
}

pub fn status(folder: &Path) -> Result<Status> {
    Ok(parse_status(&git(
        folder,
        &["status", "--porcelain=v2", "--branch"],
    )?))
}

/// The repository's main branch: what `origin/HEAD` points at, else `main`
/// or `master`, else the branch checked out in `folder`.
pub fn default_branch(folder: &Path) -> String {
    if let Ok(head) = git(
        folder,
        &[
            "symbolic-ref",
            "--quiet",
            "--short",
            "refs/remotes/origin/HEAD",
        ],
    ) && let Some(name) = head.trim().strip_prefix("origin/")
    {
        return name.into();
    }
    for name in ["main", "master"] {
        if verify(folder, &format!("refs/heads/{name}")) {
            return name.into();
        }
    }
    git(folder, &["branch", "--show-current"])
        .map(|b| b.trim().to_owned())
        .ok()
        .filter(|b| !b.is_empty())
        .unwrap_or_else(|| "main".into())
}

/// `branch` on `origin` when Git has a copy of it there, else the local branch.
pub fn base_ref(folder: &Path, branch: &str) -> String {
    let remote = format!("origin/{branch}");
    if verify(folder, &format!("refs/remotes/{remote}")) {
        remote
    } else {
        branch.into()
    }
}

/// Local branches, then branches on remotes, by name.
pub fn branches(folder: &Path) -> Result<Vec<String>> {
    let (mut local, remote) = branch_lists(folder)?;
    local.extend(remote);
    Ok(local)
}

/// Local branches, then remote ones such as `origin/main`.
pub fn branch_lists(folder: &Path) -> Result<(Vec<String>, Vec<String>)> {
    let text = git(
        folder,
        &[
            "for-each-ref",
            "--format=%(refname)",
            "refs/heads",
            "refs/remotes",
        ],
    )?;
    let mut local = Vec::new();
    let mut remote = Vec::new();
    for name in text.lines() {
        if let Some(branch) = name.strip_prefix("refs/heads/") {
            local.push(branch.to_owned());
        } else if let Some(branch) = name.strip_prefix("refs/remotes/")
            && !branch.ends_with("/HEAD")
        {
            remote.push(branch.to_owned());
        }
    }
    Ok((local, remote))
}

pub fn has_branch(folder: &Path, branch: &str) -> bool {
    verify(folder, &format!("refs/heads/{branch}"))
}

/// The branch name Git would use for `name`, or why it can't be one.
pub fn check_branch(folder: &Path, name: &str) -> Result<String> {
    let name = name.trim();
    if name.is_empty() {
        return Err("Enter a branch name.".into());
    }
    git(folder, &["check-ref-format", "--branch", name])
        .map(|n| n.trim().to_owned())
        .map_err(|_| format!("“{name}” can’t be a branch name."))
}

/// A commit as a list shows it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Line {
    pub id: String,
    pub subject: String,
    pub time: i64,
}

/// Commits on `folder`'s HEAD that `base` doesn't have, newest first, at most 50.
pub fn commits_since(folder: &Path, base: &str) -> Result<Vec<Line>> {
    let range = format!("{base}..HEAD");
    let text = git(
        folder,
        &["log", "--format=%H\x1f%at\x1f%s", "-n", "50", &range, "--"],
    )?;
    Ok(text
        .lines()
        .filter_map(|line| {
            let mut fields = line.splitn(3, FIELD);
            Some(Line {
                id: fields.next()?.to_owned(),
                time: fields.next()?.parse().unwrap_or_default(),
                subject: fields.next()?.to_owned(),
            })
        })
        .collect())
}

pub fn head(folder: &Path) -> Result<String> {
    Ok(git(folder, &["rev-parse", "HEAD"])?.trim().to_owned())
}

/// Updates the copies of `origin`'s branches. Does nothing without `origin`.
pub fn fetch(folder: &Path) -> Result<()> {
    if git(folder, &["remote", "get-url", "origin"]).is_err() {
        return Ok(());
    }
    git_network(folder, &["fetch", "--quiet", "--prune", "origin"]).map(drop)
}

/// A folder name for `branch`: its letters, digits, dots and dashes.
pub fn slug(branch: &str) -> String {
    let mut out = String::new();
    for c in branch.chars() {
        let c = if c.is_ascii_alphanumeric() || c == '.' || c == '_' {
            c
        } else {
            '-'
        };
        if !(c == '-' && (out.is_empty() || out.ends_with('-'))) {
            out.push(c);
        }
    }
    let out = out.trim_matches(['-', '.']).to_owned();
    if out.is_empty() {
        "worktree".into()
    } else {
        out
    }
}

/// A folder in `root` for `branch` that doesn't exist yet.
pub fn free_folder(root: &Path, branch: &str) -> PathBuf {
    let name = slug(branch);
    let mut path = root.join(&name);
    let mut n = 2;
    while path.exists() {
        path = root.join(format!("{name}-{n}"));
        n += 1;
    }
    path
}

/// How a new worktree gets its branch.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Start {
    /// A new branch from this commit or branch, not tracking it.
    New(String),
    /// A local branch that already exists.
    Existing,
    /// A new local branch that tracks this remote branch, such as a pull request's.
    Track(String),
}

/// Adds a worktree at `path` on `branch` to the repository at `repo`.
pub fn add_worktree(repo: &Path, path: &Path, branch: &str, start: &Start) -> Result<()> {
    if path.exists() {
        return Err(format!("{} already exists.", path.display()));
    }
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)
            .map_err(|e| format!("Could not create {} ({e})", parent.display()))?;
    }
    let target = path.to_string_lossy();
    let mut args = vec!["worktree", "add"];
    match start {
        Start::New(base) => args.extend(["--no-track", "-b", branch, &target, base]),
        Start::Existing => args.extend([&*target, branch]),
        Start::Track(remote) => args.extend(["--track", "-b", branch, &target, remote]),
    }
    git(repo, &args).map(drop)
}

/// Removes the worktree at `path`. Git refuses while it holds changes or
/// untracked files; ignored files such as build output go with the folder.
pub fn remove_worktree(repo: &Path, path: &Path) -> Result<()> {
    git(repo, &["worktree", "remove", &path.to_string_lossy()])?;
    let _ = git(repo, &["worktree", "prune"]);
    Ok(())
}

/// Deletes a local branch. `force` deletes it even when Git can't see it was
/// merged, as after a squash merge.
pub fn delete_branch(repo: &Path, branch: &str, force: bool) -> Result<()> {
    git(repo, &["branch", if force { "-D" } else { "-d" }, branch]).map(drop)
}

/// Renames a local branch, also when a worktree has it checked out.
pub fn rename_branch(repo: &Path, from: &str, to: &str) -> Result<()> {
    git(repo, &["branch", "-m", from, to]).map(drop)
}

/// Whether Git has a copy of `branch` from `origin`.
pub fn on_origin(folder: &Path, branch: &str) -> bool {
    verify(folder, &format!("refs/remotes/origin/{branch}"))
}

/// Makes `origin`'s `branch` the upstream of the local one.
pub fn track(folder: &Path, branch: &str) -> Result<()> {
    let upstream = format!("--set-upstream-to=origin/{branch}");
    git(folder, &["branch", &upstream, branch]).map(drop)
}

/// Moves the worktree at `from` to `to`, a folder that doesn't exist yet.
pub fn move_worktree(repo: &Path, from: &Path, to: &Path) -> Result<()> {
    if to.exists() {
        return Err(format!("{} already exists.", to.display()));
    }
    if let Some(parent) = to.parent() {
        std::fs::create_dir_all(parent)
            .map_err(|e| format!("Could not create {} ({e})", parent.display()))?;
    }
    let (from, to) = (from.to_string_lossy(), to.to_string_lossy());
    git(repo, &["worktree", "move", &from, &to]).map(drop)
}

/// Pushes `branch` to `origin` and makes that its upstream.
pub fn push(folder: &Path, branch: &str) -> Result<()> {
    let spec = format!("HEAD:refs/heads/{branch}");
    git_network(
        folder,
        &["push", "--quiet", "--set-upstream", "origin", &spec],
    )
    .map(drop)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RefKind {
    /// The branch checked out in the project folder.
    Head,
    Local,
    Remote,
    Tag,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Ref {
    pub name: String,
    pub kind: RefKind,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Commit {
    pub id: String,
    pub parents: Vec<String>,
    pub author: String,
    pub email: String,
    pub time: i64,
    pub subject: String,
    pub refs: Vec<Ref>,
}

/// Reads `%D` with full ref names.
fn parse_refs(text: &str) -> Vec<Ref> {
    let mut refs = Vec::new();
    for item in text.split(", ").filter(|s| !s.is_empty()) {
        let (head, name) = match item.strip_prefix("HEAD -> ") {
            Some(name) => (true, name),
            None => (false, item),
        };
        let name = name.strip_prefix("tag: ").unwrap_or(name);
        let (kind, short) = if let Some(n) = name.strip_prefix("refs/heads/") {
            (if head { RefKind::Head } else { RefKind::Local }, n)
        } else if let Some(n) = name.strip_prefix("refs/remotes/") {
            (RefKind::Remote, n)
        } else if let Some(n) = name.strip_prefix("refs/tags/") {
            (RefKind::Tag, n)
        } else {
            continue;
        };
        refs.push(Ref {
            name: short.into(),
            kind,
        });
    }
    refs
}

const FIELD: char = '\u{1f}';
const RECORD: char = '\u{1e}';

pub fn parse_log(text: &str) -> Vec<Commit> {
    text.split(RECORD)
        .filter_map(|record| {
            let mut fields = record.trim_start_matches('\n').split(FIELD);
            let id = fields.next().filter(|id| !id.is_empty())?.to_owned();
            let parents = fields.next()?.split_whitespace().map(Into::into).collect();
            let author = fields.next()?.to_owned();
            let email = fields.next()?.to_owned();
            let time = fields.next()?.parse().unwrap_or_default();
            let subject = fields.next()?.to_owned();
            let refs = parse_refs(fields.next().unwrap_or_default());
            Some(Commit {
                id,
                parents,
                author,
                email,
                time,
                subject,
                refs,
            })
        })
        .collect()
}

/// The newest `limit` commits on any branch, remote branch or tag, children
/// before their parents.
pub fn log(folder: &Path, limit: usize) -> Result<Vec<Commit>> {
    let limit = limit.to_string();
    let text = git(
        folder,
        &[
            "log",
            "--branches",
            "--remotes",
            "--tags",
            "HEAD",
            "--topo-order",
            "--decorate=full",
            "--decorate-refs-exclude=refs/remotes/*/HEAD",
            "-n",
            &limit,
            "--format=%H\x1f%P\x1f%an\x1f%ae\x1f%at\x1f%s\x1f%D\x1e",
            "--",
        ],
    );
    // An empty repository has no HEAD to start from.
    match text {
        Ok(text) => Ok(parse_log(&text)),
        Err(_) if !verify(folder, "HEAD") => Ok(Vec::new()),
        Err(e) => Err(e),
    }
}

/// A file a commit changed, with its diff.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct FileChange {
    pub path: String,
    /// The path before a rename or copy.
    pub from: Option<String>,
    pub added: u32,
    pub removed: u32,
    /// Git shows no lines for a binary file.
    pub binary: bool,
    /// The diff from its first `@@` line, empty when it's binary or too long to show.
    pub patch: String,
    pub created: bool,
    pub deleted: bool,
}

impl FileChange {
    /// `A`, `D`, `R` or `M`.
    pub fn code(&self) -> char {
        if self.from.is_some() {
            'R'
        } else if self.created {
            'A'
        } else if self.deleted {
            'D'
        } else {
            'M'
        }
    }
}

/// A commit with its whole message and the files it changed.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Detail {
    pub id: String,
    pub parents: Vec<String>,
    pub author: String,
    pub email: String,
    pub time: i64,
    pub subject: String,
    /// The message after its subject line.
    pub body: String,
    pub files: Vec<FileChange>,
    /// Some files' diffs were left out because the change is large.
    pub truncated: bool,
}

/// The tree of a repository with no files, to compare a first commit with.
const EMPTY_TREE: &str = "4b825dc642cb6eb9a060e54bf8d69288fbee4904";
/// Diff text read at most for one commit.
const MAX_PATCH: usize = 512 * 1024;
/// Diff lines kept at most for one file.
const MAX_FILE_LINES: usize = 1500;

/// Reads `git diff --numstat -z`: counts and paths, with both paths for a rename.
fn parse_numstat(text: &str) -> Vec<FileChange> {
    let mut parts = text.split('\0');
    let mut files = Vec::new();
    while let Some(entry) = parts.next() {
        let mut fields = entry.splitn(3, '\t');
        let (Some(added), Some(removed), Some(path)) =
            (fields.next(), fields.next(), fields.next())
        else {
            continue;
        };
        let binary = added == "-";
        let (path, from) = if path.is_empty() {
            // A rename lists its old path and then its new one.
            let from = parts.next().unwrap_or_default().to_owned();
            (parts.next().unwrap_or_default().to_owned(), Some(from))
        } else {
            (path.to_owned(), None)
        };
        files.push(FileChange {
            path,
            from,
            added: added.parse().unwrap_or_default(),
            removed: removed.parse().unwrap_or_default(),
            binary,
            ..Default::default()
        });
    }
    files
}

/// Splits a whole diff into each file's part, in the order Git listed them.
fn split_patch(text: &str) -> Vec<(String, bool, bool)> {
    let mut out: Vec<(String, bool, bool)> = Vec::new();
    for part in text
        .split("\ndiff --git ")
        .map(|p| p.trim_start_matches("diff --git "))
    {
        if part.trim().is_empty() {
            continue;
        }
        let added = part.lines().take(6).any(|l| l.starts_with("new file mode"));
        let deleted = part
            .lines()
            .take(6)
            .any(|l| l.starts_with("deleted file mode"));
        let hunks = part
            .find("\n@@")
            .map(|at| &part[at + 1..])
            .unwrap_or_default();
        let lines: Vec<&str> = hunks.lines().collect();
        let mut patch = lines[..lines.len().min(MAX_FILE_LINES)].join("\n");
        if lines.len() > MAX_FILE_LINES {
            patch.push_str(&format!("\n… {} more lines", lines.len() - MAX_FILE_LINES));
        }
        out.push((patch, added, deleted));
    }
    out
}

/// A commit's message and the files it changed, compared with its first parent.
pub fn detail(folder: &Path, id: &str) -> Result<Detail> {
    let meta = git(
        folder,
        &[
            "show",
            "-s",
            "--format=%H%x1f%P%x1f%an%x1f%ae%x1f%at%x1f%B",
            id,
            "--",
        ],
    )?;
    let mut fields = meta.splitn(6, FIELD);
    let mut field = || fields.next().unwrap_or_default().to_owned();
    let (full, parents, author, email, time, message) =
        (field(), field(), field(), field(), field(), field());
    let parents: Vec<String> = parents.split_whitespace().map(Into::into).collect();
    let message = message.trim_end();
    let (subject, body) = message.split_once('\n').unwrap_or((message, ""));
    let base = parents.first().map_or(EMPTY_TREE, String::as_str);
    let numstat = git(
        folder,
        &["diff", "--numstat", "-z", "-M", base, &full, "--"],
    )?;
    let mut files = parse_numstat(&numstat);
    let mut truncated = false;
    let patch = git(
        folder,
        &[
            "diff",
            "--no-color",
            "--no-ext-diff",
            "-M",
            base,
            &full,
            "--",
        ],
    )?;
    if patch.len() > MAX_PATCH {
        truncated = true;
    } else {
        let parts = split_patch(&patch);
        if parts.len() == files.len() {
            for (file, (text, added, deleted)) in files.iter_mut().zip(parts) {
                file.patch = text;
                file.created = added;
                file.deleted = deleted;
            }
        }
    }
    Ok(Detail {
        id: full,
        parents,
        author,
        email,
        time: time.parse().unwrap_or_default(),
        subject: subject.trim().to_owned(),
        body: body.trim().to_owned(),
        files,
        truncated,
    })
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use std::fs;

    /// Runs Git in `dir` with a fixed identity and no user configuration.
    pub fn sh(dir: &Path, args: &[&str]) -> String {
        let out = Command::new("git")
            .current_dir(dir)
            .env("GIT_CONFIG_GLOBAL", "/dev/null")
            .env("GIT_CONFIG_NOSYSTEM", "1")
            .args([
                "-c",
                "user.name=Tester",
                "-c",
                "user.email=tester@example.com",
                "-c",
                "init.defaultBranch=main",
                "-c",
                "commit.gpgsign=false",
            ])
            .args(args)
            .output()
            .unwrap();
        assert!(
            out.status.success(),
            "git {args:?}: {}",
            String::from_utf8_lossy(&out.stderr)
        );
        String::from_utf8(out.stdout).unwrap()
    }

    /// A repository with one commit on `main`.
    pub fn repository() -> (tempfile::TempDir, PathBuf) {
        let root = tempfile::tempdir().unwrap();
        fs::create_dir(root.path().join("app")).unwrap();
        let repo = root.path().join("app").canonicalize().unwrap();
        sh(&repo, &["init", "--quiet"]);
        fs::write(repo.join("readme"), "hello").unwrap();
        sh(&repo, &["add", "readme"]);
        sh(&repo, &["commit", "--quiet", "-m", "First"]);
        (root, repo)
    }

    #[test]
    fn reads_worktree_lists() {
        let text = "worktree /repo\0HEAD 1111111111\0branch refs/heads/main\0\0\
                    worktree /trees/a b\0HEAD 2222222222\0detached\0locked\0prunable gone\0\0";
        let trees = parse_worktrees(text);
        assert_eq!(trees.len(), 2);
        assert_eq!(trees[0].branch.as_deref(), Some("main"));
        assert_eq!(trees[0].name(), "main");
        assert_eq!(trees[1].path, Path::new("/trees/a b"));
        assert!(trees[1].branch.is_none() && trees[1].locked && trees[1].prunable);
        assert_eq!(trees[1].name(), "Detached at 2222222");
    }

    #[test]
    fn reads_status() {
        let text = "# branch.oid abc\n# branch.head feat\n# branch.upstream origin/feat\n\
                    # branch.ab +2 -3\n1 .M N... 100644 100644 100644 a b src/a.rs\n\
                    2 R. N... 100644 100644 100644 a b R100 new\told\n\
                    u UU N... 1 2 3 4 a b c conflict\n? scratch\n? more\n";
        let s = parse_status(text);
        let change = |code, path: &str| Change {
            code,
            path: path.into(),
        };
        assert_eq!(
            s,
            Status {
                upstream: Some("origin/feat".into()),
                files: vec![
                    change('M', "src/a.rs"),
                    change('R', "new"),
                    change('U', "conflict"),
                    change('?', "scratch"),
                    change('?', "more"),
                ],
                ahead: 2,
                behind: 3,
                changed: 2,
                untracked: 2,
                conflicts: 1,
            }
        );
        assert!(!s.clean());
        assert!(parse_status("# branch.oid abc\n# branch.head main\n").clean());
    }

    #[test]
    fn reads_history_and_refs() {
        let text = "aaa\x1fbbb ccc\x1fRyan\x1fr@example.com\x1f100\x1fMerge it\x1fHEAD -> refs/heads/main, \
                    refs/remotes/origin/main, tag: refs/tags/v1\x1e\n\
                    bbb\x1f\x1fRyan\x1fr@example.com\x1f90\x1fFirst\x1f\x1e\n";
        let log = parse_log(text);
        assert_eq!(log.len(), 2);
        assert_eq!((log[0].email.as_str(), log[1].time), ("r@example.com", 90));
        assert_eq!(log[0].parents, ["bbb", "ccc"]);
        assert_eq!(
            log[0].refs,
            [
                Ref {
                    name: "main".into(),
                    kind: RefKind::Head
                },
                Ref {
                    name: "origin/main".into(),
                    kind: RefKind::Remote
                },
                Ref {
                    name: "v1".into(),
                    kind: RefKind::Tag
                },
            ]
        );
        assert!(log[1].parents.is_empty() && log[1].refs.is_empty());
    }

    #[test]
    fn reads_changed_files() {
        let files = parse_numstat("3\t1\tsrc/a.rs\0-\t-\tlogo.png\x002\t0\t\0old.rs\0new.rs\0");
        assert_eq!(files.len(), 3);
        assert_eq!(
            (files[0].added, files[0].removed, files[0].code()),
            (3, 1, 'M')
        );
        assert!(files[1].binary && files[1].path == "logo.png");
        assert_eq!(
            (files[2].from.as_deref(), files[2].path.as_str()),
            (Some("old.rs"), "new.rs")
        );
        let parts = split_patch(
            "diff --git a/x b/x\nnew file mode 100644\n--- /dev/null\n+++ b/x\n@@ -0,0 +1 @@\n+hi\n\
             diff --git a/y b/y\n--- a/y\n+++ b/y\n@@ -1 +1 @@\n-a\n+b\n",
        );
        assert_eq!(parts.len(), 2);
        assert_eq!(parts[0], ("@@ -0,0 +1 @@\n+hi".into(), true, false));
        assert_eq!(parts[1].0, "@@ -1 +1 @@\n-a\n+b");
    }

    #[test]
    fn folder_names_follow_branches() {
        assert_eq!(slug("feat/git-view"), "feat-git-view");
        assert_eq!(slug("  fix: über//thing. "), "fix-ber-thing");
        assert_eq!(slug("///"), "worktree");
        let root = tempfile::tempdir().unwrap();
        assert_eq!(free_folder(root.path(), "a/b"), root.path().join("a-b"));
        fs::create_dir(root.path().join("a-b")).unwrap();
        assert_eq!(free_folder(root.path(), "a/b"), root.path().join("a-b-2"));
    }

    #[test]
    fn owners_follow_their_project() {
        let project = Path::new("/owners-test/project");
        set_owner(
            project,
            [project.to_owned(), PathBuf::from("/owners-test/tree")],
        );
        assert_eq!(
            owner(Path::new("/owners-test/tree")).as_deref(),
            Some(project)
        );
        assert_eq!(owner(project), None);
        assert_eq!(
            project_of(Path::new("/owners-test/other")),
            Path::new("/owners-test/other")
        );
        set_owner(project, []);
        assert_eq!(owner(Path::new("/owners-test/tree")), None);
    }

    #[test]
    fn manages_worktrees_in_a_repository() {
        let (root, repo) = repository();
        assert!(is_repository(&repo));
        fs::create_dir(repo.join("sub")).unwrap();
        assert!(!is_repository(&repo.join("sub")));
        assert!(!is_repository(root.path()));
        assert_eq!(default_branch(&repo), "main");
        assert_eq!(base_ref(&repo, "main"), "main");
        assert_eq!(check_branch(&repo, " feat/x ").unwrap(), "feat/x");
        assert!(check_branch(&repo, "bad..name").is_err());
        assert!(check_branch(&repo, "").is_err());

        let trees = root.path().join("trees");
        let path = free_folder(&trees, "feat/x");
        add_worktree(&repo, &path, "feat/x", &Start::New("main".into())).unwrap();
        assert!(add_worktree(&repo, &path, "feat/y", &Start::New("main".into())).is_err());
        let list = worktrees(&repo).unwrap();
        assert_eq!(list.len(), 2);
        assert_eq!(list[0].path, repo);
        assert_eq!(list[1].branch.as_deref(), Some("feat/x"));
        assert_eq!(
            list[1].path.canonicalize().unwrap(),
            path.canonicalize().unwrap()
        );
        assert!(has_branch(&repo, "feat/x"));
        let s = status(&path).unwrap();
        assert!(s.clean() && s.upstream.is_none(), "{s:?}");
        assert!(commits_since(&path, "main").unwrap().is_empty());

        fs::write(path.join("work"), "draft").unwrap();
        assert_eq!(status(&path).unwrap().untracked, 1);
        assert!(
            remove_worktree(&repo, &path).is_err(),
            "untracked files stop removal"
        );
        sh(&path, &["add", "work"]);
        sh(&path, &["commit", "--quiet", "-m", "Add work"]);
        let ahead = commits_since(&path, "main").unwrap();
        assert_eq!(ahead.len(), 1);
        assert_eq!(ahead[0].subject, "Add work");
        assert!(ahead[0].time > 0 && ahead[0].id.len() == 40);
        assert_eq!(status(&path).unwrap().files, []);

        // Renaming the branch and moving the folder keep the worktree.
        rename_branch(&repo, "feat/x", "feat/y").unwrap();
        assert_eq!(
            worktrees(&repo).unwrap()[1].branch.as_deref(),
            Some("feat/y")
        );
        let moved = trees.join("moved");
        move_worktree(&repo, &path, &moved).unwrap();
        assert!(!path.exists() && moved.join("work").exists());
        assert!(move_worktree(&repo, &moved, &moved).is_err());
        assert!(!on_origin(&repo, "feat/y"));
        rename_branch(&repo, "feat/y", "feat/x").unwrap();
        move_worktree(&repo, &moved, &path).unwrap();
        let log = log(&repo, 10).unwrap();
        assert_eq!(log.len(), 2);
        assert_eq!(log[0].subject, "Add work");
        assert_eq!(log[0].parents, [log[1].id.clone()]);
        let added = detail(&repo, &log[0].id).unwrap();
        assert_eq!(
            (added.subject.as_str(), added.email.as_str()),
            ("Add work", "tester@example.com")
        );
        assert_eq!(added.files.len(), 1);
        let file = &added.files[0];
        assert_eq!(
            (file.path.as_str(), file.code(), file.added, file.removed),
            ("work", 'A', 1, 0)
        );
        assert!(
            file.patch.starts_with("@@") && file.patch.contains("+"),
            "{file:?}"
        );
        // The first commit is compared with an empty tree.
        let first = detail(&repo, &log[1].id).unwrap();
        assert!(first.parents.is_empty() && !first.files.is_empty());

        remove_worktree(&repo, &path).unwrap();
        assert!(!path.exists());
        assert!(delete_branch(&repo, "feat/x", false).is_err(), "not merged");
        delete_branch(&repo, "feat/x", true).unwrap();
        assert!(!has_branch(&repo, "feat/x"));
        assert_eq!(worktrees(&repo).unwrap().len(), 1);

        // An existing branch is checked out as it is.
        sh(&repo, &["branch", "old"]);
        let old = free_folder(&trees, "old");
        add_worktree(&repo, &old, "old", &Start::Existing).unwrap();
        assert_eq!(worktrees(&repo).unwrap()[1].branch.as_deref(), Some("old"));
        assert_eq!(branches(&repo).unwrap(), ["main", "old"]);
        // Without origin there is nothing to fetch.
        fetch(&repo).unwrap();
    }

    #[test]
    fn empty_repository_has_no_history() {
        let root = tempfile::tempdir().unwrap();
        sh(root.path(), &["init", "--quiet"]);
        assert!(log(root.path(), 10).unwrap().is_empty());
    }
}
