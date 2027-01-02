// SPDX-License-Identifier: GPL-3.0-or-later

//! The server and the client of Beam talk to each other on this computer: over the loopback
//! interface, on ports chosen by the system and without looking for devices, so that nothing else
//! on the network sees them.

use std::{
    collections::HashMap,
    fs::{self, FileTimes, Permissions},
    io::{self, Read, Write},
    net::{Ipv4Addr, TcpListener, TcpStream},
    os::unix::fs::PermissionsExt,
    path::{Path, PathBuf},
    sync::Arc,
    time::{Duration, Instant, UNIX_EPOCH},
};

use async_channel::Receiver;
use futures_util::{StreamExt, stream};
use reqwest::{Body, StatusCode};
use tokio::{sync::watch, task::JoinHandle, time};
use tokio_util::{sync::CancellationToken, task::TaskTracker};

use super::HEADER_TIMEOUT;
use crate::{
    client::{Client, Content, Error, File, Sent, Sessions},
    event::{Device, Event, Request, Update},
    protocol::{
        DeviceInfo, DeviceType, FileInfo, FileMetadata, Identity, MAX_TEXT_LEN,
        PrepareUploadRequest, PrepareUploadResponse, Scheme,
    },
    tls,
};

/// Long enough for a slow computer, short enough for a test that hangs.
const WAIT: Duration = Duration::from_secs(20);
/// Long enough to be still on its way when it is cancelled.
const BIG: u64 = 128 * 1024 * 1024;

/// A device with a folder of its own, for its certificate, its files and what it receives.
struct Side {
    dir: PathBuf,
    own: watch::Sender<DeviceInfo>,
    client: Client,
}

impl Side {
    fn new(alias: &str) -> Self {
        let dir = std::env::temp_dir().join(format!("beam-test-{}", uuid::Uuid::new_v4()));
        let (identity, saved) = Identity::load_or_create(&dir.join("config"), |_| true);
        saved.unwrap();
        let (own, own_receiver) = watch::channel(DeviceInfo {
            alias: alias.into(),
            version: "2.1".into(),
            device_model: None,
            device_type: Some(DeviceType::Desktop),
            fingerprint: identity.fingerprint.clone(),
            port: 0,
            protocol: Scheme::Https,
            download: false,
        });
        let client = Client {
            own: own_receiver,
            identity: Arc::new(identity),
            sessions: Sessions::default(),
            closing: CancellationToken::new(),
            transfers: TaskTracker::new(),
        };
        Self { dir, own, client }
    }

    /// Starts its server. The events are what the window would get.
    fn serve(&self) -> Receiver<Event> {
        let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).unwrap();
        listener.set_nonblocking(true).unwrap();
        let port = listener.local_addr().unwrap().port();
        self.own.send_modify(|own| own.port = port);
        let (events, receiver) = async_channel::unbounded();
        let (folder_sender, folder) = watch::channel(self.received());
        let client = self.client.clone();
        tokio::spawn(async move {
            let _folder_sender = folder_sender;
            super::run(listener, &client, folder, events).await.unwrap();
        });
        receiver
    }

    fn device(&self) -> Device {
        Device {
            info: self.own.borrow().clone(),
            ip: Ipv4Addr::LOCALHOST.into(),
            seen: Instant::now(),
        }
    }

    fn received(&self) -> PathBuf {
        self.dir.join("received")
    }

    /// The files it has received, with the folders they are in.
    fn received_files(&self) -> Vec<String> {
        fn visit(root: &Path, folder: &Path, found: &mut Vec<String>) {
            let Ok(entries) = fs::read_dir(folder) else {
                return;
            };
            for path in entries.map(|entry| entry.unwrap().path()) {
                if path.is_dir() {
                    visit(root, &path, found);
                } else {
                    found.push(path.strip_prefix(root).unwrap().to_string_lossy().into());
                }
            }
        }
        let mut found = Vec::new();
        visit(&self.received(), &self.received(), &mut found);
        found.sort();
        found
    }

    /// A file of `len` bytes to send. A big one takes no space, as it has only zeros.
    fn file(&self, name: &str, len: u64) -> PathBuf {
        let path = self.dir.join(name);
        if len < 1024 * 1024 {
            let content: Vec<u8> = (0..len).map(|i| (i % 251) as u8).collect();
            fs::write(&path, content).unwrap();
        } else {
            fs::File::create(&path).unwrap().set_len(len).unwrap();
        }
        path
    }

    /// Sends files to `to` in the background. Also gives what it reports as the progress.
    fn send(
        &self,
        to: Device,
        paths: &[PathBuf],
        cancel: CancellationToken,
    ) -> (JoinHandle<Result<Sent, Error>>, Receiver<f64>) {
        let files: Arc<[File]> = paths
            .iter()
            .map(|path| File {
                name: path.file_name().unwrap().to_string_lossy().into(),
                mime: "application/octet-stream".into(),
                content: Content::Path(path.clone()),
            })
            .collect();
        let (progress, fractions) = async_channel::unbounded();
        let sending = self.client.clone().send(to, files, progress, cancel, None);
        (tokio::spawn(sending), fractions)
    }
}

