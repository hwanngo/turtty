use std::sync::{
    Arc,
    atomic::{AtomicUsize, Ordering},
};
use std::time::Duration;

use protocol::TermSize;
use pty_process::{OwnedReadPty, OwnedWritePty, Pty, Size};
use tokio::{
    io::{AsyncReadExt, AsyncWriteExt},
    process::Child,
    sync::{Semaphore, mpsc, oneshot},
    time::timeout,
};

use crate::backend::{AttachCommand, HERDR_ENVIRONMENT};

const READ_CHUNK: usize = 8 * 1024;
/// Input waiting for a program that is not reading, per attachment.
const MAX_QUEUED_INPUT: usize = 1024 * 1024;
/// How long input waits for a client that starts without printing anything.
const STARTUP: Duration = Duration::from_secs(1);

#[derive(Debug)]
pub enum PtyEvent {
    Output { epoch: String, bytes: Vec<u8> },
    Exited { epoch: String },
}

enum Command {
    Input(Vec<u8>),
    Resize(TermSize),
}

/// One attached client process. Dropping it ends the client, never the session behind it.
pub struct PtyClient {
    pid: u32,
    commands: mpsc::UnboundedSender<Command>,
    queued: Arc<AtomicUsize>,
    /// Bytes the reader may still produce. The engine returns credit as output is acknowledged.
    credit: Arc<Semaphore>,
    reader: tokio::task::JoinHandle<()>,
}

#[derive(Debug, PartialEq, Eq)]
pub struct InputOverflow;

impl PtyClient {
    pub fn spawn(
        attach: &AttachCommand,
        size: TermSize,
        epoch: String,
        buffer: usize,
        events: mpsc::Sender<PtyEvent>,
    ) -> Result<Self, pty_process::Error> {
        let (pty, child) = open(attach, size)?;
        let pid = child.id().unwrap_or_default();
        let (read, write) = pty.into_split();
        let (commands, command_rx) = mpsc::unbounded_channel();
        let queued = Arc::new(AtomicUsize::new(0));
        let credit = Arc::new(Semaphore::new(buffer.max(READ_CHUNK)));
        let (ready, started) = oneshot::channel();
        tokio::spawn(write_loop(write, command_rx, queued.clone(), started));
        let reader = tokio::spawn(read_loop(read, child, credit.clone(), epoch, events, ready));
        Ok(Self { pid, commands, queued, credit, reader })
    }

    pub fn pid(&self) -> u32 {
        self.pid
    }

    pub fn input(&self, bytes: Vec<u8>) -> Result<(), InputOverflow> {
        if self.queued.load(Ordering::Relaxed) + bytes.len() > MAX_QUEUED_INPUT {
            return Err(InputOverflow);
        }
        self.queued.fetch_add(bytes.len(), Ordering::Relaxed);
        // A closed channel means the client has exited, which the reader reports.
        let _ = self.commands.send(Command::Input(bytes));
        Ok(())
    }

    pub fn resize(&self, size: TermSize) {
        let _ = self.commands.send(Command::Resize(size));
    }

    pub fn return_credit(&self, bytes: usize) {
        self.credit.add_permits(bytes);
    }
}

impl Drop for PtyClient {
    fn drop(&mut self) {
        // Drops the child (killing the client) and the read half; the write half follows when
        // `commands` closes.
        self.reader.abort();
    }
}

fn open(attach: &AttachCommand, size: TermSize) -> Result<(Pty, Child), pty_process::Error> {
    let (pty, pts) = pty_process::open()?;
    pty.resize(to_size(size))?;
    let mut command = pty_process::Command::new(&attach.program)
        .args(&attach.args)
        .env("TERM", "xterm-256color")
        .env("COLORTERM", "truecolor")
        .kill_on_drop(true);
    for name in ["TMUX", "TMUX_PANE"].into_iter().chain(HERDR_ENVIRONMENT) {
        command = command.env_remove(name);
    }
    let child = command.spawn(pts)?;
    Ok((pty, child))
}

/// A client whose output nobody reads, for programs that insist on a terminal to start.
pub struct Background(tokio::task::JoinHandle<()>);

impl Background {
    pub fn spawn(attach: &AttachCommand) -> Result<Self, pty_process::Error> {
        let (mut pty, child) = open(attach, TermSize { cols: 120, rows: 40 })?;
        Ok(Self(tokio::spawn(async move {
            let _child = child;
            let _ = tokio::io::copy(&mut pty, &mut tokio::io::sink()).await;
            // Keep the terminal open until dropped, even if the program closed its side.
            std::future::pending::<()>().await;
        })))
    }
}

impl Drop for Background {
    fn drop(&mut self) {
        self.0.abort();
    }
}

fn to_size(size: TermSize) -> Size {
    let size = size.clamped();
    Size::new(size.rows, size.cols)
}

async fn read_loop(
    mut pty: OwnedReadPty,
    mut child: Child,
    credit: Arc<Semaphore>,
    epoch: String,
    events: mpsc::Sender<PtyEvent>,
    ready: oneshot::Sender<()>,
) {
    let mut ready = Some(ready);
    let mut buffer = vec![0; READ_CHUNK];
    loop {
        let Ok(permit) = credit.acquire_many(READ_CHUNK as u32).await else { break };
        permit.forget();
        // Linux reports EIO, macOS end of file, once the client side has closed.
        let read = match pty.read(&mut buffer).await {
            Ok(0) | Err(_) => break,
            Ok(read) => read,
        };
        if let Some(ready) = ready.take() {
            let _ = ready.send(());
        }
        credit.add_permits(READ_CHUNK - read);
        let event = PtyEvent::Output { epoch: epoch.clone(), bytes: buffer[..read].to_vec() };
        if events.send(event).await.is_err() {
            return;
        }
    }
    let _ = child.kill().await;
    let _ = events.send(PtyEvent::Exited { epoch }).await;
}

async fn write_loop(
    mut pty: OwnedWritePty,
    mut commands: mpsc::UnboundedReceiver<Command>,
    queued: Arc<AtomicUsize>,
    started: oneshot::Receiver<()>,
) {
    // tmux discards what was typed before it has set up its terminal, which its first output follows.
    let _ = timeout(STARTUP, started).await;
    let mut pending: Vec<u8> = Vec::new();
    loop {
        tokio::select! {
            command = commands.recv() => match command {
                Some(Command::Input(bytes)) => pending.extend(bytes),
                Some(Command::Resize(size)) => {
                    if let Err(error) = pty.resize(to_size(size)) {
                        tracing::debug!(%error, "resize failed");
                    }
                }
                None => return,
            },
            written = pty.write(&pending), if !pending.is_empty() => match written {
                Ok(written) => {
                    pending.drain(..written);
                    queued.fetch_sub(written, Ordering::Relaxed);
                }
                Err(_) => return,
            },
        }
    }
}
