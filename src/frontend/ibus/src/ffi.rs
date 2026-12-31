//! Minimal opaque `extern "C"` bindings to `libibus-1.0`, `gobject-2.0`, and `glib-2.0`.
//!
//! All GLib / IBus structs are modeled as opaque zero-sized types so no C
//! struct layout assumptions are baked in across `libibus` versions.

#![allow(non_camel_case_types)]

use std::ffi::{CStr, CString, c_char, c_int, c_uint, c_ulong, c_void};
use std::ptr;

pub type gboolean = c_int;
pub type gint = c_int;
pub type guint = c_uint;
pub type guint32 = u32;
pub type gulong = c_ulong;
pub type gpointer = *mut c_void;

pub type GCallback = unsafe extern "C" fn();
pub type GDestroyNotify = unsafe extern "C" fn(gpointer);
pub type GClosureNotify = unsafe extern "C" fn(gpointer, *mut GClosure);
pub type GSourceFunc = unsafe extern "C" fn(gpointer) -> gboolean;

pub const GFALSE: gboolean = 0;
pub const GTRUE: gboolean = 1;

pub const SIGINT: gint = 2;
pub const SIGTERM: gint = 15;

// IBusModifierType
pub const IBUS_SHIFT_MASK: u32 = 1 << 0;
pub const IBUS_LOCK_MASK: u32 = 1 << 1;
pub const IBUS_CONTROL_MASK: u32 = 1 << 2;
pub const IBUS_MOD1_MASK: u32 = 1 << 3;
pub const IBUS_MOD4_MASK: u32 = 1 << 6;
pub const IBUS_SUPER_MASK: u32 = 1 << 26;
pub const IBUS_RELEASE_MASK: u32 = 1 << 30;

// IBusAttrType / IBusAttrUnderline
pub const IBUS_ATTR_TYPE_UNDERLINE: guint = 1;
pub const IBUS_ATTR_UNDERLINE_SINGLE: guint = 1;

// IBusPreeditFocusMode
pub const IBUS_ENGINE_PREEDIT_CLEAR: c_int = 0;

// IBusOrientation
pub const IBUS_ORIENTATION_HORIZONTAL: gint = 0;
pub const IBUS_ORIENTATION_VERTICAL: gint = 1;
pub const IBUS_ORIENTATION_SYSTEM: gint = 2;

// IBusBusNameFlag
pub const IBUS_BUS_NAME_FLAG_ALLOW_REPLACEMENT: guint32 = 1 << 0;
pub const IBUS_BUS_NAME_FLAG_REPLACE_EXISTING: guint32 = 1 << 1;

// IBusPropType / IBusPropState
pub const PROP_TYPE_NORMAL: c_int = 0;
pub const PROP_STATE_UNCHECKED: c_int = 0;

macro_rules! opaque_types {
    ($($name:ident),+ $(,)?) => {
        $(
            #[repr(C)]
            pub struct $name {
                _private: [u8; 0],
            }
        )+
    };
}

opaque_types!(
    IBusBus,
    IBusFactory,
    IBusEngine,
    IBusComponent,
    IBusEngineDesc,
    IBusText,
    IBusLookupTable,
    IBusProperty,
    IBusPropList,
    GDBusConnection,
    GObject,
    GClosure,
);

