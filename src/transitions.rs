use gtk::{
    Revealer, RevealerTransitionType, Widget,
    glib::{self, ControlFlow},
    prelude::*,
};
use std::{
    cell::{Cell, RefCell},
    fs,
    path::Path,
};

pub const QUICK: u32 = 100;
pub const NORMAL: u32 = 180;
pub const LONG: u32 = 260;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Motion {
    pub enabled: bool,
    pub speed: usize,
}

thread_local! {
    static MOTION: Cell<Motion> = const { Cell::new(Motion{enabled:true,speed:1}) };
    static TARGETS: RefCell<Vec<glib::WeakRef<Widget>>> = const { RefCell::new(Vec::new()) };
}

impl Motion {
    pub fn load(config: &Path) -> Self {
        let value = fs::read_to_string(config.join("motion")).unwrap_or_default();
        let mut fields = value.split_whitespace();
        let enabled = fields.next() != Some("off");
        let speed = match fields.next() {
            Some("slow") => 0,
            Some("fast") => 2,
            _ => 1,
        };
        Self { enabled, speed }
    }

    pub fn save(self, config: &Path) -> std::io::Result<()> {
        fs::create_dir_all(config)?;
        fs::write(
            config.join("motion"),
            format!(
                "{} {}\n",
                if self.enabled { "on" } else { "off" },
                ["slow", "normal", "fast"][self.speed]
            ),
        )
    }

    pub fn current() -> Self {
        MOTION.get()
    }

    pub fn apply(self) {
        MOTION.set(self);
        TARGETS.with_borrow_mut(|targets| {
            targets.retain(|weak| {
                let Some(w) = weak.upgrade() else {
                    return false;
                };
                update(&w);
                true
            })
        });
    }
}

pub fn duration(ms: u32) -> u32 {
    let motion = Motion::current();
    if !motion.enabled || !gtk::Settings::default().is_some_and(|s| s.is_gtk_enable_animations()) {
        return 0;
    }
    match motion.speed {
        0 => ms * 3 / 2,
        2 => ms * 2 / 3,
        _ => ms,
    }
}

fn update(w: &Widget) {
    if let Some(stack) = w.downcast_ref::<gtk::Stack>() {
        stack.set_transition_duration(duration(NORMAL));
    }
    if let Some(slide) = w.downcast_ref::<Revealer>() {
        slide.set_transition_duration(duration(NORMAL));
    }
    if w.is::<gtk::DrawingArea>() {
        w.set_visible(duration(QUICK) > 0);
    }
}

fn watch(w: &impl IsA<Widget>) {
    update(w.as_ref());
    TARGETS.with_borrow_mut(|targets| {
        targets.retain(|weak| weak.upgrade().is_some());
        targets.push(w.as_ref().downgrade());
    });
}

pub fn busy(text: &str) -> gtk::Box {
    let row = gtk::Box::new(gtk::Orientation::Horizontal, 7);
    row.set_halign(gtk::Align::Center);
    row.set_valign(gtk::Align::Center);
    let spinner = gtk::DrawingArea::new();
    spinner.set_size_request(15, 15);
    spinner.set_valign(gtk::Align::Center);
    spinner.connect_draw(|area, cr| {
        if let Some(color) = area.style_context().lookup_color("ryn_link") {
            let angle = glib::monotonic_time() as f64 / 130_000.;
            cr.set_source_rgba(color.red(), color.green(), color.blue(), 1.);
            cr.set_line_width(2.);
            cr.set_line_cap(gtk::cairo::LineCap::Round);
            cr.arc(7.5, 7.5, 5.5, angle, angle + 4.4);
            let _ = cr.stroke();
        }
        glib::Propagation::Proceed
    });
    let tick = std::rc::Rc::new(Cell::new(None::<gtk::TickCallbackId>));
    spinner.connect_map(glib::clone!(@strong tick => move |spinner| {
        tick.set(Some(spinner.add_tick_callback(|area, _| {
            area.queue_draw();
            ControlFlow::Continue
        })));
    }));
    spinner.connect_unmap(move |_| {
        if let Some(id) = tick.take() {
            id.remove();
        }
    });
    spinner.set_no_show_all(true);
    watch(&spinner);
    row.add(&spinner);
    if !text.is_empty() {
        row.add(&gtk::Label::new(Some(text)));
    }
    row
}

