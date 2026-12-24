use crate::view::Describe;
use crate::{
    icons::{Icon, icon},
    view::{button, clipped, label, sidebar_row, styled, tool},
};
use gtk::{
    Align, Box, Button,
    Orientation::{Horizontal, Vertical},
    cairo, gdk,
    glib::{self, clone},
    prelude::*,
};
use std::{
    cell::{Cell, RefCell},
    collections::{BTreeMap, HashMap, HashSet},
    path::{Path, PathBuf},
    rc::Rc,
};

/// Moves a sidebar row `delta` places within its project (negative is up).
/// With `apply` false it only reports whether the move is possible.
pub type Reorder = Rc<dyn Fn(i32, bool) -> bool>;

/// Saves a project's new sidebar order.
type SaveOrder = Rc<dyn Fn(&Path, &[String])>;

const ROW_TARGET: &str = "application/x-ryn-sidebar-row";

/// The fixed order of each project's chats. A row keeps its slot when it is
/// swapped for another (a saved chat opening, a profile change, a terminal
/// ending) and moves only when you drag it or choose Move up or Move down.
#[derive(Default)]
struct Order {
    /// Each project's chat IDs from top to bottom, including hidden chats.
    lists: RefCell<HashMap<PathBuf, Vec<String>>>,
    /// The project and chat ID behind each sidebar row. Plain terminals have no ID.
    rows: RefCell<HashMap<Box, (PathBuf, Option<String>)>>,
    dragging: RefCell<Option<Box>>,
    /// Where the pointer pressed the row, so the drag image stays under it.
    press: Cell<(f64, f64)>,
    saved: RefCell<Option<SaveOrder>>,
}

impl Order {
    fn save(&self, path: &Path) {
        let list = self.lists.borrow().get(path).cloned().unwrap_or_default();
        let saved = self.saved.borrow().clone();
        if let Some(saved) = saved {
            saved(path, &list);
        }
    }

    fn key(&self, row: &gtk::Widget) -> Option<String> {
        let rows = self.rows.borrow();
        rows.get(row.downcast_ref::<Box>()?)?.1.clone()
    }

    /// The index in `rows` where a new row for `key` belongs. A chat seen for
    /// the first time goes to the top of the list, or to the bottom when
    /// `top` is false; a chat without an ID goes first.
    fn place(&self, path: &Path, key: Option<&str>, rows: &Box, top: bool) -> i32 {
        let Some(key) = key else { return 0 };
        let mut lists = self.lists.borrow_mut();
        let list = lists.entry(path.into()).or_default();
        let (rank, new) = match list.iter().position(|k| k == key) {
            Some(rank) => (rank, false),
            None if top => {
                list.insert(0, key.into());
                (0, true)
            }
            None => {
                list.push(key.into());
                (list.len() - 1, true)
            }
        };
        let children = rows.children();
        let index = children
            .iter()
            .position(|child| {
                self.key(child)
                    .and_then(|k| list.iter().position(|other| *other == k))
                    .is_some_and(|other| other > rank)
            })
            .unwrap_or(children.len());
        drop(lists);
        if new {
            self.save(path);
        }
        index as i32
    }

    /// Records the visual order of `rows` as its project's order. Chats that
    /// are not shown keep their slots.
    fn store(&self, rows: &Box) {
        let mut path = None;
        let shown = rows
            .children()
            .iter()
            .filter_map(|child| {
                let rows = self.rows.borrow();
                let (project, key) = rows.get(child.downcast_ref::<Box>()?)?;
                path.get_or_insert_with(|| project.clone());
                key.clone()
            })
            .collect::<Vec<_>>();
        let Some(path) = path else { return };
        {
            let mut lists = self.lists.borrow_mut();
            let list = lists.entry(path.clone()).or_default();
            let present = shown.iter().collect::<HashSet<_>>();
            let mut next = shown.iter();
            for slot in list.iter_mut() {
                if present.contains(slot)
                    && let Some(key) = next.next()
                {
                    slot.clone_from(key);
                }
            }
            list.extend(next.cloned());
        }
        self.save(&path);
    }

