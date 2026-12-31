//! TOML configuration loading and mtime-based hot reload for WeType frontends.

use std::fs;
use std::path::PathBuf;
use std::time::{Duration, Instant, SystemTime};

use serde::{Deserialize, Serialize};
use wetype_common::{
    DoublePinConfig, DoublePinSolution, FuzzyPinyin, InputMethod, LocalEmojiConfig, PinyinConfig,
    SessionConfig, SmartCorrection, TraditionalMode, WubiConfig,
};

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CandidateOrientation {
    #[default]
    Horizontal,
    Vertical,
    System,
}

/// Where preedit text is displayed during composition.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PreeditMode {
    /// Show composition letters inline inside the client input box.
    #[default]
    Inline,
    /// Show composition letters in the IME candidate panel only.
    Panel,
    /// Show composition letters in the IME panel and the highlighted candidate inline.
    Both,
}

/// Modifier key tap used to toggle Chinese / English (ASCII) mode.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ToggleKey {
    #[default]
    Shift,
    ShiftLeft,
    ShiftRight,
    Ctrl,
    CtrlLeft,
    CtrlRight,
    None,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct FrontendBehavior {
    pub page_size: usize,
    pub orientation: CandidateOrientation,
    pub preedit_mode: PreeditMode,
    pub default_ascii: bool,
    pub toggle_key: ToggleKey,
    pub toggle_commit_raw: bool,
    pub full_width_punctuation: bool,
    pub comma_period_paging: bool,
}

impl Default for FrontendBehavior {
    fn default() -> Self {
        Self {
            page_size: 5,
            orientation: CandidateOrientation::Horizontal,
            preedit_mode: PreeditMode::Inline,
            default_ascii: false,
            toggle_key: ToggleKey::Shift,
            toggle_commit_raw: true,
            full_width_punctuation: true,
            comma_period_paging: true,
        }
    }
}

impl FrontendBehavior {
    pub fn clamped_page_size(&self) -> usize {
        self.page_size.clamp(1, 9)
    }
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum InputMethodKind {
    #[default]
    Pinyin,
    DoublePin,
    Wubi,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct EngineSettings {
    pub input_method: InputMethodKind,
    pub double_pin_solution: DoublePinSolution,
    pub traditional: bool,
    pub disable_user_dict: bool,
    pub calendar_en_alias: bool,
    pub wubi: WubiConfig,
    pub smart_correction: SmartCorrection,
    pub fuzzy_pinyin: FuzzyPinyin,
    pub emoji: LocalEmojiConfig,
}

/// Complete `config.toml` document shared across all WeType frontends.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct FrontendConfig {
    pub frontend: FrontendBehavior,
    pub engine: EngineSettings,
}

impl FrontendConfig {
    /// Convert engine settings into the IPC [`SessionConfig`] expected by `wetype-backend`.
    pub fn to_session_config(&self, app_name: String, traditional: bool) -> SessionConfig {
        let input_method = match self.engine.input_method {
            InputMethodKind::Pinyin => InputMethod::Pinyin(PinyinConfig {
                smart_correction: self.engine.smart_correction,
                fuzzy_pinyin: self.engine.fuzzy_pinyin,
            }),
            InputMethodKind::DoublePin => InputMethod::DoublePin(DoublePinConfig {
                solution: self.engine.double_pin_solution,
                smart_correction: self.engine.smart_correction,
                fuzzy_pinyin: self.engine.fuzzy_pinyin,
            }),
            InputMethodKind::Wubi => InputMethod::Wubi(self.engine.wubi),
        };

        SessionConfig {
            emoji: self.engine.emoji,
            disable_user_dict: self.engine.disable_user_dict,
            traditional: if traditional {
                TraditionalMode::Traditional
            } else {
                TraditionalMode::Simplified
            },
            calendar_en_alias: self.engine.calendar_en_alias,
            app_name,
            input_method,
        }
    }
}

const CONFIG_POLL_INTERVAL: Duration = Duration::from_secs(1);

/// Manages `config.toml` loading and throttled `(mtime, len)` hot reloading.
pub(crate) struct ConfigStore {
    path: PathBuf,
    fingerprint: Option<(SystemTime, u64)>,
    last_checked: Option<Instant>,
    generation: u64,
    config: FrontendConfig,
}

impl ConfigStore {
    /// Load `config.toml` from `path`, falling back to defaults if missing or invalid.
    pub fn load(path: PathBuf) -> Self {
        let mut store = Self {
            path,
            fingerprint: None,
            last_checked: None,
            generation: 0,
            config: FrontendConfig::default(),
        };
        store.reload_if_changed(true);
        store
    }

    pub fn generation(&self) -> u64 {
        self.generation
    }

    pub fn config(&self) -> &FrontendConfig {
        &self.config
    }

    /// Check the config file's `(mtime, len)` fingerprint and reload if it changed.
    ///
    /// When `force` is `false`, `stat()` is skipped if checked within
    /// [`CONFIG_POLL_INTERVAL`].
    pub fn reload_if_changed(&mut self, force: bool) -> bool {
        let now = Instant::now();
        if !force
            && self
                .last_checked
                .is_some_and(|t| now.duration_since(t) < CONFIG_POLL_INTERVAL)
        {
            return false;
        }
        self.last_checked = Some(now);

        let fingerprint = fs::metadata(&self.path)
            .ok()
            .and_then(|m| Some((m.modified().ok()?, m.len())));
        if fingerprint == self.fingerprint {
            return false;
        }
        self.fingerprint = fingerprint;

        let parsed = match fingerprint {
            None => FrontendConfig::default(),
            Some(_) => match fs::read_to_string(&self.path)
                .map_err(anyhow::Error::from)
                .and_then(|text| toml::from_str::<FrontendConfig>(&text).map_err(Into::into))
            {
                Ok(cfg) => cfg,
                Err(err) => {
                    tracing::warn!(
                        path = %self.path.display(),
                        %err,
                        "failed to load config.toml; keeping previous configuration"
                    );
                    return false;
                }
            },
        };

        if parsed == self.config {
            return false;
        }
        self.config = parsed;
        self.generation = self.generation.wrapping_add(1);
        tracing::info!(path = %self.path.display(), "applied updated config.toml");
        true
    }
}
