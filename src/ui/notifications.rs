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
const SENT: &str = "sent";

const SHOW_RECEIVED: &str = "app.show-received";

pub fn request(app: &adw::Application, transfer: u32, body: &str) {
    let notification = gio::Notification::new(&gettext("Receive Files?"));
    notification.set_body(Some(body));
    // The user has only a minute to answer, so it has to stay on the screen. GNOME shows it also in
    // the Do Not Disturb mode, so nothing else is urgent.
    notification.set_priority(NotificationPriority::Urgent);
    for (label, accepted) in [(gettext("Decline"), false), (gettext("Accept"), true)] {
        let target = (transfer, accepted).to_variant();
        notification.add_button_with_target_value(&label, "app.answer", Some(&target));
    }
    notification.set_default_action(SHOW_RECEIVED);
    show(app, REQUEST, &notification);
}

pub fn withdraw_request(app: &adw::Application) {
    app.withdraw_notification(REQUEST);
}

/// `body` is why some files are missing, and `folder` where the other ones are, if there are any.
pub fn result(app: &adw::Application, title: &str, body: Option<&str>, folder: Option<&Path>) {
    let notification = gio::Notification::new(title);
    if body.is_some() {
        notification.set_body(body);
    }
    if let Some(folder) = folder {
        let target = folder_target(folder);
        notification.add_button_with_target_value(
            &gettext("Open Folder"),
            "app.open-folder",
            Some(&target),
        );
    }
    notification.set_default_action(SHOW_RECEIVED);
    show(app, RESULT, &notification);
}

/// The text can be copied only by the window: Wayland lets only a window with the focus do it.
pub fn text(app: &adw::Application, sender: &str, link: Option<&str>) {
    let notification = gio::Notification::new(&gettext("Text Received"));
    notification.set_body(Some(&fill(
        &gettext("From: {device}"),
        &[("device", sender)],
    )));
    notification.set_default_action(SHOW_RECEIVED);
    notification.add_button(&gettext("Copy"), "app.copy-text");
    if let Some(link) = link {
        notification.add_button_with_target_value(
            &gettext("Open"),
            "app.open-link",
            Some(&link.to_variant()),
        );
    }
    show(app, TEXT, &notification);
}

/// How sending has ended. Clicking it only opens the window.
pub fn sent(app: &adw::Application, title: &str, body: &str) {
    let notification = gio::Notification::new(title);
    notification.set_body(Some(body));
    show(app, SENT, &notification);
}

/// The user has seen everything in the window, or Beam is closing.
pub fn withdraw_all(app: &adw::Application) {
    for id in [REQUEST, RESULT, TEXT, SENT] {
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
    app.send_notification(Some(id), notification);
}