unsafe extern "C" {
    pub fn ibus_init();
    pub fn ibus_main();
    pub fn ibus_quit();

    pub fn ibus_bus_new() -> *mut IBusBus;
    pub fn ibus_bus_is_connected(bus: *mut IBusBus) -> gboolean;
    pub fn ibus_bus_get_connection(bus: *mut IBusBus) -> *mut GDBusConnection;
    pub fn ibus_bus_request_name(bus: *mut IBusBus, name: *const c_char, flags: guint32)
    -> guint32;
    pub fn ibus_bus_register_component(
        bus: *mut IBusBus,
        component: *mut IBusComponent,
    ) -> gboolean;

    pub fn ibus_component_new(
        name: *const c_char,
        description: *const c_char,
        version: *const c_char,
        license: *const c_char,
        author: *const c_char,
        homepage: *const c_char,
        command_line: *const c_char,
        textdomain: *const c_char,
    ) -> *mut IBusComponent;
    pub fn ibus_component_add_engine(component: *mut IBusComponent, engine: *mut IBusEngineDesc);

    pub fn ibus_engine_desc_new_varargs(
        first_property_name: *const c_char,
        ...
    ) -> *mut IBusEngineDesc;

    pub fn ibus_factory_new(connection: *mut GDBusConnection) -> *mut IBusFactory;

    pub fn ibus_engine_new(
        engine_name: *const c_char,
        object_path: *const c_char,
        connection: *mut GDBusConnection,
    ) -> *mut IBusEngine;

    pub fn ibus_engine_commit_text(engine: *mut IBusEngine, text: *mut IBusText);
    pub fn ibus_engine_update_preedit_text_with_mode(
        engine: *mut IBusEngine,
        text: *mut IBusText,
        cursor_pos: guint,
        visible: gboolean,
        mode: c_int,
    );
    pub fn ibus_engine_hide_preedit_text(engine: *mut IBusEngine);
    pub fn ibus_engine_update_auxiliary_text(
        engine: *mut IBusEngine,
        text: *mut IBusText,
        visible: gboolean,
    );
    pub fn ibus_engine_hide_auxiliary_text(engine: *mut IBusEngine);
    pub fn ibus_engine_update_lookup_table_fast(
        engine: *mut IBusEngine,
        table: *mut IBusLookupTable,
        visible: gboolean,
    );
    pub fn ibus_engine_hide_lookup_table(engine: *mut IBusEngine);
    pub fn ibus_engine_register_properties(engine: *mut IBusEngine, prop_list: *mut IBusPropList);
    pub fn ibus_engine_update_property(engine: *mut IBusEngine, prop: *mut IBusProperty);

    pub fn ibus_text_new_from_string(str: *const c_char) -> *mut IBusText;
    pub fn ibus_text_append_attribute(
        text: *mut IBusText,
        attr_type: guint,
        value: guint,
        start_index: guint,
        end_index: gint,
    );

    pub fn ibus_lookup_table_new(
        page_size: guint,
        cursor_pos: guint,
        cursor_visible: gboolean,
        round: gboolean,
    ) -> *mut IBusLookupTable;
    pub fn ibus_lookup_table_clear(table: *mut IBusLookupTable);
    pub fn ibus_lookup_table_set_page_size(table: *mut IBusLookupTable, page_size: guint);
    pub fn ibus_lookup_table_set_orientation(table: *mut IBusLookupTable, orientation: gint);
    pub fn ibus_lookup_table_set_cursor_pos(table: *mut IBusLookupTable, cursor_pos: guint);
    pub fn ibus_lookup_table_append_candidate(table: *mut IBusLookupTable, text: *mut IBusText);

    pub fn ibus_prop_list_new() -> *mut IBusPropList;
    pub fn ibus_prop_list_append(prop_list: *mut IBusPropList, prop: *mut IBusProperty);

    pub fn ibus_property_new(
        key: *const c_char,
        prop_type: c_int,
        label: *mut IBusText,
        icon: *const c_char,
        tooltip: *mut IBusText,
        sensitive: gboolean,
        visible: gboolean,
        state: c_int,
        prop_list: *mut IBusPropList,
    ) -> *mut IBusProperty;
    pub fn ibus_property_set_label(prop: *mut IBusProperty, label: *mut IBusText);
    pub fn ibus_property_set_symbol(prop: *mut IBusProperty, symbol: *mut IBusText);

    pub fn g_object_ref_sink(object: gpointer) -> gpointer;
    pub fn g_object_unref(object: gpointer);
    pub fn g_object_set_data_full(
        object: *mut GObject,
        key: *const c_char,
        data: gpointer,
        destroy: Option<GDestroyNotify>,
    );

    pub fn g_signal_connect_data(
        instance: gpointer,
        detailed_signal: *const c_char,
        c_handler: GCallback,
        data: gpointer,
        destroy_data: Option<GClosureNotify>,
        connect_flags: c_int,
    ) -> gulong;

    pub fn g_unix_signal_add(signum: gint, handler: GSourceFunc, user_data: gpointer) -> guint;
}

