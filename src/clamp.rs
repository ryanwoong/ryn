//! A container that caps its child's width and centers it, like
//! libadwaita's `AdwClamp`, so chat content keeps a readable column on wide
//! windows while still shrinking with narrow ones.
use gtk::{glib, prelude::*, subclass::prelude::*};

/// The reading column width ChatGPT and Claude use (48rem).
pub const COLUMN: i32 = 768;

mod imp {
    use super::*;
    use std::cell::Cell;

    #[derive(Default)]
    pub struct Clamp {
        pub max: Cell<i32>,
    }

    #[glib::object_subclass]
    impl ObjectSubclass for Clamp {
        const NAME: &'static str = "RynClamp";
        type Type = super::Clamp;
        type ParentType = gtk::Bin;
    }

    impl ObjectImpl for Clamp {}

    impl Clamp {
        fn child(&self) -> Option<gtk::Widget> {
            self.obj().child().filter(|c| c.get_visible())
        }
    }

    impl WidgetImpl for Clamp {
        fn request_mode(&self) -> gtk::SizeRequestMode {
            gtk::SizeRequestMode::HeightForWidth
        }
        fn preferred_width(&self) -> (i32, i32) {
            self.child().map_or((0, 0), |c| {
                let (min, natural) = c.preferred_width();
                (min, natural.min(self.max.get()).max(min))
            })
        }
        fn preferred_height(&self) -> (i32, i32) {
            let (_, width) = self.preferred_width();
            self.preferred_height_for_width(width)
        }
        fn preferred_height_for_width(&self, width: i32) -> (i32, i32) {
            self.child().map_or((0, 0), |c| {
                c.preferred_height_for_width(width.min(self.max.get()))
            })
        }
        fn preferred_width_for_height(&self, _height: i32) -> (i32, i32) {
            self.preferred_width()
        }
        fn size_allocate(&self, allocation: &gtk::Allocation) {
            self.obj().set_allocation(allocation);
            let Some(child) = self.child() else { return };
            let (min, _) = child.preferred_width();
            let width = allocation.width().min(self.max.get()).max(min);
            let x = allocation.x() + (allocation.width() - width).max(0) / 2;
            child.size_allocate(&gtk::Allocation::new(
                x,
                allocation.y(),
                width,
                allocation.height(),
            ));
        }
    }

    impl ContainerImpl for Clamp {}
    impl BinImpl for Clamp {}
}

glib::wrapper! {
    pub struct Clamp(ObjectSubclass<imp::Clamp>)
        @extends gtk::Bin, gtk::Container, gtk::Widget;
}

impl Clamp {
    /// Wraps `child`, which is centered and at most `max` pixels wide. A
    /// child that manages its own visibility takes the clamp with it.
    pub fn new(child: &impl IsA<gtk::Widget>, max: i32) -> Self {
        let clamp: Self = glib::Object::new();
        clamp.imp().max.set(max);
        clamp.add(child);
        if child.as_ref().is_no_show_all() {
            clamp.set_no_show_all(true);
            // `get_visible` is the child's own flag; `is_visible` would also
            // need the hidden clamp to be visible, so it never turns true.
            clamp.set_visible(child.get_visible());
            child.connect_visible_notify(glib::clone!(@weak clamp => move |child| {
                clamp.set_visible(child.get_visible());
            }));
        }
        clamp
    }
}
