// SPDX-License-Identifier: GPL-3.0-or-later

//! What the user sees: the window, its dialogs and notifications.

mod help;
mod layout;
mod notifications;
mod pages;
mod receive;
mod send;
mod send_many;
mod settings;
mod sounds;
mod thumbnail;
mod window;

use std::{
    borrow::Cow,
    cell::{Cell, RefCell},
    io,
    rc::Rc,
    time::Duration,
};

use adw::prelude::*;
use async_channel::Receiver;
use gettextrs::{gettext, ngettext};
use gtk::{gdk, gio, glib, glib::clone};

use crate::{
    background, config,
    event::{Device, Event},
    i18n::{fill, number},
    memory,
    network::Network,
    settings::Settings,
    update,
};
use receive::{Page, Unread};
use sounds::Sound;
use window::Window;

/// Devices that have been found, in this order.
type Devices = Rc<RefCell<Vec<Device>>>;

const RELEASE_DELAY: Duration = Duration::from_secs(5);
/// How long a message that files cannot be saved keeps the next one away. Another device can try
/// many times a second, and each message is a notification and a page that stays in memory for the
/// same reason as in `release_window_later`.
const NO_ACCESS_DELAY: Duration = Duration::from_secs(1);

/// Everything that has to be kept without the window. Beam may run in the background for weeks, so
/// the window exists only when it is needed.
pub struct Ui {
    app: adw::Application,
    network: Rc<Network>,
    settings: RefCell<Settings>,
    devices: Devices,
    unread: Unread,
    /// What is wrong, shown at the top of the window.
    problem: RefCell<Option<String>>,
    /// What stays wrong until Beam closes, shown when nothing else is.
    lasting: Option<String>,
    window: RefCell<Option<Rc<Window>>>,
    release: RefCell<Option<glib::SourceId>>,
    /// Keeps Beam running without the window.
    hold: RefCell<Option<gio::ApplicationHoldGuard>>,
    asks_to_quit: Cell<bool>,
    /// Whether there is a newer version than this one.
    updated: Cell<bool>,
    update_monitor: RefCell<Option<gio::FileMonitor>>,
}

impl Ui {
    /// Handles `events`, without showing the window.
    pub fn start(
        app: &adw::Application,
        network: Rc<Network>,
        events: Receiver<Event>,
        settings: Settings,
        certificate_saved: bool,
    ) -> Rc<Self> {
        // Otherwise the next start makes another one, and other devices see a new device.
        let lasting = (!certificate_saved).then(|| {
            gettext(
                "Beam cannot save its certificate. After a restart, other devices will see it as a new device",
            )
        });
        let ui = Rc::new(Self {
            app: app.clone(),
            network,
            settings: RefCell::new(settings),
            devices: Devices::default(),
            unread: Unread::default(),
            problem: RefCell::default(),
            lasting,
            window: RefCell::default(),
            release: RefCell::default(),
            hold: RefCell::default(),
            asks_to_quit: Cell::default(),
            updated: Cell::default(),
            update_monitor: RefCell::default(),
        });
        ui.set_problem(None);
        ui.apply_settings();
        ui.add_actions();
        ui.add_notification_actions();
        app.connect_shutdown(|app| {
            // The new version answers to the notifications of this one.
            if !update::restarts() {
                notifications::withdraw_all(app);
            }
        });
        ui.update_monitor.replace(update::watch(clone!(
            #[weak]
            ui,
            move || {
                ui.updated.set(true);
                ui.restart_if_updated();
            }
        )));
        glib::spawn_future_local(ui.clone().handle(events));
        ui
    }

    /// Shows the window.
    pub fn present(self: &Rc<Self>) {
        self.window().widget.present();
        #[cfg(debug_assertions)]
        self.offer_for_screenshot();
    }

    /// Shows the window with the files, ready to send them.
    pub fn open(self: &Rc<Self>, files: &[gio::File]) {
        self.present();
        self.window().offer(files.to_vec());
    }

    /// Debug builds only: `BEAM_DEBUG_OFFER=/path` is offered to devices as if it was dragged into
    /// the window (`build-aux/zrzuty.sh`).
    #[cfg(debug_assertions)]
    fn offer_for_screenshot(self: &Rc<Self>) {
        if let Some(path) = std::env::var_os("BEAM_DEBUG_OFFER") {
            let send = self.window().send.clone();
            glib::spawn_future_local(send.offer(vec![gio::File::for_path(path)]));
        }
    }

