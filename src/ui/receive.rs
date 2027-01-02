// SPDX-License-Identifier: GPL-3.0-or-later

//! The "Receive" tab.

use std::{
    cell::{Cell, RefCell},
    path::{Path, PathBuf},
    rc::{Rc, Weak},
    sync::atomic::{AtomicU32, Ordering},
    time::{Duration, SystemTime, UNIX_EPOCH},
};

use adw::prelude::*;
use gettextrs::{gettext, ngettext};
use gtk::{gio, glib, glib::clone};
use tokio::sync::{OwnedSemaphorePermit, oneshot};
use tokio_util::sync::CancellationToken;

use super::{
    Ui, describe_files,
    layout::{Below, fit},
    notifications,
    pages::{Pages, TransferPage},
    pill_button,
    settings::describe_path,
    shown_name,
    sounds::Sound,
    star_button, status_page, suggested_button, text_area, thumbnail,
};
use crate::{
    event::{Problem, Request, Update},
    history::{self, Received},
    i18n::{fill, number},
    settings::Settings,
};

const ICON: &str = "folder-download-symbolic";

/// How many entries of the history are shown at first. Each one makes the window slower to open.
const SHORT_HISTORY: usize = 20;

const ANSWER_DELAY: Duration = Duration::from_millis(500);

/// Numbers of transfers do not repeat, as an old notification may still be there.
static NEXT_TRANSFER: AtomicU32 = AtomicU32::new(1);

/// What the user has received and not closed yet, from the oldest.
pub type Unread = Rc<RefCell<Vec<Rc<Page>>>>;

