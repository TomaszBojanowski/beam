// SPDX-License-Identifier: GPL-3.0-or-later

//! A device that speaks through the library of the LocalSend app.
//!
//! - `peer receive DELAY_MS`: is visible, and accepts everything after DELAY_MS. Throws it away.
//! - `peer send IP FOLDER COUNT BYTES`: sends COUNT files, BYTES together, in FOLDER.

use std::{collections::HashMap, env, time::Duration};

use futures_util::stream;
use localsend::{
    crypto::cert::{SelfSignedCert, generate_self_signed},
    discovery::{DEFAULT_DISCOVERY_TIMEOUT, DeviceIdentity, DiscoveryConfig, start},
    http::{
        client::LsHttpClientV2,
        dto_v2::{PrepareUploadRequestDtoV2, RegisterDtoV2},
        server::{
            ServerConfigV2, TlsConfig,
            common::save::FileUploadTarget,
            start_with_port,
            v2::{PrepareUploadDecisionV2, ServerEventV2},
        },
        state::ClientInfo,
    },
    model::{
        discovery::{DeviceType, ProtocolType::Https},
        transfer::FileDto,
    },
    multicast::{DEFAULT_MULTICAST_GROUP, DEFAULT_PORT, MulticastDevice},
    reqwest::Body,
};
use tokio::{
    sync::{mpsc, oneshot},
    time::sleep,
};
use tokio_util::sync::CancellationToken;

const ALIAS: &str = "iPhone";
const VERSION: &str = "2.2";
const PORT: u16 = 53399;
const CHUNK: usize = 64 * 1024;

#[tokio::main]
async fn main() {
    let args: Vec<_> = env::args().skip(1).collect();
    let args: Vec<_> = args.iter().map(String::as_str).collect();
    let cert = generate_self_signed().expect("a certificate");
    match args[..] {
        ["receive", delay] => receive(cert, Duration::from_millis(delay.parse().unwrap())).await,
        ["send", ip, folder, count, bytes] => {
            send(
                cert,
                ip,
                folder,
                count.parse().unwrap(),
                bytes.parse().unwrap(),
            )
            .await;
        }
        _ => panic!("see the top of main.rs for the usage"),
    }
}

async fn receive(cert: SelfSignedCert, delay: Duration) {
    let (event_tx, mut events) = mpsc::channel(64);
    let (_stop_server, stopped) = oneshot::channel();
    let _server = start_with_port(
        PORT,
        Some(TlsConfig {
            cert: cert.certificate_pem.clone(),
            private_key: cert.private_key_pem.clone(),
        }),
        ClientInfo {
            alias: ALIAS.into(),
            version: VERSION.into(),
            device_model: Some(ALIAS.into()),
            device_type: Some(DeviceType::Mobile),
            token: cert.fingerprint.clone(),
        },
        None,
        Some(ServerConfigV2 {
            pin: None,
            verify_checksums: true,
            event_tx,
        }),
        Default::default(),
        stopped,
    )
    .await
    .expect("the server");

    let (_stop_discovery, stopped) = oneshot::channel();
    let discovery = start(
        DiscoveryConfig {
            group: DEFAULT_MULTICAST_GROUP,
            group_v6: None,
            port: DEFAULT_PORT,
            interface_filter: Default::default(),
            device: MulticastDevice {
                alias: ALIAS.into(),
                version: VERSION.into(),
                device_model: Some(ALIAS.into()),
                device_type: Some(DeviceType::Mobile),
                fingerprint: cert.fingerprint.clone(),
                port: PORT,
                protocol: Https,
                download: false,
            },
            identity: DeviceIdentity {
                cert_pem: cert.certificate_pem,
                private_key_pem: cert.private_key_pem,
            },
            timeout: DEFAULT_DISCOVERY_TIMEOUT,
            event_tx: None,
        },
        stopped,
    )
    .await;
    discovery.announce().await;

    while let Some(event) = events.recv().await {
        match event {
            ServerEventV2::PrepareUpload {
                files, decision_tx, ..
            } => {
                tokio::spawn(async move {
                    sleep(delay).await;
                    let accepted = files.into_keys().collect();
                    let _ = decision_tx.send(PrepareUploadDecisionV2::Accept(accepted));
                });
            }
            ServerEventV2::FileUpload { target_tx, .. } => {
                let (binary_tx, mut chunks) = mpsc::channel(16);
                let (result_tx, result_rx) = oneshot::channel();
                let _ = target_tx.send(FileUploadTarget::Stream {
                    binary_tx,
                    result_rx,
                });
                tokio::spawn(async move {
                    while chunks.recv().await.is_some() {}
                    let _ = result_tx.send(Ok(()));
                });
            }
            _ => {}
        }
    }
}

async fn send(cert: SelfSignedCert, ip: &str, folder: &str, count: usize, bytes: usize) {
    let client = |pinned| {
        LsHttpClientV2::try_new(&cert.private_key_pem, &cert.certificate_pem, pinned, None)
            .expect("the client")
    };
    let info = client(None).info(Https, ip, DEFAULT_PORT).await;
    let client = client(Some(info.expect("Beam is there").fingerprint));

    let size = bytes / count;
    let files: HashMap<_, _> = (0..count)
        .map(|i| {
            let file = FileDto {
                id: i.to_string(),
                file_name: format!("{folder}/{}/IMG_{i}.HEIC", i / 100),
                size: size as u64,
                file_type: "image/heic".into(),
                sha256: None,
                preview: None,
                metadata: None,
            };
            (file.id.clone(), file)
        })
        .collect();
    let request = PrepareUploadRequestDtoV2 {
        info: RegisterDtoV2 {
            alias: ALIAS.into(),
            version: VERSION.into(),
            device_model: Some(ALIAS.into()),
            device_type: Some(DeviceType::Mobile),
            fingerprint: cert.fingerprint.clone(),
            port: PORT,
            protocol: Https,
            download: false,
        },
        files,
    };
    let cancel = CancellationToken::new;
    let answer = client
        .prepare_upload(Https, ip, DEFAULT_PORT, None, request, None, cancel())
        .await
        .expect("accepted");
    let session = answer.response.expect("a session");
    for (id, token) in &session.files {
        let chunks = (0..size.div_ceil(CHUNK))
            .map(move |i| Ok::<_, std::io::Error>(vec![0u8; CHUNK.min(size - i * CHUNK)]));
        let body = Body::wrap_stream(stream::iter(chunks));
        client
            .upload(
                Https,
                ip,
                DEFAULT_PORT,
                None,
                &session.session_id,
                id,
                token,
                body,
                cancel(),
            )
            .await
            .expect("uploaded");
    }
}
