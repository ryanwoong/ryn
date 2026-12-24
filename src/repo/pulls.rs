//! The Pull requests tab, the menu each pull request offers, and the
//! dialogs that change a pull request, a branch's name or a worktree's folder.
use super::{
    Page, State, Tree,
    avatars::{self, Person},
    background, badge, checks_badge, clear,
    forms::{done, error_label, heading, note, show_error, working},
    icon_action, iso_time, notice, open_uri,
    picker::BranchPicker,
    state_badge,
};
use crate::view::Describe;
use crate::{
    App,
    dialogs::{Choices, Panel},
    display_path,
    git::{
        self,
        github::{self, Pull},
    },
    history::History,
    icons::Icon,
    view::{button, clipped, label, styled},
};
use gtk::{
    Box, Button,
    Orientation::{Horizontal, Vertical},
    glib::{self, clone},
    prelude::*,
};
use std::{path::PathBuf, rc::Rc};

fn text_of(view: &gtk::TextView) -> String {
    let buffer = view.buffer().unwrap();
    buffer
        .text(&buffer.start_iter(), &buffer.end_iter(), false)
        .map(|t| t.to_string())
        .unwrap_or_default()
}

fn text_area(text: &str) -> (gtk::TextView, gtk::ScrolledWindow) {
    let view = gtk::TextView::new();
    view.set_wrap_mode(gtk::WrapMode::WordChar);
    view.set_left_margin(10);
    view.set_right_margin(10);
    view.set_top_margin(8);
    view.set_bottom_margin(8);
    view.buffer().unwrap().set_text(text);
    let frame = styled(
        gtk::ScrolledWindow::new(gtk::Adjustment::NONE, gtk::Adjustment::NONE),
        "editor-frame",
    );
    frame.set_min_content_height(170);
    frame.add(&view);
    (view, frame)
}

/// GitHub logins from "alice, @bob carol".
fn logins(text: &str) -> Vec<String> {
    text.split([',', ' '])
        .map(|l| l.trim().trim_start_matches('@'))
        .filter(|l| !l.is_empty())
        .map(Into::into)
        .collect()
}

impl App {
    pub(super) fn render_pulls(self: &Rc<Self>, page: &Rc<Page>) {
        let list = &page.pulls;
        clear(list);
        let state = page.state.borrow();
        if !state.hosted {
            return notice(
                list,
                "This project isn’t on GitHub, so it has no pull requests to show.",
            );
        }
        let pulls = match &state.pulls {
            None => return notice(list, "Asking GitHub…"),
            Some(Err(e)) => return notice(list, e),
            Some(Ok(pulls)) => pulls,
        };
        if pulls.is_empty() {
            return notice(list, "No pull requests yet.");
        }
        let (open, finished): (Vec<&Pull>, Vec<&Pull>) = pulls.iter().partition(|p| p.open());
        // Open ones first, unless there are none.
        let showing_finished = page.finished.get().unwrap_or(open.is_empty());
        let filter = styled(Box::new(Horizontal, 4), "repo-tabs");
        filter.set_halign(gtk::Align::Start);
        let app = self;
        let weak = Rc::downgrade(page);
        let mut first: Option<gtk::RadioButton> = None;
        for (done, title, count) in [
            (false, "Open", open.len()),
            (true, "Merged and closed", finished.len()),
        ] {
            let tab = gtk::RadioButton::with_label(&format!("{title}  {count}"));
            tab.set_mode(false);
            if let Some(first) = &first {
                tab.join_group(Some(first));
            } else {
                first = Some(tab.clone());
            }
            tab.set_active(done == showing_finished);
            tab.connect_toggled(clone!(@weak app, @strong weak => move |tab| {
                if tab.is_active()
                    && let Some(page) = weak.upgrade()
                    && page.finished.get() != Some(done)
                {
                    page.finished.set(Some(done));
                    glib::idle_add_local_once(clone!(@weak app => move || app.render_pulls(&page)));
                }
            }));
            filter.add(&tab);
        }
        list.add(&filter);
        let shown = if showing_finished { &finished } else { &open };
        let rows = styled(Box::new(Vertical, 0), "repo-pull-list");
        if shown.is_empty() {
            let empty = label(
                if showing_finished {
                    "No merged or closed pull requests yet."
                } else {
                    "No open pull requests."
                },
                "repo-empty",
            );
            rows.add(&empty);
        }
        for p in shown {
            rows.add(&self.pull_row(page, p));
        }
        list.add(&rows);
        list.show_all();
    }

