use crate::{
    icons::{Icon::*, *},
    landing::Landing,
    modal::dialog_layer,
    profile::Agent,
    settings::Settings,
    theme::Theme,
    transitions,
};
use gtk::glib;
use gtk::{
    Align, Box, Button, Label,
    Orientation::{Horizontal, Vertical},
    prelude::*,
};

pub fn styled<T: IsA<gtk::Widget>>(widget: T, class: &str) -> T {
    widget.style_context().add_class(class);
    widget
}

pub fn app_window<T: IsA<gtk::Widget>>(window: T) -> T {
    let window = styled(window, "ryn");
    let press = gtk::GestureMultiPress::new(&window);
    press.set_propagation_phase(gtk::PropagationPhase::Capture);
    press.set_button(0);
    press.connect_pressed(|gesture, _, _, _| {
        if let Some(widget) = gesture.widget() {
            widget.style_context().remove_class("keyboard-navigation");
        }
    });
    window.connect_key_press_event(move |window, event| {
        use gtk::gdk::keys::constants as key;
        if !press.is_active()
            && matches!(
                event.keyval(),
                key::Tab | key::ISO_Left_Tab | key::Up | key::Down | key::Left | key::Right
            )
        {
            window.style_context().add_class("keyboard-navigation");
        }
        glib::Propagation::Proceed
    });
    window
}

pub fn label(text: &str, class: &str) -> Label {
    let label = styled(Label::new(Some(text)), class);
    label.set_xalign(0.);
    label
}

pub fn clipped(text: &str, class: &str) -> Label {
    let label = label(text, class);
    label.set_ellipsize(gtk::pango::EllipsizeMode::Middle);
    label.set_width_chars(1);
    label.set_max_width_chars(1);
    label.set_hexpand(true);
    label
}

pub fn button(class: &str, child: &impl IsA<gtk::Widget>) -> Button {
    let button = styled(Button::new(), class);
    button.add(child);
    button
}

pub fn tool(shape: Icon, hint: &str) -> Button {
    let button = button("tool", &icon(shape, 16));
    button.set_tooltip_text(Some(hint));
    button
}

pub fn sidebar_row(class: &str, primary: &Button, secondary: &Button) -> Box {
    let row = styled(Box::new(Horizontal, 0), class);
    row.pack_start(primary, true, true, 0);
    row.add(secondary);
    for action in [primary, secondary] {
        action.connect_state_flags_changed(glib::clone!(@weak row => move |_, _| {
            let hovered = row.children().iter().any(|child| {
                child.state_flags().contains(gtk::StateFlags::PRELIGHT)
            });
            if hovered {
                row.style_context().add_class("hovered");
            } else {
                row.style_context().remove_class("hovered");
            }
        }));
    }
    row
}

pub fn session_row(
    profile: &Agent,
    title: &str,
    status: &impl IsA<gtk::Widget>,
) -> (Box, Button, Button) {
    let content = Box::new(Horizontal, 7);
    content.add(&agent(profile.kind, 15));
    content.pack_start(&clipped(title, "session-name"), true, true, 0);
    content.add(status);
    let open = button("open", &content);
    let close = button("session-close", &icon(Close, 13));
    if let Some(accessible) = open.accessible() {
        accessible.set_name(title);
    }
    if let Some(accessible) = close.accessible() {
        accessible.set_name(&format!("Close {title}"));
    }
    let row = sidebar_row("session", &open, &close);
    (row, open, close)
}

pub fn nav(shape: Icon, text: &str, shortcut: &str) -> Button {
    let row = Box::new(Horizontal, 8);
    row.add(&icon(shape, 16));
    row.pack_start(&label(text, "nav-label"), true, true, 0);
    row.add(&label(shortcut, "shortcut"));
    button("nav", &row)
}

pub struct View {
    pub window: gtk::Window,
    css: gtk::CssProvider,
    pub theme_switch: Button,
    pub sidebar: gtk::Revealer,
    pub brand: gtk::Revealer,
    pub toggle: Button,
    pub folder_name: Label,
    pub page_title: Label,
    pub shell: Button,
    pub project_crumb: Box,
    pub landing: Landing,
    pub go_home: Button,
    pub archive_button: Button,
    pub orchestrator: Button,
    pub main_setup: Box,
    pub setup_profile: Button,
    pub archive: Box,
    pub pages: gtk::Stack,
    pub composer: Box,
    composer_hint: Label,
    pub choose: Button,
    pub path: Label,
    pub settings: Settings,
    pub preferences: Button,
    pub profile: Button,
    pub selector: std::rc::Rc<crate::chats::Selector>,
    pub start: Button,
    pub start_with: Button,
}

