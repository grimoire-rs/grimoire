// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 The Grimoire Authors

//! `grim consent allow` — consent to the hooks and settings this checkout declares.
//!
//! ## The gesture that was missing
//!
//! Consent already existed as a *state*; what did not exist was a way to **ask
//! for it**. Under registry-scoped trust the only routes were an interactive
//! prompt and a hand-edited `trust_hooks` line, so consent either appeared from
//! a question the user had to be present for, or from a config key most users
//! never found. This is the explicit gesture, and
//! [`super::revoke`] is its undo.
//!
//! ## What it records, and how that differs from `grim add`
//!
//! This records the **whole declared set** for the resolved workspace, hooks,
//! settings packages and the native fields of skills, rules and agents alike,
//! whatever the feature flags say, replacing whatever the record held. That is correct precisely because it is the reviewing
//! gesture: the user is shown the workspace and answers for all of it, and a flag
//! turned on later has nothing new to ask. `grim add` unions instead, recording
//! only what the added reference brought in — see
//! [`crate::command::hook_consent`] for why that asymmetry is the T3 control
//! rather than an inconsistency.
//!
//! ## Global scope is refused, and that is not a failure to write
//!
//! `$GRIM_HOME/grimoire.toml` is the user's own file on the user's own machine.
//! There is no third party's checkout to gate, so it is permanently consented
//! and carries no record; [`crate::hook::consent::record`] refuses to write one.
//! Reporting that as success would claim a record that does not exist, so it is
//! a **usage error** (64) naming the reason — the same shape `ocx shell allow`
//! uses for its own always-consented tier.

use std::path::PathBuf;

use clap::Args;

use crate::api::hook_report::{HookConsentAction, HookConsentReport};
use crate::cli::exit_code::ExitCode;
use crate::command::hook_consent;
use crate::command::scope_resolution;
use crate::context::Context;
use crate::hook::consent::{self, Recorded};
use crate::install::hook_dispatch;
use crate::lock::lock_io;
use crate::oci::ArtifactKind;

/// `grim consent allow` arguments.
#[derive(Debug, Args)]
pub struct AllowArgs {
    /// The directory whose workspace to consent to (default: the current one)
    ///
    /// Resolved by the same walk-up every other command uses, so this consents
    /// to exactly the workspace an install would arm. `--global` and `--config`
    /// still take precedence, as everywhere.
    pub path: Option<PathBuf>,
}

