mod data;

use crate::view::Describe;
use crate::{
    display_path,
    icons::{Icon, icon},
    view::{button, clipped, label, styled, tool},
};
use data::{PAGE_SIZE, Page, Table};
use gtk::{
    Box, Button, Label,
    Orientation::{Horizontal, Vertical},
    gio,
    glib::{self, clone},
    prelude::*,
};
use std::{
    cell::{Cell, RefCell},
    path::{Path, PathBuf},
    rc::Rc,
};

pub struct Explorer {
    pub page: Box,
    path: PathBuf,
    tables: [gtk::RadioButton; 2],
    search: gtk::Entry,
    grid: gtk::Stack,
    schema: Button,
    views: gtk::Stack,
    tree: gtk::TreeView,
    notice: Label,
    previous: Button,
    next: Button,
    range: Label,
    inspect: Button,
    result: RefCell<Option<Page>>,
    request: Cell<u64>,
}

fn action(text: &str) -> Button {
    button("db-action", &Label::new(Some(text)))
}

fn value(text: &str) -> Label {
    let field = label(text, "db-value");
    field.set_max_width_chars(1);
    field.set_line_wrap(true);
    field.set_line_wrap_mode(gtk::pango::WrapMode::WordChar);
    field.set_selectable(true);
    field.set_hexpand(true);
    field
}

fn preview(column: &str, text: &str) -> String {
    if matches!(column, "created_at" | "updated_at")
        && let Ok(seconds) = text.parse()
        && let Ok(date) = glib::DateTime::from_unix_local(seconds)
        && let Ok(display) = date.format("%Y-%m-%d %H:%M")
    {
        return display.to_string();
    }
    text.chars()
        .take(180)
        .collect::<String>()
        .replace(['\r', '\n', '\t'], " ")
}

fn stack() -> gtk::Stack {
    let stack = crate::transitions::stack();
    stack.set_homogeneous(false);
    stack
}

impl Explorer {
    pub fn new(data: &Path) -> Rc<Self> {
        let path = data.join("ryn.db");
        let page = styled(Box::new(Vertical, 14), "settings-page");
        let header = Box::new(Horizontal, 10);
        header.add(&label("ryn.db", "profile-name"));
        let location = clipped(&display_path(&path), "detail");
        location.set_selectable(true);
        location.set_can_focus(false);
        location.describe(path.to_str());
        header.pack_start(&location, true, true, 0);
        header.add(&label("Read only", "db-badge"));
        let refresh = tool(Icon::Refresh, "Refresh database");
        header.add(&refresh);
        page.add(&header);

        let views = stack();
        page.pack_start(&views, true, true, 0);
        let browser = Box::new(Vertical, 12);
        views.add_named(&browser, "browser");
        let toolbar = Box::new(Horizontal, 10);
        let group = styled(Box::new(Horizontal, 2), "db-tables");
        let tables = [Table::Chats, Table::Messages].map(|table| {
            let tab = gtk::RadioButton::with_label(table.name());
            tab.set_mode(false);
            group.add(&tab);
            tab
        });
        tables[1].join_group(Some(&tables[0]));
        toolbar.add(&group);
        let filter = styled(Box::new(Horizontal, 6), "db-search");
        filter.add(&icon(Icon::Search, 16));
        let search = gtk::Entry::new();
        search.set_placeholder_text(Some("Search all columns"));
        filter.pack_start(&search, true, true, 0);
        let clear = tool(Icon::Close, "Clear search");
        clear.show_all();
        clear.set_no_show_all(true);
        clear.hide();
        clear.connect_clicked(clone!(@weak search => move |_| {
            search.set_text("");
            search.grab_focus();
        }));
        filter.add(&clear);
        toolbar.pack_start(&filter, true, true, 0);
        let schema = action("Schema");
        toolbar.add(&schema);
        browser.add(&toolbar);

        let grid = stack();
        let scroll = styled(
            gtk::ScrolledWindow::new(gtk::Adjustment::NONE, gtk::Adjustment::NONE),
            "db-grid",
        );
        let tree = gtk::TreeView::new();
        tree.set_enable_search(false);
        tree.set_headers_clickable(false);
        scroll.add(&tree);
        grid.add_named(&scroll, "rows");
        let notice = label("", "muted");
        notice.set_xalign(0.5);
        notice.set_line_wrap(true);
        notice.set_max_width_chars(50);
        grid.add_named(&notice, "notice");
        grid.add_named(&crate::transitions::busy("Loading…"), "loading");
        browser.pack_start(&grid, true, true, 0);

        let footer = Box::new(Horizontal, 8);
        let previous = action("Previous");
        let next = action("Next");
        let range = label("", "muted");
        let inspect = action("Inspect row  →");
        footer.add(&previous);
        footer.add(&next);
        footer.pack_start(&range, true, true, 6);
        footer.add(&inspect);
        browser.add(&footer);
        let explorer = Rc::new(Self {
            page,
            path,
            tables,
            search,
            schema,
            views,
            tree,
            grid,
            notice,
            previous,
            next,
            range,
            inspect,
            result: RefCell::new(None),
            request: Cell::new(0),
        });
        Self::connect(&explorer, &refresh, &clear);
        explorer
    }

