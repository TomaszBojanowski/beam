// SPDX-License-Identifier: GPL-3.0-or-later

//! The thread that runs everything network-related.

use std::{
    cell::RefCell,
    io,
    net::SocketAddr,
    path::PathBuf,
    pin::pin,
    sync::Arc,
    thread,
    time::{Duration, Instant},
};

use async_channel::{Receiver, Sender};
use tokio::{
    runtime::{self, Handle},
    sync::watch,
    task::JoinHandle,
    time,
};
use tokio_util::{sync::CancellationToken, task::TaskTracker};

use crate::{
    client::{Client, Error, File, Sent, Sessions},
    discovery,
    event::{Device, Event},
    protocol::{DeviceInfo, Identity},
    server,
};

const CLOSING_TIME: Duration = Duration::from_secs(5);

pub struct Network {
    runtime: Handle,
    client: Client,
    events: Sender<Event>,
    own: watch::Sender<DeviceInfo>,
    folder: watch::Sender<PathBuf>,
    thread: RefCell<Option<thread::JoinHandle<()>>>,
}

/// Files being sent to a device.
pub struct Transfer {
    /// From 0 to 1. Starts when the receiver accepts the files, closes at the end.
    pub progress: Receiver<f64>,
    pub cancel: CancellationToken,
    pub result: JoinHandle<Result<Sent, Error>>,
}

impl Transfer {
    /// Waits until the transfer ends or is canceled. The device learns about the cancel in the
    /// background, as one that is gone would keep us waiting.
    pub async fn finished(self, progress: impl Fn(f64)) -> Result<Sent, Error> {
        let ending = async {
            while let Ok(fraction) = self.progress.recv().await {
                progress(fraction);
            }
            // The task fails only when the network has stopped.
            self.result.await.unwrap_or(Err(Error::Unreachable))
        };
        let result = self.cancel.run_until_cancelled(ending).await;
        result.unwrap_or(Err(Error::CancelledByUs))
    }
}

impl Network {
    /// Makes this device visible and starts looking for other ones. Received files are saved in
    /// `folder`.
    pub fn start(own: DeviceInfo, identity: Identity, folder: PathBuf) -> (Self, Receiver<Event>) {
        let (events, receiver) = async_channel::unbounded();
        let runtime = runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .expect("cannot start the network runtime");
        let handle = runtime.handle().clone();
        let (own, own_receiver) = watch::channel(own);
        let (folder, folder_receiver) = watch::channel(folder);
        let client = Client {
            own: own_receiver,
            identity: Arc::new(identity),
            sessions: Sessions::default(),
            closing: CancellationToken::new(),
            transfers: TaskTracker::new(),
        };

        let thread = {
            let (client, events) = (client.clone(), events.clone());
            thread::spawn(move || {
                let result = runtime.block_on(run(client, folder_receiver, &events));
                if let Err(e) = result {
                    let _ = events.send_blocking(Event::Failed(e));
                }
            })
        };

        let network = Self {
            runtime: handle,
            client,
            events,
            own,
            folder,
            thread: RefCell::new(Some(thread)),
        };
        (network, receiver)
    }

    /// Other devices learn the new name immediately.
    pub fn set_name(&self, name: String) {
        self.own.send_if_modified(|own| {
            let changed = own.alias != name;
            own.alias = name;
            changed
        });
    }

    /// Files that are already being received still go to the previous folder.
    pub fn set_folder(&self, folder: PathBuf) {
        self.folder.send_replace(folder);
    }

    /// Announces this device again, so that other ones answer.
    pub fn announce(&self) {
        self.own.send_modify(|_| ());
    }

    /// Asks known devices whether they are still there.
    pub fn check(&self, devices: &[Device]) {
        for device in devices {
            let (client, events) = (self.client.clone(), self.events.clone());
            self.runtime
                .spawn(discovery::check(client, events, device.clone()));
        }
    }

    /// Looks for a device at this address. It is reported like every other one.
    pub fn find(&self, address: SocketAddr) -> JoinHandle<Result<(), Error>> {
        let (client, events) = (self.client.clone(), self.events.clone());
        self.runtime.spawn(async move {
            let device = client.find(address).await?;
            let _ = events.send(Event::Found(device)).await;
            Ok(())
        })
    }

    pub fn send(&self, device: Device, files: Arc<[File]>, pin: Option<String>) -> Transfer {
        let (sender, progress) = async_channel::unbounded();
        let cancel = self.client.closing.child_token();
        let task = self
            .client
            .clone()
            .send(device, files, sender, cancel.clone(), pin);
        Transfer {
            progress,
            cancel,
            result: self.client.transfers.spawn_on(task, &self.runtime),
        }
    }

    /// Interrupts everything, and waits until other devices know about it and incomplete files are
    /// removed.
    pub fn stop(&self) {
        self.client.closing.cancel();
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}

async fn run(
    client: Client,
    folder: watch::Receiver<PathBuf>,
    events: &Sender<Event>,
) -> io::Result<()> {
    // Devices connect back as soon as they hear us, so the server has to be ready first.
    let listener = server::bind()?;
    let running = async {
        tokio::select! {
            result = server::run(listener, &client, folder, events.clone()) => result,
            result = discovery::run(&client, events) => result,
        }
    };
    let mut running = pin!(running);
    tokio::select! {
        // The server ends at once too, and must not take Beam away before the transfers.
        biased;
        () = client.closing.cancelled() => {
            let start = Instant::now();
            client.transfers.close();
            log::info!("Closing, {} transfers to end", client.transfers.len());
            // A device that does not answer must not keep Beam open.
            let ending = time::timeout(CLOSING_TIME, async {
                tokio::join!(client.transfers.wait(), running)
            });
            match ending.await {
                Ok(_) => log::info!("Closed in {:?}", start.elapsed()),
                Err(_) => log::warn!("Some transfers have not ended properly"),
            }
            Ok(())
        }
        result = &mut running => result,
    }
}

#[cfg(test)]
mod tests {
    use std::future;

    use super::*;

    #[tokio::test]
    async fn a_canceled_transfer_does_not_wait_for_a_device_that_is_gone() {
        let (_kept_by_the_connection, progress) = async_channel::unbounded();
        let cancel = CancellationToken::new();
        let transfer = Transfer {
            progress,
            cancel: cancel.clone(),
            result: tokio::spawn(future::pending()),
        };
        cancel.cancel();

        let result = time::timeout(Duration::from_secs(1), transfer.finished(|_| ())).await;
        assert!(matches!(result, Ok(Err(Error::CancelledByUs))));
    }
}
