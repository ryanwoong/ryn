//! A field for picking a branch: a button showing the branch, which opens a
//! list just under it with a search box, local branches and then remote ones.
//! The list opens inside the dialog rather than in a popover: GTK doesn't
//! draw these dialogs while a popover is attached inside them.
use crate::{
    icons::{Icon, icon},
    view::{button, label, styled},
};
use gtk::{
    Box, Button,
    Orientation::{Horizontal, Vertical},
    glib::{self, Propagation, clone},
    prelude::*,
};
use std::{cell::RefCell, rc::Rc};

/// How tall the list grows before it scrolls.
const LIST_HEIGHT: i32 = 220;

pub struct BranchPicker {
    /// The field and its list, to put in a form.
    pub widget: Box,
    /// The field, which opens and closes the list.
    #[cfg_attr(not(test), allow(dead_code))]
    pub button: Button,
    #[cfg_attr(not(test), allow(dead_code))]
    pub list: gtk::Revealer,
    value: Rc<RefCell<String>>,
}

struct Row {
    name: String,
    option: Button,
    check: gtk::Label,
}

fn section(list: &Box, title: &str) -> gtk::Label {
    let heading = label(title, "picker-heading");
    heading.set_xalign(0.);
    list.add(&heading);
    heading
}

/// Closes the list and puts the focus back on the field.
fn close(list: &gtk::Revealer) {
    list.set_reveal_child(false);
    if let Some(field) = list
        .parent()
        .and_then(|p| p.downcast::<Box>().ok())
        .and_then(|p| p.children().into_iter().next())
    {
        field.style_context().remove_class("open");
        field.grab_focus();
    }
}

impl BranchPicker {
    /// A picker of `pinned` (the usual choice, listed first), then `local`
    /// and `remote` branches, showing `selected`.
    pub fn new(pinned: &str, local: &[String], remote: &[String], selected: &str) -> Self {
        let value = Rc::new(RefCell::new(selected.to_owned()));
        let content = Box::new(Horizontal, 8);
        content.add(&icon(Icon::Branch, 14));
        // modal.rs reads this label's text to tell whether the form changed.
        let caption = label(selected, "picker-value");
        caption.set_xalign(0.);
        caption.set_ellipsize(gtk::pango::EllipsizeMode::End);
        content.pack_start(&caption, true, true, 0);
        content.add(&icon(Icon::Chevron, 13));
        let field = styled(button("branch-picker", &content), "agent-entry");

        let widget = Box::new(Vertical, 6);
        widget.add(&field);
        let popup = gtk::Revealer::new();
        popup.set_transition_type(gtk::RevealerTransitionType::SlideDown);
        widget.add(&popup);
        let body = styled(Box::new(Vertical, 6), "picker-list");
        let search = styled(gtk::SearchEntry::new(), "agent-entry");
        search.set_placeholder_text(Some("Find a branch"));
        body.add(&search);
        let list = Box::new(Vertical, 1);
        let scroll = gtk::ScrolledWindow::new(gtk::Adjustment::NONE, gtk::Adjustment::NONE);
        scroll.set_policy(gtk::PolicyType::Never, gtk::PolicyType::Automatic);
        scroll.set_propagate_natural_height(true);
        scroll.set_max_content_height(LIST_HEIGHT);
        scroll.add(&list);
        body.add(&scroll);
        let none = label("No branches match.", "repo-meta");
        none.set_margin(10);
        none.set_no_show_all(true);
        body.add(&none);
        popup.add(&body);

        let mut groups: Vec<(Option<gtk::Label>, Vec<Row>)> = Vec::new();
        let mut add = |heading: Option<&str>, names: Vec<&String>| {
            if names.is_empty() {
                return;
            }
            let title = heading.map(|t| section(&list, t));
            let rows = names
                .into_iter()
                .map(|name| {
                    let line = Box::new(Horizontal, 8);
                    let text = label(name, "nav-label");
                    text.set_xalign(0.);
                    text.set_ellipsize(gtk::pango::EllipsizeMode::Middle);
                    line.pack_start(&text, true, true, 0);
                    let check = label("✓", "nav-label");
                    check.set_no_show_all(true);
                    check.set_visible(name == selected);
                    line.add(&check);
                    let option = button("popup-option", &line);
                    option.style_context().add_class("picker-option");
                    list.add(&option);
                    Row {
                        name: name.clone(),
                        option,
                        check,
                    }
                })
                .collect();
            groups.push((title, rows));
        };
        let pinned_name = pinned.to_owned();
        add(
            None,
            [&pinned_name]
                .into_iter()
                .filter(|n| !n.is_empty())
                .collect(),
        );
        add(
            Some("Branches"),
            local.iter().filter(|b| *b != pinned).collect(),
        );
        add(
            Some("On the remote"),
            remote.iter().filter(|b| *b != pinned).collect(),
        );
        // The button keeps the rows; the rows' own handlers only point at them.
        let groups = Rc::new(groups);
        let weak = Rc::downgrade(&groups);

        for (_, rows) in groups.iter() {
            for row in rows {
                let name = row.name.clone();
                row.option.connect_clicked(
                    clone!(@weak popup, @weak caption, @strong value, @strong weak => move |_| {
                        caption.set_text(&name);
                        *value.borrow_mut() = name.clone();
                        let Some(groups) = weak.upgrade() else { return };
                        for (_, rows) in groups.iter() {
                            for row in rows {
                                row.check.set_visible(row.name == name);
                            }
                        }
                        close(&popup);
                    }),
                );
            }
        }
        search.connect_search_changed(clone!(@weak none, @strong weak => move |search| {
            let Some(groups) = weak.upgrade() else { return };
            let query = search.text().to_lowercase();
            let mut any = false;
            for (heading, rows) in groups.iter() {
                let mut shown = false;
                for row in rows {
                    let fits = row.name.to_lowercase().contains(&query);
                    row.option.set_visible(fits);
                    shown |= fits;
                }
                if let Some(heading) = heading {
                    heading.set_visible(shown);
                }
                any |= shown;
            }
            none.set_visible(!any);
        }));
        // Enter picks the first branch that matches.
        search.connect_activate(clone!(@strong weak => move |_| {
            let Some(groups) = weak.upgrade() else { return };
            let first = groups
                .iter()
                .flat_map(|(_, rows)| rows.iter())
                .find(|row| row.option.get_visible());
            if let Some(row) = first {
                row.option.emit_clicked();
            }
        }));
        // Escape closes the list rather than the dialog.
        search.connect_key_press_event(
            clone!(@weak popup => @default-return Propagation::Proceed, move |_, event| {
                if event.keyval() == gtk::gdk::keys::constants::Escape {
                    close(&popup);
                    return Propagation::Stop;
                }
                Propagation::Proceed
            }),
        );
        popup.connect_child_revealed_notify(clone!(@weak search, @weak field => move |popup| {
            if !popup.is_child_revealed() {
                search.set_text("");
            }
            let open = popup.reveals_child();
            let style = field.style_context();
            if open {
                style.add_class("open");
            } else {
                style.remove_class("open");
            }
        }));
        field.connect_clicked(clone!(@weak popup, @weak search => move |field| {
            if popup.reveals_child() {
                close(&popup);
            } else {
                popup.set_reveal_child(true);
                field.style_context().add_class("open");
                search.grab_focus();
            }
        }));
        field.connect_destroy(move |_| {
            let _ = &groups;
        });
        Self {
            widget,
            button: field,
            list: popup,
            value,
        }
    }

    /// The branch picked.
    pub fn value(&self) -> String {
        self.value.borrow().clone()
    }
}