impl View {
    pub fn set_theme(&self, theme: Theme) {
        gtk::Settings::default()
            .unwrap()
            .set_gtk_application_prefer_dark_theme(theme == Theme::Dark);
        self.css
            .load_from_data(theme.stylesheet().as_bytes())
            .unwrap();
        let (shape, hint) = match theme {
            Theme::Light => (Moon, "Switch to dark mode"),
            Theme::Dark => (Sun, "Switch to light mode"),
        };
        if let Some(child) = self.theme_switch.child() {
            self.theme_switch.remove(&child);
        }
        let glyph = icon(shape, 19);
        self.theme_switch.add(&glyph);
        glyph.show();
        self.theme_switch.set_tooltip_text(Some(hint));
    }

    pub fn set_profile(&self, profile: Option<&Agent>) {
        self.selector.reset(profile);
        self.start_with.set_no_show_all(true);
        self.start_with.set_visible(profile.is_some());
        self.profile.set_no_show_all(true);
        self.profile.set_visible(profile.is_some());
        if let Some(child) = self.profile.child() {
            self.profile.remove(&child);
        }
        if let Some(child) = self.start.child() {
            self.start.remove(&child);
        }
        let action = Box::new(Horizontal, 8);
        action.set_halign(Align::Center);
        if let Some(profile) = profile {
            self.composer_hint
                .set_text("Start a session with your selected agent.");
            self.profile
                .set_tooltip_text(Some(&format!("Change default profile ({})", profile.name)));
            let row = Box::new(Horizontal, 9);
            row.add(&agent(profile.kind, 16));
            let name = label(&profile.name, "profile-name");
            name.set_max_width_chars(23);
            name.set_ellipsize(gtk::pango::EllipsizeMode::End);
            row.add(&name);
            row.add(&icon(Icon::Settings, 13));
            self.profile.add(&row);
            row.show_all();
            action.add(&label("Start chat", "start-label"));
            action.add(&icon(Arrow, 17));
        } else {
            self.composer_hint
                .set_text("Create an agent profile to start your first chat.");
            action.add(&icon(Plus, 17));
            action.add(&label("New profile", "start-label"));
        }
        self.start.add(&action);
        action.show_all();
    }

