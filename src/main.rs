mod discovery;
mod event;
mod protocol;
mod server;
mod window;

use adw::prelude::*;
use gtk::glib;

use protocol::{DeviceInfo, DeviceType, Identity, Scheme};

const APP_ID: &str = "me.bojanowski.Beam";

fn main() -> glib::ExitCode {
    env_logger::init_from_env(env_logger::Env::default().default_filter_or("warn"));

    let app = adw::Application::builder().application_id(APP_ID).build();
    app.connect_activate(|app| match app.active_window() {
        Some(window) => window.present(),
        None => {
            let identity = Identity::load_or_create(&glib::user_config_dir().join("beam"))
                .expect("cannot read or save the device certificate");
            let own = own_info(identity.fingerprint.clone());
            let folder = glib::user_special_dir(glib::UserDirectory::Downloads)
                .unwrap_or_else(glib::home_dir);
            let events = discovery::start(own, identity, folder.clone());
            window::show(app, events, folder);
        }
    });
    app.run()
}

fn own_info(fingerprint: String) -> DeviceInfo {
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
