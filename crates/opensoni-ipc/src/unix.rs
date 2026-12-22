//! The socket itself: where it lives, who may use it, the server and the client.

use std::io::{ErrorKind, Write};
use std::os::unix::fs::{DirBuilderExt, MetadataExt, PermissionsExt};
use std::path::{Path, PathBuf};
use std::sync::Arc;

use tokio::io::{AsyncBufRead, AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader};
use tokio::net::UnixStream;
use tokio::net::unix::{OwnedReadHalf, OwnedWriteHalf};
use tokio::sync::{Semaphore, mpsc, oneshot, watch};

use crate::{
    Command, Error, MAX_MESSAGE, Outcome, Reply, Request, Status, decode_reply, decode_request,
    encode,
};

/// Connections served at once. More wait to be accepted.
const MAX_CONNECTIONS: usize = 16;

/// How much input to discard after an oversized message, and for how long.
const DRAIN_LIMIT: u64 = 1 << 20;
const DRAIN_TIME: std::time::Duration = std::time::Duration::from_secs(1);

/// `$XDG_RUNTIME_DIR/opensoni/app.sock`, or `None` without a runtime directory.
pub fn socket_path() -> Option<PathBuf> {
    let runtime = std::env::var_os("XDG_RUNTIME_DIR").map(PathBuf::from)?;
    Some(runtime.join("opensoni").join("app.sock"))
}

/// Creates the socket's directory, owner-only, or checks the existing one.
pub fn prepare_dir(dir: &Path) -> Result<(), Error> {
    match std::fs::DirBuilder::new().mode(0o700).create(dir) {
        Ok(()) => {}
        Err(error) if error.kind() == ErrorKind::AlreadyExists => {}
        Err(error) => return Err(error.into()),
    }
    check_dir(dir)
}

/// The directory must be a real directory that only the current user can use.
pub fn check_dir(dir: &Path) -> Result<(), Error> {
    let metadata = std::fs::symlink_metadata(dir)?;
    let refuse = |why: &str| {
        Err(Error::Insecure(format!(
            "refusing {}: {why}",
            dir.display()
        )))
    };
    if !metadata.is_dir() {
        return refuse("not a directory");
    }
    if metadata.uid() != rustix::process::getuid().as_raw() {
        return refuse("owned by another user");
    }
    if metadata.permissions().mode() & 0o077 != 0 {
        return refuse("other users have access (expected mode 0700)");
    }
    Ok(())
}

pub enum Claim {
    /// This process is the app. Serve the listener with [`spawn`].
    First(std::os::unix::net::UnixListener),
    /// Another app is running and was asked to show its window.
    Other,
}

/// Becomes the session's app, or hands over to the one already running.
pub fn claim(path: &Path) -> Result<Claim, Error> {
    if let Some(dir) = path.parent() {
        prepare_dir(dir)?;
    }
    // Two tries: a lost race to bind means another app just started.
    for _ in 0..2 {
        if ask_to_show(path).is_ok() {
            return Ok(Claim::Other);
        }
        // Nobody answered, so any socket file left behind is stale.
        match std::fs::remove_file(path) {
            Ok(()) => {}
            Err(error) if error.kind() == ErrorKind::NotFound => {}
            Err(error) => return Err(error.into()),
        }
        match std::os::unix::net::UnixListener::bind(path) {
            Ok(listener) => {
                std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o600))?;
                return Ok(Claim::First(listener));
            }
            Err(error) if error.kind() == ErrorKind::AddrInUse => continue,
            Err(error) => return Err(error.into()),
        }
    }
    Err(Error::Io(std::io::Error::new(
        ErrorKind::AddrInUse,
        "another app keeps taking the socket",
    )))
}

fn ask_to_show(path: &Path) -> Result<(), Error> {
    let mut stream = std::os::unix::net::UnixStream::connect(path)?;
    stream.write_all(&encode(&Request::Show)?)?;
    Ok(())
}

/// A command from a client, for the app to run on the headphones.
pub struct CommandRequest {
    pub device: Option<String>,
    pub command: Command,
    pub reply: oneshot::Sender<Result<Outcome, String>>,
}

/// How the server reaches the rest of the app.
#[derive(Clone)]
pub struct Handles {
    pub shows: mpsc::UnboundedSender<()>,
    pub status: watch::Receiver<Status>,
    pub commands: mpsc::Sender<CommandRequest>,
}