pub enum Page {
    Text {
        sender: String,
        text: String,
        /// Makes room for another text when this one is closed.
        _place: OwnedSemaphorePermit,
    },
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
            ("process-stop-symbolic", gettext("Receiving Interrupted"))
        } else if matches!(self.problem, Some(Problem::NoAccess(_))) {
            let title = ngettext(
                "Cannot Save File",
                "Cannot Save Files",
                number(files - saved),
            );
            ("dialog-error-symbolic", title)
        } else {
            ("dialog-error-symbolic", gettext("Transfer Interrupted"))
        }
    }

    /// How many files are missing, if any.
    fn describe_missing(&self) -> Option<String> {
        let Self { saved, files, .. } = *self;
        if saved == files {
            return None;
        }
        Some(if self.cancelled && saved == 0 {
            gettext("No files were received")
        } else if self.cancelled {
            fill(
                &gettext("Received {saved} of {n} files"),
                &[("saved", &saved.to_string()), ("n", &files.to_string())],
            )
        } else {
            let missing = files - saved;
            let text = ngettext(
                "{n} file was not received",
                "{n} files were not received",
                number(missing),
            );
            fill(&text, &[("n", &missing.to_string())])
        })
    }

    fn describe_problem(&self) -> Option<String> {
        Some(match self.problem.as_ref()? {
            Problem::NoSpace => gettext("There is not enough space on the disk"),
            Problem::Folder(path) => fill(
                &gettext("Files cannot be saved in {path}"),
                &[("path", &describe_path(path))],
            ),
            Problem::NoAccess(path) => fill(
                &gettext(
                    "Beam has no access to {path}. Choose a destination folder in Preferences",
                ),
                &[("path", &describe_path(path))],
            ),
        })
    }

    fn describe_folder(&self) -> Option<String> {
        let path = describe_path(self.folder.as_ref()?);
        Some(if self.saved < self.files && !self.cancelled {
            // Above it is only how many are missing.
            let text = ngettext(
                "{n} file was saved in {path}",
                "{n} files were saved in {path}",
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

impl AskPage {
    fn new(pages: &Pages) -> Self {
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
        let page = pages.locked_page(&status);
        page.set_focusable(true);
        Self {
            page,
            status,
            star,
            buttons,
            accept,
            decline,
        }
    }
}

pub struct Receive {
    pub pages: Pages,
    app: adw::Application,
    toasts: adw::ToastOverlay,
    /// Added again for every text, so that there is only one at a time.
    copied: adw::Toast,
    first: adw::NavigationPage,
    idle: adw::StatusPage,
    /// On the first page, the newest first.
    history: adw::PreferencesGroup,
    history_list: gtk::ListBox,
    show_all: gtk::Button,
    /// Whether the user has asked for the whole history.
    shows_all: Cell<bool>,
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
        let clear = gtk::Button::builder()
            .label(gettext("Clear"))
            .valign(gtk::Align::Center)
            .css_classes(["flat"])
            .build();
        let history = adw::PreferencesGroup::builder()
            .title(gettext("Received Files"))
            .header_suffix(&clear)
            .build();
        let history_list = gtk::ListBox::builder()
            .selection_mode(gtk::SelectionMode::None)
            .css_classes(["boxed-list"])
            .build();
        let show_all = pill_button(&gettext("Show All"));
        show_all.set_margin_top(12);
        history.add(&history_list);
        history.add(&show_all);
        let idle = status_page(
            Some(ICON),
            &gettext("Ready to Receive"),
            "",
            &[history.upcast_ref()],
        );
        let first = pages.page(&fit(&idle, Below::List), &gettext("Receive"));
        pages.nav.add(&first);

        let ask = AskPage::new(&pages);
        let receiving = TransferPage::new(&pages, ICON);
        let this = Rc::new(Self {
            pages,
            app: ui.app.clone(),
            toasts,
            copied: adw::Toast::builder()
                .title(gettext("Text copied"))
                .timeout(2)
                .build(),
            first,
            idle,
            history,
            history_list,
            show_all,
            shows_all: Cell::default(),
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
        this.show_history();
        this.show_all.connect_clicked(clone!(
            #[weak]
            this,
            move |_| this.show_whole_history()
        ));
        clear.connect_clicked(clone!(
            #[weak]
            this,
            move |_| {
                if let Err(e) = history::clear(&history::dir()) {
                    log::error!("Could not clear the history: {e}");
                    this.toast(&gettext("Cannot clear the history"));
                }
                this.show_history();
            }
        ));
        this.ask.star.connect_toggled(clone!(
            #[weak]
            this,
            move |star| {
                let Some(ui) = this.ui.upgrade() else { return };
                let (fingerprint, name) = this.asking.borrow().clone();
                if !ui.set_favorite(&fingerprint, &name, star.is_active()) {
                    this.toast(&gettext("Cannot save the preferences"));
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

    /// Only a window with the focus can do it.
    pub fn copy(&self, text: &str) {
        self.toasts.clipboard().set_text(text);
        self.toasts.add_toast(self.copied.clone());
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
            name,
            folder,
            bytes,
            mut reply,
            cancel,
            updates,
        } = request;
        let sender = shown_name(&device.info.alias).into_owned();
        let transfer = NEXT_TRANSFER.fetch_add(1, Ordering::Relaxed);
        if !self.make_way(transfer).await {
            return;
        }

        let what = match name {
            Some(name) => fill(&gettext("“{file}”"), &[("file", &shown_file(&name))]),
            None => describe_files(files, folder.as_deref()),
        };
        let folder_name = folder;
        let fingerprint = &device.info.fingerprint;
        let accepted = !ask
            || self
                .ask_user(transfer, fingerprint, &sender, &what, bytes, &mut reply)
                .await;
        if reply.send(accepted).is_err() || !accepted {
            self.give_up(transfer).await;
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

        let (outcome, file) = self.follow(&title, &updates, files, &cancel).await;
        if let Some(folder) = &outcome.folder {
            let time = SystemTime::now().duration_since(UNIX_EPOCH);
            self.remember(Received {
                time: time.map_or(0, |time| time.as_secs() as i64),
                sender: sender.clone(),
                files: outcome.saved,
                folder_name,
                folder: folder.clone(),
                file: file.clone(),
            });
        }
        let photo = match &file {
            Some(file) if !notifications::is_seen(&self.app) => thumbnail::of(file).await,
            _ => None,
        };
        self.finish(transfer, outcome, file, photo).await;
    }

    /// Says that files were turned away, as Beam has no access to the folder for them.
    pub async fn refuse(self: Rc<Self>, files: usize, folder: PathBuf) {
        let transfer = NEXT_TRANSFER.fetch_add(1, Ordering::Relaxed);
        if !self.make_way(transfer).await {
            return;
        }
        let outcome = Outcome {
            saved: 0,
            files,
            cancelled: false,
            folder: None,
            problem: Some(Problem::NoAccess(folder)),
        };
        self.finish(transfer, outcome, None, None).await;
    }

    /// Shows how the transfer has ended, on a page and in a notification.
    async fn finish(
        self: &Rc<Self>,
        transfer: u32,
        outcome: Outcome,
        file: Option<PathBuf>,
        photo: Option<gio::BytesIcon>,
    ) {
        self.pages.settled().await;
        // Another transfer may have taken the place of this one.
        if self.transfer.get() != transfer {
            return;
        }
        let body = lines([outcome.describe_missing(), outcome.describe_problem()]);
        notifications::result(
            &self.app,
            &outcome.describe().1,
            (!body.is_empty()).then_some(&body),
            outcome.folder.as_deref(),
            file.as_deref(),
            photo.as_ref(),
        );
        if outcome.saved > 0 && !outcome.cancelled {
            self.play(Sound::Received);
        }
        let page = Rc::new(Page::Result(outcome));
        self.unread.borrow_mut().push(page.clone());
        self.push(page);
        self.busy.set(false);
    }

    fn play(&self, sound: Sound) {
        if let Some(ui) = self.ui.upgrade() {
            ui.play(sound);
        }
    }

    /// Clears what is left of the previous transfer. False if a newer one has come in the meantime.
    async fn make_way(self: &Rc<Self>, transfer: u32) -> bool {
        self.transfer.set(transfer);
        if self.busy.replace(true) {
            // The previous request has been given up, but its page is still there.
            self.pages.go_back(&self.top()).await;
        }
        self.close_result();
        self.pages.settled().await;
        if self.transfer.get() != transfer {
            return false;
        }
        self.take_pages_back();
        true
    }

    /// Goes back to waiting, if there is no newer transfer.
    async fn give_up(self: &Rc<Self>, transfer: u32) {
        self.pages.settled().await;
        if self.transfer.get() == transfer {
            self.pages.nav.pop_to_page(&self.top());
            self.busy.set(false);
            self.show_waiting();
        }
    }

    /// Shows the progress until the transfer ends. Gives how, and the file, if there is only one.
    async fn follow(
        &self,
        title: &str,
        updates: &async_channel::Receiver<Update>,
        files: usize,
        cancel: &CancellationToken,
    ) -> (Outcome, Option<PathBuf>) {
        let (mut result, mut problem, mut file) = (None, None, None);
        // Closes when the transfer ends, also if the sender has disappeared.
        while let Ok(update) = updates.recv().await {
            match update {
                Update::Progress(fraction) => self.receiving.set_progress(title, fraction),
                Update::Done {
                    saved,
                    folder,
                    file: only,
                    problem: reason,
                } => {
                    result = (saved > 0).then_some((saved, folder));
                    problem = reason;
                    file = only;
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
        (outcome, file)
    }

    /// Adds the transfer to the history, also to the one on the screen.
    fn remember(self: &Rc<Self>, received: Received) {
        let row = self.history_row(&received);
        if let Err(e) = history::add(&history::dir(), received) {
            log::error!("Could not save the history: {e}");
            return;
        }
        self.history_list.prepend(&row);
        self.history.set_visible(true);
        let limit = if self.shows_all.get() {
            history::LIMIT
        } else {
            SHORT_HISTORY
        };
        if let Some(oldest) = self.history_list.row_at_index(limit as i32) {
            self.history_list.remove(&oldest);
            self.show_all.set_visible(!self.shows_all.get());
        }
    }

    /// Shows the newest entries.
    fn show_history(self: &Rc<Self>) {
        while let Some(row) = self.history_list.first_child() {
            self.history_list.remove(&row);
        }
        let history = history::load(&history::dir());
        for received in history.iter().take(SHORT_HISTORY) {
            self.history_list.append(&self.history_row(received));
        }
        self.history.set_visible(!history.is_empty());
        self.show_all.set_visible(history.len() > SHORT_HISTORY);
        self.shows_all.set(false);
    }

    /// Adds the older entries.
    fn show_whole_history(self: &Rc<Self>) {
        // The button goes away. A new row has no place yet, and the page would jump to its top.
        if let Some(row) = self.history_list.row_at_index(SHORT_HISTORY as i32 - 1) {
            row.grab_focus();
        }
        for received in history::load(&history::dir()).iter().skip(SHORT_HISTORY) {
            self.history_list.append(&self.history_row(received));
        }
        self.show_all.set_visible(false);
        self.shows_all.set(true);
    }

    fn history_row(self: &Rc<Self>, received: &Received) -> adw::ActionRow {
        let title = match &received.file {
            Some(file) => shown_file(&file.file_name().unwrap_or_default().to_string_lossy()),
            None => describe_files(received.files, received.folder_name.as_deref()),
        };
        let time = glib::DateTime::from_unix_local(received.time)
            .and_then(|time| time.format("%x %H:%M"))
            .unwrap_or_default();
        // Names come from the network.
        let row = adw::ActionRow::builder()
            .title(title)
            .subtitle(format!("{} · {time}", received.sender))
            .use_markup(false)
            .activatable(true)
            .build();
        let opened = received.file.as_ref().unwrap_or(&received.folder).clone();
        row.connect_activated(clone!(
            #[weak(rename_to = this)]
            self,
            move |_| this.open(&opened, false)
        ));
        if let Some(file) = received.file.clone() {
            let show = gtk::Button::builder()
                .icon_name("folder-open-symbolic")
                .tooltip_text(gettext("Show in Folder"))
                .valign(gtk::Align::Center)
                .css_classes(["flat"])
                .build();
            show.connect_clicked(clone!(
                #[weak(rename_to = this)]
                self,
                move |_| this.open(&file, true)
            ));
            row.add_suffix(&show);
        }
        row
    }

    fn open(&self, path: &Path, in_folder: bool) {
        if let Some(ui) = self.ui.upgrade() {
            ui.open_received(&gio::File::for_path(path), in_folder);
        }
    }

    pub fn toast(&self, message: &str) {
        self.toasts.add_toast(adw::Toast::new(message));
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
        // Translators: {what} is ““contract.pdf””, “3 files” or “3 files in the folder “Holidays””.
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
        self.play(Sound::Request);

        let accepted = tokio::select! {
            accepted = answered.recv() => accepted == Ok(true),
            // The sender gave up, or we waited for too long.
            () = reply.closed() => false,
        };
        if self.transfer.get() == transfer {
            self.answer.take();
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
            Page::Text { sender, text, .. } => {
                let (frame, view) = text_area(&gettext("Received Text"));
                view.set_editable(false);
                view.set_cursor_visible(false);
                view.buffer().set_text(text);
                let copy = suggested_button(&gettext("Copy"));
                copy.connect_clicked(clone!(
                    #[weak(rename_to = this)]
                    self,
                    #[strong]
                    text,
                    move |_| this.copy(&text)
                ));
                let mut buttons = vec![frame.upcast(), copy.upcast()];
                if let Some(link) = link(text) {
                    let open = pill_button(&gettext("Open"));
                    open.set_action_target_value(Some(&link.to_variant()));
                    open.set_action_name(Some("app.open-link"));
                    buttons.push(open.upcast());
                }
                buttons.push(done.upcast());
                status_page(
                    None,
                    &gettext("Text Received"),
                    &fill(&gettext("From: {device}"), &[("device", sender)]),
                    &buttons.iter().collect::<Vec<&gtk::Widget>>(),
                )
            }
            Page::Result(outcome) => {
                let open = suggested_button(&gettext("Open Folder"));
                open.set_visible(outcome.folder.is_some());
                if let Some(folder) = &outcome.folder {
                    open.set_action_target_value(Some(&notifications::target(folder)));
                    open.set_action_name(Some("app.open-folder"));
                }
                let settings = suggested_button(&gettext("Preferences"));
                settings.set_visible(matches!(outcome.problem, Some(Problem::NoAccess(_))));
                settings.set_action_name(Some("app.settings"));
                let (icon, title) = outcome.describe();
                status_page(
                    Some(icon),
                    &title,
                    &lines([
                        outcome.describe_missing(),
                        outcome.describe_problem(),
                        outcome.describe_folder(),
                    ]),
                    &[open.upcast_ref(), settings.upcast_ref(), done.upcast_ref()],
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

fn lines<const N: usize>(texts: [Option<String>; N]) -> String {
    texts.into_iter().flatten().collect::<Vec<_>>().join("\n")
}

/// The name of a file or a folder as it is shown. The end stays, as it says what the file is.
pub fn shown_file(name: &str) -> String {
    const START: usize = 60;
    const END: usize = 30;
    let name: Vec<char> = name.chars().filter(|c| !changes_direction(*c)).collect();
    if name.len() <= START + END {
        return name.into_iter().collect();
    }
    let start = name[..START].iter();
    let end = name[name.len() - END..].iter();
    start.chain(&['…']).chain(end).collect()
}

/// Characters that change the direction of writing could make "exe" look like something else.
pub fn changes_direction(c: char) -> bool {
    matches!(c, '\u{61c}' | '\u{200e}' | '\u{200f}' | '\u{202a}'..='\u{202e}' | '\u{2066}'..='\u{2069}')
}

/// The text, if it is only a link that a browser opens.
pub fn link(text: &str) -> Option<&str> {
    let text = text.trim();
    let uri = glib::Uri::parse(text, glib::UriFlags::NONE).ok()?;
    let web = matches!(uri.scheme().as_str(), "http" | "https");
    let host = uri.host().is_some_and(|host| !host.is_empty());
    (web && host && !text.contains(char::is_whitespace)).then_some(text)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_result_says_what_is_missing() {
        let describe = |saved, files, cancelled, problem| {
            let outcome = Outcome {
                saved,
                files,
                cancelled,
                folder: None,
                problem,
            };
            let missing = outcome.describe_missing();
            (outcome.describe().1, missing.unwrap_or_default())
        };
        let expected = |title: &str, missing: &str| (title.to_owned(), missing.to_owned());

        assert_eq!(
            describe(2, 2, false, None),
            expected("Received 2 Files", "")
        );
        assert_eq!(
            describe(0, 1, false, None),
            expected("Transfer Interrupted", "1 file was not received")
        );
        assert_eq!(
            describe(1, 3, false, Some(Problem::NoSpace)),
            expected("Transfer Interrupted", "2 files were not received")
        );
        assert_eq!(
            describe(1, 3, true, None),
            expected("Receiving Interrupted", "Received 1 of 3 files")
        );
        assert_eq!(
            describe(0, 1, true, None),
            expected("Receiving Interrupted", "No files were received")
        );
        assert_eq!(
            describe(0, 2, false, Some(Problem::NoAccess("/folder".into()))),
            expected("Cannot Save Files", "2 files were not received")
        );
        assert_eq!(
            describe(0, 1, false, Some(Problem::NoAccess("/folder".into()))),
            expected("Cannot Save File", "1 file was not received")
        );
    }

    #[test]
    fn a_file_shows_what_it_is() {
        assert_eq!(shown_file("umowa.pdf"), "umowa.pdf");
        assert_eq!(shown_file("faktura\u{202e}fdp.exe"), "fakturafdp.exe");
        let shown = shown_file(&("ż".repeat(200) + ".pdf.exe"));
        assert_eq!(shown.chars().count(), 91);
        assert!(shown.ends_with("żż.pdf.exe"));
    }

    #[test]
    fn only_web_links_are_links() {
        assert_eq!(
            link(" https://beam.bojanowski.me/pl/?a=1#b \n"),
            Some("https://beam.bojanowski.me/pl/?a=1#b")
        );
        assert_eq!(link("HTTP://example.com"), Some("HTTP://example.com"));
        for text in [
            "",
            "beam.bojanowski.me",
            "zobacz https://example.com",
            "https://example.com i więcej",
            "https://",
            "file:///etc/passwd",
            "javascript:alert(1)",
            "ftp://example.com",
            "smb://komputer/folder",
        ] {
            assert_eq!(link(text), None, "{text}");
        }
    }
}
