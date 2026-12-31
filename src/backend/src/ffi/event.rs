//! Session event callback (`wxime_add_session_listener`) and candidate /
//! pending-input C ABI decoding.

use std::ffi::{c_char, c_void};
use std::mem::{offset_of, size_of, zeroed};
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::ptr;
use std::slice;

use super::{SessionId, WetypeEngine};

/// One candidate decoded from `_wxime_candidate`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Candidate {
    pub text: String,
    /// Engine-internal selection credential.
    pub id: Vec<u8>,
    /// Expanded date/time strings attached to this candidate, if any.
    pub time_formats: Vec<String>,
}

/// One node decoded from a `PendingInput` event.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PendingSegment {
    SelectedText(String),
    ExactlyMatch(String),
    Deletion(u8),
    Insertion,
    Replacement(u8),
    Exchange(u8),
    Separator { explicit: bool },
    InternalCursor,
    Unknown(u32),
}

/// Events dispatched by an engine session listener.
#[derive(Debug, Clone)]
pub enum SessionEvent {
    CandidatesUpdated(Vec<Candidate>),
    Commit(String),
    PendingInput(Vec<PendingSegment>),
}

/// Defensive limits for decoding engine-owned linked lists and iterators.
const MAX_EVENT_BATCH: usize = 64;
const MAX_CANDIDATES: usize = 50;
const MAX_INFO_NODES: usize = 128;
const MAX_PENDING_NODES: usize = 4096;
const MAX_BLOB_BYTES: usize = 65536;

/// `_wxime_event_type` discriminants.
const EVENT_CANDIDATE_UPDATED: i32 = 0;
const EVENT_EMIT_INPUT: i32 = 2;
const EVENT_PENDING_INPUT: i32 = 5;

/// `CandidateInfoNode::kind` discriminant for expanded date/time candidates.
const INFO_NODE_TIME_FORMAT: u32 = 9;

/// `PendingInputEvent` linked-list node discriminants.
const PENDING_SELECTED_TEXT: u32 = 0;
const PENDING_EXACTLY_MATCH: u32 = 1;
const PENDING_DELETION: u32 = 2;
const PENDING_INSERTION: u32 = 3;
const PENDING_REPLACEMENT: u32 = 4;
const PENDING_EXCHANGE: u32 = 5;
const PENDING_SEPARATOR: u32 = 6;
const PENDING_INTERNAL_CURSOR: u32 = 7;

/// Context pointed to by `user_data` inside `CCallbackHolder`.
///
/// Heap-allocated at a fixed address in [`super::session::open_session`] and
/// freed in [`super::SessionHandle::drop`] strictly after
/// `wxime_destroy_session` returns.
pub(super) struct ListenerContext<'e> {
    pub(super) engine: &'e WetypeEngine,
    pub(super) on_event: Box<dyn Fn(SessionEvent) + Send + Sync + 'e>,
}

/// Binary layout of `CandidateUpdatedEvent` (`EVENT_CANDIDATE_UPDATED`).
#[repr(C)]
struct RawCandidateUpdatedEvent {
    iterator: *mut c_void,
    _kind: u32,
    _pad0: u32,
    aux_iterator: *mut c_void,
    _version: u32,
    _pad1: u32,
}

/// Binary layout of `EmitInputEvent` (`EVENT_EMIT_INPUT`).
#[repr(C)]
struct RawEmitInputEvent {
    text: *const c_char,
    text_len: u32,
    _pad0: u32,
    _extra: *const u8,
    _extra_len: u32,
    _flags: u32,
}

/// Binary layout of `_wxime_candidate`.
#[repr(C)]
struct RawCandidate {
    text: *const c_char,
    text_len: u32,
    _reserved0: [u8; 0x14],
    id: *const u8,
    id_len: u32,
    _pad1: u32,
    info: *mut c_void,
    _reserved1: [u8; 0x2C],
    _cover: u32,
    _reserved2: [u8; 8],
}

/// Oversized, 16-byte-aligned output buffer for `wxime_candidate_next`,
/// giving typed access to the verified `RawCandidate` prefix with safety headroom.
#[repr(C, align(16))]
struct RawCandidateBuf {
    candidate: RawCandidate,
    _headroom: [u8; 512 - size_of::<RawCandidate>()],
}

/// Common header of `CandidateInfoNode` (`RawCandidate::info`).
#[repr(C)]
struct RawCandidateInfoNode {
    kind: u32,
    _pad: u32,
    next: *const RawCandidateInfoNode,
}

/// `CandidateInfoNode` payload for `INFO_NODE_TIME_FORMAT`.
#[repr(C)]
struct RawTimeFormatInfoNode {
    header: RawCandidateInfoNode,
    text: *const c_char,
    text_len: u32,
    _pad: u32,
}

/// Common header of a `PendingInputEvent` (`EVENT_PENDING_INPUT`) linked-list node.
#[repr(C)]
struct RawPendingNodeHeader {
    kind: u32,
    _pad: u32,
    next: *const RawPendingNodeHeader,
}

