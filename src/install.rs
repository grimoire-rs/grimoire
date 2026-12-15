// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 The Grimoire Authors

//! Pull → materialize → integrity-gate → record: the grimoire divergence
//! from a plain OCI pull.
//!
//! [`materializer`] is the client-transform seam;
//! [`content_hash`] is the deterministic integrity anchor; [`target`]
//! resolves on-disk install paths; [`install_state`] persists what is
//! installed where; [`installer`] coordinates the per-artifact pass with
//! the local-modification refusal.

pub mod adoption;
pub mod claude_config;
pub mod client_target;
pub mod cline_lock;
pub mod codex_trust;
pub mod content_hash;
pub mod expected_outputs;
pub mod hook_command;
pub mod hook_dispatch;
pub mod hook_launcher;
pub mod hook_registrar;
pub mod ignore_set;
pub mod install_error;
pub mod install_state;
pub mod installer;
pub mod json_config;
pub mod json_splice;
pub mod launcher;
pub mod managed_config;
pub mod materializer;
pub mod mcp_config;
pub mod mod_phase;
pub mod mod_render;
pub mod mod_store;
pub mod mod_validate;
pub mod native;
pub mod native_classes;
pub mod native_elements;
pub mod native_verbatim;
pub mod opencode_config;
pub mod path_anchor;
pub mod progress;
pub mod prune;
pub mod render;
pub mod settings_phase;
pub mod settings_store;
pub mod settings_writer;
pub mod status_badge;
pub mod target;
pub mod toml_splice;
pub mod uninstall;
pub mod vendor;
pub mod vendor_agents;
pub mod vendor_amp;
pub mod vendor_antigravity;
pub mod vendor_claude;
pub mod vendor_cline;
pub mod vendor_codex;
pub mod vendor_copilot;
pub mod vendor_cursor;
pub mod vendor_droid;
pub mod vendor_gemini;
pub mod vendor_goose;
pub mod vendor_junie;
pub mod vendor_kilo;
pub mod vendor_kiro;
pub mod vendor_openclaw;
pub mod vendor_opencode;
pub mod vendor_qoder;
pub mod vendor_warp;
pub mod vendor_zed;

#[allow(unused_imports)]
pub use client_target::{ClientTarget, MaterializedFile};
#[cfg(test)]
#[allow(unused_imports)]
pub use content_hash::content_hash;
#[cfg(test)]
#[allow(unused_imports)]
pub use content_hash::footprint_hash;
#[allow(unused_imports)]
pub use install_error::{InstallError, InstallErrorKind};
#[allow(unused_imports)]
pub use install_state::{InstallRecord, InstallState};
#[allow(unused_imports)]
pub use installer::{ArtifactInstall, InstallIntent, InstallOutcome, install_all, install_all_with_progress};
#[allow(unused_imports)]
pub use materializer::{ArtifactMaterializer, DefaultMaterializer};
#[allow(unused_imports)]
pub use opencode_config::sync_managed_instruction;
#[allow(unused_imports)]
pub use path_anchor::{AnchorError, AnchorRoots, AnchoredPath, Containment, PathAnchor};
#[allow(unused_imports)]
pub use progress::{InstallProgress, SilentProgress};
#[allow(unused_imports)]
pub use prune::{PruneError, PruneOutcome, PrunedArtifact, prune_orphans};
#[allow(unused_imports)]
pub use render::{RenderError, RenderedSkill, validate_namespaced_metadata};
#[allow(unused_imports)]
pub use status_badge::{Held, StatusBadge, derive_badge};
#[allow(unused_imports)]
pub use target::InstallTarget;
#[allow(unused_imports)]
pub use uninstall::{UninstallError, UninstallOutcome, UninstallResult, uninstall};
