//! One commit's page: who made it and when, its whole message, and each
//! changed file with its diff, coloured, opening on a click.
use super::{
    ago,
    avatars::{self, Person},
    background,
};
use crate::view::Describe;
use crate::{
    App,
    dialogs::Panel,
    git::{self, Detail, FileChange},
    icons::{Icon, icon},
    view::{button, clipped, label, styled},
};
use gtk::{
    Box,
    Orientation::{Horizontal, Vertical},
    glib::{self, clone},
    prelude::*,
};
use std::{collections::HashMap, path::Path, rc::Rc};

/// Diff lines shown open at first, across all files, before the rest start closed.
const OPEN_LINES: usize = 400;

fn short(id: &str) -> &str {
    &id[..id.len().min(7)]
}

/// A short id that copies the whole one.
fn id_chip(id: &str, hint: &str) -> gtk::Button {
    let content = Box::new(Horizontal, 5);
    content.add(&label(short(id), "commit-id"));
    content.add(&icon(Icon::Copy, 12));
    let chip = styled(button("commit-chip", &content), "flat");
    chip.describe(Some(hint));
    let id = id.to_owned();
    chip.connect_clicked(move |_| {
        gtk::Clipboard::get(&gtk::gdk::SELECTION_CLIPBOARD).set_text(&id);
    });
    chip
}

/// Green and red blocks for a file's added and removed lines, out of five.
fn bar(added: u32, removed: u32) -> Box {
    let blocks = styled(Box::new(Horizontal, 1), "diff-bar");
    let total = added + removed;
    let green = if total == 0 {
        0
    } else {
        ((added as f64 / total as f64) * 5.).round() as u32
    };
    for n in 0..5 {
        let tone = if total == 0 {
            "diff-none"
        } else if n < green {
            "diff-added"
        } else {
            "diff-removed"
        };
        blocks.add(&styled(label("", "diff-block"), tone));
    }
    blocks
}

/// A text view of a diff with its added, removed and hunk lines coloured.
fn diff_view(patch: &str) -> gtk::TextView {
    let view = styled(gtk::TextView::new(), "diff-view");
    view.set_editable(false);
    view.set_cursor_visible(false);
    view.set_monospace(true);
    view.set_wrap_mode(gtk::WrapMode::None);
    view.set_left_margin(10);
    view.set_right_margin(10);
    view.set_top_margin(6);
    view.set_bottom_margin(6);
    let buffer = view.buffer().unwrap();
    let table = buffer.tag_table().unwrap();
    let tag = |name: &str, color: &str, background: &str| {
        let tag = gtk::TextTag::new(Some(name));
        tag.set_foreground(Some(color));
        tag.set_paragraph_background(Some(background));
        table.add(&tag);
    };
    tag("add", "#3fb27f", "rgba(63,178,127,0.12)");
    tag("del", "#e5677d", "rgba(229,103,125,0.12)");
    tag("hunk", "#8f86c9", "rgba(143,134,201,0.10)");
    let mut end = buffer.end_iter();
    for (n, line) in patch.lines().enumerate() {
        let text = if n == 0 {
            line.to_owned()
        } else {
            format!("\n{line}")
        };
        let name = if line.starts_with("@@") {
            Some("hunk")
        } else if line.starts_with('+') {
            Some("add")
        } else if line.starts_with('-') {
            Some("del")
        } else {
            None
        };
        let offset = end.offset();
        buffer.insert(&mut end, &text);
        if let Some(tag) = name.and_then(|n| table.lookup(n)) {
            buffer.apply_tag(&tag, &buffer.iter_at_offset(offset), &end);
        }
    }
    view
}

