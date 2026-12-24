use crate::profile::Profile;
use cairo::{Context, Filter, Format, ImageSurface, LineCap, LineJoin};
use gtk::{Align, DrawingArea, glib, prelude::*};
use std::f64::consts::PI;

#[derive(Clone, Copy)]
pub enum Icon {
    Mark,
    Alert,
    File,
    Up,
    Down,
    Moon,
    Settings,
    Chevron,
    ChevronLeft,
    ChevronRight,
    Sun,
    Folder,
    Plus,
    Minimize,
    Maximize,
    Close,
    Shell,
    Panel,
    Arrow,
    Back,
    Send,
    Stop,
    Tasks,
    Activity,
    Home,
    History,
    Archive,
    Database,
    Agents,
    Refresh,
    Edit,
    Copy,
    Check,
    Search,
    Welcome,
    Claude,
    Codex,
    Shield,
    Plan,
    Sparkle,
    Lock,
    Bolt,
    Eye,
    Branch,
    PullRequest,
}
use Icon::*;

pub fn agent(profile: Profile, size: i32) -> DrawingArea {
    icon(
        match profile {
            Profile::Claude => Claude,
            Profile::Native => Mark,
            Profile::Codex => Codex,
            Profile::Shell | Profile::Custom => Shell,
        },
        size,
    )
}

pub fn surface(shape: Icon, size: i32) -> ImageSurface {
    let surface = ImageSurface::create(Format::ARgb32, size, size).unwrap();
    let c = Context::new(&surface).unwrap();
    paint(shape, &c, size);
    surface
}

pub fn tinted(shape: Icon, size: i32, widget: &impl IsA<gtk::Widget>) -> gtk::gdk_pixbuf::Pixbuf {
    let surface = ImageSurface::create(Format::ARgb32, size, size).unwrap();
    let cr = Context::new(&surface).unwrap();
    let color = widget.style_context().lookup_color("ryn_icon").unwrap();
    cr.set_source_rgba(color.red(), color.green(), color.blue(), color.alpha());
    paint(shape, &cr, size);
    gtk::gdk::pixbuf_get_from_surface(&surface, 0, 0, size, size).unwrap()
}