/// Record consent for the resolved workspace over every hook and settings
/// package it declares.
///
/// # Errors
///
/// A scope that cannot be resolved, a configuration or lock file that does not
/// parse (the ordinary report-command failures), the record's own write
/// failure, or **global scope** — which is a usage error (64), not a write
/// failure.
pub async fn run(ctx: &Context, args: &AllowArgs) -> anyhow::Result<(HookConsentReport, ExitCode)> {
    let scope = crate::command::grim(scope_resolution::resolve_in(
        ctx,
        ctx.global(),
        ctx.config(),
        args.path.as_deref(),
    ))?;

    // Same tolerance `grim status` and `grim hook list` have: an absent lock
    // means nothing is pinned yet, and consenting to an empty set is a legitimate
    // (if inert) answer. A corrupt lock is a load failure (78) and propagates —
    // consenting over a set grim could not read would record a lie.
    let lock = match lock_io::load(&scope.lock_path) {
        Ok(l) => Some(l),
        Err(e) if e.is_not_found() => None,
        Err(e) => return Err(crate::error::Error::from(e).into()),
    };
    let mut declared = lock
        .as_ref()
        .map(hook_consent::reviewed_consent_keys)
        .unwrap_or_default();
    // A skill, rule or agent is gated by the native fields its content holds,
    // read from the store alone: a package the store lacks records nothing and
    // asks on its install.
    // Opening the store creates its directories, which a home that never
    // fetched must not get: with no blobs no package is readable anyway.
    if let Some(lock) = lock.as_ref().filter(|lock| {
        scope.scope != crate::config::scope::ConfigScope::Global
            && lock.iter_artifacts().any(|a| consent::is_native_carrier(a.kind))
    }) {
        let (packages, unreadable) = if ctx.paths().blobs_dir().is_dir() {
            let store = crate::command::map_access_io(
                ctx,
                ctx.access_with_mode(crate::oci::access::AccessMode::Offline, Vec::new()),
            )?;
            hook_consent::scan_native_packages(&store, lock, scope.config_dir()).await
        } else {
            (Vec::new(), registry_native_names(lock))
        };
        if !unreadable.is_empty() {
            tracing::warn!(
                "not in the local store, so their native fields are not recorded: {}; \
                 run `{} install` to fetch them first, then `consent allow` again",
                unreadable.join(", "),
                scope.invocation
            );
        }
        for package in packages {
            if let Some(entry) = package.entry {
                declared.entry(package.kind).or_default().insert(entry);
            }
        }
    }
    let keys = consent::all_keys(&declared);
    let has_settings = !consent::keys_of(&declared, ArtifactKind::Settings).is_empty()
        || !consent::keys_of(&declared, ArtifactKind::Mod).is_empty()
        || !consent::native_keys_of(&declared).is_empty();

    // Replace, not union: this is the reviewing gesture, so the set the user was
    // shown is the set that lands. An artifact that dropped out of the declaration
    // should not linger in the record as a pre-approval for its own return.
    match consent::record(ctx.grim_home(), scope.scope, &scope.workspace, &keys)? {
        Recorded::Stamped => {
            // The record is read on every arming decision, but nothing here
            // re-derives the dispatch table — see the module doc. Say so, or a
            // user who runs no further command reasonably expects the hooks
            // to already be live.
            let next_step = if has_settings {
                "apply what it covers"
            } else {
                "arm these hooks"
            };
            tracing::warn!("consent recorded; run `{} install` to {next_step}", scope.invocation);
            Ok((
                HookConsentReport::new(
                    scope.workspace.clone(),
                    HookConsentAction::Consented,
                    keys.into_iter().collect(),
                    Some(hook_dispatch::consent_path(ctx.grim_home(), &scope.workspace)),
                ),
                ExitCode::Success,
            ))
        }
        // Not a write failure: the global toolchain is always consented, so
        // declining to record it is the correct outcome. Saying so beats
        // reporting a record that was never written.
        Recorded::GlobalNeedsNoRecord => Err(crate::command::hook_consent_usage(global_refusal(&declared))),
    }
}

/// The `kind 'name'` of every registry skill, rule and agent `lock` declares.
fn registry_native_names(lock: &crate::lock::GrimoireLock) -> Vec<String> {
    lock.iter_artifacts()
        .filter(|a| consent::is_native_carrier(a.kind) && a.source.pinned().is_some())
        .map(|a| format!("{} '{}'", a.kind, crate::oci::text::registry_text(&a.name)))
        .collect()
}

/// The refusal for a scope that carries no record. A scope with no settings
/// keeps its shipped sentence, which also reaches the JSON error document.
fn global_refusal(declared: &consent::DeclaredKeys) -> &'static str {
    if consent::keys_of(declared, ArtifactKind::Settings).is_empty()
        && consent::keys_of(declared, ArtifactKind::Mod).is_empty()
        && consent::native_keys_of(declared).is_empty()
    {
        "the global scope is always consented for hooks and carries no consent record; \
         run `grim consent allow` inside a workspace instead"
    } else {
        "the global scope is always consented and carries no consent record; \
         run `grim consent allow` inside a workspace instead"
    }
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeSet;

    use super::*;

    /// The refusal also lands in the JSON error document, so a scope with no
    /// settings keeps its sentence, and a settings scope is not told about hooks.
    #[test]
    fn the_global_refusal_is_worded_for_what_the_scope_declares() {
        const HOOKS_ONLY: &str = "the global scope is always consented for hooks and carries no consent record; \
                                  run `grim consent allow` inside a workspace instead";
        let hook = consent::DeclaredKeys::from([(
            ArtifactKind::Hook,
            BTreeSet::from(["guard@ghcr.io/acme/guard".to_string()]),
        )]);
        let both = consent::DeclaredKeys::from([
            (
                ArtifactKind::Hook,
                BTreeSet::from(["guard@ghcr.io/acme/guard".to_string()]),
            ),
            (
                ArtifactKind::Settings,
                BTreeSet::from(["team@ghcr.io/acme/team".to_string()]),
            ),
        ]);

        assert_eq!(global_refusal(&consent::DeclaredKeys::new()), HOOKS_ONLY);
        assert_eq!(global_refusal(&hook), HOOKS_ONLY);
        assert_eq!(
            global_refusal(&both),
            "the global scope is always consented and carries no consent record; \
             run `grim consent allow` inside a workspace instead"
        );
    }
}
