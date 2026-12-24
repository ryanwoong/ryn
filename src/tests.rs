use super::*;
use crate::view::Describe;
use std::{
    fs, thread,
    time::{Duration, Instant},
};

#[track_caller]
fn wait_for(condition: impl Fn() -> bool) {
    let deadline = Instant::now() + Duration::from_secs(5);
    while !condition() {
        assert!(Instant::now() < deadline, "Timed out waiting for the GUI");
        glib::MainContext::default().iteration(false);
        thread::sleep(Duration::from_millis(5));
    }
}

fn find_widget<T: IsA<gtk::Widget>>(widget: &gtk::Widget) -> Option<T> {
    if let Ok(target) = widget.clone().downcast::<T>() {
        return Some(target);
    }
    widget
        .downcast_ref::<gtk::Container>()?
        .children()
        .iter()
        .find_map(find_widget::<T>)
}

/// Whether a label, or a text view such as a reply's prose, shows `text`.
fn has_label(widget: &gtk::Widget, text: &str) -> bool {
    widget
        .downcast_ref::<gtk::Label>()
        .is_some_and(|label| label.text() == text)
        || widget
            .downcast_ref::<gtk::TextView>()
            .and_then(|view| view.buffer())
            .is_some_and(|b| b.text(&b.start_iter(), &b.end_iter(), true).as_deref() == Some(text))
        || widget
            .downcast_ref::<gtk::Container>()
            .is_some_and(|c| c.children().iter().any(|child| has_label(child, text)))
}

fn labeled_combo(widget: &gtk::Widget, text: &str) -> Option<gtk::ComboBoxText> {
    if let Some(label) = widget.downcast_ref::<gtk::Label>()
        && label.text() == text
    {
        return label.mnemonic_widget().and_downcast();
    }
    widget
        .downcast_ref::<gtk::Container>()?
        .children()
        .iter()
        .find_map(|child| labeled_combo(child, text))
}

fn labeled_button(widget: &gtk::Widget, text: &str) -> Option<gtk::Button> {
    if let Some(button) = widget.downcast_ref::<gtk::Button>()
        && find_widget::<gtk::Label>(widget).is_some_and(|label| label.text() == text)
    {
        return Some(button.clone());
    }
    widget
        .downcast_ref::<gtk::Container>()?
        .children()
        .iter()
        .find_map(|child| labeled_button(child, text))
}

fn click_label(widget: &gtk::Widget, text: &str) -> bool {
    let Some(button) = labeled_button(widget, text) else {
        return false;
    };
    button.emit_clicked();
    true
}

fn session_action(row: &gtk::Box, action: &str) {
    assert_eq!(row.children().len(), 1);
    let open = row.children().pop().unwrap();
    let mut event = gdk::Event::new(gdk::EventType::ButtonPress);
    event
        .downcast_mut::<gdk::EventButton>()
        .unwrap()
        .as_mut()
        .button = 3;
    assert!(open.emit_by_name::<bool>("button-press-event", &[&event]));
    let menu = gtk::grab_get_current().unwrap();
    assert!(has_label(&menu, "Rename"));
    assert!(has_label(&menu, "Archive"));
    assert!(click_label(&menu, action));
    wait_for(|| !menu.is_mapped());
}

fn rename_session(row: &gtk::Box, name: &str) {
    session_action(row, "Rename");
    let editor = record_editor("Rename session");
    let input = find_widget::<gtk::Entry>(editor.upcast_ref()).unwrap();
    let save = labeled_button(editor.upcast_ref(), "Save").unwrap();
    assert!(!save.is_sensitive());
    input.set_text("  ");
    assert!(!save.is_sensitive());
    input.set_text(name);
    assert!(save.is_sensitive());
    save.emit_clicked();
    assert!(!editor.is_visible());
    assert!(has_label(row.upcast_ref(), name));
}

fn fill(widget: &gtk::Widget, placeholder: &str, value: &str) -> bool {
    if let Some(entry) = widget.downcast_ref::<gtk::Entry>()
        && entry.placeholder_text().as_deref() == Some(placeholder)
    {
        entry.set_text(value);
        return true;
    }
    widget.downcast_ref::<gtk::Container>().is_some_and(|c| {
        c.children()
            .iter()
            .any(|child| fill(child, placeholder, value))
    })
}

