mod agents;
mod archive;
mod branches;
mod capture;
mod chats;
mod clamp;
mod credentials;
mod dialogs;
mod explorer;
mod git;
mod history;
mod icons;
mod landing;
mod memory;
mod modal;
mod modes;
mod picker;
mod preferences;
mod profile;
mod projects;
mod repo;
mod runtime;
mod settings;
mod skills;
mod sqlite;
mod terminal;
mod theme;
mod tools;
mod traces;
mod transitions;
mod view;
mod workspace;

#[cfg(test)]
mod tests;

use crate::view::Describe;
use capture::{Capture, Recorder};
use gtk::{
    Orientation::{Horizontal, Vertical},
    gdk,
    glib::{self, Propagation, clone},
    prelude::*,
};
use profile::{Agent, Launch, Profile};
use std::{
    cell::{Cell, RefCell},
    path::{Path, PathBuf},
    rc::Rc,
};
use terminal::Terminal;
use theme::Theme;
use view::{View, clipped, label, styled};

struct Session {
    id: usize,
    folder: PathBuf,
    title: String,
    row: gtk::Box,
    page: gtk::Box,
    terminal: Terminal,
    live: Rc<Cell<bool>>,
    recorder: Option<Recorder>,
}

struct App {
    ui: View,
    theme: Cell<Theme>,
    appearance: Cell<theme::Appearance>,
    system_theme: Cell<Theme>,
    config: PathBuf,
    data: PathBuf,
    folder: RefCell<Option<PathBuf>>,
    project_links: RefCell<Vec<(PathBuf, landing::ProjectLink)>>,
    agents: RefCell<Vec<Agent>>,
    sessions: RefCell<Vec<Session>>,
    chats: RefCell<std::collections::HashMap<String, Rc<chats::Chat>>>,
    saved_rows: RefCell<std::collections::HashMap<String, gtk::Box>>,
    sequence: Cell<usize>,
    /// Projects that are Git repositories, which have a Git page.
    git_projects: RefCell<std::collections::HashSet<PathBuf>>,
    /// Each Git project's linked worktrees shown under it in the sidebar.
    worktrees: RefCell<std::collections::HashMap<PathBuf, Vec<PathBuf>>>,
    /// The Git page last opened.
    repo: RefCell<Option<Rc<repo::Page>>>,
}

fn folder_name(folder: &Path) -> String {
    folder
        .file_name()
        .unwrap_or(folder.as_os_str())
        .to_string_lossy()
        .into_owned()
}

fn display_path(path: &Path) -> String {
    path.strip_prefix(glib::home_dir())
        .map(|p| Path::new("~").join(p))
        .unwrap_or_else(|_| path.to_owned())
        .to_string_lossy()
        .into_owned()
}

fn highlight(widget: &impl IsA<gtk::Widget>, active: bool) {
    let context = widget.style_context();
    if active {
        context.add_class("selected");
    } else {
        context.remove_class("selected");
    }
}

impl App {
    fn new(config: PathBuf, data: PathBuf) -> Rc<Self> {
        transitions::Motion::load(&config).apply();
        let system = Theme::system();
        let preference = theme::Appearance::load(&config);
        let app = Rc::new(Self {
            ui: View::new(&data),
            theme: Cell::new(preference.resolve(system)),
            appearance: Cell::new(preference),
            system_theme: Cell::new(system),
            agents: RefCell::new(Agent::load(&config).unwrap_or_default()),
            config,
            data,
            folder: RefCell::new(None),
            project_links: RefCell::new(Vec::new()),
            sessions: RefCell::new(Vec::new()),
            chats: Default::default(),
            saved_rows: Default::default(),
            sequence: Cell::new(0),
            git_projects: Default::default(),
            worktrees: Default::default(),
            repo: Default::default(),
        });
        app.ui.set_theme(app.theme.get());
        Self::connect(&app);
        app.ui.window.show_all();
        app.ui.landing.reset(true);
        app.refresh_projects();
        app.load_order();
        app.load_saved_chats();
        app.import_traces();
        app.go_home();
        app
    }

