use super::{AgentPanel, action, choice, show_error};
use crate::view::Describe;
use crate::{
    App,
    credentials::Changes,
    icons::{Icon, icon},
    profile::{Agent, Config, Profile, path_input},
    settings::Editor,
    transitions,
    view::{button, clipped, label, styled, tool},
};
use gtk::{
    Box, Button, Entry,
    Orientation::{Horizontal, Vertical},
    RadioButton,
    glib::{self, clone},
    prelude::*,
};
use std::{cell::RefCell, rc::Rc};

fn entry(hint: &str, text: &str) -> Entry {
    let input = styled(Entry::new(), "agent-entry");
    input.set_width_chars(8);
    input.set_placeholder_text(Some(hint));
    input.set_text(text);
    input
}

fn field(title: &str, widget: &impl IsA<gtk::Widget>) -> Box {
    let col = Box::new(Vertical, 9);
    let heading = label(title, "section");
    heading.set_mnemonic_widget(Some(widget));
    col.add(&heading);
    col.add(widget);
    col
}

fn columns(items: &[&dyn AsRef<gtk::Widget>]) -> Box {
    let row = Box::new(Horizontal, 12);
    row.set_homogeneous(true);
    for item in items {
        row.add(item.as_ref());
    }
    row
}

fn mode(title: &str, detail: &str, group: Option<&RadioButton>) -> RadioButton {
    let radio = styled(RadioButton::new(), "profile-mode");
    radio.join_group(group);
    let text = Box::new(Vertical, 4);
    text.add(&label(title, "profile-mode-title"));
    text.add(&label(detail, "muted"));
    radio.add(&text);
    if let Some(a) = radio.accessible() {
        a.set_name(title);
        a.set_description(detail);
    }
    radio
}

fn optional(widget: &impl IsA<gtk::Widget>) {
    widget.show_all();
    widget.set_no_show_all(true);
}

fn settings_link(
    stack: &gtk::Stack,
    links: &Box,
    back: &Button,
    shape: Icon,
    title: &str,
    detail: &str,
    content: &Box,
) -> Button {
    let line = Box::new(Horizontal, 10);
    line.add(&icon(shape, 17));
    line.add(&label(title, "section"));
    let summary = label(detail, "muted");
    summary.set_xalign(1.);
    summary.set_ellipsize(gtk::pango::EllipsizeMode::End);
    line.pack_start(&summary, true, true, 0);
    line.add(&icon(Icon::ChevronRight, 14));
    let open = button("profile-link", &line);
    optional(&open);
    links.add(&open);

    let page = Box::new(Vertical, 20);
    page.add(&label(title, "profile-name"));
    page.add(content);
    stack.add(&page);
    open.connect_clicked(clone!(@weak stack, @weak page, @weak back => move |_| {
        stack.set_visible_child(&page);
        back.show();
        if page.focus_child().is_none() {
            page.child_focus(gtk::DirectionType::TabForward);
        }
    }));
    back.connect_clicked(clone!(@weak stack, @weak open, @weak page => move |back| {
        if stack.visible_child().as_ref() != Some(page.upcast_ref()) {
            return;
        }
        back.hide();
        stack.set_visible_child_name("setup");
        open.grab_focus();
    }));
    open
}

fn suggested_name(kind: Profile, agents: &[Agent]) -> String {
    let base = kind.name();
    let mut suggestion = base.to_owned();
    let mut count = 2;
    while agents
        .iter()
        .any(|a| a.name.eq_ignore_ascii_case(&suggestion))
    {
        suggestion = format!("{base} {count}");
        count += 1;
    }
    suggestion
}

fn path_field(dialog: &Box, title: &'static str, input: &Entry, folder: bool) -> Box {
    let row = Box::new(Horizontal, 8);
    row.pack_start(input, true, true, 0);
    let browse = action("Browse…");
    browse.connect_clicked(clone!(@weak dialog, @weak input => move |_| {
        let mode=if folder{crate::picker::Mode::Folder}else{crate::picker::Mode::File};
        if let Some(path)=crate::picker::choose(&dialog,title,"Choose",mode,path_input(&input.text())){
            input.set_text(&path.to_string_lossy());
        }
    }));
    row.add(&browse);
    field(title, &row)
}