impl Drop for Side {
    fn drop(&mut self) {
        self.client.closing.cancel();
        let _ = fs::remove_dir_all(&self.dir);
    }
}

/// The next request to receive files, as the window would get it.
async fn request(events: &Receiver<Event>) -> Request {
    loop {
        if let Event::Request(request) = time::timeout(WAIT, events.recv()).await.unwrap().unwrap()
        {
            return request;
        }
    }
}

/// Accepts the request. Gives what the window would get about the transfer.
fn accept(request: Request) -> (Receiver<Update>, CancellationToken) {
    let watching = (request.updates.clone(), request.cancel.clone());
    request.reply.send(true).unwrap();
    watching
}

/// How the transfer has ended for the receiver: the number of files saved, and whether it was
/// the fault of this computer.
async fn done(updates: &Receiver<Update>) -> (usize, bool) {
    loop {
        match time::timeout(WAIT, updates.recv()).await.unwrap().unwrap() {
            Update::Done { saved, problem, .. } => return (saved, problem.is_some()),
            Update::Progress(_) => {}
        }
    }
}

/// Where the only file of the transfer has been saved.
async fn saved_file(updates: &Receiver<Update>) -> Option<PathBuf> {
    loop {
        match time::timeout(WAIT, updates.recv()).await.unwrap().unwrap() {
            Update::Done { file, .. } => return file,
            Update::Progress(_) => {}
        }
    }
}

async fn finished<T>(task: JoinHandle<T>) -> T {
    time::timeout(WAIT, task).await.unwrap().unwrap()
}

/// A client that sends whatever a test wants, as another app could.
fn raw_client(sender: &Side, to: &Device) -> reqwest::Client {
    let tls = tls::client_config(&sender.client.identity, Some(&to.info.fingerprint)).unwrap();
    reqwest::Client::builder()
        .tls_backend_preconfigured(tls)
        .no_proxy()
        .build()
        .unwrap()
}

fn url(to: &Device, path: &str) -> String {
    format!("https://127.0.0.1:{}/api/localsend/v2/{path}", to.info.port)
}

/// A file of 3 bytes, with the ID "1".
fn three_bytes(name: &str) -> FileInfo {
    FileInfo {
        id: "1".into(),
        file_name: name.into(),
        size: 3,
        file_type: "application/octet-stream".into(),
        sha256: None,
        preview: None,
        metadata: None,
    }
}

/// Offers the file, which the receiver accepts. Gives the session and what the window would get.
async fn offer(
    http: &reqwest::Client,
    sender: &Side,
    to: &Device,
    events: &Receiver<Event>,
    info: FileInfo,
) -> (PrepareUploadResponse, Receiver<Update>, CancellationToken) {
    let offer = PrepareUploadRequest {
        info: sender.device().info,
        files: HashMap::from([("1".to_owned(), info)]),
    };
    let preparing = tokio::spawn(http.post(url(to, "prepare-upload")).json(&offer).send());
    let (updates, cancel) = accept(request(events).await);
    let session = finished(preparing).await.unwrap().json().await.unwrap();
    (session, updates, cancel)
}

