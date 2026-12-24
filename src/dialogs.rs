use crate::view::Describe;
use crate::{
    icons::{self, Icon, icon},
    modal::attach_dialog,
    profile::Agent,
    view::{button, label, styled, tool},
};
use gtk::{
    Box, Button,
    Orientation::{Horizontal, Vertical},
    Widget,
    glib::{self, clone},
    prelude::*,
};
use std::{cell::Cell, rc::Rc};

pub struct Panel {
    pub dialog: Box,
    pub body: Box,
    pub actions: Box,
    pub draft: Rc<crate::modal::Draft>,
}

impl Panel {
    pub fn new(parent: &impl IsA<Widget>, shape: Icon, title: &str, width: i32) -> Self {
        let dialog = styled(Box::new(Vertical, 0), "record-dialog");
        dialog.set_size_request(width, -1);
        dialog.set_margin(20);
        let draft = attach_dialog(parent, &dialog);
        if let Some(a) = dialog.accessible() {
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
        close.connect_clicked(clone!(@weak dialog=>move |_|crate::modal::dismiss_dialog(&dialog)));
        heading.add(&close);
        let body = Box::new(Vertical, 0);
        let actions = styled(Box::new(Horizontal, 8), "actions");
        dialog.add(&heading);
        dialog.pack_start(&body, true, true, 0);
        dialog.add(&actions);
        Self {
            dialog,
            body,
            actions,
            draft,
        }
    }

    pub fn action(&self, style: &str, title: &str) -> Button {
        let b = button(style, &gtk::Label::new(Some(title)));
        self.actions.pack_end(&b, false, false, 0);
        b
    }

    pub fn dismiss(&self, title: &str) -> Button {
        let b = self.action("cancel", title);
        let dialog = &self.dialog;
        b.connect_clicked(clone!(@weak dialog=>move |_|crate::modal::dismiss_dialog(&dialog)));
        b
    }

    pub fn wait(&self, focus: &impl IsA<gtk::Widget>) {
        let main = glib::MainLoop::new(None, false);
        self.dialog
            .connect_destroy(clone!(@strong main=>move |_|main.quit()));
        self.dialog
            .connect_hide(clone!(@strong main=>move |_|main.quit()));
        self.dialog.show_all();
        focus.grab_focus();
        main.run();
    }

    fn prompt(&self, action: &str, cancel: &str, style: &str) -> bool {
        let accepted = Rc::new(Cell::new(false));
        let dialog = &self.dialog;
        self.action(style, action)
            .connect_clicked(clone!(@weak dialog,@strong accepted=>move |_|{
                accepted.set(true);
                dialog.hide();
            }));
        self.wait(&self.dismiss(cancel));
        accepted.get()
    }

    fn message(&self, text: &str, min_height: i32) {
        let message = label(&text.replace('\0', "�"), "dialog-message");
        message.set_selectable(true);
        message.set_can_focus(false);
        message.set_line_wrap(true);
        message.set_line_wrap_mode(gtk::pango::WrapMode::WordChar);
        if min_height == 0 && text.chars().count() <= 300 && text.lines().count() <= 4 {
            message.set_max_width_chars(30);
            self.body.add(&message);
            return;
        }
        message.set_max_width_chars(52);
        let scroll = gtk::ScrolledWindow::new(gtk::Adjustment::NONE, gtk::Adjustment::NONE);
        scroll.set_policy(gtk::PolicyType::Never, gtk::PolicyType::Automatic);
        scroll.set_propagate_natural_height(true);
        scroll.set_min_content_height(min_height);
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

pub fn confirm(parent: &impl IsA<Widget>, message: &str, action: &str) -> bool {
    let panel = Panel::new(parent, Icon::Alert, action, 352);
    panel.dialog.style_context().add_class("confirmation");
    panel.message(message, 0);
    panel.prompt(action, "Cancel", "destructive")
}

pub fn discard_changes(parent: &impl IsA<Widget>) -> bool {
    let panel = Panel::new(parent, Icon::Alert, "Are you sure?", 352);
    panel.dialog.style_context().add_class("confirmation");
    panel.message("Closing will discard your unsaved changes.", 0);
    panel.prompt("Discard changes", "Keep editing", "destructive")
}

pub fn restore_error(parent: &impl IsA<Widget>, message: &str) {
    let panel = Panel::new(parent, Icon::Alert, "Couldn’t restore chat", 380);
    panel.dialog.style_context().add_class("confirmation");
    panel.message(message, 0);
    panel.wait(&panel.dismiss("Close"));
}

fn rename_session(
    parent: &impl IsA<Widget>,
    title: &str,
    save: impl Fn(&str) -> Result<(), String> + 'static,
) {
    let panel = Panel::new(parent, Icon::Edit, "Rename session", 420);
    let form = styled(Box::new(Vertical, 8), "workspace-form");
    let heading = label("Session name", "section");
    let input = styled(gtk::Entry::new(), "agent-entry");
    input.set_text(title);
    heading.set_mnemonic_widget(Some(&input));
    form.add(&heading);
    form.add(&input);
    let error = label("", "error");
    error.set_no_show_all(true);
    error.set_line_wrap(true);
    error.set_max_width_chars(43);
    form.add(&error);
    panel.body.add(&form);
    let apply = panel.action("start", "Save");
    panel.dismiss("Cancel");
    let dialog = &panel.dialog;
    panel.draft.track(&input);
    crate::modal::guard_dismissal(dialog, &panel.draft);
    let original = title.to_owned();
    let session_name = |input: &gtk::Entry| {
        input
            .text()
            .split_whitespace()
            .collect::<Vec<_>>()
            .join(" ")
    };
    apply.set_sensitive(false);
    input.connect_changed(clone!(@weak apply, @weak error => move |input| {
        let name = session_name(input);
        apply.set_sensitive(!name.is_empty() && name != original);
        error.hide();
    }));
    apply.connect_clicked(clone!(@weak dialog, @weak input, @weak error => move |_| {
        let name = session_name(&input);
        if name.is_empty() {
            return;
        }
        match save(&name) {
            Ok(()) => dialog.hide(),
            Err(message) => {
                error.set_text(&message);
                error.show();
            }
        }
    }));
    dialog.show_all();
    input.grab_focus();
    input.select_region(0, -1);
}

pub fn session_menu(
    button: &Button,
    caption: &gtk::Label,
    can_archive: bool,
    rename: impl Fn(&str) -> Result<(), String> + 'static,
    finish: impl Fn() + 'static,
    reorder: crate::landing::Reorder,
) {
    let rename = Rc::new(rename);
    let finish = Rc::new(finish);
    button.connect_popup_menu(clone!(@weak caption => @default-return false, move |button| {
        let menu = Choices::new(button);
        menu.popup.set_position(gtk::PositionType::Right);
        menu.add(Icon::Edit, "Rename")
            .connect_clicked(clone!(@strong rename, @weak caption => move |_| {
                rename_session(&caption, &caption.text(), clone!(@strong rename, @weak caption => @default-return Err("Session closed.".into()), move |name| {
                    rename(name)?;
                    caption.set_text(name);
                    Ok(())
                }));
            }));
        for (shape, text, delta) in [(Icon::Up, "Move up", -1), (Icon::Down, "Move down", 1)] {
            let item = menu.add(shape, text);
            item.describe(Some(&format!("{text} · Alt + {}", if delta < 0 { "↑" } else { "↓" })));
            item.set_sensitive(reorder(delta, false));
            item.connect_clicked(clone!(@strong reorder, @weak button => move |_| {
                reorder(delta, true);
                button.grab_focus();
            }));
        }
        let (icon, action) = if can_archive { (Icon::Archive, "Archive") } else { (Icon::Close, "End session") };
        menu.add(icon, action)
            .connect_clicked(clone!(@strong finish => move |_| finish()));
        menu.open();
        true
    }));
    button.connect_button_press_event(|button, event| {
        if event.button() == 3 {
            button.emit_by_name::<bool>("popup-menu", &[]);
            glib::Propagation::Stop
        } else {
            glib::Propagation::Proceed
        }
    });
}

pub fn archive_chat(parent: &impl IsA<Widget>, message: &str) -> bool {
    let panel = Panel::new(parent, Icon::Archive, "Archive chat", 380);
    panel.dialog.style_context().add_class("confirmation");
    panel.dialog.style_context().add_class("archive-session");
    panel.message(message, 0);
    panel.prompt("Archive chat", "Cancel", "start")
}

pub fn add_project(parent: &impl IsA<Widget>, path: &std::path::Path) -> bool {
    let panel = Panel::new(parent, Icon::Folder, "Add project", 450);
    panel.message(&format!("Add {} to your projects?", path.display()), 94);
    panel.prompt("Add project", "Cancel", "start")
}

pub fn error(parent: &impl IsA<Widget>, message: &str) {
    let panel = Panel::new(parent, Icon::Alert, "Something went wrong", 460);
    panel.message(message, 94);
    panel.wait(&panel.dismiss("Close"));
}

pub fn approval(parent: &impl IsA<Widget>, source: &str, message: &str) -> bool {
    let panel = Panel::new(parent, Icon::Agents, "Review agent request", 620);
    panel.details(source, message);
    panel.prompt("Allow once", "Deny", "start")
}

pub fn inspect(parent: &impl IsA<Widget>, title: &str, source: &str, body: &str) {
    let panel = Panel::new(parent, Icon::Shell, title, 620);
    panel.details(source, body);
    panel.wait(&panel.dismiss("Close"));
}

pub struct Choices {
    pub popup: gtk::Popover,
    pub items: Box,
}
impl Choices {
    pub fn new(anchor: &impl IsA<Widget>) -> Self {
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
        scroll.set_propagate_natural_width(true);
        scroll.set_max_content_width(480);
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
        self.detailed_option(glyph, text, "", selected)
    }
    pub fn detailed_option(
        &self,
        glyph: gtk::DrawingArea,
        text: &str,
        detail: &str,
        selected: bool,
    ) -> Button {
        let option = choice_button(glyph, text, detail, selected);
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

fn choice_button(glyph: gtk::DrawingArea, text: &str, detail: &str, selected: bool) -> Button {
    let line = Box::new(Horizontal, 10);
    line.add(&glyph);
    let caption = label(text, "nav-label");
    caption.set_max_width_chars(46);
    caption.set_ellipsize(gtk::pango::EllipsizeMode::End);
    let mut tooltip = text.to_owned();
    if detail.is_empty() {
        line.pack_start(&caption, true, true, 0);
    } else {
        let captions = Box::new(Vertical, 2);
        captions.add(&caption);
        let note = label(detail, "muted");
        note.set_line_wrap(true);
        note.set_max_width_chars(52);
        captions.add(&note);
        line.pack_start(&captions, true, true, 0);
        tooltip.push('\n');
        tooltip.push_str(detail);
    }
    if selected {
        line.add(&label("✓", "nav-label"));
    }
    let option = button("popup-option", &line);
    if let Some(accessible) = option.accessible() {
        if selected {
            accessible.set_name(&format!("{text}, selected"));
        } else if !detail.is_empty() {
            accessible.set_name(text);
        }
        if !detail.is_empty() {
            accessible.set_description(detail);
        }
    }
    option.describe(Some(&tooltip));
    option
}
