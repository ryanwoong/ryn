use crate::view::Describe;
use crate::{
    dialogs::Panel,
    icons::{self, Icon},
    view::{clipped, styled, tool},
};
use gtk::{
    Box, Entry, ListStore,
    Orientation::{Horizontal, Vertical},
    TreeView, TreeViewColumn,
    gdk::{ModifierType, keys::constants as key},
    gdk_pixbuf::Pixbuf,
    glib::{self, clone},
    prelude::*,
};
use std::{
    cell::{Cell, RefCell},
    fs, io,
    path::{Path, PathBuf},
    rc::Rc,
};

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Mode {
    File,
    Folder,
}

struct Item {
    path: PathBuf,
    name: String,
    folder: bool,
}

fn listing(path: &Path, mode: Mode) -> io::Result<Vec<Item>> {
    let mut items = vec![];
    for entry in fs::read_dir(path)? {
        let entry = entry?;
        let path = entry.path();
        let Ok(meta) = path.metadata() else { continue };
        if meta.is_dir() || (mode == Mode::File && meta.is_file()) {
            items.push(Item {
                path,
                name: entry.file_name().to_string_lossy().into_owned(),
                folder: meta.is_dir(),
            });
        }
    }
    items.sort_by_cached_key(|item| (!item.folder, item.name.to_lowercase()));
    Ok(items)
}

fn rows() -> TreeView {
    let tree = styled(TreeView::new(), "picker-list");
    tree.set_headers_visible(false);
    tree.set_enable_search(false);
    tree.selection().set_mode(gtk::SelectionMode::Single);
    let column = TreeViewColumn::new();
    column.set_expand(true);
    let picture = gtk::CellRendererPixbuf::new();
    picture.set_padding(10, 6);
    TreeViewColumnExt::pack_start(&column, &picture, false);
    TreeViewColumnExt::add_attribute(&column, &picture, "pixbuf", 0);
    let name = gtk::CellRendererText::new();
    name.set_padding(6, 8);
    name.set_ellipsize(gtk::pango::EllipsizeMode::Middle);
    TreeViewColumnExt::pack_start(&column, &name, true);
    TreeViewColumnExt::add_attribute(&column, &name, "text", 1);
    tree.append_column(&column);
    tree
}

struct Browser {
    mode: Mode,
    location: Entry,
    filter: Entry,
    hidden: gtk::ToggleButton,
    up: gtk::Button,
    status: gtk::Label,
    tree: TreeView,
    accept: gtk::Button,
    folder: RefCell<PathBuf>,
    items: RefCell<Vec<Item>>,
    version: Cell<usize>,
    loading: Cell<bool>,
    result: RefCell<Option<PathBuf>>,
}

impl Browser {
    fn selected(&self) -> Option<PathBuf> {
        let (model, iter) = self.tree.selection().selected()?;
        let i = model.value(&iter, 2).get::<u32>().ok()?;
        self.items.borrow().get(i as usize).map(|v| v.path.clone())
    }

    fn typed(&self) -> PathBuf {
        let value = self.location.text();
        let path = if value == "~" {
            glib::home_dir()
        } else if let Some(rest) = value.strip_prefix("~/") {
            glib::home_dir().join(rest)
        } else {
            PathBuf::from(value.as_str())
        };
        self.folder.borrow().join(path)
    }

    fn target(&self) -> PathBuf {
        self.selected().unwrap_or_else(|| {
            let folder = self.folder.borrow();
            if self.location.text() == folder.to_string_lossy().as_ref() {
                folder.clone()
            } else {
                self.typed()
            }
        })
    }

    fn valid(&self, path: &Path) -> bool {
        !self.loading.get()
            && !self.location.text().is_empty()
            && match self.mode {
                Mode::File => path.is_file(),
                Mode::Folder => path.is_dir(),
            }
    }

