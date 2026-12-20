//! The window: two tabs, and each step in them is a separate page.

mod receive;
mod send;

use std::{io, path::PathBuf, rc::Rc};

use adw::prelude::*;
use async_channel::Receiver;
use gtk::{gdk, glib, glib::clone};

use crate::{event::Event, network::Network};
use receive::Receive;
use send::Send;

/// Shows the window and handles `events`. The device is visible to others as `name`, and received
/// files are in `folder`.
pub fn show(
    app: &adw::Application,
    network: Rc<Network>,
    events: Receiver<Event>,
    name: &str,
    folder: PathBuf,
) {
    let toasts = adw::ToastOverlay::new();
    let send = Send::new(network, toasts.clone());
    let receive = Receive::new(name, folder);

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
            send.offer_files(files.files());
            true
        }
    ));
    window.add_controller(drop);
    window.present();

    glib::spawn_future_local(async move {
        while let Ok(event) = events.recv().await {
            match event {
                Event::Found(device) => send.add_device(device),
                Event::Failed(error) => {
                    let hint = match error.kind() {
                        io::ErrorKind::AddrInUse => {
                            "Port 53317 jest zajęty. Zamknij inną aplikację LocalSend"
                        }
                        _ => "Sprawdź połączenie z siecią",
                    };
                    log::error!("Network failed: {error}");
                    banner.set_title(&format!("{hint} i uruchom Beam ponownie"));
                    banner.set_revealed(true);
                }
                Event::Text { sender, text } => {
                    stack.set_visible_child_name("receive");
                    receive.show_text(sender, text);
                }
                Event::Request(request) => {
                    stack.set_visible_child_name("receive");
                    glib::spawn_future_local(receive.clone().handle(request));
                }
            }
        }
    });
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
