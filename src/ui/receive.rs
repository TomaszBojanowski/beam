// SPDX-License-Identifier: GPL-3.0-or-later

//! The "Receive" tab.

use std::{
    cell::{Cell, RefCell},
    path::PathBuf,
    rc::{Rc, Weak},
    sync::atomic::{AtomicU32, Ordering},
    time::Duration,
};

use adw::prelude::*;
use gettextrs::{gettext, ngettext};
use gtk::{glib, glib::clone};
use tokio::sync::oneshot;

use super::{
    Ui, describe_files, notifications,
    pages::{Pages, TransferPage},
    pill_button,
    settings::describe_path,
    shown_name, star_button, status_page, suggested_button, text_area,
};
use crate::{
    event::{Problem, Request, Update},
    i18n::{fill, number},
    settings::Settings,
};

const ICON: &str = "folder-download-symbolic";

const ANSWER_DELAY: Duration = Duration::from_millis(500);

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
    /// Why some of them are missing, if it is known.
    problem: Option<Problem>,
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
            let title = if self.problem.is_some() {
                ngettext(
                    "{n} File Not Received",
                    "{n} Files Not Received",
                    number(missing),
                )
            } else {
                ngettext(
                    "{n} File Not Received — Transfer Interrupted",
                    "{n} Files Not Received — Transfer Interrupted",
                    number(missing),
                )
            };
            (
                "dialog-error-symbolic",
                fill(&title, &[("n", &missing.to_string())]),
            )
        }
    }

    fn describe_problem(&self) -> Option<String> {
        Some(match self.problem.as_ref()? {
            Problem::NoSpace => gettext("There is not enough space on the disk"),
            Problem::Folder(path) => fill(
                &gettext("Files cannot be saved in {path}"),
                &[("path", &describe_path(path))],
            ),
        })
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
    widget: adw::NavigationPage,
}

/// The question whether to receive files. Used again for every request.
struct AskPage {
    page: adw::NavigationPage,
    status: adw::StatusPage,
    /// Marks the device that asks as a favorite.
    star: gtk::ToggleButton,
    buttons: gtk::Box,
    accept: gtk::Button,
    decline: gtk::Button,
}

pub struct Receive {
    pub pages: Pages,
    app: adw::Application,
    toasts: adw::ToastOverlay,
    first: adw::NavigationPage,
    idle: adw::StatusPage,
    ask: AskPage,
    receiving: TransferPage,
    unread: Unread,
    /// Pages over the first one, from the oldest. Over them, there can be pages of a transfer.
    shown: RefCell<Vec<Shown>>,
    /// Pages that came during a transfer.
    waiting: RefCell<Vec<Rc<Page>>>,
    /// Whether there is a transfer.
    busy: Cell<bool>,
    /// The number of the current transfer, so that an old one does not change its pages.
    transfer: Cell<u32>,
    /// Where the current transfer waits for the user.
    answer: RefCell<Option<async_channel::Sender<bool>>>,
    /// The fingerprint and the name of the device that asks.
    asking: RefCell<(String, String)>,
    ui: Weak<Ui>,
}

impl Receive {
    pub fn new(ui: &Rc<Ui>, toasts: adw::ToastOverlay) -> Rc<Self> {
        let pages = Pages::default();
        let idle = status_page(Some(ICON), &gettext("Ready to Receive"), "", &[]);
        let first = pages.page(&idle, &gettext("Receive"));
        pages.nav.add(&first);

        let accept = suggested_button(&gettext("Accept"));
        let decline = pill_button(&gettext("Decline"));
        let buttons = gtk::Box::new(gtk::Orientation::Vertical, 12);
        buttons.append(&accept);
        buttons.append(&decline);
        let star = star_button(false);
        star.set_halign(gtk::Align::Center);
        let status = status_page(
            Some(ICON),
            &gettext("Receive Files?"),
            "",
            &[star.upcast_ref(), buttons.upcast_ref()],
        );
        let ask = AskPage {
            page: pages.locked_page(&status),
            status,
            star,
            buttons,
            accept,
            decline,
        };
        ask.page.set_focusable(true);
        let receiving = TransferPage::new(&pages, ICON);
        let this = Rc::new(Self {
            pages,
            app: ui.app.clone(),
            toasts,
            first,
            idle,
            ask,
            receiving,
            unread: ui.unread.clone(),
            shown: RefCell::default(),
            waiting: RefCell::default(),
            busy: Cell::default(),
            transfer: Cell::default(),
            answer: RefCell::default(),
            asking: RefCell::default(),
            ui: Rc::downgrade(ui),
        });
        this.ask.star.connect_toggled(clone!(
            #[weak]
            this,
            move |star| {
                let Some(ui) = this.ui.upgrade() else { return };
                let (fingerprint, name) = this.asking.borrow().clone();
                if !ui.set_favorite(&fingerprint, &name, star.is_active()) {
                    this.toasts
                        .add_toast(adw::Toast::new(&gettext("Cannot save the preferences")));
                }
            }
        ));
        let unread = this.unread.borrow().clone();
        for page in unread {
            this.push(page);
        }
        this
    }

