//! The panel beside the board for the worktree you pick. From the top: its
//! name and stage, a few facts, the next step towards merging, then its chats,
//! pull request, commits and uncommitted files. Its ⋯ menu manages the worktree.
use super::{
    Page, Snapshot, Stage, Tree, ago,
    avatars::{self, Person},
    badge,
    board::Sessions,
    board::dot,
    checks_badge, clear, icon_action, iso_time, open_uri, state_badge,
};
use crate::view::Describe;
use crate::{
    App,
    dialogs::Choices,
    git::github::{self, Checks, State},
    icons::{self, Icon, icon},
    profile::Profile,
    view::{button, clipped, label, styled, tool},
};
use gtk::{
    Box, Button,
    Orientation::{Horizontal, Vertical},
    gio,
    glib::{self, clone},
    prelude::*,
};
use std::rc::Rc;

/// Rows a section lists before saying how many more there are.
const SHOWN: usize = 10;

/// A card in the panel with a heading, an optional count and room for a
/// button at the heading's end.
fn card(panel: &Box, shape: Icon, title: &str, count: Option<usize>) -> (Box, Box) {
    let part = styled(Box::new(Vertical, 6), "repo-block");
    let heading = Box::new(Horizontal, 7);
    heading.add(&icon(shape, 14));
    heading.add(&label(title, "repo-section-title"));
    if let Some(n) = count {
        let count = label(&n.to_string(), "repo-count");
        count.set_valign(gtk::Align::Center);
        heading.add(&count);
    }
    part.add(&heading);
    panel.add(&part);
    (part, heading)
}

fn more(part: &Box, total: usize) {
    if total > SHOWN {
        let rest = label(&format!("and {} more", total - SHOWN), "repo-meta");
        rest.set_xalign(0.);
        part.add(&rest);
    }
}

fn row(content: &Box) -> Button {
    styled(button("repo-row", content), "flat")
}

fn note(part: &Box, text: &str) {
    let note = label(text, "repo-meta");
    note.set_line_wrap(true);
    note.set_xalign(0.);
    part.add(&note);
}

fn plural(n: usize, one: &str) -> String {
    format!("{n} {one}{}", if n == 1 { "" } else { "s" })
}

/// A small ⋯ button for a card's or the panel's menu.
fn menu_button(hint: &str) -> Button {
    let more = styled(button("repo-more", &label("⋯", "repo-more-glyph")), "flat");
    more.set_valign(gtk::Align::Center);
    crate::view::name(&more, hint);
    more
}

impl App {
    pub(super) fn render_detail(self: &Rc<Self>, page: &Rc<Page>) {
        let panel = &page.panel;
        clear(panel);
        let state = page.state.borrow();
        let selected = page.selected.borrow().clone();
        let Some(tree) = selected.as_deref().and_then(|p| state.tree(p)) else {
            page.drawer.set_reveal_child(false);
            return;
        };
        self.detail_header(page, tree, &state);
        detail_facts(panel, tree, &state);
        self.detail_next(page, tree, &state);
        self.detail_chats(page, tree);
        if !tree.main && state.hosted {
            self.detail_pull(page, tree, &state);
        }
        self.detail_commits(page, tree, &state);
        detail_changes(panel, tree);
        panel.show_all();
        page.drawer.set_reveal_child(true);
    }

