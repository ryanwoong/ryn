use crate::{
    icons::{self, Icon, icon},
    profile::Agent,
    view::{app_window, button, label, styled, tool},
};
use gtk::{
    Box, Button,
    Orientation::{Horizontal, Vertical},
    Window,
    glib::{self, clone},
    prelude::*,
};
use std::{cell::Cell, rc::Rc};

pub struct Panel {
    pub window: Window,
    pub body: Box,
    pub actions: Box,
}

impl Panel {
    pub fn new(parent: &Window, shape: Icon, title: &str, width: i32) -> Self {
        let window = styled(
            app_window(Window::new(gtk::WindowType::Toplevel)),
            "record-dialog",
        );
        window.set_title(title);
        window.set_transient_for(Some(parent));
        window.set_destroy_with_parent(true);
        window.set_modal(true);
        window.set_type_hint(gtk::gdk::WindowTypeHint::Dialog);
        window.set_skip_taskbar_hint(true);
        window.set_position(gtk::WindowPosition::CenterOnParent);
        window.set_default_size(width, -1);
        if let Some(a) = window.accessible() {
            a.set_role(gtk::atk::Role::Dialog);
            a.set_name(title);
        }
        let heading = styled(Box::new(Horizontal, 10), "workspace-header");
        heading.add(&icon(shape, 20));
        let caption = label(title, "workspace-title");
        caption.set_ellipsize(gtk::pango::EllipsizeMode::End);
        caption.set_max_width_chars(42);
        heading.pack_start(&caption, true, true, 0);
        let close = tool(Icon::Close, "Close");
        close.connect_clicked(clone!(@weak window=>move |_|window.close()));
        heading.add(&close);
        window.set_titlebar(Some(&heading));
        window.connect_delete_event(|w, _| (!w.is_deletable()).into());
        window.connect_key_press_event(|w, event| {
            if event.keyval() == gtk::gdk::keys::constants::Escape && w.is_deletable() {
                w.close();
                return glib::Propagation::Stop;
            }
            glib::Propagation::Proceed
        });
        let frame = Box::new(Vertical, 0);
        let body = Box::new(Vertical, 0);
        let actions = styled(Box::new(Horizontal, 8), "actions");
        frame.pack_start(&body, true, true, 0);
        frame.add(&actions);
        window.add(&frame);
        Self {
            window,
            body,
            actions,
        }
    }

    pub fn action(&self, style: &str, title: &str) -> Button {
        let b = button(style, &gtk::Label::new(Some(title)));
        self.actions.pack_end(&b, false, false, 0);
        b
    }

    pub fn dismiss(&self, title: &str) -> Button {
        let b = self.action("cancel", title);
        let window = &self.window;
        b.connect_clicked(clone!(@weak window=>move |_|window.close()));
        b
    }

    pub fn wait(&self, focus: &impl IsA<gtk::Widget>) {
        let main = glib::MainLoop::new(None, false);
        self.window
            .connect_destroy(clone!(@strong main=>move |_|main.quit()));
        self.window.set_focus(Some(focus));
        self.window.show_all();
        main.run();
    }

    fn prompt(&self, action: &str, cancel: &str, style: &str) -> bool {
        let accepted = Rc::new(Cell::new(false));
        let window = &self.window;
        self.action(style, action)
            .connect_clicked(clone!(@weak window,@strong accepted=>move |_|{
                accepted.set(true);
                window.close();
            }));
        self.wait(&self.dismiss(cancel));
        accepted.get()
    }

    fn message(&self, text: &str) {
        let message = label(&text.replace('\0', "�"), "dialog-message");
        message.set_selectable(true);
        message.set_can_focus(false);
        message.set_line_wrap(true);
        message.set_line_wrap_mode(gtk::pango::WrapMode::WordChar);
        message.set_max_width_chars(52);
        let scroll = gtk::ScrolledWindow::new(gtk::Adjustment::NONE, gtk::Adjustment::NONE);
        scroll.set_policy(gtk::PolicyType::Never, gtk::PolicyType::Automatic);
        scroll.set_propagate_natural_height(true);
        scroll.set_min_content_height(94);
        scroll.set_max_content_height(280);
        scroll.add(&message);
        self.body.pack_start(&scroll, true, true, 0);
    }

