// SPDX-License-Identifier: GPL-3.0-or-later

//! Writes down every frame of the window, to check that pages change smoothly. Only with
//! `BEAM_FRAME_STATS=1`; `build-aux/pomiar-plynnosci.py` reads the file.
//!
//! The lines, with times in microseconds of the monotonic clock:
//! - `frame TIME WORK`: when `GdkFrameClock` has started a frame, and how long it took;
//! - `page TIME TITLE`: a page starts to show;
//! - `shown TIME TITLE`: its animation is over.

use std::{cell::Cell, env, fs::File, io::Write, rc::Rc};

use adw::prelude::*;
use gtk::{
    glib,
    glib::{clone, monotonic_time},
};

pub fn watch(window: &adw::ApplicationWindow, navs: [&adw::NavigationView; 2]) {
    if env::var_os("BEAM_FRAME_STATS").is_none() {
        return;
    }
    let path = glib::user_cache_dir().join("beam-frame-stats.txt");
    let file = match File::create(&path) {
        Ok(file) => Rc::new(file),
        Err(e) => return log::error!("Could not create {path:?}: {e}"),
    };
    log::warn!("Writing frame times to {path:?}");
    // Lines are short, so each one is a single quick write.
    let write = move |line: std::fmt::Arguments| {
        let _ = writeln!(&*file, "{line}");
    };

    for nav in navs {
        let write = write.clone();
        nav.connect_visible_page_notify(move |nav| {
            let Some(page) = nav.visible_page() else {
                return;
            };
            write(format_args!("page {} {}", monotonic_time(), page.title()));
            let (write, shown) = (write.clone(), Cell::new(false));
            page.connect_shown(move |page| {
                if !shown.replace(true) {
                    write(format_args!("shown {} {}", monotonic_time(), page.title()));
                }
            });
        });
    }
    window.connect_realize(move |window| {
        let Some(clock) = window.frame_clock() else {
            return;
        };
        let start = Rc::new(Cell::new(0));
        clock.connect_before_paint(clone!(
            #[strong]
            start,
            move |_| start.set(monotonic_time())
        ));
        let write = write.clone();
        clock.connect_after_paint(move |_| {
            let start = start.get();
            write(format_args!("frame {start} {}", monotonic_time() - start));
        });
    });
}