    fn update(&self) {
        if self.loading.get() {
            return;
        }
        let path = self.target();
        let valid = self.valid(&path);
        self.accept.set_sensitive(valid);
        self.status.style_context().remove_class("error");
        let hint = if valid {
            format!("Selected  ·  {}", crate::display_path(&path))
        } else if self.mode == Mode::File {
            "Select a file".into()
        } else {
            "Enter an existing folder".into()
        };
        self.status.set_text(&hint);
        self.status.describe(Some(&hint));
    }

    fn error(&self, reason: &str) {
        self.status.style_context().add_class("error");
        self.status.set_text(reason);
        self.status.describe(Some(reason));
        self.accept.set_sensitive(false);
    }

    fn render(&self) {
        if self.loading.get() {
            return;
        }
        let store = ListStore::new(&[
            Pixbuf::static_type(),
            String::static_type(),
            u32::static_type(),
        ]);
        let query = self.filter.text().to_lowercase();
        let icon = |shape| icons::tinted(shape, 18, &self.tree);
        let folder = icon(Icon::Folder);
        let file = icon(Icon::File);
        for (i, item) in self.items.borrow().iter().enumerate() {
            if (!self.hidden.is_active() && item.name.starts_with('.'))
                || !item.name.to_lowercase().contains(&query)
            {
                continue;
            }
            let pixbuf = if item.folder { &folder } else { &file };
            store.insert_with_values(None, &[(0, pixbuf), (1, &item.name), (2, &(i as u32))]);
        }
        self.tree.set_model(Some(&store));
        self.tree.selection().unselect_all();
        self.update();
        if store.iter_n_children(None) == 0 {
            self.status.set_text(if query.is_empty() {
                "No visible entries"
            } else {
                "No matching entries"
            });
        }
    }

    fn open(self: &Rc<Self>, path: PathBuf) {
        let weak = Rc::downgrade(self);
        let version = self.version.get() + 1;
        self.version.set(version);
        self.loading.set(true);
        self.accept.set_sensitive(false);
        self.tree.set_sensitive(false);
        self.status.set_text("Loading…");
        let mode = self.mode;
        glib::MainContext::default().spawn_local(async move {
            let result = gtk::gio::spawn_blocking(move || {
                let items = listing(&path, mode);
                (path, items)
            })
            .await;
            let Some(browser) = weak.upgrade() else {
                return;
            };
            if version != browser.version.get() {
                return;
            }
            browser.tree.set_sensitive(true);
            match result {
                Ok((path, Ok(items))) => {
                    browser.up.set_sensitive(path.parent().is_some());
                    browser.location.set_text(&path.to_string_lossy());
                    browser.location.set_position(-1);
                    browser.filter.set_text("");
                    browser.folder.replace(path);
                    browser.items.replace(items);
                    browser.loading.set(false);
                    browser.render();
                }
                other => {
                    browser.loading.set(false);
                    let message = match other {
                        Ok((path, Err(e))) => format!("Cannot open {} ({e})", path.display()),
                        _ => "Unable to read this directory.".into(),
                    };
                    browser.error(&message);
                }
            }
        });
    }

    fn parent(self: &Rc<Self>) {
        let path = self.folder.borrow().parent().map(Path::to_path_buf);
        if let Some(path) = path {
            self.open(path);
        }
    }
}