    /// The window, also if it is hidden. Creates it if needed.
    fn window(self: &Rc<Self>) -> Rc<Window> {
        if let Some(window) = &*self.window.borrow() {
            return window.clone();
        }
        let window = Window::new(self);
        window.receive.set_name(&self.settings.borrow().name());
        self.window.replace(Some(window.clone()));
        window
    }

    /// Frees the window if it is hidden and nothing is going on in it. `seen` is whether the user
    /// has seen its current pages.
    fn release_window(&self, seen: bool) {
        let needed = self.window.borrow().as_ref().is_some_and(|window| {
            window.widget.is_visible()
                || window.receive.is_busy()
                || window.send.is_busy()
                || (!seen && window.send.has_pages())
        });
        if !needed && self.window.take().is_some() {
            // Drawing takes most of the memory of Beam. It is free now; in a moment, as the window
            // may still be in use here.
            glib::idle_add_local_once(memory::release);
        }
        self.restart_if_updated();
    }

    /// Calls `release_window` once requests stop coming. libadwaita 1.10.0 never frees about 30 KiB
    /// of each window, and another device can ask many times a second, so they share one. When
    /// GNOME has a version with its commit ade7df25, `release_window` itself is enough.
    fn release_window_later(self: &Rc<Self>) {
        // Until then it opens on the tab of a new window.
        if let Some(window) = &*self.window.borrow()
            && !window.widget.is_visible()
            && !window.receive.is_busy()
            && self.unread.borrow().is_empty()
        {
            window.show_send();
        }
        if let Some(earlier) = self.release.take() {
            earlier.remove();
        }
        let release = glib::timeout_add_local_once(
            RELEASE_DELAY,
            clone!(
                #[strong(rename_to = ui)]
                self,
                move || {
                    ui.release.take();
                    ui.release_window(false);
                }
            ),
        );
        self.release.replace(Some(release));
    }

    /// Starts the new version, if there is one and nobody would notice: Beam is in the background,
    /// nothing is being transferred (that takes the window, also a hidden one), and there is no
    /// text to read, as it is only in memory.
    fn restart_if_updated(&self) {
        let has_text = || {
            let unread = self.unread.borrow();
            unread
                .iter()
                .any(|page| matches!(**page, Page::Text { .. }))
        };
        if self.updated.get()
            && self.settings.borrow().background
            && self.window.borrow().is_none()
            && !has_text()
        {
            update::restart(&self.app);
        }
    }

    /// Whether files are being sent or received.
    fn is_transferring(&self) -> bool {
        let window = self.window.borrow();
        window
            .as_ref()
            .is_some_and(|window| window.send.is_busy() || window.receive.is_receiving())
    }

    /// Closes Beam. Asks first if it would interrupt a transfer.
    fn quit(self: &Rc<Self>) {
        let window = self.window.borrow().clone();
        match window {
            Some(window) if self.is_transferring() && window.widget.is_visible() => {
                if self.asks_to_quit.replace(true) {
                    return;
                }
                let ui = self.clone();
                glib::spawn_future_local(async move {
                    let interrupt = ask_to_interrupt(&window.widget).await;
                    ui.asks_to_quit.set(false);
                    if interrupt {
                        quit_now(&ui.app);
                    }
                });
            }
            window => {
                if window.is_none_or(|window| !window.widget.is_visible())
                    && let Some(bus) = self.app.dbus_connection()
                {
                    background::leave_list(&bus);
                }
                quit_now(&self.app);
            }
        }
    }

    /// Puts the settings into effect.
    fn apply_settings(&self) {
        let settings = self.settings.borrow();
        self.network.set_name(settings.name());
        self.network.set_folder(settings.folder());
        if let Some(window) = &*self.window.borrow() {
            window.receive.set_name(&settings.name());
            window.send.show_favorites(&settings);
            window.receive.show_favorites(&settings);
        }
        self.hold
            .replace(settings.background.then(|| self.app.hold()));
    }