/// Sends a text the way the official app does. Gives the answer of the receiver.
async fn send_text(http: &reqwest::Client, sender: &Side, to: &Device, text: String) -> StatusCode {
    let mut info = three_bytes("a.txt");
    info.size = text.len() as u64;
    info.file_type = "text/plain".into();
    info.preview = Some(text);
    let offer = PrepareUploadRequest {
        info: sender.device().info,
        files: HashMap::from([("1".to_owned(), info)]),
    };
    let request = http.post(url(to, "prepare-upload")).json(&offer);
    request.send().await.unwrap().status()
}

#[tokio::test]
async fn texts_are_refused_while_too_many_are_unread() {
    let (sender, receiver) = (Side::new("Sender"), Side::new("Receiver"));
    let events = receiver.serve();
    let to = receiver.device();
    let http = raw_client(&sender, &to);
    let send = async || send_text(&http, &sender, &to, "hello".into()).await;

    let mut unread = Vec::new();
    for _ in 0..20 {
        assert_eq!(send().await, StatusCode::NO_CONTENT);
        unread.push(events.recv().await.unwrap());
    }
    assert_eq!(send().await, StatusCode::TOO_MANY_REQUESTS);
    assert!(events.is_empty());
    // Files still come.
    let (_, updates, _) = offer(&http, &sender, &to, &events, three_bytes("a.bin")).await;
    drop(updates);

    // One has been read, so there is room for one more.
    unread.pop();
    assert_eq!(send().await, StatusCode::NO_CONTENT);
    unread.push(events.recv().await.unwrap());
    assert_eq!(send().await, StatusCode::TOO_MANY_REQUESTS);
}

#[tokio::test]
async fn a_text_that_is_too_long_needs_consent_like_a_file() {
    let (sender, receiver) = (Side::new("Sender"), Side::new("Receiver"));
    let events = receiver.serve();
    let to = receiver.device();
    let http = raw_client(&sender, &to);

    let decline = async { request(&events).await.reply.send(false).unwrap() };
    let text = "a".repeat(MAX_TEXT_LEN + 1);
    let (status, ()) = tokio::join!(send_text(&http, &sender, &to, text), decline);
    assert_eq!(status, StatusCode::FORBIDDEN);
    assert!(events.is_empty());
}

/// For what happens a moment after the transfer has ended.
async fn until(check: impl Fn() -> bool) {
    let waiting = async {
        while !check() {
            time::sleep(Duration::from_millis(20)).await;
        }
    };
    time::timeout(WAIT, waiting).await.unwrap();
}

#[tokio::test]
async fn a_file_arrives_whole() {
    let (sender, receiver) = (Side::new("Sender"), Side::new("Receiver"));
    let events = receiver.serve();
    let path = sender.file("photo.jpg", 300_000);
    let (sending, _) = sender.send(
        receiver.device(),
        std::slice::from_ref(&path),
        CancellationToken::new(),
    );

    let request = request(&events).await;
    assert_eq!(request.device.info.alias, "Sender");
    assert_eq!((request.files, request.bytes), (1, 300_000));
    assert_eq!(request.name.as_deref(), Some("photo.jpg"));
    let (updates, _) = accept(request);

    let sent = finished(sending).await.unwrap();
    assert_eq!((sent.saved, sent.accepted), (1, 1));
    let saved = receiver.received().join("photo.jpg");
    assert_eq!(saved_file(&updates).await, Some(saved));
    assert_eq!(receiver.received_files(), ["photo.jpg"]);
    let arrived = fs::read(receiver.received().join("photo.jpg")).unwrap();
    assert!(arrived == fs::read(&path).unwrap());
}

