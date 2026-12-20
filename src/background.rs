//! Running without a window, and starting with the session.

use std::{env, io};

use ashpd::{
    AppID, Error,
    desktop::background::{BackgroundProxy, BackgroundRequestOptions},
    zbus::Connection,
};

use crate::APP_ID;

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

    let options = BackgroundRequestOptions::default()
        .set_reason("Beam odbiera pliki także po zamknięciu okna")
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