#[test]
#[ignore = "requires a graphical display"]
fn four_interactive_terminals_keep_separate_working_directories() {
    gtk::init().unwrap();
    crate::chats::markdown::tests::renders_markdown_blocks_as_widgets();
    crate::landing::tests::rows_keep_their_slots_until_moved();
    git_worktrees_nest_under_their_project();
    let project = tempfile::tempdir().unwrap();
    let config = project.path().join("config");
    let app = App::new(config.clone(), project.path().join("data"));
    custom_panels(&app);
    assert!(app.ui.landing.page.is_child_visible());
    assert!(app.ui.orchestrator.is_visible());
    let sidebar = app.ui.side.clone();
    // The sidebar starts at its narrowest and widens no further than the window allows.
    assert_eq!(app.ui.set_sidebar_width(10), view::SIDEBAR_MIN);
    assert!(app.ui.set_sidebar_width(10_000) <= app.ui.sidebar_max());
    app.ui.set_sidebar_width(view::SIDEBAR_MIN);
    // The resize cursor shows only while the pointer is over the sidebar's edge.
    let handle = app.ui.sidebar_handle.clone();
    let shared = handle.window().expect("The sidebar is realized");
    assert!(shared.cursor().is_none());
    let cross = |signal: &str, kind| {
        handle.emit_by_name::<bool>(signal, &[&crossing(kind, gdk::NotifyType::Ancestor)]);
    };
    cross("enter-notify-event", gdk::EventType::EnterNotify);
    assert!(shared.cursor().is_some());
    cross("leave-notify-event", gdk::EventType::LeaveNotify);
    assert!(shared.cursor().is_none());
    assert!(!has_label(sidebar.upcast_ref(), "Home"));
    let rows = sidebar.children();
    assert_eq!(&rows[0], app.ui.orchestrator.upcast_ref::<gtk::Widget>());
    assert_eq!(
        &rows[rows.len() - 2],
        app.ui.archive_button.upcast_ref::<gtk::Widget>()
    );
    assert_eq!(rows.last(), Some(app.ui.preferences.upcast_ref()));

    app.ui.orchestrator.emit_clicked();
    assert!(app.ui.main_setup.is_child_visible());
    assert!(app.chats.borrow().is_empty());
    app.ui.setup_profile.emit_clicked();
    let setup = record_editor("Add profile");
    app.key_press(gdk::keys::constants::Escape, gdk::ModifierType::empty());
    wait_for(|| !setup.is_visible());
    assert!(app.ui.settings.modal.is_open());
    assert!(!has_dialog_backdrop(&app.ui.window));
    app.close_settings();
    assert!(app.ui.main_setup.is_child_visible());
    app.key_press(
        gdk::keys::constants::H,
        gdk::ModifierType::CONTROL_MASK | gdk::ModifierType::SHIFT_MASK,
    );
    assert!(!app.ui.project_crumb.is_visible());
    assert!(!app.ui.shell.is_visible());
    assert!(app.folder.borrow().is_none());
    app.key_press(
        gdk::keys::constants::T,
        gdk::ModifierType::CONTROL_MASK | gdk::ModifierType::SHIFT_MASK,
    );
    assert!(app.sessions.borrow().is_empty());
    assert!(!config.join("projects.json").exists());
    let initial = project.path().canonicalize().unwrap();
    app.add_project(&initial);
    assert!(app.ui.landing.page.is_child_visible());
    assert!(!has_label(app.ui.pages.upcast_ref(), "Start chat"));
    assert!(!app.ui.project_crumb.is_visible());
    let link = app.project_links.borrow()[0].1.folder.clone();
    let toggle = link.downcast_ref::<gtk::ToggleButton>().unwrap();
    assert!(toggle.is_active());
    link.emit_clicked();
    assert!(!toggle.is_active());
    assert!(app.ui.landing.page.is_child_visible());
    assert!(app.folder.borrow().is_none());
    assert_eq!(app.theme.get(), Theme::Light);
    let settings = &app.ui.settings;
    assert!(app.agents.borrow().is_empty());
    let plus = app.project_links.borrow()[0].1.home_new_chat.clone();
    plus.grab_focus();
    plus.emit_clicked();
    let menu = gtk::grab_get_current().unwrap();
    assert!(has_label(&menu, "Open terminal"));
    assert!(!settings.modal.is_open());
    assert!(click_label(&menu, "Add profile…"));
    wait_for(|| !menu.is_mapped());
    assert!(settings.modal.is_open());
    assert!(!plus.is_sensitive());
    let panel = &settings.profiles;
    assert_eq!(settings.tabs.current_page(), Some(1));
    let editor = record_editor("Add profile");
    let name = find_widget::<gtk::Entry>(editor.upcast_ref()).unwrap();
    assert_eq!(name.text(), "Codex");
    assert_eq!(dialog_focus(&editor), *name.upcast_ref::<gtk::Widget>());
    assert_eq!(name.selection_bounds(), None);
    assert_eq!(name.position(), 5);
    assert!(click_label(editor.upcast_ref(), "Claude"));
    assert_eq!(name.text(), "Claude");
    name.set_text("Draft");
    assert!(click_label(editor.upcast_ref(), "Ryn Native"));
    assert_eq!(name.text(), "Draft");
    assert!(click_label(editor.upcast_ref(), "Add provider"));
    let provider = record_editor("Add provider");
    assert!(!editor.is_sensitive());
    assert!(provider.is_sensitive());
    glib::idle_add_local_once(|| {
        let error = record_editor("Something went wrong");
        assert!(error.is_sensitive());
        assert!(click_label(error.upcast_ref(), "Close"));
    });
    assert!(click_label(provider.upcast_ref(), "Save provider"));
    assert!(provider.is_visible());
    assert!(provider.is_sensitive());
    assert!(!editor.is_sensitive());
    assert!(fill(provider.upcast_ref(), "Strata", "Draft server"));
    let window = &app.ui.window;
    glib::idle_add_local_once(clone!(@weak window => move || {
        let confirm = record_editor("Are you sure?");
        assert!(has_label(&dialog_focus(&confirm), "Keep editing"));
        click_backdrop(&window, true);
    }));
    click_backdrop(window, false);
    assert!(provider.is_sensitive());
    assert!(!editor.is_sensitive());
    assert_eq!(
        find_widget::<gtk::Entry>(provider.upcast_ref())
            .unwrap()
            .text(),
        "Draft server"
    );
    assert!(fill(
        provider.upcast_ref(),
        "http://127.0.0.1:8080/v1",
        "http://localhost:8080/v1"
    ));
    assert!(click_label(provider.upcast_ref(), "Save provider"));
    wait_for(|| !provider.is_visible());
    assert!(editor.is_sensitive());
    assert_eq!(name.text(), "Draft");
    let selected = find_widget::<gtk::ComboBoxText>(editor.upcast_ref()).unwrap();
    assert_eq!(selected.active_text().as_deref(), Some("Draft server"));
    assert!(click_label(
        editor.upcast_ref(),
        "Generation and external tools"
    ));
    assert!(click_label(editor.upcast_ref(), "Add server"));
    let server = record_editor("Add server");
    assert!(fill(
        server.upcast_ref(),
        "Letters, digits and underscores",
        "draft_tools"
    ));
    assert!(fill(
        server.upcast_ref(),
        "Executable and arguments",
        "example --stdio"
    ));
    assert!(click_label(server.upcast_ref(), "Save server"));
    wait_for(|| !server.is_visible());
    assert!(click_label(editor.upcast_ref(), "draft_tools"));
    assert!(click_label(editor.upcast_ref(), "Back to profile"));
    assert_eq!(selected.active_text().as_deref(), Some("Draft server"));
    assert_eq!(name.text(), "Draft");
    glib::idle_add_local_once(|| {
        let confirm = record_editor("Are you sure?");
        assert!(click_label(confirm.upcast_ref(), "Discard changes"));
    });
    click_backdrop(window, true);
    wait_for(|| !editor.is_visible());
    assert!(app.agents.borrow().is_empty());
    app.key_press(gdk::keys::constants::Escape, gdk::ModifierType::empty());
    assert!(!settings.modal.is_open());
    assert_eq!(
        app.ui.window.focused_widget().as_ref(),
        Some(plus.upcast_ref())
    );
    assert!(!config.join("profiles.json").exists());

    app.ui.preferences.emit_clicked();
    let workspace = settings.workspace.page.upcast_ref();
    assert!(fill(workspace, "Use profile model", "temporary"));
    glib::idle_add_local_once(|| {
        let confirm = record_editor("Are you sure?");
        assert!(click_label(confirm.upcast_ref(), "Keep editing"));
    });
    click_backdrop(window, false);
    assert!(settings.modal.is_open());
    assert_eq!(
        find_widget::<gtk::Entry>(workspace).unwrap().text(),
        "temporary"
    );
    assert!(fill(workspace, "Use profile model", ""));
    click_backdrop(window, true);
    assert!(!settings.modal.is_open());

    app.ui.preferences.emit_clicked();
    assert_eq!(settings.tabs.page_num(&settings.workspace.page), Some(0));
    assert_eq!(settings.tabs.current_page(), Some(0));
    assert_eq!(settings.tabs.page_num(&settings.agents.page), Some(1));
    settings.tabs.set_current_page(Some(2));
    let general = settings.tabs.nth_page(Some(2)).unwrap();
    assert!(click_label(&general, "System"));
    assert_eq!(theme::Appearance::load(&config), theme::Appearance::System);
    assert!(click_label(&general, "Light"));
    assert!(click_label(&general, "Fast"));
    assert_eq!(transitions::Motion::load(&config).speed, 2);
    assert!(click_label(&general, "Off"));
    assert_eq!(app.ui.pages.transition_duration(), 0);
    assert_eq!(app.ui.sidebar.transition_duration(), 0);
    assert!(!transitions::Motion::load(&config).enabled);
    assert!(click_label(&general, "On"));
    assert!(click_label(&general, "Normal"));
    assert_eq!(
        app.ui.pages.transition_duration(),
        transitions::duration(180)
    );
    settings.tabs.set_current_page(Some(1));
    for (label, cli) in [("Work", "Claude"), ("Personal", "Codex")] {
        panel.add.emit_clicked();
        let editor = record_editor("Add profile");
        find_widget::<gtk::Entry>(editor.upcast_ref())
            .unwrap()
            .set_text(label);
        assert!(click_label(editor.upcast_ref(), cli));
        if cli == "Claude" {
            assert!(click_label(editor.upcast_ref(), "Managed chat"));
            labeled_button(editor.upcast_ref(), "Instructions and permissions")
                .unwrap()
                .grab_focus();
            assert!(click_label(
                editor.upcast_ref(),
                "Instructions and permissions"
            ));
            let prompt = find_widget::<gtk::TextView>(editor.upcast_ref()).unwrap();
            assert_eq!(dialog_focus(&editor), *prompt.upcast_ref::<gtk::Widget>());
            prompt.buffer().unwrap().set_text("Keep answers short.");
            assert!(click_label(editor.upcast_ref(), "Back to profile"));
        }
        assert!(click_label(editor.upcast_ref(), "Create profile"));
        wait_for(|| !editor.is_visible());
    }
    assert_eq!(app.agents.borrow()[0].name, "Work");
    assert_eq!(app.agents.borrow()[0].kind, Profile::Claude);
    assert!(app.agents.borrow()[0].options.managed);
    assert_eq!(
        app.agents.borrow()[0].options.instructions,
        "Keep answers short."
    );
    assert!(!app.agents.borrow()[1].options.managed);
    assert!(click_label(
        &panel.page.visible_child().unwrap(),
        "Make default"
    ));
    assert_eq!(Agent::load(&config).unwrap()[0].name, "Personal");
    settings.close.emit_clicked();
    let script = r#"
        test -t 0 && test -t 1 || exit 2
        touch ready
        read -r line
        printf '%s' "$line" > reply
        if [ "$0" = "--session-id" ]; then
            mkdir -p "$CLAUDE_CONFIG_DIR/projects/test"
            printf '{"type":"user","sessionId":"%s","message":{"role":"user","content":"%s"}}\n' "$1" "$line" > "$CLAUDE_CONFIG_DIR/projects/test/$1.jsonl"
        fi
    "#;
    for (profile, name) in [
        (Profile::Codex, "Codex"),
        (Profile::Claude, "Work"),
        (Profile::Custom, "Other"),
        (Profile::Claude, "Secondary"),
    ] {
        let folder = project.path().join(name);
        fs::create_dir(&folder).unwrap();
        projects::add(&app.config, &folder).unwrap();
        app.refresh_projects();
        let mut launch = Launch {
            argv: vec!["/bin/sh".into(), "-c".into(), script.into()],
            environment: [
                ("PATH".into(), "/usr/bin".into()),
                (
                    "CLAUDE_CONFIG_DIR".into(),
                    project.path().join("claude").into(),
                ),
                ("CODEX_HOME".into(), project.path().join("codex").into()),
            ]
            .into(),
        };
        let mut agent = Agent::from(profile);
        agent.name = name.into();
        let capture = Capture::prepare(&agent, &folder, &mut launch, None).unwrap();
        app.open_session(agent, folder, launch, capture);
    }
    wait_for(|| {
        app.sessions.borrow().iter().all(|s| {
            s.folder.join("ready").exists()
                && s.terminal
                    .widget()
                    .property::<Option<glib::Object>>("pty")
                    .is_some()
        })
    });
    glib::idle_add_local_once(|| {
        let prompt = record_editor("End session");
        assert!(has_label(
            prompt.upcast_ref(),
            "Stop Work #2 in Work?\nSaved messages will stay under the project."
        ));
        assert!(has_label(&dialog_focus(&prompt), "Cancel"));
        assert!(click_label(prompt.upcast_ref(), "Cancel"));
    });
    app.close(2);
    assert!(!has_dialog_backdrop(&app.ui.window));
    assert!(
        app.sessions
            .borrow()
            .iter()
            .any(|s| s.id == 2 && s.live.get())
    );
    let work = app.project_links.borrow()[2].1.folder.clone();
    let work_group = session_group(&app.sessions.borrow()[1].row);
    let active_group = session_group(&app.sessions.borrow()[3].row);
    let active_page = app.ui.pages.visible_child();
    work.emit_clicked();
    assert!(!work_group.reveals_child());
    assert!(active_group.reveals_child());
    assert_eq!(app.ui.pages.visible_child(), active_page);
    assert_eq!(
        app.folder.borrow().as_deref(),
        Some(project.path().join("Secondary").as_path())
    );
    app.refresh_projects();
    assert!(!work_group.reveals_child());
    app.go_home();
    app.project_links.borrow()[2].1.home_folder.emit_clicked();
    assert!(work_group.reveals_child());
    assert!(app.ui.landing.page.is_child_visible());
    for session in app.sessions.borrow().iter() {
        assert_session_folder(&session.row, &folder_name(&session.folder));
    }
    app.remove_project(&project.path().join("Codex"));
    assert_session_folder(&app.sessions.borrow()[0].row, "Codex");
    assert_eq!(app.sessions.borrow().len(), 4);
    app.show_session(1);
    assert!(!app.ui.shell.is_visible());
    app.show_session(4);
    assert!(app.ui.shell.is_visible());
    let focus = app.ui.window.focused_widget();
    app.key_press(gdk::keys::constants::comma, gdk::ModifierType::CONTROL_MASK);
    assert!(settings.modal.is_open());
    assert!(!app.ui.shell.is_sensitive());
    assert_eq!(app.agents.borrow()[0].name, "Personal");
    app.key_press(
        gdk::keys::constants::N,
        gdk::ModifierType::CONTROL_MASK | gdk::ModifierType::SHIFT_MASK,
    );
    assert_eq!(app.ui.pages.visible_child(), active_page);
    app.edit_agent(Some(0));
    let editor = record_editor("Edit profile").upcast::<gtk::Widget>();
    find_widget::<gtk::Entry>(&editor)
        .unwrap()
        .set_text("Cancelled");
    assert!(click_label(&editor, "Cancel"));
    wait_for(|| !editor.is_visible());
    assert_eq!(app.agents.borrow()[0].name, "Personal");
    settings.close.emit_clicked();
    assert_eq!(app.ui.window.focused_widget(), focus);
    app.ui.theme_switch.emit_clicked();
    assert_eq!(app.theme.get(), Theme::Dark);
    assert_eq!(theme::Appearance::load(&config), theme::Appearance::Dark);
    let secondary = app.sessions.borrow()[3].row.clone();
    rename_session(&secondary, "Review notes");
    for session in app.sessions.borrow().iter().rev() {
        app.show_session(session.id);
        assert!(session.page.is_child_visible());
        assert!(session.live.get());
        let input = format!("{}\n", session.title);
        unsafe extern "C" {
            fn vte_terminal_feed_child(
                terminal: *mut gtk::ffi::GtkWidget,
                data: *const u8,
                length: isize,
            );
        }
        unsafe {
            vte_terminal_feed_child(
                session.terminal.widget().as_ptr(),
                input.as_ptr(),
                input.len() as isize,
            );
        }
    }
    wait_for(|| app.sessions.borrow().iter().all(|s| !s.live.get()));
    for session in app.sessions.borrow().iter() {
        assert_eq!(
            fs::read_to_string(session.folder.join("reply")).unwrap(),
            session.title
        );
    }
    for id in 1..=4 {
        app.close(id);
    }
    assert!(app.ui.landing.page.is_child_visible());
    assert!(app.sessions.borrow().is_empty());
    assert!(!has_label(app.ui.landing.sidebar.upcast_ref(), "Codex"));
    let history = history::History::open(&app.data).unwrap();
    let chats = history.list().unwrap();
    assert_eq!(chats.len(), 2);
    let secondary = chats
        .iter()
        .find(|chat| chat.profile == "Secondary")
        .unwrap();
    assert_eq!(
        history.title(&secondary.id).unwrap().as_deref(),
        Some("Review notes")
    );
    assert_eq!(app.saved_rows.borrow().len(), 2);
    app.show_archive();
    assert!(has_label(
        app.ui.archive.upcast_ref(),
        "No archived conversations"
    ));
    for chat in chats {
        assert!(!chat.archived);
        let row = app.saved_rows.borrow()[&chat.id].clone();
        assert_session_folder(&row, &chat.profile);
        assert!(click_label(row.upcast_ref(), &chat.title));
        assert!(has_label(app.ui.archive.upcast_ref(), "Resume"));
        for action in ["Cancel", "Archive chat"] {
            glib::idle_add_local_once(move || {
                let prompt = record_editor("Archive chat");
                assert!(click_label(prompt.upcast_ref(), action));
            });
            session_action(&row, "Archive");
            assert_eq!(
                app.saved_rows.borrow().contains_key(&chat.id),
                action == "Cancel"
            );
        }
        assert_eq!(
            chat.title,
            if chat.profile == "Work" {
                "Work #2"
            } else {
                "Review notes"
            }
        );
    }
    app.ui.preferences.emit_clicked();
    assert_eq!(settings.tabs.current_page(), Some(0));
    settings.tabs.set_current_page(Some(3));
    let page = settings.tabs.nth_page(Some(3)).unwrap();
    let tree = find_widget::<gtk::TreeView>(&page).unwrap();
    let search = find_widget::<gtk::Entry>(&page).unwrap();
    let count = || tree.model().map(|model| model.iter_n_children(None));
    wait_for(|| count() == Some(2));
    assert_eq!(tree.columns().len(), 6);
    search.set_text("no match");
    search.set_text("Secondary");
    wait_for(|| count() == Some(1));
    search.set_text("");
    wait_for(|| count() == Some(2));
    tree.row_activated(&gtk::TreePath::from_indicesv(&[0]), &tree.columns()[0]);
    let views = find_widget::<gtk::Stack>(&page).unwrap();
    assert_eq!(views.visible_child_name().as_deref(), Some("detail"));
    settings.close.emit_clicked();
    assert!(!settings.modal.is_open());
    app.open_settings(true);
    assert_eq!(settings.tabs.current_page(), Some(1));
    app.edit_agent(Some(0));
    let editor = record_editor("Edit profile").upcast::<gtk::Widget>();
    assert!(click_label(&editor, "Custom"));
    assert!(fill(&editor, "Command or absolute path", "/bin/sh"));
    assert!(fill(
        &editor,
        "Optional flags and values",
        r#"-c 'printf "%s" "$DEMO" > launched'"#
    ));
    assert!(click_label(&editor, "CLI settings"));
    assert!(click_label(&editor, "+ Variable"));
    assert!(fill(&editor, "Variable name", "DEMO"));
    assert!(fill(&editor, "Value", "test passed"));
    assert!(click_label(&editor, "Save changes"));
    wait_for(|| !editor.is_visible());
    let saved = Agent::load(&config).unwrap();
    assert_eq!(saved[0].kind, Profile::Custom);
    assert_eq!(
        saved[0].custom.as_ref().unwrap().variables["DEMO"],
        "test passed"
    );
    settings.close.emit_clicked();
    app.go_home();
    app.project_links.borrow()[0].1.folder.emit_clicked();
    assert!(app.sessions.borrow().is_empty());
    let plus = app.project_links.borrow()[0].1.home_new_chat.clone();
    plus.emit_clicked();
    let menu = gtk::grab_get_current().unwrap();
    assert!(has_label(&menu, "Work"));
    assert!(app.ui.landing.page.is_child_visible());
    assert!(click_label(&menu, "Personal"));
    wait_for(|| app.sessions.borrow().first().is_some_and(|s| !s.live.get()));
    app.go_home();
    let group = session_group(&app.sessions.borrow()[0].row);
    assert!(group.reveals_child());
    app.project_links.borrow()[0].1.folder.emit_clicked();
    assert!(!group.reveals_child());
    assert_eq!(app.sessions.borrow().len(), 1);
    assert!(app.ui.landing.page.is_child_visible());
    assert_eq!(
        fs::read_to_string(initial.join("launched")).unwrap(),
        "test passed"
    );
    assert!(app.sessions.borrow()[0].recorder.is_none());
    app.close(5);
    app.ui.archive_button.emit_clicked();
    assert!(app.ui.archive.is_child_visible());
    let archive = app.ui.archive.upcast_ref();
    let search = find_widget::<gtk::SearchEntry>(archive).unwrap();
    search.set_text("not-found");
    let rows = find_widget::<gtk::ScrolledWindow>(archive).unwrap();
    let rows = find_widget::<gtk::Box>(rows.upcast_ref()).unwrap();
    let visible_rows = || {
        rows.children()
            .iter()
            .filter(|row| row.is_visible() && row.is::<gtk::Box>())
            .count()
    };
    assert_eq!(visible_rows(), 0);
    search.set_text("work");
    assert_eq!(visible_rows(), 1);
    assert!(click_label(archive, "Work #2"));
    assert!(has_label(archive, "Restore"));
    for action in ["Cancel", "Delete permanently"] {
        glib::idle_add_local_once(move || {
            let prompt = record_editor("Delete permanently");
            assert!(has_label(&dialog_focus(&prompt), "Cancel"));
            assert!(click_label(prompt.upcast_ref(), action));
        });
        assert!(click_label(archive, "Delete permanently"));
        assert_eq!(
            history.list().unwrap().len(),
            if action == "Cancel" { 2 } else { 1 }
        );
    }
    assert!(!has_label(archive, "Work #2"));
    assert!(has_label(archive, "Review notes"));
    app.go_home();
    assert!(app.ui.landing.page.is_child_visible());
    assert!(!app.ui.project_crumb.is_visible());
    Agent::save(&config, &[]).unwrap();
    app.refresh_profiles();
    plus.emit_clicked();
    let menu = gtk::grab_get_current().unwrap();
    assert!(click_label(&menu, "Open terminal"));
    wait_for(|| !app.sessions.borrow().is_empty());
    let id = {
        let sessions = app.sessions.borrow();
        assert_eq!(sessions[0].folder, initial);
        assert!(sessions[0].recorder.is_none());
        sessions[0].id
    };
    glib::idle_add_local_once(|| {
        let prompt = record_editor("End session");
        assert!(click_label(prompt.upcast_ref(), "End session"));
    });
    app.close(id);
    native_workspace(&app, &initial);
    editing_keeps_earlier_versions();
}

