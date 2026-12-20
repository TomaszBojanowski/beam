use std::{collections::HashMap, io, path::PathBuf};

use adw::prelude::*;
use async_channel::Receiver;
use gtk::{gio, glib};
use tokio::sync::oneshot;

use crate::{
    event::{Device, Event},
    protocol::DeviceType,
};

/// Shows the main window and handles `events`. Received files are in `folder`.
pub fn show(app: &adw::Application, events: Receiver<Event>, folder: PathBuf) {
    let status = adw::StatusPage::builder()
        .title("Szukanie urządzeń…")
        .description("Otwórz LocalSend na drugim urządzeniu w tej samej sieci")
        .build();
    status.set_paintable(Some(&adw::SpinnerPaintable::new(Some(&status))));

    let devices = DeviceList::new();

    let stack = gtk::Stack::new();
    stack.add_child(&status);
    stack.add_child(&devices.page);

    let toasts = adw::ToastOverlay::new();
    toasts.set_child(Some(&stack));

    let view = adw::ToolbarView::builder().content(&toasts).build();
    view.add_top_bar(&adw::HeaderBar::new());

    let window = adw::ApplicationWindow::builder()
        .application(app)
        .title("Beam")
        .default_width(420)
        .default_height(560)
        .content(&view)
        .build();
    window.present();

    glib::spawn_future_local(async move {
        let mut devices = devices;
        while let Ok(event) = events.recv().await {
            match event {
                Event::Found(device) => {
                    devices.update(&device);
                    stack.set_visible_child(&devices.page);
                }
                Event::Failed(error) => {
                    status.set_icon_name(Some("network-error-symbolic"));
                    status.set_title("Nie można szukać urządzeń");
                    let hint = match error.kind() {
                        io::ErrorKind::AddrInUse => {
                            "Port 53317 jest zajęty. Zamknij inną aplikację LocalSend"
                        }
                        _ => "Sprawdź połączenie z siecią",
                    };
                    let error = glib::markup_escape_text(&error.to_string());
                    status
                        .set_description(Some(&format!("{hint} i uruchom Beam ponownie\n{error}")));
                    stack.set_visible_child(&status);
                }
                Event::Text { sender, text } => {
                    glib::spawn_future_local(show_text(window.clone(), sender, text));
                }
                Event::Request {
                    device,
                    files,
                    bytes,
                    reply,
                } => {
                    // The sender may have been unknown until now.
                    devices.update(&device);
                    stack.set_visible_child(&devices.page);
                    let body = format!(
                        "{} chce wysłać {} ({})",
                        device.info.alias,
                        count_files(files),
                        glib::format_size(bytes)
                    );
                    glib::spawn_future_local(ask(window.clone(), body, reply));
                }
                Event::Progress {
                    fingerprint,
                    fraction,
                } => devices.set_progress(&fingerprint, Some(fraction)),
                Event::Received {
                    fingerprint,
                    saved,
                    files,
                } => {
                    devices.set_progress(&fingerprint, None);
                    toasts.add_toast(received_toast(&window, &folder, saved, files));
                }
            }
        }
    });
}

/// Asks whether to receive files.
async fn ask(window: adw::ApplicationWindow, body: String, mut reply: oneshot::Sender<bool>) {
    let dialog = adw::AlertDialog::new(Some("Odebrać pliki?"), Some(&body));
    dialog.add_responses(&[("reject", "Odrzuć"), ("accept", "Przyjmij")]);
    dialog.set_response_appearance("accept", adw::ResponseAppearance::Suggested);
    dialog.set_close_response("reject");

    let mut choice = dialog.clone().choose_future(Some(&window));
    let response = tokio::select! {
        response = &mut choice => response,
        // The sender gave up, or we waited for too long. Dropping `choice` would crash, as the
        // bindings do not expect a cancelled dialog.
        () = reply.closed() => {
            dialog.force_close();
            choice.await
        }
    };
    let _ = reply.send(response == "accept");
}

async fn show_text(window: adw::ApplicationWindow, sender: String, text: String) {
    let dialog = adw::AlertDialog::new(Some(&format!("Tekst od {sender}")), Some(&text));
    dialog.add_responses(&[("close", "Zamknij"), ("copy", "Kopiuj")]);
    dialog.set_response_appearance("copy", adw::ResponseAppearance::Suggested);
    dialog.set_close_response("close");

    if dialog.choose_future(Some(&window)).await == "copy" {
        window.clipboard().set_text(&text);
    }
}

