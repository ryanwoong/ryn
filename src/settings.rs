use crate::{
    App,
    agents::{AgentPanel, choice},
    explorer::Explorer,
    icons::{Icon, icon},
    modal::Modal,
    preferences::{BridgePanel, Section, SettingsPanel},
    theme::{Appearance, Theme},
    transitions::{self, Motion},
    view::{button, label, styled, tool},
};
use gtk::{
    Box, Button,
    Orientation::{Horizontal, Vertical},
    Overlay, Window,
    glib::{self, clone},
    prelude::*,
};
use std::{cell::Cell, path::Path, rc::Rc};

pub struct Settings {
    pub modal: Modal,
    pub tabs: gtk::Notebook,
    pub profiles: AgentPanel,
    pub agents: SettingsPanel,
    pub bridge: BridgePanel,
    pub workspace: SettingsPanel,
    pub close: Button,
    general: General,
}

fn tab(shape: Icon, name: &str) -> Box {
    let row = Box::new(Horizontal, 8);
    row.add(&icon(shape, 17));
    row.add(&gtk::Label::new(Some(name)));
    row.show_all();
    row
}

impl Settings {
    pub fn new(header: &Overlay, body: &Overlay, data: &Path) -> Self {
        let frame = Box::new(Vertical, 0);
        let panel = styled(Box::new(Vertical, 0), "settings");
        if let Some(accessible) = panel.accessible() {
            accessible.set_role(gtk::atk::Role::Dialog);
            accessible.set_name("Settings");
        }
        frame.pack_start(&panel, true, true, 0);
        body.connect_size_allocate(clone!(@weak panel => move |_, area| {
            let width = (area.width() - 34).clamp(680, 948);
            let height = (area.height() - 20).clamp(444, 720);
            if panel.width_request() != width || panel.height_request() != height {
                glib::idle_add_local_once(clone!(@weak panel => move || {
                    panel.set_size_request(width, height);
                }));
            }
        }));
        let title = styled(Box::new(Horizontal, 10), "settings-header");
        title.pack_start(&label("Settings", "settings-title"), true, true, 0);
        let close = tool(Icon::Close, "Close settings");
        title.add(&close);
        panel.add(&Modal::drag_handle(&title));
        let tabs = styled(gtk::Notebook::new(), "settings-tabs");
        tabs.set_show_border(false);
        panel.pack_start(&tab_indicator(&tabs), true, true, 0);
        use Section::*;
        let workspace = SettingsPanel::new([
            Orchestrator,
            Projects,
            Instructions,
            Memory,
            Skills,
            Context,
            Usage,
        ]);
        tabs.append_page(&workspace.page, Some(&tab(Icon::Mark, "Workspace")));
        let agents = SettingsPanel::new([Profiles, Providers, Servers]);
        tabs.append_page(&agents.page, Some(&tab(Icon::Agents, "Agents")));
        let profiles = AgentPanel::new();
        let general = General::new();
        tabs.append_page(&general.page, Some(&tab(Icon::Settings, "General")));
        let explorer = Explorer::new(data);
        let database = tabs.append_page(&explorer.page, Some(&tab(Icon::Database, "Database")));
        tabs.connect_switch_page(move |_, page, index| {
            let weak = page.downgrade();
            glib::idle_add_local_once(move || {
                if let Some(page) = weak.upgrade() {
                    transitions::enter(&page);
                }
            });
            if index == database {
                explorer.refresh();
            }
        });
        let modal = Modal::new(header, body, &frame);
        Self {
            general,
            modal,
            tabs,
            agents,
            bridge: BridgePanel::new(),
            profiles,
            workspace,
            close,
        }
    }

    pub fn open(&self, window: &gtk::Window, profiles: bool) {
        let page = if profiles {
            self.tabs.page_num(&self.agents.page)
        } else {
            self.tabs.page_num(&self.workspace.page)
        };
        self.tabs.set_current_page(page);
        self.modal.open(window);
        if profiles {
            self.profiles.add.grab_focus();
        } else {
            self.tabs.grab_focus();
        }
    }
}

type OnSaved = std::boxed::Box<dyn FnOnce()>;
#[derive(Clone, Default)]
pub(crate) struct Saved(Rc<Cell<Option<OnSaved>>>);
impl Saved {
    pub fn connect(&self, callback: impl FnOnce() + 'static) {
        self.0.set(Some(std::boxed::Box::new(callback)));
    }
    pub fn finish(&self, dialog: &Window) {
        if let Some(callback) = self.0.take() {
            callback();
        }
        dialog.close();
    }
}

