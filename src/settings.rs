// SPDX-License-Identifier: GPL-3.0-or-later

//! What the user can change, stored next to the certificate.

use std::{
    fs, io,
    path::{Path, PathBuf},
    sync::OnceLock,
    time::Duration,
};

use gettextrs::gettext;
use gtk::{
    gio::{self, prelude::*},
    glib::{self, UserDirectory},
};
use serde::{Deserialize, Serialize};

const FILE: &str = "settings.json";
const HOSTNAMED_TIMEOUT: Duration = Duration::from_secs(1);

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Settings {
    name: Option<String>,
    pub folder: Option<PathBuf>,
    /// Keep receiving when the window is closed.
    pub background: bool,
    /// Start with the session, without showing the window.
    pub autostart: bool,
    /// Devices marked with a star, in the order they were marked.
    pub favorites: Vec<Favorite>,
    pub quick_save: QuickSave,
    /// Play a sound when files are offered and when something has arrived.
    pub sounds: bool,
}

/// Whose files are accepted without asking.
#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum QuickSave {
    #[default]
    Off,
    Favorites,
    Everyone,
}

/// A device marked with a star. It is known by its fingerprint, which its certificate proves. The
/// name is the one it had then, to show it also when it is not around.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Favorite {
    pub fingerprint: String,
    pub name: String,
}

impl Settings {
    pub fn load(dir: &Path) -> Self {
        let settings = match fs::read(dir.join(FILE)) {
            Ok(json) => serde_json::from_slice(&json).map_err(io::Error::from),
            Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(Self::default()),
            Err(e) => Err(e),
        };
        settings.unwrap_or_else(|e| {
            log::error!("Could not read the settings: {e}");
            Self::default()
        })
    }

    pub fn save(&self, dir: &Path) -> io::Result<()> {
        let json = serde_json::to_vec_pretty(self)?;
        fs::create_dir_all(dir)?;
        // Replaces the file in one step, so that it is never half-written.
        glib::file_set_contents(dir.join(FILE), &json).map_err(io::Error::other)
    }

    /// How other devices see us.
    pub fn name(&self) -> String {
        self.name.clone().unwrap_or_else(computer_name)
    }

    /// An empty name restores the default one.
    pub fn set_name(&mut self, name: &str) {
        let name = name.trim();
        self.name = (!name.is_empty() && name != computer_name()).then(|| name.to_owned());
    }

    pub fn is_favorite(&self, fingerprint: &str) -> bool {
        self.favorite_position(fingerprint).is_some()
    }

    /// Where the device is among the favorites, if it is one.
    pub fn favorite_position(&self, fingerprint: &str) -> Option<usize> {
        self.favorites
            .iter()
            .position(|favorite| favorite.fingerprint.eq_ignore_ascii_case(fingerprint))
    }

    /// The fingerprint has to be proven by the certificate of the device.
    pub fn accepts_without_asking(&self, fingerprint: &str) -> bool {
        match self.quick_save {
            QuickSave::Off => false,
            QuickSave::Favorites => self.is_favorite(fingerprint),
            QuickSave::Everyone => true,
        }
    }

    pub fn set_favorite(&mut self, fingerprint: &str, name: &str, favorite: bool) {
        self.favorites
            .retain(|known| !known.fingerprint.eq_ignore_ascii_case(fingerprint));
        if favorite {
            self.favorites.push(Favorite {
                fingerprint: fingerprint.to_owned(),
                name: name.to_owned(),
            });
        }
    }

    /// Where received files are saved.
    pub fn folder(&self) -> PathBuf {
        self.folder
            .clone()
            .unwrap_or_else(|| default_folder(glib::user_special_dir(UserDirectory::Downloads)))
    }
}

/// The system does not name the Downloads folder if there is none. It is made when files arrive, if
/// Beam has access to the home directory. Otherwise its name tells the user what is missing.
fn default_folder(downloads: Option<PathBuf>) -> PathBuf {
    downloads.unwrap_or_else(|| glib::home_dir().join(gettext("Downloads")))
}

/// The directory with the settings and the certificate.
pub fn dir() -> PathBuf {
    glib::user_config_dir().join("beam")
}