/// Buttons under `widget` that screen readers know as `name`.
fn named(widget: &gtk::Widget, name: &str) -> Vec<gtk::Button> {
    let mut found = Vec::new();
    if let Some(button) = widget.downcast_ref::<gtk::Button>()
        && button.accessible().and_then(|a| a.name()).as_deref() == Some(name)
    {
        found.push(button.clone());
    }
    if let Some(container) = widget.downcast_ref::<gtk::Container>() {
        for child in container.children() {
            found.extend(named(&child, name));
        }
    }
    found
}

/// Ryn shows no hover tooltips anywhere.
fn assert_no_tooltips(widget: &gtk::Widget) {
    assert!(
        !widget.has_tooltip() && widget.tooltip_text().is_none(),
        "{} has a tooltip",
        widget.type_().name()
    );
    if let Some(container) = widget.downcast_ref::<gtk::Container>() {
        container.forall(assert_no_tooltips);
    }
}

fn crossing(kind: gdk::EventType, detail: gdk::NotifyType) -> gdk::Event {
    use glib::translate::IntoGlib;
    let mut event = gdk::Event::new(kind);
    event
        .downcast_mut::<gdk::EventCrossing>()
        .unwrap()
        .as_mut()
        .detail = detail.into_glib();
    event
}

/// Editing a message you sent starts the conversation again from there and
/// keeps each earlier version, which the ‹ 1 / 2 › switcher shows again.
fn editing_keeps_earlier_versions() {
    use crate::{
        history::History,
        workspace::{MAIN, Provider, Workspace},
    };
    let root = tempfile::tempdir().unwrap();
    let app = App::new(root.path().join("config"), root.path().join("data"));
    let server = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let mut agent = Agent::from(Profile::Native);
    agent.options.provider = "fixture".into();
    agent.options.model = "main".into();
    let mut w = Workspace {
        profile: agent.id.clone(),
        ..Default::default()
    };
    w.providers.insert(
        "fixture".into(),
        Provider {
            name: "fixture".into(),
            url: format!("http://{}/v1", server.local_addr().unwrap()),
            secret: String::new(),
        },
    );
    w.save(&app.config).unwrap();
    Agent::save(&app.config, &[agent]).unwrap();
    app.refresh_profiles();
    let (sent, requests) = std::sync::mpsc::channel::<Vec<String>>();
    thread::spawn(move || echo_server(server, sent));
    app.open_main();
    let chat = app.chats.borrow()[MAIN].clone();
    let page = chat.page.upcast_ref::<gtk::Widget>();
    let db = History::open(&app.data).unwrap();
    let texts = || {
        db.read(MAIN)
            .unwrap()
            .into_iter()
            .map(|m| m.text)
            .collect::<Vec<_>>()
    };
    for message in ["First", "Second"] {
        app.ask(&chat, message.into(), None).unwrap();
        assert!(
            named(page, "Edit message")
                .iter()
                .all(|b| !b.is_sensitive())
        );
        wait_for(|| !chat.busy());
        requests.recv().unwrap();
    }
    assert_eq!(texts(), ["First", "Reply 1", "Second", "Reply 2"]);
    assert_no_tooltips(app.ui.window.upcast_ref());

    // Every saved message copies with an icon; yours can also be edited.
    let copies = named(page, "Copy message");
    assert_eq!(copies.len(), 4);
    assert!(
        copies
            .iter()
            .all(|b| b.child().unwrap().is::<gtk::DrawingArea>())
    );
    copies[2].emit_clicked();
    assert_eq!(named(page, "Copied").len(), 1);
    let clipboard = gtk::Clipboard::get(&gdk::SELECTION_CLIPBOARD);
    assert_eq!(clipboard.wait_for_text().as_deref(), Some("Second"));
    let edits = named(page, "Edit message");
    assert_eq!(edits.len(), 2);
    assert!(edits.iter().all(|b| b.is_sensitive()));
    assert!(named(page, "Previous version").is_empty());

    // The icons show while the pointer is over the message, even over its text.
    let row = edits[1].ancestor(gtk::EventBox::static_type()).unwrap();
    let tools = edits[1].parent().unwrap();
    let shown = || tools.style_context().has_class("shown");
    assert!(!shown());
    let cross = |signal: &str, kind, detail| {
        row.emit_by_name::<bool>(signal, &[&crossing(kind, detail)]);
    };
    cross(
        "enter-notify-event",
        gdk::EventType::EnterNotify,
        gdk::NotifyType::Ancestor,
    );
    assert!(shown());
    cross(
        "leave-notify-event",
        gdk::EventType::LeaveNotify,
        gdk::NotifyType::Inferior,
    );
    assert!(shown());
    cross(
        "leave-notify-event",
        gdk::EventType::LeaveNotify,
        gdk::NotifyType::Ancestor,
    );
    assert!(!shown());

    // Escape leaves the message as it was.
    edits[1].emit_clicked();
    let editor = || crate::chats::markdown::tests::with_class(page, "message-editor");
    let entry = find_widget::<gtk::TextView>(&editor().unwrap()).unwrap();
    let buffer = entry.buffer().unwrap();
    assert_eq!(
        buffer
            .text(&buffer.start_iter(), &buffer.end_iter(), false)
            .unwrap(),
        "Second"
    );
    let mut escape = gdk::Event::new(gdk::EventType::KeyPress);
    escape
        .downcast_mut::<gdk::EventKey>()
        .unwrap()
        .as_mut()
        .keyval = *gdk::keys::constants::Escape;
    entry.emit_by_name::<bool>("key-press-event", &[&escape]);
    assert!(editor().is_none());
    assert_eq!(texts(), ["First", "Reply 1", "Second", "Reply 2"]);

    // Sending an edit asks again from the messages before it.
    edits[1].emit_clicked();
    let editor = editor().unwrap();
    let entry = find_widget::<gtk::TextView>(&editor).unwrap();
    entry.buffer().unwrap().set_text("  ");
    let send = labeled_button(editor.upcast_ref(), "Send").unwrap();
    assert!(!send.is_sensitive());
    entry.buffer().unwrap().set_text("Second, edited");
    send.emit_clicked();
    wait_for(|| !chat.busy());
    let request = requests.recv().unwrap();
    assert!(request.iter().any(|m| m.contains("First")));
    assert!(request.iter().any(|m| m == "Reply 1"));
    assert!(
        !request
            .iter()
            .any(|m| m == "Second" || m.contains("Reply 2"))
    );
    assert!(request.last().unwrap().contains("Second, edited"));
    assert_eq!(texts(), ["First", "Reply 1", "Second, edited", "Reply 3"]);
    assert!(has_label(page, "2 / 2"));
    assert!(!named(page, "Next version")[0].is_sensitive());

    // Editing the first message keeps the second's versions with the old one.
    named(page, "Edit message")[0].emit_clicked();
    let editor = crate::chats::markdown::tests::with_class(page, "message-editor").unwrap();
    find_widget::<gtk::TextView>(&editor)
        .unwrap()
        .buffer()
        .unwrap()
        .set_text("Only");
    assert!(click_label(editor.upcast_ref(), "Send"));
    wait_for(|| !chat.busy());
    let request = requests.recv().unwrap();
    assert!(
        !request
            .iter()
            .any(|m| m.contains("First") || m.starts_with("Reply"))
    );
    assert_eq!(texts(), ["Only", "Reply 4"]);
    assert!(has_label(page, "2 / 2"));
    assert_eq!(named(page, "Previous version").len(), 1);

    named(page, "Previous version")[0].emit_clicked();
    assert_eq!(texts(), ["First", "Reply 1", "Second, edited", "Reply 3"]);
    assert!(has_label(page, "1 / 2") && has_label(page, "2 / 2"));
    let previous = named(page, "Previous version");
    assert_eq!(previous.len(), 2);
    previous[1].emit_clicked();
    assert_eq!(texts(), ["First", "Reply 1", "Second", "Reply 2"]);
    assert!(has_label(page, "Reply 2"));
    assert!(!has_label(page, "Reply 3"));
    assert_no_tooltips(app.ui.window.upcast_ref());
}

