// SPDX-License-Identifier: GPL-3.0-or-later

//! The "Send" tab.

use std::{
    cell::{Cell, RefCell},
    collections::HashMap,
    io,
    net::{Ipv4Addr, SocketAddr, SocketAddrV4},
    rc::{Rc, Weak},
    sync::Arc,
    time::Duration,
};

use adw::prelude::*;
use futures_util::future;
use gettextrs::{gettext, ngettext};
use gtk::{gio, glib, glib::clone};
use tokio_util::sync::CancellationToken;

use super::{
    Devices, Ui, button_row, choose, describe_files, help,
    layout::{Below, fit, fit_low, when_small},
    notifications,
    pages::{Pages, TransferPage},
    pill_button,
    send_many::{Receiver, SendMany},
    set_accessible_name, shown_name, star_button, status_page, suggested_button, text_area,
};
use crate::{
    client::{Content, Error, File, Sent},
    event::Device,
    files,
    i18n::{fill, number},
    network::Network,
    protocol::{DeviceType, PORT},
    settings::Settings,
};

const ICON: &str = "send-to-symbolic";
const SEARCHING: &str = "searching";
const NOT_FOUND: &str = "not-found";
const LIST: &str = "list";
/// Devices that hear us answer sooner. The last announcement is after less than three seconds.
const SEARCH_TIME: Duration = Duration::from_secs(10);

pub struct Send {
    pub pages: Pages,
    start: adw::NavigationPage,
    devices: adw::NavigationPage,
    /// Shows `SEARCHING`, `NOT_FOUND` or `LIST`.
    devices_stack: gtk::Stack,
    list_status: adw::StatusPage,
    list: gtk::ListBox,
    /// Starts choosing several devices.
    several: gtk::Button,
    list_buttons: adw::WrapBox,
    /// Whether there is little place for the list.
    small: Cell<bool>,
    send_selected: gtk::Button,
    stop_selecting: gtk::Button,
    by_address: gtk::Button,
    /// Whether the user is choosing several devices.
    selecting: Cell<bool>,
    transfer: TransferPage,
    result: ResultPage,
    many: SendMany,
    found: Devices,
    /// The number of the search that is going on, if there is any.
    search: Cell<Option<u32>>,
    searches: Cell<u32>,
    /// By fingerprint.
    rows: RefCell<HashMap<String, DeviceRow>>,
    payload: RefCell<Payload>,
    sending: Cell<bool>,
    /// Several devices may need a PIN, but only one is asked for at a time.
    asking_pin: tokio::sync::Mutex<()>,
    network: Rc<Network>,
    toasts: adw::ToastOverlay,
    ui: Weak<Ui>,
}

struct DeviceRow {
    row: adw::ActionRow,
    star: gtk::ToggleButton,
    arrow: gtk::Image,
    /// Instead of the two above, when choosing several devices.
    check: gtk::CheckButton,
}

impl DeviceRow {
    fn set_selecting(&self, selecting: bool) {
        self.star.set_visible(!selecting);
        self.arrow.set_visible(!selecting);
        self.check.set_visible(selecting);
        self.check.set_active(false);
    }
}

#[derive(Clone)]
enum Payload {
    Files {
        files: Arc<[File]>,
        /// The name of the folder, if it is the only thing to send.
        folder: Option<String>,
    },
    Text(String),
}

impl Payload {
    fn describe(&self) -> String {
        match self {
            Self::Files { files, folder } => describe_files(files.len(), folder.as_deref()),
            Self::Text(_) => gettext("Text"),
        }
    }

    fn files(&self) -> Arc<[File]> {
        match self {
            Self::Files { files, .. } => files.clone(),
            // The same name as in the official app.
            Self::Text(text) => Arc::new([File {
                name: format!("{}.txt", uuid::Uuid::new_v4()),
                mime: "text/plain".to_owned(),
                content: Content::Text(text.clone()),
            }]),
        }
    }
}

/// How sending to a device has ended, for the user.
pub struct Outcome {
    pub title: String,
    /// What was sent, or why it was not.
    pub description: String,
    pub failed: bool,
}

/// How a transfer has ended. Used again for every transfer.
struct ResultPage {
    page: adw::NavigationPage,
    status: adw::StatusPage,
    /// Only if something has failed.
    retry: gtk::Button,
    done: gtk::Button,
}

impl ResultPage {
    fn new(pages: &Pages) -> Self {
        let retry = suggested_button(&gettext("Try Again"));
        let done = pill_button(&gettext("Done"));
        let status = status_page(None, "", "", &[retry.upcast_ref(), done.upcast_ref()]);
        Self {
            page: pages.locked_page(&status),
            status,
            retry,
            done,
        }
    }
}

