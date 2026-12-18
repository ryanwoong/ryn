use super::*;
use crate::{
    view::clipped,
    workspace::{Provider, uuid},
};
use gtk::{Dialog, ResponseType};

use crate::settings::Editor;

fn record_error(dialog: &Dialog, message: &str) {
    let warning = gtk::MessageDialog::new(
        Some(dialog),
        gtk::DialogFlags::MODAL,
        gtk::MessageType::Error,
        gtk::ButtonsType::Close,
        message,
    );
    warning.connect_response(|warning, response| {
        if response != ResponseType::DeleteEvent {
            warning.close();
        }
    });
    warning.show();
}

fn empty(form: &Box, shape: Icon, title: &str, detail: &str) {
    let panel = styled(Box::new(Vertical, 7), "record-empty");
    panel.add(&icon(shape, 26));
    for (text, style) in [(title, "profile-name"), (detail, "muted")] {
        let line = label(text, style);
        line.set_xalign(0.5);
        line.set_justify(gtk::Justification::Center);
        line.set_line_wrap(true);
        panel.add(&line);
    }
    form.add(&panel);
}

fn record(form: &Box, title: &str, detail: &str, badge: &str) -> Button {
    let line = Box::new(Horizontal, 12);
    let info = Box::new(Vertical, 5);
    let name = clipped(title, "record-name");
    name.set_ellipsize(gtk::pango::EllipsizeMode::End);
    info.add(&name);
    info.add(&clipped(detail, "muted"));
    line.pack_start(&info, true, true, 0);
    if !badge.is_empty() {
        let status = label(badge, "default-badge");
        status.set_valign(gtk::Align::Center);
        line.add(&status);
    }
    line.add(&icon(Icon::Edit, 16));
    let edit = button("record", &line);
    if let Some(a) = edit.accessible() {
        a.set_name(&format!("Edit {title}"));
    }
    form.add(&edit);
    edit
}

impl App {
    pub(super) fn records(
        self: &Rc<Self>,
        header: &Box,
        form: &Box,
        page: Section,
        w: &Workspace,
        query: &str,
    ) {
        let kind = match page {
            Memory => "memory",
            Providers => "provider",
            Servers => "server",
            _ => unreachable!(),
        };
        let caption = Box::new(Horizontal, 6);
        caption.add(&icon(Icon::Plus, 16));
        caption.add(&gtk::Label::new(Some(&format!("Add {kind}"))));
        let add = button("start", &caption);
        if page != Servers {
            header.add(&add);
        }
        let app = self;
        let list = Box::new(Vertical, 8);
        let search = if page == Memory {
            let search = input(query, "Search memories by text, scope or origin");
            search.set_icon_from_icon_name(
                gtk::EntryIconPosition::Primary,
                Some("system-search-symbolic"),
            );
            form.add(&search);
            search.connect_changed(clone!(@weak app, @weak list => move |entry| {
                app.show_memories(&list, &entry.text(), 0);
            }));
            self.show_memories(&list, query, 0);
            Some(search)
        } else {
            None
        };
        add.connect_clicked(clone!(@weak app => move |_| {
            let query = search.as_ref().map(|entry| entry.text()).unwrap_or_default();
            app.edit_record(page, kind, "", &query);
        }));
        if page == Providers {
            note(
                form,
                "Providers connect Ryn Native to model services such as Strata. Agent profiles choose the model, instructions and tools. Claude Code and Codex use their own sign-ins.",
            );
            if w.providers.is_empty() {
                empty(
                    &list,
                    Icon::Database,
                    "No providers yet",
                    "Add a provider to connect a local or hosted model.",
                );
            }
            for (id, provider) in &w.providers {
                let count = self
                    .agents
                    .borrow()
                    .iter()
                    .filter(|a| a.kind == Profile::Native && a.options.provider == *id)
                    .count();
                let badge = if count == 1 {
                    "1 profile".into()
                } else {
                    format!("{count} profiles")
                };
                let edit = record(&list, &provider.name, &provider.url, &badge);
                let id = id.clone();
                edit.connect_clicked(
                    clone!(@weak app => move |_| app.edit_record(page, kind, &id, "")),
                );
            }
        } else if page == Servers {
            self.ui
                .settings
                .bridge
                .add_to(form, w, &self.agents.borrow());
            let external = styled(Box::new(Horizontal, 10), "external-servers");
            external.pack_start(&label("External servers", "profile-name"), true, true, 0);
            external.add(&add);
            form.add(&external);
            note(
                form,
                "Optional for Ryn Native. Add a trusted local command, then enable it in Agent profiles → Generation and external tools.",
            );
            for (name, command) in &w.servers {
                let executable = shell_words::split(command)
                    .ok()
                    .and_then(|words| words.into_iter().next())
                    .unwrap_or_default();
                let edit = record(&list, name, &executable, "stdio");
                let name = name.clone();
                edit.connect_clicked(
                    clone!(@weak app => move |_| app.edit_record(page, kind, &name, "")),
                );
            }
        }
        form.add(&list);
    }

