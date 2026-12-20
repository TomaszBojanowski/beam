//! What the network thread reports to the window.

use std::{io, net::IpAddr};

use tokio::sync::oneshot;

use crate::protocol::DeviceInfo;

pub struct Device {
    pub info: DeviceInfo,
    pub ip: IpAddr,
}

pub enum Event {
    Found(Device),
    /// The network thread could not start or has stopped.
    Failed(io::Error),
    Text {
        sender: String,
        text: String,
    },
    /// A device wants to send files. `reply` gets closed when the answer is no longer needed.
    Request {
        device: Device,
        files: usize,
        bytes: u64,
        reply: oneshot::Sender<bool>,
    },
    /// Part of the files received so far, from 0 to 1.
    Progress {
        fingerprint: String,
        fraction: f64,
    },
    /// The transfer has ended. `saved` is less than `files` if it was interrupted.
    Received {
        fingerprint: String,
        saved: usize,
        files: usize,
    },
}
