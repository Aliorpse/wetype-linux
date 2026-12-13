//! Single-threaded blocking `AF_UNIX` IPC server.
//!
//! Serves one client connection at a time over `std::os::windows::net::UnixListener`
//! until [`wetype_common::Request::Shutdown`] arrives, tearing down all sessions
//! whenever a connection closes.

mod dispatcher;

use std::io::{self, Read};
use std::ops::ControlFlow;
use std::os::windows::net::{UnixListener, UnixStream};
use std::path::{Path, PathBuf};
use std::sync::OnceLock;
use std::sync::atomic::{AtomicBool, Ordering};
use std::thread;
use std::time::Duration;

use anyhow::{Context, Result, bail};
use wetype_common::{ClientMessage, FrameCodec};

use self::dispatcher::{DispatchResult, Dispatcher, MAX_SESSIONS};
use crate::ffi::WetypeEngine;
use crate::setup::DictCatalog;

const ERROR_INVALID_HANDLE: i32 = 6;
const MAX_CONSECUTIVE_ACCEPT_ERRORS: u32 = 8;
const CLIENT_WRITE_TIMEOUT: Duration = Duration::from_secs(5);

static SHUTDOWN_REQUESTED: AtomicBool = AtomicBool::new(false);
static WAKE_SOCKET_PATH: OnceLock<PathBuf> = OnceLock::new();

unsafe extern "system" {
    fn SetConsoleCtrlHandler(
        handler: Option<unsafe extern "system" fn(u32) -> i32>,
        add: i32,
    ) -> i32;
}

fn request_shutdown() {
    if !SHUTDOWN_REQUESTED.swap(true, Ordering::SeqCst)
        && let Some(path) = WAKE_SOCKET_PATH.get()
    {
        // Self-connect to wake a blocking `UnixListener::accept()`.
        let _ = UnixStream::connect(path);
    }
}

unsafe extern "system" fn console_ctrl_handler(_ctrl_type: u32) -> i32 {
    request_shutdown();
    1
}

fn install_shutdown_hooks(socket_path: &Path) {
    SHUTDOWN_REQUESTED.store(false, Ordering::SeqCst);
    let _ = WAKE_SOCKET_PATH.set(socket_path.to_path_buf());

    // SAFETY: `console_ctrl_handler` is a valid Win32 `PHANDLER_ROUTINE` that
    // only performs atomic operations and a best-effort socket connect.
    if unsafe { SetConsoleCtrlHandler(Some(console_ctrl_handler), 1) } == 0 {
        tracing::warn!("SetConsoleCtrlHandler failed");
    }

    if std::env::var_os("WETYPE_EXIT_ON_STDIN_EOF").is_some_and(|v| v == "1")
        && let Err(err) = thread::Builder::new().name("stdin-watch".into()).spawn(|| {
            let mut stdin = io::stdin().lock();
            let mut buf = [0u8; 64];
            loop {
                match stdin.read(&mut buf) {
                    Ok(0) | Err(_) => break,
                    Ok(_) => {}
                }
            }
            tracing::info!("stdin closed; requesting shutdown");
            request_shutdown();
        })
    {
        tracing::warn!(%err, "failed to spawn stdin watchdog thread");
    }
}

/// Bound `AF_UNIX` IPC server.
///
/// Unlinks `socket_path` on drop (skipped under Wine where `S_IFSOCK` deletion
/// fails with `ERROR_INVALID_HANDLE`).
pub struct IpcServer {
    listener: UnixListener,
    socket_path: PathBuf,
}

impl IpcServer {
    /// Prepare `socket_path` (rejecting an already-listening peer and removing
    /// a stale socket file) and bind an `AF_UNIX` listener.
    pub fn bind(socket_path: PathBuf) -> Result<Self> {
        prepare_socket_path(&socket_path)?;
        let listener = UnixListener::bind(&socket_path)
            .with_context(|| format!("failed to bind AF_UNIX socket {}", socket_path.display()))?;
        Ok(Self {
            listener,
            socket_path,
        })
    }