    /// One pull request: who opened it, its title and branches, its state,
    /// one button for the next step and a ⋯ menu for the rest.
    fn pull_row(self: &Rc<Self>, page: &Rc<Page>, p: &Pull) -> Box {
        let row = styled(Box::new(Horizontal, 12), "repo-pull");
        let author = avatars::avatar(Person::login(&p.author.login), 32);
        author.describe(Some(&p.author.login));
        row.add(&author);
        let words = Box::new(Vertical, 4);
        words.set_valign(gtk::Align::Center);
        let title = clipped(&p.title, "repo-pull-title");
        title.set_ellipsize(gtk::pango::EllipsizeMode::End);
        title.set_xalign(0.);
        title.describe(Some(&p.title));
        words.add(&title);
        let mut meta = format!(
            "#{} · {} → {} · {}",
            p.number, p.head_ref_name, p.base_ref_name, p.author.login
        );
        if let Some(time) = iso_time(&p.updated_at) {
            meta.push_str(&format!(" · {}", super::ago(time)));
        }
        let meta = clipped(&meta, "repo-meta");
        meta.set_ellipsize(gtk::pango::EllipsizeMode::End);
        meta.set_xalign(0.);
        words.add(&meta);
        row.pack_start(&words, true, true, 0);
        let state = page.state.borrow();
        let tree = state
            .trees
            .iter()
            .find(|t| t.branch() == Some(p.head_ref_name.as_str()) && !p.is_cross_repository);
        let chips = Box::new(Horizontal, 6);
        chips.set_valign(gtk::Align::Center);
        if let Some(tree) = tree {
            let chip = badge("Worktree", "badge-muted");
            chip.describe(Some(&format!(
                "Checked out in {}",
                display_path(tree.path())
            )));
            chips.add(&chip);
        }
        if let Some(checks) = checks_badge(p) {
            chips.add(&checks);
        }
        if let Some(review) = p.review().filter(|_| p.open()) {
            let tone = if review == "Approved" {
                "badge-passing"
            } else {
                "badge-muted"
            };
            chips.add(&badge(review, tone));
        }
        chips.add(&state_badge(p, false));
        row.add(&chips);
        let app = self;
        let weak = Rc::downgrade(page);
        if p.state() == State::Open {
            let merge = icon_action(Icon::Check, "Merge…");
            merge.set_valign(gtk::Align::Center);
            let pull = p.clone();
            merge.connect_clicked(clone!(@weak app, @strong weak => move |b| {
                if let Some(page) = weak.upgrade() {
                    app.merge_menu(b, &page, &pull);
                }
            }));
            row.add(&merge);
        }
        let more = styled(button("repo-more", &label("⋯", "repo-more-glyph")), "flat");
        more.set_valign(gtk::Align::Center);
        crate::view::name(&more, "Pull request options");
        let pull = p.clone();
        more.connect_clicked(clone!(@weak app, @strong weak => move |b| {
            if let Some(page) = weak.upgrade() {
                app.pull_menu(b, &page, &pull, true);
            }
        }));
        row.add(&more);
        row
    }