    /// Moves `row` `delta` places among its siblings.
    fn shift(&self, row: &Box, delta: i32, apply: bool) -> bool {
        let Some(rows) = row.parent().and_downcast::<Box>() else {
            return false;
        };
        let children = rows.children();
        let Some(from) = children
            .iter()
            .position(|c| c == row.upcast_ref::<gtk::Widget>())
        else {
            return false;
        };
        let to = from as i32 + delta;
        if to < 0 || to >= children.len() as i32 {
            return false;
        }
        if apply {
            rows.reorder_child(row, to);
            self.store(&rows);
        }
        true
    }

    /// Puts `dragged` above or below `target` when both are in one project.
    fn drop_on(&self, dragged: &Box, target: &Box, below: bool) -> bool {
        let Some(rows) = target.parent().and_downcast::<Box>() else {
            return false;
        };
        if dragged == target || dragged.parent().as_ref() != Some(rows.upcast_ref()) {
            return false;
        }
        let children = rows.children();
        let index = |row: &Box| {
            children
                .iter()
                .position(|c| c == row.upcast_ref::<gtk::Widget>())
                .unwrap_or_default()
        };
        let from = index(dragged);
        let mut to = index(target) + usize::from(below);
        if from < to {
            to -= 1;
        }
        if from == to {
            return false;
        }
        rows.reorder_child(dragged, to as i32);
        self.store(&rows);
        true
    }
}

/// Shows where a dragged row would land: above `row`, below it or neither.
fn mark(row: &Box, below: Option<bool>) {
    let context = row.style_context();
    for (class, on) in [
        ("drop-above", below == Some(false)),
        ("drop-below", below == Some(true)),
    ] {
        if on {
            context.add_class(class);
        } else {
            context.remove_class(class);
        }
    }
}

/// A picture of `row` on the selected-row background to drag around.
fn snapshot(row: &Box, (x, y): (f64, f64)) -> Option<cairo::ImageSurface> {
    let (width, height) = (row.allocated_width(), row.allocated_height());
    let surface = cairo::ImageSurface::create(cairo::Format::ARgb32, width, height).ok()?;
    let cr = cairo::Context::new(&surface).ok()?;
    if let Some(color) = row.style_context().lookup_color("ryn_session") {
        let (w, h, r) = (f64::from(width), f64::from(height), 6.);
        cr.new_sub_path();
        cr.arc(w - r, r, r, -std::f64::consts::FRAC_PI_2, 0.);
        cr.arc(w - r, h - r, r, 0., std::f64::consts::FRAC_PI_2);
        cr.arc(
            r,
            h - r,
            r,
            std::f64::consts::FRAC_PI_2,
            std::f64::consts::PI,
        );
        cr.arc(
            r,
            r,
            r,
            std::f64::consts::PI,
            3. * std::f64::consts::FRAC_PI_2,
        );
        cr.close_path();
        cr.set_source_rgba(color.red(), color.green(), color.blue(), 0.95);
        let _ = cr.fill();
    }
    row.draw(&cr);
    drop(cr);
    surface.set_device_offset(-x, -y);
    Some(surface)
}