    fn connect(explorer: &Rc<Self>, refresh: &Button, clear: &Button) {
        refresh.connect_clicked(clone!(@weak explorer => move |_| explorer.refresh()));
        for tab in &explorer.tables {
            tab.connect_toggled(clone!(@weak explorer => move |tab| {
                if tab.is_active() {
                    explorer.search.set_text("");
                    explorer.load(0);
                }
            }));
        }
        explorer.search.connect_changed(clone!(@weak explorer, @weak clear => move |entry| {
            clear.set_visible(!entry.text().is_empty());
            let id = explorer.request.get() + 1;
            explorer.request.set(id);
            glib::timeout_add_local_once(std::time::Duration::from_millis(180), clone!(@weak explorer => move || {
                if explorer.request.get() == id {
                    explorer.load(0);
                }
            }));
        }));
        explorer.previous.connect_clicked(clone!(@weak explorer => move |_| explorer.load(explorer.offset().saturating_sub(PAGE_SIZE))));
        explorer.next.connect_clicked(
            clone!(@weak explorer => move |_| explorer.load(explorer.offset() + PAGE_SIZE)),
        );
        explorer
            .tree
            .selection()
            .connect_changed(clone!(@weak explorer => move |selection| {
                explorer.inspect.set_sensitive(selection.selected().is_some());
            }));
        explorer.tree.connect_row_activated(
            clone!(@weak explorer => move |_, path, _| explorer.inspect_row(path)),
        );
        explorer
            .inspect
            .connect_clicked(clone!(@weak explorer => move |_| {
                if let Some(path) = explorer.tree.selection().selected_rows().0.first() {
                    explorer.inspect_row(path);
                }
            }));
        explorer
            .schema
            .connect_clicked(clone!(@weak explorer => move |_| {
                if let Some(page) = explorer.result.borrow().as_ref() {
                    let sql = page.schema.lines().map(|line| line.strip_prefix("        ").unwrap_or(line)).collect::<Vec<_>>().join("\n");
                    explorer.detail("Table schema", &value(&sql), None);
                }
            }));
    }

    fn table(&self) -> Table {
        if self.tables[0].is_active() {
            Table::Chats
        } else {
            Table::Messages
        }
    }

    fn offset(&self) -> usize {
        self.result.borrow().as_ref().map_or(0, |page| page.offset)
    }

    pub fn refresh(self: &Rc<Self>) {
        self.load(self.offset());
    }

    fn load(self: &Rc<Self>, offset: usize) {
        self.views.set_visible_child_name("browser");
        let request = self.request.get() + 1;
        self.request.set(request);
        let path = self.path.clone();
        let table = self.table();
        let query = self.search.text().to_string();
        self.previous.set_sensitive(false);
        self.next.set_sensitive(false);
        self.schema.set_sensitive(false);
        self.inspect.set_sensitive(false);
        self.range.set_text("");
        self.grid.set_visible_child_name("loading");
        let weak = Rc::downgrade(self);
        glib::MainContext::default().spawn_local(async move {
            if weak
                .upgrade()
                .is_none_or(|this| this.request.get() != request)
            {
                return;
            }
            let result =
                gio::spawn_blocking(move || data::load(&path, table, &query, offset)).await;
            let Some(this) = weak.upgrade() else { return };
            if this.request.get() != request {
                return;
            }
            this.result.take();
            if !matches!(result, Ok(Ok(Some(_)))) {
                this.grid.set_visible_child_name("notice");
            }
            match result {
                Ok(Ok(Some(page))) => {
                    this.show_page(table, &page);
                    this.grid.set_visible_child_name("rows");
                    this.result.replace(Some(page));
                }
                Ok(Ok(None)) => this
                    .notice
                    .set_text("No database yet. Start a chat, then refresh to see its data."),
                Ok(Err(e)) => this.notice.set_text(&format!("Couldn’t read ryn.db ({e})")),
                Err(_) => this.notice.set_text("Couldn’t load the database."),
            }
        });
    }

