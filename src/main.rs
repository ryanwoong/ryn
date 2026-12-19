mod agents;
mod archive;
mod capture;
mod chats;
mod credentials;
mod dialogs;
mod explorer;
mod history;
mod icons;
mod landing;
mod memory;
mod modal;
mod picker;
mod preferences;
mod profile;
mod projects;
mod runtime;
mod settings;
mod skills;
mod sqlite;
mod terminal;
mod theme;
mod tools;
mod transitions;
mod view;
mod workspace;

#[cfg(test)]
mod tests;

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
    last_focus: Cell<i64>,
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
    sequence: Cell<usize>,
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
            sequence: Cell::new(0),
        });
        app.ui.set_theme(app.theme.get());
        Self::connect(&app);
        app.ui.set_profile(app.agents.borrow().first());
        app.ui.window.show_all();
        app.refresh_defaults();
        app.ui.landing.reset(true);
        app.refresh_projects();
        app.show(None);
        app
    }

    fn connect(app: &Rc<Self>) {
        let ui = &app.ui;
        Self::connect_general(app);
        Self::connect_settings_sections(app);
        ui.orchestrator
            .connect_clicked(clone!(@weak app=>move |_| app.open_main()));
        ui.setup_profile
            .connect_clicked(clone!(@weak app => move |button| {
                if app.has_managed_profile() {
                    app.profile_menu(button, None);
                } else {
                    app.open_settings(true);
                    if app.ui.settings.profiles.add.is_sensitive() {
                        app.edit_agent(None);
                    }
                }
            }));
        ui.toggle.connect_clicked(clone!(@weak app => move |_| {
            let show = !app.ui.sidebar.reveals_child();
            app.ui.sidebar.set_reveal_child(show);
            app.ui.brand.set_reveal_child(show);
        }));
        ui.archive_button
            .connect_clicked(clone!(@weak app => move |_| app.show_archive()));
        for button in [&ui.go_home, &ui.choose] {
            button.connect_clicked(clone!(@weak app => move |_| app.go_home()));
        }
        for button in [&ui.landing.add, &ui.landing.quick_add] {
            button.connect_clicked(clone!(@weak app => move |_| app.choose()));
        }
        let settings = &ui.settings;
        Self::connect_profiles(app);
        for (button, profiles) in [(&ui.preferences, false), (&ui.profile, true)] {
            button.set_focus_on_click(false);
            button.connect_clicked(clone!(@weak app => move |_| app.open_settings(profiles)));
        }
        settings
            .close
            .connect_clicked(clone!(@weak app => move |_| app.close_settings()));
        settings
            .modal
            .connect_dismiss(clone!(@weak app => move || app.close_settings()));
        ui.selector.connect(app, None);
        ui.start.connect_clicked(clone!(@weak app => move |_| {
            if !app.agents.borrow().is_empty() {
                match app.ui.selector.launch_agent(&app){
                    Ok(agent)=>app.launch(agent),
                    Err(error)=>app.error(&error)
                }
            } else {
                app.open_settings(true);
                if app.ui.settings.profiles.add.is_sensitive() {
                    app.edit_agent(None);
                }
            }
        }));
        ui.start_with.connect_clicked(clone!(@weak app => move |b| {
            if let Err(e) = app.launch_menu(b) {
                app.error(&e)
            }
        }));
        ui.shell
            .connect_clicked(clone!(@weak app => move |_| app.launch(Profile::Shell.into())));
        ui.window.connect_key_press_event(
            clone!(@weak app => @default-return Propagation::Proceed, move |_, event| {
                app.key_press(event.keyval(), event.state())
            }),
        );
        ui.window.connect_delete_event(
            clone!(@weak app => @default-return Propagation::Proceed, move |window,_| {
                if let Some(dialog) = modal::active_dialog(window) {
                    if dialog.is_sensitive() { dialog.hide(); }
                    return Propagation::Stop;
                }
                let running = app.sessions.borrow().iter().any(|s| s.live.get())||app.chats.borrow().values().any(|c|c.busy());
                if running && !app.confirm("End all running sessions and quit ryn? Saved project messages will be in Archive. Unsent drafts and terminal output will be lost.","Quit ryn") {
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
                if dialog.is_sensitive() {
                    dialog.hide();
                }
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
                    self.new_chat(&path);
                } else {
                    self.go_home();
                }
            }
            gdk::keys::constants::T => self.launch(Profile::Shell.into()),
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
                self.open_project(&path);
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
            let name = folder_name(&path);
            let link = landing.append(&name, &display_path(&path));
            for button in [&link.new_chat, &link.home_new_chat] {
                button.connect_clicked(
                    clone!(@weak app, @strong path => move |_| app.new_chat(&path)),
                );
            }
            for button in [&link.folder, &link.home_folder] {
                button.connect_clicked(
                    clone!(@weak app, @strong path => move |_| app.open_project(&path)),
                );
                button.connect_button_press_event(
                    clone!(@weak app, @strong path => @default-return Propagation::Proceed, move |_, event| {
                        if event.button() == 3 {
                            app.project_options(&path);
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
    }

    fn registered(&self, folder: &Path) -> bool {
        self.project_links
            .borrow()
            .iter()
            .any(|(path, _)| path == folder)
    }

    fn open_project(&self, path: &Path) {
        let chat = self
            .chats
            .borrow()
            .values()
            .filter(|c| c.folder.as_deref() == Some(path))
            .max_by_key(|c| c.last_focus.get())
            .cloned();
        let terminal = self
            .sessions
            .borrow()
            .iter()
            .filter(|s| s.folder == path)
            .map(|s| (s.last_focus.get(), s.id))
            .max();
        if let Some((time, id)) = terminal
            && chat.as_ref().is_none_or(|c| time > c.last_focus.get())
        {
            self.show(Some(id));
        } else if let Some(chat) = chat {
            self.focus_chat(&chat);
        } else {
            self.project_options(path);
        }
    }

    fn new_chat(self: &Rc<Self>, path: &Path) {
        if !path.is_dir() {
            self.error(&format!(
                "Cannot find {}. Check the folder or remove it from Home.",
                path.display()
            ));
            return;
        }
        match workspace::Workspace::load(&self.config)
            .and_then(|w| w.resolve(&self.agents.borrow(), Some(path), "", ""))
        {
            Ok(agent) => {
                self.folder.replace(Some(path.to_owned()));
                self.launch(agent);
            }
            Err(e) => {
                self.project_options(path);
                if !self.agents.borrow().is_empty() {
                    self.error(&e);
                }
            }
        }
    }

    fn project_options(&self, path: &Path) {
        self.folder.replace(Some(path.to_owned()));
        transitions::enter(&self.ui.composer);
        self.show(None);
    }

    fn go_home(&self) {
        self.folder.replace(None);
        self.show(None);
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
        highlight(&ui.go_home, active.is_none());
        for (path, link) in self.project_links.borrow().iter() {
            highlight(&link.row, active.as_ref() == Some(path));
        }
        let Some(folder) = active.as_ref() else {
            ui.folder_name.set_text("");
            ui.path.set_text("");
            return;
        };
        ui.folder_name.set_text(&folder_name(folder));
        ui.folder_name
            .set_tooltip_text(Some(&folder.to_string_lossy()));
        ui.path.set_text(&display_path(folder));
        ui.choose.set_tooltip_text(Some(&folder.to_string_lossy()));
    }

    fn show(&self, id: Option<usize>) {
        let sessions = self.sessions.borrow();
        let session = sessions.iter().find(|s| Some(s.id) == id);
        self.update_navigation(session);
        let ui = &self.ui;
        if let Some(s) = session {
            s.last_focus.set(glib::monotonic_time());
            ui.pages.set_visible_child(&s.page);
            ui.page_title.set_text(&s.title);
            s.terminal.widget().grab_focus();
        } else if self.folder.borrow().is_some() {
            self.refresh_defaults();
            ui.pages.set_visible_child(&ui.composer);
            ui.page_title.set_text("New chat");
            ui.start.grab_focus();
        } else {
            ui.page_title.set_text("Home");
            ui.pages.set_visible_child(&ui.landing.page);
            ui.landing.add.grab_focus();
        }
    }

    fn close(self: &Rc<Self>, id: usize) {
        let prompt = self
            .sessions
            .borrow()
            .iter()
            .find(|s| s.id == id && s.live.get())
            .map(|s| {
                (
                    format!("Stop {} in {}?", s.title, folder_name(&s.folder)),
                    s.recorder.as_ref().map(|r| r.id.clone()),
                )
            });
        if let Some((title, recording)) = prompt {
            let confirmed = if let Some(chat) = recording {
                let detail = match history::History::open(&self.data)
                    .and_then(|db| db.recent(&chat, i64::MAX, 1))
                {
                    Ok(rows) if !rows.is_empty() => {
                        "Saved messages will be in Archive. Restore requires the original CLI session."
                    }
                    Ok(_) => {
                        "No saved messages yet. If you end now, there may be nothing to archive."
                    }
                    Err(_) => {
                        "Ryn couldn’t verify the saved messages. You may lose this conversation."
                    }
                };
                dialogs::end_session(&self.ui.window, &format!("{title}\n{detail}"))
            } else {
                self.confirm(
                    &format!("{title}\nTerminal output won’t be archived and can’t be restored."),
                    "End session",
                )
            };
            if !confirmed {
                return;
            }
        }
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
        drop(session);
        if self.ui.pages.visible_child().as_ref() == Some(self.ui.archive.upcast_ref()) {
            self.show_archive();
        } else if active {
            if let Some(next) = next {
                self.show(Some(next));
            } else {
                self.go_home();
            }
        }
    }

    fn launch_menu(self: &Rc<Self>, b: &gtk::Button) -> workspace::Result<()> {
        let w = workspace::Workspace::load(&self.config)?;
        let folder = self
            .folder
            .borrow()
            .clone()
            .ok_or("Open a project first.")?;
        let menu = dialogs::Choices::new(b);
        let agents = self.agents.borrow();
        let app = self;
        for agent in agents.iter() {
            let Ok(selected) = w.resolve(&agents, Some(&folder), &agent.id, "") else {
                continue;
            };
            let item = menu.add(icons::Icon::Agents, &format!("Use {}", agent.name));
            item.connect_clicked(clone!(@weak app=>move |_| {
                app.ui.set_profile(Some(&selected));
                app.ui.selector.select_profile(&selected.id);
            }));
        }
        let project = menu.add(icons::Icon::Settings, "Project defaults…");
        project.connect_clicked(clone!(@weak app => move |_| {
            app.open_workspace_settings(preferences::Section::Projects, &folder.to_string_lossy());
        }));
        menu.open();
        Ok(())
    }

    fn launch(self: &Rc<Self>, profile: Agent) {
        let folder = self.folder.borrow().clone();
        let Some(folder) = folder.filter(|path| self.registered(path)) else {
            self.go_home();
            return;
        };
        if profile.kind == Profile::Native
            || (profile.options.managed && matches!(profile.kind, Profile::Claude | Profile::Codex))
        {
            match self.managed(&workspace::uuid(), Some(folder), profile, false) {
                Ok(chat) => self.focus_chat(&chat),
                Err(e) => {
                    self.show(None);
                    self.error(&e);
                }
            }
            return;
        }
        self.launch_terminal(profile, folder, None);
    }

    fn launch_terminal(
        self: &Rc<Self>,
        profile: Agent,
        folder: PathBuf,
        resume: Option<(String, String)>,
    ) {
        let restoring = resume.is_some();
        let instructions = if matches!(profile.kind, Profile::Claude | Profile::Codex) {
            match workspace::Workspace::load(&self.config) {
                Ok(w) => w.instructions(&profile, Some(&folder)),
                Err(e) => return self.error(&e),
            }
        } else {
            String::new()
        };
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
                        app.open_session(profile, folder, launch, capture)
                    }
                    Ok((_, folder, Err(error))) => {
                        if restoring {
                            app.show_archive();
                            dialogs::restore_error(&app.ui.window, &error);
                        } else {
                            app.project_options(&folder);
                            app.error(&error);
                        }
                    }
                    Err(_) => {
                        app.show(None);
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
        let title = format!("{} #{}", profile.name, id);
        let dot = label("●", "live");
        let pending = transitions::busy("");
        let state = gtk::Box::new(Horizontal, 0);
        state.add(&pending);
        state.add(&dot);
        let (row, open, close) = view::session_row(&profile, &title, &state);
        self.ui.landing.add_session(&folder, &row);
        let app = self;
        open.connect_clicked(clone!(@weak app => move |_|app.show(Some(id))));
        close.connect_clicked(clone!(@weak app => move |_|app.close(id)));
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
                            state.set_tooltip_text(Some(&text));
                        },
                        Err(std::sync::mpsc::TryRecvError::Empty) => return glib::ControlFlow::Continue,
                        Err(std::sync::mpsc::TryRecvError::Disconnected) => return glib::ControlFlow::Break,
                    }
                }
            }));
            recorder
        });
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
                status.set_tooltip_text(Some(&message));
                status.show();
            },
        );
        self.sessions.borrow_mut().push(Session {
            id,
            folder,
            title,
            last_focus: Cell::new(0),
            row,
            page,
            terminal,
            live,
            recorder,
        });
        self.show(Some(id));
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
    let app = App::new(
        glib::user_config_dir().join("ryn"),
        glib::user_data_dir().join("ryn"),
    );
    if let Some(folder) = std::env::args_os().nth(1).map(PathBuf::from) {
        match folder.canonicalize() {
            Ok(path) if app.registered(&path) => app.open_project(&path),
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
