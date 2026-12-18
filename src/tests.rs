use super::*;
use std::{
    fs, thread,
    time::{Duration, Instant},
};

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

fn click_label(widget: &gtk::Widget, text: &str) -> bool {
    if let Some(button) = widget.downcast_ref::<gtk::Button>()
        && find_widget::<gtk::Label>(widget).is_some_and(|label| label.text() == text)
    {
        button.emit_clicked();
        return true;
    }
    widget
        .downcast_ref::<gtk::Container>()
        .is_some_and(|c| c.children().iter().any(|child| click_label(child, text)))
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
    let project = tempfile::tempdir().unwrap();
    let config = project.path().join("config");
    let app = App::new(config.clone(), project.path().join("data"));
    assert!(app.ui.landing.page.is_child_visible());
    assert!(!app.ui.project_crumb.is_visible());
    assert!(!app.ui.new_chat.is_visible());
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
    assert!(app.ui.composer.is_child_visible());
    assert!(app.ui.project_crumb.is_visible());
    assert_eq!(app.folder.borrow().as_ref(), Some(&initial));
    app.ui.go_home.emit_clicked();
    assert!(app.ui.landing.page.is_child_visible());
    assert!(app.folder.borrow().is_none());
    let link = app.project_links.borrow()[0].1.clone();
    link.emit_clicked();
    assert!(app.ui.composer.is_child_visible());
    assert_eq!(app.theme.get(), Theme::Light);
    let settings = &app.ui.settings;
    assert!(app.agents.borrow().is_empty());
    assert!(!app.ui.profile.is_visible());
    app.ui.start.emit_clicked();
    assert!(settings.modal.is_open());
    assert!(!app.ui.start.is_sensitive());
    let panel = &settings.agents;
    assert_eq!(panel.page.visible_child_name().as_deref(), Some("editor"));
    let editor = panel.page.visible_child().unwrap();
    let name = find_widget::<gtk::Entry>(&editor).unwrap();
    name.set_text("Draft");
    settings.tabs.set_current_page(Some(2));
    assert_eq!(settings.tabs.current_page(), Some(2));
    settings.tabs.set_current_page(Some(1));
    assert_eq!(name.text(), "Draft");
    assert!(app.agents.borrow().is_empty());
    app.key_press(gdk::keys::constants::Escape, gdk::ModifierType::empty());
    assert!(!settings.modal.is_open());
    assert_eq!(
        app.ui.window.focused_widget().as_ref(),
        Some(app.ui.start.upcast_ref())
    );
    assert!(!config.join("profiles.json").exists());

    app.ui.preferences.emit_clicked();
    let general = settings.tabs.nth_page(Some(0)).unwrap();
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
        let editor = panel.page.visible_child().unwrap();
        find_widget::<gtk::Entry>(&editor).unwrap().set_text(label);
        assert!(click_label(&editor, cli));
        assert!(click_label(&editor, "Create profile"));
        assert_eq!(panel.page.visible_child_name().as_deref(), Some("list"));
    }
    assert_eq!(app.agents.borrow()[0].name, "Work");
    assert_eq!(app.agents.borrow()[0].kind, Profile::Claude);
    assert!(click_label(
        &panel.page.visible_child().unwrap(),
        "Make default"
    ));
    assert_eq!(Agent::load(&config).unwrap()[0].name, "Personal");
    settings.close.emit_clicked();
    assert!(app.ui.profile.is_visible());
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
        app.add_project(&folder);
        let launch = Launch {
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
        app.open_session(agent, folder, launch);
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
    app.ui.go_home.emit_clicked();
    assert!(app.ui.landing.page.is_child_visible());
    app.remove_project(&project.path().join("Codex"));
    assert_eq!(app.sessions.borrow().len(), 4);
    app.show(Some(1));
    assert!(!app.ui.new_chat.is_visible());
    app.show(Some(4));
    assert!(app.ui.new_chat.is_visible());
    let focus = app.ui.window.focused_widget();
    app.key_press(gdk::keys::constants::comma, gdk::ModifierType::CONTROL_MASK);
    assert!(settings.modal.is_open());
    assert!(!app.ui.shell.is_sensitive());
    assert_eq!(app.agents.borrow()[0].name, "Personal");
    app.key_press(
        gdk::keys::constants::N,
        gdk::ModifierType::CONTROL_MASK | gdk::ModifierType::SHIFT_MASK,
    );
    assert!(!app.ui.composer.is_child_visible());
    app.edit_agent(Some(0));
    let editor = panel.page.visible_child().unwrap();
    find_widget::<gtk::Entry>(&editor)
        .unwrap()
        .set_text("Cancelled");
    assert!(click_label(&editor, "Cancel"));
    assert_eq!(app.agents.borrow()[0].name, "Personal");
    settings.close.emit_clicked();
    assert_eq!(app.ui.window.focused_widget(), focus);
    app.ui.theme_switch.emit_clicked();
    assert_eq!(app.theme.get(), Theme::Dark);
    assert_eq!(theme::Appearance::load(&config), theme::Appearance::Dark);
    for session in app.sessions.borrow().iter().rev() {
        app.show(Some(session.id));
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
    assert!(app.ui.composer.is_child_visible());
    assert!(!app.ui.sessions_title.is_visible());
    let history = history::History::open(&app.data).unwrap();
    let chats = history.list().unwrap();
    assert_eq!(chats.len(), 2);
    for chat in chats {
        assert_eq!(
            chat.title,
            if chat.profile == "Work" {
                "Work #2"
            } else {
                "Secondary #4"
            }
        );
    }
    app.ui.preferences.emit_clicked();
    assert_eq!(settings.tabs.current_page(), Some(0));
    settings.tabs.set_current_page(Some(2));
    let page = settings.tabs.nth_page(Some(2)).unwrap();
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
    app.ui.profile.emit_clicked();
    assert_eq!(settings.tabs.current_page(), Some(1));
    app.edit_agent(Some(0));
    let editor = panel.page.visible_child().unwrap();
    assert!(click_label(&editor, "Custom"));
    assert!(fill(&editor, "Command or absolute path", "/bin/sh"));
    assert!(fill(
        &editor,
        "Optional flags and values",
        r#"-c 'printf "%s" "$DEMO" > launched'"#
    ));
    assert!(click_label(&editor, "+ Variable"));
    assert!(fill(&editor, "Variable name", "DEMO"));
    assert!(fill(&editor, "Value", "test passed"));
    assert!(click_label(&editor, "Save changes"));
    let saved = Agent::load(&config).unwrap();
    assert_eq!(saved[0].kind, Profile::Custom);
    assert_eq!(
        saved[0].custom.as_ref().unwrap().variables["DEMO"],
        "test passed"
    );
    settings.close.emit_clicked();
    app.open_project(&initial);
    app.ui.start.emit_clicked();
    wait_for(|| app.sessions.borrow().first().is_some_and(|s| !s.live.get()));
    assert_eq!(
        fs::read_to_string(initial.join("launched")).unwrap(),
        "test passed"
    );
    assert!(app.sessions.borrow()[0].recorder.is_none());
    app.close(5);
    app.ui.history.emit_clicked();
    assert!(app.ui.archive.is_child_visible());
    app.go_home();
    assert!(app.ui.landing.page.is_child_visible());
    assert!(!app.ui.project_crumb.is_visible());
}