    fn detail_header(self: &Rc<Self>, page: &Rc<Page>, tree: &Tree, state: &Snapshot) {
        let head = styled(Box::new(Vertical, 8), "repo-panel-head");
        page.panel.add(&head);
        let top = Box::new(Horizontal, 8);
        top.add(&icon(Icon::Branch, 18));
        let name = clipped(&tree.worktree.name(), "repo-panel-title");
        name.set_ellipsize(gtk::pango::EllipsizeMode::End);
        name.set_selectable(true);
        name.set_can_focus(false);
        top.pack_start(&name, true, true, 0);
        let manage = menu_button("Worktree options");
        let app = self;
        let weak = Rc::downgrade(page);
        let target = tree.clone();
        let merged = state
            .pull(tree)
            .filter(|p| p.state() == State::Merged)
            .cloned();
        manage.connect_clicked(clone!(@weak app, @strong weak => move |b| {
            if let Some(page) = weak.upgrade() {
                app.tree_options(b, &page, &target, merged.as_ref());
            }
        }));
        top.add(&manage);
        let close = tool(Icon::Close, "Close details");
        close.connect_clicked(clone!(@weak app, @strong weak => move |_| {
            if let Some(page) = weak.upgrade() {
                app.select(&page, None);
            }
        }));
        top.add(&close);
        head.add(&top);

        let stage = Box::new(Horizontal, 6);
        let s = state.stage(tree);
        let pill = styled(Box::new(Horizontal, 6), "repo-stage");
        pill.add(&dot(s.tone()));
        pill.add(&label(s.title(), "repo-stage-text"));
        pill.describe(Some(s.hint()));
        stage.add(&pill);
        if let Some(p) = state.pull(tree) {
            stage.add(&state_badge(p, true));
            if let Some(checks) = checks_badge(p) {
                stage.add(&checks);
            }
        }
        if tree.worktree.locked {
            stage.add(&badge("Locked", "badge-muted"));
        }
        head.add(&stage);
    }

    /// The worktree's ⋯ menu: its folder, and renaming, moving or removing it.
    fn tree_options(
        self: &Rc<Self>,
        anchor: &Button,
        page: &Rc<Page>,
        tree: &Tree,
        merged: Option<&github::Pull>,
    ) {
        let menu = Choices::new(anchor);
        let app = self;
        let folder = tree.path().to_owned();
        menu.add(Icon::Shell, "Open a terminal here")
            .connect_clicked(clone!(@weak app, @strong folder => move |_| {
                app.launch(&folder, Profile::Shell.into());
            }));
        menu.add(Icon::Folder, "Open the folder").connect_clicked(
            clone!(@weak app, @strong folder => move |_| {
                open_uri(&app.ui.window, &gio::File::for_path(&folder).uri());
            }),
        );
        menu.add(Icon::Copy, "Copy the folder’s path")
            .connect_clicked(clone!(@strong folder => move |_| {
                gtk::Clipboard::get(&gtk::gdk::SELECTION_CLIPBOARD)
                    .set_text(&folder.to_string_lossy());
            }));
        let weak = Rc::downgrade(page);
        if !tree.main {
            if tree.branch().is_some() {
                let target = tree.clone();
                menu.add(Icon::Edit, "Rename branch…").connect_clicked(
                    clone!(@weak app, @strong weak => move |_| {
                        if let Some(page) = weak.upgrade() {
                            app.rename_tree(&page, &target);
                        }
                    }),
                );
            }
            let target = tree.clone();
            menu.add(Icon::Folder, "Move folder…").connect_clicked(
                clone!(@weak app, @strong weak => move |_| {
                    if let Some(page) = weak.upgrade() {
                        app.move_tree(&page, &target);
                    }
                }),
            );
            let target = tree.clone();
            let merged = merged.cloned();
            let remove = menu.add(
                Icon::Close,
                if merged.is_some() {
                    "Clean up…"
                } else {
                    "Remove worktree…"
                },
            );
            remove.style_context().add_class("repo-danger");
            remove.connect_clicked(clone!(@weak app, @strong weak => move |_| {
                if let Some(page) = weak.upgrade() {
                    app.remove_tree(&page, &target, merged.as_ref());
                }
            }));
        }
        menu.open();
    }

