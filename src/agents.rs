mod editor;
use crate::{
    App, Terminal, credentials, display_path,
    icons::{self, Icon, icon},
    profile::{Agent, Connection, Profile},
    transitions,
    view::{button, clipped, label, styled, tool},
};
use gtk::{
    Align, Box, Button, Label,
    Orientation::{Horizontal, Vertical},
    RadioButton, Stack, gio,
    glib::{self, clone},
    prelude::*,
};
use std::rc::Rc;

pub struct AgentPanel {
    pub page: Stack,
    pub add: Button,
    editor: glib::WeakRef<Box>,
    refresh: Button,
    rows: Box,
    error: Label,
    saved: Label,
}

fn action(text: &str) -> Button {
    button("db-action", &Label::new(Some(text)))
}

fn show_error(label: &Label, error: &str) {
    label.set_text(error);
    label.set_tooltip_text(Some(error));
    label.show();
}

impl AgentPanel {
    fn editor_height(window_height: i32) -> i32 {
        (window_height - 120).clamp(420, 588)
    }

    pub fn new() -> Self {
        let page = transitions::stack();
        page.set_homogeneous(false);
        let list = Box::new(Vertical, 0);
        let header = styled(Box::new(Horizontal, 10), "workspace-header");
        header.pack_start(&label("Agent profiles", "workspace-title"), true, true, 0);
        let saved = label("✓  Saved", "saved");
        saved.set_no_show_all(true);
        header.add(&saved);
        let refresh = tool(Icon::Refresh, "Check connections");
        header.add(&refresh);
        let content = Box::new(Horizontal, 7);
        content.add(&icon(Icon::Plus, 16));
        content.add(&label("Add profile", "start-label"));
        let add = button("start", &content);
        add.set_valign(Align::Center);
        header.add(&add);
        list.add(&header);
        let scroll = gtk::ScrolledWindow::new(gtk::Adjustment::NONE, gtk::Adjustment::NONE);
        scroll.set_policy(gtk::PolicyType::Automatic, gtk::PolicyType::Automatic);
        let form = styled(Box::new(Vertical, 14), "workspace-form");
        let detail = label(
            "A profile sets the model, instructions and tools for a chat. Several Ryn Native profiles can share one provider.",
            "muted",
        );
        detail.set_line_wrap(true);
        detail.set_max_width_chars(58);
        form.add(&detail);
        let rows = Box::new(Vertical, 8);
        form.add(&rows);
        scroll.add(&form);
        list.pack_start(&scroll, true, true, 0);
        let error = clipped("", "error");
        error.set_no_show_all(true);
        list.add(&error);
        page.add_named(&list, "list");
        Self {
            page,
            editor: Default::default(),
            add,
            refresh,
            rows,
            error,
            saved,
        }
    }

    pub fn cancel_edit(&self) {
        if let Some(editor) = self.editor.upgrade() {
            self.editor.set(None);
            editor.hide();
        }
    }

    fn set_busy(&self, busy: bool) {
        self.page.set_sensitive(!busy);
        if let Some(editor) = self.editor.upgrade() {
            editor.set_sensitive(!busy);
        }
    }

    pub fn clear_login(&self) {
        self.page.set_visible_child_name("list");
        if let Some(login) = self.page.child_by_name("login") {
            self.page.remove(&login);
        }
    }
}

pub(crate) fn choice(text: &str, shape: Option<Icon>, group: Option<&RadioButton>) -> RadioButton {
    let choice = styled(RadioButton::new(), "agent-choice");
    choice.set_mode(false);
    choice.join_group(group);
    let row = Box::new(Horizontal, 8);
    row.set_halign(Align::Center);
    if let Some(shape) = shape {
        row.add(&icon(shape, 18));
    }
    row.add(&Label::new(Some(text)));
    choice.add(&row);
    if let Some(accessible) = choice.accessible() {
        accessible.set_name(text);
    }
    choice
}

impl App {
    pub fn connect_profiles(app: &Rc<Self>) {
        let panel = &app.ui.settings.profiles;
        app.ui
            .window
            .connect_size_allocate(clone!(@weak app => move |_, area| {
                let height = AgentPanel::editor_height(area.height());
                if let Some(dialog) = app.ui.settings.profiles.editor.upgrade()
                    && dialog.height_request() != height
                {
                    dialog.set_height_request(height);
                }
            }));
        panel
            .add
            .connect_clicked(clone!(@weak app => move |_| app.edit_agent(None)));
        panel
            .refresh
            .connect_clicked(clone!(@weak app => move |_| app.refresh_profiles()));
    }

