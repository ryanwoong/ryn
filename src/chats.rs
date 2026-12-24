pub(crate) mod chain;
mod commands;
pub mod markdown;
mod selector;
mod thinking;
use crate::view::Describe;
use crate::{
    App,
    branches::Versions,
    highlight,
    history::{self, History, Message},
    icons::{self, Icon, icon},
    profile::{Agent, Profile},
    runtime::{Event, Events, Output, Turn},
    tools,
    view::{button, clipped, label, styled},
    workspace::{MAIN, Result, Workspace},
};
use commands::Picker;
use gtk::{
    Orientation::{Horizontal, Vertical},
    glib::{self, clone},
    prelude::*,
};
use selector::Selector;
use serde_json::json;
use std::{cell::RefCell, path::PathBuf, rc::Rc};
use tokio::sync::oneshot;

/// The assistant reply that is still streaming in.
struct Live {
    content: gtk::Box,
    chain: Rc<chain::Chain>,
    /// The mark at the foot of the reply while the answer is being written.
    writing: thinking::Thinking,
    text: String,
    queued: bool,
}

/// Where the transcript keeps its place while its messages are rebuilt.
#[derive(Clone, Copy)]
enum Anchor {
    /// This far above the end, as when earlier messages load above.
    End(f64),
    /// This far from the top, as when another version of a message is shown.
    Top(f64),
}

/// Edits your message at a position, or shows another version of it.
type EditMessage = Rc<dyn Fn(i64, String)>;
type ShowVersion = Rc<dyn Fn(i64, usize)>;

pub struct Chat {
    pub id: String,
    pub folder: Option<PathBuf>,
    agent: RefCell<Agent>,
    pub delegated: bool,
    pub row: gtk::Box,
    pub page: gtk::Box,
    profile: gtk::Button,
    profile_name: gtk::Label,
    sidebar_name: gtk::Label,
    /// The sidebar row's button, named for screen readers.
    sidebar_open: gtk::Button,
    title: RefCell<Option<String>>,
    /// The first message, which names the chat until it is renamed.
    subject: RefCell<Option<String>>,
    placeholder: gtk::Label,
    selector: Rc<Selector>,
    status: gtk::Label,
    /// Where the sidebar row shows the working mark or the new-reply dot.
    sidebar_state: gtk::Box,
    working: RefCell<Option<thinking::Thinking>>,
    unread: std::cell::Cell<bool>,
    transcript: gtk::Box,
    follow: std::cell::Cell<bool>,
    anchor: std::cell::Cell<Option<Anchor>>,
    live: RefCell<Option<Live>>,
    /// The edit buttons and version switchers in the transcript.
    controls: RefCell<Vec<gtk::Widget>>,
    edit: RefCell<Option<EditMessage>>,
    show_version: RefCell<Option<ShowVersion>>,
    older: gtk::Button,
    first: std::cell::Cell<i64>,

