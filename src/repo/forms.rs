//! The Git page's dialogs and actions: new worktrees, pull requests, merging,
//! pushing and cleaning up.
use super::{Page, Tree, background, picker::BranchPicker};
use crate::{
    App,
    dialogs::{Choices, Panel},
    display_path,
    git::{
        self, Start,
        github::{self, Pull},
    },
    history::History,
    icons::Icon,
    profile::Profile,
    view::{label, styled},
    workspace::Workspace,
};
use gtk::{
    Box, Button,
    Orientation::Vertical,
    glib::{self, clone},
    prelude::*,
};
use std::{path::Path, rc::Rc};

pub(super) fn heading(form: &Box, title: &str, field: &impl IsA<gtk::Widget>) {
    let heading = label(title, "section");
    heading.set_mnemonic_widget(Some(field));
    form.add(&heading);
    form.add(field);
}

pub(super) fn error_label(form: &Box) -> gtk::Label {
    let error = label("", "error");
    error.set_no_show_all(true);
    error.set_line_wrap(true);
    error.set_line_wrap_mode(gtk::pango::WrapMode::WordChar);
    error.set_max_width_chars(52);
    error.set_selectable(true);
    form.add(&error);
    error
}

pub(super) fn note(form: &Box, text: &str) -> gtk::Label {
    let note = label(text, "muted");
    note.set_line_wrap(true);
    note.set_max_width_chars(56);
    form.add(&note);
    note
}

/// Disables `buttons` and shows `text` on the first while work runs.
pub(super) fn working(buttons: &[&Button], text: &str) -> String {
    let before = buttons[0]
        .label()
        .map(|l| l.to_string())
        .unwrap_or_default();
    if let Some(caption) = buttons[0].child().and_downcast::<gtk::Label>() {
        caption.set_text(text);
    }
    for b in buttons {
        b.set_sensitive(false);
    }
    before
}

pub(super) fn done(buttons: &[&Button], text: &str) {
    if let Some(caption) = buttons[0].child().and_downcast::<gtk::Label>() {
        caption.set_text(text);
    }
    for b in buttons {
        b.set_sensitive(true);
    }
}

pub(super) fn show_error(error: &gtk::Label, text: &str) {
    error.set_text(text);
    error.show();
}

/// "Fix the login form" for `fix/login-form`.
fn title_from_branch(branch: &str) -> String {
    let words = branch
        .rsplit('/')
        .next()
        .unwrap_or(branch)
        .replace(['-', '_'], " ");
    let mut chars = words.trim().chars();
    match chars.next() {
        Some(first) => first.to_uppercase().chain(chars).collect(),
        None => branch.into(),
    }
}

impl App {
    /// The Git page of `project`, when it's open, to refresh after a change.
    pub(super) fn reload(self: &Rc<Self>, project: &Path, network: bool) {
        self.rescan_project(project);
        let page = self.repo.borrow().clone();
        if let Some(page) = page.filter(|p| p.project == project) {
            self.load_repo(&page, network);
        }
    }

