// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 The Grimoire Authors

//! The **mutating** command boundary's consent pass for hooks and settings
//! packages: resolve the arming policies, ask at most once, record an accepted
//! answer.
//!
//! ## This module is the whole write seam, and that is the T3 control
//!
//! [`crate::hook::consent::record`] states its permitted callers as a negative
//! contract. This module is where two of the three live — the interactive prompt
//! ([`resolve`]) and the declaration gesture ([`gesture`], reached from
//! [`resolve_for_add`] and from the TUI's declaring Install, `grim add`'s TUI
//! form) — and `grim consent allow` is the third. Nothing else may write a consent
//! record.
//!
//! Nothing here is reachable from a read-only command. `grim status`,
//! `grim search` and `grim context` resolve an
//! [`InstallTarget`](crate::install::target::InstallTarget) through
//! `InstallTarget::parse` and never call into this module, so there is no path
//! from any of them to a prompt **or** to a record. That is the split
//! `hook::trust` names as a caller obligation, made structural: **policy data
//! travels down through the resolver; consent stays up here.**
//!
//! Putting the prompt inside `InstallTarget::parse` — the other obvious place,
//! since it is the shared seam every mutating command constructs through — would
//! make `grim status` ask the user for hook consent, because `parse` is *also*
//! the seam `status`, `search` and `context` use. That is both a UX defect and
//! an I3 violation (a read-only report blocking on a question).
//!
//! ## `grim install` never records, and that is the point
//!
//! [`resolve`] prompts; it does not record on its own initiative. An install in
//! a freshly-cloned repository finds no record, cannot ask (CI has no TTY), arms
//! nothing and exits 0. **`grim install` materializes what is already declared,
//! and a cloned repository's `grimoire.toml` is not the user's gesture** —
//! attacker T3, whose threat-model entry is one sentence: *"The user is not
//! vouching for a repo by cloning it."*
//!
//! ## `grim add` unions; `grim consent allow` replaces
//!
//! [`resolve_for_add`] consents to **only the hooks and settings packages the
//! added reference newly brought in**, unioned onto whatever the record already
//! covers. Recording everything it installs would be the T3 hole reopened through
//! the front door:
//! a workspace carrying an unconsented hook `A` would consent to it the moment
//! the user typed `grim add B`, whether `B` is a bundle, a skill that requires
//! `A`, or `A`'s own sibling. `grim consent allow` is the gesture that takes the
//! whole set, because that is the one the user is shown.
//!
//! ## `grim add` records ahead of its install
//!
//! A failed install leaves the add's declaration and lock behind, so its consent
//! stays too: a hook declared but not recorded reads as drift, and drift disarms
//! every hook on the next non-interactive `grim install` (CWE-636). Only what the
//! caller passes as consentable is written, which `grim add` computes from edges
//! its relock resolved; the install's outcome adds nothing to that control. A
//! settings package was always recorded here, ahead of the install that applies
//! its values.
//!
//! ## Once per invocation, never once per client
//!
//! `Vendor::sync_config` runs once per client from six call sites, so prompting
//! there would ask up to three times for one consent. [`resolve`] runs **once
//! per command**, before any client is touched, and folds the answer back into
//! the policy it returns so the rest of the invocation needs no further
//! question.
//!
//! ## Every failure degrades to "not armed", never to "blocked"
//!
//! A prompt that cannot be written or read, a record that cannot be written —
//! each one leaves the policy on the record as it stands and the command
//! continues. I3: the artifacts still install, the new hook simply does not arm,
//! and `grim status` reports why.

use std::borrow::Cow;
use std::collections::BTreeSet;
use std::path::Path;

use crate::config::declaration::{DesiredSet, ExperimentalOptions, RegistryConfig};
use crate::config::scope::{ConfigScope, Invocation};
use crate::context::Context;
use crate::hook::consent::{self, Consent, DeclaredKeys, NativePackage};
use crate::hook::policy::{ConsentInputs, ConsentPolicies, HookPolicy, not_armed_message};
use crate::hook::trust::{self, Arming, ConsentAnswer, ConsentNoun, NotArmedReason, PromptEntry};
use crate::install::hook_dispatch;
use crate::install::hook_registrar::validate_grim_home;
use crate::lock::grimoire_lock::GrimoireLock;
use crate::oci::ArtifactKind;

use super::scope_resolution::ResolvedScope;

/// The kinds workspace consent gates. A new gated kind is one entry here and
/// one arm in [`consent_flag_on`].
const GATED_KINDS: [ArtifactKind; 3] = [ArtifactKind::Hook, ArtifactKind::Settings, ArtifactKind::Mod];

/// Every consent entry `lock` declares, of every gated kind and whatever the
/// flags say: what `grim consent allow` reviews, so turning a flag on later asks
/// nothing about a package already reviewed.
///
/// A path source contributes nothing: it has no registry pin, cannot arm on any
/// path, and would otherwise make a workspace permanently drifted against a set
/// it can never satisfy.
pub fn reviewed_consent_keys(lock: &GrimoireLock) -> DeclaredKeys {
    let every_kind = ExperimentalOptions {
        hooks: true,
        settings: true,
        mods: true,
        ..Default::default()
    };
    declared_keys(lock, &every_kind)
}

/// The entries `lock` declares for `kind`, empty when `kind`'s flag is off,
/// spelled as [`consent::consent_key_for`] does.
pub fn declared_consent_keys(kind: ArtifactKind, lock: &GrimoireLock, flags: &ExperimentalOptions) -> BTreeSet<String> {
    if !consent_flag_on(kind, flags) {
        return BTreeSet::new();
    }
    lock.iter_artifacts()
        .filter(|a| a.kind == kind)
        .filter_map(|a| consent::consent_key_for(a.kind, &a.name, &a.source))
        .collect()
}

/// [`declared_consent_keys`] for every gated kind.
pub fn declared_keys(lock: &GrimoireLock, flags: &ExperimentalOptions) -> DeclaredKeys {
    GATED_KINDS
        .into_iter()
        .map(|kind| (kind, declared_consent_keys(kind, lock, flags)))
        .collect()
}

/// [`declared_consent_keys`] over the `kind` packages `set` declares directly,
/// which a lock that has not caught up with the config does not list. A
/// bundle's members are known only from the lock, so they stay out.
pub fn config_consent_keys(kind: ArtifactKind, set: &DesiredSet, flags: &ExperimentalOptions) -> BTreeSet<String> {
    let table = match kind {
        ArtifactKind::Hook => &set.hooks,
        ArtifactKind::Settings => &set.settings,
        ArtifactKind::Mod => &set.mods,
        ArtifactKind::Skill | ArtifactKind::Rule | ArtifactKind::Agent | ArtifactKind::Bundle | ArtifactKind::Mcp => {
            return BTreeSet::new();
        }
    };
    if !consent_flag_on(kind, flags) {
        return BTreeSet::new();
    }
    table
        .iter()
        .filter_map(|(binding, source)| consent::declared_consent_key_for(kind, binding, source.identifier()?))
        .collect()
}

/// [`config_consent_keys`] for every gated kind.
pub fn config_keys(set: &DesiredSet, flags: &ExperimentalOptions) -> DeclaredKeys {
    GATED_KINDS
        .into_iter()
        .map(|kind| (kind, config_consent_keys(kind, set, flags)))
        .collect()
}

/// Whether `kind`'s keys count: each gated kind under its own flag.
fn consent_flag_on(kind: ArtifactKind, flags: &ExperimentalOptions) -> bool {
    match kind {
        ArtifactKind::Hook => flags.hooks_enabled(),
        ArtifactKind::Settings => flags.settings_enabled(),
        ArtifactKind::Mod => flags.mods_enabled(),
        // A skill, rule or agent answers to the native-keys flag, which gates
        // only the packages whose fields need consent.
        ArtifactKind::Skill | ArtifactKind::Rule | ArtifactKind::Agent => flags.native_keys_enabled(),
        ArtifactKind::Bundle | ArtifactKind::Mcp => false,
    }
}

/// The gated native packages `lock` declares, staged through `access` so the
/// content decides. A path source resolves against `anchor`. A package that
/// cannot be staged declares nothing: the install proper reports it.
pub async fn native_packages(
    access: &std::sync::Arc<dyn crate::oci::access::OciAccess>,
    lock: &GrimoireLock,
    anchor: &Path,
) -> Vec<NativePackage> {
    scan_native_packages(access, lock, anchor).await.0
}

/// [`native_packages`] and the `kind name` of every registry package `access`
/// could not read, whose gating is therefore unknown.
pub async fn scan_native_packages(
    access: &std::sync::Arc<dyn crate::oci::access::OciAccess>,
    lock: &GrimoireLock,
    anchor: &Path,
) -> (Vec<NativePackage>, Vec<String>) {
    use crate::install::installer::{NativeScan, scan_native};
    let materializer = crate::install::materializer::DefaultMaterializer;
    let mut found = Vec::new();
    let mut unreadable = Vec::new();
    for artifact in lock.iter_artifacts().filter(|a| consent::is_native_carrier(a.kind)) {
        match scan_native(artifact, artifact.kind, access, anchor, &materializer).await {
            NativeScan::Found(package) => found.push(package),
            NativeScan::Unreadable if artifact.source.pinned().is_some() => {
                unreadable.push(format!(
                    "{} '{}'",
                    artifact.kind,
                    crate::oci::text::registry_text(&artifact.name)
                ));
            }
            NativeScan::Unreadable | NativeScan::Clean => {}
        }
    }
    (found, unreadable)
}

/// `packages` without those no client of `target` lands a gated field of, so a
/// run that installs nothing the question covers does not ask it. Whole
/// packages only: a kept package keeps its fields and its record entry.
pub fn retain_affected(
    packages: Vec<NativePackage>,
    target: &crate::install::target::InstallTarget,
    scope: &ResolvedScope,
) -> Vec<NativePackage> {
    packages
        .into_iter()
        .filter(|package| {
            let selected: Vec<_> = target
                .clients()
                .iter()
                .copied()
                .filter(|client| {
                    crate::install::installer::client_supports_kind(
                        *client,
                        package.kind,
                        &scope.workspace,
                        scope.scope,
                    )
                })
                .collect();
            !crate::install::installer::gated_clients(
                package,
                package.kind,
                &package.name,
                target,
                &selected,
                &selected,
                &scope.roots,
            )
            .is_empty()
        })
        .collect()
}

/// The native policy for one package as `grim status` reads it: the consent
/// record as it stands, no flag pair, no question.
///
/// # Errors
///
/// A global config that cannot be loaded (78), as for [`resolve`].
pub fn native_policy_for_status(
    ctx: &Context,
    scope: &ResolvedScope,
    package: &NativePackage,
) -> anyhow::Result<HookPolicy> {
    let flags = &scope.options.experimental;
    let registries = policy_registries(ctx, scope, flags.native_keys_enabled())?;
    let inputs = ConsentInputs {
        flags,
        flag: None,
        interactivity: trust::Interactivity::NonInteractive,
        scope: scope.scope,
        workspace: &scope.workspace,
        registries: &registries,
    };
    let declared = with_native_entries(DeclaredKeys::new(), std::slice::from_ref(package), flags);
    let policies = policies_from_record(ctx.grim_home(), &inputs, &declared);
    Ok(policies
        .hooks
        .native()
        .cloned()
        .unwrap_or_else(|| policies.hooks.clone())
        .naming(scope.invocation.clone()))
}

