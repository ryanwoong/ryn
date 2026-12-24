//! Renders chat markdown into native GTK widgets.
//!
//! Prose runs (paragraphs, headings, lists, quotes and rules) share one
//! read-only text view, so a selection can cross from one block to the
//! next. Code blocks and tables stay widgets of their own, which a
//! selection stops at.
use crate::{icons::Icon, view::styled};
use gtk::{
    Orientation::{Horizontal, Vertical},
    TextWindowType, gdk,
    glib::{self, markup_escape_text},
    pango,
    prelude::*,
};
use pulldown_cmark::{Alignment, CodeBlockKind, Event, HeadingLevel, Options, Parser, Tag, TagEnd};

/// Pango can't pad a span, so narrow no-break spaces in the body font sit
/// inside the shaded background to give inline code room on either side.
const CODE_PAD: &str = "\u{202F}";
const CODE_OPEN: &str = r##"<span size="90%" background="#8a8a9a" bgalpha="16%">"##;
const MONO_OPEN: &str = r#"<span font_family="JetBrains Mono, monospace">"#;
/// Width of the column that list markers hang in.
const MARKER: i32 = 24;
/// How far a quote's text sits past its bar.
const QUOTE: i32 = 14;
const BAR: f64 = 3.;
/// Space between wrapped or broken lines, opening prose up as chat apps do.
const LEADING: i32 = 4;
/// Extra space between blocks.
const GAP: i32 = 8;
/// Prefix of the tag that marks a link; the URL follows it.
const LINK: &str = "a\u{1}";
/// Character tags made up front so that link tags, made later, outrank them.
const STATIC_TAGS: [&str; 14] = [
    "b", "i", "s", "sup", "sub", "code", "mono", "heading1", "heading2", "heading3", "heading4",
    "quote", "marker", "task",
];

/// Replaces the contents of `target` with widgets rendered from `source`.
/// Text views already in `target` are refilled rather than rebuilt, so a
/// streaming reply keeps its height between updates.
pub fn render(target: &gtk::Box, source: &str) {
    let mut renderer = Renderer::new(target.children());
    let options = Options::ENABLE_TABLES
        | Options::ENABLE_STRIKETHROUGH
        | Options::ENABLE_TASKLISTS
        | Options::ENABLE_MATH
        | Options::ENABLE_GFM;
    for event in Parser::new_ext(source, options) {
        renderer.event(event);
    }
    renderer.flush(None);
    renderer.marker_line();
    renderer.end_prose();
    for child in &renderer.old {
        if !renderer.out.contains(child) {
            target.remove(child);
        }
    }
    for (i, widget) in renderer.out.iter().enumerate() {
        if widget.parent().is_none() {
            target.add(widget);
        }
        target.reorder_child(widget, i as i32);
    }
    target.show_all();
}

/// A wrapping, selectable label for plain text such as user messages.
pub fn plain(text: &str, class: &str) -> gtk::Label {
    let label = text_label(class);
    label.set_markup(&spaced(&markup_escape_text(text)));
    label
}

/// A small icon button that copies `text`, named `name` for screen readers.
/// A check mark replaces the icon for a moment once it has copied.
pub fn copy_button(text: &str, name: &str) -> gtk::Button {
    let copy = crate::view::button("md-copy", &glyph(Icon::Copy));
    crate::view::name(&copy, name);
    copy.set_focus_on_click(false);
    let text = text.to_owned();
    let name = name.to_owned();
    // Counts clicks, so only the last one's timer puts the icon back.
    let clicks = std::rc::Rc::new(std::cell::Cell::new(0u32));
    copy.connect_clicked(move |button| {
        gtk::Clipboard::get(&gdk::SELECTION_CLIPBOARD).set_text(&text);
        show_glyph(button, Icon::Check);
        crate::view::name(button, "Copied");
        let click = clicks.get().wrapping_add(1);
        clicks.set(click);
        let (button, clicks, name) = (button.downgrade(), clicks.clone(), name.clone());
        glib::timeout_add_local_once(std::time::Duration::from_millis(1200), move || {
            if let Some(button) = button.upgrade()
                && clicks.get() == click
            {
                show_glyph(&button, Icon::Copy);
                crate::view::name(&button, &name);
            }
        });
    });
    copy
}

fn glyph(shape: Icon) -> gtk::DrawingArea {
    crate::icons::icon(shape, 15)
}

