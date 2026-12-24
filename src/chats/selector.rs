use super::*;
use crate::view::Describe;
use crate::{
    dialogs::Choices,
    modes,
    runtime::models::{self, Catalog},
};
use std::cell::Cell;

#[derive(Clone, Default, PartialEq)]
struct Selection {
    model: String,
    effort: String,
    mode: String,
}

impl Selection {
    fn from_agent(agent: &Agent) -> Self {
        Self {
            model: agent.options.model.clone(),
            effort: agent.options.reasoning.clone(),
            mode: agent.options.mode.clone(),
        }
    }
}

pub struct Selector {
    pub row: gtk::Box,
    model: gtk::Button,
    effort: gtk::Button,
    /// The approval mode, for Claude Code and Codex project chats.
    mode: gtk::Button,
    kind: Profile,
    delegated: bool,
    selected: RefCell<Selection>,
    catalog: RefCell<Option<Catalog>>,
    loading: Cell<bool>,
    pending: RefCell<Option<(Rc<Choices>, bool)>>,
}

fn caption(button: &gtk::Button, title: &str, detail: &str, glyph: Option<Icon>) {
    if let Some(child) = button.child() {
        button.remove(&child);
    }
    let row = gtk::Box::new(Horizontal, 4);
    if let Some(shape) = glyph {
        row.add(&icon(shape, 14));
    }
    let name = gtk::Label::new(Some(title));
    name.set_ellipsize(gtk::pango::EllipsizeMode::Middle);
    name.set_max_width_chars(if glyph.is_some() { 14 } else { 28 });
    row.add(&name);
    row.add(&icon(Icon::Chevron, 11));
    button.add(&row);
    button.describe(Some(detail));
    if let Some(accessible) = button.accessible() {
        accessible.set_name(detail);
    }
    row.show_all();
}

fn effort_label(level: &str) -> String {
    match level {
        "" => "Default effort".into(),
        "xhigh" => "Extra high".into(),
        _ => {
            let mut chars = level.chars();
            match chars.next() {
                Some(first) => format!("{}{}", first.to_uppercase(), chars.as_str()),
                None => String::new(),
            }
        }
    }
}

impl Selector {
    pub fn new(agent: &Agent, main: bool, delegated: bool) -> Rc<Self> {
        let row = gtk::Box::new(Horizontal, 2);
        let model = styled(gtk::Button::new(), "chat-choice");
        let effort = styled(gtk::Button::new(), "chat-choice");
        let mode = styled(gtk::Button::new(), "chat-choice");
        row.add(&model);
        row.add(&effort);
        row.add(&mode);
        row.show_all();
        row.set_no_show_all(true);
        // The orchestrator stays read-only.
        mode.set_visible(!main && !modes::list(agent.kind).is_empty());
        let selector = Rc::new(Self {
            row,
            model,
            effort,
            mode,
            kind: agent.kind,
            delegated,
            selected: RefCell::new(Selection::from_agent(agent)),
            catalog: Default::default(),
            loading: Default::default(),
            pending: Default::default(),
        });
        selector.update();
        selector
    }

    pub fn apply(&self, mut agent: Agent) -> Agent {
        if agent.kind.supports_chat() {
            let selection = self.selected.borrow();
            agent.options.model.clone_from(&selection.model);
            agent.options.reasoning.clone_from(&selection.effort);
            agent.options.mode.clone_from(&selection.mode);
        }
        agent
    }

    /// Token limits of `model` from the loaded catalog, if it has them.
    pub fn limits(&self, model: &str) -> models::Limits {
        self.catalog
            .borrow()
            .as_ref()
            .and_then(|list| list.lookup(model))
            .map(|m| m.limits)
            .unwrap_or_default()
    }

