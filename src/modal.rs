use crate::transitions::Fade;
use gtk::{
    Align, DrawingArea, EventBox, Overlay, Widget,
    cairo::{Context, Extend, Format, ImageSurface},
    gdk::{EventMask, ModifierType},
    glib::{self, Propagation, clone},
    prelude::*,
};
use std::{
    cell::{Cell, RefCell},
    rc::Rc,
};

fn connect_window_drag(widget: &impl IsA<Widget>, click: impl Fn() + 'static) {
    widget.add_events(
        EventMask::BUTTON_PRESS_MASK
            | EventMask::BUTTON_RELEASE_MASK
            | EventMask::BUTTON1_MOTION_MASK,
    );
    let press = Rc::new(Cell::new(None));
    widget.connect_unmap(clone!(@strong press => move |_| press.set(None)));
    widget.connect_button_press_event(clone!(@strong press => move |_, event| {
        if event.button() == 1 {
            let (x, y) = event.root();
            press.set(Some((x as i32, y as i32)));
        }
        Propagation::Stop
    }));
    widget.connect_motion_notify_event(clone!(@strong press => move |widget, event| {
        let (x, y) = event.root();
        if let Some((start_x, start_y)) = press.get()
            && event.state().contains(ModifierType::BUTTON1_MASK)
            && widget.drag_check_threshold(start_x, start_y, x as i32, y as i32)
            && let Some(window) = widget.toplevel().and_downcast::<gtk::Window>()
        {
            press.set(None);
            // GTK already starts a native move for drags inside its title bar.
            if !window.titlebar().is_some_and(|bar| widget.is_ancestor(&bar)) {
                window.begin_move_drag(1, start_x, start_y, event.time());
            }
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

fn blurred_snapshot(source: &Widget) -> Option<ImageSurface> {
    let w = source.allocated_width();
    let h = source.allocated_height();
    // Bound blur work on large displays, regardless of the terminal's repaint rate.
    let scale = (480. / w as f64).min(300. / h as f64).min(0.25);
    let width = ((w as f64 * scale) as i32).max(1);
    let height = ((h as f64 * scale) as i32).max(1);
    let mut surface = ImageSurface::create(Format::ARgb32, width, height).ok()?;
    {
        let context = Context::new(&surface).ok()?;
        context.scale(width as f64 / w as f64, height as f64 / h as f64);
        source.draw(&context);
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
        area.connect_draw(clone!(@weak source => @default-return Propagation::Proceed, move |area, cr| {
            let size = (area.allocated_width(), area.allocated_height());
            let mut cached = cache.borrow_mut();
            if cached.as_ref().map(|(key, _)| *key) != Some(size) {
                *cached = blurred_snapshot(&source).map(|image| (size, image));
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

pub struct Modal {
    panel: Widget,
    fade: Fade,
    backdrops: [Backdrop; 2],
    previous_focus: glib::WeakRef<Widget>,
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
        }
    }

    pub fn drag_handle(content: &impl IsA<Widget>) -> EventBox {
        let handle = EventBox::new();
        handle.set_visible_window(false);
        handle.add(content);
        connect_window_drag(&handle, || {});
        handle
    }

    pub fn connect_dismiss(&self, dismiss: impl Fn() + Clone + 'static) {
        for backdrop in &self.backdrops {
            connect_window_drag(&backdrop.area, dismiss.clone());
        }
    }

    pub fn is_open(&self) -> bool {
        self.panel.is_visible() && self.panel.is_sensitive()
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
        for backdrop in &self.backdrops {
            backdrop.source.set_sensitive(!visible);
            backdrop.fade.show(visible);
        }
        self.panel.set_sensitive(visible);
        self.fade.show(visible);
    }
}
