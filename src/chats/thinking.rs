//! The mark shown while the assistant works: a small liquid orb made of
//! three translucent layers whose outlines ripple at different speeds, so
//! the shape keeps folding into itself, beside a status line that a soft
//! highlight sweeps across.
use crate::{transitions, view::styled};
use gtk::{
    cairo,
    glib::{self, ControlFlow, markup_escape_text},
    prelude::*,
};
use std::{
    cell::{Cell, RefCell},
    f64::consts::TAU,
    rc::Rc,
};

/// The pose used when the mark is not moving.
const STILL: f64 = 1.3;
const POINTS: usize = 72;

pub struct Thinking {
    pub row: gtk::Box,
    label: gtk::Label,
    orb: gtk::DrawingArea,
    text: Rc<RefCell<String>>,
    live: Rc<Cell<bool>>,
}

impl Thinking {
    /// A mark `size` pixels across, followed by a status line.
    pub fn new(size: i32) -> Self {
        let row = styled(gtk::Box::new(gtk::Orientation::Horizontal, 8), "thinking");
        row.set_halign(gtk::Align::Start);
        let live = Rc::new(Cell::new(true));
        let orb = gtk::DrawingArea::new();
        orb.set_size_request(size, size);
        orb.set_valign(gtk::Align::Center);
        orb.connect_draw(glib::clone!(@strong live => move |area, cr| {
            let t = if live.get() { seconds(area) } else { STILL };
            draw(area, cr, t);
            glib::Propagation::Proceed
        }));
        row.add(&orb);
        let label = styled(gtk::Label::new(None), "thinking-text");
        label.set_ellipsize(gtk::pango::EllipsizeMode::End);
        label.set_xalign(0.);
        row.add(&label);
        let text = Rc::new(RefCell::new(String::new()));
        let shimmer = label.downgrade();
        let words = text.clone();
        let running = live.clone();
        orb.add_tick_callback(move |area, _| {
            if !running.get() {
                return ControlFlow::Break;
            }
            if !animated() {
                return ControlFlow::Continue;
            }
            area.queue_draw();
            if let Some(label) = shimmer.upgrade() {
                label.set_markup(&sweep(&words.borrow(), seconds(area)));
            }
            ControlFlow::Continue
        });
        Self {
            row,
            label,
            orb,
            text,
            live,
        }
    }

    /// Shows `text` beside the mark; empty text leaves only the mark.
    pub fn set_text(&self, text: &str) {
        let text = text.trim().trim_end_matches(['…', '.']).to_owned();
        self.label.set_visible(!text.is_empty());
        self.label.set_text(&text);
        self.text.replace(text);
    }

    /// Settles the mark into its resting pose and shows `text` plainly.
    pub fn stop(&self, text: &str) {
        self.live.set(false);
        self.set_text(text);
        self.orb.queue_draw();
    }
}

fn animated() -> bool {
    transitions::duration(transitions::QUICK) > 0
}

/// Seconds since an arbitrary start, or the still pose when motion is off.
fn seconds(widget: &impl IsA<gtk::Widget>) -> f64 {
    if !animated() {
        return STILL;
    }
    let speed = f64::from(transitions::duration(1000)) / 1000.;
    let micros = widget
        .frame_clock()
        .map_or_else(glib::monotonic_time, |clock| clock.frame_time());
    micros as f64 / 1_000_000. / speed
}

/// Status text with a soft highlight band that travels left to right.
fn sweep(text: &str, t: f64) -> String {
    let chars = text.chars().collect::<Vec<_>>();
    let span = chars.len() as f64 + 8.;
    let center = (t / 1.8).fract() * span - 4.;
    chars
        .iter()
        .enumerate()
        .map(|(i, c)| {
            let distance = (i as f64 - center) / 2.6;
            let alpha = 55. + 45. * (-distance * distance).exp();
            format!(
                "<span fgalpha=\"{}%\">{}</span>",
                alpha.round() as u32,
                markup_escape_text(&c.to_string())
            )
        })
        .collect()
}