impl Send {
    pub fn new(ui: &Rc<Ui>, toasts: adw::ToastOverlay) -> Rc<Self> {
        let choose = suggested_button(&gettext("Choose Files"));
        let choose_folder = pill_button(&gettext("Choose Folder"));
        let write = pill_button(&gettext("Send Text"));
        let start_buttons = gtk::Box::new(gtk::Orientation::Vertical, 12);
        for button in [&choose, &choose_folder, &write] {
            start_buttons.append(button);
        }
        let pages = Pages::default();
        let start = pages.page(
            &fit_low(
                &status_page(
                    Some(ICON),
                    &gettext("Send Files"),
                    &gettext("Drag files or folders here, or choose them"),
                    &[],
                ),
                None,
                &start_buttons,
            ),
            &gettext("Send"),
        );

        let list = gtk::ListBox::builder()
            .selection_mode(gtk::SelectionMode::None)
            .css_classes(["boxed-list"])
            .build();
        // One for each of the pages below.
        let by_address: [gtk::Button; 3] =
            std::array::from_fn(|_| pill_button(&gettext("Enter IP Address")));
        let several = pill_button(&gettext("Choose Several"));
        let send_selected = suggested_button("");
        let stop_selecting = pill_button(&gettext("Cancel"));
        let list_buttons = button_row(&[&several, &by_address[0], &stop_selecting, &send_selected]);
        let list_status = status_page(Some(ICON), &gettext("Choose a Device"), "", &[]);
        let advice = gettext("Open LocalSend on the other device, on the same network");
        let searching = status_page(
            None,
            &gettext("Searching for Devices…"),
            &advice,
            &[
                by_address[1].upcast_ref(),
                help_button(&toasts).upcast_ref(),
            ],
        );
        searching.set_paintable(Some(&adw::SpinnerPaintable::new(Some(&searching))));
        let search_again = suggested_button(&gettext("Search Again"));
        let not_found = status_page(
            Some("system-search-symbolic"),
            &gettext("No Devices Found"),
            &advice,
            &[
                search_again.upcast_ref(),
                by_address[2].upcast_ref(),
                help_button(&toasts).upcast_ref(),
            ],
        );
        let devices_stack = gtk::Stack::new();
        for (name, status) in [(SEARCHING, &searching), (NOT_FOUND, &not_found)] {
            devices_stack.add_named(&fit(status, Below::Buttons), Some(name));
        }
        let list_bin = fit_low(&list_status, Some(&list), &list_buttons);
        devices_stack.add_named(&list_bin, Some(LIST));
        let devices = pages.page(&devices_stack, &gettext("Choose a Device"));

        let transfer = TransferPage::new(&pages, ICON);
        let result = ResultPage::new(&pages);
        let many = SendMany::new(&pages);
        pages.nav.add(&start);
        let this = Rc::new(Self {
            pages,
            start,
            devices,
            devices_stack,
            list_status,
            list,
            several,
            list_buttons,
            small: Cell::default(),
            send_selected,
            stop_selecting,
            by_address: by_address[0].clone(),
            selecting: Cell::default(),
            transfer,
            result,
            many,
            found: ui.devices.clone(),
            search: Cell::default(),
            searches: Cell::default(),
            rows: RefCell::default(),
            payload: RefCell::new(Payload::Text(String::new())),
            sending: Cell::default(),
            asking_pin: tokio::sync::Mutex::default(),
            network: ui.network.clone(),
            toasts,
            ui: Rc::downgrade(ui),
        });

        this.list.set_sort_func(clone!(
            #[weak]
            this,
            #[upgrade_or]
            gtk::Ordering::Equal,
            move |a, b| this.position(a).cmp(&this.position(b)).into()
        ));
        when_small(
            &list_bin,
            clone!(
                #[weak]
                this,
                move |small| {
                    this.small.set(small);
                    let rows = this.rows.borrow();
                    for device in &*this.found.borrow() {
                        if let Some(DeviceRow { row, .. }) = rows.get(&device.info.fingerprint) {
                            row.set_subtitle(&describe(device, small));
                        }
                    }
                }
            ),
        );
        this.set_selecting(false);
        this.connect_buttons(&choose, &choose_folder, &write, &search_again);
        for button in by_address {
            button.connect_clicked(clone!(
                #[weak]
                this,
                move |_| {
                    glib::spawn_future_local(this.clone().find_by_address());
                }
            ));
        }
        for device in &*this.found.borrow() {
            this.show_device(device);
        }
        this
    }

