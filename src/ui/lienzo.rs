// Un DrawingArea que puede pintar fuera de su borde: la luz de la portada y el eco de la flor.

use gtk::prelude::*;
use gtk::subclass::prelude::*;
use gtk::{glib, graphene};
use std::cell::OnceCell;

type Paint = Box<dyn Fn(&gtk::Snapshot, f32, f32)>;

mod imp {
    use super::*;

    #[derive(Default)]
    pub struct Lienzo(pub OnceCell<Paint>);

    #[glib::object_subclass]
    impl ObjectSubclass for Lienzo {
        const NAME: &'static str = "SpotyLienzo";
        type Type = super::Lienzo;
        type ParentType = gtk::DrawingArea;
    }

    impl ObjectImpl for Lienzo {}
    impl DrawingAreaImpl for Lienzo {}

    impl WidgetImpl for Lienzo {
        fn snapshot(&self, snapshot: &gtk::Snapshot) {
            if let Some(paint) = self.0.get() {
                paint(snapshot, self.obj().width() as f32, self.obj().height() as f32);
            }
        }
    }
}

glib::wrapper! {
    pub struct Lienzo(ObjectSubclass<imp::Lienzo>)
        @extends gtk::DrawingArea, gtk::Widget,
        @implements gtk::Accessible, gtk::Buildable, gtk::ConstraintTarget;
}

impl Lienzo {
    pub fn new(size: i32) -> Lienzo {
        glib::Object::builder().property("content-width", size).property("content-height", size).build()
    }

    /// Se llama una sola vez.
    pub fn set_paint(&self, paint: impl Fn(&gtk::Snapshot, f32, f32) + 'static) {
        let _ = self.imp().0.set(Box::new(paint));
    }
}

/// El cuadro del widget con `extra` de aire por lado.
pub fn around(width: f32, height: f32, extra: f32) -> graphene::Rect {
    graphene::Rect::new(-extra, -extra, width + 2.0 * extra, height + 2.0 * extra)
}
