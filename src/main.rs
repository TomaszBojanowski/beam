mod discovery;
mod protocol;
mod window;

use adw::prelude::*;
use gtk::glib;

use protocol::{DeviceInfo, DeviceType, Scheme, fingerprint};

const APP_ID: &str = "me.bojanowski.Beam";

fn main() -> glib::ExitCode {
    let app = adw::Application::builder().application_id(APP_ID).build();
    app.connect_activate(|app| match app.active_window() {
        Some(window) => window.present(),
        None => window::show(app, discovery::start(own_info())),
    });
    app.run()
}

fn own_info() -> DeviceInfo {
    let fingerprint = fingerprint::load_or_create(&glib::user_config_dir().join("beam"))
        .expect("cannot read or save the device fingerprint");

    DeviceInfo {
        alias: glib::host_name().into(),
        version: protocol::VERSION.into(),
        device_model: Some("Linux".into()),
        device_type: Some(DeviceType::Desktop),
        fingerprint,
        port: protocol::PORT,
        protocol: Scheme::Https,
        download: false,
    }
}
