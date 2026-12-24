use crate::{
    App, display_path, folder_name, highlight,
    history::{History, Summary},
    icons::{Icon, icon},
    profile::Profile,
    view::{button, clipped, label, styled},
    workspace::{Result, Workspace},
};
use gtk::{
    Orientation::{Horizontal, Vertical},
    glib::{self, clone},
    prelude::*,
};
use std::{path::Path, rc::Rc};

fn scroll(content: &gtk::Box) -> gtk::ScrolledWindow {
    let scroll = gtk::ScrolledWindow::new(gtk::Adjustment::NONE, gtk::Adjustment::NONE);
    scroll.set_policy(gtk::PolicyType::Never, gtk::PolicyType::Automatic);
    scroll.add(content);
    scroll
}

impl App {
    fn archive_page(&self, title: &str) -> &gtk::Box {
        self.go_home();
        let ui = &self.ui;
        highlight(&ui.archive_button, true);
        ui.page_title.set_text(title);
        for child in ui.archive.children() {
            ui.archive.remove(&child);
        }
        ui.pages.set_visible_child(&ui.archive);
        &ui.archive
    }

    fn session_open(&self, id: &str) -> bool {
        self.chats.borrow().contains_key(id)
            || self
                .sessions
                .borrow()
                .iter()
                .any(|s| s.recorder.as_ref().is_some_and(|r| r.id == id))
    }

    pub fn remove_saved_row(&self, id: &str, folder: &Path) {
        if let Some(row) = self.saved_rows.borrow_mut().remove(id) {
            self.ui
                .landing
                .remove_session(folder, &row, &self.project_links.borrow());
        }
    }

    pub fn load_saved_chats(self: &Rc<Self>) {
        let chats = match History::open(&self.data).and_then(|db| db.list()) {
            Ok(chats) => chats,
            Err(e) => return self.error(&format!("Could not load saved chats ({e})")),
        };
        for chat in chats {
            if chat.archived
                || self.session_open(&chat.id)
                || self.saved_rows.borrow().contains_key(&chat.id)
            {
                continue;
            }
            let chat = Rc::new(chat);
            let agents = self.agents.borrow();
            let profile = agents.iter().find(|a| a.id == chat.agent_id);
            let kind = profile.map_or(Profile::Shell, |a| a.kind);
            let name = profile.map_or(&chat.profile, |a| &a.name);
            let title = if chat.title.is_empty() {
                name
            } else {
                &chat.title
            };
            let (row, open, caption) =
                crate::view::session_row(kind, title, &label("", "session-status"));
            let app = self;
            open.connect_clicked(clone!(@weak app, @strong chat => move |_| {
                if chat.managed {
                    match app.restore(&chat.id) {
                        Ok(c) => app.focus_chat(&c),
                        Err(e) => {
                            app.read_chat(&chat);
                            crate::dialogs::restore_error(&app.ui.window, &e);
                        }
                    }
                } else {
                    app.read_chat(&chat);
                }
            }));
            crate::dialogs::session_menu(
                &open,
                &caption,
                true,
                clone!(@weak app, @strong chat, @weak row => @default-return Err("Session closed.".into()), move |name| {
                    if !History::open(&app.data)?.rename(&chat.id, name)? {
                        return Err("The saved chat is no longer available.".into());
                    }
                    if row.style_context().has_class("selected") {
                        app.ui.page_title.set_text(name);
                    }
                    Ok(())
                }),
                clone!(@weak app, @strong chat, @weak caption => move || app.archive_saved(&chat, &caption.text())),
                self.ui.landing.reorder(&row),
            );
            self.ui
                .landing
                .add_session(Path::new(&chat.folder), &row, Some(&chat.id), false);
            self.saved_rows.borrow_mut().insert(chat.id.clone(), row);
        }
    }

    fn archive_saved(self: &Rc<Self>, chat: &Summary, name: &str) {
        let title = crate::memory::clip(name, 64);
        if !crate::dialogs::archive_chat(
            &self.ui.window,
            &format!("Archive “{title}”? You can restore this conversation later."),
        ) || self.session_open(&chat.id)
        {
            return;
        }
        if let Err(e) = History::open(&self.data).and_then(|db| db.set_archived(&chat.id, true)) {
            return self.error(&format!("Could not archive chat ({e})"));
        }
        self.remove_saved_row(&chat.id, Path::new(&chat.folder));
        if self.ui.pages.visible_child().as_ref() == Some(self.ui.archive.upcast_ref()) {
            self.show_archive();
        }
    }

