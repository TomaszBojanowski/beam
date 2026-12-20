// SPDX-License-Identifier: GPL-3.0-or-later

//! The "Receive" tab.

use std::{
    cell::{Cell, RefCell},
    path::PathBuf,
    rc::Rc,
    sync::atomic::{AtomicU32, Ordering},
};

use adw::prelude::*;
use gettextrs::{gettext, ngettext};
use gtk::{glib, glib::clone};

use super::{
    describe_files, locked_page, notifications, pill_button, progress_bar, settings::describe_path,
    status_page, suggested_button, text_area,
};
use crate::{
    event::{Request, Update},
    i18n::{fill, number},
};

const ICON: &str = "folder-download-symbolic";

/// Numbers of transfers do not repeat, as an old notification may still be there.
static NEXT_TRANSFER: AtomicU32 = AtomicU32::new(1);

/// What the user has received and not closed yet, from the oldest.
pub type Unread = Rc<RefCell<Vec<Rc<Page>>>>;

pub enum Page {
    Text { sender: String, text: String },
    Result(Outcome),
}

/// How a transfer has ended.
pub struct Outcome {
    saved: usize,
    files: usize,
    /// By the user.
    cancelled: bool,
    /// Where the files are, if any have been saved.
    folder: Option<PathBuf>,
}

impl Outcome {
    /// Icon and title.
    fn describe(&self) -> (&'static str, String) {
        let Self { saved, files, .. } = *self;
        if saved == files {
            let title = ngettext("Received {n} File", "Received {n} Files", number(files));
            (
                "object-select-symbolic",
                fill(&title, &[("n", &files.to_string())]),
            )
        } else if self.cancelled {
            let title = ngettext(
                "Receiving Interrupted — {saved} of {n} File Received",
                "Receiving Interrupted — {saved} of {n} Files Received",
                number(files),
            );
            (
                "process-stop-symbolic",
                fill(
                    &title,
                    &[("saved", &saved.to_string()), ("n", &files.to_string())],
                ),
            )
        } else {
            let missing = files - saved;
            let title = ngettext(
                "{n} File Not Received — Transfer Interrupted",
                "{n} Files Not Received — Transfer Interrupted",
                number(missing),
            );
            (
                "dialog-error-symbolic",
                fill(&title, &[("n", &missing.to_string())]),
            )
        }
    }

    fn describe_folder(&self) -> Option<String> {
        let path = describe_path(self.folder.as_ref()?);
        Some(if self.saved < self.files && !self.cancelled {
            // The title says only what is missing.
            let text = ngettext(
                "Received {n} file and saved it in {path}",
                "Received {n} files and saved them in {path}",
                number(self.saved),
            );
            fill(&text, &[("n", &self.saved.to_string()), ("path", &path)])
        } else {
            fill(&gettext("Saved in {path}"), &[("path", &path)])
        })
    }
}

/// A page that the user can close.
struct Shown {
    page: Rc<Page>,
    /// Where to go back from it.
    back: adw::NavigationPage,
}

pub struct Receive {
    pub nav: adw::NavigationView,
    app: adw::Application,
    idle: adw::StatusPage,
    unread: Unread,
    /// Pages that are already in `nav`.
    shown: RefCell<Vec<Shown>>,
    /// Pages that came during a transfer.
    waiting: RefCell<Vec<Rc<Page>>>,
    /// Where to go back after the current transfer. Without it, there is no transfer.
    base: RefCell<Option<adw::NavigationPage>>,
    /// The number of the current transfer, so that an old one does not change its pages.
    transfer: Cell<u32>,
    /// Where the current transfer waits for the user.
    answer: RefCell<Option<async_channel::Sender<bool>>>,
}