/// Answers each chat request with "Reply N" and sends the test its messages.
fn echo_server(server: std::net::TcpListener, sent: std::sync::mpsc::Sender<Vec<String>>) {
    use serde_json::{Value, json};
    use std::io::{BufRead, BufReader, Read, Write};
    let mut replies = 0;
    for conn in server.incoming() {
        let mut conn = conn.unwrap();
        let mut reader = BufReader::new(&mut conn);
        let (mut len, mut discovery) = (0, false);
        loop {
            let mut line = String::new();
            reader.read_line(&mut line).unwrap();
            if line.trim().is_empty() {
                break;
            }
            discovery |= line.starts_with("GET /v1/models ");
            if let Some(v) = line.to_lowercase().strip_prefix("content-length: ") {
                len = v.trim().parse().unwrap()
            }
        }
        let (kind, body) = if discovery {
            (
                "application/json",
                json!({"data":[{"id":"main"}]}).to_string(),
            )
        } else {
            let mut data = vec![0; len];
            reader.read_exact(&mut data).unwrap();
            let req: Value = serde_json::from_slice(&data).unwrap();
            let messages = req["messages"].as_array().unwrap();
            // The system prompt comes first; the rest is the conversation.
            let contents = messages[1..]
                .iter()
                .map(|m| m["content"].as_str().unwrap_or_default().to_owned())
                .collect();
            replies += 1;
            let msg = json!({"choices":[{"delta":{"content":format!("Reply {replies}")},"finish_reason":"stop"}]});
            if sent.send(contents).is_err() {
                return;
            }
            (
                "text/event-stream",
                format!("data: {msg}\n\ndata: [DONE]\n\n"),
            )
        };
        write!(conn,"HTTP/1.1 200 OK\r\nContent-Type: {kind}\r\nConnection: close\r\nContent-Length: {}\r\n\r\n{body}",body.len()).unwrap();
    }
}

fn custom_panels(app: &Rc<App>) {
    glib::idle_add_local_once(|| {
        let prompt = record_editor("Review agent request");
        assert!(has_label(&dialog_focus(&prompt), "Deny"));
        prompt.hide();
    });
    assert!(!dialogs::approval(
        &app.ui.window,
        "Test profile",
        "Test request"
    ));

    let choices = dialogs::Choices::new(&app.ui.landing.add);
    let option = choices.add(icons::Icon::Folder, "Choose project");
    let clicked = Rc::new(Cell::new(false));
    option.connect_clicked(clone!(@strong clicked=>move |_|clicked.set(true)));
    choices.open();
    assert!(option.is_mapped());
    let popup = option
        .ancestor(gtk::Popover::static_type())
        .unwrap()
        .downcast::<gtk::Popover>()
        .unwrap();
    let attached_on_hide = Rc::new(Cell::new(false));
    popup.connect_hide(clone!(@strong attached_on_hide => move |menu| {
        attached_on_hide.set(menu.relative_to().is_some());
    }));
    option.emit_clicked();
    assert!(clicked.get());
    wait_for(|| !option.is_mapped() && popup.relative_to().is_none());
    assert!(attached_on_hide.get());

    let parent = tempfile::tempdir().unwrap();
    let folder = parent.path().join("example");
    fs::create_dir(&folder).unwrap();
    fs::write(parent.path().join(".env"), "").unwrap();
    fs::write(parent.path().join("other"), "").unwrap();
    for (mode, name) in [
        (picker::Mode::File, ".env"),
        (picker::Mode::Folder, "example"),
    ] {
        glib::timeout_add_local(Duration::from_millis(10), move || {
            let chooser = record_editor("Choose a path");
            let tree = find_widget::<gtk::TreeView>(chooser.upcast_ref()).unwrap();
            let Some(model) = tree.model() else {
                return glib::ControlFlow::Continue;
            };
            let file = mode == picker::Mode::File;
            assert_eq!(model.iter_n_children(None), if file { 2 } else { 1 });
            if file {
                assert!(click_label(chooser.upcast_ref(), "Show hidden"));
                assert!(fill(chooser.upcast_ref(), "Filter this folder", "env"));
            }
            let model = tree.model().unwrap();
            assert_eq!(model.iter_n_children(None), 1);
            let iter = model.iter_first().unwrap();
            assert_eq!(model.value(&iter, 1).get::<String>().unwrap(), name);
            tree.selection().select_iter(&iter);
            assert!(click_label(chooser.upcast_ref(), "Choose"));
            glib::ControlFlow::Break
        });
        let selected = picker::choose(
            &app.ui.window,
            "Choose a path",
            "Choose",
            mode,
            Some(parent.path().into()),
        );
        assert_eq!(selected, Some(parent.path().join(name)));
    }
    glib::timeout_add_local(Duration::from_millis(10), move || {
        let chooser = record_editor("Open folder");
        let tree = find_widget::<gtk::TreeView>(chooser.upcast_ref()).unwrap();
        if tree.model().is_none() {
            return glib::ControlFlow::Continue;
        }
        assert!(fill(chooser.upcast_ref(), "Enter a path", "example"));
        assert!(click_label(chooser.upcast_ref(), "Open"));
        glib::ControlFlow::Break
    });
    assert_eq!(
        picker::choose(
            &app.ui.window,
            "Open folder",
            "Open",
            picker::Mode::Folder,
            Some(parent.path().into())
        ),
        Some(folder)
    );

    let window = &app.ui.window;
    glib::idle_add_local_once(clone!(@weak window => move || {
        let picker = record_editor("Add project");
        assert!(fill(picker.upcast_ref(), "Filter this folder", "temporary"));
        backdrop_gesture(&window, false, 100.);
        assert!(picker.is_visible());
        click_backdrop(&window, false);
    }));
    app.choose();
    assert!(app.project_links.borrow().is_empty());
}

fn has_dialog_backdrop(window: &gtk::Window) -> bool {
    window
        .child()
        .and_downcast::<gtk::Overlay>()
        .unwrap()
        .children()
        .iter()
        .any(|child| child.style_context().has_class("dialog-backdrop") && child.is_visible())
}

fn click_backdrop(window: &gtk::Window, header: bool) {
    backdrop_gesture(window, header, 0.);
}

fn backdrop_gesture(window: &gtk::Window, header: bool, distance: f64) {
    let layer = if header {
        window.titlebar()
    } else {
        window.child()
    };
    let backdrop = layer
        .and_downcast::<gtk::Overlay>()
        .unwrap()
        .children()
        .into_iter()
        .rev()
        .find(|w| w.is::<gtk::DrawingArea>() && w.is_visible() && w.is_sensitive())
        .unwrap();
    for (signal, kind, x) in [
        ("button-press-event", gdk::EventType::ButtonPress, 0.),
        (
            "button-release-event",
            gdk::EventType::ButtonRelease,
            distance,
        ),
    ] {
        let mut event = gdk::Event::new(kind);
        let button = event.downcast_mut::<gdk::EventButton>().unwrap().as_mut();
        button.button = 1;
        button.x_root = x;
        assert!(backdrop.emit_by_name::<bool>(signal, &[&event]));
    }
}

