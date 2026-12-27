// SPDX-License-Identifier: GPL-3.0-or-later

//! Pages in a narrow window, as on a phone, and in a low one, as on a phone held sideways or with
//! its keyboard open: smaller, and without the big icon where it would push the rest out of sight.

use std::{cell::RefCell, rc::Rc};

use adw::prelude::*;
use gtk::{glib, glib::clone};

const NARROW: &str = "max-width: 400sp";
const LOW: &str = "max-height: 400sp";
/// Low, but with room for two columns.
const LOW_AND_WIDE: &str = "max-height: 400sp and min-width: 420sp";

/// Where `fit_low` puts the parts of a page.
const LIST: &str = "list";
const BUTTONS: &str = "buttons";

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

/// Like `fit`, for a page that has to fit without scrolling in a window that is low, but not
/// narrow: closer together there, and with the list beside the title and the buttons. The parts
/// go below the title of `status`.
pub fn fit_low(
    status: &adw::StatusPage,
    list: Option<&gtk::ListBox>,
    buttons: &impl IsA<gtk::Widget>,
) -> adw::BreakpointBin {
    let below = if list.is_some() {
        Below::List
    } else {
        Below::Buttons
    };
    let bin = fit(status, below);
    bin.set_child(gtk::Widget::NONE);

    let content = gtk::Box::new(gtk::Orientation::Vertical, 12);
    let columns = gtk::Box::new(gtk::Orientation::Horizontal, 0);
    let heading = column(&low_heading(status));
    heading.set_hexpand(list.is_none());
    columns.append(&heading);
    if list.is_some() {
        content.append(&adw::LayoutSlot::new(LIST));
        let slot = adw::LayoutSlot::new(LIST);
        slot.set_margin_end(12);
        let list = column(&slot);
        list.set_hexpand(true);
        columns.append(&list);
    }
    content.append(&adw::LayoutSlot::new(BUTTONS));
    status.set_child(Some(&content));

    let clamp = adw::Clamp::builder()
        .maximum_size(800)
        .tightening_threshold(800)
        .child(&columns)
        .build();
    let view = adw::MultiLayoutView::new();
    let normal = adw::Layout::new(status);
    let low = adw::Layout::new(&clamp);
    view.add_layout(normal.clone());
    view.add_layout(low.clone());
    if let Some(list) = list {
        view.set_child(LIST, list);
    }
    view.set_child(BUTTONS, buttons);
    bin.set_child(Some(&view));

    let breakpoint = breakpoint(LOW_AND_WIDE);
    breakpoint.connect_apply(clone!(
        #[weak]
        view,
        #[weak]
        low,
        move |_| view.set_layout(&low)
    ));
    breakpoint.connect_unapply(clone!(
        #[weak]
        view,
        #[weak]
        normal,
        move |_| view.set_layout(&normal)
    ));
    bin.add_breakpoint(breakpoint);
    bin
}

/// The title and the description of `status`, and the buttons.
fn low_heading(status: &adw::StatusPage) -> gtk::Box {
    let label = |property, class| {
        let label = gtk::Label::builder()
            .use_markup(property == "description")
            .justify(gtk::Justification::Center)
            .wrap(true)
            .wrap_mode(gtk::pango::WrapMode::WordChar)
            .css_classes([class])
            .build();
        status
            .bind_property(property, &label, "label")
            .sync_create()
            .build();
        label
    };
    let heading = gtk::Box::builder()
        .orientation(gtk::Orientation::Vertical)
        .spacing(6)
        .margin_start(12)
        .margin_end(12)
        .build();
    heading.append(&label("title", "title-2"));
    heading.append(&label("description", "body"));
    let buttons = adw::LayoutSlot::new(BUTTONS);
    buttons.set_margin_top(6);
    heading.append(&buttons);
    heading
}

/// Scrolls by itself, if it has to.
fn column(content: &impl IsA<gtk::Widget>) -> gtk::ScrolledWindow {
    content.set_valign(gtk::Align::Center);
    content.set_margin_top(6);
    content.set_margin_bottom(6);
    gtk::ScrolledWindow::builder()
        .hscrollbar_policy(gtk::PolicyType::Never)
        .child(content)
        .build()
}

fn hide_icon(status: &adw::StatusPage, hidden: &RefCell<Option<glib::GString>>) {
    if let Some(icon) = status.icon_name() {
        hidden.replace(Some(icon));
        status.set_icon_name(None);
    }
}