    fn configure_columns(&self, columns: &[&str]) {
        for column in self.tree.columns() {
            self.tree.remove_column(&column);
        }
        for (index, &name) in columns.iter().enumerate() {
            let cell = gtk::CellRendererText::new();
            cell.set_ellipsize(if name == "project_path" {
                gtk::pango::EllipsizeMode::Start
            } else {
                gtk::pango::EllipsizeMode::End
            });
            cell.set_padding(10, 8);
            let column = gtk::TreeViewColumn::new();
            column.set_title(&name.replace('_', "__"));
            column.set_sizing(gtk::TreeViewColumnSizing::Fixed);
            column.set_fixed_width(match name {
                "body" => 325,
                "project_path" => 125,
                "position" => 95,
                "id" => 74,
                "profile" => 106,
                "provider_session_id" => 156,
                "created_at" | "updated_at" => 140,
                _ => 112,
            });
            column.set_expand(matches!(name, "body" | "project_path"));
            column.set_resizable(true);
            gtk::prelude::TreeViewColumnExt::pack_start(&column, &cell, true);
            gtk::prelude::TreeViewColumnExt::add_attribute(&column, &cell, "text", index as i32);
            self.tree.append_column(&column);
        }
    }

    fn show_page(&self, table: Table, page: &Page) {
        let columns = table.columns();
        let store = gtk::ListStore::new(&vec![String::static_type(); columns.len()]);
        for row in &page.rows {
            let iter = store.append();
            for (index, text) in row.iter().enumerate() {
                let preview = preview(columns[index], text);
                store.set_value(&iter, index as u32, &preview.to_value());
            }
        }
        if self.tree.columns().len() != columns.len() {
            self.tree.set_model(gtk::TreeModel::NONE);
            self.configure_columns(columns);
        }
        self.tree.set_model(Some(&store));
        let end = page.offset + page.rows.len();
        let range = if page.total == 0 {
            if self.search.text().is_empty() {
                "No rows yet".into()
            } else {
                "No matching rows".into()
            }
        } else if page.total == 1 {
            "1 row".into()
        } else {
            format!("{}–{} of {} rows", page.offset + 1, end, page.total)
        };
        self.range.set_text(&range);
        self.schema.set_sensitive(true);
        self.previous.set_sensitive(page.offset > 0);
        self.next.set_sensitive(end < page.total);
        if let Some(first) = store.iter_first() {
            self.tree.selection().select_iter(&first);
        }
    }

    fn inspect_row(self: &Rc<Self>, path: &gtk::TreePath) {
        let result = self.result.borrow();
        let Some(page) = result.as_ref() else { return };
        let Some(row) = path
            .indices()
            .first()
            .and_then(|&index| page.rows.get(index as usize))
        else {
            return;
        };
        let fields = gtk::Grid::new();
        fields.set_column_spacing(24);
        fields.set_row_spacing(16);
        let mut chat = None;
        for (i, (&key, text)) in self.table().columns().iter().zip(row).enumerate() {
            if key == "id" {
                chat = Some(text.clone());
            }
            let name = label(key, "muted");
            name.set_valign(gtk::Align::Start);
            fields.attach(&name, 0, i as i32, 1, 1);
            fields.attach(&value(text), 1, i as i32, 1, 1);
        }
        self.detail("Row details", &fields, chat);
    }

    fn detail(self: &Rc<Self>, title: &str, content: &impl IsA<gtk::Widget>, chat: Option<String>) {
        if let Some(old) = self.views.child_by_name("detail") {
            self.views.remove(&old);
        }
        let view = Box::new(Vertical, 12);
        let top = Box::new(Horizontal, 12);
        let back = action(&format!("←  {}", self.table().name()));
        let explorer = self;
        back.connect_clicked(clone!(@weak explorer => move |_| {
            explorer.views.set_visible_child_name("browser");
            explorer.tree.grab_focus();
        }));
        top.add(&back);
        top.pack_start(&label(title, "profile-name"), true, true, 0);
        if let Some(id) = chat {
            let messages = action("View messages  →");
            messages.connect_clicked(clone!(@weak explorer => move |_| {
                explorer.tables[1].set_active(true);
                explorer.search.set_text(&format!("chat_id={id}"));
                explorer.load(0);
            }));
            top.add(&messages);
        }
        view.add(&top);
        let scroll = styled(
            gtk::ScrolledWindow::new(gtk::Adjustment::NONE, gtk::Adjustment::NONE),
            "db-grid",
        );
        scroll.set_policy(gtk::PolicyType::Never, gtk::PolicyType::Automatic);
        content.set_margin_start(16);
        content.set_margin_end(16);
        content.set_margin_top(16);
        content.set_margin_bottom(16);
        content.set_valign(gtk::Align::Start);
        scroll.add(content);
        view.pack_start(&scroll, true, true, 0);
        self.views.add_named(&view, "detail");
        view.show_all();
        self.views.set_visible_child(&view);
        back.grab_focus();
    }
}
