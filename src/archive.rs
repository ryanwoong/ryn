use crate::{
    App, display_path, folder_name, highlight,
    history::{History, Summary},
    view::{button, clipped, label, styled},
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
        highlight(&ui.go_home, false);
        highlight(&ui.history, true);
        ui.page_title.set_text(title);
        for child in ui.archive.children() {
            ui.archive.remove(&child);
        }
        ui.pages.set_visible_child(&ui.archive);
        &ui.archive
    }

    pub fn show_history(self: &Rc<Self>) {
        let chats = match History::open(&self.data).and_then(|db| db.list()) {
            Ok(chats) => chats,
            Err(e) => return self.error(&format!("Could not open chat history ({e})")),
        };
        let page = self.archive_page("Chat history");
        let header = gtk::Box::new(Horizontal, 10);
        header.pack_start(&label("Chat history", "heading"), true, true, 0);
        let refresh = button("history-action", &gtk::Label::new(Some("Refresh")));
        let app = self;
        refresh.connect_clicked(clone!(@weak app => move |_| app.show_history()));
        header.add(&refresh);
        page.add(&header);
        if chats.is_empty() {
            page.add(&label(
                "Your first conversation will appear here once the agent saves a message.",
                "muted",
            ));
        } else {
            page.add(&label(
                "Local copies of messages from chats started in ryn.",
                "muted",
            ));
            let rows = gtk::Box::new(Vertical, 8);
            for chat in chats {
                let row = gtk::Box::new(Horizontal, 14);
                let text = gtk::Box::new(Vertical, 5);
                let title = clipped(&chat.title, "profile-name");
                title.set_ellipsize(gtk::pango::EllipsizeMode::End);
                text.add(&title);
                let project = Path::new(&chat.folder);
                text.add(&clipped(
                    &format!("{}  ·  {}", chat.profile, folder_name(project)),
                    "muted",
                ));
                row.pack_start(&text, true, true, 0);
                row.add(&label(&chat.updated, "detail"));
                let open = button("history-item", &row);
                open.set_tooltip_text(Some(&display_path(project)));
                open.connect_clicked(clone!(@weak app => move |_| app.read_chat(&chat)));
                rows.add(&open);
            }
            page.pack_start(&scroll(&rows), true, true, 0);
        }
        page.show_all();
        crate::transitions::enter(page);
        refresh.grab_focus();
    }

    fn recording(&self, id: &str) -> bool {
        if self.chats.borrow().contains_key(id) {
            return true;
        }
        self.sessions.borrow().iter().any(|session| {
            session
                .recorder
                .as_ref()
                .is_some_and(|r| r.id == id && r.is_recording())
        })
    }

    fn read_chat(self: &Rc<Self>, chat: &Summary) {
        let messages = match History::open(&self.data).and_then(|db| db.read(&chat.id)) {
            Ok(messages) => messages,
            Err(e) => return self.error(&format!("Could not read saved chat ({e})")),
        };
        let page = self.archive_page("Saved chat");
        let header = gtk::Box::new(Horizontal, 12);
        let back = button("history-action", &gtk::Label::new(Some("←  History")));
        let app = self;
        back.connect_clicked(clone!(@weak app => move |_| app.show_history()));
        header.add(&back);
        let project = display_path(Path::new(&chat.folder));
        header.pack_start(
            &clipped(&format!("{}  ·  {project}", chat.profile), "muted"),
            true,
            true,
            0,
        );
        let id = chat.id.clone();
        if History::open(&self.data)
            .and_then(|h| h.binding(&id))
            .is_ok_and(|b| b.is_some())
        {
            let resume = button("history-action", &gtk::Label::new(Some("Open chat")));
            resume.connect_clicked(
                clone!(@weak app, @strong id => move |_| match app.restore(&id) {
                    Ok(c) => app.focus_chat(&c),
                    Err(e) => app.error(&e),
                }),
            );
            header.add(&resume);
        }
        let delete = button("history-action", &gtk::Label::new(Some("Delete copy")));
        if self.recording(&id) {
            delete.set_sensitive(false);
            delete.set_tooltip_text(Some("End the live session before deleting its copy."));
            glib::timeout_add_local(
                std::time::Duration::from_millis(500),
                clone!(@weak app, @weak delete, @strong id => @default-return glib::ControlFlow::Break, move || {
                    if app.recording(&id) {
                        return glib::ControlFlow::Continue;
                    }
                    delete.set_sensitive(true);
                    delete.set_tooltip_text(None);
                    glib::ControlFlow::Break
                }),
            );
        }
        delete.connect_clicked(clone!(@weak app => move |_| {
            if app.confirm("Delete this copy from ryn? The original agent session will be kept.", "Delete copy") {
                match History::open(&app.data).and_then(|db| db.delete(&id)) {
                    Ok(()) => app.show_history(),
                    Err(e) => app.error(&format!("Could not delete saved chat ({e})")),
                }
            }
        }));
        header.add(&delete);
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
