//! A Git project's page: a board of its worktrees by stage, with a panel for
//! the one you pick, the commit history and the pull requests on GitHub.
//!
//! Each feature gets a worktree, chats run in it, a pull request takes it into
//! the main branch, and cleaning up removes the worktree once that merged.
mod avatars;
mod board;
mod commit;
mod detail;
mod forms;
mod history;
pub(crate) mod picker;
mod pulls;

use crate::view::Describe;
use crate::{
    App, display_path, folder_name,
    git::{
        self, Commit, Status, Worktree,
        github::{self, Checks, Pull, Repository, State},
    },
    icons::{Icon, icon},
    landing::WorktreeLink,
    view::{button, clipped, label, styled, tool},
};
use gtk::{
    Box, Button,
    Orientation::{Horizontal, Vertical},
    gio,
    glib::{self, Propagation, clone},
    prelude::*,
};
use std::{
    cell::{Cell, RefCell},
    collections::{HashMap, HashSet},
    path::{Path, PathBuf},
    rc::Rc,
    time::Duration,
};

/// How often an open Git page checks for changes, such as an agent's commits.
const REFRESH: Duration = Duration::from_secs(60);

/// A worktree with what the page shows of it.
#[derive(Clone)]
pub struct Tree {
    pub worktree: Worktree,
    /// The project's own folder, which can't be removed.
    pub main: bool,
    pub status: std::result::Result<Status, String>,
    /// Commits not on the main branch, newest first.
    pub ahead: Vec<git::Line>,
}

impl Tree {
    pub fn path(&self) -> &Path {
        &self.worktree.path
    }
    pub fn branch(&self) -> Option<&str> {
        self.worktree.branch.as_deref()
    }
    /// Commits made but not pushed to the branch's upstream.
    pub fn unpushed(&self) -> u32 {
        self.status
            .as_ref()
            .ok()
            .filter(|s| s.upstream.is_some())
            .map_or(0, |s| s.ahead)
    }
}

/// Where a worktree is on its way into the main branch.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Stage {
    /// No open or merged pull request yet.
    Progress,
    /// Its pull request is open.
    Review,
    /// Its pull request merged, so it can be cleaned up.
    Merged,
}

impl Stage {
    pub const ALL: [Stage; 3] = [Stage::Progress, Stage::Review, Stage::Merged];
    pub fn title(self) -> &'static str {
        match self {
            Stage::Progress => "In progress",
            Stage::Review => "In review",
            Stage::Merged => "Merged",
        }
    }
    pub fn tone(self) -> &'static str {
        match self {
            Stage::Progress => "stage-progress",
            Stage::Review => "stage-review",
            Stage::Merged => "stage-merged",
        }
    }
    /// What the column holds, under its title.
    pub fn about(self) -> &'static str {
        match self {
            Stage::Progress => "No pull request yet",
            Stage::Review => "Pull request open for review",
            Stage::Merged => "Merged into the main branch",
        }
    }
    /// A longer word on the column, as its tooltip.
    pub fn hint(self) -> &'static str {
        match self {
            Stage::Progress => {
                "Worktrees you’re still working on. Create a pull request when one is ready."
            }
            Stage::Review => {
                "Worktrees whose pull request is open on GitHub, as a draft or ready for review."
            }
            Stage::Merged => {
                "Worktrees whose pull request merged. Clean them up to remove the folder and local branch."
            }
        }
    }
    pub fn empty(self) -> &'static str {
        match self {
            Stage::Progress => "Worktrees without a pull request show here.",
            Stage::Review => "Worktrees with an open pull request show here.",
            Stage::Merged => "Merged worktrees wait here to be cleaned up.",
        }
    }
}

/// What a Git page knows about its project.
#[derive(Default)]
pub struct Snapshot {
    /// The main branch and the ref to compare with, such as `origin/main`.
    pub default: String,
    pub base: String,
    pub trees: Vec<Tree>,
    pub error: Option<String>,
    pub hosted: bool,
    /// None until GitHub answers.
    pub pulls: Option<std::result::Result<Vec<Pull>, String>>,
    pub github: Option<Repository>,
    pub commits: Option<std::result::Result<Vec<Commit>, String>>,
    /// GitHub logins by commit email, for authors' pictures.
    pub authors: HashMap<String, String>,
}