    async fn handle(self: Rc<Self>, events: Receiver<Event>) {
        while let Ok(event) = events.recv().await {
            match event {
                Event::Found(device) => self.add_device(device),
                Event::Lost(device) => self.remove_device(&device),
                Event::Online(online) => {
                    self.set_problem((!online).then(|| gettext("No network connection")));
                    // Those from the previous network may be out of reach now.
                    self.network.check(&self.devices.borrow());
                    if let Some(window) = &*self.window.borrow() {
                        window.send.wait_for_devices();
                    }
                }
                Event::Failed(error) => {
                    log::error!("Network failed: {error}");
                    self.set_problem(Some(match error.kind() {
                        io::ErrorKind::AddrInUse => {
                            gettext(
                                "Port 53317 is in use. Close the other LocalSend app and start Beam again",
                            )
                        }
                        _ => gettext("The network does not work. Start Beam again"),
                    }));
                }
                Event::Text {
                    sender,
                    text,
                    place,
                } => {
                    let sender = shown_name(&sender).into_owned();
                    notifications::text(&self.app, &sender, receive::link(&text));
                    self.play(Sound::Received);
                    if let Some(window) = &*self.window.borrow()
                        && window.widget.is_active()
                    {
                        window.receive.copy(&text);
                    }
                    let page = Rc::new(Page::Text {
                        sender,
                        text,
                        _place: place,
                    });
                    self.unread.borrow_mut().push(page.clone());
                    if let Some(window) = &*self.window.borrow() {
                        window.show_received();
                        window.receive.show(page);
                    }
                }
                Event::Request(request) => {
                    let ask = !self
                        .settings
                        .borrow()
                        .accepts_without_asking(&request.device.info.fingerprint);
                    let ui = self.clone();
                    glib::spawn_future_local(async move {
                        let window = ui.window();
                        window.show_received();
                        window.receive.clone().handle(request, ask).await;
                        ui.release_window_later();
                    });
                }
                Event::NoAccess {
                    files,
                    folder,
                    place,
                } => {
                    let ui = self.clone();
                    glib::spawn_future_local(async move {
                        let window = ui.window();
                        window.show_received();
                        window.receive.clone().refuse(files, folder).await;
                        glib::timeout_future(NO_ACCESS_DELAY).await;
                        drop(place);
                        ui.release_window_later();
                    });
                }
            }
        }
    }

    fn add_device(&self, device: Device) {
        if let Some(window) = &*self.window.borrow() {
            window.send.show_device(&device);
        }
        let mut devices = self.devices.borrow_mut();
        let fingerprint = &device.info.fingerprint;
        match devices
            .iter_mut()
            .find(|known| known.info.fingerprint == *fingerprint)
        {
            Some(known) => *known = device,
            None => devices.push(device),
        }
    }

    fn remove_device(&self, lost: &Device) {
        let fingerprint = &lost.info.fingerprint;
        // It may have answered an announcement in the meantime.
        self.devices
            .borrow_mut()
            .retain(|known| known.info.fingerprint != *fingerprint || known.seen > lost.seen);
        if let Some(window) = &*self.window.borrow() {
            window.send.remove_lost_devices();
        }
    }

    /// Plays the sound, if the user wants to hear them.
    fn play(&self, sound: Sound) {
        if self.settings.borrow().sounds {
            sounds::play(sound);
        }
    }

    /// Shows `problem`, or the one that lasts until Beam closes.
    fn set_problem(&self, problem: Option<String>) {
        let problem = problem.or_else(|| self.lasting.clone());
        if let Some(window) = &*self.window.borrow() {
            window.show_problem(problem.as_deref());
        }
        self.problem.replace(problem);
    }

    /// Opens a received file or folder, or shows the file in its folder. If it is gone, the window
    /// says so.
    fn open_received(self: &Rc<Self>, file: &gio::File, in_folder: bool) {
        let launcher = gtk::FileLauncher::new(Some(file));
        let window = self
            .app
            .active_window()
            .filter(|window| window.is_visible());
        let ui = self.clone();
        let done = move |result: Result<(), glib::Error>| {
            if let Err(e) = result
                && !e.matches(gtk::DialogError::Dismissed)
                && !e.matches(gtk::DialogError::Cancelled)
            {
                log::warn!("Could not open a received file: {e}");
                ui.present();
                let message = gettext("It is no longer where it was");
                ui.window().receive.toast(&message);
            }
        };
        if in_folder {
            launcher.open_containing_folder(window.as_ref(), gio::Cancellable::NONE, done);
        } else {
            launcher.launch(window.as_ref(), gio::Cancellable::NONE, done);
        }
    }