#[derive(Clone)]
enum Source {
    Text,
    Secret(Option<String>),
    Mapping,
}

struct Variable {
    row: Box,
    key: Entry,
    value: Entry,
    source: Source,
}

#[derive(Clone, Default)]
struct Variables(Rc<RefCell<Vec<Variable>>>);

impl Variables {
    fn add(&self, container: &Box, source: Source, key: &str, value: &str) {
        let row = Box::new(Horizontal, 8);
        let (title, hint) = match source {
            Source::Mapping => ("Set", "File key"),
            Source::Text => ("Plain text", "Value"),
            Source::Secret(None) => ("Secret", "Save in wallet"),
            Source::Secret(Some(_)) => ("Secret", "Saved • leave blank to keep"),
        };
        let key = entry(
            if matches!(source, Source::Mapping) {
                "Target key"
            } else {
                "Variable name"
            },
            key,
        );
        let value = entry(hint, value);
        if matches!(source, Source::Secret(_)) {
            value.set_visibility(false);
            value.set_input_purpose(gtk::InputPurpose::Password);
        }
        let tag = label(title, "muted");
        tag.set_width_chars(10);
        row.add(&tag);
        row.pack_start(&key, true, true, 0);
        if matches!(source, Source::Mapping) {
            row.add(&label("←", "muted"));
        }
        row.pack_start(&value, true, true, 0);
        let remove = tool(Icon::Close, "Remove variable");
        row.add(&remove);
        let weak = Rc::downgrade(&self.0);
        remove.connect_clicked(clone!(@weak container, @weak row => move |_| {
            if let Some(vars) = weak.upgrade() { vars.borrow_mut().retain(|v| v.row != row); }
            container.remove(&row);
        }));
        container.add(&row);
        row.show_all();
        if container.is_mapped() {
            key.grab_focus();
            transitions::enter(&row);
        }
        self.0.borrow_mut().push(Variable {
            row,
            key,
            value,
            source,
        });
    }

    fn section(&self, title: &str, mapping: bool) -> (Box, Box) {
        let section = Box::new(Vertical, 6);
        let header = Box::new(Horizontal, 6);
        header.pack_start(&label(title, "section"), true, true, 0);
        let rows = Box::new(Vertical, 6);
        let add = |text, source: Source| {
            let insert = action(text);
            let vars = self.clone();
            insert.connect_clicked(
                clone!(@weak rows => move |_| vars.add(&rows,source.clone(),"","")),
            );
            header.add(&insert);
        };
        if mapping {
            add("+ Mapping", Source::Mapping);
        } else {
            add("+ Variable", Source::Text);
            add("+ Secret", Source::Secret(None));
        }
        section.add(&header);
        section.add(&rows);
        (section, rows)
    }

    fn collect(&self, config: &mut Config) -> Result<Changes, String> {
        let mut changes = vec![];
        let mut names = std::collections::HashSet::new();
        for var in self.0.borrow().iter() {
            let key = var.key.text().trim().to_owned();
            let value = var.value.text().to_string();
            if !names.insert(key.clone()) {
                return Err("Duplicate environment variable.".into());
            }
            match &var.source {
                Source::Mapping => {
                    config.mappings.insert(key, value.trim().into());
                }
                Source::Text => {
                    config.variables.insert(key, value);
                }
                Source::Secret(previous) => {
                    let id = if value.is_empty() {
                        previous.clone().ok_or("Enter a secret value.")?
                    } else {
                        let id = glib::uuid_string_random().to_string();
                        changes.push((id.clone(), value));
                        id
                    };
                    config.secrets.insert(key, id);
                }
            }
        }
        Ok(changes)
    }
}

fn kind(claude: &RadioButton, other: &RadioButton, native: &RadioButton) -> Profile {
    if native.is_active() {
        return Profile::Native;
    }
    if other.is_active() {
        Profile::Custom
    } else if claude.is_active() {
        Profile::Claude
    } else {
        Profile::Codex
    }
}

