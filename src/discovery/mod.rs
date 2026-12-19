//! Finds other devices and lets them find us (section 3.1 of the protocol).

use std::{
    io,
    net::{IpAddr, Ipv4Addr, SocketAddr},
    thread,
    time::Duration,
};

use async_channel::{Receiver, Sender};
use socket2::{Domain, Socket, Type};
use tokio::{net::UdpSocket, runtime, time};

use crate::{
    protocol::{Announcement, DeviceInfo, Identity, MULTICAST_ADDR, PORT},
    server,
};

/// Delays before each announcement, the same as in the official app: a single datagram is
/// easily lost.
const ANNOUNCE_DELAYS: [Duration; 3] = [
    Duration::from_millis(100),
    Duration::from_millis(500),
    Duration::from_millis(2000),
];

pub struct Device {
    pub info: DeviceInfo,
    pub ip: IpAddr,
}

pub enum Event {
    Found(Device),
    /// Discovery could not start or has stopped.
    Failed(io::Error),
}

/// Announces `own` to the network and reports other devices until the receiver is dropped.
pub fn start(own: DeviceInfo, identity: Identity) -> Receiver<Event> {
    let (events, receiver) = async_channel::unbounded();
    thread::spawn(move || {
        let result = runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .and_then(|runtime| runtime.block_on(run(&own, identity, &events)));
        if let Err(e) = result {
            let _ = events.send_blocking(Event::Failed(e));
        }
    });
    receiver
}

async fn run(own: &DeviceInfo, identity: Identity, events: &Sender<Event>) -> io::Result<()> {
    // Devices connect back as soon as they hear us, so the server has to be ready first.
    let listener = server::bind()?;
    let socket = bind()?;
    tokio::try_join!(
        server::run(listener, own, identity, events.clone()),
        listen(&socket, own, events),
        announce(&socket, own),
    )?;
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

async fn listen(socket: &UdpSocket, own: &DeviceInfo, events: &Sender<Event>) -> io::Result<()> {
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
        if message.info.fingerprint == own.fingerprint {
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

        // The spec prefers POST /register here, with UDP as the fallback. See PLAN.md, stage 2.
        if message.announce {
            match send(socket, own, false).await {
                Ok(()) => log::debug!("Sent response to {MULTICAST_ADDR}:{PORT}"),
                Err(e) => log::warn!("Could not send response: {e}"),
            }
        }

        let device = Device {
            info: message.info,
            ip: sender.ip(),
        };
        if events.send(Event::Found(device)).await.is_err() {
            return Ok(());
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