    fn connect_buttons(
        self: &Rc<Self>,
        choose: &gtk::Button,
        choose_folder: &gtk::Button,
        write: &gtk::Button,
        search_again: &gtk::Button,
    ) {
        choose.connect_clicked(clone!(
            #[weak(rename_to = this)]
            self,
            move |_| {
                glib::spawn_future_local(this.clone().choose_files());
            }
        ));
        choose_folder.connect_clicked(clone!(
            #[weak(rename_to = this)]
            self,
            move |_| {
                glib::spawn_future_local(this.clone().choose_folder());
            }
        ));
        write.connect_clicked(clone!(
            #[weak(rename_to = this)]
            self,
            move |_| this.write_text()
        ));
        // With the same files, also to another device.
        self.result.retry.connect_clicked(clone!(
            #[weak(rename_to = this)]
            self,
            move |_| {
                this.search();
                this.pages.nav.pop_to_page(&this.devices);
            }
        ));
        for done in [&self.result.done, &self.many.done] {
            done.connect_clicked(clone!(
                #[weak(rename_to = this)]
                self,
                move |_| {
                    this.pages.nav.pop_to_page(&this.start);
                }
            ));
        }
        self.many.retry.connect_clicked(clone!(
            #[weak(rename_to = this)]
            self,
            move |_| this.send_again()
        ));
        for (button, selecting) in [(&self.several, true), (&self.stop_selecting, false)] {
            button.connect_clicked(clone!(
                #[weak(rename_to = this)]
                self,
                move |_| this.set_selecting(selecting)
            ));
        }
        self.send_selected.connect_clicked(clone!(
            #[weak(rename_to = this)]
            self,
            move |_| this.send_to_selected()
        ));
        search_again.connect_clicked(clone!(
            #[weak(rename_to = this)]
            self,
            move |_| this.search()
        ));
    }

    pub fn is_busy(&self) -> bool {
        self.sending.get()
    }

    /// Whether there is anything more than the first page.
    pub fn has_pages(&self) -> bool {
        self.pages.nav.visible_page().as_ref() != Some(&self.start)
    }

    async fn choose_files(self: Rc<Self>) {
        let window = self.pages.nav.root().and_downcast::<gtk::Window>();
        let dialog = gtk::FileDialog::builder()
            .title(gettext("Choose Files"))
            .build();
        // An error means that the user has closed the dialog.
        if let Ok(files) = dialog.open_multiple_future(window.as_ref()).await {
            self.offer(files.iter::<gio::File>().flatten().collect())
                .await;
        }
    }

    async fn choose_folder(self: Rc<Self>) {
        let window = self.pages.nav.root().and_downcast::<gtk::Window>();
        let dialog = gtk::FileDialog::builder()
            .title(gettext("Choose Folder"))
            .build();
        if let Ok(folder) = dialog.select_folder_future(window.as_ref()).await {
            self.offer(vec![folder]).await;
        }
    }

    /// Goes to choosing a device for files and folders.
    pub async fn offer(self: Rc<Self>, chosen: Vec<gio::File>) {
        let paths: Vec<_> = chosen.iter().filter_map(|file| file.path()).collect();
        let (files, folder) = gio::spawn_blocking(move || {
            let folder = match &paths[..] {
                [path] if path.is_dir() => Some(files::name(path)),
                _ => None,
            };
            (files::find(&paths), folder)
        })
        .await
        .expect("listing files does not panic");

        // Listing takes a while, so another transfer may have started.
        if self.sending.get() {
            self.toast(&gettext("Wait until sending ends"));
            return;
        }
        match files {
            Ok(files) if !files.is_empty() => {
                self.pages.go_back(&self.start).await;
                let files = files.into();
                self.choose_device(Payload::Files { files, folder }).await;
            }
            Ok(_) if folder.is_some() => self.toast(&gettext("There are no files in this folder")),
            _ => self.toast(&gettext("Cannot read these files")),
        }
    }

    fn write_text(self: &Rc<Self>) {
        let (frame, view) = text_area(&gettext("Text to Send"));
        let next = suggested_button(&gettext("Send"));
        next.set_sensitive(false);
        let buffer = view.buffer();
        buffer.connect_changed(clone!(
            #[weak]
            next,
            move |buffer| next.set_sensitive(buffer.char_count() > 0)
        ));
        next.connect_clicked(clone!(
            #[weak(rename_to = this)]
            self,
            move |_| {
                let text = buffer.text(&buffer.start_iter(), &buffer.end_iter(), false);
                glib::spawn_future_local(async move {
                    this.choose_device(Payload::Text(text.into())).await;
                });
            }
        ));
        let status = status_page(
            None,
            &gettext("Send Text"),
            "",
            &[frame.upcast_ref(), next.upcast_ref()],
        );
        let page = self
            .pages
            .page(&fit(&status, Below::Buttons), &gettext("Send Text"));
        self.pages.nav.push(&page);
        view.grab_focus();
    }

    async fn choose_device(self: &Rc<Self>, payload: Payload) {
        self.list_status
            .set_description(Some(&glib::markup_escape_text(&payload.describe())));
        self.payload.replace(payload);
        self.set_selecting(false);
        self.search();
        self.pages.push(&self.devices).await;
    }

    /// Finds devices that have not heard us yet, and forgets those that are gone.
    fn search(self: &Rc<Self>) {
        self.network.announce();
        self.network.check(&self.found.borrow());
        self.wait_for_devices();
    }

