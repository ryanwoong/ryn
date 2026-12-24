use crate::transitions::Fade;
use gtk::{
    Align, DrawingArea, Overlay, Widget, Window,
    cairo::{Context, Extend, Format, ImageSurface},
    gdk::EventMask,
    glib::{self, Propagation, clone},
    prelude::*,
};
use std::{
    cell::{Cell, RefCell},
    rc::Rc,
};

fn connect_backdrop_click(widget: &DrawingArea, click: impl Fn() + 'static) {
    widget.add_events(EventMask::BUTTON_PRESS_MASK | EventMask::BUTTON_RELEASE_MASK);
    let press = Rc::new(Cell::new(None));
    widget.connect_unmap(clone!(@strong press => move |_| press.set(None)));
    widget.connect_button_press_event(clone!(@strong press => move |_, event| {
        if event.button() == 1 {
            let (x, y) = event.root();
            press.set(Some((x as i32, y as i32)));
        }
        Propagation::Stop
    }));
    widget.connect_button_release_event(move |widget, event| {
        let (x, y) = event.root();
        if event.button() == 1
            && let Some((start_x, start_y)) = press.take()
            && !widget.drag_check_threshold(start_x, start_y, x as i32, y as i32)
        {
            click();
        }
        Propagation::Stop
    });
}

#[derive(Default)]
pub struct Draft {
    form: glib::WeakRef<Widget>,
    original: RefCell<Vec<String>>,
}

impl Draft {
    pub fn track(&self, form: &impl IsA<Widget>) {
        self.form.set(Some(form.as_ref()));
        self.mark_saved();
    }

    pub fn mark_saved(&self) {
        self.original.replace(self.values());
    }

    pub fn clear(&self) {
        self.form.set(None);
        self.original.borrow_mut().clear();
    }

    fn values(&self) -> Vec<String> {
        fn collect(widget: &Widget, values: &mut Vec<String>) {
            if let Some(entry) = widget.downcast_ref::<gtk::Entry>() {
                values.push(entry.text().into());
            } else if let Some(view) = widget.downcast_ref::<gtk::TextView>() {
                if view.is_editable()
                    && let Some(buffer) = view.buffer()
                {
                    values.push(
                        buffer
                            .text(&buffer.start_iter(), &buffer.end_iter(), true)
                            .unwrap_or_default()
                            .into(),
                    );
                }
            } else if let Some(combo) = widget.downcast_ref::<gtk::ComboBoxText>() {
                values.push(combo.active_id().unwrap_or_default().into());
            } else if let Some(check) = widget.downcast_ref::<gtk::CheckButton>() {
                values.push(check.is_active().to_string());
            } else if let Some(switch) = widget.downcast_ref::<gtk::Switch>() {
                values.push(switch.is_active().to_string());
            } else if let Some(text) = widget
                .downcast_ref::<gtk::Label>()
                .filter(|l| l.style_context().has_class("picker-value"))
            {
                values.push(text.text().into());
            } else if let Some(container) = widget.downcast_ref::<gtk::Container>() {
                for child in container.children() {
                    collect(&child, values);
                }
            }
        }
        let mut values = Vec::new();
        if let Some(form) = self.form.upgrade() {
            collect(&form, &mut values);
        }
        values
    }

    pub fn can_dismiss(&self, parent: &impl IsA<Widget>) -> bool {
        let changed = self.values() != *self.original.borrow();
        !changed || crate::dialogs::discard_changes(parent)
    }
}

fn blurred_snapshot(layer: &Overlay, area: &DrawingArea) -> Option<ImageSurface> {
    let w = layer.allocated_width();
    let h = layer.allocated_height();
    // Bound blur work on large displays, regardless of the terminal's repaint rate.
    let scale = (480. / w as f64).min(300. / h as f64).min(0.25);
    let width = ((w as f64 * scale) as i32).max(1);
    let height = ((h as f64 * scale) as i32).max(1);
    let mut surface = ImageSurface::create(Format::ARgb32, width, height).ok()?;
    {
        let context = Context::new(&surface).ok()?;
        context.scale(width as f64 / w as f64, height as f64 / h as f64);
        // Draw only the layers below this backdrop, including any open Settings panel.
        for child in layer.children() {
            if child == *area {
                break;
            }
            if child.is_mapped()
                && let Some((x, y)) = child.translate_coordinates(layer, 0, 0)
            {
                context.save().ok()?;
                context.translate(x.into(), y.into());
                child.draw(&context);
                context.restore().ok()?;
            }
        }
    }
    let pixels = surface.data().ok()?.to_vec();
    let buffer = image::RgbaImage::from_raw(width as u32, height as u32, pixels)?;
    let blurred = image::imageops::fast_blur(&buffer, 1.6);
    surface.data().ok()?.copy_from_slice(&blurred);
    Some(surface)
}

struct Backdrop {
    source: Widget,
    area: DrawingArea,
    fade: Fade,
}