    /// Lets the sidebar be dragged wider than its narrowest width and keeps
    /// the width you choose.
    fn connect_sidebar_resize(app: &Rc<Self>) {
        let ui = &app.ui;
        let file = app.config.join("sidebar");
        if let Some(width) = std::fs::read_to_string(&file)
            .ok()
            .and_then(|w| w.trim().parse().ok())
        {
            ui.set_sidebar_width(width);
        }
        let handle = &ui.sidebar_handle;
        // The handle draws into the sidebar's window, so the resize cursor
        // goes on that window only while the pointer is over the handle or
        // dragging it.
        let over = Rc::new(Cell::new(false));
        let dragging = Rc::new(Cell::new(false));
        let cursor = |handle: &gtk::EventBox, resize: bool| {
            if let Some(window) = handle.window() {
                let shape = resize
                    .then(|| gdk::Cursor::from_name(&handle.display(), "col-resize"))
                    .flatten();
                window.set_cursor(shape.as_ref());
            }
        };
        handle.add_events(gdk::EventMask::ENTER_NOTIFY_MASK | gdk::EventMask::LEAVE_NOTIFY_MASK);
        handle.connect_enter_notify_event(clone!(@strong over => move |handle, _| {
            over.set(true);
            cursor(handle, true);
            Propagation::Proceed
        }));
        handle.connect_leave_notify_event(
            clone!(@strong over, @strong dragging => move |handle, _| {
                over.set(false);
                if !dragging.get() {
                    cursor(handle, false);
                }
                Propagation::Proceed
            }),
        );
        // GestureDrag measures from the handle, which moves with the edge it
        // drags, so each step would undo part of the last. The pointer's
        // place on the screen doesn't move with it.
        let pointer = |gesture: &gtk::GestureDrag| {
            gesture
                .last_event(gesture.current_sequence().as_ref())
                .and_then(|event| event.root_coords())
                .map(|(x, _)| x)
        };
        let drag = gtk::GestureDrag::new(handle);
        // The width and the pointer's screen position when the drag began.
        let start = Rc::new(Cell::new((0, 0.)));
        let width_at = move |gesture: &gtk::GestureDrag, (width, x): (i32, f64)| {
            pointer(gesture).map(|now| width + (now - x).round() as i32)
        };
        drag.connect_drag_begin(
            clone!(@weak app, @strong start, @strong dragging => move |gesture, _, _| {
                dragging.set(true);
                start.set((app.ui.sidebar_width(), pointer(gesture).unwrap_or_default()));
            }),
        );
        drag.connect_drag_update(clone!(@weak app, @strong start => move |gesture, _, _| {
            if let Some(width) = width_at(gesture, start.get()) {
                app.ui.set_sidebar_width(width);
            }
        }));
        let save = Rc::new(move |width: i32| {
            if let Err(e) = std::fs::create_dir_all(file.parent().unwrap())
                .and_then(|_| std::fs::write(&file, format!("{width}\n")))
            {
                eprintln!("Could not save the sidebar width ({e})");
            }
        });
        drag.connect_drag_end(
            clone!(@weak app, @strong save, @strong start => move |gesture, _, _| {
                dragging.set(false);
                let width = width_at(gesture, start.get()).unwrap_or_else(|| app.ui.sidebar_width());
                save(app.ui.set_sidebar_width(width));
                if !over.get()
                    && let Some(handle) = gesture.widget().and_downcast::<gtk::EventBox>()
                {
                    cursor(&handle, false);
                }
            }),
        );
        let press = gtk::GestureMultiPress::new(handle);
        press.connect_pressed(clone!(@weak app, @strong save => move |_, presses, _, _| {
            if presses == 2 {
                save(app.ui.set_sidebar_width(view::SIDEBAR_MIN));
            }
        }));
        // The gestures last as long as the handle.
        handle.connect_destroy(move |_| {
            let _ = (&drag, &press);
        });
        // A narrower window can't keep a sidebar wider than it has room for.
        // The check waits until GTK has finished laying the window out.
        let pending = Rc::new(Cell::new(false));
        ui.window
            .connect_size_allocate(clone!(@weak app => move |_, _| {
                if pending.replace(true) {
                    return;
                }
                glib::idle_add_local_once(clone!(@weak app, @strong pending => move || {
                    pending.set(false);
                    let width = app.ui.sidebar_width();
                    if width > app.ui.sidebar_max() {
                        app.ui.set_sidebar_width(width);
                    }
                }));
            }));
    }