    /// Everything that can be done with `p`, in a menu under `anchor`. On the
    /// Pull requests tab (`listed`) it also offers its worktree or a checkout.
    pub(super) fn pull_menu(
        self: &Rc<Self>,
        anchor: &Button,
        page: &Rc<Page>,
        p: &Pull,
        listed: bool,
    ) {
        let menu = Choices::new(anchor);
        let app = self;
        let weak = Rc::downgrade(page);
        let url = p.url.clone();
        menu.add(Icon::Arrow, "Open on GitHub")
            .connect_clicked(clone!(@weak app => move |_| open_uri(&app.ui.window, &url)));
        if listed {
            let state = page.state.borrow();
            let tree = state
                .trees
                .iter()
                .find(|t| t.branch() == Some(p.head_ref_name.as_str()) && !p.is_cross_repository);
            if let Some(tree) = tree {
                let path = tree.path().to_owned();
                menu.add(Icon::Branch, "Show its worktree").connect_clicked(
                    clone!(@weak app, @strong weak, @strong path => move |_| {
                        if let Some(page) = weak.upgrade() {
                            page.board_tab.set_active(true);
                            app.select(&page, Some(&path));
                        }
                    }),
                );
                let anchor = anchor.clone();
                menu.add(Icon::Plus, "New chat in its worktree…")
                    .connect_clicked(clone!(@weak app, @weak anchor, @strong path => move |_| {
                        app.project_menu(&anchor, &path);
                    }));
            } else if p.open() && !p.is_cross_repository {
                let branch = p.head_ref_name.clone();
                let project = page.project.clone();
                menu.add(Icon::Branch, "Check out in a worktree…")
                    .connect_clicked(
                        clone!(@weak app => move |_| app.new_worktree(&project, Some(&branch))),
                    );
            }
        }
        let anchor = anchor.clone();
        match p.state() {
            State::Open | State::Draft => {
                let pull = p.clone();
                menu.add(Icon::Edit, "Edit…").connect_clicked(
                    clone!(@weak app, @strong weak => move |_| {
                        if let Some(page) = weak.upgrade() {
                            app.edit_pull(&page, &pull);
                        }
                    }),
                );
                let draft = p.state() == State::Draft;
                let (shape, text) = if draft {
                    (Icon::Eye, "Ready for review")
                } else {
                    (Icon::Plan, "Convert to draft")
                };
                let number = p.number;
                menu.add(shape, text).connect_clicked(
                    clone!(@weak app, @strong weak, @weak anchor => move |_| {
                        if let Some(page) = weak.upgrade() {
                            let project = page.project.clone();
                            app.pull_step(&anchor, &page, "Saving…", move || {
                                github::set_draft(&project, number, !draft)
                            });
                        }
                    }),
                );
                let pull = p.clone();
                let close = menu.add(Icon::Close, "Close…");
                close.style_context().add_class("repo-danger");
                close.connect_clicked(clone!(@weak app, @strong weak, @weak anchor => move |_| {
                    let message = format!(
                        "Close #{} “{}” without merging? You can reopen it later.",
                        pull.number,
                        crate::memory::clip(&pull.title, 80)
                    );
                    if !app.confirm(&message, "Close pull request") {
                        return;
                    }
                    if let Some(page) = weak.upgrade() {
                        let project = page.project.clone();
                        let number = pull.number;
                        app.pull_step(&anchor, &page, "Closing…", move || {
                            github::set_closed(&project, number, true)
                        });
                    }
                }));
            }
            State::Closed => {
                let number = p.number;
                menu.add(Icon::Refresh, "Reopen").connect_clicked(
                    clone!(@weak app, @strong weak, @weak anchor => move |_| {
                        if let Some(page) = weak.upgrade() {
                            let project = page.project.clone();
                            app.pull_step(&anchor, &page, "Reopening…", move || {
                                github::set_closed(&project, number, false)
                            });
                        }
                    }),
                );
            }
            State::Merged => {}
        }
        menu.open();
    }

    /// Runs one change to a pull request on GitHub, then refreshes the page.
    pub(super) fn pull_step(
        self: &Rc<Self>,
        button: &Button,
        page: &Rc<Page>,
        text: &str,
        work: impl FnOnce() -> git::Result<()> + Send + 'static,
    ) {
        let before = working(&[button], text);
        let weak = button.downgrade();
        let project = page.project.clone();
        background(self, work, move |app, result| {
            if let Some(button) = weak.upgrade() {
                done(&[&button], &before);
            }
            if let Err(e) = result {
                app.error(&e);
            }
            app.reload(&project, true);
        });
    }

