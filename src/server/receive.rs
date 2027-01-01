// SPDX-License-Identifier: GPL-3.0-or-later

//! Receiving files and text (section 4 of the protocol).

use std::{
    collections::HashMap,
    io,
    net::{IpAddr, SocketAddr},
    path::PathBuf,
    sync::{Arc, Mutex, MutexGuard},
    time::{Duration, Instant},
};

use async_channel::Sender;
use axum::{
    Extension, Json, Router,
    body::{Body, BodyDataStream},
    extract::{ConnectInfo, DefaultBodyLimit, Query, State, rejection::JsonRejection},
    http::StatusCode,
    response::{IntoResponse, Response},
    routing::post,
};
use axum_server::tls::TlsInfo;
use futures_util::StreamExt;
use serde::Deserialize;
use sha2::{Digest, Sha256};
use tokio::{
    io::{AsyncWriteExt, BufWriter},
    sync::{Semaphore, oneshot, watch},
    task, time,
};
use tokio_util::sync::CancellationToken;
use uuid::Uuid;

use super::{
    files::{self, Destination, Partial, common_folder},
    is_genuine,
};
use crate::{
    client::Client,
    event::{Device, Event, Problem, Request, Update},
    memory,
    pace::Pace,
    protocol::{FileInfo, PrepareUploadRequest, PrepareUploadResponse, hex},
};

/// How long the user has to answer before the request gets rejected.
const REPLY_TIMEOUT: Duration = Duration::from_secs(60);
/// A sender that is silent for this long is gone.
const IDLE_TIMEOUT: Duration = Duration::from_secs(30);
/// How long canceling waits for the sender to know about it.
const CANCEL_TIMEOUT: Duration = Duration::from_millis(500);
/// How many times a file with a wrong checksum can be sent, as in the official app.
const MAX_ATTEMPTS: u8 = 3;
/// How long a sender has to stop sending a file that could not be saved.
const DRAIN_TIMEOUT: Duration = Duration::from_secs(5);
/// The list of files can be long. The same limit as in the official app.
const PREPARE_UPLOAD_LIMIT: usize = 64 * 1024 * 1024;
const WRITE_BUFFER: usize = 512 * 1024;
/// Texts come without asking, so this is how many can wait for the user.
const MAX_UNREAD_TEXTS: usize = 20;