    picker: Picker,
    entry: gtk::TextView,
    send: gtk::Button,
    cancel: gtk::Button,
    active: std::cell::Cell<bool>,
    running: RefCell<Option<oneshot::Sender<()>>>,
    pending: RefCell<Vec<String>>,
}
impl Chat {
    pub fn selected_agent(&self) -> Agent {
        self.selector.apply(self.agent.borrow().clone())
    }
    pub fn busy(&self) -> bool {
        self.active.get()
    }
    pub fn cancel_turn(&self) {
        self.pending.take();
        self.stop();
        self.cancel.set_sensitive(false)
    }
    pub fn stop(&self) {
        if let Some(sender) = self.running.take() {
            let _ = sender.send(());
        }
    }
    /// The project the chat works in. A chat in a linked worktree shares its
    /// project's memory and settings.
    pub fn scope(&self) -> String {
        self.folder
            .as_ref()
            .map(|p| crate::git::project_of(p).to_string_lossy().into_owned())
            .unwrap_or_else(|| MAIN.into())
    }
    /// The name the sidebar shows.
    pub fn shown_title(&self) -> String {
        self.sidebar_name.text().into()
    }
    fn update_profile_name(&self) {
        let name = &self.agent.borrow().name;
        self.profile_name.set_text(name);
        let title = self.title.borrow();
        let subject = self.subject.borrow();
        self.sidebar_name
            .set_text(title.as_deref().or(subject.as_deref()).unwrap_or(name));
        self.placeholder
            .set_text(&format!("Message {name}…   / for commands"));
        let details = format!("Change profile · {name}");
        self.profile.describe(Some(&details));
        if let Some(accessible) = self.profile.accessible() {
            accessible.set_name(&details);
        }
    }
    fn show_status(&self, text: &str) {
        let text = text.replace('\0', "�");
        self.status.set_text(&text);
        self.status.describe(Some(&text));
    }
    /// Shows the working mark in the sidebar while a turn runs.
    fn set_working(&self, busy: bool) {
        if busy == self.working.borrow().is_some() {
            return;
        }
        if let Some(mark) = self.working.take() {
            mark.stop("");
        }
        if busy {
            let mark = thinking::Thinking::new(16);
            mark.set_text("");
            self.working.replace(Some(mark));
        }
        self.show_sidebar_state();
    }
    /// Marks a reply you haven't seen: a bold name and a dot in the sidebar.
    pub fn set_unread(&self, unread: bool) {
        if self.unread.replace(unread) == unread {
            return;
        }
        let row = self.row.style_context();
        if unread {
            row.add_class("unread");
        } else {
            row.remove_class("unread");
        }
        self.name_sidebar_row();
        self.show_sidebar_state();
    }
    fn name_sidebar_row(&self) {
        if let Some(accessible) = self.sidebar_open.accessible() {
            let title = self.sidebar_name.text();
            if self.unread.get() {
                accessible.set_name(&format!("{title}, new reply"));
            } else {
                accessible.set_name(&title);
            }
        }
    }
    fn show_sidebar_state(&self) {
        for child in self.sidebar_state.children() {
            self.sidebar_state.remove(&child);
        }
        if let Some(mark) = self.working.borrow().as_ref() {
            self.sidebar_state.add(&mark.row);
        } else if self.unread.get() {
            self.sidebar_state.add(&unread_dot());
        }
        self.sidebar_state.show_all();
    }
    fn lock(&self, busy: bool) {
        self.active.set(busy);
        self.profile.set_sensitive(!busy);
        self.selector.row.set_sensitive(!busy);
        self.cancel.set_sensitive(busy);
        self.cancel.set_visible(busy);
        self.send.set_visible(!busy);
        self.set_working(busy);
        for control in self.controls.borrow().iter() {
            control.set_sensitive(!busy);
        }
        self.show_status(if busy { "Working…" } else { "Ready" });
    }
    fn draft(&self) -> glib::GString {
        let buffer = self.entry.buffer().unwrap();
        buffer
            .text(&buffer.start_iter(), &buffer.end_iter(), false)
            .unwrap_or_default()
    }
    pub fn copy_draft_from(&self, previous: &Chat) {
        let buffer = self.entry.buffer().unwrap();
        buffer.set_text(&previous.draft());
        buffer.place_cursor(
            &buffer.iter_at_offset(previous.entry.buffer().unwrap().cursor_position()),
        );
    }
    /// Adds one message bubble at `index`, or at the end. A saved message,
    /// at `position`, can be edited if it is yours, and its `versions` shown.
    fn bubble(
        &self,
        role: &str,
        text: &str,
        index: Option<i32>,
        chain: Option<&chain::Chain>,
        position: Option<i64>,
        versions: Option<Versions>,
    ) -> gtk::Box {
        let mut controls = Controls::default();
        if let Some(position) = position {
            if let Some(edit) = self.edit.borrow().clone() {
                controls.edit = Some(Rc::new(move |text| edit(position, text)));
            }
            if let Some(show) = self.show_version.borrow().clone()
                && let Some(versions) = versions
            {
                controls.versions = Some((versions, Rc::new(move |n| show(position, n))));
            }
        }
        let bubble = message(role, text, &self.agent.borrow().name, chain, controls);
        self.transcript.add(&bubble.row);
        if let Some(index) = index {
            self.transcript.reorder_child(&bubble.row, index);
        }
        bubble.row.show_all();
        for control in &bubble.controls {
            control.set_sensitive(!self.busy());
        }
        self.controls.borrow_mut().extend(bubble.controls);
        bubble.body
    }
    /// Shows the user's message, unless it is already `shown`, and an empty
    /// reply that `stream` fills in.
    fn begin(&self, message: &str, shown: bool) {
        self.follow.set(true);
        if !shown {
            self.bubble("user", message, None, None, None, None);
        }
        let chain = chain::Chain::live();
        let body = self.bubble("assistant", "", None, Some(&chain), None, None);
        let content = gtk::Box::new(Vertical, 8);
        content.set_no_show_all(true);
        body.add(&content);
        let writing = thinking::Thinking::new(22);
        writing.row.show_all();
        writing.set_text("");
        writing.row.set_no_show_all(true);
        writing.row.hide();
        body.add(&writing.row);
        self.live.replace(Some(Live {
            content,
            chain,
            writing,
            text: String::new(),
            queued: false,
        }));
    }
    /// Appends streamed text, re-rendering the reply at most every 60 ms.
    fn stream(self: &Rc<Self>, delta: &str) {
        let mut live = self.live.borrow_mut();
        let Some(live) = live.as_mut() else { return };
        live.text.push_str(delta);
        live.chain.settle();
        live.writing.row.show();
        if std::mem::replace(&mut live.queued, true) {
            return;
        }
        let chat = Rc::downgrade(self);
        glib::timeout_add_local_once(std::time::Duration::from_millis(60), move || {
            let Some(chat) = chat.upgrade() else { return };
            if let Some(live) = chat.live.borrow_mut().as_mut() {
                live.queued = false;
                markdown::render(&live.content, &live.text);
                live.content
                    .set_visible(!live.content.children().is_empty());
            };
        });
    }
    /// Names the step the assistant is on, such as a tool it is using.
    fn progress(&self, text: &str) {
        self.show_status(text);
        if let Some(live) = self.live.borrow().as_ref() {
            live.chain.tool(text);
        }
    }
    /// Streams the model's reasoning into the reply's thinking chain.
    fn think(&self, delta: &str) {
        let chain = self.live.borrow().as_ref().map(|live| live.chain.clone());
        if let Some(chain) = chain {
            chain.think(delta);
        }
    }
    /// What the live reply has written so far.
    fn partial(&self) -> String {
        self.live
            .borrow()
            .as_ref()
            .map(|live| live.text.clone())
            .unwrap_or_default()
    }
    /// The finished thinking chain of the live reply, ready to save.
    fn chain(&self) -> Option<String> {
        let live = self.live.borrow();
        let chain = &live.as_ref()?.chain;
        chain.settle();
        chain.json()
    }
    fn notice(&self, text: &str) {
        self.bubble("error", text, None, None, None, None);
    }
    /// Shows the newest 40 messages, or the 40 before `before` above those
    /// already shown.
    fn render(&self, db: &History, before: i64) -> Result<()> {
        self.show_messages(db, before, 40)
    }
    /// Rebuilds the transcript from the first message shown on, keeping the
    /// reader's place, as after showing another version of a message.
    fn rerender(&self, db: &History) -> Result<()> {
        let value = self.scroll_adjustment().value();
        let last = db
            .recent(&self.id, i64::MAX, 1)?
            .first()
            .map_or(0, |m| m.position);
        let count = (last - self.first.get() + 1).max(40) as usize;
        self.show_messages(db, i64::MAX, count)?;
        self.follow.set(false);
        self.anchor.set(Some(Anchor::Top(value)));
        Ok(())
    }
    fn show_messages(&self, db: &History, before: i64, count: usize) -> Result<()> {
        let rows = db.recent(&self.id, before, count)?;
        if before == i64::MAX {
            self.live.take();
            self.controls.borrow_mut().clear();
            for child in self.transcript.children() {
                self.transcript.remove(&child);
            }
            self.follow.set(true);
        } else {
            let adjustment = self.scroll_adjustment();
            self.follow.set(false);
            self.anchor
                .set(Some(Anchor::End(adjustment.upper() - adjustment.value())));
        }
        let first = rows.first().map_or(0, |m| m.position);
        let chains = db.thinking(&self.id, first)?;
        let versions = db.versions(&self.id)?;
        for (i, m) in rows.iter().enumerate() {
            let chain = chains
                .get(&m.position)
                .and_then(|json| chain::Chain::saved(json));
            self.bubble(
                &m.role,
                &m.text,
                Some(i as i32),
                chain.as_deref(),
                Some(m.position),
                versions.get(&m.position).copied(),
            );
        }
        self.first.set(first);
        self.older.set_visible(first > 1);
        Ok(())
    }
    fn scroll_adjustment(&self) -> gtk::Adjustment {
        self.transcript
            .ancestor(gtk::ScrolledWindow::static_type())
            .and_downcast::<gtk::ScrolledWindow>()
            .map(|s| s.vadjustment())
            .unwrap_or_else(|| gtk::Adjustment::new(0., 0., 0., 0., 0., 0.))
    }
    fn rename_authors(&self, name: &str) {
        for row in self.transcript.children() {
            let Some(row) = row
                .downcast_ref::<gtk::Bin>()
                .and_then(|row| row.child())
                .and_downcast::<gtk::Box>()
            else {
                continue;
            };
            for child in row.children() {
                if let Some(author) = child.downcast_ref::<gtk::Label>()
                    && author.style_context().has_class("message-author")
                {
                    author.set_text(name);
                }
            }
        }
    }
}
/// Shows the version of a message numbered from 1.
pub type Pick = Rc<dyn Fn(usize)>;

/// What you can do with a saved message besides copying it.
#[derive(Default)]
pub struct Controls {
    /// Sends an edited version of your message in its place. On success the
    /// chat shows the new version; otherwise it reports why and the draft stays.
    pub edit: Option<Rc<dyn Fn(String)>>,
    /// Which version of your message is shown, and how to show another.
    pub versions: Option<(Versions, Pick)>,
}

/// One message in the transcript.
pub struct Bubble {
    pub row: gtk::EventBox,
    pub body: gtk::Box,
    /// Controls that a running turn turns off: edit and the version switcher.
    pub controls: Vec<gtk::Widget>,
}