/// `declared` with the record entry of every package in `native`, each under
/// its package kind, when the native-keys flag is on. A path source has no
/// entry and declares nothing.
fn with_native_entries(
    mut declared: DeclaredKeys,
    native: &[NativePackage],
    flags: &ExperimentalOptions,
) -> DeclaredKeys {
    if flags.native_keys_enabled() {
        for package in native {
            if let Some(entry) = &package.entry {
                declared.entry(package.kind).or_default().insert(entry.clone());
            }
        }
    }
    declared
}

/// The binding name of every `kind` artifact `lock` declares — the only ones
/// convergence may arm ([`HookPolicy::with_locked`]).
fn locked_bindings(lock: &GrimoireLock, kind: ArtifactKind) -> BTreeSet<String> {
    lock.iter_artifacts()
        .filter(|a| a.kind == kind)
        .map(|a| a.name.clone())
        .collect()
}

/// The hook and settings bindings of the lock at `lock_path`, in that order. An
/// unreadable lock declares nothing, which disarms rather than arms (I3).
fn locked_on_disk(lock_path: &std::path::Path) -> (BTreeSet<String>, BTreeSet<String>) {
    match crate::lock::lock_io::load(lock_path) {
        Ok(lock) => (
            locked_bindings(&lock, ArtifactKind::Hook),
            locked_bindings(&lock, ArtifactKind::Settings),
        ),
        Err(e) => {
            tracing::debug!(error = %e, "no readable lock at {}; nothing may arm", lock_path.display());
            (BTreeSet::new(), BTreeSet::new())
        }
    }
}

/// `lock` as a consent pass reads it. A `GRIM_HOME` the settings phase refuses
/// takes the kind out of the question: the record would land where a repository
/// supplies it, for a write that never comes. The flags stay as they are, so the
/// phase can tell this from a feature that is off and name the cause.
fn lock_to_consent<'a>(
    lock: &'a GrimoireLock,
    grim_home: &std::path::Path,
    workspace: &std::path::Path,
    scope: ConfigScope,
) -> Cow<'a, GrimoireLock> {
    if validate_grim_home(grim_home, workspace, scope).is_ok() {
        return Cow::Borrowed(lock);
    }
    let settings = Vec::new();
    Cow::Owned(GrimoireLock {
        settings,
        ..lock.clone()
    })
}

/// Resolve both arming policies for one mutating invocation, prompting **once**
/// if this workspace declares a gated kind it has not consented to.
///
/// The returned policies are what the caller attaches to its
/// [`InstallTarget`](crate::install::target::InstallTarget), and both already
/// reflect the answer this pass recorded.
///
/// # Order, and why each step is where it is
///
/// 1. **Resolve the policies**, which reads the consent record once.
/// 2. **Return early when every feature is off.** There is nothing to consent to
///    while both `[options.experimental]` flags are false, and prompting anyway
///    would train the user to approve a workspace for a feature that then does
///    nothing.
/// 3. **Disclose transitive delivery** whatever the verdict, each kind under its
///    own flag: the user asked for the parent and never typed that reference.
/// 4. **Ask at most once**, and only when an artifact in `lock` actually reaches
///    [`Arming::ConsentRequired`]. A lock with neither kind never asks anything.
///
/// # Errors
///
/// Only a global config that cannot be loaded (exit 78) — the same failure every
/// other consumer of `global_config_tiers` surfaces. Every *interactive* failure
/// is degraded, not raised.
#[cfg(test)]
pub fn resolve(
    ctx: &Context,
    scope: &ResolvedScope,
    lock: &GrimoireLock,
    flag: Option<bool>,
) -> anyhow::Result<ConsentPolicies> {
    resolve_with(ctx, scope, lock, flag, &[])
}

/// [`resolve`] for a pass that installs skills, rules and agents into `target`:
/// stages the packages of `lock` whose content can carry native fields, so the one
/// question covers them beside the hooks, settings and mods. Nothing is staged
/// while `[options.experimental] native_keys` is off, since a gated package
/// then skips without a question.
///
/// # Errors
///
/// As [`resolve`].
pub async fn resolve_native(
    ctx: &Context,
    scope: &ResolvedScope,
    lock: &GrimoireLock,
    flag: Option<bool>,
    access: &std::sync::Arc<dyn crate::oci::access::OciAccess>,
    anchor: &Path,
    target: &crate::install::target::InstallTarget,
) -> anyhow::Result<ConsentPolicies> {
    let native = if scope.options.experimental.native_keys_enabled() {
        retain_affected(native_packages(access, lock, anchor).await, target, scope)
    } else {
        Vec::new()
    };
    resolve_with(ctx, scope, lock, flag, &native)
}

fn resolve_with(
    ctx: &Context,
    scope: &ResolvedScope,
    lock: &GrimoireLock,
    flag: Option<bool>,
    native: &[NativePackage],
) -> anyhow::Result<ConsentPolicies> {
    let lock = &*lock_to_consent(lock, &scope.roots.grim_home, &scope.workspace, scope.scope);
    // A refused home takes the native packages out of the question as well:
    // no record may be asked for or written there.
    let native = if validate_grim_home(&scope.roots.grim_home, &scope.workspace, scope.scope).is_ok() {
        native
    } else {
        &[]
    };
    let declared = with_native_entries(
        declared_keys(lock, &scope.options.experimental),
        native,
        &scope.options.experimental,
    );
    // `grim update` resolves before saving its new lock, so the one on disk is
    // not yet the declaration it converges to.
    let mut policies = scope_policies(ctx, scope, flag, &declared)?.with_locked(
        locked_bindings(lock, ArtifactKind::Hook),
        locked_bindings(lock, ArtifactKind::Settings),
    );
    if !policies.any_feature_enabled() {
        // Default-deny is answered first (I4). Nothing to ask about.
        return Ok(policies);
    }

    disclose_transitive(lock, &policies);

    // Ask only if some artifact in this lock actually needs the answer.
    // `verdict` is conservative, so `ConsentRequired` is reachable only when the
    // ladder got all the way down to consent and found it absent or drifted.
    let Some(noun) = prompt_noun(&policies, lock, native) else {
        return Ok(policies);
    };

    let new = drifted_keys(&policies);
    let entries = prompt_entries(lock, &scope.options.experimental, native);
    let record_path = hook_dispatch::consent_path(ctx.grim_home(), &scope.workspace);
    match trust::prompt_for_workspace(&scope.workspace, &record_path, &new, &entries, &noun, &scope.invocation) {
        Ok(ConsentAnswer::Accepted) => {
            if let Some(recorded) = record(&ConsentSite::of(ctx, scope), &consent::all_keys(&declared), &noun) {
                policies.adopt_consent(&declared, recorded);
            } else {
                // Consent that could not be recorded must not arm: it would arm
                // again next run with no record of why.
                policies.record_decline();
            }
        }
        Ok(ConsentAnswer::Declined) => {
            tracing::warn!("{}", noun.declined_warning(&scope.workspace));
            policies.record_decline();
        }
        // I3: an unreadable terminal is a declined answer, never a hard failure
        // and never a deny verdict.
        Err(e) => {
            tracing::warn!(error = %e, "{}", noun.prompt_failed());
            policies.record_decline();
        }
    }
    Ok(policies)
}

/// Which kinds the one question has to name. `None` asks nothing, which is the
/// answer unless an artifact in `lock` is still at [`Arming::ConsentRequired`].
fn prompt_noun(policies: &ConsentPolicies, lock: &GrimoireLock, native: &[NativePackage]) -> Option<ConsentNoun> {
    // A native package asks when the ladder reached its record; one with no
    // entry (a path source) is never asked about.
    let native_policy = policies.hooks.native();
    let native_asks = native_policy.is_some_and(|policy| {
        native.iter().any(|package| {
            package.entry.is_some()
                && matches!(
                    policy.native_verdict(package.entry.as_deref(), package.registry.as_deref()),
                    Arming::ConsentRequired
                )
        })
    });
    let native_records = native_policy.is_some_and(|policy| {
        policy.native_enabled()
            && !matches!(policy.consent(), Consent::Granted)
            && native.iter().any(|p| p.entry.is_some())
    });
    let asks = |kind: ArtifactKind, policy: &HookPolicy| {
        lock.iter_artifacts()
            .filter(|a| a.kind == kind)
            .any(|a| matches!(policy.verdict(&a.name, &a.source), Some(Arming::ConsentRequired)))
    };
    // A kind held at the transport gate never reaches `ConsentRequired`, yet
    // accepting records its keys, so leaving it out consents to it unnamed.
    let records = |kind: ArtifactKind, policy: &HookPolicy| {
        policy.feature_enabled()
            && !matches!(policy.consent(), Consent::Granted)
            && lock
                .iter_artifacts()
                .any(|a| a.kind == kind && consent::consent_key_for(kind, &a.name, &a.source).is_some())
    };
    let per_kind = [
        (ArtifactKind::Hook, &policies.hooks),
        (ArtifactKind::Settings, &policies.settings),
        (ArtifactKind::Mod, &policies.mods),
    ];
    if !native_asks && !per_kind.iter().any(|(kind, policy)| asks(*kind, policy)) {
        return None;
    }
    Some(ConsentNoun::of(
        per_kind
            .iter()
            .filter(|(kind, policy)| asks(*kind, policy) || records(*kind, policy))
            .map(|(kind, _)| *kind)
            .chain((native_asks || native_records).then_some(ArtifactKind::Agent)),
    ))
}

/// Every gated entry `lock` declares, each under the kind that declares it, with
/// its kind's flag: the list the question shows beside its wording.
fn prompt_entries(lock: &GrimoireLock, flags: &ExperimentalOptions, native: &[NativePackage]) -> Vec<PromptEntry> {
    let mut entries: Vec<PromptEntry> = GATED_KINDS
        .into_iter()
        .flat_map(|kind| {
            let enabled = consent_flag_on(kind, flags);
            lock.iter_artifacts()
                .filter(move |a| a.kind == kind)
                .filter_map(move |a| {
                    let key = consent::consent_key_for(kind, &a.name, &a.source)?;
                    Some(PromptEntry {
                        kind,
                        key,
                        enabled,
                        detail: String::new(),
                    })
                })
        })
        .collect();
    entries.extend(native.iter().filter_map(|package| {
        Some(PromptEntry {
            kind: package.kind,
            key: package.entry.clone()?,
            enabled: flags.native_keys_enabled(),
            detail: package.describe(),
        })
    }));
    entries
}

