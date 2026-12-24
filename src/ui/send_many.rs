// SPDX-License-Identifier: GPL-3.0-or-later

//! The page of sending to several devices at once, with the progress of each of them and, at the
//! end, how it has gone.

use std::{
    cell::{Cell, RefCell},
    rc::Rc,
};

use adw::prelude::*;
use gettextrs::{gettext, ngettext};
use gtk::{glib, glib::clone};
use tokio_util::sync::CancellationToken;

use super::{
    button_row,
    layout::Below,
    pages::Pages,
    pill_button, progress_bar,
    send::{Outcome, describe_receiver, device_icon},
    set_accessible_name, shown_name, status_page, suggested_button,
};
use crate::{
    event::Device,
    i18n::{fill, number},
};

pub struct SendMany {
    pub page: adw::NavigationPage,
    status: adw::StatusPage,
    list: gtk::ListBox,
    cancel: gtk::Button,
    /// Only if something has failed.
    pub retry: gtk::Button,
    pub done: gtk::Button,
    receivers: Rc<RefCell<Vec<Rc<Receiver>>>>,
}

#[derive(Clone, Copy, PartialEq)]
enum State {
    Going,
    Sent,
    Failed,
    /// By the user, who does not want to try again.
    Canceled,
}

/// One of the devices, with its row.
pub struct Receiver {
    pub device: Device,
    row: adw::ActionRow,
    bar: gtk::ProgressBar,
    cancel: gtk::Button,
    result: gtk::Image,
    transfer: RefCell<Option<CancellationToken>>,
    state: Cell<State>,
}

impl SendMany {
    pub fn new(pages: &Pages, icon: &str) -> Self {
        let list = gtk::ListBox::builder()
            .selection_mode(gtk::SelectionMode::None)
            .css_classes(["boxed-list"])
            .build();
        let cancel = pill_button(&gettext("Cancel All"));
        let retry = suggested_button(&gettext("Try Again"));
        let done = pill_button(&gettext("Done"));
        let status = status_page(
            Some(icon),
            "",
            "",
            &[
                list.upcast_ref(),
                button_row(&[&cancel, &done, &retry]).upcast_ref(),
            ],
        );
        let receivers = Rc::<RefCell<Vec<Rc<Receiver>>>>::default();
        cancel.connect_clicked(clone!(
            #[strong]
            receivers,
            move |button| {
                button.set_sensitive(false);
                for receiver in &*receivers.borrow() {
                    receiver.cancel();
                }
            }
        ));
        Self {
            page: pages.locked_page(&status, Below::List),
            status,
            list,
            cancel,
            retry,
            done,
            receivers,
        }
    }

    /// Prepares the page for sending `what` to the devices.
    pub fn start(&self, devices: Vec<Device>, what: &str) -> Vec<Rc<Receiver>> {
        let receivers: Vec<_> = devices.into_iter().map(Receiver::new).collect();
        for receiver in self.receivers.replace(receivers.clone()) {
            self.list.remove(&receiver.row);
        }
        for receiver in &receivers {
            self.list.append(&receiver.row);
        }
        self.status
            .set_description(Some(&glib::markup_escape_text(what)));
        self.set_sending();
        receivers
    }

    /// Prepares the page for sending again to the devices for which it has failed. `newest` gives
    /// what is known about a device now, as its address may have changed.
    pub fn restart(&self, newest: impl Fn(&Device) -> Option<Device>) -> Vec<Rc<Receiver>> {
        let mut again = Vec::new();
        for receiver in &mut *self.receivers.borrow_mut() {
            if receiver.state.get() != State::Failed {
                continue;
            }
            let device = newest(&receiver.device).unwrap_or_else(|| receiver.device.clone());
            let index = receiver.row.index();
            self.list.remove(&receiver.row);
            *receiver = Receiver::new(device);
            self.list.insert(&receiver.row, index);
            again.push(receiver.clone());
        }
        self.set_sending();
        again
    }

    fn set_sending(&self) {
        self.set_title(&gettext("Sending…"));
        self.cancel.set_sensitive(true);
        self.cancel.set_visible(true);
        self.retry.set_visible(false);
        self.done.set_visible(false);
    }

    fn set_title(&self, title: &str) {
        self.page.set_title(title);
        self.status.set_title(title);
    }