    /// What to do next to get the worktree merged, with the button that does it.
    fn detail_next(self: &Rc<Self>, page: &Rc<Page>, tree: &Tree, state: &Snapshot) {
        let next = styled(Box::new(Vertical, 10), "repo-next");
        let app = self;
        let weak = Rc::downgrade(page);
        let pull = state.pull(tree);
        let unpushed = tree.unpushed();
        let (text, primary): (String, Option<Button>) = match state.stage(tree) {
            _ if unpushed > 0 && pull.is_some_and(|p| p.open()) => {
                let push = styled(
                    icon_action(
                        Icon::Up,
                        &format!("Push {}", plural(unpushed as usize, "commit")),
                    ),
                    "repo-go",
                );
                let target = tree.clone();
                push.connect_clicked(clone!(@weak app, @strong weak => move |b| {
                    if let Some(page) = weak.upgrade() {
                        app.push_tree(b, &page, &target);
                    }
                }));
                (
                    format!(
                        "{} not on GitHub yet. Push them to update the pull request.",
                        plural(unpushed as usize, "commit")
                    ),
                    Some(push),
                )
            }
            Stage::Progress if !state.hosted || tree.branch().is_none() => (
                "Work here in a chat or terminal. Commits stay on this worktree’s branch.".into(),
                None,
            ),
            Stage::Progress if tree.ahead.is_empty() => (
                format!(
                    "Nothing beyond {} yet. Commit your work, then open a pull request.",
                    state.base
                ),
                None,
            ),
            Stage::Progress => {
                let create = styled(
                    icon_action(Icon::PullRequest, "Create pull request"),
                    "repo-go",
                );
                let target = tree.clone();
                create.connect_clicked(clone!(@weak app, @strong weak => move |_| {
                    if let Some(page) = weak.upgrade() {
                        app.create_pull(&page, &target);
                    }
                }));
                (
                    format!(
                        "{} ready. Open a pull request when you want it reviewed.",
                        plural(tree.ahead.len(), "commit")
                    ),
                    Some(create),
                )
            }
            Stage::Review => match pull {
                Some(p) if p.state() == State::Draft => {
                    let ready = styled(icon_action(Icon::Eye, "Ready for review"), "repo-go");
                    let number = p.number;
                    ready.connect_clicked(clone!(@weak app, @strong weak => move |b| {
                        if let Some(page) = weak.upgrade() {
                            let project = page.project.clone();
                            app.pull_step(b, &page, "Saving…", move || github::set_draft(&project, number, false));
                        }
                    }));
                    (
                        format!(
                            "#{} is a draft. Mark it ready when it can be reviewed.",
                            p.number
                        ),
                        Some(ready),
                    )
                }
                Some(p) => {
                    let merge = styled(icon_action(Icon::Check, "Merge…"), "repo-go");
                    let target = p.clone();
                    merge.connect_clicked(clone!(@weak app, @strong weak => move |b| {
                        if let Some(page) = weak.upgrade() {
                            app.merge_menu(b, &page, &target);
                        }
                    }));
                    let text = match (p.checks(), p.review()) {
                        (Checks::Failing, _) => {
                            format!("#{}’s checks failed. Fix them before merging.", p.number)
                        }
                        (Checks::Pending, _) => {
                            format!("#{}’s checks are still running.", p.number)
                        }
                        (_, Some("Approved")) => {
                            format!("#{} is approved and ready to merge.", p.number)
                        }
                        (_, Some(review)) => format!("#{}: {}.", p.number, review.to_lowercase()),
                        _ => format!("#{} is waiting for review.", p.number),
                    };
                    (text, Some(merge))
                }
                None => (String::new(), None),
            },
            Stage::Merged => {
                let clean = styled(icon_action(Icon::Check, "Clean up"), "repo-go");
                clean.describe(Some(
                    "Remove this worktree’s folder and local branch and archive its chats",
                ));
                let target = tree.clone();
                let merged = pull.cloned();
                clean.connect_clicked(clone!(@weak app, @strong weak => move |_| {
                    if let Some(page) = weak.upgrade() {
                        app.remove_tree(&page, &target, merged.as_ref());
                    }
                }));
                (
                    format!(
                        "Merged into {}. Clean up removes the folder and local branch and archives its chats.",
                        pull.map_or(state.default.as_str(), |p| p.base_ref_name.as_str())
                    ),
                    Some(clean),
                )
            }
        };
        if !text.is_empty() {
            let words = label(&text, "repo-next-text");
            words.set_line_wrap(true);
            words.set_xalign(0.);
            next.add(&words);
        }
        let buttons = Box::new(Horizontal, 8);
        if let Some(primary) = primary {
            buttons.add(&primary);
        }
        let path = tree.path().to_owned();
        let chat = styled(icon_action(Icon::Plus, "New chat"), "repo-primary");
        chat.connect_clicked(
            clone!(@weak app, @strong path => move |b| app.project_menu(b, &path)),
        );
        buttons.add(&chat);
        next.add(&buttons);
        page.panel.add(&next);
    }

