// SPDX-License-Identifier: GPL-3.0-or-later

//! Requests to other devices: introducing ourselves and sending files (section 4 of the protocol).

use std::{
    collections::HashMap,
    io,
    net::{IpAddr, SocketAddr},
    path::PathBuf,
    pin::pin,
    sync::{
        Arc, Mutex,
        atomic::{AtomicU64, Ordering},
    },
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};

use async_channel::Sender;
use futures_util::{StreamExt, future, stream};
use gtk::glib;
use reqwest::{
    Body, StatusCode,
    header::{CONTENT_LENGTH, CONTENT_TYPE},
};
use tokio::{io::AsyncReadExt, sync::watch};
use tokio_util::{io::ReaderStream, sync::CancellationToken, task::TaskTracker};
use uuid::Uuid;

use crate::{
    event::Device,
    pace::Pace,
    protocol::{
        DeviceInfo, FileInfo, FileMetadata, Identity, InfoResponse, MAX_TEXT_LEN,
        PrepareUploadRequest, PrepareUploadResponse,
    },
    tls,
};

/// Devices on the local network answer quickly or not at all.
const REGISTER_TIMEOUT: Duration = Duration::from_secs(2);
const CONNECT_TIMEOUT: Duration = Duration::from_secs(5);
/// A device that does not confirm receiving data for this long is gone.
const SILENCE_TIMEOUT: Duration = Duration::from_secs(30);
const READ_BUFFER: usize = 256 * 1024;

#[derive(Clone)]
pub struct Client {
    /// Changes with the name of this device.
    pub own: watch::Receiver<DeviceInfo>,
    pub identity: Arc<Identity>,
    pub sessions: Sessions,
    /// Every transfer has a child of it, as they all end when Beam closes.
    pub closing: CancellationToken,
    /// What has to end before that: telling other devices about it.
    pub transfers: TaskTracker,
}

#[derive(Debug, PartialEq)]
pub struct File {
    pub name: String,
    pub mime: String,
    pub content: Content,
}

#[derive(Debug, PartialEq)]
pub enum Content {
    Path(PathBuf),
    Text(String),
}

/// Result of a transfer. `accepted` can be less than what was offered.
#[derive(Debug)]
pub struct Sent {
    pub saved: usize,
    pub accepted: usize,
    /// What has happened to the first file that was not saved.
    pub problem: Option<Error>,
}

#[derive(Debug)]
pub enum Error {
    /// It is not the device that we know.
    WrongCertificate,
    /// It is this one.
    OwnAddress,
    Unreachable,
    Rejected,
    Busy,
    /// Also after too many wrong PINs.
    TooManyRequests,
    PinRequired,
    WrongPin,
    /// It could not save the file.
    NotSaved,
    Unexpected(StatusCode),
    CancelledByUs,
    CancelledByReceiver,
    /// Our file cannot be read.
    File {
        name: String,
        kind: io::ErrorKind,
    },
}

impl From<reqwest::Error> for Error {
    fn from(error: reqwest::Error) -> Self {
        log::debug!("Request failed: {error:?}");
        match find_tls_error(&error) {
            Some(rustls::Error::InvalidCertificate(_)) => Self::WrongCertificate,
            _ => Self::Unreachable,
        }
    }
}