    pub fn new(data: &std::path::Path) -> Self {
        let settings = gtk::Settings::default().unwrap();
        settings.set_gtk_theme_name(Some("Adwaita"));
        let css = gtk::CssProvider::new();
        gtk::StyleContext::add_provider_for_screen(
            &gtk::gdk::Screen::default().unwrap(),
            &css,
            gtk::STYLE_PROVIDER_PRIORITY_APPLICATION,
        );

        let window = app_window(gtk::Window::new(gtk::WindowType::Toplevel));
        window.set_title("ryn");
        window
            .set_icon(gtk::gdk::pixbuf_get_from_surface(&surface(Mark, 64), 0, 0, 64, 64).as_ref());
        window.set_default_size(1140, 754);
        window.set_size_request(820, 600);
        let bar = styled(Box::new(Horizontal, 0), "bar");
        let brand = styled(Box::new(Horizontal, 8), "brand");
        brand.add(&icon(Mark, 22));
        brand.add(&label("ryn", "wordmark"));
        let brand = transitions::slide(&brand);
        bar.add(&brand);
        let toggle = tool(Panel, "Toggle sidebar");
        bar.add(&toggle);
        let crumb = styled(Box::new(Horizontal, 10), "crumb");
        let folder_name = label("", "muted");
        folder_name.set_ellipsize(gtk::pango::EllipsizeMode::End);
        folder_name.set_max_width_chars(24);
        let page_title = label("New chat", "crumb-title");
        page_title.set_ellipsize(gtk::pango::EllipsizeMode::End);
        page_title.set_max_width_chars(32);
        let project_crumb = Box::new(Horizontal, 10);
        project_crumb.add(&icon(Folder, 16));
        project_crumb.add(&folder_name);
        project_crumb.add(&label("/", "slash"));
        crumb.add(&project_crumb);
        crumb.add(&page_title);
        bar.pack_start(&crumb, true, true, 0);
        let theme_switch = styled(styled(Button::new(), "tool"), "theme-switch");
        theme_switch.set_focus_on_click(false);
        bar.add(&theme_switch);
        let minimize = tool(Minimize, "Minimize");
        let maximize = tool(Maximize, "Maximize or restore");
        let close = styled(tool(Close, "Close ryn"), "quit");
        minimize.connect_clicked(gtk::glib::clone!(@weak window => move |_| window.iconify()));
        maximize.connect_clicked(gtk::glib::clone!(@weak window => move |_| if window.is_maximized() { window.unmaximize() } else { window.maximize() }));
        close.connect_clicked(gtk::glib::clone!(@weak window => move |_| window.close()));
        bar.add(&minimize);
        bar.add(&maximize);
        bar.add(&close);
        let header = dialog_layer(&bar);
        window.set_titlebar(Some(&header));

        let body = Box::new(Horizontal, 0);
        let sidebar = styled(Box::new(Vertical, 0), "sidebar");
        sidebar.set_hexpand(false);
        let shell = nav(Shell, "Open terminal", "Ctrl ⇧ T");
        let landing = Landing::new();
        let go_home = nav(Home, "Home", "Ctrl ⇧ H");
        sidebar.add(&go_home);
        let orchestrator = nav(Mark, "Orchestrator", "");
        sidebar.add(&orchestrator);
        let archive_button = nav(Archive, "Archive", "Ctrl ⇧ Y");
        sidebar.add(&archive_button);
        let scroll = gtk::ScrolledWindow::new(gtk::Adjustment::NONE, gtk::Adjustment::NONE);
        scroll.set_policy(gtk::PolicyType::Never, gtk::PolicyType::Automatic);
        scroll.add(&landing.sidebar);
        sidebar.pack_start(&scroll, true, true, 0);
        sidebar.add(&shell);
        let preferences = nav(Icon::Settings, "Settings", "Ctrl ,");
        sidebar.add(&preferences);
        let sidebar = transitions::slide(&sidebar);
        sidebar.set_hexpand(false);
        body.add(&sidebar);

        let pages = transitions::stack();
        pages.set_homogeneous(false);
        pages.add(&landing.page);
        let main_setup = Box::new(Vertical, 0);
        main_setup.set_halign(Align::Center);
        main_setup.set_valign(Align::Center);
        main_setup.add(&icon(Mark, 64));
        let title = label("Your main chat", "heading");
        title.set_halign(Align::Center);
        main_setup.add(&title);
        let intro = label(
            "Use a Codex, Claude or Ryn Native profile to chat across projects.",
            "subtitle",
        );
        intro.set_line_wrap(true);
        intro.set_justify(gtk::Justification::Center);
        intro.set_max_width_chars(44);
        main_setup.add(&intro);
        let setup_profile = styled(styled(Button::new(), "start"), "add");
        setup_profile.set_halign(Align::Center);
        main_setup.add(&setup_profile);
        pages.add(&main_setup);
        let archive = styled(Box::new(Vertical, 16), "archive");
        pages.add(&archive);
        let composer = styled(Box::new(Vertical, 0), "composer");
        composer.set_halign(Align::Center);
        composer.set_valign(Align::Center);
        composer.add(&label("New chat", "heading"));
        let composer_hint = label("", "subtitle");
        composer.add(&composer_hint);
        composer.add(&label("Project folder", "field"));
        let directory = Box::new(Horizontal, 12);
        directory.add(&icon(Folder, 19));
        let path = clipped("", "path");
        directory.add(&path);
        directory.add(&label("Switch project", "change"));
        let choose = button("choose", &directory);
        composer.add(&choose);
        let launch = styled(Box::new(Horizontal, 12), "launch");
        let profile = styled(Button::new(), "current-profile");
        profile.set_tooltip_text(Some("Change default agent profile"));
        profile.set_valign(Align::Center);
        launch.add(&profile);
        let start_with = button("current-profile", &icon(Chevron, 16));
        start_with.show_all();
        start_with.set_tooltip_text(Some("Choose another profile or change project defaults"));
        start_with.set_valign(Align::Center);
        launch.add(&start_with);
        let start = styled(Button::new(), "start");
        launch.pack_end(&start, false, false, 0);
        composer.add(&launch);
        let selector = crate::chats::Selector::new();
        selector.row.set_margin_top(6);
        composer.add(&selector.row);
        pages.add(&composer);
        body.pack_start(&pages, true, true, 0);
        let workspace = dialog_layer(&body);
        window.add(&workspace);
        let settings = Settings::new(&header, &workspace, data);
        Self {
            window,
            css,
            theme_switch,
            sidebar,
            brand,
            toggle,
            folder_name,
            page_title,
            shell,
            landing,
            go_home,
            archive_button,
            orchestrator,
            main_setup,
            setup_profile,
            archive,
            project_crumb,
            pages,
            composer,
            composer_hint,
            choose,
            path,
            preferences,
            settings,
            profile,
            selector,
            start,
            start_with,
        }
    }
}
