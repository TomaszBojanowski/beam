// SPDX-License-Identifier: GPL-3.0-or-later

//! The thread that runs everything network-related.

use std::{cell::RefCell, io, path::PathBuf, sync::Arc, thread};

use async_channel::{Receiver, Sender};
use tokio::{
    runtime::{self, Handle},
    sync::watch,
    task::JoinHandle,
};
use tokio_util::sync::CancellationToken;

use crate::{
    client::{Client, Error, File, Sent, Sessions},
    discovery,
    event::{Device, Event},
    protocol::{DeviceInfo, Identity},
    server,
};

pub struct Network {
    runtime: Handle,
    client: Client,
    own: watch::Sender<DeviceInfo>,
    folder: watch::Sender<PathBuf>,
    stop: CancellationToken,
    thread: RefCell<Option<thread::JoinHandle<()>>>,
}

/// Files being sent to a device.
pub struct Transfer {
    /// From 0 to 1. Starts when the receiver accepts the files, closes at the end.
    pub progress: Receiver<f64>,
    pub cancel: CancellationToken,
    pub result: JoinHandle<Result<Sent, Error>>,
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
        };
        let stop = CancellationToken::new();

        let thread = {
            let (client, stop) = (client.clone(), stop.clone());
            thread::spawn(move || {
                let result = runtime.block_on(async {
                    tokio::select! {
                        result = run(client, folder_receiver, &events) => result,
                        () = stop.cancelled() => Ok(()),
                    }
                });
                if let Err(e) = result {
                    let _ = events.send_blocking(Event::Failed(e));
                }
            })
        };

        let network = Self {
            runtime: handle,
            client,
            own,
            folder,
            stop,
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

    /// Looks for devices again, as the computer may be in a different network now.
    pub fn rediscover(&self) {
        self.own.send_modify(|_| ());
    }

    pub fn send(&self, device: Device, files: Arc<[File]>) -> Transfer {
        let (sender, progress) = async_channel::unbounded();
        let cancel = CancellationToken::new();
        let task = self
            .client
            .clone()
            .send(device, files, sender, cancel.clone());
        Transfer {
            progress,
            cancel,
            result: self.runtime.spawn(task),
        }
    }

    /// Interrupts everything and waits until incomplete files are removed.
    pub fn stop(&self) {
        self.stop.cancel();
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
    tokio::select! {
        result = server::run(listener, &client, folder, events.clone()) => result,
        () = discovery::run(&client, events) => Ok(()),
    }
}
