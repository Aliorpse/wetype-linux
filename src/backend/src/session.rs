//! Managed IME session over [`crate::ffi::SessionHandle`].
//!
//! Tracks composition state (`raw`, `editable_begin`, `cursor`, `candidates`,
//! `commits`), supports in-place reconfiguration, and exposes atomic snapshots
//! via [`Session::take_snapshot`].
//!
//! # Locking invariant
//!
//! Engine calls (`process_input`, `select_candidate`, `drop_last`, `reset`, ...)
//! invoke the listener callback synchronously on the calling thread. Never hold
//! `self.state` locked across any call into `self.handle`.

use std::sync::{Arc, Mutex, MutexGuard};

use anyhow::Result;
use wetype_common::{SessionConfig, SessionSnapshot};

use crate::ffi::{Candidate, PendingSegment, SessionEvent, SessionHandle, WetypeEngine};

const MAX_PREEDIT_LEN: usize = 128;
const MAX_SELECTED_LEN: usize = 384;
const MAX_DISPLAY_CANDIDATES: usize = 50;

fn lock_state(state: &Mutex<CompositionState>) -> MutexGuard<'_, CompositionState> {
    state.lock().unwrap_or_else(|err| err.into_inner())
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct StoredCandidate {
    text: String,
    id: Vec<u8>,
}

#[derive(Default)]
struct CompositionState {
    revision: u64,
    candidates: Vec<StoredCandidate>,
    /// Raw unsegmented composition (`selected + editable`).
    raw: String,
    /// Byte offset in `raw` where the editable pinyin tail begins (`selected().len()`).
    editable_begin: usize,
    /// Byte cursor offset in `raw` (`editable_begin..=raw.len()`).
    cursor: usize,
    display_preedit: String,
    display_cursor: usize,
    cursor_stops: Vec<usize>,
    commits: Vec<String>,
}

impl CompositionState {
    #[inline]
    fn is_composing(&self) -> bool {
        !self.raw.is_empty() || !self.display_preedit.is_empty()
    }
    #[inline]
    fn selected(&self) -> &str {
        &self.raw[..self.editable_begin]
    }

    #[inline]
    fn editable(&self) -> &str {
        &self.raw[self.editable_begin..]
    }

    /// Convert a byte offset `pos` in `raw` (`editable_begin..=raw.len()`) into
    /// the reverse offset expected by `wxime_reset_internal_cursor`.
    #[inline]
    fn reverse_cursor(&self, pos: usize) -> u32 {
        self.raw.len().saturating_sub(pos) as u32
    }

    fn clear_composition(&mut self) {
        self.candidates.clear();
        self.raw.clear();
        self.editable_begin = 0;
        self.cursor = 0;
        self.display_preedit.clear();
        self.display_cursor = 0;
        self.cursor_stops.clear();
    }

    fn clear_if_idle(&mut self) {
        if !self.is_composing() {
            let had_candidates = !self.candidates.is_empty();
            self.clear_composition();
            if had_candidates {
                self.revision = self.revision.wrapping_add(1);
            }
        }
    }

    fn apply_event(&mut self, event: SessionEvent) {
        match event {
            SessionEvent::CandidatesUpdated(candidates) => {
                self.candidates = expand_candidates(candidates);
                self.revision = self.revision.wrapping_add(1);
            }
            SessionEvent::Commit(text) => {
                if !text.is_empty() {
                    self.commits.push(text);
                    let prefix = self.editable_begin;
                    if prefix > 0 {
                        // Trim the committed selected prefix from `raw`,
                        // `display_preedit`, `cursor`, and `cursor_stops`
                        // together so offsets stay valid without a trailing PendingInput.
                        self.raw.drain(..prefix);
                        self.editable_begin = 0;
                        self.cursor = self.cursor.saturating_sub(prefix);
                        if self.display_preedit.is_char_boundary(prefix) {
                            self.display_preedit.drain(..prefix);
                            self.display_cursor = self.display_cursor.saturating_sub(prefix);
                        }
                        self.cursor_stops.retain_mut(|stop| {
                            if *stop >= prefix {
                                *stop -= prefix;
                                true
                            } else {
                                false
                            }
                        });
                    }
                }
            }
            SessionEvent::PendingInput(segments) => {
                apply_pending_segments(self, &segments);
                self.clear_if_idle();
            }
        }
    }
}

