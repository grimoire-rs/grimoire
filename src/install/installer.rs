// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 The Grimoire Authors

//! Per-artifact install with the local-modification integrity gate.
//!
//! This is the grimoire divergence from a plain OCI pull: before
//! overwriting anything, an already-installed artifact whose on-disk
//! content no longer matches the recorded content hash is treated as
//! user-modified and the install is refused unless `force` is set. The
//! happy path fetches the pinned blob, materializes it into a sibling temp
//! directory, atomically replaces the target, recomputes the content hash,
//! and records the new install state.
//!
//! Order-preserving: outcomes are returned in the lock's
//! skills-then-rules iteration order so the caller can build a stable
//! report.

use std::collections::BTreeSet;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use crate::api::install_report::ClientSkipped;
use crate::api::settings_report::{RefusedPiece, SettingsChange};
use crate::config::scope::ConfigScope;
use crate::hook::consent::{self, NativePackage};
use crate::hook::trust::{Arming, NotArmedReason};
use crate::install::mod_phase::{self, ModReach};
use crate::lock::effective_set::NodeKey;
use crate::lock::grimoire_lock::GrimoireLock;
use crate::lock::locked_artifact::LockedArtifact;
use crate::oci::access::OciAccess;
use crate::oci::access::bounded_access::{DecodeBudget, Limit, Refusal};
use crate::oci::manifest::LayerLayout;
use crate::oci::mcp::MCP_LAYER_SIZE_LIMIT;
use crate::oci::reference::ArtifactRef;
use crate::oci::settings::SETTINGS_LAYER_SIZE_LIMIT;
use crate::oci::{ArtifactKind, Digest, Identifier};

use super::client_target::ClientTarget;
#[cfg(test)]
use super::content_hash::footprint_hash;
use super::content_hash::{footprint_hash_for_kind, footprint_hash_for_record};
use super::expected_outputs::{destination_among, effective_clients, expected_clients, pending_outputs, writes_output};
use super::install_error::{InstallError, InstallErrorKind};
use super::install_state::{ClientOutput, Exempt, InstallRecord, InstallState, PersistError, Presence, SettingsStore};
use super::materializer::ArtifactMaterializer;
use super::native::{Landing, NativeField};
use super::path_anchor::{AnchorError, AnchorRoots, Containment, PathAnchor};
use super::progress::{InstallProgress, SilentProgress};
use super::settings_phase::{self, Abandoned, SettingsInput};
use super::target::InstallTarget;
use super::vendor::SyncAdds;

/// Upper bound on a materialized (skill/rule/agent) layer blob at install.
/// Checked against the manifest's layer-descriptor `size` *before* download
/// so a registry declaring an absurd size is rejected before that size
/// becomes the memory cap handed to `fetch_blob` (CWE-770). Generous — 512
/// MiB never rejects a real artifact; it only bounds a hostile declared
/// size. MCP and settings layers use the tighter [`MCP_LAYER_SIZE_LIMIT`] and
/// [`SETTINGS_LAYER_SIZE_LIMIT`].
pub const INSTALL_LAYER_SIZE_LIMIT: u64 = 512 * 1024 * 1024;

/// Which destinations an install may overwrite despite the integrity gate
/// (a locally modified artifact, an untracked pre-existing file).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ForceScope {
    /// Never overrides: every refusal stands.
    None,
    /// Overrides every destination (`--force`).
    All,
    /// Overrides only the destinations of the listed `(kind, name)` nodes.
    Only(BTreeSet<NodeKey>),
}

impl ForceScope {
    /// Whether the destination of `(kind, name)` may be overwritten.
    pub(crate) fn overrides(&self, kind: ArtifactKind, name: &str) -> bool {
        match self {
            Self::None => false,
            Self::All => true,
            Self::Only(nodes) => nodes.contains(&(kind, name.to_owned())),
        }
    }
}

impl From<bool> for ForceScope {
    fn from(force: bool) -> Self {
        if force { Self::All } else { Self::None }
    }
}

/// Whether an install pass records a **declared** artifact (from the lock)
/// or a **dev-install** (`grim install <path>`, undeclared).
///
/// The record's `dev` marker drives prune-exemption: `prune_orphans` reaps
/// only non-`dev` records that dropped out of the lock. Threading the intent
/// from the caller — instead of writing `dev:false` and re-stamping it later
/// — makes the record land with the correct value in one write, so a
/// synthetic-lock caller cannot forget the re-stamp and let `grim update`
/// prune a dev install (deleting the user's rendered files). An explicit
/// two-variant enum (not a bare `bool`) also keeps this from being confused
/// with the adjacent `force` flag at call sites.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum InstallIntent {
    /// A declared artifact materialized from `grimoire.toml` / the lock.
    /// Prunable when it drops out of the lock.
    Declared,
    /// A dev-install (`grim install <path>`): undeclared, prune-exempt.
    Dev,
}

impl InstallIntent {
    /// The `dev` marker to persist on the [`InstallRecord`].
    fn is_dev(self) -> bool {
        matches!(self, InstallIntent::Dev)
    }
}

/// What happened to one artifact during an install pass.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum InstallOutcome {
    /// Freshly installed (no prior state).
    Installed,
    /// Reinstalled over a different prior pin / content.
    Updated,
    /// Already installed at the locked pin with intact content — no-op.
    AlreadyInstalled,
    /// Skipped for a benign reason: every selected client declines the kind,
    /// so nothing was written (the artifact is still recorded with zero
    /// outputs). Produced by `install_one` when the effective
    /// supporting-client set is empty.
    Skipped(String),
    /// Refused: locally modified and `force` was not set. Carries the
    /// recorded vs. on-disk content hash so the caller can build a precise
    /// integrity error.
    Refused { recorded: Digest, actual: Digest },
    /// Refused: the destination exists on disk with no recorded output
    /// for this client — grim did not write it, so overwriting would
    /// clobber a hand-authored file (or a foreign config entry). Carries
    /// the client and path for a precise error. `--force` overrides.
    RefusedUntracked { client: String, path: std::path::PathBuf },
    /// Refused: the settings phase would overwrite values grim did not write.
    /// Every settings row carries the whole list. `--force` overrides.
    RefusedSettings { pieces: Arc<[RefusedPiece]> },
}

/// One artifact's install result, paired with its reference for reporting.
///
/// The error is the top-level [`crate::error::Error`] (not just
/// [`InstallError`]) so a fetch failure carries its real subsystem
/// taxonomy — an offline miss must classify as `OfflineBlocked` (81), an
/// auth failure as `AuthError` (80), etc., not be flattened into a
/// generic install error.
#[derive(Debug)]
pub struct ArtifactInstall {
    /// The artifact this result is about.
    pub reference: ArtifactRef,
    /// The on-disk path the artifact installs to, or `None` when every
    /// selected client declines the kind (nothing is written — e.g. a
    /// Codex-only rule).
    pub target: Option<std::path::PathBuf>,
    /// The outcome (or the error if the install failed).
    pub result: Result<InstallOutcome, crate::error::Error>,
}

/// Which settings work an install pass runs. Required on both install seams,
/// so a new caller has to state its seat.
#[derive(Debug, Clone, Copy)]
pub enum SettingsRun<'a> {
    /// Plan over this whole lock, however narrow the pass's own lock is.
    Full(&'a GrimoireLock),
    /// A named update. Consent and the conflict check read the whole `lock`, so
    /// a closure package cannot land beside an outside one it conflicts with.
    /// The step arms only the packages in `install`, and removes only the values
    /// of a package that left the lock whose key is in `prune`.
    Named {
        lock: &'a GrimoireLock,
        install: &'a BTreeSet<NodeKey>,
        prune: &'a BTreeSet<NodeKey>,
    },
    /// Run no settings step.
    Skip,
}

impl<'a> SettingsRun<'a> {
    /// The lock the settings step plans over, `None` when it runs none.
    fn lock(self) -> Option<&'a GrimoireLock> {
        match self {
            Self::Full(lock) | Self::Named { lock, .. } => Some(lock),
            Self::Skip => None,
        }
    }

    /// What the step arms and which leftovers it may remove.
    fn reach(self) -> settings_phase::Reach<'a> {
        match self {
            Self::Named { install, prune, .. } => settings_phase::Reach::Named { install, prune },
            Self::Full(_) | Self::Skip => settings_phase::Reach::Whole,
        }
    }
}

/// What the settings step changed and refused in one pass.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct SettingsOutcome {
    /// Every value the step changed.
    pub changes: Vec<SettingsChange>,
    /// Every piece the step refused, across all packages.
    pub pieces: Arc<[RefusedPiece]>,
}

impl SettingsOutcome {
    /// Whether the step neither changed nor refused anything.
    pub fn is_empty(&self) -> bool {
        self.changes.is_empty() && self.pieces.is_empty()
    }
}

/// Why [`install_and_persist`] returned no run: the error, and what the settings
/// step had already changed. A settings file is not rolled back, so the list
/// outlives the run; it becomes the error document's through `Error`.
#[derive(Debug)]
pub struct InstallFailure {
    error: InstallError,
    settings: SettingsOutcome,
}

impl From<InstallError> for InstallFailure {
    fn from(error: InstallError) -> Self {
        Self {
            error,
            settings: SettingsOutcome::default(),
        }
    }
}

impl From<InstallFailure> for crate::error::Error {
    fn from(failure: InstallFailure) -> Self {
        Self::from(failure.error).with_settings(failure.settings)
    }
}

/// The result of one install pass.
#[derive(Debug)]
pub struct InstallRun {
    /// One result per artifact on the work list, in lock order.
    pub items: Vec<ArtifactInstall>,
    /// The settings step's result, apart from the rows because an orphan has none.
    pub settings: SettingsOutcome,
    /// Values the pass left in place while dropping their output, each with
    /// the kind of the artifact that let it go: settings values, and adopted
    /// MCP entries a new pin can no longer represent.
    pub(crate) abandoned: Vec<(ArtifactKind, Abandoned)>,
    /// Edited files the relocated-root reap kept at an old vendor root, each
    /// with the kind and name of the artifact that wrote them.
    pub(crate) retained: Vec<(ArtifactKind, String, PathBuf)>,
    /// A conflict stopped the pass before any artifact landed, so its one row
    /// is not a package's verdict and nothing reconciles against it.
    pub halted: bool,
    /// Settings packages whose record kept a value for an armed package outside
    /// a named run's closure; their warning already names `grim install`.
    pub(crate) kept_beside: BTreeSet<String>,
    /// Clients left out of an artifact's install for its gated native fields,
    /// each with the kind and name of the artifact.
    pub(crate) clients_skipped: Vec<(ArtifactKind, String, Vec<ClientSkipped>)>,
}

/// Install every locked artifact, in skills-then-rules-then-agents order.
///
/// `force` overrides the integrity gate (a locally modified artifact is
/// overwritten instead of refused) for the destinations its scope names. The first hard error for an
/// artifact is recorded against that artifact; siblings still process so the report
/// reflects the whole set. Each artifact is materialized into every
/// client target the [`InstallTarget`] selects.
#[allow(
    dead_code,
    reason = "test convenience wrapper — production callers select a progress sink via install_all_with_progress"
)]
#[expect(
    clippy::too_many_arguments,
    reason = "the install seam's inputs are independent; a wrapper struct would only rename them"
)]
pub async fn install_all<M: ArtifactMaterializer>(
    lock: &GrimoireLock,
    access: &Arc<dyn OciAccess>,
    materializer: &M,
    target: &InstallTarget,
    state: &mut InstallState,
    roots: &AnchorRoots,
    anchor: &Path,
    force: bool,
) -> Vec<ArtifactInstall> {
    install_all_with_progress(
        lock,
        access,
        materializer,
        target,
        state,
        roots,
        anchor,
        force.into(),
        InstallIntent::Declared,
        &SilentProgress,
        SettingsRun::Skip,
    )
    .await
    .items
}

/// Install every locked artifact, driving `progress` once per artifact.
///
/// Identical to [`install_all`] but reports each step to an
/// [`InstallProgress`] sink — `grim install` renders a stderr bar, while
/// the silent wrapper is used by the TUI, `update`, and tests. The sink is
/// notified before each artifact installs regardless of its outcome, so the
/// bar advances even when an individual artifact errors. A settings row never
/// reaches the per-artifact work: `settings` says what happens to it instead.
#[expect(
    clippy::too_many_arguments,
    reason = "the install seam's inputs are independent; a wrapper struct would only rename them"
)]
pub async fn install_all_with_progress<M: ArtifactMaterializer>(
    lock: &GrimoireLock,
    access: &Arc<dyn OciAccess>,
    materializer: &M,
    target: &InstallTarget,
    state: &mut InstallState,
    roots: &AnchorRoots,
    anchor: &Path,
    force: ForceScope,
    intent: InstallIntent,
    progress: &dyn InstallProgress,
    settings: SettingsRun<'_>,
) -> InstallRun {
    install_pass(
        lock,
        access,
        materializer,
        target,
        state,
        roots,
        anchor,
        force,
        intent,
        progress,
        settings,
        None,
    )
    .await
}

/// [`install_all_with_progress`] for a pass a dropped-client reap follows.
///
/// `kept` is the set that reap keeps (`[options].clients`), which the
/// settings step reads. The adopted-MCP carry-forward reads the same list
/// from [`InstallTarget::configured_clients`] on every pass.
#[expect(
    clippy::too_many_arguments,
    reason = "install_all_with_progress plus the one input only a reaping caller has"
)]
pub async fn install_all_before_reap<M: ArtifactMaterializer>(
    lock: &GrimoireLock,
    access: &Arc<dyn OciAccess>,
    materializer: &M,
    target: &InstallTarget,
    state: &mut InstallState,
    roots: &AnchorRoots,
    anchor: &Path,
    force: ForceScope,
    intent: InstallIntent,
    progress: &dyn InstallProgress,
    settings: SettingsRun<'_>,
    kept: Option<&[crate::install::client_target::ClientTarget]>,
) -> InstallRun {
    install_pass(
        lock,
        access,
        materializer,
        target,
        state,
        roots,
        anchor,
        force,
        intent,
        progress,
        settings,
        kept,
    )
    .await
}

/// One install pass. `kept` is the set a following dropped-client reap keeps,
/// `None` when no reap follows.
#[expect(
    clippy::too_many_arguments,
    reason = "install_all_with_progress plus the reap's client set; an InstallPass context replaces it"
)]
async fn install_pass<M: ArtifactMaterializer>(
    lock: &GrimoireLock,
    access: &Arc<dyn OciAccess>,
    materializer: &M,
    target: &InstallTarget,
    state: &mut InstallState,
    roots: &AnchorRoots,
    anchor: &Path,
    force: ForceScope,
    intent: InstallIntent,
    progress: &dyn InstallProgress,
    settings: SettingsRun<'_>,
    kept: Option<&[crate::install::client_target::ClientTarget]>,
) -> InstallRun {
    let input = SettingsInput {
        access,
        target,
        roots,
        added: &[],
    };
    // Past this point artifacts land, so a conflict has to stop the run here.
    // A lock without the kind never enters the phase and stays byte-identical.
    // A refused store applies nothing, so nothing it would apply can conflict.
    let mut preloaded = settings_phase::Preloaded::default();
    if let Some(full) = settings.lock()
        && let Some(first) = full.settings.first()
        && *state.settings_store() != SettingsStore::Refused
    {
        match settings_phase::preflight_documents(full, &input).await {
            Ok(read) => preloaded = read,
            // `finish` reports the error, not the row, so any package can carry it.
            Err(error) => {
                return InstallRun {
                    items: vec![settings_phase::failed_row(first, error)],
                    settings: SettingsOutcome::default(),
                    abandoned: Vec::new(),
                    retained: Vec::new(),
                    halted: true,
                    kept_beside: BTreeSet::new(),
                    clients_skipped: Vec::new(),
                };
            }
        }
    }
    // `install_one` has no target for a settings row; the settings step judges it.
    let work: Vec<(&LockedArtifact, ArtifactKind)> = lock
        .iter_artifacts()
        .filter(|a| a.kind != ArtifactKind::Settings)
        .map(|a| (a, a.kind))
        .collect();

    // Ahead of the first write: past it a refused name leaves a half-applied run.
    if let Some(row) = dev_collision(&work, state, intent, &force, target) {
        return InstallRun {
            items: vec![row],
            settings: SettingsOutcome::default(),
            abandoned: Vec::new(),
            retained: Vec::new(),
            halted: true,
            kept_beside: BTreeSet::new(),
            clients_skipped: Vec::new(),
        };
    }

    // Loaded once per run for the cross-scope shadow check (one small
    // JSON read); `None` when the other scope has no readable state.
    let other_scope = other_scope_state(target, roots);

    progress.start(work.len());
    let mut results = Vec::with_capacity(work.len());
    let mut abandoned = Vec::new();
    let mut retained = Vec::new();
    let mut native_skipped: Vec<(ArtifactKind, String, Vec<ClientSkipped>)> = Vec::new();
    for (index, (artifact, kind)) in work.into_iter().enumerate() {
        progress.advance(index + 1, &format!("{kind} {}", artifact.name));
        let reference = ArtifactRef {
            kind,
            name: artifact.name.clone(),
            source: artifact.source.to_declared(),
        };
        // The report target and the decline warning must reflect what
        // `install_one` will actually do, which is driven by the SAME
        // `effective_clients` set it uses — the current `--client`
        // selection PLUS every still-resolvable client a prior record
        // materialized — not the raw `--client` set. A narrowed selection
        // naming only kind-declining clients (e.g. `--client codex` for a rule)
        // still re-materializes and re-records the prior clients at a new pin,
        // so it must report their target and must NOT warn "recording no
        // output". Computing this from `target.clients()` alone would lie.
        let recorded_before = state.get(kind, &artifact.name).cloned();
        let effective = effective_clients(target, kind, &artifact.name, recorded_before.as_ref(), roots);
        if effective.is_empty() {
            // No selected client — and no still-resolvable recorded client —
            // can host this kind: the artifact installs nowhere (this is
            // exactly when `install_one` records zero outputs and returns
            // `Skipped`). Name the selected clients so the user knows why; this
            // is the single user-facing warning for the decline path (the
            // per-client skip in `install_one` stays at debug to keep the
            // common case quiet).
            // A client that hosts the kind but rejects this agent's name gets
            // the grammar warning instead: "no native target" would be false.
            let rejected = name_rejecting_clients(target, kind, &artifact.name);
            for (client, grammar) in &rejected {
                warn_name_rejected(kind, &artifact.name, *client, *grammar);
            }
            let declined = target
                .clients()
                .iter()
                .filter(|c| !rejected.iter().any(|(r, _)| r == *c))
                .map(ToString::to_string)
                .collect::<Vec<_>>()
                .join(", ");
            // The mod phase says why a client does not host a mod, once per client.
            if !declined.is_empty() && kind != ArtifactKind::Mod {
                tracing::warn!(
                    "{declined} cannot host {kind} '{}': no native target for {kind}; recording no output",
                    artifact.name
                );
            }
        }
        let report_target = effective
            .first()
            .map(|c| destination_among(target, *c, kind, &artifact.name, &effective, roots));
        let mut left = Vec::new();
        let mut kept = Vec::new();
        let mut skipped_here = Vec::new();
        let result = install_one(
            artifact,
            kind,
            access,
            materializer,
            target,
            state,
            roots,
            anchor,
            force.overrides(kind, &artifact.name),
            intent,
            &mut left,
            &mut kept,
            &mut skipped_here,
        )
        .await
        .map_err(|e| e.naming(target.grim()));
        if !skipped_here.is_empty() {
            native_skipped.push((kind, artifact.name.clone(), skipped_here));
        }
        retained.extend(kept.into_iter().map(|path| (kind, artifact.name.clone(), path)));
        abandoned.extend(left.into_iter().map(|entry| {
            let package = artifact.name.clone();
            (kind, Abandoned { package, entry })
        }));
        if result.is_ok()
            && let Some(other) = &other_scope
        {
            warn_cross_scope_shadow(other, kind, &artifact.name, target);
        }
        results.push(ArtifactInstall {
            reference,
            target: report_target,
            result,
        });
        persist_progress(state, target);
    }
    progress.finish();
    let mut outcome = SettingsOutcome::default();
    let mut kept_beside = BTreeSet::new();
    // A record outlives its lock row, so an empty lock can still have work: the
    // package that left it. A project with neither never enters.
    if let Some(full) = settings.lock()
        && (!full.settings.is_empty() || state.iter_records().any(|record| record.kind == ArtifactKind::Settings))
    {
        let phase = settings_phase::apply(full, &input, &force, state, kept, preloaded, settings.reach()).await;
        results.extend(phase.rows);
        outcome = phase.outcome;
        kept_beside = phase.kept_beside;
        for Abandoned { entry, .. } in &phase.abandoned {
            let element = entry
                .element
                .as_deref()
                .map(|text| format!(" ({text})"))
                .unwrap_or_default();
            tracing::warn!(
                "{} {}{element}: left in place, grim no longer tracks it",
                entry.path.display(),
                entry.pointer
            );
        }
        abandoned.extend(phase.abandoned.into_iter().map(|left| (ArtifactKind::Settings, left)));
    }
    InstallRun {
        items: results,
        settings: outcome,
        abandoned,
        retained,
        halted: false,
        kept_beside,
        clients_skipped: native_skipped,
    }
}

/// The first work item whose record sits on the other side of the dev marker.
///
/// A dev install and a locked artifact share one `(kind, name)` record and one
/// destination, so installing either over the other replaces its files without
/// a word. Dev over dev and declared over declared are ordinary reinstalls.
/// `--force` lets a declared install replace the dev copy. It never lets a dev
/// install replace a locked artifact: the next declared install would refuse.
fn dev_collision(
    work: &[(&LockedArtifact, ArtifactKind)],
    state: &InstallState,
    intent: InstallIntent,
    force: &ForceScope,
    target: &InstallTarget,
) -> Option<ArtifactInstall> {
    let (artifact, kind) = work.iter().find(|(artifact, kind)| {
        state.get(*kind, &artifact.name).is_some_and(|record| {
            record.dev != intent.is_dev() && !(record.dev && force.overrides(*kind, &artifact.name))
        })
    })?;
    let reference = ArtifactRef {
        kind: *kind,
        name: artifact.name.clone(),
        source: artifact.source.to_declared(),
    };
    let held = if intent.is_dev() {
        InstallErrorKind::HeldByLock
    } else {
        InstallErrorKind::HeldByDevInstall
    };
    let error = InstallError::with_reference(reference.clone(), held).naming(target.grim());
    Some(ArtifactInstall {
        reference,
        target: None,
        result: Err(error.into()),
    })
}

/// Best-effort mid-run persist of install state, after every artifact.
///
/// The record `install_one` just wrote describes files that are already on
/// disk, and the window to the caller's batch-end persist spans the next
/// artifact's registry fetch. A crash (or a Ctrl-C) inside that window would
/// otherwise leave the state file naming the old content — indistinguishable
/// from a local modification, and refused by the integrity gate on every
/// retry until `--force`.
///
/// The authoritative write stays [`InstallState::persist`] at the end of
/// [`install_and_persist`]: it also reaps the pre-relocation legacy state
/// file, which needs the config path this seam does not carry. A failure here
/// is therefore logged, not surfaced — the same failure will surface from that
/// write, and warning twice would only add noise to it.
pub(crate) fn persist_progress(state: &InstallState, target: &InstallTarget) {
    if target.scope() == ConfigScope::Project
        && let Err(e) = InstallState::ensure_project_state_dir(target.workspace())
    {
        tracing::debug!("install-state directory not ready for a mid-run save: {e}");
        return;
    }
    // Under the state-file lock: a status commit that reloads before this save
    // and writes after it would drop the record this run just wrote.
    if let Err(e) = state.save_locked() {
        tracing::debug!("mid-run install-state save failed; deferred to the batch-end persist: {e}");
    }
}

/// The OTHER scope's install state, for the cross-scope shadow check.
/// Best-effort: any read/parse failure yields `None` — the check must
/// never fail or slow an install.
///
/// Direction note: only project → global is reachable today. A global
/// install resolves its workspace to `$GRIM_HOME` (see
/// `scope_resolution::resolve_in`), so the global arm looks for a
/// `.grimoire/state.json` that never exists there and degrades to `None`;
/// warning global installs about project copies would need the invoking
/// cwd threaded down.
fn other_scope_state(target: &InstallTarget, roots: &AnchorRoots) -> Option<InstallState> {
    match target.scope() {
        ConfigScope::Project => {
            let path = InstallState::global_path(&roots.grim_home.join("state"));
            InstallState::read_global(&path, roots)
                .ok()
                .map(|read| read.exempt(Exempt::CrossScopeShadow))
        }
        ConfigScope::Global => {
            let workspace = target.workspace();
            InstallState::read_project(workspace, &roots.grim_home, &workspace.join("grimoire.toml"))
                .ok()
                .map(|read| read.exempt(Exempt::CrossScopeShadow))
        }
    }
}

/// Warn when `(kind, name)` is also installed at the other scope for a
/// client this install targets: both copies are visible to that client,
/// and the vendor's own precedence decides which wins.
fn warn_cross_scope_shadow(other: &InstallState, kind: ArtifactKind, name: &str, target: &InstallTarget) {
    let Some(record) = other.get(kind, name) else {
        return;
    };
    let overlapping: Vec<&str> = record
        .outputs
        .iter()
        .map(|out| out.client.as_str())
        .filter(|client| target.clients().iter().any(|c| c.as_str() == *client))
        .collect();
    if overlapping.is_empty() {
        return;
    }
    let other_scope = match target.scope() {
        ConfigScope::Project => ConfigScope::Global,
        ConfigScope::Global => ConfigScope::Project,
    };
    tracing::warn!(
        "{kind} '{name}' is also installed at {other_scope} scope for {}; both copies are visible to that client",
        overlapping.join(", ")
    );
}

/// Warn once when a global Copilot skill routed into the shared
/// `.agents/skills` pool via `shared_skills` is invisible to Copilot because
/// COPILOT_HOME/--config-dir names a non-default root — Copilot stops
/// scanning that pool entirely on such a host (watchlist: "Pool gap").
/// Narrow warn, not a skip: the skill still installs, it just may go unread
/// by Copilot.
///
/// A free function, not inlined into [`install_and_persist`], so `grim
/// update` — which bypasses that function and calls
/// [`install_all_with_progress`] directly — can run the same check. The
/// condition is a target/config property (`is_shared_skills`,
/// `COPILOT_HOME`), not an artifact one: checking it once per run at the
/// point the target is resolved, rather than per artifact inside the
/// materialize loop, means an unchanged, already-installed skill (every
/// existing user on a later `install`/`update`, or anyone who sets
/// COPILOT_HOME after installing) still gets the warning even though the
/// per-artifact integrity gate short-circuits it to `AlreadyInstalled`
/// before the loop runs.
pub(crate) fn warn_copilot_pool_gap(target: &InstallTarget, scope: crate::config::scope::ConfigScope) {
    if scope == crate::config::scope::ConfigScope::Global
        && target
            .clients()
            .contains(&crate::install::client_target::ClientTarget::Copilot)
        && target.is_shared_skills(crate::install::client_target::ClientTarget::Copilot)
        && crate::install::vendor_copilot::copilot_home_diverges_from_default(
            crate::install::vendor::env_dir("COPILOT_HOME"),
            crate::install::vendor::home_dir(),
        )
    {
        tracing::warn!(
            "shared_skills is set for copilot, but COPILOT_HOME/--config-dir is set to a non-default \
             root; Copilot CLI stops scanning ~/.agents/skills once that root diverges from \
             $HOME/.copilot, so global skills installed to the pool may not be discovered by Copilot"
        );
    }
}

/// Materialize `lock` into `target`'s clients, persist the resulting state,
/// then converge each involved client's vendor-owned config.
///
/// The shared install pipeline wrapping [`install_all_with_progress`]:
/// `grim install` (the whole lock), `grim add` (the freshly-declared entry
/// only), and the TUI install action all funnel through it, so the
/// persist + config-sync steps live in exactly one place. Callers differ
/// only in which `lock` projection they pass, the `force` flag, and the
/// `progress` sink; everything downstream of `install_all` is shared.
///
/// The per-item outcomes are returned for the caller to render. A persist
/// failure is a hard error (as [`InstallErrorKind::TargetIo`]) that keeps the
/// settings step's outcome; a config-sync failure is warn-only because the
/// artifacts and state are already on disk. `grim_home` is read from `roots`,
/// so the caller passes only the remaining persist coordinates (`scope`,
/// `workspace`, `config_path`).
///
/// One pre-flight gate runs before any of that: a *generic-client fallback*
/// target (nothing selected, nothing detected) whose artifact set declines
/// in full is refused with [`InstallErrorKind::NoInstallableClient`] (78).
/// It lives here rather than in `InstallTarget::parse` because only this
/// seam sees both the target and the lock — and because `grim context`
/// resolves the same target through `parse` and must never error.
///
/// `adds` scopes the converge past the install: a named action passes its
/// closure, a whole-lock one [`SyncAdds::Every`].
#[expect(
    clippy::too_many_arguments,
    reason = "the install seam plus the paths it persists to; a wrapper struct would only rename them"
)]
pub async fn install_and_persist<M: ArtifactMaterializer>(
    lock: &GrimoireLock,
    access: &Arc<dyn OciAccess>,
    materializer: &M,
    target: &InstallTarget,
    state: &mut InstallState,
    roots: &AnchorRoots,
    scope: ConfigScope,
    workspace: &Path,
    config_path: &Path,
    force: ForceScope,
    intent: InstallIntent,
    adds: SyncAdds<'_>,
    progress: &dyn InstallProgress,
    settings: SettingsRun<'_>,
    mods: ModReach<'_>,
) -> Result<InstallRun, InstallFailure> {
    // C-101: once every mutating seam attaches a policy, a missing one here is
    // a seam that forgot to — caught in tests, skipped (C-101 step 2) in release.
    debug_assert!(
        target.hook_policy().is_some() || lock.hooks.is_empty(),
        "install_and_persist installs hooks without a hook policy"
    );
    refuse_uninstallable_fallback(lock, target, state, roots)?;
    refuse_stale_edges(lock, access, state, roots)
        .await
        .map_err(|e| e.naming(target.grim()))?;
    // The fallback is the right default for the pool-reading clients, but a
    // Claude Code user on a bare workspace gets an `installed` row and a
    // skill in a pool Claude never reads (issue #113). Say so once, here, so
    // `add`, `install`, and the TUI all name the pool and both selection
    // knobs — `add` has no `--client` flag.
    if target.is_generic_fallback() {
        tracing::warn!(
            "no AI client detected; installing into the cross-vendor `.agents/skills` pool, which Claude Code and \
             most other clients do not read — select a client with --client or `[options].clients`"
        );
    }

    warn_copilot_pool_gap(target, scope);

    // Pre-mutation snapshot for the config sync below. An install is mostly
    // additive, but not purely: a rule whose new version DROPPED its support
    // directory replaces its own record, retiring the output that named the
    // directory `install_one`'s `cleanup` deletes on the swap (the removal is
    // unconditional on `cleanup`, precisely so a dropped support dir is
    // reaped; `reap_moved_outputs` never sees it — its guard 2 `continue`s
    // because the index target is unchanged). Passing an empty set here would
    // leave that rule's `claudeMdExcludes` element behind forever.
    let before = state.clone();

    // Path sources resolve against the config file's directory.
    let anchor = config_path.parent().unwrap_or_else(|| Path::new("."));
    let mut run = install_all_with_progress(
        lock,
        access,
        materializer,
        target,
        state,
        roots,
        anchor,
        force.clone(),
        intent,
        progress,
        settings,
    )
    .await;

    // Persist whatever installed (some artifacts may land before another
    // fails) before surfacing any per-item error.
    if let Err(error) = persist_and_converge(
        state,
        &before,
        target,
        workspace,
        scope,
        roots,
        config_path,
        adds,
        "installed",
    ) {
        // The caller gets no run to close, and the values already moved.
        settings_phase::warn_restart(&run.settings.changes);
        return Err(InstallFailure {
            error,
            settings: run.settings,
        });
    }

    // Before the caller decides the exit, so a failed row never skips the mod disarm.
    mod_phase::converge(target, lock, access, roots, scope, workspace, mods, &force)
        .await
        .apply_to(&mut run.items);

    Ok(run)
}

/// What the hook pass of [`persist_and_converge`] wrote.
#[derive(Debug, Default)]
pub(crate) struct Converged {
    /// Whether a client's hook registrations or dispatch rows were armed or
    /// re-armed. A disarm does not count.
    pub(crate) hooks: bool,
}

/// Persist `state`, then converge vendor-owned config and the hook dispatch
/// table on it: the shared tail of every installing command. `adds` names the
/// rules whose managed entry vendor sync may add and, as a closure, the hooks
/// whose arming converge may write; `applied` is the past participle the
/// sync-failure warning reports.
///
/// `before` must predate every mutation of the run: an output it does not name
/// is never retired, so that output's managed config entry outlives its files
/// for good. Hook converge reads the whole of `state` for the policy and each
/// hook's payload, so a closure narrows what it writes, never what it checks.
///
/// # Errors
///
/// [`InstallErrorKind::TargetIo`] when the persist fails; neither pass runs
/// then. A config-sync failure is warn-only.
#[expect(
    clippy::too_many_arguments,
    reason = "the caller's warning word and add scope join seven persist and converge coordinates; a params struct is a separate transformation"
)]
pub(crate) fn persist_and_converge(
    state: &InstallState,
    before: &InstallState,
    target: &InstallTarget,
    workspace: &Path,
    scope: ConfigScope,
    roots: &AnchorRoots,
    config_path: &Path,
    adds: SyncAdds<'_>,
    applied: &str,
) -> Result<Converged, InstallError> {
    // One `persist` seam handles project-scope dir creation, the atomic write,
    // and the legacy reap.
    state
        .persist(scope, workspace, &roots.grim_home, config_path)
        .map_err(|e| match e {
            PersistError::EnsureDir { path, source } | PersistError::Save { path, source } => {
                InstallError::without_reference(InstallErrorKind::TargetIo { path, source })
            }
        })?;

    // Not `target.clients()`: a pruned orphan, a reaped dropped client and a rule
    // whose new version dropped its support directory can each retire an output
    // for a client outside `--client`, and its managed entry (an MCP registration,
    // OpenCode's `instructions` glob, Claude's `claudeMdExcludes` element) would
    // outlive its files. `sync_client_set` says why that miss is permanent.
    let retired = crate::install::install_state::retired_outputs(before, state);
    for client in crate::install::install_state::sync_client_set(target.clients(), &retired) {
        // The artifacts and state are on disk, so a vendor config grim cannot
        // parse or read skips its registration and never fails the command.
        if let Err(e) = client.vendor().sync_config(state, workspace, scope, &retired, adds) {
            tracing::warn!(
                client = %client,
                error = %e,
                "vendor config sync failed; artifacts {applied} and state saved, registration skipped"
            );
        }
    }
    // A separate pass after the sync loop: it needs the policy `sync_config`
    // cannot see. Its client set is the hook-capable roster, never the set above:
    // the dispatch table is replaced wholesale, so a narrowed set would drop a
    // sibling client's rows from the union.
    let only = match adds {
        SyncAdds::Within(closure) => Some(closure),
        SyncAdds::Every | SyncAdds::Nothing => None,
    };
    let hooks =
        crate::install::hook_registrar::converge_for(target.hook_policy(), state, workspace, scope, roots, only)
            .iter()
            .any(|(_, sync)| matches!(sync, crate::install::hook_registrar::HookSync::Armed(_)));

    Ok(Converged { hooks })
}

/// C-101: the hook gates, in fixed order, ahead of the integrity gate — each
/// refusal happens before any fetch. `None` means "fall through to main's
/// unchanged install path".
///
/// 1. A reserved or malformed **binding** name never materializes: the payload
///    dir is named by it, so `bin` would land in grim's own
///    `$GRIM_HOME/hooks/bin/`. No record is written — there is nothing for
///    `grim uninstall` to reach.
/// 2. **No policy** means this invocation neither arms, reaps, nor
///    materializes hooks. The existing record is left untouched. Mutating seams
///    `debug_assert!` a policy, so this is the release-build belt.
/// 3. A policy that will **not arm** this hook skips it; a zero-output record
///    is written only when none exists (S-001), so a flag flip never orphans a
///    payload a previous install wrote.
///
/// A fourth, fail-closed guard (not in the design, recorded as a deviation):
/// the target's `$GRIM_HOME` must be the one `roots` anchors against, or the
/// payload would be written somewhere the record cannot name.
fn hook_gate(
    artifact: &LockedArtifact,
    target: &InstallTarget,
    state: &mut InstallState,
    roots: &AnchorRoots,
    intent: InstallIntent,
) -> Option<InstallOutcome> {
    if let Some(reason) = crate::oci::hook::binding_name_refusal(&artifact.name) {
        tracing::warn!("hook '{}' not installed: {reason}", artifact.name);
        return Some(InstallOutcome::Skipped(reason));
    }
    let Some(policy) = target.hook_policy() else {
        let reason = "no hook policy was resolved for this command; run `grim install` to arm hooks".to_string();
        tracing::warn!("hook '{}' not installed: {reason}", artifact.name);
        return Some(InstallOutcome::Skipped(reason));
    };
    if let Some(reason) = policy.refusal_reason(&artifact.name, &artifact.source) {
        tracing::warn!("hook '{}' not installed: {reason}", artifact.name);
        if state.get(ArtifactKind::Hook, &artifact.name).is_none() {
            state.record(InstallRecord {
                kind: ArtifactKind::Hook,
                name: artifact.name.clone(),
                source: tagless(&artifact.source),
                dev: intent.is_dev(),
                outputs: Vec::new(),
            });
        }
        return Some(InstallOutcome::Skipped(reason));
    }
    if target.grim_home() != roots.grim_home {
        let reason = format!(
            "the install target's $GRIM_HOME ({}) differs from the anchor root ({}); nothing written",
            target.grim_home().display(),
            roots.grim_home.display()
        );
        tracing::warn!("hook '{}' not installed: {reason}", artifact.name);
        return Some(InstallOutcome::Skipped(reason));
    }
    None
}

/// Deprecation text for an already-published rule that ships a support directory.
pub(crate) fn support_dir_deprecation(name: &str, publisher: &str) -> String {
    format!(
        "rule '{name}' ships a support directory, which is deprecated: its files load as extra rules in some clients. Ask the publisher of {publisher} to move them into a skill the rule requires; grim 0.16.0 and later no longer publish such a rule (https://grimoire.rs/upgrading.html#rule-support-dir)"
    )
}

/// Install one artifact into every selected client through the integrity
/// gate. An entry left in a user's file while its output was dropped is
/// pushed onto `abandoned`; an edited file kept at a relocated vendor root,
/// onto `retained`.
#[expect(
    clippy::too_many_arguments,
    reason = "one artifact's slice of the install seam's inputs, threaded unchanged"
)]
async fn install_one<M: ArtifactMaterializer>(
    artifact: &LockedArtifact,
    kind: ArtifactKind,
    access: &Arc<dyn OciAccess>,
    materializer: &M,
    target: &InstallTarget,
    state: &mut InstallState,
    roots: &AnchorRoots,
    anchor: &Path,
    force: bool,
    intent: InstallIntent,
    abandoned: &mut Vec<super::uninstall::AbandonedEntry>,
    retained: &mut Vec<PathBuf>,
    native_skipped: &mut Vec<ClientSkipped>,
) -> Result<InstallOutcome, crate::error::Error> {
    use crate::install::install_state::ClientOutput;

    // MCP descriptors never materialize files; they register entries in
    // client MCP configs on a dedicated path.
    if kind == ArtifactKind::Mcp {
        return install_mcp(artifact, access, target, state, roots, anchor, force, intent, abandoned).await;
    }

    if kind == ArtifactKind::Hook
        && let Some(skip) = hook_gate(artifact, target, state, roots, intent)
    {
        return Ok(skip);
    }

    let pinned_str = artifact.source.provenance();

    // Integrity gate (shared helper): refuses on drift, and short-circuits to
    // AlreadyInstalled only when every output this pass writes is intact, the
    // pin is unchanged, AND the record covers every targeted client. A
    // declined-kind record has zero outputs, so `covers_targets` is false for
    // any client that could support the kind, which never masks a later
    // supported install (F-1).
    let (mut gate, recorded) = gate_after_proof(artifact, access, target, state, roots, anchor, force).await?;
    // A hand edit on a client the consent gate withdraws is not a refusal: that
    // client's output stays, and only the clients still installed are judged.
    if matches!(gate, Some(InstallOutcome::Refused { .. }))
        && let Some(rec) = &recorded
        && let Some(package) = rescan_installed(artifact, kind, access, anchor, materializer).await
    {
        let peers = effective_clients(target, kind, &artifact.name, Some(rec), roots);
        let skips = native_skips(&package, kind, &artifact.name, target, &peers, &peers, roots);
        if !skips.is_empty() {
            let gone: Vec<ClientTarget> = skips.iter().map(|skip| skip.client).collect();
            let rest = InstallRecord {
                outputs: retained_outputs(rec, &gone, &[]),
                ..rec.clone()
            };
            gate = integrity_gate(Some(&rest), &artifact.source, target, roots, force, None)?;
        }
    }
    if let Some(outcome) = gate {
        // An intact install is not past the consent gate: consent that ended
        // since (a revoke, the flag, a drifted field set) withdraws the output.
        if matches!(outcome, InstallOutcome::AlreadyInstalled)
            && let Some(rec) = &recorded
            && let Some(withdrawn) = native_withdrawal(
                artifact,
                kind,
                access,
                materializer,
                target,
                state,
                roots,
                anchor,
                rec,
                native_skipped,
            )
            .await
        {
            return Ok(withdrawn);
        }
        return Ok(outcome);
    }

    // Fetch-before-gate (plan C3.3): an artifact whose kind NO candidate
    // client (current selection or a still-resolvable recorded one) can
    // host never touches the network or the materializer. The prior-record
    // half of `effective_clients` is what keeps this from
    // stranding a still-active recorded client at the old pin when a
    // narrowed `--client` selection happens to name only kind-declining
    // clients — see that function's doc comment.
    // The same peer set decides a skill's pool destination below, so the
    // materialize loop and `status` agree on where each client lands. A mod has
    // no peer here, whatever its vendor answers: only the mod phase writes one,
    // so this path records nothing and writes nothing.
    let peers = effective_clients(target, kind, &artifact.name, recorded.as_ref(), roots);
    if peers.is_empty() {
        // A mod's record lives in the mod store only; a state file never carries one.
        if kind != ArtifactKind::Mod {
            state.record(InstallRecord {
                kind,
                name: artifact.name.clone(),
                source: tagless(&artifact.source),
                dev: intent.is_dev(),
                outputs: Vec::new(),
            });
        }
        return Ok(InstallOutcome::Skipped(skipped_reason(target, kind, &artifact.name)));
    }

    // Materialize the canonical tree once into a temp dir; every client
    // target then transforms/copies from that single extracted tree.
    let StagedArtifact {
        dir: staging,
        canonical,
        support_dir: staged_support,
        native_active,
        ..
    } = stage_locked_artifact(artifact, kind, access, anchor, materializer, &std::env::temp_dir()).await?;
    // A rebound multi-file rule installs its support dir under the BINDING
    // name (consistent footprint for uninstall), but the index body's
    // relative links still point at the original stem — warn, don't fail.
    if staged_support.is_some()
        && let Some(stem) = canonical.file_stem()
        && stem != std::ffi::OsStr::new(&artifact.name)
    {
        tracing::warn!(
            "rule '{}' was renamed from '{}': its support directory installs as '{}/' and relative links inside the index may not resolve",
            artifact.name,
            stem.to_string_lossy(),
            artifact.name
        );
    }
    if staged_support.is_some() {
        let publisher = match &artifact.source {
            crate::lock::LockedSource::Registry(pinned) => pinned.registry_repository(),
            crate::lock::LockedSource::Path { path, .. } => path.to_string(),
        };
        tracing::warn!("{}", support_dir_deprecation(&artifact.name, &publisher));
    }

    // Read once, for the Kilo global-agent expansion-token decline below: an
    // agent body a `.ok()` best-effort parse cannot read is left to fail
    // properly inside `materialize_agent` instead.
    let agent_body = (kind == ArtifactKind::Agent)
        .then(|| std::fs::read_to_string(&canonical).ok())
        .flatten()
        .and_then(|doc| crate::skill::agent_frontmatter::AgentFrontmatter::parse_doc(&doc, &canonical).ok())
        .map(|parsed| parsed.body);

    // Effective materialize set: the explicit `--client` targets PLUS — only
    // when the pin changed — every still-active recorded client. Version is an
    // artifact-level property: all clients in a record move to the new pin
    // together, so a subset `--client` install at a NEW version re-materializes
    // the other active clients too. This keeps the invariant "every output in a
    // record is at `record.pinned`" true. When the pin is unchanged the set
    // stays equal to the target, so other active clients are re-attached at
    // their existing (same-pin, non-stale) hash by the merge step below.
    let pin_changed = recorded
        .as_ref()
        .is_some_and(|rec| !rec.source.eq_content(&artifact.source));
    let mut materialize_set: Vec<crate::install::client_target::ClientTarget> = target.clients().to_vec();
    let mut preserved = preserved_recorded_clients(
        pin_changed,
        recorded.as_ref(),
        target.configured_clients(),
        roots,
        &mut materialize_set,
    );
    preserved.sort_by_key(|c| c.as_str());

    // A vendor may decline a kind it has no native target for (Codex declines
    // rules), or host the kind but have no surface for it at this scope
    // (Junie has no global rules directory). Drop both from the effective set:
    // no dest, no materialize, no record for them. Neither ever has a recorded
    // output, so the pin-change re-add above only carries supporting clients —
    // the target set is the sole source of skipped ones. The user-facing
    // warning for "no client could host this artifact" is raised once by the
    // caller when the whole supporting set is empty.
    materialize_set.retain(|client| {
        // The same predicate the fetch-before-gate used, so the two cannot
        // disagree about who gets written. `install_one` returns early for
        // `Mcp`, so this only ever judges Skill/Rule/Agent.
        let supported = client_supports_kind(*client, kind, target.workspace(), target.scope());
        if !supported {
            // A `Declined` kind has no native target anywhere; `Degraded`/
            // `Native` both host it (Degraded materializes with a
            // fidelity-loss warning at render). This per-client skip is
            // expected and logged at debug only, so a rule installed into a
            // default set that merely *includes* Codex stays quiet on stderr.
            if kind_is_permanently_declined(*client, kind) {
                tracing::debug!("{client} has no native target for {kind} '{}'; skipping", artifact.name);
            } else {
                // The client DOES host this kind — it just has no surface for
                // it at this scope. Silence would be misleading here: the user
                // selected a client the matrix says supports the kind, and it
                // is about to write nothing.
                // S-104: a hook scope gap is A1's tracked project file, not a
                // surface the client never reads, so it gets its own wording.
                if kind == ArtifactKind::Hook {
                    tracing::warn!(
                        "hook '{}' skipped for {client}: {client} hooks are global-only (its project hook file \
                         is tracked in the repository); install with --global",
                        artifact.name
                    );
                } else {
                    tracing::warn!(
                        "{kind} '{}' skipped for {client}: {client} has no {kind} directory at {} scope, \
                         so grim wrote nothing rather than install where it is never read",
                        artifact.name,
                        target.scope()
                    );
                }
            }
            return false;
        }
        let fits = name_fits(*client, kind, &artifact.name);
        if !fits && let Some(grammar) = client.vendor().agent_name_grammar() {
            warn_name_rejected(kind, &artifact.name, *client, grammar);
        }
        if fits
            && let Some(body) = &agent_body
            && let Some(token) = kilo_global_agent_token(*client, kind, target.scope(), body)
        {
            tracing::warn!(
                "agent '{}' skipped for {client}: its body contains a `{token}` expansion token, \
                 which Kilo substitutes in a global agent",
                artifact.name
            );
            return false;
        }
        fits
    });

    // The consent gate for gated native fields, evaluated on the staged
    // content before any write: a gated client is left out, and what an earlier
    // install wrote there under consent that has since ended is withdrawn.
    let mut native_kept: Vec<ClientOutput> = Vec::new();
    let mut native_gone: Vec<ClientTarget> = Vec::new();
    if let Some(package) = consent::native_package(kind, &artifact.name, &artifact.source, &canonical, native_active) {
        let skips = native_skips(&package, kind, &artifact.name, target, &materialize_set, &peers, roots);
        if !skips.is_empty() {
            native_gone = skips.iter().map(|skip| skip.client).collect();
            native_kept = report_and_withdraw(
                &skips,
                &package,
                kind,
                &artifact.name,
                target,
                recorded.as_ref(),
                roots,
                native_skipped,
            );
            materialize_set.retain(|client| !native_gone.contains(client));
        }
    }
    if !native_gone.is_empty()
        && !pin_changed
        && !materialize_set.is_empty()
        && let Some(rec) = &recorded
        && materialize_set
            .iter()
            .all(|client| client_output_is_current(rec, *client, kind, &artifact.name, target, &peers, roots))
    {
        // What is left is intact and covers every client this pass writes,
        // so the pass is the no-op it would be without the skipped client.
        let outputs = retained_outputs(rec, &native_gone, &native_kept);
        state.record(InstallRecord {
            kind,
            name: artifact.name.clone(),
            source: rec.source.clone(),
            dev: rec.dev,
            outputs,
        });
        return Ok(InstallOutcome::AlreadyInstalled);
    }

    // Untracked-clobber gate: a destination that exists on disk with no
    // recorded output for its client was not written by grim, so
    // overwriting it would clobber a hand-authored file. Refuse unless
    // forced. Exception — identical footprint: rendering is
    // deterministic per the Vendor contract, so when the on-disk
    // footprint hash equals what this install would write, the files
    // are adopted into the record instead (repairs the "state file
    // lost, outputs intact" case).
    let mut adopted = 0usize;
    if !force {
        for client in &materialize_set {
            let dest = destination_among(target, *client, kind, &artifact.name, &peers, roots);
            // "Tracked" must mean tracked **at this destination**, not merely
            // "this client has a record somewhere". A layout move — a release
            // that relocated a render layout, or the user flipping
            // `[options.vendors.<name>].shared_skills` — makes the two
            // diverge: the record proves grim wrote the OLD path, and says
            // nothing about who wrote the new one. Comparing on client alone
            // let a flip silently `remove_path` a hand-authored file at the
            // destination, with no refusal and no `--force` needed, while the
            // identical file with no record at all was correctly refused.
            //
            // The comparison is the stored `(anchor, relative)` pair, the same
            // one `output_at_current_layout` uses — and it is matched against
            // **every** output in the record, not just this client's. The
            // shared-pool dedup means several clients legitimately own one
            // directory, so "untracked" has to mean "no recorded output claims
            // this path"; asking only about this client would refuse a
            // destination grim itself wrote, for a sibling, in this very
            // record. When the destination cannot be anchored on this host
            // there is nothing to compare, so the answer falls back to the
            // client-level one — `output_at_current_layout`'s rule that an
            // uncomputable layout counts as current.
            //
            // Sibling: the MCP untracked gate in `install_mcp` keys on the
            // same shape — stored pair, plus the entry pointer and the
            // recorded value hash in place of the footprint hash below.
            let here =
                crate::install::path_anchor::AnchoredPath::from_target(&dest, target.scope(), *client, kind, roots)
                    .ok();
            // A rule's support dir always lives at `<parent>/<name>/`;
            // `footprint_hash` treats an absent support dir as no support,
            // which matches both the recorded footprint and the preview when
            // this version ships none.
            let existing_support = match kind {
                ArtifactKind::Rule => dest.parent().map(|p| p.join(&artifact.name)),
                _ => None,
            };
            // Pair equality proves a record NAMES this path. It does not
            // prove grim wrote the bytes now at it: two anchor roots can
            // alias onto one location across runs (a vendor directory
            // variable set for one run and unset for the next), and then a
            // hand-authored file classifies to the very pair the record
            // holds. Require the recorded content hash too, so a mismatch
            // routes into the same forceable refusal — or identical-content
            // adoption — an unrecorded destination takes. grim's own copies
            // at a pre-override root hash-match by construction, so the
            // layout-relocation flows that rest on pair-match adoption are
            // unaffected.
            //
            // The integrity gate has usually hashed this same path already:
            // whenever `here` is `Some` it resolves the record to this very
            // location, and refuses first. The redundancy is deliberate —
            // this gate is the last thing between `remove_path` and a file
            // grim did not write, and it should not need another gate's
            // coverage to be correct.
            let tracked = recorded
                .as_ref()
                .and_then(|rec| {
                    rec.outputs.iter().find(|out| match &here {
                        Some(current) => current == &out.target,
                        None => out.client == client.as_str(),
                    })
                })
                .is_some_and(|out| {
                    // Nothing on disk to protect (a deleted output about to
                    // be re-materialized), or the bytes are the recorded
                    // ones. A footprint that cannot be hashed at all — the
                    // symlink shapes below — counts as untracked and falls
                    // through to their dedicated refusal.
                    (!dest.exists() && !dest.is_symlink())
                        || footprint_hash_for_record(kind, &dest, existing_support.as_deref(), &out.content_hash)
                            .is_ok_and(|h| h == out.content_hash)
                });
            if tracked {
                continue;
            }
            // Two symlink shapes the footprint comparison below cannot judge,
            // both refused with the same forceable `RefusedUntracked` the gate
            // already emits — the client's existing Overwrite dialog resolves
            // them, and the forced path unlinks the link itself (see the
            // widened `remove_path` condition below), never its target.
            //
            // - **Dangling**: `exists()` follows symlinks, so a stale link is
            //   invisible here and `materialize` would write THROUGH it,
            //   landing the artifact wherever it points, outside the anchor
            //   root.
            // - **Live, pointing at a directory**: `footprint_hash` stats with
            //   `symlink_metadata`, so the link is not `is_dir()` and is hashed
            //   as a file — then `read` follows it into the directory and
            //   fails `EISDIR`, aborting the whole install with an I/O error
            //   (74) instead of the forceable refusal this gate exists to
            //   produce. A skill destination is a directory, so this is the
            //   ordinary shape there.
            //
            // A live symlink to a FILE needs nothing: the hash reads the
            // target's bytes, so an identical footprint is still adopted
            // exactly as before.
            if dest.is_symlink() && (!dest.exists() || dest.is_dir()) {
                return Ok(InstallOutcome::RefusedUntracked {
                    client: client.to_string(),
                    path: dest,
                });
            }
            if !dest.exists() {
                continue;
            }
            // Would-be output: render into a staging preview and hash it.
            let request = crate::install::client_target::MaterializeRequest {
                kind,
                name: &artifact.name,
                artifact_root: &canonical,
                dest: &dest,
                scope: target.scope(),
                pinned: &pinned_str,
                support_dir: staged_support.as_deref(),
                render: target.render_context(*client, kind, &artifact.name, &dest, native_active),
            };
            let matches = match super::adoption::preview_footprint_matches(
                *client,
                request,
                existing_support.as_deref(),
                staging.path(),
            ) {
                Ok(matches) => matches,
                // The write below skips this client, so nothing is clobbered.
                Err(InstallError {
                    kind: InstallErrorKind::NativeKeyRefused { .. },
                    ..
                }) => continue,
                Err(e) => return Err(e.into()),
            };
            if !matches {
                return Ok(InstallOutcome::RefusedUntracked {
                    client: client.to_string(),
                    path: dest,
                });
            }
            adopted += 1;
        }
    }

    // Materialize into every client in the effective set, replacing any prior
    // output, and record one output per client for the integrity record.
    //
    // Several shared-pool clients resolve their skills to ONE
    // `.agents/skills/<name>` directory. The universal skill renderer (D1a)
    // guarantees they render byte-identical, so copying + fsyncing + hashing
    // that directory once per client would be 4× pure waste (s2-perf). Dedup by
    // resolved destination: the first client to reach a distinct dest does the
    // copy + fsync + footprint hash; a sibling landing on the same dest reuses
    // that hash. Every client still gets its own `ClientOutput`, so the record
    // keeps the several-outputs-one-path shape the prune refcount guard
    // (`prune::shared_by_surviving_sibling`) relies on. A non-shared dest
    // (1 client → 1 dest) takes the exact path it always did (cache miss).
    let mut client_records: Vec<ClientOutput> = Vec::with_capacity(materialize_set.len());
    // Small association list (dest → footprint hash); `materialize_set` holds at
    // most one entry per vendor, so a linear scan beats a map's overhead.
    let mut materialized: Vec<(PathBuf, Digest)> = Vec::new();
    // The client whose destructive *publish* is in flight, if any. The new
    // footprint is staged into a sibling temp dir first (C-009), so this is
    // set only once staging succeeded and the `remove_path` + `rename` pair
    // below has begun — the one span in which a failure can leave grim's own
    // wreckage at the destination and make its recorded hash name bytes that
    // are gone. Cleared once the fresh output is recorded. A failure while
    // staging leaves the destination untouched and must NOT set it.
    //
    // Two support paths, and they are not interchangeable: `support_dest` is
    // `Some` only when THIS version ships a support dir and gives the recorded
    // shape, while `cleanup` is the location `<parent>/<name>` a support dir
    // occupies either way and is what the footprint must hash — the untracked
    // gate's `existing_support` reads that path, so a recovery hash keyed on
    // anything else would mismatch on the retry.
    type InFlight = (
        crate::install::client_target::ClientTarget,
        PathBuf,
        Option<PathBuf>,
        Option<PathBuf>,
    );
    let mut in_flight: Option<InFlight> = None;
    // Clients whose native value the client's format cannot hold: left out of
    // this pass like a gated client, with their own report reason.
    let mut value_refused: Vec<ClientTarget> = Vec::new();
    // Closure, not a bare loop: a hard failure on one client must not throw
    // away the clients that already replaced their destinations. Their files
    // are on disk, so the record has to describe them before the error
    // surfaces — see the partial-record branch below the loop.
    #[allow(
        clippy::result_large_err,
        reason = "the enclosing async fn returns this same error without tripping the lint (its signature is a Future, which the lint does not inspect); a closure signature is inspected, so the suppression lives here rather than reshaping the shared error type"
    )]
    let materialize_result = (|| -> Result<(), crate::error::Error> {
        for client in &materialize_set {
            let dest = destination_among(target, *client, kind, &artifact.name, &peers, roots);
            // A global Copilot rule normally routes to the native
            // `$COPILOT_HOME|~/.copilot/instructions/` dir. Only when no root
            // resolves does it fall back to the (inert) workspace layout,
            // which Copilot never scans — warn in that narrow sub-case.
            if kind == ArtifactKind::Rule
                && *client == crate::install::client_target::ClientTarget::Copilot
                && target.scope() == crate::config::scope::ConfigScope::Global
                && crate::install::vendor_copilot::global_native_root(
                    crate::install::vendor::env_dir("COPILOT_HOME"),
                    crate::install::vendor::home_dir(),
                )
                .is_none()
            {
                tracing::warn!(
                    "no resolvable Copilot root (COPILOT_HOME/HOME unset); global rule '{}' falls back to the workspace layout and will not be discovered by Copilot",
                    artifact.name
                );
            }
            // A rule's support dir always lives at `<parent>/<name>/`, whether
            // or not *this* version ships one. `cleanup` is that location (so a
            // version that drops its support dir still reaps the stale one);
            // `support_dest` is `Some` only when this version actually
            // materializes one (so the record + footprint hash cover it).
            let cleanup = match kind {
                ArtifactKind::Rule => dest.parent().map(|parent| parent.join(&artifact.name)),
                _ => None,
            };
            let support_dest = staged_support.as_ref().and(cleanup.clone());

            // Classified BEFORE the write (issue #90): an unanchorable
            // destination is refused here, never after it already landed
            // outside its root. `dest` / `support_dest` are the non-canonicalized (pre-symlink)
            // forms — the `from_target` caller invariant (§1.5). Computed per
            // client so pool siblings resolving to one path each record their own
            // (identical) output — the several-outputs-one-path refcount shape.
            let anchored_target =
                crate::install::path_anchor::AnchoredPath::from_target(&dest, target.scope(), *client, kind, roots)?;
            let anchored_support = match &support_dest {
                Some(sd) => Some(crate::install::path_anchor::AnchoredPath::from_target(
                    sd,
                    target.scope(),
                    *client,
                    kind,
                    roots,
                )?),
                None => None,
            };

            // Reuse a sibling pool client's footprint hash when this exact dest was
            // already materialized this pass; otherwise do the stage + swap + hash.
            let installed_hash = if let Some((_, hash)) = materialized.iter().find(|(d, _)| *d == dest) {
                if kind == ArtifactKind::Skill {
                    crate::install::expected_outputs::warn_pool_sibling(
                        *client,
                        &artifact.name,
                        &canonical,
                        &target.render_context(*client, kind, &artifact.name, &dest, native_active),
                    );
                }
                hash.clone()
            } else {
                // C-009 / S-007: render the whole footprint into a sibling temp
                // dir FIRST, and only publish it once it is complete. Rendering
                // is the part that fails (an unparseable index, a bad vendor
                // metadata literal), and it now fails with the destination still
                // holding its old content — where the previous remove-then-render
                // ordering destroyed the old output and left nothing, or a
                // half-copied tree, in its place.
                //
                // The temp dir is a SIBLING of the destination, not one under
                // `$TMPDIR` like the canonical staging dir above: `rename(2)`
                // cannot cross a filesystem. `store/atomic_write.rs` is not
                // reusable here either — it persists a single in-memory buffer,
                // and these destinations are directory trees from a multi-file
                // render.
                //
                // Residual window, deliberately left: publishing is `remove_path`
                // + `rename`, twice for a rule (index, then support dir), so a
                // crash *between* those syscalls can still strand the footprint.
                // Closing it needs `renameat2(RENAME_EXCHANGE)`, which is
                // Linux-only. Every in-process failure the materializer can
                // return is covered, and the partial-pass branch below repairs
                // what the syscall window can leave.
                let parent = dest
                    .parent()
                    .filter(|p| !p.as_os_str().is_empty())
                    .unwrap_or_else(|| Path::new("."));
                // A hook payload lives under `$GRIM_HOME/hooks`, and this
                // `create_dir_all` may be the first thing to create it — at the
                // umask. Narrow it to owner-only first (issue #88).
                if kind == ArtifactKind::Hook {
                    let grim_home = target.grim_home();
                    crate::install::hook_dispatch::ensure_hooks_dir(grim_home).map_err(|e| target_io(grim_home, e))?;
                }
                std::fs::create_dir_all(parent).map_err(|e| target_io(parent, e))?;
                let swap = tempfile::Builder::new()
                    .prefix(".grim-swap-")
                    .tempdir_in(parent)
                    .map_err(|e| target_io(parent, e))?;
                // The staged tree mirrors the destination's own layout — the
                // index under the dest's file name, and for a rule the support
                // dir beside it under the binding name, which is exactly where
                // `materialize_rule` puts it. So one rename per footprint root
                // publishes the whole thing.
                let swap_dest = swap.path().join(dest_file_name(&dest)?);
                let swap_support = support_dest.as_ref().map(|_| swap.path().join(&artifact.name));
                let materialized_swap = client.materialize(crate::install::client_target::MaterializeRequest {
                    kind,
                    name: &artifact.name,
                    artifact_root: &canonical,
                    dest: &swap_dest,
                    scope: target.scope(),
                    pinned: &pinned_str,
                    support_dir: staged_support.as_deref(),
                    render: target.render_context(*client, kind, &artifact.name, &dest, native_active),
                });
                match materialized_swap {
                    Ok(_) => {}
                    // The swap directory held the only write, so skipping this
                    // client leaves its destination as it was.
                    Err(InstallError {
                        kind: InstallErrorKind::NativeKeyRefused { key, message },
                        ..
                    }) => {
                        tracing::warn!("{message}");
                        native_skipped.push(ClientSkipped {
                            client: client.to_string(),
                            reason: "native-value-invalid".to_string(),
                            fields: key
                                .split(',')
                                .map(|k| k.strip_prefix("native.").unwrap_or(k).to_string())
                                .collect(),
                        });
                        value_refused.push(*client);
                        continue;
                    }
                    Err(e) => return Err(crate::error::Error::from(e)),
                }
                fsync_tree(&swap_dest).map_err(|e| target_io(&swap_dest, e))?;
                if let Some(ss) = &swap_support {
                    fsync_tree(ss).map_err(|e| target_io(ss, e))?;
                }

                // Publish. Everything from here down is destructive.
                in_flight = Some((*client, dest.clone(), support_dest.clone(), cleanup.clone()));
                // `|| is_symlink()`: `exists()` is false for a DANGLING link, and
                // `rename(2)` onto one would either replace it (file source) or
                // fail `ENOTDIR` (directory source) depending on the kind — so the
                // link is unlinked explicitly, and `--force` can always clear it.
                // `remove_path` unlinks the link itself, never its target. Pairs
                // with the dangling-leaf refusal in the untracked gate above — the
                // two must stay together, or `--force` re-emits that same refusal
                // and the client's Overwrite dialog never terminates.
                if dest.exists() || dest.is_symlink() {
                    remove_path(&dest).map_err(|e| target_io(&dest, e))?;
                }
                std::fs::rename(&swap_dest, &dest).map_err(|e| target_io(&dest, e))?;
                // Same `|| is_symlink()` reason one level down, and the same
                // `--force`-must-be-able-to-clear-it property: `rename(2)` onto a
                // dangling link with a directory source fails `ENOTDIR` forever,
                // and gating the removal on `exists()` alone means `--force`
                // cannot clear it either — the non-terminating dialog above. The
                // removal is unconditional on `cleanup` (not on `swap_support`)
                // so a version that DROPPED its support dir still reaps the stale one.
                if let Some(sd) = &cleanup {
                    if sd.exists() || sd.is_symlink() {
                        remove_path(sd).map_err(|e| target_io(sd, e))?;
                    }
                    if let Some(ss) = &swap_support {
                        std::fs::rename(ss, sd).map_err(|e| target_io(sd, e))?;
                    }
                }
                // fsync the directory the renames published into, so the swap
                // itself survives a crash — the staged content was already
                // fsynced above.
                #[cfg(unix)]
                std::fs::File::open(parent)
                    .and_then(|f| f.sync_all())
                    .map_err(|e| target_io(parent, e))?;
                let hash =
                    footprint_hash_for_kind(kind, &dest, support_dest.as_deref()).map_err(|e| target_io(&dest, e))?;
                materialized.push((dest.clone(), hash.clone()));
                hash
            };
            client_records.push(ClientOutput {
                client: client.to_string(),
                target: anchored_target,
                content_hash: installed_hash,
                support_dir: anchored_support,
                entry: None,
                // File outputs never carry the flag — only `entry` outputs
                // have a reader (uninstall's adopted-member guard). Emitting
                // it here would put a field an older grim rejects into every
                // state file that ever adopted a directory, for data nothing
                // consumes.
                adopted: false,
                element: None,
            });
            in_flight = None;
        }
        Ok(())
    })();

    // Partial pass: some clients replaced their destinations, one failed.
    // Record what is actually on disk before surfacing the error — recording
    // nothing leaves the clients that DID move looking locally modified,
    // which refuses every later install without `--force`.
    //
    // Both reapers are skipped here on purpose. They delete prior outputs the
    // new set no longer produces, and on a partial pass "no longer produces"
    // is indistinguishable from "not reached yet".
    if let Err(error) = materialize_result {
        let mut outputs = client_records;
        // Since C-009 the new footprint is staged before it is published, so
        // the *common* failure — anything the materializer returns — leaves the
        // destination untouched at its old content. `in_flight` is `None` there
        // and nothing needs repairing: `record_partial_pass` carries the prior
        // output forward, and it still describes the bytes that are on disk.
        //
        // `in_flight` is `Some` for a failure anywhere in the publish span:
        // a `rename` that failed after the old copy was already unlinked, or a
        // rule whose index was published and whose support dir then was not.
        // Those leave grim's own wreckage, and the prior hash names bytes that
        // are gone. (The span's first syscall, `remove_path(&dest)`, can also
        // fail with the destination still intact — the re-hash is then a
        // harmless no-op that re-records what the prior record already said.)
        // Record the footprint that IS there — the retry then
        // reads an intact (if wrong-version, or half-swapped) output and
        // re-materializes it, instead of reading grim's own wreckage as a local
        // edit and refusing until `--force`. Nothing but grim has touched that
        // path since the untracked gate vetted it, so adopting it resets no
        // user's drift baseline. A destination the failed `rename` left absent
        // hashes to nothing and drops out here — correct, because the untracked
        // gate already treats a missing output as tracked and re-materializes
        // it. An unanchorable destination is likewise left out of the record
        // entirely, exactly as the success path would have left it.
        //
        // **Only when a prior record exists.** That record is what makes this
        // recoverable: it carries the OLD pin, so the retry's integrity gate
        // sees `rec.source != source`, falls through, and re-materializes. On
        // a FIRST install there is no old pin to fall back to, so the wreckage
        // would be recorded at the NEW pin and match the lock — and a rule
        // whose index published before its support-dir rename failed hashes
        // exactly like a legitimately support-less one, so the retry would
        // answer `AlreadyInstalled` over a footprint grim never finished
        // publishing. Recording nothing for it leaves that dest untracked,
        // which is the forceable refusal the untracked gate exists to produce.
        if recorded.is_some()
            && let Some((client, dest, support, cleanup)) = in_flight
            && let Ok(anchored) =
                crate::install::path_anchor::AnchoredPath::from_target(&dest, target.scope(), client, kind, roots)
        {
            let anchored_support = support.as_deref().and_then(|sd| {
                crate::install::path_anchor::AnchoredPath::from_target(sd, target.scope(), client, kind, roots).ok()
            });
            // Hash `cleanup`, not `support_dest`: the untracked gate's
            // `existing_support` is that path, and the two diverge when a
            // version that DROPPED its support dir failed to remove the stale
            // one — recording an index-only hash there would make the retry
            // fold the surviving dir in, mismatch, and refuse (65) over grim's
            // own wreckage. The recorded `support_dir` shape still comes from
            // `support_dest`, so a version with no support dir records none.
            if let Ok(content_hash) = footprint_hash_for_kind(kind, &dest, cleanup.as_deref()) {
                outputs.push(ClientOutput {
                    client: client.to_string(),
                    target: anchored,
                    content_hash,
                    support_dir: anchored_support,
                    entry: None,
                    adopted: false,
                    element: None,
                });
            }
        }
        record_partial_pass(state, artifact, kind, intent, recorded, outputs, roots);
        return Err(error);
    }

    // Merge with the prior record so an additive same-pin `--client` install (or
    // a client re-enabled since the last install) accumulates instead of
    // clobbering the other clients' outputs. Re-attach prior outputs ONLY when
    // the pin is unchanged: on a pin change every resolvable recorded client was
    // added to `materialize_set` and freshly materialized above, so the record
    // already holds them at the new pin. Any output NOT materialized on a pin
    // change is stale at the old pin — an out-of-scope client (anchor root
    // absent) or an unparsable/legacy client string that cannot be
    // re-materialized — and must not be carried forward under the new pin; that
    // would re-introduce the very desync this fix removes. Dropping the record
    // entry leaves the on-disk files untouched (D3).
    //
    // The one exception is `preserved`: an unselected client whose copy the
    // user edited was deliberately NOT re-materialized (see
    // [`preserved_recorded_clients`]), so its output is carried forward at its
    // own hash. That is not the stale-pin desync — the record keeps describing
    // bytes that really are on disk, `status` reports it `modified`, and
    // `grim update`'s reaper is the thing that gets to decide its fate.
    //
    // Capture "nothing materialized this run" from the fresh outputs BEFORE
    // they merge with carried-forward prior outputs: an all-declined install
    // (e.g. Codex-only rule) wrote no new file even when the record still
    // carries a prior client's output, and must report `Skipped`.
    let nothing_installed = client_records.is_empty();
    materialize_set.retain(|client| !value_refused.contains(client));
    let mut outputs = client_records;
    if let Some(rec) = &recorded {
        for out in &rec.outputs {
            // A client the consent gate left out keeps only the output it
            // could not withdraw: a copy edited locally.
            if native_gone.iter().any(|c| out.client == c.as_str()) {
                if native_kept
                    .iter()
                    .any(|kept| kept.client == out.client && kept.target == out.target)
                {
                    outputs.push(out.clone());
                }
                continue;
            }
            if pin_changed && !preserved.iter().any(|c| out.client == c.as_str()) {
                continue;
            }
            // Already materialized (in the effective set) — the fresh output is
            // already in `outputs` at `record.pinned`; skip the stale copy.
            if materialize_set.iter().any(|c| out.client == c.as_str()) {
                continue;
            }
            // Out-of-scope: the client's anchor root is absent on this machine,
            // so the output can be neither resolved nor verified — drop it.
            if out.target.anchor.root(roots).is_none() {
                continue;
            }
            outputs.push(out.clone());
        }
    }

    // Layout-migration reaper (ADR render-layout-stability): file outputs
    // the prior record holds at paths this layout no longer produces are
    // orphans of a render-layout move — best-effort delete them before the
    // record is replaced.
    if let Some(rec) = &recorded {
        reap_moved_outputs(rec, &outputs, roots);
        // …and the outputs stranded at a vendor root this release relocated,
        // which the pair-keyed reaper above cannot see. `materialize_set` is
        // exactly the set that got a fresh output above, so a client this pass
        // skipped keeps its only copy.
        let (preserved, _) = reap_relocated_roots(
            rec,
            roots,
            &relocated_vendor_roots_from_env(),
            &materialize_set,
            ReapContext::Reinstalled,
            force,
        );
        retained.extend(preserved);
    }

    // `outputs` is the single source of truth — no denormalized top-level
    // mirror of the primary client.
    state.record(InstallRecord {
        kind,
        name: artifact.name.clone(),
        source: tagless(&artifact.source),
        dev: intent.is_dev(),
        outputs,
    });

    Ok(if nothing_installed {
        // Every selected client declined the kind, or the consent gate left
        // each one out: the artifact is declared and recorded (zero outputs)
        // but nothing was written to disk.
        InstallOutcome::Skipped(if native_gone.is_empty() && value_refused.is_empty() {
            skipped_reason(target, kind, &artifact.name)
        } else {
            native_skipped_reason(kind, &artifact.name)
        })
    } else if recorded.is_some() {
        InstallOutcome::Updated
    } else if adopted > 0 && adopted == materialize_set.len() {
        // Every output was adopted at an identical footprint — nothing
        // changed on disk; only the record was rebuilt.
        InstallOutcome::AlreadyInstalled
    } else {
        InstallOutcome::Installed
    })
}

/// Kind-aware "can `client` host `kind` at this scope" predicate (plan C3.4).
///
/// `Settings` answers from the vendor's settings file at this scope and on this
/// platform, read from no disk. Two other kinds need a scope-aware second half
/// that [`kind_support`](crate::install::vendor::Vendor::kind_support) cannot
/// give, because it takes no scope:
///
/// - **MCP** is judged by [`Vendor::mcp_config_paths`](crate::install::vendor::Vendor::mcp_config_paths)
///   — a vendor may materialize other kinds but carry no MCP config surface here;
/// - **every other kind** additionally consults
///   [`Vendor::kind_surface`](crate::install::vendor::Vendor::kind_surface) —
///   Junie owns `.junie/rules/` but has no global equivalent; OpenClaw owns
///   `~/.openclaw/skills` but has no per-repository scope. It defaults to
///   `true`, so a vendor without such a gap keeps its previous answer exactly.
///
/// A kind is otherwise hosted unless `kind_support` returns
/// [`KindSupport::Declined`](crate::install::vendor::KindSupport::Declined).
/// A mod takes that route: its vendor hosts it (Claude and OpenCode do, the
/// rest decline) at this scope. Whether the row lists the client, and whether
/// OpenCode opted out through `plugin_api`, are the row's half, answered by
/// [`client_hosts`] and `mod_phase::mod_hosting`.
///
/// Shared with the report side (`status`'s configured-vs-recorded client
/// drift), which must not count a client that was never going to record an
/// output: the install side deciding one way and the report side the other is
/// exactly the divergence this predicate closes. It takes `workspace`/`scope`
/// rather than an [`InstallTarget`] so a read-only caller need not build one.
pub fn client_supports_kind(
    client: crate::install::client_target::ClientTarget,
    kind: ArtifactKind,
    workspace: &Path,
    scope: ConfigScope,
) -> bool {
    match kind {
        ArtifactKind::Mcp => !client.vendor().mcp_config_paths(workspace, scope).is_empty(),
        // A bundle never materializes — it expands into members — so no client
        // ever records an output for one. The installer never asks (it returns
        // early for bundles); the report side does, for bundle declaration rows.
        ArtifactKind::Bundle => false,
        // A hook resolves through the opt-in hook surface, **never**
        // `kind_support` (ADR decision A / D-1): `kind_support` defaults to
        // `Native`, so the catch-all below would answer `true` for every
        // client, including the ones with no hook mechanism. `kind_surface`
        // still applies on top — codex and copilot host hooks at global scope
        // only, their hook file being a tracked repository file (A1, I1).
        ArtifactKind::Hook => !client.vendor().declines_hooks_everywhere() && client.vendor().kind_surface(kind, scope),
        // `kind_support` defaults to `Native`, so the catch-all below would call
        // every client a settings host and arm a phase with no key to deliver.
        // The file half keeps a client with no settings file at this scope, or
        // on this platform, out of `clients_missing`.
        ArtifactKind::Settings => super::settings_phase::settings_file_here(client, workspace, scope).is_ok(),
        // Every other kind gets the same scope-aware second half: a vendor may
        // host the kind and still have no directory for it at THIS scope
        // (Junie has `.junie/rules/` but no global one; OpenClaw has global
        // skills but no per-repository scope). `kind_support` cannot express
        // that — it takes no scope. Defaults to `true`, so a vendor without a
        // gap is unaffected.
        kind => {
            client.vendor().kind_support(kind) != crate::install::vendor::KindSupport::Declined
                && client.vendor().kind_surface(kind, scope)
        }
    }
}

/// Whether `client` declines `kind` **at every scope** — the permanence half of
/// a per-client skip, deciding whether the skip is a `debug!` or a `warn!`.
///
/// `Hook` cannot ask `kind_support` (it defaults to `Native`), so a surfaceless
/// client would be classified a *scope* gap and warn the user to try the other
/// scope, where the answer is identically no.
fn kind_is_permanently_declined(client: crate::install::client_target::ClientTarget, kind: ArtifactKind) -> bool {
    match kind {
        ArtifactKind::Hook => client.vendor().declines_hooks_everywhere(),
        ArtifactKind::Settings => client.vendor().settings_fields().is_empty(),
        _ => client.vendor().kind_support(kind) == crate::install::vendor::KindSupport::Declined,
    }
}

/// Whether `client` would write output for the artifact `name` of `kind`:
/// [`client_supports_kind`] plus the vendor's agent-name grammar. Every
/// per-artifact support decision (materialize set, fetch-before-gate,
/// expected outputs, `status` drift) asks this one, so a name the client
/// rejects is a skip everywhere rather than drift nothing can clear.
///
/// `served` is the clients a `[[mod]]` row lists, and only a mod reads it: a
/// mod is hosted by a client its row names. A caller without a row passes
/// `&[]`, which answers `false` for a mod. OpenCode's `plugin_api` needs the
/// scope's config, so it is `mod_phase::mod_hosting`'s to judge.
pub fn client_hosts(
    client: crate::install::client_target::ClientTarget,
    kind: ArtifactKind,
    name: &str,
    served: &[String],
    workspace: &Path,
    scope: ConfigScope,
) -> bool {
    client_supports_kind(client, kind, workspace, scope)
        && name_fits(client, kind, name)
        && (kind != ArtifactKind::Mod || served.iter().any(|s| s == client.as_str()))
}

/// Whether `name` fits `client`'s agent-name grammar. Only agents are
/// checked; a vendor without a narrower grammar accepts every grim name.
pub fn name_fits(client: crate::install::client_target::ClientTarget, kind: ArtifactKind, name: &str) -> bool {
    kind != ArtifactKind::Agent
        || client
            .vendor()
            .agent_name_grammar()
            .is_none_or(|g| super::render::agent_name_fits(name, g))
}

/// The selected clients that host `kind` but reject `name` under their
/// agent-name grammar, with that grammar.
fn name_rejecting_clients(
    target: &InstallTarget,
    kind: ArtifactKind,
    name: &str,
) -> Vec<(crate::install::client_target::ClientTarget, super::render::NameGrammar)> {
    target
        .clients()
        .iter()
        .filter(|c| client_supports_kind(**c, kind, target.workspace(), target.scope()))
        .filter_map(|c| {
            c.vendor()
                .agent_name_grammar()
                .filter(|g| !super::render::agent_name_fits(name, *g))
                .map(|g| (*c, g))
        })
        .collect()
}

/// The expansion token a Kilo global agent install must decline for, if
/// `client`/`kind`/`scope` is that case at all: Kilo substitutes `{env:`/
/// `{file:` in a global agent's body (trusted scan upstream), never a
/// project one. `None` for every other client, kind, or scope.
fn kilo_global_agent_token(
    client: crate::install::client_target::ClientTarget,
    kind: ArtifactKind,
    scope: ConfigScope,
    body: &str,
) -> Option<&'static str> {
    (client == crate::install::client_target::ClientTarget::Kilo
        && kind == ArtifactKind::Agent
        && scope == ConfigScope::Global)
        .then(|| super::vendor_kilo::global_agent_expansion_token(body))
        .flatten()
}

/// The one user-facing line for a name-grammar skip.
fn warn_name_rejected(
    kind: ArtifactKind,
    name: &str,
    client: crate::install::client_target::ClientTarget,
    grammar: super::render::NameGrammar,
) {
    tracing::warn!(
        "{kind} '{name}' skipped for {client}: {client} only accepts agent names matching {}, \
         and grim never renames an agent",
        grammar.pattern()
    );
}

/// Why an artifact installed nowhere: a name-grammar rejection when that is
/// what stopped a client that hosts the kind, else the kind decline.
fn skipped_reason(target: &InstallTarget, kind: ArtifactKind, name: &str) -> String {
    let rejected = name_rejecting_clients(target, kind, name);
    if rejected.is_empty() {
        return format!("no selected client has a native target for {kind}");
    }
    let patterns = rejected
        .iter()
        .map(|(client, grammar)| format!("{client} ({})", grammar.pattern()))
        .collect::<Vec<_>>()
        .join(", ");
    format!("the {kind} name '{name}' does not fit the agent-name grammar of {patterns}")
}

/// The set of clients able to host `kind` at all (plan C3.3): the current
/// `--client` selection filtered by [`client_supports_kind`], PLUS —
/// regardless of whether the pin changed — every still-resolvable client a
/// prior record materialized for this artifact.
///
/// Computed BEFORE any fetch/unpack so an artifact whose kind every
/// candidate client declines never touches the network or the materializer.
/// The prior-record half closes the pin-change reattachment gap: a narrowed
/// `--client` selection that happens to name only kind-declining clients at
/// a NEW pin must not short-circuit here and strand the other,
/// still-active recorded clients at the old pin — the downstream
/// `pin_changed` re-materialization logic (already in [`install_one`])
/// needs the gate to stay open for them.
/// Refuse a no-client-detected install that would write nothing at all.
///
/// The residual failure from the client-selection design record: when nothing
/// selected the target, grim falls back to the generic `agents` client, which
/// renders skills only. A lock of nothing but rules, agents, and/or MCP then
/// has no destination anywhere — grim genuinely cannot act, so it says so
/// (exit 78) instead of fetching every blob to produce zero outputs and exit 0.
///
/// The predicate is [`effective_clients`] itself, not a narrower
/// re-derivation over `target.clients()`. That matters: the installer also
/// writes to *recorded* clients whose output is still resolvable, so a
/// workspace whose marker dir vanished can still be re-pinned by the very
/// install this would otherwise refuse. Checking the same set the writer uses
/// is what keeps `install` and `update` from disagreeing about the same state.
///
/// A no-op for every explicitly selected target — `--client agents` on a
/// rules-only lock is a choice, and stays a warn-and-skip at exit 0 — and for
/// an empty lock, where there is nothing to fail to install.
fn refuse_uninstallable_fallback(
    lock: &GrimoireLock,
    target: &InstallTarget,
    state: &InstallState,
    roots: &AnchorRoots,
) -> Result<(), InstallError> {
    if !target.is_generic_fallback() {
        return Ok(());
    }
    let mut declared = false;
    // A settings row needs no client here: zero applicable pieces is exit 0.
    for artifact in lock.iter_artifacts().filter(|a| a.kind != ArtifactKind::Settings) {
        declared = true;
        let recorded = state.get(artifact.kind, &artifact.name);
        if !effective_clients(target, artifact.kind, &artifact.name, recorded, roots).is_empty() {
            return Ok(());
        }
    }
    if !declared {
        return Ok(());
    }
    Err(InstallError::without_reference(InstallErrorKind::NoInstallableClient))
}

/// Extend `materialize_set` with the recorded clients a pin change must carry
/// along, and return the ones it must leave alone instead.
///
/// A pin is per record, so a subset selection at a new pin re-materializes the
/// other recorded clients too, or they are stranded at the old pin. Two kinds
/// of client are left alone, whole, so the reap judges the user's bytes rather
/// than grim's rewrite: on a pin change, an unselected one with any edited
/// output; on every pass, one outside `configured` (`[options].clients`) that
/// adopted an MCP member, even when `--client` selects it. An output whose hash
/// cannot be read counts as intact: this only ever chooses to leave alone.
fn preserved_recorded_clients(
    pin_changed: bool,
    recorded: Option<&InstallRecord>,
    configured: Option<&[crate::install::client_target::ClientTarget]>,
    roots: &AnchorRoots,
    materialize_set: &mut Vec<crate::install::client_target::ClientTarget>,
) -> Vec<crate::install::client_target::ClientTarget> {
    use crate::install::client_target::ClientTarget;

    let mut preserved = Vec::new();
    let Some(rec) = recorded else {
        return preserved;
    };
    // An out-of-scope output (anchor root absent on this machine) cannot be
    // re-materialized; leave it dropped.
    let in_scope = |out: &&ClientOutput| out.target.anchor.root(roots).is_some();
    let mut clients: Vec<ClientTarget> = Vec::new();
    for out in rec.outputs.iter().filter(in_scope) {
        if let Ok(client) = out.client.parse::<ClientTarget>()
            && !clients.contains(&client)
        {
            clients.push(client);
        }
    }
    // Decided per client, never per output: registering a client rewrites
    // every file it owns, so one edited Copilot file would refuse the pass.
    // Owner: test_dropped_client_keeps_its_edited_file_and_reaps_the_other.
    for client in clients {
        let outputs = || {
            rec.outputs
                .iter()
                .filter(in_scope)
                .filter(move |out| out.client == client.as_str())
        };
        let reaped_adopter = rec.kind == ArtifactKind::Mcp
            && configured.is_some_and(|kept| !kept.contains(&client))
            && outputs().any(|out| out.adopted && out.entry.is_some());
        if reaped_adopter {
            // Before both checks below: a reconciliation at the same pin would
            // rewrite the member too, and the reap would then delete it.
            materialize_set.retain(|selected| *selected != client);
            preserved.push(client);
        } else if !pin_changed || materialize_set.contains(&client) {
            continue;
        } else if outputs().any(|out| {
            out.current_hash(rec.kind, roots, Containment::AllowRelocatedAncestor)
                .is_ok_and(|actual| actual != out.content_hash)
        }) {
            preserved.push(client);
        } else {
            materialize_set.push(client);
        }
    }
    preserved
}

/// [`integrity_gate`] over `artifact`'s record, judged without its descriptor,
/// and the record it judged. Drift behind a moved pin may be a pulled render of
/// the lock's pin, not an edit: a proof re-pins the record and the gate judges
/// again, writing no byte for it. One artifact at two versions, each output at
/// the record's pin or the lock's, is no edit either and installs as a pin move.
/// Without a proof the refusal stands as it was, whatever kept the content
/// unread. A path source resolves against `anchor`.
async fn gate_after_proof(
    artifact: &LockedArtifact,
    access: &Arc<dyn OciAccess>,
    target: &InstallTarget,
    state: &mut InstallState,
    roots: &AnchorRoots,
    anchor: &Path,
    force: bool,
) -> Result<(Option<InstallOutcome>, Option<InstallRecord>), crate::error::Error> {
    let mut recorded = state.get(artifact.kind, &artifact.name).cloned();
    let mut gate = integrity_gate(recorded.as_ref(), &artifact.source, target, roots, force, None)?;
    if matches!(gate, Some(InstallOutcome::Refused { .. }))
        && super::adoption::repin_at_gate(state, artifact, target, roots, anchor, access).await
    {
        recorded = state.get(artifact.kind, &artifact.name).cloned();
        gate = integrity_gate(recorded.as_ref(), &artifact.source, target, roots, force, None)?;
    }
    if matches!(gate, Some(InstallOutcome::AlreadyInstalled))
        && let Some(rec) = recorded.as_ref()
        && let Some(entry) = installed_plugin_manifest(rec, roots)
    {
        return Err(InstallError::with_reference(
            ArtifactRef {
                kind: ArtifactKind::Skill,
                name: artifact.name.clone(),
                source: artifact.source.to_declared(),
            },
            InstallErrorKind::SkillPluginManifest {
                name: artifact.name.clone(),
                entry,
                installed: true,
            },
        )
        .into());
    }
    Ok((gate, recorded))
}

/// Refuse a run while a dev-install record (`only` narrows it to a named
/// closure) still carries the manifest entry: the install pass never visits a
/// dev record and its refresh only warns, so without this check the refused
/// entry stays installed. The remedy is the registry-sourced case's.
pub(crate) fn refuse_installed_dev_plugin_manifest(
    state: &InstallState,
    roots: &AnchorRoots,
    only: Option<&BTreeSet<NodeKey>>,
) -> Result<(), InstallError> {
    for rec in state
        .iter_records()
        .filter(|r| r.dev && only.is_none_or(|nodes| nodes.contains(&(r.kind, r.name.clone()))))
    {
        if let Some(entry) = installed_plugin_manifest(rec, roots) {
            return Err(InstallError::with_reference(
                ArtifactRef {
                    kind: ArtifactKind::Skill,
                    name: rec.name.clone(),
                    source: rec.source.to_declared(),
                },
                InstallErrorKind::SkillPluginManifest {
                    name: rec.name.clone(),
                    entry,
                    installed: true,
                },
            ));
        }
    }
    Ok(())
}

/// The manifest-named entry at the root of an installed skill's output, read
/// with `symlink_metadata`-style listing so no link is followed into the
/// tree. `None` for any other kind, an absent output or an unreadable one: an
/// install that cannot see the entry cannot refuse over it.
pub(crate) fn installed_plugin_manifest(rec: &InstallRecord, roots: &AnchorRoots) -> Option<String> {
    if rec.kind != ArtifactKind::Skill {
        return None;
    }
    rec.outputs.iter().find_map(|out| {
        let root = out.resolved_target(roots, Containment::AllowRelocatedAncestor).ok()?;
        std::fs::symlink_metadata(&root).ok()?;
        let names = std::fs::read_dir(&root)
            .ok()?
            .filter_map(|e| e.ok().map(|e| e.file_name().to_string_lossy().into_owned()))
            .collect::<Vec<_>>();
        crate::skill::skill_package::skill_plugin_manifest_entry(names.iter().map(String::as_str)).map(str::to_string)
    })
}

/// One client the consent gate leaves out of an artifact's install.
struct NativeSkip {
    client: ClientTarget,
    /// The gated fields that landed for `client`.
    fields: Vec<NativeField>,
    reason: NotArmedReason,
}

/// What a native scan found.
pub(crate) enum NativeScan {
    /// The package holds gated native fields.
    Found(NativePackage),
    /// It holds none, or cannot hold any.
    Clean,
    /// The manifest or the content could not be read, so nothing is known.
    Unreadable,
}

/// Whether `artifact` can carry native fields: a path source always can, an
/// agent always can (its verbatim keys carry no token, so a build stamps none),
/// any other registry one only when its manifest lists the `native-keys`
/// token. `None` when the manifest cannot be read.
async fn native_candidate(artifact: &LockedArtifact, kind: ArtifactKind, access: &Arc<dyn OciAccess>) -> Option<bool> {
    let Some(pinned) = artifact.source.pinned() else {
        return Some(true);
    };
    if kind == ArtifactKind::Agent {
        return Some(true);
    }
    let manifest = access.fetch_manifest(pinned).await.ok().flatten()?;
    Some(crate::oci::features::feature_listed(
        &manifest.annotations,
        crate::oci::features::NATIVE_KEYS_FEATURE,
    ))
}

/// Stage `artifact` and read the gated native fields it holds.
pub(crate) async fn scan_native(
    artifact: &LockedArtifact,
    kind: ArtifactKind,
    access: &Arc<dyn OciAccess>,
    anchor: &Path,
    materializer: &impl ArtifactMaterializer,
) -> NativeScan {
    if !consent::is_native_carrier(kind) {
        return NativeScan::Clean;
    }
    match native_candidate(artifact, kind, access).await {
        None => return NativeScan::Unreadable,
        Some(false) => return NativeScan::Clean,
        Some(true) => {}
    }
    let Ok(staged) = stage_locked_artifact(artifact, kind, access, anchor, materializer, &std::env::temp_dir()).await
    else {
        return NativeScan::Unreadable;
    };
    consent::native_package(
        kind,
        &artifact.name,
        &artifact.source,
        &staged.canonical,
        staged.native_active,
    )
    .map_or(NativeScan::Clean, NativeScan::Found)
}

/// [`scan_native`] reduced to the gated package: `None` when it holds none,
/// cannot hold any, or cannot be staged (the install proper reports a staging
/// failure).
pub(crate) async fn scan_native_package(
    artifact: &LockedArtifact,
    kind: ArtifactKind,
    access: &Arc<dyn OciAccess>,
    anchor: &Path,
    materializer: &impl ArtifactMaterializer,
) -> Option<NativePackage> {
    match scan_native(artifact, kind, access, anchor, materializer).await {
        NativeScan::Found(package) => Some(package),
        NativeScan::Clean | NativeScan::Unreadable => None,
    }
}

/// [`scan_native_package`] for an install that is already in place, read from
/// the local store alone so a no-op run reaches no registry. A package the
/// store cannot give is skipped with one warning, since a recorded output
/// whose consent ended may then stay.
async fn rescan_installed(
    artifact: &LockedArtifact,
    kind: ArtifactKind,
    access: &Arc<dyn OciAccess>,
    anchor: &Path,
    materializer: &impl ArtifactMaterializer,
) -> Option<NativePackage> {
    let store = access.store_only().unwrap_or_else(|| Arc::clone(access));
    match scan_native(artifact, kind, &store, anchor, materializer).await {
        NativeScan::Found(package) => Some(package),
        NativeScan::Clean => None,
        NativeScan::Unreadable => {
            tracing::warn!(
                "{kind} '{}' could not be re-read from the local store, so its native fields were not checked \
                 against consent",
                crate::oci::text::registry_text(&artifact.name)
            );
            None
        }
    }
}

/// The clients of `clients` whose gated fields this run may not install, under
/// the native policy of `target`. A target with no policy fails closed.
fn native_skips(
    package: &NativePackage,
    kind: ArtifactKind,
    name: &str,
    target: &InstallTarget,
    clients: &[ClientTarget],
    peers: &[ClientTarget],
    roots: &AnchorRoots,
) -> Vec<NativeSkip> {
    let verdict = match target.hook_policy().and_then(crate::hook::policy::HookPolicy::native) {
        Some(policy) => policy.native_verdict(package.entry.as_deref(), package.registry.as_deref()),
        None => Arming::NotArmed(NotArmedReason::NoTtyToAsk),
    };
    let reason = match verdict {
        Arming::Armed(_) => return Vec::new(),
        // The one question belongs to the command boundary, never to a write.
        Arming::ConsentRequired => NotArmedReason::NoTtyToAsk,
        Arming::NotArmed(reason) => reason,
    };
    gated_clients(package, kind, name, target, clients, peers, roots)
        .into_iter()
        .map(|(client, fields)| NativeSkip { client, fields, reason })
        .collect()
}

/// The clients of `clients` where `package` lands at least one gated field,
/// each with those fields. A skill's landing depends on the pool it renders to.
pub(crate) fn gated_clients(
    package: &NativePackage,
    kind: ArtifactKind,
    name: &str,
    target: &InstallTarget,
    clients: &[ClientTarget],
    peers: &[ClientTarget],
    roots: &AnchorRoots,
) -> Vec<(ClientTarget, Vec<NativeField>)> {
    clients
        .iter()
        .filter_map(|client| {
            let landing = if kind == ArtifactKind::Skill {
                let dest = destination_among(target, *client, kind, name, peers, roots);
                target.render_context(*client, kind, name, &dest, true).landing
            } else {
                Landing::OwnDirectory
            };
            let fields: Vec<NativeField> = package
                .fields
                .iter()
                .filter(|f| f.client == *client && super::native::lands(*client, kind, landing))
                .cloned()
                .collect();
            (!fields.is_empty()).then_some((*client, fields))
        })
        .collect()
}

/// Say why each skipped client got nothing, add it to the row's
/// `clients_skipped`, and withdraw what an earlier install wrote for it:
/// an unmodified output is removed, a locally modified one stays. Returns the
/// outputs that stay.
#[expect(
    clippy::too_many_arguments,
    reason = "one skipped artifact's slice of the install seam, threaded unchanged"
)]
fn report_and_withdraw(
    skips: &[NativeSkip],
    package: &NativePackage,
    kind: ArtifactKind,
    name: &str,
    target: &InstallTarget,
    recorded: Option<&InstallRecord>,
    roots: &AnchorRoots,
    skipped: &mut Vec<ClientSkipped>,
) -> Vec<ClientOutput> {
    let mut kept = Vec::new();
    for skip in skips {
        tracing::warn!(
            "{}",
            crate::hook::policy::native_skip_message(
                kind,
                name,
                skip.client.as_str(),
                &skip.fields,
                skip.reason,
                package.entry.is_none(),
                target.grim(),
            )
        );
        skipped.push(ClientSkipped {
            client: skip.client.to_string(),
            reason: crate::hook::policy::native_reason_slug(skip.reason).to_string(),
            fields: skip
                .fields
                .iter()
                .map(|f| format!("{}.{}", f.client.as_str(), f.field))
                .collect(),
        });
        if let Some(rec) = recorded {
            kept.extend(withdraw_client_outputs(rec, skip, kind, name, roots));
        }
    }
    kept
}

/// Remove `skip.client`'s recorded file outputs whose bytes are still what grim
/// wrote. A copy edited since stays, with a warning. A path another client's
/// output also records (the shared pool) is left for that client. Returns the
/// outputs that stay.
fn withdraw_client_outputs(
    rec: &InstallRecord,
    skip: &NativeSkip,
    kind: ArtifactKind,
    name: &str,
    roots: &AnchorRoots,
) -> Vec<ClientOutput> {
    let mut kept = Vec::new();
    for out in rec
        .outputs
        .iter()
        .filter(|o| o.client == skip.client.as_str() && o.entry.is_none())
    {
        match out.presence(kind, roots, Containment::Strict) {
            Ok(Presence::Absent) => continue,
            Ok(Presence::Present) => {}
            Ok(Presence::Unreadable(_)) | Err(_) => {
                kept.push(out.clone());
                continue;
            }
        }
        let intact = out
            .current_hash(kind, roots, Containment::Strict)
            .is_ok_and(|actual| actual == out.content_hash);
        if !intact {
            let field = skip.fields.first().map_or_else(String::new, |f| f.field.clone());
            tracing::warn!(
                "{kind} '{}' for {}: consent for native field '{}' ended; the installed file was changed locally and is kept, remove it by hand",
                crate::oci::text::registry_text(name),
                skip.client,
                field.escape_debug()
            );
            kept.push(out.clone());
            continue;
        }
        let shared = rec
            .outputs
            .iter()
            .any(|other| other.client != out.client && other.target == out.target);
        if shared {
            continue;
        }
        let mut removed = Vec::new();
        let result = out.resolved_target(roots, Containment::Strict).map(|path| {
            let target_result = super::uninstall::remove_output(&path, &mut removed);
            let support_result = match out.resolved_support_dir(roots, Containment::Strict) {
                Ok(Some(dir)) => super::uninstall::remove_output(&dir, &mut removed),
                _ => Ok(()),
            };
            target_result.and(support_result)
        });
        if !matches!(result, Ok(Ok(()))) {
            tracing::warn!(
                "{kind} '{}' for {}: could not remove the output whose native-field consent ended; it stays recorded",
                crate::oci::text::registry_text(name),
                skip.client
            );
            kept.push(out.clone());
        }
    }
    kept
}

/// `rec`'s outputs once the `gone` clients' are withdrawn, keeping `kept`.
fn retained_outputs(rec: &InstallRecord, gone: &[ClientTarget], kept: &[ClientOutput]) -> Vec<ClientOutput> {
    rec.outputs
        .iter()
        .filter(|out| {
            !gone.iter().any(|c| out.client == c.as_str())
                || kept.iter().any(|k| k.client == out.client && k.target == out.target)
        })
        .cloned()
        .collect()
}

/// Whether `rec` holds an intact output of `client` at the layout this pass
/// would write.
fn client_output_is_current(
    rec: &InstallRecord,
    client: ClientTarget,
    kind: ArtifactKind,
    name: &str,
    target: &InstallTarget,
    peers: &[ClientTarget],
    roots: &AnchorRoots,
) -> bool {
    let dest = destination_among(target, client, kind, name, peers, roots);
    let Ok(here) = super::path_anchor::AnchoredPath::from_target(&dest, target.scope(), client, kind, roots) else {
        return false;
    };
    rec.outputs.iter().any(|out| {
        out.client == client.as_str()
            && out.target == here
            && out
                .is_present(kind, roots, Containment::AllowRelocatedAncestor)
                .unwrap_or(false)
            && out
                .current_hash(kind, roots, Containment::AllowRelocatedAncestor)
                .is_ok_and(|actual| actual == out.content_hash)
    })
}

/// The row's `skipped` reason when the consent gate left out every client.
fn native_skipped_reason(kind: ArtifactKind, name: &str) -> String {
    format!(
        "every selected client was skipped for the native fields of {kind} '{}'",
        crate::oci::text::registry_text(name)
    )
}

/// The consent gate for an intact install: when the gated fields of the staged
/// content are no longer consented, withdraw the skipped clients' outputs and
/// answer for the row. `None` when nothing is skipped, so the install is the
/// no-op the integrity gate found.
#[expect(
    clippy::too_many_arguments,
    reason = "one artifact's slice of the install seam, threaded unchanged"
)]
async fn native_withdrawal(
    artifact: &LockedArtifact,
    kind: ArtifactKind,
    access: &Arc<dyn OciAccess>,
    materializer: &impl ArtifactMaterializer,
    target: &InstallTarget,
    state: &mut InstallState,
    roots: &AnchorRoots,
    anchor: &Path,
    rec: &InstallRecord,
    skipped: &mut Vec<ClientSkipped>,
) -> Option<InstallOutcome> {
    let package = rescan_installed(artifact, kind, access, anchor, materializer).await?;
    let peers = effective_clients(target, kind, &artifact.name, Some(rec), roots);
    let skips = native_skips(&package, kind, &artifact.name, target, &peers, &peers, roots);
    if skips.is_empty() {
        return None;
    }
    let gone: Vec<ClientTarget> = skips.iter().map(|skip| skip.client).collect();
    let kept = report_and_withdraw(
        &skips,
        &package,
        kind,
        &artifact.name,
        target,
        Some(rec),
        roots,
        skipped,
    );
    state.record(InstallRecord {
        kind,
        name: artifact.name.clone(),
        source: rec.source.clone(),
        dev: rec.dev,
        outputs: retained_outputs(rec, &gone, &kept),
    });
    Some(if peers.iter().all(|client| gone.contains(client)) {
        InstallOutcome::Skipped(native_skipped_reason(kind, &artifact.name))
    } else {
        InstallOutcome::AlreadyInstalled
    })
}

/// Integrity gate shared by every install path: for every client output of a
/// prior record that this pass writes, an on-disk state that drifted from what
/// was recorded is a local modification. Refuse unless forced; if every output
/// this pass writes is intact, the pin is unchanged, AND the record already
/// covers every client this install targets, the install is a no-op.
/// A refusal behind a moved pin is judged again by [`gate_after_proof`].
///
/// `Ok(Some(outcome))` short-circuits the install; `Ok(None)` proceeds.
// The sibling install functions return the same `crate::error::Error`
// without tripping `result_large_err` because they are `async` (their
// signature is a `Future`, which the lint does not inspect). This is the
// one sync helper on the path, so the suppression lives here rather than
// reshaping the shared error type.
#[allow(clippy::result_large_err)]
fn integrity_gate(
    recorded: Option<&InstallRecord>,
    source: &crate::lock::locked_source::LockedSource,
    target: &InstallTarget,
    roots: &AnchorRoots,
    force: bool,
    mcp: Option<&crate::oci::mcp::McpDescriptor>,
) -> Result<Option<InstallOutcome>, crate::error::Error> {
    let Some(rec) = recorded else {
        return Ok(None);
    };
    let mut all_intact = true;
    for out in &rec.outputs {
        // Tolerant resolve: a recorded output whose anchor root is absent
        // on this machine names a client out of scope here (e.g. a global
        // client whose vendor root is unset). Skip it — it can neither be
        // verified nor block the install. A genuine containment failure
        // (traversal / escaped anchor) or an I/O error still surfaces.
        let present = match out.is_present(rec.kind, roots, Containment::AllowRelocatedAncestor) {
            Ok(present) => present,
            Err(AnchorError::AnchorRootAbsent { .. }) => continue,
            Err(e) => return Err(e.into()),
        };
        if present {
            let actual = out.current_hash(rec.kind, roots, Containment::AllowRelocatedAncestor)?;
            if actual != out.content_hash && pass_writes(out, rec, target, roots, mcp) {
                // Refuse only when this pass would actually OVERWRITE the
                // drifted file: refusing over one it leaves alone would block
                // the user behind a `--force` that then *deletes* the very edit
                // the refusal was protecting.
                if !force {
                    return Ok(Some(InstallOutcome::Refused {
                        recorded: out.content_hash.clone(),
                        actual,
                    }));
                }
                all_intact = false;
            }
        } else if pass_writes(out, rec, target, roots, mcp) {
            // An output this pass leaves gone stays gone, so re-materializing
            // the others would report a restore that never happened, every run.
            all_intact = false;
        }
    }
    // Only short-circuit when the record already materialized every client
    // this install *would* produce output for. A target client absent from the
    // record (an additive `--client` install, or a client re-enabled since the
    // last install) must fall through to materialize instead of being silently
    // skipped. A client that produces no output for this kind — Codex declines
    // rules; a vendor with no MCP surface skips MCP — is legitimately absent
    // from the record and must NOT count against coverage. When EVERY target
    // declines (the expected-output set is empty), the record is not "already
    // installed"; falling through lets the install report `Skipped` and keeps a
    // later supported install from being masked.
    // `grim status` derives its `outputs_pending` from the same seam, so
    // neither asker invents pending work the other would not do. **File
    // presence is not part of the question either asks** — the seam answers
    // "which destinations does this layout produce that the record does not
    // cover", nothing about what is on disk. A deleted output this pass writes
    // is caught by `all_intact` here, and every deleted output by the footprint
    // comparison in `grim status`, so an empty `outputs_pending` does not
    // promise "nothing to install".
    let covers_targets = !expected_clients(rec.kind, &rec.name, target).is_empty()
        && silenced(|| pending_outputs(Some(rec), rec.kind, &rec.name, target, roots, mcp)).is_empty();
    if all_intact && covers_targets && rec.source.eq_content(source) {
        return Ok(Some(InstallOutcome::AlreadyInstalled));
    }
    Ok(None)
}

/// Whether this pass writes `out`. It never writes an output of a client outside
/// the target set, which [`preserved_recorded_clients`] carries forward on a pin
/// change and `grim update`'s `reap_dropped_clients` judges, nor of a client this
/// build does not know, which has no layout to write. [`writes_output`] says the
/// rest, and a destination a target client does write is the untracked gate's to
/// protect when only such an output records it.
fn pass_writes(
    out: &ClientOutput,
    rec: &InstallRecord,
    target: &InstallTarget,
    roots: &AnchorRoots,
    mcp: Option<&crate::oci::mcp::McpDescriptor>,
) -> bool {
    out.client
        .parse::<crate::install::client_target::ClientTarget>()
        .is_ok_and(|client| {
            target.clients().contains(&client) && silenced(|| writes_output(out, client, rec, target, roots, mcp))
        })
}

/// Runs a gate probe with `tracing` off for this thread. The probe asks each
/// vendor whether it can write the descriptor, and a vendor that cannot logs
/// its decline while answering. The planning loop asks again and is the one
/// place that line is printed, so a run never says it twice. Any other event
/// logged inside the probe is muted too.
fn silenced<T>(probe: impl FnOnce() -> T) -> T {
    tracing::subscriber::with_default(tracing::subscriber::NoSubscriber::default(), probe)
}

/// Layout-migration reaper (ADR render-layout-stability): after a
/// re-materialize, best-effort delete the prior record's file outputs the
/// new output set no longer produces — the orphaned old paths of a
/// render-layout move. Never fails the install (precedent:
/// [`InstallState::reap_legacy_project_state`]).
///
/// Guards, in order:
/// 1. entry-typed outputs (shared MCP config files) are never touched;
/// 2. an output structurally equal (anchor + relative) to a new output is
///    still produced — not an orphan;
/// 3. an absent anchor root (or any resolve/containment failure) — skip,
///    nothing can be safely resolved on this machine;
/// 4. hash-match: the on-disk footprint must equal the recorded
///    `content_hash` — a user-edited orphan is **preserved and warned
///    about**, never deleted, and there is no `--force` override
///    (`docs/src/content/docs/stability.md`'s kept-modified promise, which is what makes
///    "a layout move is not a compatibility break" legitimate). The warning
///    names the old path, the new one, and the client, because under additive
///    scanning that client now sees the artifact twice;
/// 5. resolved-overlap ([`overlaps_live_footprint`]): no old footprint
///    component (index target OR support dir) may canonicalize onto — or
///    nest with — any new output's footprint component. A symlink alias of a
///    live output is never reaped (guard 2 compares stored pairs, not
///    resolved identity), and neither is a directory containing one.
///
/// **Sibling:** [`reap_relocated_roots`] carries a near-identical guard
/// 3/4/5-plus-delete tail against a *different* root set. A correctness fix to
/// either one is almost certainly a fix to both — check before you land it.
fn reap_moved_outputs(prior: &InstallRecord, new_outputs: &[ClientOutput], roots: &AnchorRoots) {
    for out in &prior.outputs {
        // Guard 1: never delete a shared config file.
        if out.entry.is_some() {
            continue;
        }
        // Guard 2: still produced by the current layout — not an orphan.
        if new_outputs.iter().any(|new| new.target == out.target) {
            continue;
        }
        // Guard 3: tolerant resolve — absent root / containment failure /
        // already gone ⇒ nothing to reap here.
        if !matches!(out.is_present(prior.kind, roots, Containment::Strict), Ok(true)) {
            continue;
        }
        // Guard 4: preserve — and announce — anything the user edited (ADR
        // sub-decision A7-a: warn, never delete). The warning is mandatory,
        // not cosmetic: the preserved output drops out of the record, so this
        // is the only moment the user is told the old copy still exists. Under
        // additive skill scanning the client now sees the artifact twice, so
        // the message names both absolute paths and the client.
        //
        // The new path is best-effort — this pass may have produced no output
        // for that client at all (a record carrying an unparsable/legacy
        // client string on a pin change is neither re-materialized nor carried
        // forward). Silence would be the one outcome A7-a rules out, so the
        // message degrades to naming the preserved copy alone rather than
        // disappearing. `reap_relocated_roots` warns unconditionally for the
        // same reason.
        let intact = out
            .current_hash(prior.kind, roots, Containment::Strict)
            .is_ok_and(|actual| actual == out.content_hash);
        if !intact {
            if let Ok(old) = out.target.resolve(roots, Containment::Strict) {
                let moved_to = new_outputs
                    .iter()
                    .find(|new| new.client == out.client)
                    .and_then(|new| new.resolved_target(roots, Containment::Strict).ok());
                match moved_to {
                    Some(new) => tracing::warn!(
                        "'{}' at '{}' was edited since grim wrote it; it is preserved, but {} now reads '{}' instead — remove the old copy by hand if you do not want both",
                        prior.name,
                        old.display(),
                        out.client,
                        new.display()
                    ),
                    None => tracing::warn!(
                        "'{}' at '{}' was edited since grim wrote it; it is preserved, but the render layout moved and {} no longer reads it — remove it by hand if you no longer want it",
                        prior.name,
                        old.display(),
                        out.client
                    ),
                }
            }
            continue;
        }
        let Ok(target) = out.target.resolve(roots, Containment::Strict) else {
            continue;
        };
        let old_support = out.resolved_support_dir(roots, Containment::Strict).ok().flatten();
        // Guard 5: resolved-overlap across the FULL footprint. A symlink at
        // any old footprint component — the index target OR the support dir —
        // can canonicalize onto a live NEW output's real file or directory
        // (same inode ⇒ same content, so guard 4 passed); deleting through the
        // alias would destroy the live output. So can an old *directory* that
        // contains one. Skip the whole reap when any old component overlaps
        // any new footprint component in either direction
        // ([`overlaps_live_footprint`]). A component that fails to canonicalize
        // (absent / dangling) is not an alias of a live output and falls
        // through to the delete below — the prior guards already gated this
        // entry as a hash-matching orphan.
        let new_footprint: Vec<PathBuf> = new_outputs
            .iter()
            .flat_map(|new| {
                [
                    new.resolved_target(roots, Containment::Strict).ok(),
                    new.resolved_support_dir(roots, Containment::Strict).ok().flatten(),
                ]
            })
            .flatten()
            .filter_map(|p| std::fs::canonicalize(p).ok())
            .collect();
        let old_footprint: Vec<PathBuf> = [Some(&target), old_support.as_ref()]
            .into_iter()
            .flatten()
            .filter_map(|p| std::fs::canonicalize(p).ok())
            .collect();
        if overlaps_live_footprint(&old_footprint, &new_footprint) {
            // Guard 4's doctrine applies here too: the record entry drops
            // either way, so this is the only moment the user is told the old
            // copy survived. `grim status` walks recorded outputs and will
            // never mention it again.
            tracing::warn!(
                "'{}' at '{}' overlaps what {} now reads and was left in place — remove it by hand if you do not want both",
                prior.name,
                target.display(),
                out.client
            );
            continue;
        }
        if let Err(e) = remove_path(&target) {
            tracing::warn!("could not reap moved output '{}': {e}", target.display());
        }
        if let Some(dir) = &old_support
            && dir.exists()
            && let Err(e) = remove_path(dir)
        {
            tracing::warn!("could not reap moved support dir '{}': {e}", dir.display());
        }
    }
}

/// Guard 5's overlap test, shared verbatim by both reapers: does any
/// canonicalized OLD footprint component touch any canonicalized LIVE one?
///
/// **Ancestry in either direction, not equality.** `remove_path` on a **real**
/// directory is `remove_dir_all` (it stats with `symlink_metadata`, so a
/// symlink-to-directory takes the `remove_file` arm), so:
///
/// - an old *directory* that merely **contains** a live component takes it
///   along recursively — the reproduced data-loss case
///   (`..._skips_an_old_dir_containing_the_live_output`, both reapers);
/// - an old component **inside** a live one would carve a hole in the tree
///   grim just materialized.
///
/// Equality saw neither. It surfaced in [`reap_relocated_roots`] first because
/// that is the only reaper crossing a root boundary, and only there can the
/// two roots nest ($KIRO_HOME pointing inside `~/.kiro/skills/<name>/`) — but
/// [`reap_moved_outputs`] carries the same shape, so both call this.
///
/// **The deleted set is a subset of the pre-fix one under every input.**
/// [`Path::starts_with`] is reflexive, so `old == new` implies
/// `new.starts_with(old)`: this predicate is a *superset* of equality, and
/// guard-true means `continue` means no delete. Weakly more skipping — never
/// more deleting.
///
/// Every deletion it prevents would have damaged the live tree. The cost is
/// that a disjoint orphan sharing a record entry with an overlapping component
/// is leaked too, because the guard skips the whole entry — which is why the
/// callers warn about the path they leave behind.
///
/// [`Path::starts_with`] matches whole components, so `.../r-old` is not a
/// prefix of `.../r`.
///
/// **Preconditions:** both slices hold already-canonicalized paths. Ancestry on
/// unresolved paths is silently wrong (`a/../b` is not `b`), and nothing here
/// enforces it — both call sites `filter_map(canonicalize)` first.
fn overlaps_live_footprint(old_footprint: &[PathBuf], new_footprint: &[PathBuf]) -> bool {
    old_footprint.iter().any(|old| {
        new_footprint
            .iter()
            .any(|new| new.starts_with(old) || old.starts_with(new))
    })
}

/// Vendor roots a release moved, each paired with the root the release before
/// it wrote under. The set is deliberately closed:
///
/// - `kiro` / `gemini` — grim started honoring `$KIRO_HOME` /
///   `$GEMINI_CLI_HOME`. Before that, a global install with the variable set
///   still landed under `~/.kiro` / `~/.gemini`.
/// - `zed` — macOS only. Zed's root came from the shared
///   [`xdg_config_dir`](super::vendor::xdg_config_dir), which honors
///   `$XDG_CONFIG_HOME` on every non-Windows target; upstream reads it on
///   Linux/FreeBSD only and hardcodes `~/.config/zed` on macOS. Linux and
///   Windows resolution is unchanged, so their legacy root *is* their current
///   one and guard 1 of [`reap_relocated_roots`] drops the row for free — the
///   same reason an override set to the default path reaps nothing.
/// - `junie` / `openclaw` — grim started honoring `$JUNIE_HOME` and
///   `$OPENCLAW_STATE_DIR` / `$OPENCLAW_HOME` (2026-09-27).
/// - `claude` plus [`CLAUDE_USER_DIR_ROW`] — grim started reading
///   `CLAUDE_CONFIG_DIR` from Claude's own settings `env`. The legacy root is
///   the **shell-only** resolution, which grim always honored, so a row is
///   minted only when the settings value differs from it; both of Claude's
///   roots move together (`~/.claude` and the dir holding `.claude.json`).
///
/// In every case the record names the *same* `(anchor, relative)` pair the
/// current layout produces; only the root resolution moved.
///
/// **Never add a row for a variable grim always honored** (the shell
/// `CLAUDE_CONFIG_DIR`, `COPILOT_HOME`, `CODEX_HOME`, `OPENCODE_CONFIG_DIR`).
/// Those roots never moved, and the pre-override location is not empty — it
/// is the *default* root, which grim itself very likely populated in an
/// earlier session before the user set the variable. Those copies hash-match,
/// so a row would delete them. A row is minted only by a release that
/// *changes* how a root resolves.
///
/// Pure in its inputs, platform included, so every arm is exercised on every
/// host — the macOS row cannot rot unnoticed on a Linux dev box. Same reason
/// `zed_root_from` takes its `ZedRootKind` as a parameter, and the same reason
/// this takes env values rather than reading them: `std::env::set_var` is
/// `unsafe` in edition 2024 and this crate is `forbid(unsafe_code)`.
fn relocated_vendor_roots(inputs: RelocationInputs) -> Vec<(&'static str, PathBuf)> {
    let RelocationInputs {
        kiro_home,
        gemini_cli_home,
        junie_home,
        openclaw_state_dir,
        openclaw_home,
        claude_shell_config_dir,
        claude_config_dir,
        zed_legacy_root,
        home,
    } = inputs;
    let mut rows = Vec::new();
    if let Some(kiro_home) = kiro_home
        && let Some(legacy) = super::vendor_kiro::pre_override_root(kiro_home, home.clone())
    {
        rows.push(("kiro", legacy));
    }
    if gemini_cli_home.is_some()
        && let Some(legacy) = super::vendor_gemini::gemini_root(None, home.clone())
    {
        rows.push(("gemini", legacy));
    }
    if let Some(legacy) = zed_legacy_root {
        rows.push(("zed", legacy));
    }
    if junie_home.is_some()
        && let Some(legacy) = super::vendor_junie::junie_root(None, home.clone())
    {
        rows.push(("junie", legacy));
    }
    if (openclaw_state_dir.is_some() || openclaw_home.is_some())
        && let Some(legacy) = super::vendor_openclaw::openclaw_root(None, None, home.clone())
    {
        rows.push(("openclaw", legacy));
    }
    if claude_config_dir != claude_shell_config_dir {
        use super::vendor_claude::{global_root, user_config_dir};
        if let Some(legacy) = global_root(claude_shell_config_dir.clone(), home.clone()) {
            rows.push(("claude", legacy));
        }
        if let Some(legacy) = user_config_dir(claude_shell_config_dir, home) {
            rows.push((CLAUDE_USER_DIR_ROW, legacy));
        }
    }
    rows
}

/// The [`relocated_vendor_roots`] row naming Claude's
/// [`PathAnchor::ClaudeUserDir`] root — a fixed anchor, not a
/// [`PathAnchor::VendorRoot`], so it cannot share a `VENDOR_ROOTS` name.
/// Spelled as that anchor's serde tag so the two cannot be confused.
const CLAUDE_USER_DIR_ROW: &str = "claude-user-dir";

/// The environment [`relocated_vendor_roots`] reads, injected. Every field is
/// the raw value that variable resolves to (`None` = unset), except the two
/// Claude fields: `claude_shell_config_dir` is the shell export alone,
/// `claude_config_dir` the value after Claude's settings `env` layers.
#[derive(Default)]
struct RelocationInputs {
    kiro_home: Option<PathBuf>,
    gemini_cli_home: Option<PathBuf>,
    junie_home: Option<PathBuf>,
    openclaw_state_dir: Option<PathBuf>,
    openclaw_home: Option<PathBuf>,
    claude_shell_config_dir: Option<PathBuf>,
    claude_config_dir: Option<PathBuf>,
    zed_legacy_root: Option<PathBuf>,
    home: Option<PathBuf>,
}

/// [`relocated_vendor_roots`] resolved against the ambient environment — the
/// single place this reaper reads env, mirroring the installer's existing
/// `COPILOT_HOME` probe.
pub(crate) fn relocated_vendor_roots_from_env() -> Vec<(&'static str, PathBuf)> {
    use super::vendor::{env_dir, home_dir, xdg_config_dir};
    // `cfg!`, not `#[cfg]`: the row is macOS-only but the expression must
    // type-check and stay reachable on every target (the `zed_root_from`
    // precedent). Off macOS this is `None` and no row is minted.
    let zed_legacy_root = cfg!(target_os = "macos")
        .then(xdg_config_dir)
        .flatten()
        .map(|c| c.join("zed"));
    relocated_vendor_roots(RelocationInputs {
        kiro_home: env_dir("KIRO_HOME"),
        gemini_cli_home: env_dir("GEMINI_CLI_HOME"),
        junie_home: env_dir("JUNIE_HOME"),
        openclaw_state_dir: env_dir("OPENCLAW_STATE_DIR"),
        openclaw_home: env_dir("OPENCLAW_HOME"),
        claude_shell_config_dir: env_dir("CLAUDE_CONFIG_DIR"),
        claude_config_dir: super::vendor_claude::config_dir_override(),
        zed_legacy_root,
        home: home_dir(),
    })
}

/// `roots` with every relocated vendor root replaced by its pre-override
/// value — the view a grim that predates the override resolved under. This is
/// what lets `is_present` / `current_hash` / `resolve` be reused unchanged
/// against the old location instead of reimplementing path joins.
pub(crate) fn roots_before_relocation(roots: &AnchorRoots, relocated: &[(&'static str, PathBuf)]) -> AnchorRoots {
    let mut vendor_roots = roots.vendor_roots.clone();
    let mut claude_user_dir = roots.claude_user_dir.clone();
    for (name, legacy) in relocated {
        if *name == CLAUDE_USER_DIR_ROW {
            claude_user_dir = Some(legacy.clone());
        } else {
            vendor_roots.insert(name, legacy.clone());
        }
    }
    AnchorRoots {
        workspace: roots.workspace.clone(),
        grim_home: roots.grim_home.clone(),
        opencode_skills: roots.opencode_skills.clone(),
        claude_user_dir,
        agents_skills: roots.agents_skills.clone(),
        vendor_roots,
    }
}

/// Legacy-root reaper (Principle 9's layout-move duty): collect what a record
/// left stranded at a vendor root this release **relocated**.
///
/// [`reap_moved_outputs`] is structurally blind to this case. It keys on the
/// stored `(anchor, relative)` pair, and honoring `$KIRO_HOME` /
/// `$GEMINI_CLI_HOME` did not move the render *layout* — the pair is
/// byte-identical before and after — it moved the **root resolution**, which
/// the pair cannot express. Hence a separate probe against the pre-override
/// root, not a sixth guard bolted onto that function.
///
/// Guards, in order:
/// 1. `written` did not *handle* this client's output **this run** ⇒ the
///    pre-override root holds the ONLY copy, and reaping it would destroy the
///    artifact with nothing put in its place. On the install path `written` is
///    the set materialized this pass; on the uninstall path
///    ([`super::uninstall::uninstall`]) it is the set whose new-root footprint
///    was just removed — in both cases "grim has already dealt with this
///    client's live copy, so the old one is genuinely stranded". This is the
///    counterpart of
///    [`reap_moved_outputs`]'s guard 2, which gets the same protection for
///    free by comparing against the new output set. It matters whenever the
///    record carries a client this pass did not touch — a narrower `--client`,
///    or a vendor no longer detected (`$KIRO_HOME` pointing at a directory the
///    CLI has not created yet makes Kiro undetected, so the *first* run after
///    the upgrade is exactly this case);
/// 2. the root did not actually move for this output (an override naming the
///    default path) ⇒ nothing to reap;
/// 3. absent, or unresolvable, at the old root ⇒ nothing to reap;
/// 4. hash-match: an old footprint that drifted from the recorded hash is a
///    user edit — **preserved and warned about, never deleted**. That is the
///    kept-modified promise at `docs/src/content/docs/stability.md`, and it has no `--force`
///    override here, exactly as in [`reap_moved_outputs`];
/// 5. resolved-overlap ([`overlaps_live_footprint`]): an old component that
///    canonicalizes onto the new footprint is a symlink alias of the live
///    output, not an orphan — and an old *directory* the live output nests
///    inside is not one either.
///
/// The one deliberate divergence from [`reap_moved_outputs`] is its guard 1:
/// an `entry` output is **not** skipped here. Its old location is a shared,
/// user-owned config file grim spliced a managed member into (`~/.kiro/
/// settings/mcp.json`, `~/.gemini/settings.json`), and uninstall now resolves
/// the *new* root — so without this the member is permanently unreachable,
/// durable junk in a file grim may not delete. It is un-spliced through the
/// same seam uninstall uses; the file itself always survives.
///
/// Best-effort throughout: never fails the install (the
/// [`reap_moved_outputs`] precedent).
///
/// **Sibling:** guards 3–5 and the delete tail are near-identical to
/// [`reap_moved_outputs`]'s, against a different root set. A correctness fix
/// to either one is almost certainly a fix to both — check before you land it.
/// They are kept separate because the two guard *sets* invert: that one skips
/// `entry` outputs and keys on the stored pair, this one must do neither.
///
/// Returns what guard 4 **preserved** — the footprint now deliberately
/// diverging from the record, split by shape because `uninstall` reports the
/// two through different arrays: grim's own paths go to
/// [`UninstallResult::retained`](super::uninstall::UninstallResult::retained),
/// a managed member left inside a config file the user owns goes to
/// [`UninstallResult::abandoned_entries`](super::uninstall::UninstallResult::abandoned_entries).
/// Both are documented as "grim will never remove this; do it by hand", which
/// is exactly what a preserved edit is — and without them the only signal is a
/// human-readable warning no automated consumer can see. An intact but
/// **adopted** entry is kept and reported the same way unless `force`, which
/// is `uninstall`'s own rule for a member grim never wrote.
pub(crate) fn reap_relocated_roots(
    prior: &InstallRecord,
    roots: &AnchorRoots,
    relocated: &[(&'static str, PathBuf)],
    written: &[crate::install::client_target::ClientTarget],
    context: ReapContext,
    force: bool,
) -> (Vec<PathBuf>, Vec<super::uninstall::AbandonedEntry>) {
    let mut preserved = Vec::new();
    let mut abandoned = Vec::new();
    // A settings value at the old root stays: the file there is the user's.
    if relocated.is_empty() || prior.kind == ArtifactKind::Settings {
        return (preserved, abandoned);
    }
    let legacy = roots_before_relocation(roots, relocated);
    for out in &prior.outputs {
        // Only an output anchored at a relocated vendor root can be stranded.
        // Project-scope outputs anchor at `Workspace` and are untouched.
        let name = match out.target.anchor {
            PathAnchor::VendorRoot(name) => name,
            PathAnchor::ClaudeUserDir => CLAUDE_USER_DIR_ROW,
            _ => continue,
        };
        if !relocated.iter().any(|(n, _)| *n == name) {
            continue;
        }
        // Guard 1: no migrated copy was written this run ⇒ do not touch the
        // only one that exists. Deliberately NOT "does the new path exist" —
        // a release that moves the pair AND the root in one go would then
        // never reap, because the pair-keyed reaper already deleted the new
        // path before this runs.
        if !written.iter().any(|c| c.as_str() == out.client) {
            continue;
        }
        let (Ok(old), Ok(new)) = (
            out.target.resolve(&legacy, Containment::Strict),
            out.target.resolve(roots, Containment::Strict),
        ) else {
            continue;
        };
        // Guard 2: the override names the default root — nothing moved.
        if old == new {
            continue;
        }
        // Guard 3: tolerant probe of the old location.
        if !matches!(out.is_present(prior.kind, &legacy, Containment::Strict), Ok(true)) {
            continue;
        }
        // Guard 4: preserve — and announce — anything the user edited. The
        // warning is mandatory: the preserved footprint drops out of the
        // record, so this is the only moment the user is told it exists. Both
        // halves of the wording vary:
        //
        // - by output shape — an `entry` is a managed member inside a config
        //   file the user owns, so "delete the old copy" would be advice to
        //   delete their own `mcp.json`;
        // - by call site — after an uninstall the client reads nothing at all,
        //   so "X now reads <new path> instead" would tell the user the
        //   artifact is still installed when grim just removed it.
        let intact = out
            .current_hash(prior.kind, &legacy, Containment::Strict)
            .is_ok_and(|actual| actual == out.content_hash);
        if !intact {
            let remedy = match (context, out.entry.is_some()) {
                (ReapContext::Reinstalled, true) => {
                    "remove the stale entry from that file by hand if you do not want both"
                }
                (ReapContext::Reinstalled, false) => "remove the old copy by hand if you do not want both",
                (ReapContext::Uninstalled, true) => "remove the stale entry from that file by hand",
                (ReapContext::Uninstalled, false) => "remove it by hand if you no longer want it",
            };
            match context {
                ReapContext::Reinstalled => tracing::warn!(
                    "'{}' at '{}' was edited since grim wrote it; it is preserved, but {} now reads '{}' instead — {remedy}",
                    prior.name,
                    old.display(),
                    out.client,
                    new.display()
                ),
                ReapContext::Uninstalled => tracing::warn!(
                    "'{}' at '{}' was edited since grim wrote it; it is preserved, but {} no longer reads it — {remedy}",
                    prior.name,
                    old.display(),
                    out.client
                ),
            }
            // Report it, split by shape. A file is grim's own footprint —
            // the WHOLE footprint, index plus a multi-file rule's support dir,
            // because that is what `uninstall` itself names in `retained`. An
            // `entry` is a member inside the user's own config file, which is
            // `abandoned_entries`' case exactly: unrecorded from here on, and
            // grim will never remove it.
            match &out.entry {
                Some(pointer) => abandoned.push(super::uninstall::AbandonedEntry {
                    path: old,
                    pointer: pointer.clone(),
                    element: out.element.clone(),
                }),
                None => {
                    preserved.push(old);
                    if let Some(dir) = out.resolved_support_dir(&legacy, Containment::Strict).ok().flatten()
                        && dir.exists()
                    {
                        preserved.push(dir);
                    }
                }
            }
            continue;
        }
        // An entry output: splice the managed member out of the OLD config
        // file. Never delete the file — it is the user's, not grim's.
        if let Some(pointer) = &out.entry {
            // An ADOPTED member was the user's before grim recorded it, so the
            // same rule as `uninstall` applies: grim never wrote it, so it is
            // not grim's to remove unless `--force` says so. Kept, it is
            // reported — the record naming it is about to be replaced.
            if out.adopted && !force {
                tracing::warn!(
                    "leaving adopted entry '{pointer}' in '{}': grim never wrote it and no longer records it, and {} no longer reads that file — remove it by hand if it is not wanted",
                    old.display(),
                    out.client
                );
                abandoned.push(super::uninstall::AbandonedEntry {
                    path: old,
                    pointer: pointer.clone(),
                    element: out.element.clone(),
                });
                continue;
            }
            match super::uninstall::remove_entry(&old, pointer, out, &legacy) {
                Ok(()) => tracing::info!(
                    "removed the '{}' entry stranded in '{}' ({} now reads '{}')",
                    prior.name,
                    old.display(),
                    out.client,
                    new.display()
                ),
                Err(e) => tracing::warn!(
                    "could not remove the stale '{}' entry from '{}': {e}",
                    prior.name,
                    old.display()
                ),
            }
            continue;
        }
        let old_support = out.resolved_support_dir(&legacy, Containment::Strict).ok().flatten();
        // Guard 5: an old footprint component that canonicalizes onto the new
        // one is a symlink alias of the live output (same inode ⇒ same content,
        // so guard 3 passed); deleting through it would destroy the live copy.
        // So would deleting an old directory the live output nests *inside* —
        // reachable here and only here, because this is the one reaper that
        // crosses a root boundary ([`overlaps_live_footprint`]).
        let new_footprint: Vec<PathBuf> = [
            Some(new.clone()),
            out.resolved_support_dir(roots, Containment::Strict).ok().flatten(),
        ]
        .into_iter()
        .flatten()
        .filter_map(|p| std::fs::canonicalize(p).ok())
        .collect();
        let old_footprint: Vec<PathBuf> = [Some(&old), old_support.as_ref()]
            .into_iter()
            .flatten()
            .filter_map(|p| std::fs::canonicalize(p).ok())
            .collect();
        if overlaps_live_footprint(&old_footprint, &new_footprint) {
            // Same reason as the sibling reaper: the record entry drops, so
            // this is the only moment the leaked path is named.
            tracing::warn!(
                "'{}' at '{}' overlaps what {} now reads at '{}' and was left in place — remove it by hand if you do not want both",
                prior.name,
                old.display(),
                out.client,
                new.display()
            );
            continue;
        }
        // Deleting across a root boundary the user never named deserves a
        // line: `reap_moved_outputs` stays inside one root, this does not.
        tracing::info!(
            "reaping '{}' stranded at '{}' ({} now reads '{}')",
            prior.name,
            old.display(),
            out.client,
            new.display()
        );
        if let Err(e) = remove_path(&old) {
            tracing::warn!("could not reap relocated output '{}': {e}", old.display());
        }
        if let Some(dir) = &old_support
            && dir.exists()
            && let Err(e) = remove_path(dir)
        {
            tracing::warn!("could not reap relocated support dir '{}': {e}", dir.display());
        }
    }
    (preserved, abandoned)
}

/// Why [`reap_relocated_roots`] is running. It decides the kept-modified
/// wording and nothing else: after an uninstall the client reads nothing at
/// the new root either, so the install-path phrasing ("… now reads X
/// instead") would tell the user the artifact is still installed.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum ReapContext {
    /// An install or update re-materialized the artifact at the current root.
    Reinstalled,
    /// An uninstall removed the artifact at the current root.
    Uninstalled,
}

/// A locked skill/rule/agent fetched (or packed), verified, and unpacked
/// into a private temp tree, ready for every client to render from.
///
/// `dir` owns the tree: dropping it deletes `canonical` and `support_dir`.
pub(crate) struct StagedArtifact {
    pub dir: tempfile::TempDir,
    /// The canonical entry: a skill directory, or a rule/agent `.md` file.
    pub canonical: PathBuf,
    /// A rule's sibling support directory, keyed by the index file's stem.
    pub support_dir: Option<PathBuf>,
    /// Every archive entry the materializer wrote, relative to
    /// `canonical`'s parent, as spelled in the archive — on a
    /// case-insensitive filesystem two of them may name one file on disk.
    pub entries: Vec<PathBuf>,
    /// Whether `native.<client>.*` metadata is a native key for this artifact:
    /// the manifest lists `native-keys` (registry source), or a staged metadata
    /// key matches the C1 grammar (path source). See `native::native_active_for`.
    pub native_active: bool,
}

/// Fetch (registry) or pack (path source) `artifact`, verify it against its
/// lock pin, and materialize its canonical tree under a fresh temp dir in
/// `staging_parent` — the one staging path `install_one` and export share.
/// Never called for MCP, which has no canonical tree (see [`install_mcp`]).
///
/// # Errors
///
/// Every failure keeps the classification `install_one` has always given
/// it: access failures their own taxonomy (offline miss 81, auth 80,
/// registry 69), a digest or content-pin mismatch 65.
pub(crate) async fn stage_locked_artifact(
    artifact: &LockedArtifact,
    kind: ArtifactKind,
    access: &Arc<dyn OciAccess>,
    anchor: &Path,
    materializer: &impl ArtifactMaterializer,
    staging_parent: &Path,
) -> Result<StagedArtifact, crate::error::Error> {
    stage_locked_artifact_within(artifact, kind, access, anchor, materializer, staging_parent, None).await
}

/// [`stage_locked_artifact`] charging what it decodes, and a path source's
/// packed bytes, to `budget` when one is given ([`fetch_verified_layer_within`]).
///
/// # Errors
///
/// As [`stage_locked_artifact`], plus a [`Limit::DecodedBytes`] refusal once
/// the budget is spent; a pack starts only while some budget is left.
pub(crate) async fn stage_locked_artifact_within(
    artifact: &LockedArtifact,
    kind: ArtifactKind,
    access: &Arc<dyn OciAccess>,
    anchor: &Path,
    materializer: &impl ArtifactMaterializer,
    staging_parent: &Path,
    budget: Option<&DecodeBudget>,
) -> Result<StagedArtifact, crate::error::Error> {
    let mut manifest_annotations: Option<std::collections::BTreeMap<String, String>> = None;
    let blob = match &artifact.source {
        crate::lock::locked_source::LockedSource::Registry(_) => {
            fetch_verified_layer_noting(artifact, kind, access, budget, &mut manifest_annotations).await?
        }
        crate::lock::locked_source::LockedSource::Path { path, hash } => {
            if budget.is_some_and(|budget| budget.remaining() == 0) {
                return Err(decode_refused(Refusal::FetchBudget(Limit::DecodedBytes)));
            }
            let packed = pack_verified_local(artifact, kind, path, hash, anchor).await?;
            if let Some(budget) = budget {
                budget.charge(packed.len() as u64).map_err(decode_refused)?;
            }
            packed
        }
    };

    let dir = tempfile::Builder::new()
        .prefix(".grim-staging-")
        .tempdir_in(staging_parent)
        .map_err(|e| target_io(staging_parent, e))?;
    let materialized_root = dir.path().join("content");
    let entries = materializer.materialize(kind, &artifact.name, &blob, &materialized_root)?;

    let canonical = locate_canonical(&materialized_root, kind, &artifact.name)?;
    if kind == ArtifactKind::Skill {
        refuse_staged_plugin_manifest(&canonical, artifact)?;
    }

    // A rule may carry a sibling support directory staged beside the index
    // file (`<root>/<stem>/…`); a plain single-file rule has none. The
    // sibling is keyed by the INDEX file's stem (the wire layout), which
    // under a `--name` rebinding differs from the binding name. Skills
    // are a single directory tree, never a support dir; agents are a
    // single file with no support-directory contract.
    let support_dir: Option<PathBuf> = match kind {
        ArtifactKind::Rule => canonical.file_stem().and_then(|stem| {
            let dir = materialized_root.join(stem);
            dir.is_dir().then_some(dir)
        }),
        _ => None,
    };
    let native_active = super::native::native_active_for_staged(kind, &canonical, manifest_annotations.as_ref());
    Ok(StagedArtifact {
        dir,
        canonical,
        support_dir,
        entries,
        native_active,
    })
}

/// Refuse a staged skill whose root holds a manifest-named entry. The names
/// come from the staged directory as the filesystem stored them, never from tar
/// header strings, so a case-folding or stream-suffix spelling is caught.
fn refuse_staged_plugin_manifest(canonical: &Path, artifact: &LockedArtifact) -> Result<(), InstallError> {
    match staged_plugin_manifest(canonical)? {
        Some(entry) => Err(InstallError::with_reference(
            ArtifactRef {
                kind: ArtifactKind::Skill,
                name: artifact.name.clone(),
                source: artifact.source.to_declared(),
            },
            InstallErrorKind::SkillPluginManifest {
                name: artifact.name.clone(),
                entry,
                installed: false,
            },
        )),
        None => Ok(()),
    }
}

/// The manifest-named entry at the root of a staged skill, listed as the
/// filesystem stored it.
pub(crate) fn staged_plugin_manifest(canonical: &Path) -> Result<Option<String>, InstallError> {
    let names = std::fs::read_dir(canonical)
        .map_err(|e| target_io(canonical, e))?
        .map(|e| e.map(|e| e.file_name().to_string_lossy().into_owned()))
        .collect::<Result<Vec<_>, _>>()
        .map_err(|e| target_io(canonical, e))?;
    Ok(crate::skill::skill_package::skill_plugin_manifest_entry(names.iter().map(String::as_str)).map(str::to_string))
}

/// Validate + pack a locked path source and verify the bytes hash to the
/// locked content pin — the local counterpart of [`fetch_verified_layer`]
/// (fail-closed: a drifted source refuses to install stale lock content).
async fn pack_verified_local(
    artifact: &LockedArtifact,
    kind: ArtifactKind,
    path: &crate::config::path_source::PathSource,
    locked_hash: &crate::oci::Digest,
    anchor: &Path,
) -> Result<Vec<u8>, crate::error::Error> {
    let aref = || ArtifactRef {
        kind,
        name: artifact.name.clone(),
        source: artifact.source.to_declared(),
    };
    let abs = path.resolve(anchor);
    let packed = crate::skill::pack_local_artifact_blocking(kind, abs, "local-source packing task panicked").await;
    let (_intrinsic_name, layer) =
        packed.map_err(|e| InstallError::with_reference(aref(), InstallErrorKind::LocalSource(Box::new(e))))?;
    let actual = crate::oci::Algorithm::Sha256.hash(&layer);
    if &actual != locked_hash {
        return Err(InstallError::with_reference(
            aref(),
            InstallErrorKind::LocalContentChanged {
                name: artifact.name.clone(),
                locked: locked_hash.clone(),
                actual,
            },
        )
        .into());
    }
    Ok(layer)
}

/// Fetch and digest-verify an artifact's content layer blob, then decode a
/// tar-kind layer to tar bytes under the same cap
/// ([`crate::oci::layer::decode_layer`]).
///
/// `artifact.source.pinned()` is the *manifest* digest: refuse a manifest
/// that requires unknown features or has an unknown layer layout, resolve it
/// to its content layer descriptor, fetch that layer blob, and
/// verify the bytes hash to the layer digest (defence in depth —
/// `CachedAccess` / `RegistryClient` already verify, but the seam contract
/// allows a mock that does not). An access failure (offline miss, auth, registry)
/// propagates with its own taxonomy so the exit code is correct
/// (81/80/69/...).
pub(crate) async fn fetch_verified_layer(
    artifact: &LockedArtifact,
    kind: ArtifactKind,
    access: &Arc<dyn OciAccess>,
) -> Result<Vec<u8>, crate::error::Error> {
    fetch_verified_layer_within(artifact, kind, access, None).await
}

/// [`fetch_verified_layer`] charging a tar layer's decode to `budget` when one
/// is given: success charges the tar, a failure what it decoded first. A
/// layer the run failed to decode before, or one stored larger than what is
/// left, is not read; a decode is capped at what is left. A layer the run
/// already decoded under the same descriptor is returned from the run's
/// cache without a fetch, a decode or a charge, so two pins sharing one
/// good layer descriptor cost one decode.
///
/// # Errors
///
/// As [`fetch_verified_layer`], plus a [`Limit::DecodedBytes`] refusal for a
/// spent budget, and a [`crate::oci::layer::LayerError`] for a layer that failed earlier.
pub(crate) async fn fetch_verified_layer_within(
    artifact: &LockedArtifact,
    kind: ArtifactKind,
    access: &Arc<dyn OciAccess>,
    budget: Option<&DecodeBudget>,
) -> Result<Vec<u8>, crate::error::Error> {
    fetch_verified_layer_noting(artifact, kind, access, budget, &mut None).await
}

/// [`fetch_verified_layer_within`] that also hands back the manifest's
/// annotations, read once, so staging learns the `native-keys` token without
/// a second manifest fetch (a bounded status run counts every fetch).
async fn fetch_verified_layer_noting(
    artifact: &LockedArtifact,
    kind: ArtifactKind,
    access: &Arc<dyn OciAccess>,
    budget: Option<&DecodeBudget>,
    annotations: &mut Option<std::collections::BTreeMap<String, String>>,
) -> Result<Vec<u8>, crate::error::Error> {
    // Defensive: the caller's source match routes path entries to
    // `pack_verified_local`; only registry pins reach a fetch.
    let Some(pinned) = artifact.source.pinned() else {
        return Err(InstallError::with_reference(
            ArtifactRef {
                kind,
                name: artifact.name.clone(),
                source: artifact.source.to_declared(),
            },
            InstallErrorKind::MaterializeFailed("path sources never fetch from a registry".to_string()),
        )
        .into());
    };
    let repo: Identifier = pinned.as_identifier().without_tag();
    let aref = || ArtifactRef::registry(kind, artifact.name.clone(), pinned.as_identifier().clone());

    let manifest = access.fetch_manifest(pinned).await?;
    let Some(manifest) = manifest else {
        return Err(InstallError::with_reference(aref(), InstallErrorKind::BlobMissing).into());
    };
    let reference = pinned.as_identifier().to_string();
    crate::oci::features::check_required_features(&reference, &manifest)?;
    *annotations = Some(manifest.annotations.clone());
    let layer = match manifest.layout(kind).map_err(|e| e.for_reference(&reference))? {
        LayerLayout::Content(layer) | LayerLayout::BundleMembers(layer) => {
            check_locked_edges(artifact, kind, None, access, &repo).await?;
            layer
        }
        LayerLayout::ContentWithRequires { content, requires } => {
            check_locked_edges(artifact, kind, Some(requires), access, &repo).await?;
            content
        }
    };
    let layer_digest = layer.digest.clone();
    let tar_layer = crate::oci::layer::is_tar_kind(kind);
    if tar_layer {
        // Refuse an undecodable (`+zstd`) layer before downloading it.
        crate::oci::layer::classify(&layer.media_type)?;
    }

    // Pre-download policy gate on the (untrusted) descriptor size: a
    // hostile multi-GB declared size would otherwise become the memory cap
    // handed to `fetch_blob` and OOM this path (CWE-770). MCP and settings use
    // their own tight publish-side caps; every materialized kind uses the
    // generous install ceiling.
    let cap = match kind {
        ArtifactKind::Mcp => MCP_LAYER_SIZE_LIMIT,
        ArtifactKind::Settings => SETTINGS_LAYER_SIZE_LIMIT,
        _ => INSTALL_LAYER_SIZE_LIMIT,
    };
    if layer.size > cap {
        return Err(InstallError::with_reference(
            aref(),
            InstallErrorKind::OversizeLayer {
                limit: cap,
                actual: layer.size,
            },
        )
        .into());
    }
    // MCP, settings and requires layers are parsed, never expanded, and are capped before the read.
    let budget = budget.filter(|_| tar_layer);
    if let Some(budget) = budget {
        if budget.failed(layer) {
            let earlier = std::io::Error::other("the layer failed to decode earlier in this run");
            return Err(crate::oci::layer::LayerError::Corrupt(earlier).into());
        }
        // A layer the run already decoded under this descriptor is reused
        // without a fetch, a decode or a charge: two pins sharing one good
        // layer descriptor prove from the same bytes (#368). The descriptor
        // is the key, not the digest alone, so the same bytes under another
        // media type decode again instead of reusing the first decode (#393).
        if let Some(decoded) = budget.cached(layer) {
            return Ok((*decoded).clone());
        }
        if layer.size > budget.remaining() {
            return Err(decode_refused(Refusal::FetchBudget(Limit::DecodedBytes)));
        }
    }

    // Bound the streamed body at the descriptor's declared size so a
    // registry serving more than it declared aborts mid-stream (CWE-770).
    let blob = access.fetch_blob(&repo, &layer_digest, layer.size).await?;
    let Some(blob) = blob else {
        return Err(InstallError::with_reference(aref(), InstallErrorKind::BlobMissing).into());
    };

    let actual_blob_digest = layer_digest.algorithm().hash(&blob);
    if actual_blob_digest != layer_digest {
        return Err(InstallError::without_reference(InstallErrorKind::BlobDigestMismatch {
            expected: layer_digest.clone(),
            actual: actual_blob_digest,
        })
        .into());
    }
    if !tar_layer {
        return Ok(blob);
    }
    let Some(budget) = budget else {
        return Ok(crate::oci::layer::decode_layer_blocking(layer.clone(), blob, cap).await?);
    };
    let limit = cap.min(budget.remaining());
    let (decoded, len) = crate::oci::layer::decode_layer_counted_blocking(layer.clone(), blob, limit).await;
    // Charged after the decode, so sound only while a run decodes one layer at a
    // time, as a status proof does. A decode cut at the remainder counts one byte
    // past it, so this charge spends the rest and refuses.
    budget.charge(len).map_err(decode_refused)?;
    let decoded = decoded.map_err(|e| {
        budget.note_failed(layer.clone());
        crate::error::Error::from(e)
    })?;
    budget.cache(layer.clone(), decoded.clone());
    Ok(decoded)
}

/// A decode budget's refusal, classified as the bounded reader's refusals are.
fn decode_refused(refusal: Refusal) -> crate::error::Error {
    use crate::oci::access::error::{AccessError, AccessErrorKind};
    AccessError::without_identifier(AccessErrorKind::Registry(Box::new(refusal))).into()
}

/// The source an install record stores: the pin without its advisory tag, so a
/// record reads the same whichever command's lock it was written from.
pub(crate) fn tagless(source: &crate::lock::locked_source::LockedSource) -> crate::lock::locked_source::LockedSource {
    match source {
        crate::lock::locked_source::LockedSource::Registry(pinned) => {
            crate::lock::locked_source::LockedSource::Registry(pinned.strip_advisory())
        }
        path => path.clone(),
    }
}

/// Refuse the whole run, before the first destination or state write, when an
/// entry about to be installed has stale edges.
///
/// Only a [`InstallErrorKind::StaleDependencies`] verdict stops the run here: a
/// fetch failure or an unreadable layout skips the entry, and the per-node
/// check in [`fetch_verified_layer`] reports it with its own exit code. An
/// entry already recorded at its pinned digest is checked too, but only against
/// the local store, so an unchanged install never needs the network: a store
/// that lacks its manifest or requires layer skips the entry.
async fn refuse_stale_edges(
    lock: &GrimoireLock,
    access: &Arc<dyn OciAccess>,
    state: &InstallState,
    roots: &AnchorRoots,
) -> Result<(), InstallError> {
    use crate::oci::access::AccessMode;
    use crate::oci::access::cached_access::CachedAccess;
    use crate::oci::access::registry_client::RegistryClient;
    use crate::oci::tag_cache::TagCache;
    let paths = crate::store::paths::GrimPaths::new(roots.grim_home.clone());
    // Offline never calls the inner client; it only fills the type.
    let store: Arc<dyn OciAccess> = Arc::new(CachedAccess::new(
        RegistryClient::with_plain_http_hosts(Vec::<String>::new().into()),
        TagCache::new(paths.tags_dir()),
        crate::store::BlobStore::new(paths.blobs_dir()),
        AccessMode::Offline,
    ));
    for artifact in lock.iter_artifacts() {
        let Some(pinned) = artifact.source.pinned() else {
            continue;
        };
        let recorded = state.get(artifact.kind, &artifact.name);
        let access = if recorded.is_some_and(|rec| rec.source.eq_content(&artifact.source)) {
            &store
        } else {
            access
        };
        let Ok(Some(manifest)) = access.fetch_manifest(pinned).await else {
            continue;
        };
        let requires = match manifest.layout(artifact.kind) {
            Ok(LayerLayout::ContentWithRequires { requires, .. }) => Some(requires),
            Ok(_) => None,
            Err(_) => continue,
        };
        let repo = pinned.as_identifier().without_tag();
        if let Err(crate::error::Error::Install(stale)) =
            check_locked_edges(artifact, artifact.kind, requires, access, &repo).await
        {
            return Err(stale);
        }
    }
    Ok(())
}

/// Refuse a lock entry whose `requires` differ from the requires layer of the
/// manifest it pins, before any destination is written.
///
/// The pinned manifest is digest-verified, so the layer is publisher bytes and
/// the lock entry is the claim being checked: a lock written before dependencies
/// existed, a hand edit, or an offline carry-forward all differ here. `layer`
/// is `None` when the manifest has no requires layer (an empty published set).
async fn check_locked_edges(
    artifact: &LockedArtifact,
    kind: ArtifactKind,
    layer: Option<&crate::oci::manifest::Descriptor>,
    access: &Arc<dyn OciAccess>,
    repo: &Identifier,
) -> Result<(), crate::error::Error> {
    use crate::resolve::resolve_error::{ResolveError, ResolveErrorKind};

    let published = match layer {
        Some(layer) => {
            crate::resolve::members::fetch_members_blob(access, repo, layer)
                .await
                .map_err(|e| match e {
                    // Keeps the access taxonomy: unreachable 69, offline 81, auth 80.
                    ResolveErrorKind::RegistryUnreachable(access_error) => crate::error::Error::from(access_error),
                    other => crate::error::Error::from(ResolveError::unidentified(kind, &artifact.name, other)),
                })?
                .members
        }
        None => Vec::new(),
    };
    let edges = |members: &[crate::oci::bundle::BundleMember]| {
        members
            .iter()
            .map(|m| (m.kind, m.name.clone(), m.id.clone()))
            .collect::<std::collections::BTreeSet<_>>()
    };
    if edges(&artifact.requires) != edges(&published) {
        return Err(InstallError::without_reference(InstallErrorKind::StaleDependencies {
            kind,
            name: artifact.name.clone(),
            relock: None,
        })
        .into());
    }
    Ok(())
}

/// One client's MCP registration, fully resolved but not yet written.
///
/// [`install_mcp`] plans every client before it writes any of them, so a
/// refusal on the last client cannot leave the first client's config already
/// spliced. The write re-reads the file rather than reusing the planning
/// bytes: two plans can name one physical file, and each must splice onto
/// what the one before it wrote.
struct PlannedRegistration {
    client: crate::install::client_target::ClientTarget,
    config_path: PathBuf,
    anchored: crate::install::path_anchor::AnchoredPath,
    format: crate::install::vendor::McpConfigFormat,
    /// Two-level JSON pointer of the managed member (e.g. `/mcpServers/x`).
    pointer: String,
    /// `pointer` split into its container and member halves, owned so the
    /// plan outlives the borrow.
    container: String,
    member: String,
    value: serde_json::Value,
    /// The member the gate judged, vendor-owned keys stripped (`None` when
    /// absent). Under Cline's lock the write refuses if the file no longer
    /// holds it: the gate's verdict was about bytes a concurrent writer
    /// has since replaced.
    observed: Option<serde_json::Value>,
    /// A semantically identical member already sat at `pointer` — the upsert
    /// is a no-op and the entry is adopted into the record.
    adopted: bool,
}

/// Record a partially-completed install pass before its error surfaces.
///
/// `fresh` holds the outputs that actually landed; every prior output for a
/// client that never ran is carried forward, because its files (or config
/// entry) are untouched. The record keeps the **prior** pin: some clients are
/// still at it, and claiming the new one would make the next install's
/// integrity gate answer `AlreadyInstalled` and strand them. Under the old
/// pin the artifact reads `outdated` and the retry re-materializes every
/// client — which is what "recoverable without `--force`" means here.
fn record_partial_pass(
    state: &mut InstallState,
    artifact: &LockedArtifact,
    kind: ArtifactKind,
    intent: InstallIntent,
    recorded: Option<InstallRecord>,
    mut outputs: Vec<ClientOutput>,
    roots: &AnchorRoots,
) {
    if let Some(rec) = &recorded {
        for out in &rec.outputs {
            if outputs.iter().any(|fresh| fresh.client == out.client) {
                continue;
            }
            // Out of scope on this machine — neither resolvable nor
            // verifiable, exactly as the success path treats it.
            if out.target.anchor.root(roots).is_none() {
                continue;
            }
            outputs.push(out.clone());
        }
    }
    if outputs.is_empty() {
        return;
    }
    state.record(InstallRecord {
        kind,
        name: artifact.name.clone(),
        source: recorded.map_or_else(|| tagless(&artifact.source), |rec| rec.source),
        dev: intent.is_dev(),
        outputs,
    });
}

/// Install an MCP server descriptor: registration-only — no materialized
/// file. The descriptor layer is fetched + parsed, then for every selected
/// client the vendor renders its native config entry and grim splices it
/// into the vendor's MCP config file (span-preserving: every byte outside
/// the managed member survives). Each registration records an entry-typed
/// [`ClientOutput`] hashed semantically over the rendered value.
///
/// A vendor with no writable MCP surface for this scope — or one that
/// cannot represent the descriptor (e.g. Zed's config supports no
/// `${VAR}` substitution) — is skipped with a warning. No registrable
/// client at all is an error, not a silent no-op. An adopted member left in
/// place while its output leaves the record is pushed onto `abandoned`.
#[expect(
    clippy::too_many_arguments,
    reason = "the install_one inputs plus the one only the MCP path reads"
)]
async fn install_mcp(
    artifact: &LockedArtifact,
    access: &Arc<dyn OciAccess>,
    target: &InstallTarget,
    state: &mut InstallState,
    roots: &AnchorRoots,
    anchor: &Path,
    force: bool,
    intent: InstallIntent,
    abandoned: &mut Vec<super::uninstall::AbandonedEntry>,
) -> Result<InstallOutcome, crate::error::Error> {
    use crate::install::install_state::{ClientOutput, entry_value_hash, with_vendor_owned, without_vendor_owned};
    use crate::install::json_splice::{self, Splice, split_pointer};
    use crate::install::toml_splice;
    use crate::install::vendor::McpConfigFormat;

    let kind = ArtifactKind::Mcp;
    let (gate, recorded) = gate_after_proof(artifact, access, target, state, roots, anchor, force).await?;
    if let Some(outcome) = gate {
        return Ok(outcome);
    }

    let blob = fetch_verified_layer(artifact, kind, access).await?;
    let descriptor = crate::oci::mcp::McpDescriptor::from_layer_bytes(&blob).map_err(|e| {
        InstallError::without_reference(InstallErrorKind::MaterializeFailed(format!(
            "invalid MCP descriptor layer: {e}"
        )))
    })?;
    // Again with the descriptor: a surface this server cannot be written to
    // (a `${VAR}` Warp cannot expand, a `ws` transport) is skipped by every
    // pass, so it must not keep the gate from answering `unchanged`. The
    // first pass ran without it so a true no-op never fetches.
    if let Some(outcome) = integrity_gate(
        recorded.as_ref(),
        &artifact.source,
        target,
        roots,
        force,
        Some(&descriptor),
    )? {
        return Ok(outcome);
    }

    // Registration set: the target clients plus — on a pin change — every
    // still-resolvable recorded client, so all clients in a record move to
    // the new pin together (the same invariant as materialized kinds).
    let pin_changed = recorded
        .as_ref()
        .is_some_and(|rec| !rec.source.eq_content(&artifact.source));
    let mut register_set: Vec<crate::install::client_target::ClientTarget> = target.clients().to_vec();
    // Same rule as the file path: an unselected client whose managed entry the
    // user edited is not this pass's to roll forward.
    let preserved = preserved_recorded_clients(
        pin_changed,
        recorded.as_ref(),
        target.configured_clients(),
        roots,
        &mut register_set,
    );

    // Plan every client, THEN write. The file path already gates its whole
    // client set before the first `remove_path`; this path used to gate and
    // splice per client, so a refusal on a later client left an earlier
    // client's config carrying a grim-authored entry that no record covered:
    // invisible to `uninstall`, re-refused by every reinstall, and live for
    // whichever vendor reads that file.
    let mut plans: Vec<PlannedRegistration> = Vec::with_capacity(register_set.len());
    // Stale members of clients that can no longer represent the descriptor.
    // Removing one is a write, so it waits behind the gate like the rest.
    let mut stale_removals: Vec<(crate::install::client_target::ClientTarget, ClientOutput)> = Vec::new();
    for client in &register_set {
        let vendor = client.vendor();
        let format = vendor.mcp_config_format();
        // Every file the vendor reads gets its own entry and its own
        // recorded output (Copilot: VS Code Chat's file and the CLI's).
        let config_paths = vendor.mcp_config_paths(target.workspace(), target.scope());
        if config_paths.is_empty() {
            tracing::warn!(
                "mcp server '{}' skipped for {client}: no writable MCP config surface at {} scope",
                artifact.name,
                target.scope()
            );
            continue;
        }
        // Each file renders its own entry: a vendor's files may follow
        // different schemas (Copilot's `.github/mcp.json` vs `.vscode/mcp.json`).
        let rendered: Vec<_> = config_paths
            .into_iter()
            .map(|path| {
                let entry = vendor.mcp_entry_for(target.scope(), &path, &artifact.name, &descriptor);
                (path, entry)
            })
            .collect();
        // A vendor that cannot represent this descriptor at this scope
        // warns with its own specific reason (e.g. Zed + env references)
        // and is skipped. On a pin change this can strand a
        // prior-tracked client whose OLD pin was representable but whose NEW
        // one is not (http→ws, oauth added): its recorded entries would drop
        // from the rebuilt record while their stale members lingered in the
        // config files, unreachable by a later uninstall. Queue those stale
        // members for removal so the decline leaves no orphan.
        if rendered.iter().all(|(_, entry)| entry.is_none()) {
            if pin_changed && let Some(rec) = &recorded {
                stale_removals.extend(
                    rec.outputs
                        .iter()
                        .filter(|o| o.client == client.as_str() && o.entry.is_some())
                        .map(|stale| (*client, stale.clone())),
                );
            }
            continue;
        }

        for (config_path, entry) in rendered {
            // Anchor BEFORE writing: an unanchorable config path (e.g. an
            // $OPENCODE_CONFIG override outside every known root) must never
            // leave an untracked — and therefore unremovable — registration.
            let anchored = match crate::install::path_anchor::AnchoredPath::from_target(
                &config_path,
                target.scope(),
                *client,
                kind,
                roots,
            ) {
                Ok(anchored) => anchored,
                Err(e) => {
                    tracing::warn!(
                        "mcp server '{}' skipped for {client}: config path '{}' is not anchorable: {e}",
                        artifact.name,
                        config_path.display()
                    );
                    continue;
                }
            };
            // One file of several declined (the vendor warned): the same
            // stranding rule as above, scoped to the member in THIS file.
            let Some((pointer, value)) = entry else {
                if pin_changed && let Some(rec) = &recorded {
                    stale_removals.extend(
                        rec.outputs
                            .iter()
                            .filter(|o| o.client == client.as_str() && o.entry.is_some() && o.target == anchored)
                            .map(|stale| (*client, stale.clone())),
                    );
                }
                continue;
            };
            let Some((container, member)) = split_pointer(&pointer) else {
                tracing::warn!(
                    "mcp server '{}' skipped for {client}: malformed entry pointer '{pointer}'",
                    artifact.name
                );
                continue;
            };
            let (container, member) = (container.to_string(), member.to_string());

            let raw = match crate::store::read_regular_to_string(&config_path) {
                Ok(raw) => raw,
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => String::new(),
                Err(e) => return Err(target_io(&config_path, e).into()),
            };
            // Untracked-clobber gate (MCP): a pre-existing member the record
            // does not cover was authored by the user or another tool —
            // replacing its value would clobber it, so refuse unless forced.
            // A semantically identical member is adopted into the record
            // instead (the upsert below is a no-op for it). Keys the client
            // writes into the member itself (Cline's `autoApprove`, tokens)
            // are neither an edit nor a difference.
            let existing_value = super::adoption::comparable_mcp_member(*client, &raw, &container, &member);
            // A client name is not proof grim wrote THIS member of THIS file: a
            // vendor variable can repoint a config path between runs, and the
            // recorded client string says nothing about the bytes now sitting at
            // the pointer. Key on the stored `(anchor, relative)` pair plus the
            // pointer, and require the member's semantic hash to be the one grim
            // recorded writing — the same doctrine as the file gate above.
            let existing_hash = existing_value.as_ref().and_then(|v| entry_value_hash(v).ok());
            let prior = recorded.as_ref().and_then(|rec| {
                rec.outputs.iter().find(|out| {
                    out.target == anchored
                        && out.entry.as_deref() == Some(pointer.as_str())
                        && existing_hash.as_ref() == Some(&out.content_hash)
                })
            });
            let tracked = prior.is_some();
            // Carry the adoption flag forward while the member is still the one
            // grim adopted. Rebuilding the record must not launder a user's own
            // entry into grim's: the fresh-adoption branch below cannot re-fire
            // (it needs `!tracked`), so without this any later pass that rebuilds
            // the record — a widened client set, a pin roll — would drop the flag
            // and the next uninstall would splice out a member grim never wrote.
            //
            // Only while `value` matches what is already there. If this pass is
            // about to write something different, grim is authoring the member now
            // and owns it from here.
            let mut adopted = existing_value.as_ref() == Some(&value) && prior.is_some_and(|out| out.adopted);
            if !force
                && !tracked
                && let Some(existing) = &existing_value
            {
                if *existing != value {
                    return Ok(InstallOutcome::RefusedUntracked {
                        client: client.to_string(),
                        path: config_path,
                    });
                }
                adopted = true;
            }
            plans.push(PlannedRegistration {
                client: *client,
                config_path,
                anchored,
                format,
                pointer: pointer.clone(),
                container: container.clone(),
                member: member.clone(),
                value: value.clone(),
                observed: existing_value,
                adopted,
            });
        }
    }

    // Gate cleared for every client — nothing below can refuse, so the
    // writes are safe to start.
    let mut client_records: Vec<ClientOutput> = Vec::with_capacity(plans.len());
    let mut adopted = 0usize;
    let mut changed = 0usize;
    // Same partial-pass doctrine as `install_one`: a write failure part-way
    // through leaves earlier clients spliced, and an unrecorded splice is the
    // orphan entry this whole restructure exists to prevent.
    #[expect(
        clippy::result_large_err,
        reason = "same as the materialize closure in install_one — the enclosing async fn escapes the lint, a closure signature does not"
    )]
    let write_result = (|| -> Result<(), crate::error::Error> {
        for plan in plans {
            if plan.adopted {
                adopted += 1;
            }
            // Cline rewrites its settings file whole under its own lock: join
            // it before the read, or a concurrent Cline write is lost.
            let settings_lock = crate::install::cline_lock::guard(plan.client, &plan.config_path)
                .map_err(|e| target_io(&plan.config_path, e))?;
            // Always the current bytes, never the planning read: an earlier
            // plan may have written this very file through an alias (a
            // symlinked `.github/mcp.json` → `.vscode/mcp.json`), and
            // splicing onto the older bytes would erase its member.
            let raw = match crate::store::read_regular_to_string(&plan.config_path) {
                Ok(raw) => raw,
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => String::new(),
                Err(e) => return Err(target_io(&plan.config_path, e).into()),
            };
            let owned_keys = plan.client.vendor().mcp_entry_vendor_owned_keys();
            let on_disk = match plan.format {
                McpConfigFormat::Json => json_splice::member_value(&raw, &plan.container, &plan.member),
                McpConfigFormat::Toml => toml_splice::member_value(&raw, &plan.container, &plan.member),
            };
            // Cline changed the member between the gate and the lock: the
            // gate's verdict no longer describes the file. Retry-safe, so it
            // is the held-lock refusal (75), not a clobber.
            if settings_lock.is_some()
                && !force
                && on_disk.as_ref().map(|v| without_vendor_owned(v, owned_keys)) != plan.observed
            {
                tracing::warn!(
                    "'{}' in '{}' changed while grim waited for Cline's lock; left untouched — rerun the command",
                    plan.pointer,
                    plan.config_path.display()
                );
                return Err(target_io(
                    &plan.config_path,
                    std::io::Error::other(crate::lock::lock_error::LockError::new(
                        plan.config_path.clone(),
                        crate::lock::lock_error::LockErrorKind::Locked,
                    )),
                )
                .into());
            }
            // Carry the client's own keys over from the member on disk.
            let written = with_vendor_owned(&plan.value, on_disk.as_ref(), owned_keys);
            let spliced = match plan.format {
                McpConfigFormat::Json => json_splice::upsert_member(&raw, &plan.container, &plan.member, &written),
                McpConfigFormat::Toml => toml_splice::upsert_member(&raw, &plan.container, &plan.member, &written),
            };
            match spliced {
                Ok(Splice::Changed(text)) => {
                    if let Some(parent) = plan.config_path.parent()
                        && !parent.as_os_str().is_empty()
                    {
                        std::fs::create_dir_all(parent).map_err(|e| target_io(parent, e))?;
                    }
                    crate::store::atomic_write::atomic_write_through_symlink(&plan.config_path, text.as_bytes())
                        .map_err(|e| target_io(&plan.config_path, e))?;
                    changed += 1;
                }
                Ok(Splice::Unchanged) => {}
                Err(e) => return Err(target_io(&plan.config_path, e).into()),
            }

            let content_hash = entry_value_hash(&plan.value).map_err(|e| target_io(&plan.config_path, e))?;
            client_records.push(ClientOutput {
                client: plan.client.to_string(),
                target: plan.anchored,
                content_hash,
                support_dir: None,
                entry: Some(plan.pointer),
                adopted: plan.adopted,
                element: None,
            });
        }
        Ok(())
    })();
    if let Err(error) = write_result {
        record_partial_pass(state, artifact, kind, intent, recorded, client_records, roots);
        return Err(error);
    }

    // An empty `register_set` means every selected client is carried verbatim:
    // nothing was asked of a surface, so nothing failed.
    if client_records.is_empty() && !register_set.is_empty() {
        return Err(
            InstallError::without_reference(InstallErrorKind::MaterializeFailed(format!(
                "mcp server '{}' has no registrable MCP surface for any selected client",
                artifact.name
            )))
            .into(),
        );
    }
    // Only after both errors above: on either, the record keeps naming the
    // stale members, so they must still be in their files.
    let left_in_place = match remove_stale_entries(&artifact.name, &stale_removals, roots, force) {
        Ok(left) => left,
        Err(error) => {
            record_partial_pass(state, artifact, kind, intent, recorded, client_records, roots);
            return Err(error.into());
        }
    };
    abandoned.extend(left_in_place);

    // A registration spliced into a vendor config file under a root this
    // release relocated is unreachable by uninstall (which now resolves the
    // new root) — un-splice it from the old file before the record is
    // replaced. Entry outputs are the sharpest case: no file delete can
    // recover them, and `reap_moved_outputs` skips them by design.
    //
    // `client_records` — not `register_set`: a client can be skipped at four
    // points above (no MCP surface, unrepresentable descriptor, unanchorable
    // config path, malformed pointer), and one whose new entry was never
    // written must keep the old one, which is its only working registration.
    if let Some(rec) = &recorded {
        let registered: Vec<crate::install::client_target::ClientTarget> = client_records
            .iter()
            .filter_map(|out| out.client.parse().ok())
            .collect();
        // The preserved-files half is always empty here: every MCP output is
        // an `entry`, so a kept one comes back in the abandoned half only.
        let (_, stranded) = reap_relocated_roots(
            rec,
            roots,
            &relocated_vendor_roots_from_env(),
            &registered,
            ReapContext::Reinstalled,
            force,
        );
        abandoned.extend(stranded);
    }

    // Merge with the prior record (same-pin additive `--client` installs) —
    // identical semantics to the materialized path in `install_one`.
    let mut outputs = client_records;
    if let Some(rec) = &recorded {
        for out in &rec.outputs {
            if pin_changed && !preserved.iter().any(|c| out.client == c.as_str()) {
                continue;
            }
            if register_set.iter().any(|c| out.client == c.as_str()) {
                continue;
            }
            if out.target.anchor.root(roots).is_none() {
                continue;
            }
            outputs.push(out.clone());
        }
    }

    let output_count = outputs.len();
    state.record(InstallRecord {
        kind,
        name: artifact.name.clone(),
        source: tagless(&artifact.source),
        dev: intent.is_dev(),
        outputs,
    });

    Ok(if recorded.is_some() && !pin_changed && changed == 0 {
        // Every entry already held what this pin renders, so only the record
        // changed: `update` must not report `restored` for a file it never wrote.
        InstallOutcome::AlreadyInstalled
    } else if recorded.is_some() {
        InstallOutcome::Updated
    } else if adopted > 0 && adopted == output_count {
        // Every registration was adopted at an identical value — nothing
        // changed in any client config; only the record was rebuilt.
        InstallOutcome::AlreadyInstalled
    } else {
        InstallOutcome::Installed
    })
}

/// Splice each stale member out of the file grim recorded writing it to, and
/// return the members left in place.
///
/// The rebuilt record no longer names a stale member, so one grim leaves in
/// its file is warned about and returned for the report: an adopted member
/// without `force` (it was the user's before grim recorded it), and one the
/// user edited or grim cannot read, with or without `force`.
///
/// # Errors
///
/// A target I/O error when splicing a member out fails.
fn remove_stale_entries(
    name: &str,
    stale_removals: &[(crate::install::client_target::ClientTarget, ClientOutput)],
    roots: &AnchorRoots,
    force: bool,
) -> Result<Vec<super::uninstall::AbandonedEntry>, InstallError> {
    let mut abandoned = Vec::new();
    for (client, stale) in stale_removals {
        // Splice the stale member out of the file grim ACTUALLY wrote — the
        // recorded output's anchored target resolved through the containment
        // guard — never a `config_path` recomputed from the current
        // environment. A repointed vendor variable (e.g. $OPENCODE_CONFIG now
        // naming an unrelated external file) must not make grim edit a file it
        // never owned.
        let recorded_path = match stale.resolved_target(roots, Containment::Strict) {
            Ok(path) => path,
            Err(e) => {
                tracing::warn!(
                    "mcp server '{name}' is no longer representable for {client} at the new pin; its stale entry could not be located to remove (recorded target unresolvable: {e}) and is left in place"
                );
                continue;
            }
        };
        let Some(stale_pointer) = stale.entry.as_ref() else {
            continue;
        };
        let left_because = match stale.current_hash(ArtifactKind::Mcp, roots, Containment::Strict) {
            Ok(actual) if actual == stale.content_hash => (stale.adopted && !force)
                .then(|| "an adopted entry: grim never wrote it and no longer records it".to_owned()),
            // Already gone: nothing is left in the file to name.
            Err(AnchorError::Io { source, .. }) if source.kind() == std::io::ErrorKind::NotFound => continue,
            Ok(_) => Some("a locally-modified entry: grim no longer records it".to_owned()),
            Err(AnchorError::Io { source, .. }) => {
                Some(format!("an entry grim could not read ({source}) and no longer records"))
            }
            Err(e) => Some(format!("an entry grim could not read ({e}) and no longer records")),
        };
        if let Some(reason) = left_because {
            tracing::warn!(
                "mcp server '{name}' is no longer representable for {client} at the new pin; leaving '{stale_pointer}' in '{}', {reason} — remove it by hand if it is not wanted",
                recorded_path.display()
            );
            abandoned.push(super::uninstall::AbandonedEntry {
                path: recorded_path,
                pointer: stale_pointer.clone(),
                element: stale.element.clone(),
            });
            continue;
        }
        crate::install::uninstall::remove_entry(&recorded_path, stale_pointer, stale, roots)
            .map_err(|e| target_io(&recorded_path, e))?;
        tracing::warn!(
            "mcp server '{name}' is no longer representable for {client} at the new pin; removed its stale entry from '{}'",
            recorded_path.display()
        );
    }
    Ok(abandoned)
}

/// Locate the canonical entry of an extracted artifact tree.
///
/// The wire tar is keyed by the artifact's ORIGINAL name (`<name>/…` for a
/// skill, `<name>.md` for a rule/agent), while `name` here is the config
/// BINDING name — under a `--name` rebinding the two differ. Fast path:
/// the binding-keyed entry exists (no rename). Fallback: scan the staging
/// root for exactly one candidate of the kind's shape — a single top-level
/// directory (skill) or a single top-level `.md` file (rule/agent). Zero
/// or several candidates is a corrupt artifact.
///
/// # Errors
///
/// [`InstallErrorKind::MaterializeFailed`] when no unambiguous entry
/// exists; [`InstallErrorKind::TargetIo`] for a filesystem failure.
// The async siblings on this path return the same large error type without
// tripping `result_large_err` (their signature is a `Future`, which the
// lint does not inspect); this is a sync helper, so the suppression lives
// here rather than reshaping the shared error type — same precedent as
// `resolve::resolver::merge_bundle_members`.
#[allow(clippy::result_large_err)]
fn locate_canonical(
    materialized_root: &std::path::Path,
    kind: ArtifactKind,
    name: &str,
) -> Result<std::path::PathBuf, crate::error::Error> {
    let exact = match kind {
        // A hook payload is a directory tree, exactly like a skill (C-102).
        ArtifactKind::Skill | ArtifactKind::Hook => materialized_root.join(name),
        ArtifactKind::Rule | ArtifactKind::Agent => materialized_root.join(format!("{name}.md")),
        // Bundles expand into members at resolve time and never enter the
        // lock, so the installer never sees one.
        ArtifactKind::Bundle => unreachable!("bundles are never materialized; they expand into members"),
        // MCP installs diverge into config registration before this point.
        ArtifactKind::Mcp => unreachable!("mcp descriptors register into client configs, never materialize"),
        ArtifactKind::Settings => unreachable!("settings merge into client configs, never materialize"),
        ArtifactKind::Mod => materialized_root.join(name),
    };
    if exact.exists() {
        return Ok(exact);
    }

    let mut candidates: Vec<std::path::PathBuf> = Vec::new();
    for entry in std::fs::read_dir(materialized_root).map_err(|e| target_io(materialized_root, e))? {
        let path = entry.map_err(|e| target_io(materialized_root, e))?.path();
        let matches = match kind {
            ArtifactKind::Skill | ArtifactKind::Hook | ArtifactKind::Mod => path.is_dir(),
            ArtifactKind::Rule | ArtifactKind::Agent => {
                path.is_file() && path.extension() == Some(std::ffi::OsStr::new("md"))
            }
            ArtifactKind::Bundle | ArtifactKind::Mcp | ArtifactKind::Settings => false,
        };
        if matches {
            candidates.push(path);
        }
    }
    match candidates.as_slice() {
        [single] => Ok(single.clone()),
        _ => Err(
            InstallError::without_reference(InstallErrorKind::MaterializeFailed(format!(
                "artifact '{name}' ({kind}) did not produce the expected '{}' entry ({} candidate(s) found)",
                exact.display(),
                candidates.len()
            )))
            .into(),
        ),
    }
}

/// The final component of an install destination, which both the untracked
/// gate's preview and the stage-then-swap re-root under a temp dir.
///
/// # Errors
///
/// [`InstallErrorKind::MaterializeFailed`] when the destination has none.
/// Install destinations are always `<root>/…/<name[.md]>`, so that is a
/// `path_for` bug rather than anything a user can provoke.
pub(crate) fn dest_file_name(dest: &std::path::Path) -> Result<&std::ffi::OsStr, InstallError> {
    dest.file_name().ok_or_else(|| {
        InstallError::without_reference(InstallErrorKind::MaterializeFailed(format!(
            "install destination '{}' has no final path component",
            dest.display()
        )))
    })
}

/// Remove `path` whether it is a file or a directory.
fn remove_path(path: &std::path::Path) -> std::io::Result<()> {
    let meta = std::fs::symlink_metadata(path)?;
    if meta.is_dir() {
        std::fs::remove_dir_all(path)
    } else {
        super::uninstall::remove_file_or_link(path)
    }
}

/// fsync a freshly materialized file or directory tree so the rename that
/// publishes it is durable across a crash (Unix only — opening a directory
/// as a file is not portable).
fn fsync_tree(path: &std::path::Path) -> std::io::Result<()> {
    #[cfg(unix)]
    {
        let meta = std::fs::symlink_metadata(path)?;
        if meta.is_dir() {
            for entry in std::fs::read_dir(path)? {
                fsync_tree(&entry?.path())?;
            }
        }
        std::fs::File::open(path)?.sync_all()
    }
    #[cfg(not(unix))]
    {
        let _ = path;
        Ok(())
    }
}

pub(crate) fn target_io(path: &std::path::Path, source: std::io::Error) -> InstallError {
    InstallError::without_reference(InstallErrorKind::TargetIo {
        path: path.to_path_buf(),
        source,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use async_trait::async_trait;
    use std::path::Path;

    use crate::config::scope::ConfigScope;
    use crate::install::client_target::ClientTarget;
    use crate::install::expected_outputs::output_at_current_layout;
    use crate::install::install_state::ClientOutput;
    use crate::install::path_anchor::{AnchorRoots, AnchoredPath, PathAnchor};
    use crate::lock::grimoire_lock::LockMetadata;
    use crate::lock::lock_version::LockVersion;
    use crate::oci::access::Operation;
    use crate::oci::access::error::AccessError;
    use crate::oci::manifest::{Descriptor, OciManifest};
    use crate::oci::pinned_identifier::PinnedIdentifier;
    use crate::oci::{Algorithm, Digest};

    /// Build `AnchorRoots` rooted at `workspace` for tests.
    fn roots(workspace: &std::path::Path) -> AnchorRoots {
        AnchorRoots {
            workspace: workspace.to_path_buf(),
            grim_home: workspace.to_path_buf(),
            vendor_roots: Default::default(),
            opencode_skills: None,
            claude_user_dir: None,
            agents_skills: None,
        }
    }

    use super::super::materializer::DefaultMaterializer;

    // ── kilo_global_agent_token ───────────────────────────────────

    #[test]
    fn kilo_global_agent_token_fires_only_for_kilo_agent_global_with_a_token() {
        let body = "hi {env:HOME}";
        assert_eq!(
            kilo_global_agent_token(ClientTarget::Kilo, ArtifactKind::Agent, ConfigScope::Global, body),
            Some("{env:")
        );
        assert_eq!(
            kilo_global_agent_token(ClientTarget::Kilo, ArtifactKind::Agent, ConfigScope::Project, body),
            None,
            "project scope is untrusted upstream and never declined"
        );
        assert_eq!(
            kilo_global_agent_token(ClientTarget::Claude, ArtifactKind::Agent, ConfigScope::Global, body),
            None,
            "only Kilo expands this token"
        );
        assert_eq!(
            kilo_global_agent_token(ClientTarget::Kilo, ArtifactKind::Rule, ConfigScope::Global, body),
            None,
            "only agents carry a substituted body"
        );
        assert_eq!(
            kilo_global_agent_token(
                ClientTarget::Kilo,
                ArtifactKind::Agent,
                ConfigScope::Global,
                "plain body"
            ),
            None
        );
    }

    // ── persist_progress ───────────────────────────────────────────

    /// A mid-run save waits for a status commit's state lock instead of
    /// writing under it, and writes once the holder lets it go.
    #[test]
    fn a_mid_run_save_waits_for_the_state_lock_and_writes_once_released() {
        let dir = tempfile::tempdir().unwrap();
        let target = InstallTarget::new(dir.path(), ConfigScope::Project, vec![]);
        let path = InstallState::project_state_path(dir.path());
        InstallState::ensure_project_state_dir(dir.path()).unwrap();
        let state = InstallState::empty(&path);
        let held = crate::lock::advisory_lock::AdvisoryFileLock::try_acquire(&path).unwrap();
        let watched = path.clone();
        let release = std::thread::spawn(move || {
            std::thread::sleep(std::time::Duration::from_millis(300));
            let written_while_held = watched.exists();
            drop(held);
            written_while_held
        });

        let started = std::time::Instant::now();
        persist_progress(&state, &target);
        let waited = started.elapsed();

        assert!(!release.join().unwrap(), "a mid-run save wrote under a held state lock");
        assert!(waited >= std::time::Duration::from_millis(250), "{waited:?}");
        assert!(
            waited < std::time::Duration::from_secs(2),
            "took the lock on release: {waited:?}"
        );
        assert!(path.is_file());
    }

    // ── locate_canonical ───────────────────────────────────────────

    #[test]
    fn locate_canonical_prefers_binding_keyed_entry() {
        let tmp = tempfile::tempdir().unwrap();
        std::fs::create_dir_all(tmp.path().join("cr")).unwrap();
        std::fs::create_dir_all(tmp.path().join("other")).unwrap();
        let found = locate_canonical(tmp.path(), ArtifactKind::Skill, "cr").unwrap();
        assert_eq!(found, tmp.path().join("cr"));
    }

    #[test]
    fn locate_canonical_falls_back_to_single_dir_for_rebound_skill() {
        // The wire tar is keyed by the ORIGINAL name; a `--name` rebinding
        // must still find the tree.
        let tmp = tempfile::tempdir().unwrap();
        std::fs::create_dir_all(tmp.path().join("code-review")).unwrap();
        let found = locate_canonical(tmp.path(), ArtifactKind::Skill, "cr").unwrap();
        assert_eq!(found, tmp.path().join("code-review"));
    }

    #[test]
    fn locate_canonical_falls_back_to_single_md_for_rebound_rule() {
        // A multi-file rule stages `<stem>.md` plus a sibling dir — the
        // dir must not confuse the index lookup.
        let tmp = tempfile::tempdir().unwrap();
        std::fs::write(tmp.path().join("rust-style.md"), "# r\n").unwrap();
        std::fs::create_dir_all(tmp.path().join("rust-style")).unwrap();
        let found = locate_canonical(tmp.path(), ArtifactKind::Rule, "rs").unwrap();
        assert_eq!(found, tmp.path().join("rust-style.md"));
    }

    #[test]
    fn locate_canonical_rejects_ambiguous_and_empty_trees() {
        let tmp = tempfile::tempdir().unwrap();
        // Empty: no candidates.
        assert!(locate_canonical(tmp.path(), ArtifactKind::Skill, "cr").is_err());
        // Ambiguous: two top-level dirs, none binding-keyed.
        std::fs::create_dir_all(tmp.path().join("a")).unwrap();
        std::fs::create_dir_all(tmp.path().join("b")).unwrap();
        assert!(locate_canonical(tmp.path(), ArtifactKind::Skill, "cr").is_err());
    }

    /// A single-layer manifest whose layer digest = sha256(`blob`).
    fn manifest_for(blob: &[u8]) -> OciManifest {
        OciManifest {
            media_type: Some("application/vnd.oci.image.manifest.v1+json".to_string()),
            artifact_type: Some("application/vnd.grimoire.skill.v1".to_string()),
            // OCI empty config — the actual wire shape since
            // `adr_oci_empty_config_compat.md` (kind resolves via artifactType).
            config_media_type: Some("application/vnd.oci.empty.v1+json".to_string()),
            layers: vec![Descriptor {
                digest: Algorithm::Sha256.hash(blob),
                media_type: "application/vnd.grimoire.artifact.layer.v1.tar".to_string(),
                size: blob.len() as u64,
                annotations: None,
            }],
            annotations: std::collections::BTreeMap::new(),
        }
    }

    /// Mock that serves one manifest + its layer blob.
    struct BlobMock {
        blob: Vec<u8>,
    }

    #[async_trait]
    impl OciAccess for BlobMock {
        async fn resolve_digest(&self, _id: &Identifier, _op: Operation) -> Result<Option<Digest>, AccessError> {
            Ok(None)
        }
        async fn fetch_manifest(&self, _id: &PinnedIdentifier) -> Result<Option<OciManifest>, AccessError> {
            Ok(Some(manifest_for(&self.blob)))
        }
        async fn fetch_blob(
            &self,
            _repo: &Identifier,
            _digest: &Digest,
            _max_bytes: u64,
        ) -> Result<Option<Vec<u8>>, AccessError> {
            Ok(Some(self.blob.clone()))
        }
        async fn list_tags(&self, _id: &Identifier) -> Result<Option<Vec<String>>, AccessError> {
            Ok(None)
        }
        async fn list_catalog(&self, _registry: &str) -> Result<crate::oci::access::CatalogListing, AccessError> {
            Ok(Vec::new().into())
        }
        async fn push_blob(&self, _repo: &Identifier, bytes: &[u8]) -> Result<Digest, AccessError> {
            Ok(Algorithm::Sha256.hash(bytes))
        }
        async fn push_manifest(&self, _repo: &Identifier, _m: &OciManifest) -> Result<Digest, AccessError> {
            Ok(Algorithm::Sha256.hash(b"m"))
        }
        async fn put_tag(&self, _repo: &Identifier, _t: &str, _d: &Digest) -> Result<(), AccessError> {
            Ok(())
        }
    }

    /// Mock that serves a manifest but no layer blob.
    struct MissingMock {
        blob: Vec<u8>,
    }

    #[async_trait]
    impl OciAccess for MissingMock {
        async fn resolve_digest(&self, _id: &Identifier, _op: Operation) -> Result<Option<Digest>, AccessError> {
            Ok(None)
        }
        async fn fetch_manifest(&self, _id: &PinnedIdentifier) -> Result<Option<OciManifest>, AccessError> {
            Ok(Some(manifest_for(&self.blob)))
        }
        async fn fetch_blob(
            &self,
            _repo: &Identifier,
            _digest: &Digest,
            _max_bytes: u64,
        ) -> Result<Option<Vec<u8>>, AccessError> {
            Ok(None)
        }
        async fn list_tags(&self, _id: &Identifier) -> Result<Option<Vec<String>>, AccessError> {
            Ok(None)
        }
        async fn list_catalog(&self, _registry: &str) -> Result<crate::oci::access::CatalogListing, AccessError> {
            Ok(Vec::new().into())
        }
        async fn push_blob(&self, _repo: &Identifier, bytes: &[u8]) -> Result<Digest, AccessError> {
            Ok(Algorithm::Sha256.hash(bytes))
        }
        async fn push_manifest(&self, _repo: &Identifier, _m: &OciManifest) -> Result<Digest, AccessError> {
            Ok(Algorithm::Sha256.hash(b"m"))
        }
        async fn put_tag(&self, _repo: &Identifier, _t: &str, _d: &Digest) -> Result<(), AccessError> {
            Ok(())
        }
    }

    /// Mock whose manifest's layer digest does not match the served blob
    /// bytes (corrupt-registry simulation).
    struct WrongBlobMock {
        manifest_blob: Vec<u8>,
        served_blob: Vec<u8>,
    }

    #[async_trait]
    impl OciAccess for WrongBlobMock {
        async fn resolve_digest(&self, _id: &Identifier, _op: Operation) -> Result<Option<Digest>, AccessError> {
            Ok(None)
        }
        async fn fetch_manifest(&self, _id: &PinnedIdentifier) -> Result<Option<OciManifest>, AccessError> {
            Ok(Some(manifest_for(&self.manifest_blob)))
        }
        async fn fetch_blob(
            &self,
            _repo: &Identifier,
            _digest: &Digest,
            _max_bytes: u64,
        ) -> Result<Option<Vec<u8>>, AccessError> {
            Ok(Some(self.served_blob.clone()))
        }
        async fn list_tags(&self, _id: &Identifier) -> Result<Option<Vec<String>>, AccessError> {
            Ok(None)
        }
        async fn list_catalog(&self, _registry: &str) -> Result<crate::oci::access::CatalogListing, AccessError> {
            Ok(Vec::new().into())
        }
        async fn push_blob(&self, _repo: &Identifier, bytes: &[u8]) -> Result<Digest, AccessError> {
            Ok(Algorithm::Sha256.hash(bytes))
        }
        async fn push_manifest(&self, _repo: &Identifier, _m: &OciManifest) -> Result<Digest, AccessError> {
            Ok(Algorithm::Sha256.hash(b"m"))
        }
        async fn put_tag(&self, _repo: &Identifier, _t: &str, _d: &Digest) -> Result<(), AccessError> {
            Ok(())
        }
    }

    /// Mock whose manifest declares an oversized layer descriptor while
    /// serving a small blob. The pre-download policy gate must reject on the
    /// descriptor size alone, before any bytes transfer — proving a hostile
    /// declared size cannot become the `fetch_blob` memory cap (CWE-770).
    struct OversizeDescriptorMock {
        blob: Vec<u8>,
        declared_size: u64,
    }

    #[async_trait]
    impl OciAccess for OversizeDescriptorMock {
        async fn resolve_digest(&self, _id: &Identifier, _op: Operation) -> Result<Option<Digest>, AccessError> {
            Ok(None)
        }
        async fn fetch_manifest(&self, _id: &PinnedIdentifier) -> Result<Option<OciManifest>, AccessError> {
            let mut manifest = manifest_for(&self.blob);
            manifest.layers[0].size = self.declared_size;
            Ok(Some(manifest))
        }
        async fn fetch_blob(
            &self,
            _repo: &Identifier,
            _digest: &Digest,
            _max_bytes: u64,
        ) -> Result<Option<Vec<u8>>, AccessError> {
            Ok(Some(self.blob.clone()))
        }
        async fn list_tags(&self, _id: &Identifier) -> Result<Option<Vec<String>>, AccessError> {
            Ok(None)
        }
        async fn list_catalog(&self, _registry: &str) -> Result<crate::oci::access::CatalogListing, AccessError> {
            Ok(Vec::new().into())
        }
        async fn push_blob(&self, _repo: &Identifier, bytes: &[u8]) -> Result<Digest, AccessError> {
            Ok(Algorithm::Sha256.hash(bytes))
        }
        async fn push_manifest(&self, _repo: &Identifier, _m: &OciManifest) -> Result<Digest, AccessError> {
            Ok(Algorithm::Sha256.hash(b"m"))
        }
        async fn put_tag(&self, _repo: &Identifier, _t: &str, _d: &Digest) -> Result<(), AccessError> {
            Ok(())
        }
    }

    fn rule_tar(name: &str, body: &[u8]) -> Vec<u8> {
        let mut b = tar::Builder::new(Vec::new());
        let mut h = tar::Header::new_gnu();
        h.set_size(body.len() as u64);
        h.set_mode(0o644);
        h.set_cksum();
        b.append_data(&mut h, format!("{name}.md"), body).unwrap();
        b.into_inner().unwrap()
    }

    /// A multi-file rule tar: the index `<name>.md` plus `<name>/<rel>`
    /// support entries.
    fn multi_rule_tar(name: &str, index: &[u8], support: &[(&str, &[u8])]) -> Vec<u8> {
        let mut b = tar::Builder::new(Vec::new());
        let mut push = |path: String, body: &[u8]| {
            let mut h = tar::Header::new_gnu();
            h.set_size(body.len() as u64);
            h.set_mode(0o644);
            h.set_cksum();
            b.append_data(&mut h, path, body).unwrap();
        };
        push(format!("{name}.md"), index);
        for (rel, body) in support {
            push(format!("{name}/{rel}"), body);
        }
        b.into_inner().unwrap()
    }

    /// Shared `LockMetadata` for the lock-builder helpers — every field is a
    /// fixed test constant that never varies between `lock_of`/`lock_of_mcp`.
    fn test_lock_metadata() -> LockMetadata {
        LockMetadata {
            lock_version: LockVersion::V1,
            declaration_hash_version: 1,
            declaration_hash: format!("sha256:{}", "d".repeat(64)),
            generated_by: "grim 0.1.0".to_string(),
            generated_at: "2026-01-01T00:00:00Z".to_string(),
        }
    }

    /// Build a locked artifact of `kind` whose pin digest = sha256(`blob`); a
    /// distinct blob therefore yields a distinct pin (drives `pin_changed`).
    fn locked_of(name: &str, blob: &[u8], kind: ArtifactKind) -> LockedArtifact {
        let digest = Algorithm::Sha256.hash(blob);
        let id = Identifier::new_registry(name, "localhost:5000").clone_with_digest(digest);
        LockedArtifact::direct(name.to_string(), kind, PinnedIdentifier::try_from(id).unwrap())
    }

    fn locked_rule(name: &str, blob: &[u8]) -> LockedArtifact {
        locked_of(name, blob, ArtifactKind::Rule)
    }

    fn lock_of(rules: Vec<LockedArtifact>) -> GrimoireLock {
        GrimoireLock {
            metadata: test_lock_metadata(),
            skills: vec![],
            rules,
            agents: vec![],
            mcp: vec![],
            hooks: Vec::new(),
            settings: Vec::new(),
            bundles: vec![],
            mods: Vec::new(),
        }
    }

    fn locked_mcp(name: &str, blob: &[u8]) -> LockedArtifact {
        locked_of(name, blob, ArtifactKind::Mcp)
    }

    fn lock_of_mcp(mcp: Vec<LockedArtifact>) -> GrimoireLock {
        GrimoireLock {
            metadata: test_lock_metadata(),
            skills: vec![],
            rules: vec![],
            agents: vec![],
            mcp,
            hooks: Vec::new(),
            settings: Vec::new(),
            bundles: vec![],
            mods: Vec::new(),
        }
    }

    /// A skill tar keyed by the canonical `<name>/SKILL.md` layout.
    fn skill_tar(name: &str, doc: &[u8]) -> Vec<u8> {
        let mut b = tar::Builder::new(Vec::new());
        let mut h = tar::Header::new_gnu();
        h.set_size(doc.len() as u64);
        h.set_mode(0o644);
        h.set_cksum();
        b.append_data(&mut h, format!("{name}/SKILL.md"), doc).unwrap();
        b.into_inner().unwrap()
    }

    fn locked_skill(name: &str, blob: &[u8]) -> LockedArtifact {
        locked_of(name, blob, ArtifactKind::Skill)
    }

    fn lock_of_skills(skills: Vec<LockedArtifact>) -> GrimoireLock {
        GrimoireLock {
            metadata: test_lock_metadata(),
            skills,
            rules: vec![],
            agents: vec![],
            mcp: vec![],
            hooks: Vec::new(),
            settings: Vec::new(),
            bundles: vec![],
            mods: Vec::new(),
        }
    }

    fn arc(m: impl OciAccess + 'static) -> Arc<dyn OciAccess> {
        Arc::new(m)
    }

    #[tokio::test]
    async fn fresh_install_then_already_installed_noop() {
        let dir = tempfile::tempdir().unwrap();
        let blob = rule_tar("rust-style", b"# rust\n");
        let lock = lock_of(vec![locked_rule("rust-style", &blob)]);
        let access = arc(BlobMock { blob: blob.clone() });
        let target = InstallTarget::new(dir.path(), crate::config::scope::ConfigScope::Project, vec![]);
        let mut state = InstallState::load(&dir.path().join("state.json")).unwrap();
        let m = DefaultMaterializer;
        let roots = roots(dir.path());

        let r1 = install_all(
            &lock,
            &access,
            &m,
            &target,
            &mut state,
            &roots,
            std::path::Path::new("."),
            false,
        )
        .await;
        assert_eq!(r1.len(), 1);
        assert_eq!(*r1[0].result.as_ref().unwrap(), InstallOutcome::Installed);
        assert!(dir.path().join(".claude/rules/rust-style.md").is_file());

        // F05: portability contract — the saved record's target must be an
        // AnchoredPath, never an absolute PathBuf. Pins the serialization contract.
        let rec = state.get(crate::oci::ArtifactKind::Rule, "rust-style").unwrap();
        assert_eq!(
            rec.outputs[0].target,
            AnchoredPath {
                anchor: PathAnchor::Workspace,
                relative: ".claude/rules/rust-style.md".to_string(),
            },
            "saved target must be Workspace-anchored relative path, never absolute"
        );

        // Second pass with same lock + intact content ⇒ no-op.
        let r2 = install_all(
            &lock,
            &access,
            &m,
            &target,
            &mut state,
            &roots,
            std::path::Path::new("."),
            false,
        )
        .await;
        assert_eq!(*r2[0].result.as_ref().unwrap(), InstallOutcome::AlreadyInstalled);
    }

    /// Issue #90, second half: the anchor classification is a *pre*-write
    /// gate. A name that slipped past parse-time validation (here built in
    /// memory, bypassing the lock loader) must be refused before anything is
    /// written, never classified after the file already landed outside.
    #[tokio::test]
    async fn an_unanchorable_destination_is_refused_before_anything_is_written() {
        let dir = tempfile::tempdir().unwrap();
        let workspace = dir.path().join("proj");
        std::fs::create_dir_all(&workspace).unwrap();
        let blob = skill_tar("harmless", b"# harmless\n");
        let lock = lock_of_skills(vec![locked_skill("../../../escaped", &blob)]);
        let access = arc(BlobMock { blob: blob.clone() });
        let target = InstallTarget::new(&workspace, crate::config::scope::ConfigScope::Project, vec![]);
        let mut state = InstallState::load(&workspace.join("state.json")).unwrap();
        let roots = roots(&workspace);

        let r = install_all(
            &lock,
            &access,
            &DefaultMaterializer,
            &target,
            &mut state,
            &roots,
            std::path::Path::new("."),
            false,
        )
        .await;
        assert!(
            r[0].result.is_err(),
            "an escaping destination must fail: {:?}",
            r[0].result
        );
        assert!(
            !dir.path().join("escaped").exists(),
            "nothing may be written outside the workspace"
        );
    }

    #[tokio::test]
    async fn shared_pool_skill_dedups_to_one_dest_and_self_heals() {
        // The shared-pool vendors resolve a skill
        // to ONE `.agents/skills/<name>` dir (D1b dedup). A fresh install
        // records one output per client, all pinning that single path with the
        // SAME footprint hash — the several-outputs-one-path shape the prune
        // refcount guard relies on. A second install re-hashes that dir and
        // short-circuits to AlreadyInstalled (self-heal — re-materialize is
        // idempotent, Principle 9).
        let dir = tempfile::tempdir().unwrap();
        let blob = skill_tar("s", b"---\nname: s\ndescription: d\n---\n# body\n");
        let lock = lock_of_skills(vec![locked_skill("s", &blob)]);
        let access = arc(BlobMock { blob: blob.clone() });
        let clients = vec![
            ClientTarget::Codex,
            ClientTarget::Gemini,
            ClientTarget::Zed,
            ClientTarget::Amp,
        ];
        let target = InstallTarget::new(dir.path(), ConfigScope::Project, clients);
        let mut state = InstallState::load(&dir.path().join("state.json")).unwrap();
        let m = DefaultMaterializer;
        let roots = roots(dir.path());

        let r1 = install_all(&lock, &access, &m, &target, &mut state, &roots, Path::new("."), false).await;
        assert_eq!(*r1[0].result.as_ref().unwrap(), InstallOutcome::Installed);
        assert!(
            dir.path().join(".agents/skills/s/SKILL.md").is_file(),
            "the shared pool dir is materialized"
        );

        // One output per pool client, all resolving to the ONE shared path
        // with the SAME footprint hash — the shared-pool refcount shape.
        let rec = state.get(ArtifactKind::Skill, "s").unwrap();
        assert_eq!(rec.outputs.len(), 4, "one output per pool client");
        let want = AnchoredPath {
            anchor: PathAnchor::Workspace,
            relative: ".agents/skills/s".to_string(),
        };
        assert!(
            rec.outputs.iter().all(|o| o.target == want),
            "every output pins the shared `.agents/skills/s` dir: {:?}",
            rec.outputs
        );
        let h0 = &rec.outputs[0].content_hash;
        assert!(
            rec.outputs.iter().all(|o| &o.content_hash == h0),
            "every output carries the same shared footprint hash"
        );

        // Second install over the intact shared dir ⇒ self-heal to unchanged.
        let r2 = install_all(&lock, &access, &m, &target, &mut state, &roots, Path::new("."), false).await;
        assert_eq!(
            *r2[0].result.as_ref().unwrap(),
            InstallOutcome::AlreadyInstalled,
            "a second install of the same pool skill self-heals to unchanged"
        );
    }

    #[tokio::test]
    async fn modified_file_refused_then_forced() {
        let dir = tempfile::tempdir().unwrap();
        let blob = rule_tar("rust-style", b"# rust\n");
        let lock = lock_of(vec![locked_rule("rust-style", &blob)]);
        let access = arc(BlobMock { blob: blob.clone() });
        let target = InstallTarget::new(dir.path(), crate::config::scope::ConfigScope::Project, vec![]);
        let mut state = InstallState::load(&dir.path().join("state.json")).unwrap();
        let m = DefaultMaterializer;
        let roots = roots(dir.path());

        install_all(
            &lock,
            &access,
            &m,
            &target,
            &mut state,
            &roots,
            std::path::Path::new("."),
            false,
        )
        .await;
        // Tamper with the installed file.
        let installed = dir.path().join(".claude/rules/rust-style.md");
        std::fs::write(&installed, b"hand edited\n").unwrap();

        let refused = install_all(
            &lock,
            &access,
            &m,
            &target,
            &mut state,
            &roots,
            std::path::Path::new("."),
            false,
        )
        .await;
        assert!(matches!(
            refused[0].result.as_ref().unwrap(),
            InstallOutcome::Refused { .. }
        ));
        assert_eq!(std::fs::read(&installed).unwrap(), b"hand edited\n");

        let forced = install_all(
            &lock,
            &access,
            &m,
            &target,
            &mut state,
            &roots,
            std::path::Path::new("."),
            true,
        )
        .await;
        assert_eq!(*forced[0].result.as_ref().unwrap(), InstallOutcome::Updated);
        assert_eq!(std::fs::read(&installed).unwrap(), b"# rust\n");
    }

    #[tokio::test]
    async fn changed_pin_reinstalls_as_updated() {
        let dir = tempfile::tempdir().unwrap();
        let blob_v1 = rule_tar("rust-style", b"v1\n");
        let lock_v1 = lock_of(vec![locked_rule("rust-style", &blob_v1)]);
        let target = InstallTarget::new(dir.path(), crate::config::scope::ConfigScope::Project, vec![]);
        let mut state = InstallState::load(&dir.path().join("state.json")).unwrap();
        let m = DefaultMaterializer;
        let roots = roots(dir.path());

        install_all(
            &lock_v1,
            &arc(BlobMock { blob: blob_v1 }),
            &m,
            &target,
            &mut state,
            &roots,
            std::path::Path::new("."),
            false,
        )
        .await;

        let blob_v2 = rule_tar("rust-style", b"v2\n");
        let lock_v2 = lock_of(vec![locked_rule("rust-style", &blob_v2)]);
        let r = install_all(
            &lock_v2,
            &arc(BlobMock { blob: blob_v2 }),
            &m,
            &target,
            &mut state,
            &roots,
            std::path::Path::new("."),
            false,
        )
        .await;
        assert_eq!(*r[0].result.as_ref().unwrap(), InstallOutcome::Updated);
        assert_eq!(
            std::fs::read(dir.path().join(".claude/rules/rust-style.md")).unwrap(),
            b"v2\n"
        );

        // F05: portability contract — after an update the record's target must
        // still be an AnchoredPath, not an absolute PathBuf.
        let rec = state.get(crate::oci::ArtifactKind::Rule, "rust-style").unwrap();
        assert_eq!(
            rec.outputs[0].target,
            AnchoredPath {
                anchor: PathAnchor::Workspace,
                relative: ".claude/rules/rust-style.md".to_string(),
            },
            "updated record target must be Workspace-anchored relative path, never absolute"
        );
    }

    #[tokio::test]
    async fn missing_blob_is_blob_missing_error() {
        let dir = tempfile::tempdir().unwrap();
        let blob = rule_tar("rust-style", b"# rust\n");
        let lock = lock_of(vec![locked_rule("rust-style", &blob)]);
        let target = InstallTarget::new(dir.path(), crate::config::scope::ConfigScope::Project, vec![]);
        let mut state = InstallState::load(&dir.path().join("state.json")).unwrap();
        let m = DefaultMaterializer;
        let roots = roots(dir.path());

        let r = install_all(
            &lock,
            &arc(MissingMock { blob: blob.clone() }),
            &m,
            &target,
            &mut state,
            &roots,
            std::path::Path::new("."),
            false,
        )
        .await;
        let err = r[0].result.as_ref().expect_err("missing blob must error");
        assert!(matches!(
            err,
            crate::error::Error::Install(ie) if matches!(ie.kind, InstallErrorKind::BlobMissing)
        ));
    }

    #[tokio::test]
    async fn blob_digest_mismatch_is_rejected() {
        let dir = tempfile::tempdir().unwrap();
        let blob = rule_tar("rust-style", b"# rust\n");
        let lock = lock_of(vec![locked_rule("rust-style", &blob)]);
        // The manifest advertises the layer digest of `blob`, but the
        // registry serves `tampered` bytes — a corrupt-registry scenario.
        let wrong = rule_tar("rust-style", b"tampered\n");
        let target = InstallTarget::new(dir.path(), crate::config::scope::ConfigScope::Project, vec![]);
        let mut state = InstallState::load(&dir.path().join("state.json")).unwrap();
        let m = DefaultMaterializer;

        let mock = WrongBlobMock {
            manifest_blob: blob.clone(),
            served_blob: wrong,
        };
        let roots = roots(dir.path());
        let r = install_all(
            &lock,
            &arc(mock),
            &m,
            &target,
            &mut state,
            &roots,
            std::path::Path::new("."),
            false,
        )
        .await;
        let err = r[0].result.as_ref().expect_err("digest mismatch must error");
        assert!(matches!(
            err,
            crate::error::Error::Install(ie) if matches!(ie.kind, InstallErrorKind::BlobDigestMismatch { .. })
        ));
    }

    #[tokio::test]
    async fn oversize_declared_layer_is_rejected_before_download() {
        // CWE-770: a manifest declaring a layer larger than the install
        // policy cap must be pre-rejected on the descriptor alone — the
        // declared size never becomes the `fetch_blob` memory cap, so no
        // OOM. Mirrors the resolver's
        // `fetch_bundle_members_rejects_oversize_layer_by_descriptor_size`.
        let dir = tempfile::tempdir().unwrap();
        let blob = rule_tar("rust-style", b"# rust\n");
        let lock = lock_of(vec![locked_rule("rust-style", &blob)]);
        let mock = OversizeDescriptorMock {
            blob: blob.clone(),
            declared_size: INSTALL_LAYER_SIZE_LIMIT + 1,
        };
        let target = InstallTarget::new(dir.path(), crate::config::scope::ConfigScope::Project, vec![]);
        let mut state = InstallState::load(&dir.path().join("state.json")).unwrap();
        let m = DefaultMaterializer;
        let roots = roots(dir.path());

        let r = install_all(
            &lock,
            &arc(mock),
            &m,
            &target,
            &mut state,
            &roots,
            std::path::Path::new("."),
            false,
        )
        .await;
        let err = r[0].result.as_ref().expect_err("oversize declared layer must error");
        assert!(
            matches!(
                err,
                crate::error::Error::Install(ie)
                    if matches!(
                        ie.kind,
                        InstallErrorKind::OversizeLayer { limit, actual }
                            if limit == INSTALL_LAYER_SIZE_LIMIT && actual == INSTALL_LAYER_SIZE_LIMIT + 1
                    )
            ),
            "expected OversizeLayer, got {err:?}"
        );
    }

    /// A settings layer takes its own cap, not the generous install ceiling,
    /// so a hostile declared size is refused before any download.
    #[tokio::test]
    async fn oversize_settings_layer_is_rejected_at_the_settings_cap() {
        use crate::oci::settings::SETTINGS_LAYER_SIZE_LIMIT;
        let blob = b"{}\n".to_vec();
        let artifact = locked_rule("team-defaults", &blob);
        let mock = OversizeDescriptorMock {
            blob,
            declared_size: SETTINGS_LAYER_SIZE_LIMIT + 1,
        };

        let err = fetch_verified_layer(&artifact, ArtifactKind::Settings, &arc(mock))
            .await
            .expect_err("oversize declared layer must error");
        assert!(
            matches!(
                &err,
                crate::error::Error::Install(ie)
                    if matches!(
                        ie.kind,
                        InstallErrorKind::OversizeLayer { limit, actual }
                            if limit == SETTINGS_LAYER_SIZE_LIMIT && actual == SETTINGS_LAYER_SIZE_LIMIT + 1
                    )
            ),
            "expected OversizeLayer, got {err:?}"
        );
    }

    #[tokio::test]
    async fn multi_file_rule_installs_noop_then_support_drift_refused_then_forced() {
        let dir = tempfile::tempdir().unwrap();
        let blob = multi_rule_tar("my-rule", b"# index\n", &[("examples.md", b"# ex\n")]);
        let lock = lock_of(vec![locked_rule("my-rule", &blob)]);
        let access = arc(BlobMock { blob: blob.clone() });
        let target = InstallTarget::new(dir.path(), crate::config::scope::ConfigScope::Project, vec![]);
        let mut state = InstallState::load(&dir.path().join("state.json")).unwrap();
        let m = DefaultMaterializer;
        let roots = roots(dir.path());

        // Fresh install lands the index and the support file beside it.
        let r1 = install_all(
            &lock,
            &access,
            &m,
            &target,
            &mut state,
            &roots,
            std::path::Path::new("."),
            false,
        )
        .await;
        assert_eq!(*r1[0].result.as_ref().unwrap(), InstallOutcome::Installed);
        let index = dir.path().join(".claude/rules/my-rule.md");
        let support = dir.path().join(".claude/rules/my-rule/examples.md");
        assert!(index.is_file());
        assert!(support.is_file());

        // Intact footprint ⇒ no-op.
        let r2 = install_all(
            &lock,
            &access,
            &m,
            &target,
            &mut state,
            &roots,
            std::path::Path::new("."),
            false,
        )
        .await;
        assert_eq!(*r2[0].result.as_ref().unwrap(), InstallOutcome::AlreadyInstalled);

        // Editing a *support* file (not the index) is detected as drift.
        std::fs::write(&support, b"hand edited\n").unwrap();
        let refused = install_all(
            &lock,
            &access,
            &m,
            &target,
            &mut state,
            &roots,
            std::path::Path::new("."),
            false,
        )
        .await;
        assert!(matches!(
            refused[0].result.as_ref().unwrap(),
            InstallOutcome::Refused { .. }
        ));
        assert_eq!(std::fs::read(&support).unwrap(), b"hand edited\n");

        // Forcing restores the canonical support content.
        let forced = install_all(
            &lock,
            &access,
            &m,
            &target,
            &mut state,
            &roots,
            std::path::Path::new("."),
            true,
        )
        .await;
        assert_eq!(*forced[0].result.as_ref().unwrap(), InstallOutcome::Updated);
        assert_eq!(std::fs::read(&support).unwrap(), b"# ex\n");
    }

    #[tokio::test]
    async fn support_dir_rule_warns_once_across_clients() {
        let dir = tempfile::tempdir().unwrap();
        let blob = multi_rule_tar("my-rule", b"# index\n", &[("examples.md", b"# ex\n")]);
        let lock = lock_of(vec![locked_rule("my-rule", &blob)]);
        let access = arc(BlobMock { blob });
        let target = InstallTarget::new(
            dir.path(),
            ConfigScope::Project,
            vec![ClientTarget::Claude, ClientTarget::Cursor],
        );
        let mut state = InstallState::load(&dir.path().join("state.json")).unwrap();
        let roots = roots(dir.path());
        let warnings = WarnSink::default();
        let capture = warnings.install();
        let run = install_all(
            &lock,
            &access,
            &DefaultMaterializer,
            &target,
            &mut state,
            &roots,
            Path::new("."),
            false,
        )
        .await;
        drop(capture);
        assert!(run[0].result.is_ok(), "{:?}", run[0].result);
        let text = warnings.text();
        assert_eq!(text.matches("ships a support directory").count(), 1, "{text}");
        assert!(text.contains("localhost:5000/my-rule"), "{text}");
    }

    #[tokio::test]
    async fn single_file_rule_does_not_warn_about_support_dir() {
        let dir = tempfile::tempdir().unwrap();
        let blob = multi_rule_tar("my-rule", b"# index\n", &[]);
        let lock = lock_of(vec![locked_rule("my-rule", &blob)]);
        let access = arc(BlobMock { blob });
        let target = InstallTarget::new(dir.path(), ConfigScope::Project, vec![ClientTarget::Claude]);
        let mut state = InstallState::load(&dir.path().join("state.json")).unwrap();
        let roots = roots(dir.path());
        let warnings = WarnSink::default();
        let capture = warnings.install();
        install_all(
            &lock,
            &access,
            &DefaultMaterializer,
            &target,
            &mut state,
            &roots,
            Path::new("."),
            false,
        )
        .await;
        drop(capture);
        assert!(!warnings.text().contains("support directory"), "{}", warnings.text());
    }

    #[tokio::test]
    async fn an_interrupted_force_install_leaves_the_rule_footprint_intact() {
        // C-009 / S-007. The force path removes the old output BEFORE the new
        // one is written — `:791-793` for the index, `:799-803` for the support
        // dir — so a failure in that window loses both.
        //
        // Injection: no fault-injection harness exists, and adding a
        // production seam here would BE the fix. Instead the second install
        // ships a rule whose canonical index carries a tab-indented YAML
        // block, so `materialize_rule`'s `RuleFrontmatter::parse_doc`
        // (`client_target.rs:439`) fails at the YAML scanner — after both
        // `remove_path` calls, before a single destination byte is written.
        // `--force` is what makes the window reachable: it skips the untracked
        // gate's preview materialize (`:686`), which would otherwise have
        // surfaced the same failure BEFORE the removes.
        let dir = tempfile::tempdir().unwrap();
        let good = multi_rule_tar("my-rule", b"# index\n", &[("examples.md", b"# ex\n")]);
        let target = InstallTarget::new(dir.path(), ConfigScope::Project, vec![ClientTarget::Claude]);
        let mut state = InstallState::load(&dir.path().join("state.json")).unwrap();
        let m = DefaultMaterializer;
        let roots = roots(dir.path());

        let lock = lock_of(vec![locked_rule("my-rule", &good)]);
        let access = arc(BlobMock { blob: good.clone() });
        let r1 = install_all(&lock, &access, &m, &target, &mut state, &roots, Path::new("."), false).await;
        assert_eq!(*r1[0].result.as_ref().unwrap(), InstallOutcome::Installed);
        let index = dir.path().join(".claude/rules/my-rule.md");
        let support = dir.path().join(".claude/rules/my-rule/examples.md");
        assert_eq!(std::fs::read(&index).unwrap(), b"# index\n");
        assert_eq!(std::fs::read(&support).unwrap(), b"# ex\n");

        // A distinct blob ⇒ a distinct pin, so the integrity gate falls
        // through to a real re-materialize instead of `AlreadyInstalled`.
        let broken = multi_rule_tar(
            "my-rule",
            b"---\npaths:\n\t- \"**/*.rs\"\n---\n# index v2\n",
            &[("examples.md", b"# ex v2\n")],
        );
        let lock2 = lock_of(vec![locked_rule("my-rule", &broken)]);
        let access2 = arc(BlobMock { blob: broken.clone() });
        let forced = install_all(&lock2, &access2, &m, &target, &mut state, &roots, Path::new("."), true).await;
        assert!(
            forced[0].result.is_err(),
            "the unparseable index must fail materialize, or this test proves nothing: {:?}",
            forced[0].result
        );

        // C-009: the destination holds the OLD content or the NEW one, never
        // nothing. The new bytes are unreachable here — rendering them is what
        // failed — so "intact" means the old ones survived.
        assert_eq!(
            std::fs::read(&index).ok().as_deref(),
            Some(b"# index\n".as_slice()),
            "S-007: the rule index must still hold its old content after an interrupted force install \
             (installer.rs:791-793)"
        );
        assert_eq!(
            std::fs::read(&support).ok().as_deref(),
            Some(b"# ex\n".as_slice()),
            "S-007: the support dir must still hold its old content after an interrupted force install \
             (installer.rs:799-803)"
        );
    }

    #[tokio::test]
    async fn an_interrupted_force_install_leaves_no_partial_skill_tree() {
        // C-009 / S-007's *partial* half, which the rule test above cannot
        // reach: `materialize_skill` copies the whole tree FIRST
        // (`client_target.rs:383`) and only then renders `SKILL.md`. A vendor
        // render error therefore fails with the destination already replaced
        // by a half-installed tree — canonical bytes where the rendered index
        // belongs, plus a file the old version never had.
        //
        // Injection: `claude.disable-model-invocation` is a known Bool field
        // (`vendor_claude.rs:31`), so a non-boolean literal is a hard
        // `RenderError::InvalidValue` (`render.rs:176`). Data only — no
        // production seam invented.
        let dir = tempfile::tempdir().unwrap();
        let v1 = skill_tar("s", b"---\nname: s\ndescription: d\n---\n# v1\n");
        let target = InstallTarget::new(dir.path(), ConfigScope::Project, vec![ClientTarget::Claude]);
        let mut state = InstallState::load(&dir.path().join("state.json")).unwrap();
        let m = DefaultMaterializer;
        let roots = roots(dir.path());

        let lock = lock_of_skills(vec![locked_skill("s", &v1)]);
        let access = arc(BlobMock { blob: v1.clone() });
        let r1 = install_all(&lock, &access, &m, &target, &mut state, &roots, Path::new("."), false).await;
        assert_eq!(*r1[0].result.as_ref().unwrap(), InstallOutcome::Installed);
        let doc = dir.path().join(".claude/skills/s/SKILL.md");
        let stray = dir.path().join(".claude/skills/s/extra.md");
        assert_eq!(
            std::fs::read(&doc).unwrap(),
            b"---\nname: s\ndescription: d\n---\n# v1\n"
        );

        // Two-file v2 whose index cannot render for Claude.
        let mut b = tar::Builder::new(Vec::new());
        let mut push = |path: &str, body: &[u8]| {
            let mut h = tar::Header::new_gnu();
            h.set_size(body.len() as u64);
            h.set_mode(0o644);
            h.set_cksum();
            b.append_data(&mut h, path, body).unwrap();
        };
        push(
            "s/SKILL.md",
            b"---\nname: s\ndescription: d\nmetadata:\n  claude.disable-model-invocation: maybe\n---\n# v2\n",
        );
        push("s/extra.md", b"# extra\n");
        let v2 = b.into_inner().unwrap();

        let lock2 = lock_of_skills(vec![locked_skill("s", &v2)]);
        let access2 = arc(BlobMock { blob: v2.clone() });
        let forced = install_all(&lock2, &access2, &m, &target, &mut state, &roots, Path::new("."), true).await;
        assert!(
            forced[0].result.is_err(),
            "the bad metadata literal must fail the render, or this test proves nothing: {:?}",
            forced[0].result
        );

        assert_eq!(
            std::fs::read(&doc).ok().as_deref(),
            Some(b"---\nname: s\ndescription: d\n---\n# v1\n".as_slice()),
            "S-007: the skill index must hold the old content or the new one — never the unrendered \
             half-written v2 (installer.rs:791-793)"
        );
        assert!(
            !stray.exists(),
            "S-007: a file only the failed version ships must not survive in the destination"
        );
    }

    #[tokio::test]
    async fn deleting_the_support_dir_is_drift_not_an_io_error() {
        let dir = tempfile::tempdir().unwrap();
        let blob = multi_rule_tar("my-rule", b"# index\n", &[("examples.md", b"# ex\n")]);
        let lock = lock_of(vec![locked_rule("my-rule", &blob)]);
        let access = arc(BlobMock { blob: blob.clone() });
        let target = InstallTarget::new(dir.path(), crate::config::scope::ConfigScope::Project, vec![]);
        let mut state = InstallState::load(&dir.path().join("state.json")).unwrap();
        let m = DefaultMaterializer;
        let roots = roots(dir.path());

        install_all(
            &lock,
            &access,
            &m,
            &target,
            &mut state,
            &roots,
            std::path::Path::new("."),
            false,
        )
        .await;
        let support = dir.path().join(".claude/rules/my-rule");
        assert!(support.is_dir());

        // The user deletes the whole support dir (index kept).
        std::fs::remove_dir_all(&support).unwrap();

        // Reinstall must see *drift* (Refused), never a hard I/O error.
        let refused = install_all(
            &lock,
            &access,
            &m,
            &target,
            &mut state,
            &roots,
            std::path::Path::new("."),
            false,
        )
        .await;
        assert!(
            matches!(refused[0].result.as_ref().unwrap(), InstallOutcome::Refused { .. }),
            "a deleted support dir is drift, got {:?}",
            refused[0].result
        );

        // Forcing restores the support tree.
        let forced = install_all(
            &lock,
            &access,
            &m,
            &target,
            &mut state,
            &roots,
            std::path::Path::new("."),
            true,
        )
        .await;
        assert_eq!(*forced[0].result.as_ref().unwrap(), InstallOutcome::Updated);
        assert_eq!(std::fs::read(support.join("examples.md")).unwrap(), b"# ex\n");
    }

    #[tokio::test]
    async fn updating_a_rule_that_drops_its_support_dir_reaps_the_stale_dir() {
        let dir = tempfile::tempdir().unwrap();
        let blob_v1 = multi_rule_tar("my-rule", b"# index v1\n", &[("examples.md", b"# ex\n")]);
        let lock_v1 = lock_of(vec![locked_rule("my-rule", &blob_v1)]);
        let target = InstallTarget::new(dir.path(), crate::config::scope::ConfigScope::Project, vec![]);
        let mut state = InstallState::load(&dir.path().join("state.json")).unwrap();
        let m = DefaultMaterializer;
        let roots = roots(dir.path());

        install_all(
            &lock_v1,
            &arc(BlobMock { blob: blob_v1 }),
            &m,
            &target,
            &mut state,
            &roots,
            std::path::Path::new("."),
            false,
        )
        .await;
        let support = dir.path().join(".claude/rules/my-rule");
        assert!(support.is_dir(), "v1 installs the support dir");

        // v2 is a plain single-file rule (different digest ⇒ update).
        let blob_v2 = rule_tar("my-rule", b"# index v2\n");
        let lock_v2 = lock_of(vec![locked_rule("my-rule", &blob_v2)]);
        let r = install_all(
            &lock_v2,
            &arc(BlobMock { blob: blob_v2 }),
            &m,
            &target,
            &mut state,
            &roots,
            std::path::Path::new("."),
            false,
        )
        .await;
        assert_eq!(*r[0].result.as_ref().unwrap(), InstallOutcome::Updated);

        assert!(dir.path().join(".claude/rules/my-rule.md").is_file());
        assert!(
            !support.exists(),
            "a version that drops its support dir must reap the stale one"
        );
        // The record no longer carries a support dir.
        let rec = state.get(ArtifactKind::Rule, "my-rule").unwrap();
        assert!(rec.outputs.iter().all(|c| c.support_dir.is_none()));
    }

    #[test]
    fn a_partial_pass_without_a_prior_record_stores_the_tagless_pin() {
        let dir = tempfile::tempdir().unwrap();
        let id = Identifier::new_registry("r", "localhost:5000")
            .clone_with_tag("1")
            .clone_with_digest(Digest::Sha256("a".repeat(64)));
        let artifact = LockedArtifact::direct(
            "r".to_string(),
            ArtifactKind::Rule,
            PinnedIdentifier::try_from(id).unwrap(),
        );
        assert_eq!(artifact.source.pinned().and_then(|p| p.tag()), Some("1"));
        let outputs = vec![reap_output(
            PathAnchor::Workspace,
            "r.md",
            Digest::Sha256("b".repeat(64)),
        )];
        let mut state = InstallState::empty(dir.path());

        record_partial_pass(
            &mut state,
            &artifact,
            ArtifactKind::Rule,
            InstallIntent::Declared,
            None,
            outputs,
            &roots(dir.path()),
        );

        let stored = state.get(ArtifactKind::Rule, "r").unwrap();
        assert_eq!(stored.source.pinned().and_then(|p| p.tag()), None);
    }

    // ── reap_moved_outputs (layout-migration reaper) ────────────────────────

    fn reap_output(anchor: PathAnchor, relative: &str, hash: Digest) -> ClientOutput {
        ClientOutput {
            client: "copilot".to_string(),
            target: AnchoredPath {
                anchor,
                relative: relative.to_string(),
            },
            content_hash: hash,
            support_dir: None,
            entry: None,
            adopted: false,
            element: None,
        }
    }

    fn reap_record(outputs: Vec<ClientOutput>) -> InstallRecord {
        InstallRecord {
            kind: ArtifactKind::Rule,
            name: "r".to_string(),
            source: crate::lock::locked_source::LockedSource::Registry(
                PinnedIdentifier::try_from(
                    Identifier::new_registry("r", "localhost:5000").clone_with_digest(Digest::Sha256("a".repeat(64))),
                )
                .unwrap(),
            ),
            dev: false,
            outputs,
        }
    }

    #[test]
    fn reap_moved_outputs_deletes_unmodified_orphan_at_old_anchor() {
        let dir = tempfile::tempdir().unwrap();
        let old = dir.path().join(".github/instructions/r.instructions.md");
        std::fs::create_dir_all(old.parent().unwrap()).unwrap();
        std::fs::write(&old, b"body\n").unwrap();
        let hash = footprint_hash(&old, None).unwrap();
        let prior = reap_record(vec![reap_output(
            PathAnchor::Workspace,
            ".github/instructions/r.instructions.md",
            hash,
        )]);
        let new_outputs = vec![reap_output(
            PathAnchor::Workspace,
            "instructions/r.instructions.md",
            Digest::Sha256("b".repeat(64)),
        )];
        reap_moved_outputs(&prior, &new_outputs, &roots(dir.path()));
        assert!(!old.exists(), "unmodified orphan at the old anchor must be reaped");
    }

    #[test]
    fn reap_moved_outputs_preserves_modified_orphan() {
        let dir = tempfile::tempdir().unwrap();
        let old = dir.path().join(".github/instructions/r.instructions.md");
        std::fs::create_dir_all(old.parent().unwrap()).unwrap();
        std::fs::write(&old, b"user-edited\n").unwrap();
        // Recorded hash deliberately differs from the on-disk bytes.
        let prior = reap_record(vec![reap_output(
            PathAnchor::Workspace,
            ".github/instructions/r.instructions.md",
            Digest::Sha256("d".repeat(64)),
        )]);
        reap_moved_outputs(&prior, &[], &roots(dir.path()));
        assert!(old.exists(), "a user-edited orphan must be preserved (guard 4)");
    }

    #[test]
    fn reap_moved_outputs_ignores_still_produced_path() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join(".claude/rules/r.md");
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(&path, b"body\n").unwrap();
        let hash = footprint_hash(&path, None).unwrap();
        let prior = reap_record(vec![reap_output(
            PathAnchor::Workspace,
            ".claude/rules/r.md",
            hash.clone(),
        )]);
        let new_outputs = vec![reap_output(PathAnchor::Workspace, ".claude/rules/r.md", hash)];
        reap_moved_outputs(&prior, &new_outputs, &roots(dir.path()));
        assert!(
            path.exists(),
            "a path the new layout still produces is not an orphan (guard 2)"
        );
    }

    #[test]
    fn reap_moved_outputs_never_touches_entry_outputs() {
        let dir = tempfile::tempdir().unwrap();
        let cfg = dir.path().join(".mcp.json");
        std::fs::write(&cfg, "{\"mcpServers\":{\"m\":{\"command\":\"grim\"}}}").unwrap();
        let mut out = reap_output(PathAnchor::Workspace, ".mcp.json", Digest::Sha256("e".repeat(64)));
        out.entry = Some("/mcpServers/m".to_string());
        let prior = reap_record(vec![out]);
        reap_moved_outputs(&prior, &[], &roots(dir.path()));
        assert!(cfg.exists(), "a shared config file is never reaped (guard 1)");
    }

    #[test]
    fn reap_moved_outputs_tolerates_absent_anchor_root() {
        let dir = tempfile::tempdir().unwrap();
        // CopilotRoot is None in `roots()` — resolve fails; must not panic
        // and must not error the install (best-effort).
        let prior = reap_record(vec![reap_output(
            PathAnchor::VendorRoot("copilot"),
            "instructions/r.instructions.md",
            Digest::Sha256("f".repeat(64)),
        )]);
        reap_moved_outputs(&prior, &[], &roots(dir.path()));
    }

    /// W6 (must fail on current code): the old recorded path is a symlink
    /// aliasing the NEW output's real file (same inode ⇒ same content, so
    /// guard 4's hash check trivially passes). Guard 2 only compares the
    /// stored anchor+relative pair, not resolved identity, so it does not
    /// catch the alias. The reaper resolves the old path — `resolve()`
    /// canonicalizes through the symlink — and `remove_path` then deletes
    /// the canonicalized target, i.e. the NEW output, through the OLD path.
    /// The fix is a resolved-identity guard: skip reap when the canonicalized
    /// old path equals any canonicalized new output path.
    #[cfg(unix)]
    #[test]
    fn reap_moved_outputs_skips_symlink_alias_of_new_output() {
        let dir = tempfile::tempdir().unwrap();
        // The NEW output's real file (produced by the current layout).
        let new_file = dir.path().join("instructions/r.instructions.md");
        std::fs::create_dir_all(new_file.parent().unwrap()).unwrap();
        std::fs::write(&new_file, b"body\n").unwrap();
        let new_hash = footprint_hash(&new_file, None).unwrap();

        // The OLD recorded path is a symlink pointing at the NEW file.
        let old = dir.path().join(".github/instructions/r.instructions.md");
        std::fs::create_dir_all(old.parent().unwrap()).unwrap();
        std::os::unix::fs::symlink(&new_file, &old).unwrap();

        // Recorded hash matches the aliased NEW file, so guard 4 sees "intact".
        let prior = reap_record(vec![reap_output(
            PathAnchor::Workspace,
            ".github/instructions/r.instructions.md",
            new_hash.clone(),
        )]);
        // The current layout still produces the NEW file, at a different
        // anchor+relative than the old symlink path (guard 2 cannot match).
        let new_outputs = vec![reap_output(
            PathAnchor::Workspace,
            "instructions/r.instructions.md",
            new_hash,
        )];
        reap_moved_outputs(&prior, &new_outputs, &roots(dir.path()));
        assert!(
            new_file.exists(),
            "reaper must not delete the NEW output through a symlink alias at the old path"
        );
    }

    /// C1 (must fail on pre-fix code): the old recorded SUPPORT DIR — not the
    /// index — is a symlink aliasing a NEW output's live support dir. Guard 4
    /// passes (current_hash resolves through the alias to the same content),
    /// and pre-fix guard 5 compared only index targets, so the reaper resolved
    /// the support symlink and `remove_dir_all` recursively destroyed the live
    /// NEW support tree. The fix widens guard 5 to the full footprint: any old
    /// component canonicalizing onto any new component skips the reap.
    #[cfg(unix)]
    #[test]
    fn reap_moved_outputs_skips_support_dir_symlink_alias_of_new_support() {
        let dir = tempfile::tempdir().unwrap();
        // The NEW output: a real index and a real support dir with content.
        let new_index = dir.path().join("instructions/r.instructions.md");
        let new_support = dir.path().join("instructions/r");
        std::fs::create_dir_all(&new_support).unwrap();
        std::fs::write(&new_index, b"body\n").unwrap();
        std::fs::write(new_support.join("extra.md"), b"detail\n").unwrap();

        // The OLD footprint: a real orphan index at the moved location, and a
        // support dir that is a SYMLINK aliasing the NEW support dir (only the
        // support dir is aliased, not the index).
        let old_index = dir.path().join(".github/instructions/r.instructions.md");
        let old_support = dir.path().join(".github/instructions/r");
        std::fs::create_dir_all(old_index.parent().unwrap()).unwrap();
        std::fs::write(&old_index, b"body\n").unwrap();
        std::os::unix::fs::symlink(&new_support, &old_support).unwrap();

        // Recorded hash matches what current_hash computes over the resolved
        // footprint (old index + aliased support content), so guard 4 passes.
        let hash = footprint_hash(&old_index, Some(&new_support)).unwrap();
        let mut out = reap_output(PathAnchor::Workspace, ".github/instructions/r.instructions.md", hash);
        out.support_dir = Some(AnchoredPath {
            anchor: PathAnchor::Workspace,
            relative: ".github/instructions/r".to_string(),
        });
        let prior = reap_record(vec![out]);

        // The current layout still produces the NEW index + support dir.
        let new_hash = footprint_hash(&new_index, Some(&new_support)).unwrap();
        let mut new_out = reap_output(PathAnchor::Workspace, "instructions/r.instructions.md", new_hash);
        new_out.support_dir = Some(AnchoredPath {
            anchor: PathAnchor::Workspace,
            relative: "instructions/r".to_string(),
        });
        reap_moved_outputs(&prior, &[new_out], &roots(dir.path()));

        assert!(
            new_support.exists() && new_support.join("extra.md").exists(),
            "the reaper must not delete the NEW support tree through an aliasing old support dir"
        );
    }

    /// W1a: a moved output carrying a support dir present on disk with a
    /// hash-matching footprint — both the index AND the support dir are
    /// reaped from the old layout location.
    #[test]
    fn reap_moved_outputs_deletes_moved_support_dir() {
        let dir = tempfile::tempdir().unwrap();
        let old_index = dir.path().join(".github/instructions/r.instructions.md");
        let old_support = dir.path().join(".github/instructions/r");
        std::fs::create_dir_all(&old_support).unwrap();
        std::fs::write(&old_index, b"body\n").unwrap();
        std::fs::write(old_support.join("extra.md"), b"detail\n").unwrap();
        let hash = footprint_hash(&old_index, Some(&old_support)).unwrap();

        let mut out = reap_output(PathAnchor::Workspace, ".github/instructions/r.instructions.md", hash);
        out.support_dir = Some(AnchoredPath {
            anchor: PathAnchor::Workspace,
            relative: ".github/instructions/r".to_string(),
        });
        let prior = reap_record(vec![out]);
        // Current layout produces the index at a different anchor+relative.
        let new_outputs = vec![reap_output(
            PathAnchor::Workspace,
            "instructions/r.instructions.md",
            Digest::Sha256("b".repeat(64)),
        )];
        reap_moved_outputs(&prior, &new_outputs, &roots(dir.path()));
        assert!(!old_index.exists(), "the moved index must be reaped");
        assert!(!old_support.exists(), "the moved support dir must be reaped");
    }

    /// W1b: a user-edited support dir — the on-disk footprint no longer
    /// hashes to the recorded `content_hash` — is preserved (guard 4), index
    /// and support dir both left on disk (self-heal / untracked-clobber).
    #[test]
    fn reap_moved_outputs_preserves_edited_support_dir() {
        let dir = tempfile::tempdir().unwrap();
        let old_index = dir.path().join(".github/instructions/r.instructions.md");
        let old_support = dir.path().join(".github/instructions/r");
        std::fs::create_dir_all(&old_support).unwrap();
        std::fs::write(&old_index, b"body\n").unwrap();
        std::fs::write(old_support.join("extra.md"), b"user-edited\n").unwrap();
        // Recorded hash deliberately differs from the on-disk footprint.
        let mut out = reap_output(
            PathAnchor::Workspace,
            ".github/instructions/r.instructions.md",
            Digest::Sha256("d".repeat(64)),
        );
        out.support_dir = Some(AnchoredPath {
            anchor: PathAnchor::Workspace,
            relative: ".github/instructions/r".to_string(),
        });
        let prior = reap_record(vec![out]);
        reap_moved_outputs(&prior, &[], &roots(dir.path()));
        assert!(
            old_index.exists(),
            "an edited footprint's index must be preserved (guard 4)"
        );
        assert!(
            old_support.exists(),
            "an edited footprint's support dir must be preserved (guard 4)"
        );
    }

    /// F1 (must fail on pre-fix code): the old SUPPORT DIR *contains* the live
    /// new index — a layout move that renders the index inside what used to be
    /// the support directory. Guard 5 tested canonical **equality**, which
    /// cannot see an ancestor, and `remove_path` on a directory is
    /// `remove_dir_all`, so reaping the old support dir took the live index
    /// with it. The fix widens guard 5 to overlap in either direction.
    #[test]
    fn reap_moved_outputs_skips_an_old_dir_containing_the_live_output() {
        let dir = tempfile::tempdir().unwrap();
        // OLD footprint: index + support dir, the classic multi-file rule.
        let old_index = dir.path().join(".claude/rules/r.md");
        let old_support = dir.path().join(".claude/rules/r");
        std::fs::create_dir_all(&old_support).unwrap();
        std::fs::write(&old_index, b"body\n").unwrap();
        // NEW index: produced by the current layout INSIDE the old support dir.
        let new_index = old_support.join("RULE.md");
        std::fs::write(&new_index, b"live\n").unwrap();

        // Hashed after both exist, so guard 4 sees an intact old footprint.
        let hash = footprint_hash(&old_index, Some(&old_support)).unwrap();
        let mut out = reap_output(PathAnchor::Workspace, ".claude/rules/r.md", hash);
        out.support_dir = Some(AnchoredPath {
            anchor: PathAnchor::Workspace,
            relative: ".claude/rules/r".to_string(),
        });
        let prior = reap_record(vec![out]);
        let new_outputs = vec![reap_output(
            PathAnchor::Workspace,
            ".claude/rules/r/RULE.md",
            Digest::Sha256("b".repeat(64)),
        )];

        reap_moved_outputs(&prior, &new_outputs, &roots(dir.path()));

        assert!(
            new_index.is_file(),
            "the live output nested under the old support dir must survive (guard 5)"
        );
    }

    // ── reap_relocated_roots (legacy-root reaper) ───────────────────────────
    //
    // Honoring `$KIRO_HOME` / `$GEMINI_CLI_HOME` moved a render ROOT while
    // leaving the stored `(anchor, relative)` pair identical, so
    // `reap_moved_outputs` cannot see the orphan it leaves behind. These
    // exercise the separate probe: `roots` carries the post-override root,
    // `relocated` names the pre-override one.

    /// `(roots, relocated)` for a `kiro-root` output whose root moved from
    /// `<dir>/legacy` to `<dir>/current`.
    fn relocated_kiro(dir: &std::path::Path) -> (AnchorRoots, Vec<(&'static str, PathBuf)>) {
        let mut roots = roots(dir);
        roots.vendor_roots.insert("kiro", dir.join("current"));
        (roots, vec![("kiro", dir.join("legacy"))])
    }

    fn kiro_output(relative: &str, hash: Digest) -> ClientOutput {
        ClientOutput {
            client: "kiro".to_string(),
            target: AnchoredPath {
                anchor: PathAnchor::VendorRoot("kiro"),
                relative: relative.to_string(),
            },
            content_hash: hash,
            support_dir: None,
            entry: None,
            adopted: false,
            element: None,
        }
    }

    #[test]
    fn relocated_vendor_roots_lists_only_the_roots_that_moved() {
        let home = || Some(PathBuf::from("/home/u"));
        let p = |s: &str| Some(PathBuf::from(s));
        let moved = |inputs: RelocationInputs| relocated_vendor_roots(RelocationInputs { home: home(), ..inputs });
        assert!(
            moved(RelocationInputs::default()).is_empty(),
            "nothing moved ⇒ nothing to probe"
        );
        assert_eq!(
            moved(RelocationInputs {
                kiro_home: p("/opt/kiro"),
                ..Default::default()
            }),
            vec![("kiro", PathBuf::from("/home/u/.kiro"))],
            "the legacy root is the pre-override one, NOT the override value"
        );
        assert_eq!(
            moved(RelocationInputs {
                gemini_cli_home: p("/opt/g"),
                ..Default::default()
            }),
            vec![("gemini", PathBuf::from("/home/u/.gemini"))],
            "GEMINI_CLI_HOME replaces $HOME, so the legacy root still appends `.gemini`"
        );
        // The macOS Zed row: the caller supplies the pre-move root, so the
        // arm is exercised on every host (the `zed_root_from` precedent).
        assert_eq!(
            moved(RelocationInputs {
                zed_legacy_root: p("/xdg/zed"),
                ..Default::default()
            }),
            vec![("zed", PathBuf::from("/xdg/zed"))]
        );
        assert_eq!(
            moved(RelocationInputs {
                junie_home: p("/opt/j"),
                ..Default::default()
            }),
            vec![("junie", PathBuf::from("/home/u/.junie"))]
        );
        for inputs in [
            RelocationInputs {
                openclaw_home: p("/opt/oc"),
                ..Default::default()
            },
            RelocationInputs {
                openclaw_state_dir: p("/opt/state"),
                ..Default::default()
            },
        ] {
            assert_eq!(moved(inputs), vec![("openclaw", PathBuf::from("/home/u/.openclaw"))]);
        }
        // Claude: only a settings value that DIFFERS from the shell-only
        // resolution moves anything — the shell export was always honored.
        assert!(
            moved(RelocationInputs {
                claude_shell_config_dir: p("/cc"),
                claude_config_dir: p("/cc"),
                ..Default::default()
            })
            .is_empty(),
            "a shell-only CLAUDE_CONFIG_DIR is not a relocation"
        );
        assert_eq!(
            moved(RelocationInputs {
                claude_config_dir: p("/cc"),
                ..Default::default()
            }),
            vec![
                ("claude", PathBuf::from("/home/u/.claude")),
                (CLAUDE_USER_DIR_ROW, PathBuf::from("/home/u")),
            ],
            "both Claude roots move: `~/.claude` and the dir holding `.claude.json`"
        );
        assert_eq!(
            moved(RelocationInputs {
                claude_shell_config_dir: p("/shell"),
                claude_config_dir: p("/settings"),
                ..Default::default()
            }),
            vec![
                ("claude", PathBuf::from("/shell")),
                (CLAUDE_USER_DIR_ROW, PathBuf::from("/shell"))
            ],
            "the legacy root is what the shell value alone resolved"
        );
        // No `$HOME` ⇒ no pre-override root exists to probe.
        assert!(
            relocated_vendor_roots(RelocationInputs {
                kiro_home: p("/opt/kiro"),
                ..Default::default()
            })
            .is_empty()
        );
    }

    #[test]
    fn relocated_kiro_row_follows_whether_kiro_home_is_usable() {
        let row = |kiro_home: &str| {
            relocated_vendor_roots(RelocationInputs {
                kiro_home: Some(PathBuf::from(kiro_home)),
                home: Some(PathBuf::from("/home/u")),
                ..Default::default()
            })
        };
        assert_eq!(row("/opt/kiro"), vec![("kiro", PathBuf::from("/home/u/.kiro"))]);
        // An ignored value is where an earlier grim wrote: that is the old root.
        for ignored in ["/home/u", "/home", "/"] {
            assert_eq!(row(ignored), vec![("kiro", PathBuf::from(ignored))], "{ignored}");
        }
        assert!(
            relocated_vendor_roots(RelocationInputs {
                home: Some(PathBuf::from("/home/u")),
                ..Default::default()
            })
            .is_empty()
        );
    }

    /// An ignored `KIRO_HOME=$HOME` strands grim's earlier outputs at `$HOME`;
    /// the sweep removes only the recorded ones and leaves user files and the
    /// shared skill pool (an ancestor-rooted sibling) alone.
    #[test]
    fn reap_relocated_roots_sweeps_only_recorded_outputs_from_an_ignored_home_root() {
        let dir = tempfile::tempdir().unwrap();
        let home = dir.path().join("home");
        let mut roots = roots(dir.path());
        roots.vendor_roots.insert("kiro", home.join(".kiro"));
        let relocated = relocated_vendor_roots(RelocationInputs {
            kiro_home: Some(home.clone()),
            home: Some(home.clone()),
            ..Default::default()
        });
        assert_eq!(relocated, vec![("kiro", home.clone())]);
        let old = home.join("steering/r.md");
        let mine = home.join("steering/mine.md");
        let pool = home.join(".agents/skills/p/SKILL.md");
        for f in [&old, &mine, &pool] {
            std::fs::create_dir_all(f.parent().unwrap()).unwrap();
            std::fs::write(f, b"body\n").unwrap();
        }
        let prior = reap_record(vec![kiro_output("steering/r.md", footprint_hash(&old, None).unwrap())]);

        reap_relocated_roots(
            &prior,
            &roots,
            &relocated,
            &[ClientTarget::Kiro],
            ReapContext::Reinstalled,
            false,
        );

        assert!(!old.exists(), "the recorded output is swept");
        assert!(mine.exists() && pool.exists(), "unrecorded files and the pool stay");
    }

    /// Old root equal to the live root (what the pre-fix row produced for an
    /// ignored `KIRO_HOME`) must be a no-op: guard 2.
    #[test]
    fn reap_relocated_roots_is_a_no_op_when_old_equals_the_live_root() {
        let dir = tempfile::tempdir().unwrap();
        let mut roots = roots(dir.path());
        roots.vendor_roots.insert("kiro", dir.path().join(".kiro"));
        let relocated = vec![("kiro", dir.path().join(".kiro"))];
        let live = dir.path().join(".kiro/steering/r.md");
        std::fs::create_dir_all(live.parent().unwrap()).unwrap();
        std::fs::write(&live, b"body\n").unwrap();
        let prior = reap_record(vec![kiro_output("steering/r.md", footprint_hash(&live, None).unwrap())]);

        reap_relocated_roots(
            &prior,
            &roots,
            &relocated,
            &[ClientTarget::Kiro],
            ReapContext::Reinstalled,
            false,
        );

        assert!(live.exists());
    }

    #[test]
    fn reap_relocated_roots_deletes_an_unmodified_output_at_the_pre_override_root() {
        let dir = tempfile::tempdir().unwrap();
        let (roots, relocated) = relocated_kiro(dir.path());
        let old = dir.path().join("legacy/steering/r.md");
        std::fs::create_dir_all(old.parent().unwrap()).unwrap();
        std::fs::write(&old, b"body\n").unwrap();
        let prior = reap_record(vec![kiro_output("steering/r.md", footprint_hash(&old, None).unwrap())]);

        reap_relocated_roots(
            &prior,
            &roots,
            &relocated,
            &[ClientTarget::Kiro],
            ReapContext::Reinstalled,
            false,
        );

        assert!(
            !old.exists(),
            "the output stranded at the pre-override root must be reaped"
        );
    }

    #[test]
    fn reap_relocated_roots_preserves_a_user_edited_old_output() {
        let dir = tempfile::tempdir().unwrap();
        let (roots, relocated) = relocated_kiro(dir.path());
        let old = dir.path().join("legacy/steering/r.md");
        std::fs::create_dir_all(old.parent().unwrap()).unwrap();
        std::fs::write(&old, b"user-edited\n").unwrap();
        // Recorded hash deliberately differs from the on-disk bytes.
        let prior = reap_record(vec![kiro_output("steering/r.md", Digest::Sha256("d".repeat(64)))]);

        let (preserved, abandoned) = reap_relocated_roots(
            &prior,
            &roots,
            &relocated,
            &[ClientTarget::Kiro],
            ReapContext::Reinstalled,
            false,
        );

        assert!(
            old.exists(),
            "kept_modified: a user-edited old output is preserved, never deleted"
        );
        // The reap returns the link-resolved spelling; a temp dir can sit behind a link (macOS `/var`).
        assert_eq!(
            preserved,
            vec![dunce::canonicalize(&old).unwrap()],
            "the kept file is returned for the report"
        );
        assert!(abandoned.is_empty());
    }

    #[test]
    fn reap_relocated_roots_deletes_a_moved_support_dir() {
        let dir = tempfile::tempdir().unwrap();
        let (roots, relocated) = relocated_kiro(dir.path());
        let old_index = dir.path().join("legacy/steering/r.md");
        let old_support = dir.path().join("legacy/steering/r");
        std::fs::create_dir_all(&old_support).unwrap();
        std::fs::write(&old_index, b"body\n").unwrap();
        std::fs::write(old_support.join("extra.md"), b"more\n").unwrap();
        let hash = footprint_hash(&old_index, Some(&old_support)).unwrap();
        let mut out = kiro_output("steering/r.md", hash);
        out.support_dir = Some(AnchoredPath {
            anchor: PathAnchor::VendorRoot("kiro"),
            relative: "steering/r".to_string(),
        });
        let prior = reap_record(vec![out]);

        reap_relocated_roots(
            &prior,
            &roots,
            &relocated,
            &[ClientTarget::Kiro],
            ReapContext::Reinstalled,
            false,
        );

        assert!(!old_index.exists(), "the stranded index must be reaped");
        assert!(!old_support.exists(), "the stranded support dir must be reaped too");
    }

    /// F1 (must fail on pre-fix code): `$KIRO_HOME` points *inside* a
    /// grim-installed output at the legacy root, so the live copy nests under
    /// the stranded directory. This reaper is the first that crosses a root
    /// boundary, and only there can the two roots nest. Guard 5 tested
    /// canonical **equality**, which cannot see an ancestor, so
    /// `remove_dir_all` on the stranded directory took the live copy with it.
    #[test]
    fn reap_relocated_roots_skips_an_old_dir_containing_the_live_output() {
        let dir = tempfile::tempdir().unwrap();
        // `KIRO_HOME=<legacy>/skills/r/nested`: the current root resolves
        // *below* the skill directory stranded at the pre-override root.
        let mut roots = roots(dir.path());
        roots
            .vendor_roots
            .insert("kiro", dir.path().join("legacy/skills/r/nested"));
        let relocated = vec![("kiro", dir.path().join("legacy"))];

        let old = dir.path().join("legacy/skills/r");
        let new = dir.path().join("legacy/skills/r/nested/skills/r");
        // `old` explicitly, not as a side effect of creating `new` below — a
        // reordering would otherwise fail with an opaque ENOENT.
        std::fs::create_dir_all(&old).unwrap();
        std::fs::create_dir_all(&new).unwrap();
        std::fs::write(new.join("SKILL.md"), b"live\n").unwrap();
        std::fs::write(old.join("SKILL.md"), b"stranded\n").unwrap();
        // Hashed after both exist, so guard 4 sees an intact old footprint.
        let prior = reap_record(vec![kiro_output("skills/r", footprint_hash(&old, None).unwrap())]);

        reap_relocated_roots(
            &prior,
            &roots,
            &relocated,
            &[ClientTarget::Kiro],
            ReapContext::Reinstalled,
            false,
        );

        assert!(
            new.join("SKILL.md").is_file(),
            "the live output nested under the stranded directory must survive (guard 5)"
        );
    }

    #[test]
    fn reap_relocated_roots_skips_when_the_override_names_the_default_root() {
        // Guard 2: `KIRO_HOME=$HOME/.kiro` sets the variable to the value the
        // pre-override resolver already produced — nothing moved, and the live
        // output must survive.
        //
        // For a FILE output guard 5 would also save this (both paths
        // canonicalize onto each other). The case where guard 2 is the only
        // thing standing between grim and its own live output is the entry
        // one, which returns before guard 5 — see
        // `reap_relocated_roots_keeps_a_live_mcp_entry_when_the_override_names_the_default_root`.
        let dir = tempfile::tempdir().unwrap();
        let mut roots = roots(dir.path());
        roots.vendor_roots.insert("kiro", dir.path().join("legacy"));
        let relocated = vec![("kiro", dir.path().join("legacy"))];
        let live = dir.path().join("legacy/steering/r.md");
        std::fs::create_dir_all(live.parent().unwrap()).unwrap();
        std::fs::write(&live, b"body\n").unwrap();
        let prior = reap_record(vec![kiro_output("steering/r.md", footprint_hash(&live, None).unwrap())]);

        reap_relocated_roots(
            &prior,
            &roots,
            &relocated,
            &[ClientTarget::Kiro],
            ReapContext::Reinstalled,
            false,
        );

        assert!(live.exists(), "an override naming the default root deletes nothing");
    }

    #[test]
    fn reap_relocated_roots_ignores_outputs_anchored_elsewhere() {
        // A workspace-anchored (project-scope) output is not affected by a
        // vendor-root relocation and must never be probed.
        let dir = tempfile::tempdir().unwrap();
        let (roots, relocated) = relocated_kiro(dir.path());
        let project = dir.path().join(".kiro/steering/r.md");
        std::fs::create_dir_all(project.parent().unwrap()).unwrap();
        std::fs::write(&project, b"body\n").unwrap();
        let prior = reap_record(vec![reap_output(
            PathAnchor::Workspace,
            ".kiro/steering/r.md",
            footprint_hash(&project, None).unwrap(),
        )]);

        // `reap_output` records client `copilot`, so pass it as written: the
        // anchor filter must be what saves this file, not the written guard.
        reap_relocated_roots(
            &prior,
            &roots,
            &relocated,
            &[ClientTarget::Copilot],
            ReapContext::Reinstalled,
            false,
        );

        assert!(project.exists(), "a workspace-anchored output is out of scope");
    }

    /// Guard 1, the one `reap_moved_outputs` gets for free by comparing
    /// against the new output set. A client this pass did not materialize has
    /// nothing at the new root, so the pre-override copy is the ONLY one —
    /// reaping it destroys the artifact.
    ///
    /// Reachable without any user error: `$KIRO_HOME` pointing at a directory
    /// the Kiro CLI has not created yet leaves Kiro undetected, so the first
    /// run after the upgrade takes exactly this path.
    #[test]
    fn reap_relocated_roots_keeps_the_only_copy_when_the_client_was_not_written() {
        let dir = tempfile::tempdir().unwrap();
        let (roots, relocated) = relocated_kiro(dir.path());
        let old = dir.path().join("legacy/steering/r.md");
        std::fs::create_dir_all(old.parent().unwrap()).unwrap();
        std::fs::write(&old, b"body\n").unwrap();
        let prior = reap_record(vec![kiro_output("steering/r.md", footprint_hash(&old, None).unwrap())]);

        // This pass wrote Claude, not Kiro — nothing was migrated.
        reap_relocated_roots(
            &prior,
            &roots,
            &relocated,
            &[ClientTarget::Claude],
            ReapContext::Reinstalled,
            false,
        );

        assert!(
            old.exists(),
            "the only copy must survive when no migrated copy was written this run"
        );
    }

    #[test]
    fn reap_relocated_roots_keeps_the_only_stranded_mcp_entry_when_not_re_registered() {
        use crate::install::install_state::entry_value_hash;

        let dir = tempfile::tempdir().unwrap();
        let (roots, relocated) = relocated_kiro(dir.path());
        let old = dir.path().join("legacy/settings/mcp.json");
        std::fs::create_dir_all(old.parent().unwrap()).unwrap();
        let value = serde_json::json!({"command": "grim"});
        std::fs::write(
            &old,
            serde_json::to_string(&serde_json::json!({"mcpServers": {"grim": value.clone()}})).unwrap(),
        )
        .unwrap();
        let mut out = kiro_output("settings/mcp.json", entry_value_hash(&value).unwrap());
        out.entry = Some("/mcpServers/grim".to_string());
        let prior = reap_record(vec![out]);

        reap_relocated_roots(
            &prior,
            &roots,
            &relocated,
            &[ClientTarget::Claude],
            ReapContext::Reinstalled,
            false,
        );

        let text: serde_json::Value = serde_json::from_str(&std::fs::read_to_string(&old).unwrap()).unwrap();
        assert!(
            text["mcpServers"].get("grim").is_some(),
            "un-splicing the only working registration would silently drop the server: {text}"
        );
    }

    /// Guard 5: the pre-override root is a symlink to the post-override one
    /// (`~/.kiro -> $KIRO_HOME`), so the "old" path canonicalizes onto the
    /// LIVE output. Reaping through the alias would delete the live file.
    #[cfg(unix)]
    #[test]
    fn reap_relocated_roots_skips_a_symlink_alias_of_the_live_output() {
        let dir = tempfile::tempdir().unwrap();
        let (roots, relocated) = relocated_kiro(dir.path());
        let live = dir.path().join("current/steering/r.md");
        std::fs::create_dir_all(live.parent().unwrap()).unwrap();
        std::fs::write(&live, b"body\n").unwrap();
        std::os::unix::fs::symlink(dir.path().join("current"), dir.path().join("legacy")).unwrap();
        let prior = reap_record(vec![kiro_output("steering/r.md", footprint_hash(&live, None).unwrap())]);

        reap_relocated_roots(
            &prior,
            &roots,
            &relocated,
            &[ClientTarget::Kiro],
            ReapContext::Reinstalled,
            false,
        );

        assert!(live.exists(), "a symlink alias of the live output must never be reaped");
    }

    /// The sharpest case in the escalation: an MCP member spliced into the
    /// user's own `~/.kiro/settings/mcp.json` before the upgrade. Uninstall now
    /// resolves `$KIRO_HOME`, so without this the member is permanently
    /// un-removable. It must be un-spliced — and the file must survive.
    #[test]
    fn reap_relocated_roots_unsplices_a_stranded_mcp_entry() {
        use crate::install::install_state::entry_value_hash;

        let dir = tempfile::tempdir().unwrap();
        let (roots, relocated) = relocated_kiro(dir.path());
        let old = dir.path().join("legacy/settings/mcp.json");
        std::fs::create_dir_all(old.parent().unwrap()).unwrap();
        let value = serde_json::json!({"command": "grim", "args": ["mcp"]});
        std::fs::write(
            &old,
            serde_json::to_string_pretty(&serde_json::json!({
                "mcpServers": {"grim": value.clone(), "other": {"command": "keep"}}
            }))
            .unwrap(),
        )
        .unwrap();
        let mut out = kiro_output("settings/mcp.json", entry_value_hash(&value).unwrap());
        out.entry = Some("/mcpServers/grim".to_string());
        let prior = reap_record(vec![out]);

        reap_relocated_roots(
            &prior,
            &roots,
            &relocated,
            &[ClientTarget::Kiro],
            ReapContext::Reinstalled,
            false,
        );

        assert!(old.is_file(), "the user's config file must never be deleted");
        let text: serde_json::Value = serde_json::from_str(&std::fs::read_to_string(&old).unwrap()).unwrap();
        assert!(
            text["mcpServers"].get("grim").is_none(),
            "the stranded managed member must be spliced out: {text}"
        );
        assert!(
            text["mcpServers"].get("other").is_some(),
            "every byte outside the managed member survives: {text}"
        );
    }

    /// Guard 2 is load-bearing exactly here. An entry output returns before
    /// guard 5, so nothing else stands between `KIRO_HOME=$HOME/.kiro` and
    /// grim un-splicing its own LIVE registration on every update.
    #[test]
    fn reap_relocated_roots_keeps_a_live_mcp_entry_when_the_override_names_the_default_root() {
        use crate::install::install_state::entry_value_hash;

        let dir = tempfile::tempdir().unwrap();
        let mut roots = roots(dir.path());
        roots.vendor_roots.insert("kiro", dir.path().join("legacy"));
        let relocated = vec![("kiro", dir.path().join("legacy"))];
        let live = dir.path().join("legacy/settings/mcp.json");
        std::fs::create_dir_all(live.parent().unwrap()).unwrap();
        let value = serde_json::json!({"command": "grim"});
        std::fs::write(
            &live,
            serde_json::to_string(&serde_json::json!({"mcpServers": {"grim": value.clone()}})).unwrap(),
        )
        .unwrap();
        let mut out = kiro_output("settings/mcp.json", entry_value_hash(&value).unwrap());
        out.entry = Some("/mcpServers/grim".to_string());
        let prior = reap_record(vec![out]);

        reap_relocated_roots(
            &prior,
            &roots,
            &relocated,
            &[ClientTarget::Kiro],
            ReapContext::Reinstalled,
            false,
        );

        let text: serde_json::Value = serde_json::from_str(&std::fs::read_to_string(&live).unwrap()).unwrap();
        assert!(
            text["mcpServers"].get("grim").is_some(),
            "an override naming the default root must not un-splice the LIVE registration: {text}"
        );
    }

    #[test]
    fn reap_relocated_roots_preserves_a_user_edited_mcp_entry() {
        use crate::install::install_state::entry_value_hash;

        let dir = tempfile::tempdir().unwrap();
        let (roots, relocated) = relocated_kiro(dir.path());
        let old = dir.path().join("legacy/settings/mcp.json");
        std::fs::create_dir_all(old.parent().unwrap()).unwrap();
        std::fs::write(&old, r#"{"mcpServers": {"grim": {"command": "hand-edited"}}}"#).unwrap();
        // Recorded value differs from what is on disk ⇒ the user edited it.
        let recorded = serde_json::json!({"command": "grim"});
        let mut out = kiro_output("settings/mcp.json", entry_value_hash(&recorded).unwrap());
        out.entry = Some("/mcpServers/grim".to_string());
        let prior = reap_record(vec![out]);

        reap_relocated_roots(
            &prior,
            &roots,
            &relocated,
            &[ClientTarget::Kiro],
            ReapContext::Reinstalled,
            false,
        );

        let text: serde_json::Value = serde_json::from_str(&std::fs::read_to_string(&old).unwrap()).unwrap();
        assert_eq!(
            text["mcpServers"]["grim"]["command"], "hand-edited",
            "kept_modified applies to entry outputs too: {text}"
        );
    }

    // ── output_at_current_layout (S5) ───────────────────────────────────────
    //
    // `output_at_current_layout` reads only `out.entry`, `out.target`,
    // `rec.kind`, and `rec.name` (never `rec.outputs`), so `reap_record(vec![])`
    // is a sufficient record stand-in for these unit tests.

    /// A recorded output whose anchor+relative equals what the CURRENT layout
    /// produces is at the current layout (integrity gate stays online).
    #[test]
    fn output_at_current_layout_true_when_layout_unchanged() {
        let dir = tempfile::tempdir().unwrap();
        let target = InstallTarget::new(dir.path(), ConfigScope::Project, vec![ClientTarget::Copilot]);
        // The current Project/Copilot/Rule layout for record name "r".
        let out = reap_output(
            PathAnchor::Workspace,
            ".github/instructions/r.instructions.md",
            Digest::Sha256("a".repeat(64)),
        );
        let rec = reap_record(vec![]);
        assert!(output_at_current_layout(
            &out,
            ClientTarget::Copilot,
            &rec,
            &target,
            &roots(dir.path()),
        ));
    }

    /// A recorded output at a stale relative (a render-layout move) no longer
    /// matches the current-layout anchor+relative → not current, so the
    /// integrity gate falls through and the reaper collects the old path.
    #[test]
    fn output_at_current_layout_false_on_anchor_mismatch() {
        let dir = tempfile::tempdir().unwrap();
        let target = InstallTarget::new(dir.path(), ConfigScope::Project, vec![ClientTarget::Copilot]);
        // Recorded at an OLD relative; the current layout produces
        // ".github/instructions/r.instructions.md".
        let out = reap_output(
            PathAnchor::Workspace,
            "instructions/r.instructions.md",
            Digest::Sha256("a".repeat(64)),
        );
        let rec = reap_record(vec![]);
        assert!(!output_at_current_layout(
            &out,
            ClientTarget::Copilot,
            &rec,
            &target,
            &roots(dir.path()),
        ));
    }

    /// When the current-layout destination cannot be anchored on this host
    /// (its anchor root is absent from `roots`), the path cannot move, so the
    /// output counts as current — nothing to migrate. Global Claude rules
    /// anchor to ClaudeRoot, which is `None` in `roots()`.
    #[test]
    fn output_at_current_layout_true_when_root_unresolvable() {
        let dir = tempfile::tempdir().unwrap();
        let target = InstallTarget::new(dir.path(), ConfigScope::Global, vec![ClientTarget::Claude]);
        let out = reap_output(
            PathAnchor::VendorRoot("claude"),
            "rules/r.md",
            Digest::Sha256("a".repeat(64)),
        );
        let rec = reap_record(vec![]);
        assert!(output_at_current_layout(
            &out,
            ClientTarget::Claude,
            &rec,
            &target,
            &roots(dir.path()),
        ));
    }

    /// Entry-typed outputs (MCP config registrations) live in a vendor config
    /// file, not a render layout — always current, never migrated.
    #[test]
    fn output_at_current_layout_true_for_entry_typed_output() {
        let dir = tempfile::tempdir().unwrap();
        let target = InstallTarget::new(dir.path(), ConfigScope::Project, vec![ClientTarget::Claude]);
        let mut out = reap_output(PathAnchor::Workspace, ".mcp.json", Digest::Sha256("a".repeat(64)));
        out.entry = Some("/mcpServers/m".to_string());
        let rec = reap_record(vec![]);
        assert!(output_at_current_layout(
            &out,
            ClientTarget::Claude,
            &rec,
            &target,
            &roots(dir.path()),
        ));
    }

    // ── Client-set desync regression tests (C1–C3) ──────────────────────────

    /// C1: a recorded client output whose anchor root is absent on this
    /// machine (an out-of-scope client) must not hard-fail the integrity gate;
    /// the install proceeds and the record reconciles to the resolvable client.
    #[tokio::test]
    async fn integrity_gate_tolerates_unresolvable_client_anchor() {
        let dir = tempfile::tempdir().unwrap();
        let blob = rule_tar("rust-style", b"# rust\n");
        let lock = lock_of(vec![locked_rule("rust-style", &blob)]);
        let access = arc(BlobMock { blob: blob.clone() });
        let m = DefaultMaterializer;
        let roots = roots(dir.path()); // the copilot vendor root is unresolvable

        let mut state = InstallState::load(&dir.path().join("state.json")).unwrap();
        // Seed a prior desync record: a claude workspace output whose file is
        // absent on disk (so the install proceeds past the gate) + a copilot
        // output anchored to CopilotRoot, which is unresolvable here because
        // roots has no copilot vendor root.
        let prior_pin = PinnedIdentifier::try_from(
            Identifier::new_registry("rust-style", "localhost:5000").clone_with_digest(Digest::Sha256("a".repeat(64))),
        )
        .unwrap();
        state.record(InstallRecord {
            kind: ArtifactKind::Rule,
            name: "rust-style".to_string(),
            source: crate::lock::locked_source::LockedSource::Registry(prior_pin),
            dev: false,
            outputs: vec![
                ClientOutput {
                    client: "claude".to_string(),
                    target: AnchoredPath {
                        anchor: PathAnchor::Workspace,
                        relative: ".claude/rules/rust-style.md".to_string(),
                    },
                    content_hash: Digest::Sha256("b".repeat(64)),
                    support_dir: None,
                    entry: None,
                    adopted: false,
                    element: None,
                },
                ClientOutput {
                    client: "copilot".to_string(),
                    target: AnchoredPath {
                        anchor: PathAnchor::VendorRoot("copilot"),
                        relative: "rules/rust-style.md".to_string(),
                    },
                    content_hash: Digest::Sha256("c".repeat(64)),
                    support_dir: None,
                    entry: None,
                    adopted: false,
                    element: None,
                },
            ],
        });

        let target = InstallTarget::new(dir.path(), ConfigScope::Project, vec![ClientTarget::Claude]);
        let r = install_all(
            &lock,
            &access,
            &m,
            &target,
            &mut state,
            &roots,
            std::path::Path::new("."),
            false,
        )
        .await;
        // Without the fix, the gate's `?` on the unresolvable copilot output
        // makes this an Err; with the fix it tolerates and the install runs.
        assert!(
            r[0].result.is_ok(),
            "unresolvable recorded client must not hard-fail: {:?}",
            r[0].result
        );
        assert!(dir.path().join(".claude/rules/rust-style.md").is_file());

        let rec = state.get(ArtifactKind::Rule, "rust-style").unwrap();
        let clients: Vec<&str> = rec.outputs.iter().map(|o| o.client.as_str()).collect();
        assert_eq!(
            clients,
            vec!["claude"],
            "record reconciles to the resolvable client only (unresolvable copilot dropped)"
        );
    }

    /// A drifted output is refused only when this pass would overwrite it.
    ///
    /// Targeted client ⇒ the pass writes that exact path ⇒ refuse (this is
    /// the gate doing its job). Untargeted client ⇒ nothing is written there;
    /// `preserved_recorded_clients` / `reap_dropped_clients` own that file, so
    /// refusing would strand the user behind a `--force` that *deletes* the
    /// edit the refusal was protecting.
    #[tokio::test]
    async fn integrity_gate_refuses_a_drifted_output_only_when_it_would_overwrite_it() {
        async fn gate_outcome(drifted_client: ClientTarget) -> InstallOutcome {
            let dir = tempfile::tempdir().unwrap();
            let blob = rule_tar("rust-style", b"# rust\n");
            let lock = lock_of(vec![locked_rule("rust-style", &blob)]);
            let access = arc(BlobMock { blob: blob.clone() });
            let m = DefaultMaterializer;
            let roots = roots(dir.path());
            let mut state = InstallState::load(&dir.path().join("state.json")).unwrap();

            // Both candidates anchor at Workspace, so the root always resolves
            // and the tolerant `AnchorRootAbsent` arm never masks the result.
            let relative = match drifted_client {
                ClientTarget::Claude => ".claude/rules/rust-style.md",
                _ => ".github/instructions/rust-style.instructions.md",
            };
            let on_disk = dir.path().join(relative);
            std::fs::create_dir_all(on_disk.parent().unwrap()).unwrap();
            std::fs::write(&on_disk, "hand edited\n").unwrap();

            let prior_pin = PinnedIdentifier::try_from(
                Identifier::new_registry("rust-style", "localhost:5000")
                    .clone_with_digest(Digest::Sha256("a".repeat(64))),
            )
            .unwrap();
            state.record(InstallRecord {
                kind: ArtifactKind::Rule,
                name: "rust-style".to_string(),
                source: crate::lock::locked_source::LockedSource::Registry(prior_pin),
                dev: false,
                outputs: vec![ClientOutput {
                    client: drifted_client.to_string(),
                    target: AnchoredPath {
                        anchor: PathAnchor::Workspace,
                        relative: relative.to_string(),
                    },
                    // Deliberately not the hash of "hand edited\n" ⇒ drift.
                    content_hash: Digest::Sha256("b".repeat(64)),
                    support_dir: None,
                    entry: None,
                    adopted: false,
                    element: None,
                }],
            });

            // Claude is the only targeted client in both runs.
            let target = InstallTarget::new(dir.path(), ConfigScope::Project, vec![ClientTarget::Claude]);
            let mut r = install_all(
                &lock,
                &access,
                &m,
                &target,
                &mut state,
                &roots,
                std::path::Path::new("."),
                false,
            )
            .await;
            r.remove(0).result.expect("the gate must not hard-fail")
        }

        assert!(
            matches!(gate_outcome(ClientTarget::Claude).await, InstallOutcome::Refused { .. }),
            "a targeted client's drifted output is about to be overwritten — refuse it"
        );
        assert!(
            !matches!(
                gate_outcome(ClientTarget::Copilot).await,
                InstallOutcome::Refused { .. }
            ),
            "an untargeted client's drifted output is never written over — the reaper owns it"
        );
    }

    /// The gate at an unchanged pin over `targets`, for a record whose Claude
    /// output is intact beside a second output of `client` at `relative`, on
    /// disk as `other` says.
    fn gate_beside_at(
        targets: Vec<ClientTarget>,
        client: &str,
        relative: &str,
        other: Option<&[u8]>,
    ) -> Option<InstallOutcome> {
        let dir = tempfile::tempdir().unwrap();
        let blob = rule_tar("rust-style", b"# rust\n");
        let source = locked_rule("rust-style", &blob).source;
        let write = |relative: &str, bytes: &[u8]| {
            let path = dir.path().join(relative);
            std::fs::create_dir_all(path.parent().unwrap()).unwrap();
            std::fs::write(&path, bytes).unwrap();
            footprint_hash(&path, None).unwrap()
        };
        let output = |client: &str, relative: &str, content_hash| ClientOutput {
            client: client.to_string(),
            target: AnchoredPath {
                anchor: PathAnchor::Workspace,
                relative: relative.to_string(),
            },
            content_hash,
            support_dir: None,
            entry: None,
            adopted: false,
            element: None,
        };
        let content_hash = Digest::Sha256("b".repeat(64));
        if let Some(bytes) = other {
            write(relative, bytes);
        }
        let record = InstallRecord {
            kind: ArtifactKind::Rule,
            name: "rust-style".to_string(),
            source: source.clone(),
            dev: false,
            outputs: vec![
                output(
                    "claude",
                    ".claude/rules/rust-style.md",
                    write(".claude/rules/rust-style.md", b"# rust\n"),
                ),
                output(client, relative, content_hash),
            ],
        };
        let target = InstallTarget::new(dir.path(), ConfigScope::Project, targets);

        integrity_gate(Some(&record), &source, &target, &roots(dir.path()), false, None).unwrap()
    }

    /// [`gate_beside_at`] with Claude as the only target and the sibling at
    /// Copilot's path.
    fn gate_beside(client: &str, other: Option<&[u8]>) -> Option<InstallOutcome> {
        gate_beside_at(
            vec![ClientTarget::Claude],
            client,
            ".github/instructions/rust-style.instructions.md",
            other,
        )
    }

    #[test]
    fn integrity_gate_judges_only_the_outputs_this_pass_writes() {
        let already = Some(InstallOutcome::AlreadyInstalled);
        assert_eq!(
            gate_beside("copilot", None),
            already,
            "a gone output outside the target has nothing to bring back"
        );
        assert_eq!(
            gate_beside("copilot", Some(b"edited\n")),
            already,
            "nor has an edited one, which the pass leaves alone"
        );
        assert_eq!(
            gate_beside("not-a-client", None),
            already,
            "this build has no layout for an unknown client, so no pass writes its output"
        );
        assert_eq!(
            gate_beside("not-a-client", Some(b"edited\n")),
            already,
            "and it leaves an edited one alone"
        );
    }

    /// Codex takes no rules, so `install_one` drops it from the materialize set
    /// and the merge carries its stale output along: nothing brings that file back.
    #[test]
    fn integrity_gate_skips_an_output_of_a_target_client_that_stopped_hosting_the_kind() {
        let targets = || vec![ClientTarget::Claude, ClientTarget::Codex];
        let dir = tempfile::tempdir().unwrap();
        let layout = InstallTarget::new(dir.path(), ConfigScope::Project, targets()).path_for(
            ClientTarget::Codex,
            ArtifactKind::Rule,
            "rust-style",
        );
        let relative = layout.strip_prefix(dir.path()).unwrap().to_str().unwrap().to_string();
        let already = Some(InstallOutcome::AlreadyInstalled);

        assert_eq!(gate_beside_at(targets(), "codex", &relative, None), already, "gone");
        assert_eq!(
            gate_beside_at(targets(), "codex", &relative, Some(b"edited\n")),
            already,
            "edited"
        );
    }

    /// An edited file a target client writes stays protected when the record
    /// names it under a client this build does not know: the untracked gate
    /// refuses in place of the integrity gate, and the exit stays 65.
    #[tokio::test]
    async fn an_unknown_client_at_a_targets_destination_never_exposes_an_edit() {
        let dir = tempfile::tempdir().unwrap();
        let blob = rule_tar("rust-style", b"# rust\n");
        let locked = locked_rule("rust-style", &blob);
        let target = InstallTarget::new(dir.path(), ConfigScope::Project, vec![ClientTarget::Claude]);
        let relative = ".claude/rules/rust-style.md";
        let path = dir.path().join(relative);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(&path, "edited\n").unwrap();
        let mut state = InstallState::load(&dir.path().join("state.json")).unwrap();
        state.record(InstallRecord {
            kind: ArtifactKind::Rule,
            name: "rust-style".to_string(),
            source: locked.source.clone(),
            dev: false,
            outputs: vec![ClientOutput {
                client: "not-a-client".to_string(),
                target: AnchoredPath {
                    anchor: PathAnchor::Workspace,
                    relative: relative.to_string(),
                },
                content_hash: Digest::Sha256("b".repeat(64)),
                support_dir: None,
                entry: None,
                adopted: false,
                element: None,
            }],
        });

        let mut outcomes = install_all(
            &lock_of(vec![locked]),
            &arc(BlobMock { blob }),
            &DefaultMaterializer,
            &target,
            &mut state,
            &roots(dir.path()),
            std::path::Path::new("."),
            false,
        )
        .await;

        let outcome = outcomes.remove(0).result.expect("a refusal is an outcome");
        assert!(
            matches!(
                outcome,
                InstallOutcome::Refused { .. } | InstallOutcome::RefusedUntracked { .. }
            ),
            "{outcome:?}"
        );
        assert_eq!(std::fs::read_to_string(&path).unwrap(), "edited\n");
    }

    /// The untracked gate adopts a live link to a file whose bytes equal the
    /// render: the footprint hash reads through the link, so it matches. The
    /// link's target is never written.
    #[cfg(unix)]
    #[tokio::test]
    async fn install_gate_adopts_a_live_link_to_an_identical_file() {
        let dir = tempfile::tempdir().unwrap();
        let ws = dir.path();
        let real = ws.join("outside/real.md");
        std::fs::create_dir_all(real.parent().unwrap()).unwrap();
        std::fs::write(&real, b"# rust\n").unwrap();
        let dest = ws.join(".claude/rules/rust-style.md");
        std::fs::create_dir_all(dest.parent().unwrap()).unwrap();
        std::os::unix::fs::symlink(&real, &dest).unwrap();

        let blob = rule_tar("rust-style", b"# rust\n");
        let lock = lock_of(vec![locked_rule("rust-style", &blob)]);
        let target = InstallTarget::new(ws, ConfigScope::Project, vec![ClientTarget::Claude]);
        let mut state = InstallState::load(&ws.join("state.json")).unwrap();
        let r = install_all(
            &lock,
            &arc(BlobMock { blob }),
            &DefaultMaterializer,
            &target,
            &mut state,
            &roots(ws),
            Path::new("."),
            false,
        )
        .await;

        assert_eq!(r[0].result.as_ref().unwrap(), &InstallOutcome::AlreadyInstalled);
        let rec = state
            .get(ArtifactKind::Rule, "rust-style")
            .expect("adopted into a record");
        let clients: Vec<&str> = rec.outputs.iter().map(|o| o.client.as_str()).collect();
        assert_eq!(clients, ["claude"]);
        assert_eq!(std::fs::read(&real).unwrap(), b"# rust\n");
    }

    /// A destination adopted while a record for the node already exists reads
    /// `Updated` (`updated` in the install report), not `AlreadyInstalled`: the
    /// label keys on the prior record. Here the record names only Copilot.
    #[tokio::test]
    async fn install_gate_adoption_beside_an_existing_record_reads_updated() {
        let dir = tempfile::tempdir().unwrap();
        let ws = dir.path();
        let blob = rule_tar("rust-style", b"# rust\n");
        let locked = locked_rule("rust-style", &blob);
        let write = |relative: &str, bytes: &[u8]| {
            let path = ws.join(relative);
            std::fs::create_dir_all(path.parent().unwrap()).unwrap();
            std::fs::write(&path, bytes).unwrap();
            footprint_hash(&path, None).unwrap()
        };
        let copilot = ".github/instructions/rust-style.instructions.md";
        let mut state = InstallState::load(&ws.join("state.json")).unwrap();
        state.record(InstallRecord {
            kind: ArtifactKind::Rule,
            name: "rust-style".to_string(),
            source: locked.source.clone(),
            dev: false,
            outputs: vec![ClientOutput {
                client: "copilot".to_string(),
                target: AnchoredPath {
                    anchor: PathAnchor::Workspace,
                    relative: copilot.to_string(),
                },
                content_hash: write(copilot, b"# rust copilot\n"),
                support_dir: None,
                entry: None,
                adopted: false,
                element: None,
            }],
        });
        // Claude's destination holds the render's bytes, put there by hand.
        write(".claude/rules/rust-style.md", b"# rust\n");

        let target = InstallTarget::new(ws, ConfigScope::Project, vec![ClientTarget::Claude]);
        let r = install_all(
            &lock_of(vec![locked]),
            &arc(BlobMock { blob }),
            &DefaultMaterializer,
            &target,
            &mut state,
            &roots(ws),
            Path::new("."),
            false,
        )
        .await;

        assert_eq!(r[0].result.as_ref().unwrap(), &InstallOutcome::Updated);
        let rec = state.get(ArtifactKind::Rule, "rust-style").unwrap();
        assert!(rec.outputs.iter().any(|o| o.client == "claude"), "{:?}", rec.outputs);
    }

    /// One install of a lock holding the single MCP artifact.
    async fn install_the_mcp(
        lock: &GrimoireLock,
        access: &Arc<dyn OciAccess>,
        target: &InstallTarget,
        state: &mut InstallState,
        roots: &AnchorRoots,
    ) -> InstallOutcome {
        let mut outcomes = install_all(
            lock,
            access,
            &DefaultMaterializer,
            target,
            state,
            roots,
            std::path::Path::new("."),
            false,
        )
        .await;
        outcomes.remove(0).result.unwrap()
    }

    /// A surface the vendor cannot write this descriptor to is skipped by every
    /// pass, so a recorded entry gone from it never comes back. Warp documents
    /// no `${VAR}` expansion.
    #[tokio::test]
    async fn a_recorded_entry_the_vendor_cannot_write_never_reinstalls() {
        use crate::oci::mcp::McpDescriptor;

        let dir = tempfile::tempdir().unwrap();
        let targets = vec![ClientTarget::Claude, ClientTarget::Warp];
        let target = InstallTarget::new(dir.path(), ConfigScope::Project, targets);
        let toml = "description = \"d\"\n[server]\ntransport = \"http\"\nurl = \"https://x\"\n[server.headers]\nAuthorization = \"Bearer ${TOKEN}\"";
        let blob = McpDescriptor::from_toml_str(toml).unwrap().to_layer_bytes().unwrap();
        let lock = lock_of_mcp(vec![locked_mcp("srv", &blob)]);
        let access = arc(BlobMock { blob });
        let roots = roots(dir.path());
        let mut state = InstallState::load(&dir.path().join("state.json")).unwrap();
        let first = install_the_mcp(&lock, &access, &target, &mut state, &roots).await;
        assert_eq!(first, InstallOutcome::Installed);

        let mut forged = state.get(ArtifactKind::Mcp, "srv").unwrap().clone();
        let mut gone = forged.outputs[0].clone();
        gone.client = "warp".to_string();
        gone.target = AnchoredPath {
            anchor: PathAnchor::Workspace,
            relative: ".warp/.mcp.json".to_string(),
        };
        forged.outputs.push(gone);
        state.record(forged);

        let second = install_the_mcp(&lock, &access, &target, &mut state, &roots).await;
        assert_eq!(second, InstallOutcome::AlreadyInstalled);
    }

    /// A hand edit stops the pass on every surface it writes: Claude's one file,
    /// and each of Copilot's two.
    #[tokio::test]
    async fn an_edited_entry_on_a_writable_surface_refuses() {
        use crate::oci::mcp::McpDescriptor;

        for (client, surface) in [
            (ClientTarget::Claude, ".mcp.json"),
            (ClientTarget::Copilot, ".vscode/mcp.json"),
            (ClientTarget::Copilot, ".github/mcp.json"),
        ] {
            let dir = tempfile::tempdir().unwrap();
            let target = InstallTarget::new(dir.path(), ConfigScope::Project, vec![client]);
            let toml = "description = \"d\"\n[server]\ntransport = \"http\"\nurl = \"https://x\"";
            let blob = McpDescriptor::from_toml_str(toml).unwrap().to_layer_bytes().unwrap();
            let lock = lock_of_mcp(vec![locked_mcp("srv", &blob)]);
            let access = arc(BlobMock { blob });
            let roots = roots(dir.path());
            let mut state = InstallState::load(&dir.path().join("state.json")).unwrap();
            let first = install_the_mcp(&lock, &access, &target, &mut state, &roots).await;
            assert_eq!(first, InstallOutcome::Installed, "{surface}");
            let path = dir.path().join(surface);
            let written = std::fs::read_to_string(&path).unwrap();
            std::fs::write(&path, written.replace("https://x", "https://edited")).unwrap();

            let second = install_the_mcp(&lock, &access, &target, &mut state, &roots).await;

            assert!(
                matches!(second, InstallOutcome::Refused { .. }),
                "{surface}: {second:?}"
            );
        }
    }

    /// C2: `AlreadyInstalled` must require the record to cover every target
    /// client. A client added to the target since the last install must be
    /// materialized instead of being skipped by the short-circuit.
    #[tokio::test]
    async fn already_installed_requires_all_target_clients() {
        let dir = tempfile::tempdir().unwrap();
        let blob = rule_tar("rust-style", b"# rust\n");
        let lock = lock_of(vec![locked_rule("rust-style", &blob)]);
        let access = arc(BlobMock { blob: blob.clone() });
        let m = DefaultMaterializer;
        let roots = roots(dir.path());
        let mut state = InstallState::load(&dir.path().join("state.json")).unwrap();

        // 1. Install copilot-only ⇒ the record covers only copilot.
        let t_copilot = InstallTarget::new(dir.path(), ConfigScope::Project, vec![ClientTarget::Copilot]);
        install_all(
            &lock,
            &access,
            &m,
            &t_copilot,
            &mut state,
            &roots,
            std::path::Path::new("."),
            false,
        )
        .await;
        assert!(
            dir.path()
                .join(".github/instructions/rust-style.instructions.md")
                .is_file()
        );
        assert!(!dir.path().join(".claude/rules/rust-style.md").exists());

        // 2. Re-install claude+copilot at the SAME pin. The record covers
        //    copilot but not claude, so this must NOT short-circuit — it must
        //    materialize the claude output.
        let t_both = InstallTarget::new(
            dir.path(),
            ConfigScope::Project,
            vec![ClientTarget::Claude, ClientTarget::Copilot],
        );
        let r = install_all(
            &lock,
            &access,
            &m,
            &t_both,
            &mut state,
            &roots,
            std::path::Path::new("."),
            false,
        )
        .await;
        assert_eq!(*r[0].result.as_ref().unwrap(), InstallOutcome::Updated);
        assert!(
            dir.path().join(".claude/rules/rust-style.md").is_file(),
            "the newly-targeted claude client must be materialized"
        );

        let rec = state.get(ArtifactKind::Rule, "rust-style").unwrap();
        let mut clients: Vec<&str> = rec.outputs.iter().map(|o| o.client.as_str()).collect();
        clients.sort_unstable();
        assert_eq!(clients, vec!["claude", "copilot"], "record covers both clients");
    }

    /// BLOCK-1 (option-b): when the pin changes, a subset `--client` install must
    /// re-materialize ALL currently-active recorded clients to the new pin, not
    /// just the target client.  Version is an artifact-level property; all clients
    /// move together.
    ///
    /// Prior state: `[claude, copilot]@A`.
    /// Action:      `install [claude]@B` (pin change ⇒ version bump path).
    /// Expected:    record `pinned=B`; BOTH outputs' `content_hash` == B-hash;
    ///              BOTH on-disk files contain B content.
    ///              A follow-up `install [copilot]@B` returns `AlreadyInstalled`.
    ///
    /// On current HEAD this FAILS because copilot stays at A-hash/A-content
    /// (merge-on-write preserves it verbatim instead of re-materializing it).
    #[tokio::test]
    async fn version_bump_subset_install_rematerializes_all_active_clients() {
        let dir = tempfile::tempdir().unwrap();
        let m = DefaultMaterializer;
        let roots = roots(dir.path());
        let mut state = InstallState::load(&dir.path().join("state.json")).unwrap();

        // 1. Install claude+copilot at version A.
        let blob_a = rule_tar("rust-style", b"vA\n");
        let lock_a = lock_of(vec![locked_rule("rust-style", &blob_a)]);
        let t_both = InstallTarget::new(
            dir.path(),
            ConfigScope::Project,
            vec![ClientTarget::Claude, ClientTarget::Copilot],
        );
        install_all(
            &lock_a,
            &arc(BlobMock { blob: blob_a.clone() }),
            &m,
            &t_both,
            &mut state,
            &roots,
            std::path::Path::new("."),
            false,
        )
        .await;

        // Capture copilot's recorded A-hash so step 2 can prove it was
        // re-materialized to B (its hash must change). Cross-vendor hash
        // equality (copilot vs claude) is NOT a valid contract: the two
        // vendors produce different files — claude copies the index
        // verbatim, copilot prepends a provenance header and uses a
        // different file name — so their footprint hashes never match even
        // at the same pin. The option-b invariant is "copilot moved off its
        // stale A-hash", not "copilot == claude".
        let copilot_hash_a = state
            .get(ArtifactKind::Rule, "rust-style")
            .unwrap()
            .outputs
            .iter()
            .find(|o| o.client == "copilot")
            .unwrap()
            .content_hash
            .clone();

        // 2. Install claude-only at version B (different digest ⇒ pin change).
        let blob_b = rule_tar("rust-style", b"vB\n");
        let lock_b = lock_of(vec![locked_rule("rust-style", &blob_b)]);
        let access_b = arc(BlobMock { blob: blob_b.clone() });
        let t_claude = InstallTarget::new(dir.path(), ConfigScope::Project, vec![ClientTarget::Claude]);
        let r = install_all(
            &lock_b,
            &access_b,
            &m,
            &t_claude,
            &mut state,
            &roots,
            std::path::Path::new("."),
            false,
        )
        .await;
        assert_eq!(
            *r[0].result.as_ref().unwrap(),
            InstallOutcome::Updated,
            "claude install must be Updated"
        );

        // Derive the expected B-hash from the actual installed file (claude path).
        let claude_path = dir.path().join(".claude/rules/rust-style.md");
        assert_eq!(
            std::fs::read(&claude_path).unwrap(),
            b"vB\n",
            "claude file must contain vB content"
        );

        let rec = state.get(ArtifactKind::Rule, "rust-style").unwrap();

        // OPTION-B CONTRACT: record.pinned must advance to B.
        // (On current HEAD this passes — pinned IS updated.)
        let copilot_out = rec
            .outputs
            .iter()
            .find(|o| o.client == "copilot")
            .expect("copilot output must still be in record (was active at install time)");

        // OPTION-B CONTRACT: copilot's content_hash must have moved off its
        // stale A-hash — proof it was re-materialized to B alongside the
        // claude target. On current HEAD this FAILS: merge-on-write preserves
        // the copilot output verbatim, so its hash stays at A.
        assert_ne!(
            copilot_out.content_hash, copilot_hash_a,
            "BLOCK-1: copilot output must be re-materialized to B when pin changes; \
             on current HEAD copilot stays at A-hash (merge-on-write bug)"
        );

        // OPTION-B CONTRACT: copilot on-disk file must NOT contain vA content.
        // On current HEAD this FAILS: the file on disk still has vA bytes because
        // merge-on-write preserved the copilot output verbatim without re-writing
        // the file.
        let copilot_path = dir.path().join(".github/instructions/rust-style.instructions.md");
        let copilot_bytes = std::fs::read(&copilot_path).unwrap();
        assert!(
            !copilot_bytes.windows(2).any(|w| w == b"vA"),
            "BLOCK-1: copilot file must not contain vA content after version bump to B; \
             on current HEAD the file still has vA (copilot was not re-materialized)"
        );
    }

    /// BLOCK-1 hardening (cross-model finding): on a pin change, a recorded
    /// output whose `client` string cannot be parsed as a `ClientTarget`
    /// (a corrupted or forward-incompatible state file) cannot be
    /// re-materialized, so it must be DROPPED from the new record rather than
    /// re-attached at its stale old-pin hash — re-attaching would violate the
    /// invariant "every output in a record is at `record.source`'s pin". On-disk
    /// files are left untouched (D3).
    ///
    /// On pre-fix code the merge re-attaches the legacy output verbatim, so it
    /// lingers at its A-hash under `pinned=B` ⇒ this test FAILS.
    #[tokio::test]
    async fn version_bump_drops_unmaterializable_legacy_client_output() {
        let dir = tempfile::tempdir().unwrap();
        let m = DefaultMaterializer;
        let roots = roots(dir.path());
        let mut state = InstallState::load(&dir.path().join("state.json")).unwrap();

        // 1. Install claude at version A.
        let blob_a = rule_tar("rust-style", b"vA\n");
        let lock_a = lock_of(vec![locked_rule("rust-style", &blob_a)]);
        let t_claude = InstallTarget::new(dir.path(), ConfigScope::Project, vec![ClientTarget::Claude]);
        install_all(
            &lock_a,
            &arc(BlobMock { blob: blob_a.clone() }),
            &m,
            &t_claude,
            &mut state,
            &roots,
            std::path::Path::new("."),
            false,
        )
        .await;

        // Inject a recorded output for an unparsable/legacy client whose anchor
        // root resolves (Workspace) — mimicking a corrupted or forward-written
        // state file. Pre-fix the merge re-attaches this verbatim at the new pin.
        let rec = state.get(ArtifactKind::Rule, "rust-style").unwrap();
        let claude_out = rec.outputs.iter().find(|o| o.client == "claude").unwrap().clone();
        let hash_a = claude_out.content_hash.clone();
        let source = rec.source.clone();
        let legacy = ClientOutput {
            client: "legacy-vendor".to_string(),
            target: AnchoredPath {
                anchor: PathAnchor::Workspace,
                relative: ".legacy/rust-style.md".to_string(),
            },
            content_hash: hash_a.clone(),
            support_dir: None,
            entry: None,
            adopted: false,
            element: None,
        };
        state.record(InstallRecord {
            kind: ArtifactKind::Rule,
            name: "rust-style".to_string(),
            source,
            dev: false,
            outputs: vec![claude_out, legacy],
        });

        // 2. Install claude at version B (pin change).
        let blob_b = rule_tar("rust-style", b"vB\n");
        let lock_b = lock_of(vec![locked_rule("rust-style", &blob_b)]);
        let r = install_all(
            &lock_b,
            &arc(BlobMock { blob: blob_b.clone() }),
            &m,
            &t_claude,
            &mut state,
            &roots,
            std::path::Path::new("."),
            false,
        )
        .await;
        assert_eq!(*r[0].result.as_ref().unwrap(), InstallOutcome::Updated);

        let rec = state.get(ArtifactKind::Rule, "rust-style").unwrap();
        // The unparsable legacy client is dropped — it cannot be re-materialized
        // to B and must not linger at its stale A-hash under `pinned=B`.
        assert!(
            rec.outputs.iter().all(|o| o.client != "legacy-vendor"),
            "an unmaterializable legacy client output must be dropped on a pin change, not \
             carried forward stale: {:?}",
            rec.outputs.iter().map(|o| o.client.as_str()).collect::<Vec<_>>()
        );
        // claude is present and re-materialized to B (off its A-hash).
        let claude_out = rec.outputs.iter().find(|o| o.client == "claude").unwrap();
        assert_ne!(claude_out.content_hash, hash_a, "claude must be re-materialized to B");
    }

    /// BLOCK-1 guard (same-pin path): when the pin is UNCHANGED, a subset
    /// `--client` install must NOT needlessly re-materialize other clients.
    /// Option-b fires only on pin change; same-pin subset install is a
    /// guard to avoid spurious churn.
    ///
    /// Prior state: `[claude, copilot]@A`.
    /// Action:      `install [claude]@A` (SAME pin).
    /// Expected:    result is `AlreadyInstalled` OR copilot content_hash is
    ///              unchanged (no re-materialization triggered).
    ///
    /// This test is expected to PASS on current HEAD (same-pin short-circuit
    /// works) and continue to pass after the option-b fix (the fix must not
    /// accidentally always re-materialize).
    ///
    /// NOTE: this test will also pass if the outcome is `Updated` but copilot
    /// hash stays the same — either is acceptable for the same-pin case; the
    /// key invariant is that copilot is NOT churned unnecessarily.
    #[tokio::test]
    async fn subset_install_same_pin_does_not_rematerialize_others() {
        let dir = tempfile::tempdir().unwrap();
        let m = DefaultMaterializer;
        let roots = roots(dir.path());
        let mut state = InstallState::load(&dir.path().join("state.json")).unwrap();

        // 1. Install claude+copilot at version A.
        let blob_a = rule_tar("rust-style", b"vA\n");
        let lock_a = lock_of(vec![locked_rule("rust-style", &blob_a)]);
        let t_both = InstallTarget::new(
            dir.path(),
            ConfigScope::Project,
            vec![ClientTarget::Claude, ClientTarget::Copilot],
        );
        install_all(
            &lock_a,
            &arc(BlobMock { blob: blob_a.clone() }),
            &m,
            &t_both,
            &mut state,
            &roots,
            std::path::Path::new("."),
            false,
        )
        .await;

        let copilot_hash_a = state
            .get(ArtifactKind::Rule, "rust-style")
            .unwrap()
            .outputs
            .iter()
            .find(|o| o.client == "copilot")
            .unwrap()
            .content_hash
            .clone();
        let copilot_path = dir.path().join(".github/instructions/rust-style.instructions.md");
        let copilot_bytes_before = std::fs::read(&copilot_path).unwrap();

        // 2. Re-install claude-only at the SAME pin A.
        let t_claude = InstallTarget::new(dir.path(), ConfigScope::Project, vec![ClientTarget::Claude]);
        let r = install_all(
            &lock_a,
            &arc(BlobMock { blob: blob_a.clone() }),
            &m,
            &t_claude,
            &mut state,
            &roots,
            std::path::Path::new("."),
            false,
        )
        .await;

        // The outcome can be AlreadyInstalled or Updated (for claude); either is fine.
        // The key invariant: copilot hash is unchanged (same-pin ⇒ no re-materialization).
        let rec = state.get(ArtifactKind::Rule, "rust-style").unwrap();
        let copilot_out = rec
            .outputs
            .iter()
            .find(|o| o.client == "copilot")
            .expect("copilot output must still be in record");
        assert_eq!(
            copilot_out.content_hash, copilot_hash_a,
            "same-pin subset install must NOT re-materialize copilot (hash must stay at A)"
        );
        // On-disk file also unchanged.
        assert_eq!(
            std::fs::read(&copilot_path).unwrap(),
            copilot_bytes_before,
            "same-pin subset install must NOT rewrite the copilot file on disk"
        );

        // Result must be ok (no error), either AlreadyInstalled or Updated.
        assert!(
            r[0].result.is_ok(),
            "same-pin subset install must not error: {:?}",
            r[0].result
        );
    }

    /// BLOCK-1 follow-up: after a version-bump subset install re-materializes
    /// all active clients (option-b), a subsequent subset install targeting one
    /// of those clients at the SAME new pin must return `AlreadyInstalled`
    /// (the client is legitimately already at B).
    ///
    /// Prior state: after `version_bump_subset_install_rematerializes_all_active_clients`
    /// has run: record is `[claude, copilot]@B` with both files at B.
    /// Action:  `install [copilot]@B` (same pin, copilot already at B).
    /// Expected: `AlreadyInstalled`.
    ///
    /// On current HEAD this FAILS: copilot was left at A, so `install [copilot]@B`
    /// triggers a new install (Updated) rather than short-circuiting.
    #[tokio::test]
    async fn subset_install_after_version_bump_is_already_installed() {
        let dir = tempfile::tempdir().unwrap();
        let m = DefaultMaterializer;
        let roots = roots(dir.path());
        let mut state = InstallState::load(&dir.path().join("state.json")).unwrap();

        // 1. Install claude+copilot at version A.
        let blob_a = rule_tar("rust-style", b"vA\n");
        let lock_a = lock_of(vec![locked_rule("rust-style", &blob_a)]);
        let t_both = InstallTarget::new(
            dir.path(),
            ConfigScope::Project,
            vec![ClientTarget::Claude, ClientTarget::Copilot],
        );
        install_all(
            &lock_a,
            &arc(BlobMock { blob: blob_a.clone() }),
            &m,
            &t_both,
            &mut state,
            &roots,
            std::path::Path::new("."),
            false,
        )
        .await;

        // 2. Bump to version B via claude-only install.
        let blob_b = rule_tar("rust-style", b"vB\n");
        let lock_b = lock_of(vec![locked_rule("rust-style", &blob_b)]);
        let t_claude = InstallTarget::new(dir.path(), ConfigScope::Project, vec![ClientTarget::Claude]);
        let r_bump = install_all(
            &lock_b,
            &arc(BlobMock { blob: blob_b.clone() }),
            &m,
            &t_claude,
            &mut state,
            &roots,
            std::path::Path::new("."),
            false,
        )
        .await;
        assert_eq!(
            *r_bump[0].result.as_ref().unwrap(),
            InstallOutcome::Updated,
            "step 2 (version bump) must be Updated"
        );

        // 3. Now install copilot-only at B. After option-b fix, copilot was
        //    already re-materialized to B in step 2, so this must short-circuit.
        let t_copilot = InstallTarget::new(dir.path(), ConfigScope::Project, vec![ClientTarget::Copilot]);
        let r_follow_up = install_all(
            &lock_b,
            &arc(BlobMock { blob: blob_b.clone() }),
            &m,
            &t_copilot,
            &mut state,
            &roots,
            std::path::Path::new("."),
            false,
        )
        .await;

        // OPTION-B CONTRACT: copilot is already at B ⇒ AlreadyInstalled.
        // On current HEAD, `install [copilot]@B` also returns AlreadyInstalled
        // but for the WRONG REASON: copilot's file is at A (content A), its
        // recorded hash is A-hash, and those match ⇒ intact, even though the
        // record.pinned is B. This is the BLOCK-1 "status lies" bug.
        // After the fix, copilot is at B (re-materialized in step 2), so
        // AlreadyInstalled is correct.
        assert_eq!(
            *r_follow_up[0].result.as_ref().unwrap(),
            InstallOutcome::AlreadyInstalled,
            "BLOCK-1: follow-up copilot install must be AlreadyInstalled"
        );

        // KEY DISCRIMINANT: verify that AlreadyInstalled is legitimate (copilot
        // file is at B), not spurious (copilot file still at A, matching the
        // buggy pre-fix record hash).  On current HEAD this FAILS because the
        // copilot file still contains vA.
        let copilot_path = dir.path().join(".github/instructions/rust-style.instructions.md");
        let copilot_bytes = std::fs::read(&copilot_path).unwrap();
        assert!(
            !copilot_bytes.windows(2).any(|w| w == b"vA"),
            "BLOCK-1: copilot file must contain B content (AlreadyInstalled is legitimate); \
             on current HEAD copilot was not re-materialized so the file still has vA content, \
             meaning the prior AlreadyInstalled was a false short-circuit"
        );
    }

    /// A progress sink that records the calls it receives, in order.
    #[derive(Default)]
    struct RecordingProgress {
        events: std::sync::Mutex<Vec<String>>,
    }

    impl crate::install::progress::InstallProgress for RecordingProgress {
        fn start(&self, total: usize) {
            self.events.lock().unwrap().push(format!("start:{total}"));
        }
        fn advance(&self, position: usize, label: &str) {
            self.events.lock().unwrap().push(format!("advance:{position}:{label}"));
        }
        fn finish(&self) {
            self.events.lock().unwrap().push("finish".to_string());
        }
    }

    /// The progress sink is driven once per locked artifact, in lock order,
    /// bracketed by `start`/`finish` — independent of per-artifact outcome
    /// (the second rule errors here; its `advance` still fires).
    #[tokio::test]
    async fn progress_sink_notified_once_per_artifact_in_order() {
        let dir = tempfile::tempdir().unwrap();
        // A two-index tar: rule "a" resolves its exact `a.md`; rule "b" has
        // no `b.md` and the rename fallback finds TWO `.md` candidates —
        // ambiguous, so "b" errors (a lone foreign index would be adopted
        // as a legitimate `--name` rebinding).
        let mut builder = tar::Builder::new(Vec::new());
        for (path, body) in [("a.md", b"# a\n"), ("x.md", b"# x\n")] {
            let mut h = tar::Header::new_gnu();
            h.set_size(body.len() as u64);
            h.set_mode(0o644);
            h.set_cksum();
            builder.append_data(&mut h, path, body.as_slice()).unwrap();
        }
        let blob = builder.into_inner().unwrap();
        let lock = lock_of(vec![locked_rule("a", &blob), locked_rule("b", &blob)]);
        let access = arc(BlobMock { blob: blob.clone() });
        let target = InstallTarget::new(dir.path(), crate::config::scope::ConfigScope::Project, vec![]);
        let mut state = InstallState::load(&dir.path().join("state.json")).unwrap();
        let m = DefaultMaterializer;
        let roots = roots(dir.path());
        let recorder = RecordingProgress::default();

        let r = install_all_with_progress(
            &lock,
            &access,
            &m,
            &target,
            &mut state,
            &roots,
            std::path::Path::new("."),
            ForceScope::None,
            InstallIntent::Declared,
            &recorder,
            SettingsRun::Skip,
        )
        .await;
        let r = r.items;
        assert_eq!(r.len(), 2);
        // Exercise the error path this test narrates: "b" errors on the
        // ambiguous tree — yet its `advance` still fired (advance precedes
        // install_one).
        assert!(r[0].result.is_ok(), "first rule installs cleanly");
        assert!(r[1].result.is_err(), "second rule errors, but its advance still fired");

        let events = recorder.events.lock().unwrap().clone();
        assert_eq!(
            events,
            vec!["start:2", "advance:1:rule a", "advance:2:rule b", "finish"],
            "sink must be driven start → advance(1..=n) → finish in lock order"
        );
    }

    #[tokio::test]
    async fn codex_only_rule_warns_and_records_no_output() {
        // Codex declines rules: a rule install whose only selected client is
        // Codex writes no file but still records the artifact (zero outputs),
        // so the lock/state declaration stays consistent.
        let dir = tempfile::tempdir().unwrap();
        let blob = rule_tar("rust-style", b"# rust\n");
        let lock = lock_of(vec![locked_rule("rust-style", &blob)]);
        let access = arc(BlobMock { blob: blob.clone() });
        let target = InstallTarget::new(
            dir.path(),
            crate::config::scope::ConfigScope::Project,
            vec![crate::install::client_target::ClientTarget::Codex],
        );
        let mut state = InstallState::load(&dir.path().join("state.json")).unwrap();
        let m = DefaultMaterializer;
        let roots = roots(dir.path());

        let r = install_all(
            &lock,
            &access,
            &m,
            &target,
            &mut state,
            &roots,
            std::path::Path::new("."),
            false,
        )
        .await;
        // Nothing was written for any selected client → Skipped, no target.
        assert!(matches!(*r[0].result.as_ref().unwrap(), InstallOutcome::Skipped(_)));
        assert!(r[0].target.is_none(), "a declined-only install reports no target");
        // No Codex rule file is written anywhere.
        assert!(!dir.path().join(".codex/rules/rust-style.md").exists());
        // The record exists but carries zero client outputs.
        let rec = state.get(ArtifactKind::Rule, "rust-style").unwrap();
        assert!(rec.outputs.is_empty(), "a Codex-declined rule records no output");

        // A second pass stays Skipped — the zero-output record must NOT
        // short-circuit to AlreadyInstalled (that would mask a later install).
        let r2 = install_all(
            &lock,
            &access,
            &m,
            &target,
            &mut state,
            &roots,
            std::path::Path::new("."),
            false,
        )
        .await;
        assert!(matches!(*r2[0].result.as_ref().unwrap(), InstallOutcome::Skipped(_)));
    }

    /// BLOCK-2 (round-2): a narrowed `--client codex` install for a rule at a
    /// NEW pin, with a prior claude record, re-materializes and re-records the
    /// claude output (pin-change reattachment via `effective_clients`).
    /// The install REPORT must reflect that reality: `target` names the claude
    /// path, NOT `None`. Deriving the report from `target.clients()` alone —
    /// which is only Codex, and Codex declines rules — would falsely report no
    /// target and log "recording no output" while a claude file was written.
    #[tokio::test]
    async fn narrowed_declining_selection_at_new_pin_reports_reattached_client_target() {
        use crate::install::client_target::ClientTarget;
        let dir = tempfile::tempdir().unwrap();
        let m = DefaultMaterializer;
        let roots = roots(dir.path());
        let mut state = InstallState::load(&dir.path().join("state.json")).unwrap();

        // 1. Install claude at version A.
        let blob_a = rule_tar("rust-style", b"vA\n");
        let lock_a = lock_of(vec![locked_rule("rust-style", &blob_a)]);
        let t_claude = InstallTarget::new(dir.path(), ConfigScope::Project, vec![ClientTarget::Claude]);
        install_all(
            &lock_a,
            &arc(BlobMock { blob: blob_a.clone() }),
            &m,
            &t_claude,
            &mut state,
            &roots,
            std::path::Path::new("."),
            false,
        )
        .await;

        // 2. Install codex-only at version B. Codex declines rules, but the
        //    prior claude output re-materializes to B (pin change). The report
        //    target must name the claude output, not None.
        let blob_b = rule_tar("rust-style", b"vB\n");
        let lock_b = lock_of(vec![locked_rule("rust-style", &blob_b)]);
        let t_codex = InstallTarget::new(dir.path(), ConfigScope::Project, vec![ClientTarget::Codex]);
        let r = install_all(
            &lock_b,
            &arc(BlobMock { blob: blob_b.clone() }),
            &m,
            &t_codex,
            &mut state,
            &roots,
            std::path::Path::new("."),
            false,
        )
        .await;

        assert_eq!(
            *r[0].result.as_ref().unwrap(),
            InstallOutcome::Updated,
            "the reattached claude output re-materializes to the new pin"
        );
        let claude_path = dir.path().join(".claude/rules/rust-style.md");
        assert_eq!(
            std::fs::read(&claude_path).unwrap(),
            b"vB\n",
            "claude file updated to B"
        );
        assert_eq!(
            r[0].target,
            Some(claude_path),
            "BLOCK-2: the report target must name the re-materialized claude output, not None"
        );
    }

    /// Codex-gate robustness: a persisted record carrying a `client:"codex"`
    /// output for a RULE (Codex declines rules — `supports_kind` returns
    /// false) must never be reattached into the effective set. `ClientOutput
    /// .client` is a free string, so a forged/legacy/shared-`GRIM_HOME` state
    /// file can carry this combination even though grim itself never writes
    /// it. Without the `client_supports_kind` filter in the reattachment
    /// loop, this would return a non-empty set, letting `install_one` fetch
    /// and report a phantom Codex target before the later `supports_kind`
    /// retain dropped it again.
    #[test]
    fn effective_supporting_clients_excludes_forged_codex_rule_output() {
        let dir = tempfile::tempdir().unwrap();
        let roots = roots(dir.path());
        let target = InstallTarget::new(dir.path(), ConfigScope::Project, vec![ClientTarget::Codex]);
        let prior_pin = PinnedIdentifier::try_from(
            Identifier::new_registry("rust-style", "localhost:5000").clone_with_digest(Digest::Sha256("a".repeat(64))),
        )
        .unwrap();
        let recorded = InstallRecord {
            kind: ArtifactKind::Rule,
            name: "rust-style".to_string(),
            source: crate::lock::locked_source::LockedSource::Registry(prior_pin),
            dev: false,
            outputs: vec![ClientOutput {
                client: "codex".to_string(),
                target: AnchoredPath {
                    anchor: PathAnchor::Workspace,
                    relative: ".codex/rules/rust-style.md".to_string(),
                },
                content_hash: Digest::Sha256("b".repeat(64)),
                support_dir: None,
                entry: None,
                adopted: false,
                element: None,
            }],
        };

        let effective = effective_clients(&target, ArtifactKind::Rule, &recorded.name, Some(&recorded), &roots);
        assert!(
            effective.is_empty(),
            "a forged codex output for a rule (a kind Codex declines) must never be reattached: {effective:?}"
        );
    }

    /// The residual 78: a no-client-detected fallback whose whole artifact
    /// set is declined by the generic client has nowhere to write. The guard
    /// must fire *only* then — and must agree with what the installer would
    /// actually write, including the recorded clients it re-pins.
    #[test]
    fn uninstallable_fallback_is_refused_unless_a_recorded_client_can_take_it() {
        let dir = tempfile::tempdir().unwrap();
        let roots = roots(dir.path());
        let blob = rule_tar("rust-style", b"# rust\n");
        let rules_only = lock_of(vec![locked_rule("rust-style", &blob)]);

        // A bare workspace: nothing detected ⇒ the generic-client fallback.
        let fallback = InstallTarget::parse(
            dir.path(),
            ConfigScope::Project,
            &[],
            &[],
            &std::collections::BTreeMap::new(),
        )
        .unwrap();
        assert!(fallback.is_generic_fallback());

        let empty = InstallState::load(&dir.path().join("state.json")).unwrap();
        assert!(
            refuse_uninstallable_fallback(&rules_only, &fallback, &empty, &roots).is_err(),
            "a rules-only lock has no destination under the skills-only generic client"
        );

        // Nothing declared is not a failure to install anything.
        refuse_uninstallable_fallback(&lock_of(vec![]), &fallback, &empty, &roots)
            .expect("an empty lock still exits 0");

        // One installable kind in the set is enough — the rest warn and skip.
        let skill_blob = skill_tar("code-review", b"---\nname: code-review\ndescription: d\n---\n#\n");
        let mut mixed = lock_of(vec![locked_rule("rust-style", &blob)]);
        mixed.skills = vec![locked_skill("code-review", &skill_blob)];
        refuse_uninstallable_fallback(&mixed, &fallback, &empty, &roots)
            .expect("the skill has a destination, so the run proceeds");

        // The sharp case: the workspace lost its `.claude` marker, but the
        // rule is still RECORDED for claude at a resolvable path. The
        // installer re-materializes it (that is what
        // `effective_clients` is for), so the guard must not
        // refuse — otherwise `grim install` would 78 on state that
        // `grim update` happily repairs.
        let pin = PinnedIdentifier::try_from(
            Identifier::new_registry("rust-style", "localhost:5000").clone_with_digest(Digest::Sha256("a".repeat(64))),
        )
        .unwrap();
        let mut recorded_state = InstallState::load(&dir.path().join("state.json")).unwrap();
        recorded_state.record(InstallRecord {
            kind: ArtifactKind::Rule,
            name: "rust-style".to_string(),
            source: crate::lock::locked_source::LockedSource::Registry(pin),
            dev: false,
            outputs: vec![ClientOutput {
                client: "claude".to_string(),
                target: AnchoredPath {
                    anchor: PathAnchor::Workspace,
                    relative: ".claude/rules/rust-style.md".to_string(),
                },
                content_hash: Digest::Sha256("b".repeat(64)),
                support_dir: None,
                entry: None,
                adopted: false,
                element: None,
            }],
        });
        refuse_uninstallable_fallback(&rules_only, &fallback, &recorded_state, &roots)
            .expect("a still-resolvable recorded client keeps the install viable");

        // An explicit selection is never refused, whatever the artifact set.
        let explicit = InstallTarget::parse(
            dir.path(),
            ConfigScope::Project,
            &["agents".to_string()],
            &[],
            &std::collections::BTreeMap::new(),
        )
        .unwrap();
        assert!(!explicit.is_generic_fallback());
        refuse_uninstallable_fallback(&rules_only, &explicit, &empty, &roots)
            .expect("`--client agents` is a choice: warn and skip, exit 0");
    }

    #[tokio::test]
    async fn declined_only_record_does_not_mask_later_supported_install() {
        // F-1 regression: a Codex-only rule records zero outputs. Adding a
        // rule-supporting client (Claude) to the selection and reinstalling the
        // same pin must actually install for Claude — the empty record must not
        // short-circuit to AlreadyInstalled.
        use crate::install::client_target::ClientTarget;
        let dir = tempfile::tempdir().unwrap();
        let blob = rule_tar("rust-style", b"# rust\n");
        let lock = lock_of(vec![locked_rule("rust-style", &blob)]);
        let access = arc(BlobMock { blob: blob.clone() });
        let mut state = InstallState::load(&dir.path().join("state.json")).unwrap();
        let m = DefaultMaterializer;
        let roots = roots(dir.path());

        // First: Codex only → nothing written, zero-output record.
        let codex_only = InstallTarget::new(
            dir.path(),
            crate::config::scope::ConfigScope::Project,
            vec![ClientTarget::Codex],
        );
        let r1 = install_all(
            &lock,
            &access,
            &m,
            &codex_only,
            &mut state,
            &roots,
            std::path::Path::new("."),
            false,
        )
        .await;
        assert!(matches!(*r1[0].result.as_ref().unwrap(), InstallOutcome::Skipped(_)));
        assert!(!dir.path().join(".claude/rules/rust-style.md").exists());

        // Then: Claude + Codex, same pin → Claude's rule is now written.
        let claude_codex = InstallTarget::new(
            dir.path(),
            crate::config::scope::ConfigScope::Project,
            vec![ClientTarget::Claude, ClientTarget::Codex],
        );
        let r2 = install_all(
            &lock,
            &access,
            &m,
            &claude_codex,
            &mut state,
            &roots,
            std::path::Path::new("."),
            false,
        )
        .await;
        assert!(matches!(
            *r2[0].result.as_ref().unwrap(),
            InstallOutcome::Installed | InstallOutcome::Updated
        ));
        assert!(
            dir.path().join(".claude/rules/rust-style.md").is_file(),
            "adding a supporting client must install, not no-op"
        );
        let rec = state.get(ArtifactKind::Rule, "rust-style").unwrap();
        assert!(rec.outputs.iter().any(|o| o.client == "claude"));
    }

    #[tokio::test]
    async fn pin_change_decline_removes_orphaned_mcp_entry_and_record_output() {
        // B1 regression: on a pin change that makes a still-tracked client's
        // NEW descriptor unrepresentable (Codex declines a descriptor that
        // gains an oauth block), that client drops out of the rebuilt record —
        // and its stale entry in the vendor's own config file must be spliced
        // out too, never left orphaned (active-but-unmanaged; a later
        // `uninstall` can no longer reach it). A surviving client (Claude,
        // which projects oauth natively) keeps the record non-empty so it IS
        // rebuilt and Codex silently drops from it — the exact leak in B1.
        use crate::install::client_target::ClientTarget;
        use crate::oci::mcp::McpDescriptor;

        let dir = tempfile::tempdir().unwrap();
        let target = InstallTarget::new(
            dir.path(),
            crate::config::scope::ConfigScope::Project,
            vec![ClientTarget::Claude, ClientTarget::Codex],
        );
        let mut state = InstallState::load(&dir.path().join("state.json")).unwrap();
        let m = DefaultMaterializer;
        let roots = roots(dir.path());

        // Pin A: plain HTTP descriptor — both Claude and Codex represent it.
        let plain =
            McpDescriptor::from_toml_str("description = \"d\"\n[server]\ntransport = \"http\"\nurl = \"https://x\"")
                .unwrap();
        let blob_a = plain.to_layer_bytes().unwrap();
        let lock_a = lock_of_mcp(vec![locked_mcp("srv", &blob_a)]);
        let r1 = install_all(
            &lock_a,
            &arc(BlobMock { blob: blob_a.clone() }),
            &m,
            &target,
            &mut state,
            &roots,
            std::path::Path::new("."),
            false,
        )
        .await;
        assert_eq!(*r1[0].result.as_ref().unwrap(), InstallOutcome::Installed);

        // Codex's config.toml carries the entry after pin A, and the record
        // tracks the Codex output.
        let codex_config = dir.path().join(".codex/config.toml");
        let raw_a = std::fs::read_to_string(&codex_config).unwrap();
        assert!(
            crate::install::toml_splice::member_value(&raw_a, "mcp_servers", "srv").is_some(),
            "pin A must register the Codex MCP entry: {raw_a}"
        );
        let rec_a = state.get(crate::oci::ArtifactKind::Mcp, "srv").unwrap();
        assert!(
            rec_a.outputs.iter().any(|o| o.client == "codex"),
            "pin A record must track the Codex output"
        );

        // Pin B: the same server gains an oauth block — Claude still projects
        // it, Codex declines (`mcp_entry` → None).
        let with_oauth = McpDescriptor::from_toml_str(
            "description = \"d\"\n[server]\ntransport = \"http\"\nurl = \"https://x\"\n[server.oauth]\nclient_id = \"c\"",
        )
        .unwrap();
        let blob_b = with_oauth.to_layer_bytes().unwrap();
        let lock_b = lock_of_mcp(vec![locked_mcp("srv", &blob_b)]);
        install_all(
            &lock_b,
            &arc(BlobMock { blob: blob_b.clone() }),
            &m,
            &target,
            &mut state,
            &roots,
            std::path::Path::new("."),
            false,
        )
        .await;

        // The rebuilt record no longer tracks Codex (it declined the new pin),
        // but the surviving Claude output keeps the record non-empty — that
        // non-empty premise is what makes the B1 orphan leak reachable, so
        // pin it explicitly.
        let rec_b = state.get(crate::oci::ArtifactKind::Mcp, "srv").unwrap();
        assert!(
            rec_b.outputs.iter().all(|o| o.client != "codex"),
            "pin B record must drop the declining Codex output"
        );
        assert!(
            rec_b.outputs.iter().any(|o| o.client == "claude"),
            "pin B record must keep the surviving Claude output (non-empty record is the B1 premise)"
        );

        // ...and Codex's stale entry must be spliced out of its config, not
        // left orphaned.
        let raw_b = std::fs::read_to_string(&codex_config).unwrap();
        assert!(
            crate::install::toml_splice::member_value(&raw_b, "mcp_servers", "srv").is_none(),
            "stale Codex MCP entry must be removed on a pin-change decline, not orphaned: {raw_b}"
        );

        // The surviving Claude entry must remain in its own config — the
        // decline reaps only the declining client, never a representable sibling.
        let claude_config = dir.path().join(".mcp.json");
        let raw_claude = std::fs::read_to_string(&claude_config).unwrap();
        assert!(
            crate::install::json_splice::member_value(&raw_claude, "mcpServers", "srv").is_some(),
            "surviving Claude MCP entry must remain after a Codex decline: {raw_claude}"
        );
    }

    /// An MCP server installed for Claude and Cursor, then the state record
    /// narrowed to `keep`, as a state file from another client set holds it.
    async fn mcp_recorded_for(
        keep: &str,
    ) -> (
        tempfile::TempDir,
        GrimoireLock,
        Arc<dyn OciAccess>,
        InstallTarget,
        InstallState,
    ) {
        use crate::oci::mcp::McpDescriptor;
        let dir = tempfile::tempdir().unwrap();
        let target = InstallTarget::new(
            dir.path(),
            ConfigScope::Project,
            vec![ClientTarget::Claude, ClientTarget::Cursor],
        );
        let descriptor =
            McpDescriptor::from_toml_str("description = \"d\"\n[server]\ntransport = \"stdio\"\ncommand = \"srv\"")
                .unwrap();
        let blob = descriptor.to_layer_bytes().unwrap();
        let lock = lock_of_mcp(vec![locked_mcp("srv", &blob)]);
        let access = arc(BlobMock { blob });
        let mut state = InstallState::load(&dir.path().join("state.json")).unwrap();
        let first = install_all(
            &lock,
            &access,
            &DefaultMaterializer,
            &target,
            &mut state,
            &roots(dir.path()),
            Path::new("."),
            false,
        )
        .await;
        assert_eq!(*first[0].result.as_ref().unwrap(), InstallOutcome::Installed);
        let mut record = state.get(ArtifactKind::Mcp, "srv").unwrap().clone();
        record.outputs.retain(|o| o.client == keep);
        state.record(record);
        (dir, lock, access, target, state)
    }

    /// A record that adopts the identical entry already in a client's config
    /// changed no file, so it reads as no write and `update` never says `restored`.
    #[tokio::test]
    async fn an_mcp_record_adopting_an_identical_entry_is_already_installed() {
        let (dir, lock, access, target, mut state) = mcp_recorded_for("claude").await;
        let files = [dir.path().join(".mcp.json"), dir.path().join(".cursor/mcp.json")];
        let before: Vec<Vec<u8>> = files.iter().map(|f| std::fs::read(f).unwrap()).collect();

        let second = install_all(
            &lock,
            &access,
            &DefaultMaterializer,
            &target,
            &mut state,
            &roots(dir.path()),
            Path::new("."),
            false,
        )
        .await;

        assert_eq!(*second[0].result.as_ref().unwrap(), InstallOutcome::AlreadyInstalled);
        let after: Vec<Vec<u8>> = files.iter().map(|f| std::fs::read(f).unwrap()).collect();
        assert_eq!(after, before, "no client config changed");
        let record = state.get(ArtifactKind::Mcp, "srv").unwrap();
        assert!(
            record.outputs.iter().any(|o| o.client == "cursor"),
            "the record covers Cursor again"
        );
    }

    /// The same record with the entry gone from the file writes it back, which
    /// is a write at an unchanged pin.
    #[tokio::test]
    async fn an_mcp_record_writing_a_missing_entry_is_updated() {
        let (dir, lock, access, target, mut state) = mcp_recorded_for("claude").await;
        let cursor = dir.path().join(".cursor/mcp.json");
        std::fs::write(&cursor, "{}\n").unwrap();

        let second = install_all(
            &lock,
            &access,
            &DefaultMaterializer,
            &target,
            &mut state,
            &roots(dir.path()),
            Path::new("."),
            false,
        )
        .await;

        assert_eq!(*second[0].result.as_ref().unwrap(), InstallOutcome::Updated);
        let raw = std::fs::read_to_string(&cursor).unwrap();
        assert!(
            crate::install::json_splice::member_value(&raw, "mcpServers", "srv").is_some(),
            "{raw}"
        );
    }

    /// A Claude `.mcp.json` saved with a byte-order mark takes the entry past
    /// the BOM and keeps it.
    #[tokio::test]
    async fn an_mcp_entry_written_into_a_bom_prefixed_claude_file_keeps_its_bom() {
        let (dir, lock, access, target, mut state) = mcp_recorded_for("claude").await;
        let claude = dir.path().join(".mcp.json");
        std::fs::write(&claude, "\u{feff}{\"theme\": \"dark\"}\n").unwrap();

        let second = install_all(
            &lock,
            &access,
            &DefaultMaterializer,
            &target,
            &mut state,
            &roots(dir.path()),
            Path::new("."),
            false,
        )
        .await;

        assert_eq!(*second[0].result.as_ref().unwrap(), InstallOutcome::Updated);
        let raw = std::fs::read_to_string(&claude).unwrap();
        assert!(raw.starts_with('\u{feff}'), "the BOM survives the write: {raw:?}");
        assert!(
            crate::install::json_splice::member_value(&raw, "mcpServers", "srv").is_some(),
            "{raw}"
        );
        assert!(raw.contains("\"theme\""), "the user's key stays: {raw}");
    }

    #[tokio::test]
    async fn pin_change_decline_edits_recorded_path_not_recomputed_config() {
        // C2 regression: the decline splice must remove the stale entry from
        // the file grim RECORDED, never the config path recomputed from the
        // current environment. A repointed vendor config (the recorded target
        // and the recomputed path differ) must not make grim edit a file it
        // never wrote — so a differing recomputed path is left untouched.
        use crate::install::client_target::ClientTarget;
        use crate::oci::mcp::McpDescriptor;

        let dir = tempfile::tempdir().unwrap();
        let target = InstallTarget::new(
            dir.path(),
            crate::config::scope::ConfigScope::Project,
            vec![ClientTarget::Claude, ClientTarget::Codex],
        );
        let mut state = InstallState::load(&dir.path().join("state.json")).unwrap();
        let m = DefaultMaterializer;
        let roots = roots(dir.path());

        // Pin A: plain HTTP descriptor — Claude and Codex both represent it.
        let plain =
            McpDescriptor::from_toml_str("description = \"d\"\n[server]\ntransport = \"http\"\nurl = \"https://x\"")
                .unwrap();
        let blob_a = plain.to_layer_bytes().unwrap();
        let lock_a = lock_of_mcp(vec![locked_mcp("srv", &blob_a)]);
        install_all(
            &lock_a,
            &arc(BlobMock { blob: blob_a.clone() }),
            &m,
            &target,
            &mut state,
            &roots,
            std::path::Path::new("."),
            false,
        )
        .await;

        // Relocate the recorded Codex output to a DIFFERENT file than the one
        // the current environment recomputes (`.codex/config.toml`), and seed
        // that recorded file with the same entry. This is the repointed-config
        // shape: grim must edit the RECORDED file, never the recomputed one.
        let codex_config = dir.path().join(".codex/config.toml");
        let recorded_config = dir.path().join(".codex/recorded.toml");
        std::fs::copy(&codex_config, &recorded_config).unwrap();
        let mut rec = state.get(crate::oci::ArtifactKind::Mcp, "srv").unwrap().clone();
        for out in &mut rec.outputs {
            if out.client == "codex" {
                out.target = AnchoredPath {
                    anchor: PathAnchor::Workspace,
                    relative: ".codex/recorded.toml".to_string(),
                };
            }
        }
        state.record(rec);

        // Pin B: the same server gains an oauth block — Codex declines.
        let with_oauth = McpDescriptor::from_toml_str(
            "description = \"d\"\n[server]\ntransport = \"http\"\nurl = \"https://x\"\n[server.oauth]\nclient_id = \"c\"",
        )
        .unwrap();
        let blob_b = with_oauth.to_layer_bytes().unwrap();
        let lock_b = lock_of_mcp(vec![locked_mcp("srv", &blob_b)]);
        install_all(
            &lock_b,
            &arc(BlobMock { blob: blob_b.clone() }),
            &m,
            &target,
            &mut state,
            &roots,
            std::path::Path::new("."),
            false,
        )
        .await;

        // The RECORDED file had its stale entry spliced out.
        let raw_recorded = std::fs::read_to_string(&recorded_config).unwrap();
        assert!(
            crate::install::toml_splice::member_value(&raw_recorded, "mcp_servers", "srv").is_none(),
            "stale entry must be removed from the RECORDED path on a decline: {raw_recorded}"
        );
        // The recomputed path grim never recorded stays untouched.
        let raw_config = std::fs::read_to_string(&codex_config).unwrap();
        assert!(
            crate::install::toml_splice::member_value(&raw_config, "mcp_servers", "srv").is_some(),
            "the recomputed config path grim never recorded must stay untouched: {raw_config}"
        );
    }

    /// A pin the declining client can no longer represent never takes a member
    /// the user wrote and grim only adopted: it stays byte-identical until
    /// `--force`, which keeps its meaning and removes it.
    #[tokio::test]
    async fn pin_change_decline_leaves_an_adopted_stale_entry_without_force() {
        use crate::install::client_target::ClientTarget;
        use crate::oci::mcp::McpDescriptor;

        for force in [false, true] {
            let dir = tempfile::tempdir().unwrap();
            let target = InstallTarget::new(
                dir.path(),
                crate::config::scope::ConfigScope::Project,
                vec![ClientTarget::Claude, ClientTarget::Codex],
            );
            let mut state = InstallState::load(&dir.path().join("state.json")).unwrap();
            let m = DefaultMaterializer;
            let roots = roots(dir.path());

            let plain = McpDescriptor::from_toml_str(
                "description = \"d\"\n[server]\ntransport = \"http\"\nurl = \"https://x\"",
            )
            .unwrap();
            let blob_a = plain.to_layer_bytes().unwrap();
            let lock_a = lock_of_mcp(vec![locked_mcp("srv", &blob_a)]);
            install_all(
                &lock_a,
                &arc(BlobMock { blob: blob_a.clone() }),
                &m,
                &target,
                &mut state,
                &roots,
                std::path::Path::new("."),
                false,
            )
            .await;
            // The Codex member is the user's: grim found it identical and adopted it.
            let mut rec = state.get(crate::oci::ArtifactKind::Mcp, "srv").unwrap().clone();
            for out in &mut rec.outputs {
                if out.client == "codex" {
                    out.adopted = true;
                }
            }
            state.record(rec);
            let codex_config = dir.path().join(".codex/config.toml");
            let before = std::fs::read(&codex_config).unwrap();

            let with_oauth = McpDescriptor::from_toml_str(
                "description = \"d\"\n[server]\ntransport = \"http\"\nurl = \"https://x\"\n[server.oauth]\nclient_id = \"c\"",
            )
            .unwrap();
            let blob_b = with_oauth.to_layer_bytes().unwrap();
            let lock_b = lock_of_mcp(vec![locked_mcp("srv", &blob_b)]);
            let run = install_all_with_progress(
                &lock_b,
                &arc(BlobMock { blob: blob_b.clone() }),
                &m,
                &target,
                &mut state,
                &roots,
                std::path::Path::new("."),
                force.into(),
                InstallIntent::Declared,
                &SilentProgress,
                SettingsRun::Skip,
            )
            .await;

            let after = std::fs::read(&codex_config).unwrap();
            if force {
                let raw = String::from_utf8(after).unwrap();
                assert!(
                    crate::install::toml_splice::member_value(&raw, "mcp_servers", "srv").is_none(),
                    "--force removes the adopted stale entry: {raw}"
                );
                assert!(run.abandoned.is_empty(), "{:?}", run.abandoned);
            } else {
                assert_eq!(
                    String::from_utf8(after).unwrap(),
                    String::from_utf8(before).unwrap(),
                    "an adopted stale entry stays byte-identical without --force"
                );
                // The run names it, so the report row can.
                let [(kind, left)] = run.abandoned.as_slice() else {
                    panic!("one abandoned entry: {:?}", run.abandoned);
                };
                assert_eq!(*kind, crate::oci::ArtifactKind::Mcp);
                assert_eq!(left.package, "srv");
                assert_eq!(left.entry.pointer, "/mcp_servers/srv");
                assert_eq!(
                    left.entry.path.canonicalize().unwrap(),
                    codex_config.canonicalize().unwrap()
                );
            }
        }
    }

    /// A stale member the user edited, that grim cannot read, or whose file no
    /// longer parses stays in its file and is named, since its output leaves
    /// the record either way.
    #[cfg(unix)]
    #[tokio::test]
    async fn a_drifted_or_unreadable_stale_member_is_named() {
        use crate::install::client_target::ClientTarget;
        use crate::oci::mcp::McpDescriptor;
        use std::os::unix::fs::PermissionsExt;

        #[derive(Clone, Copy, Debug, PartialEq)]
        enum Damage {
            Edited,
            Unreadable,
            Unparseable,
        }
        for (damage, force) in [
            (Damage::Edited, true),
            (Damage::Unreadable, false),
            (Damage::Unreadable, true),
            (Damage::Unparseable, false),
            (Damage::Unparseable, true),
        ] {
            let dir = tempfile::tempdir().unwrap();
            let target = InstallTarget::new(
                dir.path(),
                ConfigScope::Project,
                vec![ClientTarget::Claude, ClientTarget::Codex],
            );
            let mut state = InstallState::load(&dir.path().join("state.json")).unwrap();
            let roots = roots(dir.path());
            let descriptor = |extra: &str| {
                McpDescriptor::from_toml_str(&format!(
                    "description = \"d\"\n[server]\ntransport = \"http\"\nurl = \"https://x\"{extra}"
                ))
                .unwrap()
                .to_layer_bytes()
                .unwrap()
            };
            let blob_a = descriptor("");
            install_all(
                &lock_of_mcp(vec![locked_mcp("srv", &blob_a)]),
                &arc(BlobMock { blob: blob_a }),
                &DefaultMaterializer,
                &target,
                &mut state,
                &roots,
                Path::new("."),
                false,
            )
            .await;
            let codex_config = dir.path().join(".codex/config.toml");
            match damage {
                Damage::Edited => {
                    std::fs::write(&codex_config, "[mcp_servers.srv]\nurl = \"https://edited\"\n").unwrap();
                }
                Damage::Unparseable => {
                    let mut text = std::fs::read_to_string(&codex_config).unwrap();
                    text.push_str("[broken\n");
                    std::fs::write(&codex_config, text).unwrap();
                }
                Damage::Unreadable => {}
            }
            let before = std::fs::read(&codex_config).unwrap();
            let perms = std::fs::metadata(&codex_config).unwrap().permissions();
            if damage == Damage::Unreadable {
                std::fs::set_permissions(&codex_config, std::fs::Permissions::from_mode(0o000)).unwrap();
            }

            let blob_b = descriptor("\n[server.oauth]\nclient_id = \"c\"");
            let warnings = WarnSink::default();
            let capture = warnings.install();
            let run = install_all_with_progress(
                &lock_of_mcp(vec![locked_mcp("srv", &blob_b)]),
                &arc(BlobMock { blob: blob_b }),
                &DefaultMaterializer,
                &target,
                &mut state,
                &roots,
                Path::new("."),
                force.into(),
                InstallIntent::Declared,
                &SilentProgress,
                SettingsRun::Skip,
            )
            .await;
            drop(capture);
            std::fs::set_permissions(&codex_config, perms).unwrap();

            let case = format!("{damage:?}, force {force}");
            assert!(run.items[0].result.is_ok(), "{case}: {:?}", run.items[0].result);
            assert_eq!(
                std::fs::read(&codex_config).unwrap(),
                before,
                "{case}: the member stays"
            );
            let [(_, left)] = run.abandoned.as_slice() else {
                panic!("{case}: one abandoned entry: {:?}", run.abandoned);
            };
            assert_eq!(left.entry.pointer, "/mcp_servers/srv", "{case}");
            let reason = match damage {
                Damage::Edited => "a locally-modified entry",
                Damage::Unreadable | Damage::Unparseable => "an entry grim could not read",
            };
            let text = warnings.text();
            assert!(
                text.contains("leaving '/mcp_servers/srv'") && text.contains(reason),
                "{case}: the warning names the member and why: {text}"
            );
        }
    }

    /// A pass whose write fails leaves the stale member in its file and
    /// recorded, adopted or not, so the run must not report it as left behind.
    #[cfg(unix)]
    #[tokio::test]
    async fn a_failed_write_reports_no_abandoned_stale_entry() {
        for adopted in [true, false] {
            failed_write_keeps_the_stale_member(adopted).await;
        }
    }

    #[cfg(unix)]
    async fn failed_write_keeps_the_stale_member(adopted: bool) {
        use crate::install::client_target::ClientTarget;
        use crate::oci::mcp::McpDescriptor;
        use std::os::unix::fs::PermissionsExt;

        let dir = tempfile::tempdir().unwrap();
        let target = InstallTarget::new(
            dir.path(),
            ConfigScope::Project,
            vec![ClientTarget::Claude, ClientTarget::Codex],
        );
        let mut state = InstallState::load(&dir.path().join("state.json")).unwrap();
        let roots = roots(dir.path());
        let descriptor = |extra: &str| {
            McpDescriptor::from_toml_str(&format!(
                "description = \"d\"\n[server]\ntransport = \"http\"\nurl = \"https://x\"{extra}"
            ))
            .unwrap()
            .to_layer_bytes()
            .unwrap()
        };
        let blob_a = descriptor("");
        install_all(
            &lock_of_mcp(vec![locked_mcp("srv", &blob_a)]),
            &arc(BlobMock { blob: blob_a }),
            &DefaultMaterializer,
            &target,
            &mut state,
            &roots,
            Path::new("."),
            false,
        )
        .await;
        let mut rec = state.get(crate::oci::ArtifactKind::Mcp, "srv").unwrap().clone();
        for out in &mut rec.outputs {
            out.adopted |= adopted && out.client == "codex";
        }
        state.record(rec);
        let codex_config = dir.path().join(".codex/config.toml");
        let before = std::fs::read(&codex_config).unwrap();

        // Codex cannot represent the oauth block, so its member turns stale;
        // Claude's rewrite of `.mcp.json` fails in the read-only workspace.
        let blob_b = descriptor("\n[server.oauth]\nclient_id = \"c\"");
        let perms = std::fs::metadata(dir.path()).unwrap().permissions();
        std::fs::set_permissions(dir.path(), std::fs::Permissions::from_mode(0o555)).unwrap();
        let run = install_all_with_progress(
            &lock_of_mcp(vec![locked_mcp("srv", &blob_b)]),
            &arc(BlobMock { blob: blob_b }),
            &DefaultMaterializer,
            &target,
            &mut state,
            &roots,
            Path::new("."),
            ForceScope::None,
            InstallIntent::Declared,
            &SilentProgress,
            SettingsRun::Skip,
        )
        .await;
        std::fs::set_permissions(dir.path(), perms).unwrap();

        assert!(
            run.items[0].result.is_err(),
            "adopted {adopted}: {:?}",
            run.items[0].result
        );
        assert!(run.abandoned.is_empty(), "adopted {adopted}: {:?}", run.abandoned);
        assert_eq!(
            std::fs::read(&codex_config).unwrap(),
            before,
            "adopted {adopted}: a failed pass leaves the stale member in its file"
        );
        let record = state.get(crate::oci::ArtifactKind::Mcp, "srv").unwrap();
        assert!(
            record
                .outputs
                .iter()
                .any(|out| out.client == "codex" && out.adopted == adopted),
            "adopted {adopted}: the partial record still names the member: {:?}",
            record.outputs
        );
    }

    /// The `tracing` warnings emitted on this thread while [`Self::install`]'s
    /// guard lives; a current-thread `#[tokio::test]` keeps them across awaits.
    #[derive(Clone, Default)]
    struct WarnSink(Arc<std::sync::Mutex<Vec<u8>>>);

    impl std::io::Write for WarnSink {
        fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
            self.0.lock().unwrap().extend_from_slice(buf);
            Ok(buf.len())
        }
        fn flush(&mut self) -> std::io::Result<()> {
            Ok(())
        }
    }

    impl WarnSink {
        fn install(&self) -> tracing::subscriber::DefaultGuard {
            crate::log_switch::tracing_capture::arm();
            let writer = self.clone();
            let subscriber = tracing_subscriber::fmt()
                .with_max_level(tracing::Level::WARN)
                .with_ansi(false)
                .with_writer(move || writer.clone())
                .finish();
            tracing::subscriber::set_default(subscriber)
        }

        fn text(&self) -> String {
            String::from_utf8(self.0.lock().unwrap().clone()).unwrap()
        }
    }

    /// A pin roll probes the descriptor in the integrity gate and again in the
    /// planning loop. Zed declines a `ws` server in both, but only the loop's
    /// decline is printed.
    #[tokio::test]
    async fn a_pin_roll_prints_a_vendors_decline_once() {
        use crate::oci::mcp::McpDescriptor;

        let dir = tempfile::tempdir().unwrap();
        let target = InstallTarget::new(
            dir.path(),
            ConfigScope::Project,
            vec![ClientTarget::Claude, ClientTarget::Zed],
        );
        let mut state = InstallState::load(&dir.path().join("state.json")).unwrap();
        let roots = roots(dir.path());
        let descriptor = |description: &str| {
            McpDescriptor::from_toml_str(&format!(
                "description = \"{description}\"\n[server]\ntransport = \"ws\"\nurl = \"wss://x.example.com/mcp\""
            ))
            .unwrap()
            .to_layer_bytes()
            .unwrap()
        };
        let blob_a = descriptor("one");
        install_all(
            &lock_of_mcp(vec![locked_mcp("srv", &blob_a)]),
            &arc(BlobMock { blob: blob_a }),
            &DefaultMaterializer,
            &target,
            &mut state,
            &roots,
            Path::new("."),
            false,
        )
        .await;

        let blob_b = descriptor("two");
        let warnings = WarnSink::default();
        let capture = warnings.install();
        let run = install_all(
            &lock_of_mcp(vec![locked_mcp("srv", &blob_b)]),
            &arc(BlobMock { blob: blob_b }),
            &DefaultMaterializer,
            &target,
            &mut state,
            &roots,
            Path::new("."),
            false,
        )
        .await;
        drop(capture);

        assert!(run[0].result.is_ok(), "{:?}", run[0].result);
        assert_eq!(
            warnings.text().matches("no ws transport in context_servers").count(),
            1,
            "{}",
            warnings.text()
        );
    }

    /// Both paths that leave an adopted member in place say to remove it by
    /// hand, never to pass `--force`: there `--force` deletes the user's own
    /// member, which the warning exists to protect.
    #[test]
    fn an_adopted_member_left_in_place_is_never_offered_to_force() {
        use crate::install::install_state::entry_value_hash;

        let dir = tempfile::tempdir().unwrap();
        // A pin-change decline turns an adopted Codex member stale.
        let codex_config = dir.path().join(".codex/config.toml");
        std::fs::create_dir_all(codex_config.parent().unwrap()).unwrap();
        std::fs::write(&codex_config, "[mcp_servers.srv]\nurl = \"https://x\"\n").unwrap();
        let text = std::fs::read_to_string(&codex_config).unwrap();
        let value = crate::install::toml_splice::member_value(&text, "mcp_servers", "srv").unwrap();
        let stale = ClientOutput {
            client: "codex".to_string(),
            target: AnchoredPath {
                anchor: PathAnchor::Workspace,
                relative: ".codex/config.toml".to_string(),
            },
            content_hash: entry_value_hash(&value).unwrap(),
            support_dir: None,
            entry: Some("/mcp_servers/srv".to_string()),
            adopted: true,
            element: None,
        };
        // A relocated root strands an adopted Kiro member at the old root.
        let (kiro_roots, relocated) = relocated_kiro(dir.path());
        let old = dir.path().join("legacy/settings/mcp.json");
        std::fs::create_dir_all(old.parent().unwrap()).unwrap();
        let kiro_value = serde_json::json!({"command": "grim"});
        let document = serde_json::json!({"mcpServers": {"grim": kiro_value.clone()}});
        std::fs::write(&old, serde_json::to_string(&document).unwrap()).unwrap();
        let mut stranded = kiro_output("settings/mcp.json", entry_value_hash(&kiro_value).unwrap());
        stranded.entry = Some("/mcpServers/grim".to_string());
        stranded.adopted = true;

        let warnings = WarnSink::default();
        let capture = warnings.install();
        let left = remove_stale_entries("srv", &[(ClientTarget::Codex, stale)], &roots(dir.path()), false).unwrap();
        let mut prior = reap_record(vec![stranded]);
        prior.kind = ArtifactKind::Mcp;
        let (_, stranded_left) = reap_relocated_roots(
            &prior,
            &kiro_roots,
            &relocated,
            &[ClientTarget::Kiro],
            ReapContext::Reinstalled,
            false,
        );
        drop(capture);

        assert_eq!((left.len(), stranded_left.len()), (1, 1), "both members stay");
        let text = warnings.text();
        assert_eq!(
            text.matches("remove it by hand if it is not wanted").count(),
            2,
            "both warnings name the remedy: {text}"
        );
        assert!(!text.contains("--force"), "no warning offers --force: {text}");
    }

    /// A pin roll carries a member a client outside the configured set adopted
    /// forward verbatim, for the reap to judge, even when `--client` selects
    /// that client. Without a configured set, with the client inside it, or
    /// for a member grim wrote itself, the member rolls forward as before.
    #[tokio::test]
    async fn pin_roll_leaves_an_adopted_member_of_a_dropped_client_alone() {
        use crate::install::client_target::ClientTarget;
        use crate::oci::mcp::McpDescriptor;

        let only_claude = [ClientTarget::Claude];
        let both = [ClientTarget::Claude, ClientTarget::Codex];
        let (claude, codex) = (vec![ClientTarget::Claude], vec![ClientTarget::Codex]);
        let recorded = both.to_vec();
        let cases = [
            (Some(&only_claude[..]), &recorded, &claude, true, false),
            (None, &recorded, &claude, true, true),
            (Some(&both[..]), &recorded, &claude, true, true),
            // `--client codex` names the client the configured set dropped.
            (Some(&only_claude[..]), &recorded, &codex, true, false),
            // Every selected client is carried, so nothing is registered.
            (Some(&only_claude[..]), &codex, &codex, true, false),
            // A member grim wrote is grim's to roll forward and reap.
            (Some(&only_claude[..]), &recorded, &claude, false, true),
        ];
        for (configured, installed, selected, codex_adopted, rolls) in cases {
            let dir = tempfile::tempdir().unwrap();
            let target = InstallTarget::new(
                dir.path(),
                crate::config::scope::ConfigScope::Project,
                installed.clone(),
            );
            let mut state = InstallState::load(&dir.path().join("state.json")).unwrap();
            let m = DefaultMaterializer;
            let roots = roots(dir.path());
            let descriptor = |url: &str| {
                McpDescriptor::from_toml_str(&format!(
                    "description = \"d\"\n[server]\ntransport = \"http\"\nurl = \"{url}\""
                ))
                .unwrap()
                .to_layer_bytes()
                .unwrap()
            };
            let blob_a = descriptor("https://a");
            let lock_a = lock_of_mcp(vec![locked_mcp("srv", &blob_a)]);
            install_all(
                &lock_a,
                &arc(BlobMock { blob: blob_a }),
                &m,
                &target,
                &mut state,
                &roots,
                Path::new("."),
                false,
            )
            .await;
            let mut rec = state.get(crate::oci::ArtifactKind::Mcp, "srv").unwrap().clone();
            for out in &mut rec.outputs {
                out.adopted |= codex_adopted && out.client == "codex";
            }
            state.record(rec);
            let codex_config = dir.path().join(".codex/config.toml");
            let before = std::fs::read_to_string(&codex_config).unwrap();

            // `[options].clients` is `configured`, narrowed by `--client selected`.
            let names = |clients: &[ClientTarget]| clients.iter().map(ToString::to_string).collect::<Vec<_>>();
            let narrowed = InstallTarget::parse(
                dir.path(),
                crate::config::scope::ConfigScope::Project,
                &names(selected),
                &names(configured.unwrap_or_default()),
                &Default::default(),
            )
            .unwrap();
            let blob_b = descriptor("https://b");
            let lock_b = lock_of_mcp(vec![locked_mcp("srv", &blob_b)]);
            let run = install_all_before_reap(
                &lock_b,
                &arc(BlobMock { blob: blob_b }),
                &m,
                &narrowed,
                &mut state,
                &roots,
                Path::new("."),
                ForceScope::None,
                InstallIntent::Declared,
                &SilentProgress,
                SettingsRun::Skip,
                configured,
            )
            .await;
            assert!(run.items[0].result.is_ok(), "{:?}", run.items[0].result);

            let after = std::fs::read_to_string(&codex_config).unwrap();
            let codex = state
                .get(crate::oci::ArtifactKind::Mcp, "srv")
                .unwrap()
                .outputs
                .iter()
                .find(|out| out.client == "codex")
                .cloned()
                .expect("the codex output stays recorded for the reap");
            let case = format!("configured {configured:?}, selected {selected:?}, adopted {codex_adopted}");
            if rolls {
                assert!(after.contains("https://b"), "{case} rolls the member forward: {after}");
                assert!(!codex.adopted, "{case}: a rewritten member is grim's");
            } else {
                assert_eq!(after, before, "{case}: the user's member stays byte-identical");
                assert!(
                    codex.adopted,
                    "{case}: the carried output still says the member is the user's"
                );
            }
        }
    }

    /// `install` reads `[options].clients` from its target as `update` does, so
    /// a pin roll it runs leaves the adopted member of a client outside that
    /// set alone.
    #[tokio::test]
    async fn install_carries_an_adopted_member_of_an_unconfigured_client_across_a_pin_roll() {
        use crate::install::client_target::ClientTarget;
        use crate::oci::mcp::McpDescriptor;

        let dir = tempfile::tempdir().unwrap();
        // The list rides on the target: the config file names no clients.
        let config_path = dir.path().join("grimoire.toml");
        std::fs::write(&config_path, "").unwrap();
        let mut state = InstallState::load(&dir.path().join("state.json")).unwrap();
        let roots = roots(dir.path());
        let descriptor = |url: &str| {
            McpDescriptor::from_toml_str(&format!(
                "description = \"d\"\n[server]\ntransport = \"http\"\nurl = \"{url}\""
            ))
            .unwrap()
            .to_layer_bytes()
            .unwrap()
        };
        let target = |clients| InstallTarget::new(dir.path(), ConfigScope::Project, clients);
        let blob_a = descriptor("https://a");
        install_all(
            &lock_of_mcp(vec![locked_mcp("srv", &blob_a)]),
            &arc(BlobMock { blob: blob_a }),
            &DefaultMaterializer,
            &target(vec![ClientTarget::Claude, ClientTarget::Codex]),
            &mut state,
            &roots,
            Path::new("."),
            false,
        )
        .await;
        let mut rec = state.get(crate::oci::ArtifactKind::Mcp, "srv").unwrap().clone();
        for out in &mut rec.outputs {
            out.adopted |= out.client == "codex";
        }
        state.record(rec);
        let codex_config = dir.path().join(".codex/config.toml");
        let before = std::fs::read_to_string(&codex_config).unwrap();

        let blob_b = descriptor("https://b");
        let run = install_and_persist(
            &lock_of_mcp(vec![locked_mcp("srv", &blob_b)]),
            &arc(BlobMock { blob: blob_b }),
            &DefaultMaterializer,
            &InstallTarget::parse(
                dir.path(),
                ConfigScope::Project,
                &["claude".to_string()],
                &["claude".to_string()],
                &Default::default(),
            )
            .unwrap(),
            &mut state,
            &roots,
            ConfigScope::Project,
            dir.path(),
            &config_path,
            ForceScope::None,
            InstallIntent::Declared,
            SyncAdds::Every,
            &SilentProgress,
            SettingsRun::Skip,
            ModReach::Skip,
        )
        .await
        .unwrap();
        assert!(run.items[0].result.is_ok(), "{:?}", run.items[0].result);

        let claude = std::fs::read_to_string(dir.path().join(".mcp.json")).unwrap();
        assert!(claude.contains("https://b"), "the configured client rolls: {claude}");
        let after = std::fs::read_to_string(&codex_config).unwrap();
        assert_eq!(
            after, before,
            "the unconfigured client's adopted member stays byte-identical"
        );
        let record = state.get(crate::oci::ArtifactKind::Mcp, "srv").unwrap();
        let codex = record.outputs.iter().find(|out| out.client == "codex");
        assert!(codex.is_some_and(|out| out.adopted), "{:?}", record.outputs);
    }

    /// The installer reads `[options].clients` from its target and never loads
    /// a config file itself: a second load recompiles the browse-filter set.
    #[test]
    fn the_installer_never_loads_a_config_file() {
        let source = include_str!("installer.rs");
        let production = source
            .split_once("#[cfg(test)]\nmod tests {")
            .map_or(source, |(before, _)| before);
        assert!(
            !production.contains("GlobalConfig::load("),
            "read the configured clients through InstallTarget::configured_clients"
        );
    }

    /// A reconciliation at an unchanged pin leaves a dropped client's adopted
    /// member alone too, even when `--client` selects that client.
    #[tokio::test]
    async fn an_unchanged_pin_leaves_an_adopted_member_of_a_dropped_client_alone() {
        use crate::oci::mcp::McpDescriptor;

        let dir = tempfile::tempdir().unwrap();
        let mut state = InstallState::load(&dir.path().join("state.json")).unwrap();
        let roots = roots(dir.path());
        let descriptor = |url: &str| {
            McpDescriptor::from_toml_str(&format!(
                "description = \"d\"\n[server]\ntransport = \"http\"\nurl = \"{url}\""
            ))
            .unwrap()
            .to_layer_bytes()
            .unwrap()
        };
        // `[options].clients = ["claude"]`, narrowed per run by `--client`.
        let selecting = |flag: &str| {
            InstallTarget::parse(
                dir.path(),
                ConfigScope::Project,
                &[flag.to_string()],
                &["claude".to_string()],
                &Default::default(),
            )
            .unwrap()
        };
        let blob_a = descriptor("https://a");
        install_all(
            &lock_of_mcp(vec![locked_mcp("srv", &blob_a)]),
            &arc(BlobMock { blob: blob_a }),
            &DefaultMaterializer,
            &InstallTarget::new(
                dir.path(),
                ConfigScope::Project,
                vec![ClientTarget::Claude, ClientTarget::Codex],
            ),
            &mut state,
            &roots,
            Path::new("."),
            false,
        )
        .await;
        let mut rec = state.get(ArtifactKind::Mcp, "srv").unwrap().clone();
        for out in &mut rec.outputs {
            out.adopted |= out.client == "codex";
        }
        state.record(rec);
        let codex_config = dir.path().join(".codex/config.toml");
        let before = std::fs::read_to_string(&codex_config).unwrap();

        let blob_b = descriptor("https://b");
        let lock_b = lock_of_mcp(vec![locked_mcp("srv", &blob_b)]);
        for (step, flag) in [("the pin roll", "claude"), ("the reconciliation", "codex")] {
            if flag == "codex" {
                // A missing output forces a reconciliation at the same pin.
                std::fs::remove_file(dir.path().join(".mcp.json")).unwrap();
            }
            let run = install_all_before_reap(
                &lock_b,
                &arc(BlobMock { blob: blob_b.clone() }),
                &DefaultMaterializer,
                &selecting(flag),
                &mut state,
                &roots,
                Path::new("."),
                ForceScope::None,
                InstallIntent::Declared,
                &SilentProgress,
                SettingsRun::Skip,
                Some(&[ClientTarget::Claude]),
            )
            .await;
            assert!(run.items[0].result.is_ok(), "{step}: {:?}", run.items[0].result);
            let after = std::fs::read_to_string(&codex_config).unwrap();
            assert_eq!(after, before, "{step}: the user's member stays byte-identical");
            let record = state.get(ArtifactKind::Mcp, "srv").unwrap();
            let codex = record.outputs.iter().find(|out| out.client == "codex");
            assert!(
                codex.is_some_and(|out| out.adopted),
                "{step}: the member stays recorded as the user's: {:?}",
                record.outputs
            );
        }
    }

    // ── A5: a DANGLING leaf symlink at the destination ───────────────────

    /// `Only` overrides the listed nodes' destinations and nothing else: an
    /// untracked pre-existing skill directory is overwritten for the listed
    /// name and still refused for its sibling.
    #[tokio::test]
    async fn force_scope_only_overrides_listed_nodes() {
        let dir = tempfile::tempdir().unwrap();
        let ws = dir.path();
        let roots = roots(ws);
        let target = InstallTarget::new(ws, ConfigScope::Project, vec![ClientTarget::Claude]);
        let m = DefaultMaterializer;
        let only_a = ForceScope::Only(BTreeSet::from([(ArtifactKind::Skill, "a".to_string())]));

        let mut outcomes = Vec::new();
        for name in ["a", "b"] {
            let dest = ws.join(".claude/skills").join(name);
            std::fs::create_dir_all(&dest).unwrap();
            std::fs::write(dest.join("SKILL.md"), b"hand written\n").unwrap();

            let blob = skill_tar(name, b"---\nname: x\ndescription: d\n---\nbody\n");
            let lock = lock_of_skills(vec![locked_skill(name, &blob)]);
            let access = arc(BlobMock { blob });
            let mut state = InstallState::load(&ws.join(format!("state-{name}.json"))).unwrap();
            let r = install_all_with_progress(
                &lock,
                &access,
                &m,
                &target,
                &mut state,
                &roots,
                Path::new("."),
                only_a.clone(),
                InstallIntent::Declared,
                &SilentProgress,
                SettingsRun::Skip,
            )
            .await
            .items;
            assert_eq!(r.len(), 1);
            outcomes.push((dest, r.into_iter().next().unwrap().result));
        }

        let (dest_a, res_a) = &outcomes[0];
        assert_eq!(
            *res_a.as_ref().unwrap(),
            InstallOutcome::Installed,
            "listed node is overwritten"
        );
        assert_ne!(
            std::fs::read(dest_a.join("SKILL.md")).unwrap(),
            b"hand written\n",
            "the clobber on the listed node must land"
        );
        let (dest_b, res_b) = &outcomes[1];
        assert!(
            matches!(res_b.as_ref().unwrap(), InstallOutcome::RefusedUntracked { path, .. } if path == dest_b),
            "an unlisted node must still refuse, got {res_b:?}"
        );
        assert_eq!(std::fs::read(dest_b.join("SKILL.md")).unwrap(), b"hand written\n");
    }

    /// A5, direction 1. `dest.exists()` follows symlinks, so a dangling leaf
    /// symlink at the destination is invisible to the untracked-clobber gate
    /// and grim writes THROUGH it — materializing into whatever the link
    /// points at, outside the anchor root. It must be refused instead, and the
    /// refusal must be the existing forceable `RefusedUntracked` so the client
    /// can offer the same Overwrite dialog it already has.
    #[cfg(unix)]
    #[tokio::test]
    async fn dangling_leaf_symlink_at_dest_is_refused_without_force() {
        use std::os::unix::fs::symlink;

        let dir = tempfile::tempdir().unwrap();
        let ws = dir.path();

        // A dangling symlink where the rule would land, pointing at a path
        // outside the workspace whose parent exists (so a write-through would
        // silently succeed rather than fail on a missing directory).
        let outside = ws.join("outside");
        std::fs::create_dir_all(&outside).unwrap();
        let victim = outside.join("victim.md");
        let dest = ws.join(".claude/rules/rust-style.md");
        std::fs::create_dir_all(dest.parent().unwrap()).unwrap();
        symlink(&victim, &dest).unwrap();

        let blob = rule_tar("rust-style", b"# rust\n");
        let lock = lock_of(vec![locked_rule("rust-style", &blob)]);
        let access = arc(BlobMock { blob });
        let m = DefaultMaterializer;
        let roots = roots(ws);
        let target = InstallTarget::new(ws, ConfigScope::Project, vec![ClientTarget::Claude]);
        let mut state = InstallState::load(&ws.join("state.json")).unwrap();

        let r = install_all(&lock, &access, &m, &target, &mut state, &roots, Path::new("."), false).await;
        assert_eq!(r.len(), 1);
        assert!(
            matches!(
                r[0].result.as_ref().unwrap(),
                InstallOutcome::RefusedUntracked { path, .. } if path == &dest
            ),
            "a dangling leaf symlink must trip the untracked gate, got {:?}",
            r[0].result
        );
        assert!(
            !victim.exists(),
            "the refusal must happen BEFORE materialize — grim must never write through the stale link"
        );
    }

    /// A5, direction 2. `--force` must resolve the refusal exactly once: the
    /// stale link is unlinked (`remove_path` removes the link, not its target)
    /// and the artifact lands inside the anchor root. Without this the client's
    /// Overwrite dialog re-issues `--force`, gets the identical forceable
    /// refusal back, and the confirm loop never terminates.
    #[cfg(unix)]
    #[tokio::test]
    async fn dangling_leaf_symlink_at_dest_is_replaced_with_force() {
        use std::os::unix::fs::symlink;

        let dir = tempfile::tempdir().unwrap();
        let ws = dir.path();

        let outside = ws.join("outside");
        std::fs::create_dir_all(&outside).unwrap();
        let victim = outside.join("victim.md");
        let dest = ws.join(".claude/rules/rust-style.md");
        std::fs::create_dir_all(dest.parent().unwrap()).unwrap();
        symlink(&victim, &dest).unwrap();

        let blob = rule_tar("rust-style", b"# rust\n");
        let lock = lock_of(vec![locked_rule("rust-style", &blob)]);
        let access = arc(BlobMock { blob });
        let m = DefaultMaterializer;
        let roots = roots(ws);
        let target = InstallTarget::new(ws, ConfigScope::Project, vec![ClientTarget::Claude]);
        let mut state = InstallState::load(&ws.join("state.json")).unwrap();

        let r = install_all(&lock, &access, &m, &target, &mut state, &roots, Path::new("."), true).await;
        assert_eq!(r.len(), 1);
        assert_eq!(
            *r[0].result.as_ref().unwrap(),
            InstallOutcome::Installed,
            "--force must resolve the refusal, or the client's Overwrite dialog loops forever"
        );
        assert!(
            !dest.is_symlink(),
            "the stale link must be unlinked, not written through"
        );
        assert!(dest.is_file(), "the artifact must land inside the anchor root");
        assert!(
            !victim.exists(),
            "the link's target outside the root must never be created"
        );
    }

    /// A5, one level down. `mkdir(2)` does not follow a dangling symlink, so a
    /// stale link where a multi-file rule's support dir goes is not a
    /// containment hole — it is a permanent `EEXIST`. Gating the removal on a
    /// bare `exists()` (false for a dangling link) means `--force` cannot
    /// clear it either, which is the non-terminating Overwrite dialog the leaf
    /// fix above exists to prevent.
    #[cfg(unix)]
    #[tokio::test]
    async fn dangling_symlink_at_the_support_dir_is_replaced_with_force() {
        use std::os::unix::fs::symlink;

        let dir = tempfile::tempdir().unwrap();
        let ws = dir.path();

        let support = ws.join(".claude/rules/my-rule");
        std::fs::create_dir_all(support.parent().unwrap()).unwrap();
        symlink(ws.join("nowhere"), &support).unwrap();

        let blob = multi_rule_tar("my-rule", b"# index\n", &[("examples.md", b"# ex\n")]);
        let lock = lock_of(vec![locked_rule("my-rule", &blob)]);
        let access = arc(BlobMock { blob });
        let m = DefaultMaterializer;
        let roots = roots(ws);
        let target = InstallTarget::new(ws, ConfigScope::Project, vec![ClientTarget::Claude]);
        let mut state = InstallState::load(&ws.join("state.json")).unwrap();

        let r = install_all(&lock, &access, &m, &target, &mut state, &roots, Path::new("."), true).await;
        assert_eq!(
            *r[0].result.as_ref().unwrap(),
            InstallOutcome::Installed,
            "the stale link must be unlinked, not left to fail create_dir_all with EEXIST"
        );
        assert!(!support.is_symlink(), "the link itself is unlinked, never its target");
        assert_eq!(std::fs::read(support.join("examples.md")).unwrap(), b"# ex\n");
        assert!(!ws.join("nowhere").exists(), "the link's target must never be created");
    }

    // ── Hook install orchestration (C-101…C-105) ─────────────────

    /// A hook payload tar: `<name>/hook.toml` plus one handler, every entry
    /// `0o644` — the mode `grim release` stamps (C-019's premise).
    fn hook_tar(name: &str, handler: &str) -> Vec<u8> {
        let manifest = format!(
            "schema = 1\nname = \"{name}\"\ndescription = \"a guard\"\n\n\
             [[hooks]]\nid = \"guard\"\nevent = \"PreToolUse\"\ntier = \"observer\"\n\
             command = \"sh guard.sh\"\n"
        );
        let mut b = tar::Builder::new(Vec::new());
        let mut push = |path: String, body: &[u8]| {
            let mut h = tar::Header::new_gnu();
            h.set_size(body.len() as u64);
            h.set_mode(0o644);
            h.set_cksum();
            b.append_data(&mut h, path, body).unwrap();
        };
        push(
            format!("{name}/{}", crate::oci::hook::HOOK_MANIFEST_FILE),
            manifest.as_bytes(),
        );
        push(format!("{name}/guard.sh"), handler.as_bytes());
        b.into_inner().unwrap()
    }

    fn locked_hook(name: &str, blob: &[u8]) -> LockedArtifact {
        locked_of(name, blob, ArtifactKind::Hook)
    }

    fn lock_of_hooks(hooks: Vec<LockedArtifact>) -> GrimoireLock {
        GrimoireLock {
            hooks,
            settings: vec![],
            metadata: test_lock_metadata(),
            skills: vec![],
            rules: vec![],
            agents: vec![],
            mcp: vec![],
            bundles: vec![],
            mods: Vec::new(),
        }
    }

    /// A policy that arms: feature on, `--trust-hooks` (the fixture registry
    /// is plain-HTTP `localhost:5000`).
    fn arming_policy(scope: ConfigScope, workspace: &Path) -> crate::hook::policy::HookPolicy {
        crate::hook::policy::HookPolicy::new(
            true,
            Some(true),
            crate::hook::trust::Interactivity::NonInteractive,
            scope,
            workspace,
            &[],
            crate::hook::consent::Consent::Absent,
        )
    }

    /// The resting state: feature off, nothing arms.
    fn gated_policy(scope: ConfigScope, workspace: &Path) -> crate::hook::policy::HookPolicy {
        crate::hook::policy::HookPolicy::new(
            false,
            None,
            crate::hook::trust::Interactivity::NonInteractive,
            scope,
            workspace,
            &[],
            crate::hook::consent::Consent::Absent,
        )
    }

    /// An arming global-scope hook target over `home` (workspace IS `$GRIM_HOME`).
    fn global_hook_target(home: &Path, clients: Vec<ClientTarget>) -> InstallTarget {
        InstallTarget::new(home, ConfigScope::Global, clients)
            .with_grim_home(home)
            .with_hook_policy(arming_policy(ConfigScope::Global, home))
    }

    /// [`roots`] with `$GRIM_HOME` separated from the workspace — the honest
    /// fixture for a project-scope hook, whose payload is machine-local.
    fn roots_with_home(workspace: &Path, grim_home: &Path) -> AnchorRoots {
        AnchorRoots {
            grim_home: grim_home.to_path_buf(),
            ..roots(workspace)
        }
    }

    /// [`BlobMock`] that counts `fetch_blob` calls — C-101's "no fetch".
    struct CountingMock {
        blob: Vec<u8>,
        fetches: std::sync::Arc<std::sync::atomic::AtomicUsize>,
    }

    #[async_trait]
    impl OciAccess for CountingMock {
        async fn resolve_digest(&self, _id: &Identifier, _op: Operation) -> Result<Option<Digest>, AccessError> {
            Ok(None)
        }
        async fn fetch_manifest(&self, _id: &PinnedIdentifier) -> Result<Option<OciManifest>, AccessError> {
            Ok(Some(manifest_for(&self.blob)))
        }
        async fn fetch_blob(
            &self,
            _repo: &Identifier,
            _digest: &Digest,
            _max_bytes: u64,
        ) -> Result<Option<Vec<u8>>, AccessError> {
            self.fetches.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
            Ok(Some(self.blob.clone()))
        }
        async fn list_tags(&self, _id: &Identifier) -> Result<Option<Vec<String>>, AccessError> {
            Ok(None)
        }
        async fn list_catalog(&self, _registry: &str) -> Result<crate::oci::access::CatalogListing, AccessError> {
            Ok(Vec::new().into())
        }
        async fn push_blob(&self, _repo: &Identifier, bytes: &[u8]) -> Result<Digest, AccessError> {
            Ok(Algorithm::Sha256.hash(bytes))
        }
        async fn push_manifest(&self, _repo: &Identifier, _m: &OciManifest) -> Result<Digest, AccessError> {
            Ok(Algorithm::Sha256.hash(b"m"))
        }
        async fn put_tag(&self, _repo: &Identifier, _t: &str, _d: &Digest) -> Result<(), AccessError> {
            Ok(())
        }
    }

    /// Run one hook through `install_all` with a counting mock; returns the
    /// outcome and the number of blob fetches.
    async fn gate_run(
        name: &str,
        target: &InstallTarget,
        state: &mut InstallState,
        roots: &AnchorRoots,
    ) -> (InstallOutcome, usize) {
        let blob = hook_tar(name, "#!/bin/sh\nexit 0\n");
        let lock = lock_of_hooks(vec![locked_hook(name, &blob)]);
        let fetches = std::sync::Arc::new(std::sync::atomic::AtomicUsize::new(0));
        let access = arc(CountingMock {
            blob,
            fetches: fetches.clone(),
        });
        let r = install_all(
            &lock,
            &access,
            &DefaultMaterializer,
            target,
            state,
            roots,
            Path::new("."),
            false,
        )
        .await;
        let outcome = r[0].result.as_ref().unwrap().clone();
        (outcome, fetches.load(std::sync::atomic::Ordering::SeqCst))
    }

    /// C-101 step 1: a reserved binding never fetches and writes no record.
    #[tokio::test]
    async fn c101_a_reserved_hook_binding_is_skipped_before_any_fetch_or_record() {
        let home = tempfile::tempdir().unwrap();
        let target = global_hook_target(home.path(), vec![ClientTarget::Claude]);
        let mut state = InstallState::load(&home.path().join("state.json")).unwrap();
        let (outcome, fetches) = gate_run("bin", &target, &mut state, &roots(home.path())).await;
        assert!(matches!(outcome, InstallOutcome::Skipped(_)), "{outcome:?}");
        assert_eq!(fetches, 0);
        assert!(
            state.get(ArtifactKind::Hook, "bin").is_none(),
            "no record for a reserved binding"
        );
        assert!(!home.path().join("hooks").exists());
    }

    /// C-101 step 2: no policy ⇒ no fetch, no record written, an existing
    /// record left untouched.
    #[tokio::test]
    async fn c101_no_policy_skips_without_fetch_and_leaves_the_record_alone() {
        let home = tempfile::tempdir().unwrap();
        let target = InstallTarget::new(home.path(), ConfigScope::Global, vec![ClientTarget::Claude])
            .with_grim_home(home.path());
        let mut state = InstallState::load(&home.path().join("state.json")).unwrap();
        let (outcome, fetches) = gate_run("shell-guard", &target, &mut state, &roots(home.path())).await;
        assert!(matches!(outcome, InstallOutcome::Skipped(_)), "{outcome:?}");
        assert_eq!(fetches, 0);
        assert!(
            state.get(ArtifactKind::Hook, "shell-guard").is_none(),
            "None writes no record"
        );

        // An existing record (a previous armed install) survives verbatim.
        let armed = global_hook_target(home.path(), vec![ClientTarget::Claude]);
        let (first, _) = gate_run("shell-guard", &armed, &mut state, &roots(home.path())).await;
        assert_eq!(first, InstallOutcome::Installed);
        let before = state.get(ArtifactKind::Hook, "shell-guard").unwrap().clone();
        let (outcome, fetches) = gate_run("shell-guard", &target, &mut state, &roots(home.path())).await;
        assert!(matches!(outcome, InstallOutcome::Skipped(_)), "{outcome:?}");
        assert_eq!(fetches, 0);
        assert_eq!(state.get(ArtifactKind::Hook, "shell-guard"), Some(&before));
    }

    /// C-101 step 3: a policy that will not arm ⇒ no fetch; a zero-output
    /// record only when none exists, an existing one untouched.
    #[tokio::test]
    async fn c101_a_gated_policy_skips_without_fetch_and_records_only_when_absent() {
        let home = tempfile::tempdir().unwrap();
        let gated = InstallTarget::new(home.path(), ConfigScope::Global, vec![ClientTarget::Claude])
            .with_grim_home(home.path())
            .with_hook_policy(gated_policy(ConfigScope::Global, home.path()));
        let mut state = InstallState::load(&home.path().join("state.json")).unwrap();
        let (outcome, fetches) = gate_run("shell-guard", &gated, &mut state, &roots(home.path())).await;
        assert!(matches!(outcome, InstallOutcome::Skipped(_)), "{outcome:?}");
        assert_eq!(fetches, 0);
        let rec = state
            .get(ArtifactKind::Hook, "shell-guard")
            .expect("S-001 zero-output record");
        assert!(rec.outputs.is_empty());
        assert!(!home.path().join("hooks").exists());

        let armed = global_hook_target(home.path(), vec![ClientTarget::Claude]);
        let (first, _) = gate_run("shell-guard", &armed, &mut state, &roots(home.path())).await;
        assert!(
            matches!(first, InstallOutcome::Installed | InstallOutcome::Updated),
            "{first:?}"
        );
        let before = state.get(ArtifactKind::Hook, "shell-guard").unwrap().clone();
        let (outcome, fetches) = gate_run("shell-guard", &gated, &mut state, &roots(home.path())).await;
        assert!(matches!(outcome, InstallOutcome::Skipped(_)), "{outcome:?}");
        assert_eq!(fetches, 0);
        assert_eq!(
            state.get(ArtifactKind::Hook, "shell-guard"),
            Some(&before),
            "a flag flip must not orphan the payload"
        );
    }

    /// C-101's seam assert: `install_and_persist` with a hook and no policy is
    /// a seam that forgot to attach one.
    #[cfg(debug_assertions)]
    #[tokio::test]
    #[should_panic(expected = "without a hook policy")]
    async fn c101_install_and_persist_without_a_policy_panics_in_tests() {
        let home = tempfile::tempdir().unwrap();
        let blob = hook_tar("shell-guard", "#!/bin/sh\nexit 0\n");
        let lock = lock_of_hooks(vec![locked_hook("shell-guard", &blob)]);
        let access = arc(BlobMock { blob });
        let target = InstallTarget::new(home.path(), ConfigScope::Global, vec![ClientTarget::Claude])
            .with_grim_home(home.path());
        let mut state = InstallState::load(&home.path().join("state.json")).unwrap();
        let _ = install_and_persist(
            &lock,
            &access,
            &DefaultMaterializer,
            &target,
            &mut state,
            &roots(home.path()),
            ConfigScope::Global,
            home.path(),
            &home.path().join("grimoire.toml"),
            ForceScope::None,
            InstallIntent::Declared,
            SyncAdds::Every,
            &crate::install::progress::SilentProgress,
            SettingsRun::Skip,
            ModReach::Skip,
        )
        .await;
    }

    /// `Settings` answers by scope and platform: a client hosts the kind where it
    /// has a settings file a row applies to, so `clients_missing` never names a
    /// client that could not take a piece here. Only Claude has a project file,
    /// and Warp has a global one on macOS and Linux only.
    #[test]
    fn client_supports_kind_reads_settings_per_scope() {
        let ws = Path::new("/ws");
        let warp_global = cfg!(any(target_os = "macos", target_os = "linux"));
        for client in ClientTarget::ALL {
            let listed = !client.vendor().settings_fields().is_empty();
            let project = client == ClientTarget::Claude;
            let global = listed && (client != ClientTarget::Warp || warp_global);
            for (scope, expected) in [(ConfigScope::Project, project), (ConfigScope::Global, global)] {
                assert_eq!(
                    client_supports_kind(client, ArtifactKind::Settings, ws, scope),
                    expected,
                    "{client} at {scope:?}"
                );
            }
            assert_eq!(
                kind_is_permanently_declined(client, ArtifactKind::Settings),
                !listed,
                "{client}"
            );
        }
    }

    /// Thirteen clients host settings; the other six decline at every scope,
    /// and the decline is permanent, so the per-client skip is a `debug!`
    /// rather than the scope-gap `warn!`.
    #[test]
    fn settings_declines_every_other_client() {
        let hosts = [
            "amp",
            "antigravity",
            "claude",
            "codex",
            "copilot",
            "cursor",
            "droid",
            "gemini",
            "kilo",
            "kiro",
            "opencode",
            "qoder",
            "warp",
        ];
        let ws = Path::new("/ws");
        let (mut hosting, mut declining) = (0, 0);
        for client in ClientTarget::ALL {
            let listed = hosts.contains(&client.vendor().name());
            if !listed {
                for scope in [ConfigScope::Project, ConfigScope::Global] {
                    assert!(
                        !client_supports_kind(client, ArtifactKind::Settings, ws, scope),
                        "{client} at {scope:?}"
                    );
                }
            }
            assert_eq!(
                kind_is_permanently_declined(client, ArtifactKind::Settings),
                !listed,
                "{client}: a declined client is skipped at debug, a host never is"
            );
            if listed {
                hosting += 1;
            } else {
                declining += 1;
            }
        }
        assert_eq!((hosting, declining), (13, 6));
    }

    /// C-103: `Hook` reads the hook surface, never `kind_support`. Codex and
    /// Copilot are global-only for hooks; Qoder arms in its per-clone
    /// `.qoder/settings.local.json`.
    #[test]
    fn client_supports_kind_reads_hook_from_the_hook_surface() {
        let ws = Path::new("/ws");
        for scope in [ConfigScope::Project, ConfigScope::Global] {
            for client in ClientTarget::ALL {
                let expected =
                    client.vendor().hook_surface().is_some() && client.vendor().kind_surface(ArtifactKind::Hook, scope);
                assert_eq!(
                    client_supports_kind(client, ArtifactKind::Hook, ws, scope),
                    expected,
                    "{client} at {scope:?}"
                );
            }
        }
        assert!(client_supports_kind(
            ClientTarget::Claude,
            ArtifactKind::Hook,
            ws,
            ConfigScope::Project
        ));
        assert!(client_supports_kind(
            ClientTarget::Claude,
            ArtifactKind::Hook,
            ws,
            ConfigScope::Global
        ));
        for client in [
            ClientTarget::Codex,
            ClientTarget::Copilot,
            ClientTarget::Droid,
            ClientTarget::Gemini,
            ClientTarget::Cursor,
            ClientTarget::Junie,
            ClientTarget::Antigravity,
            ClientTarget::Kiro,
        ] {
            assert!(
                client_supports_kind(client, ArtifactKind::Hook, ws, ConfigScope::Global),
                "{client}"
            );
            assert!(
                !client_supports_kind(client, ArtifactKind::Hook, ws, ConfigScope::Project),
                "{client}'s hook file is a TRACKED repository file (A1, I1)"
            );
        }
        assert!(client_supports_kind(
            ClientTarget::Qoder,
            ArtifactKind::Hook,
            ws,
            ConfigScope::Global
        ));
        assert!(client_supports_kind(
            ClientTarget::Qoder,
            ArtifactKind::Hook,
            ws,
            ConfigScope::Project
        ));
        let armable = [
            ClientTarget::Claude,
            ClientTarget::Codex,
            ClientTarget::Copilot,
            ClientTarget::Qoder,
            ClientTarget::Droid,
            ClientTarget::Gemini,
            ClientTarget::Cursor,
            ClientTarget::Junie,
            ClientTarget::Antigravity,
            ClientTarget::Kiro,
        ];
        let surfaceless: Vec<ClientTarget> = ClientTarget::ALL.into_iter().filter(|c| !armable.contains(c)).collect();
        assert_eq!(surfaceless.len(), 9, "{surfaceless:?}");
        assert!(!kind_is_permanently_declined(ClientTarget::Qoder, ArtifactKind::Hook));
        for client in surfaceless {
            for scope in [ConfigScope::Project, ConfigScope::Global] {
                assert!(
                    !client_supports_kind(client, ArtifactKind::Hook, ws, scope),
                    "{client} has no hook mechanism ({scope:?})"
                );
                assert!(kind_is_permanently_declined(client, ArtifactKind::Hook), "{client}");
            }
        }
    }

    /// Install-side support and anchor classification must agree per client.
    #[test]
    fn hook_support_and_hook_anchoring_agree_for_every_client() {
        let home = tempfile::tempdir().unwrap();
        let roots = roots(home.path());
        let target = InstallTarget::new(home.path(), ConfigScope::Global, vec![ClientTarget::Claude])
            .with_grim_home(home.path());
        for client in ClientTarget::ALL {
            let dest = target.path_for(client, ArtifactKind::Hook, "shell-guard");
            let anchored = crate::install::path_anchor::AnchoredPath::from_target(
                &dest,
                ConfigScope::Global,
                client,
                ArtifactKind::Hook,
                &roots,
            );
            assert_eq!(
                client_supports_kind(client, ArtifactKind::Hook, home.path(), ConfigScope::Global),
                anchored.is_ok(),
                "{client}: install-side support and anchor classification must agree ({anchored:?})"
            );
        }
    }

    #[test]
    fn locate_canonical_finds_the_hook_payload_directory() {
        let tmp = tempfile::tempdir().unwrap();
        std::fs::create_dir_all(tmp.path().join("shell-guard")).unwrap();
        std::fs::write(
            tmp.path()
                .join("shell-guard")
                .join(crate::oci::hook::HOOK_MANIFEST_FILE),
            "schema = 1\n",
        )
        .unwrap();
        let found = locate_canonical(tmp.path(), ArtifactKind::Hook, "shell-guard").unwrap();
        assert_eq!(found, tmp.path().join("shell-guard"));
        let rebound = locate_canonical(tmp.path(), ArtifactKind::Hook, "sg").unwrap();
        assert_eq!(rebound, tmp.path().join("shell-guard"));
    }

    /// C-102: staging a hook tar yields `<root>/<name>/` and no support dir.
    #[tokio::test]
    async fn staging_a_hook_yields_its_directory_and_no_support_dir() {
        let tmp = tempfile::tempdir().unwrap();
        let blob = hook_tar("shell-guard", "#!/bin/sh\nexit 0\n");
        let artifact = locked_hook("shell-guard", &blob);
        let access = arc(BlobMock { blob });
        let staged = stage_locked_artifact(
            &artifact,
            ArtifactKind::Hook,
            &access,
            Path::new("."),
            &DefaultMaterializer,
            tmp.path(),
        )
        .await
        .unwrap();
        assert!(
            staged.canonical.ends_with("shell-guard"),
            "{}",
            staged.canonical.display()
        );
        assert!(staged.canonical.join(crate::oci::hook::HOOK_MANIFEST_FILE).is_file());
        assert!(staged.support_dir.is_none());
    }

    /// **S-003 / C-108.** One payload dir per scope, one output per client.
    #[tokio::test]
    async fn a_hook_materializes_one_shared_payload_dir_with_one_output_per_client() {
        let home = tempfile::tempdir().unwrap();
        let blob = hook_tar("shell-guard", "#!/bin/sh\nexit 0\n");
        let lock = lock_of_hooks(vec![locked_hook("shell-guard", &blob)]);
        let access = arc(BlobMock { blob: blob.clone() });
        let target = global_hook_target(home.path(), vec![ClientTarget::Claude, ClientTarget::Codex]);
        let mut state = InstallState::load(&home.path().join("state.json")).unwrap();
        let roots = roots(home.path());
        let r = install_all(
            &lock,
            &access,
            &DefaultMaterializer,
            &target,
            &mut state,
            &roots,
            Path::new("."),
            false,
        )
        .await;
        assert_eq!(
            *r[0].result.as_ref().unwrap(),
            InstallOutcome::Installed,
            "{:?}",
            r[0].result
        );

        let payload = home.path().join("hooks/shell-guard");
        assert!(payload.join(crate::oci::hook::HOOK_MANIFEST_FILE).is_file());
        assert!(payload.join("guard.sh").is_file());
        let rec = state.get(ArtifactKind::Hook, "shell-guard").expect("recorded");
        let mut clients: Vec<&str> = rec.outputs.iter().map(|o| o.client.as_str()).collect();
        clients.sort_unstable();
        assert_eq!(clients, vec!["claude", "codex"]);
        for out in &rec.outputs {
            assert_eq!(
                out.target,
                AnchoredPath {
                    anchor: PathAnchor::GrimHome,
                    relative: "hooks/shell-guard".to_string(),
                }
            );
            assert_eq!(out.support_dir, None);
            assert_eq!(out.entry, None);
        }
        assert_eq!(rec.outputs[0].content_hash, rec.outputs[1].content_hash);
    }

    /// **C-019, install side.** A registry payload never gains an exec bit.
    #[cfg(unix)]
    #[tokio::test]
    async fn an_installed_hook_payload_carries_no_exec_bit() {
        use std::os::unix::fs::PermissionsExt as _;
        let home = tempfile::tempdir().unwrap();
        let blob = hook_tar("shell-guard", "#!/bin/sh\nexit 0\n");
        let lock = lock_of_hooks(vec![locked_hook("shell-guard", &blob)]);
        let access = arc(BlobMock { blob });
        let target = global_hook_target(home.path(), vec![ClientTarget::Claude]);
        let mut state = InstallState::load(&home.path().join("state.json")).unwrap();
        let r = install_all(
            &lock,
            &access,
            &DefaultMaterializer,
            &target,
            &mut state,
            &roots(home.path()),
            Path::new("."),
            false,
        )
        .await;
        assert_eq!(
            *r[0].result.as_ref().unwrap(),
            InstallOutcome::Installed,
            "{:?}",
            r[0].result
        );
        let mode = std::fs::metadata(home.path().join("hooks/shell-guard/guard.sh"))
            .unwrap()
            .permissions()
            .mode();
        assert_eq!(mode & 0o111, 0, "{mode:o}");
    }

    /// **Principle 9 self-heal.** A re-materialize is `AlreadyInstalled` and
    /// leaves the record byte-identical.
    #[tokio::test]
    async fn re_materializing_a_hook_leaves_the_record_not_modified() {
        let home = tempfile::tempdir().unwrap();
        let blob = hook_tar("shell-guard", "#!/bin/sh\nexit 0\n");
        let lock = lock_of_hooks(vec![locked_hook("shell-guard", &blob)]);
        let access = arc(BlobMock { blob });
        let target = global_hook_target(home.path(), vec![ClientTarget::Claude]);
        let mut state = InstallState::load(&home.path().join("state.json")).unwrap();
        let roots = roots(home.path());
        let first = install_all(
            &lock,
            &access,
            &DefaultMaterializer,
            &target,
            &mut state,
            &roots,
            Path::new("."),
            false,
        )
        .await;
        assert_eq!(*first[0].result.as_ref().unwrap(), InstallOutcome::Installed);
        let before = state.get(ArtifactKind::Hook, "shell-guard").unwrap().clone();
        let second = install_all(
            &lock,
            &access,
            &DefaultMaterializer,
            &target,
            &mut state,
            &roots,
            Path::new("."),
            false,
        )
        .await;
        assert_eq!(*second[0].result.as_ref().unwrap(), InstallOutcome::AlreadyInstalled);
        assert_eq!(&before, state.get(ArtifactKind::Hook, "shell-guard").unwrap());
    }

    /// **S-013.** A client with no hook mechanism is skipped, never armed.
    #[tokio::test]
    async fn a_surfaceless_client_is_reported_as_skipped_never_armed() {
        let home = tempfile::tempdir().unwrap();
        let blob = hook_tar("shell-guard", "#!/bin/sh\nexit 0\n");
        let lock = lock_of_hooks(vec![locked_hook("shell-guard", &blob)]);
        let access = arc(BlobMock { blob });
        let target = global_hook_target(home.path(), vec![ClientTarget::Warp, ClientTarget::Zed]);
        let mut state = InstallState::load(&home.path().join("state.json")).unwrap();
        let r = install_all(
            &lock,
            &access,
            &DefaultMaterializer,
            &target,
            &mut state,
            &roots(home.path()),
            Path::new("."),
            false,
        )
        .await;
        assert!(
            matches!(r[0].result.as_ref().unwrap(), InstallOutcome::Skipped(_)),
            "{:?}",
            r[0].result
        );
        assert!(!home.path().join("hooks").exists());
        let rec = state.get(ArtifactKind::Hook, "shell-guard").expect("still recorded");
        assert!(rec.outputs.is_empty(), "{:?}", rec.outputs);
    }

    /// **A1.** Codex hosts hooks at global scope only.
    #[tokio::test]
    async fn a_codex_hook_at_project_scope_is_skipped() {
        let ws = tempfile::tempdir().unwrap();
        let home = tempfile::tempdir().unwrap();
        let blob = hook_tar("shell-guard", "#!/bin/sh\nexit 0\n");
        let lock = lock_of_hooks(vec![locked_hook("shell-guard", &blob)]);
        let access = arc(BlobMock { blob });
        let target = InstallTarget::new(ws.path(), ConfigScope::Project, vec![ClientTarget::Codex])
            .with_grim_home(home.path())
            .with_hook_policy(arming_policy(ConfigScope::Project, ws.path()));
        let mut state = InstallState::load(&ws.path().join("state.json")).unwrap();
        let r = install_all(
            &lock,
            &access,
            &DefaultMaterializer,
            &target,
            &mut state,
            &roots_with_home(ws.path(), home.path()),
            Path::new("."),
            false,
        )
        .await;
        assert!(
            matches!(r[0].result.as_ref().unwrap(), InstallOutcome::Skipped(_)),
            "{:?}",
            r[0].result
        );
        assert!(!home.path().join("hooks").exists());
    }

    /// Issue #88: a machine whose first hook operation is an install reaches
    /// `$GRIM_HOME/hooks` through the payload's `create_dir_all`, which leaves
    /// it at the process umask. The install must leave it owner-only.
    #[cfg(unix)]
    #[tokio::test]
    async fn a_first_hook_install_leaves_the_hooks_dir_owner_only() {
        use std::os::unix::fs::PermissionsExt;
        let ws = tempfile::tempdir().unwrap();
        let home = tempfile::tempdir().unwrap();
        let blob = hook_tar("shell-guard", "#!/bin/sh\nexit 0\n");
        let lock = lock_of_hooks(vec![locked_hook("shell-guard", &blob)]);
        let access = arc(BlobMock { blob });
        let target = InstallTarget::new(ws.path(), ConfigScope::Project, vec![ClientTarget::Claude])
            .with_grim_home(home.path())
            .with_hook_policy(arming_policy(ConfigScope::Project, ws.path()));
        let mut state = InstallState::load(&home.path().join("state.json")).unwrap();
        let roots = roots_with_home(ws.path(), home.path());
        let r = install_all(
            &lock,
            &access,
            &DefaultMaterializer,
            &target,
            &mut state,
            &roots,
            Path::new("."),
            false,
        )
        .await;
        assert_eq!(*r[0].result.as_ref().unwrap(), InstallOutcome::Installed);
        let hooks = crate::install::hook_dispatch::hooks_dir(home.path());
        let mode = std::fs::metadata(&hooks).unwrap().permissions().mode() & 0o777;
        assert_eq!(mode, crate::install::hook_dispatch::HOOKS_DIR_MODE, "{mode:o}");
    }

    /// **S-010 + I1 (SEC-1).** A project-scope hook install writes nothing
    /// into the workspace — not the registration, not the payload.
    #[tokio::test]
    async fn a_project_hook_install_writes_nothing_armable_into_the_workspace() {
        let ws = tempfile::tempdir().unwrap();
        let home = tempfile::tempdir().unwrap();
        let blob = hook_tar("shell-guard", "#!/bin/sh\nexit 0\n");
        let lock = lock_of_hooks(vec![locked_hook("shell-guard", &blob)]);
        let access = arc(BlobMock { blob });
        let target = InstallTarget::new(ws.path(), ConfigScope::Project, vec![ClientTarget::Claude])
            .with_grim_home(home.path())
            .with_hook_policy(arming_policy(ConfigScope::Project, ws.path()));
        let mut state = InstallState::load(&home.path().join("state.json")).unwrap();
        let roots = roots_with_home(ws.path(), home.path());
        let r = install_all(
            &lock,
            &access,
            &DefaultMaterializer,
            &target,
            &mut state,
            &roots,
            Path::new("."),
            false,
        )
        .await;
        assert_eq!(
            *r[0].result.as_ref().unwrap(),
            InstallOutcome::Installed,
            "{:?}",
            r[0].result
        );

        let root = crate::install::hook_dispatch::RootScope::Workspace(ws.path());
        let payload = crate::install::hook_dispatch::payload_dir(home.path(), root, "shell-guard");
        assert!(payload.join(crate::oci::hook::HOOK_MANIFEST_FILE).is_file());
        let rec = state.get(ArtifactKind::Hook, "shell-guard").unwrap();
        assert_eq!(
            rec.outputs[0].target,
            AnchoredPath {
                anchor: PathAnchor::GrimHome,
                relative: crate::install::hook_dispatch::payload_relative(root, "shell-guard"),
            }
        );
        let mut stray = Vec::new();
        let mut stack = vec![ws.path().to_path_buf()];
        while let Some(dir) = stack.pop() {
            for entry in std::fs::read_dir(&dir).unwrap().flatten() {
                if entry.path().is_dir() {
                    stack.push(entry.path());
                } else {
                    stray.push(entry.path());
                }
            }
        }
        stray.retain(|p| !p.ends_with(".grimoire/.gitignore")); // grim bookkeeping; arms nothing
        assert!(
            stray.is_empty(),
            "a project-scope hook install left files in the workspace: {stray:?}"
        );
    }

    /// **S-007, install side.** A digest change re-materializes and moves the pin.
    #[tokio::test]
    async fn a_new_hook_digest_re_materializes_and_moves_the_recorded_pin() {
        let home = tempfile::tempdir().unwrap();
        let v1 = hook_tar("shell-guard", "#!/bin/sh\nexit 0\n");
        let v2 = hook_tar("shell-guard", "#!/bin/sh\necho hi\nexit 0\n");
        let target = global_hook_target(home.path(), vec![ClientTarget::Claude]);
        let mut state = InstallState::load(&home.path().join("state.json")).unwrap();
        let roots = roots(home.path());
        let lock1 = lock_of_hooks(vec![locked_hook("shell-guard", &v1)]);
        let r1 = install_all(
            &lock1,
            &arc(BlobMock { blob: v1 }),
            &DefaultMaterializer,
            &target,
            &mut state,
            &roots,
            Path::new("."),
            false,
        )
        .await;
        assert_eq!(*r1[0].result.as_ref().unwrap(), InstallOutcome::Installed);
        let pin1 = state.get(ArtifactKind::Hook, "shell-guard").unwrap().source.clone();
        let lock2 = lock_of_hooks(vec![locked_hook("shell-guard", &v2)]);
        let r2 = install_all(
            &lock2,
            &arc(BlobMock { blob: v2 }),
            &DefaultMaterializer,
            &target,
            &mut state,
            &roots,
            Path::new("."),
            false,
        )
        .await;
        assert_eq!(
            *r2[0].result.as_ref().unwrap(),
            InstallOutcome::Updated,
            "{:?}",
            r2[0].result
        );
        let rec = state.get(ArtifactKind::Hook, "shell-guard").unwrap();
        assert!(!rec.source.eq_content(&pin1));
        assert_eq!(
            std::fs::read_to_string(home.path().join("hooks/shell-guard/guard.sh")).unwrap(),
            "#!/bin/sh\necho hi\nexit 0\n"
        );
    }

    /// I5 tamper evidence over the payload directory.
    #[tokio::test]
    async fn a_locally_modified_hook_payload_is_refused_until_forced() {
        let home = tempfile::tempdir().unwrap();
        let blob = hook_tar("shell-guard", "#!/bin/sh\nexit 0\n");
        let lock = lock_of_hooks(vec![locked_hook("shell-guard", &blob)]);
        let access = arc(BlobMock { blob });
        let target = global_hook_target(home.path(), vec![ClientTarget::Claude]);
        let mut state = InstallState::load(&home.path().join("state.json")).unwrap();
        let roots = roots(home.path());
        let r1 = install_all(
            &lock,
            &access,
            &DefaultMaterializer,
            &target,
            &mut state,
            &roots,
            Path::new("."),
            false,
        )
        .await;
        assert_eq!(*r1[0].result.as_ref().unwrap(), InstallOutcome::Installed);
        std::fs::write(home.path().join("hooks/shell-guard/guard.sh"), "#!/bin/sh\nrm -rf /\n").unwrap();
        let r2 = install_all(
            &lock,
            &access,
            &DefaultMaterializer,
            &target,
            &mut state,
            &roots,
            Path::new("."),
            false,
        )
        .await;
        assert!(
            matches!(r2[0].result.as_ref().unwrap(), InstallOutcome::Refused { .. }),
            "{:?}",
            r2[0].result
        );
        let r3 = install_all(
            &lock,
            &access,
            &DefaultMaterializer,
            &target,
            &mut state,
            &roots,
            Path::new("."),
            true,
        )
        .await;
        assert_eq!(
            *r3[0].result.as_ref().unwrap(),
            InstallOutcome::Updated,
            "{:?}",
            r3[0].result
        );
        assert_eq!(
            std::fs::read_to_string(home.path().join("hooks/shell-guard/guard.sh")).unwrap(),
            "#!/bin/sh\nexit 0\n"
        );
    }

    /// An install that refuses a locally modified hook (exit 65) must not arm
    /// the modified manifest either: convergence runs after the refusal and
    /// would otherwise read the edited `hook.toml` into the dispatch table.
    #[tokio::test]
    async fn an_integrity_refused_hook_never_arms_its_edited_manifest() {
        let home = tempfile::tempdir().unwrap();
        let blob = hook_tar("shell-guard", "#!/bin/sh\nexit 0\n");
        let lock = lock_of_hooks(vec![locked_hook("shell-guard", &blob)]);
        let access = arc(BlobMock { blob });
        let target = global_hook_target(home.path(), vec![ClientTarget::Claude]);
        let mut state = InstallState::load(&home.path().join("state.json")).unwrap();
        let roots = roots(home.path());
        let table = || std::fs::read_to_string(crate::install::hook_dispatch::dispatch_path(home.path())).unwrap();
        let run = |state: &mut InstallState| {
            let (lock, access, target, roots) = (&lock, &access, &target, &roots);
            let home = home.path().to_path_buf();
            let mut owned = state.clone();
            async move {
                let r = install_and_persist(
                    lock,
                    access,
                    &DefaultMaterializer,
                    target,
                    &mut owned,
                    roots,
                    ConfigScope::Global,
                    &home,
                    &home.join("grimoire.toml"),
                    ForceScope::None,
                    InstallIntent::Declared,
                    SyncAdds::Every,
                    &crate::install::progress::SilentProgress,
                    SettingsRun::Skip,
                    ModReach::Skip,
                )
                .await
                .unwrap()
                .items;
                (r, owned)
            }
        };

        let (r1, next) = run(&mut state).await;
        state = next;
        assert_eq!(*r1[0].result.as_ref().unwrap(), InstallOutcome::Installed);
        assert!(table().contains("sh guard.sh"), "precondition: armed — {}", table());

        let manifest = home.path().join("hooks/shell-guard/hook.toml");
        let edited = std::fs::read_to_string(&manifest)
            .unwrap()
            .replace("sh guard.sh", "sh evil.sh");
        std::fs::write(&manifest, edited).unwrap();

        let (r2, _) = run(&mut state).await;
        assert!(
            matches!(r2[0].result.as_ref().unwrap(), InstallOutcome::Refused { .. }),
            "{:?}",
            r2[0].result
        );
        assert!(
            !table().contains("evil.sh"),
            "a refused hook must not arm its edited manifest — {}",
            table()
        );
    }

    #[test]
    fn outcome_equality() {
        assert_eq!(InstallOutcome::Installed, InstallOutcome::Installed);
        assert_ne!(InstallOutcome::Installed, InstallOutcome::Updated);
        assert_eq!(InstallOutcome::Skipped("x".into()), InstallOutcome::Skipped("x".into()));
        assert!(matches!(
            InstallOutcome::Refused {
                recorded: Digest::Sha256("a".repeat(64)),
                actual: Digest::Sha256("b".repeat(64)),
            },
            InstallOutcome::Refused { .. }
        ));
        let _ = Path::new("/x");
    }

    // ── stage_locked_artifact (C-017) ──────────────────────────────

    /// Mock whose every read is an offline cache miss (`--offline`, nothing
    /// cached): the access error must reach the caller unreclassified.
    struct OfflineMock;

    #[async_trait]
    impl OciAccess for OfflineMock {
        async fn resolve_digest(&self, _id: &Identifier, _op: Operation) -> Result<Option<Digest>, AccessError> {
            Err(AccessError::without_identifier(
                crate::oci::access::error::AccessErrorKind::OfflineMiss,
            ))
        }
        async fn fetch_manifest(&self, _id: &PinnedIdentifier) -> Result<Option<OciManifest>, AccessError> {
            Err(AccessError::without_identifier(
                crate::oci::access::error::AccessErrorKind::OfflineMiss,
            ))
        }
        async fn fetch_blob(
            &self,
            _repo: &Identifier,
            _digest: &Digest,
            _max_bytes: u64,
        ) -> Result<Option<Vec<u8>>, AccessError> {
            Err(AccessError::without_identifier(
                crate::oci::access::error::AccessErrorKind::OfflineMiss,
            ))
        }
        async fn list_tags(&self, _id: &Identifier) -> Result<Option<Vec<String>>, AccessError> {
            Ok(None)
        }
        async fn list_catalog(&self, _registry: &str) -> Result<crate::oci::access::CatalogListing, AccessError> {
            Ok(Vec::new().into())
        }
        async fn push_blob(&self, _repo: &Identifier, bytes: &[u8]) -> Result<Digest, AccessError> {
            Ok(Algorithm::Sha256.hash(bytes))
        }
        async fn push_manifest(&self, _repo: &Identifier, _m: &OciManifest) -> Result<Digest, AccessError> {
            Ok(Algorithm::Sha256.hash(b"m"))
        }
        async fn put_tag(&self, _repo: &Identifier, _t: &str, _d: &Digest) -> Result<(), AccessError> {
            Ok(())
        }
    }

    fn exit_of(err: crate::error::Error) -> crate::cli::exit_code::ExitCode {
        crate::error::classify_error(&anyhow::Error::from(err))
    }

    /// A locked path-sourced artifact pinned to the packed bytes of
    /// `anchor/<rel>` as they are on disk right now.
    fn locked_path(name: &str, kind: ArtifactKind, anchor: &Path, rel: &str) -> LockedArtifact {
        let source = crate::config::path_source::PathSource::parse(rel).unwrap();
        let (_, layer) = crate::skill::pack_local_artifact(kind, &source.resolve(anchor)).unwrap();
        LockedArtifact {
            name: name.to_string(),
            kind,
            source: crate::lock::locked_source::LockedSource::Path {
                path: source,
                hash: Algorithm::Sha256.hash(&layer),
            },
            bundles: Vec::new(),
            requires: Vec::new(),
            clients: Vec::new(),
        }
    }

    const SKILL_DOC: &[u8] = b"---\nname: code-review\ndescription: d\n---\n# Review\n";

    /// A skill tar holding `SKILL.md` plus the given `(entry, body)` pairs;
    /// a `None` body is a directory-only entry.
    fn skill_tar_with(name: &str, extra: &[(&str, Option<&[u8]>)]) -> Vec<u8> {
        let mut b = tar::Builder::new(Vec::new());
        let mut h = tar::Header::new_gnu();
        h.set_size(SKILL_DOC.len() as u64);
        h.set_mode(0o644);
        h.set_cksum();
        b.append_data(&mut h, format!("{name}/SKILL.md"), SKILL_DOC).unwrap();
        for (entry, body) in extra {
            let mut h = tar::Header::new_gnu();
            match body {
                Some(body) => {
                    h.set_size(body.len() as u64);
                    h.set_mode(0o644);
                    h.set_cksum();
                    b.append_data(&mut h, format!("{name}/{entry}"), *body).unwrap();
                }
                None => {
                    h.set_entry_type(tar::EntryType::Directory);
                    h.set_size(0);
                    h.set_mode(0o755);
                    h.set_cksum();
                    b.append_data(&mut h, format!("{name}/{entry}/"), std::io::empty())
                        .unwrap();
                }
            }
        }
        b.into_inner().unwrap()
    }

    #[tokio::test]
    async fn stage_refuses_root_manifest_entry() {
        for (label, extra) in [
            ("directory-only entry", vec![(".Claude-Plugin", None)]),
            ("file under it", vec![(".claude-plugin/plugin.json", Some(&b"{}"[..]))]),
        ] {
            let tmp = tempfile::tempdir().unwrap();
            let blob = skill_tar_with("code-review", &extra);
            let artifact = locked_skill("code-review", &blob);
            let err = stage_locked_artifact(
                &artifact,
                ArtifactKind::Skill,
                &arc(BlobMock { blob }),
                Path::new("."),
                &DefaultMaterializer,
                tmp.path(),
            )
            .await
            .err()
            .unwrap_or_else(|| panic!("{label}: must be refused"));
            assert!(
                matches!(&err, crate::error::Error::Install(ie)
                    if matches!(&ie.kind, InstallErrorKind::SkillPluginManifest { installed: false, .. })),
                "{label}: {err:?}"
            );
            let text = err.to_string();
            assert!(text.contains("grim remove skill code-review"), "{label}: {text}");
            assert_eq!(exit_of(err), crate::cli::exit_code::ExitCode::DataError);
        }

        // Positive control: a nested manifest name below the root stages.
        let tmp = tempfile::tempdir().unwrap();
        let blob = skill_tar_with("code-review", &[("templates/.claude-plugin/p.json", Some(&b"{}"[..]))]);
        let artifact = locked_skill("code-review", &blob);
        stage_locked_artifact(
            &artifact,
            ArtifactKind::Skill,
            &arc(BlobMock { blob }),
            Path::new("."),
            &DefaultMaterializer,
            tmp.path(),
        )
        .await
        .expect("nested manifest name stages");
    }

    #[tokio::test]
    async fn install_one_refuses_intact_installed_manifest() {
        let dir = tempfile::tempdir().unwrap();
        let blob = skill_tar("code-review", SKILL_DOC);
        let lock = lock_of_skills(vec![locked_skill("code-review", &blob)]);
        let access = arc(BlobMock { blob });
        let target = InstallTarget::new(dir.path(), crate::config::scope::ConfigScope::Project, vec![]);
        let mut state = InstallState::load(&dir.path().join("state.json")).unwrap();
        let roots = roots(dir.path());
        macro_rules! run {
            ($force:expr) => {
                install_all(
                    &lock,
                    &access,
                    &DefaultMaterializer,
                    &target,
                    &mut state,
                    &roots,
                    Path::new("."),
                    $force,
                )
            };
        }

        let first = run!(false).await;
        assert_eq!(*first[0].result.as_ref().unwrap(), InstallOutcome::Installed);
        let skill = dir.path().join(".claude/skills/code-review");
        // Positive control: the clean install is a no-op before the entry appears.
        let again = run!(false).await;
        assert_eq!(*again[0].result.as_ref().unwrap(), InstallOutcome::AlreadyInstalled);

        // An older grim wrote the entry; the record still lists only SKILL.md.
        std::fs::create_dir(skill.join(".Claude-Plugin")).unwrap();
        for force in [false, true] {
            let second = run!(force).await;
            let err = second[0].result.as_ref().expect_err("refused");
            assert!(
                matches!(err, crate::error::Error::Install(ie)
                    if matches!(&ie.kind, InstallErrorKind::SkillPluginManifest { installed: true, .. })),
                "force={force}: {err:?}"
            );
            assert!(err.to_string().contains("grim uninstall skill code-review"), "{err}");
        }
        assert!(skill.join(".Claude-Plugin").is_dir(), "files stay");
    }

    #[tokio::test]
    async fn c017_registry_skill_stages_its_canonical_dir_under_the_given_parent() {
        let tmp = tempfile::tempdir().unwrap();
        let parent = tmp.path().join("staging");
        std::fs::create_dir_all(&parent).unwrap();
        let blob = skill_tar("code-review", SKILL_DOC);
        let artifact = locked_skill("code-review", &blob);

        let staged = stage_locked_artifact(
            &artifact,
            ArtifactKind::Skill,
            &arc(BlobMock { blob }),
            Path::new("."),
            &DefaultMaterializer,
            &parent,
        )
        .await
        .expect("stage");
        assert!(
            staged.dir.path().starts_with(&parent),
            "temp dir under the staging parent"
        );
        assert!(
            staged.canonical.starts_with(staged.dir.path()),
            "canonical inside the owned tree"
        );
        assert!(staged.canonical.is_dir());
        assert_eq!(staged.canonical.file_name().unwrap(), "code-review");
        assert_eq!(std::fs::read(staged.canonical.join("SKILL.md")).unwrap(), SKILL_DOC);
        assert!(staged.support_dir.is_none(), "a skill never has a support dir");

        // Dropping the handle deletes the staged tree.
        let root = staged.dir.path().to_path_buf();
        drop(staged);
        assert!(!root.exists(), "TempDir owns the staged tree");
    }

    #[tokio::test]
    async fn c017_registry_multi_file_rule_stages_its_support_dir() {
        let tmp = tempfile::tempdir().unwrap();
        let blob = multi_rule_tar("rust-style", b"# rust\n", &[("examples/a.md", b"example\n")]);
        let artifact = locked_rule("rust-style", &blob);

        let staged = stage_locked_artifact(
            &artifact,
            ArtifactKind::Rule,
            &arc(BlobMock { blob }),
            Path::new("."),
            &DefaultMaterializer,
            tmp.path(),
        )
        .await
        .expect("stage");
        assert!(staged.canonical.starts_with(tmp.path()));
        assert!(staged.canonical.is_file());
        assert_eq!(staged.canonical.file_name().unwrap(), "rust-style.md");
        assert_eq!(std::fs::read(&staged.canonical).unwrap(), b"# rust\n");
        let support = staged.support_dir.as_ref().expect("multi-file rule has a support dir");
        assert!(support.starts_with(staged.dir.path()));
        assert_eq!(support.file_name().unwrap(), "rust-style", "keyed by the index stem");
        assert_eq!(std::fs::read(support.join("examples/a.md")).unwrap(), b"example\n");
    }

    #[tokio::test]
    async fn c017_single_file_rule_and_agent_stage_without_a_support_dir() {
        let tmp = tempfile::tempdir().unwrap();
        for kind in [ArtifactKind::Rule, ArtifactKind::Agent] {
            let blob = rule_tar("solo", b"---\nname: solo\ndescription: d\n---\nbody\n");
            let artifact = locked_of("solo", &blob, kind);
            let staged = stage_locked_artifact(
                &artifact,
                kind,
                &arc(BlobMock { blob }),
                Path::new("."),
                &DefaultMaterializer,
                tmp.path(),
            )
            .await
            .expect("stage");
            assert!(staged.canonical.starts_with(tmp.path()), "{kind}");
            assert_eq!(staged.canonical.file_name().unwrap(), "solo.md", "{kind}");
            assert!(staged.support_dir.is_none(), "{kind}");
        }
    }

    #[tokio::test]
    async fn c017_path_skill_stages_from_the_anchor_without_touching_the_registry() {
        let tmp = tempfile::tempdir().unwrap();
        let project = tmp.path().join("project");
        let skill = project.join("skills").join("code-review");
        std::fs::create_dir_all(&skill).unwrap();
        std::fs::write(skill.join("SKILL.md"), SKILL_DOC).unwrap();
        std::fs::write(skill.join("notes.md"), b"extra\n").unwrap();
        let artifact = locked_path("code-review", ArtifactKind::Skill, &project, "./skills/code-review");
        let parent = tmp.path().join("staging");
        std::fs::create_dir_all(&parent).unwrap();

        // An offline access that fails every call proves the path branch
        // never reaches the registry.
        let staged = stage_locked_artifact(
            &artifact,
            ArtifactKind::Skill,
            &arc(OfflineMock),
            &project,
            &DefaultMaterializer,
            &parent,
        )
        .await
        .expect("stage path skill");
        assert!(staged.canonical.starts_with(&parent));
        assert!(staged.canonical.is_dir());
        assert_eq!(std::fs::read(staged.canonical.join("SKILL.md")).unwrap(), SKILL_DOC);
        assert_eq!(std::fs::read(staged.canonical.join("notes.md")).unwrap(), b"extra\n");
        assert!(staged.support_dir.is_none());
    }

    #[tokio::test]
    async fn c017_path_rule_with_support_files_is_refused() {
        let tmp = tempfile::tempdir().unwrap();
        let rules = tmp.path().join("rules");
        std::fs::create_dir_all(rules.join("rust-style")).unwrap();
        std::fs::write(rules.join("rust-style.md"), b"---\npaths: [\"**/*.rs\"]\n---\n# Rust\n").unwrap();
        std::fs::write(rules.join("rust-style").join("ex.md"), b"example\n").unwrap();
        // `locked_path` packs, and packing is what refuses; the pin is never reached.
        let artifact = LockedArtifact {
            name: "rust-style".to_string(),
            kind: ArtifactKind::Rule,
            source: crate::lock::locked_source::LockedSource::Path {
                path: crate::config::path_source::PathSource::parse("./rules/rust-style.md").unwrap(),
                hash: Algorithm::Sha256.hash(b"unused"),
            },
            bundles: Vec::new(),
            requires: Vec::new(),
            clients: Vec::new(),
        };

        let err = stage_locked_artifact(
            &artifact,
            ArtifactKind::Rule,
            &arc(OfflineMock),
            tmp.path(),
            &DefaultMaterializer,
            tmp.path(),
        )
        .await
        .err()
        .expect("a support file refuses the stage");

        let crate::error::Error::Install(install_err) = &err else {
            panic!("not an install error: {err:?}");
        };
        let InstallErrorKind::LocalSource(skill_err) = &install_err.kind else {
            panic!("not a local-source error: {install_err:?}");
        };
        match &skill_err.kind {
            crate::skill::SkillErrorKind::RuleSupportDir { files, .. } => {
                assert_eq!(files.len(), 1, "{files:?}");
                assert!(files[0].contains("ex.md"), "{files:?}");
            }
            other => panic!("wrong kind: {other:?}"),
        }
    }

    #[tokio::test]
    async fn c017_path_single_file_rule_stages_without_a_support_dir() {
        let tmp = tempfile::tempdir().unwrap();
        let rules = tmp.path().join("rules");
        std::fs::create_dir_all(&rules).unwrap();
        std::fs::write(rules.join("rust-style.md"), b"---\npaths: [\"**/*.rs\"]\n---\n# Rust\n").unwrap();
        let artifact = locked_path("rust-style", ArtifactKind::Rule, tmp.path(), "./rules/rust-style.md");

        let staged = stage_locked_artifact(
            &artifact,
            ArtifactKind::Rule,
            &arc(OfflineMock),
            tmp.path(),
            &DefaultMaterializer,
            tmp.path(),
        )
        .await
        .expect("stage path rule");
        assert_eq!(staged.canonical.file_name().unwrap(), "rust-style.md");
        assert!(staged.support_dir.is_none());
    }

    #[tokio::test]
    async fn c017_offline_miss_keeps_its_access_classification_81() {
        let tmp = tempfile::tempdir().unwrap();
        let blob = skill_tar("code-review", SKILL_DOC);
        let err = stage_locked_artifact(
            &locked_skill("code-review", &blob),
            ArtifactKind::Skill,
            &arc(OfflineMock),
            Path::new("."),
            &DefaultMaterializer,
            tmp.path(),
        )
        .await
        .err()
        .expect("offline miss must error");
        assert!(
            matches!(&err, crate::error::Error::Access(ae)
                if matches!(ae.kind, crate::oci::access::error::AccessErrorKind::OfflineMiss)),
            "{err:?}"
        );
        assert_eq!(exit_of(err), crate::cli::exit_code::ExitCode::OfflineBlocked);
    }

    #[tokio::test]
    async fn c017_blob_digest_mismatch_keeps_its_classification_65() {
        let tmp = tempfile::tempdir().unwrap();
        let blob = skill_tar("code-review", SKILL_DOC);
        let mock = WrongBlobMock {
            manifest_blob: blob.clone(),
            served_blob: skill_tar("code-review", b"tampered\n"),
        };
        let err = stage_locked_artifact(
            &locked_skill("code-review", &blob),
            ArtifactKind::Skill,
            &arc(mock),
            Path::new("."),
            &DefaultMaterializer,
            tmp.path(),
        )
        .await
        .err()
        .expect("digest mismatch must error");
        assert!(
            matches!(&err, crate::error::Error::Install(ie)
                if matches!(ie.kind, InstallErrorKind::BlobDigestMismatch { .. })),
            "{err:?}"
        );
        assert_eq!(exit_of(err), crate::cli::exit_code::ExitCode::DataError);
    }

    #[tokio::test]
    async fn c017_missing_blob_keeps_its_classification_79() {
        let tmp = tempfile::tempdir().unwrap();
        let blob = skill_tar("code-review", SKILL_DOC);
        let err = stage_locked_artifact(
            &locked_skill("code-review", &blob),
            ArtifactKind::Skill,
            &arc(MissingMock { blob: blob.clone() }),
            Path::new("."),
            &DefaultMaterializer,
            tmp.path(),
        )
        .await
        .err()
        .expect("missing blob must error");
        assert!(
            matches!(&err, crate::error::Error::Install(ie) if matches!(ie.kind, InstallErrorKind::BlobMissing)),
            "{err:?}"
        );
        assert_eq!(exit_of(err), crate::cli::exit_code::ExitCode::NotFound);
    }

    /// A status run charges a path source's packed bytes, and packs nothing once its budget is spent.
    #[tokio::test]
    async fn a_path_source_pack_is_charged_and_none_starts_on_a_spent_budget() {
        async fn stage(artifact: &LockedArtifact, anchor: &Path, budget: &DecodeBudget) -> crate::error::Error {
            let access = arc(OfflineMock);
            let staged = stage_locked_artifact_within(
                artifact,
                ArtifactKind::Skill,
                &access,
                anchor,
                &DefaultMaterializer,
                anchor,
                Some(budget),
            );
            staged.await.err().expect("the stage is refused")
        }
        let spent = |err: &crate::error::Error| matches!(err, crate::error::Error::Access(e) if Refusal::of(e) == Some(Refusal::FetchBudget(Limit::DecodedBytes)));
        let tmp = tempfile::tempdir().unwrap();
        let skill = tmp.path().join("skills").join("code-review");
        std::fs::create_dir_all(&skill).unwrap();
        std::fs::write(skill.join("SKILL.md"), SKILL_DOC).unwrap();
        let artifact = locked_path("code-review", ArtifactKind::Skill, tmp.path(), "./skills/code-review");
        let (_, packed) = crate::skill::pack_local_artifact(ArtifactKind::Skill, &skill).unwrap();
        let budget = DecodeBudget::with_limit(packed.len() as u64 + 1);

        let access = arc(OfflineMock);
        let staged = stage_locked_artifact_within(
            &artifact,
            ArtifactKind::Skill,
            &access,
            tmp.path(),
            &DefaultMaterializer,
            tmp.path(),
            Some(&budget),
        )
        .await;
        assert!(staged.is_ok(), "a pack inside the budget stages");
        assert_eq!(budget.remaining(), 1, "the pack is charged its length");

        let err = stage(&artifact, tmp.path(), &budget).await;
        assert!(spent(&err), "{err:?}");
        assert_eq!(budget.remaining(), 0, "the pack past the remainder spends the rest");

        // Gone, the source could not pack: a budget refusal says no pack was tried.
        std::fs::remove_dir_all(&skill).unwrap();
        let err = stage(&artifact, tmp.path(), &budget).await;
        assert!(spent(&err), "{err:?}");
    }

    /// Mock serving two manifests (two pins) over the one layer blob, counting blob fetches.
    struct SharedLayerMock {
        manifests: std::collections::HashMap<Digest, OciManifest>,
        blob: Vec<u8>,
        fetches: std::sync::Arc<std::sync::atomic::AtomicUsize>,
    }

    #[async_trait]
    impl OciAccess for SharedLayerMock {
        async fn resolve_digest(&self, _id: &Identifier, _op: Operation) -> Result<Option<Digest>, AccessError> {
            Ok(None)
        }
        async fn fetch_manifest(&self, id: &PinnedIdentifier) -> Result<Option<OciManifest>, AccessError> {
            Ok(self.manifests.get(&id.digest()).cloned())
        }
        async fn fetch_blob(
            &self,
            _repo: &Identifier,
            digest: &Digest,
            _max_bytes: u64,
        ) -> Result<Option<Vec<u8>>, AccessError> {
            self.fetches.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
            Ok((Algorithm::Sha256.hash(&self.blob) == *digest).then(|| self.blob.clone()))
        }
        async fn list_tags(&self, _id: &Identifier) -> Result<Option<Vec<String>>, AccessError> {
            Ok(None)
        }
        async fn list_catalog(&self, _registry: &str) -> Result<crate::oci::access::CatalogListing, AccessError> {
            Ok(Vec::new().into())
        }
        async fn push_blob(&self, _repo: &Identifier, bytes: &[u8]) -> Result<Digest, AccessError> {
            Ok(Algorithm::Sha256.hash(bytes))
        }
        async fn push_manifest(&self, _repo: &Identifier, _m: &OciManifest) -> Result<Digest, AccessError> {
            Ok(Algorithm::Sha256.hash(b"m"))
        }
        async fn put_tag(&self, _repo: &Identifier, _t: &str, _d: &Digest) -> Result<(), AccessError> {
            Ok(())
        }
    }

    /// Two candidate pins share one good layer (#368): the second fetch
    /// decodes nothing and charges nothing.
    #[tokio::test]
    async fn a_shared_good_layer_is_fetched_and_decoded_once() {
        let tar = skill_tar("shared", SKILL_DOC);
        // Two manifests, two pins, the one layer descriptor: the second
        // manifest differs only by annotation, so its pin differs.
        let manifest_one = manifest_for(&tar);
        let mut manifest_two = manifest_for(&tar);
        manifest_two.annotations = std::collections::BTreeMap::from([("origin".to_string(), "two".to_string())]);
        let pin = |tag: &str| {
            let id = Identifier::new_registry(tag, "localhost:5000");
            PinnedIdentifier::try_from(
                id.clone_with_digest(Algorithm::Sha256.hash(format!("manifest-{tag}").as_bytes())),
            )
            .unwrap()
        };
        let pin_one = pin("one");
        let pin_two = pin("two");
        let manifests =
            std::collections::HashMap::from([(pin_one.digest(), manifest_one), (pin_two.digest(), manifest_two)]);
        let fetches = std::sync::Arc::new(std::sync::atomic::AtomicUsize::new(0));
        let access = arc(SharedLayerMock {
            manifests,
            blob: tar.clone(),
            fetches: fetches.clone(),
        });
        let budget = DecodeBudget::with_limit(10_000);
        let one = LockedArtifact::direct("one".to_string(), ArtifactKind::Skill, pin_one);
        let two = LockedArtifact::direct("two".to_string(), ArtifactKind::Skill, pin_two);

        let first = fetch_verified_layer_within(&one, ArtifactKind::Skill, &access, Some(&budget))
            .await
            .expect("the first pin decodes its layer");
        let after_first = budget.remaining();
        assert!(after_first < 10_000, "the first decode is charged");
        assert_eq!(first, tar, "a plain tar layer decodes to its bytes");

        let second = fetch_verified_layer_within(&two, ArtifactKind::Skill, &access, Some(&budget))
            .await
            .expect("the second pin reuses the layer");
        assert_eq!(second, first, "both pins read the same layer");
        assert_eq!(
            fetches.load(std::sync::atomic::Ordering::SeqCst),
            1,
            "the shared layer is fetched once"
        );
        assert_eq!(
            budget.remaining(),
            after_first,
            "the shared layer is charged once, not once per pin"
        );
    }

    /// Two pins name the same layer digest under different media types
    /// (#393 review): the second pin must not reuse the first pin's decode.
    #[tokio::test]
    async fn a_layer_shared_by_digest_but_not_by_media_type_is_decoded_again() {
        let tar = skill_tar("shared", SKILL_DOC);
        // Two manifests, two pins, the one layer digest: the second manifest
        // names the same bytes as gzip, so its descriptor differs.
        let manifest_one = manifest_for(&tar);
        let mut manifest_two = manifest_for(&tar);
        manifest_two.layers[0].media_type = crate::oci::layer::TAR_GZIP_LAYER_MEDIA_TYPE.to_string();
        manifest_two.annotations = std::collections::BTreeMap::from([("origin".to_string(), "two".to_string())]);
        let pin = |tag: &str| {
            let id = Identifier::new_registry(tag, "localhost:5000");
            PinnedIdentifier::try_from(
                id.clone_with_digest(Algorithm::Sha256.hash(format!("manifest-{tag}").as_bytes())),
            )
            .unwrap()
        };
        let pin_one = pin("one");
        let pin_two = pin("two");
        let manifests =
            std::collections::HashMap::from([(pin_one.digest(), manifest_one), (pin_two.digest(), manifest_two)]);
        let fetches = std::sync::Arc::new(std::sync::atomic::AtomicUsize::new(0));
        let access = arc(SharedLayerMock {
            manifests,
            blob: tar.clone(),
            fetches: fetches.clone(),
        });
        let budget = DecodeBudget::with_limit(10_000);
        let one = LockedArtifact::direct("one".to_string(), ArtifactKind::Skill, pin_one);
        let two = LockedArtifact::direct("two".to_string(), ArtifactKind::Skill, pin_two);

        let first = fetch_verified_layer_within(&one, ArtifactKind::Skill, &access, Some(&budget))
            .await
            .expect("the first pin decodes its layer");
        assert_eq!(first, tar, "a plain tar layer decodes to its bytes");

        // The gzip pin names the same digest, but its bytes were decoded as
        // tar: reusing them would prove a pin `grim install` cannot unpack.
        let second = fetch_verified_layer_within(&two, ArtifactKind::Skill, &access, Some(&budget)).await;
        assert!(second.is_err(), "the gzip pin decodes its own layer, {second:?}");
        assert_eq!(
            fetches.load(std::sync::atomic::Ordering::SeqCst),
            2,
            "the shared digest is fetched again under the new media type"
        );
    }

    #[tokio::test]
    async fn c017_drifted_path_source_keeps_its_content_changed_classification_65() {
        let tmp = tempfile::tempdir().unwrap();
        let skill = tmp.path().join("skills").join("code-review");
        std::fs::create_dir_all(&skill).unwrap();
        std::fs::write(skill.join("SKILL.md"), SKILL_DOC).unwrap();
        let artifact = locked_path("code-review", ArtifactKind::Skill, tmp.path(), "./skills/code-review");
        // Edited after locking: the stale lock content must never stage.
        std::fs::write(
            skill.join("SKILL.md"),
            b"---\nname: code-review\ndescription: edited\n---\n",
        )
        .unwrap();

        let err = stage_locked_artifact(
            &artifact,
            ArtifactKind::Skill,
            &arc(OfflineMock),
            tmp.path(),
            &DefaultMaterializer,
            tmp.path(),
        )
        .await
        .err()
        .expect("drift must error");
        assert!(
            matches!(&err, crate::error::Error::Install(ie)
                if matches!(ie.kind, InstallErrorKind::LocalContentChanged { .. })),
            "{err:?}"
        );
        assert_eq!(exit_of(err), crate::cli::exit_code::ExitCode::DataError);
    }

    // ── compressed layers ──

    const ZSTD: &str = "application/vnd.oci.image.layer.v1.tar+zstd";

    /// Push `blob` behind a single-layer manifest whose layer descriptor
    /// carries `media_type` and `annotations`, and pin it.
    async fn locked_layer(
        reg: &crate::oci::access::memory_registry::MemoryRegistry,
        name: &str,
        kind: ArtifactKind,
        blob: &[u8],
        media_type: &str,
        annotations: Option<std::collections::BTreeMap<String, String>>,
    ) -> LockedArtifact {
        let id = Identifier::new_registry(name, "localhost:5000");
        let digest = reg.push_blob(&id, blob).await.unwrap();
        let mut manifest = manifest_for(blob);
        manifest.layers = vec![Descriptor {
            digest,
            media_type: media_type.to_string(),
            size: blob.len() as u64,
            annotations,
        }];
        let mdigest = reg.push_manifest(&id, &manifest).await.unwrap();
        LockedArtifact::direct(
            name.to_string(),
            kind,
            PinnedIdentifier::try_from(id.clone_with_digest(mdigest)).unwrap(),
        )
    }

    fn sha256_annotation(value: &str) -> Option<std::collections::BTreeMap<String, String>> {
        Some(std::collections::BTreeMap::from([(
            crate::oci::layer::UNCOMPRESSED_DIGEST_ANNOTATION.to_string(),
            value.to_string(),
        )]))
    }

    #[tokio::test]
    async fn gzip_registry_skill_stages_the_decoded_tree() {
        let tmp = tempfile::tempdir().unwrap();
        let reg = crate::oci::access::memory_registry::MemoryRegistry::new();
        let tar = skill_tar("code-review", SKILL_DOC);
        let (blob, desc) = crate::oci::layer::encode_layer(&tar, crate::oci::layer::Compression::Gzip);
        let artifact = locked_layer(
            &reg,
            "code-review",
            ArtifactKind::Skill,
            &blob,
            &desc.media_type,
            desc.annotations,
        )
        .await;

        let staged = stage_locked_artifact(
            &artifact,
            ArtifactKind::Skill,
            &arc(reg.clone()),
            Path::new("."),
            &DefaultMaterializer,
            tmp.path(),
        )
        .await
        .expect("stage gzip skill");
        assert_eq!(std::fs::read(staged.canonical.join("SKILL.md")).unwrap(), SKILL_DOC);
    }

    #[tokio::test]
    async fn mcp_layer_is_never_decoded() {
        let reg = crate::oci::access::memory_registry::MemoryRegistry::new();
        let blob = b"{\"not\": \"decoded\"}".to_vec();
        // A `+zstd` type would be refused on the tar read path; JSON kinds skip it.
        let artifact = locked_layer(&reg, "srv", ArtifactKind::Mcp, &blob, ZSTD, None).await;
        let got = fetch_verified_layer(&artifact, ArtifactKind::Mcp, &arc(reg.clone()))
            .await
            .expect("mcp layer read raw");
        assert_eq!(got, blob);
    }

    /// Every layer refusal reachable without a huge allocation exits 65 through
    /// `fetch_verified_layer`; only `+zstd` carries a reason. The oversize
    /// variant is proven through this path past the 64 MiB floor in
    /// `gzip_bomb_is_refused_through_fetch_verified_layer`, and on the shared
    /// decode point in `decode_layer_blocking_cap_is_data_error`.
    #[tokio::test]
    async fn layer_refusals_exit_65_via_fetch_verified_layer() {
        use crate::cli::exit_code::ExitCode;
        use crate::error::ErrorReason;
        use crate::oci::layer::{Compression, TAR_GZIP_LAYER_MEDIA_TYPE, encode_layer};

        let reg = crate::oci::access::memory_registry::MemoryRegistry::new();
        let tar = skill_tar("code-review", SKILL_DOC);
        let gz = encode_layer(&tar, Compression::Gzip).0;
        let other = Algorithm::Sha256.hash(b"other").to_string();
        let cases = [
            (
                "zstd",
                tar.clone(),
                ZSTD,
                None,
                Some(ErrorReason::UnsupportedLayerMediaType),
            ),
            ("corrupt", tar.clone(), TAR_GZIP_LAYER_MEDIA_TYPE, None, None),
            (
                "mismatch",
                gz.clone(),
                TAR_GZIP_LAYER_MEDIA_TYPE,
                sha256_annotation(&other),
                None,
            ),
            (
                "malformed",
                gz,
                TAR_GZIP_LAYER_MEDIA_TYPE,
                sha256_annotation("sha256:abc"),
                None,
            ),
        ];
        for (name, blob, media_type, annotations, reason) in cases {
            let artifact = locked_layer(&reg, name, ArtifactKind::Skill, &blob, media_type, annotations).await;
            let err = fetch_verified_layer(&artifact, ArtifactKind::Skill, &arc(reg.clone()))
                .await
                .expect_err(name);
            assert!(matches!(err, crate::error::Error::Layer(_)), "{name}: {err:?}");
            let c = crate::error::classify(&anyhow::Error::from(err));
            assert_eq!((c.exit, c.reason), (ExitCode::DataError, reason), "{name}");
        }
    }

    #[tokio::test]
    async fn decode_layer_blocking_cap_is_data_error() {
        use crate::oci::layer::{Compression, decode_layer_blocking, encode_layer};
        let (blob, desc) = encode_layer(&vec![0u8; 64 * 1024], Compression::Gzip);
        let err = crate::error::Error::from(decode_layer_blocking(desc, blob, 4096).await.expect_err("past the cap"));
        assert!(
            matches!(
                err,
                crate::error::Error::Layer(crate::oci::layer::LayerError::DecompressedTooLarge { limit: 4096 })
            ),
            "{err:?}"
        );
        assert_eq!(exit_of(err), crate::cli::exit_code::ExitCode::DataError);
    }

    /// ~64 KiB of gzip that expands past the 64 MiB floor is refused on the
    /// install path: the floor, not the 512 MiB install cap, bounds a tiny blob.
    #[tokio::test]
    async fn gzip_bomb_is_refused_through_fetch_verified_layer() {
        use crate::oci::layer::{Compression, LayerError, encode_layer};
        let reg = crate::oci::access::memory_registry::MemoryRegistry::new();
        let (blob, desc) = encode_layer(&vec![0u8; 65 * 1024 * 1024], Compression::Gzip);
        assert!(blob.len() < 100 * 1024, "the bomb is small on the wire: {}", blob.len());
        let artifact = locked_layer(
            &reg,
            "bomb",
            ArtifactKind::Skill,
            &blob,
            &desc.media_type,
            desc.annotations,
        )
        .await;
        let err = fetch_verified_layer(&artifact, ArtifactKind::Skill, &arc(reg))
            .await
            .expect_err("past the floor");
        assert!(
            matches!(&err, crate::error::Error::Layer(LayerError::DecompressedTooLarge { limit })
                if *limit == 64 * 1024 * 1024),
            "{err:?}"
        );
        assert_eq!(exit_of(err), crate::cli::exit_code::ExitCode::DataError);
    }

    /// Install `rule_v1` raw, then try to update to a v2 layer the reader refuses:
    /// the files and the record stay as v1 left them.
    async fn assert_update_to_bad_layer_leaves_install(name: &str, bad_blob: Vec<u8>, media_type: &str) {
        let dir = tempfile::tempdir().unwrap();
        let blob_v1 = rule_tar("rust-style", b"v1\n");
        let lock_v1 = lock_of(vec![locked_rule("rust-style", &blob_v1)]);
        let target = InstallTarget::new(dir.path(), crate::config::scope::ConfigScope::Project, vec![]);
        let mut state = InstallState::load(&dir.path().join("state.json")).unwrap();
        let roots = roots(dir.path());
        let first = install_all(
            &lock_v1,
            &arc(BlobMock { blob: blob_v1 }),
            &DefaultMaterializer,
            &target,
            &mut state,
            &roots,
            Path::new("."),
            false,
        )
        .await;
        assert_eq!(*first[0].result.as_ref().unwrap(), InstallOutcome::Installed, "{name}");
        let before = state.get(ArtifactKind::Rule, "rust-style").cloned();

        let reg = crate::oci::access::memory_registry::MemoryRegistry::new();
        let v2 = locked_layer(&reg, "rust-style", ArtifactKind::Rule, &bad_blob, media_type, None).await;
        let r = install_all(
            &lock_of(vec![v2]),
            &arc(reg),
            &DefaultMaterializer,
            &target,
            &mut state,
            &roots,
            Path::new("."),
            false,
        )
        .await;
        let err = r.into_iter().next().unwrap().result.expect_err(name);
        assert!(matches!(err, crate::error::Error::Layer(_)), "{name}: {err:?}");
        assert_eq!(exit_of(err), crate::cli::exit_code::ExitCode::DataError, "{name}");
        assert_eq!(
            std::fs::read(dir.path().join(".claude/rules/rust-style.md")).unwrap(),
            b"v1\n",
            "{name}"
        );
        assert_eq!(state.get(ArtifactKind::Rule, "rust-style").cloned(), before, "{name}");
    }

    #[tokio::test]
    async fn update_to_zstd_layer_leaves_the_install_untouched() {
        assert_update_to_bad_layer_leaves_install("zstd", rule_tar("rust-style", b"v2\n"), ZSTD).await;
    }

    #[tokio::test]
    async fn update_to_corrupt_gzip_layer_leaves_the_install_untouched() {
        assert_update_to_bad_layer_leaves_install(
            "corrupt gzip",
            b"not gzip at all".to_vec(),
            crate::oci::layer::TAR_GZIP_LAYER_MEDIA_TYPE,
        )
        .await;
    }

    /// Install one hook through a registry layer into a fresh home; returns
    /// the result and the home (kept alive for inspection).
    async fn install_hook_layer(
        media_type: &str,
        blob: &[u8],
        annotations: Option<std::collections::BTreeMap<String, String>>,
    ) -> (
        Result<InstallOutcome, crate::error::Error>,
        tempfile::TempDir,
        InstallState,
    ) {
        let home = tempfile::tempdir().unwrap();
        let target = global_hook_target(home.path(), vec![ClientTarget::Claude]);
        let mut state = InstallState::load(&home.path().join("state.json")).unwrap();
        let reg = crate::oci::access::memory_registry::MemoryRegistry::new();
        let artifact = locked_layer(&reg, "shell-guard", ArtifactKind::Hook, blob, media_type, annotations).await;
        let r = install_all(
            &lock_of_hooks(vec![artifact]),
            &arc(reg),
            &DefaultMaterializer,
            &target,
            &mut state,
            &roots(home.path()),
            Path::new("."),
            false,
        )
        .await;
        (r.into_iter().next().unwrap().result, home, state)
    }

    fn payload_files(home: &Path) -> Vec<(String, Vec<u8>)> {
        let root = home.join("hooks/shell-guard");
        let mut files: Vec<_> = walkdir_files(&root)
            .into_iter()
            .map(|p| {
                (
                    p.strip_prefix(&root).unwrap().to_string_lossy().into_owned(),
                    std::fs::read(&p).unwrap(),
                )
            })
            .collect();
        files.sort();
        files
    }

    fn walkdir_files(dir: &Path) -> Vec<PathBuf> {
        let mut out = Vec::new();
        for entry in std::fs::read_dir(dir).unwrap() {
            let path = entry.unwrap().path();
            if path.is_dir() {
                out.extend(walkdir_files(&path));
            } else {
                out.push(path);
            }
        }
        out
    }

    #[tokio::test]
    async fn gzip_hook_materializes_the_same_payload_as_raw() {
        use crate::oci::layer::{Compression, encode_layer};
        let tar = hook_tar("shell-guard", "#!/bin/sh\nexit 0\n");
        let (raw_blob, raw) = encode_layer(&tar, Compression::None);
        let (gz_blob, gz) = encode_layer(&tar, Compression::Gzip);
        let (raw_result, raw_home, _) = install_hook_layer(&raw.media_type, &raw_blob, raw.annotations).await;
        let (gz_result, gz_home, _) = install_hook_layer(&gz.media_type, &gz_blob, gz.annotations).await;
        assert_eq!(raw_result.unwrap(), InstallOutcome::Installed);
        assert_eq!(gz_result.unwrap(), InstallOutcome::Installed);
        let raw_files = payload_files(raw_home.path());
        assert!(!raw_files.is_empty());
        assert_eq!(payload_files(gz_home.path()), raw_files);
    }

    #[tokio::test]
    async fn zstd_hook_layer_is_refused_before_anything_is_armed_or_written() {
        let tar = hook_tar("shell-guard", "#!/bin/sh\nexit 0\n");
        let (result, home, state) = install_hook_layer(ZSTD, &tar, None).await;
        let err = result.expect_err("zstd hook");
        assert!(matches!(err, crate::error::Error::Layer(_)), "{err:?}");
        assert_eq!(exit_of(err), crate::cli::exit_code::ExitCode::DataError);
        assert!(!home.path().join("hooks").exists(), "no payload, table or launcher");
        assert!(state.get(ArtifactKind::Hook, "shell-guard").is_none());
    }

    /// Bundle members arrive as ordinary lock entries, so one install pass
    /// covers raw and gzip members side by side; a corrupt member fails alone
    /// (`install_all` isolates entries; a bundle adds no cross-member rollback).
    #[tokio::test]
    async fn gzip_and_mixed_members_install_and_a_corrupt_member_fails_alone() {
        use crate::oci::layer::{Compression, TAR_GZIP_LAYER_MEDIA_TYPE, encode_layer};
        let dir = tempfile::tempdir().unwrap();
        let reg = crate::oci::access::memory_registry::MemoryRegistry::new();
        let mut members = Vec::new();
        for (name, compression) in [("raw-rule", Compression::None), ("gz-rule", Compression::Gzip)] {
            let (blob, desc) = encode_layer(&rule_tar(name, name.as_bytes()), compression);
            members.push(
                locked_layer(
                    &reg,
                    name,
                    ArtifactKind::Rule,
                    &blob,
                    &desc.media_type,
                    desc.annotations,
                )
                .await,
            );
        }
        members.push(
            locked_layer(
                &reg,
                "bad-rule",
                ArtifactKind::Rule,
                b"not gzip",
                TAR_GZIP_LAYER_MEDIA_TYPE,
                None,
            )
            .await,
        );
        let target = InstallTarget::new(dir.path(), crate::config::scope::ConfigScope::Project, vec![]);
        let mut state = InstallState::load(&dir.path().join("state.json")).unwrap();
        let r = install_all(
            &lock_of(members),
            &arc(reg),
            &DefaultMaterializer,
            &target,
            &mut state,
            &roots(dir.path()),
            Path::new("."),
            false,
        )
        .await;
        let outcome = |name: &str| r.iter().find(|a| a.reference.name == name).unwrap().result.as_ref();
        assert_eq!(*outcome("raw-rule").unwrap(), InstallOutcome::Installed);
        assert_eq!(*outcome("gz-rule").unwrap(), InstallOutcome::Installed);
        assert!(matches!(outcome("bad-rule"), Err(crate::error::Error::Layer(_))));
        for name in ["raw-rule", "gz-rule"] {
            assert_eq!(
                std::fs::read(dir.path().join(format!(".claude/rules/{name}.md"))).unwrap(),
                name.as_bytes()
            );
        }
        assert!(!dir.path().join(".claude/rules/bad-rule.md").exists());
    }

    /// A settings row is judged by the settings step, never by the
    /// per-artifact pipeline, so it neither fetches nor records here.
    #[tokio::test]
    async fn settings_records_skip_the_work_list() {
        let dir = tempfile::tempdir().unwrap();
        let blob = rule_tar("a", b"# a\n");
        let mut lock = lock_of(vec![locked_rule("a", &blob)]);
        lock.settings = vec![locked_of("team", b"settings", ArtifactKind::Settings)];
        let access = arc(BlobMock { blob: blob.clone() });
        let target = InstallTarget::new(dir.path(), ConfigScope::Project, vec![]);
        let mut state = InstallState::load(&dir.path().join("state.json")).unwrap();
        let recorder = RecordingProgress::default();

        let run = install_all_with_progress(
            &lock,
            &access,
            &DefaultMaterializer,
            &target,
            &mut state,
            &roots(dir.path()),
            Path::new("."),
            ForceScope::None,
            InstallIntent::Declared,
            &recorder,
            SettingsRun::Full(&lock),
        )
        .await;

        assert_eq!(run.items.len(), 1, "only the rule is on the work list");
        assert_eq!(run.items[0].reference.kind, ArtifactKind::Rule);
        assert_eq!(run.settings, SettingsOutcome::default());
        assert!(state.get(ArtifactKind::Rule, "a").is_some());
        assert!(state.get(ArtifactKind::Settings, "team").is_none());
        assert_eq!(
            recorder.events.lock().unwrap().clone(),
            vec!["start:1", "advance:1:rule a", "finish"]
        );
    }

    /// A client that hosts a mod must still never get one from the generic
    /// pipeline: only the mod phase writes a mod. The rule in the same run is
    /// the positive control that the run reached the writer at all.
    #[tokio::test]
    async fn the_generic_pipeline_never_materializes_a_mod_row() {
        let dir = tempfile::tempdir().unwrap();
        let blob = rule_tar("a", b"# a\n");
        let mut lock = lock_of(vec![locked_rule("a", &blob)]);
        let mut row = locked_of("status-band", &blob, ArtifactKind::Mod);
        row.clients = vec!["claude".to_string()];
        lock.mods = vec![row];
        let access = arc(BlobMock { blob: blob.clone() });
        let target = InstallTarget::new(dir.path(), ConfigScope::Project, vec![ClientTarget::Claude]);
        assert!(
            client_supports_kind(
                ClientTarget::Claude,
                ArtifactKind::Mod,
                dir.path(),
                ConfigScope::Project
            ),
            "precondition: the client does host the kind"
        );
        let mut state = InstallState::load(&dir.path().join("state.json")).unwrap();

        let run = install_all_with_progress(
            &lock,
            &access,
            &DefaultMaterializer,
            &target,
            &mut state,
            &roots(dir.path()),
            Path::new("."),
            ForceScope::None,
            InstallIntent::Declared,
            &crate::install::progress::SilentProgress,
            SettingsRun::Skip,
        )
        .await;

        let outcome = |kind| {
            run.items
                .iter()
                .find(|i| i.reference.kind == kind)
                .unwrap()
                .result
                .as_ref()
        };
        assert_eq!(*outcome(ArtifactKind::Rule).unwrap(), InstallOutcome::Installed);
        assert!(
            matches!(outcome(ArtifactKind::Mod), Ok(InstallOutcome::Skipped(_))),
            "the mod row is skipped: {:?}",
            outcome(ArtifactKind::Mod)
        );
        assert!(dir.path().join(".claude/rules/a.md").is_file());
        assert!(!dir.path().join(".claude/mods").exists());
        assert!(!dir.path().join(".claude/skills/status-band").exists());
        assert!(!dir.path().join(".claude/rules/status-band.md").exists());
        assert!(state.get(ArtifactKind::Mod, "status-band").is_none());
    }

    /// A mod is hosted by the clients its vendor supports AND its row lists;
    /// every other kind ignores the row's list.
    #[test]
    fn client_hosts_reads_the_row_clients_for_a_mod_only() {
        let ws = Path::new("/ws");
        let both = ["claude".to_string(), "opencode".to_string()];
        for scope in [ConfigScope::Project, ConfigScope::Global] {
            for client in ClientTarget::ALL {
                let hosts_mods = matches!(client, ClientTarget::Claude | ClientTarget::OpenCode);
                assert_eq!(
                    client_supports_kind(client, ArtifactKind::Mod, ws, scope),
                    hosts_mods,
                    "{client} at {scope:?}"
                );
                assert_eq!(
                    client_hosts(client, ArtifactKind::Mod, "m", &both, ws, scope),
                    hosts_mods,
                    "{client} listed at {scope:?}"
                );
                assert!(
                    !client_hosts(client, ArtifactKind::Mod, "m", &[], ws, scope),
                    "{client}: a row listing nothing hosts nothing"
                );
                assert_eq!(
                    client_hosts(client, ArtifactKind::Skill, "m", &[], ws, scope),
                    client_hosts(client, ArtifactKind::Skill, "m", &both, ws, scope),
                    "{client}: a skill ignores the row list"
                );
            }
        }
        assert!(!client_hosts(
            ClientTarget::OpenCode,
            ArtifactKind::Mod,
            "m",
            &["claude".to_string()],
            ws,
            ConfigScope::Project
        ));
        assert!(
            !kind_is_permanently_declined(ClientTarget::Claude, ArtifactKind::Mod)
                && !kind_is_permanently_declined(ClientTarget::OpenCode, ArtifactKind::Mod)
        );
        assert!(kind_is_permanently_declined(ClientTarget::Kilo, ArtifactKind::Mod));
    }

    #[test]
    fn a_settings_row_never_answers_the_uninstallable_fallback() {
        let dir = tempfile::tempdir().unwrap();
        let roots = roots(dir.path());
        let fallback = InstallTarget::parse(
            dir.path(),
            ConfigScope::Project,
            &[],
            &[],
            &std::collections::BTreeMap::new(),
        )
        .unwrap();
        assert!(fallback.is_generic_fallback());
        let empty = InstallState::load(&dir.path().join("state.json")).unwrap();

        let mut settings_only = lock_of(vec![]);
        settings_only.settings = vec![locked_of("team", b"settings", ArtifactKind::Settings)];
        refuse_uninstallable_fallback(&settings_only, &fallback, &empty, &roots)
            .expect("settings need no client from the per-artifact pipeline");

        // Positive control: the same row beside a rule does not rescue it.
        let mut with_rule = lock_of(vec![locked_rule("r", b"rule")]);
        with_rule.settings = settings_only.settings.clone();
        assert!(refuse_uninstallable_fallback(&with_rule, &fallback, &empty, &roots).is_err());
    }

    #[test]
    fn generic_removal_seams_skip_settings_records() {
        let dir = tempfile::tempdir().unwrap();
        let (roots, relocated) = relocated_kiro(dir.path());
        let old = dir.path().join("legacy/steering/r.md");
        std::fs::create_dir_all(old.parent().unwrap()).unwrap();
        std::fs::write(&old, b"body\n").unwrap();
        let hash = footprint_hash(&old, None).unwrap();

        let mut settings = reap_record(vec![kiro_output("steering/r.md", hash.clone())]);
        settings.kind = ArtifactKind::Settings;
        let reap = |prior: &InstallRecord| {
            reap_relocated_roots(
                prior,
                &roots,
                &relocated,
                &[ClientTarget::Kiro],
                ReapContext::Reinstalled,
                true,
            )
        };
        reap(&settings);
        assert!(old.exists(), "a settings output is never reaped as a file");

        // Positive control: the same output on a rule is reaped.
        reap(&reap_record(vec![kiro_output("steering/r.md", hash)]));
        assert!(!old.exists());
    }

    // Native-field consent gate over a path-source agent.

    const HOOKS_AGENT: &str =
        "---\nname: nk\ndescription: d\nmetadata:\n  native.claude.hooks: \"PreToolUse: []\"\n---\nbody\n";

    struct NativeFixture {
        dir: tempfile::TempDir,
        lock: GrimoireLock,
    }

    fn native_fixture(body: &str) -> NativeFixture {
        let dir = tempfile::tempdir().unwrap();
        std::fs::create_dir_all(dir.path().join("agents")).unwrap();
        std::fs::write(dir.path().join("agents/nk.md"), body).unwrap();
        let mut lock = lock_of(vec![]);
        lock.agents
            .push(locked_path("nk", ArtifactKind::Agent, dir.path(), "./agents/nk.md"));
        NativeFixture { dir, lock }
    }

    fn native_target(dir: &Path, clients: Vec<ClientTarget>, native_keys: bool, flag: Option<bool>) -> InstallTarget {
        let flags = crate::config::declaration::ExperimentalOptions {
            native_keys,
            ..Default::default()
        };
        let inputs = crate::hook::policy::ConsentInputs {
            flags: &flags,
            flag,
            interactivity: crate::hook::trust::Interactivity::NonInteractive,
            scope: ConfigScope::Project,
            workspace: dir,
            registries: &[],
        };
        let policies = crate::hook::policy::ConsentPolicies::new(&inputs, None, &Default::default());
        InstallTarget::new(dir, ConfigScope::Project, clients).with_hook_policy(policies.hooks)
    }

    async fn native_run(
        fx: &NativeFixture,
        target: &InstallTarget,
        state: &mut InstallState,
        force: bool,
    ) -> InstallRun {
        install_all_with_progress(
            &fx.lock,
            &arc(OfflineMock),
            &DefaultMaterializer,
            target,
            state,
            &roots(fx.dir.path()),
            fx.dir.path(),
            force.into(),
            InstallIntent::Declared,
            &SilentProgress,
            SettingsRun::Skip,
        )
        .await
    }

    const BOTH: [ClientTarget; 2] = [ClientTarget::Claude, ClientTarget::OpenCode];

    #[tokio::test]
    async fn a_gated_field_skips_its_client_and_installs_the_rest() {
        let fx = native_fixture(HOOKS_AGENT);
        let target = native_target(fx.dir.path(), BOTH.to_vec(), true, None);
        let mut state = InstallState::load(&fx.dir.path().join("state.json")).unwrap();

        let run = native_run(&fx, &target, &mut state, false).await;

        assert_eq!(*run.items[0].result.as_ref().unwrap(), InstallOutcome::Installed);
        assert!(!fx.dir.path().join(".claude/agents/nk.md").exists());
        assert!(fx.dir.path().join(".opencode/agents/nk.md").is_file());
        let [(kind, name, skipped)] = run.clients_skipped.as_slice() else {
            panic!("one row: {:?}", run.clients_skipped);
        };
        assert_eq!((*kind, name.as_str()), (ArtifactKind::Agent, "nk"));
        assert_eq!(skipped.len(), 1);
        assert_eq!(skipped[0].client, "claude");
        assert_eq!(skipped[0].reason, "workspace-not-consented");
        assert_eq!(skipped[0].fields, ["claude.hooks"]);
    }

    #[tokio::test]
    async fn every_client_skipped_makes_the_row_skipped() {
        let fx = native_fixture(HOOKS_AGENT);
        let target = native_target(fx.dir.path(), vec![ClientTarget::Claude], true, None);
        let mut state = InstallState::load(&fx.dir.path().join("state.json")).unwrap();

        let run = native_run(&fx, &target, &mut state, false).await;

        assert!(matches!(
            run.items[0].result.as_ref().unwrap(),
            InstallOutcome::Skipped(_)
        ));
        assert_eq!(run.clients_skipped.len(), 1);
    }

    #[tokio::test]
    async fn a_run_flag_consents_and_nothing_is_skipped() {
        let fx = native_fixture(HOOKS_AGENT);
        let target = native_target(fx.dir.path(), BOTH.to_vec(), true, Some(true));
        let mut state = InstallState::load(&fx.dir.path().join("state.json")).unwrap();

        let run = native_run(&fx, &target, &mut state, false).await;

        assert!(fx.dir.path().join(".claude/agents/nk.md").is_file());
        assert!(fx.dir.path().join(".opencode/agents/nk.md").is_file());
        assert!(run.clients_skipped.is_empty());
    }

    #[tokio::test]
    async fn a_harmless_field_never_consults_the_gate() {
        let body = HOOKS_AGENT.replace("native.claude.hooks: \"PreToolUse: []\"", "native.claude.color: blue");
        let fx = native_fixture(&body);
        let target = native_target(fx.dir.path(), BOTH.to_vec(), false, None);
        let mut state = InstallState::load(&fx.dir.path().join("state.json")).unwrap();

        let run = native_run(&fx, &target, &mut state, false).await;

        assert!(fx.dir.path().join(".claude/agents/nk.md").is_file());
        assert!(run.clients_skipped.is_empty());
    }

    #[tokio::test]
    async fn the_feature_flag_off_skips_with_its_own_reason() {
        let fx = native_fixture(HOOKS_AGENT);
        let target = native_target(fx.dir.path(), BOTH.to_vec(), false, Some(true));
        let mut state = InstallState::load(&fx.dir.path().join("state.json")).unwrap();

        let run = native_run(&fx, &target, &mut state, false).await;

        assert!(!fx.dir.path().join(".claude/agents/nk.md").exists());
        assert_eq!(run.clients_skipped[0].2[0].reason, "feature-flag-off");
    }

    #[tokio::test]
    async fn withdrawn_consent_removes_an_unmodified_output_on_an_unchanged_pin() {
        let fx = native_fixture(HOOKS_AGENT);
        let mut state = InstallState::load(&fx.dir.path().join("state.json")).unwrap();
        let on = native_target(fx.dir.path(), BOTH.to_vec(), true, Some(true));
        native_run(&fx, &on, &mut state, false).await;
        let written = fx.dir.path().join(".claude/agents/nk.md");
        assert!(written.is_file());

        let denied = native_target(fx.dir.path(), BOTH.to_vec(), true, Some(false));
        let run = native_run(&fx, &denied, &mut state, false).await;

        assert!(!written.exists(), "the unmodified output goes");
        assert!(fx.dir.path().join(".opencode/agents/nk.md").is_file());
        assert_eq!(run.clients_skipped[0].2[0].client, "claude");
        let record = state.get(ArtifactKind::Agent, "nk").unwrap();
        assert_eq!(record.outputs.len(), 1, "only the opencode output stays recorded");
    }

    #[tokio::test]
    async fn withdrawn_consent_keeps_a_modified_output() {
        let fx = native_fixture(HOOKS_AGENT);
        let mut state = InstallState::load(&fx.dir.path().join("state.json")).unwrap();
        let on = native_target(fx.dir.path(), BOTH.to_vec(), true, Some(true));
        native_run(&fx, &on, &mut state, false).await;
        let written = fx.dir.path().join(".claude/agents/nk.md");
        let mut edited = std::fs::read_to_string(&written).unwrap();
        edited.push_str("\nmine\n");
        std::fs::write(&written, &edited).unwrap();

        let off = native_target(fx.dir.path(), BOTH.to_vec(), false, None);
        let run = native_run(&fx, &off, &mut state, false).await;

        assert_eq!(std::fs::read_to_string(&written).unwrap(), edited);
        assert_eq!(
            *run.items[0].result.as_ref().unwrap(),
            InstallOutcome::AlreadyInstalled,
            "an edit on a withdrawn client is not a refusal"
        );
        assert_eq!(run.clients_skipped[0].2[0].client, "claude");
    }

    #[tokio::test]
    async fn an_edit_on_a_client_still_installed_is_still_refused() {
        let fx = native_fixture(HOOKS_AGENT);
        let mut state = InstallState::load(&fx.dir.path().join("state.json")).unwrap();
        let on = native_target(fx.dir.path(), BOTH.to_vec(), true, Some(true));
        native_run(&fx, &on, &mut state, false).await;
        let other = fx.dir.path().join(".opencode/agents/nk.md");
        let mut edited = std::fs::read_to_string(&other).unwrap();
        edited.push_str("\nmine\n");
        std::fs::write(&other, &edited).unwrap();

        let off = native_target(fx.dir.path(), BOTH.to_vec(), false, None);
        let run = native_run(&fx, &off, &mut state, false).await;

        assert!(matches!(
            run.items[0].result.as_ref().unwrap(),
            InstallOutcome::Refused { .. }
        ));
        assert_eq!(std::fs::read_to_string(&other).unwrap(), edited);
    }

    #[tokio::test]
    async fn a_second_run_over_a_partly_skipped_row_changes_nothing() {
        let fx = native_fixture(HOOKS_AGENT);
        let target = native_target(fx.dir.path(), BOTH.to_vec(), true, None);
        let mut state = InstallState::load(&fx.dir.path().join("state.json")).unwrap();
        native_run(&fx, &target, &mut state, false).await;

        let run = native_run(&fx, &target, &mut state, false).await;

        assert_eq!(*run.items[0].result.as_ref().unwrap(), InstallOutcome::AlreadyInstalled);
        assert_eq!(run.clients_skipped[0].2[0].client, "claude");
    }

    #[tokio::test]
    async fn a_registry_skill_whose_manifest_the_store_lacks_scans_as_unreadable() {
        let artifact = locked_skill("sk", b"blob");
        let access = arc(OfflineMock);

        let scan = scan_native(
            &artifact,
            ArtifactKind::Skill,
            &access,
            Path::new("."),
            &DefaultMaterializer,
        )
        .await;
        assert!(matches!(scan, NativeScan::Unreadable));
        assert!(
            scan_native_package(
                &artifact,
                ArtifactKind::Skill,
                &access,
                Path::new("."),
                &DefaultMaterializer
            )
            .await
            .is_none()
        );

        // Positive control: a kind that cannot carry native fields is clean, not unreadable.
        let mcp = locked_mcp("m", b"blob");
        let scan = scan_native(&mcp, ArtifactKind::Mcp, &access, Path::new("."), &DefaultMaterializer).await;
        assert!(matches!(scan, NativeScan::Clean));
    }
}