/// A changed file: a row that opens its diff.
fn file_card(file: &FileChange, open: bool) -> Box {
    let card = styled(Box::new(Vertical, 0), "diff-file");
    let header = Box::new(Horizontal, 8);
    let arrow = gtk::Stack::new();
    arrow.add_named(&icon(Icon::ChevronRight, 13), "closed");
    arrow.add_named(&icon(Icon::Chevron, 13), "open");
    header.add(&arrow);
    let code = file.code();
    let (tone, word) = match code {
        'A' => ("change-added", "Added"),
        'D' => ("change-deleted", "Deleted"),
        'R' => ("change-moved", "Renamed"),
        _ => ("change-modified", "Changed"),
    };
    let mark = styled(label(&code.to_string(), "change-code"), tone);
    mark.describe(Some(word));
    header.add(&mark);
    let path = match &file.from {
        Some(from) => format!("{from} → {}", file.path),
        None => file.path.clone(),
    };
    let name = clipped(&path, "repo-path");
    name.set_ellipsize(gtk::pango::EllipsizeMode::Start);
    name.set_xalign(0.);
    header.pack_start(&name, true, true, 0);
    if file.binary {
        header.add(&label("Binary", "repo-meta"));
    } else {
        header.add(&styled(
            label(&format!("+{}", file.added), "diff-count"),
            "diff-plus",
        ));
        header.add(&styled(
            label(&format!("−{}", file.removed), "diff-count"),
            "diff-minus",
        ));
        header.add(&bar(file.added, file.removed));
    }
    let toggle = styled(button("diff-header", &header), "flat");
    card.add(&toggle);
    let body = gtk::Revealer::new();
    body.set_transition_type(gtk::RevealerTransitionType::SlideDown);
    card.add(&body);
    let patch = file.patch.clone();
    let binary = file.binary;
    let fill = move |body: &gtk::Revealer| {
        if body.child().is_some() {
            return;
        }
        let content: gtk::Widget = if patch.is_empty() {
            let text = if binary {
                "Binary file. Git shows no lines for it."
            } else {
                "No lines to show."
            };
            let note = label(text, "repo-meta");
            note.set_margin(12);
            note.set_xalign(0.);
            note.upcast()
        } else {
            let scroll = gtk::ScrolledWindow::new(gtk::Adjustment::NONE, gtk::Adjustment::NONE);
            scroll.set_policy(gtk::PolicyType::Automatic, gtk::PolicyType::Never);
            scroll.add(&diff_view(&patch));
            scroll.upcast()
        };
        body.add(&content);
        content.show_all();
    };
    let opened = move |open: bool, body: &gtk::Revealer, arrow: &gtk::Stack| {
        if open {
            fill(body);
        }
        body.set_reveal_child(open);
        arrow.set_visible_child_name(if open { "open" } else { "closed" });
    };
    // Show the arrow's state once the stack has its children shown.
    arrow.show_all();
    opened(open, &body, &arrow);
    toggle.connect_clicked(clone!(@weak body, @weak arrow => move |_| {
        opened(!body.reveals_child(), &body, &arrow);
    }));
    card
}