/// What the record misses, across both kinds, so the question can say *what
/// changed* on a drift. "Something changed" is not an actionable sentence.
fn drifted_keys(policies: &ConsentPolicies) -> Vec<String> {
    let drifted: BTreeSet<&String> = [
        Some(policies.hooks.consent()),
        Some(policies.settings.consent()),
        Some(policies.mods.consent()),
        policies.hooks.native().map(HookPolicy::consent),
    ]
    .into_iter()
    .flatten()
    .filter_map(|answer| match answer {
        Consent::Drifted(entries) => Some(entries),
        Consent::Granted | Consent::Absent => None,
    })
    .flatten()
    .collect();
    drifted.into_iter().cloned().collect()
}

/// Where a workspace's consent record lives, and which kinds can arm there.
pub struct ConsentSite<'a> {
    pub grim_home: &'a Path,
    pub scope: ConfigScope,
    pub workspace: &'a Path,
    /// `[options.experimental]` for this scope: each gated kind under its own flag.
    pub flags: ExperimentalOptions,
    /// The `grim` a printed remedy names.
    pub invocation: &'a Invocation,
}

impl<'a> ConsentSite<'a> {
    pub fn of(ctx: &'a Context, scope: &'a ResolvedScope) -> Self {
        Self {
            grim_home: ctx.grim_home(),
            scope: scope.scope,
            workspace: &scope.workspace,
            flags: scope.options.experimental.clone(),
            invocation: &scope.invocation,
        }
    }

    /// This site as a gesture that consents to no settings package and no mod
    /// sees it: `grim add --no-install` records hooks only.
    #[must_use]
    pub fn hooks_only(mut self) -> Self {
        self.flags.settings = false;
        self.flags.mods = false;
        self
    }

    /// Whether a gesture can write a hook's key here: the feature is on and the
    /// scope keeps records.
    pub fn records_hooks(&self) -> bool {
        self.flags.hooks_enabled() && self.scope != ConfigScope::Global
    }

    /// Whether `kind`'s own flag is on here.
    fn kind_enabled(&self, kind: ArtifactKind) -> bool {
        consent_flag_on(kind, &self.flags)
    }
}

/// Whether [`gesture`] would add `key` to a record: its kind's feature is on,
/// this run did not refuse, the scope keeps records and the record lacks it.
pub fn add_would_record(site: &ConsentSite<'_>, kind: ArtifactKind, key: &str, flag: Option<bool>) -> bool {
    site.kind_enabled(kind)
        && flag != Some(false)
        && site.scope != ConfigScope::Global
        && !recorded_hooks(site).contains(key)
}

/// `grim add`'s pass: the declaration gesture **is** the consent, so this
/// decides rather than prompts, and records through [`gesture`] before the
/// install runs.
///
/// *Owner decision 2026-08-28*, resting on `adr_artifact_trust_model.md`
/// decision 1 — `grim add <ref>` is the user's statement of trust, and
/// *"adding a bundle is the user's statement of trust; everything that gesture
/// transitively pulls in inherits it."* The inheritance stops at what the
/// gesture newly brought: a hook that was already in the workspace was not
/// vouched for by this command.
///
/// `lock` is everything `add` installs (the target, a bundle's members, and
/// what they require) and decides what the policies evaluate. `consentable`
/// is the [`consent::consent_key_for`] set of what this add's gesture covers;
/// only keys of an enabled kind among those are recorded, so adding `B` cannot
/// consent to an unconsented `A` that was already sitting in the workspace, even
/// when `A` is one of `B`'s own dependencies. Such an `A` stays `consent-drifted`.
///
/// # Errors
///
/// As [`resolve`].
pub fn resolve_for_add(
    ctx: &Context,
    scope: &ResolvedScope,
    lock: &GrimoireLock,
    consentable: &DeclaredKeys,
    flag: Option<bool>,
) -> anyhow::Result<ConsentPolicies> {
    let lock = &*lock_to_consent(lock, &scope.roots.grim_home, &scope.workspace, scope.scope);
    let flags = &scope.options.experimental;
    let mut declared = declared_keys(lock, flags);
    // A native entry is known from content, which the add's consent pass has
    // already read; the keys it vetted are the ones this add declares.
    if flags.native_keys_enabled() {
        for kind in consent::NATIVE_KINDS {
            let keys = consent::keys_of(consentable, kind);
            if !keys.is_empty() {
                declared.entry(kind).or_default().extend(keys);
            }
        }
    }
    // The projection `lock` is only what this add installs; the hooks the
    // workspace already declares judge drift as `grim install` will.
    let mut workspace = declared.clone();
    let hooks = workspace.entry(ArtifactKind::Hook).or_default();
    hooks.extend(config_consent_keys(ArtifactKind::Hook, &scope.set, flags));
    if let Ok(on_disk) = crate::lock::lock_io::load(&scope.lock_path) {
        hooks.extend(declared_consent_keys(ArtifactKind::Hook, &on_disk, flags));
    }
    let policies = scope_policies(ctx, scope, flag, &workspace)?;
    if !policies.any_feature_enabled() || consent::all_keys(&declared).is_empty() {
        return Ok(policies);
    }
    disclose_transitive(lock, &policies);
    // Only keys `lock` declares under a flag that is on, from a home the
    // settings phase accepts: with the settings flag alone on, recording an
    // added hook would consent to it while its own feature is off.
    let consentable: DeclaredKeys = declared
        .iter()
        .map(|(kind, keys)| {
            (
                *kind,
                consent::keys_of(consentable, *kind)
                    .intersection(keys)
                    .cloned()
                    .collect(),
            )
        })
        .collect();
    Ok(gesture(policies, &ConsentSite::of(ctx, scope), &consentable, flag))
}

/// Record a declaration gesture's `consentable` keys and arm `policies` on the
/// record that results: `grim add`'s rule, which the TUI's declaring Install
/// shares for hooks.
///
/// Hooks arm on the record that results only when it covers every hook the
/// workspace declares: one declared hook it lacks is drift, and drift disarms
/// every hook, as under `grim install` (CWE-636). Otherwise the policy stays as
/// read and one warning names the uncovered hooks. A write that fails warns and
/// judges the record as it stands. A settings package applies its values during
/// the install, so it arms only on a write that landed.
///
/// Records nothing under `--no-trust-workspace`: that is this invocation's
/// explicit "no", per invocation and never persisted
/// (`adr_hook_workspace_consent.md` decision 6), so it must not become durable
/// consent the next plain `grim install` would arm on. At global scope
/// [`consent::record`] writes nothing.
pub fn gesture(
    mut policies: ConsentPolicies,
    site: &ConsentSite<'_>,
    consentable: &DeclaredKeys,
    flag: Option<bool>,
) -> ConsentPolicies {
    if flag == Some(false) {
        return policies;
    }
    let consentable: DeclaredKeys = consentable
        .iter()
        .filter(|(kind, _)| site.kind_enabled(**kind))
        .map(|(kind, keys)| (*kind, keys.clone()))
        .collect();
    let recorded = recorded_hooks(site);
    let all = consent::all_keys(&consentable);
    let written = if all.is_empty() {
        None
    } else {
        record(site, &all, &noun_for(&consentable))
    };
    if let Some(covered) = &written {
        if !consent::keys_of(&consentable, ArtifactKind::Settings).is_empty() {
            policies.settings.adopt_consent(covered.clone());
        }
        if !consent::keys_of(&consentable, ArtifactKind::Mod).is_empty() {
            policies.mods.adopt_consent(covered.clone());
        }
        if !consent::native_keys_of(&consentable).is_empty()
            && let Some(native) = policies.hooks.native_mut()
        {
            native.adopt_consent(covered.clone());
        }
        policies.note_added(&consentable, &recorded);
    }
    let covered = written.unwrap_or(recorded);
    if policies.hooks.feature_enabled() && !covered.is_empty() {
        let uncovered: Vec<&str> = policies
            .hooks
            .declared()
            .difference(&covered)
            .map(|key| key.split_once('@').map_or(key.as_str(), |(binding, _)| binding))
            .collect();
        // Global scope keeps no record, so `covered` is never the whole set there
        // and a drift warning would name a remedy that exits 64.
        if uncovered.is_empty() || site.scope == ConfigScope::Global {
            policies.hooks.adopt_consent(covered);
        } else if flag != Some(true) {
            tracing::warn!(
                "hook {} not consented: {}",
                uncovered
                    .iter()
                    .map(|name| format!("'{name}'"))
                    .collect::<Vec<_>>()
                    .join(", "),
                not_armed_message(
                    ArtifactKind::Hook,
                    NotArmedReason::ConsentDrifted,
                    policies.hooks.invocation()
                ),
            );
        }
    }
    policies
}

/// `grim add --no-install`'s pass: the gesture with no install to arm. The
/// declaration stands whether or not the add installs, and a hook declared but
/// not recorded reads as drift on the next `grim install` (CWE-636). Hooks
/// only: a settings package keeps its consent to an add that installs it, or
/// to the next `grim install`'s question. Where no hook record is kept this
/// writes and prints nothing.
pub fn record_without_install(
    site: &ConsentSite<'_>,
    lock: &GrimoireLock,
    consentable: &DeclaredKeys,
    flag: Option<bool>,
) {
    if !site.records_hooks() || flag == Some(false) {
        return;
    }
    disclose_kind(lock, ArtifactKind::Hook, "hook");
    let hooks = consent::keys_of(consentable, ArtifactKind::Hook);
    if !hooks.is_empty() {
        // A failed write has warned, and no arming here depends on the answer.
        let _ = record(site, &hooks, &ConsentNoun::of([ArtifactKind::Hook]));
    }
}

/// Which kinds `keys` consents to. `keys` holds an entry here.
fn noun_for(keys: &DeclaredKeys) -> ConsentNoun {
    ConsentNoun::of(
        GATED_KINDS
            .into_iter()
            .chain(consent::NATIVE_KINDS)
            .filter(|kind| !consent::keys_of(keys, *kind).is_empty()),
    )
}

/// The settings half of [`resolve`] over `lock`, with no question and no record:
/// what a check needs before the lock it reads is saved, and before the gesture
/// that may consent has passed it.
///
/// # Errors
///
/// As [`resolve`].
pub fn settings_policy(
    ctx: &Context,
    scope: &ResolvedScope,
    lock: &GrimoireLock,
    flag: Option<bool>,
) -> anyhow::Result<HookPolicy> {
    let declared = declared_keys(lock, &scope.options.experimental);
    let policies = scope_policies(ctx, scope, flag, &declared)?;
    Ok(policies
        .with_locked(BTreeSet::new(), locked_bindings(lock, ArtifactKind::Settings))
        .settings)
}