    fn show_about(self: &Rc<Self>) {
        let dialog = adw::AboutDialog::builder()
            .application_name(config::app_name())
            .application_icon(config::APP_ID)
            .developer_name("Tomasz Bojanowski")
            .version(config::VERSION)
            .comments(gettext(
                "Send files and text between devices on the same network. Beam is an independent app compatible with the LocalSend protocol. It is not affiliated with or endorsed by the LocalSend project.",
            ))
            .copyright("© 2026 Tomasz Bojanowski")
            .license_type(gtk::License::Gpl30)
            .website("https://beam.bojanowski.me")
            .issue_url("https://github.com/TomaszBojanowski/beam/issues")
            // Translators: your name and email, one translator per line.
            .translator_credits(gettext("translator-credits"))
            .build();
        add_quit_shortcut(&dialog);
        dialog.present(Some(&self.window().widget));
    }

    fn show_shortcuts(self: &Rc<Self>) {
        let section = adw::ShortcutsSection::new(None);
        // The keys come from the actions.
        for (title, action) in [
            (gettext("Preferences"), "app.settings"),
            (gettext("Keyboard Shortcuts"), "app.shortcuts"),
            (gettext("Close Window"), "window.close"),
            (gettext("Quit"), "app.quit"),
        ] {
            section.add(adw::ShortcutsItem::from_action(&title, action));
        }
        let dialog = adw::ShortcutsDialog::new();
        dialog.add(section);
        add_quit_shortcut(&dialog);
        dialog.present(Some(&self.window().widget));
    }

    /// What the menu does.
    fn add_actions(self: &Rc<Self>) {
        let settings = gio::ActionEntry::builder("settings")
            .activate(clone!(
                #[strong(rename_to = ui)]
                self,
                move |_: &adw::Application, _, _| ui.show_settings()
            ))
            .build();
        let shortcuts = gio::ActionEntry::builder("shortcuts")
            .activate(clone!(
                #[strong(rename_to = ui)]
                self,
                move |_: &adw::Application, _, _| ui.show_shortcuts()
            ))
            .build();
        let about = gio::ActionEntry::builder("about")
            .activate(clone!(
                #[strong(rename_to = ui)]
                self,
                move |_: &adw::Application, _, _| ui.show_about()
            ))
            .build();
        let quit = gio::ActionEntry::builder("quit")
            .activate(clone!(
                #[strong(rename_to = ui)]
                self,
                move |_: &adw::Application, _, _| ui.quit()
            ))
            .build();
        self.app
            .add_action_entries([settings, shortcuts, about, quit]);
        self.app
            .set_accels_for_action("app.settings", &["<Control>comma"]);
        self.app
            .set_accels_for_action("app.shortcuts", &["<Control>question"]);
        self.app
            .set_accels_for_action("window.close", &["<Control>w"]);
        self.app.set_accels_for_action("app.quit", &["<Control>q"]);
    }

    /// What the notifications do, and the buttons that do the same.
    fn add_notification_actions(self: &Rc<Self>) {
        let show_received = gio::ActionEntry::builder("show-received")
            .activate(clone!(
                #[strong(rename_to = ui)]
                self,
                move |_: &adw::Application, _, _| {
                    ui.window().show_received();
                    ui.present();
                }
            ))
            .build();
        // The number of the transfer, and whether it is accepted.
        let answer = gio::ActionEntry::builder("answer")
            .parameter_type(Some(&<(u32, bool)>::static_variant_type()))
            .activate(clone!(
                #[strong(rename_to = ui)]
                self,
                move |_: &adw::Application, _, parameter| {
                    if let Some((transfer, accepted)) = parameter.and_then(glib::Variant::get)
                        && let Some(window) = &*ui.window.borrow()
                    {
                        window.receive.answer(transfer, accepted);
                    }
                }
            ))
            .build();
        // The newest text, from its notification.
        let copy_text = gio::ActionEntry::builder("copy-text")
            .activate(clone!(
                #[strong(rename_to = ui)]
                self,
                move |_: &adw::Application, _, _| {
                    let newest = ui
                        .unread
                        .borrow()
                        .iter()
                        .rev()
                        .find_map(|page| match &**page {
                            Page::Text { text, .. } => Some(text.clone()),
                            Page::Result(_) => None,
                        });
                    if let Some(text) = newest {
                        let window = ui.window();
                        window.show_received();
                        ui.present();
                        window.copy_when_active(text);
                    }
                }
            ))
            .build();
        let open_link = gio::ActionEntry::builder("open-link")
            .parameter_type(Some(&String::static_variant_type()))
            .activate(|app: &adw::Application, _, parameter| {
                // Other apps can use the action too.
                if let Some(link) = parameter
                    .and_then(glib::Variant::str)
                    .and_then(receive::link)
                {
                    open_link(app, link);
                }
            })
            .build();
        let open_folder = gio::ActionEntry::builder("open-folder")
            .parameter_type(Some(&String::static_variant_type()))
            .activate(clone!(
                #[strong(rename_to = ui)]
                self,
                move |_: &adw::Application, _, parameter| {
                    if let Some(uri) = parameter.and_then(glib::Variant::str) {
                        ui.open_received(&gio::File::for_uri(uri), false);
                    }
                }
            ))
            .build();
        let show_in_folder = gio::ActionEntry::builder("show-in-folder")
            .parameter_type(Some(&String::static_variant_type()))
            .activate(clone!(
                #[strong(rename_to = ui)]
                self,
                move |_: &adw::Application, _, parameter| {
                    if let Some(uri) = parameter.and_then(glib::Variant::str) {
                        ui.open_received(&gio::File::for_uri(uri), true);
                    }
                }
            ))
            .build();
        self.app.add_action_entries([
            show_received,
            answer,
            copy_text,
            open_link,
            open_folder,
            show_in_folder,
        ]);
    }
}