    /// Changes a pull request's title, description and base, and asks for reviews.
    pub fn edit_pull(self: &Rc<Self>, page: &Rc<Page>, pull: &Pull) {
        let panel = Panel::new(
            &self.ui.window,
            Icon::PullRequest,
            &format!("Edit #{}", pull.number),
            560,
        );
        let form = styled(Box::new(Vertical, 8), "workspace-form");
        let title = styled(gtk::Entry::new(), "agent-entry");
        title.set_text(&pull.title);
        heading(&form, "Title", &title);
        let mut bases = page.state.borrow().bases(&page.project);
        bases.retain(|b| *b != pull.head_ref_name && *b != pull.base_ref_name);
        let current = &pull.base_ref_name;
        let base = Rc::new(BranchPicker::new(current, &bases, &[], current));
        heading(&form, "Merge into", &base.widget);
        let (body, frame) = text_area("");
        body.set_sensitive(false);
        heading(&form, "Description", &frame);
        let reviewers = styled(gtk::Entry::new(), "agent-entry");
        reviewers.set_placeholder_text(Some("GitHub usernames, such as octocat, hubot"));
        heading(&form, "Ask for reviews from", &reviewers);
        let error = error_label(&form);
        panel.body.add(&form);
        let save = panel.action("start", "Save");
        let cancel = panel.dismiss("Cancel");
        save.set_sensitive(false);
        // The list leaves descriptions out, so this asks for it first.
        let project = page.project.clone();
        let number = pull.number;
        let loaded = Rc::new(std::cell::Cell::new(false));
        background(
            self,
            clone!(@strong project => move || github::body(&project, number)),
            clone!(@weak body, @weak save, @weak error, @strong loaded => move |_, result| {
                match result {
                    Ok(text) => {
                        body.buffer().unwrap().set_text(&text);
                        body.set_sensitive(true);
                        save.set_sensitive(true);
                        loaded.set(true);
                    }
                    Err(e) => show_error(&error, &format!("Could not read the description ({e})")),
                }
            }),
        );
        title.connect_changed(clone!(@weak save, @strong loaded => move |t| {
            save.set_sensitive(loaded.get() && !t.text().trim().is_empty());
        }));
        let dialog = &panel.dialog;
        panel.draft.track(&form);
        crate::modal::guard_dismissal(dialog, &panel.draft);
        let app = self;
        save.connect_clicked(clone!(@weak app, @weak dialog, @weak title, @strong base, @weak body, @weak reviewers, @weak error, @weak cancel => move |save| {
            let heading = title.text().trim().to_owned();
            let into = base.value();
            let text = text_of(&body);
            let asked = logins(&reviewers.text());
            error.hide();
            let before = working(&[save, &cancel], "Saving…");
            let weak = save.downgrade();
            background(&app, clone!(@strong project => move || {
                github::edit(&project, number, &heading, &text, &into, &asked)
            }), clone!(@weak dialog, @weak error, @weak cancel, @strong project => move |app, result| {
                if let Some(save) = weak.upgrade() {
                    done(&[&save, &cancel], &before);
                }
                match result {
                    Ok(()) => {
                        dialog.hide();
                        app.reload(&project, true);
                    }
                    Err(e) => show_error(&error, &e),
                }
            }));
        }));
        dialog.show_all();
        title.grab_focus();
    }

    /// Renames a worktree's branch, and the copy on GitHub with its pull requests.
    pub fn rename_tree(self: &Rc<Self>, page: &Rc<Page>, tree: &Tree) {
        let Some(old) = tree.branch().map(str::to_owned) else {
            return;
        };
        let (hosted, pull) = {
            let state = page.state.borrow();
            (
                state.hosted,
                state.pull(tree).filter(|p| p.open()).map(|p| p.number),
            )
        };
        let pushed = git::on_origin(tree.path(), &old);
        let panel = Panel::new(&self.ui.window, Icon::Branch, "Rename branch", 480);
        let form = styled(Box::new(Vertical, 8), "workspace-form");
        let name = styled(gtk::Entry::new(), "agent-entry");
        name.set_text(&old);
        heading(&form, "New name", &name);
        let remote = gtk::CheckButton::with_label("Rename it on GitHub too");
        remote.set_active(true);
        let note_text = match pull {
            Some(n) => format!("#{n} follows the new name on GitHub."),
            None => "Its pull requests on GitHub follow the new name.".into(),
        };
        let remote_note = label(&note_text, "muted");
        remote_note.set_line_wrap(true);
        if hosted && pushed {
            form.add(&remote);
            form.add(&remote_note);
            remote.connect_toggled(clone!(@weak remote_note => move |r| {
                remote_note.set_visible(r.is_active());
            }));
        }
        let error = error_label(&form);
        note(&form, "The worktree keeps its folder and chats.");
        panel.body.add(&form);
        let rename = panel.action("start", "Rename");
        // Nothing to do until the name changes.
        rename.set_sensitive(false);
        let cancel = panel.dismiss("Cancel");
        let project = page.project.clone();
        name.connect_changed(clone!(@weak rename, @strong old => move |n| {
            let text = n.text();
            rename.set_sensitive(!text.trim().is_empty() && text.trim() != old);
        }));
        let dialog = &panel.dialog;
        name.connect_activate(clone!(@weak rename => move |_| {
            if rename.is_sensitive() {
                rename.emit_clicked();
            }
        }));
        let app = self;
        let folder = tree.path().to_owned();
        let on_github = hosted && pushed;
        rename.connect_clicked(clone!(@weak app, @weak dialog, @weak name, @weak error, @weak cancel, @strong remote => move |rename| {
            error.hide();
            let new = match git::check_branch(&project, &name.text()) {
                Ok(n) => n,
                Err(e) => return show_error(&error, &e),
            };
            if new == old {
                return;
            }
            if git::has_branch(&project, &new) {
                return show_error(&error, &format!("A branch called {new} already exists."));
            }
            let upstream = on_github && remote.is_active();
            let before = working(&[rename, &cancel], "Renaming…");
            let weak = rename.downgrade();
            background(&app, clone!(@strong project, @strong folder, @strong old => move || {
                if upstream {
                    github::rename_branch(&folder, &old, &new)?;
                }
                git::rename_branch(&project, &old, &new)?;
                if upstream {
                    git::fetch(&project)?;
                    if git::on_origin(&project, &new) {
                        git::track(&project, &new)?;
                    }
                }
                Ok::<_, String>(())
            }), clone!(@weak dialog, @weak error, @weak cancel, @strong project => move |app, result| {
                if let Some(rename) = weak.upgrade() {
                    done(&[&rename, &cancel], &before);
                }
                match result {
                    Ok(()) => {
                        dialog.hide();
                        app.reload(&project, upstream);
                    }
                    Err(e) => {
                        show_error(&error, &e);
                        app.reload(&project, false);
                    }
                }
            }));
        }));
        dialog.show_all();
        name.grab_focus();
    }

