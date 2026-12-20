// SPDX-License-Identifier: GPL-3.0-or-later

//! Build-time configuration. Meson passes it through environment variables; plain `cargo build`
//! falls back to defaults.

/// The app in its default profile.
const BASE_ID: &str = "me.bojanowski.Beam";
/// `me.bojanowski.Beam`, or `me.bojanowski.Beam.Devel` in the development profile
/// (`meson setup -Dprofile=development`).
pub const APP_ID: &str = match option_env!("BEAM_APP_ID") {
    Some(id) => id,
    None => BASE_ID,
};
pub const GETTEXT_PACKAGE: &str = "beam";
pub const VERSION: &str = env!("CARGO_PKG_VERSION");
const INSTALLED_LOCALEDIR: &str = match option_env!("BEAM_LOCALEDIR") {
    Some(dir) => dir,
    None => "/usr/local/share/locale",
};

pub fn app_name() -> &'static str {
    if APP_ID == BASE_ID {
        "Beam"
    } else {
        "Beam (Devel)"
    }
}

/// The folder with the translations. Debug builds run under `meson devenv` read the ones in the
/// build directory, which `BEAM_LOCALEDIR` names there.
pub fn localedir() -> String {
    #[cfg(debug_assertions)]
    if let Ok(dir) = std::env::var("BEAM_LOCALEDIR") {
        return dir;
    }
    INSTALLED_LOCALEDIR.to_owned()
}
