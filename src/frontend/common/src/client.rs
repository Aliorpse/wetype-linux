//! Shared backend process supervisor and blocking `AF_UNIX` IPC client.

use std::env;
use std::fs;
use std::io;
use std::os::unix::net::UnixStream;
use std::process::{Child, ChildStdin, Command, Stdio};
use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, Ordering};
use std::thread;
use std::time::{Duration, Instant};

use anyhow::{Context, Result, bail, ensure};
use wetype_common::{
    ClientMessage, FrameCodec, PROTOCOL_VERSION, Request, Response, ServerMessage, SessionAction,
    SessionConfig, SessionState,
};

use crate::config::{ConfigStore, FrontendConfig};
use crate::paths::{WetypePaths, linux_path_to_wine};

const STARTUP_TIMEOUT: Duration = Duration::from_secs(20);
const STARTUP_POLL_INTERVAL: Duration = Duration::from_millis(50);
const STARTUP_HANDSHAKE_TIMEOUT: Duration = Duration::from_secs(3);
const SHUTDOWN_WAIT_TIMEOUT: Duration = Duration::from_secs(3);
const STALE_CHILD_WAIT_TIMEOUT: Duration = Duration::from_millis(500);
const IPC_READ_TIMEOUT: Duration = Duration::from_secs(10);
const IPC_WRITE_TIMEOUT: Duration = Duration::from_secs(5);

struct ManagedChild {
    child: Child,
    /// Kept open for the lifetime of the frontend; dropping it closes the
    /// child's stdin and triggers `WETYPE_EXIT_ON_STDIN_EOF=1` clean shutdown.
    stdin: Option<ChildStdin>,
}

struct IpcClient {
    codec: Option<FrameCodec<UnixStream>>,
    child: Option<ManagedChild>,
    next_request_id: u64,
    epoch: u64,
}

impl IpcClient {
    fn new() -> Self {
        Self {
            codec: None,
            child: None,
            next_request_id: 1,
            epoch: 0,
        }
    }

    fn alloc_request_id(&mut self) -> u64 {
        let id = self.next_request_id;
        self.next_request_id = self.next_request_id.wrapping_add(1).max(1);
        id
    }

    fn send(&mut self, payload: Request) -> Result<Response> {
        let request_id = self.alloc_request_id();
        let codec = self
            .codec
            .as_mut()
            .context("not connected to wetype-backend")?;
        exchange(codec, request_id, payload)
    }
}

/// Shared runtime owning `config.toml` watching and the single `wetype-backend`
/// IPC connection used by all frontend engine instances in a process.
pub struct BackendRuntime {
    paths: WetypePaths,
    config: Mutex<ConfigStore>,
    ipc: Mutex<IpcClient>,
    shutting_down: AtomicBool,
}

impl BackendRuntime {
    /// Create a runtime from resolved paths and load `config.toml` without spawning Wine yet.
    pub fn new(paths: WetypePaths) -> Self {
        let config = ConfigStore::load(paths.config_file.clone());
        Self {
            paths,
            config: Mutex::new(config),
            ipc: Mutex::new(IpcClient::new()),
            shutting_down: AtomicBool::new(false),
        }
    }

    /// Return the current `(generation, config)` snapshot for controller initialization.
    pub(crate) fn initial_config(&self) -> (u64, FrontendConfig) {
        let store = self.config.lock().unwrap_or_else(|e| e.into_inner());
        (store.generation(), store.config().clone())
    }

    /// Return `Some((generation, config))` only when `config.toml` changed since `since_gen`.
    pub(crate) fn config_if_newer(
        &self,
        since_gen: u64,
        force_stat: bool,
    ) -> Option<(u64, FrontendConfig)> {
        let mut store = self.config.lock().unwrap_or_else(|e| e.into_inner());
        store.reload_if_changed(force_stat);
        let generation = store.generation();
        (generation != since_gen).then(|| (generation, store.config().clone()))
    }