pub(crate) struct Editor {
    pub dialog: Window,
    pub form: Box,
    pub actions: Box,
    pub save: Button,
    pub saved: Saved,
}

impl Editor {
    pub fn new(parent: &Window, shape: Icon, title: &str, save_label: &str) -> Self {
        let panel = crate::dialogs::Panel::new(parent, shape, title, 560);
        let scroll = gtk::ScrolledWindow::new(gtk::Adjustment::NONE, gtk::Adjustment::NONE);
        scroll.set_policy(gtk::PolicyType::Automatic, gtk::PolicyType::Automatic);
        scroll.set_propagate_natural_height(true);
        scroll.set_max_content_height(380);
        let form = styled(Box::new(Vertical, 12), "workspace-form");
        scroll.add(&form);
        panel.body.pack_start(&scroll, true, true, 0);
        let save = panel.action("start", save_label);
        panel.dismiss("Cancel");
        Self {
            dialog: panel.window,
            form,
            actions: panel.actions,
            save,
            saved: Saved::default(),
        }
    }

    pub fn set_busy(dialog: &Window, busy: bool) {
        // Disabling the whole window drops GTK’s modal grab when another editor is underneath.
        if let Some(frame) = dialog.child() {
            frame.set_sensitive(!busy);
        }
        if let Some(bar) = dialog.titlebar() {
            bar.set_sensitive(!busy);
        }
        dialog.set_deletable(!busy);
    }

    pub fn remove(&self, title: &str) -> Button {
        let remove = button("workspace-danger", &gtk::Label::new(Some(title)));
        self.actions.add(&remove);
        remove
    }
}

pub struct General {
    page: Box,
    appearance: [gtk::RadioButton; 3],
    enabled: gtk::RadioButton,
    speed: [gtk::RadioButton; 3],
    speed_row: Box,
}

fn preference(title: &str, description: &str, buttons: &[&gtk::RadioButton]) -> Box {
    let row = styled(Box::new(Horizontal, 16), "preference");
    let text = Box::new(Vertical, 5);
    text.add(&label(title, "profile-name"));
    let detail = label(description, "muted");
    detail.set_line_wrap(true);
    detail.set_max_width_chars(38);
    text.add(&detail);
    row.pack_start(&text, true, true, 0);
    let choices = Box::new(Horizontal, 6);
    choices.set_valign(gtk::Align::Center);
    choices.set_homogeneous(true);
    for button in buttons {
        choices.add(*button);
    }
    row.add(&choices);
    row
}

impl General {
    fn new() -> Self {
        let page = styled(Box::new(Vertical, 10), "settings-page");
        let light = choice("Light", Some(Icon::Sun), None);
        let dark = choice("Dark", Some(Icon::Moon), Some(&light));
        let system = choice("System", None, Some(&light));
        page.add(&preference(
            "Appearance",
            "Applies to ryn and open terminals.",
            &[&light, &dark, &system],
        ));
        let enabled = choice("On", None, None);
        let off = choice("Off", None, Some(&enabled));
        page.add(&preference(
            "Animations",
            "Respects your desktop’s reduced motion setting.",
            &[&enabled, &off],
        ));
        let slow = choice("Slow", None, None);
        let normal = choice("Normal", None, Some(&slow));
        let fast = choice("Fast", None, Some(&slow));
        let speed_row = preference(
            "Animation speed",
            "Controls how quickly transitions play.",
            &[&slow, &normal, &fast],
        );
        page.add(&speed_row);
        let motion = Motion::current();
        if !motion.enabled {
            off.set_active(true);
        }
        let speed = [slow, normal, fast];
        speed[motion.speed].set_active(true);
        speed_row.set_sensitive(motion.enabled);
        Self {
            page,
            appearance: [light, dark, system],
            enabled,
            speed,
            speed_row,
        }
    }
}

