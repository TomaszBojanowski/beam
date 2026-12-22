// SPDX-License-Identifier: GPL-3.0-or-later

//! The settings dialog.

use std::{
    cell::Cell,
    ffi::{CString, OsString},
    os::unix::ffi::{OsStrExt, OsStringExt},
    path::{Path, PathBuf},
    rc::Rc,
};

use adw::prelude::*;
use gettextrs::gettext;
use gtk::{gio, glib, glib::clone};

use super::{Ui, add_quit_shortcut, star_button};
use crate::{
    background,
    settings::{self, QuickSave, Settings},
};

/// The name has to fit in a single datagram, along with everything else.
const MAX_NAME_LEN: i32 = 64;

impl Ui {
    pub fn show_settings(self: &Rc<Self>) {
        let dialog = adw::PreferencesDialog::builder()
            .title(gettext("Preferences"))
            .build();
        let page = adw::PreferencesPage::new();
        let receiving = adw::PreferencesGroup::new();
        receiving.add(&self.name_row(&dialog));
        receiving.add(&self.folder_row(&dialog));
        receiving.add(&self.quick_save_row(&dialog));
        receiving.add(&self.sounds_row(&dialog));
        page.add(&receiving);
        page.add(&self.favorites_group(&dialog));
        page.add(&self.background_group(&dialog));
        dialog.add(&page);
        add_quit_shortcut(&dialog);
        dialog.present(Some(&self.window().widget));
    }

    /// Stores the settings and puts them into effect.
    fn change_settings(&self, dialog: &adw::PreferencesDialog, change: impl FnOnce(&mut Settings)) {
        if !self.store_settings(change) {
            toast(dialog, &gettext("Cannot save the preferences"));
        }
    }

    /// The same, but the caller tells the user if they could not be saved.
    fn store_settings(&self, change: impl FnOnce(&mut Settings)) -> bool {
        change(&mut self.settings.borrow_mut());
        self.apply_settings();
        let saved = self.settings.borrow().save(&settings::dir());
        if let Err(e) = &saved {
            log::error!("Could not save the settings: {e}");
        }
        saved.is_ok()
    }

    /// False if it could not be saved.
    pub(super) fn set_favorite(&self, fingerprint: &str, name: &str, favorite: bool) -> bool {
        if self.settings.borrow().is_favorite(fingerprint) == favorite {
            return true;
        }
        self.store_settings(|settings| settings.set_favorite(fingerprint, name, favorite))
    }

    fn quick_save_row(self: &Rc<Self>, dialog: &adw::PreferencesDialog) -> adw::ComboRow {
        const CHOICES: [QuickSave; 3] = [QuickSave::Off, QuickSave::Favorites, QuickSave::Everyone];
        let names = [
            gettext("Never"),
            gettext("From Favorites"),
            gettext("From Everyone"),
        ];
        let row = adw::ComboRow::builder()
            .title(gettext("Accept Without Asking"))
            .model(&gtk::StringList::new(&names.each_ref().map(String::as_str)))
            .build();
        let current = self.settings.borrow().quick_save;
        let position = CHOICES.iter().position(|choice| *choice == current);
        row.set_selected(position.unwrap_or_default() as u32);
        row.connect_selected_notify(clone!(
            #[strong(rename_to = this)]
            self,
            #[weak]
            dialog,
            move |row| {
                if let Some(&choice) = CHOICES.get(row.selected() as usize) {
                    this.change_settings(&dialog, |settings| settings.quick_save = choice);
                }
            }
        ));
        row
    }

    fn sounds_row(self: &Rc<Self>, dialog: &adw::PreferencesDialog) -> adw::SwitchRow {
        let row = adw::SwitchRow::builder()
            .title(gettext("Notification Sounds"))
            .active(self.settings.borrow().sounds)
            .build();
        row.connect_active_notify(clone!(
            #[strong(rename_to = this)]
            self,
            #[weak]
            dialog,
            move |row| {
                this.change_settings(&dialog, |settings| settings.sounds = row.is_active());
            }
        ));
        row
    }

