//! IPC request, response, and composition snapshot types.

use serde::{Deserialize, Serialize};

use crate::SessionConfig;

/// Read-only composition state snapshot.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct SessionSnapshot {
    pub revision: u64,
    pub candidates: Vec<String>,
    /// Raw unsegmented composition (`selected + editable_preedit`).
    pub preedit: String,
    /// Byte cursor offset within `preedit`.
    pub cursor: u32,
    /// Byte offset where the editable pinyin tail begins (`selected.len()`).
    pub editable_begin: u32,
    /// Segmented preedit string for UI display (with syllable apostrophes).
    pub display_preedit: String,
    /// Byte cursor offset within `display_preedit`.
    pub display_cursor: u32,
    /// Valid cursor stop byte offsets within `preedit` (`>= editable_begin`).
    pub cursor_stops: Vec<u32>,
}

/// Result of a [`SessionAction`] transition.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SessionState {
    pub snapshot: SessionSnapshot,
    /// Texts committed during this transition, drained once by the server.
    pub commits: Vec<String>,
    /// Whether the engine consumed the action; when `false`, the frontend
    /// forwards the original key event to the host application.
    pub handled: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ClientMessage {
    pub request_id: u64,
    pub payload: Request,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum Request {
    Ping,
    Shutdown,
    OpenSession(SessionConfig),
    CloseSession {
        session_id: u64,
    },
    Session {
        session_id: u64,
        action: SessionAction,
    },
}

/// Actions applied to an active logical session.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum SessionAction {
    Reconfigure(SessionConfig),
    /// Feed a single character into composition.
    ProcessKey(char),
    /// Delete one input unit before the cursor (`Backspace`).
    Backspace,
    /// Delete one input unit after the cursor (`Delete`).
    Delete,
    /// Move the composition cursor to a byte offset within `SessionSnapshot::preedit`.
    MoveCursor(u32),
    SelectCandidate {
        index: u32,
        /// When present, rejects stale selections if current revision differs.
        expected_revision: Option<u64>,
    },
    /// Commit the current raw composition text as-is and reset (`Enter`).
    CommitRaw,
    /// Clear current composition without committing (`Escape` / focus out).
    Reset,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ServerMessage {
    /// Echoes [`ClientMessage::request_id`].
    pub request_id: u64,
    pub payload: Response,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum Response {
    Error(String),
    Pong {
        engine_version: String,
        protocol_version: u32,
    },
    SessionOpened {
        session_id: u64,
    },
    Ack,
    SessionState(SessionState),
}