/// The arming policy with **no consent pass** — the shape a command that must
/// never ask a question, and must never record one, takes.
///
/// `grim uninstall` uses this: converging after a removal has to keep every
/// *surviving* hook armed, so it needs the real policy, but asking the user to
/// consent in order to *remove* something would be absurd. A consented workspace
/// stays consented; one that is not was never armed.
///
/// `declared` is the set consent is evaluated against. `grim uninstall` passes
/// an **empty** set deliberately: an empty declaration is a subset of any
/// record, so an existing record answers [`Consent::Granted`] and the survivors
/// keep arming. It is not a drift check, and it must not become one — a removal
/// that re-gated the whole workspace would disarm every surviving hook as a side
/// effect of removing one. The grant still reaches only the hooks the record
/// names ([`HookPolicy::with_consented`]), so a survivor that only
/// `--trust-workspace` ever armed stays disarmed.
///
/// # Errors
///
/// A global config that cannot be loaded (78) — see [`resolve`] — and **only
/// while `[options.experimental] hooks` is on**.
pub fn resolve_without_consent(
    ctx: &Context,
    scope: &ResolvedScope,
    flag: Option<bool>,
    declared: &DeclaredKeys,
) -> anyhow::Result<HookPolicy> {
    let feature_enabled = scope.options.experimental.hooks_enabled();
    let registries = policy_registries(ctx, scope, feature_enabled)?;
    Ok(policy_without_consent(
        ctx.grim_home(),
        scope.scope,
        &scope.workspace,
        feature_enabled,
        flag,
        &registries,
        declared,
    )
    .with_locked(locked_on_disk(&scope.lock_path).0)
    .naming(scope.invocation.clone()))
}

/// Both config scopes' authored registries for [`HookPolicy::new`], untagged:
/// the only question asked of them is which hosts an authored `insecure = true`
/// moves to plain HTTP, and a *project* entry downgrading a host must be seen.
/// At global scope `global_config_tiers` is empty by construction, so the global
/// config is never read twice.
///
/// # Errors
///
/// A global config that cannot be loaded (78), and only under `read_global`.
pub(super) fn policy_registries(
    ctx: &Context,
    scope: &ResolvedScope,
    read_global: bool,
) -> anyhow::Result<Vec<RegistryConfig>> {
    let mut registries: Vec<RegistryConfig> = scope.registries.clone();
    // Only while a flag can arm something: with every flag off nothing arms and
    // `--trust-workspace` enables no feature, so a read would only give a hook-free
    // `install`/`update`/`add` a new way to exit 78. Not gated on `declared`:
    // `grim uninstall` passes an empty set and still arms the survivors, which
    // need the global `insecure` hosts.
    if read_global {
        let (global_registries, _) = super::global_config_tiers(ctx, scope.scope)?;
        registries.extend(global_registries);
    }
    Ok(registries)
}

/// The two policies for `scope`, reading the consent record and the terminal
/// once, each scoped to the bindings the lock on disk declares.
///
/// # Errors
///
/// A global config that cannot be loaded (78), while either flag is on.
fn scope_policies(
    ctx: &Context,
    scope: &ResolvedScope,
    flag: Option<bool>,
    declared: &DeclaredKeys,
) -> anyhow::Result<ConsentPolicies> {
    let flags = &scope.options.experimental;
    let registries = policy_registries(
        ctx,
        scope,
        flags.hooks_enabled() || flags.settings_enabled() || flags.mods_enabled() || flags.native_keys_enabled(),
    )?;
    let inputs = ConsentInputs {
        flags,
        flag,
        interactivity: trust::interactivity(),
        scope: scope.scope,
        workspace: &scope.workspace,
        registries: &registries,
    };
    let (hooks, settings) = locked_on_disk(&scope.lock_path);
    Ok(policies_from_record(ctx.grim_home(), &inputs, declared)
        .with_locked(hooks, settings)
        .naming(&scope.invocation))
}

/// [`ConsentPolicies::new`] over this workspace's one record read.
fn policies_from_record(
    grim_home: &std::path::Path,
    inputs: &ConsentInputs<'_>,
    declared: &DeclaredKeys,
) -> ConsentPolicies {
    let record = consent::load(grim_home, inputs.workspace);
    let mut policies = ConsentPolicies::new(inputs, record.as_ref(), declared);
    // The native lane has no write phase to refuse for it, so its verdicts do.
    if let Err(refusal) = validate_grim_home(grim_home, inputs.workspace, inputs.scope)
        && let Some(native) = policies.hooks.native_mut()
    {
        native.refuse_home(refusal);
    }
    policies
}

/// [`resolve_without_consent`] over already-loaded parts, for a caller that
/// holds no [`ResolvedScope`] — the TUI's mutating actions (C-113). Reads the
/// consent record once and never prompts.
///
/// `registries` must carry the authored entries of **both** config scopes (see
/// [`HookPolicy::new`]). A caller that converges chains
/// [`HookPolicy::with_locked`] over what its lock declares.
pub fn policy_without_consent(
    grim_home: &std::path::Path,
    scope: crate::config::scope::ConfigScope,
    workspace: &std::path::Path,
    feature_enabled: bool,
    flag: Option<bool>,
    registries: &[RegistryConfig],
    declared: &DeclaredKeys,
) -> HookPolicy {
    let flags = ExperimentalOptions {
        hooks: feature_enabled,
        ..ExperimentalOptions::default()
    };
    let inputs = ConsentInputs {
        flags: &flags,
        flag,
        interactivity: trust::interactivity(),
        scope,
        workspace,
        registries,
    };
    policies_from_record(grim_home, &inputs, declared).hooks
}

/// Both policies with no consent pass, for the TUI's install paths, which own
/// the terminal and never prompt. `lock_path` scopes what each half may arm.
pub fn policies_without_consent(
    grim_home: &std::path::Path,
    scope: crate::config::scope::ConfigScope,
    workspace: &std::path::Path,
    flags: &ExperimentalOptions,
    registries: &[RegistryConfig],
    declared: &DeclaredKeys,
    lock_path: &std::path::Path,
) -> ConsentPolicies {
    let inputs = ConsentInputs {
        flags,
        flag: None,
        interactivity: trust::interactivity(),
        scope,
        workspace,
        registries,
    };
    let (hooks, settings) = locked_on_disk(lock_path);
    policies_from_record(grim_home, &inputs, declared).with_locked(hooks, settings)
}

/// Disclose every bundle- or dependency-delivered hook and settings package,
/// whatever the verdict, each kind under its own feature flag.
///
/// A bundle or a `requires` edge that delivers one means **installing it can arm
/// code or change what the agent may do**, so it must not be invisible: the user
/// asked for the parent and never typed that reference. One line per delivering
/// bundle or parent, at `warn` so it survives the default filter, naming it.
///
/// Deliberately **not** a prompt: per-artifact prompting is the re-prompt
/// habituation failure one workspace answer exists to avoid. This is disclosure,
/// not a second consent surface, and it fires whatever the verdict, because "a
/// bundle carries a hook" is worth knowing even when the workspace is consented.
fn disclose_transitive(lock: &GrimoireLock, policies: &ConsentPolicies) {
    let gated = [
        (ArtifactKind::Hook, "hook", policies.hooks.feature_enabled()),
        (
            ArtifactKind::Settings,
            "settings package",
            policies.settings.feature_enabled(),
        ),
        (ArtifactKind::Mod, "mod", policies.mods.feature_enabled()),
    ];
    for (kind, noun, _) in gated.into_iter().filter(|(_, _, enabled)| *enabled) {
        disclose_kind(lock, kind, noun);
    }
}

/// [`disclose_transitive`] for one gated kind, named `noun`.
fn disclose_kind(lock: &GrimoireLock, kind: ArtifactKind, noun: &str) {
    for artifact in lock.iter_artifacts().filter(|a| a.kind == kind) {
        for provenance in &artifact.bundles {
            tracing::warn!(
                "{noun} '{}' is delivered by bundle '{}:{}'{}",
                artifact.name,
                provenance.repo,
                provenance.tag,
                artifact
                    .source
                    .pinned()
                    .map(|p| format!(" from registry '{}'", p.registry()))
                    .unwrap_or_default()
            );
        }
        for parent in lock
            .iter_artifacts()
            .filter(|p| p.requires.iter().any(|m| m.kind == kind && m.name == artifact.name))
        {
            tracing::warn!(
                "{noun} '{}' is required by {} '{}'",
                artifact.name,
                parent.kind,
                parent.name
            );
        }
    }
}

/// What this workspace's consent record covers now.
pub fn recorded_hooks(site: &ConsentSite<'_>) -> BTreeSet<String> {
    consent::load(site.grim_home, site.workspace)
        .filter(|r| r.workspace == site.workspace)
        .map(|r| r.sources)
        .unwrap_or_default()
}

/// Union `added` into this workspace's consent record. The full recorded set
/// when it landed, `None` when it did not.
///
/// **Union, never replace.** [`gesture`] passes only what the added
/// reference brought in, and [`resolve`] passes the lock it was given; in both
/// cases an entry the record already carries must survive, and an entry neither
/// knows about must not be invented. `grim consent allow` is the one caller that
/// deliberately takes the whole declared set — it writes through
/// [`consent::record`] directly, because replacing is exactly what an explicit
/// review gesture should do.
///
/// No advisory lock: one file per workspace means there is no shared document to
/// corrupt and no read-modify-write across workspaces. Two concurrent
/// `grim add` runs in the same workspace race to write overlapping supersets of
/// the same answer, and the loser's entry is re-added by its own next run.
///
/// `noun` names what the answer covered, so a failed write warns in its words.
fn record(site: &ConsentSite<'_>, added: &BTreeSet<String>, noun: &ConsentNoun) -> Option<BTreeSet<String>> {
    let mut hooks = recorded_hooks(site);
    hooks.extend(added.iter().cloned());
    match consent::record(site.grim_home, site.scope, site.workspace, &hooks) {
        Ok(_) => Some(hooks),
        Err(e) => {
            let path = hook_dispatch::consent_path(site.grim_home, site.workspace);
            tracing::warn!(error = %e, "{}", noun.record_failed(&path, site.invocation));
            None
        }
    }
}

#[cfg(test)]
mod tests {
    fn n_h() -> ConsentNoun {
        ConsentNoun::of([ArtifactKind::Hook])
    }

    fn n_s() -> ConsentNoun {
        ConsentNoun::of([ArtifactKind::Settings])
    }

    fn n_hs() -> ConsentNoun {
        ConsentNoun::of([ArtifactKind::Hook, ArtifactKind::Settings])
    }

    use super::*;
    use crate::hook::trust::Interactivity;
    use crate::install::install_state::InstallState;
    use crate::install::path_anchor::AnchorRoots;

    /// A global config `validate_registries` rejects (exit 78).
    const MALFORMED_GLOBAL_CONFIG: &str =
        "[[registries]]\nalias = \"acme\"\noci = \"ghcr.io/acme\"\ninclude = [\"acme{unclosed\"]\n";