    fn update(&self) {
        let selected = self.selected.borrow();
        let catalog = self.catalog.borrow();
        let model = catalog
            .as_ref()
            .and_then(|list| list.lookup(&selected.model));
        let mut name = selected.model.as_str();
        if name.is_empty()
            && let Some(list) = catalog.as_ref()
        {
            name = &list.default_model;
        }
        if let Some(m) = model
            && !m.resolved.is_empty()
        {
            name = &m.resolved;
        }
        if name.is_empty() {
            name = "Default model";
        }
        let mut details = format!("Change model · {name}");
        if let Some(model) = model {
            let limits = model.limits.summary();
            if !limits.is_empty() {
                details.push('\n');
                details.push_str(&limits);
            }
        }
        caption(&self.model, name, &details, None);
        let level = if selected.effort.is_empty() {
            catalog
                .as_ref()
                .map_or("", |list| list.effort_for(&selected.model))
        } else {
            &selected.effort
        };
        let unsupported = model.is_some_and(|m| m.efforts.as_ref().is_some_and(Vec::is_empty));
        let title = if unsupported && selected.effort.is_empty() {
            "No effort".into()
        } else {
            effort_label(level)
        };
        caption(
            &self.effort,
            &title,
            &format!("Reasoning effort · {title}"),
            Some(Icon::Activity),
        );
        self.effort
            .set_sensitive(!unsupported || !selected.effort.is_empty());
        if self.mode.is_visible() {
            // With no mode of its own, the chat uses the one the CLI reports.
            let resolved = if selected.mode.is_empty() {
                catalog
                    .as_ref()
                    .map_or("", |list| list.default_mode.as_str())
            } else {
                &selected.mode
            };
            let current = modes::find(self.kind, resolved);
            let (title, detail, glyph) = match current {
                Some(m) => (
                    m.short,
                    format!("Approval mode · {}\n{}", m.title, m.detail),
                    m.icon,
                ),
                None => (
                    "Default mode",
                    format!("Approval mode · Default\n{}", self.default_detail()),
                    Icon::Shield,
                ),
            };
            caption(&self.mode, title, &detail, Some(glyph));
            let style = self.mode.style_context();
            if current.is_some_and(|m| m.danger) {
                style.add_class("danger-mode");
            } else {
                style.remove_class("danger-mode");
            }
        }
    }

