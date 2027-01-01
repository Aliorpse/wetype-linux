//! Standard Linux path resolution and Wine path conversion for WeType frontends.
//!
//! Layout overview:
//! - Config file: `$WETYPE_CONFIG` > `$XDG_CONFIG_HOME/wetype-linux/config.toml`
//! - User data: `$WETYPE_WORK_DIR` > `$XDG_DATA_HOME/wetype-linux/data`
//! - IPC socket: `$WETYPE_SOCKET` > `$XDG_RUNTIME_DIR/wetype-linux/wetype.sock`
//! - Wine prefix: `$WETYPE_WINEPREFIX` > `$XDG_DATA_HOME/wetype-linux/wine`
//! - WeType engine: `$WETYPE_ENGINE_DIR` > dev workspace (`<exe_dir>/engine`, `<repo>/bin/engine`)
//!   > `$XDG_DATA_HOME/wetype-linux/engine` > `<prefix>/share/wetype-linux/engine`
//!   > `/usr/share/wetype-linux/engine` > `/usr/lib/wetype-linux/engine` > `<cwd>/bin/engine`
//! - Backend exe: `$WETYPE_BACKEND_EXE` > `<exe_dir>/wetype-backend.exe`
//!   > dev workspace (`<target>/x86_64-pc-windows-gnu/.../wetype-backend.exe`)
//!   > `$XDG_DATA_HOME/wetype-linux/wetype-backend.exe`
//!   > `/usr/lib/wetype-linux/wetype-backend.exe`
//!   > `/usr/libexec/wetype-linux/wetype-backend.exe`
//!   > `<cwd>/target/x86_64-pc-windows-gnu/.../wetype-backend.exe`

use std::env;
use std::fs;
use std::os::unix::fs::MetadataExt;
use std::path::{Path, PathBuf};

use anyhow::{Context, Result, bail};

const APP_DIR: &str = "wetype-linux";
const ENGINE_DLL: &str = "libwxhld.dll";
const BACKEND_EXE: &str = "wetype-backend.exe";
const SOCKET_NAME: &str = "wetype.sock";
const WIN_TARGET: &str = "x86_64-pc-windows-gnu";

/// Resolved filesystem paths used by a WeType Linux frontend and its managed backend.
#[derive(Debug, Clone)]
pub struct WetypePaths {
    pub config_file: PathBuf,
    pub engine_dir: PathBuf,
    pub work_dir: PathBuf,
    pub socket_path: PathBuf,
    pub backend_exe: PathBuf,
    pub wine_prefix: PathBuf,
    pub wine_bin: PathBuf,
}

impl WetypePaths {
    /// Resolve all paths from environment overrides, XDG directories, system
    /// FHS locations, and local workspace fallbacks.
    pub fn resolve() -> Result<Self> {
        let home = env_path("HOME").context("HOME environment variable is not set")?;
        let config_home = env_path("XDG_CONFIG_HOME").unwrap_or_else(|| home.join(".config"));
        let data_home = env_path("XDG_DATA_HOME").unwrap_or_else(|| home.join(".local/share"));
        let app_data = data_home.join(APP_DIR);

        let config_file = env_path("WETYPE_CONFIG")
            .unwrap_or_else(|| config_home.join(APP_DIR).join("config.toml"));
        let work_dir = env_path("WETYPE_WORK_DIR").unwrap_or_else(|| app_data.join("data"));
        let wine_prefix = env_path("WETYPE_WINEPREFIX").unwrap_or_else(|| app_data.join("wine"));
        let socket_path = env_path("WETYPE_SOCKET").unwrap_or_else(|| {
            env_path("XDG_RUNTIME_DIR")
                .map(|dir| dir.join(APP_DIR))
                .unwrap_or_else(|| {
                    let uid = fs::metadata("/proc/self").map(|m| m.uid()).unwrap_or(0);
                    env::temp_dir().join(format!("{APP_DIR}-{uid}"))
                })
                .join(SOCKET_NAME)
        });

        let exe_dir = env::current_exe()
            .ok()
            .and_then(|p| p.parent().map(Path::to_path_buf));
        let engine_dir = resolve_engine_dir(&app_data, exe_dir.as_deref())?;
        let backend_exe = resolve_backend_exe(&app_data, exe_dir.as_deref())?;
        let wine_bin = env_path("WETYPE_WINE").unwrap_or_else(|| PathBuf::from("wine"));

        Ok(Self {
            config_file,
            engine_dir,
            work_dir,
            socket_path,
            backend_exe,
            wine_prefix,
            wine_bin,
        })
    }
}

