// SPDX-License-Identifier: GPL-3.0-or-later

mod background;
mod client;
mod config;
mod discovery;
mod event;
mod files;
mod frame_stats;
mod history;
mod i18n;
mod memory;
mod network;
mod pace;
mod process;
mod protocol;
mod server;
mod settings;
mod tls;
mod ui;
mod update;

use std::rc::Rc;

use adw::prelude::*;
use gettextrs::{LocaleCategory, bind_textdomain_codeset, bindtextdomain, setlocale, textdomain};
use gtk::{gio, glib, glib::clone};

use network::Network;
use protocol::{DeviceInfo, DeviceType, Identity, Scheme};
use settings::Settings;
use ui::Ui;

fn main() -> glib::ExitCode {
    // SAFETY: called first thing in main, before any other thread exists.
    unsafe {
        setlocale(LocaleCategory::LcAll, "");
    }
    let _ = bindtextdomain(config::GETTEXT_PACKAGE, config::localedir());
    let _ = bind_textdomain_codeset(config::GETTEXT_PACKAGE, "UTF-8");
    let _ = textdomain(config::GETTEXT_PACKAGE);
    env_logger::init_from_env(env_logger::Env::default().default_filter_or("warn"));

    let app = adw::Application::builder()
        .application_id(config::APP_ID)
        .flags(gio::ApplicationFlags::HANDLES_OPEN)
        .build();
    // Only the first instance starts up. When it starts with the session, it is not activated, so
    // there is no window.
    app.connect_startup(|app| {
        let ui = start(app);
        // From "Open With" in Files.
        app.connect_open(clone!(
            #[strong]
            ui,
            move |_, files, _| ui.open(files)
        ));
        app.connect_activate(move |_| ui.present());
    });
    // Closes the app properly, so that incomplete files are removed.
    for signal in [libc::SIGINT, libc::SIGTERM] {
        glib_unix::unix_signal_add_local(
            signal,
            clone!(
                #[weak]
                app,
                #[upgrade_or]
                glib::ControlFlow::Break,
                move || {
                    ui::quit_now(&app);
                    glib::ControlFlow::Continue
                }
            ),
        );
    }
    let code = app.run();
    if update::restarts() {
        update::start_new_version();
    }
    code
}

fn start(app: &adw::Application) -> Rc<Ui> {
    let dir = settings::dir();
    let settings = Settings::load(&dir);
    let (identity, saved) =
        Identity::load_or_create(&dir, |identity| tls::server_config(identity).is_ok());
    let own = own_info(settings.name(), identity.fingerprint.clone());

    let (network, events) = Network::start(own, identity, settings.folder());
    let network = Rc::new(network);
    app.connect_shutdown(clone!(
        #[strong]
        network,
        move |_| network.stop()
    ));
    Ui::start(app, network, events, settings, saved.is_ok())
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
