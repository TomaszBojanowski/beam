//! HTTPS server for other devices.

mod files;
mod receive;

use std::{
    io,
    net::{Ipv4Addr, SocketAddr, TcpListener},
    path::PathBuf,
};

use async_channel::Sender;
use axum::{
    Json, Router,
    extract::{ConnectInfo, State},
    routing::{get, post},
};
use axum_server::tls_rustls::RustlsConfig;

use crate::{
    event::{Device, Event},
    protocol::{DeviceInfo, Identity, InfoResponse, PORT},
};

#[derive(Clone)]
struct Context {
    own: InfoResponse,
    events: Sender<Event>,
}

pub fn bind() -> io::Result<TcpListener> {
    let listener = TcpListener::bind((Ipv4Addr::UNSPECIFIED, PORT))?;
    listener.set_nonblocking(true)?;
    Ok(listener)
}

pub async fn run(
    listener: TcpListener,
    own: &DeviceInfo,
    identity: Identity,
    folder: PathBuf,
    events: Sender<Event>,
) -> io::Result<()> {
    let tls = RustlsConfig::from_pem(identity.cert_pem.into(), identity.key_pem.into()).await?;
    let app = Router::new()
        .route("/api/localsend/v2/register", post(register))
        .route("/api/localsend/v2/info", get(info))
        .with_state(Context {
            own: own.into(),
            events: events.clone(),
        })
        .merge(receive::routes(events, folder));

    axum_server::from_tcp_rustls(listener, tls)?
        .accept_error_handler(|peer, error| {
            log::debug!("HTTPS connection from {peer:?} failed: {error}");
        })
        .serve(app.into_make_service_with_connect_info::<SocketAddr>())
        .await
}

/// Another device answers our announcement, or scans the network.
async fn register(
    State(context): State<Context>,
    ConnectInfo(peer): ConnectInfo<SocketAddr>,
    Json(info): Json<DeviceInfo>,
) -> Json<InfoResponse> {
    log::debug!("Received /register from {} ({})", info.alias, peer.ip());
    let device = Device {
        info,
        ip: peer.ip(),
    };
    let _ = context.events.send(Event::Found(device)).await;
    Json(context.own)
}

async fn info(
    State(context): State<Context>,
    ConnectInfo(peer): ConnectInfo<SocketAddr>,
) -> Json<InfoResponse> {
    log::debug!("Received /info from {}", peer.ip());
    Json(context.own)
}