/// Lets `row` be dragged within its project and moved with Alt + ↑ or ↓.
fn draggable(order: &Rc<Order>, row: &Box) {
    let Some(handle) = row
        .children()
        .into_iter()
        .find_map(|c| c.downcast::<Button>().ok())
    else {
        return;
    };
    let targets = [gtk::TargetEntry::new(
        ROW_TARGET,
        gtk::TargetFlags::SAME_APP,
        0,
    )];
    handle.drag_source_set(
        gdk::ModifierType::BUTTON1_MASK,
        &targets,
        gdk::DragAction::MOVE,
    );
    handle.drag_dest_set(gtk::DestDefaults::empty(), &targets, gdk::DragAction::MOVE);
    let weak = Rc::downgrade(order);
    handle.connect_button_press_event(
        clone!(@strong weak => @default-return glib::Propagation::Proceed, move |_, event| {
            if let Some(order) = weak.upgrade() {
                order.press.set(event.position());
            }
            glib::Propagation::Proceed
        }),
    );
    handle.connect_drag_begin(clone!(@weak row, @strong weak => move |_, context| {
        let Some(order) = weak.upgrade() else { return };
        if let Some(image) = snapshot(&row, order.press.get()) {
            context.drag_set_icon_surface(&image);
        }
        order.dragging.replace(Some(row.clone()));
        row.style_context().add_class("dragging");
    }));
    handle.connect_drag_end(clone!(@weak row, @strong weak => move |_, _| {
        if let Some(order) = weak.upgrade() {
            order.dragging.take();
        }
        row.style_context().remove_class("dragging");
        if let Some(rows) = row.parent().and_downcast::<Box>() {
            for child in rows.children() {
                if let Ok(child) = child.downcast::<Box>() {
                    mark(&child, None);
                }
            }
        }
    }));
    let landing = clone!(@strong weak, @weak row => @default-return None, move |handle: &Button, y: i32| {
        let order = weak.upgrade()?;
        let dragged = order.dragging.borrow().clone()?;
        let same = dragged != row && dragged.parent() == row.parent();
        same.then(|| (order, dragged, y > handle.allocated_height() / 2))
    });
    let landing = Rc::new(landing);
    handle.connect_drag_motion(clone!(@weak row, @strong landing => @default-return false, move |handle, context, _, y, time| {
        match landing(handle, y) {
            Some((_, _, below)) => {
                mark(&row, Some(below));
                context.drag_status(gdk::DragAction::MOVE, time);
                true
            }
            None => {
                mark(&row, None);
                context.drag_status(gdk::DragAction::empty(), time);
                false
            }
        }
    }));
    handle.connect_drag_leave(clone!(@weak row => move |_, _, _| mark(&row, None)));
    handle.connect_drag_drop(clone!(@weak row, @strong landing => @default-return false, move |handle, context, _, y, time| {
        mark(&row, None);
        let moved = landing(handle, y)
            .is_some_and(|(order, dragged, below)| order.drop_on(&dragged, &row, below));
        context.drag_finish(moved, false, time);
        true
    }));
    handle.connect_key_press_event(
        clone!(@strong weak, @weak row => @default-return glib::Propagation::Proceed, move |handle, event| {
            if !event.state().contains(gdk::ModifierType::MOD1_MASK) {
                return glib::Propagation::Proceed;
            }
            let delta = match event.keyval() {
                gdk::keys::constants::Up => -1,
                gdk::keys::constants::Down => 1,
                _ => return glib::Propagation::Proceed,
            };
            if let Some(order) = weak.upgrade() {
                order.shift(&row, delta, true);
                handle.grab_focus();
            }
            glib::Propagation::Stop
        }),
    );
}

pub struct ProjectLink {
    pub row: Box,
    pub folder: Button,
    pub new_chat: Button,
    /// Opens the project's worktrees, history and pull requests. Shown for Git projects.
    pub git: Button,
    pub home_folder: Button,
    pub home_new_chat: Button,
    pub home_git: Button,
    pub remove: Button,
}

/// A linked worktree's header under its project in the sidebar.
pub struct WorktreeLink {
    pub path: PathBuf,
    pub folder: Button,
    pub new_chat: Button,
}

struct SessionGroup {
    rows: Box,
    /// The worktrees of a project, each a header and its own group.
    nested: Box,
    reveal: gtk::Revealer,
    /// The header shown for a group whose project or worktree is gone.
    detached: RefCell<Option<gtk::Widget>>,
    /// A worktree's header under its project, shown while it has sessions.
    header: RefCell<Option<Box>>,
}