/// Serves the socket on its own thread until the process exits.
pub fn spawn(listener: std::os::unix::net::UnixListener, handles: Handles) -> std::io::Result<()> {
    listener.set_nonblocking(true)?;
    std::thread::Builder::new()
        .name("opensoni-api".into())
        .spawn(move || {
            let runtime = match tokio::runtime::Builder::new_current_thread()
                .enable_all()
                .build()
            {
                Ok(runtime) => runtime,
                Err(error) => {
                    eprintln!("OpenSoni: socket API unavailable: {error}");
                    return;
                }
            };
            runtime.block_on(async move {
                match tokio::net::UnixListener::from_std(listener) {
                    Ok(listener) => serve(listener, handles).await,
                    Err(error) => eprintln!("OpenSoni: socket API unavailable: {error}"),
                }
            });
        })?;
    Ok(())
}

/// Accepts clients until the listener fails.
pub async fn serve(listener: tokio::net::UnixListener, handles: Handles) {
    let slots = Arc::new(Semaphore::new(MAX_CONNECTIONS));
    let uid = rustix::process::getuid().as_raw();
    loop {
        let Ok(permit) = slots.clone().acquire_owned().await else {
            return;
        };
        let stream = match listener.accept().await {
            Ok((stream, _)) => stream,
            Err(error) if error.kind() == ErrorKind::ConnectionAborted => continue,
            Err(_) => return,
        };
        // The directory is owner-only already; this also covers a moved socket.
        if !stream.peer_cred().is_ok_and(|peer| peer.uid() == uid) {
            continue;
        }
        let handles = handles.clone();
        tokio::spawn(async move {
            let _ = connection(stream, handles).await;
            drop(permit);
        });
    }
}

async fn connection(stream: UnixStream, handles: Handles) -> Result<(), Error> {
    let (read, mut write) = stream.into_split();
    let mut reader = BufReader::new(read);
    loop {
        let line = match read_line(&mut reader).await {
            Ok(Some(line)) => line,
            Ok(None) => return Ok(()),
            Err(Error::TooLong) => {
                // The rest of the line can't be trusted, so hang up after saying why.
                send(&mut write, &error_reply(Error::TooLong)).await?;
                write.shutdown().await?;
                // Closing with unread input would reset the connection before the
                // client reads the reply, so discard a bounded amount first.
                let mut rest = (&mut reader).take(DRAIN_LIMIT);
                let mut sink = tokio::io::sink();
                let _ =
                    tokio::time::timeout(DRAIN_TIME, tokio::io::copy(&mut rest, &mut sink)).await;
                return Err(Error::TooLong);
            }
            Err(error) => return Err(error),
        };
        let request = match decode_request(&line) {
            Ok(request) => request,
            Err(error) => {
                send(&mut write, &error_reply(error)).await?;
                continue;
            }
        };
        match request {
            Request::Show => {
                let _ = handles.shows.send(());
                send(&mut write, &Reply::Shown).await?;
            }
            Request::Status => {
                let status = Box::new(handles.status.borrow().clone());
                send(&mut write, &Reply::Status { status }).await?;
            }
            Request::Watch => return watch(&mut reader, &mut write, handles.status).await,
            Request::Command { device, command } => {
                let (reply, result) = oneshot::channel();
                let request = CommandRequest {
                    device,
                    command,
                    reply,
                };
                let reply = match handles.commands.send(request).await {
                    Ok(()) => match result.await {
                        Ok(Ok(outcome)) => Reply::Done { outcome },
                        Ok(Err(message)) => Reply::Error { message },
                        Err(_) => error_reply(Error::Closed),
                    },
                    Err(_) => Reply::Error {
                        message: "the app is shutting down".into(),
                    },
                };
                send(&mut write, &reply).await?;
            }
        }
    }
}

/// Sends the status now and after every change, until the client hangs up.
async fn watch(
    reader: &mut BufReader<OwnedReadHalf>,
    write: &mut OwnedWriteHalf,
    mut status: watch::Receiver<Status>,
) -> Result<(), Error> {
    loop {
        let current = Box::new(status.borrow_and_update().clone());
        send(write, &Reply::Status { status: current }).await?;
        tokio::select! {
            changed = status.changed() => {
                if changed.is_err() {
                    return Ok(());
                }
            }
            // Anything the client sends now is ignored; end of input ends the watch.
            line = read_line(reader) => {
                if !matches!(line, Ok(Some(_))) {
                    return Ok(());
                }
            }
        }
    }
}