#[tokio::test]
async fn nothing_goes_to_a_device_with_another_certificate() {
    let (sender, receiver, other) = (
        Side::new("Sender"),
        Side::new("Receiver"),
        Side::new("Other"),
    );
    let events = receiver.serve();
    let mut device = receiver.device();
    device.info.fingerprint = other.device().info.fingerprint;

    let file = sender.file("a.txt", 10);
    let (sending, _) = sender.send(device, &[file], CancellationToken::new());
    assert!(matches!(
        finished(sending).await,
        Err(Error::WrongCertificate)
    ));
    assert!(events.is_empty());
    assert!(receiver.received_files().is_empty());
}

#[tokio::test]
async fn a_device_is_found_by_its_address() {
    let (sender, receiver) = (Side::new("Sender"), Side::new("Receiver"));
    let events = receiver.serve();
    let address = receiver.device().address();

    let found = sender.client.find(address).await.unwrap();
    assert_eq!(found.info, receiver.device().info);
    // The other device learns about this one too.
    assert!(
        matches!(events.recv().await, Ok(Event::Found(device)) if device.info.alias == "Sender")
    );
    // Beam does not find itself.
    let own = receiver.client.find(address).await;
    assert!(matches!(own, Err(Error::OwnAddress)));
}

#[tokio::test]
async fn a_device_with_a_huge_name_is_not_kept() {
    let (sender, receiver) = (Side::new("Sender"), Side::new("Receiver"));
    let events = receiver.serve();
    let to = receiver.device();
    let client = raw_client(&sender, &to);
    let register = async |alias: String| {
        let info = DeviceInfo {
            alias,
            ..sender.own.borrow().clone()
        };
        let request = client.post(url(&to, "register")).json(&info);
        request.send().await.unwrap().status()
    };
    assert_eq!(
        register("a".repeat(1_000_000)).await,
        StatusCode::PAYLOAD_TOO_LARGE
    );
    assert!(events.is_empty());
    assert_eq!(register("Sender".into()).await, StatusCode::OK);
    assert!(matches!(events.try_recv(), Ok(Event::Found(_))));
}

#[tokio::test]
async fn a_device_that_lies_who_it_is_is_not_found() {
    let (sender, receiver, other) = (
        Side::new("Sender"),
        Side::new("Receiver"),
        Side::new("Other"),
    );
    let events = receiver.serve();
    receiver
        .own
        .send_modify(|own| own.fingerprint = other.device().info.fingerprint);

    let found = sender.client.find(receiver.device().address()).await;
    assert!(matches!(found, Err(Error::WrongCertificate)));
    assert!(events.is_empty());
}

#[tokio::test]
async fn a_sender_with_another_certificate_is_turned_away() {
    let (sender, receiver, other) = (
        Side::new("Sender"),
        Side::new("Receiver"),
        Side::new("Other"),
    );
    sender
        .own
        .send_modify(|own| own.fingerprint = other.device().info.fingerprint);
    let events = receiver.serve();

    let file = sender.file("a.txt", 10);
    let (sending, _) = sender.send(receiver.device(), &[file], CancellationToken::new());
    assert!(matches!(finished(sending).await, Err(Error::Rejected)));
    // The window does not even ask.
    assert!(events.is_empty());
}

#[tokio::test]
async fn a_file_shorter_than_announced_is_not_kept() {
    let (sender, receiver) = (Side::new("Sender"), Side::new("Receiver"));
    let events = receiver.serve();
    let path = sender.file("film.mov", 900_000);
    let (sending, _) = sender.send(
        receiver.device(),
        std::slice::from_ref(&path),
        CancellationToken::new(),
    );

    let request = request(&events).await;
    // The file shrinks after it has been offered.
    let file = fs::OpenOptions::new().write(true).open(&path).unwrap();
    file.set_len(1000).unwrap();
    let (updates, _) = accept(request);

    let sent = finished(sending).await.unwrap();
    assert_eq!(sent.saved, 0);
    assert!(sent.problem.is_some());
    // It is not the fault of the receiver.
    assert_eq!(done(&updates).await, (0, false));
    assert!(receiver.received_files().is_empty());
}