fn dialog_focus(dialog: &gtk::Box) -> gtk::Widget {
    dialog
        .toplevel()
        .and_downcast::<gtk::Window>()
        .unwrap()
        .focused_widget()
        .unwrap()
}

fn current_dialog(title: &str) -> Option<gtk::Box> {
    gtk::Window::list_toplevels()
        .into_iter()
        .filter_map(|window| window.downcast::<gtk::Window>().ok())
        .filter_map(|window| modal::active_dialog(&window))
        .find(|dialog| dialog.accessible().and_then(|a| a.name()).as_deref() == Some(title))
}

fn record_editor(title: &str) -> gtk::Box {
    let dialog = current_dialog(title).unwrap_or_else(|| panic!("Missing modal {title}"));
    let window = dialog.toplevel().and_downcast::<gtk::Window>().unwrap();
    assert_eq!(window.title().as_deref(), Some("ryn"));
    assert_eq!(dialog.parent(), window.child());
    assert_eq!(dialog.halign(), gtk::Align::Center);
    assert_eq!(dialog.valign(), gtk::Align::Center);
    assert!(has_dialog_backdrop(&window));
    dialog
}

fn settings_records(app: &Rc<App>) {
    let settings = &app.ui.settings;
    let workspace = settings.workspace.page.upcast_ref();
    assert!(!click_label(workspace, "Providers"));
    assert!(!click_label(workspace, "MCP servers"));
    settings.tabs.set_current_page(Some(1));
    let page = settings.agents.page.upcast_ref();
    assert!(settings.profiles.add.is_mapped());
    assert!(click_label(page, "Providers"));
    assert!(find_widget::<gtk::Entry>(page).is_none());
    assert!(click_label(page, "fixture"));
    let edit = record_editor("Edit provider");
    assert!(click_label(
        edit.upcast_ref(),
        "Test connection and list models"
    ));
    let result = find_widget::<gtk::TextView>(edit.upcast_ref())
        .unwrap()
        .buffer()
        .unwrap();
    wait_for(|| {
        result
            .text(&result.start_iter(), &result.end_iter(), false)
            .unwrap()
            .contains("128,000 context tokens · 8,192 max output tokens")
    });
    click_backdrop(&app.ui.window, false);
    wait_for(|| !edit.is_visible());
    assert!(click_label(page, "Add provider"));
    let provider = record_editor("Add provider");
    assert!(fill(provider.upcast_ref(), "Strata", "Local"));
    assert!(fill(
        provider.upcast_ref(),
        "http://127.0.0.1:8080/v1",
        "http://10.0.0.173:8080/v1"
    ));
    assert!(click_label(provider.upcast_ref(), "Save provider"));
    wait_for(|| !provider.is_visible());
    assert!(click_label(page, "Local"));
    let edit = record_editor("Edit provider");
    edit.hide();
    wait_for(|| !edit.is_visible());

    assert!(click_label(page, "MCP servers"));
    assert!(has_label(page, "Ryn bridge"));
    assert!(has_label(page, "Test bridge"));
    assert!(has_label(page, "External servers"));
    assert!(has_label(page, "Idle"));
    use runtime::mcp::Activity;
    let bridge = &settings.bridge;
    bridge.update("a", Activity::Listening);
    assert!(has_label(page, "Listening"));
    bridge.update("a", Activity::Connected);
    bridge.update("b", Activity::Listening);
    bridge.update("b", Activity::Connected);
    bridge.update("b", Activity::Connected);
    bridge.finish("a");
    bridge.update("b", Activity::Disconnected);
    assert!(has_label(page, "Connected"));
    bridge.update("b", Activity::Disconnected);
    assert!(has_label(page, "Listening"));
    bridge.finish("b");
    assert!(has_label(page, "Idle"));
    assert!(has_label(
        page,
        "The last agent connected successfully. Its turn ended."
    ));
    assert!(find_widget::<gtk::Entry>(page).is_none());
    assert!(click_label(page, "Add server"));
    let server = record_editor("Add server");
    assert!(fill(
        server.upcast_ref(),
        "Letters, digits and underscores",
        "example"
    ));
    assert!(fill(
        server.upcast_ref(),
        "Executable and arguments",
        "example --stdio"
    ));
    assert!(click_label(server.upcast_ref(), "Save server"));
    wait_for(|| !server.is_visible());
    assert!(has_label(page, "Ryn bridge"));
    assert!(click_label(page, "example"));
    let edit = record_editor("Edit server");
    edit.hide();
    wait_for(|| !edit.is_visible());

    assert!(!click_label(page, "Memory"));
    settings.tabs.set_current_page(Some(0));
    let page = workspace;
    assert!(click_label(page, "Memory"));
    assert!(find_widget::<gtk::TextView>(page).is_none());
    assert!(click_label(page, "Add memory"));
    let memory = record_editor("Add memory");
    find_widget::<gtk::TextView>(memory.upcast_ref())
        .unwrap()
        .buffer()
        .unwrap()
        .set_text("Remember the editor test");
    assert!(click_label(memory.upcast_ref(), "Save memory"));
    wait_for(|| !memory.is_visible());
    let search = find_widget::<gtk::Entry>(page).unwrap();
    search.set_text("missing result");
    assert!(!click_label(page, "Remember the editor test"));
    search.set_text("editor test");
    assert!(click_label(page, "Remember the editor test"));
    let edit = record_editor("Edit memory");
    find_widget::<gtk::TextView>(edit.upcast_ref())
        .unwrap()
        .buffer()
        .unwrap()
        .set_text("Updated editor test");
    assert!(click_label(edit.upcast_ref(), "Save memory"));
    wait_for(|| !edit.is_visible());
    assert_eq!(
        find_widget::<gtk::Entry>(page).unwrap().text(),
        "editor test"
    );
    assert!(click_label(page, "Updated editor test"));
    let edit = record_editor("Edit memory");
    find_widget::<gtk::TextView>(edit.upcast_ref())
        .unwrap()
        .buffer()
        .unwrap()
        .set_text("Cancel this");
    assert!(click_label(edit.upcast_ref(), "Cancel"));
    wait_for(|| !edit.is_visible());
    assert!(click_label(page, "Updated editor test"));
    let edit = record_editor("Edit memory");
    glib::idle_add_local_once(|| {
        let confirm = record_editor("Delete");
        assert!(has_label(&dialog_focus(&confirm), "Cancel"));
        assert!(click_label(confirm.upcast_ref(), "Delete"));
    });
    assert!(click_label(edit.upcast_ref(), "Delete memory"));
    wait_for(|| !edit.is_visible());
    assert!(
        history::History::open(&app.data)
            .unwrap()
            .0
            .query("SELECT id FROM notes WHERE body LIKE '%editor test'", &[])
            .unwrap()
            .is_empty()
    );
}

/// A worktree's terminals and chats sit under it, inside its project, and
/// removing the worktree from its Git page takes them away with its folder.
fn git_worktrees_nest_under_their_project() {
    use crate::git::{self, Start};
    let (root, repo) = git::tests::repository();
    let tree = root.path().join("trees").join("feat-x");
    git::add_worktree(&repo, &tree, "feat/x", &Start::New("main".into())).unwrap();
    let tree = tree.canonicalize().unwrap();
    let config = root.path().join("config");
    projects::add(&config, &repo).unwrap();
    let app = App::new(config, root.path().join("data"));
    {
        let links = app.project_links.borrow();
        assert!(links[0].1.git.is_visible() && links[0].1.home_git.is_visible());
    }
    assert!(app.registered(&tree));
    assert_eq!(git::owner(&tree).as_deref(), Some(repo.as_path()));
    let sidebar = app.ui.landing.sidebar.clone().upcast::<gtk::Widget>();
    // A worktree shows in the sidebar once it has a session.
    let header = || {
        labeled_button(&sidebar, "feat/x")
            .and_then(|b| b.parent())
            .is_some_and(|row| row.get_visible())
    };
    assert!(has_label(&sidebar, "feat/x") && !header());

    app.launch(&tree, Profile::Shell.into());
    wait_for(|| app.sessions.borrow().iter().any(|s| s.folder == tree));
    let row = app
        .sessions
        .borrow()
        .iter()
        .find(|s| s.folder == tree)
        .unwrap()
        .row
        .clone();
    let group = session_group(&row).upcast::<gtk::Widget>();
    let nested = group.parent().unwrap().downcast::<gtk::Box>().unwrap();
    let items = nested.children();
    let index = items.iter().position(|child| child == &group).unwrap();
    assert!(has_label(&items[index - 1], "feat/x"));
    assert!(header());
    // The worktree's group sits in its project's group.
    assert_eq!(
        session_group(&nested).parent(),
        app.project_links.borrow()[0].1.row.parent()
    );

    // The branch field lists the usual start first, finds branches as you
    // type, and Enter picks the first match.
    let picker = crate::repo::picker::BranchPicker::new(
        "origin/main",
        &["main".into(), "feat/a".into()],
        &["origin/main".into(), "origin/feat/b".into()],
        "origin/main",
    );
    let holder = gtk::Window::new(gtk::WindowType::Toplevel);
    holder.add(&picker.widget);
    holder.show_all();
    assert!(!picker.list.reveals_child());
    picker.button.emit_clicked();
    let list = picker.list.clone().upcast::<gtk::Widget>();
    assert!(picker.list.reveals_child());
    for name in [
        "main",
        "feat/a",
        "origin/feat/b",
        "Branches",
        "On the remote",
    ] {
        assert!(has_label(&list, name), "the branch list lacks {name}");
    }
    let search = find_widget::<gtk::SearchEntry>(&list).unwrap();
    search.set_text("feat/b");
    wait_for(|| labeled_button(&list, "feat/a").is_some_and(|b| !b.get_visible()));
    search.emit_activate();
    assert_eq!(picker.value(), "origin/feat/b");
    assert!(!picker.list.reveals_child(), "picking closes the list");
    assert!(has_label(picker.button.upcast_ref(), "origin/feat/b"));
    holder.close();

    app.open_repo(&tree);
    let page = app.repo.borrow().clone().unwrap();
    assert_eq!(page.project, repo);
    assert_eq!(
        app.ui.pages.visible_child().as_ref(),
        Some(page.page.upcast_ref())
    );
    wait_for(|| {
        has_label(page.board.upcast_ref(), "feat/x")
            && has_label(page.board.upcast_ref(), "In progress")
            && has_label(page.board.upcast_ref(), "No pull request yet")
            && has_label(page.history.upcast_ref(), "First")
    });

    // Picking a card opens its details, and picking it again closes them.
    let target = page.trees().into_iter().find(|t| !t.main).unwrap();
    assert!(!page.panel_open());
    assert!(click_label(page.board.upcast_ref(), "feat/x"));
    assert!(page.panel_open());
    let panel = page.panel.clone().upcast::<gtk::Widget>();
    for text in ["Folder", "Based on", "Chats", "New chat"] {
        assert!(has_label(&panel, text), "the panel lacks {text}");
    }
    assert!(click_label(page.board.upcast_ref(), "feat/x"));
    assert!(!page.panel_open());
    // A click on the board beside the cards closes the details too.
    assert!(click_label(page.board.upcast_ref(), "feat/x"));
    assert!(page.panel_open());
    let mut press = gdk::Event::new(gdk::EventType::ButtonPress);
    press
        .downcast_mut::<gdk::EventButton>()
        .unwrap()
        .as_mut()
        .button = 1;
    let _: bool = page.outside.emit_by_name("button-press-event", &[&press]);
    assert!(!page.panel_open());

    glib::idle_add_local_once(|| {
        let dialog = current_dialog("Remove worktree").expect("Missing removal prompt");
        assert!(click_label(dialog.upcast_ref(), "Remove worktree"));
    });
    app.remove_tree(&page, &target, None);
    assert!(app.sessions.borrow().iter().all(|s| s.folder != tree));
    wait_for(|| !tree.exists() && !has_label(&sidebar, "feat/x"));
    assert!(git::has_branch(&repo, "feat/x"), "an unmerged branch stays");
    assert!(!app.registered(&tree));
    app.ui.window.hide();
}

