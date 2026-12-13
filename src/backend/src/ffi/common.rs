//! Shared low-level C FFI helpers for `libwxhld.dll`.

use std::ffi::{CStr, CString};
use std::path::Path;

use anyhow::{Context, Result};

#[inline]
pub(super) fn slice_parts<T>(bytes: &[u8]) -> (*const T, u32) {
    if bytes.is_empty() {
        return (std::ptr::null(), 0);
    }
    let len = u32::try_from(bytes.len()).expect("slice length exceeds u32::MAX");
    (bytes.as_ptr().cast(), len)
}

fn to_c_string(s: impl Into<Vec<u8>>) -> Result<CString> {
    CString::new(s).context("engine string contains an interior NUL byte")
}

pub(super) fn to_bounded_c_string(s: &str) -> Result<CString> {
    u32::try_from(s.len()).context("engine string exceeds u32::MAX")?;
    to_c_string(s)
}

pub(super) fn path_to_c_string(path: &Path) -> Result<CString> {
    to_c_string(path.to_string_lossy().as_bytes())
}

/// Leak a `CString` so the engine can keep the pointer forever.
pub(super) fn leak_c_string(c: CString) -> &'static CStr {
    Box::leak(c.into_boxed_c_str())
}
