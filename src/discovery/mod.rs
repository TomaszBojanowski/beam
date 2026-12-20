// SPDX-License-Identifier: GPL-3.0-or-later

//! Finds other devices and lets them find us (section 3.1 of the protocol).

mod addresses;

use std::{
    future, io,
    net::{Ipv4Addr, SocketAddr},
    sync::Arc,
    time::{Duration, Instant},
};

use async_channel::Sender;
use socket2::{Domain, SockRef, Socket, Type};
use tokio::{net::UdpSocket, time};

use addresses::{Addresses, Monitor};

use crate::{
    client::{Client, Error},
    event::{Device, Event},
    protocol::{Announcement, DeviceInfo, MULTICAST_ADDR, PORT, Scheme},
};

/// Delays before each announcement, the same as in the official app: a single datagram is
/// easily lost.
const ANNOUNCE_DELAYS: [Duration; 3] = [
    Duration::from_millis(100),
    Duration::from_millis(500),
    Duration::from_millis(2000),
];

/// How many times a known device is asked whether it is still there.
const CHECKS: usize = 2;
const CHECK_DELAY: Duration = Duration::from_millis(500);

/// Announces this device and reports other ones, in all networks of the computer at once. Announces
/// again whenever our name changes, someone looks for devices or the networks change.
pub async fn run(client: &Client, events: &Sender<Event>) -> io::Result<()> {
    let mut own = client.own.clone();
    let monitor = Monitor::new()?;
    loop {
        let known = addresses::current();
        let group = match Group::join(&known) {
            Ok(group) => Some(Arc::new(group)),
            Err(e) => {
                // For example just after logging in.
                log::warn!("Could not look for devices: {e}");
                None
            }
        };
        let _ = events.send(Event::Online(group.is_some())).await;
        loop {
            tokio::select! {
                changed = own.changed() => if changed.is_err() {
                    return Ok(());
                },
                changed = monitor.changed(&known) => {
                    changed?;
                    break;
                }
                Err(e) = discover(group.as_ref(), client, events) => return Err(e),
            }
        }
    }
}

async fn discover(
    group: Option<&Arc<Group>>,
    client: &Client,
    events: &Sender<Event>,
) -> io::Result<()> {
    let Some(group) = group else {
        return future::pending().await;
    };
    let own = client.own.borrow().clone();
    tokio::try_join!(listen(group, client, events), announce(group, &own))?;
    Ok(())
}

/// Asks a device that we know whether it is still there.
pub async fn check(client: Client, events: Sender<Event>, device: Device) {
    for _ in 0..CHECKS {
        match client.register(&device).await {
            Ok(()) => {
                let seen = Instant::now();
                let _ = events.send(Event::Found(Device { seen, ..device })).await;
                return;
            }
            Err(Error::WrongCertificate) => break,
            Err(_) => time::sleep(CHECK_DELAY).await,
        }
    }
    log::debug!("{} ({}) is gone", device.info.alias, device.ip);
    let _ = events.send(Event::Lost(device)).await;
}

async fn announce(group: &Group, own: &DeviceInfo) -> io::Result<()> {
    for delay in ANNOUNCE_DELAYS {
        time::sleep(delay).await;
        group.send(own, true).await?;
    }
    Ok(())
}

async fn listen(group: &Arc<Group>, client: &Client, events: &Sender<Event>) -> io::Result<()> {
    let mut buffer = [0; 4096];
    loop {
        let (len, sender) = group.socket.recv_from(&mut buffer).await?;
        let message = match serde_json::from_slice::<Announcement>(&buffer[..len]) {
            Ok(message) => message,
            Err(e) => {
                log::debug!("Ignored invalid message from {sender}: {e}");
                continue;
            }
        };
        if message.info.fingerprint == client.own.borrow().fingerprint {
            continue;
        }

        log::debug!(
            "Received {} from {} ({sender})",
            if message.announce {
                "announcement"
            } else {
                "response"
            },
            message.info.alias,
        );
        if message.info.protocol != Scheme::Https {
            log::debug!("Ignored {sender}: cannot verify a device without encryption");
            continue;
        }

        let device = Device {
            info: message.info,
            ip: sender.ip(),
            seen: Instant::now(),
        };
        // Connecting may take a while, and other devices may be answering too.
        tokio::spawn(introduce(
            client.clone(),
            group.clone(),
            events.clone(),
            device,
            message.announce,
        ));
    }
}

/// Introduces us to a device that we have heard. It is reported only if it really has the
/// certificate that it claims, as anyone can send an announcement.
async fn introduce(
    client: Client,
    group: Arc<Group>,
    events: Sender<Event>,
    device: Device,
    announced: bool,
) {
    let (alias, ip) = (&device.info.alias, device.ip);
    match client.register(&device).await {
        Ok(()) => {
            log::debug!("Sent /register to {alias} ({ip})");
            let _ = events.send(Event::Found(device)).await;
        }
        Err(Error::WrongCertificate) => {
            log::warn!("Ignored {alias} ({ip}): wrong certificate");
        }
        Err(e) => {
            log::debug!("Could not send /register to {alias} ({ip}): {e:?}");
            // Only announcements expect a response.
            if announced {
                let own = client.own.borrow().clone();
                if let Err(e) = group.send(&own, false).await {
                    log::warn!("Could not send response: {e}");
                }
            }
        }
    }
}

/// The multicast group of the protocol, joined in every network of the computer.
struct Group {
    socket: UdpSocket,
    networks: Vec<Ipv4Addr>,
}

impl Group {
    /// `addresses` are our own, one in each network.
    fn join(addresses: &Addresses) -> io::Result<Self> {
        let socket = Socket::new(Domain::IPV4, Type::DGRAM, None)?;
        // Lets Beam run next to another LocalSend client on the same computer.
        socket.set_reuse_address(true)?;
        socket.set_nonblocking(true)?;
        socket.bind(&SocketAddr::from((Ipv4Addr::UNSPECIFIED, PORT)).into())?;
        let mut networks = Vec::new();
        for address in addresses {
            match socket.join_multicast_v4(&MULTICAST_ADDR, address) {
                Ok(()) => networks.push(*address),
                // Some have no multicast, like many VPNs.
                Err(e) => log::debug!("Could not look for devices from {address}: {e}"),
            }
        }
        if networks.is_empty() {
            return Err(io::Error::other("there is no network"));
        }
        Ok(Self {
            socket: UdpSocket::from_std(socket.into())?,
            networks,
        })
    }

    /// Tells every network about us.
    async fn send(&self, own: &DeviceInfo, announce: bool) -> io::Result<()> {
        let message = serde_json::to_vec(&Announcement {
            info: own.clone(),
            announce,
        })?;
        let kind = if announce { "announcement" } else { "response" };
        for address in &self.networks {
            self.socket.writable().await?;
            // Nothing else may run between these two, as it could choose another network.
            let sent = SockRef::from(&self.socket)
                .set_multicast_if_v4(address)
                .and_then(|()| {
                    self.socket
                        .try_send_to(&message, (MULTICAST_ADDR, PORT).into())
                });
            match sent {
                Ok(_) => log::debug!("Sent {kind} to {MULTICAST_ADDR}:{PORT} from {address}"),
                Err(e) => log::warn!("Could not send {kind} from {address}: {e}"),
            }
        }
        Ok(())
    }
}
