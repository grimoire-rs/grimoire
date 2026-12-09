// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 The Grimoire Authors

//! `grim consent` — the workspace consent commands (`allow`, `revoke`).
//!
//! One record covers the hooks, settings and mods a workspace declares, so the
//! gesture is its own top-level command rather than a `hook` verb.

pub mod allow;
pub mod revoke;

use clap::{Args, Subcommand};

/// `grim consent` arguments.
#[derive(Debug, Args)]
pub struct ConsentArgs {
    /// Which consent subcommand to run.
    #[command(subcommand)]
    pub command: ConsentCommand,
}

/// The `consent` subcommand tree.
#[derive(Debug, Subcommand)]
pub enum ConsentCommand {
    /// Consent to the hooks, settings and mods this workspace declares.
    Allow(allow::AllowArgs),
    /// Withdraw this workspace's consent to hooks, settings and mods.
    ///
    /// Aliased `deny`, because that is the name `direnv` gives the identical
    /// operation — there, `revoke` is itself an alias of `deny`, and both mean
    /// "remove the authorization". A user arriving from the tool this design
    /// cites should not have to learn which of the two words grim picked.
    ///
    /// The alias does **not** introduce a durable "no". There are three consent
    /// states, not four: absent, granted, drifted. Denying and never having
    /// answered are the same state on purpose — the default is already deny, so
    /// a recorded refusal would buy silence rather than safety, and silently
    /// withholding with no reported cause is the one direction the arming
    /// report never takes.
    #[command(alias = "deny")]
    Revoke(revoke::RevokeArgs),
    // Removed spelling kept as an error that names the new command; delete with 1.0.0.
    #[command(hide = true)]
    List(MovedArgs),
}

/// Arguments of a removed spelling: accepted and ignored, so the redirect
/// message replaces a parse error whatever followed the verb.
#[derive(Debug, Args)]
pub struct MovedArgs {
    #[arg(trailing_var_arg = true, allow_hyphen_values = true, hide = true)]
    pub ignored: Vec<String>,
}

/// The usage error (exit 64) a removed spelling fails with.
pub fn moved(old: &str, new: &str) -> anyhow::Error {
    crate::command::hook_consent_usage(format!("`grim {old}` moved to `grim {new}`"))
}
