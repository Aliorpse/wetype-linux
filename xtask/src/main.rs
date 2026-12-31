//! Maintenance CLI for installing and updating the WeType engine.
//!
//! Invoked via Cargo aliases:
//! - `cargo install-wetype [dest-dir]`
//! - `cargo update-wetype`

use std::env;
use std::fmt::Write as _;
use std::fs::{self, File};
use std::io::Read;
use std::os::unix::net::UnixStream;
use std::path::{Path, PathBuf};
use std::process::{Child, Command};
use std::thread;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use anyhow::{Context, Result, bail, ensure};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use wetype_common::{ClientMessage, FrameCodec, Request, Response, ServerMessage};

const OFFICIAL_SITE_URL: &str = "https://z.weixin.qq.com/";
const ENGINE_DLLS: &[&str] = &[
    "libwxhld.dll",
    "ime_net.dll",
    "tensorflowlite_c.dll",
    "wcwss.dll",
    "XNet.dll",
];

#[derive(Debug, Clone, Serialize, Deserialize)]
struct WetypeLock {
    version: String,
    url: String,
    installer_sha256: String,
    engine_sha256: String,
}

#[derive(Deserialize)]
struct DictIndexEntry {
    name: String,
}

#[derive(Deserialize)]
struct InjectData {
    #[serde(rename = "appInfo")]
    app_info: AppInfo,
}

#[derive(Deserialize)]
struct AppInfo {
    windows: WindowsAppInfo,
}

#[derive(Deserialize)]
struct WindowsAppInfo {
    latest: String,
}

struct TempDir(PathBuf);

impl TempDir {
    fn new(prefix: &str) -> Result<Self> {
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap_or_default()
            .as_nanos();
        let path = env::temp_dir().join(format!("{prefix}-{}-{nanos}", std::process::id()));
        fs::create_dir_all(&path)
            .with_context(|| format!("failed to create temp dir {}", path.display()))?;
        Ok(Self(path))
    }

