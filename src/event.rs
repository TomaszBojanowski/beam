// SPDX-License-Identifier: GPL-3.0-or-later

//! What the network thread reports to the window.

use std::{
    io,
    net::{IpAddr, SocketAddr},
    path::PathBuf,
    time::Instant,
};

use async_channel::Receiver;
use tokio::sync::{OwnedSemaphorePermit, oneshot};
use tokio_util::sync::CancellationToken;

use crate::protocol::DeviceInfo;

#[derive(Clone)]
pub struct Device {
    pub info: DeviceInfo,
    pub ip: IpAddr,
    /// When it has last proven that it is there.
    pub seen: Instant,
}

impl Device {
    pub fn address(&self) -> SocketAddr {
        (self.ip, self.info.port).into()
    }
}

pub enum Event {
    /// The fingerprint of the device has been verified.
    Found(Device),
    /// The device does not answer any more.
    Lost(Device),
    /// The networks of the computer have changed. Whether there is any to look for devices in.
    Online(bool),
    /// The network thread could not start or has stopped.
    Failed(io::Error),
    Text {
        sender: String,
        text: String,
        /// Has to be kept until the user has read the text, as only some can wait for that.
        place: OwnedSemaphorePermit,
    },
    Request(Request),
    /// Files were turned away, as they could not be saved in this folder.
    NoAccess {
        files: usize,
        folder: PathBuf,
        /// No other device can ask until this is dropped.
        place: oneshot::Receiver<()>,
    },
}

/// A device wants to send files.
pub struct Request {
    pub device: Device,
    pub files: usize,
    /// The name of the file, if there is only one.
    pub name: Option<String>,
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
    /// they are, and `file` the file if only one has been saved. `problem` is why the first of the
    /// other ones could not be saved, if it was our fault.
    Done {
        saved: usize,
        folder: PathBuf,
        file: Option<PathBuf>,
        problem: Option<Problem>,
    },
}

#[derive(Clone, Debug)]
pub enum Problem {
    /// The disk is full.
    NoSpace,
    /// It is impossible to save in this folder, for example because its disk is disconnected.
    Folder(PathBuf),
    /// Beam has no access to this folder, so it has not accepted any files.
    NoAccess(PathBuf),
}
