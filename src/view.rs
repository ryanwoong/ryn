use crate::{
    icons::{Icon::*, *},
    landing::Landing,
    modal::dialog_layer,
    profile::Profile,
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

/// Describes a widget for screen readers. Ryn shows no hover tooltips, so
/// details that used to pop up stay available to assistive technology.
pub trait Describe {
    fn describe(&self, text: Option<&str>);
    #[cfg(test)]
    fn description(&self) -> Option<String>;
}
impl<T: IsA<gtk::Widget>> Describe for T {
    fn describe(&self, text: Option<&str>) {
        if let Some(accessible) = self.accessible() {
            accessible.set_description(text.unwrap_or_default());
        }
    }
    #[cfg(test)]
    fn description(&self) -> Option<String> {
        let text = self.accessible()?.description()?.to_string();
        (!text.is_empty()).then_some(text)
    }
}

/// Names an icon-only control for screen readers and describes it.
pub fn name(widget: &impl IsA<gtk::Widget>, text: &str) {
    if let Some(accessible) = widget.accessible() {
        accessible.set_name(text);
    }
}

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
    name(&button, hint);
    button
}

pub fn sidebar_row(class: &str, primary: &Button, secondary: &[&Button]) -> Box {
    let row = styled(Box::new(Horizontal, 0), class);
    row.pack_start(primary, true, true, 0);
    for button in secondary {
        row.add(*button);
    }
    for action in std::iter::once(primary).chain(secondary.iter().copied()) {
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
    kind: Profile,
    title: &str,
    status: &impl IsA<gtk::Widget>,
) -> (Box, Button, Label) {
    let content = Box::new(Horizontal, 7);
    content.add(&agent(kind, 15));
    let name = clipped("", "session-name");
    content.pack_start(&name, true, true, 0);
    content.add(status);
    let open = button("open", &content);
    name.connect_label_notify(glib::clone!(@weak open => move |name| {
        let title = name.text();
        if let Some(accessible) = open.accessible() {
            accessible.set_name(&title);
        }
        open.describe(Some(&format!("{title}\nRight-click for session options")));
    }));
    name.set_text(title);
    let row = sidebar_row("session", &open, &[]);
    (row, open, name)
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
    /// The sidebar's own column inside its frame, which also holds the resize handle.
    #[cfg_attr(not(test), allow(dead_code))]
    pub side: Box,
    side_frame: Box,
    brand_box: Box,
    /// Drag to widen or narrow the sidebar; double-click for its narrowest width.
    pub sidebar_handle: gtk::EventBox,
    pub toggle: Button,
    pub folder_name: Label,
    pub page_title: Label,
    pub shell: Button,
    pub project_crumb: Box,
    /// The project's name in the breadcrumb, which opens its menu.
    pub project_open: Button,
    pub landing: Landing,
    pub archive_button: Button,
    pub orchestrator: Button,
    pub main_setup: Box,
    pub setup_profile: Button,
    pub archive: Box,
    pub pages: gtk::Stack,
    pub settings: Settings,
    pub preferences: Button,
}

/// The sidebar's narrowest width, which its contents and the brand also need.
pub const SIDEBAR_MIN: i32 = 217;
/// Room the page keeps beside a widened sidebar.
const PAGE_MIN: i32 = 560;

impl View {
    /// The widest the sidebar can be in the window's current size.
    pub fn sidebar_max(&self) -> i32 {
        (self.window.allocated_width() - PAGE_MIN).max(SIDEBAR_MIN)
    }

    pub fn sidebar_width(&self) -> i32 {
        self.side_frame.allocated_width().max(SIDEBAR_MIN)
    }

    /// Widens the sidebar and the brand above it to `width`, within limits.
    pub fn set_sidebar_width(&self, width: i32) -> i32 {
        let max = if self.window.is_realized() {
            self.sidebar_max()
        } else {
            i32::MAX
        };
        let width = width.min(max).max(SIDEBAR_MIN);
        // Each change lays the whole window out again, so skip repeats.
        if self.side_frame.size_request().0 != width {
            self.side_frame.set_size_request(width, -1);
            self.brand_box.set_size_request(width, -1);
        }
        width
    }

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
        name(&self.theme_switch, hint);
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
        let brand_box = brand.clone();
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
        let page_title = label("Home", "crumb-title");
        page_title.set_ellipsize(gtk::pango::EllipsizeMode::End);
        page_title.set_max_width_chars(32);
        let project_crumb = Box::new(Horizontal, 2);
        let project_name = Box::new(Horizontal, 8);
        project_name.add(&icon(Folder, 16));
        project_name.add(&folder_name);
        let project_open = button("crumb-link", &project_name);
        project_open.set_focus_on_click(false);
        project_open.set_valign(gtk::Align::Center);
        project_crumb.add(&project_open);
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
        let orchestrator = nav(Mark, "Orchestrator", "");
        sidebar.add(&orchestrator);
        let scroll = gtk::ScrolledWindow::new(gtk::Adjustment::NONE, gtk::Adjustment::NONE);
        scroll.set_policy(gtk::PolicyType::Never, gtk::PolicyType::Automatic);
        scroll.add(&landing.sidebar);
        sidebar.pack_start(&scroll, true, true, 0);
        sidebar.add(&shell);
        let archive_button = nav(Archive, "Archive", "Ctrl ⇧ Y");
        sidebar.add(&archive_button);
        let preferences = nav(Icon::Settings, "Settings", "Ctrl ,");
        sidebar.add(&preferences);
        let side = sidebar.clone();
        let side_frame = styled(Box::new(Horizontal, 0), "sidebar-frame");
        side_frame.pack_start(&sidebar, true, true, 0);
        let sidebar_handle = styled(gtk::EventBox::new(), "sidebar-handle");
        sidebar_handle.set_size_request(5, -1);
        sidebar_handle.set_visible_window(false);
        name(&sidebar_handle, "Resize sidebar");
        side_frame.add(&sidebar_handle);
        let sidebar = transitions::slide(&side_frame);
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
            side,
            side_frame,
            brand_box,
            sidebar_handle,
            toggle,
            folder_name,
            page_title,
            shell,
            landing,
            archive_button,
            orchestrator,
            main_setup,
            setup_profile,
            archive,
            project_crumb,
            project_open,
            pages,
            preferences,
            settings,
        }
    }
}