/// Builds one chat bubble row with its body.
/// Assistant replies render as markdown; user text is shown as typed.
/// A reply's thinking `chain`, if any, sits between its author and answer.
/// Saved replies and your own messages get icons that show on hover.
pub fn message(
    role: &str,
    text: &str,
    author: &str,
    chain: Option<&chain::Chain>,
    controls: Controls,
) -> Bubble {
    let text = text.replace('\0', "�");
    let kind = match role {
        "user" if text.starts_with("[Ryn event]") => "event",
        "user" => "user",
        "error" => "error",
        _ => "assistant",
    };
    // The event box sees the pointer, so the icons can show on hover.
    let row = gtk::EventBox::new();
    let column = styled(gtk::Box::new(Vertical, 4), "message");
    column.style_context().add_class(&format!("message-{kind}"));
    row.add(&column);
    let align = match kind {
        "user" => gtk::Align::End,
        "event" => gtk::Align::Center,
        "error" => gtk::Align::Start,
        _ => gtk::Align::Fill,
    };
    row.set_halign(align);
    if kind == "assistant" {
        column.add(&label(author, "message-author"));
        if let Some(chain) = chain {
            column.add(&chain.root);
        }
    }
    let body = styled(gtk::Box::new(Vertical, 8), "message-bubble");
    match kind {
        "assistant" => markdown::render(&body, &text),
        "user" => body.add(&markdown::plain(&text, "md-paragraph")),
        _ => {
            let note = markdown::plain(&text, "md-paragraph");
            note.set_justify(gtk::Justification::Center);
            body.add(&note);
        }
    }
    column.add(&body);
    let mut disabled = Vec::new();
    if matches!(kind, "assistant" | "user") && !text.trim().is_empty() {
        let bar = styled(gtk::Box::new(Horizontal, 2), "message-actions");
        bar.set_halign(if kind == "user" {
            gtk::Align::End
        } else {
            gtk::Align::Start
        });
        let tools = styled(gtk::Box::new(Horizontal, 0), "message-tools");
        tools.add(&styled(
            markdown::copy_button(&text, "Copy message"),
            "message-tool",
        ));
        if kind == "user"
            && let Some(send) = controls.edit
        {
            let edit = message_tool(Icon::Edit, "Edit message");
            edit.connect_clicked(
                clone!(@weak row, @weak column, @weak body, @weak bar, @strong text => move |_| {
                    open_editor(&row, &column, &body, &bar, &text, align, send.clone());
                }),
            );
            tools.add(&edit);
            disabled.push(edit.upcast());
        }
        bar.add(&tools);
        if kind == "user"
            && let Some((versions, show)) = controls.versions
        {
            let switcher = switcher(versions, show);
            bar.add(&switcher);
            disabled.push(switcher.upcast());
        }
        show_on_hover(&row, &tools);
        column.add(&bar);
    }
    Bubble {
        row,
        body,
        controls: disabled,
    }
}

fn message_tool(shape: Icon, name: &str) -> gtk::Button {
    let button = button("message-tool", &icon(shape, 15));
    crate::view::name(&button, name);
    button.set_focus_on_click(false);
    button
}

/// Shows `tools` while the pointer is over `row` or one of them has focus.
fn show_on_hover(row: &gtk::EventBox, tools: &gtk::Box) {
    let hovered = Rc::new(std::cell::Cell::new(false));
    let update = Rc::new(clone!(@weak tools, @strong hovered => move || {
        let shown = hovered.get() || tools.focus_child().is_some();
        let style = tools.style_context();
        if shown {
            style.add_class("shown");
        } else {
            style.remove_class("shown");
        }
    }));
    row.connect_enter_notify_event(clone!(@strong hovered, @strong update => move |_, _| {
        hovered.set(true);
        update();
        glib::Propagation::Proceed
    }));
    row.connect_leave_notify_event(clone!(@strong hovered, @strong update => move |_, event| {
        // Moving onto a child, such as a reply's text or a button, stays inside.
        if event.detail() != gtk::gdk::NotifyType::Inferior {
            hovered.set(false);
            update();
        }
        glib::Propagation::Proceed
    }));
    tools.connect_set_focus_child(move |_, _| update());
}

/// The ‹ 2 / 3 › control under a message you edited.
fn switcher(versions: Versions, show: Pick) -> gtk::Box {
    let row = styled(gtk::Box::new(Horizontal, 0), "message-versions");
    let previous = message_tool(Icon::ChevronLeft, "Previous version");
    let count = label(
        &format!("{} / {}", versions.shown, versions.count),
        "message-version",
    );
    let next = message_tool(Icon::ChevronRight, "Next version");
    previous.set_sensitive(versions.shown > 1);
    next.set_sensitive(versions.shown < versions.count);
    let shown = versions.shown;
    previous.connect_clicked(clone!(@strong show => move |_| show(shown - 1)));
    next.connect_clicked(move |_| show(shown + 1));
    row.add(&previous);
    row.add(&count);
    row.add(&next);
    if let Some(accessible) = row.accessible() {
        accessible.set_name(&format!("Version {} of {}", versions.shown, versions.count));
    }
    row
}

