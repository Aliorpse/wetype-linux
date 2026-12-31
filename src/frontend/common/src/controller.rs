//! Framework-independent IME input controller and UI state updates.
//!
//! Frontends (IBus, Fcitx5, etc.) translate framework events into [`KeyEvent`]
//! or lifecycle method calls on [`InputController`], then render the returned
//! [`UiUpdate`] onto native framework widgets.

use std::sync::Arc;

use wetype_common::{
    DoublePinSolution, SessionAction, SessionConfig, SessionSnapshot, SessionState,
};

use crate::client::BackendRuntime;
use crate::config::{
    CandidateOrientation, FrontendConfig, InputMethodKind, PreeditMode, ToggleKey,
};
use crate::keys::{Key, KeyEvent, Modifiers};
use crate::punctuation::PunctuationState;

/// Preedit presentation ready for IME framework UIs (character offsets).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PreeditView {
    /// Segmented display preedit (`selected + editable`).
    pub text: String,
    /// Cursor position in Unicode scalar values (characters) within `text`.
    pub cursor_chars: u32,
    /// Character offset where the editable tail begins.
    pub editable_begin_chars: u32,
}

/// Candidate list state ready for IME lookup tables.
///
/// Carries the full backend-capped candidate list (at most 50 entries) together
/// with pagination metadata so frontends like IBus can populate `IBusLookupTable`
/// directly (enabling native page navigation arrows in GNOME Shell), while
/// page-oriented frontends can use [`Self::current_page`] and [`Self::cursor_in_page`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CandidatePage {
    /// All candidates for the current composition snapshot.
    pub items: Vec<String>,
    /// Zero-based global index of the highlighted candidate (`0..items.len()`).
    pub cursor: usize,
    /// Configured page size (`1..=9`).
    pub page_size: usize,
    /// Preferred candidate panel orientation.
    pub orientation: CandidateOrientation,
}

impl CandidatePage {
    pub fn page_index(&self) -> usize {
        self.cursor / self.page_size.max(1)
    }

    pub fn cursor_in_page(&self) -> usize {
        self.cursor % self.page_size.max(1)
    }

    pub fn current_page(&self) -> &[String] {
        let size = self.page_size.max(1);
        let start = self.page_index() * size;
        let end = (start + size).min(self.items.len());
        &self.items[start..end]
    }
}

/// Current toggle state for status bars / panel properties.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct StatusInfo {
    pub ascii_mode: bool,
    pub full_width_punctuation: bool,
    pub traditional: bool,
}

/// State transition for a single UI panel (preedit or candidate list).
#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub enum PanelUpdate<T> {
    #[default]
    Unchanged,
    Hide,
    Show(T),
}

/// Differential UI instructions produced by [`InputController`].
#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct UiUpdate {
    /// Committed UTF-8 strings to forward to the client application in order.
    pub commits: Vec<String>,
    /// Inline preedit display transition (inside the client application's input box).
    pub preedit: PanelUpdate<PreeditView>,
    /// Panel preedit / auxiliary text transition (inside the IME candidate popup).
    pub panel_preedit: PanelUpdate<PreeditView>,
    /// Candidate lookup table transition.
    pub candidates: PanelUpdate<CandidatePage>,
    /// Updated panel/tray status when any mode flag changed.
    pub status: Option<StatusInfo>,
}

/// Result of handling a single [`KeyEvent`].
#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct ActionResult {
    /// Whether the IME consumed the key event (`false` forwards it to the app).
    pub handled: bool,
    /// UI updates to apply before returning to the framework.
    pub ui: UiUpdate,
}

impl ActionResult {
    fn pass_through() -> Self {
        Self::default()
    }

