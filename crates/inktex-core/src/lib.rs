//! Platform-independent core of the InkTeX input method.
//!
//! Synchronous and free of I/O: frontends (IBus, fcitx5, and later other
//! platforms) translate their framework's events into calls here and render
//! what comes back. See `doc/design/architecture.md`.

pub mod erase;
pub mod formula;
pub mod ink;
pub mod keysym;
pub mod padkeys;
pub mod placement;
pub mod preview;
pub mod render;
pub mod session;
pub mod shortcut;
pub mod symbols;
pub mod tablet;
pub mod tex;
pub mod view;

pub use tex::{Candidate, Key, KeyResult, Modifiers, TexConfig, TexMode};