/// Managed WeType session holding a replaceable [`SessionHandle`] and its
/// [`CompositionState`].
pub struct Session<'e> {
    engine: &'e WetypeEngine,
    handle: SessionHandle<'e>,
    state: Arc<Mutex<CompositionState>>,
}

impl<'e> Session<'e> {
    /// Open a new session with a validated [`SessionConfig`].
    pub fn open(engine: &'e WetypeEngine, config: &SessionConfig) -> Result<Self> {
        let state = Arc::new(Mutex::new(CompositionState::default()));
        let handle = Self::spawn_handle(engine, config, Arc::clone(&state))?;
        Ok(Self {
            engine,
            handle,
            state,
        })
    }

    fn spawn_handle(
        engine: &'e WetypeEngine,
        config: &SessionConfig,
        listener_state: Arc<Mutex<CompositionState>>,
    ) -> Result<SessionHandle<'e>> {
        engine.open_session(config, move |event| {
            lock_state(&listener_state).apply_event(event);
        })
    }

    fn lock_state(&self) -> MutexGuard<'_, CompositionState> {
        lock_state(&self.state)
    }

    /// Replace the underlying [`SessionHandle`] with a new one using `config`,
    /// committing any selected prefix and replaying the editable preedit and
    /// cursor position.
    pub fn reconfigure(&mut self, config: &SessionConfig) -> Result<()> {
        let new_state = Arc::new(Mutex::new(CompositionState::default()));
        let new_handle = Self::spawn_handle(self.engine, config, Arc::clone(&new_state))?;

        // Snapshot composition state before destroying the old handle so
        // teardown callbacks cannot clear fields we need to replay.
        let (mut commits, restore_input, restore_cursor, next_revision) = {
            let mut old = self.lock_state();
            let mut commits = std::mem::take(&mut old.commits);
            let editable = old.editable();
            // Commit any leading non-ASCII prefix together with `selected()`,
            // replaying only the ASCII key tail into the new session.
            let ascii_start = editable
                .find(|c: char| c.is_ascii())
                .unwrap_or(editable.len());
            let commit_end = old.editable_begin + ascii_start;
            if commit_end > 0 {
                commits.push(old.raw[..commit_end].to_owned());
            }
            let input = editable[ascii_start..].to_owned();
            let cursor_rel = old.cursor.saturating_sub(commit_end);
            let next_revision = old.revision.wrapping_add(1);
            (commits, input, cursor_rel, next_revision)
        };

        // Destroy the old handle while `self.state` still points to the old
        // state, then drain any commits emitted during teardown.
        self.handle = new_handle;
        commits.append(&mut self.lock_state().commits);

        {
            let mut state = lock_state(&new_state);
            commits.append(&mut state.commits);
            state.commits = commits;
            state.revision = next_revision;
        }
        self.state = new_state;

        for ch in restore_input.chars() {
            self.process_key(ch);
        }

        let reverse_pos = {
            let guard = self.lock_state();
            let target = guard
                .raw
                .floor_char_boundary((guard.editable_begin + restore_cursor).min(guard.raw.len()));
            (target != guard.raw.len()).then(|| guard.reverse_cursor(target))
        };
        if let Some(pos) = reverse_pos {
            self.handle.reset_internal_cursor(pos);
        }

        Ok(())
    }

    /// Feed a single printable ASCII character/key into composition
    /// (`wxime_process_input`).
    ///
    /// Returns `true` when the character is consumed (including when ignored
    /// at the composition length limit).
    pub fn process_key(&mut self, ch: char) -> bool {
        if !ch.is_ascii_graphic() {
            return false;
        }
        {
            let guard = self.lock_state();
            if guard.editable().len() >= MAX_PREEDIT_LEN
                || guard.selected().len() >= MAX_SELECTED_LEN
            {
                return true;
            }
        }

        self.handle.process_input(ch)
    }

    /// Delete one character before the cursor, or undo the most recent partial
    /// candidate selection (`Backspace`).
    ///
    /// Consumes the key (`true`) as a no-op when composing at cursor 0 with no
    /// selected prefix.
    pub fn backspace(&mut self) -> bool {
        {
            let guard = self.lock_state();
            if !guard.is_composing() {
                return false;
            }
            if guard.cursor <= guard.editable_begin && guard.selected().is_empty() {
                return true;
            }
        }
        self.handle.drop_last()
    }

    /// Delete one character after the cursor within the editable preedit (`Delete`).
    ///
    /// Moves the engine's internal cursor one character right, invokes
    /// `drop_last`, and restores the cursor if needed. Consumes the key (`true`)
    /// as a no-op when composing at the end of preedit.
    pub fn delete(&mut self) -> bool {
        let (cursor, editable_begin_before, reverse_before) = {
            let guard = self.lock_state();
            if !guard.is_composing() {
                return false;
            }
            let cursor = guard
                .raw
                .floor_char_boundary(guard.cursor.clamp(guard.editable_begin, guard.raw.len()));
            if cursor >= guard.raw.len() {
                return true;
            }
            let next = guard.raw.ceil_char_boundary(cursor + 1);
            (cursor, guard.editable_begin, guard.reverse_cursor(next))
        };

        self.handle.reset_internal_cursor(reverse_before);
        let ok = self.handle.drop_last();
        let reverse_after = {
            let guard = self.lock_state();
            (guard.is_composing()
                && guard.editable_begin == editable_begin_before
                && guard.cursor != cursor)
                .then(|| guard.reverse_cursor(cursor))
        };
        if let Some(pos) = reverse_after {
            self.handle.reset_internal_cursor(pos);
        }
        ok
    }

    /// Move the composition cursor to byte offset `position` within
    /// `SessionSnapshot.preedit` (`selected + editable`).
    pub fn move_cursor(&mut self, position: usize) -> bool {
        let reverse_pos = {
            let guard = self.lock_state();
            if !guard.is_composing()
                || position < guard.editable_begin
                || position > guard.raw.len()
                || !guard.raw.is_char_boundary(position)
            {
                return false;
            }
            guard.reverse_cursor(position)
        };

        self.handle.reset_internal_cursor(reverse_pos);
        true
    }

    /// Select the candidate at `index` from the current candidate list.
    ///
    /// If `expected_revision` is `Some(rev)`, rejects stale selections when
    /// the current revision differs.
    pub fn select_candidate(&mut self, index: usize, expected_revision: Option<u64>) -> bool {
        let selected = {
            let guard = self.lock_state();
            if let Some(expected) = expected_revision
                && guard.revision != expected
            {
                return false;
            }
            guard.candidates.get(index).cloned()
        };
        let Some(cand) = selected else {
            return false;
        };

        // Call outside the lock: synchronous callbacks re-enter `self.state`.
        let ok = self.handle.select_candidate(&cand.text, &cand.id);
        self.lock_state().clear_if_idle();
        ok
    }

    /// Commit the current raw composition text (`selected + editable`) as-is
    /// and reset the session (`Enter`).
    ///
    /// Returns `false` when there is no active composition.
    pub fn commit_raw(&mut self) -> bool {
        let raw = {
            let guard = self.lock_state();
            if !guard.is_composing() {
                return false;
            }
            guard.raw.clone()
        };
        self.reset();
        if !raw.is_empty() {
            self.lock_state().commits.push(raw);
        }
        true
    }

    /// Clear current composition state in both engine and local state without
    /// committing (`Escape` / focus out).
    pub fn reset(&mut self) {
        self.handle.reset();
        let mut guard = self.lock_state();
        guard.clear_composition();
        guard.revision = guard.revision.wrapping_add(1);
    }

    /// Capture a [`SessionSnapshot`] and drain any pending commits accumulated
    /// since the previous call in a single lock acquisition.
    pub fn take_snapshot(&mut self) -> (SessionSnapshot, Vec<String>) {
        let mut guard = self.lock_state();
        let cursor = guard.cursor.clamp(guard.editable_begin, guard.raw.len());

        let snapshot = SessionSnapshot {
            revision: guard.revision,
            candidates: guard.candidates.iter().map(|c| c.text.clone()).collect(),
            preedit: guard.raw.clone(),
            cursor: cursor as u32,
            editable_begin: guard.editable_begin as u32,
            display_preedit: guard.display_preedit.clone(),
            display_cursor: guard.display_cursor as u32,
            cursor_stops: guard.cursor_stops.iter().map(|&s| s as u32).collect(),
        };
        let commits = std::mem::take(&mut guard.commits);

        (snapshot, commits)
    }
}

