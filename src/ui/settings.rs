//! The settings dialog.

use std::{
    cell::{Cell, RefCell},
    path::Path,
    rc::Rc,
};

use adw::prelude::*;
use gtk::{gio, glib, glib::clone};

use super::add_quit_shortcut;
use crate::{
    background,
    settings::{self, Settings},
};

/// The name has to fit in a single datagram, along with everything else.
const MAX_NAME_LEN: i32 = 64;

/// Stores the settings and puts them into effect.
pub struct Editor {
    settings: RefCell<Settings>,
    apply: Box<dyn Fn(&Settings)>,
}

impl Editor {
    /// `apply` is called now, and after every change.
    pub fn new(settings: Settings, apply: impl Fn(&Settings) + 'static) -> Rc<Self> {
        apply(&settings);
        Rc::new(Self {
            settings: RefCell::new(settings),
            apply: Box::new(apply),
        })
    }

    pub fn show_dialog(self: &Rc<Self>, parent: &impl IsA<gtk::Widget>) {
        let dialog = adw::PreferencesDialog::builder()
            .title("Ustawienia")
            .build();
        let page = adw::PreferencesPage::new();
        let receiving = adw::PreferencesGroup::new();
        receiving.add(&self.name_row(&dialog));
        receiving.add(&self.folder_row(&dialog));
        page.add(&receiving);
        page.add(&self.background_group(&dialog));
        dialog.add(&page);
        add_quit_shortcut(&dialog);
        dialog.present(Some(parent));
    }

    fn change(&self, dialog: &adw::PreferencesDialog, change: impl FnOnce(&mut Settings)) {
        let mut settings = self.settings.borrow_mut();
        change(&mut settings);
        (self.apply)(&settings);
        if let Err(e) = settings.save(&settings::dir()) {
            log::error!("Could not save the settings: {e}");
            toast(dialog, "Nie udało się zapisać ustawień");
        }
    }

    fn name_row(self: &Rc<Self>, dialog: &adw::PreferencesDialog) -> adw::EntryRow {
        let row = adw::EntryRow::builder()
            .title("Nazwa urządzenia")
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
                this.change(&dialog, |settings| settings.set_name(&row.text()));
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
            .title("Folder zapisu")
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
            .title("Folder zapisu")
            .initial_folder(&gio::File::for_path(self.settings.borrow().folder()))
            .build();
        // An error means that the user has closed the dialog.
        let Ok(folder) = chooser.select_folder_future(window.as_ref()).await else {
            return;
        };
        match folder.path() {
            Some(path) if is_writable(&folder) => {
                row.set_subtitle(&describe_path(&path));
                self.change(&dialog, |settings| settings.folder = Some(path));
            }
            _ => {
                log::warn!("Cannot write to {}", folder.uri());
                toast(&dialog, "W tym folderze nie można zapisywać plików");
            }
        }
    }

    fn background_group(self: &Rc<Self>, dialog: &adw::PreferencesDialog) -> adw::PreferencesGroup {
        let background = adw::SwitchRow::builder()
            .title("Działaj w tle po zamknięciu okna")
            .active(self.settings.borrow().background)
            .build();
        let autostart = adw::SwitchRow::builder()
            .title("Uruchamiaj przy logowaniu")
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
                self.change(dialog, |settings| {
                    (settings.background, settings.autostart) = wanted;
                });
            } else {
                toast(dialog, "System nie pozwolił na tę zmianę");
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

/// Shortens the home directory to "~".
pub fn describe_path(folder: &Path) -> String {
    match folder.strip_prefix(glib::home_dir()) {
        Ok(rest) => Path::new("~").join(rest).display().to_string(),
        Err(_) => folder.display().to_string(),
    }
}
