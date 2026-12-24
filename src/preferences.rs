mod bridge;
mod records;
mod skills;
pub use bridge::BridgePanel;

use crate::view::Describe;
use crate::{
    App,
    history::History,
    icons::{Icon, icon},
    profile::{Agent, Profile},
    runtime::models::Catalog,
    tools::TOOLS,
    view::{button, label, styled},
    workspace::{MAIN, Options, Policy, Project, ROLE, Result, Workspace},
};
use gtk::{
    Box, Button, CheckButton, ComboBoxText, Entry,
    Orientation::{Horizontal, Vertical},
    TextView,
    glib::{self, clone},
    prelude::*,
};
use std::{
    collections::BTreeMap,
    path::{Path, PathBuf},
    rc::Rc,
};

fn clear(container: &Box) {
    for child in container.children() {
        container.remove(&child)
    }
}
fn note(container: &Box, text: &str) {
    let l = label(text, "muted");
    l.set_line_wrap(true);
    l.set_line_wrap_mode(gtk::pango::WrapMode::WordChar);
    l.set_max_width_chars(64);
    l.set_selectable(true);
    container.add(&l)
}
fn row(container: &Box, title: &str, widget: &impl IsA<gtk::Widget>) {
    let line = Box::new(Horizontal, 10);
    let l = label(title, "section");
    l.set_mnemonic_widget(Some(widget));
    l.set_width_chars(20);
    line.add(&l);
    line.pack_start(widget, true, true, 0);
    container.add(&line)
}
fn entry(container: &Box, title: &str, value: &str, hint: &str) -> Entry {
    let e = input(value, hint);
    row(container, title, &e);
    e
}
fn input(value: &str, hint: &str) -> Entry {
    let e = styled(Entry::new(), "agent-entry");
    e.set_text(value);
    e.set_placeholder_text(Some(hint));
    e.set_width_chars(8);
    e
}
fn action(container: &Box, title: &str) -> Button {
    let b = button("db-action", &gtk::Label::new(Some(title)));
    b.set_halign(gtk::Align::Start);
    container.add(&b);
    b
}
/// A folder as typed: empty, `~/…` or absolute.
fn folder_setting(e: &Entry) -> Result<PathBuf> {
    let text = e.text().trim().to_owned();
    if text.is_empty() {
        return Ok(PathBuf::new());
    }
    let path = match text.strip_prefix("~/") {
        Some(rest) => glib::home_dir().join(rest),
        None if text == "~" => glib::home_dir(),
        None => PathBuf::from(&text),
    };
    if !path.is_absolute() {
        return Err("Use a full folder path for worktrees, such as ~/worktrees.".into());
    }
    Ok(path)
}
fn shown_folder(path: &std::path::Path) -> String {
    if path.as_os_str().is_empty() {
        String::new()
    } else {
        crate::display_path(path)
    }
}
fn check(container: &Box, title: &str, on: bool) -> CheckButton {
    let c = CheckButton::with_label(title);
    c.set_active(on);
    container.add(&c);
    c
}
fn text(container: &Box, title: &str, body: &str) -> TextView {
    container.add(&label(title, "section"));
    editor(container, body)
}
fn editor(container: &Box, body: &str) -> TextView {
    let t = TextView::new();
    t.set_wrap_mode(gtk::WrapMode::WordChar);
    t.set_left_margin(10);
    t.set_right_margin(10);
    t.set_top_margin(8);
    t.set_bottom_margin(8);
    t.buffer().unwrap().set_text(body);
    let scroll = gtk::ScrolledWindow::new(gtk::Adjustment::NONE, gtk::Adjustment::NONE);
    scroll.style_context().add_class("editor-frame");
    scroll.set_min_content_height(100);
    scroll.set_policy(gtk::PolicyType::Automatic, gtk::PolicyType::Automatic);
    t.connect_has_focus_notify(clone!(@weak scroll => move |view| {
        if view.has_focus() {
            scroll.style_context().add_class("focused");
        } else {
            scroll.style_context().remove_class("focused");
        }
    }));
    scroll.add(&t);
    container.add(&scroll);
    t
}
fn content(t: &TextView) -> String {
    let b = t.buffer().unwrap();
    b.text(&b.start_iter(), &b.end_iter(), false)
        .unwrap_or_default()
        .into()
}
fn select(
    container: &Box,
    title: &str,
    items: impl IntoIterator<Item = (String, String)>,
    value: &str,
) -> ComboBoxText {
    let c = dropdown(items, value);
    row(container, title, &c);
    c
}
fn dropdown(items: impl IntoIterator<Item = (String, String)>, value: &str) -> ComboBoxText {
    let c = styled(ComboBoxText::new(), "workspace-select");
    for (id, name) in items {
        c.append(Some(&id), &name);
    }
    if !c.set_active_id(Some(value)) && !value.is_empty() {
        c.append(Some(value), "Unavailable — choose another");
        c.set_active_id(Some(value));
    }
    for cell in c.cells() {
        if let Ok(renderer) = cell.downcast::<gtk::CellRendererText>() {
            renderer.set_ellipsize(gtk::pango::EllipsizeMode::Middle);
        }
    }
    c.connect_changed(|combo| combo.describe(combo.active_text().as_deref()));
    c.describe(c.active_text().as_deref());
    c
}
fn fill_modes(combo: &ComboBoxText, kind: Profile, value: &str) {
    combo.remove_all();
    combo.append(Some(""), "CLI default");
    for mode in crate::modes::list(kind) {
        combo.append(Some(mode.id), mode.title);
    }
    if !combo.set_active_id(Some(value)) {
        combo.set_active_id(Some(""));
    }
}
/// The approval mode dropdown, with a warning under the modes that skip approvals.
fn approval_field(kind: Profile, value: &str) -> (Box, ComboBoxText) {
    let field = Box::new(Vertical, 6);
    let combo = dropdown(std::iter::empty(), "");
    fill_modes(&combo, kind, value);
    let warning = label(
        "Chats with this profile start without asking before tools run. Delegated chats use the CLI default instead.",
        "approval-warning",
    );
    warning.set_line_wrap(true);
    warning.set_max_width_chars(62);
    warning.set_xalign(0.);
    warning.set_no_show_all(true);
    let update = clone!(@weak warning => move |combo: &ComboBoxText| {
        let id = pick(combo);
        warning.set_visible(crate::modes::list(Profile::Claude).iter().chain(crate::modes::list(Profile::Codex)).any(|m| m.danger && m.id == id));
    });
    update(&combo);
    combo.connect_changed(update);
    field.add(&combo);
    field.add(&warning);
    (field, combo)
}
fn pick(c: &ComboBoxText) -> String {
    c.active_id().unwrap_or_default().into()
}
fn profiles(app: &App) -> Vec<(String, String)> {
    std::iter::once((String::new(), "Use global default".into()))
        .chain(
            app.agents
                .borrow()
                .iter()
                .filter(|a| a.kind.supports_chat())
                .map(|a| (a.id.clone(), a.name.clone())),
        )
        .collect()
}
fn section(container: &Box, title: &str) -> Box {
    let toggle = styled(gtk::ToggleButton::new(), "disclosure");
    let heading = Box::new(Horizontal, 7);
    let chevron = gtk::Stack::new();
    chevron.add_named(&icon(Icon::ChevronRight, 17), "closed");
    chevron.add_named(&icon(Icon::Chevron, 17), "open");
    heading.add(&chevron);
    heading.pack_start(
        &crate::view::clipped(title, "disclosure-label"),
        true,
        true,
        0,
    );
    toggle.add(&heading);
    if let Some(a) = toggle.accessible() {
        a.set_name(title);
    }
    let body = Box::new(Vertical, 10);
    body.set_margin_top(10);
    let reveal = crate::transitions::row(&body);
    let group = Box::new(Vertical, 0);
    group.add(&toggle);
    group.add(&reveal);
    container.add(&group);
    toggle.connect_toggled(move |toggle| {
        let open = toggle.is_active();
        chevron.set_visible_child_name(if open { "open" } else { "closed" });
        reveal.set_reveal_child(open);
    });
    body
}
struct Permissions(Vec<(&'static str, ComboBoxText)>);
impl Permissions {
    fn new(form: &Box, values: &BTreeMap<String, Policy>, main: bool) -> Self {
        let body = section(form, "Tool permissions");
        note(
            &body,
            "Defaults allow scoped reads. Actions ask first. Removing learned memories is off by default. Explicit profile restrictions also apply to the orchestrator.",
        );
        Self(
            TOOLS
                .iter()
                .filter(|(k, _)| !main || !matches!(*k, "files" | "write"))
                .map(|(k, title)| {
                    let value = values.get(*k).map(|v| format!("{v:?}")).unwrap_or_default();
                    (
                        *k,
                        select(
                            &body,
                            title,
                            [
                                ("".into(), "Default".into()),
                                ("Allow".into(), "Allow".into()),
                                ("Ask".into(), "Ask each time".into()),
                                ("Deny".into(), "Deny".into()),
                            ],
                            &value,
                        ),
                    )
                })
                .collect(),
        )
    }
    fn read(&self) -> BTreeMap<String, Policy> {
        self.0
            .iter()
            .filter_map(|(k, c)| {
                Some((
                    k.to_string(),
                    match pick(c).as_str() {
                        "Ask" => Policy::Ask,
                        "Allow" => Policy::Allow,
                        "Deny" => Policy::Deny,
                        _ => return None,
                    },
                ))
            })
            .collect()
    }
}

pub struct ProviderModels {
    pub combo: ComboBoxText,
    catalog: std::cell::RefCell<Catalog>,
    request: std::cell::Cell<u64>,
}

impl ProviderModels {
    fn selected(&self) -> Result<String> {
        let id = pick(&self.combo);
        let catalog = self.catalog.borrow();
        if !catalog.models.iter().any(|item| item.id == id) {
            return Err("Choose a model from the selected provider.".into());
        }
        Ok(id)
    }

    fn populate(&self, list: Catalog) {
        let model = &self.combo;
        let current = pick(model);
        model.remove_all();
        for item in &list.models {
            model.append(Some(&item.id), &item.id);
        }
        let only = list.models.len() == 1;
        self.catalog.replace(list);
        if current.is_empty() && only {
            model.set_active(Some(0));
        } else if !model.set_active_id(Some(&current)) {
            // Keep the draft unchanged if discovery can no longer find the saved ID.
            model.prepend(Some(&current), "Choose a model");
            model.set_active(Some(0));
        }
        model.set_sensitive(true);
    }

    fn new(app: &Rc<App>, row: &Box, provider: &ComboBoxText, saved: &str) -> Rc<Self> {
        let initial = if saved.is_empty() {
            "Choose a model"
        } else {
            saved
        };
        let model = dropdown([(saved.into(), initial.into())], saved);
        model.set_sensitive(false);
        let status = label("", "muted");
        status.set_line_wrap(true);
        status.set_max_width_chars(60);
        row.pack_start(&status, true, true, 0);
        let refresh = crate::view::tool(Icon::Refresh, "Refresh models");
        row.add(&refresh);

        let models = Rc::new(Self {
            combo: model.clone(),
            catalog: Default::default(),
            request: Default::default(),
        });
        model.connect_changed(clone!(@weak status, @weak models => move |model| {
            let list = models.catalog.borrow();
            let id = pick(model);
            if let Some(item) = list.models.iter().find(|item| item.id == id) {
                let limits = item.limits.summary();
                status.set_text(if limits.is_empty() {
                    "This provider didn’t report token limits for this model."
                } else {
                    &limits
                });
            } else if !list.models.is_empty() {
                status.set_text(if id.is_empty() {
                    "Choose a model from this provider."
                } else {
                    "The previous model is unavailable. Choose another model."
                });
            }
        }));

        let load = clone!(@weak app, @weak provider, @weak status, @weak refresh, @weak models => move || {
            models.catalog.take();
            let version = models.request.get() + 1;
            models.request.set(version);
            let id = pick(&provider);
            models.combo.set_sensitive(false);
            refresh.set_sensitive(!id.is_empty());
            let workspace = match Workspace::load(&app.config) {
                Ok(workspace) => workspace,
                Err(e) => return status.set_text(&e),
            };
            let Some(connection) = workspace.providers.get(&id).cloned() else {
                return status.set_text("Choose a saved provider to see its models.");
            };
            refresh.set_sensitive(false);
            status.set_text("Loading models…");
            glib::MainContext::default().spawn_local(clone!(@weak models, @weak refresh, @weak status => async move {
                let result = gtk::gio::spawn_blocking(move || crate::runtime::catalog(&connection)).await;
                if version != models.request.get() {
                    return;
                }
                refresh.set_sensitive(true);
                let Ok(Ok(list)) = result else {
                    return status.set_text("Couldn’t load models. Check the provider and try again.");
                };
                if list.models.is_empty() {
                    return status.set_text("This provider returned no models.");
                }
                models.populate(list);
            }));
        });
        row.connect_map(clone!(@strong load, @weak models => move |_| {
            if models.request.get() == 0 {
                load();
            }
        }));
        refresh.connect_clicked(clone!(@strong load => move |_| load()));
        provider.connect_changed(clone!(@weak model => move |_| {
            model.remove_all();
            model.append(Some(""), "Choose a model");
            model.set_active(Some(0));
            load();
        }));
        models
    }
}

pub struct ProfileFields {
    pub connection: Box,
    pub discovery: Box,
    pub generation: Box,
    pub instructions: Box,
    provider: ComboBoxText,
    pub cli_model: Entry,
    /// The approval mode new chats start with, for Claude Code and Codex.
    pub approval: Box,
    mode: ComboBoxText,
    pub native_model: Rc<ProviderModels>,
    prompt: TextView,
    temperature: Entry,
    output: Entry,
    reasoning: Entry,
    stream: CheckButton,
    memory: CheckButton,
    permissions: Permissions,
    servers: Rc<std::cell::RefCell<BTreeMap<String, CheckButton>>>,
}
impl ProfileFields {
    pub fn new(app: &Rc<App>, dialog: &Box, a: &Agent) -> Self {
        let o = &a.options;
        let w = Workspace::load(&app.config).unwrap_or_default();
        let native = a.kind == Profile::Native;
        let cli_model = input(if native { "" } else { &o.model }, "CLI default");
        let (approval, mode) = approval_field(a.kind, &o.mode);
        let provider = dropdown(
            std::iter::once((String::new(), "Choose a provider".into())).chain(
                w.providers
                    .iter()
                    .map(|(id, p)| (id.clone(), p.name.clone())),
            ),
            if native { &o.provider } else { "" },
        );
        let connection = Box::new(Horizontal, 8);
        connection.pack_start(&provider, true, true, 0);
        let add = action(&connection, "Add provider");
        add.connect_clicked(clone!(@weak app, @weak dialog, @weak provider => move |_| {
            app.add_profile_provider(&dialog, &provider);
        }));
        let discovery = Box::new(Horizontal, 10);
        let native_model = ProviderModels::new(
            app,
            &discovery,
            &provider,
            if native { &o.model } else { "" },
        );
        let generation = Box::new(Vertical, 16);
        let probe = action(&generation, "Test instructions and tools");
        let status = label(
            "Sends one test prompt. No workspace data or real tools are included.",
            "muted",
        );
        status.set_line_wrap(true);
        status.set_max_width_chars(62);
        generation.add(&status);
        probe.connect_clicked(clone!(@weak app, @weak native_model, @weak provider, @weak status => move |b| {
            let connections = match Workspace::load(&app.config) {
                Ok(w) => w.providers,
                Err(e) => return status.set_text(&e),
            };
            let Some(endpoint) = connections.get(&pick(&provider)).cloned() else {
                return status.set_text("Choose a saved provider.");
            };
            let id = match native_model.selected() {
                Ok(id) => id,
                Err(e) => return status.set_text(&e),
            };
            status.set_text("Testing the selected model…");
            b.set_sensitive(false);
            let button = b.clone();
            glib::MainContext::default().spawn_local(async move {
                let result =
                    gtk::gio::spawn_blocking(move || crate::runtime::probe(&endpoint, &id)).await;
                match result {
                    Ok(Ok(())) => {
                        status.set_text("Passed · the model used the requested tool and arguments.")
                    }
                    Ok(Err(e)) => status.set_text(&e.replace('\0', "�")),
                    Err(_) => status.set_text("Could not test the model."),
                }
                button.set_sensitive(true);
            });
        }));
        let temperature = entry(
            &generation,
            "Temperature",
            &o.temperature,
            "Provider default",
        );
        let output = entry(
            &generation,
            "Max output tokens",
            &o.output.to_string(),
            "0 for automatic",
        );
        let reasoning = entry(
            &generation,
            "Reasoning effort",
            &o.reasoning,
            "Provider default",
        );
        let stream = check(&generation, "Stream replies as they arrive", o.stream);
        let server_header = Box::new(Horizontal, 8);
        server_header.pack_start(&label("MCP servers", "section"), true, true, 0);
        let add_server = action(&server_header, "Add server");
        generation.add(&server_header);
        let list = Box::new(Vertical, 8);
        generation.add(&list);
        let servers = Rc::new(std::cell::RefCell::new(BTreeMap::new()));
        for name in w.servers.keys() {
            let toggle = check(&list, name, o.servers.contains(name));
            servers.borrow_mut().insert(name.clone(), toggle);
        }
        add_server.connect_clicked(
            clone!(@weak app, @weak dialog, @weak list, @weak servers => move |_| {
                app.add_profile_server(&dialog, move |name| {
                    let toggle = check(&list, name, false);
                    toggle.show();
                    servers.borrow_mut().insert(name.to_owned(), toggle);
                });
            }),
        );
        let instructions = Box::new(Vertical, 16);
        let prompt = text(&instructions, "Profile instructions", &o.instructions);
        note(
            &instructions,
            "Ryn appends these instructions to the CLI prompt or uses them as the system prompt for Ryn Native.",
        );
        let reset = action(&instructions, "Restore default");
        reset.connect_clicked(clone!(@weak prompt=>move |_|prompt.buffer().unwrap().set_text("")));
        let memory = check(&instructions, "Use memory in managed chats", !o.no_memory);
        let permissions = Permissions::new(&instructions, &o.permissions, false);
        Self {
            connection,
            discovery,
            generation,
            instructions,
            provider,
            cli_model,
            approval,
            mode,
            native_model,
            prompt,
            temperature,
            output,
            reasoning,
            stream,
            memory,
            permissions,
            servers,
        }
    }
    /// Offers the modes of `kind`, keeping the choice when it still applies.
    pub fn show_modes(&self, kind: Profile) {
        fill_modes(&self.mode, kind, &pick(&self.mode));
    }
    pub fn read(&self, kind: Profile, managed: bool) -> Result<Options> {
        if kind == Profile::Custom {
            return Ok(Options::default());
        }
        let (provider, model) = if kind == Profile::Native {
            (pick(&self.provider), self.native_model.selected()?)
        } else {
            (String::new(), self.cli_model.text().trim().into())
        };
        Ok(Options {
            provider,
            model,
            instructions: content(&self.prompt),
            managed,
            temperature: self.temperature.text().trim().into(),
            output: self
                .output
                .text()
                .trim()
                .parse()
                .map_err(|_| "Use a number for output tokens.")?,
            reasoning: self.reasoning.text().trim().into(),
            mode: if crate::modes::list(kind).is_empty() {
                String::new()
            } else {
                pick(&self.mode)
            },
            stream: self.stream.is_active(),
            no_memory: !self.memory.is_active(),
            permissions: self.permissions.read(),
            servers: self
                .servers
                .borrow()
                .iter()
                .filter(|(_, c)| c.is_active())
                .map(|(n, _)| n.clone())
                .collect(),
        })
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Section {
    Orchestrator,
    Projects,
    Instructions,
    Memory,
    Skills,
    Context,
    Profiles,
    Providers,
    Servers,
    Usage,
}
use Section::*;

impl Section {
    fn item(self) -> (&'static str, Icon) {
        match self {
            Orchestrator => ("Orchestrator", Icon::Agents),
            Projects => ("Projects", Icon::Folder),
            Instructions => ("Instructions", Icon::Edit),
            Skills => ("Skills", Icon::Shell),
            Memory => ("Memory", Icon::History),
            Context => ("Context", Icon::Settings),
            Profiles => ("Agent profiles", Icon::Agents),
            Providers => ("Providers", Icon::Database),
            Servers => ("MCP servers", Icon::Shell),
            Usage => ("Usage & diagnostics", Icon::Activity),
        }
    }
}

pub struct SettingsPanel {
    pub page: Box,
    pub draft: crate::modal::Draft,
    links: Vec<(Section, gtk::RadioButton)>,
    current: std::cell::Cell<Section>,
    content: Box,
}

impl SettingsPanel {
    pub fn new<const N: usize>(sections: [Section; N]) -> Self {
        let page = styled(Box::new(Horizontal, 0), "workspace");
        let rail = styled(Box::new(Vertical, 3), "workspace-rail");
        let mut links = Vec::new();
        for section in sections {
            if section == Usage {
                rail.add(&gtk::Separator::new(Horizontal));
            }
            let (name, shape) = section.item();
            let item = Box::new(Horizontal, 9);
            item.add(&icon(shape, 16));
            item.add(&label(name, "nav-label"));
            let link = styled(gtk::RadioButton::new(), "nav");
            link.set_mode(false);
            link.join_group(links.first().map(|(_, button)| button));
            link.add(&item);
            if let Some(a) = link.accessible() {
                a.set_name(name);
            }
            rail.add(&link);
            links.push((section, link));
        }
        let nav = gtk::ScrolledWindow::new(gtk::Adjustment::NONE, gtk::Adjustment::NONE);
        nav.set_policy(gtk::PolicyType::Never, gtk::PolicyType::Automatic);
        nav.add(&rail);
        page.add(&nav);
        let content = Box::new(Vertical, 0);
        page.pack_start(&content, true, true, 0);
        Self {
            page,
            links,
            draft: Default::default(),
            content,
            current: std::cell::Cell::new(sections[0]),
        }
    }
}

fn field_pair(form: &Box, fields: [(&str, &gtk::Widget); 2]) {
    let pair = Box::new(Horizontal, 14);
    pair.set_homogeneous(true);
    for (title, field) in fields {
        let column = Box::new(Vertical, 6);
        let heading = label(title, "section");
        heading.set_mnemonic_widget(Some(field));
        column.add(&heading);
        column.add(field);
        pair.add(&column);
    }
    form.add(&pair);
}

fn options(form: &Box) -> Box {
    let group = styled(Box::new(Vertical, 0), "workspace-options");
    form.add(&group);
    group
}

fn toggle(form: &Box, title: &str, active: bool) -> gtk::Switch {
    let line = styled(Box::new(Horizontal, 12), "workspace-toggle");
    let switch = gtk::Switch::new();
    switch.set_valign(gtk::Align::Center);
    switch.set_active(active);
    if let Some(a) = switch.accessible() {
        a.set_name(title);
    }
    line.pack_start(&label(title, "toggle-label"), true, true, 0);
    line.add(&switch);
    form.add(&line);
    switch
}

fn primary(header: &Box, title: &str) -> Button {
    let save = button("start", &gtk::Label::new(Some(title)));
    header.add(&save);
    save
}

impl App {
    pub fn connect_settings_sections(app: &Rc<Self>) {
        let settings = &app.ui.settings;
        for panel in [&settings.workspace, &settings.agents] {
            for &(section, ref link) in &panel.links {
                link.connect_toggled(clone!(@weak app => move |link| {
                    if link.is_active() && app.settings_panel(section).current.get() != section {
                        app.settings_page(section, "");
                    }
                }));
            }
        }
        settings
            .tabs
            .connect_switch_page(clone!(@weak app => move |_, page, _| {
                let settings = &app.ui.settings;
                if !settings.modal.is_open() {
                    return;
                }
                if page == settings.workspace.page.upcast_ref::<gtk::Widget>() {
                    app.settings_page(Orchestrator, "");
                } else if page == settings.agents.page.upcast_ref::<gtk::Widget>() {
                    app.settings_page(Profiles, "");
                }
            }));
    }

    fn settings_panel(&self, section: Section) -> &SettingsPanel {
        match section {
            Profiles | Providers | Servers => &self.ui.settings.agents,
            _ => &self.ui.settings.workspace,
        }
    }

    pub fn settings_page(self: &Rc<Self>, section: Section, target: &str) {
        let panel = self.settings_panel(section);
        panel.draft.clear();
        if panel.current.replace(section) == Servers {
            self.ui.settings.bridge.detach();
        }
        if let Some((_, link)) = panel.links.iter().find(|(s, _)| *s == section) {
            link.set_active(true);
        }
        let page = &panel.content;
        clear(page);
        if section == Profiles {
            let profiles = &self.ui.settings.profiles;
            page.pack_start(&profiles.page, true, true, 0);
            if profiles.page.visible_child_name().as_deref() != Some("login") {
                self.refresh_profiles();
            }
            page.show_all();
            return;
        }
        let header = styled(Box::new(Horizontal, 10), "workspace-header");
        header.pack_start(&label(section.item().0, "workspace-title"), true, true, 0);
        page.add(&header);
        let scroll = gtk::ScrolledWindow::new(gtk::Adjustment::NONE, gtk::Adjustment::NONE);
        scroll.set_policy(gtk::PolicyType::Automatic, gtk::PolicyType::Automatic);
        let form = styled(Box::new(Vertical, 14), "workspace-form");
        scroll.add(&form);
        page.pack_start(&scroll, true, true, 0);
        let build = || {
            let w = Workspace::load(&self.config)?;
            match section {
                Profiles => unreachable!(),
                Orchestrator => self.orchestration(&header, &form, w),
                Providers | Servers | Memory => self.records(&header, &form, section, &w, target),
                Projects => self.project_form(&header, &form, w, target),
                Instructions => self.instructions_form(&header, &form, w),
                Skills => self.skills_form(&header, &form),
                Context => self.context_form(&header, &form, w),
                Usage => self.usage_form(&form)?,
            };
            Ok::<(), String>(())
        };
        if let Err(e) = build() {
            note(&form, &e)
        }
        page.show_all();
    }
    pub(crate) fn save_work(self: &Rc<Self>, w: &Workspace) -> Result<()> {
        let old = Workspace::load(&self.config)?;
        let previous = self.chats.borrow().get(MAIN).cloned();
        if let Some(ref c) = previous
            && c.busy()
            && (old.profile != w.profile || old.model != w.model || old.reasoning != w.reasoning)
        {
            return Err("Stop the current orchestrator turn first.".into());
        }
        w.save(&self.config)?;
        if let Some(c) = previous
            && !c.busy()
            && w.resolve(&self.agents.borrow(), None, "", "").ok().as_ref()
                != Some(&c.selected_agent())
        {
            let visible = self.ui.pages.visible_child().as_ref() == Some(c.page.upcast_ref());
            self.dismiss_chat(&c);
            if visible {
                self.open_main();
                if let Some(next) = self.chats.borrow().get(MAIN) {
                    next.copy_draft_from(&c);
                }
            }
        }
        Ok(())
    }
    fn save_button(
        self: &Rc<Self>,
        header: &Box,
        fields: &impl IsA<gtk::Widget>,
        apply: impl Fn(&mut Workspace) -> Result<()> + 'static,
    ) {
        self.ui.settings.workspace.draft.track(fields);
        let b = primary(header, "Save changes");
        let app = self;
        b.connect_clicked(clone!(@weak app => move |b| {
            let save = || {
                let mut w = Workspace::load(&app.config)?;
                apply(&mut w)?;
                app.save_work(&w)
            };
            match save() {
                Ok(()) => {
                    app.ui.settings.workspace.draft.mark_saved();
                    b.set_label("✓ Saved");
                    glib::timeout_add_local_once(
                        std::time::Duration::from_millis(1300),
                        clone!(@weak b=>move ||b.set_label("Save changes")),
                    );
                }
                Err(e) => app.error(&e),
            }
        }));
    }
    fn orchestration(self: &Rc<Self>, header: &Box, form: &Box, w: Workspace) {
        let profile = dropdown(profiles(self), &w.profile);
        let model = input(&w.model, "Use profile model");
        field_pair(
            form,
            [
                ("Profile", profile.upcast_ref()),
                ("Model override", model.upcast_ref()),
            ],
        );
        note(
            form,
            "Switching profiles keeps this chat. On your next turn, the new provider receives recent context and relevant memories.",
        );

        let instructions = Box::new(Vertical, 6);
        let heading = Box::new(Horizontal, 8);
        heading.pack_start(
            &label("Orchestrator instructions", "section"),
            true,
            true,
            0,
        );
        let reset = Box::new(Horizontal, 5);
        reset.add(&icon(Icon::Refresh, 14));
        reset.add(&gtk::Label::new(Some("Restore default")));
        let restore = button("workspace-reset", &reset);
        heading.add(&restore);
        instructions.add(&heading);
        let prompt = editor(&instructions, &w.role);
        restore
            .connect_clicked(clone!(@weak prompt=>move |_|prompt.buffer().unwrap().set_text(ROLE)));
        form.add(&instructions);

        let tasks = Box::new(Vertical, 7);
        tasks.add(&label("Delegated tasks", "section"));
        let options = options(&tasks);
        let monitor = toggle(&options, "Include task status in context", w.monitor);
        let alerts = Box::new(Vertical, 0);
        let notify = toggle(&alerts, "Flag the window when a task finishes", w.notify);
        let follow = toggle(&alerts, "Report completed work automatically", w.follow_up);
        alerts.set_sensitive(w.monitor);
        monitor.connect_active_notify(
            clone!(@weak alerts => move |s|alerts.set_sensitive(s.is_active())),
        );
        options.add(&alerts);
        note(
            &tasks,
            "Automatic reports use extra model turns. Delegated CLI chats run in managed mode. Only delegate to trusted project folders.",
        );
        form.add(&tasks);
        let perms = Permissions::new(form, &w.permissions, true);
        let weak = Rc::downgrade(self);
        self.save_button(header, form, move |w| {
            if w.profile != pick(&profile) || w.model != model.text().trim() {
                w.reasoning = None;
            }
            w.profile = pick(&profile);
            w.model = model.text().trim().into();
            w.role = content(&prompt);
            w.monitor = monitor.is_active();
            w.notify = notify.is_active();
            w.follow_up = follow.is_active();
            w.permissions = perms.read();
            if !w.profile.is_empty()
                && let Some(app) = weak.upgrade()
                && w.resolve(&app.agents.borrow(), None, "", "")?.kind == Profile::Custom
            {
                return Err("Choose a managed profile.".into());
            }
            Ok(())
        });
        let app = self;
        form.add(&gtk::Separator::new(Horizontal));
        let reset = action(form, "Clear orchestrator conversation…");
        reset.style_context().add_class("workspace-danger");
        reset.connect_clicked(clone!(@weak app=>move |_|app.reset_main()));
    }
    fn reset_main(self: &Rc<Self>) {
        let chat = self.chats.borrow().get(MAIN).cloned();
        if chat.as_ref().is_some_and(|c| c.busy()) {
            return self.error("Stop the current turn before clearing this history.");
        }
        if self.confirm("Clear the orchestrator transcript and summaries in Ryn? Saved memories, project chats and CLI history will stay intact.","Clear conversation"){
            match History::open(&self.data).and_then(|db|db.delete(MAIN)){
                Ok(())=>if let Some(chat)=chat{self.dismiss_chat(&chat)},
                Err(e)=>self.error(&e),
            }
        }
    }
    fn context_form(self: &Rc<Self>, header: &Box, form: &Box, w: Workspace) {
        let options = options(form);
        let memory = toggle(&options, "Use local memory", w.memory);
        let summaries = toggle(
            &options,
            "Save editable excerpts every 12 messages",
            w.summaries,
        );
        let recent = entry(
            form,
            "Recent characters",
            &w.recent.to_string(),
            "512–500000",
        );
        let recall = entry(form, "Memory characters", &w.recall.to_string(), "0–100000");
        let rounds = entry(form, "Native tool rounds", &w.rounds.to_string(), "1–32");
        note(
            form,
            "These limits apply to Ryn’s context and handovers. External harnesses manage their own windows. Chat history is kept locally even when memory is off.",
        );
        self.save_button(header, form, move |w| {
            let number = |e: &Entry| {
                e.text()
                    .trim()
                    .parse::<usize>()
                    .map_err(|_| "Enter whole numbers.")
            };
            w.memory = memory.is_active();
            w.summaries = summaries.is_active();
            w.recent = number(&recent)?;
            w.recall = number(&recall)?;
            w.rounds = number(&rounds)?;
            Ok(())
        });
    }
    fn picker(
        self: &Rc<Self>,
        form: &Box,
        page: Section,
        items: Vec<(String, String)>,
        target: &str,
    ) {
        let combo = dropdown(items, target);
        if let Some(a) = combo.accessible() {
            a.set_name(page.item().0);
        }
        form.add(&combo);
        let app = self;
        combo.connect_changed(clone!(@weak app=>move |c|app.settings_page(page,&pick(c))));
    }
    fn projects_list(&self) -> Vec<(String, String)> {
        self.project_links
            .borrow()
            .iter()
            .map(|(p, _)| (p.to_string_lossy().into_owned(), crate::display_path(p)))
            .collect()
    }
    fn project_form(self: &Rc<Self>, header: &Box, form: &Box, w: Workspace, target: &str) {
        let paths = self.projects_list();
        if paths.is_empty() {
            return note(form, "Add a project from Home to configure its defaults.");
        }
        let path = if target.is_empty() {
            self.folder
                .borrow()
                .as_ref()
                .filter(|p| self.registered(p))
                .map(|p| crate::git::project_of(p))
                .unwrap_or_else(|| paths[0].0.clone().into())
        } else {
            crate::git::project_of(Path::new(target))
        };
        self.picker(form, Projects, paths, &path.to_string_lossy());
        let p = w.project(&path);
        let mut items = profiles(self);
        items.extend(
            self.agents
                .borrow()
                .iter()
                .filter(|a| a.kind == Profile::Custom)
                .map(|a| (a.id.clone(), a.name.clone())),
        );
        let profile = dropdown(items, &p.profile);
        let model = input(&p.model, "Use profile model");
        field_pair(
            form,
            [
                ("Default profile", profile.upcast_ref()),
                ("Default model", model.upcast_ref()),
            ],
        );
        let instructions = text(form, "Project instructions", &p.instructions);
        let options = options(form);
        let private = toggle(
            &options,
            "Exclude this project from orchestration",
            p.private,
        );
        let memory = toggle(&options, "Enable project memory", !p.no_memory);
        let own_worktrees = input(
            &shown_folder(&p.worktrees),
            &crate::display_path(&w.worktree_folder(&path, &self.data)),
        );
        let all_worktrees = input(
            &shown_folder(&w.worktrees),
            &crate::display_path(&self.data.join("worktrees")),
        );
        field_pair(
            form,
            [
                ("Worktree folder", own_worktrees.upcast_ref()),
                ("For all projects", all_worktrees.upcast_ref()),
            ],
        );
        note(
            form,
            "New worktrees go in a folder per project inside the folder for all projects. Set this project’s own folder to keep its worktrees elsewhere, such as beside it.",
        );
        let list = section(form, "Limit available profiles");
        note(&list, "Leave all unchecked to allow all profiles.");
        let choices = self
            .agents
            .borrow()
            .iter()
            .map(|a| {
                (
                    a.id.clone(),
                    check(&list, &a.name, p.allowed.contains(&a.id)),
                )
            })
            .collect::<Vec<_>>();
        self.save_button(header, form, move |w| {
            let project = Project {
                profile: pick(&profile),
                model: model.text().trim().into(),
                instructions: content(&instructions),
                private: private.is_active(),
                no_memory: !memory.is_active(),
                worktrees: folder_setting(&own_worktrees)?,
                allowed: choices
                    .iter()
                    .filter(|(_, c)| c.is_active())
                    .map(|(id, _)| id.clone())
                    .collect(),
            };
            if !project.allowed.is_empty()
                && !project.profile.is_empty()
                && !project.allowed.contains(&project.profile)
            {
                return Err("Include the selected default in available profiles.".into());
            }
            w.projects.insert(path.clone(), project);
            w.worktrees = folder_setting(&all_worktrees)?;
            Ok(())
        });
    }
    fn instructions_form(self: &Rc<Self>, header: &Box, form: &Box, w: Workspace) {
        let global = text(form, "Global instructions", &w.global);
        let mut available = profiles(self);
        available[0].1 = "Use role or project default".into();
        let profile = dropdown(available, "");
        let project = dropdown(
            std::iter::once((String::new(), "Orchestrator".into())).chain(self.projects_list()),
            "",
        );
        field_pair(
            form,
            [
                ("Preview profile", profile.upcast_ref()),
                ("Preview role", project.upcast_ref()),
            ],
        );
        note(
            form,
            "Preview shows the saved profile and role with your global draft. Harness defaults, live task status and retrieved memories are separate.",
        );
        let view = text(form, "Effective instructions supplied by Ryn", "");
        view.set_editable(false);
        let app = self;
        let size = label("", "muted");
        form.add(&size);
        let update = clone!(@weak app, @weak view, @weak profile, @weak project, @weak global, @weak size => move || {
            let mut w = w.clone();
            w.global = content(&global);
            let project = pick(&project);
            let folder = (!project.is_empty()).then(|| PathBuf::from(project));
            let agent = w.resolve(&app.agents.borrow(), folder.as_deref(), &pick(&profile), "");
            let prompt = match agent {
                Ok(a) if a.kind == Profile::Custom => {
                    "Custom CLI profiles do not receive Ryn instructions.".into()
                }
                Ok(a) => w.instructions(&a, folder.as_deref()),
                Err(e) => e,
            };
            let count = prompt.chars().count();
            size.set_text(&format!(
                "{count} characters · about {} tokens at four characters per token",
                count.div_ceil(4)
            ));
            view.buffer().unwrap().set_text(&prompt);
        });
        update();
        for c in [profile, project] {
            let update = update.clone();
            c.connect_changed(move |_| update());
        }
        global.buffer().unwrap().connect_changed(move |_| update());
        self.save_button(header, &global.clone(), move |w| {
            w.global = content(&global);
            Ok(())
        });
    }
    fn usage_form(&self, form: &Box) -> Result<()> {
        note(
            form,
            "Managed chats · reported tokens only. Streaming providers may omit usage. CLI accounts and provider billing remain authoritative.",
        );
        let db = History::open(&self.data)?;
        let usage = db.0.query(
            "SELECT profile,model,sum(turns),sum(tokens) FROM run_usage GROUP BY profile,model",
            &[],
        )?;
        if usage.is_empty() {
            note(form, "No usage recorded yet.");
        }
        for row in usage {
            note(
                form,
                &format!(
                    "{} · {} · {} turns · {} reported tokens",
                    row[0], row[1], row[2], row[3]
                ),
            )
        }
        form.add(&label("Assigned work", "section"));
        let tasks = self.visible_tasks(&db, &Workspace::load(&self.config)?)?;
        if tasks.is_empty() {
            note(form, "No assigned tasks.");
        }
        for r in tasks {
            note(form, &format!("{} · {} · {}\n{}", r[2], r[1], r[3], r[4]))
        }
        form.add(&label("Local storage", "section"));
        note(
            form,
            &format!(
                "Database · {}\nConfiguration · {}",
                self.data.join("ryn.db").display(),
                self.config.display()
            ),
        );
        Ok(())
    }
}