    pub fn show_archive(self: &Rc<Self>) {
        let mut chats = match History::open(&self.data).and_then(|db| db.list()) {
            Ok(chats) => chats,
            Err(e) => return self.error(&format!("Could not open Archive ({e})")),
        };
        chats.retain(|chat| chat.archived && !self.session_open(&chat.id));
        let page = self.archive_page("Archive");
        let header = gtk::Box::new(Horizontal, 8);
        header.pack_start(&label("Archive", "heading"), true, true, 0);
        page.add(&header);
        if chats.is_empty() {
            let empty = gtk::Box::new(Vertical, 8);
            empty.set_valign(gtk::Align::Center);
            empty.set_halign(gtk::Align::Center);
            empty.add(&icon(Icon::Archive, 32));
            let title = label("No archived conversations", "workspace-title");
            title.set_xalign(0.5);
            empty.add(&title);
            empty.add(&label(
                "Chats appear here when you choose Archive chat.",
                "muted",
            ));
            page.pack_start(&empty, true, true, 0);
            page.show_all();
            self.ui.archive_button.grab_focus();
            return;
        }
        let search = styled(gtk::SearchEntry::new(), "agent-entry");
        search.set_placeholder_text(Some("Search chats, projects or profiles"));
        search.set_width_chars(30);
        search.set_valign(gtk::Align::Center);
        header.add(&search);
        let rows = gtk::Box::new(Vertical, 6);
        let mut items = Vec::new();
        for chat in chats {
            let chat = Rc::new(chat);
            let row = styled(gtk::Box::new(Horizontal, 8), "history-item");
            let content = gtk::Box::new(Horizontal, 12);
            let kind = if chat.managed {
                Icon::Tasks
            } else {
                Icon::Shell
            };
            content.add(&icon(kind, 17));
            let text = gtk::Box::new(Vertical, 3);
            let title = clipped(&chat.title, "profile-name");
            title.set_ellipsize(gtk::pango::EllipsizeMode::End);
            text.add(&title);
            let project = folder_name(Path::new(&chat.folder));
            text.add(&clipped(
                &format!("{project}  ·  {}", chat.profile),
                "muted",
            ));
            content.pack_start(&text, true, true, 0);
            content.add(&label(&chat.updated, "detail"));
            let open = button("archive-open", &content);
            let app = self;
            open.connect_clicked(clone!(@weak app, @strong chat => move |_| app.read_chat(&chat)));
            row.pack_start(&open, true, true, 0);
            row.add(&self.restore_button(&chat));
            rows.add(&row);
            items.push((
                row,
                format!("{} {} {}", chat.title, chat.folder, chat.profile).to_lowercase(),
            ));
        }
        let none = label("No matching conversations", "muted");
        none.set_no_show_all(true);
        rows.add(&none);
        search.connect_changed(move |entry| {
            let query = entry.text().trim().to_lowercase();
            let mut found = false;
            for (row, terms) in &items {
                let visible = terms.contains(&query);
                row.set_visible(visible);
                found |= visible;
            }
            none.set_visible(!found);
        });
        page.pack_start(&scroll(&rows), true, true, 0);
        page.show_all();
        crate::transitions::enter(page);
        search.grab_focus();
    }

    fn restore_button(self: &Rc<Self>, chat: &Rc<Summary>) -> gtk::Button {
        let action = if chat.archived { "Restore" } else { "Resume" };
        let restore = button("history-action", &gtk::Label::new(Some(action)));
        restore.set_valign(gtk::Align::Center);
        let app = self;
        restore.connect_clicked(clone!(@weak app, @strong chat => move |_| {
            if let Err(error) = app.resume_chat(&chat) {
                crate::dialogs::restore_error(&app.ui.window, &error);
            }
        }));
        restore
    }