    fn default_detail(&self) -> &'static str {
        if self.kind == Profile::Codex {
            "Asks when needed and uses the sandbox from your Codex config."
        } else {
            "Uses the mode from your Claude Code settings."
        }
    }

    /// Saves and shows a new selection for `chat`.
    fn changer(
        self: &Rc<Self>,
        app: &Rc<App>,
        chat: &Rc<Chat>,
    ) -> impl Fn(Selection) + Clone + 'static {
        let target = Rc::downgrade(chat);
        let selector = self;
        clone!(@weak app, @weak selector => move |selection: Selection| {
            let Some(c) = target.upgrade() else { return };
            if let Err(e) = c.save_selection(&app, &selection) {
                return app.error(&e);
            }
            c.entry.grab_focus();
            selector.selected.replace(selection);
            selector.update();
        })
    }

    pub fn connect(self: &Rc<Self>, app: &Rc<App>, chat: &Rc<Chat>) {
        let selector = self;
        for (button, effort) in [(&self.model, false), (&self.effort, true)] {
            button.connect_clicked(
                clone!(@weak app, @weak selector, @weak chat => move |button| {
                    let menu = Rc::new(Choices::new(button));
                    menu.popup.set_position(gtk::PositionType::Top);
                    menu.popup.style_context().add_class("chat-menu");
                    if let Err(e) = selector.load(&app, &chat, Some((menu.clone(), effort))) {
                        app.error(&e);
                        return;
                    }
                    menu.open();
                }),
            );
        }
        self.mode.connect_clicked(
            clone!(@weak app, @weak selector, @weak chat => move |button| {
                let menu = Choices::new(button);
                menu.popup.set_position(gtk::PositionType::Top);
                menu.popup.style_context().add_class("chat-menu");
                selector.populate_modes(&app, &chat, &menu);
                menu.open();
            }),
        );
        let agent = chat.agent.borrow();
        if agent.kind == Profile::Native
            || (agent.custom.is_none() && matches!(agent.kind, Profile::Codex | Profile::Claude))
        {
            self.row
                .connect_map(clone!(@weak app, @weak selector, @weak chat => move |_| {
                    if selector.catalog.borrow().is_none() && !selector.loading.get() {
                        let _ = selector.load(&app, &chat, None);
                    }
                }));
        }
    }

    fn load(
        self: &Rc<Self>,
        app: &Rc<App>,
        chat: &Rc<Chat>,
        popup: Option<(Rc<Choices>, bool)>,
    ) -> Result<()> {
        let agent = chat.selected_agent();
        let main = chat.id == MAIN;
        let folder = chat
            .folder
            .clone()
            .unwrap_or_else(|| app.data.join("orchestrator"));
        let w = Workspace::load(&app.config)?;
        let provider = w.providers.get(&agent.options.provider).cloned();
        let name = if agent.kind == Profile::Native {
            provider
                .as_ref()
                .ok_or("Check the profile’s provider.")?
                .name
                .clone()
        } else {
            agent.kind.name().into()
        };
        let profile = app
            .agents
            .borrow()
            .iter()
            .find(|a| a.id == agent.id)
            .map(Selection::from_agent)
            .ok_or("Profile not found.")?;
        let changed = self.changer(app, chat);
        let selector = self;
        self.pending.replace(popup);
        let render = clone!(@weak selector => move |error: Option<String>| {
            if let Some((menu,effort)) = selector.pending.take() {
                selector.populate(&menu, effort, &name, &profile, error, changed.clone());
            }
        });
        if self.catalog.borrow().is_some() {
            render(None);
            return Ok(());
        }
        if let Some((menu, _)) = self.pending.borrow().as_ref() {
            menu.add(Icon::Refresh, "Loading models…")
                .set_sensitive(false);
        }
        if self.loading.replace(true) {
            return Ok(());
        }
        glib::MainContext::default().spawn_local(clone!(@weak selector => async move {
            let result = gtk::gio::spawn_blocking(move || {
                models::discover(&agent, &folder, provider.as_ref(), main)
            }).await.unwrap_or_else(|_| Err("Model discovery stopped.".into()));
            selector.loading.set(false);
            match result {
                Ok(catalog) => {
                    selector.catalog.replace(Some(catalog));
                    selector.update();
                    render(None);
                }
                Err(e) => {
                    selector.update();
                    render(Some(e));
                }
            }
        }));
        Ok(())
    }

    fn populate(
        self: &Rc<Self>,
        menu: &Choices,
        effort: bool,
        provider: &str,
        profile: &Selection,
        error: Option<String>,
        change: impl Fn(Selection) + Clone + 'static,
    ) {
        for child in menu.items.children() {
            menu.items.remove(&child);
        }
        let catalog = self.catalog.borrow();
        let current = self.selected.borrow().clone();
        let title = if effort { "Reasoning effort" } else { "Model" };
        let heading = gtk::Box::new(Horizontal, 4);
        heading.pack_start(
            &label(&format!("{provider} · {title}"), "choice-heading"),
            true,
            true,
            0,
        );
        let refresh = button("choice-apply", &icon(Icon::Refresh, 14));
        refresh.describe(Some("Refresh models"));
        let selector = self;
        let popup = &menu.popup;
        refresh.connect_clicked(clone!(@weak popup, @weak selector => move |_| {
            selector.catalog.take();
            popup.connect_hide(clone!(@weak selector => move |_| {
                glib::idle_add_local_once(clone!(@weak selector => move || {
                    let button = if effort { &selector.effort } else { &selector.model };
                    button.emit_clicked();
                }));
            }));
            popup.popdown();
        }));
        heading.add(&refresh);
        menu.items.add(&heading);
        if let Some(error) = error {
            let note = menu.add(Icon::Alert, "Model list unavailable");
            note.describe(Some(&error.replace('\0', "�")));
            note.set_sensitive(false);
        }
        let option = |title: &str, choice: Selection, model: Option<&models::Model>| {
            let selected = if effort {
                current.effort == choice.effort
            } else {
                current.model == choice.model
            };
            let item = menu.detailed_option(
                icon(if effort { Icon::Activity } else { Icon::Agents }, 14),
                title,
                &model.map(|m| m.limits.summary()).unwrap_or_default(),
                selected,
            );
            if !selected {
                let change = change.clone();
                item.connect_clicked(move |_| change(choice.clone()));
            }
        };
        let mut manual = true;
        if effort {
            let levels = catalog
                .as_ref()
                .and_then(|list| list.lookup(&current.model))
                .and_then(|m| m.efforts.as_deref());
            let default = catalog
                .as_ref()
                .map_or("", |list| list.effort_for(&current.model));
            let title = if default.is_empty() {
                "Provider default".into()
            } else {
                format!("Provider default · {}", effort_label(default))
            };
            option(
                &title,
                Selection {
                    effort: String::new(),
                    ..current.clone()
                },
                None,
            );
            manual = levels.is_none();
            if manual {
                menu.items
                    .add(&label("Support varies by provider", "choice-heading"));
            }
            let fallback = ["low", "medium", "high"].map(String::from);
            for level in levels.unwrap_or(&fallback) {
                option(
                    &effort_label(level),
                    Selection {
                        effort: level.clone(),
                        ..current.clone()
                    },
                    None,
                );
            }
        } else {
            let default = if profile.model.is_empty() {
                match catalog.as_ref().map(|list| list.default_model.as_str()) {
                    Some(name) if !name.is_empty() && name != "default" => {
                        format!("Profile default · {name}")
                    }
                    _ => "Profile default".into(),
                }
            } else {
                format!("Profile · {}", profile.model)
            };
            option(
                &default,
                Selection {
                    mode: current.mode.clone(),
                    ..profile.clone()
                },
                catalog
                    .as_ref()
                    .and_then(|list| list.lookup(&profile.model)),
            );
            if current.model != profile.model
                && !current.model.is_empty()
                && !catalog
                    .as_ref()
                    .is_some_and(|list| list.models.iter().any(|m| m.id == current.model))
            {
                option(&current.model, current.clone(), None);
            }
            if let Some(list) = catalog.as_ref() {
                for model in &list.models {
                    if model.id == profile.model
                        || model.id == "default" && profile.model.is_empty()
                    {
                        continue;
                    }
                    let name = if model.resolved.is_empty() {
                        model.id.clone()
                    } else {
                        format!("{} · {}", model.id, model.resolved)
                    };
                    option(
                        &name,
                        Selection {
                            model: model.id.clone(),
                            effort: String::new(),
                            mode: current.mode.clone(),
                        },
                        Some(model),
                    );
                }
            }
        }
        if manual {
            let row = gtk::Box::new(Horizontal, 4);
            let entry = gtk::Entry::new();
            entry.set_placeholder_text(Some(if effort {
                "Custom effort"
            } else {
                "Custom model ID"
            }));
            let apply = button("choice-apply", &icon(Icon::Arrow, 15));
            apply.describe(Some("Use this value"));
            row.pack_start(&entry, true, true, 0);
            row.add(&apply);
            menu.items.add(&row);
            let popup = &menu.popup;
            entry.connect_activate(clone!(@weak popup => move |entry| {
                let text = entry.text();
                let value = text.trim();
                if value.is_empty() || value.contains(char::is_control) { return; }
                popup.popdown();
                let choice = if effort {
                    Selection { effort: value.into(), ..current.clone() }
                } else {
                    Selection { model: value.into(), effort: String::new(), ..current.clone() }
                };
                change(choice);
            }));
            apply.connect_clicked(clone!(@weak entry => move |_|entry.emit_activate()));
        }
        menu.items.show_all();
    }

    fn populate_modes(self: &Rc<Self>, app: &Rc<App>, chat: &Rc<Chat>, menu: &Choices) {
        let kind = self.kind;
        let current = self.selected.borrow().clone();
        let catalog = self.catalog.borrow();
        let profile = chat.profile_mode(app);
        menu.items.add(&label(
            &format!("{} · Approval mode", kind.name()),
            "choice-heading",
        ));
        let change = self.changer(app, chat);
        let reported = catalog
            .as_ref()
            .and_then(|list| modes::find(kind, &list.default_mode));
        let title = match reported {
            Some(m) => format!("CLI default · {}", m.title),
            None => "CLI default".into(),
        };
        let item = menu.detailed_option(
            icon(Icon::Settings, 14),
            &title,
            self.default_detail(),
            current.mode.is_empty(),
        );
        if !current.mode.is_empty() {
            let change = change.clone();
            let choice = Selection {
                mode: String::new(),
                ..current.clone()
            };
            item.connect_clicked(move |_| change(choice.clone()));
        }
        let model = catalog
            .as_ref()
            .and_then(|list| list.lookup(&current.model));
        for mode in modes::list(kind) {
            let selected = current.mode == mode.id;
            let blocked = mode.danger && self.delegated;
            let unsupported = mode.id == "auto" && model.is_some_and(|m| !m.auto_mode);
            let detail = if blocked {
                "Not available in delegated chats."
            } else if unsupported {
                "Not available for this model."
            } else {
                mode.detail
            };
            let title = if mode.id == profile {
                format!("{} · Profile default", mode.title)
            } else {
                mode.title.into()
            };
            let item = menu.detailed_option(icon(mode.icon, 14), &title, detail, selected);
            if mode.danger {
                item.style_context().add_class("danger-option");
            }
            if selected {
                continue;
            }
            item.set_sensitive(!blocked && !unsupported);
            let change = change.clone();
            let choice = Selection {
                mode: mode.id.into(),
                ..current.clone()
            };
            item.connect_clicked(clone!(@weak app => move |_| {
                if mode.danger && !confirm_danger(&app, kind, mode) {
                    return;
                }
                change(choice.clone());
            }));
        }
        menu.items.show_all();
    }
}