fn find_tls_error<'a>(error: &'a (dyn std::error::Error + 'static)) -> Option<&'a rustls::Error> {
    if let Some(error) = error.downcast_ref() {
        return Some(error);
    }
    let cause = match error.downcast_ref::<io::Error>() {
        // Its `source` would skip the wrapped error.
        Some(error) => error.get_ref()? as &(dyn std::error::Error + 'static),
        None => error.source()?,
    };
    find_tls_error(cause)
}

/// Why our file could not be read, if that has ended the upload, and not the network.
fn find_read_error<'a>(error: &'a (dyn std::error::Error + 'static)) -> Option<&'a io::Error> {
    match error.downcast_ref::<reqwest::Error>() {
        Some(body) if body.is_body() => std::error::Error::source(body)?.downcast_ref(),
        _ => find_read_error(error.source()?),
    }
}

impl Client {
    /// Finds the device at `address`, when looking for devices in the network does not work.
    pub async fn find(&self, address: SocketAddr) -> Result<Device, Error> {
        let info: InfoResponse = self
            .connect(None)?
            .get(url(address, "info"))
            .timeout(CONNECT_TIMEOUT)
            .send()
            .await?
            .error_for_status()?
            .json()
            .await?;
        if info
            .fingerprint
            .eq_ignore_ascii_case(&self.own.borrow().fingerprint)
        {
            return Err(Error::OwnAddress);
        }
        let device = Device {
            info: info.at_port(address.port()),
            ip: address.ip(),
            seen: Instant::now(),
        };
        // So far, it has only said who it is. This proves it.
        self.register(&device).await?;
        Ok(device)
    }

    /// Tells `device` about us. Success also proves that its fingerprint is genuine.
    pub async fn register(&self, device: &Device) -> Result<(), Error> {
        let own = self.own.borrow().clone();
        let response = self
            .connect(Some(device))?
            .post(url(device.address(), "register"))
            .timeout(REGISTER_TIMEOUT)
            .json(&own)
            .send()
            .await?;
        match response.status() {
            StatusCode::OK => Ok(()),
            status => Err(Error::Unexpected(status)),
        }
    }

    /// Offers files and sends the accepted ones. `progress` goes from 0 to 1, and starts when the
    /// receiver accepts them. `pin` is for a receiver that requires one.
    pub async fn send(
        self,
        device: Device,
        files: Arc<[File]>,
        progress: Sender<f64>,
        cancel: CancellationToken,
        pin: Option<String>,
    ) -> Result<Sent, Error> {
        let offer = Offer::new(&files).await?;
        let http = self.connect(Some(&device))?;

        let info = self.own.borrow().clone();
        let mut request = http.post(url(device.address(), "prepare-upload"));
        if let Some(pin) = &pin {
            request = request.query(&[("pin", pin)]);
        }
        let request = request
            .json(&PrepareUploadRequest {
                info,
                files: offer.infos.clone(),
            })
            .send();
        let response = tokio::select! {
            biased;
            response = request => response?,
            // The receiver notices the closed connection. It has not given us a session to cancel.
            () = cancel.cancelled() => return Err(Error::CancelledByUs),
        };
        let session: PrepareUploadResponse = match response.status() {
            StatusCode::OK => response.json().await?,
            // The receiver has read the text from the request.
            StatusCode::NO_CONTENT if offer.is_text() => {
                return Ok(Sent {
                    saved: 1,
                    accepted: 1,
                    problem: None,
                });
            }
            StatusCode::NO_CONTENT | StatusCode::FORBIDDEN => return Err(Error::Rejected),
            StatusCode::UNAUTHORIZED if pin.is_some() => return Err(Error::WrongPin),
            StatusCode::UNAUTHORIZED => return Err(Error::PinRequired),
            StatusCode::CONFLICT => return Err(Error::Busy),
            StatusCode::TOO_MANY_REQUESTS => return Err(Error::TooManyRequests),
            StatusCode::INTERNAL_SERVER_ERROR => return Err(Error::NotSaved),
            status => return Err(Error::Unexpected(status)),
        };
        if session.files.is_empty() {
            return Err(Error::Rejected);
        }

        let id = &session.session_id;
        let receiver_cancel = self.sessions.add(id, device.ip);
        // Lives until the receiver knows that we have cancelled. Otherwise it could notice the closed
        // connection first, and take it for an error.
        let mut upload = pin!(upload(&http, &device, &session, &offer, progress, &cancel));
        let result = tokio::select! {
            biased;
            sent = &mut upload => Ok(sent),
            () = cancel.cancelled() => Err(Error::CancelledByUs),
            () = receiver_cancel.cancelled() => Err(Error::CancelledByReceiver),
        };
        self.sessions.remove(id, device.ip);

        let finished = matches!(&result, Ok(sent) if sent.saved == sent.accepted);
        if !finished && !receiver_cancel.is_cancelled() {
            // Otherwise the receiver would wait for the remaining files.
            self.cancel(&device, id).await;
        }
        result
    }

    /// Tells the other side of a transfer that we have interrupted it.
    pub async fn cancel(&self, device: &Device, session_id: &str) {
        let request = async {
            let response = self
                .connect(Some(device))?
                .post(url(device.address(), "cancel"))
                .query(&[("sessionId", session_id)])
                .timeout(CONNECT_TIMEOUT)
                .send()
                .await?;
            Ok::<_, Error>(response.status())
        };
        let name = &device.info.alias;
        match request.await {
            Ok(status) if status.is_success() => log::info!("{name:?} knows that we have canceled"),
            Ok(status) => log::warn!("{name:?} has not accepted the cancel: {status}"),
            Err(e) => log::warn!("Could not cancel: {e:?}"),
        }
    }

    /// The client works only with this device, as it checks the certificate.
    fn connect(&self, device: Option<&Device>) -> Result<reqwest::Client, Error> {
        let fingerprint = device.map(|device| device.info.fingerprint.as_str());
        let tls = tls::client_config(&self.identity, fingerprint).map_err(|e| {
            log::error!("Our certificate does not work: {e}");
            Error::Unreachable
        })?;
        Ok(reqwest::Client::builder()
            .tls_backend_preconfigured(tls)
            .no_proxy()
            .redirect(reqwest::redirect::Policy::none())
            .connect_timeout(CONNECT_TIMEOUT)
            .tcp_user_timeout(SILENCE_TIMEOUT)
            .build()?)
    }
}

fn url(address: SocketAddr, path: &str) -> String {
    format!("https://{address}/api/localsend/v2/{path}")
}

/// What we offer to the receiver, by file ID.
struct Offer<'a> {
    infos: HashMap<String, FileInfo>,
    /// In the order chosen by the user.
    contents: Vec<(String, &'a Content)>,
}

impl<'a> Offer<'a> {
    async fn new(files: &'a [File]) -> Result<Self, Error> {
        let mut infos = HashMap::new();
        let mut contents = Vec::new();
        for file in files {
            let id = Uuid::new_v4().to_string();
            let (size, preview, metadata) = match &file.content {
                Content::Path(path) => {
                    let metadata = tokio::fs::metadata(path).await;
                    let metadata = metadata.map_err(|e| unreadable(&file.name, &e))?;
                    (metadata.len(), None, dates(&metadata))
                }
                // The receiver shows a short text without downloading anything.
                Content::Text(text) => (
                    text.len() as u64,
                    (text.len() <= MAX_TEXT_LEN).then(|| text.clone()),
                    None,
                ),
            };
            let info = FileInfo {
                id: id.clone(),
                file_name: file.name.clone(),
                size,
                file_type: file.mime.clone(),
                sha256: None,
                preview,
                metadata,
            };
            infos.insert(id.clone(), info);
            contents.push((id, &file.content));
        }
        Ok(Self { infos, contents })
    }

    fn is_text(&self) -> bool {
        self.infos.values().all(|info| info.preview.is_some())
    }
}

async fn upload(
    http: &reqwest::Client,
    device: &Device,
    session: &PrepareUploadResponse,
    offer: &Offer<'_>,
    progress: Sender<f64>,
    cancel: &CancellationToken,
) -> Sent {
    let accepted: Vec<_> = offer
        .contents
        .iter()
        .filter_map(|(id, content)| Some((&offer.infos[id], *content, session.files.get(id)?)))
        .collect();
    let progress = Arc::new(Progress {
        sent: AtomicU64::new(0),
        total: accepted.iter().map(|(info, ..)| info.size).sum(),
        pace: Pace::default(),
        fraction: progress,
    });
    progress.report(0.0);

    let mut saved = 0;
    let mut problem = None;
    for (info, content, token) in &accepted {
        let request = async {
            let body = body(content, info, progress.clone(), cancel.clone()).await?;
            let response = http
                .post(url(device.address(), "upload"))
                .query(&[
                    ("sessionId", &session.session_id),
                    ("fileId", &info.id),
                    ("token", token),
                ])
                .header(CONTENT_TYPE, &info.file_type)
                .header(CONTENT_LENGTH, info.size)
                .body(body)
                .send()
                .await
                .map_err(|e| match find_read_error(&e) {
                    Some(cause) => unreadable(&info.file_name, cause),
                    None => e.into(),
                })?;
            match response.status() {
                StatusCode::OK => Ok(()),
                StatusCode::INTERNAL_SERVER_ERROR => Err(Error::NotSaved),
                status => Err(Error::Unexpected(status)),
            }
        };
        match request.await {
            Ok(()) => {
                log::debug!("Sent {:?}", info.file_name);
                saved += 1;
            }
            Err(e) => {
                log::warn!("Could not send {:?}: {e:?}", info.file_name);
                // Trying the other files would only take more time.
                let is_gone = matches!(e, Error::Unreachable | Error::WrongCertificate);
                problem.get_or_insert(e);
                if is_gone {
                    break;
                }
            }
        }
    }
    Sent {
        saved,
        accepted: accepted.len(),
        problem,
    }
}

/// When the file was changed and read last, so that its copy keeps it.
fn dates(metadata: &std::fs::Metadata) -> Option<FileMetadata> {
    let modified = metadata.modified().ok().and_then(rfc3339);
    let accessed = metadata.accessed().ok().and_then(rfc3339);
    (modified.is_some() || accessed.is_some()).then_some(FileMetadata { modified, accessed })
}

/// As the official app writes it: in UTC, to the nanosecond, without the zeros at the end, like
/// "2021-06-01T10:20:30.123456789Z". Nothing before 1970.
fn rfc3339(time: SystemTime) -> Option<String> {
    let since = time.duration_since(UNIX_EPOCH).ok()?;
    let seconds = glib::DateTime::from_unix_utc(since.as_secs().try_into().ok()?).ok()?;
    let seconds = seconds.format("%Y-%m-%dT%H:%M:%S").ok()?;
    let fraction = match since.subsec_nanos() {
        0 => String::new(),
        nanos => format!(".{nanos:09}").trim_end_matches('0').to_owned(),
    };
    Some(format!("{seconds}{fraction}Z"))
}

fn unreadable(name: &str, error: &io::Error) -> Error {
    Error::File {
        name: name.to_owned(),
        kind: error.kind(),
    }
}

async fn body(
    content: &Content,
    info: &FileInfo,
    progress: Arc<Progress>,
    cancel: CancellationToken,
) -> Result<Body, Error> {
    let path = match content {
        Content::Path(path) => path,
        Content::Text(text) => {
            progress.add(info.size);
            return Ok(text.clone().into());
        }
    };
    let file = tokio::fs::File::open(path).await;
    let file = file.map_err(|e| unreadable(&info.file_name, &e))?;
    // The file may have grown since we announced its size.
    let chunks = ReaderStream::with_capacity(file.take(info.size), READ_BUFFER)
        .inspect(move |chunk| {
            if let Ok(chunk) = chunk {
                progress.add(chunk.len() as u64);
            }
        })
        // A canceled upload stops, but the connection stays open, so that the receiver learns
        // about the cancel before it notices a broken upload. The network is free for it then.
        // A file that ends early still ends the upload.
        .take_until(cancel.clone().cancelled_owned())
        .chain(
            stream::once(async move {
                if cancel.is_cancelled() {
                    future::pending::<()>().await;
                }
                None
            })
            .filter_map(future::ready),
        );
    Ok(Body::wrap_stream(chunks))
}

struct Progress {
    sent: AtomicU64,
    total: u64,
    pace: Pace,
    fraction: Sender<f64>,
}

impl Progress {
    fn add(&self, bytes: u64) {
        let sent = self.sent.fetch_add(bytes, Ordering::Relaxed) + bytes;
        self.report(sent as f64 / self.total.max(1) as f64);
    }

    fn report(&self, fraction: f64) {
        if !self.pace.is_time() {
            return;
        }
        // The channel is unbounded, so this fails only when the window is gone.
        let _ = self.fraction.try_send(fraction);
    }
}

/// Transfers that a receiver can cancel with `POST /cancel` to our server. Each receiver chooses the
/// ID of its session, so two of them may choose the same one.
#[derive(Clone, Default)]
pub struct Sessions(Arc<Mutex<HashMap<(IpAddr, String), CancellationToken>>>);

impl Sessions {
    fn add(&self, id: &str, receiver: IpAddr) -> CancellationToken {
        let cancel = CancellationToken::new();
        self.0
            .lock()
            .unwrap()
            .insert((receiver, id.to_owned()), cancel.clone());
        cancel
    }

    fn remove(&self, id: &str, receiver: IpAddr) {
        self.0.lock().unwrap().remove(&(receiver, id.to_owned()));
    }

    pub fn cancel(&self, id: &str, ip: IpAddr) {
        if let Some(cancel) = self.0.lock().unwrap().get(&(ip, id.to_owned())) {
            cancel.cancel();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn text_file(len: usize) -> [File; 1] {
        [File {
            name: "a.txt".into(),
            mime: "text/plain".into(),
            content: Content::Text("a".repeat(len)),
        }]
    }

    #[test]
    fn dates_as_the_official_app_writes_them() {
        let at = |seconds: u64, nanos: u32| UNIX_EPOCH + Duration::new(seconds, nanos);
        let cases = [
            (
                at(1_622_542_830, 123_456_789),
                "2021-06-01T10:20:30.123456789Z",
            ),
            (at(1_622_542_830, 500_000_000), "2021-06-01T10:20:30.5Z"),
            (at(1_622_542_830, 0), "2021-06-01T10:20:30Z"),
            (at(0, 1_000), "1970-01-01T00:00:00.000001Z"),
        ];
        for (time, text) in cases {
            assert_eq!(rfc3339(time).as_deref(), Some(text));
        }
        assert_eq!(rfc3339(UNIX_EPOCH - Duration::from_secs(1)), None);
    }

    #[tokio::test]
    async fn long_text_is_sent_as_a_file() {
        let files = text_file(MAX_TEXT_LEN);
        let short = Offer::new(&files).await.unwrap();
        assert!(short.is_text());

        let files = text_file(MAX_TEXT_LEN + 1);
        let long = Offer::new(&files).await.unwrap();
        assert!(!long.is_text());
        assert_eq!(
            long.infos.values().next().unwrap().size,
            MAX_TEXT_LEN as u64 + 1
        );
    }
}