impl Receive {
    pub fn new(app: &adw::Application, unread: Unread) -> Rc<Self> {
        let idle = status_page(Some(ICON), &gettext("Ready to Receive"), "", &[]);
        let nav = adw::NavigationView::new();
        nav.add(&adw::NavigationPage::new(&idle, &gettext("Receive")));
        let this = Rc::new(Self {
            nav,
            app: app.clone(),
            idle,
            unread,
            shown: RefCell::default(),
            waiting: RefCell::default(),
            base: RefCell::default(),
            transfer: Cell::default(),
            answer: RefCell::default(),
        });
        for page in &*this.unread.borrow() {
            this.show(page.clone());
        }
        this
    }

    /// Whether there is a transfer.
    pub fn is_busy(&self) -> bool {
        self.base.borrow().is_some()
    }

    /// How other devices see us.
    pub fn set_name(&self, name: &str) {
        let description = fill(&gettext("Visible as “{name}”"), &[("name", name)]);
        self.idle
            .set_description(Some(&glib::markup_escape_text(&description)));
    }

    /// Shows a page now, or after the current transfer.
    pub fn show(self: &Rc<Self>, page: Rc<Page>) {
        if self.is_busy() {
            self.waiting.borrow_mut().push(page);
        } else {
            self.push(page, self.visible_page());
        }
    }

    /// Asks whether to receive files, then shows their progress and the result.
    pub async fn handle(self: Rc<Self>, request: Request) {
        let Request {
            device,
            files,
            folder,
            bytes,
            mut reply,
            cancel,
            updates,
        } = request;
        let sender = device.info.alias;
        let transfer = self.begin();

        let (answer, answered) = async_channel::bounded(1);
        self.answer.replace(Some(answer));
        let accept = suggested_button(&gettext("Accept"));
        let reject = pill_button(&gettext("Decline"));
        for (button, accepted) in [(&accept, true), (&reject, false)] {
            button.set_action_target_value(Some(&(transfer, accepted).to_variant()));
            button.set_action_name(Some("app.answer"));
        }
        let what = describe_files(files, folder.as_deref());
        // Translators: {what} is “3 files” or “3 files in the folder “Holidays””.
        let body = gettext("{device} wants to send {what} ({size})");
        let size = glib::format_size(bytes);
        let body = fill(
            &body,
            &[("device", &sender), ("what", &what), ("size", &size)],
        );
        let status = status_page(
            Some(ICON),
            &gettext("Receive Files?"),
            &body,
            &[accept.upcast_ref(), reject.upcast_ref()],
        );
        self.nav.push(&locked_page(&status));
        notifications::request(&self.app, transfer, &body);

        let accepted = tokio::select! {
            accepted = answered.recv() => accepted == Ok(true),
            // The sender gave up, or we waited for too long.
            () = reply.closed() => false,
        };
        if self.transfer.get() == transfer {
            notifications::withdraw_request(&self.app);
        }
        if reply.send(accepted).is_err() || !accepted {
            self.finish(transfer);
            return;
        }

        let bar = progress_bar();
        let stop = pill_button(&gettext("Cancel"));
        stop.connect_clicked(clone!(
            #[strong]
            cancel,
            move |button| {
                // The sender may take a while to respond.
                button.set_sensitive(false);
                cancel.cancel();
            }
        ));
        let status = status_page(
            Some(ICON),
            &gettext("Receiving…"),
            // Translators: {what} is “3 files”.
            &fill(
                &gettext("{what} from: {device}"),
                &[("what", &what), ("device", &sender)],
            ),
            &[bar.upcast_ref(), stop.upcast_ref()],
        );
        self.nav.push(&locked_page(&status));

        let mut result = None;
        // Closes when the transfer ends, also if the sender has disappeared.
        while let Ok(update) = updates.recv().await {
            match update {
                Update::Progress(fraction) => bar.set_fraction(fraction),
                Update::Done { saved, folder } if saved > 0 => result = Some((saved, folder)),
                Update::Done { .. } => {}
            }
        }
        // Another transfer may have taken the place of this one.
        if self.transfer.get() == transfer
            && let Some(base) = self.base.take()
        {
            let (saved, folder) = result.unzip();
            let outcome = Outcome {
                saved: saved.unwrap_or_default(),
                files,
                cancelled: cancel.is_cancelled(),
                folder,
            };
            notifications::result(&self.app, &outcome.describe().1, outcome.folder.as_deref());
            let page = Rc::new(Page::Result(outcome));
            self.unread.borrow_mut().push(page.clone());
            self.push(page, base);
        }
    }

