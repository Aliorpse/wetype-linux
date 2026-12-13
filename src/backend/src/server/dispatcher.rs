//! IPC protocol dispatcher and active session table.
//!
//! Routes [`ClientMessage`] requests to managed [`Session`] instances,
//! allocating monotonic `session_id`s starting at 1 and enforcing
//! [`MAX_SESSIONS`].

use std::collections::HashMap;

use wetype_common::{
    ClientMessage, InputMethod, PROTOCOL_VERSION, Request, Response, ServerMessage, SessionAction,
    SessionConfig, SessionState,
};

use crate::ffi::WetypeEngine;
use crate::session::Session;
use crate::setup::DictCatalog;

pub(super) const MAX_SESSIONS: usize = 64;

/// Result of dispatching a single [`ClientMessage`].
pub(super) enum DispatchResult {
    Reply(ServerMessage),
    Shutdown(ServerMessage),
}

/// Protocol dispatcher owning all active logical sessions for the current
/// client connection.
pub(super) struct Dispatcher<'e> {
    engine: &'e WetypeEngine,
    dicts: DictCatalog,
    engine_version: String,
    next_session_id: u64,
    sessions: HashMap<u64, Session<'e>>,
}

impl<'e> Dispatcher<'e> {
    pub fn new(engine: &'e WetypeEngine, dicts: DictCatalog) -> Self {
        Self {
            engine,
            dicts,
            engine_version: engine.get_version(),
            next_session_id: 1,
            sessions: HashMap::new(),
        }
    }

    pub fn dispatch(&mut self, msg: ClientMessage) -> DispatchResult {
        let request_id = msg.request_id;
        let payload = match msg.payload {
            Request::Shutdown => {
                return DispatchResult::Shutdown(ServerMessage {
                    request_id,
                    payload: Response::Ack,
                });
            }
            Request::Ping => Response::Pong {
                engine_version: self.engine_version.clone(),
                protocol_version: PROTOCOL_VERSION,
            },
            Request::OpenSession(config) => self.handle_open_session(&config),
            Request::CloseSession { session_id } => self.handle_close_session(session_id),
            Request::Session { session_id, action } => {
                self.handle_session_action(session_id, action)
            }
        };

        DispatchResult::Reply(ServerMessage {
            request_id,
            payload,
        })
    }

    /// Destroy all active sessions. Returns the number removed.
    pub fn clear_sessions(&mut self) -> usize {
        let count = self.sessions.len();
        self.sessions.clear();
        count
    }

    fn alloc_session_id(&mut self) -> u64 {
        let id = self.next_session_id;
        self.next_session_id += 1;
        id
    }

    fn handle_open_session(&mut self, config: &SessionConfig) -> Response {
        if self.sessions.len() >= MAX_SESSIONS {
            return Response::Error(format!("session limit ({MAX_SESSIONS}) reached"));
        }

        if let InputMethod::Wubi(wubi) = &config.input_method
            && let Err(err) = self.dicts.ensure_wubi_solution(self.engine, wubi.solution)
        {
            return Response::Error(format!("failed to configure Wubi dictionary: {err:#}"));
        }

        let session = match Session::open(self.engine, config) {
            Ok(s) => s,
            Err(err) => return Response::Error(format!("failed to open session: {err:#}")),
        };

        let session_id = self.alloc_session_id();
        self.sessions.insert(session_id, session);
        Response::SessionOpened { session_id }
    }

    fn handle_close_session(&mut self, session_id: u64) -> Response {
        if self.sessions.remove(&session_id).is_some() {
            Response::Ack
        } else {
            Response::Error("unknown session_id".into())
        }
    }

    fn handle_session_action(&mut self, session_id: u64, action: SessionAction) -> Response {
        let Some(session) = self.sessions.get_mut(&session_id) else {
            return Response::Error("unknown session_id".into());
        };

        let handled = match action {
            SessionAction::Reconfigure(config) => {
                if let InputMethod::Wubi(wubi) = &config.input_method
                    && let Err(err) = self.dicts.ensure_wubi_solution(self.engine, wubi.solution)
                {
                    return Response::Error(format!("{err:#}"));
                }
                match session.reconfigure(&config) {
                    Ok(()) => true,
                    Err(err) => return Response::Error(format!("{err:#}")),
                }
            }
            SessionAction::ProcessKey(ch) => session.process_key(ch),
            SessionAction::Backspace => session.backspace(),
            SessionAction::Delete => session.delete(),
            SessionAction::MoveCursor(cursor) => session.move_cursor(cursor as usize),
            SessionAction::SelectCandidate {
                index,
                expected_revision,
            } => session.select_candidate(index as usize, expected_revision),
            SessionAction::CommitRaw => session.commit_raw(),
            SessionAction::Reset => {
                session.reset();
                true
            }
        };

        let (snapshot, commits) = session.take_snapshot();
        Response::SessionState(SessionState {
            snapshot,
            commits,
            handled,
        })
    }
}
