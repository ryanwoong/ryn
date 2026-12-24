//! The Worktrees tab: a column per stage with a card for each worktree. Picking a card opens its details beside the board.
use super::{Page, Snapshot, Stage, Tree, ago, clear, state_badge};
use crate::view::Describe;
use crate::{
    App,
    git::github::Checks,
    history::{History, Summary},
    icons::{Icon, icon},
    view::{button, clipped, label, styled},
};
use gtk::{
    Box,
    Orientation::{Horizontal, Vertical},
    glib::{self, clone},
    prelude::*,
};
use std::{path::Path, rc::Rc};

/// A worktree's sessions: saved chats, open chats not saved yet and terminals.
pub struct Sessions {
    pub saved: Vec<Summary>,
}

impl Sessions {
    pub fn read(app: &App) -> Self {
        Self {
            saved: History::open(&app.data)
                .and_then(|db| db.list())
                .unwrap_or_default()
                .into_iter()
                .filter(|s| !s.archived)
                .collect(),
        }
    }

    pub fn count(&self, app: &App, folder: &Path) -> usize {
        let text = folder.to_string_lossy();
        let saved = self.saved.iter().filter(|s| s.folder == text).count();
        let terminals = app
            .sessions
            .borrow()
            .iter()
            .filter(|s| s.folder == folder && s.recorder.is_none())
            .count();
        let unsaved = app
            .chats
            .borrow()
            .values()
            .filter(|c| c.folder.as_deref() == Some(folder))
            .filter(|c| !self.saved.iter().any(|s| s.id == c.id))
            .count();
        saved + terminals + unsaved
    }
}

/// A coloured dot for a stage or a check.
pub fn dot(tone: &str) -> gtk::Label {
    let dot = styled(label("●", "repo-dot"), tone);
    dot.set_valign(gtk::Align::Center);
    dot
}

/// Short facts about a worktree: changes, commits and chats.
pub fn facts(tree: &Tree, state: &Snapshot, chats: usize) -> Box {
    let line = Box::new(Horizontal, 10);
    let fact = |shape: Option<Icon>, text: &str, tone: &str, hint: &str| {
        let item = Box::new(Horizontal, 4);
        if let Some(shape) = shape {
            item.add(&icon(shape, 13));
        }
        item.add(&label(text, "repo-meta"));
        if !tone.is_empty() {
            item.style_context().add_class(tone);
        }
        item.describe(Some(hint));
        line.add(&item);
    };
    match &tree.status {
        Ok(s) if !s.clean() => {
            let n = s.changed + s.untracked + s.conflicts;
            let (text, tone) = if s.conflicts > 0 {
                (format!("{} conflicted", s.conflicts), "fact-danger")
            } else {
                (format!("{n} changed"), "fact-warning")
            };
            fact(
                Some(Icon::File),
                &text,
                tone,
                &format!("{n} files with uncommitted changes"),
            );
        }
        Ok(_) => {}
        Err(e) => fact(Some(Icon::Alert), "Unreadable", "fact-danger", e),
    }
    if tree.branch() != Some(state.default.as_str()) && !tree.ahead.is_empty() {
        let n = tree.ahead.len();
        let count = if n >= 50 { "50+".into() } else { n.to_string() };
        let text = format!("{count} commit{}", if n == 1 { "" } else { "s" });
        fact(
            Some(Icon::History),
            &text,
            "",
            &format!("{text} beyond {}", state.base),
        );
    }
    let unpushed = tree.unpushed();
    if unpushed > 0 {
        fact(
            Some(Icon::Up),
            &format!("{unpushed} to push"),
            "fact-warning",
            "Commits not pushed yet",
        );
    }
    if let Ok(s) = &tree.status
        && s.behind > 0
    {
        fact(
            Some(Icon::Down),
            &format!("{} behind", s.behind),
            "",
            "Commits on the upstream to pull",
        );
    }
    if chats > 0 {
        fact(
            Some(Icon::Agents),
            &format!("{chats} chat{}", if chats == 1 { "" } else { "s" }),
            "",
            &format!("{chats} chats and terminals"),
        );
    }
    line
}