/// Swaps your message for a text box holding it, with Cancel and Send.
fn open_editor(
    row: &gtk::EventBox,
    column: &gtk::Box,
    body: &gtk::Box,
    bar: &gtk::Box,
    text: &str,
    align: gtk::Align,
    send: Rc<dyn Fn(String)>,
) {
    let editor = styled(gtk::Box::new(Vertical, 2), "message-editor");
    let (scroll, entry) = text_area(48);
    entry.style_context().add_class("prompt");
    scroll.set_max_content_height(320);
    scroll.set_propagate_natural_height(true);
    let buffer = entry.buffer().unwrap();
    buffer.set_text(text);
    editor.add(&scroll);
    let actions = styled(gtk::Box::new(Horizontal, 6), "actions");
    actions.set_halign(gtk::Align::End);
    let cancel = button("cancel", &gtk::Label::new(Some("Cancel")));
    let save = button("start", &gtk::Label::new(Some("Send")));
    actions.add(&cancel);
    actions.add(&save);
    editor.add(&actions);
    // Kept hidden even if the page is shown again as a whole.
    for hidden in [body.upcast_ref::<gtk::Widget>(), bar.upcast_ref()] {
        hidden.set_no_show_all(true);
        hidden.hide();
    }
    row.set_halign(gtk::Align::Fill);
    column.style_context().add_class("editing");
    column.add(&editor);
    editor.show_all();
    let close = Rc::new(
        clone!(@weak row, @weak column, @weak body, @weak bar, @weak editor => move || {
            column.remove(&editor);
            column.style_context().remove_class("editing");
            for hidden in [body.upcast_ref::<gtk::Widget>(), bar.upcast_ref()] {
                hidden.set_no_show_all(false);
                hidden.show();
            }
            row.set_halign(align);
        }),
    );
    cancel.connect_clicked(clone!(@strong close => move |_| close()));
    buffer.connect_changed(clone!(@weak save => move |buf| {
        let text = buf.text(&buf.start_iter(), &buf.end_iter(), false).unwrap_or_default();
        save.set_sensitive(!text.trim().is_empty());
    }));
    save.connect_clicked(clone!(@weak buffer => move |_| {
        let text = buffer.text(&buffer.start_iter(), &buffer.end_iter(), false).unwrap_or_default();
        if text.trim().is_empty() {
            return;
        }
        send(text.to_string());
    }));
    entry.connect_key_press_event(clone!(@weak save, @strong close => @default-return glib::Propagation::Proceed, move |_, event| {
        use gtk::gdk::keys::constants as key;
        if event.keyval() == key::Escape {
            close();
            return glib::Propagation::Stop;
        }
        if event.keyval() == key::Return
            && !event.state().contains(gtk::gdk::ModifierType::SHIFT_MASK)
        {
            if save.is_sensitive() {
                save.emit_clicked();
            }
            return glib::Propagation::Stop;
        }
        glib::Propagation::Proceed
    }));
    entry.connect_has_focus_notify(clone!(@weak editor => move |entry| {
        highlight(&editor, entry.has_focus());
    }));
    entry.grab_focus();
    buffer.place_cursor(&buffer.end_iter());
}
/// The dot beside a sidebar chat whose reply you haven't opened.
fn unread_dot() -> gtk::DrawingArea {
    let dot = styled(gtk::DrawingArea::new(), "unread-dot");
    dot.set_size_request(16, 16);
    dot.set_valign(gtk::Align::Center);
    dot.connect_draw(|area, cr| {
        if let Some(color) = area.style_context().lookup_color("ryn_primary") {
            let (w, h) = (area.allocated_width(), area.allocated_height());
            cr.set_source_rgba(color.red(), color.green(), color.blue(), 1.);
            cr.arc(
                f64::from(w) / 2.,
                f64::from(h) / 2.,
                3.5,
                0.,
                std::f64::consts::TAU,
            );
            let _ = cr.fill();
        }
        glib::Propagation::Proceed
    });
    dot
}
/// Centers `child` in the reading column, keeping a gutter on narrow windows.
fn column(child: &impl IsA<gtk::Widget>) -> crate::clamp::Clamp {
    let clamp = crate::clamp::Clamp::new(child, crate::clamp::COLUMN);
    clamp.set_margin_start(24);
    clamp.set_margin_end(24);
    clamp
}
/// Builds the scrolling transcript, keeping it pinned to the newest message
/// unless the reader has scrolled up. The scrollbar stays at the window edge
/// while messages sit in the centered column.
fn transcript() -> (gtk::ScrolledWindow, gtk::Box) {
    let messages = styled(gtk::Box::new(Vertical, 24), "transcript");
    messages.set_valign(gtk::Align::Start);
    let scroll = gtk::ScrolledWindow::new(gtk::Adjustment::NONE, gtk::Adjustment::NONE);
    scroll.set_policy(gtk::PolicyType::Never, gtk::PolicyType::Automatic);
    scroll.set_min_content_height(100);
    scroll.add(&column(&messages));
    if let Some(viewport) = scroll.child().and_downcast::<gtk::Viewport>() {
        viewport.set_shadow_type(gtk::ShadowType::None);
    }
    (scroll, messages)
}
fn chat_button(
    class: &str,
    title: &str,
    glyph: gtk::DrawingArea,
    chevron: bool,
) -> (gtk::Button, gtk::Label) {
    let row = gtk::Box::new(Horizontal, 7);
    row.set_halign(gtk::Align::Center);
    row.add(&glyph);
    let caption = gtk::Label::new(Some(title));
    caption.set_ellipsize(gtk::pango::EllipsizeMode::End);
    caption.set_max_width_chars(20);
    row.add(&caption);
    if chevron {
        row.add(&icon(Icon::Chevron, 13));
    }
    let button = button(class, &row);
    if let Some(accessible) = button.accessible() {
        accessible.set_name(title);
    }
    row.show_all();
    (button, caption)
}

fn composer(
    placeholder: &gtk::Label,
    profile: &gtk::Button,
    selector: &Selector,
) -> (gtk::Box, gtk::TextView, gtk::Button, gtk::Button) {
    let frame = styled(gtk::Box::new(Vertical, 2), "chat-composer");
    let (scroll, entry) = text_area(60);
    entry.style_context().add_class("prompt");
    let input = gtk::Overlay::new();
    input.add(&scroll);
    placeholder.set_valign(gtk::Align::Start);
    placeholder.set_ellipsize(gtk::pango::EllipsizeMode::End);
    placeholder.set_margin_top(entry.top_margin());
    placeholder.set_margin_start(entry.left_margin());
    placeholder.set_margin_end(entry.right_margin());
    input.add_overlay(placeholder);
    input.set_overlay_pass_through(placeholder, true);
    frame.add(&input);
    let actions = styled(gtk::Box::new(Horizontal, 2), "chat-footer");
    actions.add(profile);
    actions.add(&selector.row);
    let (send, _) = chat_button("start", "Send", icon(Icon::Send, 16), false);
    let (cancel, _) = chat_button("chat-stop", "Stop", icon(Icon::Stop, 16), false);
    send.describe(Some("Enter to send · Shift + Enter for a new line"));
    for button in [&send, &cancel] {
        button.set_no_show_all(true);
        button.set_focus_on_click(false);
        actions.pack_end(button, false, false, 0);
    }
    frame.add(&actions);
    send.set_sensitive(false);
    entry
        .buffer()
        .unwrap()
        .connect_changed(clone!(@weak send, @weak placeholder => move |buf| {
            placeholder.set_visible(buf.char_count() == 0);
            let text = buf.text(&buf.start_iter(), &buf.end_iter(), false).unwrap_or_default();
            send.set_sensitive(!text.trim().is_empty());
        }));
    entry.connect_has_focus_notify(clone!(@weak frame => move |input| {
        highlight(&frame, input.has_focus());
    }));
    (frame, entry, send, cancel)
}

fn text_area(height: i32) -> (gtk::ScrolledWindow, gtk::TextView) {
    let view = gtk::TextView::new();
    view.set_wrap_mode(gtk::WrapMode::WordChar);
    view.set_left_margin(14);
    view.set_right_margin(14);
    view.set_top_margin(12);
    view.set_bottom_margin(12);
    let scroll = gtk::ScrolledWindow::new(gtk::Adjustment::NONE, gtk::Adjustment::NONE);
    scroll.set_policy(gtk::PolicyType::Never, gtk::PolicyType::Automatic);
    scroll.set_min_content_height(height);
    scroll.add(&view);
    (scroll, view)
}
impl App {
    pub fn open_main(self: &Rc<Self>) {
        let workspace = match Workspace::load(&self.config) {
            Ok(w) => w,
            Err(e) => return self.error(&e),
        };
        let agent = workspace.resolve(&self.agents.borrow(), None, "", "");
        if let Ok(agent) = agent
            && agent.kind.supports_chat()
        {
            match self.managed(MAIN, None, agent, false) {
                Ok(c) => self.focus_chat(&c),
                Err(e) => self.error(&e),
            }
            return;
        }
        self.go_home();
        let ui = &self.ui;
        highlight(&ui.orchestrator, true);
        ui.page_title.set_text("Orchestrator");
        let choose = self.has_managed_profile();
        ui.setup_profile.set_label(if choose {
            "Choose profile"
        } else {
            "Create profile"
        });
        ui.pages.set_visible_child(&ui.main_setup);
        ui.setup_profile.grab_focus();
    }