    pub fn refresh_profiles(self: &Rc<Self>) {
        let panel = &self.ui.settings.profiles;
        panel.cancel_edit();
        panel.clear_login();
        panel.error.hide();
        panel.saved.hide();
        let previous = self.agents.borrow().clone();
        let old = panel.rows.children();
        for child in &old {
            panel.rows.remove(child);
        }
        let profiles = Agent::load(&self.config);
        panel.add.set_sensitive(profiles.is_ok());
        let profiles = match profiles {
            Ok(items) => items,
            Err(e) => return show_error(&panel.error, &e),
        };
        if profiles.is_empty() {
            let empty = styled(Box::new(Vertical, 8), "profiles-empty");
            for item in [
                label("No profiles yet", "profile-name"),
                label(
                    "Add a profile to start a chat with your preferred agent.",
                    "muted",
                ),
            ] {
                item.set_xalign(0.5);
                empty.add(&item);
            }
            panel.rows.add(&empty);
        }
        let removed = if previous.len() == profiles.len() + 1 {
            previous.iter().position(|a| !profiles.contains(a))
        } else {
            None
        };
        let added = if previous.len() + 1 == profiles.len() {
            profiles.iter().position(|a| !previous.contains(a))
        } else {
            None
        };
        self.refresh_chat_names(&profiles);
        self.agents.replace(profiles);
        for (index, agent) in self.agents.borrow().iter().enumerate() {
            let row = transitions::row(&self.profile_row(index, agent));
            panel.rows.add(&row);
            if Some(index) == added {
                row.show_all();
            }
            row.set_reveal_child(true);
        }
        if let Some(i) = removed
            && let Some(row) = old.get(i).and_then(|r| r.downcast_ref::<gtk::Revealer>())
        {
            panel.rows.add(row);
            panel.rows.reorder_child(row, i as i32);
            transitions::remove_row(&panel.rows, row);
        }
        panel.rows.show_all();
        transitions::enter(&panel.rows);
    }

    fn profile_row(self: &Rc<Self>, index: usize, agent: &Agent) -> Box {
        let row = styled(Box::new(Horizontal, 12), "agent-row");
        let logo = styled(Box::new(Horizontal, 0), "agent-logo");
        logo.set_valign(Align::Center);
        logo.add(&icons::agent(agent.kind, 22));
        row.add(&logo);
        let text = Box::new(Vertical, 4);
        let name = clipped(&agent.name, "profile-name");
        name.set_tooltip_text(Some(&agent.name));
        text.add(&name);
        let description = match (&agent.custom, agent.kind) {
            (_, Profile::Native) => agent.options.model.as_str(),
            (None, _) => "CLI account",
            (Some(config), Profile::Custom) => &config.executable,
            _ => "Custom setup",
        };
        let summary = if agent.name == agent.kind.name() {
            description.to_owned()
        } else {
            format!("{}  ·  {description}", agent.kind.name())
        };
        let detail = clipped(&summary, "muted");
        detail.set_ellipsize(gtk::pango::EllipsizeMode::End);
        detail.set_tooltip_text(Some(&summary));
        if let Some(path) = &agent.directory {
            detail.set_tooltip_text(Some(&display_path(path)));
        }
        text.add(&detail);
        row.pack_start(&text, true, true, 0);
        let status = button("connection", &transitions::busy("Checking…"));
        status.set_valign(Align::Center);
        status.set_sensitive(false);
        row.add(&status);
        self.check_connection(agent.clone(), &status);
        let app = self;
        if index == 0 {
            let badge = label("Default", "default-badge");
            badge.set_halign(Align::Center);
            badge.set_valign(Align::Center);
            row.add(&badge);
        } else {
            let select = action("Make default");
            select.set_size_request(110, -1);
            select.set_valign(Align::Center);
            select.connect_clicked(clone!(@weak app => move |_| {
                let mut profiles = app.agents.borrow().clone();
                let choice = profiles.remove(index);
                profiles.insert(0, choice);
                app.save_profiles(profiles, vec![], &app.ui.settings.profiles.error);
            }));
            row.add(&select);
        }
        let edit = tool(Icon::Edit, &format!("Edit {}", agent.name));
        edit.connect_clicked(clone!(@weak app => move |_| app.edit_agent(Some(index))));
        row.add(&edit);
        row
    }