    fn connect(app: &Rc<Self>) {
        let ui = &app.ui;
        Self::connect_general(app);
        Self::connect_sidebar_resize(app);
        ui.project_open
            .connect_clicked(clone!(@weak app => move |button| {
                let folder = app.folder.borrow().clone();
                if let Some(path) = folder {
                    app.project_menu(button, &path);
                }
            }));
        Self::connect_settings_sections(app);
        ui.orchestrator
            .connect_clicked(clone!(@weak app=>move |_| app.open_main()));
        ui.setup_profile
            .connect_clicked(clone!(@weak app => move |button| {
                if app.has_managed_profile() {
                    app.profile_menu(button, None);
                } else {
                    app.create_profile();
                }
            }));
        ui.toggle.connect_clicked(clone!(@weak app => move |_| {
            let show = !app.ui.sidebar.reveals_child();
            app.ui.sidebar.set_reveal_child(show);
            app.ui.brand.set_reveal_child(show);
        }));
        ui.archive_button
            .connect_clicked(clone!(@weak app => move |_| app.show_archive()));
        for button in [&ui.landing.add, &ui.landing.quick_add] {
            button.connect_clicked(clone!(@weak app => move |_| app.choose()));
        }
        let settings = &ui.settings;
        Self::connect_profiles(app);
        ui.preferences.set_focus_on_click(false);
        ui.preferences
            .connect_clicked(clone!(@weak app => move |_| app.open_settings(false)));
        settings
            .close
            .connect_clicked(clone!(@weak app => move |_| app.close_settings()));
        settings.modal.connect_dismiss(clone!(@weak app => move || {
            let settings = &app.ui.settings;
            if settings.modal.is_open() && settings.profiles.page.is_sensitive()
                && settings.workspace.draft.can_dismiss(&app.ui.window) {
                app.close_settings();
            }
        }));
        ui.shell
            .connect_clicked(clone!(@weak app => move |_| app.open_shell()));
        ui.window.connect_key_press_event(
            clone!(@weak app => @default-return Propagation::Proceed, move |_, event| {
                app.key_press(event.keyval(), event.state())
            }),
        );
        ui.window.connect_delete_event(
            clone!(@weak app => @default-return Propagation::Proceed, move |window,_| {
                if let Some(dialog) = modal::active_dialog(window) {
                    modal::dismiss_dialog(&dialog);
                    return Propagation::Stop;
                }
                let running = app.sessions.borrow().iter().any(|s| s.live.get())||app.chats.borrow().values().any(|c|c.busy());
                if running && !app.confirm("End all running sessions and quit ryn? Saved chats will stay under their projects. Unsent drafts and terminal output will be lost.","Quit ryn") {
                    return Propagation::Stop;
                }
                Propagation::Proceed
            }),
        );
    }

    fn key_press(
        self: &Rc<Self>,
        key: gdk::keys::Key,
        modifiers: gdk::ModifierType,
    ) -> Propagation {
        if let Some(dialog) = modal::active_dialog(&self.ui.window) {
            if key == gdk::keys::constants::Escape {
                modal::dismiss_dialog(&dialog);
                return Propagation::Stop;
            }
            return Propagation::Proceed;
        }
        let shortcut = key == gdk::keys::constants::comma
            && modifiers.contains(gdk::ModifierType::CONTROL_MASK);
        if self.ui.settings.modal.is_open() {
            if key == gdk::keys::constants::Escape || shortcut {
                self.close_settings();
                return Propagation::Stop;
            }
            return Propagation::Proceed;
        }
        if shortcut {
            self.open_settings(false);
            return Propagation::Stop;
        }
        if !modifiers.contains(gdk::ModifierType::CONTROL_MASK | gdk::ModifierType::SHIFT_MASK) {
            return Propagation::Proceed;
        }
        match key {
            gdk::keys::constants::H => self.go_home(),
            gdk::keys::constants::Y => self.show_archive(),
            gdk::keys::constants::O => self.choose(),
            gdk::keys::constants::N => {
                let folder = self.folder.borrow().clone();
                if let Some(path) = folder.filter(|path| self.registered(path)) {
                    self.project_menu(&self.ui.project_open, &path);
                } else {
                    self.go_home();
                }
            }
            gdk::keys::constants::T => self.open_shell(),
            gdk::keys::constants::G => {
                let folder = self.folder.borrow().clone();
                match folder.filter(|path| self.git_project(path).is_some()) {
                    Some(path) => self.open_repo(&path),
                    None => self.go_home(),
                }
            }
            gdk::keys::constants::W => {
                let id = self
                    .sessions
                    .borrow()
                    .iter()
                    .find(|s| self.ui.pages.visible_child().as_ref() == Some(s.page.upcast_ref()))
                    .map(|s| s.id);
                if let Some(id) = id {
                    self.close(id);
                } else {
                    let active = self
                        .chats
                        .borrow()
                        .values()
                        .find(|c| {
                            c.folder.is_some()
                                && self.ui.pages.visible_child().as_ref()
                                    == Some(c.page.upcast_ref())
                        })
                        .cloned();
                    if let Some(chat) = active {
                        self.end_chat(&chat);
                    }
                }
            }
            _ => return Propagation::Proceed,
        }
        Propagation::Stop
    }