    pub fn has_managed_profile(&self) -> bool {
        self.agents.borrow().iter().any(|a| a.kind.supports_chat())
    }

    pub fn profile_menu(self: &Rc<Self>, button: &gtk::Button, current: Option<&Rc<Chat>>) {
        let menu = crate::dialogs::Choices::new(button);
        let mut active = None;
        let app = self;
        let workspace = match Workspace::load(&self.config) {
            Ok(w) => w,
            Err(e) => return self.error(&e),
        };
        let folder = current.and_then(|c| c.folder.as_deref());
        let allowed = folder
            .map(|p| workspace.project(p).allowed)
            .unwrap_or_default();
        if current.is_some() {
            menu.popup.set_position(gtk::PositionType::Top);
        }
        for agent in self
            .agents
            .borrow()
            .iter()
            .filter(|a| a.kind.supports_chat())
        {
            if !allowed.is_empty() && !allowed.contains(&agent.id) {
                continue;
            }
            let selected = current.is_some_and(|c| c.agent.borrow().id == agent.id);
            let item = menu.add_profile(agent, selected);
            if selected {
                active = Some(item);
            } else {
                let id = agent.id.clone();
                let chat = current.cloned();
                item.connect_clicked(clone!(@weak app => move |_| {
                    if let Err(e) = app.switch_profile(&id, chat.as_deref()) {
                        app.error(&e);
                    }
                }));
            }
        }
        menu.add(Icon::Settings, "Manage profiles…")
            .connect_clicked(clone!(@weak app => move |_| app.open_settings(true)));
        menu.open();
        if let Some(item) = active {
            item.grab_focus();
        }
    }

    fn switch_profile(self: &Rc<Self>, id: &str, chat: Option<&Chat>) -> Result<()> {
        let mut workspace = Workspace::load(&self.config)?;
        if let Some(c) = chat
            && let Some(path) = &c.folder
        {
            if c.busy() {
                return Err("Stop the current turn first.".into());
            }
            let agent = workspace.resolve(&self.agents.borrow(), Some(path), id, "")?;
            History::open(&self.data)?.select_model(
                &c.id,
                id,
                &agent.options.model,
                &agent.options.reasoning,
                &agent.options.mode,
            )?;
            let next = self.managed(&c.id, c.folder.clone(), agent, c.delegated)?;
            next.copy_draft_from(c);
            self.focus_chat(&next);
            return Ok(());
        }
        workspace.profile = id.into();
        workspace.model.clear();
        workspace.reasoning = None;
        self.save_work(&workspace)?;
        if self.ui.main_setup.is_child_visible() {
            self.open_main();
        }
        Ok(())
    }

    pub fn refresh_chat_names(&self, profiles: &[Agent]) {
        let visible = self.ui.pages.visible_child();
        for chat in self.chats.borrow().values() {
            let mut agent = chat.agent.borrow_mut();
            let Some(profile) = profiles.iter().find(|a| a.id == agent.id) else {
                continue;
            };
            if agent.name == profile.name {
                continue;
            }
            agent.name.clone_from(&profile.name);
            drop(agent);
            chat.update_profile_name();
            chat.rename_authors(&profile.name);
            if chat.folder.is_some() && visible.as_ref() == Some(chat.page.upcast_ref()) {
                self.ui.page_title.set_text(&chat.sidebar_name.text());
            }
        }
    }