impl Snapshot {
    pub fn all_pulls(&self) -> &[Pull] {
        match &self.pulls {
            Some(Ok(pulls)) => pulls,
            _ => &[],
        }
    }
    /// The pull request of `tree`'s branch, unless that's the main branch.
    pub fn pull(&self, tree: &Tree) -> Option<&Pull> {
        tree.branch()
            .filter(|b| *b != self.default)
            .and_then(|b| pull_for(self.all_pulls(), b))
    }
    pub fn stage(&self, tree: &Tree) -> Stage {
        match self.pull(tree).map(Pull::state) {
            Some(State::Open | State::Draft) => Stage::Review,
            Some(State::Merged) => Stage::Merged,
            _ => Stage::Progress,
        }
    }
    pub fn tree(&self, path: &Path) -> Option<&Tree> {
        self.trees.iter().find(|t| t.path() == path)
    }
    /// Branches on `origin`, the main branch first, as a pull request's base.
    pub fn bases(&self, project: &Path) -> Vec<String> {
        let mut bases = vec![self.default.clone()];
        for b in git::branches(project).unwrap_or_default() {
            if let Some(name) = b.strip_prefix("origin/")
                && name != self.default
            {
                bases.push(name.to_owned());
            }
        }
        bases
    }
}

pub struct Page {
    pub page: Box,
    pub project: PathBuf,
    /// Notices above the board, such as a worktree list Git couldn't read.
    pub(crate) strip: Box,
    /// The board's columns.
    pub(crate) board: Box,
    pub(crate) history: Box,
    pub(crate) pulls: Box,
    drawer: gtk::Revealer,
    /// The picked worktree's details.
    pub(crate) panel: Box,
    detail: gtk::Label,
    github: Button,
    refresh: Button,
    pub(crate) state: RefCell<Snapshot>,
    /// The worktree whose details are open.
    pub(crate) selected: RefCell<Option<PathBuf>>,
    /// The Pull requests tab shows merged and closed ones instead of open
    /// ones. None until you pick, when it shows open ones if there are any.
    pub(crate) finished: Cell<Option<bool>>,
    /// The Worktrees tab, to switch to it from another tab.
    pub(crate) board_tab: gtk::RadioButton,
    /// The board around its cards, where a click closes the details.
    pub(crate) outside: gtk::EventBox,
    request: Cell<u64>,
    /// Network work running, so a refresh doesn't start another.
    fetching: Cell<bool>,
}

const TABS: [(&str, &str); 3] = [
    ("board", "Worktrees"),
    ("history", "History"),
    ("pulls", "Pull requests"),
];

pub fn scroll(content: &impl IsA<gtk::Widget>) -> gtk::ScrolledWindow {
    let scroll = gtk::ScrolledWindow::new(gtk::Adjustment::NONE, gtk::Adjustment::NONE);
    scroll.set_policy(gtk::PolicyType::Never, gtk::PolicyType::Automatic);
    scroll.add(content);
    scroll
}

pub fn clear(container: &Box) {
    for child in container.children() {
        container.remove(&child);
    }
}

/// A button with an icon and a caption.
pub fn icon_action(shape: Icon, text: &str) -> Button {
    let content = Box::new(Horizontal, 6);
    content.add(&icon(shape, 14));
    content.add(&gtk::Label::new(Some(text)));
    button("db-action", &content)
}

/// A short coloured label, such as a pull request's state.
pub fn badge(text: &str, tone: &str) -> gtk::Label {
    let badge = styled(label(text, "repo-badge"), tone);
    badge.set_valign(gtk::Align::Center);
    badge
}

pub fn notice(container: &Box, text: &str) {
    let note = label(text, "placeholder");
    note.set_line_wrap(true);
    note.set_max_width_chars(70);
    note.set_selectable(true);
    container.add(&note);
    note.show();
}

/// "3h ago" for a Unix time.
pub fn ago(time: i64) -> String {
    let now = glib::real_time() / 1_000_000;
    let seconds = (now - time).max(0);
    match seconds {
        0..60 => "just now".into(),
        60..3600 => format!("{}m ago", seconds / 60),
        3600..86400 => format!("{}h ago", seconds / 3600),
        86400..2_592_000 => format!("{}d ago", seconds / 86400),
        _ => glib::DateTime::from_unix_local(time)
            .ok()
            .and_then(|d| d.format("%b %-d, %Y").ok())
            .map(|d| d.to_string())
            .unwrap_or_default(),
    }
}

/// A Unix time from GitHub's ISO 8601 time.
pub fn iso_time(text: &str) -> Option<i64> {
    glib::DateTime::from_iso8601(text, Some(&glib::TimeZone::utc()))
        .ok()
        .map(|d| d.to_unix())
}