impl SessionGroup {
    fn new() -> Self {
        let rows = Box::new(Vertical, 2);
        let nested = Box::new(Vertical, 2);
        let body = Box::new(Vertical, 2);
        body.add(&rows);
        body.add(&nested);
        body.show_all();
        let reveal = crate::transitions::row(&body);
        reveal.set_reveal_child(true);
        Self {
            rows,
            nested,
            reveal,
            detached: Default::default(),
            header: Default::default(),
        }
    }

    /// Shows the group while it has sessions or worktrees with sessions. A
    /// worktree without sessions is left to the project's Git page.
    fn update(&self) {
        let rows = !self.rows.children().is_empty();
        // The widgets' own flags: `is_visible` would also need this group shown.
        let nested = self.nested.children().iter().any(|c| c.get_visible());
        self.rows.set_visible(rows);
        self.reveal.set_visible(rows || nested);
        if let Some(header) = &*self.header.borrow() {
            header.set_visible(rows);
        }
    }

    fn folder(&self, shape: Icon, name: &str, class: &str) -> Button {
        let folder = styled(gtk::ToggleButton::new(), "project-folder");
        folder.set_focus_on_click(false);
        let content = Box::new(Horizontal, 5);
        let arrow = gtk::Stack::new();
        arrow.add_named(&icon(Icon::ChevronRight, 14), "closed");
        arrow.add_named(&icon(Icon::Chevron, 14), "open");
        content.add(&arrow);
        content.add(&icon(shape, 16));
        let caption = clipped(name, class);
        caption.set_ellipsize(gtk::pango::EllipsizeMode::End);
        content.add(&caption);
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
    /// The project of each worktree shown under one.
    parents: RefCell<HashMap<PathBuf, PathBuf>>,
    order: Rc<Order>,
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
            parents: Default::default(),
            order: Default::default(),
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
            group.folder(Icon::Folder, &crate::folder_name(path), "muted"),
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
        group.detached.replace(Some(header.upcast()));
    }

    /// Shows `worktrees`, each a path and a name, under `project`, which keeps
    /// its own sessions above them. A worktree's sessions stay with it. A
    /// worktree no longer listed keeps its sessions under a header of its own.
    pub fn set_worktrees(
        &self,
        project: &Path,
        worktrees: &[(PathBuf, String)],
    ) -> Vec<WorktreeLink> {
        let mut groups = self.sessions.borrow_mut();
        let Some(parent) = groups.get(project) else {
            return Vec::new();
        };
        let nested = parent.nested.clone();
        for child in nested.children() {
            nested.remove(&child);
        }
        let mut parents = self.parents.borrow_mut();
        let gone: Vec<PathBuf> = parents
            .iter()
            .filter(|(path, owner)| *owner == project && !worktrees.iter().any(|(p, _)| p == *path))
            .map(|(path, _)| path.clone())
            .collect();
        let mut links = Vec::new();
        for (path, name) in worktrees {
            parents.insert(path.clone(), project.into());
            let group = groups.entry(path.clone()).or_insert_with(SessionGroup::new);
            if let Some(header) = group.detached.take()
                && let Some(holder) = header.parent().and_downcast::<gtk::Container>()
            {
                holder.remove(&header);
            }
            if let Some(holder) = group.reveal.parent().and_downcast::<gtk::Container>() {
                holder.remove(&group.reveal);
            }
            group.rows.style_context().add_class("worktree-sessions");
            let folder = group.folder(Icon::Branch, name, "worktree-title");
            let new_chat = button("project-new", &icon(Icon::Plus, 16));
            let header = styled(
                sidebar_row("project-link", &folder, &[&new_chat]),
                "worktree-link",
            );
            let place = crate::display_path(path);
            folder.describe(Some(&format!("{place}\nRight-click for worktree options")));
            let hint = format!("Open a terminal or start a chat in {name}");
            new_chat.describe(Some(&hint));
            if let Some(accessible) = new_chat.accessible() {
                accessible.set_name(&hint);
            }
            nested.add(&header);
            header.show_all();
            header.set_no_show_all(true);
            nested.add(&group.reveal);
            group.header.replace(Some(header));
            group.update();
            links.push(WorktreeLink {
                path: path.clone(),
                folder,
                new_chat,
            });
        }
        groups[project].update();
        for path in gone {
            parents.remove(&path);
            let Some(group) = groups.get(&path) else {
                continue;
            };
            if group.rows.children().is_empty() {
                groups.remove(&path);
            } else {
                self.detached_project(&path, group);
            }
        }
        links
    }