    /// Asks for the address of a device and looks for it there, again if there is none.
    async fn find_by_address(self: Rc<Self>) {
        let mut heading = gettext("Enter IP Address");
        let mut body =
            gettext("LocalSend shows it on the Receive tab, after pressing the button with “i”");
        let mut text = String::new();
        loop {
            let entry = gtk::Entry::builder()
                .text(&text)
                .placeholder_text("192.168.1.20")
                .activates_default(true)
                .build();
            set_accessible_name(&entry, &gettext("IP Address"));
            let find = gettext("Connect");
            let is_valid = |text: &str| parse_address(text).is_some();
            let answer = ask(&self.pages.nav, &heading, &body, &entry, &find, is_valid).await;
            text = answer.unwrap_or_default();
            let Some(address) = parse_address(&text) else {
                return;
            };
            let name = address.ip().to_string();
            let connecting = adw::Toast::new(&fill(
                &gettext("Connecting to {device}…"),
                &[("device", &name)],
            ));
            self.toasts.add_toast(connecting.clone());
            // The task fails only when the network has stopped.
            let found = self.network.find(address).await;
            connecting.dismiss();
            match found.unwrap_or(Err(Error::Unreachable)) {
                Ok(()) => return,
                Err(error) => (heading, body) = explain(&error, &name, &self.payload.borrow()),
            }
        }
    }

    /// Gives devices some time to answer. The spinner costs power, so it does not stay for ever.
    pub fn wait_for_devices(self: &Rc<Self>) {
        let number = self.searches.get() + 1;
        self.searches.set(number);
        self.search.set(Some(number));
        self.update_devices_stack();
        glib::timeout_add_local_once(
            SEARCH_TIME,
            clone!(
                #[weak(rename_to = this)]
                self,
                move || {
                    if this.search.get() == Some(number) {
                        this.search.set(None);
                        this.update_devices_stack();
                    }
                }
            ),
        );
    }

    fn update_devices_stack(&self) {
        let child = if !self.rows.borrow().is_empty() {
            LIST
        } else if self.search.get().is_some() {
            SEARCHING
        } else {
            NOT_FOUND
        };
        self.devices_stack.set_visible_child_name(child);
        self.update_list_buttons();
    }

    /// Starts or ends choosing several devices.
    fn set_selecting(&self, selecting: bool) {
        self.selecting.set(selecting);
        let title = if selecting {
            gettext("Choose Devices")
        } else {
            gettext("Choose a Device")
        };
        // One below another, the main one is the first.
        self.list_buttons.set_wrap_reverse(selecting);
        self.devices.set_title(&title);
        self.list_status.set_title(&title);
        for row in self.rows.borrow().values() {
            row.set_selecting(selecting);
        }
        self.update_list_buttons();
    }

    fn is_selected(&self, fingerprint: &str) -> bool {
        let rows = self.rows.borrow();
        rows.get(fingerprint)
            .is_some_and(|row| row.check.is_active())
    }

    fn update_list_buttons(&self) {
        let rows = self.rows.borrow();
        let selecting = self.selecting.get();
        self.several.set_visible(!selecting && rows.len() > 1);
        self.by_address.set_visible(!selecting);
        self.stop_selecting.set_visible(selecting);
        self.send_selected.set_visible(selecting);
        let selected = rows.values().filter(|row| row.check.is_active()).count();
        self.send_selected.set_sensitive(selected > 0);
        self.send_selected.set_label(&match selected {
            0 => gettext("Send"),
            _ => fill(
                &ngettext(
                    "Send to {n} Device",
                    "Send to {n} Devices",
                    number(selected),
                ),
                &[("n", &selected.to_string())],
            ),
        });
    }

    /// Adds a device to the list, or updates it.
    pub fn show_device(self: &Rc<Self>, device: &Device) {
        let mut rows = self.rows.borrow_mut();
        let fingerprint = device.info.fingerprint.clone();
        let DeviceRow { row, check, .. } = rows.entry(fingerprint.clone()).or_insert_with(|| {
            // Names come from the network, so they must not be parsed as markup.
            let row = adw::ActionRow::builder()
                .name(&fingerprint)
                .use_markup(false)
                .title_lines(1)
                .activatable(true)
                .build();
            row.add_prefix(&gtk::Image::from_icon_name(device_icon(device)));
            let favorite = self
                .ui
                .upgrade()
                .is_some_and(|ui| ui.settings.borrow().is_favorite(&fingerprint));
            let star = star_button(favorite);
            star.connect_toggled(clone!(
                #[weak(rename_to = this)]
                self,
                #[weak]
                row,
                #[strong]
                fingerprint,
                move |star| {
                    let Some(ui) = this.ui.upgrade() else { return };
                    if !ui.set_favorite(&fingerprint, &row.title(), star.is_active()) {
                        this.toast(&gettext("Cannot save the preferences"));
                    }
                }
            ));
            row.add_suffix(&star);
            let arrow = gtk::Image::from_icon_name("go-next-symbolic");
            row.add_suffix(&arrow);
            let check = gtk::CheckButton::builder()
                .valign(gtk::Align::Center)
                .build();
            check.connect_toggled(clone!(
                #[weak(rename_to = this)]
                self,
                move |_| this.update_list_buttons()
            ));
            row.add_suffix(&check);
            row.connect_activated(clone!(
                #[weak(rename_to = this)]
                self,
                #[weak]
                check,
                move |_| {
                    if this.selecting.get() {
                        check.set_active(!check.is_active());
                    } else {
                        this.send_to(&fingerprint);
                    }
                }
            ));
            self.list.append(&row);
            let row = DeviceRow {
                row,
                star,
                arrow,
                check,
            };
            row.set_selecting(self.selecting.get());
            row
        });
        let name = shown_name(&device.info.alias);
        row.set_title(&name);
        set_accessible_name(check, &name);
        row.set_subtitle(&describe(device, self.small.get()));
        drop(rows);
        self.update_devices_stack();
    }