    /// Asks for a branch and creates a worktree for it in the project's
    /// worktree folder. With `checkout`, checks out that branch from `origin`,
    /// such as a pull request's.
    pub fn new_worktree(self: &Rc<Self>, project: &Path, checkout: Option<&str>) {
        let project = project.to_path_buf();
        let tracking = checkout.is_some();
        let w = match Workspace::load(&self.config) {
            Ok(w) => w,
            Err(e) => return self.error(&e),
        };
        let root = w.worktree_folder(&project, &self.data);
        let known = self
            .repo
            .borrow()
            .as_ref()
            .filter(|p| p.project == project)
            .map(|p| p.base());
        let base = match known {
            Some((_, base)) if !base.is_empty() => base,
            _ => git::base_ref(&project, &git::default_branch(&project)),
        };
        let title = if checkout.is_some() {
            "Check out in a worktree"
        } else {
            "New worktree"
        };
        let panel = Panel::new(&self.ui.window, Icon::Branch, title, 480);
        let form = styled(Box::new(Vertical, 8), "workspace-form");
        let branch = styled(gtk::Entry::new(), "agent-entry");
        branch.set_placeholder_text(Some("feat/my-change"));
        heading(&form, "Branch", &branch);
        let (local, remote) = if checkout.is_some() {
            Default::default()
        } else {
            git::branch_lists(&project).unwrap_or_default()
        };
        let start = Rc::new(BranchPicker::new(&base, &local, &remote, &base));
        if let Some(name) = checkout {
            branch.set_text(name);
            branch.set_sensitive(false);
        } else {
            heading(&form, "Start from", &start.widget);
        }
        let place = label("", "detail");
        place.set_line_wrap(true);
        place.set_line_wrap_mode(gtk::pango::WrapMode::Char);
        place.set_selectable(true);
        place.set_can_focus(false);
        let folder = label("Folder", "section");
        form.add(&folder);
        form.add(&place);
        let reuse = note(&form, "");
        reuse.set_no_show_all(true);

        let then = gtk::ComboBoxText::new();
        then.append(Some(""), "Nothing");
        then.append(Some("shell"), "Terminal");
        let agents = self.agents.borrow().clone();
        let default_agent = w.resolve(&agents, Some(&project), "", "").ok();
        for agent in &agents {
            if w.resolve(&agents, Some(&project), &agent.id, "").is_ok() {
                then.append(Some(&agent.id), &format!("Chat with {}", agent.name));
            }
        }
        let preferred = default_agent.map(|a| a.id).unwrap_or_default();
        if !then.set_active_id(Some(&preferred)) {
            then.set_active_id(Some(""));
        }
        heading(&form, "Then open", &then);
        let error = error_label(&form);
        note(
            &form,
            "ryn fetches from origin first. Change where worktrees go in Settings › Projects.",
        );
        panel.body.add(&form);
        let create = panel.action("start", "Create worktree");
        let cancel = panel.dismiss("Cancel");

        // The folder and branch the dialog would create, or why it can't.
        let plan = Rc::new(clone!(@strong root, @strong project => move |name: &str| {
            let name = git::check_branch(&project, name)?;
            Ok::<_, String>((git::free_folder(&root, &name), name))
        }));
        let update = clone!(@weak place, @weak reuse, @weak create, @weak error, @strong plan, @strong project => move |text: &str| {
            error.hide();
            match plan(text) {
                Ok((path, name)) => {
                    place.set_text(&display_path(&path));
                    let existing = !tracking && git::has_branch(&project, &name);
                    reuse.set_text(&format!("{name} already exists. The worktree uses it as it is."));
                    reuse.set_visible(existing);
                    create.set_sensitive(true);
                }
                Err(_) => {
                    place.set_text(&format!("{}/…", display_path(&root)));
                    reuse.hide();
                    create.set_sensitive(false);
                }
            }
        });
        update(&branch.text());
        let update = Rc::new(update);
        branch.connect_changed(clone!(@strong update => move |e| update(&e.text())));
        if let Some(name) = checkout
            && self.repo.borrow().as_ref().is_some_and(|p| {
                p.state
                    .borrow()
                    .trees
                    .iter()
                    .any(|t| t.worktree.branch.as_deref() == Some(name))
            })
        {
            show_error(
                &error,
                &format!("{name} is already checked out in a worktree."),
            );
            create.set_sensitive(false);
        }

        let dialog = &panel.dialog;
        panel.draft.track(&form);
        crate::modal::guard_dismissal(dialog, &panel.draft);
        let app = self;
        let checkout = checkout.map(str::to_owned);
        let target = checkout.clone();
        create.connect_clicked(clone!(@weak app, @weak dialog, @weak branch, @strong start, @weak then, @weak error, @weak cancel, @strong plan, @strong project => move |create| {
            let (path, name) = match plan(&branch.text()) {
                Ok(plan) => plan,
                Err(e) => return show_error(&error, &e),
            };
            error.hide();
            let how = match &target {
                Some(remote) => Start::Track(format!("origin/{remote}")),
                None if git::has_branch(&project, &name) => Start::Existing,
                None => Start::New(Some(start.value()).filter(|s| !s.is_empty()).unwrap_or_else(|| "HEAD".into())),
            };
            let open = then.active_id().map(|s| s.to_string()).unwrap_or_default();
            let label = working(&[create, &cancel], "Creating…");
            let weak_create = create.downgrade();
            background(&app, clone!(@strong project, @strong path, @strong name => move || {
                // Starting from origin needs the latest copy of it; a local
                // branch doesn't, so a failed fetch only stops remote starts.
                let fetched = git::fetch(&project);
                if let (Err(e), Start::Track(_)) = (&fetched, &how) {
                    return Err(e.clone());
                }
                if let (Err(e), Start::New(base)) = (&fetched, &how)
                    && base.starts_with("origin/")
                {
                    eprintln!("Could not fetch before creating {name} ({e})");
                }
                git::add_worktree(&project, &path, &name, &how)
            }), clone!(@weak dialog, @weak error, @weak cancel, @strong project, @strong path => move |app, result| {
                if let Some(create) = weak_create.upgrade() {
                    done(&[&create, &cancel], &label);
                }
                if let Err(e) = result {
                    return show_error(&error, &e);
                }
                dialog.hide();
                app.reload(&project, false);
                let Ok(path) = path.canonicalize() else { return };
                app.ui.landing.expand(&path);
                match open.as_str() {
                    "" => {}
                    "shell" => app.launch(&path, Profile::Shell.into()),
                    id => {
                        let agent = Workspace::load(&app.config)
                            .and_then(|w| w.resolve(&app.agents.borrow(), Some(&path), id, ""));
                        match agent {
                            Ok(agent) => app.launch(&path, agent),
                            Err(e) => app.error(&e),
                        }
                    }
                }
            }));
        }));
        branch.connect_activate(clone!(@weak create => move |_| {
            if create.is_sensitive() {
                create.emit_clicked();
            }
        }));
        dialog.show_all();
        if checkout.is_some() {
            create.grab_focus();
        } else {
            branch.grab_focus();
        }
    }

