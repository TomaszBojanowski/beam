//! The "Odbierz" tab.

use std::{
    cell::{Cell, RefCell},
    path::Path,
    rc::Rc,
};

use adw::prelude::*;
use gtk::{glib, glib::clone};

use super::{
    count_files, describe_files, locked_page, notifications, of_files, pill_button, progress_bar,
    settings::describe_path, status_page, suggested_button, text_area,
};
use crate::event::{Request, Update};

const ICON: &str = "folder-download-symbolic";

/// How a transfer has ended.
struct Outcome {
    saved: usize,
    files: usize,
    /// By the user.
    cancelled: bool,
}

impl Outcome {
    /// Icon and title.
    fn describe(&self) -> (&'static str, String) {
        let Self { saved, files, .. } = *self;
        if saved == files {
            let title = format!("Odebrano {}", count_files(saved));
            ("object-select-symbolic", title)
        } else if self.cancelled {
            let title = format!(
                "Przerwano odbieranie — odebrano {saved} z {}",
                of_files(files)
            );
            ("process-stop-symbolic", title)
        } else {
            let missing = of_files(files - saved);
            let title = format!("Nie odebrano {missing} — przesyłanie przerwane");
            ("dialog-error-symbolic", title)
        }
    }
}

pub struct Receive {
    pub nav: adw::NavigationView,
    app: adw::Application,
    idle: adw::StatusPage,
    /// Where to go back after the current transfer. Without it, there is no transfer.
    base: RefCell<Option<adw::NavigationPage>>,
    /// The page with the last result, and where to go back from it.
    result: RefCell<Option<(adw::NavigationPage, adw::NavigationPage)>>,
    /// Counts transfers, so that an old one does not change pages of a newer one.
    transfer: Cell<u32>,
    /// Where the current transfer waits for the user.
    answer: RefCell<Option<async_channel::Sender<bool>>>,
    /// Texts that came during a transfer.
    texts: RefCell<Vec<(String, String)>>,
}

impl Receive {
    pub fn new(app: &adw::Application) -> Rc<Self> {
        let idle = status_page(Some(ICON), "Gotowy do odbioru", "", &[]);
        let nav = adw::NavigationView::new();
        nav.add(&adw::NavigationPage::new(&idle, "Odbierz"));
        Rc::new(Self {
            nav,
            app: app.clone(),
            idle,
            base: RefCell::default(),
            result: RefCell::default(),
            transfer: Cell::default(),
            answer: RefCell::default(),
            texts: RefCell::default(),
        })
    }

    /// How other devices see us.
    pub fn set_name(&self, name: &str) {
        let description = format!("Widoczny jako „{name}”");
        self.idle
            .set_description(Some(&glib::markup_escape_text(&description)));
    }

    pub fn show_text(&self, sender: String, text: String) {
        if self.base.borrow().is_some() {
            self.texts.borrow_mut().push((sender, text));
            return;
        }

        let (frame, view) = text_area();
        view.set_editable(false);
        view.set_cursor_visible(false);
        view.buffer().set_text(&text);
        let copy = suggested_button("Kopiuj");
        copy.connect_clicked(move |button| button.clipboard().set_text(&text));
        let done = pill_button("Gotowe");
        done.connect_clicked(clone!(
            #[weak(rename_to = nav)]
            self.nav,
            move |_| {
                nav.pop();
            }
        ));
        let status = status_page(
            None,
            "Odebrano tekst",
            &format!("Od: {sender}"),
            &[frame.upcast_ref(), copy.upcast_ref(), done.upcast_ref()],
        );
        self.nav.push(&locked_page(&status));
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
        let accept = suggested_button("Przyjmij");
        let reject = pill_button("Odrzuć");
        for (button, accepted) in [(&accept, true), (&reject, false)] {
            button.set_action_target_value(Some(&(transfer, accepted).to_variant()));
            button.set_action_name(Some("app.answer"));
        }
        let what = describe_files(files, folder.as_deref());
        let body = format!("{sender} chce wysłać {what} ({})", glib::format_size(bytes));
        let status = status_page(
            Some(ICON),
            "Odebrać pliki?",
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
        let stop = pill_button("Anuluj");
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
            "Odbieranie…",
            &format!("{what} od: {sender}"),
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
        if self.transfer.get() == transfer {
            let (saved, folder) = result.unzip();
            let outcome = Outcome {
                saved: saved.unwrap_or_default(),
                files,
                cancelled: cancel.is_cancelled(),
            };
            self.show_result(&outcome, folder.as_deref());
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

    /// `folder` is where the files are, if any have been saved.
    fn show_result(self: &Rc<Self>, outcome: &Outcome, folder: Option<&Path>) {
        let (icon, title) = outcome.describe();
        let interrupted = outcome.saved < outcome.files && !outcome.cancelled;
        let description = match folder.map(describe_path) {
            // The title says only what is missing.
            Some(path) if interrupted => {
                let received = count_files(outcome.saved);
                format!("Odebrano {received} i zapisano w {path}")
            }
            Some(path) => format!("Zapisano w {path}"),
            None => String::new(),
        };

        // The transfer is over, so from now on it is a page like any other.
        let Some(base) = self.base.take() else { return };
        notifications::result(&self.app, &title, folder);

        let open = suggested_button("Otwórz folder");
        open.set_visible(folder.is_some());
        if let Some(folder) = folder {
            open.set_action_target_value(Some(&notifications::folder_target(folder)));
            open.set_action_name(Some("app.open-folder"));
        }
        let done = pill_button("Gotowe");
        done.connect_clicked(clone!(
            #[strong(rename_to = this)]
            self,
            #[strong]
            base,
            move |_| this.go_back(&base)
        ));
        let status = status_page(
            Some(icon),
            &title,
            &description,
            &[open.upcast_ref(), done.upcast_ref()],
        );
        let page = locked_page(&status);
        self.nav.push(&page);
        self.result.replace(Some((page, base)));
    }

    /// Closes pages of the previous transfer, unless there is something new on top of them.
    fn begin(&self) -> u32 {
        let visible = self.nav.visible_page();
        let base = match (self.base.take(), self.result.take()) {
            (Some(base), _) => Some(base),
            (None, Some((page, base))) if visible.as_ref() == Some(&page) => Some(base),
            _ => visible,
        };
        if let Some(base) = &base {
            self.nav.pop_to_page(base);
        }
        self.base.replace(base);
        self.transfer.set(self.transfer.get() + 1);
        self.transfer.get()
    }

    fn finish(&self, transfer: u32) {
        if self.transfer.get() == transfer
            && let Some(base) = self.base.take()
        {
            self.go_back(&base);
        }
    }

    fn go_back(&self, base: &adw::NavigationPage) {
        self.nav.pop_to_page(base);
        for (sender, text) in self.texts.take() {
            self.show_text(sender, text);
        }
    }
}
