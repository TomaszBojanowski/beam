// SPDX-License-Identifier: GPL-3.0-or-later

//! Pages in a narrow window, as on a phone, and in a low one, as on a phone held sideways or with
//! its keyboard open: smaller, and without the big icon where it would push the rest out of sight.

use std::{cell::RefCell, rc::Rc};

use adw::prelude::*;
use gtk::{glib, glib::clone};

const NARROW: &str = "max-width: 400sp";
const LOW: &str = "max-height: 400sp";

/// What a page has below its title.
#[derive(Clone, Copy, PartialEq)]
pub enum Below {
    Buttons,
    /// It needs all the height it can get.
    List,
}

pub fn narrow() -> adw::Breakpoint {
    breakpoint(NARROW)
}

fn breakpoint(condition: &str) -> adw::Breakpoint {
    let condition = adw::BreakpointCondition::parse(condition).expect("the condition is valid");
    adw::Breakpoint::new(condition)
}

/// Calls `change` when the page becomes small, or stops being so.
pub fn when_small(bin: &adw::BreakpointBin, change: impl Fn(bool) + 'static) {
    bin.connect_current_breakpoint_notify(move |bin| change(bin.current_breakpoint().is_some()));
}

/// Makes the page adapt to the size it gets.
pub fn fit(status: &adw::StatusPage, below: Below) -> adw::BreakpointBin {
    // As small as the window can be, without its bars.
    let bin = adw::BreakpointBin::builder()
        .width_request(360)
        .height_request(100)
        .child(status)
        .build();
    // The later one wins when both apply.
    for (condition, hides_icon) in [(NARROW, below == Below::List), (LOW, true)] {
        let breakpoint = breakpoint(condition);
        let hidden = Rc::new(RefCell::new(None::<glib::GString>));
        let handler = Rc::new(RefCell::new(None));
        breakpoint.connect_apply(clone!(
            #[weak]
            status,
            #[strong]
            hidden,
            #[strong]
            handler,
            move |_| {
                status.add_css_class("compact");
                if hides_icon {
                    hide_icon(&status, &hidden);
                    // The icon says also how a transfer has ended, so it may change.
                    let hidden = hidden.clone();
                    let id = status.connect_icon_name_notify(move |status| {
                        hide_icon(status, &hidden);
                    });
                    handler.replace(Some(id));
                }
            }
        ));
        breakpoint.connect_unapply(clone!(
            #[weak]
            status,
            move |_| {
                status.remove_css_class("compact");
                if let Some(handler) = handler.take() {
                    status.disconnect(handler);
                    status.set_icon_name(hidden.take().as_deref());
                }
            }
        ));
        bin.add_breakpoint(breakpoint);
    }
    bin
}

fn hide_icon(status: &adw::StatusPage, hidden: &RefCell<Option<glib::GString>>) {
    if let Some(icon) = status.icon_name() {
        hidden.replace(Some(icon));
        status.set_icon_name(None);
    }
}