fn render(
    panel: &Panel,
    detail: &Detail,
    authors: &HashMap<String, String>,
    url: Option<&str>,
    window: i32,
) {
    let content = styled(Box::new(Vertical, 14), "commit-page");
    let top = Box::new(Horizontal, 12);
    let person = Person::author(&detail.author, &detail.email, authors);
    let picture = avatars::avatar(person, 40);
    picture.set_valign(gtk::Align::Start);
    top.add(&picture);
    let words = Box::new(Vertical, 4);
    let subject = label(&detail.subject, "commit-title");
    subject.set_line_wrap(true);
    subject.set_xalign(0.);
    subject.set_selectable(true);
    subject.set_can_focus(false);
    words.add(&subject);
    let mut by = format!("{} committed {}", detail.author, ago(detail.time));
    if detail.parents.len() > 1 {
        by.push_str(&format!(" · merges {} parents", detail.parents.len()));
    }
    let byline = label(&by, "repo-meta");
    byline.set_xalign(0.);
    byline.describe(Some(&detail.email));
    words.add(&byline);
    top.pack_start(&words, true, true, 0);
    content.add(&top);

    let ids = Box::new(Horizontal, 6);
    ids.add(&label("Commit", "repo-meta"));
    ids.add(&id_chip(&detail.id, "Copy the commit id"));
    for (n, parent) in detail.parents.iter().enumerate() {
        ids.add(&label(if n == 0 { "Parent" } else { "and" }, "repo-meta"));
        ids.add(&id_chip(parent, "Copy the parent’s id"));
    }
    if let Some(url) = url {
        let link = styled(
            button("commit-chip", &label("Open on GitHub", "repo-meta")),
            "flat",
        );
        let address = format!("{url}/commit/{}", detail.id);
        link.connect_clicked(move |b| {
            if let Some(window) = b.toplevel().and_downcast::<gtk::Window>() {
                super::open_uri(&window, &address);
            }
        });
        ids.pack_end(&link, false, false, 0);
    }
    content.add(&ids);

    if !detail.body.is_empty() {
        let body = label(&detail.body, "commit-message");
        body.set_line_wrap(true);
        body.set_line_wrap_mode(gtk::pango::WrapMode::WordChar);
        body.set_xalign(0.);
        body.set_selectable(true);
        body.set_can_focus(false);
        content.add(&body);
    }

    let (added, removed) = detail
        .files
        .iter()
        .fold((0, 0), |(a, r), f| (a + f.added, r + f.removed));
    let summary = Box::new(Horizontal, 8);
    let n = detail.files.len();
    summary.add(&label(
        &format!("{n} file{} changed", if n == 1 { "" } else { "s" }),
        "repo-section-title",
    ));
    summary.add(&styled(
        label(&format!("+{added}"), "diff-count"),
        "diff-plus",
    ));
    summary.add(&styled(
        label(&format!("−{removed}"), "diff-count"),
        "diff-minus",
    ));
    content.add(&summary);
    if detail.truncated {
        let note = label(
            "This commit is too large to show its lines here. Open it on GitHub or with git show.",
            "repo-meta",
        );
        note.set_line_wrap(true);
        note.set_xalign(0.);
        content.add(&note);
    }
    let mut shown = 0;
    for file in &detail.files {
        let lines = file.patch.lines().count();
        let open = shown + lines <= OPEN_LINES && !file.patch.is_empty();
        if open {
            shown += lines;
        }
        content.add(&file_card(file, open));
    }

    let scroll = gtk::ScrolledWindow::new(gtk::Adjustment::NONE, gtk::Adjustment::NONE);
    scroll.set_policy(gtk::PolicyType::Never, gtk::PolicyType::Automatic);
    scroll.set_propagate_natural_height(true);
    // As tall as the window allows, leaving room for the heading and Close.
    let room = (window - 200).max(240);
    scroll.set_max_content_height(room);
    scroll.set_min_content_height(room.min(420));
    scroll.add(&content);
    panel.body.add(&scroll);
}

impl App {
    /// Opens commit `id` of the repository at `folder`.
    pub(super) fn show_commit(
        self: &Rc<Self>,
        folder: &Path,
        id: &str,
        authors: HashMap<String, String>,
        url: Option<String>,
    ) {
        let folder = folder.to_owned();
        let id = id.to_owned();
        background(
            self,
            move || git::detail(&folder, &id),
            move |app, result| match result {
                Ok(detail) => {
                    let panel = Panel::new(
                        &app.ui.window,
                        Icon::History,
                        &format!("Commit {}", short(&detail.id)),
                        860,
                    );
                    let height = app.ui.window.allocated_height();
                    render(&panel, &detail, &authors, url.as_deref(), height);
                    let close = panel.dismiss("Close");
                    panel.dialog.show_all();
                    close.grab_focus();
                }
                Err(e) => app.error(&format!("Could not read the commit ({e})")),
            },
        );
    }
}