/// Asks before a chat starts running tools without approval.
fn confirm_danger(app: &App, kind: Profile, mode: &modes::Mode) -> bool {
    let message = if kind == Profile::Codex {
        "Codex will edit files, run commands and use the network anywhere on this computer without asking, until you change the mode."
    } else {
        "Claude Code will run every tool, edit and command without asking, until you change the mode."
    };
    crate::dialogs::confirm(
        &app.ui.window,
        &format!(
            "{message} Ryn’s own tool permissions still apply. Use it only in a project you trust."
        ),
        mode.title,
    )
}

impl Chat {
    /// The approval mode this chat's profile starts with.
    fn profile_mode(&self, app: &App) -> String {
        let id = self.agent.borrow().id.clone();
        app.agents
            .borrow()
            .iter()
            .find(|a| a.id == id)
            .map(|a| a.options.mode.clone())
            .unwrap_or_default()
    }

    /// Leaves plan mode once you approve Claude's plan, as Claude Code does.
    pub fn leave_plan(&self, app: &App) {
        if self.selector.selected.borrow().mode != "plan" {
            return;
        }
        let profile = self.profile_mode(app);
        let mode = modes::after_plan(&profile).to_owned();
        if let Err(e) = History::open(&app.data).and_then(|db| db.select_mode(&self.id, &mode)) {
            return app.error(&e);
        }
        self.selector.selected.borrow_mut().mode = mode;
        self.selector.update();
    }

    fn save_selection(&self, app: &App, selection: &Selection) -> Result<()> {
        if self.busy() {
            return Err("Stop the current turn first.".into());
        }
        let agent = self.agent.borrow();
        if self.id == MAIN {
            let mut w = Workspace::load(&app.config)?;
            let profile = w.resolve(&app.agents.borrow(), None, "", "")?;
            if profile.id != agent.id {
                return Err("Reopen the orchestrator to use the new profile.".into());
            }
            let base = w.resolve(&app.agents.borrow(), None, &agent.id, "")?;
            if base.options.model == selection.model {
                w.model.clear();
            } else {
                w.model.clone_from(&selection.model);
            }
            w.reasoning =
                (base.options.reasoning != selection.effort).then(|| selection.effort.clone());
            w.save(&app.config)?;
        } else {
            History::open(&app.data)?.select_model(
                &self.id,
                &agent.id,
                &selection.model,
                &selection.effort,
                &selection.mode,
            )?;
        }
        Ok(())
    }
}