    fn detail_pull(self: &Rc<Self>, page: &Rc<Page>, tree: &Tree, state: &Snapshot) {
        let Some(p) = state.pull(tree) else {
            // With none yet, the next step above says to create one.
            let text = match &state.pulls {
                None => "Asking GitHub…".to_owned(),
                Some(Err(e)) => e.clone(),
                Some(Ok(_)) => return,
            };
            let (part, _) = card(&page.panel, Icon::PullRequest, "Pull request", None);
            note(&part, &text);
            return;
        };
        let (part, heading) = card(&page.panel, Icon::PullRequest, "Pull request", None);
        let more_button = menu_button("Pull request options");
        let app = self;
        let weak = Rc::downgrade(page);
        let target = p.clone();
        more_button.connect_clicked(clone!(@weak app, @strong weak => move |b| {
            if let Some(page) = weak.upgrade() {
                app.pull_menu(b, &page, &target, false);
            }
        }));
        heading.pack_end(&more_button, false, false, 0);
        let line = Box::new(Horizontal, 10);
        let author = avatars::avatar(Person::login(&p.author.login), 26);
        author.describe(Some(&p.author.login));
        author.set_valign(gtk::Align::Start);
        line.add(&author);
        let words = Box::new(Vertical, 3);
        let title = label(&format!("{} #{}", p.title, p.number), "repo-tile-title");
        title.set_line_wrap(true);
        title.set_xalign(0.);
        words.add(&title);
        let updated = iso_time(&p.updated_at).map(super::ago).unwrap_or_default();
        let mut meta = format!(
            "{} → {} · {}",
            p.head_ref_name, p.base_ref_name, p.author.login
        );
        if !updated.is_empty() {
            meta.push_str(&format!(" · {updated}"));
        }
        let meta = label(&meta, "repo-meta");
        meta.set_line_wrap(true);
        meta.set_xalign(0.);
        words.add(&meta);
        line.pack_start(&words, true, true, 0);
        let link = row(&line);
        link.describe(Some("Open on GitHub"));
        let url = p.url.clone();
        link.connect_clicked(clone!(@weak app => move |_| open_uri(&app.ui.window, &url)));
        part.add(&link);
        if let Some(review) = p.review() {
            let tone = if review == "Approved" {
                "badge-passing"
            } else {
                "badge-muted"
            };
            let line = Box::new(Horizontal, 0);
            line.add(&badge(review, tone));
            part.add(&line);
        }
        let checks = p.status_check_rollup.as_deref().unwrap_or_default();
        if p.open() && !checks.is_empty() {
            let list = styled(Box::new(Vertical, 4), "repo-checks");
            for c in checks.iter().take(SHOWN) {
                let line = Box::new(Horizontal, 8);
                let (tone, word) = match c.result() {
                    Checks::Passing => ("check-passing", "passed"),
                    Checks::Failing => ("check-failing", "failed"),
                    _ => ("check-pending", "running"),
                };
                line.add(&dot(tone));
                let name = clipped(c.title(), "repo-meta");
                name.set_ellipsize(gtk::pango::EllipsizeMode::End);
                name.set_xalign(0.);
                line.pack_start(&name, true, true, 0);
                line.add(&label(word, "repo-meta"));
                list.add(&line);
            }
            part.add(&list);
            more(&part, checks.len());
        }
    }