#[tokio::test]
async fn the_sender_knows_that_a_file_could_not_be_saved() {
    let (sender, receiver) = (Side::new("Sender"), Side::new("Receiver"));
    let events = receiver.serve();
    // There cannot be a folder with this name, so the answer comes while the file is being sent.
    fs::write(receiver.received(), "").unwrap();
    let path = sender.file("film.mov", BIG);
    for _ in 0..20 {
        let (sending, _) = sender.send(
            receiver.device(),
            std::slice::from_ref(&path),
            CancellationToken::new(),
        );
        let (updates, _) = accept(request(&events).await);

        let sent = finished(sending).await.unwrap();
        assert!(matches!(sent.problem, Some(Error::NotSaved)));
        assert_eq!(done(&updates).await, (0, true));
    }
}

#[tokio::test]
async fn a_file_that_cannot_be_read_does_not_stop_the_others() {
    let (sender, receiver) = (Side::new("Sender"), Side::new("Receiver"));
    let events = receiver.serve();
    // A folder can be opened like a file, but not read, like a file on a disk that is gone.
    let broken = sender.dir.join("film.mov");
    fs::create_dir(&broken).unwrap();
    // An empty one may have the size 0, so there would be nothing to read.
    fs::write(broken.join("a"), "").unwrap();
    let whole = sender.file("photo.jpg", 1000);
    let (sending, _) = sender.send(
        receiver.device(),
        &[broken, whole],
        CancellationToken::new(),
    );
    accept(request(&events).await);

    let sent = finished(sending).await.unwrap();
    assert_eq!(sent.saved, 1);
    assert!(
        matches!(&sent.problem, Some(Error::File { name, .. }) if name == "film.mov"),
        "{:?}",
        sent.problem
    );
    assert_eq!(receiver.received_files(), ["photo.jpg"]);
}

#[tokio::test]
async fn files_are_turned_away_without_access_to_the_folder() {
    let (sender, receiver) = (Side::new("Sender"), Side::new("Receiver"));
    let events = receiver.serve();
    let folder = receiver.received();
    fs::create_dir(&folder).unwrap();
    let path = sender.file("film.mov", 1000);
    let send = || {
        let paths = std::slice::from_ref(&path);
        sender
            .send(receiver.device(), paths, CancellationToken::new())
            .0
    };

    fs::set_permissions(&folder, Permissions::from_mode(0o555)).unwrap();
    // The sender knows why, and can try again.
    for _ in 0..2 {
        assert!(matches!(finished(send()).await, Err(Error::NotSaved)));
        // The window does not ask, and says where the files could not go.
        let event = events.try_recv().unwrap();
        // Until then there is no place for the next request, so they do not pile up.
        assert!(matches!(finished(send()).await, Err(Error::Busy)));
        let Event::NoAccess {
            files: 1, folder, ..
        } = event
        else {
            panic!("not about the folder");
        };
        assert_eq!(folder, receiver.received());
    }
    assert!(events.is_empty());

    fs::set_permissions(&folder, Permissions::from_mode(0o755)).unwrap();
    let sending = send();
    accept(request(&events).await);
    assert_eq!(finished(sending).await.unwrap().saved, 1);
    assert_eq!(receiver.received_files(), ["film.mov"]);
}

#[tokio::test]
async fn a_file_needs_its_own_token() {
    let (sender, receiver) = (Side::new("Sender"), Side::new("Receiver"));
    let events = receiver.serve();
    let to = receiver.device();
    let http = raw_client(&sender, &to);
    let (session, updates, _) = offer(&http, &sender, &to, &events, three_bytes("a.bin")).await;

    let upload = async |session: &str, token: &str| {
        let query = [("sessionId", session), ("fileId", "1"), ("token", token)];
        let response = http
            .post(url(&to, "upload"))
            .query(&query)
            .body("abc")
            .send();
        response.await.unwrap().status()
    };
    let (id, token) = (session.session_id.as_str(), session.files["1"].as_str());
    assert_eq!(upload(id, "wrong").await, StatusCode::FORBIDDEN);
    assert_eq!(upload("other", token).await, StatusCode::FORBIDDEN);
    assert!(receiver.received_files().is_empty());
    assert_eq!(upload(id, token).await, StatusCode::OK);
    // Each token works once.
    assert_eq!(upload(id, token).await, StatusCode::FORBIDDEN);
    assert_eq!(done(&updates).await, (1, false));
    assert_eq!(receiver.received_files(), ["a.bin"]);
}

