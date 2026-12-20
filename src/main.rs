mod client;
mod discovery;
mod event;
mod network;
mod protocol;
mod server;
mod tls;
mod ui;

use std::rc::Rc;

use adw::prelude::*;
use gtk::{glib, glib::clone};

use network::Network;
use protocol::{DeviceInfo, DeviceType, Identity, Scheme};

const APP_ID: &str = "me.bojanowski.Beam";
const SIGINT: i32 = 2;
const SIGTERM: i32 = 15;

fn main() -> glib::ExitCode {
    env_logger::init_from_env(env_logger::Env::default().default_filter_or("warn"));

    let app = adw::Application::builder().application_id(APP_ID).build();
    app.connect_activate(|app| match app.active_window() {
        Some(window) => window.present(),
        None => start(app),
    });
    // Closes the app properly, so that incomplete files are removed.
    for signal in [SIGINT, SIGTERM] {
        glib_unix::unix_signal_add_local(
            signal,
            clone!(
                #[weak]
                app,
                #[upgrade_or]
                glib::ControlFlow::Break,
                move || {
                    app.quit();
                    glib::ControlFlow::Continue
                }
            ),
        );
    }
    app.run()
}

fn start(app: &adw::Application) {
    let identity = Identity::load_or_create(&glib::user_config_dir().join("beam"))
        .expect("cannot read or save the device certificate");
    let own = own_info(identity.fingerprint.clone());
    let name = own.alias.clone();
    let folder =
        glib::user_special_dir(glib::UserDirectory::Downloads).unwrap_or_else(glib::home_dir);

    let (network, events) = Network::start(own, identity, folder.clone());
    let network = Rc::new(network);
    app.connect_shutdown(clone!(
        #[strong]
        network,
        move |_| network.stop()
    ));
    ui::show(app, network, events, &name, folder);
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