    fn confirm(&self, message: &str, action: &str) -> bool {
        dialogs::confirm(&self.ui.window, message, action)
    }

    fn error(&self, message: &str) {
        dialogs::error(&self.ui.window, message)
    }

    fn choose(self: &Rc<Self>) {
        if let Some(path) = picker::choose(
            &self.ui.window,
            "Add project",
            "Add project",
            picker::Mode::Folder,
            None,
        ) {
            self.add_project(&path);
        }
    }

    fn add_project(self: &Rc<Self>, folder: &Path) {
        match projects::add(&self.config, folder) {
            Ok(path) => {
                self.refresh_projects();
                self.focus_project(&path);
            }
            Err(error) => self.error(&format!("Could not add {} ({error})", folder.display())),
        }
    }

    fn remove_project(self: &Rc<Self>, folder: &Path) {
        if let Err(error) = projects::remove(&self.config, folder) {
            self.error(&format!("Could not remove project ({error})"));
            return;
        }
        self.refresh_projects();
        self.go_home();
    }

    fn refresh_projects(self: &Rc<Self>) {
        let paths = match projects::load(&self.config) {
            Ok(projects) => projects,
            Err(error) => {
                self.error(&format!("Could not read saved projects ({error})"));
                return;
            }
        };
        let landing = &self.ui.landing;
        landing.reset(paths.is_empty());
        let mut links = self.project_links.borrow_mut();
        links.clear();
        let app = self;
        for path in paths {
            let link = landing.append(&path);
            for button in [&link.new_chat, &link.home_new_chat] {
                button.connect_clicked(
                    clone!(@weak app, @strong path => move |button| app.project_menu(button, &path)),
                );
            }
            for button in [&link.git, &link.home_git] {
                button.connect_clicked(
                    clone!(@weak app, @strong path => move |_| app.open_repo(&path)),
                );
            }
            let folder = &link.folder;
            link.home_folder
                .connect_clicked(clone!(@weak app, @weak folder => move |_| {
                    if !app.ui.sidebar.reveals_child() {
                        app.ui.toggle.emit_clicked();
                    }
                    folder.emit_clicked();
                }));
            for button in [&link.folder, &link.home_folder] {
                button.connect_button_press_event(
                    clone!(@weak app, @strong path => @default-return Propagation::Proceed, move |button, event| {
                        if event.button() == 3 {
                            app.project_menu(button, &path);
                            return Propagation::Stop;
                        }
                        Propagation::Proceed
                    }),
                );
            }
            link.remove.connect_clicked(clone!(@weak app, @strong path => move |_| {
                let message = format!("Remove {} from ryn? Your files and sessions will stay intact.", path.display());
                if app.confirm(&message, "Remove") {
                    app.remove_project(&path);
                }
            }));
            links.push((path, link));
        }
        landing.arrange(&links);
        drop(links);
        self.scan_worktrees();
    }

    /// Loads the saved sidebar order and keeps it saved as rows move.
    fn load_order(&self) {
        let lists = match history::History::open(&self.data).and_then(|db| db.order()) {
            Ok(lists) => lists,
            Err(error) => {
                self.error(&format!("Could not read the sidebar order ({error})"));
                Default::default()
            }
        };
        let data = self.data.clone();
        self.ui.landing.load_order(lists, move |project, chats| {
            if let Err(error) = history::History::open(&data)
                .and_then(|db| db.set_order(&project.to_string_lossy(), chats))
            {
                eprintln!("Could not save the sidebar order ({error})");
            }
        });
    }

