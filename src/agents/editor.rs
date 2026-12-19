use super::{action, choice, show_error};
use crate::{
    App,
    credentials::Changes,
    icons::Icon,
    profile::{Agent, Config, Profile, path_input},
    settings::Editor,
    transitions,
    view::{clipped, label, styled, tool},
};
use gtk::{
    Box, Entry,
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
    let col = Box::new(Vertical, 6);
    col.add(&label(title, "section"));
    col.add(widget);
    col
}

fn columns(items: &[&dyn AsRef<gtk::Widget>]) -> Box {
    let row = Box::new(Horizontal, 8);
    row.set_homogeneous(true);
    for item in items {
        row.add(item.as_ref());
    }
    row
}

fn path_field(dialog: &gtk::Window, title: &'static str, input: &Entry, folder: bool) -> Box {
    let row = Box::new(Horizontal, 8);
    row.pack_start(input, true, true, 0);
    let browse = action("Browse…");
    browse.connect_clicked(clone!(@weak dialog, @weak input => move |_| {
        let picker = gtk::FileChooserNative::new(Some(title), Some(&dialog),
            if folder { gtk::FileChooserAction::SelectFolder } else { gtk::FileChooserAction::Open },
            Some("Choose"), Some("Cancel"));
        if picker.run() == gtk::ResponseType::Accept && let Some(path) = picker.filename() {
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
        dialog.set_default_size(
            700,
            (self.ui.window.allocated_height() - 160).clamp(360, 540),
        );
        self.ui.settings.profiles.editor.set(Some(&dialog));
        let form = &editor.form;
        let name = entry("", if index.is_some() { &agent.name } else { "" });
        name.set_max_length(40);
        let codex = choice("Codex", Some(Icon::Codex), None);
        let claude = choice("Claude", Some(Icon::Claude), Some(&codex));
        let other = choice("Custom", Some(Icon::Shell), Some(&codex));
        let default = choice("Default", None, None);
        let custom = choice("Custom", None, Some(&default));
        let modes = columns(&[&default, &custom]);
        let native = choice("Ryn Native", Some(Icon::Mark), Some(&codex));
        let types = columns(&[&codex, &claude, &native, &other]);
        form.add(&field("Profile name", &name));
        let options = Box::new(Vertical, 10);
        options.pack_start(&field("Agent", &types), true, true, 0);
        let configuration = field("Configuration", &modes);
        configuration.show_all();
        configuration.set_no_show_all(true);
        options.add(&configuration);
        form.add(&options);
        let help = label("", "muted");
        help.set_line_wrap(true);
        help.set_max_width_chars(70);
        form.add(&help);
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
        command.show_all();
        command.set_no_show_all(true);
        form.add(&command);
        let dirs = path_field(&dialog, "CLI config folder", &directory, true);
        dirs.show_all();
        dirs.set_no_show_all(true);
        form.add(&dirs);
        let fields = crate::preferences::ProfileFields::new(self, &dialog, &agent);
        form.add(&fields.page);
        let model = fields.model.clone();
        let extras = fields.page.clone();
        let api = fields.native.clone();
        let managed = fields.managed.clone();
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
        advanced.show_all();
        advanced.set_no_show_all(true);
        form.add(&advanced);
        if agent.kind == Profile::Native {
            native.set_active(true);
        }
        if agent.kind == Profile::Claude {
            claude.set_active(true);
        }
        if agent.kind == Profile::Custom {
            other.set_active(true);
        }
        custom.set_active(agent.custom.is_some());
        let has_secrets = !config.secrets.is_empty();
        let update = clone!(@weak extras,@weak api,@weak managed,@weak dirs,@weak native,@weak name,@weak claude,@weak other,@weak configuration,@weak model,@weak command,@weak custom,@weak advanced,@weak executable,@weak help,@weak directory => move || {
            let kind = kind(&claude,&other,&native);
            let local=kind==Profile::Native;
            let manual = !local && (kind == Profile::Custom || custom.is_active());
            extras.set_visible(kind!=Profile::Custom);api.set_visible(local);managed.set_visible(!local);dirs.set_visible(!local);
            if kind == Profile::Custom { custom.set_active(true); }
            configuration.set_visible(!local && kind != Profile::Custom);
            model.set_placeholder_text(Some(if local { "Model ID" } else { "Use harness default" }));
            name.set_placeholder_text(Some(kind.name()));
            directory.set_tooltip_text(Some(kind.directory_key()));
            executable.set_placeholder_text(Some(if kind == Profile::Custom { "Command or absolute path" } else { kind.program() }));
            help.set_text(if local{"Choose an OpenAI-compatible provider and enter the model ID it serves."}else if kind == Profile::Custom { "Runs in a terminal without chat capture. The config folder sets XDG_CONFIG_HOME." }
            else if manual { "Customize how the CLI starts. Chat history stays enabled." }
            else if has_secrets { "Saving Default removes this profile’s custom settings and saved secrets." }
            else { "Uses your CLI login. Choose a separate config folder for another account." });
            command.set_visible(manual);
            advanced.set_visible(manual);
            if manual { transitions::enter(&advanced); }
        });
        for toggle in [&claude, &other, &native, &custom] {
            let update = update.clone();
            toggle.connect_toggled(move |_| update());
        }
        update();
        let app = self;
        let actions = &editor.actions;
        let error = clipped("", "error");
        error.set_no_show_all(true);
        if let Some(i) = index {
            let remove = editor.remove("Remove profile");
            remove.connect_clicked(clone!(@weak dialog,@weak app,@weak error => move |_| {
                let mut profiles = app.agents.borrow().clone();
                let agent = profiles.remove(i);
                if crate::dialogs::confirm(&dialog, &format!("Remove {} and its saved ryn secrets? CLI logins, chats and running sessions will stay intact.",agent.name),"Remove") {
                    app.save_profiles(profiles,vec![],&error);
                }
            }));
        }
        actions.pack_start(&error, true, true, 0);
        editor.save.connect_clicked(clone!(@weak app,@weak error,@weak name => move |_| {
            let kind = kind(&claude,&other,&native);
            let mut agent = Agent::from(kind);
            if let Some(i) = index {
                agent.id = app.agents.borrow()[i].id.clone();
            }
            agent.options = match fields.read(kind) {
                Ok(options) => options,
                Err(e) => return show_error(&error, &e),
            };
            if !name.text().trim().is_empty() { agent.name = name.text().trim().into(); }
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
        name.grab_focus();
    }
}
