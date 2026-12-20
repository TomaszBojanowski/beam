// SPDX-License-Identifier: GPL-3.0-or-later

//! System notifications. Shown only when the user is not looking at the window.

use std::path::Path;

use adw::prelude::*;
use gettextrs::gettext;
use gtk::gio::{self, NotificationPriority};

use crate::i18n::fill;

// A new notification replaces the previous one of the same kind.
const REQUEST: &str = "request";
const RESULT: &str = "result";
const TEXT: &str = "text";

pub fn request(app: &adw::Application, transfer: u32, body: &str) {
    let notification = gio::Notification::new(&gettext("Receive Files?"));
    notification.set_body(Some(body));
    // The user has only a minute to answer, so it has to stay on the screen.
    notification.set_priority(NotificationPriority::Urgent);
    for (label, accepted) in [(gettext("Decline"), false), (gettext("Accept"), true)] {
        let target = (transfer, accepted).to_variant();
        notification.add_button_with_target_value(&label, "app.answer", Some(&target));
    }
    // It would stay in front of this one.
    app.withdraw_notification(RESULT);
    show(app, REQUEST, &notification);
}

pub fn withdraw_request(app: &adw::Application) {
    app.withdraw_notification(REQUEST);
}

/// `folder` is where the files are, if there are any.
pub fn result(app: &adw::Application, title: &str, folder: Option<&Path>) {
    let notification = gio::Notification::new(title);
    if let Some(folder) = folder {
        let target = folder_target(folder);
        notification.add_button_with_target_value(
            &gettext("Open Folder"),
            "app.open-folder",
            Some(&target),
        );
        // GNOME shows buttons of other notifications only under the pointer.
        notification.set_priority(NotificationPriority::Urgent);
    }
    show(app, RESULT, &notification);
}

pub fn text(app: &adw::Application, sender: &str) {
    let notification = gio::Notification::new(&gettext("Text Received"));
    notification.set_body(Some(&fill(
        &gettext("From: {device}"),
        &[("device", sender)],
    )));
    show(app, TEXT, &notification);
}

/// The user has seen everything in the window, or Beam is closing.
pub fn withdraw_all(app: &adw::Application) {
    for id in [REQUEST, RESULT, TEXT] {
        app.withdraw_notification(id);
    }
}

/// The parameter of the "open-folder" action.
pub fn folder_target(folder: &Path) -> gtk::glib::Variant {
    gio::File::for_path(folder).uri().to_variant()
}

fn show(app: &adw::Application, id: &str, notification: &gio::Notification) {
    let seen = app.active_window().is_some_and(|window| window.is_active());
    // Closing Beam interrupts transfers, but there is no app to send the notification any more.
    if seen || !app.is_registered() {
        return;
    }
    notification.set_default_action("app.show-received");
    app.send_notification(Some(id), notification);
}
