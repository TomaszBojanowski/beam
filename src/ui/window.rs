// SPDX-License-Identifier: GPL-3.0-or-later

//! The window: two tabs, and each step in them is a separate page.

use std::{cell::Cell, rc::Rc};

use adw::prelude::*;
use gettextrs::gettext;
use gtk::{gdk, gio, glib, glib::clone};

use super::{Ui, notifications, receive::Receive, send::Send, warm_up::warm_up};
use crate::{config, frame_stats};

pub struct Window {
    pub widget: adw::ApplicationWindow,
    pub send: Rc<Send>,
    pub receive: Rc<Receive>,
    stack: adw::ViewStack,
    banner: adw::Banner,
}

/// The switcher goes to the bottom when there is no place for it at the top.
fn narrow_layout(header: &adw::HeaderBar, switcher_bar: &adw::ViewSwitcherBar) -> adw::Breakpoint {
    let narrow = adw::Breakpoint::new(adw::BreakpointCondition::new_length(
        adw::BreakpointConditionLengthType::MaxWidth,
        400.0,
        adw::LengthUnit::Sp,
    ));
    narrow.add_setter(switcher_bar, "reveal", Some(&true.to_value()));
    narrow.add_setter(
        header,
        "title-widget",
        Some(&None::<gtk::Widget>.to_value()),
    );
    narrow
}

impl Window {
    /// Creates the window without showing it.
    pub fn new(ui: &Rc<Ui>) -> Rc<Self> {
        let toasts = adw::ToastOverlay::new();
        let send = Send::new(ui, toasts.clone());
        let receive = Receive::new(ui, toasts.clone());

        let stack = adw::ViewStack::new();
        stack.add_titled_with_icon(
            &send.pages.nav,
            Some("send"),
            &gettext("Send"),
            "send-to-symbolic",
        );
        stack.add_titled_with_icon(
            &receive.pages.nav,
            Some("receive"),
            &gettext("Receive"),
            "folder-download-symbolic",
        );
        if !ui.unread.borrow().is_empty() {
            stack.set_visible_child_name("receive");
        }
        toasts.set_child(Some(&stack));

        let switcher = adw::ViewSwitcher::builder()
            .stack(&stack)
            .policy(adw::ViewSwitcherPolicy::Wide)
            .build();
        let header = adw::HeaderBar::builder().title_widget(&switcher).build();
        header.pack_start(&back_button(&stack, [&send.pages.nav, &receive.pages.nav]));
        header.pack_end(&main_menu());
        let switcher_bar = adw::ViewSwitcherBar::builder().stack(&stack).build();
        let banner = adw::Banner::builder().use_markup(false).build();

        let view = adw::ToolbarView::builder().content(&toasts).build();
        view.add_top_bar(&header);
        view.add_top_bar(&banner);
        view.add_bottom_bar(&switcher_bar);

        let overlay = gtk::Overlay::builder().child(&view).build();

        let widget = adw::ApplicationWindow::builder()
            .application(&ui.app)
            .title(config::app_name())
            .default_width(460)
            .default_height(600)
            .width_request(360)
            .height_request(200)
            .content(&overlay)
            .build();
        // Stripes on the header bar, as in other apps of GNOME, so that it is not taken for the
        // released app.
        if config::is_devel() {
            widget.add_css_class("devel");
        }

        widget.add_breakpoint(narrow_layout(&header, &switcher_bar));

        frame_stats::watch(&widget, [&send.pages.nav, &receive.pages.nav]);
        widget.connect_map(clone!(
            #[weak]
            overlay,
            move |_| warm_up(&overlay)
        ));
        let window = Rc::new(Self {
            widget,
            send,
            receive,
            stack,
            banner,
        });
        window.show_problem(ui.problem.borrow().as_deref());
        window.accept_drops();
        window.follow_the_user(ui);
        window
    }

    fn accept_drops(self: &Rc<Self>) {
        let drop = gtk::DropTarget::new(gdk::FileList::static_type(), gdk::DragAction::COPY);
        drop.connect_drop(clone!(
            #[weak(rename_to = window)]
            self,
            #[upgrade_or]
            false,
            move |_, value, _, _| {
                let Ok(files) = value.get::<gdk::FileList>() else {
                    return false;
                };
                window.offer(files.files());
                true
            }
        ));
        self.widget.add_controller(drop);
    }

    /// What happens when the user looks at the window, and when they close it.
    fn follow_the_user(&self, ui: &Rc<Ui>) {
        self.widget.connect_is_active_notify(clone!(
            #[weak(rename_to = app)]
            ui.app,
            move |window| {
                if window.is_active() {
                    notifications::withdraw_all(&app);
                }
            }
        ));
        self.widget.connect_close_request(clone!(
            #[weak]
            ui,
            #[upgrade_or]
            glib::Propagation::Proceed,
            move |window| {
                if !ui.settings.borrow().background {
                    if !ui.is_transferring() {
                        return glib::Propagation::Proceed;
                    }
                    ui.quit();
                    return glib::Propagation::Stop;
                }
                window.set_visible(false);
                ui.release_window(true);
                glib::Propagation::Stop
            }
        ));
    }

    /// Puts the text in the clipboard as soon as the window has the focus: before, it cannot.
    pub fn copy_when_active(&self, text: String) {
        if self.widget.is_active() {
            self.receive.copy(&text);
            return;
        }
        let handler = Rc::new(Cell::new(None));
        let id = self.widget.connect_is_active_notify(clone!(
            #[weak(rename_to = receive)]
            self.receive,
            #[strong]
            handler,
            move |window| {
                if window.is_active() {
                    receive.copy(&text);
                    if let Some(id) = handler.take() {
                        window.disconnect(id);
                    }
                }
            }
        ));
        handler.set(Some(id));
    }

    /// Offers the files to devices, as if they were dropped into the window.
    pub fn offer(&self, files: Vec<gio::File>) {
        self.stack.set_visible_child_name("send");
        glib::spawn_future_local(self.send.clone().offer(files));
    }

    /// Goes to the "Receive" tab.
    pub fn show_received(&self) {
        // Dialogs would cover the page.
        if let Some(dialog) = self.widget.visible_dialog() {
            dialog.force_close();
        }
        self.stack.set_visible_child_name("receive");
    }

    /// Shows what is wrong with the network.
    pub fn show_problem(&self, problem: Option<&str>) {
        if let Some(problem) = problem {
            self.banner.set_title(problem);
        }
        self.banner.set_revealed(problem.is_some());
    }
}

impl Drop for Window {
    fn drop(&mut self) {
        self.widget.destroy();
    }
}

fn main_menu() -> gtk::MenuButton {
    let menu = gio::Menu::new();
    menu.append(Some(&gettext("_Preferences")), Some("app.settings"));
    menu.append(Some(&gettext("_Keyboard Shortcuts")), Some("app.shortcuts"));
    menu.append(Some(&gettext("_About Beam")), Some("app.about"));
    menu.append(Some(&gettext("_Quit")), Some("app.quit"));
    gtk::MenuButton::builder()
        .icon_name("open-menu-symbolic")
        .tooltip_text(gettext("Main Menu"))
        .menu_model(&menu)
        .primary(true)
        .build()
}

/// Goes to the previous page of the visible tab, if there is one.
fn back_button(stack: &adw::ViewStack, tabs: [&adw::NavigationView; 2]) -> gtk::Button {
    let button = gtk::Button::builder()
        .icon_name("go-previous-symbolic")
        .tooltip_text(gettext("Back"))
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