    fn consumed(ui: UiUpdate) -> Self {
        Self { handled: true, ui }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ModifierTap {
    ShiftLeft,
    ShiftRight,
    CtrlLeft,
    CtrlRight,
}

impl ModifierTap {
    fn from_key(key: Key) -> Option<Self> {
        match key {
            Key::ShiftLeft => Some(Self::ShiftLeft),
            Key::ShiftRight => Some(Self::ShiftRight),
            Key::ControlLeft => Some(Self::CtrlLeft),
            Key::ControlRight => Some(Self::CtrlRight),
            _ => None,
        }
    }

    fn matches(self, setting: ToggleKey) -> bool {
        match setting {
            ToggleKey::Shift => matches!(self, Self::ShiftLeft | Self::ShiftRight),
            ToggleKey::ShiftLeft => self == Self::ShiftLeft,
            ToggleKey::ShiftRight => self == Self::ShiftRight,
            ToggleKey::Ctrl => matches!(self, Self::CtrlLeft | Self::CtrlRight),
            ToggleKey::CtrlLeft => self == Self::CtrlLeft,
            ToggleKey::CtrlRight => self == Self::CtrlRight,
            ToggleKey::None => false,
        }
    }

    /// True when no unrelated modifier is held alongside this key press.
    fn is_unmodified_press(self, mods: Modifiers) -> bool {
        if mods.alt() || mods.super_key() {
            return false;
        }
        match self {
            Self::ShiftLeft | Self::ShiftRight => !mods.control(),
            Self::CtrlLeft | Self::CtrlRight => !mods.shift(),
        }
    }
}

#[derive(Debug, Clone, Copy)]
struct ActiveSession {
    epoch: u64,
    session_id: u64,
}

/// Stateful per-engine IME controller shared by all Linux frontends.
pub struct InputController {
    runtime: Arc<BackendRuntime>,
    app_name: String,
    config_gen: u64,
    config: FrontendConfig,
    session: Option<ActiveSession>,
    last_session_config: Option<SessionConfig>,

    snapshot: SessionSnapshot,
    candidate_cursor: usize,
    preedit_visible: bool,
    panel_preedit_visible: bool,
    candidates_visible: bool,

    ascii_mode: bool,
    full_width_punctuation: bool,
    traditional: bool,
    punctuation: PunctuationState,
    pending_toggle: Option<ModifierTap>,
}

impl InputController {
    /// Create a new controller bound to the shared [`BackendRuntime`].
    pub fn new(runtime: Arc<BackendRuntime>, app_name: impl Into<String>) -> Self {
        let (config_gen, config) = runtime.initial_config();
        let ascii_mode = config.frontend.default_ascii;
        let full_width_punctuation = config.frontend.full_width_punctuation;
        let traditional = config.engine.traditional;

        Self {
            runtime,
            app_name: app_name.into(),
            config_gen,
            config,
            session: None,
            last_session_config: None,
            snapshot: SessionSnapshot::default(),
            candidate_cursor: 0,
            preedit_visible: false,
            panel_preedit_visible: false,
            candidates_visible: false,
            ascii_mode,
            full_width_punctuation,
            traditional,
            punctuation: PunctuationState::new(),
            pending_toggle: None,
        }
    }

    pub fn status(&self) -> StatusInfo {
        StatusInfo {
            ascii_mode: self.ascii_mode,
            full_width_punctuation: self.full_width_punctuation,
            traditional: self.traditional,
        }
    }

    pub fn is_composing(&self) -> bool {
        !self.snapshot.preedit.is_empty() || !self.snapshot.display_preedit.is_empty()
    }

    /// Process a normalized key press or release event.
    pub fn process_key(&mut self, ev: KeyEvent) -> ActionResult {
        if ev.is_release() {
            if let Some(tap) = ModifierTap::from_key(ev.key)
                && self.pending_toggle == Some(tap)
            {
                self.pending_toggle = None;
                let ui = self.toggle_ascii_mode();
                // Do not consume modifier release so apps tracking modifier state stay in sync.
                return ActionResult { handled: false, ui };
            }
            return ActionResult::pass_through();
        }

        let mut ui = UiUpdate::default();
        self.sync_config(false, &mut ui);

        // Track standalone Shift / Ctrl press for tap-to-toggle Chinese/English.
        if let Some(tap) = ModifierTap::from_key(ev.key) {
            self.pending_toggle = (tap.is_unmodified_press(ev.modifiers)
                && tap.matches(self.config.frontend.toggle_key))
            .then_some(tap);
            return ActionResult { handled: false, ui };
        }

        // Any other key press cancels a pending modifier-tap toggle.
        self.pending_toggle = None;

        if self.ascii_mode {
            return ActionResult { handled: false, ui };
        }

        // `Ctrl + .` toggles full-width / half-width punctuation in Chinese mode.
        if ev.modifiers.control()
            && !ev.modifiers.shift()
            && !ev.modifiers.alt()
            && !ev.modifiers.super_key()
            && ev.key == Key::Char('.')
        {
            self.full_width_punctuation = !self.full_width_punctuation;
            self.punctuation.clear_digit();
            ui.status = Some(self.status());
            return ActionResult::consumed(ui);
        }

        // Never intercept Ctrl/Alt/Super application shortcuts.
        if ev.modifiers.has_ctrl_alt_super() {
            return ActionResult { handled: false, ui };
        }

        if self.is_composing() {
            self.handle_composing_key(ev, ui)
        } else {
            self.handle_idle_key(ev, ui)
        }
    }

    /// Handle input focus gained (`focus-in` / `enable`).
    pub fn focus_in(&mut self) -> UiUpdate {
        self.pending_toggle = None;
        self.punctuation.clear_digit();
        let mut ui = UiUpdate::default();
        self.sync_config(true, &mut ui);
        ui.status = Some(self.status());
        ui
    }

    /// Handle input focus lost (`focus-out` / `disable`).
    pub fn focus_out(&mut self) -> UiUpdate {
        self.pending_toggle = None;
        self.punctuation.reset();
        let mut ui = UiUpdate::default();
        self.finish_composition(false, &mut ui);
        ui
    }

    /// Handle engine reset (`reset`).
    pub fn reset(&mut self) -> UiUpdate {
        self.pending_toggle = None;
        self.punctuation.clear_digit();
        let mut ui = UiUpdate::default();
        self.finish_composition(false, &mut ui);
        ui
    }

    /// Move to the previous candidate page.
    pub fn page_up(&mut self) -> UiUpdate {
        let mut ui = UiUpdate::default();
        self.page_up_into(&mut ui);
        ui
    }

    /// Move to the next candidate page.
    pub fn page_down(&mut self) -> UiUpdate {
        let mut ui = UiUpdate::default();
        self.page_down_into(&mut ui);
        ui
    }

    /// Move candidate highlight up by one item.
    pub fn cursor_up(&mut self) -> UiUpdate {
        let mut ui = UiUpdate::default();
        self.cursor_up_into(&mut ui);
        ui
    }

    /// Move candidate highlight down by one item.
    pub fn cursor_down(&mut self) -> UiUpdate {
        let mut ui = UiUpdate::default();
        self.cursor_down_into(&mut ui);
        ui
    }

    /// Select candidate at zero-based index within the current page (e.g. mouse click).
    pub fn select_candidate_in_page(&mut self, index_in_page: usize) -> UiUpdate {
        let mut ui = UiUpdate::default();
        self.select_in_page_into(index_in_page, &mut ui);
        ui
    }

    /// Toggle Chinese / English (ASCII) input mode.
    pub fn toggle_ascii_mode(&mut self) -> UiUpdate {
        let mut ui = UiUpdate::default();
        self.ascii_mode = !self.ascii_mode;
        self.punctuation.clear_digit();
        if self.ascii_mode {
            self.finish_composition(self.config.frontend.toggle_commit_raw, &mut ui);
        }
        ui.status = Some(self.status());
        ui
    }

    /// Toggle full-width / half-width Chinese punctuation.
    pub fn toggle_punctuation(&mut self) -> UiUpdate {
        self.full_width_punctuation = !self.full_width_punctuation;
        self.punctuation.clear_digit();
        UiUpdate {
            status: Some(self.status()),
            ..UiUpdate::default()
        }
    }

    /// Toggle Simplified / Traditional Chinese output and reconfigure the session.
    pub fn toggle_traditional(&mut self) -> UiUpdate {
        self.traditional = !self.traditional;
        let mut ui = UiUpdate::default();
        self.reconfigure_if_needed(&mut ui);
        ui.status = Some(self.status());
        ui
    }

    /// Close the backend session explicitly (idempotent; also called on `Drop`).
    pub fn close(&mut self) {
        if let Some(session) = self.session.take() {
            self.runtime
                .close_session(session.epoch, session.session_id);
        }
    }

    fn handle_idle_key(&mut self, ev: KeyEvent, mut ui: UiUpdate) -> ActionResult {
        if ev.modifiers.caps_lock() {
            return ActionResult { handled: false, ui };
        }

        match ev.key {
            Key::Char(ch) if ch.is_ascii_lowercase() && !ev.modifiers.shift() => {
                self.punctuation.clear_digit();
                let handled = self.dispatch_action(SessionAction::ProcessKey(ch), &mut ui);
                ActionResult { handled, ui }
            }
            Key::Char(ch) if ch.is_ascii_digit() => {
                self.punctuation.note_digit();
                ActionResult { handled: false, ui }
            }
            Key::Char(ch) if self.full_width_punctuation => {
                if let Some(mapped) = self.punctuation.map(ch) {
                    ui.commits.push(mapped.to_owned());
                    return ActionResult::consumed(ui);
                }
                ActionResult { handled: false, ui }
            }
            _ => {
                self.punctuation.clear_digit();
                ActionResult { handled: false, ui }
            }
        }
    }

    fn handle_composing_key(&mut self, ev: KeyEvent, mut ui: UiUpdate) -> ActionResult {
        match ev.key {
            Key::Escape => self.finish_composition(false, &mut ui),
            Key::Enter => self.finish_composition(true, &mut ui),
            Key::Space => self.commit_highlighted(&mut ui),
            Key::Backspace => {
                self.dispatch_action(SessionAction::Backspace, &mut ui);
            }
            Key::Delete => {
                self.dispatch_action(SessionAction::Delete, &mut ui);
            }
            Key::Left => self.move_preedit_cursor_left(&mut ui),
            Key::Right => self.move_preedit_cursor_right(&mut ui),
            Key::Home => {
                let target = self.snapshot.editable_begin;
                if target != self.snapshot.cursor {
                    self.dispatch_action(SessionAction::MoveCursor(target), &mut ui);
                }
            }
            Key::End => {
                let target = self.snapshot.preedit.len() as u32;
                if target != self.snapshot.cursor {
                    self.dispatch_action(SessionAction::MoveCursor(target), &mut ui);
                }
            }
            Key::Up | Key::PageUp | Key::Char('-') => self.page_up_into(&mut ui),
            Key::Down | Key::PageDown | Key::Char('=') => self.page_down_into(&mut ui),
            Key::Char(',') if self.config.frontend.comma_period_paging => {
                self.page_up_into(&mut ui);
            }
            Key::Char('.') if self.config.frontend.comma_period_paging => {
                self.page_down_into(&mut ui);
            }
            Key::Char(ch @ '1'..='9') if usize::from(ch as u8 - b'1') < self.page_size() => {
                self.select_in_page_into(usize::from(ch as u8 - b'1'), &mut ui);
            }
            // Syllable separator (`xi'an`), alphabetic composition input, and
            // `;` in Double Pinyin layouts that map `;` to `ing`.
            Key::Char(ch)
                if ch.is_ascii_alphabetic()
                    || ch == '\''
                    || (ch == ';' && self.uses_semicolon_code()) =>
            {
                self.dispatch_action(SessionAction::ProcessKey(ch), &mut ui);
            }
            // Any other printable ASCII while composing commits the highlighted
            // candidate and appends the character (or mapped Chinese punctuation).
            Key::Char(ch) if ch.is_ascii_graphic() => {
                self.commit_highlighted(&mut ui);
                if !self.is_composing() {
                    if ch.is_ascii_digit() {
                        self.punctuation.note_digit();
                        ui.commits.push(ch.to_string());
                    } else if self.full_width_punctuation
                        && let Some(mapped) = self.punctuation.map(ch)
                    {
                        ui.commits.push(mapped.to_owned());
                    } else {
                        self.punctuation.clear_digit();
                        ui.commits.push(ch.to_string());
                    }
                }
            }
            // Absorb Tab while composing so focus doesn't jump away unexpectedly.
            Key::Tab => {}
            _ => return ActionResult { handled: false, ui },
        }
        ActionResult::consumed(ui)
    }

    fn page_up_into(&mut self, ui: &mut UiUpdate) {
        let size = self.page_size();
        let page = self.candidate_cursor / size;
        if page == 0 {
            return;
        }
        self.set_candidate_cursor((page - 1) * size, ui);
    }

    fn page_down_into(&mut self, ui: &mut UiUpdate) {
        let size = self.page_size();
        let next = (self.candidate_cursor / size + 1) * size;
        if next >= self.snapshot.candidates.len() {
            return;
        }
        self.set_candidate_cursor(next, ui);
    }

    fn cursor_up_into(&mut self, ui: &mut UiUpdate) {
        if self.candidate_cursor == 0 {
            return;
        }
        self.set_candidate_cursor(self.candidate_cursor - 1, ui);
    }

    fn cursor_down_into(&mut self, ui: &mut UiUpdate) {
        if self.candidate_cursor + 1 >= self.snapshot.candidates.len() {
            return;
        }
        self.set_candidate_cursor(self.candidate_cursor + 1, ui);
    }

    fn set_candidate_cursor(&mut self, cursor: usize, ui: &mut UiUpdate) {
        self.candidate_cursor = cursor;
        self.emit_candidates(ui);
        if self.config.frontend.preedit_mode == PreeditMode::Both
            && let Some(raw) = self.build_raw_preedit_view()
        {
            let inline = self.build_candidate_preedit_view(raw);
            update_panel(&mut self.preedit_visible, &mut ui.preedit, Some(inline));
        }
    }

    fn select_in_page_into(&mut self, index_in_page: usize, ui: &mut UiUpdate) {
        let size = self.page_size();
        if index_in_page >= size {
            return;
        }
        let global_idx = (self.candidate_cursor / size) * size + index_in_page;
        if global_idx >= self.snapshot.candidates.len() {
            return;
        }
        self.select_global(global_idx, ui);
    }

    fn commit_highlighted(&mut self, ui: &mut UiUpdate) {
        if self.snapshot.candidates.is_empty() {
            self.dispatch_action(SessionAction::CommitRaw, ui);
        } else {
            let idx = self
                .candidate_cursor
                .min(self.snapshot.candidates.len() - 1);
            self.select_global(idx, ui);
        }
    }

    fn select_global(&mut self, index: usize, ui: &mut UiUpdate) {
        let revision = self.snapshot.revision;
        self.dispatch_action(
            SessionAction::SelectCandidate {
                index: index as u32,
                expected_revision: Some(revision),
            },
            ui,
        );
    }

    fn move_preedit_cursor_left(&mut self, ui: &mut UiUpdate) {
        let editable_begin = self.snapshot.editable_begin as usize;
        let cur =
            (self.snapshot.cursor as usize).clamp(editable_begin, self.snapshot.preedit.len());
        if cur <= editable_begin {
            return;
        }
        let target = self
            .snapshot
            .preedit
            .floor_char_boundary(cur - 1)
            .max(editable_begin);
        self.dispatch_action(SessionAction::MoveCursor(target as u32), ui);
    }

    fn move_preedit_cursor_right(&mut self, ui: &mut UiUpdate) {
        let editable_begin = self.snapshot.editable_begin as usize;
        let len = self.snapshot.preedit.len();
        let cur = (self.snapshot.cursor as usize).clamp(editable_begin, len);
        if cur >= len {
            return;
        }
        let target = self.snapshot.preedit.ceil_char_boundary(cur + 1).min(len);
        self.dispatch_action(SessionAction::MoveCursor(target as u32), ui);
    }

    fn finish_composition(&mut self, commit_raw: bool, ui: &mut UiUpdate) {
        if self.is_composing() {
            let action = if commit_raw {
                SessionAction::CommitRaw
            } else {
                SessionAction::Reset
            };
            self.dispatch_action(action, ui);
        }
        self.clear_local_ui(ui);
    }

    fn sync_config(&mut self, force_stat: bool, ui: &mut UiUpdate) {
        let Some((generation, new_cfg)) = self.runtime.config_if_newer(self.config_gen, force_stat)
        else {
            return;
        };
        let old_cfg = std::mem::replace(&mut self.config, new_cfg);
        self.config_gen = generation;

        let mut status_changed = false;
        if self.config.frontend.full_width_punctuation != old_cfg.frontend.full_width_punctuation {
            self.full_width_punctuation = self.config.frontend.full_width_punctuation;
            status_changed = true;
        }
        if self.config.engine.traditional != old_cfg.engine.traditional {
            self.traditional = self.config.engine.traditional;
            status_changed = true;
        }

        self.reconfigure_if_needed(ui);

        if self.preedit_visible || self.panel_preedit_visible || self.is_composing() {
            self.clamp_cursor();
            self.emit_preedit(ui);
        }
        if self.candidates_visible {
            self.clamp_cursor();
            self.emit_candidates(ui);
        }
        if status_changed {
            ui.status = Some(self.status());
        }
    }

    fn current_session_config(&self) -> SessionConfig {
        self.config
            .to_session_config(self.app_name.clone(), self.traditional)
    }

    fn reconfigure_if_needed(&mut self, ui: &mut UiUpdate) {
        if self.session.is_none() {
            return;
        }
        let desired = self.current_session_config();
        if self.last_session_config.as_ref() == Some(&desired) {
            return;
        }
        self.last_session_config = Some(desired.clone());
        self.dispatch_action(SessionAction::Reconfigure(desired), ui);
    }

    fn ensure_session(&mut self) -> Option<ActiveSession> {
        if let Some(session) = self.session {
            return Some(session);
        }
        let cfg = self.current_session_config();
        match self.runtime.open_session(cfg.clone()) {
            Ok((epoch, session_id)) => {
                let active = ActiveSession { epoch, session_id };
                self.session = Some(active);
                self.last_session_config = Some(cfg);
                Some(active)
            }
            Err(err) => {
                tracing::error!(%err, "failed to open wetype-backend session");
                None
            }
        }
    }

    fn dispatch_action(&mut self, action: SessionAction, ui: &mut UiUpdate) -> bool {
        let Some(active) = self.ensure_session() else {
            self.clear_local_ui(ui);
            return false;
        };

        match self
            .runtime
            .session_action(active.epoch, active.session_id, action.clone())
        {
            Ok(state) => self.apply_session_state(state, ui),
            Err(err) => {
                tracing::warn!(%err, "backend session action failed; reopening session");
                self.close();
                self.last_session_config = None;
                if matches!(action, SessionAction::ProcessKey(_))
                    && !self.is_composing()
                    && let Some(fresh) = self.ensure_session()
                    && let Ok(state) =
                        self.runtime
                            .session_action(fresh.epoch, fresh.session_id, action)
                {
                    return self.apply_session_state(state, ui);
                }
                self.clear_local_ui(ui);
                false
            }
        }
    }

    fn apply_session_state(&mut self, state: SessionState, ui: &mut UiUpdate) -> bool {
        if !state.commits.is_empty() {
            self.punctuation.clear_digit();
            ui.commits.extend(state.commits);
        }

        let revision_changed = state.snapshot.revision != self.snapshot.revision;
        self.snapshot = state.snapshot;
        if revision_changed {
            self.candidate_cursor = 0;
        } else {
            self.clamp_cursor();
        }

        self.emit_preedit(ui);
        self.emit_candidates(ui);
        state.handled
    }

    fn clear_local_ui(&mut self, ui: &mut UiUpdate) {
        self.snapshot = SessionSnapshot::default();
        self.candidate_cursor = 0;
        update_panel(&mut self.preedit_visible, &mut ui.preedit, None);
        update_panel(&mut self.panel_preedit_visible, &mut ui.panel_preedit, None);
        update_panel(&mut self.candidates_visible, &mut ui.candidates, None);
    }

    fn emit_preedit(&mut self, ui: &mut UiUpdate) {
        let (inline, panel) = match self.build_raw_preedit_view() {
            None => (None, None),
            Some(raw) => match self.config.frontend.preedit_mode {
                PreeditMode::Inline => (Some(raw), None),
                PreeditMode::Panel => (None, Some(raw)),
                PreeditMode::Both => {
                    let inline = self.build_candidate_preedit_view(raw.clone());
                    (Some(inline), Some(raw))
                }
            },
        };
        update_panel(&mut self.preedit_visible, &mut ui.preedit, inline);
        update_panel(
            &mut self.panel_preedit_visible,
            &mut ui.panel_preedit,
            panel,
        );
    }

    fn build_raw_preedit_view(&self) -> Option<PreeditView> {
        let (text, cursor_byte) = if !self.snapshot.display_preedit.is_empty() {
            (
                &self.snapshot.display_preedit,
                self.snapshot.display_cursor as usize,
            )
        } else {
            (&self.snapshot.preedit, self.snapshot.cursor as usize)
        };
        if text.is_empty() {
            return None;
        }
        Some(PreeditView {
            text: text.to_owned(),
            cursor_chars: byte_to_char_offset(text, cursor_byte),
            editable_begin_chars: byte_to_char_offset(text, self.snapshot.editable_begin as usize),
        })
    }

    fn build_candidate_preedit_view(&self, fallback: PreeditView) -> PreeditView {
        let Some(candidate) = self.snapshot.candidates.get(self.candidate_cursor) else {
            return fallback;
        };
        let editable_begin = self.snapshot.preedit.floor_char_boundary(
            (self.snapshot.editable_begin as usize).min(self.snapshot.preedit.len()),
        );
        let selected = &self.snapshot.preedit[..editable_begin];
        let editable_begin_chars = selected.chars().count() as u32;
        let mut text = String::with_capacity(selected.len() + candidate.len());
        text.push_str(selected);
        text.push_str(candidate);
        let cursor_chars = text.chars().count() as u32;
        PreeditView {
            text,
            cursor_chars,
            editable_begin_chars,
        }
    }

    fn emit_candidates(&mut self, ui: &mut UiUpdate) {
        let page = if self.snapshot.candidates.is_empty() {
            None
        } else {
            self.clamp_cursor();
            Some(CandidatePage {
                items: self.snapshot.candidates.clone(),
                cursor: self.candidate_cursor,
                page_size: self.page_size(),
                orientation: self.config.frontend.orientation,
            })
        };
        update_panel(&mut self.candidates_visible, &mut ui.candidates, page);
    }

    fn page_size(&self) -> usize {
        self.config.frontend.clamped_page_size()
    }

    fn clamp_cursor(&mut self) {
        self.candidate_cursor = self
            .candidate_cursor
            .min(self.snapshot.candidates.len().saturating_sub(1));
    }

    fn uses_semicolon_code(&self) -> bool {
        self.config.engine.input_method == InputMethodKind::DoublePin
            && matches!(
                self.config.engine.double_pin_solution,
                DoublePinSolution::Microsoft | DoublePinSolution::Sogou
            )
    }
}

impl Drop for InputController {
    fn drop(&mut self) {
        self.close();
    }
}

fn update_panel<T>(visible: &mut bool, slot: &mut PanelUpdate<T>, next: Option<T>) {
    match next {
        Some(view) => {
            *visible = true;
            *slot = PanelUpdate::Show(view);
        }
        None if *visible => {
            *visible = false;
            *slot = PanelUpdate::Hide;
        }
        None => {}
    }
}

fn byte_to_char_offset(s: &str, byte_offset: usize) -> u32 {
    let clamped = s.floor_char_boundary(byte_offset.min(s.len()));
    s[..clamped].chars().count() as u32
}