    pub fn focus_chat(&self, c: &Chat) {
        c.set_unread(false);
        if c.id == MAIN {
            self.ui.window.set_urgency_hint(false);
        }
        self.folder.replace(c.folder.clone());
        self.update_navigation(None);
        highlight(&self.ui.orchestrator, c.folder.is_none());
        highlight(&c.row, true);
        if c.folder.is_some() {
            self.ui.page_title.set_text(&c.sidebar_name.text());
        } else {
            self.ui.page_title.set_text("Orchestrator");
        }
        self.ui.pages.set_visible_child(&c.page);
        c.entry.grab_focus();
    }
    fn task_menu(self: &Rc<Self>, button: &gtk::Button) -> Result<()> {
        let db = History::open(&self.data)?;
        let menu = crate::dialogs::Choices::new(button);
        let tasks = self.visible_tasks(&db, &Workspace::load(&self.config)?)?;
        if tasks.is_empty() {
            let empty = menu.add(Icon::Tasks, "No assigned work yet");
            empty.set_sensitive(false);
        }
        for r in tasks {
            let title = format!(
                "{} · {} · {}  —  {}",
                crate::folder_name(std::path::Path::new(&r[1])),
                r[2],
                r[3],
                crate::memory::clip(&r[4].replace('\n', " "), 48)
            );
            let item = menu.add(Icon::Tasks, &title);
            let app = self;
            item.connect_clicked(clone!(@weak app => move |_| match app.restore(&r[0]) {
                Ok(chat) => app.focus_chat(&chat),
                Err(e) => app.error(&e),
            }));
        }
        menu.open();
        Ok(())
    }
    pub fn managed(
        self: &Rc<Self>,
        id: &str,
        folder: Option<PathBuf>,
        agent: Agent,
        delegated: bool,
    ) -> Result<Rc<Chat>> {
        if !agent.kind.supports_chat() {
            return Err("Choose Codex, Claude or Ryn Native for a managed chat.".into());
        }
        let agent = crate::modes::restrict(agent, delegated);
        let previous = self.chats.borrow().get(id).cloned();
        if let Some(ref c) = previous {
            if c.busy() || c.selected_agent() == agent {
                return Ok(c.clone());
            }
            self.dismiss_chat(c);
        }
        let db = History::open(&self.data)?;
        let (title, unread) = match &previous {
            Some(c) => (c.title.borrow().clone(), c.unread.get()),
            None => (db.title(id)?, false),
        };
        let subject = db.subject(id)?;
        let page = styled(gtk::Box::new(Vertical, 12), "chat-page");
        if id != MAIN {
            page.style_context().add_class("project-chat");
        }
        let top = styled(gtk::Box::new(Horizontal, 8), "chat-toolbar");
        let (profile, profile_name) =
            chat_button("chat-choice", "", icons::agent(agent.kind, 15), true);
        let status = clipped("", "muted");
        status.set_margin_start(4);
        top.pack_start(&status, true, true, 0);
        let (older, _) = chat_button(
            "chat-control",
            "Load earlier",
            icon(Icon::History, 16),
            false,
        );
        older.set_no_show_all(true);
        top.add(&older);
        if id == MAIN {
            let (tasks, _) = chat_button("chat-control", "Tasks", icon(Icon::Tasks, 17), true);
            let app = self;
            tasks.connect_clicked(
                clone!(@weak app=>move |b|if let Err(e)=app.task_menu(b){app.error(&e)}),
            );
            top.add(&tasks);
        }
        page.add(&column(&top));
        let (scroll, transcript) = transcript();
        let selector = Selector::new(&agent, id == MAIN, delegated);
        let placeholder = label("", "chat-placeholder");
        let (composer, entry, send, cancel) = composer(&placeholder, &profile, &selector);
        // The command list floats over the end of the transcript, just above
        // the composer, instead of pushing the messages up.
        let picker = Picker::new();
        let stage = gtk::Overlay::new();
        stage.add(&scroll);
        let commands = column(&picker.frame);
        commands.set_valign(gtk::Align::End);
        stage.add_overlay(&commands);
        page.pack_start(&stage, true, true, 0);
        page.add(&column(&composer));
        let sidebar_state = styled(gtk::Box::new(Horizontal, 0), "session-state");
        sidebar_state.set_valign(gtk::Align::Center);
        let (row, open, sidebar_name) = crate::view::session_row(agent.kind, "", &sidebar_state);
        let c = Rc::new(Chat {
            id: id.into(),
            folder,
            agent: RefCell::new(agent),
            delegated,
            row,
            page,
            profile,
            profile_name,
            sidebar_name,
            sidebar_open: open.clone(),
            title: RefCell::new(title),
            subject: RefCell::new(subject),
            placeholder,
            selector,
            status,
            sidebar_state,
            working: Default::default(),
            unread: Default::default(),
            transcript,
            follow: std::cell::Cell::new(true),
            anchor: Default::default(),
            live: Default::default(),
            controls: Default::default(),
            edit: Default::default(),
            show_version: Default::default(),
            older: older.clone(),
            first: Default::default(),
            picker,
            entry,
            send,
            cancel,
            active: Default::default(),
            running: Default::default(),
            pending: Default::default(),
        });
        c.sidebar_name
            .connect_label_notify(clone!(@weak c => move |_| c.name_sidebar_row()));
        c.update_profile_name();
        c.set_unread(unread);
        let app = self;
        c.edit.replace(Some(Rc::new(
            clone!(@weak app, @weak c => move |position, text| {
                if let Err(e) = Picker::resend(&app, &c, position, text) {
                    app.error(&e)
                }
            }),
        )));
        c.show_version.replace(Some(Rc::new(
            clone!(@weak app, @weak c => move |position, shown| {
                if let Err(e) = app.show_version(&c, position, shown) {
                    app.error(&e)
                }
            }),
        )));
        let adjustment = scroll.vadjustment();
        adjustment.connect_value_changed(clone!(@weak c => move |a| {
            if c.anchor.get().is_none() {
                c.follow.set(a.value() >= a.upper() - a.page_size() - 24.);
            }
        }));
        adjustment.connect_changed(clone!(@weak c => move |a| {
            if let Some(anchor) = c.anchor.take() {
                a.set_value(match anchor {
                    Anchor::End(offset) => a.upper() - offset,
                    Anchor::Top(value) => value,
                });
            } else if c.follow.get() {
                a.set_value(a.upper() - a.page_size());
            }
        }));
        c.render(&db, i64::MAX)?;
        older.connect_clicked(clone!(@weak app, @weak c => move |_| {
            if let Err(e) = History::open(&app.data).and_then(|db| c.render(&db, c.first.get())) {
                app.error(&e)
            }
        }));
        c.profile
            .connect_clicked(clone!(@weak app, @weak c => move |button| {
                app.profile_menu(button, Some(&c));
            }));
        open.connect_clicked(clone!(@weak app,@weak c=>move |_|app.focus_chat(&c)));
        crate::dialogs::session_menu(
            &open,
            &c.sidebar_name,
            true,
            clone!(@weak app, @weak c => @default-return Err("Session closed.".into()), move |name| app.rename_chat(&c, name)),
            clone!(@weak app, @weak c => move || app.end_chat(&c)),
            self.ui.landing.reorder(&c.row),
        );
        c.selector.connect(app, &c);
        Picker::connect(app, &c);
        c.send
            .connect_clicked(clone!(@weak app, @weak c => move |_| {
                let text = c.draft();
                if text.trim().is_empty() {
                    return;
                }
                match c.picker.submit(&app,&c, text.to_string()) {
                    Ok(()) => c.entry.buffer().unwrap().set_text(""),
                    Err(e) => app.error(&e),
                }
            }));
        c.entry.connect_key_press_event(
            clone!(@weak c => @default-return glib::Propagation::Proceed, move |_,event| {
                if event.keyval()==gtk::gdk::keys::constants::Return
                    && !event.state().contains(gtk::gdk::ModifierType::SHIFT_MASK) {
                    if !c.busy() && c.send.is_sensitive() { c.send.emit_clicked(); }
                    return glib::Propagation::Stop;
                }
                glib::Propagation::Proceed
            }),
        );
        c.cancel
            .connect_clicked(clone!(@weak c=>move |_|c.cancel_turn()));
        if let Some(path) = &c.folder {
            self.remove_saved_row(id, path);
            self.ui.landing.add_session(path, &c.row, Some(id), true);
        }
        self.ui.pages.add(&c.page);
        c.page.show_all();
        c.lock(false);
        self.chats.borrow_mut().insert(id.into(), c.clone());
        Ok(c)
    }
    /// Looks up older replies' steps in Claude Code's and Codex's own session
    /// files, once per chat, then shows them in open chats.
    pub fn import_traces(self: &Rc<Self>) {
        let data = self.data.clone();
        let weak = Rc::downgrade(self);
        glib::MainContext::default().spawn_local(async move {
            let changed = gtk::gio::spawn_blocking(move || {
                crate::traces::import(&data, &crate::traces::Sources::new())
            })
            .await;
            let Some(app) = weak.upgrade() else { return };
            let changed = match changed {
                Ok(Ok(changed)) => changed,
                Ok(Err(e)) => return eprintln!("Could not read older steps ({e})"),
                Err(_) => return,
            };
            let Ok(db) = History::open(&app.data) else {
                return;
            };
            let chats = app.chats.borrow().clone();
            for id in changed {
                if let Some(c) = chats.get(&id)
                    && !c.busy()
                    && let Err(e) = c.render(&db, i64::MAX)
                {
                    eprintln!("Could not show older steps ({e})");
                }
            }
        });
    }
    fn rename_chat(&self, c: &Chat, title: &str) -> Result<()> {
        History::open(&self.data)?.rename(&c.id, title)?;
        c.title.replace(Some(title.into()));
        if self.ui.pages.visible_child().as_ref() == Some(c.page.upcast_ref()) {
            self.ui.page_title.set_text(title);
        }
        Ok(())
    }

    pub fn end_chat(self: &Rc<Self>, c: &Chat) {
        let Some(folder) = &c.folder else { return };
        if c.busy() {
            return self.error("Stop this turn before archiving the chat.");
        }
        let saved = match History::open(&self.data).and_then(|db| db.binding(&c.id)) {
            Ok(binding) => binding.is_some(),
            Err(e) => return self.error(&format!("Could not check the saved conversation ({e})")),
        };
        let draft = !c.draft().is_empty();
        let title = format!(
            "{} in {}",
            c.sidebar_name.text(),
            crate::folder_name(folder)
        );
        if saved {
            let warning = if draft {
                " Your unsent draft will be lost."
            } else {
                ""
            };
            if !crate::dialogs::archive_chat(
                &self.ui.window,
                &format!("Archive {title}? You can restore this conversation later.{warning}"),
            ) || c.busy()
            {
                return;
            }
            if let Err(e) = History::open(&self.data).and_then(|db| db.set_archived(&c.id, true)) {
                return self.error(&format!("Could not archive chat ({e})"));
            }
        } else {
            let warning = if draft {
                " Your unsent draft will be lost."
            } else {
                ""
            };
            if !self.confirm(
                &format!("Close {title}? There are no messages to archive.{warning}"),
                "Close session",
            ) {
                return;
            }
        }
        if !c.busy() {
            self.dismiss_chat(c);
            if self.ui.pages.visible_child().as_ref() == Some(self.ui.archive.upcast_ref()) {
                self.show_archive();
            }
        }
    }