    /// The favorites, also those that are not around now, so that they can be taken off the list.
    fn favorites_group(self: &Rc<Self>, dialog: &adw::PreferencesDialog) -> adw::PreferencesGroup {
        let group = adw::PreferencesGroup::builder()
            .title(gettext("Favorites"))
            .description(gettext(
                "Devices marked with a star in the list where you choose a device",
            ))
            .build();
        let favorites = self.settings.borrow().favorites.clone();
        for favorite in favorites {
            // Names come from the network.
            let row = adw::ActionRow::builder()
                .title(&favorite.name)
                .use_markup(false)
                .build();
            let star = star_button(true);
            star.connect_toggled(clone!(
                #[strong(rename_to = this)]
                self,
                #[weak]
                dialog,
                move |star| {
                    if !this.set_favorite(&favorite.fingerprint, &favorite.name, star.is_active()) {
                        toast(&dialog, &gettext("Cannot save the preferences"));
                    }
                }
            ));
            row.add_suffix(&star);
            group.add(&row);
        }
        group
    }

    fn name_row(self: &Rc<Self>, dialog: &adw::PreferencesDialog) -> adw::EntryRow {
        let row = adw::EntryRow::builder()
            .title(gettext("Device Name"))
            .text(self.settings.borrow().name())
            .max_length(MAX_NAME_LEN)
            .show_apply_button(true)
            .build();
        row.connect_apply(clone!(
            #[strong(rename_to = this)]
            self,
            #[weak]
            dialog,
            move |row| {
                this.change_settings(&dialog, |settings| settings.set_name(&row.text()));
                // An empty name has been replaced with the default one.
                let name = this.settings.borrow().name();
                if row.text() != name {
                    // Otherwise the new text would have to be applied too.
                    row.set_show_apply_button(false);
                    row.set_text(&name);
                    row.set_show_apply_button(true);
                }
            }
        ));
        row
    }

    fn folder_row(self: &Rc<Self>, dialog: &adw::PreferencesDialog) -> adw::ActionRow {
        let row = adw::ActionRow::builder()
            .title(gettext("Destination Folder"))
            .subtitle(describe_path(&self.settings.borrow().folder()))
            .use_markup(false)
            .activatable(true)
            .build();
        row.add_suffix(&gtk::Image::from_icon_name("folder-open-symbolic"));
        row.connect_activated(clone!(
            #[strong(rename_to = this)]
            self,
            #[weak]
            dialog,
            move |row| {
                glib::spawn_future_local(this.clone().choose_folder(row.clone(), dialog));
            }
        ));
        row
    }

    async fn choose_folder(self: Rc<Self>, row: adw::ActionRow, dialog: adw::PreferencesDialog) {
        let window = row.root().and_downcast::<gtk::Window>();
        let chooser = gtk::FileDialog::builder()
            .title(gettext("Destination Folder"))
            .initial_folder(&gio::File::for_path(self.settings.borrow().folder()))
            .build();
        // An error means that the user has closed the dialog.
        let Ok(folder) = chooser.select_folder_future(window.as_ref()).await else {
            return;
        };
        match folder.path() {
            Some(path) if is_writable(&folder) => {
                row.set_subtitle(&describe_path(&path));
                self.change_settings(&dialog, |settings| settings.folder = Some(path));
            }
            _ => {
                log::warn!("Cannot write to {}", folder.uri());
                toast(&dialog, &gettext("Files cannot be saved in this folder"));
            }
        }
    }

    fn background_group(self: &Rc<Self>, dialog: &adw::PreferencesDialog) -> adw::PreferencesGroup {
        let background = adw::SwitchRow::builder()
            .title(gettext("Run in the Background After Closing the Window"))
            .active(self.settings.borrow().background)
            .build();
        let autostart = adw::SwitchRow::builder()
            .title(gettext("Start at Login"))
            .active(self.settings.borrow().autostart)
            .build();
        background
            .bind_property("active", &autostart, "sensitive")
            .sync_create()
            .build();

        let busy = Rc::new(Cell::new(false));
        for row in [&background, &autostart] {
            row.connect_active_notify(clone!(
                #[strong(rename_to = this)]
                self,
                #[weak]
                dialog,
                #[weak]
                background,
                #[weak]
                autostart,
                #[strong]
                busy,
                move |_| {
                    if busy.replace(true) {
                        return;
                    }
                    let (this, busy) = (this.clone(), busy.clone());
                    glib::spawn_future_local(async move {
                        this.sync_background(&dialog, &background, &autostart).await;
                        busy.set(false);
                    });
                }
            ));
        }

        let group = adw::PreferencesGroup::new();
        group.add(&background);
        group.add(&autostart);
        group
    }