    fn path(&self) -> &Path {
        &self.0
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

struct ChildGuard(Child);

impl Drop for ChildGuard {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

fn main() -> Result<()> {
    let mut args = env::args().skip(1);
    let Some(cmd) = args.next() else {
        print_usage();
        bail!("missing subcommand");
    };

    let root = workspace_root();
    match cmd.as_str() {
        "install-wetype" => cmd_install_wetype(&root, args),
        "update-wetype" => cmd_update_wetype(&root, args),
        "-h" | "--help" | "help" => {
            print_usage();
            Ok(())
        }
        other => {
            print_usage();
            bail!("unknown subcommand `{other}`");
        }
    }
}

fn print_usage() {
    eprintln!(
        "Usage:\n  \
         cargo install-wetype [--force] [dest-dir]\n  \
         cargo update-wetype"
    );
}

fn workspace_root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .expect("xtask must live directly under workspace root")
        .to_path_buf()
}

fn default_engine_dir(root: &Path) -> PathBuf {
    root.join("bin").join("engine")
}

fn cmd_install_wetype(root: &Path, args: impl Iterator<Item = String>) -> Result<()> {
    let mut force = false;
    let mut dest = None;
    for arg in args {
        match arg.as_str() {
            "--force" | "-f" => force = true,
            _ if arg.starts_with('-') => bail!("unknown option `{arg}`"),
            _ if dest.is_none() => dest = Some(PathBuf::from(arg)),
            _ => bail!("unexpected argument `{arg}`"),
        }
    }
    let dest = dest.unwrap_or_else(|| default_engine_dir(root));

    let lock = read_lock(&root.join("wetype.lock"))?;
    if !force {
        if is_matching_engine(&dest, &lock.engine_sha256) {
            println!(
                "WeType {} engine is already up to date in {}",
                lock.version,
                dest.display()
            );
            return Ok(());
        }
        if let Some(existing) = find_reusable_engine(&dest, &lock.engine_sha256) {
            install_engine_files(&existing, &dest)?;
            println!(
                "Reused WeType {} engine from {} -> {}",
                lock.version,
                existing.display(),
                dest.display()
            );
            return Ok(());
        }
    }

    let tmp = TempDir::new("wetype-install")?;
    let installer = tmp.path().join(format!("WeTypeSetup_{}.exe", lock.version));

    println!("Downloading WeType {} installer...", lock.version);
    download_file(&lock.url, &installer)?;

    let actual_installer_sha = sha256_file(&installer)?;
    ensure!(
        actual_installer_sha.eq_ignore_ascii_case(&lock.installer_sha256),
        "installer SHA256 mismatch: expected {}, got {}",
        lock.installer_sha256,
        actual_installer_sha
    );

    let staged = extract_engine(&installer, &tmp.path().join("extract"))?;
    let actual_engine_sha = sha256_file(&staged.join("libwxhld.dll"))?;
    ensure!(
        actual_engine_sha.eq_ignore_ascii_case(&lock.engine_sha256),
        "libwxhld.dll SHA256 mismatch: expected {}, got {}",
        lock.engine_sha256,
        actual_engine_sha
    );

    install_engine_files(&staged, &dest)?;
    println!(
        "Installed WeType {} engine to {}",
        lock.version,
        dest.display()
    );
    Ok(())
}

fn cmd_update_wetype(root: &Path, mut args: impl Iterator<Item = String>) -> Result<()> {
    if let Some(extra) = args.next() {
        bail!("unexpected argument `{extra}`");
    }

    println!("Checking latest WeType release from {OFFICIAL_SITE_URL}...");
    let html = http_get_text(OFFICIAL_SITE_URL)?;
    let url = extract_latest_windows_url(&html)?;
    let version = parse_version_from_url(&url)?;
    println!("Target WeType version: {version}");
    println!("Installer URL: {url}");

    let tmp = TempDir::new("wetype-update")?;
    let installer = tmp.path().join(format!("WeTypeSetup_{version}.exe"));

    println!("Downloading installer...");
    download_file(&url, &installer)?;
    let installer_sha256 = sha256_file(&installer)?;

    let staged = extract_engine(&installer, &tmp.path().join("extract"))?;
    let engine_sha256 = sha256_file(&staged.join("libwxhld.dll"))?;

    println!("Verifying engine initialization under Wine...");
    verify_engine_compat(root, &staged, &tmp.path().join("work"))?;

    let dest = default_engine_dir(root);
    install_engine_files(&staged, &dest)?;

    let new_lock = WetypeLock {
        version: version.clone(),
        url,
        installer_sha256,
        engine_sha256,
    };
    write_lock(&root.join("wetype.lock"), &new_lock)?;

    println!("Installed WeType {version} to {}", dest.display());
    println!("Updated wetype.lock (WeType {version})");
    Ok(())
}

fn extract_latest_windows_url(html: &str) -> Result<String> {
    let (_, after) = html
        .split_once("window.injectData")
        .context("missing `window.injectData` on z.weixin.qq.com")?;
    let json_start = after
        .trim_start()
        .strip_prefix('=')
        .context("missing `=` after `window.injectData`")?
        .trim_start();
    let data: InjectData = serde_json::Deserializer::from_str(json_start)
        .into_iter::<InjectData>()
        .next()
        .context("empty `window.injectData` JSON payload")?
        .context("failed to parse `window.injectData` JSON")?;
    ensure!(
        data.app_info.windows.latest.starts_with("https://"),
        "unexpected installer URL: {}",
        data.app_info.windows.latest
    );
    Ok(data.app_info.windows.latest)
}

fn parse_version_from_url(url: &str) -> Result<String> {
    let path = url.split(['?', '#']).next().unwrap_or(url);
    let file = path.rsplit('/').next().unwrap_or(path);
    let stem = file
        .strip_prefix("WeTypeSetup_")
        .and_then(|s| s.strip_suffix(".exe"))
        .with_context(|| format!("unexpected WeType installer filename `{file}`"))?;
    let version = stem.split('_').next().unwrap_or(stem);
    let parts: Vec<&str> = version.split('.').collect();
    ensure!(
        parts.len() >= 3
            && parts
                .iter()
                .all(|p| !p.is_empty() && p.chars().all(|c| c.is_ascii_digit())),
        "invalid WeType version `{version}` in `{file}`"
    );
    Ok(version.to_owned())
}

fn http_get_text(url: &str) -> Result<String> {
    let output = Command::new("curl")
        .args(["--fail", "--silent", "--show-error", "--location", url])
        .output()
        .context("failed to spawn `curl`")?;
    ensure!(
        output.status.success(),
        "curl GET {url} failed ({}): {}",
        output.status,
        String::from_utf8_lossy(&output.stderr).trim()
    );
    String::from_utf8(output.stdout).context("HTTP response is not valid UTF-8")
}

fn download_file(url: &str, dest: &Path) -> Result<()> {
    let status = Command::new("curl")
        .args(["--fail", "--location", "--progress-bar", "--output"])
        .arg(dest)
        .arg(url)
        .status()
        .context("failed to spawn `curl`")?;
    ensure!(status.success(), "failed to download {url} ({status})");
    Ok(())
}

/// Extract the 5 required engine DLLs and `BuildIn/` from `installer` into
/// `extract_dir`, returning the directory containing `libwxhld.dll`.
fn extract_engine(installer: &Path, extract_dir: &Path) -> Result<PathBuf> {
    let listing = Command::new("7z")
        .args(["l", "-slt"])
        .arg(installer)
        .output()
        .context("failed to run `7z` (is 7zip/p7zip installed?)")?;
    ensure!(
        listing.status.success(),
        "7z listing failed ({}): {}",
        listing.status,
        String::from_utf8_lossy(&listing.stderr).trim()
    );

    let stdout = String::from_utf8_lossy(&listing.stdout);
    let lib_entry = stdout
        .lines()
        .filter_map(|line| line.strip_prefix("Path = "))
        .map(str::trim)
        .find(|path| {
            path.rsplit(['/', '\\'])
                .next()
                .is_some_and(|name| name.eq_ignore_ascii_case("libwxhld.dll"))
        })
        .context("could not find libwxhld.dll inside WeType installer")?;

    let prefix = match lib_entry.rfind(['/', '\\']) {
        Some(idx) => &lib_entry[..=idx],
        None => "",
    };

    let mut cmd = Command::new("7z");
    cmd.args(["x", "-y"])
        .arg(format!("-o{}", extract_dir.display()))
        .arg(installer);
    for dll in ENGINE_DLLS {
        cmd.arg(format!("{prefix}{dll}"));
    }
    cmd.arg(format!("{prefix}BuildIn/*"));

    let output = cmd.output().context("failed to run `7z` extraction")?;
    ensure!(
        output.status.success(),
        "7z extraction failed ({}): {}",
        output.status,
        String::from_utf8_lossy(&output.stderr).trim()
    );

    let staged = if prefix.is_empty() {
        extract_dir.to_path_buf()
    } else {
        extract_dir.join(prefix.trim_end_matches(['/', '\\']))
    };
    ensure!(
        staged.join("libwxhld.dll").is_file() && staged.join("BuildIn/index.json").is_file(),
        "extracted engine is incomplete in {}",
        staged.display()
    );
    Ok(staged)
}

/// Copy the 5 engine DLLs and `BuildIn/` into `dest`, replacing old engine
/// files while preserving any existing `data/` directory.
fn install_engine_files(staged: &Path, dest: &Path) -> Result<()> {
    fs::create_dir_all(dest)
        .with_context(|| format!("cannot create engine dir {}", dest.display()))?;

    for dll in ENGINE_DLLS {
        let src = staged.join(dll);
        let dst = dest.join(dll);
        fs::copy(&src, &dst)
            .with_context(|| format!("failed to copy {} -> {}", src.display(), dst.display()))?;
    }

    let dst_buildin = dest.join("BuildIn");
    if dst_buildin.exists() {
        fs::remove_dir_all(&dst_buildin)
            .with_context(|| format!("failed to clean {}", dst_buildin.display()))?;
    }
    copy_dir_all(&staged.join("BuildIn"), &dst_buildin)
}

fn copy_dir_all(src: &Path, dst: &Path) -> Result<()> {
    fs::create_dir_all(dst)?;
    for entry in fs::read_dir(src)? {
        let entry = entry?;
        let dst_path = dst.join(entry.file_name());
        if entry.file_type()?.is_dir() {
            copy_dir_all(&entry.path(), &dst_path)?;
        } else {
            fs::copy(entry.path(), dst_path)?;
        }
    }
    Ok(())
}

/// Launch `wetype-backend` under Wine against `staged` and verify full
/// initialization (`load` + `size_check` + `wxime_initialize` + dicts) via IPC
/// `Ping` / `Shutdown`.
fn verify_engine_compat(root: &Path, staged: &Path, work_dir: &Path) -> Result<()> {
    let build = Command::new("cargo")
        .current_dir(root)
        .args([
            "build",
            "-p",
            "wetype-backend",
            "--target",
            "x86_64-pc-windows-gnu",
        ])
        .status()
        .context("failed to build wetype-backend")?;
    ensure!(
        build.success(),
        "cargo build -p wetype-backend failed ({build})"
    );

    fs::create_dir_all(work_dir)?;
    let sock_path = work_dir.join("wetype.sock");
    let exe = root.join("target/x86_64-pc-windows-gnu/debug/wetype-backend.exe");

    let mut child = ChildGuard(
        Command::new("wine")
            .arg(&exe)
            .env("WETYPE_ENGINE_DIR", linux_path_to_wine(staged)?)
            .env("WETYPE_WORK_DIR", linux_path_to_wine(work_dir)?)
            .env("WETYPE_SOCKET", linux_path_to_wine(&sock_path)?)
            .env("WETYPE_LOG_LEVEL", "info")
            .env("WINEDEBUG", "-all")
            .env("EGL_LOG_LEVEL", "fatal")
            .spawn()
            .with_context(|| format!("failed to spawn wine {}", exe.display()))?,
    );

    let deadline = Instant::now() + Duration::from_secs(15);
    let stream = loop {
        if let Some(status) = child.0.try_wait()? {
            bail!("wetype-backend exited early during compatibility check ({status})");
        }
        if let Ok(stream) = UnixStream::connect(&sock_path) {
            break stream;
        }
        ensure!(
            Instant::now() < deadline,
            "timed out waiting for wetype-backend socket {}",
            sock_path.display()
        );
        thread::sleep(Duration::from_millis(50));
    };

    stream.set_read_timeout(Some(Duration::from_secs(15)))?;
    stream.set_write_timeout(Some(Duration::from_secs(5)))?;
    let mut codec = FrameCodec::new(stream);

    codec.write_frame(&ClientMessage {
        request_id: 1,
        payload: Request::Ping,
    })?;
    match codec.read_frame::<ServerMessage>()? {
        Some(ServerMessage {
            request_id: 1,
            payload: Response::Pong { engine_version, .. },
        }) => println!("Backend initialized engine version: {engine_version}"),
        other => bail!("unexpected Ping response: {other:?}"),
    }

    codec.write_frame(&ClientMessage {
        request_id: 2,
        payload: Request::Shutdown,
    })?;
    match codec.read_frame::<ServerMessage>()? {
        Some(ServerMessage {
            request_id: 2,
            payload: Response::Ack,
        }) => {}
        other => bail!("unexpected Shutdown response: {other:?}"),
    }
    drop(codec);

    let status = child.0.wait()?;
    ensure!(status.success(), "wetype-backend exited with {status}");
    Ok(())
}

fn linux_path_to_wine(path: &Path) -> Result<String> {
    let abs = if path.exists() {
        fs::canonicalize(path)?
    } else {
        let parent = path.parent().context("path has no parent")?;
        let name = path.file_name().context("path has no file name")?;
        fs::canonicalize(parent)?.join(name)
    };
    let s = abs
        .to_str()
        .with_context(|| format!("path is not valid UTF-8: {}", abs.display()))?;
    Ok(format!("Z:{}", s.replace('/', "\\")))
}

fn is_matching_engine(dir: &Path, expected_engine_sha: &str) -> bool {
    if !ENGINE_DLLS.iter().all(|dll| dir.join(dll).is_file()) {
        return false;
    }

    let buildin = dir.join("BuildIn");
    let Ok(index_text) = fs::read_to_string(buildin.join("index.json")) else {
        return false;
    };
    let Ok(entries) = serde_json::from_str::<Vec<DictIndexEntry>>(&index_text) else {
        return false;
    };
    if entries.is_empty() || !entries.iter().all(|e| buildin.join(&e.name).is_file()) {
        return false;
    }

    sha256_file(&dir.join("libwxhld.dll"))
        .is_ok_and(|sha| sha.eq_ignore_ascii_case(expected_engine_sha))
}

fn find_reusable_engine(dest: &Path, expected_engine_sha: &str) -> Option<PathBuf> {
    let dest_canon = fs::canonicalize(dest).ok();
    let mut candidates = Vec::new();
    if let Some(dir) = env::var_os("WETYPE_ENGINE_DIR").filter(|v| !v.is_empty()) {
        candidates.push(PathBuf::from(dir));
    }
    if let Some(data_home) = env::var_os("XDG_DATA_HOME")
        .filter(|v| !v.is_empty())
        .map(PathBuf::from)
        .or_else(|| {
            env::var_os("HOME")
                .filter(|v| !v.is_empty())
                .map(|h| PathBuf::from(h).join(".local/share"))
        })
    {
        candidates.push(data_home.join("wetype-linux/engine"));
    }
    candidates.extend([
        PathBuf::from("/usr/local/share/wetype-linux/engine"),
        PathBuf::from("/usr/share/wetype-linux/engine"),
        PathBuf::from("/usr/lib/wetype-linux/engine"),
    ]);

    candidates.into_iter().find(|dir| {
        if let (Some(dc), Ok(cc)) = (&dest_canon, fs::canonicalize(dir))
            && *dc == cc
        {
            return false;
        }
        is_matching_engine(dir, expected_engine_sha)
    })
}

fn sha256_file(path: &Path) -> Result<String> {
    let mut file = File::open(path).with_context(|| format!("cannot open {}", path.display()))?;
    let mut hasher = Sha256::new();
    let mut buf = [0u8; 64 * 1024];
    loop {
        let n = file.read(&mut buf)?;
        if n == 0 {
            break;
        }
        hasher.update(&buf[..n]);
    }
    let digest = hasher.finalize();
    let mut hex = String::with_capacity(digest.len() * 2);
    for b in digest {
        let _ = write!(&mut hex, "{b:02x}");
    }
    Ok(hex)
}

fn read_lock(path: &Path) -> Result<WetypeLock> {
    let text =
        fs::read_to_string(path).with_context(|| format!("cannot read {}", path.display()))?;
    serde_json::from_str(&text).with_context(|| format!("invalid JSON in {}", path.display()))
}

fn write_lock(path: &Path, lock: &WetypeLock) -> Result<()> {
    let mut json = serde_json::to_string_pretty(lock)?;
    json.push('\n');
    fs::write(path, json).with_context(|| format!("cannot write {}", path.display()))
}