/// Convert a Linux filesystem path to the Wine `Z:\...` form expected by
/// `wetype-backend.exe`.
///
/// The path itself (or its parent directory, for a not-yet-created socket file)
/// must already exist so symlinks can be canonicalized.
pub fn linux_path_to_wine(path: &Path) -> Result<String> {
    let abs = if path.exists() {
        fs::canonicalize(path)
            .with_context(|| format!("failed to canonicalize {}", path.display()))?
    } else {
        let parent = match path.parent() {
            Some(p) if !p.as_os_str().is_empty() => p,
            Some(_) => Path::new("."),
            None => bail!("path has no parent: {}", path.display()),
        };
        let name = path
            .file_name()
            .with_context(|| format!("path has no file name: {}", path.display()))?;
        fs::canonicalize(parent)
            .with_context(|| format!("failed to canonicalize parent {}", parent.display()))?
            .join(name)
    };
    let s = abs
        .to_str()
        .with_context(|| format!("path is not valid UTF-8: {}", abs.display()))?;
    Ok(format!("Z:{}", s.replace('/', "\\")))
}

fn env_path(var: &str) -> Option<PathBuf> {
    env::var_os(var)
        .filter(|v| !v.is_empty())
        .map(PathBuf::from)
}

/// If `exe_dir` is a Cargo build output directory (`<target>/<profile>` or
/// `<target>/<triple>/<profile>`), return `(target_dir, profile)`.
fn cargo_dev_layout(exe_dir: &Path) -> Option<(&Path, &str)> {
    let profile = exe_dir.file_name()?.to_str()?;
    if !matches!(profile, "debug" | "release") {
        return None;
    }
    let parent = exe_dir.parent()?;
    let target_dir = if parent.file_name().is_some_and(|n| n == "target") {
        parent
    } else if let Some(grand) = parent.parent()
        && grand.file_name().is_some_and(|n| n == "target")
    {
        grand
    } else {
        parent
    };
    Some((target_dir, profile))
}

fn resolve_engine_dir(app_data: &Path, exe_dir: Option<&Path>) -> Result<PathBuf> {
    let has_dll = |dir: &Path| dir.join(ENGINE_DLL).is_file();
    if let Some(dir) = env_path("WETYPE_ENGINE_DIR") {
        if has_dll(&dir) {
            return Ok(dir);
        }
        bail!(
            "WETYPE_ENGINE_DIR ({}) does not contain {ENGINE_DLL}",
            dir.display()
        );
    }

    let mut candidates = Vec::new();
    if let Some(dir) = exe_dir {
        candidates.push(dir.join("engine"));
        if let Some((target_dir, _)) = cargo_dev_layout(dir)
            && let Some(repo_root) = target_dir.parent()
        {
            candidates.push(repo_root.join("bin/engine"));
        }
    }
    candidates.push(app_data.join("engine"));
    if let Some(prefix) = exe_dir.and_then(Path::parent).and_then(Path::parent) {
        candidates.push(prefix.join("share").join(APP_DIR).join("engine"));
    }
    candidates.extend([
        PathBuf::from("/usr/share").join(APP_DIR).join("engine"),
        PathBuf::from("/usr/lib").join(APP_DIR).join("engine"),
    ]);
    if let Ok(cwd) = env::current_dir() {
        candidates.push(cwd.join("bin/engine"));
    }

    find_first(
        &candidates,
        has_dll,
        &format!("WeType engine ({ENGINE_DLL})"),
    )
}

fn resolve_backend_exe(app_data: &Path, exe_dir: Option<&Path>) -> Result<PathBuf> {
    if let Some(path) = env_path("WETYPE_BACKEND_EXE") {
        if path.is_file() {
            return Ok(path);
        }
        bail!("WETYPE_BACKEND_EXE ({}) does not exist", path.display());
    }

    let mut candidates = Vec::new();
    if let Some(dir) = exe_dir {
        candidates.push(dir.join(BACKEND_EXE));
        if let Some((target_dir, profile)) = cargo_dev_layout(dir) {
            let other = if profile == "release" {
                "debug"
            } else {
                "release"
            };
            candidates.push(target_dir.join(WIN_TARGET).join(profile).join(BACKEND_EXE));
            candidates.push(target_dir.join(WIN_TARGET).join(other).join(BACKEND_EXE));
        }
    }
    candidates.extend([
        app_data.join(BACKEND_EXE),
        PathBuf::from("/usr/lib").join(APP_DIR).join(BACKEND_EXE),
        PathBuf::from("/usr/libexec")
            .join(APP_DIR)
            .join(BACKEND_EXE),
    ]);
    if let Ok(cwd) = env::current_dir() {
        let target_win = cwd.join("target").join(WIN_TARGET);
        candidates.push(target_win.join("release").join(BACKEND_EXE));
        candidates.push(target_win.join("debug").join(BACKEND_EXE));
    }

    find_first(&candidates, Path::is_file, BACKEND_EXE)
}

fn find_first(
    candidates: &[PathBuf],
    check: impl Fn(&Path) -> bool,
    label: &str,
) -> Result<PathBuf> {
    if let Some(found) = candidates.iter().find(|p| check(p)) {
        return Ok(found.clone());
    }
    let searched = candidates
        .iter()
        .map(|p| p.display().to_string())
        .collect::<Vec<_>>()
        .join(", ");
    bail!("could not locate {label}; searched: {searched}")
}