    /// Uses each project's saved sidebar order, and calls `saved` with a
    /// project's new order whenever it changes.
    pub fn load_order(
        &self,
        lists: HashMap<PathBuf, Vec<String>>,
        saved: impl Fn(&Path, &[String]) + 'static,
    ) {
        self.order.lists.replace(lists);
        self.order.saved.replace(Some(Rc::new(saved)));
    }

    /// Adds a session row to its project. A row with a chat `key` goes to that
    /// chat's slot; a chat shown for the first time goes to the top, or to
    /// the bottom when `top` is false.
    pub fn add_session(&self, path: &Path, row: &Box, key: Option<&str>, top: bool) {
        let mut groups = self.sessions.borrow_mut();
        let group = groups.entry(path.into()).or_insert_with(|| {
            let group = SessionGroup::new();
            self.detached_project(path, &group);
            self.placeholder.hide();
            group
        });
        let index = self.order.place(path, key, &group.rows, top);
        self.order
            .rows
            .borrow_mut()
            .insert(row.clone(), (path.into(), key.map(Into::into)));
        group.rows.add(row);
        group.rows.reorder_child(row, index);
        group.update();
        if let Some(parent) = self.parents.borrow().get(path).and_then(|p| groups.get(p)) {
            parent.update();
        }
        row.show_all();
        draggable(&self.order, row);
    }

    /// Moves `row` within its project for the row's Move up and Move down actions.
    pub fn reorder(&self, row: &Box) -> Reorder {
        let order = Rc::downgrade(&self.order);
        let row = row.downgrade();
        Rc::new(move |delta, apply| {
            order
                .upgrade()
                .zip(row.upgrade())
                .is_some_and(|(order, row)| order.shift(&row, delta, apply))
        })
    }

    pub fn remove_session(&self, path: &Path, row: &Box, projects: &[(PathBuf, ProjectLink)]) {
        let groups = self.sessions.borrow();
        self.order.rows.borrow_mut().remove(row);
        let Some(group) = groups.get(path) else {
            return;
        };
        group.rows.remove(row);
        group.update();
        if let Some(parent) = self.parents.borrow().get(path).and_then(|p| groups.get(p)) {
            parent.update();
        }
        if group.rows.children().is_empty() {
            drop(groups);
            if !projects.iter().any(|(p, _)| p == path) && !self.parents.borrow().contains_key(path)
            {
                self.arrange(projects);
            }
        }
    }

    /// Opens `path`'s group in the sidebar, and its project's for a worktree.
    pub fn expand(&self, path: &Path) {
        let groups = self.sessions.borrow();
        let parent = self.parents.borrow().get(path).cloned();
        for path in std::iter::once(path).chain(parent.as_deref()) {
            if let Some(group) = groups.get(path) {
                group.reveal.set_reveal_child(true);
            }
        }
    }