fn show_glyph(button: &gtk::Button, shape: Icon) {
    if let Some(child) = button.child() {
        button.remove(&child);
    }
    let glyph = glyph(shape);
    button.add(&glyph);
    glyph.show();
}

/// Opens up line spacing for easier reading, as chat apps do for prose.
fn spaced(markup: &str) -> String {
    format!("<span line_height=\"1.3\">{markup}</span>")
}

/// A run of inline text and the character tags it carries.
struct Span {
    text: String,
    tags: Vec<&'static str>,
    link: Option<String>,
}

impl Span {
    fn markup(&self) -> String {
        let mut open = String::new();
        let mut close = String::new();
        if let Some(url) = &self.link {
            open.push_str(&format!("<a href=\"{}\">", markup_escape_text(url)));
            close.insert_str(0, "</a>");
        }
        for tag in &self.tags {
            let (o, c) = match *tag {
                "code" => (CODE_OPEN, "</span>"),
                "mono" => (MONO_OPEN, "</span>"),
                "b" => ("<b>", "</b>"),
                "i" => ("<i>", "</i>"),
                "s" => ("<s>", "</s>"),
                "sup" => ("<sup>", "</sup>"),
                "sub" => ("<sub>", "</sub>"),
                _ => continue,
            };
            open.push_str(o);
            close.insert_str(0, c);
        }
        format!("{open}{}{close}", markup_escape_text(&self.text))
    }
}

struct Table {
    grid: gtk::Grid,
    align: Vec<Alignment>,
    row: i32,
    column: i32,
    head: bool,
}

struct Renderer {
    /// What `target` held before, whose text views may be refilled.
    old: Vec<gtk::Widget>,
    /// The widgets `target` will hold, in order.
    out: Vec<gtk::Widget>,
    /// The text view prose is being written into.
    prose: Option<gtk::TextBuffer>,
    spans: Vec<Span>,
    style: Vec<&'static str>,
    links: Vec<Option<String>>,
    /// The left edge of each open quote or list item's content.
    margins: Vec<i32>,
    /// Where each open quote draws its bar.
    quotes: Vec<i32>,
    lists: Vec<Option<u64>>,
    /// The marker of a list item whose first line isn't written yet, with
    /// the margin it hangs from and whether it is a task box.
    marker: Option<(String, i32, bool)>,
    code: Option<(String, String)>,
    heading: Option<HeadingLevel>,
    table: Option<Table>,
}

impl Renderer {
    fn new(old: Vec<gtk::Widget>) -> Self {
        Self {
            old,
            out: vec![],
            prose: None,
            spans: vec![],
            style: vec![],
            links: vec![],
            margins: vec![0],
            quotes: vec![],
            lists: vec![],
            marker: None,
            code: None,
            heading: None,
            table: None,
        }
    }

    fn margin(&self) -> i32 {
        *self.margins.last().unwrap()
    }

    fn inline(&mut self, text: &str) {
        self.push_span(text, &[]);
    }

