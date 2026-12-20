// SPDX-License-Identifier: GPL-3.0-or-later

//! Finds other devices and lets them find us (section 3.1 of the protocol).

use std::{
    io,
    net::{Ipv4Addr, SocketAddr},
    sync::Arc,
    time::Duration,
};

use async_channel::Sender;
use socket2::{Domain, Socket, Type};
use tokio::{net::UdpSocket, time};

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

/// Announces this device to the network and reports other ones. Starts again whenever our name or
/// the network changes.
pub async fn run(client: &Client, events: &Sender<Event>) {
    let mut own = client.own.clone();
    loop {
        let changed = tokio::select! {
            changed = own.changed() => changed,
            Err(e) = discover(client, events) => {
                // There is no network yet, for example just after logging in.
                log::warn!("Could not look for devices: {e}");
                let _ = events.send(Event::Online(false)).await;
                own.changed().await
            }
        };
        if changed.is_err() {
            return;
        }
    }
}

async fn discover(client: &Client, events: &Sender<Event>) -> io::Result<()> {
    let socket = Arc::new(bind()?);
    let _ = events.send(Event::Online(true)).await;
    let own = client.own.borrow().clone();
    tokio::try_join!(listen(&socket, client, events), announce(&socket, &own))?;
    Ok(())
}

async fn announce(socket: &UdpSocket, own: &DeviceInfo) -> io::Result<()> {
    for delay in ANNOUNCE_DELAYS {
        time::sleep(delay).await;
        match send(socket, own, true).await {
            Ok(()) => log::debug!("Sent announcement to {MULTICAST_ADDR}:{PORT}"),
            Err(e) => log::warn!("Could not send announcement: {e}"),
        }
    }
    Ok(())
}

async fn listen(
    socket: &Arc<UdpSocket>,
    client: &Client,
    events: &Sender<Event>,
) -> io::Result<()> {
    let mut buffer = [0; 4096];
    loop {
        let (len, sender) = socket.recv_from(&mut buffer).await?;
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
        };
        // Connecting may take a while, and other devices may be answering too.
        tokio::spawn(introduce(
            client.clone(),
            socket.clone(),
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
    socket: Arc<UdpSocket>,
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
                match send(&socket, &own, false).await {
                    Ok(()) => log::debug!("Sent response to {MULTICAST_ADDR}:{PORT}"),
                    Err(e) => log::warn!("Could not send response: {e}"),
                }
            }
        }
    }
}

fn bind() -> io::Result<UdpSocket> {
    let socket = Socket::new(Domain::IPV4, Type::DGRAM, None)?;
    // Lets Beam run next to another LocalSend client on the same computer.
    socket.set_reuse_address(true)?;
    socket.set_nonblocking(true)?;
    socket.bind(&SocketAddr::from((Ipv4Addr::UNSPECIFIED, PORT)).into())?;
    socket.join_multicast_v4(&MULTICAST_ADDR, &Ipv4Addr::UNSPECIFIED)?;
    UdpSocket::from_std(socket.into())
}

async fn send(socket: &UdpSocket, own: &DeviceInfo, announce: bool) -> io::Result<()> {
    let message = serde_json::to_vec(&Announcement {
        info: own.clone(),
        announce,
    })?;
    socket.send_to(&message, (MULTICAST_ADDR, PORT)).await?;
    Ok(())
}