    /// Pushes a worktree's branch and opens a pull request for it.
    pub fn create_pull(self: &Rc<Self>, page: &Rc<Page>, tree: &Tree) {
        let Some(branch) = tree.worktree.branch.clone() else {
            return;
        };
        let (default, _) = page.base();
        let panel = Panel::new(
            &self.ui.window,
            Icon::PullRequest,
            "Create pull request",
            560,
        );
        let form = styled(Box::new(Vertical, 8), "workspace-form");
        let title = styled(gtk::Entry::new(), "agent-entry");
        title.set_text(&match tree.ahead.as_slice() {
            [only] => only.subject.clone(),
            _ => title_from_branch(&branch),
        });
        heading(&form, "Title", &title);
        // A pull request merges into a branch on GitHub.
        let bases: Vec<String> = page
            .state
            .borrow()
            .bases(&page.project)
            .into_iter()
            .filter(|b| *b != branch)
            .collect();
        let base = Rc::new(BranchPicker::new(&default, &bases, &[], &default));
        heading(&form, "Merge into", &base.widget);
        let body = gtk::TextView::new();
        body.set_wrap_mode(gtk::WrapMode::WordChar);
        body.set_left_margin(10);
        body.set_right_margin(10);
        body.set_top_margin(8);
        body.set_bottom_margin(8);
        let summary: Vec<String> = tree
            .ahead
            .iter()
            .rev()
            .map(|s| format!("- {}", s.subject))
            .collect();
        if summary.len() > 1 {
            body.buffer().unwrap().set_text(&summary.join("\n"));
        }
        let frame = styled(
            gtk::ScrolledWindow::new(gtk::Adjustment::NONE, gtk::Adjustment::NONE),
            "editor-frame",
        );
        frame.set_min_content_height(150);
        frame.add(&body);
        heading(&form, "Description", &frame);
        let draft = gtk::CheckButton::with_label("Open as a draft");
        form.add(&draft);
        let error = error_label(&form);
        note(
            &form,
            &format!("ryn pushes {branch} to origin, then opens the pull request on GitHub."),
        );
        panel.body.add(&form);
        let create = panel.action("start", "Create pull request");
        let cancel = panel.dismiss("Cancel");
        title.connect_changed(clone!(@weak create => move |t| {
            create.set_sensitive(!t.text().trim().is_empty());
        }));
        let dialog = &panel.dialog;
        panel.draft.track(&form);
        crate::modal::guard_dismissal(dialog, &panel.draft);
        let app = self;
        let folder = tree.path().to_owned();
        let project = page.project.clone();
        create.connect_clicked(clone!(@weak app, @weak dialog, @weak title, @strong base, @weak body, @weak draft, @weak error, @weak cancel => move |create| {
            let heading = title.text().trim().to_owned();
            let into = Some(base.value()).filter(|b| !b.is_empty()).unwrap_or_else(|| "main".into());
            let buffer = body.buffer().unwrap();
            let text = buffer
                .text(&buffer.start_iter(), &buffer.end_iter(), false)
                .map(|t| t.to_string())
                .unwrap_or_default();
            let as_draft = draft.is_active();
            error.hide();
            let label = working(&[create, &cancel], "Creating…");
            let weak_create = create.downgrade();
            background(&app, clone!(@strong folder, @strong branch => move || {
                git::push(&folder, &branch)?;
                github::create(&folder, &into, &branch, &heading, &text, as_draft)
            }), clone!(@weak dialog, @weak error, @weak cancel, @strong project => move |app, result: git::Result<String>| {
                if let Some(create) = weak_create.upgrade() {
                    done(&[&create, &cancel], &label);
                }
                match result {
                    Ok(_) => {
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

    /// Pushes new commits on a worktree's branch to its pull request.
    pub fn push_tree(self: &Rc<Self>, button: &Button, page: &Rc<Page>, tree: &Tree) {
        let Some(branch) = tree.worktree.branch.clone() else {
            return;
        };
        let label = working(&[button], "Pushing…");
        let weak = button.downgrade();
        let folder = tree.path().to_owned();
        let project = page.project.clone();
        background(
            self,
            move || git::push(&folder, &branch),
            move |app, result| {
                if let Some(button) = weak.upgrade() {
                    done(&[&button], &label);
                }
                if let Err(e) = result {
                    app.error(&format!("Could not push ({e})"));
                }
                app.reload(&project, true);
            },
        );
    }

    /// Offers the ways the repository merges pull requests, then merges `pull`.
    pub fn merge_menu(self: &Rc<Self>, button: &Button, page: &Rc<Page>, pull: &Pull) {
        let menu = Choices::new(button);
        let app = self;
        for how in page.merges() {
            let item = menu.add(Icon::Check, how.name());
            let pull = pull.clone();
            let project = page.project.clone();
            let weak = button.downgrade();
            item.connect_clicked(clone!(@weak app => move |_| {
                let message = format!(
                    "Merge #{} “{}” into {}? ({})",
                    pull.number,
                    crate::memory::clip(&pull.title, 80),
                    pull.base_ref_name,
                    how.name().to_lowercase(),
                );
                if !app.confirm(&message, "Merge") {
                    return;
                }
                let restore = weak.upgrade().map(|b| (working(&[&b], "Merging…"), b.downgrade()));
                let number = pull.number;
                background(&app, clone!(@strong project => move || {
                    github::merge(&project, number, how)?;
                    git::fetch(&project)
                }), clone!(@strong project => move |app, result| {
                    if let Some((label, weak)) = restore
                        && let Some(button) = weak.upgrade()
                    {
                        done(&[&button], &label);
                    }
                    if let Err(e) = result {
                        app.error(&format!("Could not merge #{number} ({e})"));
                    }
                    app.reload(&project, true);
                }));
            }));
        }
        menu.open();
    }

    /// Removes a worktree and archives its chats. With a merged pull
    /// request it also deletes the local branch, which GitHub already has.
    pub fn remove_tree(self: &Rc<Self>, page: &Rc<Page>, tree: &Tree, merged: Option<&Pull>) {
        if tree.main {
            return;
        }
        let path = tree.path().to_owned();
        let name = tree.worktree.name();
        let status = match git::status(&path) {
            Ok(s) => s,
            Err(e) => return self.error(&format!("Could not read {name} ({e})")),
        };
        if !status.clean() {
            return self.error(&format!(
                "Commit or discard the changes in {name} first. Git keeps a worktree that has changes or new files."
            ));
        }
        if let Some(pull) = merged
            && git::head(&path).ok().as_deref() != Some(pull.head_ref_oid.as_str())
        {
            return self.error(&format!(
                "{name} has commits that aren’t in #{}. Push them in a new pull request, or remove the worktree after you’ve kept them elsewhere.",
                pull.number
            ));
        }
        if self
            .chats
            .borrow()
            .values()
            .any(|c| c.folder.as_deref() == Some(path.as_path()) && c.busy())
        {
            return self.error(&format!("Stop the running turn in {name} first."));
        }
        let saved: Vec<String> = History::open(&self.data)
            .and_then(|db| db.list())
            .unwrap_or_default()
            .into_iter()
            .filter(|s| !s.archived && Path::new(&s.folder) == path)
            .map(|s| s.id)
            .collect();
        let terminals: Vec<usize> = self
            .sessions
            .borrow()
            .iter()
            .filter(|s| s.folder == path)
            .map(|s| s.id)
            .collect();
        let live = self
            .sessions
            .borrow()
            .iter()
            .filter(|s| s.folder == path && s.live.get())
            .count();
        let mut parts = vec![format!("removes {}", display_path(&path))];
        if let (Some(_), Some(branch)) = (merged, &tree.worktree.branch) {
            parts.push(format!("deletes the local branch {branch}"));
        }
        if !saved.is_empty() {
            parts.push(format!(
                "archives {} chat{}",
                saved.len(),
                if saved.len() == 1 { "" } else { "s" }
            ));
        }
        if live > 0 {
            parts.push(format!(
                "ends {live} running terminal{}",
                if live == 1 { "" } else { "s" }
            ));
        }
        let list = match parts.as_slice() {
            [one] => one.clone(),
            [rest @ .., last] => format!("{}, and {last}", rest.join(", ")),
            [] => String::new(),
        };
        let (question, verb) = if merged.is_some() {
            (format!("Clean up {name}? ryn {list}."), "Clean up")
        } else {
            let keep = tree
                .worktree
                .branch
                .as_ref()
                .map(|b| format!(" The branch {b} stays."))
                .unwrap_or_default();
            (
                format!("Remove the worktree {name}? ryn {list}.{keep}"),
                "Remove worktree",
            )
        };
        if !self.confirm(&question, verb) {
            return;
        }
        for id in terminals {
            self.remove_session(id, false);
        }
        let open: Vec<_> = self
            .chats
            .borrow()
            .values()
            .filter(|c| c.folder.as_deref() == Some(path.as_path()))
            .cloned()
            .collect();
        for chat in open {
            self.dismiss_chat(&chat);
        }
        for id in &saved {
            self.remove_saved_row(id, &path);
        }
        let project = page.project.clone();
        let branch = merged.and(tree.worktree.branch.clone());
        background(
            self,
            clone!(@strong project, @strong path => move || {
                git::remove_worktree(&project, &path)?;
                if let Some(branch) = branch {
                    git::delete_branch(&project, &branch, true)?;
                }
                Ok::<_, String>(())
            }),
            move |app, result: git::Result<()>| {
                let removed = !path.exists();
                if removed
                    && let Err(e) = History::open(&app.data)
                        .and_then(|db| saved.iter().try_for_each(|id| db.set_archived(id, true)))
                {
                    app.error(&format!("Could not archive the worktree’s chats ({e})"));
                }
                if let Err(e) = result {
                    app.error(&format!("Could not remove {name} ({e})"));
                }
                app.reload(&project, false);
                app.load_saved_chats();
            },
        );
    }
}

#[cfg(test)]
mod tests {
    use super::title_from_branch;

    #[test]
    fn titles_come_from_branch_names() {
        assert_eq!(title_from_branch("feat/git-view"), "Git view");
        assert_eq!(title_from_branch("fix_login"), "Fix login");
        assert_eq!(title_from_branch("main"), "Main");
    }
}