/// The pull request for `branch`: an open one first, then the newest.
pub fn pull_for<'a>(pulls: &'a [Pull], branch: &str) -> Option<&'a Pull> {
    pulls
        .iter()
        .filter(|p| p.head_ref_name == branch && !p.is_cross_repository)
        .max_by_key(|p| (p.open(), p.number))
}

pub fn open_uri(window: &gtk::Window, uri: &str) {
    if let Err(e) = gio::AppInfo::launch_default_for_uri(uri, None::<&gio::AppLaunchContext>) {
        crate::dialogs::error(window, &format!("Could not open {uri} ({e})"));
    }
}

/// Runs `work` on a background thread, then `done` with its result while ryn is open.
pub fn background<T: Send + 'static>(
    app: &Rc<App>,
    work: impl FnOnce() -> T + Send + 'static,
    done: impl FnOnce(&Rc<App>, T) + 'static,
) {
    let weak = Rc::downgrade(app);
    glib::MainContext::default().spawn_local(async move {
        let Ok(result) = gio::spawn_blocking(work).await else {
            return;
        };
        if let Some(app) = weak.upgrade() {
            done(&app, result);
        }
    });
}

/// Reads every worktree's state. Runs in the background. `known` is the
/// main branch GitHub reported, which beats a stale `origin/HEAD`.
fn read_local(project: &Path, known: Option<String>) -> Snapshot {
    let default = known.unwrap_or_else(|| git::default_branch(project));
    let base = git::base_ref(project, &default);
    let mut snapshot = Snapshot {
        default,
        ..Default::default()
    };
    match git::worktrees(project) {
        Ok(list) => {
            for worktree in list {
                if worktree.bare || worktree.prunable {
                    continue;
                }
                let main = worktree.path == project;
                let status = git::status(&worktree.path);
                let ahead = git::commits_since(&worktree.path, &base).unwrap_or_default();
                let tree = Tree {
                    worktree,
                    main,
                    status,
                    ahead,
                };
                if main {
                    snapshot.trees.insert(0, tree);
                } else {
                    snapshot.trees.push(tree);
                }
            }
        }
        Err(e) => snapshot.error = Some(e),
    }
    snapshot.base = base;
    snapshot.hosted = github::hosted(project);
    snapshot
}

type Remote = (
    Option<std::result::Result<Vec<Pull>, String>>,
    Option<Repository>,
    HashMap<String, String>,
);

/// Fetches from `origin` and asks GitHub for pull requests. Runs in the background.
fn read_remote(project: &Path, hosted: bool) -> (Option<String>, Remote) {
    let fetched = git::fetch(project).err();
    if !hosted {
        return (fetched, (None, None, HashMap::new()));
    }
    let pulls = github::pulls(project);
    let repository = pulls
        .is_ok()
        .then(|| github::repository(project).ok())
        .flatten();
    let authors = repository
        .is_some()
        .then(|| github::authors(project).ok())
        .flatten()
        .unwrap_or_default();
    (fetched, (Some(pulls), repository, authors))
}