    /// The user accepts or rejects files, in the window or in a notification.
    pub fn answer(&self, transfer: u32, accepted: bool) {
        // The notification may be about an older transfer.
        if self.transfer.get() == transfer
            && let Some(answer) = self.answer.take()
        {
            let _ = answer.try_send(accepted);
        }
    }

    /// Shows a page over the visible one. It goes back to `back`.
    fn push(self: &Rc<Self>, page: Rc<Page>, back: adw::NavigationPage) {
        let done = pill_button(&gettext("Done"));
        done.connect_clicked(clone!(
            #[weak(rename_to = this)]
            self,
            move |_| {
                this.close_top();
                this.show_waiting();
            }
        ));
        let status = match &*page {
            Page::Text { sender, text } => {
                let (frame, view) = text_area();
                view.set_editable(false);
                view.set_cursor_visible(false);
                view.buffer().set_text(text);
                let copy = suggested_button(&gettext("Copy"));
                let text = text.clone();
                copy.connect_clicked(move |button| button.clipboard().set_text(&text));
                status_page(
                    None,
                    &gettext("Text Received"),
                    &fill(&gettext("From: {device}"), &[("device", sender)]),
                    &[frame.upcast_ref(), copy.upcast_ref(), done.upcast_ref()],
                )
            }
            Page::Result(outcome) => {
                let open = suggested_button(&gettext("Open Folder"));
                open.set_visible(outcome.folder.is_some());
                if let Some(folder) = &outcome.folder {
                    open.set_action_target_value(Some(&notifications::folder_target(folder)));
                    open.set_action_name(Some("app.open-folder"));
                }
                let (icon, title) = outcome.describe();
                status_page(
                    Some(icon),
                    &title,
                    &outcome.describe_folder().unwrap_or_default(),
                    &[open.upcast_ref(), done.upcast_ref()],
                )
            }
        };
        self.nav.push(&locked_page(&status));
        self.shown.borrow_mut().push(Shown { page, back });
    }

    fn close_top(&self) {
        if let Some(Shown { page, back }) = self.shown.borrow_mut().pop() {
            self.unread
                .borrow_mut()
                .retain(|unread| !Rc::ptr_eq(unread, &page));
            self.nav.pop_to_page(&back);
        }
    }

    fn show_waiting(self: &Rc<Self>) {
        for page in self.waiting.take() {
            self.show(page);
        }
    }

    /// Closes pages of the previous transfer, unless there is something new on top of them.
    fn begin(&self) -> u32 {
        if let Some(base) = self.base.take() {
            self.nav.pop_to_page(&base);
        }
        let top = self.shown.borrow().last().map(|shown| shown.page.clone());
        if top.is_some_and(|page| matches!(*page, Page::Result(_))) {
            self.close_top();
        }
        self.base.replace(Some(self.visible_page()));
        let transfer = NEXT_TRANSFER.fetch_add(1, Ordering::Relaxed);
        self.transfer.set(transfer);
        transfer
    }

    fn finish(self: &Rc<Self>, transfer: u32) {
        if self.transfer.get() == transfer
            && let Some(base) = self.base.take()
        {
            self.nav.pop_to_page(&base);
            self.show_waiting();
        }
    }

    fn visible_page(&self) -> adw::NavigationPage {
        self.nav
            .visible_page()
            .expect("there is always the idle page")
    }
}
