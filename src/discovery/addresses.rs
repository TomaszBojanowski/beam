// SPDX-License-Identifier: GPL-3.0-or-later

//! The addresses of this computer, in all its networks.

use std::{
    collections::BTreeSet,
    io::{self, Read},
    net::{IpAddr, Ipv4Addr},
    time::Duration,
};

use socket2::{Domain, Protocol, SockAddr, Socket, Type};
use tokio::{io::unix::AsyncFd, time};

/// Changes come in groups: a new network has first the address and then the routes.
const SETTLE_TIME: Duration = Duration::from_secs(1);

pub type Addresses = BTreeSet<Ipv4Addr>;

/// Devices are looked for only in IPv4 networks.
pub fn current() -> Addresses {
    let interfaces = if_addrs::get_if_addrs().unwrap_or_else(|e| {
        log::error!("Could not list the networks: {e}");
        Vec::new()
    });
    interfaces
        .iter()
        .filter(|interface| !interface.is_loopback())
        .filter_map(|interface| match interface.ip() {
            IpAddr::V4(ip) => Some(ip),
            IpAddr::V6(_) => None,
        })
        .collect()
}

/// The kernel tells about every change, so there is no need to check again and again. It notices
/// also what `GNetworkMonitor` does not: the cable is pulled out while Wi-Fi is on.
pub struct Monitor(AsyncFd<Socket>);

impl Monitor {
    pub fn new() -> io::Result<Self> {
        let socket = Socket::new(
            Domain::from(libc::AF_NETLINK),
            Type::RAW.nonblocking().cloexec(),
            Some(Protocol::from(libc::NETLINK_ROUTE)),
        )?;
        // SAFETY: the storage is zeroed and big enough for any address, and the length is the one of
        // the type that has been written.
        let ((), groups) = unsafe {
            SockAddr::try_init(|storage, len| {
                let address = &mut *storage.cast::<libc::sockaddr_nl>();
                address.nl_family = libc::AF_NETLINK as libc::sa_family_t;
                address.nl_groups = libc::RTMGRP_IPV4_IFADDR as u32;
                *len = size_of::<libc::sockaddr_nl>() as libc::socklen_t;
                Ok(())
            })
        }?;
        socket.bind(&groups)?;
        // SAFETY: the socket owns its descriptor, which stays open and the same until it is dropped.
        Ok(Self(unsafe { AsyncFd::register(socket) }?))
    }

    /// Waits until the addresses are different from `known`.
    pub async fn changed(&self, known: &Addresses) -> io::Result<()> {
        loop {
            if current() != *known {
                time::sleep(SETTLE_TIME).await;
                if current() != *known {
                    return Ok(());
                }
            }
            self.event().await?;
        }
    }

    async fn event(&self) -> io::Result<()> {
        let mut ready = self.0.readable().await?;
        // What has changed does not matter, as all the addresses are compared. An error means that
        // there were too many messages.
        let mut buffer = [0; 4096];
        while ready
            .try_io(|socket| socket.get_ref().read(&mut buffer))
            .is_ok()
        {}
        Ok(())
    }
}