impl Page {
    fn new(project: &Path) -> Self {
        let page = styled(Box::new(Vertical, 14), "repo-page");
        let header = Box::new(Horizontal, 10);
        header.add(&icon(Icon::Branch, 22));
        let names = Box::new(Vertical, 2);
        names.add(&label(&folder_name(project), "repo-title"));
        let detail = clipped(&display_path(project), "detail");
        detail.set_selectable(true);
        detail.set_can_focus(false);
        names.add(&detail);
        header.pack_start(&names, true, true, 0);
        let github = icon_action(Icon::Arrow, "GitHub");
        github.set_valign(gtk::Align::Center);
        github.show_all();
        github.set_no_show_all(true);
        github.hide();
        header.add(&github);
        let refresh = tool(Icon::Refresh, "Refresh from Git and GitHub");
        refresh.set_valign(gtk::Align::Center);
        header.add(&refresh);
        page.add(&header);

        let bar = Box::new(Horizontal, 10);
        let group = styled(Box::new(Horizontal, 4), "repo-tabs");
        group.set_halign(gtk::Align::Start);
        let tabs = TABS.map(|(_, title)| {
            let tab = gtk::RadioButton::with_label(title);
            tab.set_mode(false);
            group.add(&tab);
            tab
        });
        for tab in &tabs[1..] {
            tab.join_group(Some(&tabs[0]));
        }
        bar.pack_start(&group, true, true, 0);
        page.add(&bar);

        let stack = crate::transitions::stack();
        stack.set_homogeneous(false);
        // The board, with the picked worktree's panel over its right side.
        let layer = gtk::Overlay::new();
        let lanes = Box::new(Vertical, 14);
        let strip = Box::new(Vertical, 0);
        lanes.add(&strip);
        let board = styled(Box::new(Horizontal, 12), "repo-board");
        board.set_homogeneous(true);
        lanes.add(&board);
        // A click on the board around its cards closes the details. Cards
        // handle their own clicks, so only the space between them gets here.
        let outside = gtk::EventBox::new();
        // Only for clicks: a window of its own to draw in isn't needed.
        outside.set_visible_window(false);
        outside.add(&lanes);
        let scrolled = styled(scroll(&outside), "repo-lanes");
        layer.add(&scrolled);
        let panel = styled(Box::new(Vertical, 16), "repo-panel");
        let frame = styled(Box::new(Vertical, 0), "repo-drawer");
        frame.set_size_request(400, -1);
        frame.pack_start(&scroll(&panel), true, true, 0);
        let drawer = gtk::Revealer::new();
        drawer.set_transition_type(gtk::RevealerTransitionType::SlideLeft);
        drawer.set_halign(gtk::Align::End);
        drawer.set_valign(gtk::Align::Fill);
        drawer.add(&frame);
        layer.add_overlay(&drawer);
        stack.add_named(&layer, TABS[0].0);
        let history = styled(Box::new(Vertical, 0), "repo-list");
        stack.add_named(&scroll(&history), TABS[1].0);
        let pulls = styled(Box::new(Vertical, 10), "repo-list");
        stack.add_named(&scroll(&pulls), TABS[2].0);
        page.pack_start(&stack, true, true, 0);
        for (tab, (name, _)) in tabs.iter().zip(TABS) {
            tab.connect_toggled(clone!(@weak stack => move |tab| {
                if tab.is_active() {
                    stack.set_visible_child_name(name);
                }
            }));
        }
        Self {
            page,
            project: project.to_owned(),
            strip,
            board,
            history,
            pulls,
            drawer,
            panel,
            detail,
            github,
            refresh,
            state: Default::default(),
            selected: Default::default(),
            finished: Cell::new(None),
            request: Cell::new(0),
            fetching: Cell::new(false),
            outside,
            board_tab: tabs[0].clone(),
        }
    }

    #[cfg(test)]
    pub fn trees(&self) -> Vec<Tree> {
        self.state.borrow().trees.clone()
    }

    pub fn base(&self) -> (String, String) {
        let state = self.state.borrow();
        (state.default.clone(), state.base.clone())
    }

    pub fn merges(&self) -> Vec<github::Merge> {
        self.state
            .borrow()
            .github
            .as_ref()
            .map(|g| g.merges.clone())
            .unwrap_or_else(|| vec![github::Merge::Commit])
    }

    /// Whether the details panel shows a worktree.
    #[cfg(test)]
    pub fn panel_open(&self) -> bool {
        self.drawer.reveals_child()
    }
}

impl App {
    /// The project of `folder`'s Git page, if it has one.
    pub fn git_project(&self, folder: &Path) -> Option<PathBuf> {
        let project = git::project_of(folder);
        self.git_projects
            .borrow()
            .contains(&project)
            .then_some(project)
    }

    /// Finds the worktrees of every Git project and shows them in the sidebar.
    pub fn scan_worktrees(self: &Rc<Self>) {
        let projects: Vec<PathBuf> = self
            .project_links
            .borrow()
            .iter()
            .map(|(p, _)| p.clone())
            .collect();
        let mut claimed = HashSet::new();
        for project in &projects {
            let found = git::is_repository(project)
                .then(|| git::worktrees(project).ok())
                .flatten();
            self.apply_worktrees(project, found, &projects, &mut claimed);
        }
    }

    /// Reads `project`'s worktrees again and updates the sidebar.
    pub fn rescan_project(self: &Rc<Self>, project: &Path) {
        let projects: Vec<PathBuf> = self
            .project_links
            .borrow()
            .iter()
            .map(|(p, _)| p.clone())
            .collect();
        let mut claimed: HashSet<PathBuf> = projects
            .iter()
            .filter(|p| *p != project)
            .flat_map(|p| self.worktrees.borrow().get(p).cloned().unwrap_or_default())
            .collect();
        let found = git::worktrees(project).ok();
        self.apply_worktrees(project, found, &projects, &mut claimed);
    }

