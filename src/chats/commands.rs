use super::*;
use crate::view::Describe;
use crate::{
    preferences::Section,
    skills::{self, Request, Skill},
};
use gtk::gdk::keys::constants as key;
use std::cell::Cell;

const LOCAL: &[(&str, &str, Section)] = &[
    (
        "ryn:context",
        "Context limits and tool rounds",
        Section::Context,
    ),
    (
        "ryn:skills",
        "Manage skill sources and visibility",
        Section::Skills,
    ),
    ("ryn:memory", "Browse saved memories", Section::Memory),
    (
        "ryn:model",
        "Model and profile settings",
        Section::Orchestrator,
    ),
];

pub(super) struct Picker {
    /// The floating card, shown over the bottom of the transcript.
    pub frame: gtk::Box,
    scroll: gtk::ScrolledWindow,
    rows: gtk::ListBox,
    items: RefCell<Vec<Skill>>,
    catalog: RefCell<Option<Result<Vec<Skill>>>>,
    loading: Cell<bool>,
    selected: RefCell<Option<Skill>>,
}
impl Picker {
    pub fn new() -> Self {
        let rows = styled(gtk::ListBox::new(), "command-rows");
        let scroll = gtk::ScrolledWindow::new(gtk::Adjustment::NONE, gtk::Adjustment::NONE);
        scroll.set_policy(gtk::PolicyType::Never, gtk::PolicyType::Automatic);
        scroll.set_min_content_height(40);
        scroll.set_max_content_height(264);
        scroll.set_propagate_natural_height(true);
        scroll.add(&rows);
        let frame = styled(gtk::Box::new(Vertical, 0), "command-picker");
        frame.set_valign(gtk::Align::End);
        frame.add(&scroll);
        frame.show_all();
        frame.set_no_show_all(true);
        frame.hide();
        Self {
            frame,
            scroll,
            rows,
            items: Default::default(),
            catalog: Default::default(),
            loading: Cell::new(false),
            selected: Default::default(),
        }
    }
    pub fn connect(app: &Rc<App>, c: &Rc<Chat>) {
        c.entry
            .buffer()
            .unwrap()
            .connect_changed(clone!(@weak app,@weak c=>move |_|Self::update(&app,&c)));
        c.picker
            .rows
            .connect_row_activated(clone!(@weak c=>move |_,row|c.picker.choose(&c,row)));
        c.entry.connect_key_press_event(clone!(@weak c=> @default-return glib::Propagation::Proceed, move |_,event|{
            let picker=&c.picker;
            if !picker.frame.is_visible() || event.state().contains(gtk::gdk::ModifierType::SHIFT_MASK){return glib::Propagation::Proceed;}
            let value=event.keyval();
            if value==key::Escape{picker.frame.hide();return glib::Propagation::Stop;}
            let Some(row)=picker.rows.selected_row() else{return glib::Propagation::Proceed};
            match value{
                key::Down|key::Up=>{
                    let i=(row.index()+if value==key::Down{1}else{-1}).rem_euclid(picker.items.borrow().len() as i32);
                    if let Some(next)=picker.rows.row_at_index(i){
                        picker.rows.select_row(Some(&next));
                        let rect=next.allocation();
                        picker.scroll.vadjustment().clamp_page(rect.y() as f64,(rect.y()+rect.height()) as f64);
                    }
                }
                key::Tab|key::Return=>picker.choose(&c,&row),
                _=>return glib::Propagation::Proceed
            }
            glib::Propagation::Stop
        }));
    }
    fn choose(&self, c: &Chat, row: &gtk::ListBoxRow) {
        let Some(item) = self.items.borrow().get(row.index() as usize).cloned() else {
            return;
        };
        let buf = c.entry.buffer().unwrap();
        buf.set_text(&format!("/{} ", item.name));
        buf.place_cursor(&buf.end_iter());
        self.selected.replace(Some(item));
        c.entry.grab_focus();
    }
    fn update(app: &Rc<App>, c: &Rc<Chat>) {
        let p = &c.picker;
        let buf = c.entry.buffer().unwrap();
        let text = buf
            .text(&buf.start_iter(), &buf.end_iter(), false)
            .unwrap_or_default();
        let query = skills::prefix(&text, c.agent.borrow().kind);
        if p.selected.borrow().as_ref().is_some_and(|s| {
            query.and_then(|q| q.split(char::is_whitespace).next()) != Some(&s.name)
        }) {
            p.selected.take();
        }
        let Some(q) = query.filter(|q| q.is_empty() || skills::valid_name(q)) else {
            p.frame.hide();
            p.catalog.take();
            return;
        };
        if p.catalog.borrow().is_none() && !p.loading.replace(true) {
            let folder = c
                .folder
                .clone()
                .unwrap_or_else(|| app.data.join("orchestrator"));
            let agent = c.selected_agent();
            let main = c.id == MAIN;
            let rx = skills::load(agent, folder, main, app.config.clone(), false);
            glib::MainContext::default().spawn_local(clone!(@weak app,@weak c=>async move {
                let result=rx.recv().await.unwrap_or_else(|_|Err("Command discovery stopped.".into()));
                c.picker.loading.set(false);
                c.picker.catalog.replace(Some(result));
                if c.picker.frame.is_visible(){Self::update(&app,&c);}else{c.picker.catalog.take();}
            }));
        }
        let mut items = vec![];
        let status = match &*p.catalog.borrow() {
            Some(Ok(found)) => {
                items.extend(found.iter().cloned());
                None
            }
            Some(Err(e)) => Some(e.clone()),
            None => Some("Finding commands…".into()),
        };
        if text.starts_with('/') {
            items.extend(LOCAL.iter().map(|(name, description, _)| Skill {
                kind: skills::Kind::Local,
                name: name.to_string(),
                source: "Ryn".into(),
                description: description.to_string(),
                id: name.to_string(),
            }));
        }
        let q = q.to_lowercase();
        items.retain(|s| {
            s.name.to_lowercase().contains(&q) || s.description.to_lowercase().contains(&q)
        });
        items.sort_by_key(|s| (!s.name.starts_with(&q), s.name != q));
        for row in p.rows.children() {
            p.rows.remove(&row);
        }
        for item in &items {
            let line = styled(gtk::Box::new(Horizontal, 14), "command-row");
            // A fixed name column keeps the descriptions lined up.
            let name = fitted(&format!("/{}", item.name), "command-name", 26);
            name.set_width_chars(26);
            line.add(&name);
            line.pack_start(
                &fitted(&item.description, "command-description", 1),
                true,
                true,
                0,
            );
            let source = fitted(&item.source, "command-source", 22);
            source.set_xalign(1.);
            line.add(&source);
            line.describe(Some(&format!(
                "/{}\n{}\n{}",
                item.name, item.description, item.source
            )));
            p.rows.add(&line);
        }
        let hint = status.as_deref().unwrap_or("No matching commands");
        if status.is_some() || items.is_empty() {
            let row = gtk::ListBoxRow::new();
            row.set_selectable(false);
            row.set_activatable(false);
            row.add(&styled(label(hint, "command-hint"), "muted"));
            p.rows.add(&row);
        }
        p.items.replace(items);
        p.rows.show_all();
        p.frame.show();
        p.scroll.vadjustment().set_value(0.);
        if !p.items.borrow().is_empty() {
            p.rows.select_row(p.rows.row_at_index(0).as_ref());
        }
    }
    pub fn submit(&self, app: &Rc<App>, c: &Rc<Chat>, message: String) -> Result<()> {
        let request = Request::parse(
            &message,
            c.agent.borrow().kind,
            self.selected.borrow().as_ref(),
        );
        send(app, c, message, request, None)
    }
    /// Sends an edited version of your message at `position`. A command in
    /// it runs as it would from the composer.
    pub fn resend(app: &Rc<App>, c: &Rc<Chat>, position: i64, message: String) -> Result<()> {
        let request = Request::parse(&message, c.agent.borrow().kind, None);
        send(app, c, message, request, Some(position))
    }
}

/// Opens the settings a ryn command names, or sends the message.
fn send(
    app: &Rc<App>,
    c: &Rc<Chat>,
    message: String,
    request: Option<Request>,
    edit: Option<i64>,
) -> Result<()> {
    if let Some(req) = &request
        && let Some((_, _, section)) = LOCAL.iter().find(|(name, _, _)| *name == req.name)
    {
        if *section == Section::Orchestrator && c.id != MAIN {
            app.open_workspace_settings(Section::Projects, &c.scope());
        } else {
            app.open_workspace_settings(*section, "");
        }
        return Ok(());
    }
    match edit {
        Some(position) => app.edit(c, position, message, request),
        None => app.ask(c, message, request),
    }
}

/// A one-line label that ends in an ellipsis once it passes `max` characters.
fn fitted(text: &str, class: &str, max: i32) -> gtk::Label {
    let label = label(text, class);
    label.set_ellipsize(gtk::pango::EllipsizeMode::End);
    label.set_single_line_mode(true);
    label.set_width_chars(1);
    label.set_max_width_chars(max);
    label
}
