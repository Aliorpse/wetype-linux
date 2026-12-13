//! Engine initialization (`wxime_initialize`) C ABI wrapper.

use std::ffi::{CStr, c_char, c_int};
use std::mem::{align_of, offset_of, size_of};
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::path::Path;
use std::ptr;
use std::sync::OnceLock;

use anyhow::Result;

use super::WetypeEngine;
use super::common::{leak_c_string, path_to_c_string, to_bounded_c_string};

/// Target platform identifier stored at `InitConfig+0x50` (Windows).
const PLATFORM_WINDOWS: u32 = 6;

/// Log severity emitted by the native engine log callback.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LogLevel {
    Debug,
    Info,
    Warn,
    Error,
    Fatal,
}

/// Safe Rust log sink invoked from engine worker threads.
pub type LogCallback = fn(LogLevel, &str);

/// Configuration for [`WetypeEngine::initialize`].
pub struct InitConfig<'a> {
    pub log_callback: Option<LogCallback>,
    pub work_dir: &'a Path,
    pub app_version: &'a str,
    pub device_name: &'a str,
    pub os_version: &'a str,
    pub package_config: u32,
}

type RawLogCallback = unsafe extern "C" fn(level: c_int, msg: *const c_char);

static LOG_CALLBACK: OnceLock<LogCallback> = OnceLock::new();

fn log_level_from_raw(level: c_int) -> LogLevel {
    match level {
        4 => LogLevel::Fatal,
        3 => LogLevel::Error,
        2 => LogLevel::Warn,
        1 => LogLevel::Info,
        _ => LogLevel::Debug,
    }
}

unsafe extern "C" fn raw_log_callback(level: c_int, msg: *const c_char) {
    let _ = catch_unwind(AssertUnwindSafe(|| {
        let Some(&cb) = LOG_CALLBACK.get() else {
            return;
        };
        if msg.is_null() {
            return;
        }
        // SAFETY: `msg` is non-null and guaranteed by the engine ABI to be a valid
        // NUL-terminated C string for the duration of this callback.
        let text = unsafe { CStr::from_ptr(msg) }.to_string_lossy();
        cb(log_level_from_raw(level), &text);
    }));
}

/// NUL-terminated `{ ptr, len }` string entry embedded in `_wxime_config`.
#[repr(C)]
#[derive(Clone, Copy)]
#[allow(dead_code)]
struct RawStr {
    ptr: *const c_char,
    len: u32,
    _pad: u32,
}

impl RawStr {
    fn from_static(cstr: &'static CStr) -> Self {
        Self {
            ptr: cstr.as_ptr(),
            len: cstr.to_bytes().len() as u32,
            _pad: 0,
        }
    }
}

/// Binary layout of `_wxime_config` (`InitConfig`, `0xD0` bytes).
#[repr(C)]
#[allow(dead_code)]
pub(super) struct RawInitConfig {
    log_callback: Option<RawLogCallback>,
    _reserved0: [u8; 0x10],
    work_dir: *const c_char,
    _reserved1: [u8; 0x20],
    /// Account UIN (`+0x40` ptr, `+0x48` len). Intentionally left unset:
    /// account identity belongs to `wxime_network_login` / `wxime_reset_user_id`,
    /// and passing a UIN here triggers the engine's device-code generation path
    /// before network-login information exists.
    _reserved_user_id_ptr: *const c_char,
    _reserved_user_id_len: u32,
    /// Log level (`+0x4C`), read by the logging initializer (distinct from
    /// `_reserved_user_id`, not trailing padding).
    _reserved_log_level: u32,
    platform: u32,
    _pad_platform: u32,
    app_version: RawStr,
    device_name: RawStr,
    os_version: RawStr,
    _reserved2: [u8; 0x38],
    package_config: u32,
    _reserved3: [u8; 0x0C],
}

const _: () = {
    assert!(size_of::<RawStr>() == 0x10);
    assert!(size_of::<RawInitConfig>() == 0xD0);
    assert!(align_of::<RawInitConfig>() == 8);
    assert!(offset_of!(RawInitConfig, log_callback) == 0x00);
    assert!(offset_of!(RawInitConfig, work_dir) == 0x18);
    assert!(offset_of!(RawInitConfig, _reserved_user_id_ptr) == 0x40);
    assert!(offset_of!(RawInitConfig, _reserved_user_id_len) == 0x48);
    assert!(offset_of!(RawInitConfig, _reserved_log_level) == 0x4C);
    assert!(offset_of!(RawInitConfig, platform) == 0x50);
    assert!(offset_of!(RawInitConfig, app_version) == 0x58);
    assert!(offset_of!(RawInitConfig, device_name) == 0x68);
    assert!(offset_of!(RawInitConfig, os_version) == 0x78);
    assert!(offset_of!(RawInitConfig, package_config) == 0xC0);
};

pub(super) fn initialize(engine: &WetypeEngine, config: &InitConfig<'_>) -> Result<()> {
    let work_dir = path_to_c_string(config.work_dir)?;
    let app_version = to_bounded_c_string(config.app_version)?;
    let device_name = to_bounded_c_string(config.device_name)?;
    let os_version = to_bounded_c_string(config.os_version)?;

    let work_dir = leak_c_string(work_dir);
    let app_version = RawStr::from_static(leak_c_string(app_version));
    let device_name = RawStr::from_static(leak_c_string(device_name));
    let os_version = RawStr::from_static(leak_c_string(os_version));

    if let Some(cb) = config.log_callback {
        let _ = LOG_CALLBACK.set(cb);
    }

    let mut raw = RawInitConfig {
        log_callback: config
            .log_callback
            .map(|_| raw_log_callback as RawLogCallback),
        _reserved0: [0; 0x10],
        work_dir: work_dir.as_ptr(),
        _reserved1: [0; 0x20],
        _reserved_user_id_ptr: ptr::null(),
        _reserved_user_id_len: 0,
        _reserved_log_level: 0,
        platform: PLATFORM_WINDOWS,
        _pad_platform: 0,
        app_version,
        device_name,
        os_version,
        _reserved2: [0; 0x38],
        package_config: config.package_config,
        _reserved3: [0; 0x0C],
    };

    // SAFETY: `RawInitConfig` matches `_wxime_config`'s exact `0xD0`-byte
    // layout (enforced by compile-time assertions), all string pointers are
    // NUL-terminated and `'static`, and `raw_log_callback` matches the C
    // callback ABI.
    unsafe { (engine.initialize)(&mut raw) };
    Ok(())
}
