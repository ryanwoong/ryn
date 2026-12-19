use super::*;
use crate::{
    dialogs::Choices,
    runtime::models::{self, Catalog},
};
use std::{cell::Cell, rc::Weak};

#[derive(Clone, Default, PartialEq)]
struct Selection {
    model: String,
    effort: String,
}

impl Selection {
    fn from_agent(agent: &Agent) -> Self {
        Self {
            model: agent.options.model.clone(),
            effort: agent.options.reasoning.clone(),
        }
    }
}

pub struct Selector {
    pub row: gtk::Box,
    model: gtk::Button,
    effort: gtk::Button,
    selected: RefCell<Selection>,
    catalog: RefCell<Option<Catalog>>,
    generation: Cell<u64>,
    one_off: RefCell<String>,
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
    button.set_tooltip_text(Some(detail));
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
    pub fn new() -> Rc<Self> {
        let row = gtk::Box::new(Horizontal, 2);
        let model = styled(gtk::Button::new(), "chat-choice");
        let effort = styled(gtk::Button::new(), "chat-choice");
        row.add(&model);
        row.add(&effort);
        row.show_all();
        row.set_no_show_all(true);
        Rc::new(Self {
            row,
            model,
            effort,
            selected: Default::default(),
            catalog: Default::default(),
            generation: Default::default(),
            one_off: Default::default(),
        })
    }

    pub fn reset(&self, agent: Option<&Agent>) {
        self.generation.set(self.generation.get() + 1);
        self.catalog.take();
        self.row.hide();
        self.one_off.take();
        if let Some(agent) = agent.filter(|a| a.kind.supports_chat()) {
            self.selected.replace(Selection::from_agent(agent));
            self.update();
            self.row.show();
        }
    }

    pub fn select_profile(&self, id: &str) {
        self.one_off.replace(id.into());
    }

    pub fn launch_agent(&self, app: &App) -> Result<Agent> {
        let profile = self.one_off.borrow();
        let agent = if profile.is_empty() {
            app.default_agent()?
        } else {
            Workspace::load(&app.config)?.resolve(
                &app.agents.borrow(),
                app.folder.borrow().as_deref(),
                &profile,
                "",
            )?
        };
        Ok(self.apply(agent))
    }

    pub fn apply(&self, mut agent: Agent) -> Agent {
        if agent.kind.supports_chat() {
            let selection = self.selected.borrow();
            agent.options.model.clone_from(&selection.model);
            agent.options.reasoning.clone_from(&selection.effort);
        }
        agent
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
        caption(&self.model, name, &format!("Change model · {name}"), None);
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
    }

    pub fn connect(self: &Rc<Self>, app: &Rc<App>, chat: Option<&Rc<Chat>>) {
        let selector = self;
        for (button, effort) in [(&self.model, false), (&self.effort, true)] {
            let target = chat.map(Rc::downgrade);
            button.connect_clicked(clone!(@weak app, @weak selector => move |button| {
                let chat = target.as_ref().and_then(Weak::upgrade);
                if target.is_some() && chat.is_none() { return; }
                let menu = Rc::new(Choices::new(button));
                menu.popup.set_position(gtk::PositionType::Top);
                menu.popup.style_context().add_class("chat-menu");
                if let Err(e) = selector.load(&app, chat.as_ref(), Some((menu.clone(), effort))) {
                    app.error(&e);
                    return;
                }
                menu.open();
            }));
        }
        if let Some(c) = chat
            && c.agent.custom.is_none()
            && matches!(c.agent.kind, Profile::Codex | Profile::Claude)
        {
            self.row
                .connect_map(clone!(@weak app, @weak selector, @weak c => move |_| {
                    if selector.catalog.borrow().is_none() {
                        let _ = selector.load(&app,Some(&c),None);
                    }
                }));
        }
    }

    fn load(
        self: &Rc<Self>,
        app: &Rc<App>,
        chat: Option<&Rc<Chat>>,
        popup: Option<(Rc<Choices>, bool)>,
    ) -> Result<()> {
        let agent = match chat {
            Some(c) => c.selected_agent(),
            None => self.launch_agent(app)?,
        };
        let main = chat.is_some_and(|c| c.id == MAIN);
        let folder = match chat {
            Some(c) => c
                .folder
                .clone()
                .unwrap_or_else(|| app.data.join("orchestrator")),
            None => app.folder.borrow().clone().ok_or("Open a project first.")?,
        };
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
        let target = chat.map(Rc::downgrade);
        let selector = self;
        let render = clone!(@weak app, @weak selector, @strong popup => move |error: Option<String>| {
            if let Some((menu,effort)) = &popup {
                let changed = clone!(@weak app, @weak selector, @strong target => move |selection: Selection| {
                    if let Some(target) = &target {
                        let Some(c) = target.upgrade() else { return };
                        if let Err(e) = c.save_selection(&app, &selection) {
                            return app.error(&e);
                        }
                        c.entry.grab_focus();
                    }
                    selector.selected.replace(selection);
                    selector.update();
                });
                selector.populate(menu, *effort, &name, &profile, error, changed);
            }
        });
        if self.catalog.borrow().is_some() {
            render(None);
            return Ok(());
        }
        if let Some((menu, _)) = &popup {
            menu.add(Icon::Refresh, "Loading models…")
                .set_sensitive(false);
        }
        let generation = self.generation.get() + 1;
        self.generation.set(generation);
        glib::MainContext::default().spawn_local(clone!(@weak selector => async move {
            let result = gtk::gio::spawn_blocking(move || {
                models::discover(&agent, &folder, provider.as_ref(), main)
            }).await.unwrap_or_else(|_| Err("Model discovery stopped.".into()));
            if selector.generation.get() != generation { return; }
            match result {
                Ok(catalog) => {
                    selector.catalog.replace(Some(catalog));
                    selector.update();
                    render(None);
                }
                Err(e) => render(Some(e)),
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
        refresh.set_tooltip_text(Some("Refresh models"));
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
            note.set_tooltip_text(Some(&error.replace('\0', "�")));
            note.set_sensitive(false);
        }
        let option = |title: &str, choice: Selection| {
            let selected = if effort {
                current.effort == choice.effort
            } else {
                current.model == choice.model
            };
            let item = menu.option(
                icon(if effort { Icon::Activity } else { Icon::Agents }, 14),
                title,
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
            option(&default, profile.clone());
            if current.model != profile.model
                && !current.model.is_empty()
                && !catalog
                    .as_ref()
                    .is_some_and(|list| list.models.iter().any(|m| m.id == current.model))
            {
                option(&current.model, current.clone());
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
                        },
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
            apply.set_tooltip_text(Some("Use this value"));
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
                    Selection { model: value.into(), effort: String::new() }
                };
                change(choice);
            }));
            apply.connect_clicked(clone!(@weak entry => move |_|entry.emit_activate()));
        }
        menu.items.show_all();
    }
}

impl Chat {
    fn save_selection(&self, app: &App, selection: &Selection) -> Result<()> {
        if self.busy() {
            return Err("Stop the current turn first.".into());
        }
        if self.id == MAIN {
            let mut w = Workspace::load(&app.config)?;
            let profile = w.resolve(&app.agents.borrow(), None, "", "")?;
            if profile.id != self.agent.id {
                return Err("Reopen the orchestrator to use the new profile.".into());
            }
            let base = w.resolve(&app.agents.borrow(), None, &self.agent.id, "")?;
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
                &self.agent.id,
                &selection.model,
                &selection.effort,
            )?;
        }
        Ok(())
    }
}