/// The name from the system settings, like "Tom's laptop", or the host name if it is not set. The
/// system is asked until it answers, and then no more: the window would wait for it each time.
fn computer_name() -> String {
    static NAME: OnceLock<String> = OnceLock::new();
    if let Some(name) = NAME.get() {
        return name.clone();
    }
    match pretty_hostname() {
        Ok(name) if name.is_empty() => NAME.get_or_init(|| glib::host_name().into()).clone(),
        Ok(name) => NAME.get_or_init(|| name).clone(),
        Err(e) => {
            log::debug!("Could not read the pretty host name: {e}");
            glib::host_name().into()
        }
    }
}

fn pretty_hostname() -> Result<String, glib::Error> {
    const NAME: &str = "org.freedesktop.hostname1";
    let reply = gio::bus_get_sync(gio::BusType::System, gio::Cancellable::NONE)?.call_sync(
        Some(NAME),
        "/org/freedesktop/hostname1",
        "org.freedesktop.DBus.Properties",
        "Get",
        Some(&(NAME, "PrettyHostname").to_variant()),
        None,
        gio::DBusCallFlags::NONE,
        HOSTNAMED_TIMEOUT.as_millis() as i32,
        gio::Cancellable::NONE,
    )?;
    let name = reply.child_value(0).as_variant();
    Ok(name.and_then(|name| name.get()).unwrap_or_default())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn settings_are_kept_between_runs() {
        let dir = std::env::temp_dir().join(format!("beam-test-{}", uuid::Uuid::new_v4()));
        assert_eq!(Settings::load(&dir), Settings::default());

        let mut settings = Settings {
            folder: Some("/tmp/a & b".into()),
            background: true,
            ..Settings::default()
        };
        settings.set_name("  Laptop Tomka ");
        settings.set_favorite("AB12", "iPhone", true);
        settings.quick_save = QuickSave::Favorites;
        settings.sounds = true;
        settings.save(&dir).unwrap();
        assert_eq!(Settings::load(&dir), settings);
        assert_eq!(settings.name(), "Laptop Tomka");

        // Files from other versions may lack some values or have unknown ones.
        fs::write(dir.join(FILE), r#"{ "background": true, "new": 1 }"#).unwrap();
        assert!(Settings::load(&dir).background);
        assert!(!Settings::load(&dir).sounds);
        fs::write(dir.join(FILE), "{").unwrap();
        assert_eq!(Settings::load(&dir), Settings::default());
        fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn a_computer_without_downloads_gets_them() {
        assert_eq!(
            default_folder(Some("/mnt/Pobrane".into())),
            Path::new("/mnt/Pobrane")
        );
        assert_eq!(default_folder(None), glib::home_dir().join("Downloads"));
    }

    #[test]
    fn favorites_are_known_by_fingerprint() {
        let mut settings = Settings::default();
        settings.set_favorite("AB12", "iPhone", true);
        settings.set_favorite("CD34", "MacBook", true);
        assert!(settings.is_favorite("ab12"));
        assert!(!settings.is_favorite("EF56"));
        assert_eq!(settings.favorite_position("cd34"), Some(1));

        // Marked again, it is not there twice, and has the new name.
        settings.set_favorite("ab12", "iPhone Tomka", true);
        assert_eq!(settings.favorites.len(), 2);
        assert_eq!(settings.favorites[1].name, "iPhone Tomka");

        settings.set_favorite("AB12", "", false);
        assert!(!settings.is_favorite("AB12"));
        assert!(settings.is_favorite("CD34"));
    }

    #[test]
    fn quick_save_accepts_only_whom_it_should() {
        let mut settings = Settings::default();
        settings.set_favorite("AB12", "iPhone", true);
        let accepts = |settings: &Settings| {
            ["ab12", "CD34"].map(|fingerprint| settings.accepts_without_asking(fingerprint))
        };
        assert_eq!(accepts(&settings), [false, false]);
        settings.quick_save = QuickSave::Favorites;
        assert_eq!(accepts(&settings), [true, false]);
        settings.quick_save = QuickSave::Everyone;
        assert_eq!(accepts(&settings), [true, true]);
    }

    #[test]
    fn empty_name_restores_the_default() {
        let mut settings = Settings::default();
        settings.set_name("Beam");
        assert_eq!(settings.name.as_deref(), Some("Beam"));
        settings.set_name("  ");
        assert_eq!(settings.name, None);
        assert!(!settings.name().is_empty());
    }
}
