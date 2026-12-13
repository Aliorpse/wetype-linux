mod ffi;
mod server;
mod session;
mod setup;

use std::{env, path::PathBuf};

use anyhow::{Context, Result};
use tracing::Level;

use crate::ffi::WetypeEngine;

const ENGINE_DLL_NAME: &str = "libwxhld.dll";

fn main() -> Result<()> {
    let log_level = env::var("WETYPE_LOG_LEVEL")
        .ok()
        .and_then(|s| s.parse::<Level>().ok())
        .unwrap_or(Level::INFO);

    tracing_subscriber::fmt().with_max_level(log_level).init();

    let engine_dir = env::var_os("WETYPE_ENGINE_DIR")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from("."));

    let work_dir = env::var_os("WETYPE_WORK_DIR")
        .map(PathBuf::from)
        .unwrap_or_else(|| engine_dir.join("data"));

    let socket_path = env::var_os("WETYPE_SOCKET")
        .map(PathBuf::from)
        .unwrap_or_else(|| work_dir.join("wetype.sock"));

    // Claim the IPC socket before loading the DLL or touching `work_dir` so a
    // duplicate launch fails fast without colliding with a live instance.
    let ipc_server = server::IpcServer::bind(socket_path).context("failed to bind IPC socket")?;

    let dll_path = engine_dir.join(ENGINE_DLL_NAME);
    let mut engine = WetypeEngine::load(&dll_path)
        .with_context(|| format!("error while loading {}", dll_path.display()))?;
    tracing::info!(version = %engine.get_version(), "loaded engine library");

    let dicts =
        setup::initialize(&mut engine, &engine_dir, &work_dir).context("engine setup failed")?;
    ipc_server
        .serve(&engine, dicts)
        .context("IPC server failed")?;

    tracing::info!("shutting down");
    Ok(())
}