#[tokio::test]
async fn a_file_keeps_its_dates() {
    let (sender, receiver) = (Side::new("Sender"), Side::new("Receiver"));
    let events = receiver.serve();
    let to = receiver.device();
    let http = raw_client(&sender, &to);
    let mut info = three_bytes("photo.jpg");
    info.metadata = Some(FileMetadata {
        modified: Some("2021-06-01T10:20:30.123Z".into()),
        accessed: Some("2022-01-02T03:04:05Z".into()),
    });
    let (session, updates, _) = offer(&http, &sender, &to, &events, info).await;

    let token = session.files["1"].as_str();
    let query = [
        ("sessionId", session.session_id.as_str()),
        ("fileId", "1"),
        ("token", token),
    ];
    let response = http
        .post(url(&to, "upload"))
        .query(&query)
        .body("abc")
        .send();
    assert_eq!(response.await.unwrap().status(), StatusCode::OK);
    assert_eq!(done(&updates).await, (1, false));

    let file = fs::metadata(receiver.received().join("photo.jpg")).unwrap();
    let modified = UNIX_EPOCH + Duration::from_millis(1_622_542_830_123);
    assert_eq!(file.modified().unwrap(), modified);
    assert_eq!(
        file.accessed().unwrap(),
        UNIX_EPOCH + Duration::from_secs(1_641_092_645)
    );
}

#[tokio::test]
async fn sent_files_keep_their_dates() {
    let (sender, receiver) = (Side::new("Sender"), Side::new("Receiver"));
    let events = receiver.serve();
    let modified = UNIX_EPOCH + Duration::new(1_622_542_830, 123_456_000);
    let accessed = UNIX_EPOCH + Duration::from_secs(1_641_092_645);
    // A folder, as Beam sends it: files with the folders in their names.
    let names = ["Album/a.jpg", "Album/sub/b.txt"];
    let files: Arc<[File]> = names
        .iter()
        .map(|name| {
            let path = sender.file(&name.replace('/', "-"), 100);
            let times = FileTimes::new()
                .set_modified(modified)
                .set_accessed(accessed);
            let file = fs::File::options().write(true).open(&path).unwrap();
            file.set_times(times).unwrap();
            File {
                name: (*name).into(),
                mime: "application/octet-stream".into(),
                content: Content::Path(path),
            }
        })
        .collect();
    let (progress, _fractions) = async_channel::unbounded();
    let sending = sender.client.clone().send(
        receiver.device(),
        files,
        progress,
        CancellationToken::new(),
        None,
    );
    let sending = tokio::spawn(sending);

    let (updates, _) = accept(request(&events).await);
    assert_eq!(finished(sending).await.unwrap().saved, 2);
    assert_eq!(done(&updates).await, (2, false));
    for name in names {
        let copy = fs::metadata(receiver.received().join(name)).unwrap();
        assert_eq!(copy.modified().unwrap(), modified, "{name}");
        assert_eq!(copy.accessed().unwrap(), accessed, "{name}");
    }
}

#[tokio::test]
async fn a_file_cancelled_by_the_sender_is_removed() {
    let (sender, receiver) = (Side::new("Sender"), Side::new("Receiver"));
    let events = receiver.serve();
    let path = sender.file("film.mov", BIG);
    let cancel = CancellationToken::new();
    let (sending, progress) = sender.send(receiver.device(), &[path], cancel.clone());

    let (updates, _) = accept(request(&events).await);
    // As soon as it has started.
    time::timeout(WAIT, progress.recv()).await.unwrap().unwrap();
    cancel.cancel();

    assert!(matches!(finished(sending).await, Err(Error::CancelledByUs)));
    assert_eq!(done(&updates).await, (0, false));
    until(|| receiver.received_files().is_empty()).await;
}