    fn push_span(&mut self, text: &str, extra: &[&'static str]) {
        let mut tags = self.style.clone();
        tags.extend_from_slice(extra);
        let link = self.links.iter().rev().find_map(|l| l.clone());
        match self.spans.last_mut() {
            Some(last) if last.tags == tags && last.link == link => last.text.push_str(text),
            _ => self.spans.push(Span {
                text: text.to_owned(),
                tags,
                link,
            }),
        }
    }

    /// The buffer of the current prose run, starting one if needed: in the
    /// text view that held this position before, when there was one.
    fn buffer(&mut self) -> gtk::TextBuffer {
        if let Some(buffer) = &self.prose {
            return buffer.clone();
        }
        let view = self
            .old
            .get(self.out.len())
            .and_then(|w| w.downcast_ref::<gtk::TextView>())
            .filter(|v| v.style_context().has_class("md-text"))
            .cloned()
            .unwrap_or_else(prose_view);
        let buffer = view.buffer().unwrap();
        buffer.set_text("");
        self.out.push(view.upcast());
        self.prose = Some(buffer.clone());
        buffer
    }

    /// Closes the prose run, dropping the space after its last line.
    fn end_prose(&mut self) {
        let Some(buffer) = self.prose.take() else {
            return;
        };
        let mut end = buffer.end_iter();
        if end.backward_char() && end.char() == Some('\n') {
            buffer.delete(&mut end, &mut buffer.end_iter());
        }
        let mut last = buffer.end_iter();
        last.set_line_offset(0);
        buffer.remove_tag_by_name("gap", &last, &buffer.end_iter());
        if let Some(view) = self
            .out
            .last()
            .and_then(|w| w.downcast_ref::<gtk::TextView>())
        {
            tint(view);
        }
    }

    /// Adds a widget that isn't prose, such as a code block, at the
    /// current indent.
    fn widget(&mut self, widget: &impl IsA<gtk::Widget>) {
        self.flush(None);
        self.marker_line();
        self.end_prose();
        widget.set_margin_start(self.margin());
        self.out.push(widget.clone().upcast());
    }

    /// Tags that place a line: its margin, and the bars of open quotes.
    fn placement(&self, margin: i32) -> Vec<String> {
        let mut tags = vec![format!("m{margin}")];
        for x in &self.quotes {
            tags.push(format!("q{x}"));
        }
        if !self.quotes.is_empty() {
            tags.push("quote".into());
        }
        tags
    }

    /// Writes the pending inline text as one block: a paragraph, or a
    /// heading at `level`.
    fn flush(&mut self, level: Option<usize>) {
        let mut spans = std::mem::take(&mut self.spans);
        if spans.iter().all(|s| s.text.trim().is_empty()) {
            return;
        }
        if let Some(last) = spans.last_mut() {
            last.text.truncate(last.text.trim_end().len());
        }
        let mut rest = self.placement(self.margin());
        if let Some(level) = level {
            rest.push(format!("heading{level}"));
        }
        let mut first = rest.clone();
        if let Some((text, hang, task)) = self.marker.take() {
            first[0] = format!("hang{hang}");
            let tags = if task {
                vec!["marker", "task"]
            } else {
                vec!["marker"]
            };
            spans.insert(
                0,
                Span {
                    text: format!("{text}\t"),
                    tags,
                    link: None,
                },
            );
        }
        self.write(&spans, &first, &rest);
    }

    /// Writes a list item's marker on a line of its own, when the item
    /// opens with something other than text.
    fn marker_line(&mut self) {
        if self.marker.is_some() {
            self.spans.clear();
            self.inline("\u{200B}");
            self.flush(None);
        }
    }

    /// Inserts `spans` and a closing newline, applying `first` to the
    /// block's first line and `rest` to any lines after it.
    fn write(&mut self, spans: &[Span], first: &[String], rest: &[String]) {
        let buffer = self.buffer();
        let start = buffer.end_iter().offset();
        for span in spans {
            let from = buffer.end_iter().offset();
            buffer.insert(&mut buffer.end_iter(), &span.text);
            let (a, b) = (buffer.iter_at_offset(from), buffer.end_iter());
            for name in &span.tags {
                buffer.apply_tag(&tag(&buffer, name), &a, &b);
            }
            if let Some(url) = &span.link {
                buffer.apply_tag(&tag(&buffer, &format!("{LINK}{url}")), &a, &b);
            }
        }
        buffer.insert(&mut buffer.end_iter(), "\n");
        let begin = buffer.iter_at_offset(start);
        let mut second = begin;
        second.forward_line();
        for name in first {
            buffer.apply_tag(&tag(&buffer, name), &begin, &second);
        }
        for name in rest {
            buffer.apply_tag(&tag(&buffer, name), &second, &buffer.end_iter());
        }
        let mut last = buffer.end_iter();
        last.backward_char();
        last.set_line_offset(0);
        buffer.apply_tag(&tag(&buffer, "gap"), &last, &buffer.end_iter());
    }

    /// Turns the pending inline text into a table cell's label.
    fn cell(&mut self) -> gtk::Label {
        let spans = std::mem::take(&mut self.spans);
        let label = text_label("md-cell");
        let markup: String = spans.iter().map(Span::markup).collect();
        if !markup.trim().is_empty() {
            label.set_markup(&spaced(markup.trim_end()));
        }
        label
    }

    fn event(&mut self, event: Event) {
        if let Some((_, code)) = &mut self.code {
            match event {
                Event::Text(text) => return code.push_str(&text),
                Event::End(TagEnd::CodeBlock) => {}
                _ => return,
            }
        }
        match event {
            Event::Start(tag) => self.start(tag),
            Event::End(tag) => self.end(tag),
            Event::Text(text) => self.inline(&text),
            Event::Code(code) | Event::InlineMath(code) => {
                self.push_span(CODE_PAD, &["code"]);
                self.push_span(&code, &["code", "mono"]);
                self.push_span(CODE_PAD, &["code"]);
            }
            Event::DisplayMath(math) => self.widget(&code_block("math", &math)),
            Event::Html(html) | Event::InlineHtml(html) => {
                let tag = html.trim().to_ascii_lowercase();
                if matches!(tag.as_str(), "<br>" | "<br/>" | "<br />") {
                    self.inline("\n");
                } else {
                    self.inline(&html);
                }
            }
            Event::SoftBreak => self.inline(" "),
            Event::HardBreak => self.inline("\n"),
            Event::Rule => {
                self.flush(None);
                self.marker_line();
                let mut tags = self.placement(self.margin());
                tags.push("rule".into());
                // A space gives the line a character to hold its tags.
                let line = Span {
                    text: " ".into(),
                    tags: vec![],
                    link: None,
                };
                self.write(&[line], &tags, &tags);
            }
            Event::TaskListMarker(done) => {
                if let Some((text, _, task)) = &mut self.marker {
                    *text = (if done { "☑" } else { "☐" }).into();
                    *task = true;
                }
            }
            Event::FootnoteReference(name) => self.inline(&format!("[{name}]")),
        }
    }

    fn start(&mut self, tag: Tag) {
        match tag {
            Tag::Emphasis => self.style.push("i"),
            Tag::Strong => self.style.push("b"),
            Tag::Strikethrough => self.style.push("s"),
            Tag::Superscript => self.style.push("sup"),
            Tag::Subscript => self.style.push("sub"),
            Tag::Link { dest_url, .. } => self.link(&dest_url),
            Tag::Image { dest_url, .. } => {
                self.link(&dest_url);
                self.inline("🖼 ");
            }
            Tag::Paragraph | Tag::HtmlBlock | Tag::MetadataBlock(_) => self.flush(None),
            Tag::Heading { level, .. } => {
                self.flush(None);
                self.heading = Some(level);
            }
            Tag::CodeBlock(kind) => {
                self.flush(None);
                let lang = match kind {
                    CodeBlockKind::Fenced(info) => {
                        info.split_whitespace().next().unwrap_or("").to_owned()
                    }
                    CodeBlockKind::Indented => String::new(),
                };
                self.code = Some((lang, String::new()));
            }
            Tag::BlockQuote(_) => {
                self.flush(None);
                self.marker_line();
                let margin = self.margin();
                self.quotes.push(margin);
                self.margins.push(margin + QUOTE);
            }
            Tag::List(start) => {
                self.flush(None);
                self.marker_line();
                self.lists.push(start);
            }
            Tag::Item => {
                self.flush(None);
                self.marker_line();
                let text = match self.lists.last_mut() {
                    Some(Some(n)) => {
                        *n += 1;
                        format!("{}.", *n - 1)
                    }
                    _ => "•".into(),
                };
                let margin = self.margin();
                self.marker = Some((text, margin, false));
                self.margins.push(margin + MARKER);
            }
            Tag::Table(align) => {
                let grid = styled(gtk::Grid::new(), "md-table");
                self.widget(&grid);
                self.table = Some(Table {
                    grid,
                    align,
                    row: 0,
                    column: 0,
                    head: false,
                });
            }
            Tag::TableHead => {
                if let Some(t) = &mut self.table {
                    t.head = true;
                    t.column = 0;
                }
            }
            Tag::TableRow => {
                if let Some(t) = &mut self.table {
                    t.column = 0;
                }
            }
            Tag::TableCell => self.spans.clear(),
            Tag::FootnoteDefinition(name) => {
                self.flush(None);
                self.inline(&format!("[{name}] "));
            }
            Tag::DefinitionList | Tag::DefinitionListTitle | Tag::DefinitionListDefinition => {
                self.flush(None);
            }
        }
    }

    fn end(&mut self, tag: TagEnd) {
        match tag {
            TagEnd::Emphasis
            | TagEnd::Strong
            | TagEnd::Strikethrough
            | TagEnd::Superscript
            | TagEnd::Subscript => {
                self.style.pop();
            }
            TagEnd::Link | TagEnd::Image => {
                self.links.pop();
            }
            TagEnd::Heading(_) => {
                let level = self.heading.take().map_or(1, |l| l as usize).min(4);
                self.flush(Some(level));
            }
            TagEnd::CodeBlock => {
                if let Some((lang, code)) = self.code.take() {
                    self.widget(&code_block(&lang, &code));
                }
            }
            TagEnd::BlockQuote(_) => {
                self.flush(None);
                self.marker_line();
                self.quotes.pop();
                self.margins.pop();
            }
            TagEnd::List(_) => {
                self.flush(None);
                self.lists.pop();
            }
            TagEnd::Item => {
                self.flush(None);
                self.marker_line();
                self.margins.pop();
            }
            TagEnd::TableCell => {
                let label = self.cell();
                if let Some(t) = &mut self.table {
                    label.set_xalign(match t.align.get(t.column as usize) {
                        Some(Alignment::Center) => 0.5,
                        Some(Alignment::Right) => 1.,
                        _ => 0.,
                    });
                    label.set_max_width_chars(40);
                    // Short cells sit at the top of rows that a neighbour wraps.
                    label.set_yalign(0.);
                    if t.head {
                        label.style_context().add_class("md-head");
                    }
                    if t.row % 2 == 0 && !t.head {
                        label.style_context().add_class("md-even");
                    }
                    label.set_hexpand(true);
                    t.grid.attach(&label, t.column, t.row, 1, 1);
                    t.column += 1;
                }
            }
            TagEnd::TableHead => {
                if let Some(t) = &mut self.table {
                    t.head = false;
                    t.row += 1;
                }
            }
            TagEnd::TableRow => {
                if let Some(t) = &mut self.table {
                    t.row += 1;
                }
            }
            TagEnd::Table => self.table = None,
            _ => self.flush(None),
        }
    }

    fn link(&mut self, url: &str) {
        self.links.push(allowed(url).then(|| url.to_owned()));
    }
}

/// Only web and mail links open from chat text; anything else stays inert.
fn allowed(url: &str) -> bool {
    let lower = url.trim().to_ascii_lowercase();
    ["https://", "http://", "mailto:"]
        .iter()
        .any(|scheme| lower.starts_with(scheme))
}

fn open_link(widget: &impl IsA<gtk::Widget>, uri: &str) {
    if allowed(uri) {
        let window = widget.toplevel().and_downcast::<gtk::Window>();
        let _ = gtk::show_uri_on_window(window.as_ref(), uri, gtk::current_event_time());
    }
}

fn text_label(class: &str) -> gtk::Label {
    let label = styled(gtk::Label::new(None), class);
    label.set_xalign(0.);
    label.set_line_wrap(true);
    label.set_line_wrap_mode(pango::WrapMode::WordChar);
    label.set_selectable(true);
    label.set_max_width_chars(80);
    label.connect_activate_link(|label, uri| {
        open_link(label, uri);
        glib::Propagation::Stop
    });
    label
}

/// The buffer's tag called `name`, made on first use. Names that carry a
/// number, such as `m24`, set that many pixels.
fn tag(buffer: &gtk::TextBuffer, name: &str) -> gtk::TextTag {
    let table = buffer.tag_table().unwrap();
    if let Some(tag) = table.lookup(name) {
        return tag;
    }
    let tag = gtk::TextTag::new(Some(name));
    let px = |prefix: &str| {
        name.strip_prefix(prefix)
            .and_then(|n| n.parse::<i32>().ok())
    };
    match name {
        "b" => tag.set_weight(700),
        "i" => tag.set_style(pango::Style::Italic),
        "s" => tag.set_strikethrough(true),
        "sup" | "sub" => {
            tag.set_scale(0.8);
            tag.set_rise((if name == "sup" { 4 } else { -2 }) * pango::SCALE);
        }
        "code" => {
            tag.set_scale(0.9);
            tag.set_background_rgba(Some(&gdk::RGBA::new(0.541, 0.541, 0.604, 0.16)));
        }
        "mono" => tag.set_family(Some("JetBrains Mono, monospace")),
        "gap" => tag.set_pixels_below_lines(LEADING + GAP),
        _ if name.starts_with("heading") => tag.set_weight(700),
        _ if name.starts_with(LINK) => tag.set_underline(pango::Underline::Single),
        _ => {
            if let Some(margin) = px("m") {
                tag.set_left_margin(margin);
            } else if let Some(margin) = px("hang") {
                // The marker sits at the margin; a tab carries the text, and
                // any wrapped lines, to the column after it.
                tag.set_left_margin(margin);
                tag.set_indent(-MARKER);
                let mut tabs = pango::TabArray::new(1, true);
                tabs.set_tab(0, pango::TabAlign::Left, MARKER);
                tag.set_tabs(Some(&tabs));
            }
        }
    }
    table.add(&tag);
    tag
}

/// A read-only text view for one run of prose.
fn prose_view() -> gtk::TextView {
    let view = styled(gtk::TextView::new(), "md-text");
    view.set_editable(false);
    view.set_cursor_visible(false);
    view.set_accepts_tab(false);
    view.set_wrap_mode(gtk::WrapMode::WordChar);
    view.set_pixels_inside_wrap(LEADING);
    view.set_pixels_below_lines(LEADING);
    let buffer = view.buffer().unwrap();
    for name in STATIC_TAGS {
        tag(&buffer, name);
    }
    view.connect_style_updated(tint);
    view.connect_local("draw", true, |values| {
        if let (Ok(view), Ok(cr)) = (
            values[0].get::<gtk::TextView>(),
            values[1].get::<gtk::cairo::Context>(),
        ) {
            decorate(&view, &cr);
        }
        Some(false.to_value())
    });
    view.connect_button_release_event(|view, event| {
        let selected = view.buffer().is_some_and(|b| b.has_selection());
        if event.button() == 1
            && !selected
            && let Some(url) = link_at(view, event.window().as_ref(), event.position())
        {
            open_link(view, &url);
        }
        glib::Propagation::Proceed
    });
    view.connect_motion_notify_event(|view, event| {
        let over = link_at(view, event.window().as_ref(), event.position()).is_some();
        if let Some(window) = TextViewExt::window(view, TextWindowType::Text) {
            let name = if over { "pointer" } else { "text" };
            window.set_cursor(gdk::Cursor::from_name(&window.display(), name).as_ref());
        }
        glib::Propagation::Proceed
    });
    view
}

/// The URL of the link under a pointer at `position` in `window`.
fn link_at(
    view: &gtk::TextView,
    window: Option<&gdk::Window>,
    (x, y): (f64, f64),
) -> Option<String> {
    if view.window_type(window?) != TextWindowType::Text {
        return None;
    }
    let (bx, by) = view.window_to_buffer_coords(TextWindowType::Text, x as i32, y as i32);
    let iter = view.iter_at_location(bx, by)?;
    let area = view.iter_location(&iter);
    if bx < area.x() || bx >= area.x() + area.width().max(1) {
        return None;
    }
    iter.tags()
        .iter()
        .find_map(|t| Some(t.name()?.strip_prefix(LINK)?.to_owned()))
}

/// Gives the tags that follow the theme their colors from it. Headings in
/// a thinking chain stay the size of its text, as they did as labels.
fn tint(view: &gtk::TextView) {
    let Some(table) = view.buffer().and_then(|b| b.tag_table()) else {
        return;
    };
    let style = view.style_context();
    let color = |name| style.lookup_color(name);
    let flat = std::iter::successors(view.parent(), |w| w.parent())
        .any(|w| w.style_context().has_class("chain-steps"));
    table.foreach(|tag| {
        let Some(name) = tag.name() else { return };
        let themed = match name.as_str() {
            "quote" => color("ryn_subtitle"),
            "marker" => color("ryn_muted"),
            "task" => color("ryn_link"),
            n if n.starts_with(LINK) => color("ryn_link"),
            n => {
                if let Some(level) = n.strip_prefix("heading") {
                    let scale = match level {
                        _ if flat => 1.,
                        "1" => 1.4,
                        "2" => 1.2,
                        "3" => 1.07,
                        _ => 1.,
                    };
                    tag.set_scale(scale);
                }
                None
            }
        };
        if themed.is_some() {
            tag.set_foreground_rgba(themed.as_ref());
        }
    });
}

/// Draws what a text view can't: quote bars and horizontal rules.
fn decorate(view: &gtk::TextView, cr: &gtk::cairo::Context) {
    let Some(buffer) = view.buffer() else { return };
    let style = view.style_context();
    let mut marks = vec![];
    buffer.tag_table().unwrap().foreach(|tag| {
        let Some(name) = tag.name() else { return };
        if name == "rule" {
            marks.push((tag.clone(), None));
        } else if let Some(x) = name.strip_prefix('q').and_then(|n| n.parse::<i32>().ok()) {
            marks.push((tag.clone(), Some(x)));
        }
    });
    let width = f64::from(view.allocated_width());
    let gap = tag(&buffer, "gap");
    for (mark, bar) in marks {
        let color = style
            .lookup_color(if bar.is_some() {
                "ryn_card_edge"
            } else {
                "ryn_divider"
            })
            .unwrap_or_else(|| gdk::RGBA::new(0.5, 0.5, 0.5, 0.4));
        cr.set_source_rgba(color.red(), color.green(), color.blue(), color.alpha());
        for (start, end) in ranges(&buffer, &mark) {
            let mut last = end;
            if last.offset() > start.offset() {
                last.backward_char();
            }
            let (top, _) = view.line_yrange(&start);
            let (bottom, height) = view.line_yrange(&last);
            let below = if last.has_tag(&gap) {
                LEADING + GAP
            } else {
                LEADING
            };
            match bar {
                Some(x) => {
                    let (x, y) = view.buffer_to_window_coords(TextWindowType::Widget, x, top);
                    let h = bottom + height - below - top;
                    cr.rectangle(f64::from(x), f64::from(y), BAR, f64::from(h));
                }
                None => {
                    let margin = start
                        .tags()
                        .iter()
                        .find_map(|t| t.name()?.strip_prefix('m')?.parse::<i32>().ok());
                    let mid = top + (height - below) / 2;
                    let (x, y) = view.buffer_to_window_coords(
                        TextWindowType::Widget,
                        margin.unwrap_or(0),
                        mid,
                    );
                    cr.rectangle(f64::from(x), f64::from(y), width - f64::from(x), 1.);
                }
            }
            let _ = cr.fill();
        }
    }
}

/// The stretches of `buffer` that `tag` covers.
fn ranges(buffer: &gtk::TextBuffer, tag: &gtk::TextTag) -> Vec<(gtk::TextIter, gtk::TextIter)> {
    let mut out = vec![];
    let mut iter = buffer.start_iter();
    if !iter.starts_tag(Some(tag)) && !iter.forward_to_tag_toggle(Some(tag)) {
        return out;
    }
    loop {
        let start = iter;
        iter.forward_to_tag_toggle(Some(tag));
        out.push((start, iter));
        if !iter.forward_to_tag_toggle(Some(tag)) {
            return out;
        }
    }
}

/// Lets wide content scroll sideways while vertical wheel events still
/// scroll the transcript around it.
fn scroller(child: &impl IsA<gtk::Widget>) -> gtk::ScrolledWindow {
    let scroll = gtk::ScrolledWindow::new(gtk::Adjustment::NONE, gtk::Adjustment::NONE);
    scroll.set_policy(gtk::PolicyType::Automatic, gtk::PolicyType::Never);
    scroll.set_propagate_natural_width(true);
    scroll.add(child);
    scroll.connect_scroll_event(|scroll, event| {
        let (dx, dy) = event.delta();
        let sideways = event.state().contains(gdk::ModifierType::SHIFT_MASK)
            || matches!(
                event.direction(),
                gdk::ScrollDirection::Left | gdk::ScrollDirection::Right
            )
            || dx.abs() > dy.abs();
        if sideways {
            return glib::Propagation::Proceed;
        }
        if let Some(outer) = scroll
            .parent()
            .and_then(|p| p.ancestor(gtk::ScrolledWindow::static_type()))
        {
            outer.event(event);
        }
        glib::Propagation::Stop
    });
    scroll
}

fn code_block(lang: &str, code: &str) -> gtk::Box {
    let frame = styled(gtk::Box::new(Vertical, 0), "md-code");
    let header = styled(gtk::Box::new(Horizontal, 6), "md-code-header");
    header.pack_start(
        &crate::view::label(if lang.is_empty() { "text" } else { lang }, "md-code-lang"),
        true,
        true,
        0,
    );
    let code = code.trim_end_matches('\n');
    header.pack_end(&copy_button(code, "Copy code"), false, false, 0);
    frame.add(&header);
    let body = styled(gtk::Label::new(Some(code)), "md-code-text");
    body.set_xalign(0.);
    body.set_selectable(true);
    frame.add(&scroller(&body));
    frame
}

#[cfg(test)]
pub mod tests {
    use super::*;

