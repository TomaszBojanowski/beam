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
const INSTALLED_SOUNDSDIR: &str = match option_env!("BEAM_SOUNDSDIR") {
    Some(dir) => dir,
    None => "/usr/local/share/beam/sounds",
};
const INSTALLED_LOCALEDIR: &str = match option_env!("BEAM_LOCALEDIR") {
    Some(dir) => dir,
    None => "/usr/local/share/locale",
};

/// The development profile, next to the released app.
pub fn is_devel() -> bool {
    APP_ID != BASE_ID
}

pub fn app_name() -> &'static str {
    if is_devel() { "Beam (Devel)" } else { "Beam" }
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

/// The folder with the sounds, the one of the sources under `meson devenv`.
pub fn soundsdir() -> String {
    #[cfg(debug_assertions)]
    if let Ok(dir) = std::env::var("BEAM_SOUNDSDIR") {
        return dir;
    }
    INSTALLED_SOUNDSDIR.to_owned()
}