impl App {
    pub(super) fn render_board(self: &Rc<Self>, page: &Rc<Page>) {
        clear(&page.strip);
        clear(&page.board);
        let state = page.state.borrow();
        if let Some(e) = &state.error {
            super::notice(&page.strip, &format!("Could not read worktrees ({e})"));
            return;
        }
        let sessions = Sessions::read(self);
        let selected = page.selected.borrow().clone();
        for stage in Stage::ALL {
            let column = styled(Box::new(Vertical, 8), "repo-column");
            let trees: Vec<&Tree> = state
                .trees
                .iter()
                .filter(|t| !t.main && state.stage(t) == stage)
                .collect();
            let header = Box::new(Horizontal, 8);
            header.set_size_request(-1, 36);
            header.add(&dot(stage.tone()));
            let title = label(stage.title(), "repo-column-title");
            let count = label(&trees.len().to_string(), "repo-count");
            for l in [&title, &count] {
                l.set_valign(gtk::Align::Center);
                header.add(l);
            }
            if stage == Stage::Progress {
                let create = styled(button("repo-add", &icon(Icon::Plus, 14)), "tool");
                create.set_valign(gtk::Align::Center);
                crate::view::name(&create, "New worktree");
                let app = self;
                let project = page.project.clone();
                create.connect_clicked(clone!(@weak app => move |_| {
                    app.new_worktree(&project, None);
                }));
                header.pack_end(&create, false, false, 0);
            }
            column.add(&header);
            let about = label(stage.about(), "repo-column-about");
            about.set_xalign(0.);
            about.set_line_wrap(true);
            column.add(&about);
            header.describe(Some(stage.hint()));
            about.describe(Some(stage.hint()));
            if trees.is_empty() {
                let empty = label(stage.empty(), "repo-empty");
                empty.set_line_wrap(true);
                empty.set_max_width_chars(24);
                column.add(&empty);
            }
            for tree in trees {
                let chats = sessions.count(self, tree.path());
                let picked = selected.as_deref() == Some(tree.path());
                column.add(&self.tile(page, tree, &state, chats, picked));
            }
            page.board.add(&column);
        }
        page.strip.show_all();
        page.board.show_all();
    }

    fn pick(self: &Rc<Self>, page: &Rc<Page>, open: &gtk::Button, path: &Path, picked: bool) {
        let app = self;
        let weak = Rc::downgrade(page);
        let path = path.to_owned();
        open.connect_clicked(clone!(@weak app => move |_| {
            if let Some(page) = weak.upgrade() {
                app.select(&page, if picked { None } else { Some(&path) });
            }
        }));
    }

    /// A worktree's card: its branch, latest commit, state and pull request.
    fn tile(
        self: &Rc<Self>,
        page: &Rc<Page>,
        tree: &Tree,
        state: &Snapshot,
        chats: usize,
        picked: bool,
    ) -> gtk::Button {
        let card = Box::new(Vertical, 7);
        let title = Box::new(Horizontal, 6);
        let name = clipped(&tree.worktree.name(), "repo-tile-title");
        name.set_ellipsize(gtk::pango::EllipsizeMode::End);
        title.pack_start(&name, true, true, 0);
        if let Some(p) = state.pull(tree) {
            if p.open() && p.checks() != Checks::None {
                let tone = match p.checks() {
                    Checks::Passing => "check-passing",
                    Checks::Failing => "check-failing",
                    _ => "check-pending",
                };
                let mark = dot(tone);
                mark.describe(Some(match p.checks() {
                    Checks::Passing => "Checks passed",
                    Checks::Failing => "Checks failed",
                    _ => "Checks running",
                }));
                title.add(&mark);
            }
            title.add(&state_badge(p, true));
        }
        if tree.worktree.locked {
            title.add(&icon(Icon::Lock, 13));
        }
        card.add(&title);
        let folder = clipped(&crate::folder_name(tree.path()), "repo-meta");
        folder.describe(Some(&crate::display_path(tree.path())));
        card.add(&folder);
        let merged = state
            .pull(tree)
            .filter(|p| p.state() == crate::git::github::State::Merged);
        if let Some(p) = merged {
            let text = format!("Merged into {} · ready to clean up", p.base_ref_name);
            let line = clipped(&text, "repo-commit");
            line.set_ellipsize(gtk::pango::EllipsizeMode::End);
            card.add(&line);
        } else if let Some(last) = tree.ahead.first() {
            let commit = clipped(&last.subject, "repo-commit");
            commit.set_ellipsize(gtk::pango::EllipsizeMode::End);
            card.add(&commit);
            let when = label(&ago(last.time), "repo-meta");
            card.add(&when);
        } else {
            card.add(&label(
                &format!("Nothing beyond {} yet", state.base),
                "repo-meta",
            ));
        }
        card.add(&facts(tree, state, chats));
        let open = button("repo-tile", &card);
        if picked {
            open.style_context().add_class("selected");
        }
        open.describe(Some(&format!(
            "{} · Show details",
            crate::display_path(tree.path())
        )));
        self.pick(page, &open, tree.path(), picked);
        open
    }
}