    fn labels(widget: &gtk::Widget, out: &mut Vec<gtk::Label>) {
        if let Some(label) = widget.downcast_ref::<gtk::Label>() {
            out.push(label.clone());
        } else if let Some(c) = widget.downcast_ref::<gtk::Container>() {
            c.children().iter().for_each(|child| labels(child, out));
        }
    }

    fn classes(widget: &gtk::Widget, class: &str) -> usize {
        let own = widget.style_context().has_class(class) as usize;
        own + widget.downcast_ref::<gtk::Container>().map_or(0, |c| {
            c.children().iter().map(|child| classes(child, class)).sum()
        })
    }

    pub fn with_class(widget: &gtk::Widget, class: &str) -> Option<gtk::Widget> {
        if widget.style_context().has_class(class) {
            return Some(widget.clone());
        }
        widget
            .downcast_ref::<gtk::Container>()?
            .children()
            .iter()
            .find_map(|child| with_class(child, class))
    }

    fn text(buffer: &gtk::TextBuffer) -> String {
        buffer
            .text(&buffer.start_iter(), &buffer.end_iter(), true)
            .unwrap()
            .to_string()
    }

    /// The names of the tags on the first character of `needle`.
    fn tags_at(buffer: &gtk::TextBuffer, needle: &str) -> Vec<String> {
        let at = text(buffer).find(needle).unwrap();
        let offset = text(buffer)[..at].chars().count() as i32;
        buffer
            .iter_at_offset(offset)
            .tags()
            .iter()
            .filter_map(|t| t.name().map(|n| n.to_string()))
            .collect()
    }