pub fn stack() -> gtk::Stack {
    let stack = gtk::Stack::new();
    stack.set_transition_type(gtk::StackTransitionType::Crossfade);
    watch(&stack);
    stack
}

pub fn row(child: &impl IsA<Widget>) -> Revealer {
    let row = Revealer::new();
    row.set_transition_type(RevealerTransitionType::SlideDown);
    watch(&row);
    row.add(child);
    row
}

pub fn remove_row(container: &gtk::Box, row: &Revealer) {
    if duration(NORMAL) == 0 || !row.is_child_revealed() {
        container.remove(row);
        return;
    }
    row.set_sensitive(false);
    row.connect_child_revealed_notify(glib::clone!(@weak container => move |row| {
        if !row.is_child_revealed() { container.remove(row); }
    }));
    row.set_reveal_child(false);
}

pub fn slide(child: &impl IsA<Widget>) -> Revealer {
    let slide = Revealer::new();
    slide.set_transition_type(RevealerTransitionType::SlideRight);
    watch(&slide);
    slide.set_reveal_child(true);
    slide.add(child);
    slide
}

pub fn animate(
    widget: &impl IsA<Widget>,
    ms: u32,
    apply: impl Fn(&Widget, f64) + 'static,
) -> Option<gtk::TickCallbackId> {
    let widget = widget.as_ref();
    let time = duration(ms);
    if time == 0 || !widget.is_mapped() {
        apply(widget, 1.);
        return None;
    }
    apply(widget, 0.);
    let start = std::cell::OnceCell::new();
    Some(widget.add_tick_callback(move |widget, clock| {
        let now = clock.frame_time();
        let elapsed = now - start.get_or_init(|| now);
        let t = if duration(ms) == 0 {
            1.
        } else {
            (elapsed as f64 / (time * 1000) as f64).clamp(0., 1.)
        };
        apply(widget, 1. - (1. - t).powi(3));
        if t < 1. {
            ControlFlow::Continue
        } else {
            ControlFlow::Break
        }
    }))
}

pub fn enter(widget: &impl IsA<Widget>) {
    animate(widget, NORMAL, |w, t| w.set_opacity(0.35 + t * 0.65));
}

pub struct Fade {
    widget: Widget,
    rise: i32,
    tick: Cell<Option<gtk::TickCallbackId>>,
}

impl Fade {
    pub fn new(widget: &impl IsA<Widget>, rise: i32) -> Self {
        widget.show_all();
        widget.set_no_show_all(true);
        widget.hide();
        widget.set_opacity(0.);
        Self {
            widget: widget.clone().upcast(),
            rise,
            tick: Cell::new(None),
        }
    }

    pub fn show(&self, visible: bool) {
        if let Some(tick) = self.tick.take() {
            tick.remove();
        }
        let from = self.widget.opacity();
        let to = if visible { 1. } else { 0. };
        let rise = self.rise;
        let apply = move |widget: &Widget, value: f64| {
            widget.set_opacity(value);
            if rise != 0 {
                widget.set_margin_top(((1. - value) * 2. * rise as f64).round() as i32);
            }
        };
        if visible {
            self.widget.show();
        }
        if from == to {
            self.widget.set_visible(visible);
            return;
        }
        let ms = if visible { LONG } else { NORMAL };
        self.tick.set(animate(&self.widget, ms, move |widget, t| {
            apply(widget, from + (to - from) * t);
            if t >= 1. {
                widget.set_visible(visible);
            }
        }));
    }
}
