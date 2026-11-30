// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 The Grimoire Authors

//! The catalog browser TUI.
//!
//! Decision logic is split out of the terminal so it is unit-testable
//! without a TTY: [`state`] holds the screen model and pure transitions
//! (no ratatui / crossterm / I/O imports), [`event`] maps inputs to
//! actions (pure), [`detail`] builds the detail pane's semantic content
//! and scroll geometry (pure, shared by state and render), [`confirm`]
//! holds the confirm popup's geometry (pure, shared the same way), [`render`] is
//! a thin pure projection of state into a plain [`render::RenderModel`]
//! plus the only ratatui-specific draw
//! function, and [`app`] owns the terminal, the async catalog load, and
//! the event loop — the one place the render loop and raw mode live, and
//! the one place excluded from acceptance tests.
//!
//! [`update_check`] adds background async update checks: its decisions
//! (eligibility, outdated derivation, debounce) are pure and headlessly
//! tested, while its spawn helpers — the only impure surface besides
//! [`app`] — run the bounded background tasks.
//!
//! [`companion`] / [`companion_fetch`] add the detail pane's live
//! repository-companion read: the README, CHANGELOG, and support channels
//! that the disk-cached browse catalog cannot carry — the docs because they
//! are layer content rather than annotations, the channels because they are
//! repository-level and mutable.
//!
//! [`adoption`] proves the lock's unrecorded outputs in a background task, as
//! `grim status` does; the event loop commits what it proved between actions.
//!
//! When the session has no project scope, the scope key offers to create
//! one in place through the same confirm popup the batch actions use.

pub mod adoption;
pub mod app;
pub mod bundle_member_fetch;
pub mod bundle_members;
pub mod companion;
pub mod companion_fetch;
pub mod config_dialog;
pub mod confirm;
pub mod detail;
pub mod event;
pub mod failure;
pub mod install_progress;
pub mod list_popup;
pub mod markdown;
pub mod registry_form;
pub mod render;
pub mod state;
pub mod terminal_guard;
pub mod theme;
pub mod tree;
pub mod update_check;

#[allow(unused_imports)]
pub use event::{TuiAction, TuiInput, handle};
#[allow(unused_imports)]
pub use render::RenderModel;
#[allow(unused_imports)]
pub use state::{Mode, TuiState};
#[allow(unused_imports)]
pub use update_check::{CheckMsg, UpdateChecker};
