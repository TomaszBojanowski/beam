use std::{collections::HashMap, io};

use adw::prelude::*;
use async_channel::Receiver;
use gtk::glib;

use crate::{
    discovery::{Device, Event},
    protocol::DeviceType,
};

/// Shows the main window, listing devices as they arrive in `events`.
pub fn show(app: &adw::Application, events: Receiver<Event>) {
    let status = adw::StatusPage::builder()
        .title("Szukanie urządzeń…")
        .description("Otwórz LocalSend na drugim urządzeniu w tej samej sieci")
        .build();
    status.set_paintable(Some(&adw::SpinnerPaintable::new(Some(&status))));

    let devices = adw::PreferencesGroup::builder()
        .title("Urządzenia w pobliżu")
        .build();
    let devices_page = adw::PreferencesPage::new();
    devices_page.add(&devices);

    let stack = gtk::Stack::new();
    stack.add_child(&status);
    stack.add_child(&devices_page);

    let view = adw::ToolbarView::builder().content(&stack).build();
    view.add_top_bar(&adw::HeaderBar::new());

    adw::ApplicationWindow::builder()
        .application(app)
        .title("Beam")
        .default_width(420)
        .default_height(560)
        .content(&view)
        .build()
        .present();

    glib::spawn_future_local(async move {
        let mut rows = HashMap::new();
        while let Ok(event) = events.recv().await {
            match event {
                Event::Found(device) => {
                    let row = rows
                        .entry(device.info.fingerprint.clone())
                        .or_insert_with(|| {
                            let row = DeviceRow::new();
                            devices.add(&row.row);
                            row
                        });
                    row.update(&device);
                    stack.set_visible_child(&devices_page);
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
            }
        }
    });
}

struct DeviceRow {
    row: adw::ActionRow,
    icon: gtk::Image,
}

impl DeviceRow {
    fn new() -> Self {
        // Names come from the network, so they must not be parsed as markup.
        let row = adw::ActionRow::builder().use_markup(false).build();
        let icon = gtk::Image::new();
        row.add_prefix(&icon);
        Self { row, icon }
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
