// SPDX-License-Identifier: GPL-3.0-or-later

//! Changing pages smoothly: one change waits for the previous one to end. Otherwise libadwaita
//! drops the previous animation, and the page jumps.

use std::{cell::Cell, rc::Rc};

use adw::prelude::*;
use gettextrs::gettext;
use gtk::{glib, glib::clone};
use tokio::sync::Notify;
use tokio_util::sync::CancellationToken;

use super::{
    layout::{Below, fit},
    pill_button, progress_bar, status_page,
};

#[derive(Default)]
pub struct Pages {
    pub nav: adw::NavigationView,
    moving: Rc<Cell<bool>>,
    stopped: Rc<Notify>,
}

impl Pages {
    /// A page for `nav`.
    pub fn page(&self, content: &impl IsA<gtk::Widget>, title: &str) -> adw::NavigationPage {
        let page = adw::NavigationPage::new(content, title);
        let moving = self.moving.clone();
        page.connect_showing(move |_| moving.set(true));
        let (moving, stopped) = (self.moving.clone(), self.stopped.clone());
        // Comes at once if there is no animation, as when the window is hidden.
        page.connect_shown(move |_| {
            moving.set(false);
            stopped.notify_waiters();
        });
        page
    }

    /// The user can leave the page only with its buttons.
    pub fn locked_page(&self, status: &adw::StatusPage, below: Below) -> adw::NavigationPage {
        let page = self.page(&fit(status, below), &status.title());
        page.set_can_pop(false);
        page
    }

    /// Waits until pages have stopped moving.
    pub async fn settled(&self) {
        while self.moving.get() {
            self.stopped.notified().await;
        }
    }

    pub async fn push(&self, page: &adw::NavigationPage) {
        self.settled().await;
        self.nav.push(page);
    }

    /// Goes back to a page, if it is not the visible one.
    pub async fn go_back(&self, page: &adw::NavigationPage) {
        self.settled().await;
        self.nav.pop_to_page(page);
    }
}

/// The page of a transfer, with its progress and "Cancel". Used again for every transfer.
pub struct TransferPage {
    pub page: adw::NavigationPage,
    status: adw::StatusPage,
    bar: gtk::ProgressBar,
    cancel: gtk::Button,
    transfer: Rc<Cell<Option<CancellationToken>>>,
}

impl TransferPage {
    pub fn new(pages: &Pages, icon: &str) -> Self {
        let bar = progress_bar();
        let cancel = pill_button(&gettext("Cancel"));
        let transfer = Rc::new(Cell::new(None::<CancellationToken>));
        cancel.connect_clicked(clone!(
            #[strong]
            transfer,
            move |button| {
                // The other device may take a while to respond.
                button.set_sensitive(false);
                if let Some(transfer) = transfer.take() {
                    transfer.cancel();
                }
            }
        ));
        let status = status_page(Some(icon), "", "", &[bar.upcast_ref(), cancel.upcast_ref()]);
        Self {
            page: pages.locked_page(&status, Below::Buttons),
            status,
            bar,
            cancel,
            transfer,
        }
    }

    /// Prepares the page for a transfer, which "Cancel" will interrupt.
    pub fn start(&self, title: &str, description: &str, transfer: CancellationToken) {
        self.page.set_title(title);
        self.status.set_title(title);
        self.status
            .set_description(Some(&glib::markup_escape_text(description)));
        self.bar.set_fraction(0.0);
        // Takes its place already, so that nothing moves when it appears.
        self.bar.set_opacity(0.0);
        self.cancel.set_sensitive(true);
        self.transfer.set(Some(transfer));
    }

    pub fn set_progress(&self, title: &str, fraction: f64) {
        self.status.set_title(title);
        self.bar.set_opacity(1.0);
        self.bar.set_fraction(fraction);
    }
}
