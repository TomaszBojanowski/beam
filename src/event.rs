// SPDX-License-Identifier: GPL-3.0-or-later

//! What the network thread reports to the window.

use std::{io, net::IpAddr, path::PathBuf};

use async_channel::Receiver;
use tokio::sync::oneshot;
use tokio_util::sync::CancellationToken;

use crate::protocol::DeviceInfo;

#[derive(Clone)]
pub struct Device {
    pub info: DeviceInfo,
    pub ip: IpAddr,
}

pub enum Event {
    /// The fingerprint of the device has been verified.
    Found(Device),
    /// Whether there is a network to look for devices in.
    Online(bool),
    /// The network thread could not start or has stopped.
    Failed(io::Error),
    Text {
        sender: String,
        text: String,
    },
    Request(Request),
}

/// A device wants to send files.
pub struct Request {
    pub device: Device,
    pub files: usize,
    /// The name of the folder that contains all the files, if there is one.
    pub folder: Option<String>,
    pub bytes: u64,
    /// Gets closed when the answer is no longer needed.
    pub reply: oneshot::Sender<bool>,
    /// Interrupts an accepted transfer.
    pub cancel: CancellationToken,
    /// Gets closed when the transfer ends for any reason.
    pub updates: Receiver<Update>,
}

pub enum Update {
    /// From 0 to 1.
    Progress(f64),
    /// `saved` is less than the number of files if the transfer was interrupted. `folder` is where
    /// they are.
    Done { saved: usize, folder: PathBuf },
}