    fn apply_worktrees(
        self: &Rc<Self>,
        project: &Path,
        found: Option<Vec<Worktree>>,
        projects: &[PathBuf],
        claimed: &mut HashSet<PathBuf>,
    ) {
        let is_git = found.is_some();
        if let Some((_, link)) = self
            .project_links
            .borrow()
            .iter()
            .find(|(p, _)| p == project)
        {
            link.git.set_visible(is_git);
            link.home_git.set_visible(is_git);
        }
        if is_git {
            self.git_projects.borrow_mut().insert(project.to_owned());
        } else {
            self.git_projects.borrow_mut().remove(project);
        }
        // A worktree that is a project itself, or already under another
        // project of the same repository, stays where it is.
        let listed: Vec<Worktree> = found
            .unwrap_or_default()
            .into_iter()
            .filter(|w| {
                !w.bare
                    && !w.prunable
                    && w.path != project
                    && !projects.contains(&w.path)
                    && claimed.insert(w.path.clone())
            })
            .collect();
        git::set_owner(project, listed.iter().map(|w| w.path.clone()));
        self.worktrees.borrow_mut().insert(
            project.to_owned(),
            listed.iter().map(|w| w.path.clone()).collect(),
        );
        let items: Vec<(PathBuf, String)> =
            listed.iter().map(|w| (w.path.clone(), w.name())).collect();
        for link in self.ui.landing.set_worktrees(project, &items) {
            self.connect_worktree(link);
        }
    }

    fn connect_worktree(self: &Rc<Self>, link: WorktreeLink) {
        let app = self;
        let path = link.path;
        link.new_chat.connect_clicked(
            clone!(@weak app, @strong path => move |b| app.project_menu(b, &path)),
        );
        link.folder.connect_button_press_event(
            clone!(@weak app, @strong path => @default-return Propagation::Proceed, move |b, event| {
                if event.button() == 3 {
                    app.project_menu(b, &path);
                    return Propagation::Stop;
                }
                Propagation::Proceed
            }),
        );
    }

    /// Shows the Git page of `folder`'s project.
    pub fn open_repo(self: &Rc<Self>, folder: &Path) {
        let Some(project) = self.git_project(folder) else {
            return;
        };
        let current = self.repo.borrow().clone();
        let page = match current {
            Some(page) if page.project == project => page,
            old => {
                if let Some(old) = old {
                    self.ui.pages.remove(&old.page);
                }
                let page = Rc::new(Page::new(&project));
                self.connect_page(&page);
                self.ui.pages.add(&page.page);
                page.page.show_all();
                self.repo.replace(Some(page.clone()));
                page
            }
        };
        self.folder.replace(Some(project));
        self.update_navigation(None);
        self.ui.page_title.set_text("Git");
        self.ui.pages.set_visible_child(&page.page);
        self.load_repo(&page, true);
    }

    fn connect_page(self: &Rc<Self>, page: &Rc<Page>) {
        let app = self;
        let weak = Rc::downgrade(page);
        page.refresh
            .connect_clicked(clone!(@weak app, @strong weak => move |_| {
                if let Some(page) = weak.upgrade() {
                    app.load_repo(&page, true);
                }
            }));
        page.github
            .connect_clicked(clone!(@weak app, @strong weak => move |_| {
                if let Some(page) = weak.upgrade()
                    && let Some(repo) = &page.state.borrow().github
                {
                    open_uri(&app.ui.window, &repo.url);
                }
            }));
        page.outside.connect_button_press_event(
            clone!(@weak app, @strong weak => @default-return Propagation::Proceed, move |_, event| {
                if event.button() == 1
                    && let Some(page) = weak.upgrade()
                    && page.selected.borrow().is_some()
                {
                    app.select(&page, None);
                }
                Propagation::Proceed
            }),
        );
        glib::timeout_add_local(
            REFRESH,
            clone!(@weak app, @strong weak => @default-return glib::ControlFlow::Break, move || {
                let Some(page) = weak.upgrade() else {
                    return glib::ControlFlow::Break;
                };
                if app.ui.pages.visible_child().as_ref() == Some(page.page.upcast_ref())
                    && modal_free(&app)
                {
                    app.load_repo(&page, true);
                }
                glib::ControlFlow::Continue
            }),
        );
    }

