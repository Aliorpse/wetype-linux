//! Dynamic symbol table for `libwxhld.dll`, resolving all exported `wxime_*`
//! symbols by name at load time.
//!
//! # Calling convention and `bool` returns
//!
//! On `x86_64-pc-windows-*`, `extern "C"` uses the Microsoft x64 ABI (matching
//! MSVC `__cdecl`).
//!
//! Engine functions returning C++ `bool` only guarantee a valid byte in `AL`
//! (leaving the upper bits of `RAX` untouched). Modelling those raw function
//! pointers as returning `u8` both prevents reading uninitialized upper bits
//! and avoids Rust `bool` validity UB if the engine ever returns a non-`0`/`1`
//! byte; the wrapper methods convert to `bool` via `!= 0`.
//!
//! # Teardown & why the `Library` is never dropped
//!
//! `libloading::Library` calls `FreeLibrary` on drop. Once `wxime_initialize`
//! has started the engine's worker threads, unloading the DLL (or letting
//! `ExitProcess` run `DLL_PROCESS_DETACH` without `wxime_finalize`) can
//! deadlock on the Windows loader lock.
//!
//! Storing the handle inside [`ManuallyDrop`] ensures `FreeLibrary` is never
//! called, while [`Drop`] on [`WetypeEngine`] invokes `wxime_finalize` whenever
//! [`WetypeEngine::initialize`] has succeeded (with Rust's borrow checker
//! guaranteeing all [`SessionHandle`]s have already dropped).

mod common;
mod dict;
mod event;
mod init;
mod session;

use std::ffi::{CStr, OsStr, c_char, c_void};
use std::mem::{ManuallyDrop, size_of};
use std::path::Path;

use anyhow::{Context, Result, ensure};
use libloading::Library;
use libloading::os::windows::{
    LOAD_LIBRARY_SEARCH_DEFAULT_DIRS, LOAD_LIBRARY_SEARCH_DLL_LOAD_DIR, Library as WindowsLibrary,
};
use wetype_common::SessionConfig;

use self::dict::RawDictConfig;
use self::init::RawInitConfig;
use self::session::RawSessionConfig;

pub use self::dict::DictInfo;
pub use self::event::{Candidate, PendingSegment, SessionEvent};
pub use self::init::{InitConfig, LogLevel};
pub use self::session::SessionHandle;

/// Opaque DLL session identifier returned by `wxime_create_session` (`uint64_t`).
type SessionId = u64;

/// Session event callback passed to `wxime_add_session_listener`.
///
/// Matches the engine's C signature:
/// `void (__cdecl *)(uint64_t session, _wxime_event_type* types, void** payloads, uint32_t count, void* user)`.
type SessionListenerFn = unsafe extern "C" fn(
    session: SessionId,
    types: *const i32,
    payloads: *const *mut c_void,
    count: u32,
    user: *mut c_void,
);

/// Dynamically loaded `wxime_*` C API for `libwxhld.dll`.
pub struct WetypeEngine {
    /// Owns the loaded DLL handle. Intentionally never dropped after `load`
    /// succeeds; see module-level documentation.
    _lib: ManuallyDrop<Library>,
    initialized: bool,

    get_version: unsafe extern "C" fn() -> *const c_char,
    initialize: unsafe extern "C" fn(*mut RawInitConfig),
    size_check: unsafe extern "C" fn(u32, u32) -> u8,
    config_dict: unsafe extern "C" fn(*mut RawDictConfig) -> u8,
    add_cell_dict: unsafe extern "C" fn(*const c_char, u32, *const c_void) -> u8,
    clear_cell_dicts: unsafe extern "C" fn(),
    create_session: unsafe extern "C" fn(*const RawSessionConfig) -> SessionId,
    destroy_session: unsafe extern "C" fn(SessionId) -> u8,
    reset_session: unsafe extern "C" fn(SessionId),
    reset_internal_cursor: unsafe extern "C" fn(SessionId, u32),
    finalize: unsafe extern "C" fn(),
    add_session_listener: unsafe extern "C" fn(SessionId, SessionListenerFn, *mut c_void),
    process_input: unsafe extern "C" fn(SessionId, *const c_char, u32, *const c_void, u32) -> u8,
    select_candidate: unsafe extern "C" fn(
        SessionId,
        *const c_char,
        u32,
        *const c_void,
        u32,
        *const c_char,
        u32,
        *const c_void,
        u32,
        *mut c_void,
        u32,
        *const c_void,
    ) -> u8,
    drop_last: unsafe extern "C" fn(SessionId, u8, *const c_char, u32) -> u8,
    candidate_next: unsafe extern "C" fn(*mut c_void, *mut c_void) -> u8,
    free_candidate_info: unsafe extern "C" fn(*mut c_void),
    delete_candidate_iterator: unsafe extern "C" fn(*mut c_void),
}