pub fn choose(
    parent: &impl IsA<gtk::Widget>,
    title: &str,
    action: &str,
    mode: Mode,
    initial: Option<PathBuf>,
) -> Option<PathBuf> {
    let panel = Panel::new(parent, Icon::Folder, title, 680);
    let dialog = &panel.dialog;
    dialog.set_size_request(680, 504);
    let content = styled(Box::new(Vertical, 10), "picker");
    panel.body.pack_start(&content, true, true, 0);
    let nav = Box::new(Horizontal, 6);
    let home = tool(Icon::Home, "Home folder");
    let up = tool(Icon::Up, "Parent folder (Alt + ↑)");
    nav.add(&home);
    nav.add(&up);
    let location = styled(Entry::new(), "agent-entry");
    location.set_placeholder_text(Some("Enter a path"));
    nav.pack_start(&location, true, true, 0);
    let go = tool(Icon::Arrow, "Open path");
    nav.add(&go);
    content.add(&nav);
    let filters = Box::new(Horizontal, 8);
    let filter = styled(Entry::new(), "agent-entry");
    filter.set_placeholder_text(Some("Filter this folder"));
    filters.pack_start(&filter, true, true, 0);
    let hidden = styled(gtk::ToggleButton::with_label("Show hidden"), "db-action");
    hidden.describe(Some("Show hidden items (Ctrl + H)"));
    filters.add(&hidden);
    content.add(&filters);
    let tree = rows();
    let scroll = styled(
        gtk::ScrolledWindow::new(gtk::Adjustment::NONE, gtk::Adjustment::NONE),
        "editor-frame",
    );
    scroll.set_policy(gtk::PolicyType::Never, gtk::PolicyType::Automatic);
    scroll.set_min_content_height(150);
    scroll.add(&tree);
    content.pack_start(&scroll, true, true, 0);
    let status = clipped("", "muted");
    panel.actions.pack_start(&status, true, true, 0);
    let accept = panel.action("start", action);
    panel.dismiss("Cancel");
    let mut start = initial.unwrap_or_else(glib::home_dir);
    if start.is_relative() {
        start = glib::home_dir().join(start);
    }
    if start.is_file() {
        start.pop();
    }
    if !start.is_dir() {
        start = glib::home_dir();
    }
    let browser = Rc::new(Browser {
        mode,
        location,
        filter,
        hidden,
        up,
        status,
        tree,
        accept,
        folder: RefCell::new(start.clone()),
        items: Default::default(),
        version: Cell::new(0),
        loading: Cell::new(false),
        result: Default::default(),
    });
    home.connect_clicked(clone!(@weak browser=>move |_|browser.open(glib::home_dir())));
    browser
        .up
        .connect_clicked(clone!(@weak browser=>move |_|browser.parent()));
    browser
        .filter
        .connect_changed(clone!(@weak browser=>move |_|browser.render()));
    browser
        .hidden
        .connect_toggled(clone!(@weak browser=>move |_|browser.render()));
    browser
        .location
        .connect_changed(clone!(@weak browser=>move |_|{
            browser.tree.selection().unselect_all();
            browser.update();
        }));
    browser
        .tree
        .selection()
        .connect_changed(clone!(@weak browser=>move |_|browser.update()));
    browser
        .tree
        .connect_row_activated(clone!(@weak browser=>move |tree,path,_|{
            tree.selection().select_path(path);
            if let Some(path)=browser.selected(){
                if path.is_dir(){browser.open(path);}
                else{browser.accept.emit_clicked();}
            }
        }));
    browser
        .accept
        .connect_clicked(clone!(@weak dialog,@weak browser=>move |_|{
            let path=browser.target();
            if browser.valid(&path){
                browser.result.replace(Some(path));
                dialog.hide();
            }else{browser.error("Selection is unavailable.");}
        }));
    go.connect_clicked(clone!(@weak browser=>move |_|{
        let path=browser.typed();
        if mode==Mode::File && path.is_file(){browser.accept.emit_clicked();}else{browser.open(path);}
    }));
    browser
        .location
        .connect_activate(move |_| go.emit_clicked());
    dialog.connect_key_press_event(clone!(@weak browser=>@default-return glib::Propagation::Proceed,move |_,event|{
        let ctrl=event.state().contains(ModifierType::CONTROL_MASK);
        match event.keyval(){
            key::l if ctrl=>{browser.location.grab_focus();browser.location.select_region(0,-1);}
            key::f if ctrl=>browser.filter.grab_focus(),
            key::h if ctrl=>browser.hidden.set_active(!browser.hidden.is_active()),
            key::Up if event.state().contains(ModifierType::MOD1_MASK)=>browser.parent(),
            _=>return glib::Propagation::Proceed
        }
        glib::Propagation::Stop
    }));
    browser.open(start);
    panel.wait(&browser.filter);
    browser.result.take()
}