    /// Makes the settings match the switches. If the system does not agree, the other way round.
    async fn sync_background(
        &self,
        dialog: &adw::PreferencesDialog,
        background: &adw::SwitchRow,
        autostart: &adw::SwitchRow,
    ) {
        // The user may use the switches again in the meantime.
        loop {
            if !background.is_active() {
                autostart.set_active(false);
            }
            let wanted = (background.is_active(), autostart.is_active());
            let current = {
                let settings = self.settings.borrow();
                (settings.background, settings.autostart)
            };
            if wanted == current {
                return;
            }

            // Not working in the background needs no permission, but stopping autostart does.
            let agreed = if wanted.0 || current.1 {
                background::request(wanted.1).await.unwrap_or_else(|e| {
                    log::warn!("The background portal failed: {e}");
                    false
                })
            } else {
                true
            };
            if agreed {
                self.change_settings(dialog, |settings| {
                    (settings.background, settings.autostart) = wanted;
                });
            } else {
                toast(dialog, &gettext("The system did not allow this change"));
                background.set_active(current.0);
                autostart.set_active(current.1);
                return;
            }
        }
    }
}

fn toast(dialog: &adw::PreferencesDialog, message: &str) {
    dialog.add_toast(adw::Toast::new(message));
}

fn is_writable(folder: &gio::File) -> bool {
    let attribute = gio::FILE_ATTRIBUTE_ACCESS_CAN_WRITE;
    folder
        .query_info(
            attribute,
            gio::FileQueryInfoFlags::NONE,
            gio::Cancellable::NONE,
        )
        .is_ok_and(|info| info.boolean(attribute))
}

/// The path for the user to read, with "~" for the home directory.
pub fn describe_path(folder: &Path) -> String {
    let folder = host_path(folder, portal_attribute);
    match folder.strip_prefix(glib::home_dir()) {
        Ok(rest) => Path::new("~").join(rest).display().to_string(),
        Err(_) => folder.display().to_string(),
    }
}

/// The path on the computer. In Flatpak, a folder chosen by the user is somewhere else, in a mount
/// of the portal, which says in an attribute where it really is.
fn host_path(path: &Path, attribute: impl Fn(&Path) -> Option<PathBuf>) -> PathBuf {
    path.ancestors()
        .find_map(|folder| {
            let rest = path.strip_prefix(folder).ok()?;
            Some(attribute(folder)?.join(rest))
        })
        .unwrap_or_else(|| path.to_owned())
}

fn portal_attribute(path: &Path) -> Option<PathBuf> {
    let path = CString::new(path.as_os_str().as_bytes()).ok()?;
    let mut value = vec![0_u8; libc::PATH_MAX as usize];
    // SAFETY: both strings end with NUL, and the buffer has the size given.
    let length = unsafe {
        libc::getxattr(
            path.as_ptr(),
            c"user.document-portal.host-path".as_ptr(),
            value.as_mut_ptr().cast(),
            value.len(),
        )
    };
    value.truncate(usize::try_from(length).ok()?);
    (!value.is_empty()).then(|| OsString::from_vec(value).into())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn folders_of_the_portal_have_their_real_paths() {
        let attribute = |path: &Path| {
            (path == Path::new("/run/user/1000/doc/ab12/Góry")).then(|| "/mnt/dysk/Góry".into())
        };
        let host = |path: &str| host_path(Path::new(path), attribute);
        assert_eq!(
            host("/run/user/1000/doc/ab12/Góry/Wakacje (1)"),
            Path::new("/mnt/dysk/Góry/Wakacje (1)")
        );
        assert_eq!(
            host("/run/user/1000/doc/ab12/Góry"),
            Path::new("/mnt/dysk/Góry/")
        );
        assert_eq!(host("/home/x/Pobrane"), Path::new("/home/x/Pobrane"));
        assert_eq!(portal_attribute(&std::env::temp_dir()), None);
    }
}