impl WetypeEngine {
    /// Load `libwxhld.dll` (or a path to it) and resolve all required exports.
    ///
    /// When `path` contains a directory component, it is resolved to a full
    /// path and loaded with `LOAD_LIBRARY_SEARCH_DLL_LOAD_DIR |
    /// LOAD_LIBRARY_SEARCH_DEFAULT_DIRS` so sibling dependencies are discovered
    /// alongside `libwxhld.dll` even when the executable lives in a different
    /// directory.
    pub fn load(path: impl AsRef<OsStr>) -> Result<Self> {
        let lib = open_library(Path::new(path.as_ref()))?;

        macro_rules! sym {
            ($name:literal) => {{
                // SAFETY: Each field type on `Self` is verified against
                // `libwxhld.dll`'s exported ABI. `lib` is moved into
                // `ManuallyDrop` and never unloaded after `load` succeeds, so
                // copying the bare function pointer out keeps a valid code
                // address for the lifetime of the process.
                let symbol = unsafe { lib.get(concat!($name, "\0").as_bytes()) }
                    .with_context(|| format!("missing export {}", $name))?;
                *symbol
            }};
        }

        Ok(Self {
            initialized: false,
            get_version: sym!("wxime_get_version"),
            initialize: sym!("wxime_initialize"),
            size_check: sym!("wxime_size_check"),
            config_dict: sym!("wxime_config_dict"),
            add_cell_dict: sym!("wxime_add_cell_dict"),
            clear_cell_dicts: sym!("wxime_clear_cell_dicts"),
            create_session: sym!("wxime_create_session"),
            destroy_session: sym!("wxime_destroy_session"),
            reset_session: sym!("wxime_reset_session"),
            reset_internal_cursor: sym!("wxime_reset_internal_cursor"),
            finalize: sym!("wxime_finalize"),
            add_session_listener: sym!("wxime_add_session_listener"),
            process_input: sym!("wxime_process_input"),
            select_candidate: sym!("wxime_select_candidate"),
            drop_last: sym!("wxime_drop_last"),
            candidate_next: sym!("wxime_candidate_next"),
            free_candidate_info: sym!("wxime_free_candidate_info"),
            delete_candidate_iterator: sym!("wxime_delete_candidate_iterator"),
            _lib: ManuallyDrop::new(lib),
        })
    }

    /// Return the engine version string reported by `wxime_get_version`.
    pub fn get_version(&self) -> String {
        // SAFETY: `wxime_get_version` returns a static NUL-terminated string
        // valid for the lifetime of the loaded DLL.
        unsafe {
            let ptr = (self.get_version)();
            if ptr.is_null() {
                return String::from("(null)");
            }
            CStr::from_ptr(ptr).to_string_lossy().into_owned()
        }
    }

    /// `void wxime_initialize(_wxime_config* config)`.
    ///
    /// Leaks the converted C strings because the engine retains pointers into
    /// them for the lifetime of the process. Marks `self` initialized so
    /// [`Drop`] invokes `wxime_finalize`.
    pub fn initialize(&mut self, config: &InitConfig<'_>) -> Result<()> {
        ensure!(!self.initialized, "engine is already initialized");
        init::initialize(self, config)?;
        self.initialized = true;
        Ok(())
    }

    /// `bool wxime_size_check(uint32_t init_config_size, uint32_t session_config_size)`.
    ///
    /// Verifies that our `RawInitConfig` and `RawSessionConfig` sizes match
    /// what the DLL was compiled with.
    ///
    /// Note: on mismatch, the DLL may throw an uncatchable C++ exception across
    /// `extern "C"` instead of returning `false`.
    pub fn size_check(&self) -> Result<()> {
        let init_size = size_of::<RawInitConfig>() as u32;
        let session_size = size_of::<RawSessionConfig>() as u32;
        // SAFETY: Pure size validation call taking two `u32` values.
        let ok = unsafe { (self.size_check)(init_size, session_size) != 0 };
        ensure!(
            ok,
            "wxime_size_check rejected struct sizes (init={init_size:#x}, session={session_size:#x})"
        );
        Ok(())
    }

    /// `bool wxime_config_dict(_wxime_dict_config* config)`.
    ///
    /// Replaces the engine's active built-in dictionary set for subsequently
    /// created sessions. Existing sessions keep their own bound dictionaries.
    pub fn config_dict(&self, dicts: &[DictInfo], work_dir: &Path) -> Result<()> {
        dict::config_dict(self, dicts, work_dir)
    }

    /// `bool wxime_add_cell_dict(const char* path, uint32_t dict_type, const _wxime_fd* fd)`.
    ///
    /// Always passes `NULL` for `fd` (unused on Windows).
    pub fn add_cell_dict(&self, path: &Path, dict_type: u32) -> Result<()> {
        dict::add_cell_dict(self, path, dict_type)
    }

    /// `void wxime_clear_cell_dicts(void)`.
    pub fn clear_cell_dicts(&self) {
        // SAFETY: Pure state reset on the initialized engine singleton.
        unsafe { (self.clear_cell_dicts)() };
    }

    /// Create a session (`wxime_create_session`) and immediately register its
    /// event listener (`wxime_add_session_listener`).
    pub fn open_session<'e, F>(
        &'e self,
        config: &SessionConfig,
        on_event: F,
    ) -> Result<SessionHandle<'e>>
    where
        F: Fn(SessionEvent) + Send + Sync + 'e,
    {
        session::open_session(self, config, on_event)
    }
}

impl Drop for WetypeEngine {
    fn drop(&mut self) {
        if self.initialized {
            self.initialized = false;
            // SAFETY: `&mut self` guarantees all `SessionHandle<'e>` borrowing
            // `&'e self` have already dropped before `wxime_finalize` tears
            // down engine worker threads.
            unsafe { (self.finalize)() };
        }
    }
}

fn open_library(path: &Path) -> Result<Library> {
    if path.parent().is_some_and(|p| !p.as_os_str().is_empty()) {
        let abs_path = std::path::absolute(path)
            .with_context(|| format!("cannot resolve path {}", path.display()))?;
        let flags = LOAD_LIBRARY_SEARCH_DLL_LOAD_DIR | LOAD_LIBRARY_SEARCH_DEFAULT_DIRS;
        // SAFETY: Loading the DLL runs DllMain and static initializers.
        let lib = unsafe { WindowsLibrary::load_with_flags(&abs_path, flags) }
            .with_context(|| format!("cannot load {}", abs_path.display()))?;
        return Ok(lib.into());
    }

    // SAFETY: Loading the DLL runs DllMain and static initializers.
    unsafe { Library::new(path) }.with_context(|| format!("cannot load {}", path.display()))
}