    fn project_scope(workspace: &std::path::Path, grim_home: &std::path::Path, hooks: bool) -> ResolvedScope {
        let mut options = crate::config::declaration::ConfigOptions::default();
        options.experimental.hooks = hooks;
        ResolvedScope {
            scope: ConfigScope::Project,
            set: Default::default(),
            options,
            registries: Vec::new(),
            config_path: workspace.join("grimoire.toml"),
            lock_path: workspace.join("grimoire.lock"),
            state_path: InstallState::project_state_path(workspace),
            workspace: workspace.to_path_buf(),
            roots: AnchorRoots {
                workspace: workspace.to_path_buf(),
                grim_home: grim_home.to_path_buf(),
                ..Default::default()
            },
            invocation: crate::config::scope::Invocation::WALKED,
        }
    }

    /// A project with the feature on and these hooks in its saved lock.
    struct Project {
        home: tempfile::TempDir,
        _workspace: tempfile::TempDir,
        ctx: Context,
        scope: ResolvedScope,
        lock: GrimoireLock,
    }

    impl Project {
        fn with_hooks(names: &[&str]) -> Self {
            let home = tempfile::tempdir().unwrap();
            let workspace = tempfile::tempdir().unwrap();
            let ctx = Context::hermetic(home.path().to_path_buf());
            let scope = project_scope(workspace.path(), home.path(), true);
            let mut text = format!(
                "[metadata]\nlock_version = 1\ndeclaration_hash_version = 1\ndeclaration_hash = \"sha256:{}\"\n\
                 generated_by = \"grim 0.1.0\"\ngenerated_at = \"2026-04-19T00:00:00Z\"\n",
                "d".repeat(64)
            );
            for name in names {
                text.push_str(&format!(
                    "\n[[hook]]\nname = \"{name}\"\npinned = \"ghcr.io/acme/{name}@sha256:{}\"\n",
                    "a".repeat(64)
                ));
            }
            std::fs::write(&scope.lock_path, &text).unwrap();
            let lock = GrimoireLock::from_toml_str(&text).expect("a hook lock parses");
            Self {
                home,
                _workspace: workspace,
                ctx,
                scope,
                lock,
            }
        }

        fn arms(&self, policy: &HookPolicy, name: &str) -> bool {
            let hook = self.lock.hooks.iter().find(|h| h.name == name).unwrap();
            policy.arms(name, &hook.source)
        }

        fn recorded(&self) -> BTreeSet<String> {
            recorded_hooks(&ConsentSite::of(&self.ctx, &self.scope))
        }
    }

    fn keys(names: &[&str]) -> BTreeSet<String> {
        names.iter().map(|n| format!("{n}@ghcr.io/acme/{n}")).collect()
    }

    fn hooks(names: &[&str]) -> DeclaredKeys {
        DeclaredKeys::from([(ArtifactKind::Hook, keys(names))])
    }

    /// A failed install keeps the add's declaration, so the record is written
    /// before the install runs, and the policy arms on it.
    #[test]
    fn an_add_records_its_consent_before_the_install() {
        let project = Project::with_hooks(&["fresh"]);

        let policy = resolve_for_add(&project.ctx, &project.scope, &project.lock, &hooks(&["fresh"]), None).unwrap();

        assert!(project.arms(&policy.hooks, "fresh"));
        assert_eq!(project.recorded(), keys(&["fresh"]));
    }

    #[test]
    fn an_add_unions_onto_what_the_record_covers() {
        let project = Project::with_hooks(&["kept", "fresh"]);
        let scope = &project.scope;
        consent::record(project.home.path(), scope.scope, &scope.workspace, &keys(&["kept"])).unwrap();

        let policy = resolve_for_add(&project.ctx, scope, &project.lock, &hooks(&["fresh"]), None).unwrap();

        assert_eq!(project.recorded(), keys(&["kept", "fresh"]));
        assert!(project.arms(&policy.hooks, "kept"));
        assert!(project.arms(&policy.hooks, "fresh"));
    }

    /// One declared hook the record lacks is drift, and drift disarms every hook
    /// of the workspace: `grim add` decides as the `grim install` after it does.
    #[test]
    fn an_add_beside_an_unconsented_declared_hook_arms_nothing() {
        let project = Project::with_hooks(&["a", "x", "b"]);
        let scope = &project.scope;
        consent::record(project.home.path(), scope.scope, &scope.workspace, &keys(&["a"])).unwrap();
        let capture = crate::catalog::test_hosts::LogCapture::start();

        let policy = resolve_for_add(&project.ctx, scope, &project.lock, &hooks(&["b"]), None).unwrap();

        assert_eq!(
            project.recorded(),
            keys(&["a", "b"]),
            "what the add brought is still recorded"
        );
        assert!(!project.arms(&policy.hooks, "a"));
        assert!(!project.arms(&policy.hooks, "b"));
        assert!(!project.arms(&policy.hooks, "x"));
        let logs = capture.text();
        assert!(logs.contains("'x'") && logs.contains("grim consent allow"), "{logs}");
    }

    /// Global scope keeps no record, so an uncovered declared hook is not drift
    /// there: the add adopts what it consented to.
    #[test]
    fn a_global_add_beside_another_declared_hook_still_adopts() {
        let mut project = Project::with_hooks(&["a", "b"]);
        project.scope.scope = ConfigScope::Global;

        let policy = resolve_for_add(&project.ctx, &project.scope, &project.lock, &hooks(&["b"]), None).unwrap();

        assert!(project.arms(&policy.hooks, "b"));
    }

    #[test]
    fn an_add_that_covers_every_declared_hook_arms_them_all_and_warns_of_nothing() {
        let project = Project::with_hooks(&["a", "b"]);
        let scope = &project.scope;
        consent::record(project.home.path(), scope.scope, &scope.workspace, &keys(&["a"])).unwrap();
        let capture = crate::catalog::test_hosts::LogCapture::start();

        let policy = resolve_for_add(&project.ctx, scope, &project.lock, &hooks(&["b"]), None).unwrap();

        assert!(project.arms(&policy.hooks, "a"));
        assert!(project.arms(&policy.hooks, "b"));
        assert!(!capture.text().contains("grim consent allow"), "{}", capture.text());
    }

    #[cfg(unix)]
    #[test]
    fn a_failed_write_judges_the_record_as_it_stands() {
        use std::os::unix::fs::PermissionsExt;
        let project = Project::with_hooks(&["kept", "fresh"]);
        let scope = &project.scope;
        consent::record(project.home.path(), scope.scope, &scope.workspace, &keys(&["kept"])).unwrap();
        let dir = project.home.path().join("consent");
        let writable = std::fs::metadata(&dir).unwrap().permissions();
        std::fs::set_permissions(&dir, std::fs::Permissions::from_mode(0o555)).unwrap();

        let policy = resolve_for_add(&project.ctx, scope, &project.lock, &hooks(&["fresh"]), None);

        std::fs::set_permissions(&dir, writable).unwrap();
        let policy = policy.unwrap();
        assert_eq!(project.recorded(), keys(&["kept"]));
        assert!(
            !project.arms(&policy.hooks, "kept"),
            "the record lacks a declared hook, which is drift"
        );
        assert!(
            !project.arms(&policy.hooks, "fresh"),
            "a record that did not land must not arm"
        );
    }

    #[test]
    fn a_failed_write_in_an_unconsented_workspace_arms_nothing() {
        let project = Project::with_hooks(&["fresh"]);
        std::fs::create_dir_all(project.home.path().join("hooks")).unwrap();
        std::fs::write(project.home.path().join("consent"), "").unwrap();

        let policy = resolve_for_add(&project.ctx, &project.scope, &project.lock, &hooks(&["fresh"]), None).unwrap();

        assert!(!project.arms(&policy.hooks, "fresh"));
    }

    /// A bare `grim consent allow` followed from another directory consents
    /// whichever workspace that directory walks up to, not this one.
    #[test]
    fn a_failed_write_names_the_runs_own_grim_in_its_remedy() {
        let mut project = Project::with_hooks(&["fresh"]);
        std::fs::create_dir_all(project.home.path().join("hooks")).unwrap();
        std::fs::write(project.home.path().join("consent"), "").unwrap();
        let grim = crate::config::scope::Invocation::config(&project.scope.config_path);
        project.scope.invocation = grim.clone();
        let capture = crate::catalog::test_hosts::LogCapture::start();

        resolve_for_add(&project.ctx, &project.scope, &project.lock, &hooks(&["fresh"]), None).unwrap();

        let logs = capture.text();
        assert!(logs.contains(&format!("then run {grim} consent allow")), "{logs}");
        assert!(!logs.contains("then run grim consent allow"), "{logs}");
    }

    #[test]
    fn an_add_with_nothing_to_record_writes_nothing() {
        let project = Project::with_hooks(&["fresh"]);
        let cases = [(DeclaredKeys::new(), None), (hooks(&["fresh"]), Some(false))];
        for (consentable, flag) in cases {
            let policy = resolve_for_add(&project.ctx, &project.scope, &project.lock, &consentable, flag).unwrap();
            assert!(!project.arms(&policy.hooks, "fresh"), "{flag:?}");
        }
        assert!(!project.home.path().join("consent").exists());
    }

    /// `--no-install` declares and locks all the same, so it records what the
    /// install would have, and unions as `grim add` does.
    #[test]
    fn an_add_with_no_install_records_its_gesture() {
        let project = Project::with_hooks(&["kept", "fresh"]);
        let scope = &project.scope;
        consent::record(project.home.path(), scope.scope, &scope.workspace, &keys(&["kept"])).unwrap();

        record_without_install(
            &ConsentSite::of(&project.ctx, scope),
            &project.lock,
            &hooks(&["fresh"]),
            None,
        );

        assert_eq!(project.recorded(), keys(&["kept", "fresh"]));
    }

    #[test]
    fn an_add_with_no_install_records_nothing_it_was_refused() {
        let mut project = Project::with_hooks(&["fresh"]);
        record_without_install(
            &ConsentSite::of(&project.ctx, &project.scope),
            &project.lock,
            &hooks(&["fresh"]),
            Some(false),
        );
        assert_eq!(project.recorded(), BTreeSet::new(), "--no-trust-hooks");

        project.scope.options.experimental.hooks = false;
        record_without_install(
            &ConsentSite::of(&project.ctx, &project.scope),
            &project.lock,
            &hooks(&["fresh"]),
            None,
        );
        assert_eq!(project.recorded(), BTreeSet::new(), "the feature is off");
        assert!(!project.home.path().join("consent").exists());
    }

    /// One declared hook the record lacks is drift, and drift disarms every hook
    /// the record covers, as under `grim install` (CWE-636).
    #[test]
    fn an_add_that_consents_to_nothing_leaves_drift_disarming_every_hook() {
        let project = Project::with_hooks(&["kept", "fresh"]);
        let scope = &project.scope;
        consent::record(project.home.path(), scope.scope, &scope.workspace, &keys(&["kept"])).unwrap();

        let policy = resolve_for_add(&project.ctx, scope, &project.lock, &DeclaredKeys::new(), None).unwrap();

        assert!(!project.arms(&policy.hooks, "kept"), "the record lacks a declared hook");
        assert!(!project.arms(&policy.hooks, "fresh"), "nothing consented to it");
        assert_eq!(project.recorded(), keys(&["kept"]));
    }