    /// Whether there is a transfer, or a question about it.
    pub fn is_busy(&self) -> bool {
        self.busy.get()
    }

    /// Whether files are coming.
    pub fn is_receiving(&self) -> bool {
        self.busy.get() && self.answer.borrow().is_none()
    }

    pub fn show_favorites(&self, settings: &Settings) {
        let favorite = settings.is_favorite(&self.asking.borrow().0);
        self.ask.star.set_active(favorite);
    }

    /// How other devices see us.
    pub fn set_name(&self, name: &str) {
        let description = fill(&gettext("Visible as “{name}”"), &[("name", name)]);
        self.idle
            .set_description(Some(&glib::markup_escape_text(&description)));
    }

    /// Shows a page, after the current transfer if there is one.
    pub fn show(self: &Rc<Self>, page: Rc<Page>) {
        self.waiting.borrow_mut().push(page);
        self.show_waiting();
    }

    fn show_waiting(self: &Rc<Self>) {
        let this = self.clone();
        glib::spawn_future_local(async move {
            loop {
                this.pages.settled().await;
                if this.is_busy() || this.waiting.borrow().is_empty() {
                    break;
                }
                let page = this.waiting.borrow_mut().remove(0);
                this.push(page);
            }
        });
    }

    /// Asks whether to receive files, if `ask`, then shows their progress and the result.
    pub async fn handle(self: Rc<Self>, request: Request, ask: bool) {
        let Request {
            device,
            files,
            folder,
            bytes,
            mut reply,
            cancel,
            updates,
        } = request;
        let sender = shown_name(&device.info.alias).into_owned();
        let transfer = NEXT_TRANSFER.fetch_add(1, Ordering::Relaxed);
        self.transfer.set(transfer);
        if self.busy.replace(true) {
            // The previous request has been given up, but its page is still there.
            self.pages.go_back(&self.top()).await;
        }
        self.close_result();
        self.pages.settled().await;
        if self.transfer.get() != transfer {
            return;
        }
        self.take_pages_back();

        let what = describe_files(files, folder.as_deref());
        let fingerprint = &device.info.fingerprint;
        let accepted = !ask
            || self
                .ask_user(transfer, fingerprint, &sender, &what, bytes, &mut reply)
                .await;
        if reply.send(accepted).is_err() || !accepted {
            self.pages.settled().await;
            if self.transfer.get() == transfer {
                self.pages.nav.pop_to_page(&self.top());
                self.busy.set(false);
                self.show_waiting();
            }
            return;
        }

        let title = gettext("Receiving…");
        // Translators: {what} is “3 files”.
        let description = gettext("{what} from: {device}");
        self.receiving.start(
            &title,
            &fill(&description, &[("what", &what), ("device", &sender)]),
            cancel.clone(),
        );
        self.pages.push(&self.receiving.page).await;

        let (mut result, mut problem) = (None, None);
        // Closes when the transfer ends, also if the sender has disappeared.
        while let Ok(update) = updates.recv().await {
            match update {
                Update::Progress(fraction) => self.receiving.set_progress(&title, fraction),
                Update::Done {
                    saved,
                    folder,
                    problem: reason,
                } => {
                    result = (saved > 0).then_some((saved, folder));
                    problem = reason;
                }
            }
        }
        let (saved, folder) = result.unzip();
        let outcome = Outcome {
            saved: saved.unwrap_or_default(),
            files,
            cancelled: cancel.is_cancelled(),
            folder,
            problem,
        };
        self.pages.settled().await;
        // Another transfer may have taken the place of this one.
        if self.transfer.get() != transfer {
            return;
        }
        notifications::result(
            &self.app,
            &outcome.describe().1,
            outcome.describe_problem().as_deref(),
            outcome.folder.as_deref(),
        );
        let page = Rc::new(Page::Result(outcome));
        self.unread.borrow_mut().push(page.clone());
        self.push(page);
        self.busy.set(false);
    }