    /// Whether `folder` is a project on Home or a linked worktree of one.
    fn registered(&self, folder: &Path) -> bool {
        let project = git::project_of(folder);
        self.project_links
            .borrow()
            .iter()
            .any(|(path, _)| *path == project)
    }

    fn focus_project(&self, path: &Path) {
        self.ui.landing.expand(path);
        if self.ui.landing.page.is_child_visible()
            && let Some((_, link)) = self.project_links.borrow().iter().find(|(p, _)| p == path)
        {
            link.home_new_chat.grab_focus();
        }
    }

    fn create_profile(self: &Rc<Self>) {
        self.open_settings(true);
        if self.ui.settings.profiles.add.is_sensitive() {
            self.edit_agent(None);
        }
    }

    fn go_home(&self) {
        self.folder.replace(None);
        self.update_navigation(None);
        self.ui.page_title.set_text("Home");
        self.ui.pages.set_visible_child(&self.ui.landing.page);
        self.ui.landing.add.grab_focus();
    }

    fn open_settings(self: &Rc<Self>, profiles: bool) {
        if profiles {
            self.settings_page(preferences::Section::Profiles, "");
            self.ui.settings.open(&self.ui.window, true);
        } else {
            self.open_workspace_settings(preferences::Section::Orchestrator, "");
        }
    }

    fn open_workspace_settings(self: &Rc<Self>, section: preferences::Section, target: &str) {
        self.settings_page(section, target);
        self.ui.settings.open(&self.ui.window, false);
    }

    fn close_settings(self: &Rc<Self>) {
        if !self.ui.settings.profiles.page.is_sensitive() {
            return;
        }
        self.ui.settings.modal.close();
        self.ui.settings.workspace.draft.clear();
        self.ui.settings.profiles.cancel_edit();
        self.ui.settings.profiles.clear_login();
        if self.ui.pages.visible_child().as_ref() == Some(self.ui.main_setup.upcast_ref()) {
            self.open_main();
        }
    }

    fn update_navigation(&self, session: Option<&Session>) {
        let ui = &self.ui;
        let sessions = self.sessions.borrow();
        highlight(&ui.orchestrator, false);
        for row in self.saved_rows.borrow().values() {
            highlight(row, false);
        }
        for c in self.chats.borrow().values() {
            highlight(&c.row, false);
        }
        for s in sessions.iter() {
            highlight(&s.row, session.is_some_and(|active| active.id == s.id));
        }
        if let Some(s) = session {
            self.folder.replace(Some(s.folder.clone()));
        } else if self
            .folder
            .borrow()
            .as_ref()
            .is_some_and(|path| !self.registered(path))
        {
            self.folder.replace(None);
        }
        let active = self.folder.borrow();
        let project = active.as_ref().is_some_and(|path| self.registered(path));
        ui.shell.set_visible(project);
        ui.project_crumb.set_visible(active.is_some());
        highlight(&ui.archive_button, false);
        let Some(folder) = active.as_ref() else {
            ui.folder_name.set_text("");
            return;
        };
        self.ui.landing.expand(folder);
        match git::owner(folder) {
            Some(project) => ui.folder_name.set_text(&format!(
                "{} · {}",
                folder_name(&project),
                folder_name(folder)
            )),
            None => ui.folder_name.set_text(&folder_name(folder)),
        }
        ui.project_open.describe(Some(&format!(
            "{}\nOpen a terminal, start a chat or see the project’s options",
            folder.to_string_lossy()
        )));
    }

    fn show_session(&self, id: usize) {
        let sessions = self.sessions.borrow();
        let Some(session) = sessions.iter().find(|s| s.id == id) else {
            return;
        };
        self.update_navigation(Some(session));
        self.ui.pages.set_visible_child(&session.page);
        self.ui.page_title.set_text(&session.title);
        session.terminal.widget().grab_focus();
    }

    fn rename_terminal(&self, id: usize, title: &str) -> Result<(), String> {
        let mut sessions = self.sessions.borrow_mut();
        let session = sessions
            .iter_mut()
            .find(|s| s.id == id)
            .ok_or("Session closed.")?;
        if let Some(recorder) = &session.recorder {
            recorder.rename(&history::History::open(&self.data)?, title)?;
        }
        session.title = title.into();
        if self.ui.pages.visible_child().as_ref() == Some(session.page.upcast_ref()) {
            self.ui.page_title.set_text(title);
        }
        Ok(())
    }