/// The outline of layer `layer` at angle `angle`, as a fraction of the base
/// radius: three waves of different counts drift at their own speeds.
fn ripple(layer: f64, angle: f64, t: f64) -> f64 {
    1. + 0.13 * (2. * angle + t * 1.7 + layer).sin()
        + 0.09 * (3. * angle - t * 2.3 + 2. * layer).sin()
        + 0.05 * (5. * angle + t * 1.1 + 3. * layer).sin()
        + 0.04 * (t * 2. + layer).sin()
}

fn draw(area: &gtk::DrawingArea, cr: &cairo::Context, t: f64) {
    let Some(deep) = area.style_context().lookup_color("ryn_primary") else {
        return;
    };
    // ryn's violet, with magenta and sky layers for an iridescent mix.
    let colors = [
        (deep.red(), deep.green(), deep.blue()),
        (0.88, 0.36, 0.71),
        (0.25, 0.72, 0.91),
    ];
    let size = f64::from(area.allocated_width().min(area.allocated_height()));
    let mid = size / 2.;
    let base = size * 0.3;
    cr.translate(mid, mid);

    let glow = cairo::RadialGradient::new(0., 0., base * 0.4, 0., 0., mid);
    glow.add_color_stop_rgba(0., deep.red(), deep.green(), deep.blue(), 0.22);
    glow.add_color_stop_rgba(1., deep.red(), deep.green(), deep.blue(), 0.);
    let _ = cr.set_source(&glow);
    cr.arc(0., 0., mid, 0., TAU);
    let _ = cr.fill();

    for (layer, &(red, green, blue)) in colors.iter().enumerate() {
        let layer = layer as f64;
        let drift = layer * TAU / 3.;
        let (cx, cy) = (
            (t * 0.9 + drift).cos() * size * 0.06,
            (t * 1.1 + drift).sin() * size * 0.06,
        );
        let spin = t * 0.4 + drift;
        for i in 0..=POINTS {
            let angle = i as f64 / POINTS as f64 * TAU;
            let radius = base * ripple(layer, angle + spin, t);
            let (x, y) = (cx + radius * angle.cos(), cy + radius * angle.sin());
            if i == 0 {
                cr.move_to(x, y);
            } else {
                cr.line_to(x, y);
            }
        }
        cr.close_path();
        let fill = cairo::RadialGradient::new(cx, cy, 0., cx, cy, base * 1.3);
        fill.add_color_stop_rgba(0., red, green, blue, 0.75);
        fill.add_color_stop_rgba(1., red, green, blue, 0.25);
        let _ = cr.set_source(&fill);
        let _ = cr.fill();
    }

    let (hx, hy) = (-base * 0.35, -base * 0.4);
    let shine = cairo::RadialGradient::new(hx, hy, 0., hx, hy, base * 0.55);
    shine.add_color_stop_rgba(0., 1., 1., 1., 0.45);
    shine.add_color_stop_rgba(1., 1., 1., 1., 0.);
    let _ = cr.set_source(&shine);
    cr.arc(hx, hy, base * 0.55, 0., TAU);
    let _ = cr.fill();
}

#[cfg(test)]
mod tests {
    use super::{ripple, sweep};

    #[test]
    fn sweep_brightens_text_near_the_band() {
        let markup = sweep("ab<", 0.);
        assert_eq!(markup.matches("<span").count(), 3);
        assert!(markup.contains("&lt;"));
        let alphas = |t| {
            sweep("Thinking", t)
                .split("fgalpha=\"")
                .skip(1)
                .map(|s| s.split('%').next().unwrap().parse::<u32>().unwrap())
                .collect::<Vec<_>>()
        };
        let start = alphas(0.9);
        let later = alphas(1.5);
        assert!(start.iter().all(|a| (55..=100).contains(a)));
        let peak = |a: &[u32]| a.iter().enumerate().max_by_key(|(_, v)| **v).unwrap().0;
        assert!(peak(&later) > peak(&start));
    }

    #[test]
    fn ripples_stay_inside_the_mark() {
        for layer in 0..3 {
            for step in 0..200 {
                let r = ripple(
                    f64::from(layer),
                    f64::from(step) * 0.1,
                    f64::from(step) * 0.37,
                );
                assert!((0.65..=1.35).contains(&r), "{r}");
            }
        }
    }
}