#[tokio::test]
async fn a_file_cancelled_by_the_receiver_is_removed() {
    let (sender, receiver) = (Side::new("Sender"), Side::new("Receiver"));
    // The receiver tells the sender about it.
    let _ = sender.serve();
    let events = receiver.serve();
    let path = sender.file("film.mov", BIG);
    let (sending, _) = sender.send(receiver.device(), &[path], CancellationToken::new());

    let (updates, cancel) = accept(request(&events).await);
    // Some of it has arrived, under another name until it is complete.
    match time::timeout(WAIT, updates.recv()).await.unwrap().unwrap() {
        Update::Progress(_) => assert_eq!(receiver.received_files(), ["film.mov.part"]),
        Update::Done { .. } => panic!("the transfer has ended before it was cancelled"),
    }
    cancel.cancel();

    assert!(matches!(
        finished(sending).await,
        Err(Error::CancelledByReceiver)
    ));
    assert_eq!(done(&updates).await, (0, false));
    until(|| receiver.received_files().is_empty()).await;
}

#[tokio::test]
async fn cancelling_does_not_wait_for_a_sender_that_is_gone() {
    let (sender, receiver) = (Side::new("Sender"), Side::new("Receiver"));
    // It never answers.
    let silent = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).unwrap();
    let port = silent.local_addr().unwrap().port();
    sender.own.send_modify(|own| own.port = port);
    let events = receiver.serve();
    let to = receiver.device();
    let http = raw_client(&sender, &to);

    let (_, updates, cancel) = offer(&http, &sender, &to, &events, three_bytes("a.bin")).await;
    cancel.cancel();

    let ended = time::timeout(Duration::from_secs(2), done(&updates)).await;
    assert_eq!(ended.expect("it waits for the sender"), (0, false));
}

#[tokio::test]
async fn closing_does_not_wait_for_a_sender_that_does_not_stop() {
    let (sender, receiver) = (Side::new("Sender"), Side::new("Receiver"));
    // The receiver tells the sender about it.
    let _ = sender.serve();
    let events = receiver.serve();
    let to = receiver.device();
    let http = raw_client(&sender, &to);
    let mut info = three_bytes("film.mov");
    info.size = BIG;
    let (session, updates, _) = offer(&http, &sender, &to, &events, info).await;
    let endless = stream::repeat(()).then(async |()| {
        time::sleep(Duration::from_millis(10)).await;
        Ok::<_, io::Error>(vec![0; 1024])
    });
    let query = [
        ("sessionId", session.session_id.as_str()),
        ("fileId", "1"),
        ("token", session.files["1"].as_str()),
    ];
    let upload = http
        .post(url(&to, "upload"))
        .query(&query)
        .body(Body::wrap_stream(endless));
    tokio::spawn(upload.send());
    time::timeout(WAIT, updates.recv()).await.unwrap().unwrap();

    receiver.client.transfers.close();
    receiver.client.closing.cancel();

    // The server has the other end of the events for as long as it runs.
    let ended = async { while events.recv().await.is_ok() {} };
    time::timeout(Duration::from_secs(2), ended)
        .await
        .expect("it waits for the sender");
    assert_eq!(done(&updates).await, (0, false));
    assert!(receiver.received_files().is_empty());
}