/// RAII owner for a `GObject` / `GInitiallyUnowned` pointer.
pub struct OwnedGObject<T>(*mut T);

impl<T> OwnedGObject<T> {
    /// Take ownership of an already-owned (non-floating) GObject reference.
    pub unsafe fn from_owned(ptr: *mut T) -> Option<Self> {
        (!ptr.is_null()).then_some(Self(ptr))
    }

    /// Sink a floating `GInitiallyUnowned` reference and take ownership.
    pub unsafe fn from_floating(ptr: *mut T) -> Option<Self> {
        if ptr.is_null() {
            return None;
        }
        unsafe { g_object_ref_sink(ptr.cast()) };
        Some(Self(ptr))
    }

    #[inline]
    pub fn as_ptr(&self) -> *mut T {
        self.0
    }
}

impl<T> Drop for OwnedGObject<T> {
    fn drop(&mut self) {
        unsafe { g_object_unref(self.0.cast()) };
    }
}

/// Convert a Rust string into a NUL-terminated `CString`, stripping any interior NULs.
pub fn to_cstring(s: &str) -> CString {
    match CString::new(s) {
        Ok(c) => c,
        Err(_) => CString::new(s.replace('\0', "")).expect("string without NUL is valid CString"),
    }
}

/// Create a floating `IBusText*` from a Rust string slice.
///
/// The returned floating reference is consumed by IBus APIs such as
/// `ibus_engine_commit_text`, `ibus_engine_update_preedit_text_with_mode`,
/// `ibus_lookup_table_append_candidate`, and `ibus_property_set_*`.
pub unsafe fn make_ibus_text(s: &str) -> *mut IBusText {
    let c = to_cstring(s);
    unsafe { ibus_text_new_from_string(c.as_ptr()) }
}

/// Connect a GObject signal callback with `user_data`.
///
/// `handler` must be an `unsafe extern "C" fn` matching the signal's C signature.
pub unsafe fn connect_signal(
    instance: gpointer,
    signal: &CStr,
    handler: *const (),
    data: gpointer,
) -> gulong {
    unsafe {
        let cb = std::mem::transmute::<*const (), GCallback>(handler);
        g_signal_connect_data(instance, signal.as_ptr(), cb, data, None, 0)
    }
}

/// Attach Rust-owned data to a `GObject`, freeing it in `GObject::finalize`
/// (after all signal handlers are disconnected during `dispose`).
pub unsafe fn attach_object_data<T>(object: gpointer, key: &CStr, value: Box<T>) -> *mut T {
    unsafe extern "C" fn drop_boxed<T>(ptr: gpointer) {
        if !ptr.is_null() {
            // SAFETY: `ptr` was produced by `Box::into_raw` in `attach_object_data`.
            unsafe { drop(Box::from_raw(ptr.cast::<T>())) };
        }
    }

    let raw = Box::into_raw(value);
    unsafe {
        g_object_set_data_full(
            object.cast::<GObject>(),
            key.as_ptr(),
            raw.cast::<c_void>(),
            Some(drop_boxed::<T>),
        );
    }
    raw
}

/// Create a floating `IBusProperty` with no icon or sub-properties.
pub unsafe fn make_property(key: &CStr, label: &str, tooltip: &str) -> *mut IBusProperty {
    unsafe {
        ibus_property_new(
            key.as_ptr(),
            PROP_TYPE_NORMAL,
            make_ibus_text(label),
            ptr::null(),
            make_ibus_text(tooltip),
            GTRUE,
            GTRUE,
            PROP_STATE_UNCHECKED,
            ptr::null_mut(),
        )
    }
}
