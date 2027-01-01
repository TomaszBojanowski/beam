// SPDX-License-Identifier: GPL-3.0-or-later

//! Starting again after an update. Flatpak keeps the old version for as long as it runs, and Beam
//! may run in the background for weeks.

use std::{cell::Cell, collections::HashMap, path::Path};

use gtk::{
    gio,
    glib::{self, variant::Handle},
    prelude::*,
};

/// Flatpak makes this file in the version that runs when there is a newer one.
const UPDATED: &str = "/app/.updated";
/// Of the method Spawn: the newest version, not the one that calls it.
const LATEST_VERSION: u32 = 2;

thread_local! {
    static RESTARTS: Cell<bool> = const { Cell::new(false) };
}

/// Calls `updated` when Flatpak has updated Beam, for as long as the monitor exists. The kernel
/// tells about it, so waiting costs nothing.
pub fn watch(updated: impl Fn() + 'static) -> Option<gio::FileMonitor> {
    // Without the folder, GLib would look for it every few seconds.
    if !Path::new("/.flatpak-info").exists() {
        return None;
    }
    watch_file(Path::new(UPDATED), updated)
        .inspect_err(|e| log::warn!("Beam will not notice its updates: {e}"))
        .ok()
}

fn watch_file(path: &Path, created: impl Fn() + 'static) -> Result<gio::FileMonitor, glib::Error> {
    let monitor = gio::File::for_path(path)
        .monitor_file(gio::FileMonitorFlags::NONE, gio::Cancellable::NONE)?;
    monitor.connect_changed(move |_, _, _, event| {
        if event == gio::FileMonitorEvent::Created {
            created();
        }
    });
    Ok(monitor)
}

/// Closes Beam, to start its new version in the background.
pub fn restart(app: &adw::Application) {
    log::info!("Starting the new version");
    RESTARTS.set(true);
    app.quit();
}

/// Whether Beam closes only to start again.
pub fn restarts() -> bool {
    RESTARTS.get()
}

/// Starts the new version. Has to be the last thing Beam does, as only one Beam can have its name
/// on the bus and the port.
pub fn start_new_version() {
    match gio::bus_get_sync(gio::BusType::Session, gio::Cancellable::NONE) {
        Ok(bus) => spawn(&bus, &[b"beam\0", b"--gapplication-service\0"], -1),
        Err(e) => log::error!("Could not start the new version: {e}"),
    }
}

/// Starts a command in a new sandbox of Beam. Waits for that at most `timeout` milliseconds, or as
/// long as D-Bus does by default when it is -1.
pub fn spawn(bus: &gio::DBusConnection, command: &[&[u8]], timeout: i32) {
    let started = bus.call_sync(
        Some("org.freedesktop.portal.Flatpak"),
        "/org/freedesktop/portal/Flatpak",
        "org.freedesktop.portal.Flatpak",
        "Spawn",
        Some(&parameters(command)),
        None,
        gio::DBusCallFlags::NONE,
        timeout,
        gio::Cancellable::NONE,
    );
    if let Err(e) = started {
        log::error!("Flatpak could not start the command: {e}");
    }
}

/// The parameters of Spawn: the folder, the command, files, variables, flags and options.
fn parameters(command: &[&[u8]]) -> glib::Variant {
    // Strings of bytes end with a zero there.
    let folder: &[u8] = b"/\0";
    glib::Variant::tuple_from_iter([
        folder.to_variant(),
        command.to_variant(),
        HashMap::<u32, Handle>::new().to_variant(),
        HashMap::<String, String>::new().to_variant(),
        LATEST_VERSION.to_variant(),
        HashMap::<String, glib::Variant>::new().to_variant(),
    ])
}

#[cfg(test)]
mod tests {
    use std::{fs, rc::Rc, time::Duration};

    use super::*;

    #[test]
    fn the_command_has_the_types_of_the_portal() {
        assert_eq!(
            parameters(&[b"beam\0"]).type_().as_str(),
            "(ayaaya{uh}a{ss}ua{sv})"
        );
    }

    #[test]
    fn an_update_is_noticed_once() {
        let dir = std::env::temp_dir().join(format!("beam-update-{}", std::process::id()));
        fs::create_dir_all(&dir).unwrap();
        let context = glib::MainContext::new();
        let noticed = Rc::new(Cell::new(0));
        context
            .with_thread_default(|| {
                let count = noticed.clone();
                let monitor =
                    watch_file(&dir.join(".updated"), move || count.set(count.get() + 1)).unwrap();
                fs::write(dir.join("other"), "").unwrap();
                fs::write(dir.join(".updated"), "").unwrap();
                context.block_on(glib::timeout_future(Duration::from_millis(500)));
                monitor.cancel();
            })
            .unwrap();
        fs::remove_dir_all(&dir).unwrap();
        assert_eq!(noticed.get(), 1);
    }
}