fn session_group(row: &gtk::Box) -> gtk::Revealer {
    row.ancestor(gtk::Revealer::static_type())
        .unwrap()
        .downcast()
        .unwrap()
}

fn assert_session_folder(row: &gtk::Box, folder: &str) {
    let group = session_group(row).upcast::<gtk::Widget>();
    let links = group.parent().unwrap().downcast::<gtk::Box>().unwrap();
    let items = links.children();
    let index = items.iter().position(|child| child == &group).unwrap();
    assert!(has_label(&items[index - 1], folder));
    assert!(!has_label(row.upcast_ref(), folder));
}

fn native_workspace(app: &Rc<App>, folder: &Path) {
    use crate::workspace::{MAIN, Policy, Project, Provider, Workspace};
    use serde_json::json;
    let server = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let mut agent = Agent::from(Profile::Native);
    agent.options.provider = "fixture".into();
    agent.options.model = "main".into();
    let mut w = Workspace {
        profile: agent.id.clone(),
        ..Default::default()
    };
    w.providers.insert(
        "fixture".into(),
        Provider {
            name: "fixture".into(),
            url: format!("http://{}/v1", server.local_addr().unwrap()),
            secret: String::new(),
        },
    );
    let fixture = native_server(server, folder.to_path_buf());
    w.permissions.insert("create_chat".into(), Policy::Ask);
    w.projects.insert(
        folder.into(),
        Project {
            profile: agent.id.clone(),
            model: "worker".into(),
            instructions: "worker rules".into(),
            ..Default::default()
        },
    );
    w.save(&app.config).unwrap();
    let mut other = Agent::from(Profile::Claude);
    other.options.model = "sonnet".into();
    other.custom = Some(profile::Config {
        executable: "/bin/false".into(),
        ..Default::default()
    });
    Agent::save(&app.config, &[agent, other.clone()]).unwrap();
    app.refresh_profiles();
    let link = app.project_links.borrow()[0].1.folder.clone();
    link.emit_clicked();
    assert!(app.chats.borrow().is_empty());
    let active_page = app.ui.pages.visible_child();
    app.project_menu(&link, folder);
    let menu = gtk::grab_get_current().unwrap();
    assert!(has_label(&menu, "Open terminal"));
    assert!(has_label(&menu, "Project defaults…"));
    assert!(has_label(&menu, &other.name));
    menu.downcast_ref::<gtk::Popover>().unwrap().popdown();
    wait_for(|| !menu.is_mapped());
    assert_eq!(app.ui.pages.visible_child(), active_page);
    let mut restricted = w.clone();
    restricted.projects.get_mut(folder).unwrap().allowed = vec![w.profile.clone()];
    restricted.save(&app.config).unwrap();
    let plus = app.project_links.borrow()[0].1.new_chat.clone();
    plus.emit_clicked();
    let menu = gtk::grab_get_current().unwrap();
    assert!(app.chats.borrow().is_empty());
    assert!(has_label(&menu, "Open terminal"));
    assert!(!has_label(&menu, &other.name));
    assert!(click_label(&menu, "Project default · Ryn Native (worker)"));
    wait_for(|| !menu.is_mapped());
    w.save(&app.config).unwrap();
    let direct = app.chats.borrow().values().next().unwrap().clone();
    assert_eq!(direct.folder.as_deref(), Some(folder));
    assert_eq!(direct.selected_agent().options.model, "worker");
    assert_eq!(
        app.ui.pages.visible_child().as_ref(),
        Some(direct.page.upcast_ref())
    );
    let composer = direct.page.children().last().unwrap().clone();
    let model = labeled_button(&composer, "worker").unwrap();
    wait_for(|| {
        model.description().as_deref() == Some("Change model · worker\n32,768 context tokens")
    });
    let entry = find_widget::<gtk::TextView>(&composer).unwrap();
    assert_eq!(
        app.ui.window.focused_widget().as_ref(),
        Some(entry.upcast_ref())
    );
    entry.buffer().unwrap().set_text("Unsent project draft");
    app.key_press(
        gdk::keys::constants::N,
        gdk::ModifierType::CONTROL_MASK | gdk::ModifierType::SHIFT_MASK,
    );
    let menu = gtk::grab_get_current().unwrap();
    assert_eq!(app.chats.borrow().len(), 1);
    assert!(click_label(&menu, "Ryn Native"));
    wait_for(|| !menu.is_mapped());
    let next = app
        .chats
        .borrow()
        .values()
        .find(|c| c.id != direct.id)
        .unwrap()
        .clone();
    assert_eq!(
        app.ui.pages.visible_child().as_ref(),
        Some(next.page.upcast_ref())
    );
    assert_eq!(next.folder, direct.folder);
    assert_eq!(next.selected_agent().options.model, "main");
    app.focus_chat(&direct);
    let profile = labeled_button(&composer, "Ryn Native").unwrap();
    profile.emit_clicked();
    let menu = gtk::grab_get_current().unwrap();
    assert!(click_label(&menu, "Manage profiles…"));
    wait_for(|| !menu.is_mapped());
    app.edit_agent(Some(0));
    let editor = record_editor("Edit profile");
    let name = find_widget::<gtk::Entry>(editor.upcast_ref()).unwrap();
    assert_eq!(name.text(), "Ryn Native");
    name.set_text("ryn local");
    wait_for(|| {
        labeled_combo(editor.upcast_ref(), "Model")
            .unwrap()
            .is_sensitive()
    });
    assert!(click_label(editor.upcast_ref(), "Save changes"));
    wait_for(|| !editor.is_visible());
    app.close_settings();
    assert!(has_label(profile.upcast_ref(), "ryn local"));
    assert_eq!(
        profile.description().as_deref(),
        Some("Change profile · ryn local")
    );
    assert_eq!(app.ui.page_title.text(), "ryn local");
    assert!(has_label(direct.row.upcast_ref(), "ryn local"));
    assert!(has_label(next.page.upcast_ref(), "ryn local"));
    assert_eq!(direct.selected_agent().name, "ryn local");
    app.focus_chat(&next);
    app.focus_chat(&direct);
    assert_eq!(app.ui.page_title.text(), "ryn local");
    assert_eq!(direct.selected_agent().options.model, "worker");
    let group = session_group(&direct.row);
    link.emit_clicked();
    assert!(!group.reveals_child());
    wait_for(|| !direct.row.is_mapped() && !next.row.is_mapped());
    assert_eq!(
        app.ui.pages.visible_child().as_ref(),
        Some(direct.page.upcast_ref())
    );
    link.emit_clicked();
    assert!(group.reveals_child());
    wait_for(|| direct.row.is_mapped() && next.row.is_mapped());
    assert_eq!(app.chats.borrow().len(), 2);
    assert_eq!(
        app.ui.pages.visible_child().as_ref(),
        Some(direct.page.upcast_ref())
    );
    assert_session_folder(&direct.row, &folder_name(folder));
    assert_eq!(direct.row.parent(), next.row.parent());
    let buffer = entry.buffer().unwrap();
    assert_eq!(
        buffer
            .text(&buffer.start_iter(), &buffer.end_iter(), false)
            .unwrap(),
        "Unsent project draft"
    );
    assert!(
        history::History::open(&app.data)
            .unwrap()
            .binding(&direct.id)
            .unwrap()
            .is_none()
    );
    app.dismiss_chat(&next);
    assert!(group.is_visible());
    app.dismiss_chat(&direct);
    assert!(!group.is_visible());
    app.open_settings(false);
    assert_eq!(app.ui.settings.tabs.current_page(), Some(0));
    app.open_settings(true);
    app.edit_agent(Some(0));
    let profile = record_editor("Edit profile");
    wait_for(|| {
        has_label(
            profile.upcast_ref(),
            "128,000 context tokens · 8,192 max output tokens",
        )
    });
    let model = labeled_combo(profile.upcast_ref(), "Model").unwrap();
    assert!(model.is_mapped());
    assert!(!model.has_entry());
    assert_eq!(model.active_id().as_deref(), Some("main"));
    assert_eq!(model.model().unwrap().iter_n_children(None), 3);
    assert!(!model.set_active_id(Some("manual")));
    assert!(model.set_active_id(Some("worker")));
    assert!(has_label(profile.upcast_ref(), "32,768 context tokens"));
    assert!(click_label(
        profile.upcast_ref(),
        "Generation and external tools"
    ));
    assert!(click_label(profile.upcast_ref(), "Back to profile"));
    assert_eq!(model.active_id().as_deref(), Some("worker"));
    let provider = find_widget::<gtk::ComboBoxText>(profile.upcast_ref()).unwrap();
    assert!(provider.set_active_id(Some("")));
    assert!(!model.is_sensitive());
    assert!(!model.set_active_id(Some("worker")));
    assert!(!has_label(profile.upcast_ref(), "32,768 context tokens"));
    assert!(provider.set_active_id(Some("fixture")));
    assert!(!model.is_sensitive());
    wait_for(|| model.is_sensitive());
    assert_eq!(model.active_id().as_deref(), Some(""));
    assert!(click_label(profile.upcast_ref(), "Save changes"));
    assert!(has_label(
        profile.upcast_ref(),
        "Choose a model from the selected provider."
    ));
    assert!(model.set_active_id(Some("main")));
    click_backdrop(&app.ui.window, false);
    wait_for(|| !profile.is_visible());
    app.agents.borrow_mut()[0].options.model = "retired".into();
    app.edit_agent(Some(0));
    app.agents.borrow_mut()[0].options.model = "main".into();
    let retired = record_editor("Edit profile");
    wait_for(|| {
        has_label(
            retired.upcast_ref(),
            "The previous model is unavailable. Choose another model.",
        )
    });
    let replacement = labeled_combo(retired.upcast_ref(), "Model").unwrap();
    assert_eq!(replacement.active_text().as_deref(), Some("Choose a model"));
    assert!(click_label(retired.upcast_ref(), "Save changes"));
    assert!(has_label(
        retired.upcast_ref(),
        "Choose a model from the selected provider."
    ));
    click_backdrop(&app.ui.window, false);
    wait_for(|| !retired.is_visible());
    app.open_settings(false);
    let page = &app.ui.settings.workspace.page;
    let permissions = find_widget::<gtk::Revealer>(page.upcast_ref()).unwrap();
    assert!(!permissions.reveals_child());
    assert!(click_label(page.upcast_ref(), "Tool permissions"));
    assert!(permissions.reveals_child());
    assert!(click_label(page.upcast_ref(), "Tool permissions"));
    assert!(!permissions.reveals_child());
    settings_records(app);
    let skill = app.config.join("skills/ryn-fixture");
    fs::create_dir_all(&skill).unwrap();
    fs::write(skill.join("SKILL.md"), "Delegate this request. $ARGUMENTS").unwrap();
    assert!(click_label(page.upcast_ref(), "Skills"));
    wait_for(|| has_label(page.upcast_ref(), "/ryn-fixture"));
    assert!(fill(
        page.upcast_ref(),
        "Search skills and sources",
        "ryn-fixture"
    ));
    assert!(click_label(page.upcast_ref(), "Refresh"));
    wait_for(|| has_label(page.upcast_ref(), "/ryn-fixture"));
    for section in [
        "Projects",
        "Instructions",
        "Context",
        "Usage & diagnostics",
        "Orchestrator",
    ] {
        assert!(click_label(page.upcast_ref(), section));
    }
    app.close_settings();
    let worker_skill = folder.join(".ryn/skills/ryn-worker");
    fs::create_dir_all(&worker_skill).unwrap();
    fs::write(
        worker_skill.join("SKILL.md"),
        "---\ndescription: Worker fixture\n---\nWorker task is $ARGUMENTS",
    )
    .unwrap();
    app.ui.orchestrator.emit_clicked();
    let parent = app.chats.borrow()[MAIN].clone();
    let list = find_widget::<gtk::ListBox>(parent.page.upcast_ref()).unwrap();
    let composer = parent.page.children().last().unwrap().clone();
    let entry = find_widget::<gtk::TextView>(&composer).unwrap();
    assert_eq!(
        app.ui.window.focused_widget().as_ref(),
        Some(entry.upcast_ref())
    );
    let choose = |composer: &gtk::Widget, button: &str, option: &str, excluded: &str| {
        assert!(click_label(composer, button));
        let menu = gtk::grab_get_current().unwrap();
        wait_for(|| has_label(&menu, option));
        assert!(!has_label(&menu, excluded));
        assert!(click_label(&menu, option));
        wait_for(|| !menu.is_mapped());
    };
    choose(&composer, "Default effort", "High", "Max");
    assert_eq!(
        Workspace::load(&app.config).unwrap().reasoning.as_deref(),
        Some("high")
    );
    let buffer = entry.buffer().unwrap();
    buffer.set_text("/ryn:mem");
    wait_for(|| list.is_mapped() && list.selected_row().is_some());
    let selected = list.selected_row().unwrap();
    assert!(has_label(selected.upcast_ref(), "/ryn:memory"));
    list.emit_by_name::<()>("row-activated", &[&selected]);
    assert_eq!(
        buffer
            .text(&buffer.start_iter(), &buffer.end_iter(), false)
            .unwrap(),
        "/ryn:memory "
    );
    assert!(!list.is_mapped());
    buffer.set_text("");
    let mut approvals = 0;
    glib::timeout_add_local(Duration::from_millis(20), move || {
        if let Some(dialog) = current_dialog("Review agent request") {
            assert!(click_label(dialog.upcast_ref(), "Allow once"));
            approvals += 1;
            if approvals == 3 {
                return glib::ControlFlow::Break;
            }
        }
        glib::ControlFlow::Continue
    });
    buffer.set_text("/ryn-fixt");
    wait_for(|| {
        list.is_mapped()
            && list
                .selected_row()
                .is_some_and(|row| has_label(row.upcast_ref(), "/ryn-fixture"))
    });
    list.emit_by_name::<()>("row-activated", &[&list.selected_row().unwrap()]);
    buffer.insert_at_cursor("Check files");
    assert!(click_label(&composer, "Send"));
    wait_for(|| app.chats.borrow().values().all(|c| !c.busy()));
    let db = history::History::open(&app.data).unwrap();
    assert_eq!(db.read(MAIN).unwrap().last().unwrap().text, "Assigned");
    let tasks = app.visible_tasks(&db, &w).unwrap();
    assert_eq!(tasks[0][3], "Completed");
    let worker = app.restore(&tasks[0][0]).unwrap();
    assert_eq!(
        db.read(&worker.id).unwrap()[0].text,
        "/ryn-worker Test assignment"
    );
    app.focus_chat(&worker);
    let composer = worker.page.children().last().unwrap().clone();
    choose(&composer, "Default effort", "Low", "Max");
    assert!(click_label(&composer, "worker"));
    let menu = gtk::grab_get_current().unwrap();
    assert!(has_label(&menu, "32,768 context tokens"));
    assert!(has_label(&menu, "65,536 context tokens"));
    assert!(click_label(&menu, "selected"));
    wait_for(|| !menu.is_mapped());
    assert_eq!(
        labeled_button(&composer, "selected")
            .unwrap()
            .description()
            .as_deref(),
        Some("Change model · selected\n65,536 context tokens")
    );
    choose(&composer, "Default effort", "Max", "Low");
    assert_eq!(parent.selected_agent().options.reasoning, "high");
    assert_eq!(parent.selected_agent().options.model, "main");
    let context = glib::MainContext::default();
    app.focus_chat(&parent);
    let unread = || worker.row.style_context().has_class("unread");
    assert!(!unread());
    context
        .block_on(app.execute_tool(
            &parent,
            "ryn_send",
            &json!({"chat":worker.id,"message":"Follow up","skill":"ryn-worker"}),
        ))
        .unwrap();
    wait_for(|| !worker.busy());
    // The reply came while another chat was open, so the sidebar marks it.
    wait_for(unread);
    assert!(!has_label(worker.row.upcast_ref(), "Ready"));
    let messages = db.read(&worker.id).unwrap();
    assert_eq!(messages[2].text, "/ryn-worker Follow up");
    assert_eq!(messages[3].text, "Work done");
    let mut private = Workspace::load(&app.config).unwrap();
    private.projects.get_mut(folder).unwrap().private = true;
    private.save(&app.config).unwrap();
    assert!(
        context
            .block_on(app.execute_tool(&parent, "ryn_list_skills", &json!({"project":folder})))
            .is_err()
    );
    private.projects.get_mut(folder).unwrap().private = false;
    private.save(&app.config).unwrap();
    app.focus_chat(&worker);
    assert!(worker.page.is_child_visible());
    assert!(!unread());
    app.show_archive();
    let archive = app.ui.archive.upcast_ref();
    assert!(!has_label(archive, "/ryn-worker Test assignment"));
    app.focus_chat(&worker);
    session_action(&worker.row, "Rename");
    let editor = record_editor("Rename session");
    let input = find_widget::<gtk::Entry>(editor.upcast_ref()).unwrap();
    assert_eq!(input.text(), "/ryn-worker Test assignment");
    assert_eq!(input.selection_bounds(), Some((0, 27)));
    input.set_text("Unfinished name");
    for exit in ["Cancel", "Escape", "Backdrop", "Close"] {
        glib::idle_add_local_once(move || {
            let prompt = record_editor("Are you sure?");
            let action = if exit == "Close" {
                "Discard changes"
            } else {
                "Keep editing"
            };
            assert!(click_label(prompt.upcast_ref(), action));
        });
        match exit {
            "Cancel" => assert!(click_label(editor.upcast_ref(), "Cancel")),
            "Escape" => {
                app.key_press(gdk::keys::constants::Escape, gdk::ModifierType::empty());
            }
            "Backdrop" => click_backdrop(&app.ui.window, false),
            _ => find_widget::<gtk::Button>(editor.upcast_ref())
                .unwrap()
                .emit_clicked(),
        }
        assert_eq!(editor.is_visible(), exit != "Close");
        assert_eq!(input.text(), "Unfinished name");
    }
    assert!(has_label(
        worker.row.upcast_ref(),
        "/ryn-worker Test assignment"
    ));
    rename_session(&worker.row, "Check files");
    assert_eq!(app.ui.page_title.text(), "Check files");
    assert_eq!(worker.selected_agent().name, "ryn local");
    assert_eq!(
        db.title(&worker.id).unwrap().as_deref(),
        Some("Check files")
    );
    assert_eq!(db.read(&worker.id).unwrap(), messages);
    glib::idle_add_local_once(|| {
        let prompt = record_editor("Archive chat");
        assert!(has_label(&dialog_focus(&prompt), "Cancel"));
        assert!(click_label(prompt.upcast_ref(), "Archive chat"));
    });
    app.key_press(
        gdk::keys::constants::W,
        gdk::ModifierType::CONTROL_MASK | gdk::ModifierType::SHIFT_MASK,
    );
    assert!(!app.chats.borrow().contains_key(&worker.id));
    assert!(db.binding(&worker.id).unwrap().unwrap().archived);
    assert!(app.restore(&worker.id).is_err());
    assert!(db.tasks().unwrap().is_empty());
    let restarted = App::new(app.config.clone(), app.data.clone());
    assert!(!restarted.saved_rows.borrow().contains_key(&worker.id));
    restarted.show_archive();
    assert!(has_label(restarted.ui.archive.upcast_ref(), "Check files"));
    restarted.ui.window.hide();
    drop(restarted);
    app.show_archive();
    assert!(click_label(archive, "Check files"));
    assert!(has_label(archive, "Work done"));
    assert!(click_label(archive, "Restore"));
    let restored = app.chats.borrow()[&worker.id].clone();
    assert!(!db.binding(&worker.id).unwrap().unwrap().archived);
    let restarted = App::new(app.config.clone(), app.data.clone());
    let row = restarted.saved_rows.borrow()[&worker.id].clone();
    assert_session_folder(&row, &folder_name(folder));
    restarted.show_archive();
    assert!(!has_label(restarted.ui.archive.upcast_ref(), "Check files"));
    rename_session(&row, "Project review");
    assert!(click_label(row.upcast_ref(), "Project review"));
    assert_eq!(restarted.ui.page_title.text(), "Project review");
    assert!(!restarted.saved_rows.borrow().contains_key(&worker.id));
    let resumed = restarted.chats.borrow()[&worker.id].clone();
    assert!(resumed.page.is_child_visible());
    assert_eq!(resumed.selected_agent(), restored.selected_agent());
    restarted.ui.window.hide();
    drop(restarted);
    assert_eq!(db.read(&worker.id).unwrap(), messages);
    assert!(restored.page.is_child_visible());
    assert_eq!(restored.selected_agent().options.model, "selected");
    assert_eq!(restored.selected_agent().options.reasoning, "max");
    app.focus_chat(&restored);
    choose(
        restored.page.upcast_ref(),
        &restored.selected_agent().name,
        &other.name,
        "Project defaults…",
    );
    let changed = app.restore(&worker.id).unwrap();
    assert_eq!(changed.selected_agent(), other);
    assert_eq!(changed.selected_agent().options.reasoning, "");
    app.dismiss_chat(&changed);
    app.focus_chat(&parent);
    app.open_settings(false);
    assert_eq!(app.ui.settings.tabs.current_page(), Some(0));
    assert!(!parent.busy());
    assert!(fill(page.upcast_ref(), "Use profile model", "switched"));
    let monitor = find_widget::<gtk::Switch>(page.upcast_ref()).unwrap();
    monitor.set_active(false);
    let instructions = find_widget::<gtk::TextView>(page.upcast_ref()).unwrap();
    instructions.buffer().unwrap().set_text("Draft");
    assert!(click_label(page.upcast_ref(), "Restore default"));
    assert!(click_label(page.upcast_ref(), "Orchestrator"));
    assert!(click_label(page.upcast_ref(), "Save changes"));
    click_backdrop(&app.ui.window, false);
    assert!(!app.ui.settings.modal.is_open());
    let saved = Workspace::load(&app.config).unwrap();
    assert_eq!(saved.model, "switched");
    assert_eq!(saved.reasoning, None);
    assert_eq!(saved.role, workspace::ROLE);
    assert!(!saved.monitor && saved.notify);
    assert_ne!(app.chats.borrow()[MAIN].page, parent.page);
    let parent = app.chats.borrow()[MAIN].clone();
    let profile = find_widget::<gtk::Button>(parent.page.children().last().unwrap()).unwrap();
    assert!(has_label(
        profile.upcast_ref(),
        &parent.selected_agent().name
    ));
    app.ask(&parent, "Continue".into(), None).unwrap();
    assert!(!profile.is_sensitive());
    wait_for(|| !parent.busy());
    assert!(profile.is_sensitive());
    assert_eq!(db.read(MAIN).unwrap().last().unwrap().text, "Continued");
    let reply = db.read(MAIN).unwrap().last().unwrap().position;
    assert!(db.thinking(MAIN, reply).unwrap()[&reply].contains("Checking the assignment."));
    assert!(has_label(parent.page.upcast_ref(), "Thought briefly"));
    assert!(has_label(
        parent.page.upcast_ref(),
        "Checking the assignment."
    ));
    // The reply was drawn again from ryn.db; its saved steps still open and close.
    let steps = labeled_button(parent.page.upcast_ref(), "Thought briefly").unwrap();
    let revealer = steps
        .parent()
        .and_downcast::<gtk::Container>()
        .unwrap()
        .children()
        .into_iter()
        .find_map(|child| child.downcast::<gtk::Revealer>().ok())
        .unwrap();
    assert!(!revealer.reveals_child());
    steps.emit_clicked();
    assert!(revealer.reveals_child());
    steps.emit_clicked();
    assert!(!revealer.reveals_child());
    fixture.join().unwrap();

    let draft = |chat: &chats::Chat| {
        let composer = chat.page.children().pop().unwrap();
        find_widget::<gtk::TextView>(&composer)
            .unwrap()
            .buffer()
            .unwrap()
    };
    draft(&parent).set_text("Unsent draft");
    profile.emit_clicked();
    let menu = gtk::grab_get_current().unwrap();
    assert!(click_label(&menu, &parent.selected_agent().name));
    wait_for(|| !menu.is_mapped());
    assert_eq!(Workspace::load(&app.config).unwrap().model, "switched");
    profile.emit_clicked();
    assert!(!app.ui.settings.modal.is_open());
    let menu = gtk::grab_get_current().unwrap();
    assert!(has_label(&menu, "✓"));
    assert!(has_label(&menu, "Manage profiles…"));
    assert!(click_label(&menu, &other.name));
    let switched = app.chats.borrow()[MAIN].clone();
    assert!(switched.page.is_child_visible());
    assert!(!app.ui.settings.modal.is_open());
    assert_eq!(switched.selected_agent(), other);
    let saved = Workspace::load(&app.config).unwrap();
    assert_eq!(saved.profile, other.id);
    assert!(saved.model.is_empty());
    assert_eq!(saved.projects[folder].profile, parent.selected_agent().id);
    let buffer = draft(&switched);
    assert_eq!(
        buffer
            .text(&buffer.start_iter(), &buffer.end_iter(), false)
            .unwrap(),
        "Unsent draft"
    );
    assert!(has_label(switched.page.upcast_ref(), "Continued"));
    assert!(has_label(switched.page.upcast_ref(), "Thought briefly"));
    wait_for(|| !menu.is_mapped());
    assert!(click_label(switched.page.upcast_ref(), &other.name));
    let menu = gtk::grab_get_current().unwrap();
    let focused = app.ui.window.focused_widget().unwrap();
    assert!(has_label(&focused, &other.name) && has_label(&focused, "✓"));
    assert!(click_label(&menu, "Manage profiles…"));
    assert!(app.ui.settings.modal.is_open());
    assert_eq!(app.ui.settings.tabs.current_page(), Some(1));
    let mut profiles = Agent::load(&app.config).unwrap();
    profiles[1].name = "Renamed Claude".into();
    Agent::save(&app.config, &profiles).unwrap();
    app.refresh_profiles();
    app.close_settings();
    assert!(has_label(switched.page.upcast_ref(), "Renamed Claude"));
    assert_eq!(app.ui.page_title.text(), "Orchestrator");
    app.open_main();
    assert_eq!(draft(&app.chats.borrow()[MAIN]), buffer);
}