impl App {
    pub fn connect_general(app: &Rc<Self>) {
        let general = &app.ui.settings.general;
        general.appearance[app.appearance.get() as usize].set_active(true);
        for (button, preference) in
            general
                .appearance
                .iter()
                .zip([Appearance::Light, Appearance::Dark, Appearance::System])
        {
            button.connect_toggled(clone!(@weak app => move |b| {
                if b.is_active() {
                    app.appearance.set(preference);
                    app.apply_theme();
                    if let Err(e) = preference.save(&app.config) { app.error(&format!("Could not save appearance ({e})")); }
                }
            }));
        }
        app.ui.theme_switch.connect_clicked(clone!(@weak app => move |_| {
            app.ui.settings.general.appearance[usize::from(app.theme.get()==Theme::Light)].set_active(true);
        }));
        Theme::watch_system(
            &app.ui.window,
            app.system_theme.get(),
            clone!(@weak app => move |theme| {
                app.system_theme.set(theme);
                if app.appearance.get() == Appearance::System { app.apply_theme(); }
            }),
        );
        general
            .enabled
            .connect_toggled(clone!(@weak app => move |_| app.save_motion()));
        for button in &general.speed {
            button.connect_toggled(
                clone!(@weak app => move |b| if b.is_active() { app.save_motion(); }),
            );
        }
        gtk::Settings::default()
            .unwrap()
            .connect_gtk_enable_animations_notify(clone!(@weak app => move |_| {
                Motion::current().apply();
                app.ui.set_theme(app.theme.get());
            }));
    }

    fn apply_theme(&self) {
        let theme = self.appearance.get().resolve(self.system_theme.get());
        self.theme.set(theme);
        self.ui.set_theme(theme);
        for session in self.sessions.borrow().iter() {
            session.terminal.set_theme(theme);
        }
    }

    fn save_motion(&self) {
        let general = &self.ui.settings.general;
        let motion = Motion {
            enabled: general.enabled.is_active(),
            speed: general
                .speed
                .iter()
                .position(|s| s.is_active())
                .unwrap_or(1),
        };
        general.speed_row.set_sensitive(motion.enabled);
        motion.apply();
        self.ui.set_theme(self.theme.get());
        if let Err(e) = motion.save(&self.config) {
            self.error(&format!("Could not save animation settings ({e})"));
        }
    }
}

fn tab_indicator(tabs: &gtk::Notebook) -> Overlay {
    let overlay = Overlay::new();
    overlay.add(tabs);
    let line = gtk::DrawingArea::new();
    line.set_has_window(false);
    line.set_valign(gtk::Align::Start);
    line.set_height_request(44);
    overlay.add_overlay(&line);
    overlay.set_overlay_pass_through(&line, true);
    let position = Rc::new(Cell::new(None::<(f64, f64)>));
    let tick = Cell::new(None::<gtk::TickCallbackId>);
    let bounds = |tabs: &gtk::Notebook, page: &gtk::Widget| {
        let tab = tabs.tab_label(page)?;
        let (x, y) = tab.translate_coordinates(tabs, 0, 0)?;
        Some((
            x as f64 - 3.,
            tab.allocated_width() as f64 + 6.,
            y as f64 + tab.allocated_height() as f64 - 2.,
        ))
    };
    line.connect_draw(clone!(@weak tabs,@strong position => @default-return glib::Propagation::Proceed, move |line,cr| {
        if let Some(page) = tabs.nth_page(tabs.current_page()) && let Some((x,w,y)) = bounds(&tabs,&page) && let Some(color) = line.style_context().lookup_color("ryn_radio_selected") {
            let (x,w) = position.get().unwrap_or((x,w));
            cr.set_source_rgba(color.red(),color.green(),color.blue(),1.);
            cr.rectangle(x,y,w,2.);
            let _=cr.fill();
        }
        glib::Propagation::Proceed
    }));
    tabs.connect_switch_page(clone!(@weak line => move |tabs,page,_| {
        if let Some(old) = tick.take() { old.remove(); }
        let previous = tabs.nth_page(tabs.current_page()).and_then(|p| bounds(tabs,&p));
        let Some((x,w,_)) = bounds(tabs,page) else { return };
        let (from,width) = position.get().or_else(|| previous.map(|(x,w,_)|(x,w))).unwrap_or((x,w));
        let pos = position.clone();
        tick.set(transitions::animate(&line,transitions::NORMAL,move |line,t| {
            pos.set((t < 1.).then_some((from+(x-from)*t,width+(w-width)*t)));
            line.queue_draw();
        }));
    }));
    overlay
}
