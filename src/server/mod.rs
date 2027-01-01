// SPDX-License-Identifier: GPL-3.0-or-later

//! HTTPS server for other devices.

mod files;
mod receive;
#[cfg(test)]
mod tests;

pub use files::can_save;

use std::{
    io,
    net::{Ipv4Addr, SocketAddr, TcpListener},
    path::PathBuf,
    pin::pin,
    sync::Arc,
    time::{Duration, Instant},
};

use async_channel::Sender;
use axum::{
    Extension, Json, Router,
    extract::{ConnectInfo, State},
    routing::{get, post},
};
use axum_server::{
    Handle,
    accept::NoDelayAcceptor,
    tls::TlsInfo,
    tls_rustls::{RustlsAcceptor, RustlsConfig},
};
use tokio::sync::watch;

use crate::{
    client::Client,
    event::{Device, Event},
    protocol::{DeviceInfo, InfoResponse, PORT, Scheme, fingerprint},
    tls,
};

/// A device that has connected, but has not sent the whole header of a request in this time, is
/// gone. Also between its requests. Otherwise such connections would stay open and use up the files
/// that Beam can have open, so that nobody could send anything.
const HEADER_TIMEOUT: Duration = Duration::from_secs(if cfg!(test) { 1 } else { 15 });

#[derive(Clone)]
struct Context {
    own: watch::Receiver<DeviceInfo>,
    events: Sender<Event>,
}

pub fn bind() -> io::Result<TcpListener> {
    let listener = TcpListener::bind((Ipv4Addr::UNSPECIFIED, PORT))?;
    listener.set_nonblocking(true)?;
    Ok(listener)
}

pub async fn run(
    listener: TcpListener,
    client: &Client,
    folder: watch::Receiver<PathBuf>,
    events: Sender<Event>,
) -> io::Result<()> {
    let tls = tls::server_config(&client.identity).map_err(io::Error::other)?;
    let tls = RustlsConfig::from_config(Arc::new(tls));
    let app = Router::new()
        .route("/api/localsend/v2/register", post(register))
        .route("/api/localsend/v2/info", get(info))
        .with_state(Context {
            own: client.own.clone(),
            events: events.clone(),
        })
        .merge(receive::routes(events, folder, client.clone()));

    // Otherwise the first response on every connection waits 40 ms for more data.
    let acceptor = RustlsAcceptor::new(tls).acceptor(NoDelayAcceptor::new());
    let handle = Handle::new();
    let mut server = axum_server::from_tcp(listener)?
        .acceptor(acceptor)
        .handle(handle.clone())
        // The protocol is HTTP/1.1, and HTTP/2 would have no limit of time.
        .http1_only()
        .accept_error_handler(|peer, error| {
            log::debug!("HTTPS connection from {peer:?} failed: {error}");
        });
    server
        .http_builder()
        .http1()
        .header_read_timeout(HEADER_TIMEOUT);
    let server = server.serve(app.into_make_service_with_connect_info::<SocketAddr>());
    let mut server = pin!(server);
    tokio::select! {
        result = &mut server => result,
        () = client.closing.cancelled() => {
            // Responses that are on their way still arrive.
            handle.graceful_shutdown(None);
            server.await
        }
    }
}

impl Context {
    fn info(&self) -> Json<InfoResponse> {
        Json((&*self.own.borrow()).into())
    }
}

/// Whether the client has proven, with its certificate, that the fingerprint is its own.
fn is_genuine(tls: &TlsInfo, claimed: &str) -> bool {
    tls.peer_certificates
        .first()
        .is_some_and(|cert| fingerprint(cert).eq_ignore_ascii_case(claimed))
}

/// Another device answers our announcement, or scans the network.
async fn register(
    State(context): State<Context>,
    ConnectInfo(peer): ConnectInfo<SocketAddr>,
    Extension(tls): Extension<Arc<TlsInfo>>,
    Json(info): Json<DeviceInfo>,
) -> Json<InfoResponse> {
    log::debug!("Received /register from {} ({})", info.alias, peer.ip());
    if !is_genuine(&tls, &info.fingerprint) {
        log::warn!("Ignored {} ({}): wrong certificate", info.alias, peer.ip());
    } else if info.protocol == Scheme::Https {
        let device = Device {
            info,
            ip: peer.ip(),
            seen: Instant::now(),
        };
        let _ = context.events.send(Event::Found(device)).await;
    }
    context.info()
}

async fn info(
    State(context): State<Context>,
    ConnectInfo(peer): ConnectInfo<SocketAddr>,
) -> Json<InfoResponse> {
    log::debug!("Received /info from {}", peer.ip());
    context.info()
}