/// The windows go away at once, while the network may still need a moment to end transfers
/// properly.
pub fn quit_now(app: &adw::Application) {
    for window in app.windows() {
        window.set_visible(false);
    }
    // The main loop ends before it would tell the compositor.
    if let Some(display) = gdk::Display::default() {
        display.flush();
    }
    app.quit();
}

async fn ask_to_interrupt(window: &adw::ApplicationWindow) -> bool {
    let dialog = adw::AlertDialog::builder()
        .heading(gettext("Interrupt the Transfer?"))
        .body(gettext(
            "Beam will close, and the remaining files will not be transferred",
        ))
        .close_response("continue")
        .default_response("continue")
        .build();
    dialog.add_responses(&[
        ("continue", &gettext("Continue Transfer")),
        ("interrupt", &gettext("Interrupt")),
    ]);
    dialog.set_response_appearance("interrupt", adw::ResponseAppearance::Destructive);
    choose(dialog, window).await == "interrupt"
}

/// Shows the dialog and waits for the answer. `choose_future` from libadwaita-rs 0.9.2 would keep
/// each dialog in memory for good.
async fn choose(dialog: adw::AlertDialog, parent: &impl IsA<gtk::Widget>) -> String {
    let (sender, answer) = async_channel::bounded(1);
    dialog.connect_response(None, move |_, answer| {
        let _ = sender.try_send(answer.to_owned());
    });
    dialog.present(Some(parent));
    // The window has it now. If they both disappear, there is no answer.
    drop(dialog);
    answer.recv().await.unwrap_or_default()
}

fn open_link(app: &adw::Application, link: &str) {
    let window = app.active_window().filter(|window| window.is_visible());
    gtk::UriLauncher::new(link).launch(window.as_ref(), gio::Cancellable::NONE, |result| {
        if let Err(e) = result {
            log::warn!("Could not open a link: {e}");
        }
    });
}

/// Dialogs do not let shortcuts of the app through, but quitting should always work.
fn add_quit_shortcut(dialog: &impl IsA<gtk::Widget>) {
    let shortcuts = gtk::ShortcutController::new();
    shortcuts.add_shortcut(gtk::Shortcut::new(
        gtk::ShortcutTrigger::parse_string("<Control>q"),
        Some(gtk::NamedAction::new("app.quit")),
    ));
    dialog.add_controller(shortcuts);
}

/// A page with an icon, a title, a description and some widgets below. The description may
/// contain text from the network.
fn status_page(
    icon: Option<&str>,
    title: &str,
    description: &str,
    children: &[&gtk::Widget],
) -> adw::StatusPage {
    let content = gtk::Box::new(gtk::Orientation::Vertical, 12);
    for child in children {
        content.append(*child);
    }
    let status = adw::StatusPage::builder()
        .title(title)
        .description(glib::markup_escape_text(description))
        .child(&content)
        .build();
    status.set_icon_name(icon);
    status
}

/// A star that marks a device as a favorite.
fn star_button(active: bool) -> gtk::ToggleButton {
    let star = gtk::ToggleButton::builder()
        .active(active)
        .valign(gtk::Align::Center)
        .css_classes(["flat"])
        .build();
    let show = |star: &gtk::ToggleButton| {
        let (icon, tooltip) = if star.is_active() {
            ("starred-symbolic", gettext("Remove From Favorites"))
        } else {
            ("non-starred-symbolic", gettext("Add to Favorites"))
        };
        star.set_icon_name(icon);
        star.set_tooltip_text(Some(&tooltip));
    };
    show(&star);
    star.connect_toggled(show);
    star
}

