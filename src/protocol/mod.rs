// SPDX-License-Identifier: GPL-3.0-or-later

//! LocalSend protocol v2, as specified in <https://github.com/localsend/protocol>.
//!
//! This module must not depend on GTK.

mod identity;
mod messages;

use std::net::Ipv4Addr;

pub use identity::{Identity, fingerprint, hex};
pub use messages::{
    Announcement, DeviceInfo, DeviceType, FileInfo, FileMetadata, InfoResponse, MAX_TEXT_LEN,
    PrepareUploadRequest, PrepareUploadResponse, Scheme,
};

pub const VERSION: &str = "2.0";
pub const PORT: u16 = 53317;
pub const MULTICAST_ADDR: Ipv4Addr = Ipv4Addr::new(224, 0, 0, 167);