    /// Moves a worktree to another folder, and its saved chats with it.
    pub fn move_tree(self: &Rc<Self>, page: &Rc<Page>, tree: &Tree) {
        let from = tree.path().to_owned();
        let name = tree.worktree.name();
        let busy = self
            .chats
            .borrow()
            .values()
            .any(|c| c.folder.as_deref() == Some(from.as_path()) && c.busy());
        if busy {
            return self.error(&format!("Stop the running turn in {name} first."));
        }
        if self.sessions.borrow().iter().any(|s| s.folder == from) {
            return self.error(&format!(
                "Close the terminals and terminal chats in {name} first. They run in its folder."
            ));
        }
        let panel = Panel::new(&self.ui.window, Icon::Folder, "Move worktree", 520);
        let form = styled(Box::new(Vertical, 8), "workspace-form");
        let target = styled(gtk::Entry::new(), "agent-entry");
        target.set_text(&display_path(&from));
        heading(&form, "New folder", &target);
        let error = error_label(&form);
        note(
            &form,
            "Its chats move with it. Their agents start a new session in the new folder and keep the conversation.",
        );
        panel.body.add(&form);
        let apply = panel.action("start", "Move");
        let cancel = panel.dismiss("Cancel");
        let dialog = &panel.dialog;
        target.connect_activate(clone!(@weak apply => move |_| apply.emit_clicked()));
        let app = self;
        let project = page.project.clone();
        apply.connect_clicked(clone!(@weak app, @weak dialog, @weak target, @weak error, @weak cancel => move |apply| {
            error.hide();
            let text = target.text().trim().to_owned();
            let to = match text.strip_prefix("~/") {
                Some(rest) => glib::home_dir().join(rest),
                None if text == "~" => glib::home_dir(),
                None => PathBuf::from(&text),
            };
            if !to.is_absolute() {
                return show_error(&error, "Enter a full path, such as ~/worktrees/feature.");
            }
            if to == from {
                return dialog.hide();
            }
            if to.starts_with(&from) {
                return show_error(&error, "Choose a folder outside the worktree.");
            }
            // Open chats in the folder close, and come back from the saved list.
            let open: Vec<_> = app
                .chats
                .borrow()
                .values()
                .filter(|c| c.folder.as_deref() == Some(from.as_path()))
                .cloned()
                .collect();
            let before = working(&[apply, &cancel], "Moving…");
            let weak = apply.downgrade();
            background(&app, clone!(@strong project, @strong from, @strong to => move || {
                git::move_worktree(&project, &from, &to)
            }), clone!(@weak dialog, @weak error, @weak cancel, @strong project, @strong from => move |app, result| {
                if let Some(apply) = weak.upgrade() {
                    done(&[&apply, &cancel], &before);
                }
                if let Err(e) = result {
                    return show_error(&error, &e);
                }
                for chat in &open {
                    app.dismiss_chat(chat);
                }
                let moved = History::open(&app.data).and_then(|db| {
                    db.move_folder(&from.to_string_lossy(), &to.to_string_lossy())
                });
                if let Err(e) = moved {
                    app.error(&format!("The worktree moved, but its chats didn’t ({e})"));
                }
                dialog.hide();
                if let Some(page) = app.repo.borrow().clone() {
                    page.selected.replace(Some(to.clone()));
                }
                app.reload(&project, false);
                app.load_saved_chats();
            }));
        }));
        dialog.show_all();
        target.grab_focus();
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn reads_reviewer_logins() {
        assert_eq!(
            super::logins(" alice, @bob  carol,"),
            ["alice", "bob", "carol"]
        );
        assert!(super::logins("  ").is_empty());
    }
}