    fn detail_commits(self: &Rc<Self>, page: &Rc<Page>, tree: &Tree, state: &Snapshot) {
        let on_main = tree.branch() == Some(state.default.as_str());
        if (on_main || state.stage(tree) == Stage::Merged) && tree.ahead.is_empty() {
            return;
        }
        let (part, _) = card(
            &page.panel,
            Icon::History,
            "Commits",
            Some(tree.ahead.len()),
        );
        if tree.ahead.is_empty() {
            note(&part, &format!("None beyond {} yet.", state.base));
            return;
        }
        let app = self;
        let url = state.github.as_ref().map(|g| g.url.clone());
        for commit in tree.ahead.iter().take(SHOWN) {
            let line = Box::new(Horizontal, 8);
            let subject = clipped(&commit.subject, "repo-commit");
            subject.set_ellipsize(gtk::pango::EllipsizeMode::End);
            subject.set_xalign(0.);
            line.pack_start(&subject, true, true, 0);
            line.add(&label(&ago(commit.time), "repo-meta"));
            line.add(&label(&commit.id[..commit.id.len().min(7)], "commit-id"));
            let open = row(&line);
            open.describe(Some("Show this commit’s changes"));
            let folder = tree.path().to_owned();
            let id = commit.id.clone();
            let authors = state.authors.clone();
            let url = url.clone();
            open.connect_clicked(clone!(@weak app => move |_| {
                app.show_commit(&folder, &id, authors.clone(), url.clone());
            }));
            part.add(&open);
        }
        more(&part, tree.ahead.len());
    }

    fn detail_chats(self: &Rc<Self>, page: &Rc<Page>, tree: &Tree) {
        let folder = tree.path();
        let sessions = Sessions::read(self);
        let text = folder.to_string_lossy();
        let mut items: Vec<(gtk::DrawingArea, String, String)> = Vec::new();
        let agents = self.agents.borrow();
        for s in sessions.saved.iter().filter(|s| s.folder == text) {
            let kind = agents
                .iter()
                .find(|a| a.id == s.agent_id)
                .map_or(Profile::Shell, |a| a.kind);
            let title = if s.title.is_empty() {
                s.profile.clone()
            } else {
                s.title.clone()
            };
            items.push((icons::agent(kind, 15), title, s.id.clone()));
        }
        drop(agents);
        for c in self.chats.borrow().values() {
            if c.folder.as_deref() == Some(folder) && !sessions.saved.iter().any(|s| s.id == c.id) {
                items.push((
                    icons::agent(c.selected_agent().kind, 15),
                    c.shown_title(),
                    c.id.clone(),
                ));
            }
        }
        for s in self.sessions.borrow().iter() {
            if s.folder == folder && s.recorder.is_none() {
                items.push((
                    icon(Icon::Shell, 15),
                    s.title.clone(),
                    format!("terminal:{}", s.id),
                ));
            }
        }
        let (part, _) = card(&page.panel, Icon::Agents, "Chats", Some(items.len()));
        if items.is_empty() {
            note(
                &part,
                "No chats or terminals here yet. New chat starts one in this folder.",
            );
            return;
        }
        let app = self;
        for (glyph, title, id) in items {
            let line = Box::new(Horizontal, 8);
            line.add(&glyph);
            let name = clipped(&title, "repo-commit");
            name.set_ellipsize(gtk::pango::EllipsizeMode::End);
            name.set_xalign(0.);
            line.pack_start(&name, true, true, 0);
            let open = row(&line);
            open.describe(Some("Open this chat"));
            open.connect_clicked(clone!(@weak app => move |_| app.open_listed(&id)));
            part.add(&open);
        }
    }