    fn details(&self, subtitle: &str, text: &str) {
        let content = styled(Box::new(Vertical, 12), "workspace-form");
        let heading = label(&subtitle.replace('\0', "�"), "muted");
        heading.set_line_wrap(true);
        heading.set_line_wrap_mode(gtk::pango::WrapMode::WordChar);
        heading.set_max_width_chars(68);
        heading.set_selectable(true);
        heading.set_can_focus(false);
        content.add(&heading);
        let view = gtk::TextView::new();
        view.set_editable(false);
        view.set_cursor_visible(false);
        view.set_wrap_mode(gtk::WrapMode::WordChar);
        view.set_left_margin(12);
        view.set_right_margin(12);
        view.set_top_margin(12);
        view.set_bottom_margin(12);
        view.buffer().unwrap().set_text(&text.replace('\0', "�"));
        let scroll = styled(
            gtk::ScrolledWindow::new(gtk::Adjustment::NONE, gtk::Adjustment::NONE),
            "editor-frame",
        );
        scroll.set_min_content_height(250);
        scroll.add(&view);
        content.pack_start(&scroll, true, true, 0);
        self.body.pack_start(&content, true, true, 0);
    }
}

pub fn confirm(parent: &Window, message: &str, action: &str) -> bool {
    let panel = Panel::new(parent, Icon::Alert, action, 450);
    panel.message(message);
    panel.prompt(action, "Cancel", "destructive")
}

pub fn add_project(parent: &Window, path: &std::path::Path) -> bool {
    let panel = Panel::new(parent, Icon::Folder, "Add project", 450);
    panel.message(&format!("Add {} to your projects?", path.display()));
    panel.prompt("Add project", "Cancel", "start")
}

pub fn error(parent: &Window, message: &str) {
    let panel = Panel::new(parent, Icon::Alert, "Something went wrong", 460);
    panel.message(message);
    panel.wait(&panel.dismiss("Close"));
}

pub fn approval(parent: &Window, source: &str, message: &str) -> bool {
    let panel = Panel::new(parent, Icon::Agents, "Review agent request", 620);
    panel.details(source, message);
    panel.prompt("Allow once", "Deny", "start")
}

pub fn inspect(parent: &Window, title: &str, source: &str, body: &str) {
    let panel = Panel::new(parent, Icon::Shell, title, 620);
    panel.details(source, body);
    panel.wait(&panel.dismiss("Close"));
}

pub struct Choices {
    pub popup: gtk::Popover,
    pub items: Box,
}
impl Choices {
    pub fn new(anchor: &Button) -> Self {
        let popup = styled(gtk::Popover::new(Some(anchor)), "ryn-choices");
        popup.set_position(gtk::PositionType::Bottom);
        // GTK still dispatches pointer events during the closing animation.
        popup.connect_hide(|popup| {
            glib::idle_add_local_once(
                clone!(@weak popup => move || popup.set_relative_to(gtk::Widget::NONE)),
            );
        });
        let items = Box::new(Vertical, 3);
        let scroll = gtk::ScrolledWindow::new(gtk::Adjustment::NONE, gtk::Adjustment::NONE);
        scroll.set_policy(gtk::PolicyType::Never, gtk::PolicyType::Automatic);
        scroll.set_propagate_natural_height(true);
        scroll.set_max_content_height(320);
        scroll.add(&items);
        popup.add(&scroll);
        Self { popup, items }
    }
    pub fn add(&self, shape: Icon, text: &str) -> Button {
        self.option(icon(shape, 16), text, false)
    }
    pub fn add_profile(&self, agent: &Agent, selected: bool) -> Button {
        self.option(icons::agent(agent.kind, 16), &agent.name, selected)
    }
    pub fn option(&self, glyph: gtk::DrawingArea, text: &str, selected: bool) -> Button {
        let line = Box::new(Horizontal, 10);
        line.add(&glyph);
        let caption = label(text, "nav-label");
        caption.set_max_width_chars(46);
        caption.set_ellipsize(gtk::pango::EllipsizeMode::End);
        line.pack_start(&caption, true, true, 0);
        if selected {
            line.add(&label("✓", "nav-label"));
        }
        let option = button("popup-option", &line);
        if selected && let Some(accessible) = option.accessible() {
            accessible.set_name(&format!("{text}, selected"));
        }
        option.set_tooltip_text(Some(text));
        let popup = &self.popup;
        option.connect_clicked(clone!(@weak popup=>move |_|popup.popdown()));
        self.items.add(&option);
        option
    }
    pub fn open(&self) {
        self.popup.show_all();
        self.popup.popup();
    }
}