/// Expand calendar `time_formats` (if present) into selectable display
/// candidates, matching desktop ordering and capped at [`MAX_DISPLAY_CANDIDATES`].
fn expand_candidates(candidates: Vec<Candidate>) -> Vec<StoredCandidate> {
    let mut formats = Vec::new();
    let mut words = Vec::new();

    for cand in candidates {
        if cand.time_formats.is_empty() {
            if words.len() < MAX_DISPLAY_CANDIDATES {
                words.push(StoredCandidate {
                    text: cand.text,
                    id: cand.id,
                });
            }
            continue;
        }

        let remaining = MAX_DISPLAY_CANDIDATES.saturating_sub(formats.len());
        for formatted in cand.time_formats.into_iter().take(remaining) {
            formats.push(StoredCandidate {
                text: formatted,
                id: cand.id.clone(),
            });
        }
    }

    if formats.is_empty() {
        return words;
    }

    let mut out = Vec::with_capacity((formats.len() + words.len()).min(MAX_DISPLAY_CANDIDATES));
    let mut words = words.into_iter();
    out.extend(words.next());
    out.extend(formats);
    out.extend(words);
    out.truncate(MAX_DISPLAY_CANDIDATES);
    out
}

fn apply_pending_segments(state: &mut CompositionState, segments: &[PendingSegment]) {
    let mut raw = String::new();
    let mut editable_begin = 0usize;
    let mut display = String::new();
    let mut stops = vec![0usize];
    let mut cursor = None;
    let mut display_cursor = None;

    for seg in segments {
        match seg {
            PendingSegment::SelectedText(text) => {
                raw.push_str(text);
                editable_begin = raw.len();
                display.push_str(text);
                stops.clear();
                stops.push(editable_begin);
            }
            PendingSegment::ExactlyMatch(text) => {
                raw.push_str(text);
                display.push_str(text);
            }
            PendingSegment::Deletion(b)
            | PendingSegment::Replacement(b)
            | PendingSegment::Exchange(b) => {
                if *b != 0 {
                    let ch = char::from(*b);
                    raw.push(ch);
                    display.push(ch);
                }
            }
            PendingSegment::Separator { explicit } => {
                if stops.last().copied() != Some(raw.len()) {
                    stops.push(raw.len());
                }
                display.push('\'');
                if *explicit {
                    raw.push('\'');
                }
            }
            PendingSegment::InternalCursor => {
                cursor = Some(raw.len());
                display_cursor = Some(display.len());
            }
            PendingSegment::Insertion | PendingSegment::Unknown(_) => {}
        }
    }

    if raw.is_empty() && display.is_empty() {
        stops.clear();
    }
    state.cursor = cursor.unwrap_or(raw.len()).max(editable_begin);
    state.display_cursor = display_cursor.unwrap_or(display.len());
    state.raw = raw;
    state.editable_begin = editable_begin;
    state.display_preedit = display;
    state.cursor_stops = stops;
}