/// `PendingInput` node carrying a text slice (`SelectedText`, `ExactlyMatch`).
#[repr(C)]
struct RawPendingTextNode {
    header: RawPendingNodeHeader,
    _reserved: [u8; 8],
    len: u32,
    _pad: u32,
    data: *const c_char,
}

/// `PendingInput` node carrying a single raw byte (`Deletion`, `Replacement`, `Exchange`, `Separator`).
#[repr(C)]
struct RawPendingByteNode {
    header: RawPendingNodeHeader,
    _reserved: [u8; 8],
    value: u8,
}

const _: () = {
    assert!(size_of::<RawCandidate>() == 0x70);
    assert!(offset_of!(RawCandidate, text) == 0x00);
    assert!(offset_of!(RawCandidate, text_len) == 0x08);
    assert!(offset_of!(RawCandidate, id) == 0x20);
    assert!(offset_of!(RawCandidate, id_len) == 0x28);
    assert!(offset_of!(RawCandidate, info) == 0x30);
    assert!(offset_of!(RawCandidate, _cover) == 0x64);
    assert!(size_of::<RawCandidateBuf>() == 512);

    assert!(offset_of!(RawCandidateUpdatedEvent, iterator) == 0x00);
    assert!(offset_of!(RawCandidateUpdatedEvent, _kind) == 0x08);
    assert!(offset_of!(RawCandidateUpdatedEvent, aux_iterator) == 0x10);
    assert!(offset_of!(RawCandidateUpdatedEvent, _version) == 0x18);

    assert!(offset_of!(RawEmitInputEvent, text) == 0x00);
    assert!(offset_of!(RawEmitInputEvent, text_len) == 0x08);
    assert!(offset_of!(RawEmitInputEvent, _extra) == 0x10);
    assert!(offset_of!(RawEmitInputEvent, _extra_len) == 0x18);
    assert!(offset_of!(RawEmitInputEvent, _flags) == 0x1C);

    assert!(offset_of!(RawTimeFormatInfoNode, text) == 0x10);
    assert!(offset_of!(RawTimeFormatInfoNode, text_len) == 0x18);

    assert!(offset_of!(RawPendingNodeHeader, kind) == 0x00);
    assert!(offset_of!(RawPendingNodeHeader, next) == 0x08);
    assert!(offset_of!(RawPendingTextNode, len) == 0x18);
    assert!(offset_of!(RawPendingTextNode, data) == 0x20);
    assert!(offset_of!(RawPendingByteNode, value) == 0x18);
};

/// Ensures an engine candidate iterator is always freed via
/// `wxime_delete_candidate_iterator`.
struct CandidateIteratorGuard<'e> {
    engine: &'e WetypeEngine,
    ptr: *mut c_void,
}

impl Drop for CandidateIteratorGuard<'_> {
    fn drop(&mut self) {
        if !self.ptr.is_null() {
            // SAFETY: `self.ptr` was handed to us as an owned iterator from an
            // event payload.
            unsafe { (self.engine.delete_candidate_iterator)(self.ptr) };
        }
    }
}