type Error = (StatusCode, &'static str);

const REJECTED: Error = (StatusCode::FORBIDDEN, "Rejected");
/// What the protocol has for files that could not be saved.
const NOT_SAVED: Error = (
    StatusCode::INTERNAL_SERVER_ERROR,
    "Unknown error by receiver",
);

pub fn routes(events: Sender<Event>, folder: watch::Receiver<PathBuf>, client: Client) -> Router {
    Router::new()
        .route(
            "/api/localsend/v2/prepare-upload",
            post(prepare_upload).layer(DefaultBodyLimit::max(PREPARE_UPLOAD_LIMIT)),
        )
        .route("/api/localsend/v2/upload", post(upload))
        .route("/api/localsend/v2/cancel", post(cancel))
        .with_state(ReceiveState {
            events,
            folder,
            session: Arc::default(),
            unread_texts: Arc::new(Semaphore::new(MAX_UNREAD_TEXTS)),
            client,
        })
}

#[derive(Clone)]
struct ReceiveState {
    events: Sender<Event>,
    folder: watch::Receiver<PathBuf>,
    /// Only one at a time.
    session: Arc<Mutex<Option<Session>>>,
    /// Room for more texts.
    unread_texts: Arc<Semaphore>,
    /// Knows also what we are sending, as `/cancel` works in both directions.
    client: Client,
}

enum Session {
    /// Waiting for the user. `request` is closed as soon as the sender stops waiting.
    Pending {
        ip: IpAddr,
        request: oneshot::Sender<()>,
    },
    Active(Box<Incoming>),
}

struct Incoming {
    id: String,
    ip: IpAddr,
    /// Stays the same even if the user chooses another folder during the transfer.
    destination: Arc<Destination>,
    updates: Sender<Update>,
    /// Interrupts files that are being uploaded.
    stop: CancellationToken,
    /// Accepted files that are not being uploaded yet.
    waiting: HashMap<String, IncomingFile>,
    uploading: usize,
    saved: usize,
    problem: Option<Problem>,
    /// The last file saved.
    last: Option<PathBuf>,
    bytes: u64,
    received: u64,
    pace: Pace,
}

#[derive(Clone)]
struct IncomingFile {
    info: FileInfo,
    token: String,
    attempts: u8,
}

async fn prepare_upload(
    State(receiver): State<ReceiveState>,
    ConnectInfo(peer): ConnectInfo<SocketAddr>,
    Extension(tls): Extension<Arc<TlsInfo>>,
    request: Result<Json<PrepareUploadRequest>, JsonRejection>,
) -> Result<Response, Error> {
    let response = prepare(receiver, peer, tls, request).await;
    // The request can be up to 64 MiB, also from a device that is turned away. Of it, only what an
    // accepted transfer needs is still in use.
    memory::release();
    response
}

async fn prepare(
    receiver: ReceiveState,
    peer: SocketAddr,
    tls: Arc<TlsInfo>,
    request: Result<Json<PrepareUploadRequest>, JsonRejection>,
) -> Result<Response, Error> {
    let request = match request {
        Ok(Json(request)) if !request.files.is_empty() => request,
        _ => return Err((StatusCode::BAD_REQUEST, "Invalid body")),
    };
    log::debug!(
        "Received /prepare-upload from {} ({}), files: {}",
        request.info.alias,
        peer.ip(),
        request.files.len()
    );

    if !is_genuine(&tls, &request.info.fingerprint) {
        log::warn!("Rejected files from {}: wrong certificate", peer.ip());
        return Err(REJECTED);
    }

    // The text is already here, so there is nothing to accept.
    if let Some(text) = request.text() {
        let Ok(place) = receiver.unread_texts.clone().try_acquire_owned() else {
            log::warn!("Rejected a text from {}: too many are unread", peer.ip());
            return Err((StatusCode::TOO_MANY_REQUESTS, "Too many requests"));
        };
        receiver.report(Event::Text {
            sender: request.info.alias.clone(),
            text: text.to_owned(),
            place,
        });
        return Ok(StatusCode::NO_CONTENT.into_response());
    }

    let cancelled = receiver.reserve(peer.ip())?;
    let folder = receiver.folder.borrow().clone();
    if !files::can_save(&folder) {
        log::warn!("Rejected files from {}: no access to {folder:?}", peer.ip());
        let files = request.files.len();
        receiver.report(Event::NoAccess {
            files,
            folder,
            place: cancelled,
        });
        return Err(NOT_SAVED);
    }
    let device = Device {
        info: request.info,
        ip: peer.ip(),
        seen: Instant::now(),
    };
    let cancel = receiver.client.closing.child_token();
    let Some(updates) = receiver
        .ask(&device, &request.files, cancel.clone(), cancelled)
        .await
    else {
        log::debug!("Rejected files from {}", peer.ip());
        return Err(REJECTED);
    };
    let response = receiver.accept(peer.ip(), request.files, updates);
    let transfers = receiver.client.transfers.clone();
    transfers.spawn(receiver.watch(response.session_id.clone(), device, cancel));

    Ok(Json(response).into_response())
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct UploadQuery {
    session_id: String,
    file_id: String,
    token: String,
}

async fn upload(
    State(receiver): State<ReceiveState>,
    ConnectInfo(peer): ConnectInfo<SocketAddr>,
    Query(query): Query<UploadQuery>,
    body: Body,
) -> Result<(), Error> {
    let mut upload = receiver
        .start_upload(query, peer.ip())
        .ok_or((StatusCode::FORBIDDEN, "Invalid token or IP address"))?;

    let stop = upload.stop.clone();
    let mut body = body.into_data_stream();
    let saved = tokio::select! {
        saved = upload.save(&mut body) => saved,
        () = stop.cancelled() => Err(io::Error::other("cancelled")),
    };
    match saved {
        Ok(path) => {
            log::debug!("Saved {path:?}");
            Ok(())
        }
        Err(e) => {
            log::warn!("Could not receive {:?}: {e}", upload.file.info.file_name);
            // The sender may be still sending. If nobody read it, the connection would break before
            // the answer arrives. When Beam closes, that lasts only until the sender knows.
            let transfers = receiver.client.transfers.clone();
            tokio::spawn(time::timeout(DRAIN_TIMEOUT, async move {
                tokio::select! {
                    () = async { while let Some(Ok(_)) = body.next().await {} } => {}
                    () = transfers.wait() => {}
                }
            }));
            Err(match upload.outcome {
                UploadOutcome::WrongChecksum => (
                    StatusCode::UNPROCESSABLE_ENTITY,
                    "Checksum mismatch (sha256)",
                ),
                _ => NOT_SAVED,
            })
        }
    }
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct CancelQuery {
    session_id: Option<String>,
}

async fn cancel(
    State(receiver): State<ReceiveState>,
    ConnectInfo(peer): ConnectInfo<SocketAddr>,
    Query(query): Query<CancelQuery>,
) {
    log::debug!("Received /cancel from {}", peer.ip());
    let mut session = receiver.session();
    match &*session {
        // The sender does not know the session ID before we accept.
        Some(Session::Pending { ip, .. }) if *ip == peer.ip() && query.session_id.is_none() => {
            *session = None;
        }
        Some(Session::Active(transfer))
            if transfer.ip == peer.ip() && query.session_id.as_ref() == Some(&transfer.id) =>
        {
            receiver.end(&mut session);
        }
        _ => {
            if let Some(id) = &query.session_id {
                receiver.client.sessions.cancel(id, peer.ip());
            }
        }
    }
}

impl ReceiveState {
    fn session(&self) -> MutexGuard<'_, Option<Session>> {
        self.session.lock().unwrap()
    }

    /// Only one device at a time can ask and send. Gives what gets closed if the sender gives up.
    fn reserve(&self, ip: IpAddr) -> Result<oneshot::Receiver<()>, Error> {
        let mut session = self.session();
        let free = match &*session {
            None => true,
            Some(Session::Pending { request, .. }) => request.is_closed(),
            Some(Session::Active(_)) => false,
        };
        if !free {
            return Err((StatusCode::CONFLICT, "Blocked by another session"));
        }
        let (request, cancelled) = oneshot::channel();
        *session = Some(Session::Pending { ip, request });
        Ok(cancelled)
    }

    /// Asks the user. If they accept, gives where to report what happens with the files.
    async fn ask(
        &self,
        device: &Device,
        files: &HashMap<String, FileInfo>,
        cancel: CancellationToken,
        mut cancelled: oneshot::Receiver<()>,
    ) -> Option<Sender<Update>> {
        let mut names = files.values().map(|file| file.file_name.as_str());
        let folder = common_folder(names.clone());
        let name = (files.len() == 1)
            .then(|| names.next().and_then(files::file_name))
            .flatten();
        let (reply, answer) = oneshot::channel();
        let (updates, update_receiver) = async_channel::unbounded();
        self.report(Event::Request(Request {
            device: device.clone(),
            files: files.len(),
            name,
            folder,
            bytes: total(files),
            reply,
            cancel: cancel.clone(),
            updates: update_receiver,
        }));
        let accepted = tokio::select! {
            answer = time::timeout(REPLY_TIMEOUT, answer) => matches!(answer, Ok(Ok(true))),
            _ = &mut cancelled => false,
            () = cancel.cancelled() => false,
        };
        accepted.then_some(updates)
    }

    /// Starts the transfer. Each file gets a token, with which it can come.
    fn accept(
        &self,
        ip: IpAddr,
        files: HashMap<String, FileInfo>,
        updates: Sender<Update>,
    ) -> PrepareUploadResponse {
        let id = Uuid::new_v4().to_string();
        let bytes = total(&files);
        let folder = common_folder(files.values().map(|file| file.file_name.as_str()));
        let waiting: HashMap<_, _> = files
            .into_iter()
            .map(|(file_id, info)| {
                let file = IncomingFile {
                    info,
                    token: Uuid::new_v4().to_string(),
                    attempts: 0,
                };
                (file_id, file)
            })
            .collect();
        let response = PrepareUploadResponse {
            session_id: id.clone(),
            files: waiting
                .iter()
                .map(|(file_id, file)| (file_id.clone(), file.token.clone()))
                .collect(),
        };
        *self.session() = Some(Session::Active(Box::new(Incoming {
            id,
            ip,
            destination: Arc::new(Destination::new(self.folder.borrow().clone(), folder)),
            updates,
            stop: CancellationToken::new(),
            waiting,
            uploading: 0,
            saved: 0,
            problem: None,
            last: None,
            bytes,
            received: 0,
            pace: Pace::default(),
        })));
        response
    }

    fn report(&self, event: Event) {
        // The channel is unbounded, so this fails only when the window is gone.
        let _ = self.events.try_send(event);
    }

    /// Ends the active transfer and frees the session. Files that are still coming are dropped.
    fn end(&self, session: &mut Option<Session>) {
        if let Some(Session::Active(transfer)) = session.take() {
            transfer.stop.cancel();
            let _ = transfer.updates.try_send(Update::Done {
                saved: transfer.saved,
                folder: transfer.destination.path(),
                file: transfer.last.filter(|_| transfer.saved == 1),
                problem: transfer.problem,
            });
        }
    }

    /// Ends the transfer when the user cancels it. Also if the sender disappears between files, as
    /// it would block other ones.
    async fn watch(self, id: String, sender: Device, cancel: CancellationToken) {
        let mut previous = None;
        loop {
            tokio::select! {
                () = time::sleep(IDLE_TIMEOUT) => {}
                () = cancel.cancelled() => return self.cancel(id, sender).await,
            }
            let mut session = self.session();
            let Some(transfer) = active(&mut session, &id) else {
                return;
            };
            let current = Some((transfer.waiting.len(), transfer.received));
            if transfer.uploading == 0 && current == previous {
                log::warn!("The sender is gone");
                self.end(&mut session);
                return;
            }
            previous = current;
        }
    }

    async fn cancel(&self, id: String, sender: Device) {
        if active(&mut self.session(), &id).is_none() {
            return;
        }
        // The sender has to know first. Otherwise it would report an error, and not that we have
        // cancelled. One that is gone would keep the user waiting, so then it goes on by itself.
        let (client, session_id) = (self.client.clone(), id.clone());
        let telling = async move { client.cancel(&sender, &session_id).await };
        let telling = self.client.transfers.spawn(telling);
        let _ = time::timeout(CANCEL_TIMEOUT, telling).await;
        let mut session = self.session();
        if let Some(transfer) = active(&mut session, &id) {
            transfer.stop.cancel();
            // Otherwise the last of them ends the transfer.
            if transfer.uploading == 0 {
                self.end(&mut session);
            }
        }
    }

    /// Takes the file off the waiting list, so each token works only once.
    fn start_upload(&self, query: UploadQuery, ip: IpAddr) -> Option<Upload> {
        let mut session = self.session();
        let transfer = active(&mut session, &query.session_id)?;
        if transfer.stop.is_cancelled()
            || transfer.ip != ip
            || transfer.waiting.get(&query.file_id)?.token != query.token
        {
            return None;
        }
        let mut file = transfer.waiting.remove(&query.file_id)?;
        file.attempts += 1;
        transfer.uploading += 1;
        Some(Upload {
            receiver: self.clone(),
            session_id: query.session_id,
            file_id: query.file_id,
            file,
            destination: transfer.destination.clone(),
            stop: transfer.stop.clone(),
            partial: None,
            received: 0,
            outcome: UploadOutcome::Failed,
            saved_as: None,
            problem: None,
        })
    }
}

fn total(files: &HashMap<String, FileInfo>) -> u64 {
    files
        .values()
        .fold(0, |sum, file| sum.saturating_add(file.size))
}

fn active<'a>(session: &'a mut Option<Session>, id: &str) -> Option<&'a mut Incoming> {
    match session {
        Some(Session::Active(transfer)) if transfer.id == id => Some(transfer),
        _ => None,
    }
}