fn paint(shape: Icon, c: &Context, size: i32) {
    c.scale(size as f64 / 24., size as f64 / 24.);
    c.set_line_width(1.75);
    c.set_line_cap(LineCap::Round);
    c.set_line_join(LineJoin::Round);
    let line = |x, y, u, v| {
        c.move_to(x, y);
        c.line_to(u, v);
    };
    match shape {
        Alert => {
            c.arc(12., 12., 9., 0., 2. * PI);
            line(12., 7., 12., 13.);
            line(12., 16.5, 12., 16.5);
        }
        File => {
            c.move_to(5., 3.);
            c.line_to(14., 3.);
            c.line_to(19., 8.);
            c.line_to(19., 21.);
            c.line_to(5., 21.);
            c.close_path();
            line(14., 3., 14., 8.);
            c.line_to(19., 8.);
        }
        Up => {
            line(5., 11., 12., 4.);
            c.line_to(19., 11.);
            line(12., 4., 12., 20.);
        }
        Down => {
            line(5., 13., 12., 20.);
            c.line_to(19., 13.);
            line(12., 20., 12., 4.);
        }
        Settings => {
            c.translate(12., 12.);
            c.arc(0., 0., 3.3, 0., 2. * PI);
            c.new_sub_path();
            for _ in 0..8 {
                c.line_to(7.8, -2.6);
                c.line_to(9.8, -1.6);
                c.line_to(9.8, 1.6);
                c.line_to(7.8, 2.6);
                c.rotate(PI / 4.);
            }
            c.close_path();
        }
        Chevron | ChevronLeft | ChevronRight => {
            if matches!(shape, ChevronRight) {
                c.translate(0., 24.);
                c.rotate(-PI / 2.);
            } else if matches!(shape, ChevronLeft) {
                c.translate(24., 0.);
                c.rotate(PI / 2.);
            }
            line(6., 9., 12., 15.);
            c.line_to(18., 9.);
        }
        Sun => {
            c.translate(12., 12.);
            c.arc(0., 0., 4., 0., 2. * PI);
            for _ in 0..8 {
                line(7.5, 0., 10., 0.);
                c.rotate(PI / 4.);
            }
        }
        Moon => {
            c.move_to(20.5, 14.);
            c.curve_to(14., 16., 8., 10., 10., 3.5);
            c.curve_to(1., 5.5, 1., 20.8, 12., 20.8);
            c.curve_to(16., 20.8, 19.5, 18., 20.5, 14.);
        }
        Mark => {
            for (x, y, r, g) in [(2., 18., 0.65, 0.55), (10., 20., 0.48, 0.35)] {
                c.set_source_rgb(r, g, 1.);
                line(x, y, x + 7., y - 14.);
                c.rel_line_to(6., 0.);
                c.rel_line_to(-7., 14.);
                c.fill().unwrap();
            }
        }
        Folder => {
            line(3., 18., 3., 6.);
            c.curve_to(3., 4., 3., 4., 5., 4.);
            c.line_to(9., 4.);
            c.line_to(11., 7.);
            c.line_to(19., 7.);
            c.curve_to(21., 7., 21., 7., 21., 9.);
            c.line_to(21., 18.);
            c.curve_to(21., 20., 21., 20., 19., 20.);
            c.line_to(5., 20.);
            c.curve_to(3., 20., 3., 20., 3., 18.);
            line(3., 10., 21., 10.);
        }
        Plus | Minimize => {
            line(5., 12., 19., 12.);
            if matches!(shape, Plus) {
                line(12., 5., 12., 19.);
            }
        }
        Maximize => c.rectangle(5., 5., 14., 14.),
        Close => {
            line(6., 6., 18., 18.);
            line(6., 18., 18., 6.);
        }
        Codex => {
            thread_local! {
                static LOGO: ImageSurface = ImageSurface::create_from_png(&mut &include_bytes!("../assets/codex.png")[..])
                    .expect("bundled Codex logo");
            }
            LOGO.with(|logo| {
                c.scale(24. / logo.width() as f64, 24. / logo.height() as f64);
                c.set_source_surface(logo, 0., 0.).unwrap();
                c.source().set_filter(Filter::Best);
                c.paint().unwrap();
            });
        }
        Shell | Panel => {
            for (i, (x, y)) in [(19., 7.), (19., 17.), (5., 17.), (5., 7.)]
                .into_iter()
                .enumerate()
            {
                let end = i as f64 * PI / 2.;
                c.arc(x, y, 3., end - PI / 2., end);
            }
            c.close_path();
            if matches!(shape, Panel) {
                line(9., 4., 9., 20.);
            } else {
                line(7., 10., 10., 13.);
                c.line_to(7., 16.);
                line(13., 16., 16., 16.);
            }
        }
        Send => {
            c.set_line_width(2.3);
            line(12., 20., 12., 4.);
            line(5., 11., 12., 4.);
            c.line_to(19., 11.);
        }
        Stop => {
            c.rectangle(6., 6., 12., 12.);
            c.fill_preserve().unwrap();
        }
        Activity => {
            line(2., 12., 7., 12.);
            c.line_to(10., 4.);
            c.line_to(14., 20.);
            c.line_to(17., 12.);
            c.line_to(22., 12.);
        }
        Tasks => {
            for y in [7., 16.] {
                line(3., y, 5., y + 2.);
                c.line_to(9., y - 2.);
                line(13., y, 21., y);
            }
        }
        Arrow | Back => {
            if matches!(shape, Back) {
                c.translate(24., 0.);
                c.scale(-1., 1.);
            }
            line(4., 12., 20., 12.);
            line(14., 6., 20., 12.);
            c.line_to(14., 18.);
        }
        Database => {
            c.save().unwrap();
            c.translate(12., 5.);
            c.scale(1., 0.38);
            c.arc(0., 0., 8., 0., 2. * PI);
            for y in [18., 36.] {
                c.new_sub_path();
                c.arc(0., y, 8., 0., PI);
            }
            line(-8., 0., -8., 36.);
            line(8., 0., 8., 36.);
            c.restore().unwrap();
        }
        Agents => {
            c.rectangle(3., 6., 18., 14.);
            line(12., 3., 12., 6.);
            line(8., 11., 8., 13.);
            line(16., 11., 16., 13.);
            line(10., 16.5, 14., 16.5);
        }
        Refresh => {
            c.arc(12., 12., 8., -0.75, 4.35);
            line(20., 4., 20., 9.);
            c.line_to(15., 9.);
        }
        Search => {
            c.arc(10., 10., 6.5, 0., 2. * PI);
            line(15., 15., 21., 21.);
        }
        Edit => {
            line(4., 20., 5., 15.);
            c.line_to(17., 3.);
            c.line_to(21., 7.);
            c.line_to(9., 19.);
            c.close_path();
            line(14., 6., 18., 10.);
        }
        Copy => {
            // The sheet in front, then the edge of the one behind it.
            for (x, y, end) in [
                (19., 9., 0.),
                (19., 19., PI / 2.),
                (9., 19., PI),
                (9., 9., 1.5 * PI),
            ] {
                c.arc(x, y, 2., end - PI / 2., end);
            }
            c.close_path();
            c.new_sub_path();
            c.arc(5., 13., 2., PI / 2., PI);
            c.line_to(3., 5.);
            c.arc(5., 5., 2., PI, 1.5 * PI);
            c.line_to(13., 3.);
            c.arc(13., 5., 2., 1.5 * PI, 2. * PI);
        }
        Check => {
            line(5., 12.5, 10., 17.5);
            c.line_to(19., 7.);
        }
        Archive => {
            c.rectangle(3., 4., 18., 4.);
            line(5., 8., 5., 20.);
            c.line_to(19., 20.);
            c.line_to(19., 8.);
            line(10., 12., 14., 12.);
        }
        History => {
            c.arc(12., 12., 9., -2.65, 2.65);
            line(3.5, 3., 3.5, 8.);
            c.line_to(8.5, 8.);
            line(12., 7., 12., 12.);
            c.line_to(15.5, 14.);
        }
        Home => {
            line(3., 10., 12., 3.);
            c.line_to(21., 10.);
            c.line_to(21., 20.);
            c.line_to(15., 20.);
            c.line_to(15., 14.);
            c.line_to(9., 14.);
            c.line_to(9., 20.);
            c.line_to(3., 20.);
            c.close_path();
        }
        Shield => {
            c.move_to(12., 3.);
            c.line_to(19., 6.);
            c.line_to(19., 11.);
            c.curve_to(19., 16., 16., 19.5, 12., 21.);
            c.curve_to(8., 19.5, 5., 16., 5., 11.);
            c.line_to(5., 6.);
            c.close_path();
        }
        Plan => {
            c.rectangle(5., 5., 14., 16.);
            c.rectangle(9., 3., 6., 4.);
            line(8.5, 11.5, 15.5, 11.5);
            line(8.5, 15.5, 13., 15.5);
        }
        Sparkle => {
            c.move_to(11., 3.);
            c.curve_to(11.8, 8.2, 13.8, 10.2, 19., 11.);
            c.curve_to(13.8, 11.8, 11.8, 13.8, 11., 19.);
            c.curve_to(10.2, 13.8, 8.2, 11.8, 3., 11.);
            c.curve_to(8.2, 10.2, 10.2, 8.2, 11., 3.);
            c.close_path();
            line(19., 16., 19., 21.);
            line(16.5, 18.5, 21.5, 18.5);
        }
        Lock => {
            c.rectangle(5., 11., 14., 10.);
            c.move_to(8., 11.);
            c.line_to(8., 7.);
            c.arc(12., 7., 4., PI, 2. * PI);
            c.line_to(16., 11.);
            line(12., 15., 12., 17.);
        }
        Bolt => {
            c.move_to(13., 2.);
            c.line_to(5., 13.5);
            c.line_to(11.5, 13.5);
            c.line_to(10.5, 22.);
            c.line_to(19., 10.5);
            c.line_to(12.5, 10.5);
            c.close_path();
        }
        Eye => {
            c.move_to(2.5, 12.);
            c.curve_to(5., 7., 8.5, 5., 12., 5.);
            c.curve_to(15.5, 5., 19., 7., 21.5, 12.);
            c.curve_to(19., 17., 15.5, 19., 12., 19.);
            c.curve_to(8.5, 19., 5., 17., 2.5, 12.);
            c.close_path();
            c.new_sub_path();
            c.arc(12., 12., 3., 0., 2. * PI);
        }
        Branch => {
            for (x, y) in [(7., 5.), (7., 19.), (17., 6.)] {
                c.new_sub_path();
                c.arc(x, y, 2.2, 0., 2. * PI);
            }
            line(7., 7.2, 7., 16.8);
            c.move_to(17., 8.2);
            c.curve_to(17., 13., 7., 11.5, 7., 16.8);
        }
        PullRequest => {
            for (x, y) in [(6., 5.), (6., 19.), (18., 19.)] {
                c.new_sub_path();
                c.arc(x, y, 2.2, 0., 2. * PI);
            }
            line(6., 7.2, 6., 16.8);
            c.move_to(18., 16.8);
            c.line_to(18., 9.);
            c.curve_to(18., 6.5, 16.5, 5., 14., 5.);
            line(16.5, 2.5, 14., 5.);
            c.line_to(16.5, 7.5);
        }
        Welcome => welcome(c),
        Claude => {
            c.set_line_width(2.25);
            c.translate(12., 12.);
            for _ in 0..6 {
                line(-10., 0., 10., 0.);
                c.rotate(PI / 6.);
            }
        }
    }
    c.stroke().unwrap();
}