    pub fn append(&self, path: &Path) -> ProjectLink {
        let name = crate::folder_name(path);
        let folder = self
            .sessions
            .borrow_mut()
            .entry(path.into())
            .or_insert_with(SessionGroup::new)
            .folder(Icon::Folder, &name, "project-title");
        let path = crate::display_path(path);
        let new_chat = button("project-new", &icon(Icon::Plus, 16));
        let git = button("project-new", &icon(Icon::Branch, 16));
        let git_hint = format!("Worktrees, history and pull requests of {name}");
        git.describe(Some(&format!("{git_hint} · Ctrl + Shift + G")));
        let side = sidebar_row("project-link", &folder, &[&git, &new_chat]);
        side.show_all();
        git.set_no_show_all(true);
        git.hide();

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
        let home_git = tool(Icon::Branch, &git_hint);
        for button in [&git, &home_git] {
            if let Some(accessible) = button.accessible() {
                accessible.set_name(&git_hint);
            }
        }
        row.pack_start(&open, true, true, 0);
        row.add(&home_git);
        row.add(&home_new_chat);
        let remove = tool(Icon::Close, "Remove from ryn");
        row.add(&remove);
        self.list.add(&row);
        row.show_all();
        home_git.set_no_show_all(true);
        home_git.hide();
        ProjectLink {
            row: side,
            folder,
            new_chat,
            git,
            home_folder: open,
            home_new_chat,
            home_git,
            remove,
        }
    }
}

#[cfg(test)]
pub mod tests {
    use super::*;

    /// Needs GTK, so the GUI test runs it.
    pub fn rows_keep_their_slots_until_moved() {
        let landing = Landing::new();
        let saves = Rc::new(RefCell::new(Vec::<Vec<String>>::new()));
        let project = PathBuf::from("/project");
        landing.load_order(
            HashMap::from([(project.clone(), vec!["b".into(), "hidden".into()])]),
            clone!(@strong saves => move |_, list| saves.borrow_mut().push(list.to_vec())),
        );
        let row = |name: &str| sidebar_row("session", &Button::with_label(name), &[]);
        let shown = || {
            let groups = landing.sessions.borrow();
            groups[&project]
                .rows
                .children()
                .iter()
                .map(|row| {
                    let row = row.downcast_ref::<Box>().unwrap();
                    let open = row.children()[0].clone().downcast::<Button>().unwrap();
                    open.label().unwrap().to_string()
                })
                .collect::<Vec<_>>()
        };
        let last = || saves.borrow().last().cloned().unwrap_or_default();
        let a = row("a");
        landing.add_session(&project, &a, Some("a"), false);
        assert_eq!(last(), ["b", "hidden", "a"]);
        landing.add_session(&project, &row("b"), Some("b"), true);
        let c = row("c");
        landing.add_session(&project, &c, Some("c"), true);
        let shell = row("shell");
        landing.add_session(&project, &shell, None, true);
        assert_eq!(shown(), ["shell", "c", "b", "a"]);
        assert_eq!(last(), ["c", "b", "hidden", "a"]);

        // A chat that swaps its row, such as a saved chat opening, keeps its slot.
        let saved = saves.borrow().len();
        let old = landing.sessions.borrow()[&project].rows.children()[2].clone();
        landing.remove_session(&project, old.downcast_ref().unwrap(), &[]);
        let b = row("b open");
        landing.add_session(&project, &b, Some("b"), true);
        assert_eq!(shown(), ["shell", "c", "b open", "a"]);
        assert_eq!(saves.borrow().len(), saved);

        let up = landing.reorder(&a);
        assert!(up(-1, false));
        assert!(!up(1, false));
        assert!(!landing.reorder(&shell)(-1, false));
        assert!(up(-2, true));
        assert_eq!(shown(), ["shell", "a", "c", "b open"]);
        assert_eq!(last(), ["a", "c", "hidden", "b"]);

        assert!(landing.order.drop_on(&b, &shell, false));
        assert_eq!(shown(), ["b open", "shell", "a", "c"]);
        assert_eq!(last(), ["b", "a", "hidden", "c"]);
        assert!(landing.order.drop_on(&b, &c, true));
        assert_eq!(shown(), ["shell", "a", "c", "b open"]);
        assert!(!landing.order.drop_on(&b, &b, true));

        let other = PathBuf::from("/other");
        let elsewhere = row("elsewhere");
        landing.add_session(&other, &elsewhere, Some("x"), true);
        assert!(!landing.order.drop_on(&elsewhere, &a, false));
        assert_eq!(shown(), ["shell", "a", "c", "b open"]);
    }
}
