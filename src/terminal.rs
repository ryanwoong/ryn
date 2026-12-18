use crate::{profile::Launch, theme::Theme};
use gtk::{
    gdk,
    glib::{self, translate::*},
    pango,
    prelude::*,
};
use std::{
    ffi::{c_char, c_void},
    path::Path,
    ptr,
};

type Widget = *mut gtk::ffi::GtkWidget;
type SpawnCallback = unsafe extern "C" fn(Widget, i32, *mut glib::ffi::GError, *mut c_void);
const VTE_SPAWN_NO_PARENT_ENVV: u32 = 1 << 25;

#[link(name = "libvte-2.91.so.0", kind = "dylib", modifiers = "+verbatim")]
unsafe extern "C" {
    fn vte_terminal_new() -> Widget;
    fn vte_terminal_set_scrollback_lines(term: Widget, lines: std::ffi::c_long);
    fn vte_terminal_set_font(term: Widget, font: *const pango::ffi::PangoFontDescription);
    fn vte_terminal_set_colors(
        term: Widget,
        fg: *const gdk::ffi::GdkRGBA,
        bg: *const gdk::ffi::GdkRGBA,
        palette: *const gdk::ffi::GdkRGBA,
        size: usize,
    );
    fn vte_terminal_copy_clipboard_format(term: Widget, format: i32);
    fn vte_terminal_paste_clipboard(term: Widget);
    fn vte_terminal_spawn_async(
        term: Widget,
        pty_flags: u32,
        cwd: *const c_char,
        argv: *mut *mut c_char,
        env: *mut *mut c_char,
        flags: u32,
        setup: *const c_void,
        setup_data: *mut c_void,
        destroy: *const c_void,
        timeout: i32,
        cancellable: *mut c_void,
        callback: SpawnCallback,
        data: *mut c_void,
    );
}

pub struct Terminal(gtk::Widget);

impl Terminal {
    pub fn new(theme: Theme) -> Self {
        let font = pango::FontDescription::from_string("JetBrains Mono 11");
        let widget: gtk::Widget = unsafe {
            let term = vte_terminal_new();
            vte_terminal_set_font(term, font.to_glib_none().0);
            vte_terminal_set_scrollback_lines(term, 20000);
            from_glib_none(term)
        };
        widget.connect_key_press_event(|terminal, event| {
            if event
                .state()
                .contains(gdk::ModifierType::CONTROL_MASK | gdk::ModifierType::SHIFT_MASK)
            {
                match event.keyval() {
                    gdk::keys::constants::C => unsafe {
                        vte_terminal_copy_clipboard_format(terminal.as_ptr(), 1)
                    },
                    gdk::keys::constants::V => unsafe {
                        vte_terminal_paste_clipboard(terminal.as_ptr())
                    },
                    _ => return glib::Propagation::Proceed,
                }
                return glib::Propagation::Stop;
            }
            glib::Propagation::Proceed
        });
        let terminal = Self(widget);
        terminal.set_theme(theme);
        terminal
    }

    pub fn set_theme(&self, theme: Theme) {
        let (fg, bg, colors) = match theme {
            Theme::Light => (
                "#222230",
                "#ffffff",
                [
                    "#242431", "#b6283d", "#197244", "#865900", "#225cb6", "#85419a", "#006c77",
                    "#525364", "#68687a", "#cf334a", "#168052", "#a36900", "#365cd1", "#9840af",
                    "#05798a", "#727382",
                ],
            ),
            Theme::Dark => (
                "#e0e1eb",
                "#111216",
                [
                    "#797c8f", "#fd818e", "#7cd7ae", "#edc479", "#85bdff", "#d5a0ff", "#76d5df",
                    "#e0e1eb", "#9293a6", "#ff99a4", "#90efbe", "#ffda90", "#a6cfff", "#e4beff",
                    "#91e3ee", "#ffffff",
                ],
            ),
        };
        let fg = gdk::RGBA::parse(fg).unwrap();
        let bg = gdk::RGBA::parse(bg).unwrap();
        let palette = colors.map(|hex| {
            let color = gdk::RGBA::parse(hex).unwrap();
            gdk::ffi::GdkRGBA {
                red: color.red(),
                green: color.green(),
                blue: color.blue(),
                alpha: 1.,
            }
        });
        unsafe {
            vte_terminal_set_colors(
                self.0.as_ptr(),
                fg.to_glib_none().0,
                bg.to_glib_none().0,
                palette.as_ptr(),
                palette.len(),
            );
        }
    }

    pub fn widget(&self) -> &gtk::Widget {
        &self.0
    }

    pub fn spawn(
        &self,
        folder: &Path,
        launch: Launch,
        on_start: impl FnOnce(i32) + 'static,
        on_end: impl Fn(String) + 'static,
    ) {
        let env: Vec<_> = launch
            .environment
            .into_iter()
            .map(|(mut name, value)| {
                name.push("=");
                name.push(value);
                name
            })
            .collect();
        let end = std::rc::Rc::new(on_end);
        let exited = end.clone();
        self.0.connect_local("child-exited", false, move |values| {
            let status = values[1].get::<i32>().unwrap_or_default();
            use std::os::unix::process::ExitStatusExt;
            let status = std::process::ExitStatus::from_raw(status);
            exited(format!("Session ended ({status})"));
            None
        });

        struct Callbacks {
            start: Box<dyn FnOnce(i32)>,
            error: std::rc::Rc<dyn Fn(String)>,
        }
        unsafe extern "C" fn spawned(
            _: Widget,
            pid: i32,
            error: *mut glib::ffi::GError,
            data: *mut c_void,
        ) {
            // VTE calls this exactly once, including when the terminal has been destroyed.
            let callbacks = unsafe { Box::from_raw(data.cast::<Callbacks>()) };
            if !error.is_null() {
                let error: glib::Error = unsafe { from_glib_none(error) };
                (callbacks.error)(format!("Couldn’t start session ({error})"));
            } else {
                (callbacks.start)(pid);
            }
        }
        let callback = Box::new(Callbacks {
            start: Box::new(on_start),
            error: end,
        });
        unsafe {
            vte_terminal_spawn_async(
                self.0.as_ptr(),
                0,
                folder.to_glib_none().0,
                launch.argv.to_glib_none().0,
                env.to_glib_none().0,
                VTE_SPAWN_NO_PARENT_ENVV,
                ptr::null(),
                ptr::null_mut(),
                ptr::null(),
                -1,
                ptr::null_mut(),
                spawned,
                Box::into_raw(callback).cast(),
            );
        }
    }
}