pub fn icon(shape: Icon, size: i32) -> DrawingArea {
    let area = DrawingArea::new();
    area.set_size_request(size, size);
    area.set_halign(Align::Center);
    area.set_valign(Align::Center);
    area.style_context().add_class(match shape {
        Claude => "claude",
        Arrow => "arrow",
        _ => "glyph",
    });
    area.connect_draw(move |widget, context| {
        let color = widget.style_context().color(widget.state_flags());
        context.set_source_rgba(color.red(), color.green(), color.blue(), color.alpha());
        paint(shape, context, size);
        glib::Propagation::Stop
    });
    area
}

fn welcome(c: &Context) {
    use gtk::cairo::LinearGradient;
    c.set_source_rgba(0.53, 0.41, 0.94, 0.14);
    c.arc(12., 12., 10.6, 0., PI * 2.);
    c.fill().unwrap();

    c.set_source_rgb(0.40, 0.27, 0.84);
    c.move_to(4., 8.);
    c.curve_to(4., 6., 4., 6., 6., 6.);
    c.line_to(9., 6.);
    c.line_to(11., 8.);
    c.line_to(18., 8.);
    c.curve_to(20., 8., 20., 8., 20., 10.);
    c.line_to(19., 18.);
    c.line_to(5., 18.);
    c.fill().unwrap();

    c.save().unwrap();
    c.translate(7., 7.);
    c.rotate(-0.12);
    c.set_source_rgb(0.98, 0.97, 1.);
    c.rectangle(0., 0., 11., 9.);
    c.fill().unwrap();
    c.set_source_rgb(0.8, 0.76, 1.);
    c.set_line_width(0.55);
    for y in [1.6, 3.1] {
        c.move_to(1.5, y);
        c.line_to(8.5, y);
        c.stroke().unwrap();
    }
    c.restore().unwrap();

    let front = LinearGradient::new(8., 10., 13., 19.);
    front.add_color_stop_rgb(0., 0.72, 0.65, 1.);
    front.add_color_stop_rgb(1., 0.47, 0.34, 0.93);
    c.set_source(&front).unwrap();
    c.move_to(4., 10.);
    c.line_to(20., 10.);
    c.curve_to(21., 10., 21., 10.5, 20.8, 11.5);
    c.line_to(19.6, 17.);
    c.curve_to(19.4, 18.3, 19., 18.7, 17.6, 18.7);
    c.line_to(6.4, 18.7);
    c.curve_to(5., 18.7, 4.6, 18.3, 4.4, 17.);
    c.line_to(3.2, 11.5);
    c.curve_to(3., 10.5, 3., 10., 4., 10.);
    c.fill().unwrap();

    c.set_source_rgb(1., 1., 1.);
    for x in [9., 12.] {
        c.move_to(x, 16.);
        c.rel_line_to(1.7, -3.4);
        c.rel_line_to(2., 0.);
        c.rel_line_to(-1.7, 3.4);
        c.fill().unwrap();
    }
    c.set_source_rgb(0.6, 0.47, 1.);
    for (x, y, r) in [(2.4, 5.0, 1.), (20.9, 4.8, 1.5), (22., 17., 0.85)] {
        c.save().unwrap();
        c.translate(x, y);
        c.move_to(0., -r);
        for _ in 0..4 {
            c.curve_to(0., -r * 0.25, r * 0.25, 0., r, 0.);
            c.rotate(PI / 2.);
        }
        c.fill().unwrap();
        c.restore().unwrap();
    }
}