/// A file being received. Cleans up when dropped, as this can happen at any point if the sender
/// disconnects.
struct Upload {
    receiver: ReceiveState,
    session_id: String,
    file_id: String,
    file: IncomingFile,
    destination: Arc<Destination>,
    stop: CancellationToken,
    /// Until it is complete.
    partial: Option<Partial>,
    received: u64,
    outcome: UploadOutcome,
    saved_as: Option<PathBuf>,
    /// If the file could not be saved.
    problem: Option<Problem>,
}

#[derive(Clone, Copy, PartialEq)]
enum UploadOutcome {
    Saved,
    WrongChecksum,
    Failed,
}

impl Upload {
    /// Gives where it is.
    async fn save(&mut self, body: &mut BodyDataStream) -> io::Result<PathBuf> {
        let created = self.destination.create(&self.file.info.file_name);
        let (partial, file) = self.disk(created)?;
        self.partial = Some(partial);

        let mut file = BufWriter::with_capacity(WRITE_BUFFER, tokio::fs::File::from_std(file));
        let mut hasher = Sha256::new();
        while let Some(chunk) = time::timeout(IDLE_TIMEOUT, body.next()).await? {
            let chunk = chunk.map_err(io::Error::other)?;
            self.received += chunk.len() as u64;
            if self.received > self.file.info.size {
                return Err(io::Error::other("more data than announced"));
            }
            if self.file.info.sha256.is_some() {
                hasher.update(&chunk);
            }
            let written = file.write_all(&chunk).await;
            self.disk(written)?;
            self.report_progress(chunk.len() as u64);
        }
        let written = file.flush().await;
        self.disk(written)?;

        if self.received < self.file.info.size {
            return Err(io::Error::other("less data than announced"));
        }
        if let Some(expected) = &self.file.info.sha256 {
            let actual = hex(&hasher.finalize());
            if !actual.eq_ignore_ascii_case(expected) {
                self.outcome = UploadOutcome::WrongChecksum;
                return Err(io::Error::other("wrong checksum"));
            }
        }
        let file = file.into_inner().into_std().await;
        // The dates of the original, if the sender gives them. Without them it is still the file.
        let times = self.file.info.metadata.as_ref().and_then(files::times);
        if let Some(times) = times
            && let Err(e) = file.set_times(times)
        {
            log::warn!(
                "Could not set the dates of {:?}: {e}",
                self.file.info.file_name
            );
        }
        let closed = task::spawn_blocking(|| files::close(file)).await?;
        self.disk(closed)?;
        let partial = self.partial.as_ref().expect("created above");
        let finished = self.destination.finish(partial);
        let path = self.disk(finished)?;
        self.outcome = UploadOutcome::Saved;
        self.saved_as = Some(path.clone());
        Ok(path)
    }

