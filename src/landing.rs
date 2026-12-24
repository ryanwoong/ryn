use crate::view::Describe;
use crate::{
    icons::{Icon, icon},
    view::{button, clipped, label, sidebar_row, styled, tool},
};
use gtk::{
    Align, Box, Button,
    Orientation::{Horizontal, Vertical},
    prelude::*,
};
use std::{
    cell::RefCell,
    collections::BTreeMap,
    path::{Path, PathBuf},
};

pub struct ProjectLink {
    pub row: Box,
    pub folder: Button,
    pub new_chat: Button,
    pub home_folder: Button,
    pub home_new_chat: Button,
    pub remove: Button,
}

struct SessionGroup {
    rows: Box,
    reveal: gtk::Revealer,
}

impl SessionGroup {
    fn new() -> Self {
        let rows = Box::new(Vertical, 2);
        rows.show();
        let reveal = crate::transitions::row(&rows);
        reveal.set_reveal_child(true);
        Self { rows, reveal }
    }

    fn folder(&self, name: &str, class: &str) -> Button {
        let folder = styled(gtk::ToggleButton::new(), "project-folder");
        folder.set_focus_on_click(false);
        let content = Box::new(Horizontal, 5);
        let arrow = gtk::Stack::new();
        arrow.add_named(&icon(Icon::ChevronRight, 14), "closed");
        arrow.add_named(&icon(Icon::Chevron, 14), "open");
        content.add(&arrow);
        content.add(&icon(Icon::Folder, 16));
        content.add(&clipped(name, class));
        folder.add(&content);
        if let Some(accessible) = folder.accessible() {
            accessible.set_name(name);
        }
        folder.show_all();
        folder.connect_toggled(move |button| {
            arrow.set_visible_child_name(if button.is_active() { "open" } else { "closed" });
        });
        self.reveal
            .bind_property("reveal-child", &folder, "active")
            .bidirectional()
            .sync_create()
            .build();
        folder.upcast()
    }
}

pub struct Landing {
    pub page: Box,
    pub add: Button,
    list: Box,
    pub sidebar: Box,
    pub quick_add: Button,
    links: Box,
    sessions: RefCell<BTreeMap<PathBuf, SessionGroup>>,
    intro: Box,
    collection: Box,
    placeholder: gtk::Label,
}

impl Landing {
    pub fn new() -> Self {
        let page = styled(Box::new(Vertical, 0), "landing");
        page.set_valign(Align::Center);
        page.set_halign(Align::Center);
        let intro = Box::new(Vertical, 0);
        intro.add(&icon(Icon::Welcome, 130));
        let title = styled(label("Welcome to ryn", "heading"), "welcome");
        title.set_halign(Align::Center);
        intro.add(&title);
        let subtitle = label(
            "Add a project folder to start chatting with your agents.",
            "subtitle",
        );
        subtitle.set_halign(Align::Center);
        intro.add(&subtitle);
        page.add(&intro);

        let collection = Box::new(Vertical, 0);
        collection.add(&label("Your projects", "heading"));
        collection.add(&label(
            "Use + beside a project to open a terminal or choose an agent profile.",
            "subtitle",
        ));
        let list = styled(Box::new(Vertical, 8), "project-list");
        let scroll = gtk::ScrolledWindow::new(gtk::Adjustment::NONE, gtk::Adjustment::NONE);
        scroll.set_policy(gtk::PolicyType::Never, gtk::PolicyType::Automatic);
        scroll.set_max_content_height(316);
        scroll.set_propagate_natural_height(true);
        scroll.add(&list);
        collection.add(&scroll);
        page.add(&collection);
        let action = Box::new(Horizontal, 9);
        action.add(&icon(Icon::Plus, 18));
        action.add(&label("Add project", "start-label"));
        let add = styled(button("start", &action), "add");
        add.set_halign(Align::Center);
        page.add(&add);

        let sidebar = Box::new(Vertical, 2);
        let heading = styled(Box::new(Horizontal, 0), "project-header");
        heading.pack_start(&label("Projects", "section"), true, true, 0);
        let quick_add = tool(Icon::Plus, "Add project (Ctrl+Shift+O)");
        heading.add(&quick_add);
        sidebar.add(&heading);
        let placeholder = label("No projects yet", "placeholder");
        sidebar.add(&placeholder);
        let links = Box::new(Vertical, 2);
        sidebar.add(&links);
        Self {
            page,
            add,
            list,
            sidebar,
            quick_add,
            links,
            sessions: Default::default(),
            intro,
            collection,
            placeholder,
        }
    }