    fn views(root: &gtk::Box) -> Vec<gtk::TextView> {
        root.children()
            .into_iter()
            .filter_map(|w| w.downcast::<gtk::TextView>().ok())
            .collect()
    }

    /// Called from the GUI test, which owns GTK's one initialized thread.
    pub fn renders_markdown_blocks_as_widgets() {
        let root = gtk::Box::new(Vertical, 0);
        let source = "# Title\n\nHey **VibePOS** and `code` with [docs](https://example.com) \
            and [bad](file:///etc/passwd)\n\n- one\n- [x] done\n  1. nested\n\n> quoted\n\n\
            ```rust\nfn main() {}\n```\n\n| a | b |\n|---|--:|\n| 1 | 2 |\n\n---\n";
        render(&root, source);

        // Everything before the code block is one selectable run of text.
        let prose = views(&root);
        assert_eq!(prose.len(), 2);
        let buffer = prose[0].buffer().unwrap();
        assert_eq!(
            text(&buffer),
            "Title\nHey VibePOS and \u{202F}code\u{202F} with docs and bad\n\
             •\tone\n☑\tdone\n1.\tnested\nquoted"
        );
        assert!(tags_at(&buffer, "Title").contains(&"heading1".into()));
        assert!(tags_at(&buffer, "VibePOS").contains(&"b".into()));
        assert!(tags_at(&buffer, "code").contains(&"mono".into()));
        assert!(tags_at(&buffer, "docs").contains(&format!("{LINK}https://example.com")));
        assert!(!tags_at(&buffer, "bad").iter().any(|t| t.starts_with(LINK)));
        assert!(tags_at(&buffer, "☑").contains(&"task".into()));
        assert!(tags_at(&buffer, "•").contains(&"hang0".into()));
        assert!(tags_at(&buffer, "1.").contains(&format!("hang{MARKER}")));
        assert!(tags_at(&buffer, "quoted").contains(&"q0".into()));
        // The rule after the table opens a second run.
        let rule = prose[1].buffer().unwrap();
        assert_eq!(text(&rule), " ");
        assert!(
            rule.start_iter()
                .tags()
                .iter()
                .any(|t| t.name().as_deref() == Some("rule"))
        );

        let mut found = vec![];
        labels(root.upcast_ref(), &mut found);
        let shown: Vec<_> = found.iter().map(|l| l.text().to_string()).collect();
        for expected in ["fn main() {}", "rust", "a", "2"] {
            assert!(
                shown.iter().any(|t| t == expected),
                "missing {expected}: {shown:?}"
            );
        }
        let widget = root.upcast_ref();
        // The code block's copy button is an icon, named for screen readers.
        assert!(!shown.iter().any(|t| t == "Copy"));
        assert_eq!(classes(widget, "md-copy"), 1);
        let copy = with_class(widget, "md-copy")
            .and_downcast::<gtk::Button>()
            .unwrap();
        let name = |b: &gtk::Button| b.accessible().unwrap().name().unwrap().to_string();
        assert_eq!(name(&copy), "Copy code");
        assert!(copy.child().unwrap().is::<gtk::DrawingArea>());
        copy.emit_clicked();
        assert_eq!(name(&copy), "Copied");
        assert_eq!(classes(widget, "md-code"), 1);
        assert_eq!(classes(widget, "md-table"), 1);
        assert_eq!(classes(widget, "md-cell"), 4);

        // A re-render refills the view already there instead of replacing it.
        render(&root, "plain");
        let after = views(&root);
        assert_eq!(after, prose[..1]);
        assert_eq!(text(&after[0].buffer().unwrap()), "plain");
        assert_eq!(root.children().len(), 1);
    }
}