pub(super) unsafe extern "C" fn raw_session_listener(
    _session: SessionId,
    types: *const i32,
    payloads: *const *mut c_void,
    count: u32,
    user: *mut c_void,
) {
    let _ = catch_unwind(AssertUnwindSafe(|| {
        if user.is_null() || count == 0 {
            return;
        }
        let count = count as usize;
        if count > MAX_EVENT_BATCH || types.is_null() || payloads.is_null() {
            return;
        }

        // SAFETY: `user` was created from `Box::into_raw(Box::new(ListenerContext))`
        // in `open_session` and stays valid until `destroy_session` returns.
        let ctx = unsafe { &*(user as *const ListenerContext<'_>) };
        let types = unsafe { slice::from_raw_parts(types, count) };
        let payloads = unsafe { slice::from_raw_parts(payloads, count) };

        for (&event_type, &payload) in types.iter().zip(payloads.iter()) {
            // `EVENT_PENDING_INPUT` uses a NULL payload to represent an empty list.
            if payload.is_null() && event_type != EVENT_PENDING_INPUT {
                continue;
            }

            let event = match event_type {
                EVENT_CANDIDATE_UPDATED => {
                    Some(unsafe { decode_candidate_updated(ctx.engine, payload) })
                }
                EVENT_EMIT_INPUT => unsafe { decode_emit_input(payload) },
                EVENT_PENDING_INPUT => Some(unsafe { decode_pending_input(payload) }),
                _ => None,
            };

            if let Some(event) = event {
                (ctx.on_event)(event);
            }
        }
    }));
}

unsafe fn decode_candidate_updated(engine: &WetypeEngine, payload: *mut c_void) -> SessionEvent {
    let raw = unsafe { &*(payload as *const RawCandidateUpdatedEvent) };
    let _main_guard = CandidateIteratorGuard {
        engine,
        ptr: raw.iterator,
    };
    let _aux_guard = CandidateIteratorGuard {
        engine,
        ptr: if raw.aux_iterator != raw.iterator {
            raw.aux_iterator
        } else {
            ptr::null_mut()
        },
    };

    let candidates = unsafe { read_candidates(engine, raw.iterator) };
    SessionEvent::CandidatesUpdated(candidates)
}

unsafe fn read_candidates(engine: &WetypeEngine, iterator: *mut c_void) -> Vec<Candidate> {
    let mut out = Vec::new();
    if iterator.is_null() {
        return out;
    }

    for _ in 0..MAX_CANDIDATES {
        let mut buf: RawCandidateBuf = unsafe { zeroed() };
        let has_next = unsafe {
            (engine.candidate_next)(iterator, (&mut buf as *mut RawCandidateBuf).cast()) != 0
        };
        if !has_next {
            break;
        }

        let c = &buf.candidate;
        let info_ptr = c.info;

        let time_formats = unsafe { read_time_formats(info_ptr) };
        if !info_ptr.is_null() {
            // SAFETY: `info_ptr` is a heap-allocated `CandidateInfoNode` list
            // created by `wxime_candidate_next`.
            unsafe { (engine.free_candidate_info)(info_ptr) };
        }

        let Some(text) = (unsafe { read_utf8_lossy(c.text, c.text_len) }) else {
            continue;
        };
        if text.is_empty() && time_formats.is_empty() {
            continue;
        }

        let Some(id) = (unsafe { read_bytes(c.id, c.id_len) }) else {
            continue;
        };

        out.push(Candidate {
            text,
            id,
            time_formats,
        });
    }

    out
}

unsafe fn read_time_formats(info: *mut c_void) -> Vec<String> {
    let mut formats = Vec::new();
    let mut node = info as *const RawCandidateInfoNode;

    for _ in 0..MAX_INFO_NODES {
        if node.is_null() {
            break;
        }
        let header = unsafe { &*node };
        if header.kind == INFO_NODE_TIME_FORMAT {
            let tf = unsafe { &*(node as *const RawTimeFormatInfoNode) };
            if let Some(s) = unsafe { read_utf8_lossy(tf.text, tf.text_len) }
                && !s.is_empty()
            {
                formats.push(s);
            }
        }
        node = header.next;
    }

    formats
}

unsafe fn decode_emit_input(payload: *mut c_void) -> Option<SessionEvent> {
    let raw = unsafe { &*(payload as *const RawEmitInputEvent) };
    if raw.text.is_null() {
        return None;
    }
    let text = unsafe { read_utf8_lossy(raw.text, raw.text_len) }?;
    Some(SessionEvent::Commit(text))
}

unsafe fn decode_pending_input(payload: *mut c_void) -> SessionEvent {
    let mut segments = Vec::new();
    let mut node = payload as *const RawPendingNodeHeader;

    for _ in 0..MAX_PENDING_NODES {
        if node.is_null() {
            break;
        }
        let header = unsafe { &*node };
        let seg = match header.kind {
            PENDING_SELECTED_TEXT => {
                let n = unsafe { &*(node as *const RawPendingTextNode) };
                let s = unsafe { read_utf8_lossy(n.data, n.len) }.unwrap_or_default();
                PendingSegment::SelectedText(s)
            }
            PENDING_EXACTLY_MATCH => {
                let n = unsafe { &*(node as *const RawPendingTextNode) };
                let s = unsafe { read_utf8_lossy(n.data, n.len) }.unwrap_or_default();
                PendingSegment::ExactlyMatch(s)
            }
            PENDING_DELETION => {
                let n = unsafe { &*(node as *const RawPendingByteNode) };
                PendingSegment::Deletion(n.value)
            }
            PENDING_INSERTION => PendingSegment::Insertion,
            PENDING_REPLACEMENT => {
                let n = unsafe { &*(node as *const RawPendingByteNode) };
                PendingSegment::Replacement(n.value)
            }
            PENDING_EXCHANGE => {
                let n = unsafe { &*(node as *const RawPendingByteNode) };
                PendingSegment::Exchange(n.value)
            }
            PENDING_SEPARATOR => {
                let n = unsafe { &*(node as *const RawPendingByteNode) };
                PendingSegment::Separator {
                    explicit: n.value == b'\'',
                }
            }
            PENDING_INTERNAL_CURSOR => PendingSegment::InternalCursor,
            other => PendingSegment::Unknown(other),
        };
        segments.push(seg);
        node = header.next;
    }

    SessionEvent::PendingInput(segments)
}

unsafe fn read_slice<'a>(ptr: *const u8, len: u32) -> Option<&'a [u8]> {
    let len = len as usize;
    if len == 0 {
        return Some(&[]);
    }
    if ptr.is_null() || len > MAX_BLOB_BYTES {
        return None;
    }
    Some(unsafe { slice::from_raw_parts(ptr, len) })
}

unsafe fn read_bytes(ptr: *const u8, len: u32) -> Option<Vec<u8>> {
    unsafe { read_slice(ptr, len) }.map(<[u8]>::to_vec)
}

unsafe fn read_utf8_lossy(ptr: *const c_char, len: u32) -> Option<String> {
    let bytes = unsafe { read_slice(ptr.cast(), len) }?;
    Some(String::from_utf8_lossy(bytes).into_owned())
}