    /// Shows a chat or terminal from a worktree's list.
    fn open_listed(self: &Rc<Self>, id: &str) {
        if let Some(n) = id.strip_prefix("terminal:").and_then(|n| n.parse().ok()) {
            return self.show_session(n);
        }
        let chat = self.chats.borrow().get(id).cloned();
        if let Some(chat) = chat {
            return self.focus_chat(&chat);
        }
        let recorded = self
            .sessions
            .borrow()
            .iter()
            .find(|s| s.recorder.as_ref().is_some_and(|r| r.id == id))
            .map(|s| s.id);
        if let Some(n) = recorded {
            return self.show_session(n);
        }
        let open = self
            .saved_rows
            .borrow()
            .get(id)
            .and_then(|row| row.children().into_iter().next())
            .and_downcast::<Button>();
        if let Some(open) = open {
            open.emit_clicked();
        }
    }
}

/// Where the worktree stands: its base, commits, changes and upstream.
fn detail_facts(panel: &Box, tree: &Tree, state: &Snapshot) {
    let grid = styled(gtk::Grid::new(), "repo-facts");
    grid.set_column_spacing(14);
    grid.set_row_spacing(6);
    let mut row = 0;
    let mut fact = |name: &str, value: &str, tone: &str| {
        let key = label(name, "repo-fact-name");
        key.set_xalign(0.);
        let text = clipped(value, "repo-fact-value");
        text.set_xalign(0.);
        text.set_hexpand(true);
        if !tone.is_empty() {
            text.style_context().add_class(tone);
        }
        grid.attach(&key, 0, row, 1, 1);
        grid.attach(&text, 1, row, 1, 1);
        row += 1;
    };
    let folder = crate::display_path(tree.path());
    fact("Folder", &folder, "");
    fact("Based on", &state.base, "");
    let ahead = tree.ahead.len();
    let mut commits = if ahead == 0 {
        "None yet".to_owned()
    } else {
        format!(
            "{} ahead",
            if ahead >= 50 {
                "50+".into()
            } else {
                ahead.to_string()
            }
        )
    };
    let unpushed = tree.unpushed();
    if unpushed > 0 {
        commits.push_str(&format!(" · {unpushed} to push"));
    }
    fact(
        "Commits",
        &commits,
        if unpushed > 0 { "fact-warning" } else { "" },
    );
    match &tree.status {
        Ok(s) => {
            let n = (s.changed + s.untracked + s.conflicts) as usize;
            if s.conflicts > 0 {
                fact(
                    "Changes",
                    &format!("{} conflicted", s.conflicts),
                    "fact-danger",
                );
            } else if n > 0 {
                fact(
                    "Changes",
                    &format!("{} uncommitted", plural(n, "file")),
                    "fact-warning",
                );
            } else {
                fact("Changes", "Everything committed", "");
            }
            let upstream = match &s.upstream {
                Some(u) if s.behind > 0 => format!("{u} · {} behind", s.behind),
                Some(u) => u.clone(),
                None => "Not pushed yet".into(),
            };
            fact("Upstream", &upstream, "");
        }
        Err(e) => fact("Changes", e, "fact-danger"),
    }
    panel.add(&grid);
}

fn detail_changes(panel: &Box, tree: &Tree) {
    let Ok(status) = &tree.status else {
        return;
    };
    let total = (status.changed + status.untracked + status.conflicts) as usize;
    if total == 0 {
        return;
    }
    let (part, _) = card(panel, Icon::File, "Uncommitted changes", Some(total));
    for change in status.files.iter().take(SHOWN) {
        let line = Box::new(Horizontal, 8);
        let (tone, word) = match change.code {
            'A' | '?' => ("change-added", "Added"),
            'D' => ("change-deleted", "Deleted"),
            'U' => ("change-deleted", "Conflicted"),
            'R' | 'C' => ("change-moved", "Renamed"),
            _ => ("change-modified", "Changed"),
        };
        let code = styled(label(&change.code.to_string(), "change-code"), tone);
        code.describe(Some(word));
        line.add(&code);
        let path = clipped(&change.path, "repo-path");
        path.set_selectable(true);
        path.set_can_focus(false);
        path.set_xalign(0.);
        line.pack_start(&path, true, true, 0);
        part.add(&line);
    }
    more(&part, total);
}