    pub fn reset(&self, empty: bool) {
        for child in self.list.children() {
            self.list.remove(&child);
        }
        self.intro.set_visible(empty);
        self.collection.set_visible(!empty);
        self.add
            .set_halign(if empty { Align::Center } else { Align::Start });
    }

    pub fn arrange(&self, projects: &[(PathBuf, ProjectLink)]) {
        for child in self.links.children() {
            self.links.remove(&child);
        }
        let mut groups = self.sessions.borrow_mut();
        for (path, link) in projects {
            self.links.add(&link.row);
            self.links.add(&groups[path].reveal);
        }
        groups.retain(|_, group| {
            group.reveal.parent().is_some() || !group.rows.children().is_empty()
        });
        for (path, group) in groups
            .iter()
            .filter(|(_, group)| group.reveal.parent().is_none())
        {
            self.detached_project(path, group);
        }
        self.placeholder.set_visible(groups.is_empty());
    }

    fn detached_project(&self, path: &Path, group: &SessionGroup) {
        let header = styled(
            group.folder(&crate::folder_name(path), "muted"),
            "project-link",
        );
        if let Some(accessible) = header.accessible() {
            accessible.set_name(&format!(
                "{} · Removed from projects",
                crate::display_path(path)
            ));
        }
        self.links.add(&header);
        header.show_all();
        self.links.add(&group.reveal);
    }

    pub fn add_session(&self, path: &Path, row: &Box) {
        let mut groups = self.sessions.borrow_mut();
        let group = groups.entry(path.into()).or_insert_with(|| {
            let group = SessionGroup::new();
            self.detached_project(path, &group);
            self.placeholder.hide();
            group
        });
        group.rows.add(row);
        group.reveal.show();
        row.show_all();
    }

    pub fn remove_session(&self, path: &Path, row: &Box, projects: &[(PathBuf, ProjectLink)]) {
        let groups = self.sessions.borrow();
        let Some(group) = groups.get(path) else {
            return;
        };
        group.rows.remove(row);
        if group.rows.children().is_empty() {
            group.reveal.hide();
            drop(groups);
            if !projects.iter().any(|(p, _)| p == path) {
                self.arrange(projects);
            }
        }
    }

    pub fn expand(&self, path: &Path) {
        if let Some(group) = self.sessions.borrow().get(path) {
            group.reveal.set_reveal_child(true);
        }
    }

    pub fn append(&self, path: &Path) -> ProjectLink {
        let name = crate::folder_name(path);
        let folder = self
            .sessions
            .borrow_mut()
            .entry(path.into())
            .or_insert_with(SessionGroup::new)
            .folder(&name, "project-title");
        let path = crate::display_path(path);
        let new_chat = button("project-new", &icon(Icon::Plus, 16));
        let side = sidebar_row("project-link", &folder, Some(&new_chat));
        side.show_all();

        let row = styled(Box::new(Horizontal, 0), "project-row");
        let content = Box::new(Horizontal, 14);
        content.add(&icon(Icon::Folder, 22));
        let text = Box::new(Vertical, 3);
        text.set_valign(Align::Center);
        text.add(&clipped(&name, "profile-name"));
        text.add(&clipped(&path, "muted"));
        content.add(&text);
        let open = button("project-open", &content);
        folder.describe(Some(&format!("{path}\nRight-click for project options")));
        open.describe(Some(&format!("{path}\nToggle sessions in the sidebar")));
        let hint = format!("Open a terminal or start a chat in {name}");
        new_chat.describe(Some(&hint));
        let home_new_chat = tool(Icon::Plus, &hint);
        for create in [&new_chat, &home_new_chat] {
            if let Some(accessible) = create.accessible() {
                accessible.set_name(&hint);
            }
        }
        row.pack_start(&open, true, true, 0);
        row.add(&home_new_chat);
        let remove = tool(Icon::Close, "Remove from ryn");
        row.add(&remove);
        self.list.add(&row);
        row.show_all();
        ProjectLink {
            row: side,
            folder,
            new_chat,
            home_folder: open,
            home_new_chat,
            remove,
        }
    }
}
