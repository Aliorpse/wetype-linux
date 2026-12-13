//! Dictionary configuration (`wxime_config_dict`, `wxime_add_cell_dict`) C ABI wrapper.

use std::ffi::{CString, c_char};
use std::mem::{align_of, offset_of, size_of};
use std::path::{Path, PathBuf};
use std::ptr;

use anyhow::{Context, Result, ensure};

use super::WetypeEngine;
use super::common::path_to_c_string;

/// One dictionary entry registered with [`WetypeEngine::config_dict`].
#[derive(Debug, Clone)]
pub struct DictInfo {
    pub name: PathBuf,
    pub kind: u32,
    pub version: u32,
}

/// Binary layout of one entry in `_wxime_dict_config::base`.
#[repr(C)]
#[allow(dead_code)]
struct RawDictInfo {
    handle: u64,
    name: *const c_char,
    kind: u32,
    version: u32,
}

/// Binary layout of `_wxime_dict_config`.
#[repr(C)]
#[allow(dead_code)]
pub(super) struct RawDictConfig {
    base: *mut RawDictInfo,
    count: u32,
    _pad: u32,
    extra: *const c_char,
}

const _: () = {
    assert!(size_of::<RawDictInfo>() == 0x18);
    assert!(align_of::<RawDictInfo>() == 8);
    assert!(offset_of!(RawDictInfo, handle) == 0x00);
    assert!(offset_of!(RawDictInfo, name) == 0x08);
    assert!(offset_of!(RawDictInfo, kind) == 0x10);
    assert!(offset_of!(RawDictInfo, version) == 0x14);

    assert!(size_of::<RawDictConfig>() == 0x18);
    assert!(align_of::<RawDictConfig>() == 8);
    assert!(offset_of!(RawDictConfig, base) == 0x00);
    assert!(offset_of!(RawDictConfig, count) == 0x08);
    assert!(offset_of!(RawDictConfig, extra) == 0x10);
};

pub(super) fn config_dict(
    engine: &WetypeEngine,
    dicts: &[DictInfo],
    work_dir: &Path,
) -> Result<()> {
    let count = u32::try_from(dicts.len()).context("dictionary count exceeds u32::MAX")?;
    let extra = path_to_c_string(work_dir)?;
    let names: Vec<CString> = dicts
        .iter()
        .map(|d| path_to_c_string(&d.name))
        .collect::<Result<_>>()?;

    let mut raw_infos: Vec<RawDictInfo> = dicts
        .iter()
        .zip(&names)
        .map(|(dict, name)| RawDictInfo {
            handle: 0,
            name: name.as_ptr(),
            kind: dict.kind,
            version: dict.version,
        })
        .collect();

    let base = if raw_infos.is_empty() {
        ptr::null_mut()
    } else {
        raw_infos.as_mut_ptr()
    };

    let mut raw = RawDictConfig {
        base,
        count,
        _pad: 0,
        extra: extra.as_ptr(),
    };

    // SAFETY: `RawDictConfig` and `RawDictInfo` match the engine's C ABI layout
    // (enforced by compile-time assertions). `wxime_config_dict` copies every
    // path string into local `std::string`s (rewriting `name`/`extra` in place
    // during the call) and retains no caller pointers after returning, so
    // keeping `raw_infos`, `names`, and `extra` alive across the call suffices.
    let ok = unsafe { (engine.config_dict)(&mut raw) != 0 };
    drop(raw_infos);
    drop(names);
    drop(extra);
    ensure!(ok, "wxime_config_dict returned false");
    Ok(())
}

pub(super) fn add_cell_dict(engine: &WetypeEngine, path: &Path, dict_type: u32) -> Result<()> {
    let path = path_to_c_string(path)?;
    // SAFETY: `path` is a valid NUL-terminated C string for the duration of
    // the call and `fd` is unused (`NULL`) on Windows.
    let ok = unsafe { (engine.add_cell_dict)(path.as_ptr(), dict_type, ptr::null()) != 0 };
    ensure!(ok, "wxime_add_cell_dict returned false");
    Ok(())
}