    fn archive_terminal(self: &Rc<Self>, id: usize, title: &str) {
        if dialogs::archive_chat(
            &self.ui.window,
            &format!(
                "End {title} and archive its saved messages? Unsaved terminal output will be lost."
            ),
        ) {
            self.remove_session(id, true);
        }
    }

    fn close(self: &Rc<Self>, id: usize) {
        let prompt = self
            .sessions
            .borrow()
            .iter()
            .find(|s| s.id == id && s.live.get())
            .map(|s| {
                let detail = if s.recorder.is_some() {
                    "Saved messages will stay under the project."
                } else {
                    "Terminal output will be lost."
                };
                format!("Stop {} in {}?\n{detail}", s.title, folder_name(&s.folder))
            });
        if let Some(message) = prompt
            && !self.confirm(&message, "End session")
        {
            return;
        }
        self.remove_session(id, false);
    }

    fn remove_session(self: &Rc<Self>, id: usize, archive: bool) {
        let mut sessions = self.sessions.borrow_mut();
        let Some(index) = sessions.iter().position(|s| s.id == id) else {
            return;
        };
        let session = sessions.remove(index);
        let active = self.ui.pages.visible_child().as_ref() == Some(session.page.upcast_ref());
        self.ui
            .landing
            .remove_session(&session.folder, &session.row, &self.project_links.borrow());
        self.ui.pages.remove(&session.page);
        let next = sessions
            .get(index)
            .or_else(|| sessions.last())
            .map(|s| s.id);
        drop(sessions);
        let recording = session.recorder.as_ref().map(|r| r.id.clone());
        drop(session);
        if let Some(chat) = recording {
            if archive
                && let Err(e) = history::History::open(&self.data).and_then(|db| {
                    if !db.recent(&chat, i64::MAX, 1)?.is_empty() {
                        db.set_archived(&chat, true)?;
                    }
                    Ok(())
                })
            {
                self.error(&format!("Could not archive chat ({e})"));
            }
            self.load_saved_chats();
        }
        if self.ui.pages.visible_child().as_ref() == Some(self.ui.archive.upcast_ref()) {
            self.show_archive();
        } else if active {
            if let Some(next) = next {
                self.show_session(next);
            } else {
                self.go_home();
            }
        }
    }

    fn project_menu(self: &Rc<Self>, anchor: &impl IsA<gtk::Widget>, path: &Path) {
        let w = match workspace::Workspace::load(&self.config) {
            Ok(w) => w,
            Err(e) => return self.error(&e),
        };
        let menu = dialogs::Choices::new(anchor);
        let agents = self.agents.borrow();
        let app = self;
        let folder = path.to_path_buf();
        menu.add(icons::Icon::Shell, "Open terminal")
            .connect_clicked(clone!(@weak app, @strong folder => move |_| {
                app.launch(&folder, Profile::Shell.into());
            }));
        let add_chat = |agent: Agent, title: &str| {
            let item = menu.option(icons::agent(agent.kind, 16), title, false);
            item.connect_clicked(clone!(@weak app, @strong folder => move |_| {
                app.launch(&folder, agent.clone());
            }));
        };
        if let Ok(default) = w.resolve(&agents, Some(path), "", "")
            && agents
                .iter()
                .any(|agent| agent.id == default.id && agent.options.model != default.options.model)
        {
            let title = format!(
                "Project default · {} ({})",
                default.name, default.options.model
            );
            add_chat(default, &title);
        }
        for agent in agents.iter() {
            if let Ok(selected) = w.resolve(&agents, Some(path), &agent.id, "") {
                add_chat(selected, &agent.name);
            }
        }
        if agents.is_empty() {
            menu.add(icons::Icon::Plus, "Add profile…")
                .connect_clicked(clone!(@weak app => move |_| app.create_profile()));
        }
        if self.git_project(path).is_some() {
            menu.add(icons::Icon::Branch, "Worktrees and history")
                .connect_clicked(
                    clone!(@weak app, @strong folder => move |_| app.open_repo(&folder)),
                );
        }
        let project = git::project_of(path);
        menu.add(icons::Icon::Settings, "Project defaults…")
            .connect_clicked(clone!(@weak app => move |_| {
                app.open_workspace_settings(preferences::Section::Projects, &project.to_string_lossy());
            }));
        menu.open();
    }

