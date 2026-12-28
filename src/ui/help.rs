// SPDX-License-Identifier: GPL-3.0-or-later

//! What to check when no devices are found.

use adw::prelude::*;
use gettextrs::gettext;

use super::add_quit_shortcut;

/// Split into lines, as it is too long for the dialog.
const FIREWALL_COMMAND: &str = r"sudo firewall-cmd --permanent \
  --add-port=53317/tcp \
  --add-port=53317/udp &&
sudo firewall-cmd --reload";

pub async fn show(parent: &impl IsA<gtk::Widget>, toasts: &adw::ToastOverlay) {
    let list = gtk::ListBox::builder()
        .selection_mode(gtk::SelectionMode::None)
        .css_classes(["boxed-list"])
        .build();
    for (icon, title, subtitle) in [
        (
            "network-wireless-symbolic",
            gettext("Same Network"),
            gettext(
                "Connect both devices to the same network. A guest network or a VPN will not work",
            ),
        ),
        (
            "phone-symbolic",
            gettext("Permission on the iPhone"),
            gettext("In the settings of the iPhone, turn on Local Network for LocalSend"),
        ),
        (
            "channel-secure-symbolic",
            gettext("Encryption"),
            gettext(
                "Make sure Encryption is turned on in the LocalSend settings. If you don’t see it, turn on Advanced settings",
            ),
        ),
        (
            "network-server-symbolic",
            gettext("Firewall"),
            gettext(
                "It has to let port 53317 through (TCP and UDP). On Fedora Workstation it is already open. On other systems with firewalld, this command opens it:",
            ),
        ),
    ] {
        let row = adw::ActionRow::builder()
            .title(title)
            .subtitle(subtitle)
            .activatable(false)
            .build();
        row.add_prefix(&gtk::Image::from_icon_name(icon));
        list.append(&row);
    }
    let command = gtk::Label::builder()
        .label(FIREWALL_COMMAND)
        .selectable(true)
        .can_focus(false)
        .wrap(true)
        .xalign(0.0)
        .css_classes(["monospace"])
        .build();
    let content = gtk::Box::new(gtk::Orientation::Vertical, 12);
    content.append(&list);
    content.append(&command);

    let dialog = adw::AlertDialog::builder()
        .heading(gettext("Don’t See Your Devices?"))
        .extra_child(&content)
        .prefer_wide_layout(true)
        .close_response("close")
        .default_response("close")
        .build();
    dialog.add_responses(&[
        ("copy", &gettext("Copy Command")),
        ("close", &gettext("Close")),
    ]);
    add_quit_shortcut(&dialog);
    if dialog.choose_future(Some(parent)).await == "copy" {
        parent.clipboard().set_text(FIREWALL_COMMAND);
        toasts.add_toast(adw::Toast::new(&gettext("Command copied")));
    }
}