/// Sends the same files to several devices at once, as the window does.
#[tokio::test]
async fn devices_do_not_wait_for_each_other_or_stop_each_other() {
    let sender = Side::new("Sender");
    // The receiver that cancels tells the sender about it.
    let _ = sender.serve();
    let paths = [sender.file("film.mov", BIG), sender.file("a.txt", 10)];
    let receivers = ["Accepts", "Declines", "Cancels", "Waits"].map(Side::new);
    let events = receivers.each_ref().map(Side::serve);
    let sending = receivers.each_ref().map(|receiver| {
        let cancel = CancellationToken::new();
        sender.send(receiver.device(), &paths, cancel).0
    });
    let [accepts, declines, cancels, waits] = sending;
    let [first, second, third, fourth] = events;

    // Nobody has answered on this one until the others have ended.
    let waiting = request(&fourth).await;
    let (updates, _) = accept(request(&first).await);
    request(&second).await.reply.send(false).unwrap();
    let (updates_of_third, cancel) = accept(request(&third).await);
    // Before the files start to come, the sender may not know the session yet.
    time::timeout(WAIT, updates_of_third.recv())
        .await
        .unwrap()
        .unwrap();
    cancel.cancel();

    assert!(matches!(finished(declines).await, Err(Error::Rejected)));
    let ended = finished(cancels).await;
    assert!(
        matches!(ended, Err(Error::CancelledByReceiver)),
        "{ended:?}"
    );
    assert_eq!(finished(accepts).await.unwrap().saved, 2);
    assert_eq!(done(&updates).await, (2, false));
    assert!(!waits.is_finished());
    accept(waiting);
    assert_eq!(finished(waits).await.unwrap().saved, 2);
}

/// Longer than a silent connection can stay open.
const SILENT_FOR: Duration = HEADER_TIMEOUT.saturating_mul(3);

/// A device that connects, sends `start` and then nothing more. Gives how long the receiver keeps
/// the connection open, at most `SILENT_FOR`.
fn silent_connection(sender: &Side, to: &Device, start: &'static [u8]) -> JoinHandle<Duration> {
    let tls = tls::client_config(&sender.client.identity, Some(&to.info.fingerprint)).unwrap();
    let port = to.info.port;
    tokio::task::spawn_blocking(move || {
        let mut socket = TcpStream::connect((Ipv4Addr::LOCALHOST, port)).unwrap();
        socket.set_read_timeout(Some(SILENT_FOR)).unwrap();
        let mut connection =
            rustls::ClientConnection::new(Arc::new(tls), "localhost".try_into().unwrap()).unwrap();
        while connection.is_handshaking() {
            connection.complete_io(&mut socket).unwrap();
        }
        let mut stream = rustls::Stream::new(&mut connection, &mut socket);
        stream.write_all(start).unwrap();
        stream.flush().unwrap();
        let opened = Instant::now();
        // An answer to `start`, if it is a whole request, and then the end, with or without
        // the farewell of TLS.
        let _ = stream.read_to_end(&mut Vec::new());
        opened.elapsed()
    })
}

#[tokio::test]
async fn a_silent_device_is_disconnected() {
    let (sender, receiver) = (Side::new("Sender"), Side::new("Receiver"));
    let _events = receiver.serve();
    let to = receiver.device();
    let silent = [
        &b""[..],
        // After a request.
        b"GET /api/localsend/v2/info HTTP/1.1\r\nHost: localhost\r\n\r\n",
        // In the middle of one.
        b"POST /api/localsend/v2/prepare-upload HTTP/1.1\r\nHost: loc",
        // In the middle of its body.
        b"POST /api/localsend/v2/prepare-upload HTTP/1.1\r\nHost: localhost\r\n\
            Content-Type: application/json\r\nContent-Length: 1000\r\n\r\n{",
        b"POST /api/localsend/v2/register HTTP/1.1\r\nHost: localhost\r\n\
            Content-Type: application/json\r\nContent-Length: 1000\r\n\r\n{",
        // HTTP/2.
        b"PRI * HTTP/2.0\r\n\r\nSM\r\n\r\n",
    ]
    .map(|start| silent_connection(&sender, &to, start));

    // Meanwhile, others are answered.
    let client = raw_client(&sender, &to);
    let info = client.get(url(&to, "info")).send().await.unwrap();
    assert_eq!(info.status(), StatusCode::OK);

    for connection in silent {
        let open = finished(connection).await;
        assert!(open < SILENT_FOR, "still open after {open:?}");
    }
    // And after them too, on a new connection.
    let info = raw_client(&sender, &to)
        .get(url(&to, "info"))
        .send()
        .await
        .unwrap();
    assert_eq!(info.status(), StatusCode::OK);
}