    /// Shows the question on a page and in a notification. Whether the user has accepted.
    async fn ask_user(
        self: &Rc<Self>,
        transfer: u32,
        fingerprint: &str,
        sender: &str,
        what: &str,
        bytes: u64,
        reply: &mut oneshot::Sender<bool>,
    ) -> bool {
        self.asking
            .replace((fingerprint.to_owned(), sender.to_owned()));
        if let Some(ui) = self.ui.upgrade() {
            self.show_favorites(&ui.settings.borrow());
        }
        let (answer, answered) = async_channel::bounded(1);
        self.answer.replace(Some(answer));
        for (button, accepted) in [(&self.ask.accept, true), (&self.ask.decline, false)] {
            button.set_action_target_value(Some(&(transfer, accepted).to_variant()));
            button.set_action_name(Some("app.answer"));
        }
        // Translators: {what} is “3 files” or “3 files in the folder “Holidays””.
        let body = gettext("{device} wants to send {what} ({size})");
        let size = glib::format_size(bytes);
        let body = fill(
            &body,
            &[("device", sender), ("what", what), ("size", &size)],
        );
        self.ask
            .status
            .set_description(Some(&glib::markup_escape_text(&body)));
        self.show_question(transfer);
        notifications::request(&self.app, transfer, &body);

        let accepted = tokio::select! {
            accepted = answered.recv() => accepted == Ok(true),
            // The sender gave up, or we waited for too long.
            () = reply.closed() => false,
        };
        if self.transfer.get() == transfer {
            notifications::withdraw_request(&self.app);
        }
        accepted
    }

    /// The page comes by itself, so what the user is just typing or clicking must not answer: the
    /// buttons work after a moment, and none of them has the focus.
    fn show_question(self: &Rc<Self>, transfer: u32) {
        self.ask.buttons.set_sensitive(false);
        self.pages.nav.push(&self.ask.page);
        self.ask.page.grab_focus();
        glib::timeout_add_local_once(
            ANSWER_DELAY,
            clone!(
                #[weak(rename_to = this)]
                self,
                move || {
                    if this.transfer.get() == transfer {
                        this.ask.buttons.set_sensitive(true);
                    }
                }
            ),
        );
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

    /// Shows a page over the visible one.
    fn push(self: &Rc<Self>, page: Rc<Page>) {
        let done = pill_button(&gettext("Done"));
        done.connect_clicked(clone!(
            #[weak(rename_to = this)]
            self,
            move |_| {
                this.close();
                this.pages.nav.pop_to_page(&this.top());
                this.show_waiting();
            }
        ));
        let status = match &*page {
            Page::Text { sender, text } => {
                let (frame, view) = text_area(&gettext("Received Text"));
                view.set_editable(false);
                view.set_cursor_visible(false);
                view.buffer().set_text(text);
                let copy = suggested_button(&gettext("Copy"));
                let text = text.clone();
                let toasts = self.toasts.clone();
                copy.connect_clicked(move |button| {
                    button.clipboard().set_text(&text);
                    toasts.add_toast(adw::Toast::new(&gettext("Text copied")));
                });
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
                    &[outcome.describe_problem(), outcome.describe_folder()]
                        .into_iter()
                        .flatten()
                        .collect::<Vec<_>>()
                        .join("\n"),
                    &[open.upcast_ref(), done.upcast_ref()],
                )
            }
        };
        let widget = self.pages.locked_page(&status);
        self.pages.nav.push(&widget);
        self.shown.borrow_mut().push(Shown { page, widget });
    }

    /// Forgets the newest page. It stays on the screen until something takes its place.
    fn close(&self) {
        if let Some(Shown { page, .. }) = self.shown.borrow_mut().pop() {
            self.unread
                .borrow_mut()
                .retain(|unread| !Rc::ptr_eq(unread, &page));
        }
    }

    /// A result gives way to the next transfer, unless there is something newer.
    fn close_result(&self) {
        let newest = self.shown.borrow().last().map(|shown| shown.page.clone());
        if newest.is_some_and(|page| matches!(*page, Page::Result(_))) {
            self.close();
        }
    }

    /// Where to go back from a transfer, or from a page that has been closed.
    fn top(&self) -> adw::NavigationPage {
        match self.shown.borrow().last() {
            Some(shown) => shown.widget.clone(),
            None => self.first.clone(),
        }
    }

    /// Takes the pages of the previous transfer out from under the visible one, as they are needed
    /// again.
    fn take_pages_back(&self) {
        let mut pages = vec![self.first.clone()];
        pages.extend(self.shown.borrow().iter().map(|shown| shown.widget.clone()));
        // A result that has just been closed is still on the screen.
        let visible = self.pages.nav.visible_page();
        pages.extend(visible.filter(|page| !pages.contains(page)));
        self.pages.nav.replace(&pages);
    }
}