    fn show_memories(self: &Rc<Self>, list: &Box, query: &str, offset: usize) {
        const PAGE_SIZE: usize = 50;
        if offset == 0 {
            clear(list);
        }
        let rows = History::open(&self.data).and_then(|db| db.0.query(
            "SELECT id,scope,substr(body,1,220),origin,pinned,enabled FROM notes
             WHERE instr(lower((CASE scope WHEN '' THEN 'Global' ELSE scope END)||' '||body||' '||origin),lower(?))
             ORDER BY pinned DESC,id DESC LIMIT ? OFFSET ?", &[query, &(PAGE_SIZE+1).to_string(), &offset.to_string()]));
        match rows {
            Ok(rows) if rows.is_empty() && offset > 0 => (),
            Ok(rows) if rows.is_empty() && query.is_empty() => empty(
                list,
                Icon::History,
                "No memories yet",
                "Add a preference or fact for future chats.",
            ),
            Ok(rows) if rows.is_empty() => empty(
                list,
                Icon::Search,
                "No matching memories",
                "Try another search or clear the search field.",
            ),
            Ok(rows) => {
                let app = self;
                let more = rows.len() > PAGE_SIZE;
                let query = Rc::<str>::from(query);
                for r in rows.into_iter().take(PAGE_SIZE) {
                    let scope = match r[1].as_str() {
                        "" => "Global".into(),
                        MAIN => "Orchestrator".into(),
                        path => crate::display_path(std::path::Path::new(path)),
                    };
                    let badge = match (r[4].as_str(), r[5].as_str()) {
                        ("1", "0") => "Pinned · Off",
                        (_, "0") => "Off",
                        ("1", _) => "Pinned",
                        _ => "",
                    };
                    let title = r[2].split_whitespace().collect::<Vec<_>>().join(" ");
                    let edit = record(list, &title, &format!("{scope} · {}", r[3]), badge);
                    let id = r[0].clone();
                    edit.connect_clicked(clone!(@weak app, @strong query => move |_| app.edit_record(Memory, "memory", &id, &query)));
                }
                if more {
                    let next = action(list, "Show more memories");
                    next.connect_clicked(clone!(@weak app, @weak list => move |b| {
                        list.remove(b);
                        app.show_memories(&list, &query, offset + PAGE_SIZE);
                    }));
                }
            }
            Err(e) => note(list, &e),
        }
        list.show_all();
    }

    fn edit_record(self: &Rc<Self>, page: Section, kind: &str, target: &str, query: &str) {
        let title = format!("{} {kind}", if target.is_empty() { "Add" } else { "Edit" });
        let editor = Editor::new(
            &self.ui.window,
            page.item().1,
            &title,
            &format!("Save {kind}"),
        );
        let app = self;
        let query = query.to_owned();
        editor
            .dialog
            .connect_response(clone!(@weak app => move |_, response| {
                if response == ResponseType::Accept {
                    app.settings_page(page, &query);
                }
            }));
        let result = match page {
            Memory => self.note_editor(&editor, target),
            Providers => Workspace::load(&self.config).map(|w| {
                self.provider_editor(&editor, w, target);
            }),
            Servers => Workspace::load(&self.config).map(|w| {
                self.server_editor(
                    &editor,
                    target,
                    w.servers.get(target).map_or("", String::as_str),
                );
            }),
            _ => unreachable!(),
        };
        match result {
            Ok(()) => editor.dialog.show_all(),
            Err(e) => {
                editor.dialog.close();
                self.error(&e);
            }
        }
    }

    pub(super) fn add_profile_provider(self: &Rc<Self>, parent: &Dialog, choices: &ComboBoxText) {
        let w = match Workspace::load(&self.config) {
            Ok(w) => w,
            Err(e) => return record_error(parent, &e),
        };
        let editor = Editor::new(parent, Icon::Database, "Add provider", "Save provider");
        let id = self.provider_editor(&editor, w, "");
        let app = self;
        editor.dialog.connect_response(
            clone!(@weak app, @weak choices, @weak parent => move |_, response| {
                if response == ResponseType::Accept {
                    match Workspace::load(&app.config) {
                        Ok(w) => {
                            if let Some(provider) = w.providers.get(&id) {
                                choices.append(Some(&id), &provider.name);
                                choices.set_active_id(Some(&id));
                            }
                        }
                        Err(e) => record_error(&parent, &e),
                    }
                }
            }),
        );
        editor.dialog.show_all();
    }

    fn provider_editor(self: &Rc<Self>, editor: &Editor, w: Workspace, target: &str) -> String {
        let form = &editor.form;
        let dialog = &editor.dialog;
        let p = w.providers.get(target).cloned().unwrap_or_default();
        let name = entry(form, "Provider name", &p.name, "Strata");
        let url = entry(form, "OpenAI base URL", &p.url, "http://127.0.0.1:8080/v1");
        let key = entry(form, "Bearer key", "", "Optional · stored in your wallet");
        key.set_visibility(false);
        let reset = (!p.secret.is_empty()).then(|| check(form, "Remove saved key", false));
        if !p.secret.is_empty() {
            key.set_placeholder_text(Some("Leave blank to keep the saved key"))
        }
        note(
            form,
            "Use an OpenAI-compatible Chat Completions endpoint. Keep keys out of the URL. Model discovery contacts the saved provider.",
        );
        let id = if target.is_empty() {
            uuid()
        } else {
            target.into()
        };
        let app = self;
        editor.save.connect_clicked(clone!(@weak dialog, @weak app, @strong id, @strong p => move |_| {
            let mut w = match Workspace::load(&app.config) {
                Ok(w) => w,
                Err(e) => return record_error(&dialog, &e),
            };
            let value = key.text().to_string();
            let secret = if !value.is_empty() {
                uuid()
            } else if reset.as_ref().is_some_and(|r|r.is_active()) {
                String::new()
            } else {
                p.secret.clone()
            };
            let provider = Provider {
                name: name.text().trim().into(),
                url: url.text().trim().trim_end_matches('/').into(),
                secret: secret.clone(),
            };
            if let Err(e) = provider.validate() {
                return record_error(&dialog, &e);
            }
            if !secret.is_empty() && secret == p.secret && provider.url != p.url {
                return record_error(&dialog, "Enter a new key or remove the saved key when changing endpoints.");
            }
            if w.providers
                .iter()
                .any(|(k, v)| *k != id && v.name.eq_ignore_ascii_case(&provider.name))
            {
                return record_error(&dialog, "Use a unique provider name.");
            }
            w.providers.insert(id.clone(), provider);
            app.update_wallet(&dialog, w, p.secret.clone(), secret, value);
        }));
        if !target.is_empty() {
            let discover = action(form, "Test connection and list models");
            let results = Box::new(Vertical, 6);
            let result = text(&results, "Discovered model IDs", "");
            result.set_editable(false);
            results.show_all();
            results.set_no_show_all(true);
            results.hide();
            form.add(&results);
            discover.connect_clicked(clone!(@weak results, @weak result, @strong p => move |b| {
                b.set_sensitive(false);
                result.buffer().unwrap().set_text("Checking the saved provider…");
                results.show();
                let b = b.clone();
                let p = p.clone();
                let result = result.clone();
                glib::MainContext::default().spawn_local(async move {
                    let msg = match gtk::gio::spawn_blocking(move || crate::runtime::models(&p)).await {
                        Ok(Ok(ids)) => format!("Connected · {} models\n{}", ids.len(), ids.join("\n")),
                        Ok(Err(e)) => e,
                        Err(_) => "Discovery failed".into(),
                    };
                    result.buffer().unwrap().set_text(&msg);
                    b.set_sensitive(true);
                });
            }));
            editor.remove("Remove provider").connect_clicked(
                clone!(@weak dialog, @weak app, @strong id => move |_| {
                    if app
                        .agents
                        .borrow()
                        .iter()
                        .any(|a| a.kind == Profile::Native && a.options.provider == id)
                    {
                        return record_error(&dialog, "Change profiles using this provider first.");
                    }
                    if App::confirm_for(&dialog, "Remove provider and its saved key?", "Remove") {
                        let mut w = match Workspace::load(&app.config) {
                            Ok(w) => w,
                            Err(e) => return record_error(&dialog, &e),
                        };
                        w.providers.remove(&id);
                        app.update_wallet(
                            &dialog,
                            w,
                            p.secret.clone(),
                            String::new(),
                            String::new(),
                        );
                    }
                }),
            );
        }
        id
    }
    fn update_wallet(
        self: &Rc<Self>,
        dialog: &Dialog,
        w: Workspace,
        old: String,
        new: String,
        key: String,
    ) {
        let dialog = dialog.clone();
        let config = self.config.clone();
        Editor::set_busy(&dialog, true);
        glib::MainContext::default().spawn_local(async move {
            let result = gtk::gio::spawn_blocking(move || {
                crate::credentials::save_provider(&config, &w, &new, &key, &old)
            })
            .await;
            Editor::set_busy(&dialog, false);
            match result {
                Ok(Ok(_)) => dialog.response(ResponseType::Accept),
                Ok(Err(e)) => record_error(&dialog, &e),
                _ => record_error(&dialog, "Could not save provider."),
            }
        });
    }
    pub(super) fn add_profile_server(
        self: &Rc<Self>,
        parent: &Dialog,
        added: impl Fn(&str) + 'static,
    ) {
        let editor = Editor::new(parent, Icon::Shell, "Add server", "Save server");
        let name = self.server_editor(&editor, "", "");
        editor.dialog.connect_response(move |_, response| {
            if response == ResponseType::Accept {
                added(name.text().trim());
            }
        });
        editor.dialog.show_all();
    }

    fn server_editor(self: &Rc<Self>, editor: &Editor, target: &str, command: &str) -> Entry {
        let form = &editor.form;
        let dialog = &editor.dialog;
        let name = entry(
            form,
            "Server name",
            target,
            "Letters, digits and underscores",
        );
        name.set_sensitive(target.is_empty());
        let cmd = entry(form, "stdio command", command, "Executable and arguments");
        note(
            form,
            "Only add trusted programs. Servers start with your account privileges in selected native profiles. Choose them in Agent profiles → Generation and external tools. Keep secrets out of arguments. Managed CLI sessions use their own harness settings and Ryn’s built-in bridge.",
        );
        let app = self;
        editor
            .save
            .connect_clicked(clone!(@weak dialog, @weak app, @weak name => move |_| {
                let id = name.text().trim().to_string();
                let save = || {
                    let mut w = Workspace::load(&app.config)?;
                    if name.is_sensitive() && w.servers.contains_key(&id) {
                        return Err("That server already exists.".into());
                    }
                    w.servers.insert(id.clone(), cmd.text().trim().into());
                    app.save_work(&w)
                };
                match save() {
                    Ok(()) => dialog.response(ResponseType::Accept),
                    Err(e) => record_error(&dialog, &e),
                }
            }));
        if !target.is_empty() {
            let target = target.to_string();
            editor.remove("Remove server").connect_clicked(clone!(@weak dialog, @weak app => move |_| {
                if app
                    .agents
                    .borrow()
                    .iter()
                    .any(|a| a.options.servers.contains(&target))
                {
                    return record_error(&dialog, "Deselect the server in Agent profiles first.");
                }
                if App::confirm_for(&dialog, "Remove this MCP server?", "Remove") {
                    let mut w = match Workspace::load(&app.config) {
                        Ok(w) => w,
                        Err(e) => return record_error(&dialog, &e),
                    };
                    w.servers.remove(&target);
                    match app.save_work(&w) {
                        Ok(()) => dialog.response(ResponseType::Accept),
                        Err(e) => record_error(&dialog, &e),
                    }
                }
            }));
        }
        name
    }
    fn note_editor(self: &Rc<Self>, editor: &Editor, target: &str) -> Result<()> {
        let form = &editor.form;
        let dialog = &editor.dialog;
        let db = History::open(&self.data)?;
        let app = self;
        let selected = if target.is_empty() {
            vec![
                String::new(),
                String::new(),
                "0".into(),
                "1".into(),
                String::new(),
                "User".into(),
            ]
        } else {
            db.0.query(
                "SELECT scope,body,pinned,enabled,source,origin FROM notes WHERE id=?",
                &[target],
            )?
            .pop()
            .ok_or("This memory no longer exists.")?
        };
        let scope = select(
            form,
            "Scope",
            [
                ("".into(), "Global".into()),
                (MAIN.into(), "Orchestrator".into()),
            ]
            .into_iter()
            .chain(self.projects_list()),
            &selected[0],
        );
        if selected[5] == "Summary" {
            scope.set_sensitive(false)
        }
        let body = text(form, "Memory", &selected[1]);
        dialog.set_focus(Some(&body));
        let options = options(form);
        let pinned = toggle(&options, "Pin in context", selected[2] == "1");
        let enabled = toggle(&options, "Enabled", selected[3] == "1");
        let id = target.to_string();
        editor.save.connect_clicked(clone!(@weak dialog, @weak app, @strong id => move |_| {
            let save = || {
                let db = History::open(&app.data)?;
                let value = content(&body);
                if value.trim().is_empty() || value.len() > 16000 {
                    return Err("Enter 1–16000 bytes of memory.".to_string());
                }
                let scope = pick(&scope);
                db.0.query("INSERT INTO notes(id,scope,body,pinned,enabled,source,origin) VALUES(NULLIF(?,''),?,?,?,?,'','User') ON CONFLICT(id) DO UPDATE SET scope=excluded.scope,body=excluded.body,pinned=excluded.pinned,enabled=excluded.enabled",&[&id,&scope,&value,if pinned.is_active(){"1"}else{"0"},if enabled.is_active(){"1"}else{"0"}])?;
                Ok(())
            };
            match save() {
                Ok(()) => dialog.response(ResponseType::Accept),
                Err(e) => record_error(&dialog, &e),
            }
        }));
        if !id.is_empty() {
            editor.remove("Delete memory").connect_clicked(
                clone!(@weak dialog, @weak app => move |_| {
                    if App::confirm_for(&dialog, "Delete this memory?", "Delete") {
                        match History::open(&app.data)
                            .and_then(|h| h.0.query("DELETE FROM notes WHERE id=?", &[&id]))
                        {
                            Ok(_) => dialog.response(ResponseType::Accept),
                            Err(e) => record_error(&dialog, &e),
                        }
                    }
                }),
            );
            if !selected[4].is_empty() {
                let source = section(form, &format!("{} · source {}", selected[5], selected[4]));
                let rows=db.0.query("SELECT role,substr(body,1,800) FROM messages WHERE chat_id=? AND position<=coalesce((SELECT boundary FROM notes WHERE id=?),9223372036854775807) ORDER BY position DESC LIMIT 12",&[&selected[4],target])?;
                for r in rows.iter().rev() {
                    note(&source, &format!("{} · {}", r[0], r[1]))
                }
            }
        }
        Ok(())
    }
}
