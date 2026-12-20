//! What to check when no devices are found.

use adw::prelude::*;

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
            "Ta sama sieć",
            "Połącz oba urządzenia z tą samą siecią. Sieć dla gości i VPN nie zadziałają",
        ),
        (
            "phone-symbolic",
            "Zgoda na iPhonie",
            "W ustawieniach iPhone’a włącz „Sieć lokalna” dla aplikacji LocalSend",
        ),
        (
            "network-server-symbolic",
            "Zapora",
            "Musi przepuszczać port 53317 (TCP i UDP). W Fedorze otworzy go to polecenie:",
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
        .heading("Nie widzisz urządzeń?")
        .extra_child(&content)
        .prefer_wide_layout(true)
        .close_response("close")
        .default_response("close")
        .build();
    dialog.add_responses(&[("copy", "Kopiuj polecenie"), ("close", "Zamknij")]);
    add_quit_shortcut(&dialog);
    if dialog.choose_future(Some(parent)).await == "copy" {
        parent.clipboard().set_text(FIREWALL_COMMAND);
        toasts.add_toast(adw::Toast::new("Skopiowano polecenie"));
    }
}
