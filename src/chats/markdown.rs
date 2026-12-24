//! Renders chat markdown into native GTK widgets.
use crate::view::styled;
use gtk::{
    Orientation::{Horizontal, Vertical},
    glib::{self, markup_escape_text},
    pango,
    prelude::*,
};
use pulldown_cmark::{Alignment, CodeBlockKind, Event, HeadingLevel, Options, Parser, Tag, TagEnd};

/// Pango can't pad a span, so narrow no-break spaces in the body font sit
/// inside the shaded background to give inline code room on either side.
const CODE_OPEN: &str = concat!(
    r##"<span size="90%" background="#8a8a9a" bgalpha="16%">"##,
    "\u{202F}",
    r#"<span font_family="JetBrains Mono, monospace">"#,
);
const CODE_CLOSE: &str = "</span>\u{202F}</span>";

/// Replaces the contents of `target` with widgets rendered from `source`.
pub fn render(target: &gtk::Box, source: &str) {
    for child in target.children() {
        target.remove(&child);
    }
    let mut renderer = Renderer::new(target);
    let options = Options::ENABLE_TABLES
        | Options::ENABLE_STRIKETHROUGH
        | Options::ENABLE_TASKLISTS
        | Options::ENABLE_MATH
        | Options::ENABLE_GFM;
    for event in Parser::new_ext(source, options) {
        renderer.event(event);
    }
    renderer.flush("md-paragraph");
    target.show_all();
}

/// A wrapping, selectable label for plain text such as user messages.
pub fn plain(text: &str, class: &str) -> gtk::Label {
    let label = text_label(class);
    label.set_markup(&spaced(&markup_escape_text(text)));
    label
}

/// Opens up line spacing for easier reading, as chat apps do for prose.
fn spaced(markup: &str) -> String {
    format!("<span line_height=\"1.3\">{markup}</span>")
}

struct Table {
    grid: gtk::Grid,
    align: Vec<Alignment>,
    row: i32,
    column: i32,
    head: bool,
}

struct Renderer {
    blocks: Vec<gtk::Box>,
    markup: String,
    text: String,
    lists: Vec<Option<u64>>,
    markers: Vec<gtk::Label>,
    links: Vec<bool>,
    code: Option<(String, String)>,
    heading: Option<HeadingLevel>,
    table: Option<Table>,
}

impl Renderer {
    fn new(root: &gtk::Box) -> Self {
        Self {
            blocks: vec![root.clone()],
            markup: String::new(),
            text: String::new(),
            lists: vec![],
            markers: vec![],
            links: vec![],
            code: None,
            heading: None,
            table: None,
        }
    }

    fn block(&self) -> &gtk::Box {
        self.blocks.last().unwrap()
    }

    fn push(&mut self, class: &str) -> gtk::Box {
        let block = styled(gtk::Box::new(Vertical, 8), class);
        self.block().add(&block);
        self.blocks.push(block.clone());
        block
    }

    fn pop(&mut self) {
        if self.blocks.len() > 1 {
            self.blocks.pop();
        }
    }

    fn inline(&mut self, text: &str) {
        self.text.push_str(text);
        self.markup.push_str(&markup_escape_text(text));
    }

    fn tag(&mut self, markup: &str) {
        self.markup.push_str(markup);
    }

