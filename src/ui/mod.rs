//! What the user sees: the window, its dialogs and notifications.

mod help;
mod notifications;
mod receive;
mod send;
mod settings;
mod window;

use std::{
    cell::{Cell, RefCell},
    io,
    rc::Rc,
};

use adw::prelude::*;
use async_channel::Receiver;
use gtk::{gio, glib, glib::clone};

use crate::{
    event::{Device, Event},
    network::Network,
    settings::Settings,
};
use receive::{Page, Unread};
use window::Window;

/// Devices that have been found, in this order.
type Devices = Rc<RefCell<Vec<Device>>>;

/// Everything that has to be kept without the window. Beam may run in the background for weeks, so
/// the window exists only when it is needed.
pub struct Ui {
    app: adw::Application,
    network: Rc<Network>,
    settings: RefCell<Settings>,
    devices: Devices,
    unread: Unread,
    /// What is wrong with the network.
    problem: Cell<Option<&'static str>>,
    window: RefCell<Option<Rc<Window>>>,
    /// Keeps Beam running without the window.
    hold: RefCell<Option<gio::ApplicationHoldGuard>>,
}

impl Ui {
    /// Handles `events`, without showing the window.
    pub fn start(
        app: &adw::Application,
        network: Rc<Network>,
        events: Receiver<Event>,
        settings: Settings,
    ) -> Rc<Self> {
        let ui = Rc::new(Self {
            app: app.clone(),
            network,
            settings: RefCell::new(settings),
            devices: Devices::default(),
            unread: Unread::default(),
            problem: Cell::default(),
            window: RefCell::default(),
            hold: RefCell::default(),
        });
        ui.apply_settings();
        ui.add_actions();
        app.connect_shutdown(notifications::withdraw_all);
        glib::spawn_future_local(ui.clone().handle(events));
        ui
    }

    /// Shows the window.
    pub fn present(self: &Rc<Self>) {
        self.window().widget.present();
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
            // Drawing takes most of the memory of Beam. It is free now, but the allocator would keep
            // it. In a moment, as the window may still be in use here.
            glib::idle_add_local_once(|| {
                // SAFETY: it can be called at any time, from any thread.
                unsafe { libc::malloc_trim(0) };
            });
        }
    }

    /// Puts the settings into effect.
    fn apply_settings(&self) {
        let settings = self.settings.borrow();
        self.network.set_name(settings.name());
        self.network.set_folder(settings.folder());
        if let Some(window) = &*self.window.borrow() {
            window.receive.set_name(&settings.name());
        }
        self.hold
            .replace(settings.background.then(|| self.app.hold()));
    }

    async fn handle(self: Rc<Self>, events: Receiver<Event>) {
        while let Ok(event) = events.recv().await {
            match event {
                Event::Found(device) => self.add_device(device),
                Event::Online(online) => {
                    self.set_problem((!online).then_some("Brak połączenia z siecią"));
                }
                Event::Failed(error) => {
                    log::error!("Network failed: {error}");
                    self.set_problem(Some(match error.kind() {
                        io::ErrorKind::AddrInUse => {
                            "Port 53317 jest zajęty. Zamknij inną aplikację LocalSend i uruchom \
                             Beam ponownie"
                        }
                        _ => "Sieć nie działa. Uruchom Beam ponownie",
                    }));
                }
                Event::Text { sender, text } => {
                    notifications::text(&self.app, &sender);
                    let page = Rc::new(Page::Text { sender, text });
                    self.unread.borrow_mut().push(page.clone());
                    if let Some(window) = &*self.window.borrow() {
                        window.show_received();
                        window.receive.show(page);
                    }
                }
                Event::Request(request) => {
                    let ui = self.clone();
                    glib::spawn_future_local(async move {
                        let window = ui.window();
                        window.show_received();
                        window.receive.clone().handle(request).await;
                        ui.release_window(false);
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

    fn set_problem(&self, problem: Option<&'static str>) {
        self.problem.set(problem);
        if let Some(window) = &*self.window.borrow() {
            window.show_problem(problem);
        }
    }

    /// What the menu, the buttons and the notifications do.
    fn add_actions(self: &Rc<Self>) {
        let settings = gio::ActionEntry::builder("settings")
            .activate(clone!(
                #[strong(rename_to = ui)]
                self,
                move |_: &adw::Application, _, _| ui.show_settings()
            ))
            .build();
        let quit = gio::ActionEntry::builder("quit")
            .activate(|app: &adw::Application, _, _| app.quit())
            .build();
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
        let open_folder = gio::ActionEntry::builder("open-folder")
            .parameter_type(Some(&String::static_variant_type()))
            .activate(|app: &adw::Application, _, parameter| {
                if let Some(uri) = parameter.and_then(glib::Variant::str) {
                    open_folder(app, &gio::File::for_uri(uri));
                }
            })
            .build();
        self.app
            .add_action_entries([settings, quit, show_received, answer, open_folder]);
        self.app
            .set_accels_for_action("app.settings", &["<Control>comma"]);
        self.app.set_accels_for_action("app.quit", &["<Control>q"]);
    }
}

fn open_folder(app: &adw::Application, folder: &gio::File) {
    let window = app.active_window().filter(|window| window.is_visible());
    gtk::FileLauncher::new(Some(folder)).launch(
        window.as_ref(),
        gio::Cancellable::NONE,
        |result| {
            if let Err(e) = result {
                log::warn!("Could not open the folder: {e}");
            }
        },
    );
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

/// The user can leave the page only with its buttons.
fn locked_page(status: &adw::StatusPage) -> adw::NavigationPage {
    let page = adw::NavigationPage::new(status, &status.title());
    page.set_can_pop(false);
    page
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

fn progress_bar() -> gtk::ProgressBar {
    gtk::ProgressBar::builder().show_text(true).build()
}

/// A frame with multiline text. Returns the frame and the text in it.
fn text_area() -> (gtk::ScrolledWindow, gtk::TextView) {
    let text = gtk::TextView::builder()
        .wrap_mode(gtk::WrapMode::WordChar)
        .top_margin(12)
        .bottom_margin(12)
        .left_margin(12)
        .right_margin(12)
        .build();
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

/// "3 pliki w folderze „Wakacje”", or just "3 pliki".
fn describe_files(count: usize, folder: Option<&str>) -> String {
    let files = count_files(count);
    match folder {
        Some(folder) => format!("{files} w folderze „{folder}”"),
        None => files,
    }
}

/// For "not received" or "out of": the genitive.
fn of_files(count: usize) -> String {
    let noun = if count == 1 { "pliku" } else { "plików" };
    format!("{count} {noun}")
}

fn count_files(count: usize) -> String {
    let noun = match (count, count % 10, count % 100) {
        (1, ..) => "plik",
        (_, _, 12..=14) => "plików",
        (_, 2..=4, _) => "pliki",
        _ => "plików",
    };
    format!("{count} {noun}")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn polish_plurals() {
        let counted: Vec<_> = [1, 2, 4, 5, 12, 21, 22, 112, 122]
            .into_iter()
            .map(count_files)
            .collect();
        assert_eq!(
            counted,
            [
                "1 plik",
                "2 pliki",
                "4 pliki",
                "5 plików",
                "12 plików",
                "21 plików",
                "22 pliki",
                "112 plików",
                "122 pliki"
            ]
        );
    }
}