    /// Shows how sending `what` has ended. `None` if the user has canceled everything.
    pub fn finish(&self, what: &str) -> Option<Outcome> {
        let receivers = self.receivers.borrow();
        let names = |state| {
            let names = receivers
                .iter()
                .filter(|receiver| receiver.state.get() == state)
                .map(|receiver| shown_name(&receiver.device.info.alias));
            names.collect::<Vec<_>>()
        };
        let (sent, failed) = (names(State::Sent), names(State::Failed));
        if sent.is_empty() && failed.is_empty() {
            return None;
        }

        let title = if sent.len() == receivers.len() {
            gettext("Sent")
        } else if sent.is_empty() {
            gettext("Sending Failed")
        } else {
            let title = ngettext(
                "Sent to {sent} of {n} Device",
                "Sent to {sent} of {n} Devices",
                number(receivers.len()),
            );
            let (sent, n) = (sent.len().to_string(), receivers.len().to_string());
            fill(&title, &[("sent", &sent), ("n", &n)])
        };
        let description = if failed.is_empty() {
            describe_receiver(what, &sent.join(", "))
        } else {
            let text = gettext("Not sent to: {devices}");
            fill(&text, &[("devices", &failed.join(", "))])
        };

        self.set_title(&title);
        self.cancel.set_visible(false);
        self.retry.set_visible(!failed.is_empty());
        self.done.set_visible(true);
        if failed.is_empty() {
            self.done.add_css_class("suggested-action");
        } else {
            self.done.remove_css_class("suggested-action");
        }
        Some(Outcome {
            title,
            description,
            failed: !failed.is_empty(),
        })
    }
}

impl Receiver {
    fn new(device: Device) -> Rc<Self> {
        let name = shown_name(&device.info.alias);
        // Names come from the network, so they must not be parsed as markup.
        let row = adw::ActionRow::builder()
            .use_markup(false)
            .title(&*name)
            .title_lines(1)
            .build();
        row.add_prefix(&gtk::Image::from_icon_name(device_icon(&device)));
        let bar = progress_bar();
        bar.set_valign(gtk::Align::Center);
        let cancel = gtk::Button::builder()
            .icon_name("window-close-symbolic")
            .tooltip_text(gettext("Cancel"))
            .valign(gtk::Align::Center)
            .css_classes(["flat"])
            .build();
        let label = fill(
            &gettext("Cancel Sending to {device}"),
            &[("device", &*name)],
        );
        set_accessible_name(&cancel, &label);
        let result = gtk::Image::builder().visible(false).build();
        row.add_suffix(&bar);
        row.add_suffix(&cancel);
        row.add_suffix(&result);

        let this = Rc::new(Self {
            device,
            row,
            bar,
            cancel,
            result,
            transfer: RefCell::default(),
            state: Cell::new(State::Going),
        });
        this.cancel.connect_clicked(clone!(
            #[weak]
            this,
            move |_| this.cancel()
        ));
        this
    }

    fn cancel(&self) {
        // The other device may take a while to respond.
        self.cancel.set_sensitive(false);
        if let Some(transfer) = self.transfer.take() {
            transfer.cancel();
        }
    }

    /// The device has been asked. "Cancel" will interrupt `transfer`.
    pub fn start(&self, transfer: CancellationToken) {
        self.row.set_subtitle(&gettext("Waiting for Acceptance…"));
        // Takes its place already, so that nothing moves when it appears.
        self.bar.set_opacity(0.0);
        self.transfer.replace(Some(transfer));
    }

    pub fn set_progress(&self, title: &str, fraction: f64) {
        self.row.set_subtitle(title);
        self.bar.set_opacity(1.0);
        self.bar.set_fraction(fraction);
    }

    /// Shows how sending `what` has ended, which is `None` if the user has canceled it.
    pub fn finish(&self, what: &str, outcome: Option<Outcome>) {
        self.transfer.take();
        self.bar.set_visible(false);
        self.cancel.set_visible(false);
        let (state, text) = match outcome {
            None => (State::Canceled, gettext("Sending canceled")),
            // Only what differs from the description of the page.
            Some(outcome) if !outcome.failed && outcome.description == what => {
                (State::Sent, outcome.title)
            }
            Some(outcome) => (
                if outcome.failed {
                    State::Failed
                } else {
                    State::Sent
                },
                outcome.title + "\n" + &outcome.description,
            ),
        };
        self.state.set(state);
        self.row.set_subtitle(&text);
        let icon = match state {
            State::Sent => "object-select-symbolic",
            State::Failed => "dialog-error-symbolic",
            State::Going | State::Canceled => return,
        };
        self.result.set_icon_name(Some(icon));
        self.result.set_visible(true);
    }
}