impl Backdrop {
    fn new(layer: &Overlay) -> Self {
        let source = layer.child().unwrap();
        let area = DrawingArea::new();
        let cache = Rc::new(RefCell::new(None));
        area.connect_style_updated(clone!(@strong cache => move |_| { cache.take(); }));
        area.connect_hide(clone!(@strong cache => move |_| { cache.take(); }));
        area.connect_draw(clone!(@weak layer => @default-return Propagation::Proceed, move |area, cr| {
            let size = (area.allocated_width(), area.allocated_height());
            let mut cached = cache.borrow_mut();
            if cached.as_ref().map(|(key, _)| *key) != Some(size) {
                *cached = blurred_snapshot(&layer, area).map(|image| (size, image));
            }
            if let Some((_, image)) = cached.as_ref() {
                cr.scale(size.0 as f64 / image.width() as f64, size.1 as f64 / image.height() as f64);
                if cr.set_source_surface(image, 0., 0.).is_ok() {
                    cr.source().set_extend(Extend::Pad);
                    let _ = cr.paint();
                }
            }
            if let Some(tint) = area.style_context().lookup_color("ryn_scrim") {
                cr.set_source_rgba(tint.red(), tint.green(), tint.blue(), tint.alpha());
                let _ = cr.paint();
            }
            Propagation::Stop
        }));
        layer.add_overlay(&area);
        let fade = Fade::new(&area, 0);
        Self { source, area, fade }
    }
}

pub fn dialog_layer(content: &impl IsA<Widget>) -> Overlay {
    let layer = Overlay::new();
    layer.add(content);
    layer
}

pub fn active_dialog(window: &Window) -> Option<gtk::Box> {
    window
        .child()
        .and_downcast::<Overlay>()?
        .children()
        .into_iter()
        .rev()
        .find(|child| child.is_visible() && child.style_context().has_class("record-dialog"))
        .and_downcast()
}

pub fn dismiss_dialog(dialog: &gtk::Box) {
    if !dialog.is_sensitive() {
        return;
    }
    if let Some(actions) = dialog.action_group("draft") {
        actions.activate_action("dismiss", None);
    } else {
        dialog.hide();
    }
}

pub fn guard_dismissal(dialog: &gtk::Box, draft: &Rc<Draft>) {
    let actions = gtk::gio::SimpleActionGroup::new();
    let dismiss = gtk::gio::SimpleAction::new("dismiss", None);
    dismiss.connect_activate(clone!(@weak dialog, @strong draft => move |_, _| {
        if draft.can_dismiss(&dialog) {
            dialog.hide();
        }
    }));
    actions.add_action(&dismiss);
    dialog.insert_action_group("draft", Some(&actions));
}

pub fn attach_dialog(parent: &impl IsA<Widget>, dialog: &gtk::Box) -> Rc<Draft> {
    let window = parent.toplevel().and_downcast::<Window>().unwrap();
    let draft = Rc::new(Draft::default());
    dialog.set_halign(Align::Center);
    dialog.set_valign(Align::Center);
    dialog.connect_show(clone!(@weak window, @strong draft => move |dialog| {
        let body = window.child().and_downcast::<Overlay>().unwrap();
        let header = window.titlebar().and_downcast::<Overlay>().unwrap();
        let focus = window.focused_widget().map(|widget| widget.downgrade());
        let mut blocked = Vec::new();
        for layer in [&header, &body] {
            for child in layer.children() {
                if child.is_visible() && child.is_sensitive() {
                    child.set_sensitive(false);
                    blocked.push(child.downgrade());
                }
            }
            let backdrop = Backdrop::new(layer);
            backdrop.area.style_context().add_class("dialog-backdrop");
            connect_backdrop_click(&backdrop.area, clone!(@weak dialog, @strong draft => move || {
                if dialog.is_sensitive() && draft.can_dismiss(&dialog) {
                    dialog.hide();
                }
            }));
            backdrop.fade.show(true);
            dialog.connect_hide(clone!(@weak layer => move |_| layer.remove(&backdrop.area)));
        }
        body.add_overlay(dialog);
        dialog.connect_hide(clone!(@weak body => move |dialog| {
            body.remove(dialog);
            for widget in blocked.iter().filter_map(|weak| weak.upgrade()) {
                widget.set_sensitive(true);
            }
            if let Some(previous) = focus.as_ref().and_then(|weak| weak.upgrade()) {
                previous.grab_focus();
            }
        }));
        dialog.child_focus(gtk::DirectionType::TabForward);
    }));
    draft
}

pub struct Modal {
    panel: Widget,
    fade: Fade,
    backdrops: [Backdrop; 2],
    previous_focus: glib::WeakRef<Widget>,
    open: Cell<bool>,
}

impl Modal {
    pub fn new(header: &Overlay, body: &Overlay, panel: &impl IsA<Widget>) -> Self {
        let backdrops = [Backdrop::new(header), Backdrop::new(body)];
        panel.set_halign(Align::Center);
        panel.set_valign(Align::Center);
        body.add_overlay(panel);
        Self {
            panel: panel.clone().upcast(),
            fade: Fade::new(panel, 12),
            backdrops,
            previous_focus: glib::WeakRef::new(),
            open: Cell::new(false),
        }
    }

    pub fn connect_dismiss(&self, dismiss: impl Fn() + Clone + 'static) {
        for backdrop in &self.backdrops {
            connect_backdrop_click(&backdrop.area, dismiss.clone());
        }
    }

    pub fn is_open(&self) -> bool {
        self.open.get()
    }

    pub fn open(&self, window: &gtk::Window) {
        self.previous_focus.set(window.focused_widget().as_ref());
        self.show(true);
    }

    pub fn close(&self) {
        self.show(false);
        if let Some(previous) = self.previous_focus.upgrade() {
            previous.grab_focus();
        }
    }

    fn show(&self, visible: bool) {
        self.open.set(visible);
        for backdrop in &self.backdrops {
            backdrop.source.set_sensitive(!visible);
            backdrop.fade.show(visible);
        }
        self.panel.set_sensitive(visible);
        self.fade.show(visible);
    }
}