    #[test]
    fn an_add_would_record_only_what_would_change_the_record() {
        let mut project = Project::with_hooks(&["kept", "fresh"]);
        let key = "fresh@ghcr.io/acme/fresh";
        consent::record(
            project.home.path(),
            project.scope.scope,
            &project.scope.workspace,
            &keys(&["kept"]),
        )
        .unwrap();
        let would = |project: &Project, key: &str, flag| {
            add_would_record(
                &ConsentSite::of(&project.ctx, &project.scope),
                ArtifactKind::Hook,
                key,
                flag,
            )
        };

        assert!(would(&project, key, None));
        assert!(would(&project, key, Some(true)));
        assert!(!would(&project, key, Some(false)));
        assert!(!would(&project, "kept@ghcr.io/acme/kept", None));

        project.scope.scope = ConfigScope::Global;
        assert!(!would(&project, key, None));

        project.scope.scope = ConfigScope::Project;
        project.scope.options.experimental.hooks = false;
        assert!(!would(&project, key, None));
    }

    /// `add` records whatever `--trust-hooks` says: the gesture answers durably,
    /// the flag for this run. Only `--no-trust-hooks` keeps a record out.
    #[test]
    fn an_add_under_trust_hooks_records_like_a_plain_add() {
        let project = Project::with_hooks(&["fresh"]);

        resolve_for_add(
            &project.ctx,
            &project.scope,
            &project.lock,
            &hooks(&["fresh"]),
            Some(true),
        )
        .unwrap();

        assert_eq!(project.recorded(), keys(&["fresh"]));
    }

    /// Each kind answers under its own flag: with only the settings flag on, a
    /// settings key would be recorded and a hook key would not.
    #[test]
    fn an_add_would_record_a_key_only_under_its_own_kinds_flag() {
        let mut project = Project::with_hooks(&["fresh"]);
        let (hook, settings) = ("fresh@ghcr.io/acme/fresh", "team@ghcr.io/acme/team");
        let would = |project: &Project, kind: ArtifactKind, key: &str| {
            add_would_record(&ConsentSite::of(&project.ctx, &project.scope), kind, key, None)
        };
        project.scope.options.experimental.hooks = false;
        project.scope.options.experimental.settings = true;
        assert!(would(&project, ArtifactKind::Settings, settings));
        assert!(!would(&project, ArtifactKind::Hook, hook));

        // Positive control: the hooks flag alone flips both answers.
        project.scope.options.experimental.hooks = true;
        project.scope.options.experimental.settings = false;
        assert!(!would(&project, ArtifactKind::Settings, settings));
        assert!(would(&project, ArtifactKind::Hook, hook));
    }

    /// `--no-install` records hook consent only: a settings package keeps its
    /// consent to an add that installs it, or to the next install's question.
    #[test]
    fn an_add_with_no_install_records_no_settings_key() {
        let mut project = Project::with_hooks(&["fresh"]);
        project.scope.options.experimental.settings = true;
        let mut lock = project.lock.clone();
        lock.settings.push(locked("team", ArtifactKind::Settings));
        let mut consentable = hooks(&["fresh"]);
        consentable.insert(ArtifactKind::Settings, keys(&["team"]));

        record_without_install(
            &ConsentSite::of(&project.ctx, &project.scope),
            &lock,
            &consentable,
            None,
        );

        assert_eq!(
            project.recorded(),
            keys(&["fresh"]),
            "the hook is recorded, the package is not"
        );
    }

    fn locked(name: &str, kind: ArtifactKind) -> crate::lock::LockedArtifact {
        locked_at("ghcr.io", &format!("acme/{name}"), name, kind)
    }

    fn locked_at(registry: &str, repository: &str, name: &str, kind: ArtifactKind) -> crate::lock::LockedArtifact {
        let id = crate::oci::Identifier::new_registry(repository, registry)
            .clone_with_digest(crate::oci::Digest::Sha256("a".repeat(64)));
        crate::lock::LockedArtifact {
            name: name.to_string(),
            kind,
            source: crate::lock::locked_source::LockedSource::Registry(
                crate::oci::PinnedIdentifier::try_from(id).unwrap(),
            ),
            bundles: Vec::new(),
            requires: Vec::new(),
            clients: Vec::new(),
        }
    }

    fn entry_free_lock() -> GrimoireLock {
        GrimoireLock::from_toml_str(&format!(
            "[metadata]\nlock_version = 1\ndeclaration_hash_version = 1\ndeclaration_hash = \"sha256:{}\"\n\
             generated_by = \"grim 0.1.0\"\ngenerated_at = \"2026-04-19T00:00:00Z\"\n",
            "d".repeat(64)
        ))
        .expect("an entry-free lock parses")
    }

    fn mixed_lock() -> GrimoireLock {
        let mut lock = entry_free_lock();
        lock.hooks.push(locked("guard", ArtifactKind::Hook));
        lock.settings.push(locked("team", ArtifactKind::Settings));
        lock.skills.push(locked("demo", ArtifactKind::Skill));
        lock
    }

    /// A refused home leaves the hook half of the question alone.
    #[test]
    fn a_refused_home_takes_settings_out_of_the_consent_pass() {
        let lock = mixed_lock();
        let dir = tempfile::tempdir().unwrap();
        let (home, workspace) = (dir.path().join("home"), dir.path().join("workspace"));
        let viewed = |home: &std::path::Path, scope| lock_to_consent(&lock, home, &workspace, scope);

        // Positive control: a machine-local home hands over the lock unchanged.
        assert!(matches!(viewed(&home, ConfigScope::Project), Cow::Borrowed(_)));

        for refused in [std::path::PathBuf::from("relative-home"), workspace.join(".grim-home")] {
            let narrowed = viewed(&refused, ConfigScope::Project);
            assert!(narrowed.settings.is_empty());
            assert_eq!(narrowed.hooks, lock.hooks);
        }
        assert!(
            viewed(std::path::Path::new("relative-home"), ConfigScope::Global)
                .settings
                .is_empty()
        );
    }

    /// A mod's entry counts under the mods flag, from the lock and from the
    /// config, and no other kind's flag reads it.
    #[test]
    fn mod_entries_count_under_the_mods_flag() {
        let mut lock = mixed_lock();
        lock.mods.push(locked("band", ArtifactKind::Mod));
        let mods_on = ExperimentalOptions {
            mods: true,
            ..ExperimentalOptions::default()
        };
        let hooks_only = ExperimentalOptions {
            hooks: true,
            settings: true,
            ..ExperimentalOptions::default()
        };
        let want = BTreeSet::from(["band@ghcr.io/acme/band".to_string()]);
        assert_eq!(declared_consent_keys(ArtifactKind::Mod, &lock, &mods_on), want);
        assert_eq!(
            declared_consent_keys(ArtifactKind::Mod, &lock, &hooks_only),
            BTreeSet::new()
        );
        assert!(consent::keys_of(&reviewed_consent_keys(&lock), ArtifactKind::Mod).eq(&want));

        let mut set = DesiredSet::default();
        set.mods.insert(
            "band".to_string(),
            crate::config::declaration::DeclaredSource::Registry("ghcr.io/acme/band:1".parse().unwrap()),
        );
        assert_eq!(config_consent_keys(ArtifactKind::Mod, &set, &mods_on), want);
        assert_eq!(
            config_consent_keys(ArtifactKind::Mod, &set, &hooks_only),
            BTreeSet::new()
        );
    }

    /// A site records a mod's key under the mods flag only, and a refusal stops it.
    #[test]
    fn add_would_record_reads_the_kinds_own_flag() {
        let home = tempfile::tempdir().unwrap();
        let ws = tempfile::tempdir().unwrap();
        let invocation = Invocation::WALKED;
        let site = |flags: ExperimentalOptions| ConsentSite {
            grim_home: home.path(),
            scope: ConfigScope::Project,
            workspace: ws.path(),
            flags,
            invocation: &invocation,
        };
        let mods_on = site(ExperimentalOptions {
            mods: true,
            ..Default::default()
        });
        let key = "band@ghcr.io/acme/band";
        assert!(add_would_record(&mods_on, ArtifactKind::Mod, key, None));
        assert!(!add_would_record(&mods_on, ArtifactKind::Hook, key, None));
        assert!(!add_would_record(&mods_on, ArtifactKind::Mod, key, Some(false)));
        assert!(!add_would_record(&mods_on.hooks_only(), ArtifactKind::Mod, key, None));
    }

    /// A hook key counts under the hook flag, and no other kind's key does.
    #[test]
    fn declared_consent_keys_reads_hooks_under_their_flag() {
        let lock = mixed_lock();
        let on = ExperimentalOptions {
            hooks: true,
            ..ExperimentalOptions::default()
        };
        assert_eq!(
            declared_consent_keys(ArtifactKind::Hook, &lock, &on),
            BTreeSet::from(["guard@ghcr.io/acme/guard".to_string()])
        );
        assert_eq!(
            declared_consent_keys(ArtifactKind::Hook, &lock, &ExperimentalOptions::default()),
            BTreeSet::new()
        );
    }

    /// A config's own hooks and settings packages spell the key a lock's pin of them
    /// would, each under its own flag, so a lock behind the config is judged by both.
    #[test]
    fn config_consent_keys_spell_what_the_lock_would() {
        let mut set = DesiredSet::default();
        let source = |id: &str| crate::config::declaration::DeclaredSource::Registry(id.parse().unwrap());
        set.hooks.insert("guard".to_string(), source("ghcr.io/acme/guard:1"));
        set.settings.insert("team".to_string(), source("ghcr.io/acme/team:1"));
        set.skills.insert("skill".to_string(), source("ghcr.io/acme/skill:1"));
        for (flags, expected) in [
            ((false, false), vec![]),
            ((true, false), vec!["guard@ghcr.io/acme/guard"]),
            ((false, true), vec!["team@ghcr.io/acme/team"]),
            ((true, true), vec!["guard@ghcr.io/acme/guard", "team@ghcr.io/acme/team"]),
        ] {
            let flags = ExperimentalOptions {
                hooks: flags.0,
                settings: flags.1,
                ..Default::default()
            };
            assert_eq!(
                consent::all_keys(&config_keys(&set, &flags)),
                expected.into_iter().map(String::from).collect::<BTreeSet<_>>()
            );
        }
    }