fn pill_button(label: &str) -> gtk::Button {
    gtk::Button::builder()
        .label(label)
        .halign(gtk::Align::Center)
        .width_request(180)
        .css_classes(["pill"])
        .build()
}

fn suggested_button(label: &str) -> gtk::Button {
    let button = pill_button(label);
    button.add_css_class("suggested-action");
    button
}

/// Buttons next to each other, or one below another if there is no room. Under a list, which takes
/// most of the height.
fn button_row(buttons: &[&gtk::Button]) -> adw::WrapBox {
    let row = adw::WrapBox::builder()
        .align(0.5)
        .child_spacing(12)
        .line_spacing(12)
        // Asks for the width of the widest button, not of all.
        .natural_line_length(0)
        .build();
    for button in buttons {
        row.append(*button);
    }
    row
}

fn progress_bar() -> gtk::ProgressBar {
    let bar = gtk::ProgressBar::builder().show_text(true).build();
    set_accessible_name(&bar, &gettext("Progress"));
    bar
}

/// Tells screen readers what the widget is, when nothing on the screen names it.
fn set_accessible_name(widget: &impl IsA<gtk::Accessible>, name: &str) {
    widget.update_property(&[gtk::accessible::Property::Label(name)]);
}

/// A frame with multiline text, and its name for screen readers. Returns the frame and the text in
/// it.
fn text_area(name: &str) -> (gtk::ScrolledWindow, gtk::TextView) {
    let text = gtk::TextView::builder()
        .wrap_mode(gtk::WrapMode::WordChar)
        .top_margin(12)
        .bottom_margin(12)
        .left_margin(12)
        .right_margin(12)
        .build();
    set_accessible_name(&text, name);
    let frame = gtk::ScrolledWindow::builder()
        .child(&text)
        .hscrollbar_policy(gtk::PolicyType::Never)
        .min_content_height(160)
        .max_content_height(280)
        .propagate_natural_height(true)
        .overflow(gtk::Overflow::Hidden)
        .css_classes(["card"])
        .build();
    (frame, text)
}

/// "3 files in the folder “Holidays”", or just "3 files".
fn describe_files(count: usize, folder: Option<&str>) -> String {
    let text = match folder {
        Some(_) => ngettext(
            "{n} file in the folder “{folder}”",
            "{n} files in the folder “{folder}”",
            number(count),
        ),
        None => ngettext("{n} file", "{n} files", number(count)),
    };
    let folder = receive::shown_file(folder.unwrap_or_default());
    fill(&text, &[("n", &count.to_string()), ("folder", &folder)])
}

/// Names and models of devices are shown up to this many characters. Real ones are much shorter,
/// but a device can send anything, and a name of megabytes would go whole into a notification.
const NAME_LIMIT: usize = 100;

/// The name or model of a device as it is shown: without characters that change the direction of
/// writing, and cut short with "…" if it is too long.
fn shown_name(name: &str) -> Cow<'_, str> {
    if name.contains(receive::changes_direction) {
        let name = name.replace(receive::changes_direction, "");
        return Cow::Owned(shown_name(&name).into_owned());
    }
    if name.chars().nth(NAME_LIMIT).is_none() {
        return Cow::Borrowed(name);
    }
    let start: String = name.chars().take(NAME_LIMIT - 1).collect();
    Cow::Owned(start + "…")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn folders_from_the_network_are_shown_like_files() {
        let shown = describe_files(3, Some(&"ż".repeat(1_000_000)));
        assert!(shown.chars().count() < 150);
        assert!(!describe_files(3, Some("a\u{202e}gpj")).contains('\u{202e}'));
    }

    #[test]
    fn long_names_are_cut_short() {
        assert_eq!(shown_name("iPhone"), "iPhone");
        assert_eq!(shown_name("\u{202e}iPhone\u{2069}"), "iPhone");
        let longest = "ż".repeat(NAME_LIMIT);
        assert_eq!(shown_name(&longest), longest);

        let long = "ż".repeat(1_000_000);
        let shown = shown_name(&long);
        assert_eq!(shown.chars().count(), NAME_LIMIT);
        assert_eq!(shown, "ż".repeat(NAME_LIMIT - 1) + "…");
    }
}