    fn open_shell(self: &Rc<Self>) {
        let folder = self.folder.borrow().clone();
        if let Some(path) = folder {
            self.launch(&path, Profile::Shell.into());
        }
    }

    fn launch(self: &Rc<Self>, path: &Path, profile: Agent) {
        if !self.registered(path) {
            return;
        }
        if !path.is_dir() {
            self.error(&format!(
                "Cannot find {}. Check the folder or remove it from Home.",
                path.display()
            ));
            return;
        }
        if profile.kind == Profile::Native
            || (profile.options.managed && matches!(profile.kind, Profile::Claude | Profile::Codex))
        {
            match self.managed(&workspace::uuid(), Some(path.to_owned()), profile, false) {
                Ok(chat) => self.focus_chat(&chat),
                Err(e) => self.error(&e),
            }
            return;
        }
        self.launch_terminal(profile, path.to_owned(), None);
    }

    fn launch_terminal(
        self: &Rc<Self>,
        profile: Agent,
        folder: PathBuf,
        resume: Option<(String, String)>,
    ) {
        let restoring = resume.as_ref().map(|(id, _)| id.clone());
        let instructions = if matches!(profile.kind, Profile::Claude | Profile::Codex) {
            match workspace::Workspace::load(&self.config) {
                Ok(w) => w.instructions(&profile, Some(&folder)),
                Err(e) => return self.error(&e),
            }
        } else {
            String::new()
        };
        self.folder.replace(Some(folder.clone()));
        self.update_navigation(None);
        let loading = transitions::busy("Launching…");
        self.ui.pages.add(&loading);
        loading.show_all();
        self.ui.page_title.set_text(&profile.name);
        self.ui.pages.set_visible_child(&loading);
        let weak = Rc::downgrade(self);
        glib::MainContext::default().spawn_local(async move {
            let result = gtk::gio::spawn_blocking(move || {
                let launch = profile.prepare(&folder).and_then(|mut launch| {
                    runtime::cli::terminal(&mut launch, &profile, &instructions);
                    let capture = Capture::prepare(&profile, &folder, &mut launch, resume)?;
                    Ok((launch, capture))
                });
                (profile, folder, launch)
            })
            .await;
            let Some(app) = weak.upgrade() else { return };
            if app.ui.pages.visible_child().as_ref() == Some(loading.upcast_ref()) {
                match result {
                    Ok((profile, folder, Ok((launch, capture)))) if app.registered(&folder) => {
                        if let Some(id) = restoring {
                            if let Err(e) = history::History::open(&app.data)
                                .and_then(|db| db.set_archived(&id, false))
                            {
                                app.go_home();
                                app.ui.pages.remove(&loading);
                                return app.error(&e);
                            }
                            app.remove_saved_row(&id, &folder);
                        }
                        app.open_session(profile, folder, launch, capture)
                    }
                    Ok((_, _, Err(error))) => {
                        if let Some(id) = restoring {
                            if app.saved_rows.borrow().contains_key(&id) {
                                app.go_home();
                            } else {
                                app.show_archive();
                            }
                            dialogs::restore_error(&app.ui.window, &error);
                        } else {
                            app.go_home();
                            app.error(&error);
                        }
                    }
                    Err(_) => {
                        app.go_home();
                        app.error("Could not prepare the session.");
                    }
                    _ => app.go_home(),
                }
            }
            app.ui.pages.remove(&loading);
        });
    }