    /// Reads the project's worktrees and history, then, with `network`,
    /// fetches and asks GitHub for pull requests.
    pub fn load_repo(self: &Rc<Self>, page: &Rc<Page>, network: bool) {
        let request = page.request.get() + 1;
        page.request.set(request);
        let project = page.project.clone();
        let known = page
            .state
            .borrow()
            .github
            .as_ref()
            .and_then(|g| g.default_branch.clone());
        let weak = Rc::downgrade(page);
        background(
            self,
            clone!(@strong project => move || {
                let local = read_local(&project, known);
                let commits = git::log(&project, 300);
                (local, commits)
            }),
            clone!(@strong weak => move |app, (local, commits)| {
                let Some(page) = weak.upgrade() else { return };
                if page.request.get() != request {
                    return;
                }
                {
                    let mut state = page.state.borrow_mut();
                    let pulls = state.pulls.take();
                    let github = state.github.take();
                    let authors = std::mem::take(&mut state.authors);
                    *state = Snapshot { pulls, github, authors, commits: Some(commits), ..local };
                }
                app.render_repo(&page);
                if network && !page.fetching.get() {
                    app.load_remote(&page);
                }
            }),
        );
    }

    fn load_remote(self: &Rc<Self>, page: &Rc<Page>) {
        page.fetching.set(true);
        page.refresh.set_sensitive(false);
        let project = page.project.clone();
        let hosted = page.state.borrow().hosted;
        let weak = Rc::downgrade(page);
        background(
            self,
            move || read_remote(&project, hosted),
            move |app, (fetched, (pulls, github, authors))| {
                let Some(page) = weak.upgrade() else { return };
                page.fetching.set(false);
                page.refresh.set_sensitive(true);
                if let Some(e) = fetched {
                    eprintln!("Could not fetch {} ({e})", page.project.display());
                }
                {
                    let mut state = page.state.borrow_mut();
                    state.pulls = pulls;
                    if github.is_some() || !hosted {
                        state.github = github;
                    }
                    if !authors.is_empty() {
                        state.authors = authors;
                    }
                }
                // Fetching may have moved the main branch and remote branches.
                app.load_repo(&page, false);
            },
        );
    }

    /// Opens the details of the worktree at `path`, or closes them with None.
    pub fn select(self: &Rc<Self>, page: &Rc<Page>, path: Option<&Path>) {
        page.selected.replace(path.map(Path::to_path_buf));
        self.render_board(page);
        self.render_detail(page);
    }

    fn render_repo(self: &Rc<Self>, page: &Rc<Page>) {
        let state = page.state.borrow();
        let worktrees = state.trees.len().saturating_sub(1);
        let mut detail = format!(
            "{} · main branch {}",
            display_path(&page.project),
            state.default
        );
        if worktrees > 0 {
            detail.push_str(&format!(
                " · {worktrees} worktree{}",
                if worktrees == 1 { "" } else { "s" }
            ));
        }
        page.detail.set_text(&detail);
        page.github.set_visible(state.github.is_some());
        let gone = page
            .selected
            .borrow()
            .as_ref()
            .is_some_and(|p| state.tree(p).is_none());
        drop(state);
        if gone {
            page.selected.replace(None);
        }
        self.render_board(page);
        self.render_detail(page);
        self.render_pulls(page);
        self.render_history(page);
    }
}

fn modal_free(app: &App) -> bool {
    crate::modal::active_dialog(&app.ui.window).is_none() && !app.ui.settings.modal.is_open()
}

/// The state of `p`, after its number when `numbered`.
pub fn state_badge(p: &Pull, numbered: bool) -> gtk::Label {
    let state = p.state();
    let tone = match state {
        State::Open => "badge-open",
        State::Draft => "badge-muted",
        State::Merged => "badge-merged",
        State::Closed => "badge-closed",
    };
    let text = if numbered {
        format!("#{} {}", p.number, state.name())
    } else {
        state.name().into()
    };
    let b = badge(&text, tone);
    b.describe(Some(&p.title));
    b
}

pub fn checks_badge(p: &Pull) -> Option<gtk::Label> {
    let (text, tone) = match p.checks() {
        Checks::None => return None,
        Checks::Pending => ("Checks running", "badge-muted"),
        Checks::Passing => ("Checks passed", "badge-passing"),
        Checks::Failing => ("Checks failed", "badge-closed"),
    };
    p.open().then(|| badge(text, tone))
}
