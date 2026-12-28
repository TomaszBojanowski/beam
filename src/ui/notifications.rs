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

/// `body` is how many files are missing and why, and `folder` where the other ones are, if there
/// are any. `file` is the file, if there is only one, and `photo` its picture.
pub fn result(
    app: &adw::Application,
    title: &str,
    body: Option<&str>,
    folder: Option<&Path>,
    file: Option<&Path>,
    photo: Option<&gio::BytesIcon>,
) {
    let notification = gio::Notification::new(title);
    if body.is_some() {
        notification.set_body(body);
    }
    if let Some(photo) = photo {
        notification.set_icon(photo);
    }
    let button = match (file, folder) {
        (Some(file), _) => Some((gettext("Show in Folder"), "app.show-in-folder", file)),
        (None, Some(folder)) => Some((gettext("Open Folder"), "app.open-folder", folder)),
        (None, None) => None,
    };
    if let Some((label, action, path)) = button {
        notification.add_button_with_target_value(&label, action, Some(&target(path)));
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

/// The parameter of the actions "open-folder" and "show-in-folder".
pub fn target(path: &Path) -> gtk::glib::Variant {
    gio::File::for_path(path).uri().to_variant()
}

/// Whether the user is looking at the window, so there are no notifications.
pub fn is_seen(app: &adw::Application) -> bool {
    app.active_window().is_some_and(|window| window.is_active())
}

fn show(app: &adw::Application, id: &str, notification: &gio::Notification) {
    // Closing Beam interrupts transfers, but there is no app to send the notification any more.
    if is_seen(app) || !app.is_registered() {
        return;
    }
    app.send_notification(Some(id), notification);
}