    /// Serve IPC clients sequentially until a shutdown request arrives,
    /// destroying all active sessions on disconnect and before returning.
    pub fn serve(&self, engine: &WetypeEngine, dicts: DictCatalog) -> Result<()> {
        tracing::info!(
            socket = %self.socket_path.display(),
            max_sessions = MAX_SESSIONS,
            "IPC server listening"
        );

        install_shutdown_hooks(&self.socket_path);
        let mut dispatcher = Dispatcher::new(engine, dicts);
        let mut consecutive_errors = 0u32;

        while !SHUTDOWN_REQUESTED.load(Ordering::SeqCst) {
            let stream = match self.listener.accept() {
                Ok((stream, _)) => {
                    consecutive_errors = 0;
                    stream
                }
                Err(err) if err.kind() == io::ErrorKind::Interrupted => continue,
                Err(err) => {
                    consecutive_errors += 1;
                    if consecutive_errors >= MAX_CONSECUTIVE_ACCEPT_ERRORS {
                        return Err(err).context("IPC accept failed repeatedly");
                    }
                    tracing::warn!(%err, consecutive_errors, "accept failed");
                    continue;
                }
            };

            if SHUTDOWN_REQUESTED.load(Ordering::SeqCst) {
                break;
            }

            tracing::debug!("client connected");
            let flow = serve_connection(stream, &mut dispatcher);
            let cleaned = dispatcher.clear_sessions();
            tracing::debug!(cleaned_sessions = cleaned, "client disconnected");

            if flow.is_break() || SHUTDOWN_REQUESTED.load(Ordering::SeqCst) {
                break;
            }
        }

        Ok(())
    }
}

impl Drop for IpcServer {
    fn drop(&mut self) {
        if let Err(err) = std::fs::remove_file(&self.socket_path) {
            if err.kind() == io::ErrorKind::NotFound {
                return;
            }
            if err.raw_os_error() == Some(ERROR_INVALID_HANDLE) {
                tracing::debug!(
                    path = %self.socket_path.display(),
                    "skipping socket unlink under Wine (S_IFSOCK returns ERROR_INVALID_HANDLE)"
                );
                return;
            }
            tracing::warn!(
                path = %self.socket_path.display(),
                %err,
                "failed to remove socket file"
            );
        }
    }
}

fn serve_connection(stream: UnixStream, dispatcher: &mut Dispatcher<'_>) -> ControlFlow<()> {
    if let Err(err) = stream.set_write_timeout(Some(CLIENT_WRITE_TIMEOUT)) {
        tracing::warn!(%err, "failed to set client write timeout");
    }
    let mut codec = FrameCodec::new(stream);

    loop {
        let msg = match codec.read_frame::<ClientMessage>() {
            Ok(Some(msg)) => msg,
            Ok(None) => return ControlFlow::Continue(()),
            Err(err) => {
                log_frame_error(&err, "client read ended");
                return ControlFlow::Continue(());
            }
        };

        match dispatcher.dispatch(msg) {
            DispatchResult::Reply(response) => {
                if let Err(err) = codec.write_frame(&response) {
                    log_frame_error(&err, "client write failed");
                    return ControlFlow::Continue(());
                }
            }
            DispatchResult::Shutdown(response) => {
                if let Err(err) = codec.write_frame(&response) {
                    log_frame_error(&err, "failed to write shutdown ack");
                }
                tracing::info!("shutdown requested via IPC");
                return ControlFlow::Break(());
            }
        }
    }
}

/// Log transport I/O failures at `debug!` and framing/encoding failures
/// (e.g. malformed or oversized frames) at `error!`.
fn log_frame_error(err: &anyhow::Error, msg: &str) {
    if err.chain().any(|cause| cause.is::<io::Error>()) {
        tracing::debug!(%err, "{msg}");
    } else {
        tracing::error!(%err, "{msg}");
    }
}

/// Ensure parent directory exists and no live `wetype-backend` is already
/// listening on `path`, removing a stale socket file if present.
fn prepare_socket_path(path: &Path) -> Result<()> {
    if let Some(parent) = path.parent()
        && !parent.as_os_str().is_empty()
    {
        std::fs::create_dir_all(parent)
            .with_context(|| format!("cannot create socket parent dir {}", parent.display()))?;
    }

    if std::fs::symlink_metadata(path).is_err() {
        return Ok(());
    }

    if UnixStream::connect(path).is_ok() {
        bail!(
            "another wetype-backend instance is already listening on {}",
            path.display()
        );
    }

    if let Err(err) = std::fs::remove_file(path) {
        if err.kind() == io::ErrorKind::NotFound {
            return Ok(());
        }
        if err.raw_os_error() == Some(ERROR_INVALID_HANDLE) {
            bail!(
                "cannot remove stale AF_UNIX socket {} (ERROR_INVALID_HANDLE): \
                 Wine cannot unlink Linux S_IFSOCK inodes via Win32 APIs; \
                 unlink the stale socket on the host before starting wetype-backend",
                path.display()
            );
        }
        return Err(err)
            .with_context(|| format!("cannot remove stale socket file {}", path.display()));
    }

    Ok(())
}
