// SPDX-License-Identifier: GPL-3.0-or-later

//! Draws once, too faintly to be seen, what moving pages are made of.
//!
//! The graphics driver compiles a program for each kind of shape when it is drawn for the first
//! time. After installing Beam, or updating the driver, that took up to 230 ms in the middle of the
//! first animations (`build-aux/pomiar-plynnosci.py`). Later the driver has them in its cache. This
//! has to be in the window itself, as the programs are different outside of it.

use std::time::Duration;

use adw::{prelude::*, subclass::prelude::*};
use gtk::{gdk, gdk::RGBA, glib, glib::clone, graphene, gsk, prelude::SnapshotExtManual};

const START: Duration = Duration::from_millis(150);
const END: Duration = Duration::from_millis(100);
const SIZE: f32 = 64.0;
/// Just above what is skipped as invisible.
const FAINT: f32 = 0.7 / 255.0;

/// Shows the shapes over `overlay`, for a moment after the window has appeared. Not with Cairo,
/// which draws without programs of the graphics driver.
pub fn warm_up(overlay: &gtk::Overlay) {
    let renderer = overlay.native().and_then(|native| native.renderer());
    if renderer.is_some_and(|renderer| renderer.is::<gsk::CairoRenderer>()) {
        return;
    }
    glib::timeout_add_local_once(
        START,
        clone!(
            #[weak]
            overlay,
            move || {
                let picture = gtk::Picture::for_paintable(&glib::Object::new::<Shapes>());
                picture.set_can_target(false);
                picture.set_halign(gtk::Align::Center);
                picture.set_valign(gtk::Align::Center);
                picture.set_accessible_role(gtk::AccessibleRole::Presentation);
                overlay.add_overlay(&picture);
                glib::timeout_add_local_once(END, move || overlay.remove_overlay(&picture));
            }
        ),
    );
}

mod imp {
    use super::*;

    #[derive(Default)]
    pub struct Shapes;

    #[glib::object_subclass]
    impl ObjectSubclass for Shapes {
        const NAME: &'static str = "BeamShapes";
        type Type = super::Shapes;
        type Interfaces = (gdk::Paintable,);
    }

    impl ObjectImpl for Shapes {}

    impl PaintableImpl for Shapes {
        fn intrinsic_width(&self) -> i32 {
            SIZE as i32
        }

        fn intrinsic_height(&self) -> i32 {
            SIZE as i32
        }

        fn snapshot(&self, snapshot: &gdk::Snapshot, _: f64, _: f64) {
            let snapshot = snapshot
                .downcast_ref::<gtk::Snapshot>()
                .expect("a GTK snapshot");
            let all = graphene::Rect::new(0.0, 0.0, SIZE, SIZE);
            let corners = gsk::RoundedRect::from_rect(all, 15.0);
            let half = graphene::Rect::new(0.0, 0.0, SIZE / 2.0, SIZE);
            // Its edge goes through the corners.
            let moved = graphene::Rect::new(5.0, 0.0, SIZE / 2.0, SIZE);

            shapes(snapshot, &all);
            // A moving page is cut off by the edges and by the rounded corners of the window.
            snapshot.push_clip(&half);
            shapes(snapshot, &all);
            snapshot.pop();
            snapshot.push_rounded_clip(&corners);
            shapes(snapshot, &all);
            snapshot.push_clip(&moved);
            shapes(snapshot, &moved);
            // And its content by what can be scrolled.
            snapshot.push_clip(&graphene::Rect::new(0.0, 8.0, SIZE, SIZE / 2.0));
            shapes(snapshot, &all);
            snapshot.pop();
            snapshot.pop();
            snapshot.pop();
        }
    }
}

glib::wrapper! {
    pub struct Shapes(ObjectSubclass<imp::Shapes>) @implements gdk::Paintable;
}

fn shapes(snapshot: &gtk::Snapshot, area: &graphene::Rect) {
    let color = |part: f32| RGBA::new(0.5, 0.5, 0.5, FAINT * part);
    let round = gsk::RoundedRect::from_rect(area.inset_r(1.0, 1.0), 12.0);
    // The shadow between two pages.
    let stops: Vec<_> = (0..7u8)
        .map(|i| gsk::ColorStop::new(f32::from(i) / 6.0, color(1.0 + f32::from(i) / 6.0)))
        .collect();
    let (start, end) = (
        graphene::Point::new(0.0, 0.0),
        graphene::Point::new(SIZE, 0.0),
    );
    snapshot.append_linear_gradient(area, &start, &end, &stops);
    // Buttons and lists.
    snapshot.append_outset_shadow(&round, &color(1.0), 0.0, 1.0, 1.0, 3.0);
    snapshot.append_border(&round, &[1.0; 4], &[color(1.0); 4]);
    snapshot.push_rounded_clip(&round);
    snapshot.append_color(&color(1.0), area);
    snapshot.pop();
    // Pages and buttons that fade.
    snapshot.push_opacity(0.5);
    snapshot.append_border(&round, &[1.0; 4], &[color(4.0); 4]);
    snapshot.append_color(&color(4.0), area);
    snapshot.pop();
    snapshot.push_cross_fade(0.5);
    snapshot.append_border(&round, &[1.0; 4], &[color(4.0); 4]);
    snapshot.pop();
    snapshot.append_color(&color(4.0), area);
    snapshot.pop();
}