fn error_reply(error: Error) -> Reply {
    Reply::Error {
        message: error.to_string(),
    }
}

async fn send(write: &mut OwnedWriteHalf, reply: &Reply) -> Result<(), Error> {
    write.write_all(&encode(reply)?).await?;
    Ok(())
}

/// Reads one line of at most [`MAX_MESSAGE`] bytes. `None` at end of input.
pub async fn read_line(reader: &mut (impl AsyncBufRead + Unpin)) -> Result<Option<String>, Error> {
    let mut buffer = Vec::new();
    let limit = u64::try_from(MAX_MESSAGE).unwrap_or(u64::MAX);
    let read = reader.take(limit).read_until(b'\n', &mut buffer).await?;
    if read == 0 {
        return Ok(None);
    }
    if buffer.last() != Some(&b'\n') && buffer.len() >= MAX_MESSAGE {
        return Err(Error::TooLong);
    }
    let line =
        String::from_utf8(buffer).map_err(|_| Error::App("message isn't valid UTF-8".into()))?;
    Ok(Some(line))
}

/// A connection to the running app.
pub struct Client {
    reader: BufReader<OwnedReadHalf>,
    writer: OwnedWriteHalf,
}

impl Client {
    /// Connects to the app at the default path. `None` when no app is running.
    pub async fn connect_default() -> Result<Option<Self>, Error> {
        match socket_path() {
            Some(path) => Self::connect(&path).await,
            None => Ok(None),
        }
    }

    /// `None` when no app listens at `path`.
    pub async fn connect(path: &Path) -> Result<Option<Self>, Error> {
        if let Some(dir) = path.parent() {
            match check_dir(dir) {
                Ok(()) => {}
                Err(Error::Io(error)) if error.kind() == ErrorKind::NotFound => return Ok(None),
                Err(error) => return Err(error),
            }
        }
        let stream = match UnixStream::connect(path).await {
            Ok(stream) => stream,
            Err(error)
                if matches!(
                    error.kind(),
                    ErrorKind::NotFound | ErrorKind::ConnectionRefused
                ) =>
            {
                return Ok(None);
            }
            Err(error) => return Err(error.into()),
        };
        let (read, writer) = stream.into_split();
        Ok(Some(Self {
            reader: BufReader::new(read),
            writer,
        }))
    }

    pub async fn request(&mut self, request: &Request) -> Result<Reply, Error> {
        self.writer.write_all(&encode(request)?).await?;
        self.reply().await
    }

    async fn reply(&mut self) -> Result<Reply, Error> {
        let line = read_line(&mut self.reader).await?.ok_or(Error::Closed)?;
        decode_reply(&line)
    }

    pub async fn status(&mut self) -> Result<Status, Error> {
        match self.request(&Request::Status).await? {
            Reply::Status { status } => Ok(*status),
            Reply::Error { message } => Err(Error::App(message)),
            _ => Err(Error::Unexpected),
        }
    }

    pub async fn command(
        &mut self,
        device: Option<String>,
        command: Command,
    ) -> Result<Outcome, Error> {
        match self.request(&Request::Command { device, command }).await? {
            Reply::Done { outcome } => Ok(outcome),
            Reply::Error { message } => Err(Error::App(message)),
            _ => Err(Error::Unexpected),
        }
    }

    pub async fn show(&mut self) -> Result<(), Error> {
        match self.request(&Request::Show).await? {
            Reply::Shown => Ok(()),
            Reply::Error { message } => Err(Error::App(message)),
            _ => Err(Error::Unexpected),
        }
    }

    /// Subscribes to status changes. The first [`Watch::next`] is the current status.
    pub async fn watch(mut self) -> Result<Watch, Error> {
        self.writer.write_all(&encode(&Request::Watch)?).await?;
        Ok(Watch { client: self })
    }
}

pub struct Watch {
    client: Client,
}

impl Watch {
    /// The next status, or `None` when the app goes away.
    pub async fn next(&mut self) -> Result<Option<Status>, Error> {
        match self.client.reply().await {
            Ok(Reply::Status { status }) => Ok(Some(*status)),
            Ok(Reply::Error { message }) => Err(Error::App(message)),
            Ok(_) => Err(Error::Unexpected),
            Err(Error::Closed) => Ok(None),
            Err(error) => Err(error),
        }
    }
}