    pub fn show_favorites(&self, settings: &Settings) {
        for (fingerprint, DeviceRow { star, .. }) in &*self.rows.borrow() {
            star.set_active(settings.is_favorite(fingerprint));
        }
        self.list.invalidate_sort();
    }

    /// What the list is sorted by: favorites are first, in the order they were marked, then the
    /// other devices, in the order they were found. The name of a row is the fingerprint.
    fn position(&self, row: &gtk::ListBoxRow) -> (usize, usize) {
        self.position_of(&row.widget_name())
    }

    fn position_of(&self, fingerprint: &str) -> (usize, usize) {
        let favorite = self
            .ui
            .upgrade()
            .and_then(|ui| ui.settings.borrow().favorite_position(fingerprint));
        let found = self
            .found
            .borrow()
            .iter()
            .position(|device| device.info.fingerprint == fingerprint);
        // A new device is not in `found` yet.
        (favorite.unwrap_or(usize::MAX), found.unwrap_or(usize::MAX))
    }

    /// Leaves only devices that are still in `found`.
    pub fn remove_lost_devices(&self) {
        let found = self.found.borrow();
        self.rows
            .borrow_mut()
            .retain(|fingerprint, DeviceRow { row, .. }| {
                let is_found = found
                    .iter()
                    .any(|device| device.info.fingerprint == *fingerprint);
                if !is_found {
                    self.list.remove(row);
                }
                is_found
            });
        self.update_devices_stack();
    }

    fn send_to(self: &Rc<Self>, fingerprint: &str) {
        let device = self
            .found
            .borrow()
            .iter()
            .find(|device| device.info.fingerprint == fingerprint)
            .cloned();
        let Some(device) = device else { return };
        if self.sending.replace(true) {
            return;
        }

        let what = self.payload.borrow().describe();
        let files = self.payload.borrow().files();
        let this = self.clone();
        glib::spawn_future_local(async move {
            let started = async |cancel| {
                this.transfer.start(
                    &gettext("Waiting for Acceptance…"),
                    &describe_receiver(&what, &shown_name(&device.info.alias)),
                    cancel,
                );
                // It is still there after asking for the PIN.
                if this.pages.nav.visible_page().as_ref() != Some(&this.transfer.page) {
                    this.pages.push(&this.transfer.page).await;
                }
            };
            let sending = gettext("Sending…");
            let progress = |fraction| this.transfer.set_progress(&sending, fraction);
            let result = this.deliver(&device, &files, started, progress).await;
            this.sending.set(false);
            match result {
                Some(result) => this.finish(&device, &what, result),
                None => this.pages.go_back(&this.devices).await,
            }
        });
    }

    fn send_to_selected(self: &Rc<Self>) {
        let mut devices = self.found.borrow().clone();
        devices.retain(|device| self.is_selected(&device.info.fingerprint));
        // In the order of the list.
        devices.sort_by_key(|device| self.position_of(&device.info.fingerprint));
        self.set_selecting(false);
        match &devices[..] {
            [] => {}
            [device] => self.send_to(&device.info.fingerprint),
            _ => {
                let what = self.payload.borrow().describe();
                self.send_to_many(|| self.many.start(devices, &what));
            }
        }
    }

    fn send_again(self: &Rc<Self>) {
        let newest = |device: &Device| {
            let found = self.found.borrow();
            let same = |known: &&Device| known.info.fingerprint == device.info.fingerprint;
            found.iter().find(same).cloned()
        };
        self.send_to_many(|| self.many.restart(newest));
    }

    /// Sends to all devices at the same time, so that none waits for another one.
    fn send_to_many(self: &Rc<Self>, start: impl FnOnce() -> Vec<Rc<Receiver>>) {
        if self.sending.replace(true) {
            return;
        }
        let receivers = start();
        let what = self.payload.borrow().describe();
        let files = self.payload.borrow().files();
        let this = self.clone();
        glib::spawn_future_local(async move {
            if this.pages.nav.visible_page().as_ref() != Some(&this.many.page) {
                this.pages.push(&this.many.page).await;
            }
            future::join_all(receivers.iter().map(async |receiver| {
                let device = &receiver.device;
                let started = async |cancel| receiver.start(cancel);
                let progress = |fraction| receiver.set_progress(fraction);
                let result = this.deliver(device, &files, started, progress).await;
                let outcome = result.and_then(|result| this.outcome(device, &what, result));
                receiver.finish(&what, outcome);
            }))
            .await;
            this.sending.set(false);
            match this.many.finish(&what) {
                Some(outcome) => this.notify(&outcome),
                None => this.canceled(),
            }
        });
    }

