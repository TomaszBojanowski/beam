mod background;
mod client;
mod discovery;
mod event;
mod files;
mod network;
mod protocol;
mod server;
mod settings;
mod tls;
mod ui;

use std::rc::Rc;

use adw::prelude::*;
use gtk::{gio, glib, glib::clone};

use network::Network;
use protocol::{DeviceInfo, DeviceType, Identity, Scheme};
use settings::Settings;

const APP_ID: &str = "me.bojanowski.Beam";
const SIGINT: i32 = 2;
const SIGTERM: i32 = 15;

fn main() -> glib::ExitCode {
    env_logger::init_from_env(env_logger::Env::default().default_filter_or("warn"));

    let app = adw::Application::builder().application_id(APP_ID).build();
    // Only the first instance starts up. When it starts with the session, it is not activated, so
    // the window stays hidden.
    app.connect_startup(start);
    app.connect_activate(|app| {
        if let Some(window) = app.active_window() {
            window.present();
        }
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
    let dir = settings::dir();
    let settings = Settings::load(&dir);
    let identity =
        Identity::load_or_create(&dir).expect("cannot read or save the device certificate");
    let own = own_info(settings.name(), identity.fingerprint.clone());

    let (network, events) = Network::start(own, identity, settings.folder());
    let network = Rc::new(network);
    gio::NetworkMonitor::default().connect_network_changed(clone!(
        #[strong]
        network,
        move |_, _| network.rediscover()
    ));
    app.connect_shutdown(clone!(
        #[strong]
        network,
        move |_| network.stop()
    ));
    ui::start(app, network, events, settings);
}

fn own_info(alias: String, fingerprint: String) -> DeviceInfo {
    DeviceInfo {
        alias,
        version: protocol::VERSION.into(),
        device_model: Some("Linux".into()),
        device_type: Some(DeviceType::Desktop),
        fingerprint,
        port: protocol::PORT,
        protocol: Scheme::Https,
        download: false,
    }
}