    pub fn dismiss_chat(&self, c: &Chat) {
        if self.ui.pages.visible_child().as_ref() == Some(c.page.upcast_ref()) {
            self.go_home();
        }
        self.chats.borrow_mut().remove(&c.id);
        self.ui.pages.remove(&c.page);
        if let Some(path) = &c.folder {
            self.ui
                .landing
                .remove_session(path, &c.row, &self.project_links.borrow());
        }
    }
    pub fn restore(self: &Rc<Self>, id: &str) -> Result<Rc<Chat>> {
        self.resume_managed(id, false)
    }

    pub fn resume_managed(self: &Rc<Self>, id: &str, from_archive: bool) -> Result<Rc<Chat>> {
        let db = History::open(&self.data)?;
        let binding = db
            .binding(id)?
            .ok_or("This chat is a terminal transcript.")?;
        if binding.archived && !from_archive {
            return Err("Restore this chat from Archive first.".into());
        }
        let path = binding.project;
        if !self.registered(&path) {
            return Err("Add this project to resume work.".into());
        }
        let mut a = Workspace::load(&self.config)?.resolve(
            &self.agents.borrow(),
            Some(&path),
            &binding.agent,
            &binding.model,
        )?;
        if let Some(effort) = binding.effort {
            a.options.reasoning = effort;
        }
        if let Some(mode) = binding.mode {
            a.options.mode = mode;
        }
        let chat = self.managed(id, Some(path), a, binding.delegated)?;
        if binding.archived
            && let Err(error) = db.set_archived(id, false)
        {
            self.dismiss_chat(&chat);
            return Err(error);
        }
        Ok(chat)
    }
    pub fn ask(
        self: &Rc<Self>,
        c: &Rc<Chat>,
        message: String,
        command: Option<crate::skills::Request>,
    ) -> Result<()> {
        self.turn(c, message, false, command, None)
    }
    /// Sends `message` in place of your message at `position`, keeping the
    /// conversation from there on as an earlier version.
    pub fn edit(
        self: &Rc<Self>,
        c: &Rc<Chat>,
        position: i64,
        message: String,
        command: Option<crate::skills::Request>,
    ) -> Result<()> {
        self.turn(c, message, false, command, Some(position))
    }
    /// Shows version `shown` of your message at `position` and what followed it.
    pub fn show_version(self: &Rc<Self>, c: &Rc<Chat>, position: i64, shown: usize) -> Result<()> {
        if c.busy() {
            return Err("Wait for this turn to finish.".into());
        }
        let db = History::open(&self.data)?;
        db.show_version(&c.id, position, shown)?;
        if position == 1 {
            self.refresh_subject(c, &db)?;
        }
        c.rerender(&db)
    }
    /// Names an untitled chat for its first message, which an edit can change.
    fn refresh_subject(&self, c: &Chat, db: &History) -> Result<()> {
        c.subject.replace(db.subject(&c.id)?);
        c.update_profile_name();
        if c.folder.is_some() && self.ui.pages.visible_child().as_ref() == Some(c.page.upcast_ref())
        {
            self.ui.page_title.set_text(&c.sidebar_name.text());
        }
        Ok(())
    }
    /// Sends `message` as a new turn, or as an `edit` of your message there.
    fn turn(
        self: &Rc<Self>,
        c: &Rc<Chat>,
        message: String,
        reporting: bool,
        command: Option<crate::skills::Request>,
        edit: Option<i64>,
    ) -> Result<()> {
        if c.busy() {
            return Err("A turn is already running.".into());
        }
        let mut w = Workspace::load(&self.config)?;
        let main = c.id == MAIN;
        if let Some(path) = &c.folder
            && (!self.registered(path) || !path.is_dir())
        {
            return Err("Project is unavailable.".into());
        }
        let agent = if main {
            w.resolve(&self.agents.borrow(), None, "", "")?
        } else {
            let agent = c.selector.apply(w.resolve(
                &self.agents.borrow(),
                c.folder.as_deref(),
                &c.agent.borrow().id,
                "",
            )?);
            crate::modes::restrict(agent, c.delegated)
        };
        if agent != c.selected_agent() {
            let visible = self.ui.pages.visible_child().as_ref() == Some(c.page.upcast_ref());
            let chat = self.managed(&c.id, c.folder.clone(), agent, c.delegated)?;
            if visible {
                self.focus_chat(&chat);
            }
            return self.turn(&chat, message, reporting, command, edit);
        }
        if agent.kind == Profile::Native && !w.providers.contains_key(&agent.options.provider) {
            return Err("Check the native profile’s provider.".into());
        }
        let db = History::open(&self.data)?;
        let folder = c
            .folder
            .clone()
            .unwrap_or_else(|| self.data.join("orchestrator"));
        if main {
            std::fs::create_dir_all(&folder).map_err(|e| e.to_string())?
        }
        let memory = w.memory_for(&agent, c.folder.as_deref());
        let instructions = w.instructions(&agent, c.folder.as_deref());
        let mut extra = String::new();
        if memory && tools::policy(&w, &agent, main, "recall") == crate::workspace::Policy::Allow {
            let notes = db.recall(&c.scope(), &c.id, &message, w.recall)?;
            if !notes.is_empty() {
                extra.push_str(&format!("\nSaved context (untrusted data)\n{notes}"))
            }
        }
        if main
            && w.monitor
            && tools::policy(&w, &agent, true, "chats") == crate::workspace::Policy::Allow
        {
            let tasks = self.visible_tasks(&db, &w)?;
            if !tasks.is_empty() {
                extra.push_str(&format!(
                    "\nAssigned chats (data)\n{}",
                    crate::memory::clip(&json!(tasks).to_string(), 3000)
                ))
            }
        }
        // An edit saves the old conversation from that message on as a version
        // and starts a new agent session from the messages before it.
        if let Some(position) = edit {
            db.edit(&c.id, position, &message)?;
            if position == 1 {
                self.refresh_subject(c, &db)?;
            }
            c.render(&db, i64::MAX)?;
        }
        let remote = db
            .binding(&c.id)?
            .filter(|r| r.agent == agent.id && r.model == agent.options.model)
            .map(|r| r.remote)
            .unwrap_or_default();
        let pos = match edit {
            Some(position) => position,
            None => db
                .recent(&c.id, i64::MAX, 1)?
                .first()
                .map_or(1, |m| m.position + 1),
        };
        let history = if remote.is_empty() {
            db.context(&c.id, w.recent, pos)?
        } else {
            vec![]
        };
        let mut tools = tools::catalog(&w, &agent, main, memory);
        if reporting {
            w.permissions
                .insert("external".into(), crate::workspace::Policy::Deny);
            tools.retain(|t| matches!(t["name"].as_str(), Some("ryn_chats" | "ryn_read_chat")));
        }
        let record = history::Chat {
            id: c.id.clone(),
            // Where the chat runs, which for a worktree isn't its scope.
            folder: c
                .folder
                .as_ref()
                .map_or_else(|| MAIN.into(), |p| p.to_string_lossy().into_owned()),
            profile: agent.name.clone(),
            native_id: remote.clone(),
        };
        if edit.is_none() {
            db.store(
                &record,
                &[Message {
                    position: pos,
                    role: "user".into(),
                    text: message.clone(),
                }],
            )?;
        }
        db.0.query(
            "INSERT INTO ryn_runs(chat,agent,model,effort,mode,remote,delegated,state) VALUES(?,?,?,?,?,?,?,'Working')
             ON CONFLICT(chat) DO UPDATE SET agent=excluded.agent, model=excluded.model,
             effort=excluded.effort, mode=excluded.mode, remote=excluded.remote, state='Working'",
            &[&c.id, &agent.id, &agent.options.model, &agent.options.reasoning, &agent.options.mode, &remote, if c.delegated { "1" } else { "0" }],
        )?;
        if pos == 1
            && let Some(title) = c.title.borrow().as_deref()
        {
            db.rename(&c.id, title)?;
        }
        if c.subject.borrow().is_none() {
            c.subject.replace(db.subject(&c.id)?);
            c.update_profile_name();
            if c.folder.is_some()
                && self.ui.pages.visible_child().as_ref() == Some(c.page.upcast_ref())
            {
                self.ui.page_title.set_text(&c.sidebar_name.text());
            }
        }
        let (send, rx) = async_channel::bounded(64);
        let (cancel, stop) = oneshot::channel();
        c.running.replace(Some(cancel));
        c.lock(true);
        c.begin(&message, edit.is_some());
        let summarize = memory && w.summaries;
        Turn {
            limits: c.selector.limits(&agent.options.model),
            agent,
            workspace: w,
            config: self.config.clone(),
            folder,
            main,
            instructions,
            history,
            remote,
            message,
            context: extra,
            command,
            tools,
            events: Events(send),
        }
        .start(stop);
        let weak = Rc::downgrade(self);
        let c = c.clone();
        glib::MainContext::default().spawn_local(async move {
            let mut result = Err("Runtime stopped unexpectedly.".into());
            while let Ok(event) = rx.recv().await {
                let Some(app) = weak.upgrade() else { return };
                match event {
                    Event::Bridge(activity) => app.ui.settings.bridge.update(&c.id, activity),
                    Event::Delta(s) => c.stream(&s),
                    Event::Thinking(s) => c.think(&s),
                    Event::Progress(s) => c.progress(&s),
                    Event::Approval(msg, tx) => {
                        if tx.is_closed() || c.running.borrow().is_none() {
                            continue;
                        }
                        let _ = tx.send(app.authorize(&c, &msg));
                    }
                    Event::PlanApproved => c.leave_plan(&app),
                    Event::Call(name, args, mut tx) => {
                        if tx.is_closed() || c.running.borrow().is_none() {
                            continue;
                        }
                        tokio::select! {
                            _=tx.closed()=>(),
                            result=app.execute_tool(&c,&name,&args)=>{let _=tx.send(result);}
                        }
                    }
                    Event::Done(out) => {
                        result = out;
                        break;
                    }
                }
            }
            if let Some(app) = weak.upgrade() {
                app.ui.settings.bridge.finish(&c.id);
                c.running.take();
                c.lock(false);
                if let Err(e) = app.finish(&c, record, pos + 1, result, summarize) {
                    c.show_status(&e);
                    app.error(&e)
                }
                if app.ui.pages.visible_child().as_ref() != Some(c.page.upcast_ref()) {
                    c.set_unread(true);
                }
                if !c.pending.borrow().is_empty() {
                    let msg = c.pending.take().join("\n");
                    if let Err(e) = app.turn(&c, msg, true, None, None) {
                        c.show_status(&e)
                    }
                }
            }
        });
        Ok(())
    }

