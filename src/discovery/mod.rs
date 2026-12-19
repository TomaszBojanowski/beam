//! Finds other devices using UDP multicast (section 3.1 of the protocol).

use std::{
    io,
    net::{IpAddr, Ipv4Addr, SocketAddr},
    thread,
};

use async_channel::{Receiver, Sender};
use socket2::{Domain, Socket, Type};
use tokio::{net::UdpSocket, runtime};

use crate::protocol::{Announcement, DeviceInfo, MULTICAST_ADDR, PORT};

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
pub fn start(own: DeviceInfo) -> Receiver<Event> {
    let (events, receiver) = async_channel::unbounded();
    thread::spawn(move || {
        let result = runtime::Builder::new_current_thread()
            .enable_io()
            .build()
            .and_then(|runtime| runtime.block_on(run(&own, &events)));
        if let Err(e) = result {
            let _ = events.send_blocking(Event::Failed(e));
        }
    });
    receiver
}

async fn run(own: &DeviceInfo, events: &Sender<Event>) -> io::Result<()> {
    let socket = bind()?;
    send(&socket, own, true).await?;

    let mut buffer = [0; 4096];
    loop {
        let (len, sender) = socket.recv_from(&mut buffer).await?;
        let Ok(message) = serde_json::from_slice::<Announcement>(&buffer[..len]) else {
            continue;
        };
        if message.info.fingerprint == own.fingerprint {
            continue;
        }

        // The spec prefers POST /register here, with UDP as the fallback. See PLAN.md, stage 2.
        if message.announce
            && let Err(e) = send(&socket, own, false).await
        {
            eprintln!("Could not respond to {sender}: {e}");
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