impl App {
    pub fn edit_agent(self: &Rc<Self>, index: Option<usize>) {
        let agent = index
            .map(|i| self.agents.borrow()[i].clone())
            .unwrap_or_else(|| Profile::Codex.into());
        let (title, save_label) = if index.is_some() {
            ("Edit profile", "Save changes")
        } else {
            ("Add profile", "Create profile")
        };
        let editor = Editor::new(&self.ui.window, Icon::Agents, title, save_label);
        let dialog = editor.dialog.clone();
        dialog.style_context().add_class("profile-editor");
        dialog.set_size_request(
            700,
            AgentPanel::editor_height(self.ui.window.allocated_height()),
        );
        self.ui.settings.profiles.editor.set(Some(&dialog));
        let stack = transitions::stack();
        stack.set_homogeneous(false);
        editor.form.add(&stack);
        let setup = Box::new(Vertical, 22);
        stack.add_named(&setup, "setup");

        let codex = choice("Codex", Some(Icon::Codex), None);
        let claude = choice("Claude", Some(Icon::Claude), Some(&codex));
        let native = choice("Ryn Native", Some(Icon::Mark), Some(&codex));
        let other = choice("Custom", Some(Icon::Shell), Some(&codex));
        let types = styled(
            columns(&[&codex, &claude, &native, &other]),
            "profile-agents",
        );
        let agent_row = Box::new(Vertical, 9);
        let heading = Box::new(Horizontal, 12);
        heading.pack_start(&label("Agent", "section"), true, true, 0);
        let help = label("", "muted");
        heading.add(&help);
        agent_row.add(&heading);
        agent_row.add(&types);
        setup.add(&agent_row);

        let fields = Rc::new(crate::preferences::ProfileFields::new(
            self, &dialog, &agent,
        ));
        let connection = field("Provider", &fields.connection);
        optional(&connection);
        setup.add(&connection);
        let name = entry("", if index.is_some() { &agent.name } else { "" });
        name.set_max_length(40);
        let cli_model = field("Model", &fields.cli_model);
        let native_model = field("Model", &fields.native_model.combo);
        optional(&cli_model);
        optional(&native_model);
        let identity = columns(&[&field("Profile name", &name), &cli_model, &native_model]);
        setup.add(&identity);
        let discovery = fields.discovery.clone();
        optional(&discovery);
        setup.add(&discovery);

        let terminal = mode("Terminal", "Use the CLI directly.", None);
        let managed = mode(
            "Managed chat",
            "Use Ryn’s composer and tools.",
            Some(&terminal),
        );
        managed.set_active(agent.options.managed);
        let chat_mode = field("Chat mode", &columns(&[&terminal, &managed]));
        optional(&chat_mode);
        setup.add(&chat_mode);
        let approval = field("Approval mode", &fields.approval);
        optional(&approval);
        setup.add(&approval);

        let cli = Box::new(Vertical, 18);
        let default = choice("Default", None, None);
        let custom = choice("Custom", None, Some(&default));
        let configuration = field("Configuration", &columns(&[&default, &custom]));
        optional(&configuration);
        cli.add(&configuration);
        let cli_hint = label("", "muted");
        cli_hint.set_line_wrap(true);
        cli_hint.set_max_width_chars(68);
        cli.add(&cli_hint);
        let config = agent.custom.clone().unwrap_or_default();
        let directory = entry(
            "Use the CLI default",
            agent
                .directory
                .as_ref()
                .and_then(|p| p.to_str())
                .unwrap_or(""),
        );

        let advanced = Box::new(Vertical, 14);
        let executable = entry("", &config.executable);
        let arguments = entry("Optional flags and values", &config.arguments);
        let command = columns(&[
            &field("Executable", &executable),
            &field("Arguments", &arguments),
        ]);
        let custom_command = Box::new(Vertical, 0);
        optional(&custom_command);
        setup.add(&custom_command);
        let cli_command = Box::new(Vertical, 0);
        optional(&cli_command);
        cli.add(&cli_command);
        command.show_all();
        cli_command.add(&command);
        cli.add(&path_field(&dialog, "CLI config folder", &directory, true));
        let variables = Variables::default();
        let (vars, rows) = variables.section("Environment variables", false);
        for (key, value) in &config.variables {
            variables.add(&rows, Source::Text, key, value);
        }
        for (key, id) in &config.secrets {
            variables.add(&rows, Source::Secret(Some(id.clone())), key, "");
        }
        advanced.add(&vars);
        advanced.add(&label(
            "Use Secret for keys and tokens. Plain text values are saved in profiles.json.",
            "muted",
        ));
        let file = entry(
            "Optional path to a file with KEY=value lines",
            config
                .env_file
                .as_ref()
                .and_then(|p| p.to_str())
                .unwrap_or(""),
        );
        advanced.add(&path_field(&dialog, "Environment file", &file, false));
        let (maps, rows) = variables.section("Import only mapped keys", true);
        for (target, source) in &config.mappings {
            variables.add(&rows, Source::Mapping, target, source);
        }
        advanced.add(&maps);
        advanced.add(&label(
            "Map a target on the left to a file key on the right. Leave empty to import all keys.",
            "muted",
        ));
        let required = entry(
            "Optional path relative to the CLI config folder",
            &config.required_file,
        );
        advanced.add(&field("Required config file", &required));
        let check = entry("Optional command", &config.check);
        let login = entry("Optional command", &config.login);
        advanced.add(&columns(&[
            &field("Connection check", &check),
            &field("Login command", &login),
        ]));
        let hint = label(
            "Checks run automatically when profiles refresh. Use trusted commands only. Exit code 0 means connected.",
            "muted",
        );
        hint.set_line_wrap(true);
        hint.set_max_width_chars(70);
        advanced.add(&hint);
        optional(&advanced);
        cli.add(&advanced);
        let links = styled(Box::new(Vertical, 0), "profile-links");
        setup.add(&links);
        let actions = &editor.actions;
        let caption = Box::new(Horizontal, 8);
        caption.add(&icon(Icon::Back, 16));
        caption.add(&gtk::Label::new(Some("Back to profile")));
        let back = button("profile-back", &caption);
        optional(&back);
        back.hide();
        actions.add(&back);
        let cli_link = settings_link(
            &stack,
            &links,
            &back,
            Icon::Settings,
            "CLI settings",
            "Config folder, command and environment",
            &cli,
        );
        let generation_link = settings_link(
            &stack,
            &links,
            &back,
            Icon::Settings,
            "Generation and external tools",
            "Output, streaming and MCP",
            &fields.generation,
        );
        let instructions_link = settings_link(
            &stack,
            &links,
            &back,
            Icon::Edit,
            "Instructions and permissions",
            "Prompt, memory and tools",
            &fields.instructions,
        );
        match agent.kind {
            Profile::Native => native.set_active(true),
            Profile::Claude => claude.set_active(true),
            Profile::Custom => other.set_active(true),
            _ => codex.set_active(true),
        }
        custom.set_active(agent.custom.is_some() && agent.kind != Profile::Custom);
        let has_secrets = !config.secrets.is_empty();
        let app = self;
        let automatic_name = Rc::new(std::cell::Cell::new(index.is_none()));
        name.connect_changed(clone!(@strong automatic_name => move |_| automatic_name.set(false)));
        let update = clone!(
            @weak app, @weak native, @weak claude, @weak other, @weak custom,
            @weak name, @weak help, @weak cli_model, @weak native_model, @weak chat_mode,
            @weak connection, @weak discovery, @weak cli_link, @weak generation_link,
            @weak instructions_link, @weak directory, @weak configuration, @weak cli_hint,
            @weak custom_command, @weak cli_command, @weak command, @weak executable, @weak advanced,
            @weak approval, @strong fields
            => move || {
            let kind = kind(&claude, &other, &native);
            let local = kind == Profile::Native;
            let program = kind == Profile::Custom;
            let cli = !local && !program;
            let manual = cli && custom.is_active();
            help.set_text(match kind {
                Profile::Native => "Connect to an OpenAI-compatible model.",
                Profile::Custom => "Run a terminal command without chat capture.",
                _ if manual => "Uses your custom CLI configuration.",
                Profile::Claude => "Uses your Claude Code sign-in.",
                _ => "Uses your Codex sign-in.",
            });
            if index.is_none() {
                let suggestion = suggested_name(kind, &app.agents.borrow());
                if automatic_name.get() && name.text() != suggestion {
                    name.set_text(&suggestion);
                    automatic_name.set(true);
                }
                name.set_placeholder_text(Some(&suggestion));
            } else {
                name.set_placeholder_text(Some(kind.name()));
            }
            cli_model.set_visible(cli);
            native_model.set_visible(local);
            chat_mode.set_visible(cli);
            approval.set_visible(cli);
            fields.show_modes(kind);
            connection.set_visible(local);
            discovery.set_visible(local);
            cli_link.set_visible(!local);
            generation_link.set_visible(local);
            instructions_link.set_visible(!program);
            configuration.set_visible(cli);
            directory.describe(Some(kind.directory_key()));
            executable.set_placeholder_text(Some(if program { "Command or absolute path" } else { kind.program() }));
            let slot = if program { &custom_command } else { &cli_command };
            if command.parent().as_ref() != Some(slot.upcast_ref()) {
                command.parent().and_downcast::<Box>().unwrap().remove(&command);
                slot.add(&command);
            }
            custom_command.set_visible(program);
            cli_command.set_visible(manual);
            advanced.set_visible(manual || program);
            cli_hint.set_text(if program { "The config folder sets XDG_CONFIG_HOME for this program." }
                else if manual { "Change how the CLI starts while keeping chat capture." }
                else if has_secrets { "Saving Default removes this profile’s custom settings and saved secrets." }
                else { "Use a separate config folder to sign in with another account." });
        });
        for toggle in [&codex, &claude, &other, &native] {
            let update = update.clone();
            toggle.connect_toggled(move |button| {
                if button.is_active() {
                    update();
                }
            });
        }
        custom.connect_toggled(clone!(@strong update => move |_| update()));
        update();
        let error = clipped("", "error");
        error.set_no_show_all(true);
        if let Some(i) = index {
            let remove = editor.remove("Remove profile");
            stack.connect_visible_child_notify(clone!(@weak remove => move |stack| {
                remove.set_visible(stack.visible_child_name().as_deref() == Some("setup"));
            }));
            remove.connect_clicked(clone!(@weak dialog,@weak app,@weak error => move |_| {
                let mut profiles = app.agents.borrow().clone();
                let agent = profiles.remove(i);
                if crate::dialogs::confirm(&dialog, &format!("Remove {} and its saved ryn secrets? CLI logins, chats and running sessions will stay intact.",agent.name),"Remove") {
                    app.save_profiles(profiles,vec![],&error);
                }
            }));
        }
        actions.pack_start(&error, true, true, 0);
        let save = &editor.save;
        name.connect_activate(clone!(@weak save => move |_| save.emit_clicked()));
        editor.save.connect_clicked(clone!(@weak app,@weak error,@weak name => move |_| {
            let kind = kind(&claude,&other,&native);
            let mut agent = Agent::from(kind);
            if let Some(i) = index {
                agent.id = app.agents.borrow()[i].id.clone();
            }
            agent.options = match fields.read(kind, managed.is_active()) {
                Ok(options) => options,
                Err(e) => return show_error(&error, &e),
            };
            agent.name = if name.text().trim().is_empty() {
                name.placeholder_text().unwrap_or_default().into()
            } else {
                name.text().trim().into()
            };
            if kind!=Profile::Native{agent.directory = path_input(&directory.text());}
            if agent.directory.as_ref().is_some_and(|p| !p.is_dir()) {
                return show_error(&error,"Choose an existing CLI config folder.");
            }
            let mut changes = vec![];
            if kind!=Profile::Native&&(custom.is_active() || kind == Profile::Custom) {
                let mut config = Config {
                    executable: executable.text().trim().into(), arguments: arguments.text().trim().into(),
                    env_file: path_input(&file.text()), check: check.text().trim().into(), login: login.text().trim().into(),
                    required_file: required.text().trim().into(), ..Default::default()
                };
                changes = match variables.collect(&mut config) {
                    Ok(changes) => changes,
                    Err(e) => return show_error(&error,&e),
                };
                agent.custom = Some(config);
            }
            let mut profiles = app.agents.borrow().clone();
            if let Some(i) = index { profiles[i] = agent; } else { profiles.push(agent); }
            app.save_profiles(profiles,changes,&error);
        }));
        dialog.show_all();
        name.grab_focus_without_selecting();
        name.set_position(-1);
    }
}