    /// Sends files to one device. `started` gets what cancels it, again after asking for the PIN.
    /// `None` if the user does not want to give the PIN.
    async fn deliver(
        &self,
        device: &Device,
        files: &Arc<[File]>,
        started: impl AsyncFn(CancellationToken),
        progress: impl Fn(f64),
    ) -> Option<Result<Sent, Error>> {
        let mut pin = None;
        loop {
            let transfer = self.network.send(device.clone(), files.clone(), pin);
            started(transfer.cancel.clone()).await;
            let result = transfer.finished(&progress).await;
            self.pages.settled().await;
            // As in the official app: asked again until it is right, or the receiver has had
            // enough of wrong ones.
            let wrong = match &result {
                Err(Error::PinRequired) => false,
                Err(Error::WrongPin) => true,
                _ => return Some(result),
            };
            let _asking = self.asking_pin.lock().await;
            pin = Some(ask_pin(&self.pages.nav, &shown_name(&device.info.alias), wrong).await?);
        }
    }

    fn finish(&self, device: &Device, what: &str, result: Result<Sent, Error>) {
        let Some(mut outcome) = self.outcome(device, what, result) else {
            self.canceled();
            return;
        };
        if !outcome.failed {
            let name = shown_name(&device.info.alias);
            outcome.description = describe_receiver(&outcome.description, &name);
        }
        self.show_result(&outcome);
        self.notify(&outcome);
    }

    fn canceled(&self) {
        self.pages.nav.pop_to_page(&self.start);
        self.toast(&gettext("Sending canceled"));
    }

    fn notify(&self, outcome: &Outcome) {
        if let Some(ui) = self.ui.upgrade() {
            notifications::sent(&ui.app, &outcome.title, &outcome.description);
            // The notification has said everything, but only the window can try again.
            ui.release_window(!outcome.failed);
        }
    }

    /// Describes how sending `what` has ended. `None` if the user has canceled it. A device that
    /// is gone is also removed from the list.
    fn outcome(&self, device: &Device, what: &str, result: Result<Sent, Error>) -> Option<Outcome> {
        let name = &*shown_name(&device.info.alias);
        let (title, description, failed) = match result {
            Ok(Sent {
                saved, accepted, ..
            }) if saved == accepted => {
                let what = match &*self.payload.borrow() {
                    // The receiver may have accepted only some files.
                    Payload::Files { files, .. } if saved < files.len() => {
                        describe_files(saved, None)
                    }
                    _ => what.to_owned(),
                };
                (gettext("Sent"), what, false)
            }
            Err(Error::CancelledByUs) => return None,
            Ok(Sent {
                saved,
                accepted,
                problem,
            }) => {
                let title = if saved == 0 {
                    gettext("Sending Failed")
                } else {
                    let title = ngettext(
                        "Sent {saved} of {n} File",
                        "Sent {saved} of {n} Files",
                        number(accepted),
                    );
                    let (saved, n) = (saved.to_string(), accepted.to_string());
                    fill(&title, &[("saved", &saved), ("n", &n)])
                };
                let reason = match problem {
                    // It was there a moment ago.
                    None | Some(Error::Unreachable) => {
                        gettext("The connection to the device was lost")
                    }
                    Some(Error::NotSaved) => not_saved(name, accepted - saved),
                    Some(error) => explain(&error, name, &self.payload.borrow()).1,
                };
                (title, reason, true)
            }
            Err(error) => {
                if matches!(error, Error::WrongCertificate | Error::Unreachable) {
                    self.found
                        .borrow_mut()
                        .retain(|known| known.info.fingerprint != device.info.fingerprint);
                    self.remove_lost_devices();
                }
                let (title, description) = explain(&error, name, &self.payload.borrow());
                (title, description, true)
            }
        };
        Some(Outcome {
            title,
            description,
            failed,
        })
    }

    fn show_result(&self, outcome: &Outcome) {
        let Outcome {
            title,
            description,
            failed,
        } = outcome;
        let ResultPage {
            page,
            status,
            retry,
            done,
        } = &self.result;
        retry.set_visible(*failed);
        if *failed {
            done.remove_css_class("suggested-action");
        } else {
            done.add_css_class("suggested-action");
        }
        page.set_title(title);
        status.set_icon_name(Some(if *failed {
            "dialog-error-symbolic"
        } else {
            "object-select-symbolic"
        }));
        status.set_title(title);
        status.set_description(Some(&glib::markup_escape_text(description)));
        self.pages.nav.push(page);
    }

    fn toast(&self, message: &str) {
        self.toasts.add_toast(adw::Toast::new(message));
    }
}

