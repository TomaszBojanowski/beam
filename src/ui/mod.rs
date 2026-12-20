//! The window: two tabs, and each step in them is a separate page.

mod help;
mod notifications;
mod receive;
mod send;
mod settings;

use std::{io, rc::Rc};

use adw::prelude::*;
use async_channel::Receiver;
use gtk::{gdk, gio, glib, glib::clone};

use crate::{event::Event, network::Network, settings::Settings};
use receive::Receive;
use send::Send;
use settings::Editor;

/// Creates the window, without showing it, and handles `events`.
pub fn start(
    app: &adw::Application,
    network: Rc<Network>,
    events: Receiver<Event>,
    settings: Settings,
) {
    let toasts = adw::ToastOverlay::new();
    let send = Send::new(network.clone(), toasts.clone());
    let receive = Receive::new(app);

    let stack = adw::ViewStack::new();
    stack.add_titled_with_icon(&send.nav, Some("send"), "Wyślij", "send-to-symbolic");
    stack.add_titled_with_icon(
        &receive.nav,
        Some("receive"),
        "Odbierz",
        "folder-download-symbolic",
    );
    toasts.set_child(Some(&stack));

    let switcher = adw::ViewSwitcher::builder()
        .stack(&stack)
        .policy(adw::ViewSwitcherPolicy::Wide)
        .build();
    let header = adw::HeaderBar::builder().title_widget(&switcher).build();
    header.pack_start(&back_button(&stack, [&send.nav, &receive.nav]));
    header.pack_end(&main_menu());
    let switcher_bar = adw::ViewSwitcherBar::builder().stack(&stack).build();
    let banner = adw::Banner::builder().use_markup(false).build();

    let view = adw::ToolbarView::builder().content(&toasts).build();
    view.add_top_bar(&header);
    view.add_top_bar(&banner);
    view.add_bottom_bar(&switcher_bar);

    let window = adw::ApplicationWindow::builder()
        .application(app)
        .title("Beam")
        .default_width(460)
        .default_height(600)
        .width_request(360)
        .height_request(200)
        .content(&view)
        .build();

    let narrow = adw::Breakpoint::new(adw::BreakpointCondition::new_length(
        adw::BreakpointConditionLengthType::MaxWidth,
        400.0,
        adw::LengthUnit::Sp,
    ));
    narrow.add_setter(&switcher_bar, "reveal", Some(&true.to_value()));
    narrow.add_setter(
        &header,
        "title-widget",
        Some(&None::<gtk::Widget>.to_value()),
    );
    window.add_breakpoint(narrow);

    let drop = gtk::DropTarget::new(gdk::FileList::static_type(), gdk::DragAction::COPY);
    drop.connect_drop(clone!(
        #[strong]
        send,
        #[weak]
        stack,
        #[upgrade_or]
        false,
        move |_, value, _, _| {
            let Ok(files) = value.get::<gdk::FileList>() else {
                return false;
            };
            stack.set_visible_child_name("send");
            glib::spawn_future_local(send.clone().offer(files.files()));
            true
        }
    ));
    window.add_controller(drop);

    let editor = Editor::new(
        settings,
        clone!(
            #[strong]
            receive,
            #[weak]
            window,
            move |settings| {
                network.set_name(settings.name());
                network.set_folder(settings.folder());
                receive.set_name(&settings.name());
                window.set_hide_on_close(settings.background);
            }
        ),
    );
    // Dialogs would cover the page.
    let show_received = clone!(
        #[weak]
        window,
        #[weak]
        stack,
        move || {
            if let Some(dialog) = window.visible_dialog() {
                dialog.force_close();
            }
            stack.set_visible_child_name("receive");
        }
    );
    add_actions(app, &window, &receive, editor, show_received.clone());
    window.connect_is_active_notify(clone!(
        #[weak]
        app,
        move |window| {
            if window.is_active() {
                notifications::withdraw_all(&app);
            }
        }
    ));
    app.connect_shutdown(notifications::withdraw_all);

    let app = app.clone();
    glib::spawn_future_local(async move {
        while let Ok(event) = events.recv().await {
            match event {
                Event::Found(device) => send.add_device(device),
                Event::Online(online) => {
                    banner.set_title("Brak połączenia z siecią");
                    banner.set_revealed(!online);
                }
                Event::Failed(error) => {
                    log::error!("Network failed: {error}");
                    banner.set_title(match error.kind() {
                        io::ErrorKind::AddrInUse => {
                            "Port 53317 jest zajęty. Zamknij inną aplikację LocalSend i uruchom \
                             Beam ponownie"
                        }
                        _ => "Sieć nie działa. Uruchom Beam ponownie",
                    });
                    banner.set_revealed(true);
                }
                Event::Text { sender, text } => {
                    show_received();
                    notifications::text(&app, &sender);
                    receive.show_text(sender, text);
                }
                Event::Request(request) => {
                    show_received();
                    glib::spawn_future_local(receive.clone().handle(request));
                }
            }
        }
    });
}