    /// Ensure the backend process is running and connected over `AF_UNIX`.
    pub fn ensure_connected(&self) -> Result<u64> {
        ensure!(
            !self.shutting_down.load(Ordering::SeqCst),
            "backend runtime is shutting down"
        );
        let mut ipc = self.ipc.lock().unwrap_or_else(|e| e.into_inner());
        self.ensure_connected_locked(&mut ipc)
    }

    /// Open a new logical backend session, returning `(backend_epoch, session_id)`.
    pub fn open_session(&self, config: SessionConfig) -> Result<(u64, u64)> {
        ensure!(
            !self.shutting_down.load(Ordering::SeqCst),
            "backend runtime is shutting down"
        );
        let mut ipc = self.ipc.lock().unwrap_or_else(|e| e.into_inner());
        let epoch = self.ensure_connected_locked(&mut ipc)?;
        let resp = match ipc.send(Request::OpenSession(config.clone())) {
            Ok(resp) => resp,
            Err(err) => {
                tracing::warn!(%err, "OpenSession failed on existing connection; reconnecting");
                ipc.codec = None;
                let fresh_epoch = self.ensure_connected_locked(&mut ipc)?;
                let resp = ipc.send(Request::OpenSession(config))?;
                return parse_session_opened(fresh_epoch, resp);
            }
        };
        parse_session_opened(epoch, resp)
    }

    /// Close a previously opened session if the backend epoch still matches.
    pub fn close_session(&self, epoch: u64, session_id: u64) {
        let mut ipc = self.ipc.lock().unwrap_or_else(|e| e.into_inner());
        if ipc.epoch != epoch || ipc.codec.is_none() {
            return;
        }
        if let Err(err) = ipc.send(Request::CloseSession { session_id }) {
            tracing::debug!(%err, session_id, "CloseSession failed");
            ipc.codec = None;
        }
    }

    /// Execute one [`SessionAction`] against an active session.
    ///
    /// Returns `Err` if the backend restarted (`epoch` mismatch) or IPC failed.
    pub fn session_action(
        &self,
        epoch: u64,
        session_id: u64,
        action: SessionAction,
    ) -> Result<SessionState> {
        let mut ipc = self.ipc.lock().unwrap_or_else(|e| e.into_inner());
        ensure!(
            ipc.epoch == epoch && ipc.codec.is_some(),
            "backend connection reset (session stale)"
        );

        match ipc.send(Request::Session { session_id, action }) {
            Ok(Response::SessionState(state)) => Ok(state),
            Ok(Response::Error(msg)) => bail!("backend session error: {msg}"),
            Ok(other) => bail!("unexpected session response: {other:?}"),
            Err(err) => {
                ipc.codec = None;
                Err(err)
            }
        }
    }

    /// Gracefully shut down a backend process spawned by this runtime.
    pub fn shutdown(&self) {
        self.shutting_down.store(true, Ordering::SeqCst);
        let mut ipc = self.ipc.lock().unwrap_or_else(|e| e.into_inner());
        self.shutdown_locked(&mut ipc);
    }