    fn resume_chat(self: &Rc<Self>, chat: &Summary) -> Result<()> {
        if self.session_open(&chat.id) {
            self.show_archive();
            return Err("This session is already open.".into());
        }
        let folder = Path::new(&chat.folder);
        if !self.registered(folder) || !folder.is_dir() {
            return Err(format!(
                "Add {} to your projects to resume this chat.",
                display_path(folder)
            ));
        }
        if chat.managed {
            let restored = self.resume_managed(&chat.id, chat.archived)?;
            self.focus_chat(&restored);
            return Ok(());
        }
        // Older terminal transcripts only stored the display name. Claude used the local ID as its session ID.
        let (profile, kind) = match &chat.terminal {
            Some(t) => (t.agent.as_str(), t.kind.as_str()),
            None if chat.native_id == chat.id => (chat.profile.as_str(), "Claude"),
            None => (chat.profile.as_str(), "Codex"),
        };
        let mut agent = Workspace::load(&self.config)?.resolve(
            &self.agents.borrow(),
            Some(folder),
            profile,
            "",
        )?;
        if !matches!(agent.kind, Profile::Codex | Profile::Claude)
            || agent.kind.name() != kind
            || chat.terminal.as_ref().is_some_and(|t| t.agent != agent.id)
        {
            return Err(format!(
                "Resuming this chat requires the original {kind} profile."
            ));
        }
        if let Some(t) = &chat.terminal {
            agent.options.model.clone_from(&t.model);
            agent.options.reasoning.clone_from(&t.effort);
        }
        self.launch_terminal(
            agent,
            folder.into(),
            Some((chat.id.clone(), chat.native_id.clone())),
        );
        Ok(())
    }

    fn read_chat(self: &Rc<Self>, chat: &Rc<Summary>) {
        let (messages, title, steps) = match History::open(&self.data).and_then(|db| {
            Ok((
                db.read(&chat.id)?,
                db.title(&chat.id)?,
                db.thinking(&chat.id, 0)?,
            ))
        }) {
            Ok(data) => data,
            Err(e) => return self.error(&format!("Could not read saved chat ({e})")),
        };
        let page = self.archive_page(title.as_deref().unwrap_or(if chat.archived {
            "Archived chat"
        } else {
            "Saved chat"
        }));
        if !chat.archived {
            highlight(&self.ui.archive_button, false);
            if let Some(row) = self.saved_rows.borrow().get(&chat.id) {
                highlight(row, true);
            }
        }
        let header = gtk::Box::new(Horizontal, 10);
        let back = button(
            "history-action",
            &gtk::Label::new(Some(if chat.archived {
                "←  Archive"
            } else {
                "←  Home"
            })),
        );
        let app = self;
        if chat.archived {
            back.connect_clicked(clone!(@weak app => move |_| app.show_archive()));
        } else {
            back.connect_clicked(clone!(@weak app => move |_| app.go_home()));
        }
        header.add(&back);
        let project = display_path(Path::new(&chat.folder));
        header.pack_start(
            &clipped(&format!("{}  ·  {project}", chat.profile), "muted"),
            true,
            true,
            0,
        );
        if chat.archived {
            let delete = styled(
                button(
                    "history-action",
                    &gtk::Label::new(Some("Delete permanently")),
                ),
                "archive-delete",
            );
            delete.connect_clicked(clone!(@weak app, @strong chat => move |_| {
            let name = crate::memory::clip(&chat.title, 64);
            let message = format!("Delete “{name}” from Ryn? You can’t recover its messages or summaries here. Project files and provider history stay intact.");
            if !app.confirm(&message, "Delete permanently") {
                return;
            }
            if app.session_open(&chat.id) {
                app.error("This chat is open. End the session before deleting it.");
                return;
            }
            match History::open(&app.data).and_then(|db| db.delete(&chat.id)) {
                Ok(()) => app.show_archive(),
                Err(e) => app.error(&format!("Could not delete saved chat ({e})")),
            }
        }));
            header.add(&delete);
        }
        header.add(&self.restore_button(chat));
        page.add(&header);
        let body = gtk::Box::new(Vertical, 14);
        for message in messages {
            let user = message.role == "user";
            let block = styled(
                gtk::Box::new(Vertical, 8),
                if user {
                    "user-message"
                } else {
                    "agent-message"
                },
            );
            block.add(&label(
                if user { "You" } else { &chat.profile },
                "profile-name",
            ));
            if let Some(chain) = steps
                .get(&message.position)
                .and_then(|json| crate::chats::chain::Chain::saved(json))
            {
                block.add(&chain.root);
            }
            let text = label(&message.text, "message-body");
            text.set_line_wrap(true);
            text.set_line_wrap_mode(gtk::pango::WrapMode::WordChar);
            text.set_max_width_chars(1);
            text.set_selectable(true);
            block.add(&text);
            body.add(&block);
        }
        page.pack_start(&scroll(&body), true, true, 0);
        page.show_all();
        crate::transitions::enter(page);
        back.grab_focus();
    }
}
