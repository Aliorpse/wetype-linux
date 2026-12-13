//! Shared IPC configuration, protocol messages, and framing between
//! `wetype-backend` and Linux frontends.

pub mod config;
pub mod framing;
pub mod protocol;

pub use self::config::{
    DoublePinConfig, DoublePinSolution, FuzzyPinyin, InputMethod, LocalEmojiConfig, PinyinConfig,
    SessionConfig, SmartCorrection, TraditionalMode, WubiConfig, WubiSolution,
};
pub use self::framing::FrameCodec;
pub use self::protocol::{
    ClientMessage, Request, Response, ServerMessage, SessionAction, SessionSnapshot, SessionState,
};

/// Wire protocol version reported in [`Response::Pong`].
pub const PROTOCOL_VERSION: u32 = 2;

/// Maximum serialized payload length for length-delimited IPC frames.
pub const MAX_FRAME_LEN: usize = 64 * 1024;