    fn ensure_connected_locked(&self, ipc: &mut IpcClient) -> Result<u64> {
        ensure!(
            !self.shutting_down.load(Ordering::SeqCst),
            "backend runtime is shutting down"
        );
        if ipc.codec.is_some() {
            return Ok(ipc.epoch);
        }

        // If a previously spawned backend lost its IPC connection (crash or hang),
        // clean it up before respawning so no zombie/orphan competes for `work_dir`.
        let had_owned_child = if let Some(mut old) = ipc.child.take() {
            match old.child.try_wait() {
                Ok(Some(status)) => {
                    tracing::warn!(%status, "previous wetype-backend process exited");
                }
                _ => {
                    tracing::warn!("stopping unresponsive wetype-backend process before respawn");
                    self.stop_child(old, STALE_CHILD_WAIT_TIMEOUT);
                }
            }
            true
        } else {
            false
        };

        // Attach to an already-listening external backend if we didn't just tear down our own.
        if !had_owned_child && let Ok(stream) = UnixStream::connect(&self.paths.socket_path) {
            match handshake(stream, ipc.alloc_request_id()) {
                Ok((codec, version)) => {
                    ipc.codec = Some(codec);
                    ipc.epoch = ipc.epoch.wrapping_add(1);
                    tracing::info!(
                        engine_version = %version,
                        socket = %self.paths.socket_path.display(),
                        "connected to existing wetype-backend"
                    );
                    return Ok(ipc.epoch);
                }
                Err(err) => {
                    tracing::warn!(%err, "existing socket handshake failed; respawning backend");
                }
            }
        }

        self.prepare_host_dirs_and_socket()?;
        let mut managed = self.spawn_backend()?;

        let deadline = Instant::now() + STARTUP_TIMEOUT;
        let stream = loop {
            if self.shutting_down.load(Ordering::SeqCst) {
                self.stop_child(managed, STALE_CHILD_WAIT_TIMEOUT);
                bail!("backend startup aborted by shutdown");
            }
            if let Some(status) = managed.child.try_wait()? {
                bail!("wetype-backend exited during startup ({status})");
            }
            if let Ok(stream) = UnixStream::connect(&self.paths.socket_path) {
                break stream;
            }
            if Instant::now() >= deadline {
                self.stop_child(managed, Duration::ZERO);
                bail!(
                    "timed out waiting for wetype-backend socket {}",
                    self.paths.socket_path.display()
                );
            }
            thread::sleep(STARTUP_POLL_INTERVAL);
        };

        let (codec, version) = match handshake(stream, ipc.alloc_request_id()) {
            Ok(pair) => pair,
            Err(err) => {
                self.stop_child(managed, STALE_CHILD_WAIT_TIMEOUT);
                return Err(err);
            }
        };

        if self.shutting_down.load(Ordering::SeqCst) {
            drop(codec);
            self.stop_child(managed, STALE_CHILD_WAIT_TIMEOUT);
            bail!("backend startup aborted by shutdown");
        }

        ipc.child = Some(managed);
        ipc.codec = Some(codec);
        ipc.epoch = ipc.epoch.wrapping_add(1);
        tracing::info!(
            engine_version = %version,
            socket = %self.paths.socket_path.display(),
            engine_dir = %self.paths.engine_dir.display(),
            work_dir = %self.paths.work_dir.display(),
            "started wetype-backend"
        );
        Ok(ipc.epoch)
    }

    fn prepare_host_dirs_and_socket(&self) -> Result<()> {
        fs::create_dir_all(&self.paths.work_dir).with_context(|| {
            format!(
                "failed to create work dir {}",
                self.paths.work_dir.display()
            )
        })?;
        fs::create_dir_all(&self.paths.wine_prefix).with_context(|| {
            format!(
                "failed to create Wine prefix dir {}",
                self.paths.wine_prefix.display()
            )
        })?;
        if let Some(parent) = self.paths.socket_path.parent()
            && !parent.as_os_str().is_empty()
        {
            fs::create_dir_all(parent)
                .with_context(|| format!("failed to create socket dir {}", parent.display()))?;
        }

        // Wine's DeleteFileW cannot unlink Linux S_IFSOCK inodes; always clear
        // a stale socket file on the Linux host before spawning wetype-backend.
        match fs::remove_file(&self.paths.socket_path) {
            Ok(()) => {}
            Err(err) if err.kind() == io::ErrorKind::NotFound => {}
            Err(err) => {
                return Err(err).with_context(|| {
                    format!(
                        "failed to remove stale socket {}",
                        self.paths.socket_path.display()
                    )
                });
            }
        }
        Ok(())
    }