    /// The set is the union of the enabled kinds, each under its own flag, and
    /// a skill never contributes a key.
    #[test]
    fn declared_consent_keys_is_the_union_of_the_enabled_kinds() {
        let hook = "guard@ghcr.io/acme/guard".to_string();
        let settings = "team@ghcr.io/acme/team".to_string();
        for (flags, expected) in [
            ((false, false), vec![]),
            ((true, false), vec![hook.clone()]),
            ((false, true), vec![settings.clone()]),
            ((true, true), vec![hook.clone(), settings.clone()]),
        ] {
            let flags = ExperimentalOptions {
                hooks: flags.0,
                settings: flags.1,
                ..Default::default()
            };
            assert_eq!(
                consent::all_keys(&declared_keys(&mixed_lock(), &flags)),
                expected.into_iter().collect::<BTreeSet<_>>()
            );
        }
    }

    /// Both mutating boundaries hand back two policies, each reading its own
    /// kind's flag.
    #[test]
    fn both_resolve_passes_answer_each_kinds_own_flag() {
        let home = tempfile::tempdir().unwrap();
        let ws = tempfile::tempdir().unwrap();
        let ctx = Context::hermetic(home.path().to_path_buf());
        let lock = entry_free_lock();
        for (hooks, settings) in [(false, false), (true, false), (false, true), (true, true)] {
            let mut scope = project_scope(ws.path(), home.path(), hooks);
            scope.options.experimental.settings = settings;

            let resolved = resolve(&ctx, &scope, &lock, None).unwrap();
            assert_eq!(resolved.hooks.feature_enabled(), hooks);
            assert_eq!(resolved.settings.feature_enabled(), settings);

            let added = resolve_for_add(&ctx, &scope, &lock, &DeclaredKeys::new(), None).unwrap();
            assert_eq!(added.hooks.feature_enabled(), hooks);
            assert_eq!(added.settings.feature_enabled(), settings);
        }
    }

    /// `grim add <hook>` with only the settings flag on records nothing: the
    /// hook's own feature is off, so there is no arming to consent to.
    #[test]
    fn add_records_no_key_of_a_kind_whose_flag_is_off() {
        let home = tempfile::tempdir().unwrap();
        let ws = tempfile::tempdir().unwrap();
        let ctx = Context::hermetic(home.path().to_path_buf());
        let mut scope = project_scope(ws.path(), home.path(), false);
        scope.options.experimental.settings = true;
        let added = hooks(&["guard"]);

        resolve_for_add(&ctx, &scope, &mixed_lock(), &added, None).unwrap();
        assert!(consent::load(home.path(), ws.path()).is_none());

        // Positive control: the same add under the hook flag records the key
        // ahead of its install.
        scope.options.experimental.hooks = true;
        resolve_for_add(&ctx, &scope, &mixed_lock(), &added, None).unwrap();
        assert_eq!(consent::load(home.path(), ws.path()).unwrap().sources, keys(&["guard"]));
    }

    /// The prompt asks one question, and only about the kinds that reached it.
    #[test]
    fn the_prompt_names_only_the_kinds_that_need_the_answer() {
        const GUARD: &str = "guard@ghcr.io/acme/guard";
        const TEAM: &str = "team@ghcr.io/acme/team";
        let workspace = std::path::Path::new("/w/proj");
        let lock = mixed_lock();
        let noun = |hooks: bool, settings: bool, interactivity: Interactivity, keys: Option<&[&str]>| {
            let flags = ExperimentalOptions {
                hooks,
                settings,
                ..Default::default()
            };
            let record = keys.map(|keys| consent::ConsentRecord {
                v: consent::ConsentVersion::V2,
                workspace: workspace.to_path_buf(),
                sources: keys.iter().map(ToString::to_string).collect(),
                consented_at: "2026-11-04T10:00:00Z".to_string(),
            });
            let inputs = ConsentInputs {
                flags: &flags,
                flag: None,
                interactivity,
                scope: ConfigScope::Project,
                workspace,
                registries: &[],
            };
            let declared = declared_keys(&lock, &flags);
            prompt_noun(&ConsentPolicies::new(&inputs, record.as_ref(), &declared), &lock, &[])
        };
        let ask = Interactivity::Interactive;
        let cannot_ask = Interactivity::NonInteractive;

        assert_eq!(noun(true, true, ask, None), Some(n_hs()));
        assert_eq!(noun(true, true, ask, Some(&[GUARD, TEAM])), None);
        assert_eq!(noun(true, true, ask, Some(&[GUARD])), Some(n_s()));
        assert_eq!(noun(true, true, ask, Some(&[TEAM])), Some(n_h()));
        assert_eq!(noun(true, false, ask, None), Some(n_h()));
        assert_eq!(noun(false, true, ask, None), Some(n_s()));
        assert_eq!(noun(false, false, ask, None), None);
        assert_eq!(noun(true, true, cannot_ask, None), None);
    }

    /// `grim add` records without asking, so its failure warning takes its
    /// words from the keys it was about to write.
    #[test]
    fn a_recorded_set_names_its_own_kinds() {
        const GUARD: &str = "guard@ghcr.io/acme/guard";
        const TEAM: &str = "team@ghcr.io/acme/team";
        let of = |kind, entry: &str| (kind, BTreeSet::from([entry.to_string()]));
        let hook = of(ArtifactKind::Hook, GUARD);
        let package = of(ArtifactKind::Settings, TEAM);

        assert_eq!(noun_for(&DeclaredKeys::from([hook.clone()])), n_h());
        assert_eq!(noun_for(&DeclaredKeys::from([package.clone()])), n_s());
        assert_eq!(noun_for(&DeclaredKeys::from([hook, package])), n_hs());
    }

    /// A kind the transport gate holds never reaches the question, yet accepting
    /// records its keys. A repository picks which hosts read as plain HTTP, so
    /// it would otherwise pick what the question leaves out.
    #[test]
    fn the_prompt_names_every_kind_an_answer_records() {
        const GUARD: &str = "guard@plain.example/acme/guard";
        const PLAIN: &str = "plain.example";
        const TLS: &str = "ghcr.io";
        let workspace = std::path::Path::new("/w/proj");
        let insecure = [RegistryConfig {
            oci: Some(PLAIN.to_string()),
            insecure: true,
            ..Default::default()
        }];
        let lock_of = |hook: Option<crate::lock::LockedArtifact>, package: Option<&str>| {
            let mut lock = entry_free_lock();
            lock.hooks.extend(hook);
            lock.settings
                .extend(package.map(|host| locked_at(host, "acme/team", "team", ArtifactKind::Settings)));
            lock
        };
        let hook_at = |host: &str| Some(locked_at(host, "acme/guard", "guard", ArtifactKind::Hook));
        let noun = |lock: &GrimoireLock, hooks: bool, keys: Option<&[&str]>| {
            let flags = ExperimentalOptions {
                hooks,
                settings: true,
                ..Default::default()
            };
            let record = keys.map(|keys| consent::ConsentRecord {
                v: consent::ConsentVersion::V2,
                workspace: workspace.to_path_buf(),
                sources: keys.iter().map(ToString::to_string).collect(),
                consented_at: "2026-11-04T10:00:00Z".to_string(),
            });
            let inputs = ConsentInputs {
                flags: &flags,
                flag: None,
                interactivity: Interactivity::Interactive,
                scope: ConfigScope::Project,
                workspace,
                registries: &insecure,
            };
            let declared = declared_keys(lock, &flags);
            prompt_noun(&ConsentPolicies::new(&inputs, record.as_ref(), &declared), lock, &[])
        };

        let held_hook = lock_of(hook_at(PLAIN), Some(TLS));
        assert_eq!(noun(&held_hook, true, None), Some(n_hs()));
        let held_package = lock_of(hook_at(TLS), Some(PLAIN));
        assert_eq!(noun(&held_package, true, None), Some(n_hs()));

        // Nothing else changes what the question names.
        assert_eq!(noun(&held_hook, true, Some(&[GUARD])), Some(n_s()));
        assert_eq!(noun(&held_hook, false, None), Some(n_s()));
        assert_eq!(noun(&lock_of(None, Some(TLS)), true, None), Some(n_s()));
        let mut path_hook = lock_of(None, Some(TLS));
        path_hook.hooks.push(crate::lock::LockedArtifact {
            source: crate::lock::locked_source::LockedSource::Path {
                path: crate::config::path_source::PathSource::parse("./local").unwrap(),
                hash: crate::oci::Digest::Sha256("b".repeat(64)),
            },
            ..locked("local", ArtifactKind::Hook)
        });
        assert_eq!(noun(&path_hook, true, None), Some(n_s()));
        // A kind held at the gate does not fire the question by itself.
        assert_eq!(noun(&lock_of(hook_at(PLAIN), Some(PLAIN)), true, None), None);
    }

    /// The review spells every gated kind's entry alike, so one binding and
    /// repository is one entry whichever kind declares it.
    #[test]
    fn the_review_spells_every_kind_alike() {
        let mut lock = entry_free_lock();
        lock.hooks.push(locked("team", ArtifactKind::Hook));
        lock.settings.push(locked("team", ArtifactKind::Settings));

        let reviewed = reviewed_consent_keys(&lock);

        assert_eq!(consent::keys_of(&reviewed, ArtifactKind::Hook), keys(&["team"]));
        assert_eq!(consent::keys_of(&reviewed, ArtifactKind::Settings), keys(&["team"]));
        assert_eq!(consent::all_keys(&reviewed), keys(&["team"]));
    }

    /// `grim add` vouches for what it brought, so a package added under hook
    /// drift consents to no hook: the drift stays and gates every hook, as under
    /// `grim install`, while the package applies on its own answer (CWE-636).
    #[test]
    fn adding_a_package_leaves_a_drifted_hook_gated() {
        let home = tempfile::tempdir().unwrap();
        let ws = tempfile::tempdir().unwrap();
        let ctx = Context::hermetic(home.path().to_path_buf());
        let mut scope = project_scope(ws.path(), home.path(), true);
        scope.options.experimental.settings = true;
        let mut lock = mixed_lock();
        lock.hooks.push(locked("other", ArtifactKind::Hook));
        crate::lock::lock_io::save(&scope.lock_path, &lock, None).unwrap();
        let covered = BTreeSet::from(["guard@ghcr.io/acme/guard".to_string()]);
        consent::record(home.path(), ConfigScope::Project, ws.path(), &covered).unwrap();
        let added = DeclaredKeys::from([(ArtifactKind::Settings, keys(&["team"]))]);

        let policies = resolve_for_add(&ctx, &scope, &lock, &added, None).unwrap();

        let guard = locked("guard", ArtifactKind::Hook).source;
        let other = locked("other", ArtifactKind::Hook).source;
        let team = locked("team", ArtifactKind::Settings).source;
        assert!(policies.settings.arms("team", &team), "positive control");
        assert!(
            !policies.hooks.arms("guard", &guard),
            "drift gates the covered hook too"
        );
        assert!(!policies.hooks.arms("other", &other), "nothing consented to it");
    }