/// Asks for the PIN that `device` requires, again if the last one was `wrong`. `None` if the user
/// does not want to send any more.
async fn ask_pin(parent: &impl IsA<gtk::Widget>, device: &str, wrong: bool) -> Option<String> {
    let entry = gtk::PasswordEntry::builder()
        .show_peek_icon(true)
        .activates_default(true)
        .build();
    set_accessible_name(&entry, &gettext("PIN"));
    let heading = if wrong {
        gettext("Wrong PIN")
    } else {
        gettext("Enter the PIN")
    };
    let body = fill(&pin_needed(), &[("device", device)]);
    let is_valid = |text: &str| !text.is_empty();
    ask(parent, &heading, &body, &entry, &gettext("Send"), is_valid).await
}

/// Asks for something to write in `entry`. The button with the label `action` works when it
/// `is_valid`. `None` if the user has changed their mind.
async fn ask(
    parent: &impl IsA<gtk::Widget>,
    heading: &str,
    body: &str,
    entry: &(impl IsA<gtk::Editable> + IsA<gtk::Widget>),
    action: &str,
    is_valid: fn(&str) -> bool,
) -> Option<String> {
    let dialog = adw::AlertDialog::builder()
        .heading(heading)
        .body(body)
        .extra_child(entry)
        .close_response("cancel")
        .default_response("done")
        .build();
    dialog.add_responses(&[("cancel", &gettext("Cancel")), ("done", action)]);
    dialog.set_response_appearance("done", adw::ResponseAppearance::Suggested);
    dialog.set_response_enabled("done", is_valid(entry.text().trim()));
    entry.connect_changed(clone!(
        #[weak]
        dialog,
        move |entry| dialog.set_response_enabled("done", is_valid(entry.text().trim()))
    ));
    // After the dialog has taken the focus for itself.
    let focus: &gtk::Widget = entry.upcast_ref();
    glib::idle_add_local_once(clone!(
        #[weak]
        focus,
        move || {
            focus.grab_focus();
        }
    ));
    let response = choose(dialog, parent).await;
    (response == "done").then(|| entry.text().trim().to_owned())
}

/// An address like "192.168.1.20", or "192.168.1.20:53318" for a device with another port.
fn parse_address(text: &str) -> Option<SocketAddr> {
    let address = text.parse::<SocketAddrV4>().or_else(|_| {
        text.parse::<Ipv4Addr>()
            .map(|ip| SocketAddrV4::new(ip, PORT))
    });
    address.ok().map(SocketAddr::V4)
}

fn pin_needed() -> String {
    gettext("{device} accepts files only with the PIN set in its LocalSend settings")
}

fn help_button(toasts: &adw::ToastOverlay) -> gtk::Button {
    let button = pill_button(&gettext("Don’t See Your Devices?"));
    button.connect_clicked(clone!(
        #[weak]
        toasts,
        move |button| {
            let button = button.clone();
            glib::spawn_future_local(async move { help::show(&button, &toasts).await });
        }
    ));
    button
}

/// "3 files to: iPhone".
pub fn describe_receiver(what: &str, device: &str) -> String {
    // Translators: {what} is “Text” or “3 files”.
    let text = gettext("{what} to: {device}");
    fill(&text, &[("what", what), ("device", device)])
}

/// Title and description for the user, after sending `payload`.
fn explain(error: &Error, name: &str, payload: &Payload) -> (String, String) {
    let about = |text: String| fill(&text, &[("device", name)]);
    match error {
        Error::Rejected => (
            gettext("Declined"),
            about(gettext("{device} didn’t accept the transfer")),
        ),
        Error::Busy => (
            gettext("Device Is Busy"),
            gettext("Another transfer is in progress there. Try again in a moment"),
        ),
        // LocalSend counts wrong PINs until it is restarted. Beam has no PIN, but it accepts only
        // some texts until they are read.
        Error::TooManyRequests => match payload {
            Payload::Files { .. } => (
                gettext("Too Many Attempts"),
                about(gettext(
                    "The wrong PIN was entered too many times. Restart LocalSend on {device} and try again",
                )),
            ),
            Payload::Text(_) => (
                gettext("Text Not Accepted"),
                about(gettext(
                    "Close any unread texts on {device}. If the wrong PIN was entered too many times, restart the app there",
                )),
            ),
        },
        // Asked for before it comes to this.
        Error::PinRequired | Error::WrongPin => (gettext("PIN Required"), about(pin_needed())),
        Error::CancelledByReceiver => (
            gettext("Transfer Interrupted"),
            about(gettext("{device} canceled the transfer")),
        ),
        Error::WrongCertificate => (
            gettext("This Is Not the Right Device"),
            about(gettext(
                "The certificate does not match {device}, so nothing was sent",
            )),
        ),
        Error::OwnAddress => (
            gettext("This Is Your Computer"),
            gettext("Enter the address of the other device"),
        ),
        Error::File { name, kind } => {
            let text = match kind {
                io::ErrorKind::NotFound => gettext("“{file}” does not exist any more"),
                _ => gettext("“{file}” cannot be read"),
            };
            (
                gettext("Cannot Read the File"),
                fill(&text, &[("file", name)]),
            )
        }
        Error::NotSaved => {
            let files = match payload {
                Payload::Files { files, .. } => files.len(),
                // It was too long for the request.
                Payload::Text(_) => 1,
            };
            (gettext("Sending Failed"), not_saved(name, files))
        }
        Error::Unexpected(status) => {
            let text = gettext("{device} responded with the error {code}");
            let code = status.as_u16().to_string();
            (
                gettext("Sending Failed"),
                fill(&text, &[("device", name), ("code", &code)]),
            )
        }
        Error::CancelledByUs => (gettext("Sending canceled"), String::new()),
        Error::Unreachable => (
            gettext("Cannot Connect"),
            about(gettext(
                "Check that {device} is on the same network, has LocalSend open, and has Encryption turned on in its settings",
            )),
        ),
    }
}