fn native_server(server: std::net::TcpListener, path: PathBuf) -> thread::JoinHandle<()> {
    use serde_json::{Value, json};
    use std::io::{BufRead, BufReader, Read, Write};
    thread::spawn(move || {
        let mut i = 0;
        while i < 6 {
            let (mut conn, _) = server.accept().unwrap();
            let mut reader = BufReader::new(&mut conn);
            let mut len = 0;
            let mut discovery = false;
            loop {
                let mut line = String::new();
                reader.read_line(&mut line).unwrap();
                if line.trim().is_empty() {
                    break;
                }
                discovery |= line.starts_with("GET /v1/models ");
                if let Some(v) = line.to_lowercase().strip_prefix("content-length: ") {
                    len = v.trim().parse().unwrap()
                }
            }
            if discovery {
                let models = json!({"data":[
                    {"id":"main","context_length":128000,"max_output_tokens":8192,"supported_reasoning_efforts":["low","high"]},
                    {"id":"worker","max_model_len":32768,"supported_reasoning_efforts":["low"]},
                    {"id":"selected","context_window":65536,"supported_reasoning_efforts":["high","max"]}
                ]})
                .to_string();
                write!(conn,"HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nConnection: close\r\nContent-Length: {}\r\n\r\n{models}",models.len()).unwrap();
                continue;
            }
            let mut data = vec![0; len];
            reader.read_exact(&mut data).unwrap();
            let req: Value = serde_json::from_slice(&data).unwrap();
            let msgs = &req["messages"];
            let response = if i == 0 {
                assert_eq!(req["model"], "main");
                assert_eq!(req["reasoning_effort"], "high");
                assert!(
                    msgs[0]["content"]
                        .as_str()
                        .unwrap()
                        .contains("coordinate work")
                );
                assert!(
                    msgs[1]["content"]
                        .as_str()
                        .unwrap()
                        .contains("Delegate this request. Check files")
                );
                let args = json!({"project":path,"query":"ryn-worker"}).to_string();
                let msg = json!({"choices":[{"delta":{"tool_calls":[{"index":0,"id":"list","function":{"name":"ryn_list_skills","arguments":args}}]},"finish_reason":"tool_calls"}]});
                format!("data: {msg}\n\ndata: [DONE]\n\n")
            } else if i == 1 {
                let result = msgs[3]["content"].as_str().unwrap();
                assert!(!result.contains("Worker task is"));
                let result: Value = serde_json::from_str(result).unwrap();
                let selected = &result["skills"][0];
                assert_eq!(selected["skill"], "ryn-worker");
                assert!(
                    selected["skill_id"]
                        .as_str()
                        .unwrap()
                        .contains(".ryn/skills/ryn-worker/")
                );
                let args = json!({"project":path,"message":"Test assignment","skill":selected["skill"],"skill_id":selected["skill_id"]}).to_string();
                let msg = json!({"choices":[{"delta":{"tool_calls":[{"index":0,"id":"first","function":{"name":"ryn_create_","arguments":""}}]}}]});
                let rest = json!({"choices":[{"delta":{"tool_calls":[{"index":0,"function":{"name":"chat","arguments":args}}]},"finish_reason":"tool_calls"}]});
                format!("data: {msg}\n\ndata: {rest}\n\ndata: [DONE]\n\n")
            } else {
                let text = match req["model"].as_str().unwrap() {
                    "worker" | "selected" => {
                        if i == 4 {
                            assert_eq!(req["model"], "selected");
                            assert_eq!(req["reasoning_effort"], "max");
                        } else {
                            assert!(req.get("reasoning_effort").is_none());
                        }
                        assert!(
                            msgs[0]["content"]
                                .as_str()
                                .unwrap()
                                .contains("worker rules")
                        );
                        let prompt = msgs.as_array().unwrap().last().unwrap()["content"]
                            .as_str()
                            .unwrap();
                        let expected = if i == 4 {
                            "Follow up"
                        } else {
                            "Test assignment"
                        };
                        assert!(prompt.ends_with(&format!("Worker task is {expected}")));
                        "Work done"
                    }
                    "main" => {
                        assert_eq!(msgs[5]["role"], "tool");
                        assert!(msgs[5]["content"].as_str().unwrap().contains("Working"));
                        "Assigned"
                    }
                    "switched" => {
                        assert!(
                            msgs.as_array()
                                .unwrap()
                                .iter()
                                .any(|m| m["content"] == "Assigned")
                        );
                        "Continued"
                    }
                    _ => panic!(),
                };
                let msg = json!({"choices":[{"delta":{"content":text},"finish_reason":"stop"}],"usage":{"total_tokens":40}});
                if text == "Continued" {
                    let thought = json!({"choices":[{"delta":{"reasoning_content":"Checking the assignment."}}]});
                    format!("data: {thought}\n\ndata: {msg}\n\ndata: [DONE]\n\n")
                } else {
                    format!("data: {msg}\n\ndata: [DONE]\n\n")
                }
            };
            write!(conn,"HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nConnection: close\r\nContent-Length: {}\r\n\r\n{response}",response.len()).unwrap();
            i += 1;
        }
    })
}
