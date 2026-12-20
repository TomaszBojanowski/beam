//! The "Odbierz" tab.

use std::{
    cell::{Cell, RefCell},
    path::PathBuf,
    rc::Rc,
};

use adw::prelude::*;
use gtk::{gio, glib, glib::clone};

use super::{
    count_files, locked_page, pill_button, progress_bar, status_page, suggested_button, text_area,
};
use crate::event::{Request, Update};

const ICON: &str = "folder-download-symbolic";

pub struct Receive {
    pub nav: adw::NavigationView,
    folder: PathBuf,
    /// Where to go back when the current transfer is closed. Without it, there is no transfer.
    base: RefCell<Option<adw::NavigationPage>>,
    /// Counts transfers, so that an old one does not change pages of a newer one.
    transfer: Cell<u32>,
    /// Texts that came during a transfer.
    texts: RefCell<Vec<(String, String)>>,
}

impl Receive {
    pub fn new(name: &str, folder: PathBuf) -> Rc<Self> {
        let idle = status_page(
            Some(ICON),
            "Gotowy do odbioru",
            &format!("Widoczny jako „{name}”"),
            &[],
        );
        let nav = adw::NavigationView::new();
        nav.add(&adw::NavigationPage::new(&idle, "Odbierz"));
        Rc::new(Self {
            nav,
            folder,
            base: RefCell::default(),
            transfer: Cell::default(),
            texts: RefCell::default(),
        })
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
            bytes,
            mut reply,
            updates,
        } = request;
        let sender = device.info.alias;
        let transfer = self.begin();

        let (answer, answered) = async_channel::bounded(1);
        let accept = suggested_button("Przyjmij");
        let reject = pill_button("Odrzuć");
        for (button, accepted) in [(&accept, true), (&reject, false)] {
            let answer = answer.clone();
            button.connect_clicked(move |_| {
                let _ = answer.try_send(accepted);
            });
        }
        let body = format!(
            "{sender} chce wysłać {} ({})",
            count_files(files),
            glib::format_size(bytes)
        );
        let status = status_page(
            Some(ICON),
            "Odebrać pliki?",
            &body,
            &[accept.upcast_ref(), reject.upcast_ref()],
        );
        self.nav.push(&locked_page(&status));

        let accepted = tokio::select! {
            accepted = answered.recv() => accepted == Ok(true),
            // The sender gave up, or we waited for too long.
            () = reply.closed() => false,
        };
        if reply.send(accepted).is_err() || !accepted {
            self.finish(transfer);
            return;
        }

        let bar = progress_bar();
        let status = status_page(
            Some(ICON),
            "Odbieranie…",
            &format!("{} od: {sender}", count_files(files)),
            &[bar.upcast_ref()],
        );
        self.nav.push(&locked_page(&status));

        let mut saved = 0;
        // Closes when the transfer ends, also if the sender has disappeared.
        while let Ok(update) = updates.recv().await {
            match update {
                Update::Progress(fraction) => bar.set_fraction(fraction),
                Update::Done { saved: count } => saved = count,
            }
        }
        if self.transfer.get() == transfer {
            self.show_result(transfer, saved, files);
        }
    }

    fn show_result(self: &Rc<Self>, transfer: u32, saved: usize, files: usize) {
        let (icon, title) = match saved {
            0 => ("dialog-error-symbolic", "Przesyłanie przerwane".to_owned()),
            _ if saved < files => (
                "dialog-warning-symbolic",
                format!("Odebrano {saved} z {files} plików"),
            ),
            _ => (
                "object-select-symbolic",
                format!("Odebrano {}", count_files(saved)),
            ),
        };

        let open = suggested_button("Otwórz folder");
        open.set_visible(saved > 0);
        let launcher = gtk::FileLauncher::new(Some(&gio::File::for_path(&self.folder)));
        open.connect_clicked(move |button| {
            let window = button.root().and_downcast::<gtk::Window>();
            launcher.launch(window.as_ref(), gio::Cancellable::NONE, |result| {
                if let Err(e) = result {
                    log::warn!("Could not open the folder: {e}");
                }
            });
        });
        let done = pill_button("Gotowe");
        done.connect_clicked(clone!(
            #[strong(rename_to = this)]
            self,
            move |_| this.finish(transfer)
        ));
        let status = status_page(
            Some(icon),
            &title,
            "",
            &[open.upcast_ref(), done.upcast_ref()],
        );
        self.nav.push(&locked_page(&status));
    }

    /// Closes pages of the previous transfer, if there are any.
    fn begin(&self) -> u32 {
        let base = self.base.take().or_else(|| self.nav.visible_page());
        if let Some(base) = &base {
            self.nav.pop_to_page(base);
        }
        self.base.replace(base);
        self.transfer.set(self.transfer.get() + 1);
        self.transfer.get()
    }

    fn finish(&self, transfer: u32) {
        if self.transfer.get() != transfer {
            return;
        }
        if let Some(base) = self.base.take() {
            self.nav.pop_to_page(&base);
        }
        for (sender, text) in self.texts.take() {
            self.show_text(sender, text);
        }
    }
}