    /// Remembers that it was the disk that has failed, and not the sender.
    fn disk<T>(&mut self, result: io::Result<T>) -> io::Result<T> {
        if let Err(e) = &result {
            self.problem = Some(match e.kind() {
                io::ErrorKind::StorageFull | io::ErrorKind::QuotaExceeded => Problem::NoSpace,
                _ => Problem::Folder(self.destination.root().to_owned()),
            });
        }
        result
    }

    fn report_progress(&self, bytes: u64) {
        let mut session = self.receiver.session();
        let Some(transfer) = active(&mut session, &self.session_id) else {
            return;
        };
        transfer.received += bytes;
        if transfer.pace.is_time() {
            let fraction = transfer.received as f64 / transfer.bytes.max(1) as f64;
            let _ = transfer.updates.try_send(Update::Progress(fraction));
        }
    }
}

impl Drop for Upload {
    fn drop(&mut self) {
        if self.outcome != UploadOutcome::Saved
            && let Some(partial) = &self.partial
            && let Err(e) = self.destination.remove(&partial.path)
        {
            log::warn!("Could not remove incomplete {:?}: {e}", partial.path);
        }

        let mut session = self.receiver.session();
        let Some(transfer) = active(&mut session, &self.session_id) else {
            return;
        };
        transfer.uploading -= 1;
        transfer.problem = transfer.problem.take().or(self.problem.take());
        match self.outcome {
            UploadOutcome::Saved => {
                transfer.saved += 1;
                transfer.last = self.saved_as.take();
            }
            UploadOutcome::WrongChecksum if self.file.attempts < MAX_ATTEMPTS => {
                transfer.received -= self.received;
                transfer
                    .waiting
                    .insert(self.file_id.clone(), self.file.clone());
            }
            _ => {}
        }
        let finished = transfer.waiting.is_empty() || transfer.stop.is_cancelled();
        if finished && transfer.uploading == 0 {
            self.receiver.end(&mut session);
        }
    }
}