/// Why `files` files are missing on the device.
fn not_saved(name: &str, files: usize) -> String {
    let text = ngettext(
        "{device} couldn’t save the file. It may be out of space",
        "{device} couldn’t save the files. It may be out of space",
        number(files),
    );
    fill(&text, &[("device", name)])
}

pub fn device_icon(device: &Device) -> &'static str {
    match device.info.device_type {
        Some(DeviceType::Mobile) => "phone-symbolic",
        Some(DeviceType::Web) => "web-browser-symbolic",
        Some(DeviceType::Headless) => "utilities-terminal-symbolic",
        Some(DeviceType::Server) => "network-server-symbolic",
        Some(DeviceType::Desktop) | None => "computer-symbolic",
    }
}

/// The model, the type and the address. In a `small` window, the type only if
/// the model is not known: the icon shows it too.
fn describe(device: &Device, small: bool) -> String {
    let type_name = device
        .info
        .device_type
        .map(|device_type| match device_type {
            DeviceType::Mobile => gettext("Mobile device"),
            DeviceType::Desktop => gettext("Computer"),
            DeviceType::Web => gettext("Web browser"),
            DeviceType::Headless => gettext("Terminal"),
            DeviceType::Server => gettext("Server"),
        });
    let model = device.info.device_model.as_deref().map(shown_name);
    let ip = device.ip.to_string();
    let type_name = type_name.filter(|_| !small || model.is_none());
    [model.as_deref(), type_name.as_deref(), Some(&ip)]
        .into_iter()
        .flatten()
        .collect::<Vec<_>>()
        .join(" · ")
}

#[cfg(test)]
mod tests {
    use std::time::Instant;

    use super::*;
    use crate::protocol::{DeviceInfo, Scheme};

    #[test]
    fn addresses_can_have_a_port() {
        let parse = |text| parse_address(text).map(|address| address.to_string());
        assert_eq!(parse("192.168.1.20").unwrap(), "192.168.1.20:53317");
        assert_eq!(parse("192.168.1.20:80").unwrap(), "192.168.1.20:80");
        for wrong in ["", "192.168.1", "192.168.1.300", "iphone.local", "::1"] {
            assert_eq!(parse(wrong), None);
        }
    }

    #[test]
    fn models_are_cut_short_and_types_left_out() {
        let mut device = Device {
            info: DeviceInfo {
                alias: "Phone".into(),
                version: "2.1".into(),
                device_model: Some("x".repeat(1000)),
                device_type: None,
                fingerprint: String::new(),
                port: 53317,
                protocol: Scheme::Https,
                download: false,
            },
            ip: Ipv4Addr::new(10, 0, 0, 2).into(),
            seen: Instant::now(),
        };
        assert_eq!(describe(&device, false), "x".repeat(99) + "… · 10.0.0.2");

        device.info.device_type = Some(DeviceType::Mobile);
        device.info.device_model = Some("iPhone".into());
        assert_eq!(describe(&device, true), "iPhone · 10.0.0.2");
        device.info.device_model = None;
        assert_eq!(describe(&device, true), "Mobile device · 10.0.0.2");
    }

    #[test]
    fn advice_after_too_many_requests() {
        let files = Payload::Files {
            files: Arc::new([]),
            folder: None,
        };
        let text = Payload::Text(String::new());
        let explain = |payload| explain(&Error::TooManyRequests, "iPhone", payload);

        let (title, advice) = explain(&files);
        assert_eq!(title, "Too Many Attempts");
        assert!(advice.contains("Restart LocalSend on iPhone"), "{advice}");
        assert!(!advice.contains("unread"), "{advice}");

        let (title, advice) = explain(&text);
        assert_eq!(title, "Text Not Accepted");
        assert!(advice.contains("unread texts on iPhone"), "{advice}");
        assert!(advice.contains("PIN"), "{advice}");
    }

    #[test]
    fn files_that_were_not_saved_are_counted() {
        assert!(not_saved("iPhone", 1).contains("save the file."));
        assert!(not_saved("iPhone", 2).contains("save the files."));
    }
}
