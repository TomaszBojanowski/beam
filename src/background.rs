// SPDX-License-Identifier: GPL-3.0-or-later

//! Running without a window, and starting with the session.

use std::{env, io};

use ashpd::{
    AppID, Error,
    desktop::background::{BackgroundProxy, BackgroundRequestOptions},
    zbus::Connection,
};

use gettextrs::gettext;
use gtk::gio;

use crate::{config::APP_ID, update};

/// Asks the system to let Beam run in the background, and sets whether it starts with the session.
/// Returns whether the system has agreed.
pub async fn request(autostart: bool) -> Result<bool, Error> {
    let exe = env::current_exe()?;
    let exe = exe
        .to_str()
        .ok_or_else(|| io::Error::other("the path to Beam is not valid UTF-8"))?;

    // Outside Flatpak, the portal has to be told which app it is talking to. This works only once
    // per connection, so we do not use a shared one.
    let connection = Connection::session().await?;
    let id = AppID::try_from(APP_ID)?;
    ashpd::register_host_app_with_connection(connection.clone(), id).await?;

    let reason = gettext("Beam also receives files after its window is closed");
    let options = BackgroundRequestOptions::default()
        .set_reason(reason.as_str())
        .set_auto_start(autostart)
        // A built-in option of GApplication: starts without activating, so the window stays hidden.
        .set_command([exe, "--gapplication-service"]);
    let response = BackgroundProxy::with_connection(connection)
        .await?
        .request_background(None, options)
        .await?
        .response()?;
    Ok(response.run_in_background() && response.auto_start() == autostart)
}

/// Takes Beam off the list of background apps in GNOME. For when Beam closes without a window: the
/// portal that makes the list does not notice that, but it looks again when any sandbox starts. So
/// this starts one that ends at once.
///
/// Can go when the portal notices it by itself:
/// https://github.com/flatpak/xdg-desktop-portal/issues/2164
pub fn leave_list(bus: &gio::DBusConnection) {
    update::spawn(bus, &[b"true\0"], 100);
}

#[cfg(test)]
mod tests {
    use std::{
        os::{fd::OwnedFd, unix::net::UnixStream},
        sync::mpsc,
        thread,
        time::{Duration, Instant},
    };

    use gtk::{gio::DBusConnectionFlags, prelude::*};

    use super::*;

    /// One end of a connection without a bus between.
    fn connect(stream: UnixStream, flags: DBusConnectionFlags) -> gio::DBusConnection {
        let socket = gio::Socket::from_fd(OwnedFd::from(stream)).unwrap();
        let guid = flags
            .contains(DBusConnectionFlags::AUTHENTICATION_SERVER)
            .then(gio::dbus_generate_guid);
        gio::DBusConnection::new_sync(
            &socket.connection_factory_create_connection(),
            guid.as_deref(),
            flags,
            None,
            gio::Cancellable::NONE,
        )
        .unwrap()
    }

    #[test]
    fn closing_does_not_wait_for_a_portal_that_does_not_answer() {
        let (ours, theirs) = UnixStream::pair().unwrap();
        let (calls, called) = mpsc::channel();
        let portal = thread::spawn(|| connect(theirs, DBusConnectionFlags::AUTHENTICATION_SERVER));
        let bus = connect(ours, DBusConnectionFlags::AUTHENTICATION_CLIENT);
        let portal = portal.join().unwrap();
        portal.add_filter(move |_, message, _| {
            let command = message.body().unwrap().child_value(1);
            calls
                .send((message.member().unwrap(), command.get::<Vec<Vec<u8>>>()))
                .unwrap();
            None
        });

        let start = Instant::now();
        leave_list(&bus);

        assert!(start.elapsed() < Duration::from_millis(200));
        let (method, command) = called.try_recv().unwrap();
        assert_eq!(method, "Spawn");
        assert_eq!(command, Some(vec![b"true\0".to_vec()]));
    }
}