/// What the menu, the buttons and the notifications do.
fn add_actions(
    app: &adw::Application,
    window: &adw::ApplicationWindow,
    receive: &Rc<Receive>,
    editor: Rc<Editor>,
    show_received: impl Fn() + 'static,
) {
    let settings = gio::ActionEntry::builder("settings")
        .activate(clone!(
            #[weak]
            window,
            move |_: &adw::Application, _, _| editor.show_dialog(&window)
        ))
        .build();
    let quit = gio::ActionEntry::builder("quit")
        .activate(|app: &adw::Application, _, _| app.quit())
        .build();
    let show_received = gio::ActionEntry::builder("show-received")
        .activate(clone!(
            #[weak]
            window,
            move |_: &adw::Application, _, _| {
                show_received();
                window.present();
            }
        ))
        .build();
    // The number of the transfer, and whether it is accepted.
    let answer = gio::ActionEntry::builder("answer")
        .parameter_type(Some(&<(u32, bool)>::static_variant_type()))
        .activate(clone!(
            #[strong]
            receive,
            move |_: &adw::Application, _, parameter| {
                if let Some((transfer, accepted)) = parameter.and_then(glib::Variant::get) {
                    receive.answer(transfer, accepted);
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
    app.add_action_entries([settings, quit, show_received, answer, open_folder]);
    app.set_accels_for_action("app.settings", &["<Control>comma"]);
    app.set_accels_for_action("app.quit", &["<Control>q"]);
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

fn main_menu() -> gtk::MenuButton {
    let menu = gio::Menu::new();
    menu.append(Some("Ustawienia"), Some("app.settings"));
    menu.append(Some("Zakończ"), Some("app.quit"));
    gtk::MenuButton::builder()
        .icon_name("open-menu-symbolic")
        .tooltip_text("Menu główne")
        .menu_model(&menu)
        .primary(true)
        .build()
}

/// Goes to the previous page of the visible tab, if there is one.
fn back_button(stack: &adw::ViewStack, tabs: [&adw::NavigationView; 2]) -> gtk::Button {
    let button = gtk::Button::builder()
        .icon_name("go-previous-symbolic")
        .tooltip_text("Wstecz")
        .visible(false)
        .build();

    let visible_tab = |stack: &adw::ViewStack| {
        stack
            .visible_child()
            .and_downcast::<adw::NavigationView>()
            .expect("every tab is a navigation view")
    };
    let update = clone!(
        #[weak]
        stack,
        #[weak]
        button,
        move || {
            let nav = visible_tab(&stack);
            let can_go_back = nav
                .visible_page()
                .is_some_and(|page| page.can_pop() && nav.previous_page(&page).is_some());
            button.set_visible(can_go_back);
        }
    );
    for nav in tabs {
        nav.connect_visible_page_notify(clone!(
            #[strong]
            update,
            move |_| update()
        ));
    }
    stack.connect_visible_child_notify(move |_| update());
    button.connect_clicked(clone!(
        #[weak]
        stack,
        move |_| {
            visible_tab(&stack).pop();
        }
    ));
    button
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