    fn spawn_backend(&self) -> Result<ManagedChild> {
        let mut cmd = Command::new(&self.paths.wine_bin);
        cmd.arg(&self.paths.backend_exe)
            .stdin(Stdio::piped())
            .stdout(Stdio::null())
            .stderr(Stdio::inherit())
            .env(
                "WETYPE_ENGINE_DIR",
                linux_path_to_wine(&self.paths.engine_dir)?,
            )
            .env("WETYPE_WORK_DIR", linux_path_to_wine(&self.paths.work_dir)?)
            .env(
                "WETYPE_SOCKET",
                linux_path_to_wine(&self.paths.socket_path)?,
            )
            .env("WETYPE_EXIT_ON_STDIN_EOF", "1")
            .env("WINEPREFIX", &self.paths.wine_prefix)
            .env("WINEARCH", "win64")
            // Suppress interactive Wine Mono / Gecko installer dialogs on fresh prefixes.
            .env("WINEDLLOVERRIDES", "mscoree,mshtml=")
            .env("WINEDEBUG", "-all")
            .env("EGL_LOG_LEVEL", "fatal");

        if let Some(level) = env::var_os("WETYPE_LOG_LEVEL") {
            cmd.env("WETYPE_LOG_LEVEL", level);
        }

        let mut child = cmd.spawn().with_context(|| {
            format!(
                "failed to spawn {} {}",
                self.paths.wine_bin.display(),
                self.paths.backend_exe.display()
            )
        })?;
        let stdin = child.stdin.take();
        Ok(ManagedChild { child, stdin })
    }

    fn stop_child(&self, mut managed: ManagedChild, grace: Duration) {
        // Closing stdin triggers `WETYPE_EXIT_ON_STDIN_EOF=1` clean exit when alive.
        drop(managed.stdin.take());

        let deadline = Instant::now() + grace;
        loop {
            match managed.child.try_wait() {
                Ok(Some(_)) => break,
                Ok(None) if Instant::now() < deadline => {
                    thread::sleep(Duration::from_millis(25));
                }
                _ => {
                    let _ = managed.child.kill();
                    let _ = managed.child.wait();
                    break;
                }
            }
        }
        let _ = fs::remove_file(&self.paths.socket_path);
    }

    fn shutdown_locked(&self, ipc: &mut IpcClient) {
        if ipc.child.is_some() && ipc.codec.is_some() {
            let _ = ipc.send(Request::Shutdown);
        }
        ipc.codec = None;

        if let Some(managed) = ipc.child.take() {
            self.stop_child(managed, SHUTDOWN_WAIT_TIMEOUT);
        }
    }
}

impl Drop for BackendRuntime {
    fn drop(&mut self) {
        self.shutting_down.store(true, Ordering::SeqCst);
        let mut ipc = self.ipc.lock().unwrap_or_else(|e| e.into_inner());
        self.shutdown_locked(&mut ipc);
    }
}

fn parse_session_opened(epoch: u64, resp: Response) -> Result<(u64, u64)> {
    match resp {
        Response::SessionOpened { session_id } => Ok((epoch, session_id)),
        Response::Error(msg) => bail!("backend OpenSession error: {msg}"),
        other => bail!("unexpected OpenSession response: {other:?}"),
    }
}

fn handshake(stream: UnixStream, request_id: u64) -> Result<(FrameCodec<UnixStream>, String)> {
    stream.set_read_timeout(Some(STARTUP_HANDSHAKE_TIMEOUT))?;
    stream.set_write_timeout(Some(IPC_WRITE_TIMEOUT))?;
    let mut codec = FrameCodec::new(stream);

    match exchange(&mut codec, request_id, Request::Ping)? {
        Response::Pong {
            engine_version,
            protocol_version,
        } => {
            ensure!(
                protocol_version == PROTOCOL_VERSION,
                "protocol version mismatch: frontend expects {PROTOCOL_VERSION}, backend reported {protocol_version}"
            );
            codec.stream().set_read_timeout(Some(IPC_READ_TIMEOUT))?;
            Ok((codec, engine_version))
        }
        other => bail!("unexpected Ping response: {other:?}"),
    }
}

fn exchange(
    codec: &mut FrameCodec<UnixStream>,
    request_id: u64,
    payload: Request,
) -> Result<Response> {
    codec.write_frame(&ClientMessage {
        request_id,
        payload,
    })?;
    match codec.read_frame::<ServerMessage>()? {
        Some(ServerMessage {
            request_id: resp_id,
            payload,
        }) => {
            ensure!(
                resp_id == request_id,
                "mismatched IPC request_id: expected {request_id}, got {resp_id}"
            );
            Ok(payload)
        }
        None => bail!("wetype-backend closed IPC connection"),
    }
}