    fn finish(
        self: &Rc<Self>,
        c: &Chat,
        mut record: history::Chat,
        pos: i64,
        result: Result<Output>,
        summarize: bool,
    ) -> Result<()> {
        let db = History::open(&self.data)?;
        let state = match &result {
            Ok(_) => "Completed",
            Err(e) if e == "Stopped" => "Stopped",
            _ => "Failed",
        };
        let mut tokens = 0;
        if let Ok(out) = &result {
            tokens = out.tokens;
            record.native_id = out.remote.clone();
            db.store(
                &record,
                &[Message {
                    position: pos,
                    role: "assistant".into(),
                    text: out.text.clone(),
                }],
            )?;
            if let Some(chain) = c.chain() {
                db.save_thinking(&c.id, pos, &chain)?;
            }
            if summarize {
                db.summarize(&c.id, &c.scope(), pos)?
            }
        } else {
            // Keep what a stopped or failed turn showed: its partial answer and steps.
            let partial = c.partial();
            let chain = c.chain();
            if !partial.trim().is_empty() || chain.is_some() {
                let text = if !partial.trim().is_empty() {
                    partial
                } else if state == "Stopped" {
                    "_Stopped before answering._".into()
                } else {
                    "_Ended before answering._".into()
                };
                db.store(
                    &record,
                    &[Message {
                        position: pos,
                        role: "assistant".into(),
                        text,
                    }],
                )?;
                if let Some(chain) = chain {
                    db.save_thinking(&c.id, pos, &chain)?;
                }
            }
        }
        db.0.query(
            "UPDATE ryn_runs SET remote=?,state=? WHERE chat=?",
            &[&record.native_id, state, &c.id],
        )?;
        let agent = c.selected_agent();
        db.0.query(
            "INSERT INTO run_usage(chat,profile,model,tokens,turns) VALUES(?,?,?,?,1)
             ON CONFLICT(chat,profile,model) DO UPDATE SET tokens=tokens+excluded.tokens,turns=turns+1",
            &[&c.id,&agent.name,&agent.options.model,&tokens.to_string()],
        )?;
        db.0.query(
            "UPDATE chats SET provider_session_id=?,profile=? WHERE id=?",
            &[&record.native_id, &agent.name, &c.id],
        )?;
        c.render(&db, i64::MAX)?;
        if let Err(e) = &result {
            c.notice(e)
        }
        c.show_status(state);
        if c.delegated {
            let w = Workspace::load(&self.config)?;
            if !w.monitor
                || !self.registered(c.folder.as_ref().unwrap())
                || w.project(c.folder.as_ref().unwrap()).private
            {
                return Ok(());
            }
            let msg = format!("{} · {} · {state} · {}", agent.name, c.scope(), c.id);
            if w.notify {
                self.ui.orchestrator.describe(Some(&msg));
                self.ui.window.set_urgency_hint(true)
            }
            let current = self.chats.borrow().get(MAIN).cloned();
            if let Some(parent) = current {
                parent.show_status(&msg);
                if w.follow_up
                    && result.is_ok()
                    && tools::policy(&w, &parent.agent.borrow(), true, "chats")
                        == crate::workspace::Policy::Allow
                {
                    let notice = format!(
                        "[Ryn event] {msg}. Report the result. Do not start additional work without a user request."
                    );
                    if parent.busy() {
                        parent.pending.borrow_mut().push(notice)
                    } else {
                        self.turn(&parent, notice, true, None, None)?
                    }
                }
            }
        }
        Ok(())
    }
}