fn received_toast(
    window: &adw::ApplicationWindow,
    folder: &PathBuf,
    saved: usize,
    files: usize,
) -> adw::Toast {
    if saved == 0 {
        return adw::Toast::new("Przesyłanie zostało przerwane");
    }

    let toast = if saved == files {
        adw::Toast::new(&format!("Odebrano {}", count_files(saved)))
    } else {
        adw::Toast::new(&format!("Odebrano {saved} z {files} plików"))
    };
    toast.set_button_label(Some("Otwórz folder"));
    let launcher = gtk::FileLauncher::new(Some(&gio::File::for_path(folder)));
    let window = window.clone();
    toast.connect_button_clicked(move |_| {
        launcher.launch(Some(&window), gio::Cancellable::NONE, |result| {
            if let Err(e) = result {
                log::warn!("Could not open the folder: {e}");
            }
        });
    });
    toast
}

fn count_files(count: usize) -> String {
    let noun = match (count, count % 10, count % 100) {
        (1, ..) => "plik",
        (_, _, 12..=14) => "plików",
        (_, 2..=4, _) => "pliki",
        _ => "plików",
    };
    format!("{count} {noun}")
}

struct DeviceList {
    page: adw::PreferencesPage,
    group: adw::PreferencesGroup,
    /// By fingerprint.
    rows: HashMap<String, DeviceRow>,
}

impl DeviceList {
    fn new() -> Self {
        let group = adw::PreferencesGroup::builder()
            .title("Urządzenia w pobliżu")
            .build();
        let page = adw::PreferencesPage::new();
        page.add(&group);
        Self {
            page,
            group,
            rows: HashMap::new(),
        }
    }

    fn update(&mut self, device: &Device) {
        self.rows
            .entry(device.info.fingerprint.clone())
            .or_insert_with(|| {
                let row = DeviceRow::new();
                self.group.add(&row.row);
                row
            })
            .update(device);
    }

    /// Shows the progress of a transfer, or hides it if there is none.
    fn set_progress(&self, fingerprint: &str, fraction: Option<f64>) {
        if let Some(row) = self.rows.get(fingerprint) {
            row.progress.set_fraction(fraction.unwrap_or_default());
            row.progress.set_visible(fraction.is_some());
        }
    }
}

struct DeviceRow {
    row: adw::ActionRow,
    icon: gtk::Image,
    progress: gtk::ProgressBar,
}

impl DeviceRow {
    fn new() -> Self {
        // Names come from the network, so they must not be parsed as markup.
        let row = adw::ActionRow::builder()
            .use_markup(false)
            .title_lines(1)
            .subtitle_lines(1)
            .build();
        let icon = gtk::Image::new();
        row.add_prefix(&icon);
        let progress = gtk::ProgressBar::builder()
            .valign(gtk::Align::Center)
            .visible(false)
            .build();
        row.add_suffix(&progress);
        Self {
            row,
            icon,
            progress,
        }
    }

    fn update(&self, device: &Device) {
        let (icon, type_name) = match device.info.device_type {
            Some(DeviceType::Mobile) => ("phone-symbolic", Some("Urządzenie mobilne")),
            Some(DeviceType::Desktop) => ("computer-symbolic", Some("Komputer")),
            Some(DeviceType::Web) => ("web-browser-symbolic", Some("Przeglądarka")),
            Some(DeviceType::Headless) => ("utilities-terminal-symbolic", Some("Terminal")),
            Some(DeviceType::Server) => ("network-server-symbolic", Some("Serwer")),
            None => ("computer-symbolic", None),
        };
        let ip = device.ip.to_string();
        let details: Vec<&str> = [device.info.device_model.as_deref(), type_name, Some(&ip)]
            .into_iter()
            .flatten()
            .collect();

        self.icon.set_icon_name(Some(icon));
        self.row.set_title(&device.info.alias);
        self.row.set_subtitle(&details.join(" · "));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn polish_plurals() {
        let counted: Vec<_> = [1, 2, 4, 5, 12, 21, 22, 112, 122]
            .into_iter()
            .map(count_files)
            .collect();
        assert_eq!(
            counted,
            [
                "1 plik",
                "2 pliki",
                "4 pliki",
                "5 plików",
                "12 plików",
                "21 plików",
                "22 pliki",
                "112 plików",
                "122 pliki"
            ]
        );
    }
}
