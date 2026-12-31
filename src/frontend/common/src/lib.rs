//! Shared frontend infrastructure for WeType Linux IME frontends (IBus, Fcitx5, ...).
//!
//! Provides standard path resolution, `config.toml` hot-reloading, managed
//! `wetype-backend.exe` lifecycle and IPC transport, Chinese punctuation
//! mapping, and a framework-agnostic [`InputController`].

pub mod client;
pub mod config;
pub mod controller;
pub mod keys;
pub mod paths;
pub mod punctuation;

pub use self::client::BackendRuntime;
pub use self::config::{CandidateOrientation, FrontendConfig, PreeditMode, ToggleKey};
pub use self::controller::{
    ActionResult, CandidatePage, InputController, PanelUpdate, PreeditView, StatusInfo, UiUpdate,
};
pub use self::keys::{Key, KeyEvent, Modifiers};
pub use self::paths::{WetypePaths, linux_path_to_wine};