    /// Turns the pending inline text into a label in the current block.
    fn flush(&mut self, class: &str) -> Option<gtk::Label> {
        let markup = std::mem::take(&mut self.markup);
        if std::mem::take(&mut self.text).trim().is_empty() {
            return None;
        }
        let label = text_label(class);
        label.set_markup(&spaced(markup.trim_end()));
        if self.table.is_none() {
            self.block().add(&label);
        }
        Some(label)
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
                self.text.push_str(&code);
                self.tag(CODE_OPEN);
                self.markup.push_str(&markup_escape_text(&code));
                self.tag(CODE_CLOSE);
            }
            Event::DisplayMath(math) => {
                self.flush("md-paragraph");
                self.block().add(&code_block("math", &math));
            }
            Event::Html(html) | Event::InlineHtml(html) => {
                let tag = html.trim().to_ascii_lowercase();
                if matches!(tag.as_str(), "<br>" | "<br/>" | "<br />") {
                    self.tag("\n");
                } else {
                    self.inline(&html);
                }
            }
            Event::SoftBreak => self.inline(" "),
            Event::HardBreak => self.tag("\n"),
            Event::Rule => {
                self.flush("md-paragraph");
                self.block()
                    .add(&styled(gtk::Separator::new(Horizontal), "md-rule"));
            }
            Event::TaskListMarker(done) => {
                if let Some(marker) = self.markers.last() {
                    marker.set_markup(&spaced(if done { "☑" } else { "☐" }));
                    marker.style_context().add_class("md-task");
                }
            }
            Event::FootnoteReference(name) => self.inline(&format!("[{name}]")),
        }
    }

    fn start(&mut self, tag: Tag) {
        match tag {
            Tag::Emphasis => self.tag("<i>"),
            Tag::Strong => self.tag("<b>"),
            Tag::Strikethrough => self.tag("<s>"),
            Tag::Superscript => self.tag("<sup>"),
            Tag::Subscript => self.tag("<sub>"),
            Tag::Link { dest_url, .. } => self.link(&dest_url),
            Tag::Image { dest_url, .. } => {
                self.link(&dest_url);
                self.inline("🖼 ");
            }
            Tag::Paragraph | Tag::HtmlBlock | Tag::MetadataBlock(_) => {
                self.flush("md-paragraph");
            }
            Tag::Heading { level, .. } => {
                self.flush("md-paragraph");
                self.heading = Some(level);
            }
            Tag::CodeBlock(kind) => {
                self.flush("md-paragraph");
                let lang = match kind {
                    CodeBlockKind::Fenced(info) => {
                        info.split_whitespace().next().unwrap_or("").to_owned()
                    }
                    CodeBlockKind::Indented => String::new(),
                };
                self.code = Some((lang, String::new()));
            }
            Tag::BlockQuote(_) => {
                self.flush("md-paragraph");
                self.push("md-quote");
            }
            Tag::List(start) => {
                self.flush("md-paragraph");
                self.push("md-list");
                self.lists.push(start);
            }
            Tag::Item => {
                self.flush("md-paragraph");
                let marker_text = match self.lists.last_mut() {
                    Some(Some(n)) => {
                        *n += 1;
                        format!("{}.", *n - 1)
                    }
                    _ => "•".into(),
                };
                let row = styled(gtk::Box::new(Horizontal, 8), "md-item");
                let marker = styled(gtk::Label::new(None), "md-marker");
                marker.set_markup(&spaced(&marker_text));
                marker.set_valign(gtk::Align::Start);
                marker.set_yalign(0.);
                row.add(&marker);
                let content = gtk::Box::new(Vertical, 6);
                row.pack_start(&content, true, true, 0);
                self.block().add(&row);
                self.blocks.push(content);
                self.markers.push(marker);
            }
            Tag::Table(align) => {
                self.flush("md-paragraph");
                let grid = styled(gtk::Grid::new(), "md-table");
                self.block().add(&grid);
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
            Tag::TableCell => {
                self.markup.clear();
                self.text.clear();
            }
            Tag::FootnoteDefinition(name) => {
                self.flush("md-paragraph");
                self.inline(&format!("[{name}] "));
            }
            Tag::DefinitionList | Tag::DefinitionListTitle | Tag::DefinitionListDefinition => {
                self.flush("md-paragraph");
            }
        }
    }

    fn end(&mut self, tag: TagEnd) {
        match tag {
            TagEnd::Emphasis => self.tag("</i>"),
            TagEnd::Strong => self.tag("</b>"),
            TagEnd::Strikethrough => self.tag("</s>"),
            TagEnd::Superscript => self.tag("</sup>"),
            TagEnd::Subscript => self.tag("</sub>"),
            TagEnd::Link | TagEnd::Image => {
                if self.links.pop() == Some(true) {
                    self.tag("</a>");
                }
            }
            TagEnd::Heading(_) => {
                let level = self.heading.take().map_or(1, |l| l as usize).min(4);
                self.flush(&format!("md-h{level}"));
            }
            TagEnd::CodeBlock => {
                if let Some((lang, code)) = self.code.take() {
                    self.block().add(&code_block(&lang, &code));
                }
            }
            TagEnd::BlockQuote(_) => {
                self.flush("md-paragraph");
                self.pop();
            }
            TagEnd::List(_) => {
                self.flush("md-paragraph");
                self.lists.pop();
                self.pop();
            }
            TagEnd::Item => {
                self.flush("md-paragraph");
                self.markers.pop();
                self.pop();
            }
            TagEnd::TableCell => {
                let label = self
                    .flush("md-cell")
                    .unwrap_or_else(|| text_label("md-cell"));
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
            _ => {
                self.flush("md-paragraph");
            }
        }
    }

    fn link(&mut self, url: &str) {
        let safe = allowed(url);
        if safe {
            self.tag(&format!("<a href=\"{}\">", markup_escape_text(url)));
        }
        self.links.push(safe);
    }
}

/// Only web and mail links open from chat text; anything else stays inert.
fn allowed(url: &str) -> bool {
    let lower = url.trim().to_ascii_lowercase();
    ["https://", "http://", "mailto:"]
        .iter()
        .any(|scheme| lower.starts_with(scheme))
}

fn text_label(class: &str) -> gtk::Label {
    let label = styled(gtk::Label::new(None), class);
    label.set_xalign(0.);
    label.set_line_wrap(true);
    label.set_line_wrap_mode(pango::WrapMode::WordChar);
    label.set_selectable(true);
    label.set_max_width_chars(80);
    label.connect_activate_link(|label, uri| {
        if allowed(uri) {
            let window = label.toplevel().and_downcast::<gtk::Window>();
            let _ = gtk::show_uri_on_window(window.as_ref(), uri, gtk::current_event_time());
        }
        glib::Propagation::Stop
    });
    label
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
        let sideways = event.state().contains(gtk::gdk::ModifierType::SHIFT_MASK)
            || matches!(
                event.direction(),
                gtk::gdk::ScrollDirection::Left | gtk::gdk::ScrollDirection::Right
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
    let copy = styled(gtk::Button::with_label("Copy"), "md-copy");
    copy.set_focus_on_click(false);
    let text = code.trim_end_matches('\n').to_owned();
    copy.connect_clicked(move |button| {
        gtk::Clipboard::get(&gtk::gdk::SELECTION_CLIPBOARD).set_text(&text);
        button.set_label("Copied");
        let button = button.downgrade();
        glib::timeout_add_local_once(std::time::Duration::from_millis(1200), move || {
            if let Some(button) = button.upgrade() {
                button.set_label("Copy");
            }
        });
    });
    header.pack_end(&copy, false, false, 0);
    frame.add(&header);
    let body = styled(
        gtk::Label::new(Some(code.trim_end_matches('\n'))),
        "md-code-text",
    );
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

    /// Called from the GUI test, which owns GTK's one initialized thread.
    pub fn renders_markdown_blocks_as_widgets() {
        let root = gtk::Box::new(Vertical, 0);
        let source = "# Title\n\nHey **VibePOS** and `code` with [docs](https://example.com) \
            and [bad](file:///etc/passwd)\n\n- one\n- [x] done\n  1. nested\n\n> quoted\n\n\
            ```rust\nfn main() {}\n```\n\n| a | b |\n|---|--:|\n| 1 | 2 |\n\n---\n";
        render(&root, source);
        let mut found = vec![];
        labels(root.upcast_ref(), &mut found);
        let text: Vec<_> = found.iter().map(|l| l.text().to_string()).collect();
        let body = found.iter().find(|l| l.text().starts_with("Hey")).unwrap();
        assert_eq!(
            body.text(),
            "Hey VibePOS and \u{202F}code\u{202F} with docs and bad"
        );
        let markup = body.label();
        assert!(markup.contains("<b>VibePOS</b>"));
        assert!(markup.contains("href=\"https://example.com\""));
        assert!(!markup.contains("file://"));
        for expected in [
            "Title",
            "•",
            "☑",
            "1.",
            "nested",
            "quoted",
            "fn main() {}",
            "rust",
            "Copy",
            "a",
            "2",
        ] {
            assert!(
                text.iter().any(|t| t == expected),
                "missing {expected}: {text:?}"
            );
        }
        let root = root.upcast_ref();
        assert_eq!(classes(root, "md-h1"), 1);
        assert_eq!(classes(root, "md-code"), 1);
        assert_eq!(classes(root, "md-quote"), 1);
        assert_eq!(classes(root, "md-table"), 1);
        assert_eq!(classes(root, "md-cell"), 4);
        assert_eq!(classes(root, "md-rule"), 1);
        render(&root.clone().downcast::<gtk::Box>().unwrap(), "plain");
        assert_eq!(classes(root, "md-paragraph"), 1);
    }
}