    fn check_connection(self: &Rc<Self>, agent: Agent, status: &Button) {
        let app = Rc::downgrade(self);
        let weak = status.downgrade();
        glib::MainContext::default().spawn_local(async move {
            if weak.upgrade().is_none() {
                return;
            }
            let probe = agent.clone();
            let result = gio::spawn_blocking(move || probe.connection())
                .await
                .unwrap_or_else(|_| Connection::Setup("Unable to check the connection.".into()));
            let (Some(status), Some(app)) = (weak.upgrade(), app.upgrade()) else {
                return;
            };
            let (text, tooltip) = match &result {
                Connection::SignedIn => ("●  Connected", "The connection check succeeded."),
                Connection::Configured => (
                    "●  Configured",
                    "Ready to launch. No connection check configured.",
                ),
                Connection::Missing(error) => ("●  Missing executable", error.as_str()),
                Connection::SignIn => ("●  Needs connection  →", "Sign in with the agent CLI."),
                Connection::Setup(error) => ("●  Needs connection  →", error.as_str()),
            };
            let ready = matches!(result, Connection::SignedIn | Connection::Configured);
            status
                .style_context()
                .add_class(if ready { "connected" } else { "disconnected" });
            status.remove(&status.child().unwrap());
            let message = Label::new(Some(text));
            status.add(&message);
            message.show();
            transitions::enter(&message);
            status.set_tooltip_text(Some(tooltip));
            if !ready
                || (matches!(result, Connection::Configured)
                    && agent.custom.as_ref().is_some_and(|c| !c.login.is_empty()))
            {
                status.set_sensitive(true);
                status.connect_clicked(
                    clone!(@weak app => move |_| app.connect_agent(&agent, &result)),
                );
            }
        });
    }

    fn save_profiles(
        self: &Rc<Self>,
        profiles: Vec<Agent>,
        changes: credentials::Changes,
        error: &Label,
    ) {
        let before = self.agents.borrow().clone();
        if let Err(e) = Agent::validate(&profiles) {
            return show_error(error, &e);
        }
        if changes.is_empty() && credentials::unused(&before, &profiles).is_empty() {
            match Agent::save(&self.config, &profiles) {
                Ok(()) => self.saved(true),
                Err(e) => show_error(error, &e),
            }
            return;
        }
        let app = self.clone();
        let config = self.config.clone();
        let error = error.clone();
        self.ui.settings.profiles.set_busy(true);
        show_error(&error, "Saving to wallet…");
        glib::MainContext::default().spawn_local(async move {
            let result = gio::spawn_blocking(move || {
                credentials::save(&config, &before, &profiles, changes)
            })
            .await;
            app.ui.settings.profiles.set_busy(false);
            match result {
                Ok(Ok(cleaned)) => app.saved(cleaned),
                Ok(Err(e)) => show_error(&error, &e),
                Err(_) => show_error(&error, "Could not save credentials."),
            }
        });
    }

    fn saved(self: &Rc<Self>, cleaned: bool) {
        self.refresh_profiles();
        let panel = &self.ui.settings.profiles;
        if !cleaned {
            show_error(
                &panel.error,
                "Saved. An unused credential could not be removed from your wallet.",
            );
        } else {
            let note = panel.saved.clone();
            note.show();
            transitions::enter(&note);
            glib::timeout_add_local_once(
                std::time::Duration::from_millis(1800),
                clone!(@weak note => move || note.hide()),
            );
        }
    }

    fn connect_agent(self: &Rc<Self>, agent: &Agent, connection: &Connection) {
        let view = styled(Box::new(Vertical, 12), "workspace-form");
        let header = Box::new(Horizontal, 14);
        let back = action("←  Profiles");
        let app = self;
        back.connect_clicked(clone!(@weak app => move |_| app.refresh_profiles()));
        header.add(&back);
        header.pack_start(&clipped(&agent.name, "profile-name"), true, true, 0);
        view.add(&header);
        let status = label("Preparing sign-in…", "muted");
        status.set_line_wrap(true);
        status.set_max_width_chars(72);
        view.add(&status);
        let panel = &self.ui.settings.profiles;
        panel.clear_login();
        panel.page.add_named(&view, "login");
        view.show_all();
        panel.page.set_visible_child(&view);
        if let Connection::Setup(error) | Connection::Missing(error) = connection {
            status.set_text(error);
            return;
        }
        let agent = agent.clone();
        let weak = view.downgrade();
        let app = Rc::downgrade(self);
        glib::MainContext::default().spawn_local(async move {
            let launch = gio::spawn_blocking(move || agent.login()).await.unwrap_or_else(|_| Err("Could not start login.".into()));
            let (Some(view),Some(app)) = (weak.upgrade(),app.upgrade()) else { return };
            let launch = match launch {
                Ok(launch) => launch,
                Err(error) => return status.set_text(&error),
            };
            status.set_text("Complete sign-in below. Returning to Profiles ends this login and checks the connection.");
            let terminal = Terminal::new(app.theme.get());
            let scroll = gtk::ScrolledWindow::new(gtk::Adjustment::NONE, gtk::Adjustment::NONE);
            scroll.set_policy(gtk::PolicyType::Never, gtk::PolicyType::Automatic);
            scroll.add(terminal.widget());
            view.pack_start(&scroll, true, true, 0);
            scroll.show_all();
            terminal.widget().grab_focus();
            terminal.spawn(&glib::home_dir(), launch, |_| {}, clone!(@weak status => move |message| {
                status.set_text(&format!("{message}. Return to Profiles to check the connection."));
            }));
        });
    }
}