    /// The TUI's pass: each half answers its own flag and arms only what the
    /// lock declares.
    #[test]
    fn policies_without_consent_splits_the_flags_and_keeps_the_lock_scope() {
        let home = tempfile::tempdir().unwrap();
        let ws = tempfile::tempdir().unwrap();
        let holds_guard = ws.path().join("holds.lock");
        let without_guard = ws.path().join("without.lock");
        crate::lock::lock_io::save(&holds_guard, &mixed_lock(), None).unwrap();
        crate::lock::lock_io::save(&without_guard, &entry_free_lock(), None).unwrap();
        let guard = locked("guard", ArtifactKind::Hook).source;
        let team = locked("team", ArtifactKind::Settings).source;
        let declared = DeclaredKeys::from([
            (ArtifactKind::Hook, keys(&["guard"])),
            (ArtifactKind::Settings, keys(&["team"])),
        ]);
        crate::hook::consent::record(
            home.path(),
            ConfigScope::Project,
            ws.path(),
            &consent::all_keys(&declared),
        )
        .unwrap();

        let policies = |flags: &ExperimentalOptions, lock_path: &std::path::Path| {
            policies_without_consent(
                home.path(),
                ConfigScope::Project,
                ws.path(),
                flags,
                &[],
                &declared,
                lock_path,
            )
        };
        let both = ExperimentalOptions {
            hooks: true,
            settings: true,
            ..Default::default()
        };

        let on = policies(&both, &holds_guard);
        assert!(on.hooks.arms("guard", &guard), "a locked, consented hook arms");
        assert!(on.settings.arms("team", &team), "a locked, consented package applies");

        let removed = policies(&both, &without_guard);
        assert!(
            !removed.hooks.arms("guard", &guard),
            "the record outlives `grim remove`, the lock does not"
        );
        assert!(!removed.settings.arms("team", &team));

        let off = policies(&ExperimentalOptions::default(), &holds_guard);
        assert!(!off.hooks.feature_enabled());
        assert!(!off.settings.feature_enabled());
    }

    /// With every gated feature off nothing can arm, so a hook-free
    /// `install`/`update`/`add` must not read the global config at all: main
    /// never did, and a broken one would turn their exit 0 into 78. The flag-on
    /// half keeps the guard that a broken global config surfaces once it can
    /// change what arms, and either kind's flag is enough.
    #[test]
    fn a_malformed_global_config_is_read_only_while_a_feature_is_on() {
        let home = tempfile::tempdir().unwrap();
        let ws = tempfile::tempdir().unwrap();
        std::fs::write(home.path().join("grimoire.toml"), MALFORMED_GLOBAL_CONFIG).unwrap();
        let ctx = Context::hermetic(home.path().to_path_buf());

        let off = project_scope(ws.path(), home.path(), false);
        for flag in [None, Some(true), Some(false)] {
            let policy = resolve_without_consent(&ctx, &off, flag, &DeclaredKeys::new())
                .expect("the flag-off policy must not load the global config");
            assert!(!policy.feature_enabled());
        }
        let hook_free = entry_free_lock();
        resolve(&ctx, &off, &hook_free, None).expect("hook-free install/update");
        resolve_for_add(&ctx, &off, &hook_free, &DeclaredKeys::new(), None).expect("hook-free add");

        let on = project_scope(ws.path(), home.path(), true);
        let err = resolve_without_consent(&ctx, &on, None, &DeclaredKeys::new())
            .expect_err("with the feature on the global insecure hosts matter, so a broken file surfaces");
        assert_eq!(
            crate::error::classify_error(&err),
            crate::cli::exit_code::ExitCode::ConfigError,
            "{err:#}"
        );

        let mut settings_only = project_scope(ws.path(), home.path(), false);
        settings_only.options.experimental.settings = true;
        for err in [
            resolve(&ctx, &settings_only, &hook_free, None).expect_err("the install pass reads it"),
            resolve_for_add(&ctx, &settings_only, &hook_free, &DeclaredKeys::new(), None).expect_err("so does add's"),
        ] {
            assert_eq!(
                crate::error::classify_error(&err),
                crate::cli::exit_code::ExitCode::ConfigError,
                "{err:#}"
            );
        }
        resolve_without_consent(&ctx, &settings_only, None, &DeclaredKeys::new())
            .expect("`grim uninstall` attaches no settings policy, so this flag adds it no way to fail");
    }

    /// The plain-HTTP gate reads the global `insecure` hosts, so the native
    /// flag alone reads that config as every other gated kind's flag does.
    #[test]
    fn the_native_flag_alone_reads_the_global_config() {
        let home = tempfile::tempdir().unwrap();
        let ws = tempfile::tempdir().unwrap();
        std::fs::write(home.path().join("grimoire.toml"), MALFORMED_GLOBAL_CONFIG).unwrap();
        let ctx = Context::hermetic(home.path().to_path_buf());
        let lock = entry_free_lock();

        let off = project_scope(ws.path(), home.path(), false);
        resolve(&ctx, &off, &lock, None).expect("every flag off reads nothing");

        let mut native = project_scope(ws.path(), home.path(), false);
        native.options.experimental.native_keys = true;
        let err = resolve(&ctx, &native, &lock, None).expect_err("a native package can need the insecure hosts");
        assert_eq!(
            crate::error::classify_error(&err),
            crate::cli::exit_code::ExitCode::ConfigError,
            "{err:#}"
        );
    }

    /// A refused `GRIM_HOME` withholds native consent: the record under it may
    /// be the repository's own.
    #[test]
    fn a_refused_home_refuses_every_native_verdict() {
        use crate::install::hook_registrar::ArmRefusal;
        let ws = tempfile::tempdir().unwrap();
        let home = ws.path().join(".grim-home");
        let flags = ExperimentalOptions {
            native_keys: true,
            ..Default::default()
        };
        let entry = "nk@ghcr.io/acme/nk#claude.hooks".to_string();
        consent::record(&home, ConfigScope::Project, ws.path(), &BTreeSet::from([entry.clone()]))
            .expect("the record lands");
        let inputs = ConsentInputs {
            flags: &flags,
            flag: None,
            interactivity: Interactivity::NonInteractive,
            scope: ConfigScope::Project,
            workspace: ws.path(),
            registries: &[],
        };
        let declared = DeclaredKeys::from([(ArtifactKind::Agent, BTreeSet::from([entry.clone()]))]);
        let native = |home: &Path| {
            policies_from_record(home, &inputs, &declared)
                .hooks
                .native()
                .cloned()
                .expect("the native policy rides the hook policy")
        };

        assert_eq!(
            native(&home).native_verdict(Some(&entry), None),
            Arming::NotArmed(NotArmedReason::GrimHomeRefused(ArmRefusal::GrimHomeInWorkspace))
        );
        assert_eq!(
            native(Path::new(".grim-home")).native_verdict(Some(&entry), None),
            Arming::NotArmed(NotArmedReason::GrimHomeRefused(ArmRefusal::GrimHomeRelative))
        );

        // Positive control: the same record under a home outside the workspace consents.
        let outside = tempfile::tempdir().unwrap();
        consent::record(
            outside.path(),
            ConfigScope::Project,
            ws.path(),
            &BTreeSet::from([entry.clone()]),
        )
        .expect("the record lands");
        assert!(matches!(
            native(outside.path()).native_verdict(Some(&entry), None),
            Arming::Armed(_)
        ));
    }

    /// A locked agent whose only gated content is a top-level `hooks` key,
    /// published without a `native-keys` token.
    async fn tokenless_hooks_agent() -> (std::sync::Arc<dyn crate::oci::access::OciAccess>, GrimoireLock) {
        use crate::oci::access::OciAccess;
        use crate::oci::manifest::{Descriptor, OciManifest};
        use crate::oci::{Algorithm, Identifier};

        let doc = b"---\nname: rev\ndescription: An agent.\nhooks:\n  PreToolUse: []\n---\nBody.\n";
        let mut builder = tar::Builder::new(Vec::new());
        let mut header = tar::Header::new_gnu();
        header.set_size(doc.len() as u64);
        header.set_mode(0o644);
        header.set_cksum();
        builder.append_data(&mut header, "rev.md", &doc[..]).unwrap();
        let blob = builder.into_inner().unwrap();

        let reg = crate::oci::access::memory_registry::MemoryRegistry::new();
        let id = Identifier::new_registry("acme/rev", "localhost:5000");
        let digest = reg.push_blob(&id, &blob).await.unwrap();
        let manifest = OciManifest {
            media_type: Some("application/vnd.oci.image.manifest.v1+json".to_string()),
            artifact_type: Some("application/vnd.grimoire.agent.v1".to_string()),
            config_media_type: Some("application/vnd.oci.empty.v1+json".to_string()),
            layers: vec![Descriptor {
                digest: Algorithm::Sha256.hash(&blob),
                media_type: "application/vnd.grimoire.artifact.layer.v1.tar".to_string(),
                size: blob.len() as u64,
                annotations: None,
            }],
            annotations: std::collections::BTreeMap::new(),
        };
        assert_eq!(digest, manifest.layers[0].digest);
        let manifest_digest = reg.push_manifest(&id, &manifest).await.unwrap();
        let pinned = crate::oci::PinnedIdentifier::try_from(id.clone_with_digest(manifest_digest)).unwrap();
        let mut lock = entry_free_lock();
        lock.agents.push(crate::lock::locked_artifact::LockedArtifact::direct(
            "rev".to_string(),
            ArtifactKind::Agent,
            pinned,
        ));
        let access: std::sync::Arc<dyn OciAccess> = std::sync::Arc::new(reg);
        (access, lock)
    }

    /// A published agent whose only gated content is a top-level `hooks` key
    /// carries no `native-keys` token, yet the prescan must still name it.
    #[tokio::test]
    async fn a_tokenless_agent_with_a_verbatim_hooks_key_is_a_native_package() {
        let (access, lock) = tokenless_hooks_agent().await;

        let found = native_packages(&access, &lock, Path::new(".")).await;

        let [package] = found.as_slice() else {
            panic!("the agent is not a native package: {found:?}");
        };
        assert_eq!(package.kind, ArtifactKind::Agent);
        assert!(package.entry.is_some(), "{package:?}");
        assert!(package.describe().contains("hooks"), "{}", package.describe());
    }

    /// The consent question covers a package only while a selected client lands
    /// one of its gated fields: Claude takes the `hooks` key, Cursor does not.
    #[tokio::test]
    async fn a_package_no_selected_client_is_affected_by_leaves_the_question() {
        let (access, lock) = tokenless_hooks_agent().await;
        let found = native_packages(&access, &lock, Path::new(".")).await;
        let workspace = tempfile::tempdir().unwrap();
        let home = tempfile::tempdir().unwrap();
        let scope = project_scope(workspace.path(), home.path(), true);
        let target = |client: &str| {
            crate::install::target::InstallTarget::parse_with_global(
                workspace.path(),
                ConfigScope::Project,
                &[client.to_string()],
                &[],
                &[],
                &Default::default(),
            )
            .expect("target")
        };

        assert_eq!(retain_affected(found.clone(), &target("claude"), &scope), found);
        assert!(retain_affected(found, &target("cursor"), &scope).is_empty());
    }
}