    fn open_session(
        self: &Rc<Self>,
        profile: Agent,
        folder: PathBuf,
        launch: Launch,
        capture: Option<Capture>,
    ) {
        let id = self.sequence.get() + 1;
        self.sequence.set(id);
        let mut title = format!("{} #{}", profile.name, id);
        let dot = label("●", "live");
        let pending = transitions::busy("");
        let state = gtk::Box::new(Horizontal, 0);
        state.add(&pending);
        state.add(&dot);
        let (row, open, caption) = view::session_row(profile.kind, &title, &state);
        let app = self;
        open.connect_clicked(clone!(@weak app => move |_|app.show_session(id)));
        let recorded = capture.is_some();
        dialogs::session_menu(
            &open,
            &caption,
            recorded,
            clone!(@weak app => @default-return Err("Session closed.".into()), move |name| app.rename_terminal(id, name)),
            clone!(@weak app, @weak caption => move || {
                if recorded {
                    app.archive_terminal(id, &caption.text());
                } else {
                    app.close(id);
                }
            }),
            self.ui.landing.reorder(&row),
        );
        let page = styled(gtk::Box::new(Vertical, 8), "page");
        let terminal = Terminal::new(self.theme.get());
        let scroll = gtk::ScrolledWindow::new(gtk::Adjustment::NONE, gtk::Adjustment::NONE);
        scroll.set_policy(gtk::PolicyType::Never, gtk::PolicyType::Automatic);
        scroll.add(terminal.widget());
        page.pack_start(&scroll, true, true, 0);
        let recorder = capture.map(|source| {
            let (recorder, updates) = Recorder::start(source, self.data.clone());
            let state = clipped("Waiting for messages", "ended");
            page.add(&state);
            glib::timeout_add_local(std::time::Duration::from_millis(300), clone!(@weak state => @default-return glib::ControlFlow::Break, move || {
                loop {
                    match updates.try_recv() {
                        Ok(text) => {
                            state.set_text(&text);
                            state.describe(Some(&text));
                        },
                        Err(std::sync::mpsc::TryRecvError::Empty) => return glib::ControlFlow::Continue,
                        Err(std::sync::mpsc::TryRecvError::Disconnected) => return glib::ControlFlow::Break,
                    }
                }
            }));
            recorder
        });
        if let Some(recorder) = &recorder
            && let Ok(Some(name)) =
                history::History::open(&self.data).and_then(|db| db.title(&recorder.id))
        {
            title = name;
            caption.set_text(&title);
        }
        let key = recorder.as_ref().map(|r| r.id.clone());
        self.ui
            .landing
            .add_session(&folder, &row, key.as_deref(), true);
        let status = clipped("", "ended");
        status.set_no_show_all(true);
        page.add(&status);
        self.ui.pages.add(&page);
        page.show_all();
        dot.hide();
        transitions::enter(&row);
        let started = dot.clone();
        let loading = pending.clone();
        let live = Rc::new(Cell::new(true));
        let running = live.clone();
        let start = recorder.as_ref().map(|r| r.control.clone());
        let finish = start.clone();
        terminal.spawn(
            &folder,
            launch,
            move |pid| {
                loading.hide();
                started.show();
                if let Some(start) = start {
                    let _ = start.send(Some(pid));
                }
            },
            move |message| {
                pending.hide();
                dot.show();
                if let Some(finish) = &finish {
                    let _ = finish.send(None);
                }
                running.set(false);
                dot.style_context().remove_class("live");
                dot.style_context().add_class("inactive");
                status.set_text(&message);
                status.describe(Some(&message));
                status.show();
            },
        );
        self.sessions.borrow_mut().push(Session {
            id,
            folder,
            title,
            row,
            page,
            terminal,
            live,
            recorder,
        });
        self.show_session(id);
    }
}

fn main() {
    if std::env::args_os().nth(1).as_deref() == Some(std::ffi::OsStr::new("mcp"))
        && let Some(socket) = std::env::args_os().nth(2)
    {
        if let Err(e) = runtime::mcp::proxy(Path::new(&socket)) {
            eprintln!("MCP connection failed ({e})");
            std::process::exit(1)
        }
        return;
    }
    glib::set_application_name("ryn");
    glib::set_prgname(Some("ryn"));
    if gtk::init().is_err() {
        eprintln!("ryn requires a graphical desktop session.");
        std::process::exit(1);
    }
    // Chat text is selectable; keyboard focus shouldn't select a whole message.
    if let Some(settings) = gtk::Settings::default() {
        settings.set_gtk_label_select_on_focus(false);
    }
    let app = App::new(
        glib::user_config_dir().join("ryn"),
        glib::user_data_dir().join("ryn"),
    );
    if let Some(folder) = std::env::args_os().nth(1).map(PathBuf::from) {
        match folder.canonicalize() {
            Ok(path) if app.registered(&path) => app.focus_project(&path),
            Ok(path) if path.is_dir() => {
                if dialogs::add_project(&app.ui.window, &path) {
                    app.add_project(&path);
                }
            }
            _ => app.error(&format!("Choose an existing folder ({})", folder.display())),
        }
    }
    app.ui.window.connect_destroy(clone!(@weak app => move |_| {for c in app.chats.borrow().values(){c.stop()}gtk::main_quit()}));
    gtk::main();
}
