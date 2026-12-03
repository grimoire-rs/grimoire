// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 The Grimoire Authors

//! Sweep materialized artifacts the current lock no longer declares.
//!
//! When a floating source rolls forward and drops an artifact — most
//! visibly a bundle that stops including a member — a fresh resolve omits
//! that artifact from the lock, but its already-materialized files and its
//! [`InstallState`] record linger on disk. [`prune_orphans`] reconciles the
//! materialized tree back to the lock: every recorded artifact whose
//! `(kind, name)` is absent from the lock is an orphan.
//!
//! Deleting an orphan is destructive, so it runs through the same integrity
//! gate as the installer: an orphan whose on-disk content has drifted from
//! the recorded hash (a local edit) is **preserved** unless `force`, and
//! reported as such, rather than silently discarding the user's work.
//!
//! File deletion + record drop reuse the shared [`uninstall`] seam so the
//! "remove an installed artifact" logic lives in exactly one place.

use std::collections::{BTreeSet, HashSet};
use std::io;
use std::path::PathBuf;

use crate::install::client_target::ClientTarget;
use crate::install::install_state::{ClientOutput, InstallState, Presence};
use crate::install::path_anchor::{AnchorError, AnchorRoots, Containment};
use crate::install::uninstall::{AbandonedEntry, UninstallError, uninstall};
use crate::lock::effective_set::NodeKey;
use crate::lock::grimoire_lock::GrimoireLock;
use crate::oci::{ArtifactKind, Digest};

/// A failure while pruning.
///
/// The `Anchor` variant preserves the `AnchorError` identity so a
/// **security-class** anchor failure (a corrupt stored `relative` carrying
/// `../`, or a symlink that escapes its anchor root) propagates and maps to
/// `DataError(65)` via `classify_error`, rather than silently flattening into
/// an I/O error (`IoError(74)`) — the exit-code contract from ARCH-4/SC-03.
/// A resolution-absence failure (`AnchorRootAbsent`) is NOT surfaced here:
/// such a record is treated as an unresolvable orphan and reaped (see
/// [`is_modified`] and the [`uninstall`] interception in [`prune_orphans`]).
///
/// `thiserror`, lowercase no-period messages (`quality-rust-errors.md`),
/// `#[non_exhaustive]` (error-enum convention).
#[derive(Debug, thiserror::Error)]
#[non_exhaustive]
pub enum PruneError {
    /// A security-class anchor failure (path traversal or symlink escape) in a
    /// stored anchored path. Carries the artifact path for error attribution.
    #[error("path traversal in stored install state at '{path}'")]
    Anchor {
        /// The artifact path context for reporting.
        path: PathBuf,
        /// The underlying anchor error.
        #[source]
        source: AnchorError,
    },
    /// An I/O failure while hashing or deleting, carrying the artifact path
    /// the failing operation acted on so the caller can attribute it precisely
    /// (a bare [`io::Error`] does not embed the path on stable Rust).
    #[error("I/O error at '{path}'")]
    Io {
        /// The artifact path the failing hash/delete acted on.
        path: PathBuf,
        /// The underlying I/O error.
        #[source]
        source: io::Error,
    },
}

/// Whether an [`AnchorError`] is **security-class** — a deliberate traversal
/// that must be FATAL even on the prune path. These propagate (→
/// `DataError(65)`) and are NEVER reaped.
///
/// `AnchorRootAbsent` (the anchor root is unresolvable on this machine) and
/// plain `Io` are *resolution-absence*, not tampering: such a record is an
/// unresolvable orphan, safe to absorb (reap the record). `UnknownAnchor` is a
/// store-time classification error that cannot arise on this read/resolve path;
/// it stays non-fatal to preserve the prior behavior.
///
/// `EscapedAnchor` is **not** security-class here
/// (`adr_anchor_escape_recovery.md` §D2): it is overwhelmingly a relocated
/// ancestor — the user's own GNU stow / yadm / synced-config layout — and
/// making it fatal wedges every prune pass (grimoire#57). Both prune paths
/// therefore drop the record, leave the files, and REPORT the retention;
/// the deletes themselves stay [`Containment::Strict`], so a stored record
/// still can never direct a delete outside its anchor root.
/// `TraversalAttempt` — a tampered stored `..`, no filesystem involved —
/// stays fatal.
///
/// The exhaustive match (no `_` arm) is deliberate: `AnchorError` is defined in
/// this crate, so gaining a variant fails THIS build until the new variant is
/// classified here — the code **fails closed**. The prior
/// `matches!(err, TraversalAttempt | EscapedAnchor)` failed *open*: over the
/// `#[non_exhaustive]` enum a future security variant would have silently
/// defaulted non-fatal and been reaped. Per `quality-rust-exit_codes.md`,
/// prefer an exhaustive match that compile-errors on a new variant over a
/// wildcard that silently classifies it.
fn is_security_class(err: &AnchorError) -> bool {
    match err {
        AnchorError::TraversalAttempt { .. } => true,
        AnchorError::EscapedAnchor { .. }
        | AnchorError::UnknownAnchor { .. }
        | AnchorError::AnchorRootAbsent { .. }
        | AnchorError::Io { .. } => false,
    }
}

/// What [`prune_orphans`] did to one orphaned artifact.
///
/// Closed internal enum — matches stay total, no `#[non_exhaustive]`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PruneOutcome {
    /// Files deleted (if still present) and the install-state record dropped.
    Pruned,
    /// On-disk content drifted and `force` was not set — left untouched.
    KeptModified,
}

/// One orphan acted on during a prune pass.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PrunedArtifact {
    /// Skill or rule.
    pub kind: ArtifactKind,
    /// The config binding name the record carried.
    pub name: String,
    /// The pin the orphan was last installed at (for the report's `old`).
    pub old: Digest,
    /// What happened to it.
    pub outcome: PruneOutcome,
    /// The on-disk targets actually deleted (empty for [`PruneOutcome::KeptModified`]
    /// or when the files were already gone).
    pub removed: Vec<std::path::PathBuf>,
    /// The on-disk targets deliberately left in place — a footprint the
    /// containment guard refuses to delete while the record is dropped
    /// anyway (see [`UninstallResult::retained`](super::UninstallResult)).
    /// Empty on every normal prune.
    pub retained: Vec<std::path::PathBuf>,
    /// The managed config-file entries (`entry` outputs) left un-spliced
    /// while the record was dropped anyway — the `entry` counterpart of
    /// `retained` (see
    /// [`UninstallResult::abandoned_entries`](super::UninstallResult)). Empty
    /// on every normal prune.
    pub abandoned_entries: Vec<AbandonedEntry>,
    /// The client names the removed record carried. A prune can orphan an
    /// artifact installed for clients *outside* the current run's
    /// `--client` selection — the caller must run the vendor config sync
    /// for these too, or a managed config entry (e.g. OpenCode's
    /// `instructions` glob) goes stale.
    pub clients: Vec<String>,
}

/// Run `work` on a clone of `state` on the blocking pool. `state` takes the
/// clone back when the task returns, also when `work` errored.
async fn on_blocking_pool<T, F>(state: &mut InstallState, roots: &AnchorRoots, work: F) -> Result<T, PruneError>
where
    T: Send + 'static,
    F: FnOnce(&mut InstallState) -> Result<T, PruneError> + Send + 'static,
{
    let mut owned = state.clone();
    let task = move || {
        let result = work(&mut owned);
        (owned, result)
    };
    match tokio::task::spawn_blocking(task).await {
        Ok((done, result)) => {
            *state = done;
            result
        }
        Err(join) if join.is_panic() => std::panic::resume_unwind(join.into_panic()),
        Err(join) => Err(PruneError::Io {
            path: roots.workspace.clone(),
            source: io::Error::other(join),
        }),
    }
}

/// [`prune_orphans`] on the blocking pool, since deleting an orphan is file
/// I/O. `state` takes what the pass left, also when it stopped on an error.
///
/// # Errors
///
/// As [`prune_orphans`], or [`PruneError::Io`] at the workspace when the
/// blocking task was cancelled; `state` is then unchanged.
pub(crate) async fn prune_orphans_off_runtime(
    state: &mut InstallState,
    lock: &GrimoireLock,
    roots: &AnchorRoots,
    only: Option<BTreeSet<NodeKey>>,
    force: bool,
) -> Result<Vec<PrunedArtifact>, PruneError> {
    let (lock, roots_owned) = (lock.clone(), roots.clone());
    on_blocking_pool(state, roots, move |owned| {
        prune_orphans(owned, &lock, &roots_owned, only.as_ref(), force)
    })
    .await
}

/// [`reap_dropped_clients`] on the blocking pool, since reaping deletes files.
/// `state` takes what the pass left, also when it stopped on an error.
///
/// # Errors
///
/// As [`reap_dropped_clients`], or [`PruneError::Io`] at the workspace when
/// the blocking task was cancelled; `state` is then unchanged.
pub(crate) async fn reap_dropped_clients_off_runtime(
    state: &mut InstallState,
    desired: &[ClientTarget],
    roots: &AnchorRoots,
    force: bool,
) -> Result<Vec<ReapedClients>, PruneError> {
    let (desired, roots_owned) = (desired.to_vec(), roots.clone());
    on_blocking_pool(state, roots, move |owned| {
        reap_dropped_clients(owned, &desired, &roots_owned, force)
    })
    .await
}

/// Remove every materialized artifact absent from `lock`: an orphan whose files
/// match its recorded hash, or are gone, loses its outputs and its record via
/// [`uninstall`]; a drifted one is kept as [`PruneOutcome::KeptModified`]
/// unless `force`.
///
/// `only` narrows the orphans to those nodes, so `force` reaches no further
/// than a named update's closure; `None` considers every record and an empty
/// set prunes nothing. Returns one entry per orphan acted on, in `(kind, name)`
/// order. The caller saves `state`.
///
/// # Errors
///
/// A [`PruneError`] (carrying the failing artifact path) from hashing a
/// present output during the integrity check, or from deleting a present
/// target.
pub fn prune_orphans(
    state: &mut InstallState,
    lock: &GrimoireLock,
    roots: &AnchorRoots,
    only: Option<&BTreeSet<NodeKey>>,
    force: bool,
) -> Result<Vec<PrunedArtifact>, PruneError> {
    // Keys the lock still declares; everything recorded but not here is an
    // orphan — so an omitted kind makes every one of its still-declared
    // records look orphaned and **deletes them on the next `grim update`**.
    //
    // Derived from [`GrimoireLock::iter_artifacts`], never a local chain of
    // arrays. The local chain was a standing data-loss trap and it fired
    // twice: agents and mcp were missing when they landed, and `hooks` was
    // missing again the moment a hook could install (found by execution — a
    // `grim update` over an installed hook printed `unchanged` then `removed`
    // and deleted the payload). `iter_artifacts` is the lock's own definition
    // of "every locked artifact", so adding a kind can no longer skip this
    // set. Bundles are correctly absent from it: a bundle expands into members
    // at resolve time and never enters the lock as an artifact.
    let declared: HashSet<(ArtifactKind, String)> = lock.iter_artifacts().map(|a| (a.kind, a.name.clone())).collect();

    // Snapshot the orphan keys (plus last-known digest, primary target, and
    // recorded clients) before any mutation — `uninstall` borrows `state`
    // mutably, so the immutable iteration must finish first. `iter_records`
    // is `(kind, name)`-ordered, so the result is deterministic. The target
    // is carried so a deletion failure can be attributed to a real path;
    // the clients are carried because the record is gone after `uninstall`
    // and the caller needs them for the post-prune vendor config sync.
    struct Orphan {
        kind: ArtifactKind,
        name: String,
        old: Digest,
        target: PathBuf,
        clients: Vec<String>,
    }
    let orphans: Vec<Orphan> = state
        .iter_records()
        // A dev-install record (`grim install <path>`) is intentionally
        // undeclared — never an orphan. A settings record names values inside
        // a shared file, so deleting it as a footprint would take the user's file.
        // A mod lives in its own store and goes only through the mod phase's disarm.
        .filter(|r| {
            !r.dev
                && !matches!(r.kind, ArtifactKind::Settings | ArtifactKind::Mod)
                && !declared.contains(&(r.kind, r.name.clone()))
        })
        .filter(|r| only.is_none_or(|nodes| nodes.contains(&(r.kind, r.name.clone()))))
        .map(|r| Orphan {
            kind: r.kind,
            name: r.name.clone(),
            old: r.source.content_digest(),
            // Best-effort path for error attribution: the first output's
            // resolved target, falling back to the workspace root when the
            // record is unresolvable.
            target: r
                .outputs
                .first()
                .and_then(|o| o.resolved_target(roots, Containment::Strict).ok())
                .unwrap_or_else(|| roots.workspace.clone()),
            clients: r.outputs.iter().map(|c| c.client.clone()).collect(),
        })
        .collect();

    let mut acted = Vec::with_capacity(orphans.len());
    for Orphan {
        kind,
        name,
        old,
        target,
        clients,
    } in orphans
    {
        // Integrity gate: a locally modified orphan is preserved unless
        // forced. Deleting it would discard the user's edits.
        if !force && is_modified(state, kind, &name, roots)? {
            acted.push(PrunedArtifact {
                kind,
                name,
                old,
                outcome: PruneOutcome::KeptModified,
                removed: Vec::new(),
                retained: Vec::new(),
                abandoned_entries: Vec::new(),
                clients,
            });
            continue;
        }

        // A resolution-absence AnchorError from uninstall (e.g. the anchor
        // root is unresolvable on this machine) means we cannot resolve the
        // target to delete it, but the record itself is still
        // garbage-collectable: warn + drop the record, treating the artifact
        // as absent/orphaned (consistent with the is_modified contract and the
        // status Missing semantic — §6/T10, ARCH-4/SC-03).
        // A SECURITY-CLASS AnchorError (tampered `../` relative or symlink
        // escape) is FATAL — it propagates as PruneError::Anchor (→
        // DataError(65)) and is NEVER reaped. A genuine I/O error
        // (PruneError::Io) still propagates too.
        let (outcome, removed, retained, abandoned_entries) = match uninstall(state, kind, &name, roots, force) {
            Ok(result) => (
                PruneOutcome::Pruned,
                result.removed,
                result.retained,
                result.abandoned_entries,
            ),
            Err(UninstallError::Anchor(anchor_err)) if is_security_class(&anchor_err) => {
                return Err(prune_error(target.clone(), UninstallError::Anchor(anchor_err)));
            }
            Err(UninstallError::Anchor(anchor_err)) => {
                tracing::warn!(
                    "unresolvable anchor for orphan '{name}' during prune; dropping record without file delete: {anchor_err}"
                );
                state.remove(kind, &name);
                (PruneOutcome::Pruned, Vec::new(), Vec::new(), Vec::new())
            }
            Err(other) => return Err(prune_error(target.clone(), other)),
        };
        acted.push(PrunedArtifact {
            kind,
            name,
            old,
            outcome,
            removed,
            retained,
            abandoned_entries,
            clients,
        });
    }

    Ok(acted)
}

/// Whether any recorded client output for `(kind, name)` that is still on
/// disk has drifted from its recorded content hash. An absent output is not
/// "modified" — it is simply gone, and safe to prune.
///
/// An output unresolvable/unhashable for a non-security reason (the anchor
/// root is absent on this machine, the target escapes it, or plain I/O) is
/// **skipped** with a `tracing::warn!` and its SIBLINGS are still checked. It
/// must never answer for the whole record: one output nobody can read would
/// otherwise declare a record with a hand-edited sibling unmodified, and
/// [`prune_orphans`]'s preserve-user-edits gate would delete that edit. A
/// record whose every output is unresolvable still lands on `Ok(false)` at the
/// bottom — treated as absent/orphaned (safe to reap), consistent with status
/// `Missing`. A **security-class** `AnchorError` (a tampered `../` relative)
/// is FATAL: it propagates as [`PruneError::Anchor`] (→ `DataError(65)`) and
/// is never reaped — ARCH-4/SC-03.
///
/// # Errors
///
/// [`PruneError::Anchor`] when resolving/hashing an output hits a
/// security-class anchor failure.
pub(crate) fn is_modified(
    state: &InstallState,
    kind: ArtifactKind,
    name: &str,
    roots: &AnchorRoots,
) -> Result<bool, PruneError> {
    let Some(record) = state.get(kind, name) else {
        return Ok(false);
    };
    for out in &record.outputs {
        let resolved = match out.resolved_target(roots, Containment::Strict) {
            Ok(resolved) => resolved,
            Err(e) if is_security_class(&e) => {
                return Err(PruneError::Anchor {
                    path: roots.workspace.clone(),
                    source: e,
                });
            }
            Err(e) => {
                tracing::warn!("skipping unresolvable output of orphan '{name}': {e}");
                continue;
            }
        };
        if resolved.exists() {
            let actual = match out.current_hash(kind, roots, Containment::Strict) {
                Ok(actual) => actual,
                Err(e) if is_security_class(&e) => {
                    return Err(PruneError::Anchor {
                        path: resolved,
                        source: e,
                    });
                }
                Err(e) => {
                    // `AnchorError::Io` displays without its cause, which is what names a bad config.
                    tracing::warn!(
                        "skipping unhashable output of orphan '{name}': {}",
                        crate::error::printed_chain(&e.into())
                    );
                    continue;
                }
            };
            if actual != out.content_hash {
                return Ok(true);
            }
        }
    }
    Ok(false)
}

/// Map a [`UninstallError`] to a [`PruneError`] attributed to `path`.
///
/// A security-class [`AnchorError`] is preserved as [`PruneError::Anchor`]
/// (not flattened to I/O) so `classify_error` maps a path-traversal to
/// `DataError(65)` rather than `IoError(74)` — ARCH-4/SC-03. A plain I/O
/// failure maps to [`PruneError::Io`].
///
/// [`UninstallError::EntryModified`] is unreachable from here by
/// construction — the `is_modified` gate above already preserves a drifted
/// orphan as `KeptModified`, and `force` is passed straight through, so the
/// uninstall seam's own entry gate can never fire on this path. So is
/// [`UninstallError::SettingsDrifted`], because [`prune_orphans`] never takes a
/// settings record. The arm exists for exhaustiveness and maps to the same I/O
/// tier as any other unexpected failure to act on the recorded footprint.
fn prune_error(path: PathBuf, source: UninstallError) -> PruneError {
    match source {
        UninstallError::Anchor(e) => PruneError::Anchor { path, source: e },
        UninstallError::Io(io) => PruneError::Io { path, source: io },
        UninstallError::EntryModified { .. } | UninstallError::SettingsDrifted { .. } | UninstallError::Settings(_) => {
            PruneError::Io {
                path,
                source: io::Error::new(io::ErrorKind::InvalidData, source.to_string()),
            }
        }
    }
}

/// Per-artifact record of the dropped-client outputs a
/// [`reap_dropped_clients`] pass acted on. Only artifacts that lost at least
/// one client appear, in deterministic `(kind, name)` order.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ReapedClients {
    /// The artifact kind.
    pub kind: ArtifactKind,
    /// The config binding name.
    pub name: String,
    /// Clients whose unmodified (or `force`-removed) output was dropped from
    /// the record, sorted. Its footprint was deleted, unless a surviving
    /// sibling shares it or `retained` or `abandoned_entries` names it.
    pub reaped: Vec<String>,
    /// Clients whose output was locally modified and preserved (no `force`),
    /// sorted. Left in the record so a later `grim update --force` can still
    /// reap them.
    pub kept_modified: Vec<String>,
    /// The on-disk targets deliberately left in place — a footprint the
    /// containment guard refuses to delete while the output is dropped from
    /// the record anyway. Distinct from `kept_modified` (a user edit grim
    /// chose to preserve, still recorded). Sorted and deduplicated (multiple
    /// dropped-client outputs can share one escaping target). Empty on every
    /// normal reap.
    pub retained: Vec<std::path::PathBuf>,
    /// The managed config-file entries (`entry` outputs) left un-spliced
    /// while the output was dropped from the record anyway — the `entry`
    /// counterpart of `retained`, plus any intact member grim adopted. Sorted
    /// and deduplicated. Empty on every normal reap.
    pub abandoned_entries: Vec<AbandonedEntry>,
}

/// Reap the outputs of every artifact whose client left the configured
/// client set (`desired`) — the per-client counterpart of [`prune_orphans`],
/// run on `grim update` after re-materialization.
///
/// For each non-dev record, an output whose client parses to a
/// [`ClientTarget`] absent from `desired` is a *dropped-client* output:
/// - unmodified (matching the recorded hash, or already gone) → its files and
///   support dir are deleted, or its managed MCP entry spliced out of the
///   shared config, and the output is dropped from the record;
/// - an unmodified entry grim **adopted**, without `force` → the member stays,
///   the output drops, and [`ReapedClients::abandoned_entries`] names it;
/// - locally modified → **preserved** (file and output kept, reported under
///   [`ReapedClients::kept_modified`]) unless `force` deletes it too.
///
/// A record left with zero outputs (every client dropped) is removed whole so
/// the "outputs is never empty" invariant holds. The caller owns saving
/// `state`.
///
/// The integrity gate and its security-class propagation mirror
/// [`prune_orphans`]: a **security-class** [`AnchorError`] (a tampered `../`
/// relative or a symlink escaping its anchor root) is FATAL — it propagates as
/// [`PruneError::Anchor`] (→ `DataError(65)`) and is never reaped. A
/// resolution-absence failure (anchor root absent on this machine) or plain
/// I/O while hashing leaves that output untouched with a `tracing::warn!`.
///
/// # Errors
///
/// A [`PruneError`] from a security-class anchor failure, or an I/O failure
/// deleting a present output / splicing an entry.
pub fn reap_dropped_clients(
    state: &mut InstallState,
    desired: &[ClientTarget],
    roots: &AnchorRoots,
    force: bool,
) -> Result<Vec<ReapedClients>, PruneError> {
    // Snapshot `(kind, name, outputs)` so the immutable inspection (and the
    // filesystem deletes it drives) finishes before any state mutation.
    // `iter_records` is `(kind, name)`-ordered, so the result is deterministic.
    // A dev-install record is out-of-band from the configured client set
    // (materialized to whatever one-off `--client` list `grim install <path>`
    // chose), so it is never reaped — matching status's dev-row drift contract.
    // A settings output addresses a value in a shared file, not a footprint.
    let records: Vec<(ArtifactKind, String, Vec<ClientOutput>)> = state
        .iter_records()
        .filter(|r| !r.dev && !matches!(r.kind, ArtifactKind::Settings | ArtifactKind::Mod))
        .map(|r| (r.kind, r.name.clone(), r.outputs.clone()))
        .collect();

    let mut acted = Vec::new();
    // Keyed on the output, never the client: a client's kept-modified output
    // must stay recorded beside the one reaped, or `--force` can no longer reach it.
    let mut drops: Vec<(ArtifactKind, &str, Vec<&ClientOutput>)> = Vec::new();
    for (kind, name, outputs) in &records {
        let mut reaped = Vec::new();
        let mut kept_modified = Vec::new();
        let mut retained = Vec::new();
        let mut abandoned_entries = Vec::new();
        let mut dropped: Vec<&ClientOutput> = Vec::new();
        // Classify every output before deleting anything: the delete pass needs
        // the COMPLETE drop set (`reaped`) so the `.agents/skills` refcount
        // guard can tell a surviving sibling from one dropping in the same pass.
        // `to_delete` holds the reaped outputs whose on-disk footprint is up
        // for removal (present + unmodified-or-forced); an already-gone output
        // is reaped from the record without a delete.
        let mut to_delete: Vec<&ClientOutput> = Vec::new();
        for out in outputs {
            // Only a recognized client absent from the desired set is a
            // dropped-client output. An unparseable/legacy client string is
            // left alone — it can never belong to the desired `ClientTarget`
            // set, and its vendor splice format cannot be resolved safely.
            let Ok(client) = out.client.parse::<ClientTarget>() else {
                continue;
            };
            if desired.contains(&client) {
                continue;
            }
            // Integrity gate: is the footprint present, and does it still match
            // the recorded hash?
            let present = match out.presence(*kind, roots, Containment::Strict) {
                Ok(Presence::Present) => true,
                Ok(Presence::Absent) => false,
                // Whether the member is still there is unknown, so the record
                // is the only trace of it: keep it, and never splice a file
                // grim cannot read, `--force` included.
                Ok(Presence::Unreadable(e)) => {
                    tracing::warn!(
                        "keeping dropped-client output '{}' of '{name}': its config cannot be read ({e}); it stays recorded until the file is repaired",
                        out.client
                    );
                    continue;
                }
                Err(e) if is_security_class(&e) => {
                    return Err(PruneError::Anchor {
                        path: roots.workspace.clone(),
                        source: e,
                    });
                }
                // Same decision `prune_orphans` reaches through `uninstall`:
                // drop the record entry, leave the footprint the Strict delete
                // refuses to touch, and report it. The two paths must not
                // diverge — one dropping the record and the other keeping it
                // is exactly the silent inconsistency this arm prevents.
                Err(AnchorError::EscapedAnchor { anchor, resolved }) => {
                    tracing::warn!(
                        %anchor,
                        path = %resolved.display(),
                        "dropped-client output '{}' of '{name}' resolves outside its anchor root; reaping the record entry without deleting it",
                        out.client
                    );
                    // Same `entry` guard as `uninstall`: an entry output is a
                    // member inside a shared, user-owned config file grim
                    // never intended to delete, so naming it as "left in
                    // place" would report the user's own `.mcp.json` as
                    // grim's abandoned footprint — report it as abandoned
                    // instead, the same mirror `uninstall` draws.
                    match &out.entry {
                        Some(pointer) => abandoned_entries.push(AbandonedEntry {
                            path: resolved,
                            pointer: pointer.clone(),
                            element: out.element.clone(),
                        }),
                        None => retained.push(resolved),
                    }
                    reaped.push(out.client.clone());
                    dropped.push(out);
                    continue;
                }
                Err(e) => {
                    tracing::warn!(
                        "skipping unresolvable dropped-client output '{}' of '{name}': {e}",
                        out.client
                    );
                    continue;
                }
            };
            let delete = if present {
                let actual = match out.current_hash(*kind, roots, Containment::Strict) {
                    Ok(actual) => actual,
                    Err(e) if is_security_class(&e) => {
                        return Err(PruneError::Anchor {
                            path: roots.workspace.clone(),
                            source: e,
                        });
                    }
                    Err(e) => {
                        tracing::warn!(
                            "skipping unresolvable dropped-client output '{}' of '{name}': {e}",
                            out.client
                        );
                        continue;
                    }
                };
                if actual != out.content_hash && !force {
                    // Locally modified: preserve the user's edit and keep the
                    // output in the record so `--force` can still reap it later.
                    tracing::warn!(
                        "keeping locally-modified output for dropped client '{}' of '{name}'; re-run with `--force` to remove it",
                        out.client
                    );
                    kept_modified.push(out.client.clone());
                    continue;
                }
                true
            } else {
                // Already gone on disk — nothing to delete, but still drop the
                // stale output from the record.
                false
            };
            if delete {
                to_delete.push(out);
            }
            reaped.push(out.client.clone());
            dropped.push(out);
        }
        // Delete each dropped output's footprint UNLESS a surviving sibling
        // still records the same target + support dir — the shared-pool
        // refcount guard (adr_vendor_wave_expansion §3). A guarded output is
        // still reaped from the record below; only the filesystem delete skips.
        for out in to_delete {
            if shared_by_surviving_sibling(out, outputs, &reaped, roots) {
                tracing::debug!(
                    "keeping shared footprint of dropped client '{}' of '{name}'; a surviving sibling still references it",
                    out.client
                );
                continue;
            }
            // Without `force`, `to_delete` holds only intact outputs. An adopted
            // member is the user's own, so splicing it out deletes their entry,
            // and this report is its last trace: the output leaves the record below.
            if !force
                && out.adopted
                && let Some(pointer) = &out.entry
            {
                let path = out
                    .resolved_target(roots, Containment::Strict)
                    .map_err(|source| PruneError::Anchor {
                        path: roots.workspace.clone(),
                        source,
                    })?;
                tracing::warn!(
                    "leaving adopted entry '{pointer}' in '{}': grim never wrote it and no longer records it for dropped client '{}' — remove it by hand if it is not wanted",
                    path.display(),
                    out.client
                );
                abandoned_entries.push(AbandonedEntry {
                    path,
                    pointer: pointer.clone(),
                    element: out.element.clone(),
                });
                continue;
            }
            delete_output(out, roots)?;
        }
        if !reaped.is_empty() || !kept_modified.is_empty() {
            // A client with several outputs is one client in each list.
            reaped.sort();
            reaped.dedup();
            kept_modified.sort();
            kept_modified.dedup();
            // Same shared-pool dedup as `uninstall`: several dropped-client
            // outputs can escape to the identical resolved path, each
            // pushing it above — sort and dedup so `retained` (and
            // `abandoned_entries`, same shape) names each footprint exactly
            // once.
            retained.sort();
            retained.dedup();
            abandoned_entries.sort();
            abandoned_entries.dedup();
            acted.push(ReapedClients {
                kind: *kind,
                name: name.clone(),
                reaped,
                kept_modified,
                retained,
                abandoned_entries,
            });
        }
        if !dropped.is_empty() {
            drops.push((*kind, name, dropped));
        }
    }

    // Mutation pass: drop every reaped output from its record; a record left
    // with no outputs (every client dropped) is removed whole so the
    // "outputs is never empty" invariant holds.
    for (kind, name, dropped) in drops {
        let Some(mut rec) = state.get(kind, name).cloned() else {
            continue;
        };
        rec.outputs.retain(|o| !dropped.contains(&o));
        if rec.outputs.is_empty() {
            state.remove(kind, name);
        } else {
            state.record(rec);
        }
    }

    Ok(acted)
}

/// Whether `reaping`'s on-disk footprint is still referenced by a **surviving**
/// sibling output — the `.agents/skills` refcount guard
/// (`adr_vendor_wave_expansion.md` §3, shared-anchor semantics).
///
/// Skills installed for several shared-pool members (Codex/Gemini/Zed/Amp)
/// converge on one `$HOME/.agents/skills/<name>` directory: within a single
/// [`InstallRecord`] each member's [`ClientOutput`] resolves to the SAME path.
/// When a reap drops some of those members, deleting the directory would
/// clobber a sibling member's still-recorded skill.
///
/// # Contract (encoded precisely so the implementation cannot drift)
///
/// The caller MUST pass the **whole record's** output set (`record_outputs`)
/// and the **complete set of clients being dropped this pass**
/// (`dropping_clients`) — NOT `state` minus `reaping`. Given `state` minus one
/// output, two pool members dropping together would each still see the other
/// as "surviving" and the shared dir would leak forever; passing the drop set
/// explicitly closes that.
///
/// Returns `true` iff some output in `record_outputs` that is (a) NOT `reaping`
/// and (b) NOT in `dropping_clients` resolves (against `roots`) to the same
/// target **and** support dir as `reaping`. `true` ⇒ the caller drops only the
/// record entry and leaves the shared path; `false` ⇒ the footprint is
/// unreferenced and safe to delete. An output that fails to resolve is treated
/// as non-sharing (it cannot pin a live path).
///
/// Wired into [`reap_dropped_clients`]'s delete pass: a guarded output still
/// sheds its record entry, only the filesystem delete is skipped.
///
/// # Why this reads with [`Containment::AllowRelocatedAncestor`]
///
/// It mutates nothing. Its only effect is to *prevent* a delete, and an
/// unresolvable sibling falls through to `false` — "non-sharing" — so
/// `delete_output` runs. The failure directions are asymmetric:
/// [`Containment::Strict`] here would make a surviving sibling reachable only
/// through a relocated ancestor invisible, and grim would delete a shared
/// footprint another record still claims. The delete itself still resolves
/// `Strict` ([`delete_output`]), so the "a record can never direct a delete
/// outside its anchor root" invariant holds.
fn shared_by_surviving_sibling(
    reaping: &ClientOutput,
    record_outputs: &[ClientOutput],
    dropping_clients: &[String],
    roots: &AnchorRoots,
) -> bool {
    // The reaping output must pin a concrete path to compare against; if it
    // cannot resolve, there is nothing to protect — treat it as unshared.
    let Ok(reap_target) = reaping.resolved_target(roots, Containment::AllowRelocatedAncestor) else {
        return false;
    };
    // An unresolvable support dir collapses to `None` on both sides, so a
    // resolution failure can never forge a false match.
    let reap_support = reaping
        .resolved_support_dir(roots, Containment::AllowRelocatedAncestor)
        .ok()
        .flatten();

    record_outputs.iter().any(|out| {
        // A surviving sibling is neither the output being reaped nor itself
        // dropped this pass — only a client that STAYS in the record pins the
        // shared footprint. Both guards matter: passing the whole drop set (not
        // `state` minus `reaping`) is what stops two pool members dropping
        // together from each mistaking the other for a survivor.
        if out.client == reaping.client || dropping_clients.contains(&out.client) {
            return false;
        }
        let Ok(target) = out.resolved_target(roots, Containment::AllowRelocatedAncestor) else {
            return false; // cannot pin a live path → non-sharing
        };
        let support = out
            .resolved_support_dir(roots, Containment::AllowRelocatedAncestor)
            .ok()
            .flatten();
        target == reap_target && support == reap_support
    })
}

/// Delete one dropped-client output's on-disk footprint: an entry output's
/// managed member is spliced out of its shared config file (never the file
/// itself); a file/dir output's target and, for a multi-file rule, its sibling
/// support dir are removed. The per-output half of [`uninstall`], reusing the
/// same [`remove_output`](crate::install::uninstall) /
/// [`remove_entry`](crate::install::uninstall) seams.
fn delete_output(out: &ClientOutput, roots: &AnchorRoots) -> Result<(), PruneError> {
    // Resolution already succeeded in `is_present`; a failure here maps to
    // `PruneError::Anchor`, preserving a security-class error's identity.
    let target = out
        .resolved_target(roots, Containment::Strict)
        .map_err(|source| PruneError::Anchor {
            path: roots.workspace.clone(),
            source,
        })?;
    if let Some(pointer) = &out.entry {
        return crate::install::uninstall::remove_entry(&target, pointer, out, roots)
            .map_err(|source| PruneError::Io { path: target, source });
    }
    let mut removed = Vec::new();
    crate::install::uninstall::remove_output(&target, &mut removed).map_err(|source| PruneError::Io {
        path: target.clone(),
        source,
    })?;
    match out.resolved_support_dir(roots, Containment::Strict) {
        Ok(Some(dir)) => crate::install::uninstall::remove_output(&dir, &mut removed)
            .map_err(|source| PruneError::Io { path: dir, source })?,
        Ok(None) => {}
        Err(e) if is_security_class(&e) => {
            return Err(PruneError::Anchor {
                path: target,
                source: e,
            });
        }
        Err(e) => {
            tracing::warn!("skipping unresolvable support dir for dropped-client output: {e}");
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::install::content_hash::content_hash;
    use crate::install::install_state::{ClientOutput, InstallRecord};
    use crate::install::path_anchor::{AnchorRoots, AnchoredPath, PathAnchor};
    use crate::lock::grimoire_lock::LockMetadata;
    use crate::lock::lock_version::LockVersion;
    use crate::lock::locked_artifact::LockedArtifact;
    use crate::oci::Identifier;
    use crate::oci::pinned_identifier::PinnedIdentifier;

    fn pinned(name: &str) -> PinnedIdentifier {
        let id = Identifier::new_registry(name, "localhost:5000").clone_with_digest(Digest::Sha256("a".repeat(64)));
        PinnedIdentifier::try_from(id).unwrap()
    }

    /// Build `AnchorRoots` rooted at `workspace`.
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

    /// Materialize a single-file rule on disk and record it in `state` using
    /// `Workspace`-anchored `ClientOutput`.
    fn install_rule(state: &mut InstallState, root: &std::path::Path, name: &str) -> std::path::PathBuf {
        let file = root.join(format!(".claude/rules/{name}.md"));
        std::fs::create_dir_all(file.parent().unwrap()).unwrap();
        std::fs::write(&file, format!("# {name}\n")).unwrap();
        let hash = content_hash(&file).unwrap();
        state.record(InstallRecord {
            kind: ArtifactKind::Rule,
            name: name.to_string(),
            source: crate::lock::locked_source::LockedSource::Registry(pinned(name)),
            dev: false,
            outputs: vec![ClientOutput {
                client: "claude".to_string(),
                target: AnchoredPath {
                    anchor: PathAnchor::Workspace,
                    relative: format!(".claude/rules/{name}.md"),
                },
                content_hash: hash,
                support_dir: None,
                entry: None,
                adopted: false,
                element: None,
            }],
        });
        file
    }

    /// Materialize a skill as a directory tree on disk and record it.
    fn install_skill(state: &mut InstallState, root: &std::path::Path, name: &str) -> std::path::PathBuf {
        let dir = root.join(format!(".claude/skills/{name}"));
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("SKILL.md"), format!("---\nname: {name}\n---\n# {name}\n")).unwrap();
        let hash = content_hash(&dir).unwrap();
        state.record(InstallRecord {
            kind: ArtifactKind::Skill,
            name: name.to_string(),
            source: crate::lock::locked_source::LockedSource::Registry(pinned(name)),
            dev: false,
            outputs: vec![ClientOutput {
                client: "claude".to_string(),
                target: AnchoredPath {
                    anchor: PathAnchor::Workspace,
                    relative: format!(".claude/skills/{name}"),
                },
                content_hash: hash,
                support_dir: None,
                entry: None,
                adopted: false,
                element: None,
            }],
        });
        dir
    }

    fn locked_rule(name: &str) -> LockedArtifact {
        LockedArtifact::direct(name.to_string(), ArtifactKind::Rule, pinned(name))
    }

    fn locked_of_kind(kind: ArtifactKind, name: &str) -> LockedArtifact {
        LockedArtifact::direct(name.to_string(), kind, pinned(name))
    }

    /// Materialize a minimal record of an arbitrary `kind`, recorded like
    /// [`install_rule`] but not tied to the rule shape — used to prove
    /// `prune_orphans`'s "declared" set recognizes every locked kind
    /// (regression: agents/mcp were omitted, see
    /// `still_declared_mcp_and_agent_records_are_not_pruned`).
    fn install_of_kind(
        state: &mut InstallState,
        root: &std::path::Path,
        kind: ArtifactKind,
        name: &str,
    ) -> std::path::PathBuf {
        let file = root.join(format!(".claude/rules/{name}.md"));
        std::fs::create_dir_all(file.parent().unwrap()).unwrap();
        std::fs::write(&file, format!("# {name}\n")).unwrap();
        let hash = content_hash(&file).unwrap();
        state.record(InstallRecord {
            kind,
            name: name.to_string(),
            source: crate::lock::locked_source::LockedSource::Registry(pinned(name)),
            dev: false,
            outputs: vec![ClientOutput {
                client: "claude".to_string(),
                target: AnchoredPath {
                    anchor: PathAnchor::Workspace,
                    relative: format!(".claude/rules/{name}.md"),
                },
                content_hash: hash,
                support_dir: None,
                entry: None,
                adopted: false,
                element: None,
            }],
        });
        file
    }

    fn lock_of(rules: Vec<LockedArtifact>) -> GrimoireLock {
        GrimoireLock {
            hooks: vec![],
            settings: vec![],
            metadata: LockMetadata {
                lock_version: LockVersion::V1,
                declaration_hash_version: 1,
                declaration_hash: format!("sha256:{}", "d".repeat(64)),
                generated_by: "grim 0.1.0".to_string(),
                generated_at: "2026-01-01T00:00:00Z".to_string(),
            },
            skills: vec![],
            rules,
            agents: vec![],
            mcp: vec![],
            bundles: vec![],
            mods: Vec::new(),
        }
    }

    // ── `.agents/skills` refcount guard (adr_vendor_wave_expansion §3) ──
    //
    // Contract tests for `shared_by_surviving_sibling`.
    // Shared-pool members (Codex/Gemini/Zed/Amp) converge on one
    // `$HOME/.agents/skills/<name>` dir; each member's `ClientOutput` in a
    // single record resolves to the SAME path. The guard decides whether
    // deleting that footprint would clobber a surviving sibling's skill.

    /// `AnchorRoots` with the shared skills anchor resolvable (so pool outputs
    /// resolve to a concrete path).
    fn shared_roots(ws: &std::path::Path) -> AnchorRoots {
        let mut r = roots(ws);
        r.agents_skills = Some(ws.join(".agents/skills"));
        r
    }

    /// A shared-pool skill output for `client` at `<agents_skills>/<name>`.
    fn pool_output(client: &str, name: &str) -> ClientOutput {
        ClientOutput {
            client: client.to_string(),
            target: AnchoredPath {
                anchor: PathAnchor::AgentsSkills,
                relative: name.to_string(),
            },
            content_hash: Digest::Sha256("a".repeat(64)),
            support_dir: None,
            entry: None,
            adopted: false,
            element: None,
        }
    }

    #[test]
    fn refcount_guard_dir_survives_when_one_of_three_dropped() {
        let dir = tempfile::tempdir().unwrap();
        let roots = shared_roots(dir.path());
        let outputs = [
            pool_output("codex", "s"),
            pool_output("gemini", "s"),
            pool_output("zed", "s"),
        ];
        // Dropping only codex; gemini + zed survive with the same path.
        assert!(
            shared_by_surviving_sibling(&outputs[0], &outputs, &["codex".to_string()], &roots),
            "dropping one of three pool members must keep the shared dir (siblings survive)"
        );
    }

    #[test]
    fn refcount_guard_dir_removed_when_all_siblings_dropped() {
        let dir = tempfile::tempdir().unwrap();
        let roots = shared_roots(dir.path());
        let outputs = [
            pool_output("codex", "s"),
            pool_output("gemini", "s"),
            pool_output("zed", "s"),
        ];
        let dropping = ["codex".to_string(), "gemini".to_string(), "zed".to_string()];
        assert!(
            !shared_by_surviving_sibling(&outputs[0], &outputs, &dropping, &roots),
            "dropping every pool member leaves no survivor — the footprint is safe to delete"
        );
    }

    #[test]
    fn refcount_guard_dir_survives_when_multi_dropped_but_one_kept() {
        let dir = tempfile::tempdir().unwrap();
        let roots = shared_roots(dir.path());
        let outputs = [
            pool_output("codex", "s"),
            pool_output("gemini", "s"),
            pool_output("zed", "s"),
        ];
        // Dropping codex + gemini together; zed is kept — must NOT delete.
        // (The drop set is explicit precisely so two members dropping together
        // do not each see the other as "surviving".)
        let dropping = ["codex".to_string(), "gemini".to_string()];
        assert!(
            shared_by_surviving_sibling(&outputs[0], &outputs, &dropping, &roots),
            "a kept sibling (zed) pins the shared dir even when two members drop together"
        );
    }

    #[test]
    fn refcount_guard_ignores_sibling_with_mismatched_support_dir() {
        let dir = tempfile::tempdir().unwrap();
        let roots = shared_roots(dir.path());
        // Same target, but different support dirs ⇒ NOT the same footprint.
        let mut reaping = pool_output("codex", "s");
        reaping.support_dir = Some(AnchoredPath {
            anchor: PathAnchor::AgentsSkills,
            relative: "s-a".to_string(),
        });
        let mut sibling = pool_output("gemini", "s");
        sibling.support_dir = Some(AnchoredPath {
            anchor: PathAnchor::AgentsSkills,
            relative: "s-b".to_string(),
        });
        let outputs = [reaping.clone(), sibling];
        assert!(
            !shared_by_surviving_sibling(&reaping, &outputs, &["codex".to_string()], &roots),
            "a sibling that resolves to the same target but a DIFFERENT support dir does not share the footprint"
        );
    }

    // ── C-020: the shared hook payload directory ───────────────────
    //
    // A hook's payload is client-INDEPENDENT (S-003): one directory per scope,
    // with one `ClientOutput` per arming client pointing at it. That is the
    // same several-outputs-one-path shape the pool-skill guard above protects,
    // reached by a second route — so the refcount guard is what keeps a
    // narrowed `[options].clients` from deleting a payload another client's
    // dispatch entry still names.

    /// Materialize a hook payload at `$GRIM_HOME/hooks/<name>` once and record
    /// one output per client onto it — exactly what `install_one` writes.
    fn install_hook_for(
        state: &mut InstallState,
        root: &std::path::Path,
        name: &str,
        clients: &[&str],
    ) -> std::path::PathBuf {
        let dir = root.join(format!("hooks/{name}"));
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("hook.toml"), format!("schema = 1\nname = \"{name}\"\n")).unwrap();
        std::fs::write(dir.join("guard.sh"), "#!/bin/sh\nexit 0\n").unwrap();
        let hash = content_hash(&dir).unwrap();
        state.record(InstallRecord {
            kind: ArtifactKind::Hook,
            name: name.to_string(),
            source: crate::lock::locked_source::LockedSource::Registry(pinned(name)),
            dev: false,
            outputs: clients
                .iter()
                .map(|client| ClientOutput {
                    client: (*client).to_string(),
                    target: AnchoredPath {
                        anchor: PathAnchor::GrimHome,
                        relative: format!("hooks/{name}"),
                    },
                    content_hash: hash.clone(),
                    support_dir: None,
                    entry: None,
                    adopted: false,
                    element: None,
                })
                .collect(),
        });
        dir
    }

    /// **C-020, the concrete sequence.** Install hook H for claude + codex →
    /// drop codex → the payload directory **survives** and is still recorded
    /// for claude → drop claude → it is removed.
    #[test]
    fn c020_shared_hook_payload_survives_until_the_last_client_drops_it() {
        let dir = tempfile::tempdir().unwrap();
        let ws = dir.path();
        let mut state = InstallState::empty(&ws.join("state.json"));
        let payload = install_hook_for(&mut state, ws, "shell-guard", &["claude", "codex"]);
        assert!(payload.is_dir());

        // `[options].clients` narrows to claude alone: codex's output is reaped.
        let acted = reap_dropped_clients(&mut state, &[ClientTarget::Claude], &roots(ws), false).unwrap();
        assert_eq!(acted.len(), 1, "{acted:?}");
        assert_eq!(acted[0].reaped, vec!["codex".to_string()]);
        assert!(
            payload.is_dir(),
            "the payload directory must survive: claude's record still names it"
        );
        let rec = state.get(ArtifactKind::Hook, "shell-guard").expect("still recorded");
        assert_eq!(
            rec.outputs.iter().map(|o| o.client.as_str()).collect::<Vec<_>>(),
            vec!["claude"],
            "only the dropped client's output leaves the record"
        );

        // Now the last arming client drops too — nothing references the
        // payload, so it goes.
        let acted = reap_dropped_clients(&mut state, &[ClientTarget::Cursor], &roots(ws), false).unwrap();
        assert_eq!(acted.len(), 1, "{acted:?}");
        assert_eq!(acted[0].reaped, vec!["claude".to_string()]);
        assert!(!payload.exists(), "the last reference is gone; the payload is released");
        assert!(
            state.get(ArtifactKind::Hook, "shell-guard").is_none(),
            "a record left with no outputs is removed whole"
        );
    }

    /// **DATA-LOSS REGRESSION GUARD.** `prune_orphans`' `declared` set is what
    /// separates "recorded but no longer declared" from "still declared", and
    /// it was a hand-maintained chain of lock arrays. A kind omitted from it
    /// makes **every still-declared record of that kind** look orphaned, so
    /// `grim update` deletes it on the very next run — the failure its own
    /// comment records for agents and mcp, and the one `hooks` reproduced
    /// verbatim once a hook could install.
    ///
    /// Found by execution, not by inference: `grim --global update` over an
    /// installed hook printed `unchanged` and then `removed`, and the payload
    /// directory was gone. The set is now derived from
    /// `GrimoireLock::iter_artifacts`, so it cannot drift again.
    #[test]
    fn a_still_declared_hook_is_never_pruned_as_an_orphan() {
        let dir = tempfile::tempdir().unwrap();
        let ws = dir.path();
        let mut state = InstallState::empty(&ws.join("state.json"));
        let payload = install_hook_for(&mut state, ws, "shell-guard", &["claude", "codex"]);

        let lock = GrimoireLock {
            settings: vec![],
            hooks: vec![locked_of_kind(ArtifactKind::Hook, "shell-guard")],
            ..lock_of(vec![])
        };
        let acted = prune_orphans(&mut state, &lock, &roots(ws), None, false).unwrap();
        assert!(acted.is_empty(), "a declared hook is not an orphan: {acted:?}");
        assert!(payload.is_dir(), "the payload must survive a prune pass");
        assert!(
            state.get(ArtifactKind::Hook, "shell-guard").is_some(),
            "the record must survive a prune pass"
        );
    }

    #[tokio::test]
    async fn a_prune_on_the_blocking_pool_hands_its_state_back() {
        let dir = tempfile::tempdir().unwrap();
        let ws = dir.path();
        let mut state = InstallState::empty(&ws.join("state.json"));
        let payload = install_hook_for(&mut state, ws, "shell-guard", &["claude"]);

        let acted = prune_orphans_off_runtime(&mut state, &lock_of(vec![]), &roots(ws), None, false)
            .await
            .unwrap();
        assert_eq!(acted.len(), 1, "{acted:?}");
        assert!(!payload.exists());
        assert!(state.get(ArtifactKind::Hook, "shell-guard").is_none());
    }

    #[tokio::test]
    async fn a_reap_on_the_blocking_pool_hands_its_state_back() {
        let dir = tempfile::tempdir().unwrap();
        let ws = dir.path();
        let mut state = InstallState::empty(&ws.join("state.json"));
        let payload = install_hook_for(&mut state, ws, "shell-guard", &["claude", "codex"]);

        let acted = reap_dropped_clients_off_runtime(&mut state, &[ClientTarget::Claude], &roots(ws), false)
            .await
            .unwrap();
        assert_eq!(acted.len(), 1, "{acted:?}");
        assert_eq!(acted[0].reaped, vec!["codex".to_string()]);
        assert!(payload.is_dir(), "claude's record still names the payload");
        let rec = state.get(ArtifactKind::Hook, "shell-guard").expect("still recorded");
        assert_eq!(
            rec.outputs.iter().map(|o| o.client.as_str()).collect::<Vec<_>>(),
            vec!["claude"],
        );
    }

    /// A real orphan survives an empty `only`, the scope of a named update
    /// with no previous lock.
    #[test]
    fn an_empty_only_prunes_nothing() {
        let dir = tempfile::tempdir().unwrap();
        let ws = dir.path();
        let mut state = InstallState::empty(&ws.join("state.json"));
        let payload = install_hook_for(&mut state, ws, "shell-guard", &["claude"]);

        let only = BTreeSet::new();
        let acted = prune_orphans(&mut state, &lock_of(vec![]), &roots(ws), Some(&only), false).unwrap();

        assert!(acted.is_empty(), "{acted:?}");
        assert!(payload.is_dir(), "the orphan's payload must stay");
        assert!(state.get(ArtifactKind::Hook, "shell-guard").is_some());
    }

    /// Of two real orphans the one outside `only` stays, and `force` does not
    /// widen that.
    #[test]
    fn only_narrows_the_orphans_a_prune_considers() {
        for force in [false, true] {
            let dir = tempfile::tempdir().unwrap();
            let ws = dir.path();
            let mut state = InstallState::empty(&ws.join("state.json"));
            let inside = install_hook_for(&mut state, ws, "inside", &["claude"]);
            let outside = install_hook_for(&mut state, ws, "outside", &["claude"]);

            let only = BTreeSet::from([(ArtifactKind::Hook, "inside".to_string())]);
            let acted = prune_orphans(&mut state, &lock_of(vec![]), &roots(ws), Some(&only), force).unwrap();

            assert_eq!(acted.len(), 1, "force = {force}: {acted:?}");
            assert_eq!(acted[0].name, "inside");
            assert!(!inside.exists(), "force = {force}: the candidate is pruned");
            assert!(outside.is_dir(), "force = {force}: the orphan outside `only` stays");
            assert!(state.get(ArtifactKind::Hook, "outside").is_some());
        }
    }

    /// The other direction, so the guard above cannot be satisfied by simply
    /// never pruning a hook: a hook that really has dropped out of the lock is
    /// pruned, payload and all.
    #[test]
    fn a_hook_that_dropped_out_of_the_lock_is_pruned() {
        let dir = tempfile::tempdir().unwrap();
        let ws = dir.path();
        let mut state = InstallState::empty(&ws.join("state.json"));
        let payload = install_hook_for(&mut state, ws, "shell-guard", &["claude"]);

        let acted = prune_orphans(&mut state, &lock_of(vec![]), &roots(ws), None, false).unwrap();
        assert_eq!(acted.len(), 1, "{acted:?}");
        assert!(!payload.exists(), "an undeclared hook's payload is released");
        assert!(state.get(ArtifactKind::Hook, "shell-guard").is_none());
    }

    /// **C-020's second direction (issue #54).** The refcount is *record-only*,
    /// with no filesystem fallback (documented limitation A8), so the property
    /// that has to hold is the safe one: while a sibling output survives **in
    /// the record**, the payload is never deleted — including when several
    /// clients drop in the same pass.
    #[test]
    fn c020_a_partial_drop_never_deletes_a_payload_a_sibling_still_records() {
        let dir = tempfile::tempdir().unwrap();
        let ws = dir.path();
        let mut state = InstallState::empty(&ws.join("state.json"));
        let payload = install_hook_for(&mut state, ws, "shell-guard", &["claude", "codex", "copilot"]);
        let outputs = state.get(ArtifactKind::Hook, "shell-guard").unwrap().outputs.clone();

        // Two of three drop together; claude is kept. Passing the WHOLE drop
        // set is what stops codex and copilot each mistaking the other for a
        // survivor.
        let dropping = ["codex".to_string(), "copilot".to_string()];
        assert!(
            shared_by_surviving_sibling(&outputs[1], &outputs, &dropping, &roots(ws)),
            "claude still records this payload — it must not be deleted"
        );

        let acted = reap_dropped_clients(&mut state, &[ClientTarget::Claude], &roots(ws), false).unwrap();
        assert_eq!(acted[0].reaped, vec!["codex".to_string(), "copilot".to_string()]);
        assert!(
            payload.is_dir(),
            "the payload survives a multi-client drop that keeps one"
        );
        assert!(payload.join("hook.toml").is_file(), "and its contents are untouched");
    }

    #[test]
    fn the_generic_prune_never_touches_a_mod_record() {
        let dir = tempfile::tempdir().unwrap();
        let ws = dir.path();
        let mut state = InstallState::empty(&ws.join("state.json"));
        let kept = install_of_kind(&mut state, ws, ArtifactKind::Mod, "tidy");
        let dropped = install_rule(&mut state, ws, "drop");

        let acted = prune_orphans(&mut state, &lock_of(Vec::new()), &roots(ws), None, false).unwrap();

        assert_eq!(acted.len(), 1, "the control rule is pruned");
        assert!(!dropped.exists(), "positive control: an undeclared rule goes");
        assert!(kept.exists(), "the undeclared mod record's file stays");
        assert!(state.get(ArtifactKind::Mod, "tidy").is_some());
    }

    #[test]
    fn prunes_clean_orphan_not_in_lock() {
        let dir = tempfile::tempdir().unwrap();
        let ws = dir.path();
        let mut state = InstallState::empty(&ws.join("state.json"));
        let keep = install_rule(&mut state, ws, "keep");
        let drop = install_rule(&mut state, ws, "drop");

        // Lock declares only "keep"; "drop" is an orphan.
        let lock = lock_of(vec![locked_rule("keep")]);
        let roots = roots(ws);
        let acted = prune_orphans(&mut state, &lock, &roots, None, false).unwrap();

        assert_eq!(acted.len(), 1);
        assert_eq!(acted[0].name, "drop");
        assert_eq!(acted[0].outcome, PruneOutcome::Pruned);
        assert!(!drop.exists(), "the orphan file is deleted");
        assert!(keep.exists(), "the still-declared file is untouched");
        assert!(state.get(ArtifactKind::Rule, "drop").is_none(), "record dropped");
        assert!(state.get(ArtifactKind::Rule, "keep").is_some(), "record kept");
    }

    #[test]
    fn keeps_modified_orphan_without_force() {
        let dir = tempfile::tempdir().unwrap();
        let ws = dir.path();
        let mut state = InstallState::empty(&ws.join("state.json"));
        let drop = install_rule(&mut state, ws, "drop");
        // Hand-edit the orphan so its content drifts from the record.
        std::fs::write(&drop, b"locally edited\n").unwrap();

        let lock = lock_of(vec![]);
        let roots = roots(ws);
        let acted = prune_orphans(&mut state, &lock, &roots, None, false).unwrap();

        assert_eq!(acted.len(), 1);
        assert_eq!(acted[0].outcome, PruneOutcome::KeptModified);
        assert!(acted[0].removed.is_empty());
        assert!(drop.exists(), "a modified orphan is preserved without --force");
        assert!(
            state.get(ArtifactKind::Rule, "drop").is_some(),
            "its record is preserved too"
        );
    }

    #[test]
    fn force_prunes_modified_orphan() {
        let dir = tempfile::tempdir().unwrap();
        let ws = dir.path();
        let mut state = InstallState::empty(&ws.join("state.json"));
        let drop = install_rule(&mut state, ws, "drop");
        std::fs::write(&drop, b"locally edited\n").unwrap();

        let lock = lock_of(vec![]);
        let roots = roots(ws);
        let acted = prune_orphans(&mut state, &lock, &roots, None, true).unwrap();

        assert_eq!(acted.len(), 1);
        assert_eq!(acted[0].outcome, PruneOutcome::Pruned);
        assert!(!drop.exists(), "--force removes a modified orphan");
        assert!(state.get(ArtifactKind::Rule, "drop").is_none());
    }

    #[test]
    fn no_orphans_is_empty() {
        let dir = tempfile::tempdir().unwrap();
        let ws = dir.path();
        let mut state = InstallState::empty(&ws.join("state.json"));
        install_rule(&mut state, ws, "keep");
        let lock = lock_of(vec![locked_rule("keep")]);
        let roots = roots(ws);
        let acted = prune_orphans(&mut state, &lock, &roots, None, false).unwrap();
        assert!(acted.is_empty());
    }

    #[test]
    fn still_declared_mcp_and_agent_records_are_not_pruned() {
        // Regression: `declared` must chain every locked kind, not just
        // skills/rules. Before this fix `lock.agents`/`lock.mcp` were
        // omitted from the set, so ANY installed agent or mcp record —
        // even one still declared — looked orphaned and was pruned on
        // every `grim update` (found via the Codex MCP pin-change
        // acceptance test).
        let dir = tempfile::tempdir().unwrap();
        let ws = dir.path();
        let mut state = InstallState::empty(&ws.join("state.json"));
        let mcp_file = install_of_kind(&mut state, ws, ArtifactKind::Mcp, "grim-mcp");
        let agent_file = install_of_kind(&mut state, ws, ArtifactKind::Agent, "reviewer");

        let mut lock = lock_of(vec![]);
        lock.agents = vec![locked_of_kind(ArtifactKind::Agent, "reviewer")];
        lock.mcp = vec![locked_of_kind(ArtifactKind::Mcp, "grim-mcp")];
        let roots = roots(ws);
        let acted = prune_orphans(&mut state, &lock, &roots, None, false).unwrap();

        assert!(
            acted.is_empty(),
            "still-declared agent/mcp records must not be pruned: {acted:?}"
        );
        assert!(mcp_file.exists());
        assert!(agent_file.exists());
        assert!(state.get(ArtifactKind::Mcp, "grim-mcp").is_some());
        assert!(state.get(ArtifactKind::Agent, "reviewer").is_some());
    }

    #[test]
    fn prunes_clean_skill_directory_orphan() {
        let dir = tempfile::tempdir().unwrap();
        let ws = dir.path();
        let mut state = InstallState::empty(&ws.join("state.json"));
        let skill = install_skill(&mut state, ws, "code-review");

        // Lock declares nothing; the skill directory is an orphan.
        let lock = lock_of(vec![]);
        let roots = roots(ws);
        let acted = prune_orphans(&mut state, &lock, &roots, None, false).unwrap();

        assert_eq!(acted.len(), 1);
        assert_eq!(acted[0].outcome, PruneOutcome::Pruned);
        assert!(!skill.exists(), "the orphan skill directory is removed recursively");
        assert!(state.get(ArtifactKind::Skill, "code-review").is_none());
    }

    #[test]
    fn keeps_modified_skill_directory_orphan_without_force() {
        let dir = tempfile::tempdir().unwrap();
        let ws = dir.path();
        let mut state = InstallState::empty(&ws.join("state.json"));
        let skill = install_skill(&mut state, ws, "code-review");
        // Edit a file inside the skill tree so the directory hash drifts.
        std::fs::write(skill.join("SKILL.md"), b"hand edited\n").unwrap();

        let lock = lock_of(vec![]);
        let roots = roots(ws);
        let acted = prune_orphans(&mut state, &lock, &roots, None, false).unwrap();

        assert_eq!(acted.len(), 1);
        assert_eq!(acted[0].outcome, PruneOutcome::KeptModified);
        assert!(skill.exists(), "a modified skill tree is preserved without --force");
        assert!(state.get(ArtifactKind::Skill, "code-review").is_some());

        // --force prunes the modified skill tree.
        let acted = prune_orphans(&mut state, &lock, &roots, None, true).unwrap();
        assert_eq!(acted[0].outcome, PruneOutcome::Pruned);
        assert!(!skill.exists());
    }

    #[test]
    fn already_gone_orphan_files_still_drop_record() {
        let dir = tempfile::tempdir().unwrap();
        let ws = dir.path();
        let mut state = InstallState::empty(&ws.join("state.json"));
        let drop = install_rule(&mut state, ws, "drop");
        // Files vanished out from under us; the record must still be reaped.
        std::fs::remove_file(&drop).unwrap();

        let lock = lock_of(vec![]);
        let roots = roots(ws);
        let acted = prune_orphans(&mut state, &lock, &roots, None, false).unwrap();
        assert_eq!(acted.len(), 1);
        assert_eq!(acted[0].outcome, PruneOutcome::Pruned);
        assert!(state.get(ArtifactKind::Rule, "drop").is_none());
    }

    // §6/T10: a record that is unresolvable for a RESOLUTION-ABSENCE reason
    // (the anchor root is unresolvable on this machine — AnchorRootAbsent) is
    // treated as absent/orphaned (reapable) with a tracing::warn, never
    // silently retained. The test verifies the contract: the orphan is dropped
    // and prune_orphans returns Ok (the Err branch is falsifiable). A
    // security-class AnchorError is covered separately below.
    #[test]
    fn unresolvable_record_treated_as_orphan_and_reaped() {
        let dir = tempfile::tempdir().unwrap();
        let ws = dir.path();
        let mut state = InstallState::empty(&ws.join("state.json"));

        // Build a record anchored at ClaudeRoot, which resolves to None in the
        // test `roots` (no claude vendor root) → resolve() yields AnchorRootAbsent,
        // a resolution-absence (NOT security-class) failure.
        state.record(InstallRecord {
            kind: ArtifactKind::Rule,
            name: "absent-root".to_string(),
            source: crate::lock::locked_source::LockedSource::Registry({
                let id = Identifier::new_registry("absent-root", "localhost:5000")
                    .clone_with_digest(Digest::Sha256("a".repeat(64)));
                PinnedIdentifier::try_from(id).unwrap()
            }),
            dev: false,
            outputs: vec![ClientOutput {
                client: "claude".to_string(),
                target: AnchoredPath {
                    anchor: PathAnchor::VendorRoot("claude"),
                    relative: "rules/absent-root.md".to_string(),
                },
                content_hash: Digest::Sha256("d".repeat(64)),
                support_dir: None,
                entry: None,
                adopted: false,
                element: None,
            }],
        });

        let lock = lock_of(vec![]); // not in lock → orphan
        let roots = roots(ws); // the claude vendor root is unresolvable
        // is_modified() + the uninstall interception absorb AnchorRootAbsent →
        // treat as absent → Pruned. prune_orphans MUST return Ok (the absence
        // case is reaped, never an Err — so the Err branch here is falsifiable).
        let acted = prune_orphans(&mut state, &lock, &roots, None, false)
            .expect("AnchorRootAbsent must be absorbed → reaped; prune_orphans must return Ok");
        // T10 contract: an absence-unresolvable record is reaped, never retained.
        assert_eq!(acted.len(), 1, "unresolvable orphan must be reaped");
        assert_eq!(acted[0].outcome, PruneOutcome::Pruned);
        assert!(state.get(ArtifactKind::Rule, "absent-root").is_none());
    }

    // ARCH-4/SC-03 regression: a SECURITY-CLASS AnchorError (a tampered `../`
    // relative → TraversalAttempt at resolve) is FATAL even on the prune path.
    // It must NOT be reaped — prune_orphans must return Err(PruneError::Anchor),
    // and applying the exact update.rs mapping closure must classify to
    // DataError(65), not IoError(74). This drives the real flow (no bypass): a
    // recorded orphan with a `../escape` relative goes through prune_orphans.
    // The test fails if the security-class distinction is reverted (the error
    // would be absorbed → Ok → the assertion on Err would fail).
    #[test]
    fn security_class_traversal_propagates_from_prune_to_data_error() {
        use crate::cli::exit_code::ExitCode;
        use crate::error::{Error, classify_error};

        let dir = tempfile::tempdir().unwrap();
        let ws = dir.path();
        let mut state = InstallState::empty(&ws.join("state.json"));

        // Record an orphan whose stored target.relative is a traversal attempt.
        // Layer 1 of resolve() rejects it with TraversalAttempt (security-class)
        // WITHOUT touching the filesystem.
        state.record(InstallRecord {
            kind: ArtifactKind::Rule,
            name: "evil".to_string(),
            source: crate::lock::locked_source::LockedSource::Registry({
                let id = Identifier::new_registry("evil", "localhost:5000")
                    .clone_with_digest(Digest::Sha256("a".repeat(64)));
                PinnedIdentifier::try_from(id).unwrap()
            }),
            dev: false,
            outputs: vec![ClientOutput {
                client: "claude".to_string(),
                target: AnchoredPath {
                    anchor: PathAnchor::Workspace,
                    relative: "../escape/target.md".to_string(),
                },
                content_hash: Digest::Sha256("d".repeat(64)),
                support_dir: None,
                entry: None,
                adopted: false,
                element: None,
            }],
        });

        let lock = lock_of(vec![]); // not in lock → orphan
        let roots = roots(ws);

        // Drive the real flow: a security-class traversal must PROPAGATE, never
        // be reaped.
        let err = prune_orphans(&mut state, &lock, &roots, None, false)
            .expect_err("a security-class TraversalAttempt must propagate, not be reaped");
        assert!(
            matches!(err, PruneError::Anchor { .. }),
            "expected PruneError::Anchor, got {err:?}"
        );
        // The record must NOT have been dropped — a fatal error never reaps.
        assert!(
            state.get(ArtifactKind::Rule, "evil").is_some(),
            "a security-class error must not reap the record"
        );

        // Apply the exact update.rs mapping closure and assert the exit code.
        let top_err: anyhow::Error = match err {
            PruneError::Anchor { source, .. } => Error::Anchor(source).into(),
            PruneError::Io { path, source } => {
                Error::from(crate::install::install_error::InstallError::without_reference(
                    crate::install::install_error::InstallErrorKind::TargetIo { path, source },
                ))
                .into()
            }
        };
        assert_eq!(
            classify_error(&top_err),
            ExitCode::DataError,
            "a path-traversal through the prune path must classify as DataError(65), not IoError(74)"
        );
    }

    // ── reap_dropped_clients (per-client drop reaper) ───────────────────────

    /// Materialize a file at `root/rel` and return its content hash.
    fn write_file(root: &std::path::Path, rel: &str) -> Digest {
        let path = root.join(rel);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(&path, format!("# {rel}\n")).unwrap();
        content_hash(&path).unwrap()
    }

    /// A `Workspace`-anchored file output for `client` at `relative`. Unit
    /// tests key the reaper on the client *string* (not the anchor), so both
    /// clients resolve through the workspace root; the CopilotRoot layout is
    /// covered by the acceptance suite.
    fn output_ws(client: &str, relative: &str, hash: Digest) -> ClientOutput {
        ClientOutput {
            client: client.to_string(),
            target: AnchoredPath {
                anchor: PathAnchor::Workspace,
                relative: relative.to_string(),
            },
            content_hash: hash,
            support_dir: None,
            entry: None,
            adopted: false,
            element: None,
        }
    }

    /// A two-client (claude + copilot) rule record materialized on disk.
    fn install_two_client_rule(
        state: &mut InstallState,
        ws: &std::path::Path,
    ) -> (std::path::PathBuf, std::path::PathBuf) {
        let claude_rel = ".claude/rules/r.md";
        let copilot_rel = ".github/instructions/r.instructions.md";
        let ch = write_file(ws, claude_rel);
        let coh = write_file(ws, copilot_rel);
        state.record(InstallRecord {
            kind: ArtifactKind::Rule,
            name: "r".to_string(),
            source: crate::lock::locked_source::LockedSource::Registry(pinned("r")),
            dev: false,
            outputs: vec![
                output_ws("claude", claude_rel, ch),
                output_ws("copilot", copilot_rel, coh),
            ],
        });
        (ws.join(claude_rel), ws.join(copilot_rel))
    }

    #[test]
    fn reaps_unmodified_dropped_client_deletes_file_and_drops_output() {
        let dir = tempfile::tempdir().unwrap();
        let ws = dir.path();
        let mut state = InstallState::empty(&ws.join("state.json"));
        let (claude, copilot) = install_two_client_rule(&mut state, ws);

        let acted = reap_dropped_clients(&mut state, &[ClientTarget::Claude], &roots(ws), false).unwrap();

        assert_eq!(acted.len(), 1);
        assert_eq!(acted[0].reaped, vec!["copilot".to_string()]);
        assert!(acted[0].kept_modified.is_empty());
        assert!(claude.exists(), "the still-configured client's file is untouched");
        assert!(!copilot.exists(), "the dropped client's file is deleted");
        let rec = state.get(ArtifactKind::Rule, "r").unwrap();
        assert_eq!(
            rec.outputs.iter().map(|o| o.client.as_str()).collect::<Vec<_>>(),
            vec!["claude"],
            "copilot output dropped from the record"
        );
    }

    #[test]
    fn keeps_modified_dropped_client_without_force() {
        let dir = tempfile::tempdir().unwrap();
        let ws = dir.path();
        let mut state = InstallState::empty(&ws.join("state.json"));
        let (_claude, copilot) = install_two_client_rule(&mut state, ws);
        // Hand-edit the copilot output so its content drifts from the record.
        std::fs::write(&copilot, b"locally edited\n").unwrap();

        let acted = reap_dropped_clients(&mut state, &[ClientTarget::Claude], &roots(ws), false).unwrap();

        assert_eq!(acted.len(), 1);
        assert_eq!(acted[0].kept_modified, vec!["copilot".to_string()]);
        assert!(acted[0].reaped.is_empty());
        assert!(copilot.exists(), "a modified dropped-client file is preserved");
        assert_eq!(std::fs::read_to_string(&copilot).unwrap(), "locally edited\n");
        let rec = state.get(ArtifactKind::Rule, "r").unwrap();
        assert!(
            rec.outputs.iter().any(|o| o.client == "copilot"),
            "kept-modified output stays in the record for a later --force"
        );
    }

    #[test]
    fn force_reaps_modified_dropped_client() {
        let dir = tempfile::tempdir().unwrap();
        let ws = dir.path();
        let mut state = InstallState::empty(&ws.join("state.json"));
        let (_claude, copilot) = install_two_client_rule(&mut state, ws);
        std::fs::write(&copilot, b"locally edited\n").unwrap();

        let acted = reap_dropped_clients(&mut state, &[ClientTarget::Claude], &roots(ws), true).unwrap();

        assert_eq!(acted[0].reaped, vec!["copilot".to_string()]);
        assert!(acted[0].kept_modified.is_empty());
        assert!(!copilot.exists(), "--force deletes even a modified dropped-client file");
        let rec = state.get(ArtifactKind::Rule, "r").unwrap();
        assert!(rec.outputs.iter().all(|o| o.client != "copilot"));
    }

    #[test]
    fn still_configured_client_is_never_reaped() {
        let dir = tempfile::tempdir().unwrap();
        let ws = dir.path();
        let mut state = InstallState::empty(&ws.join("state.json"));
        let (claude, copilot) = install_two_client_rule(&mut state, ws);

        // Both clients still in the desired set → nothing dropped.
        let acted = reap_dropped_clients(
            &mut state,
            &[ClientTarget::Claude, ClientTarget::Copilot],
            &roots(ws),
            false,
        )
        .unwrap();

        assert!(acted.is_empty());
        assert!(claude.exists() && copilot.exists());
        assert_eq!(state.get(ArtifactKind::Rule, "r").unwrap().outputs.len(), 2);
    }

    #[test]
    fn already_gone_dropped_client_output_still_drops_from_record() {
        let dir = tempfile::tempdir().unwrap();
        let ws = dir.path();
        let mut state = InstallState::empty(&ws.join("state.json"));
        let (_claude, copilot) = install_two_client_rule(&mut state, ws);
        // The copilot file vanished out from under us; the record must still
        // shed the stale output.
        std::fs::remove_file(&copilot).unwrap();

        let acted = reap_dropped_clients(&mut state, &[ClientTarget::Claude], &roots(ws), false).unwrap();

        assert_eq!(acted[0].reaped, vec!["copilot".to_string()]);
        let rec = state.get(ArtifactKind::Rule, "r").unwrap();
        assert!(rec.outputs.iter().all(|o| o.client != "copilot"));
    }

    #[test]
    fn record_with_every_client_dropped_is_removed_whole() {
        let dir = tempfile::tempdir().unwrap();
        let ws = dir.path();
        let mut state = InstallState::empty(&ws.join("state.json"));
        let (claude, copilot) = install_two_client_rule(&mut state, ws);

        // Neither recorded client is in the desired set → both drop, so the
        // record has no outputs left and is removed whole.
        let acted = reap_dropped_clients(&mut state, &[ClientTarget::OpenCode], &roots(ws), false).unwrap();

        assert_eq!(acted[0].reaped, vec!["claude".to_string(), "copilot".to_string()]);
        assert!(!claude.exists() && !copilot.exists());
        assert!(
            state.get(ArtifactKind::Rule, "r").is_none(),
            "a record with every output reaped is removed whole (outputs never empty)"
        );
    }

    #[test]
    fn dev_record_is_never_reaped() {
        let dir = tempfile::tempdir().unwrap();
        let ws = dir.path();
        let mut state = InstallState::empty(&ws.join("state.json"));
        let copilot_rel = ".github/instructions/r.instructions.md";
        let coh = write_file(ws, copilot_rel);
        state.record(InstallRecord {
            kind: ArtifactKind::Rule,
            name: "r".to_string(),
            source: crate::lock::locked_source::LockedSource::Registry(pinned("r")),
            dev: true,
            outputs: vec![output_ws("copilot", copilot_rel, coh)],
        });

        let acted = reap_dropped_clients(&mut state, &[ClientTarget::Claude], &roots(ws), false).unwrap();

        assert!(
            acted.is_empty(),
            "a dev-install record is out-of-band from the client set"
        );
        assert!(ws.join(copilot_rel).exists());
        assert!(state.get(ArtifactKind::Rule, "r").is_some());
    }

    #[test]
    fn reaps_entry_output_splices_member_never_deletes_config_file() {
        let dir = tempfile::tempdir().unwrap();
        let ws = dir.path();
        let cfg = ws.join(".mcp.json");
        std::fs::write(
            &cfg,
            "{\n  \"mcpServers\": {\n    \"grim\": {\"command\": \"grim\"},\n    \"user\": {\"command\": \"x\"}\n  }\n}\n",
        )
        .unwrap();

        let mut state = InstallState::empty(&ws.join("state.json"));
        let mut out = output_ws("copilot", ".mcp.json", Digest::Sha256("b".repeat(64)));
        out.entry = Some("/mcpServers/grim".to_string());
        state.record(InstallRecord {
            kind: ArtifactKind::Mcp,
            name: "grim".to_string(),
            source: crate::lock::locked_source::LockedSource::Registry(pinned("mcp/grim")),
            dev: false,
            outputs: vec![out],
        });

        // `--force` reaps regardless of the entry's semantic drift, focusing the
        // assertion on the splice behavior.
        let acted = reap_dropped_clients(&mut state, &[ClientTarget::Claude], &roots(ws), true).unwrap();

        assert_eq!(acted[0].reaped, vec!["copilot".to_string()]);
        assert!(cfg.is_file(), "the shared config file must survive an entry reap");
        let doc: serde_json::Value = serde_json::from_str(&std::fs::read_to_string(&cfg).unwrap()).unwrap();
        assert!(doc["mcpServers"].get("grim").is_none(), "managed entry spliced out");
        assert_eq!(doc["mcpServers"]["user"]["command"], "x", "foreign entry preserved");
        assert!(
            state.get(ArtifactKind::Mcp, "grim").is_none(),
            "the sole output reaped → record removed whole"
        );
    }

    // ── Dropped-client entry outputs ────────────────────────────────────────

    /// Write `.mcp.json` holding one `{"command": <value>}` member per pair.
    fn write_mcp_config(ws: &std::path::Path, members: &[(&str, &str)]) -> std::path::PathBuf {
        let servers: serde_json::Map<String, serde_json::Value> = members
            .iter()
            .map(|(name, command)| ((*name).to_string(), serde_json::json!({"command": command})))
            .collect();
        let cfg = ws.join(".mcp.json");
        let doc = serde_json::json!({"mcpServers": servers});
        std::fs::write(&cfg, serde_json::to_string_pretty(&doc).unwrap()).unwrap();
        cfg
    }

    fn mcp_servers(cfg: &std::path::Path) -> serde_json::Value {
        let doc: serde_json::Value = serde_json::from_str(&std::fs::read_to_string(cfg).unwrap()).unwrap();
        doc["mcpServers"].clone()
    }

    /// An `.mcp.json` entry output for `client`, recorded as `{"command": "grim"}`.
    fn entry_output(client: &str, name: &str, adopted: bool) -> ClientOutput {
        let recorded =
            crate::install::install_state::entry_value_hash(&serde_json::json!({"command": "grim"})).unwrap();
        let mut out = output_ws(client, ".mcp.json", recorded);
        out.entry = Some(format!("/mcpServers/{name}"));
        out.adopted = adopted;
        out
    }

    fn record_mcp(state: &mut InstallState, name: &str, outputs: Vec<ClientOutput>) {
        state.record(InstallRecord {
            kind: ArtifactKind::Mcp,
            name: name.to_string(),
            source: crate::lock::locked_source::LockedSource::Registry(pinned(name)),
            dev: false,
            outputs,
        });
    }

    /// The member was the user's before grim recorded it, so the reap leaves it
    /// and reports it. The grim-written neighbour going in the same pass proves
    /// the reaper reached this file.
    #[test]
    fn an_intact_adopted_entry_stays_and_is_named_abandoned() {
        let dir = tempfile::tempdir().unwrap();
        let ws = dunce::canonicalize(dir.path()).unwrap();
        let cfg = write_mcp_config(&ws, &[("mine", "grim"), ("written", "grim")]);
        let mut state = InstallState::empty(&ws.join("state.json"));
        record_mcp(&mut state, "mine", vec![entry_output("copilot", "mine", true)]);
        record_mcp(&mut state, "written", vec![entry_output("copilot", "written", false)]);

        let acted = reap_dropped_clients(&mut state, &[ClientTarget::Claude], &roots(&ws), false).unwrap();

        let mine = acted.iter().find(|r| r.name == "mine").expect("the adopted row");
        assert_eq!(mine.reaped, vec!["copilot".to_string()]);
        assert!(mine.kept_modified.is_empty(), "{mine:?}");
        assert!(mine.retained.is_empty(), "the user's config is not grim's footprint");
        assert_eq!(
            mine.abandoned_entries,
            vec![AbandonedEntry {
                path: cfg.clone(),
                pointer: "/mcpServers/mine".to_string(),
                element: None,
            }]
        );
        assert_eq!(
            mcp_servers(&cfg),
            serde_json::json!({"mine": {"command": "grim"}}),
            "only the member grim wrote is spliced out"
        );
        assert!(
            state.get(ArtifactKind::Mcp, "mine").is_none(),
            "the output leaves the record even though the member stays"
        );
    }

    #[test]
    fn an_intact_written_entry_is_spliced_out_and_abandons_nothing() {
        let dir = tempfile::tempdir().unwrap();
        let ws = dunce::canonicalize(dir.path()).unwrap();
        let cfg = write_mcp_config(&ws, &[("written", "grim"), ("user", "x")]);
        let mut state = InstallState::empty(&ws.join("state.json"));
        record_mcp(&mut state, "written", vec![entry_output("copilot", "written", false)]);

        let acted = reap_dropped_clients(&mut state, &[ClientTarget::Claude], &roots(&ws), false).unwrap();

        assert_eq!(acted[0].reaped, vec!["copilot".to_string()]);
        assert!(acted[0].abandoned_entries.is_empty(), "{:?}", acted[0]);
        assert_eq!(mcp_servers(&cfg), serde_json::json!({"user": {"command": "x"}}));
        assert!(state.get(ArtifactKind::Mcp, "written").is_none());
    }

    /// Drift outranks adoption: either way the edit stays and the output stays
    /// recorded, so a later `--force` can still reach it.
    #[test]
    fn a_drifted_entry_is_kept_modified_whether_adopted_or_not() {
        for adopted in [true, false] {
            let dir = tempfile::tempdir().unwrap();
            let ws = dunce::canonicalize(dir.path()).unwrap();
            let cfg = write_mcp_config(&ws, &[("srv", "edited")]);
            let mut state = InstallState::empty(&ws.join("state.json"));
            record_mcp(&mut state, "srv", vec![entry_output("copilot", "srv", adopted)]);

            let acted = reap_dropped_clients(&mut state, &[ClientTarget::Claude], &roots(&ws), false).unwrap();

            assert_eq!(acted[0].kept_modified, vec!["copilot".to_string()], "adopted={adopted}");
            assert!(acted[0].reaped.is_empty(), "adopted={adopted}: {:?}", acted[0]);
            assert!(
                acted[0].abandoned_entries.is_empty(),
                "adopted={adopted}: {:?}",
                acted[0]
            );
            assert_eq!(mcp_servers(&cfg), serde_json::json!({"srv": {"command": "edited"}}));
            let rec = state.get(ArtifactKind::Mcp, "srv").expect("the output stays recorded");
            assert_eq!(rec.outputs.len(), 1, "adopted={adopted}");
        }
    }

    /// `--force` removes an adopted member, the rule `uninstall` and the
    /// relocated-root reaper apply: nothing else could reach it afterwards.
    #[test]
    fn force_removes_an_adopted_entry_and_abandons_nothing() {
        let dir = tempfile::tempdir().unwrap();
        let ws = dunce::canonicalize(dir.path()).unwrap();
        let cfg = write_mcp_config(&ws, &[("mine", "grim"), ("user", "x")]);
        let mut state = InstallState::empty(&ws.join("state.json"));
        record_mcp(&mut state, "mine", vec![entry_output("copilot", "mine", true)]);

        let acted = reap_dropped_clients(&mut state, &[ClientTarget::Claude], &roots(&ws), true).unwrap();

        assert_eq!(acted[0].reaped, vec!["copilot".to_string()]);
        assert!(acted[0].abandoned_entries.is_empty(), "{:?}", acted[0]);
        assert_eq!(mcp_servers(&cfg), serde_json::json!({"user": {"command": "x"}}));
    }

    /// A `tracing` sink that records warnings from `f` on this thread.
    fn capture_warnings<T>(f: impl FnOnce() -> T) -> (T, String) {
        #[derive(Clone)]
        struct Buf(std::sync::Arc<std::sync::Mutex<Vec<u8>>>);
        impl std::io::Write for Buf {
            fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
                self.0.lock().unwrap().extend_from_slice(bytes);
                Ok(bytes.len())
            }
            fn flush(&mut self) -> std::io::Result<()> {
                Ok(())
            }
        }
        crate::log_switch::tracing_capture::arm();
        let buf = Buf(std::sync::Arc::default());
        let sink = buf.clone();
        let guard = tracing::subscriber::set_default(
            tracing_subscriber::fmt()
                .with_writer(move || sink.clone())
                .with_ansi(false)
                .without_time()
                .finish(),
        );
        let out = f();
        drop(guard);
        let logs = String::from_utf8(buf.0.lock().unwrap().clone()).unwrap();
        (out, logs)
    }

    /// A dropped client's entry output whose config file holds `bytes` stays
    /// recorded, is reported as reaped nowhere, keeps the file byte for byte,
    /// and warns once naming the output and why — with and without `--force`.
    fn assert_unreadable_dropped_output_is_kept(
        client: &str,
        relative: &str,
        pointer: &str,
        bytes: &[u8],
        cause: &str,
    ) {
        for force in [false, true] {
            let dir = tempfile::tempdir().unwrap();
            let ws = dunce::canonicalize(dir.path()).unwrap();
            let cfg = ws.join(relative);
            std::fs::create_dir_all(cfg.parent().unwrap()).unwrap();
            std::fs::write(&cfg, bytes).unwrap();
            let mut out = output_ws(client, relative, Digest::Sha256("b".repeat(64)));
            out.entry = Some(pointer.to_string());
            let mut state = InstallState::empty(&ws.join("state.json"));
            record_mcp(&mut state, "x", vec![out]);

            let (acted, logs) = capture_warnings(|| {
                reap_dropped_clients(&mut state, &[ClientTarget::Claude], &roots(&ws), force).unwrap()
            });

            let ctx = format!("{client} force={force}");
            assert!(acted.is_empty(), "{ctx}: {acted:?}");
            assert_eq!(state.get(ArtifactKind::Mcp, "x").unwrap().outputs.len(), 1, "{ctx}");
            assert_eq!(std::fs::read(&cfg).unwrap(), bytes, "{ctx}");
            assert_eq!(
                logs.matches("keeping dropped-client output").count(),
                1,
                "{ctx}: {logs}"
            );
            assert!(logs.contains(&format!("'{client}'")), "{ctx}: {logs}");
            assert!(logs.contains("cannot be read"), "{ctx}: {logs}");
            assert!(logs.contains(cause), "{ctx}: the warning names the error: {logs}");
        }
    }

    #[test]
    fn a_dropped_clients_non_utf8_config_keeps_its_output() {
        assert_unreadable_dropped_output_is_kept(
            "copilot",
            ".mcp.json",
            "/mcpServers/x",
            &[0xff, 0xfe, 0x00],
            "valid UTF-8",
        );
    }

    #[test]
    fn a_dropped_clients_unparseable_json_config_keeps_its_output() {
        assert_unreadable_dropped_output_is_kept(
            "copilot",
            ".mcp.json",
            "/mcpServers/x",
            b"{",
            "is not a JSON object grim can edit",
        );
    }

    #[test]
    fn a_dropped_clients_unparseable_codex_toml_keeps_its_output() {
        assert_unreadable_dropped_output_is_kept(
            "codex",
            ".codex/config.toml",
            "/mcp_servers/x",
            b"[mcp_servers.x",
            "content is not TOML grim can edit",
        );
    }

    /// The kept output is only parked: once the file is repaired the next run
    /// reaps it like any other dropped-client output.
    #[test]
    fn a_kept_dropped_client_output_is_reaped_once_its_config_is_repaired() {
        let dir = tempfile::tempdir().unwrap();
        let ws = dunce::canonicalize(dir.path()).unwrap();
        let cfg = ws.join(".mcp.json");
        std::fs::write(&cfg, b"{").unwrap();
        let mut state = InstallState::empty(&ws.join("state.json"));
        record_mcp(&mut state, "x", vec![entry_output("copilot", "x", false)]);
        let (acted, _) =
            capture_warnings(|| reap_dropped_clients(&mut state, &[ClientTarget::Claude], &roots(&ws), false).unwrap());
        assert!(acted.is_empty(), "{acted:?}");
        assert!(state.get(ArtifactKind::Mcp, "x").is_some());

        write_mcp_config(&ws, &[("x", "grim"), ("user", "x")]);
        let acted = reap_dropped_clients(&mut state, &[ClientTarget::Claude], &roots(&ws), false).unwrap();

        assert_eq!(acted[0].reaped, vec!["copilot".to_string()], "{:?}", acted[0]);
        assert!(state.get(ArtifactKind::Mcp, "x").is_none());
        assert_eq!(mcp_servers(&cfg), serde_json::json!({"user": {"command": "x"}}));
    }

    /// A config that cannot be reached because a directory above it is not
    /// searchable is neither absent nor readable: the record stays, `--force`
    /// included, whether the output is a member or a whole file.
    #[cfg(unix)]
    #[test]
    fn a_dropped_clients_config_under_an_unsearchable_directory_keeps_its_output() {
        use std::os::unix::fs::PermissionsExt;

        struct Restore(std::path::PathBuf);
        impl Drop for Restore {
            fn drop(&mut self) {
                let _ = std::fs::set_permissions(&self.0, std::fs::Permissions::from_mode(0o755));
            }
        }

        let dir = tempfile::tempdir().unwrap();
        let ws = dunce::canonicalize(dir.path()).unwrap();
        let cursor = ws.join(".cursor");
        std::fs::create_dir_all(&cursor).unwrap();
        std::fs::write(cursor.join("mcp.json"), br#"{"mcpServers":{"x":{"command":"grim"}}}"#).unwrap();
        let _restore = Restore(cursor.clone());
        std::fs::set_permissions(&cursor, std::fs::Permissions::from_mode(0o000)).unwrap();
        if cursor.join("mcp.json").metadata().is_ok() {
            return; // running as root: the directory is searchable anyway
        }

        let hash = Digest::Sha256("b".repeat(64));
        let whole_file = output_ws("cursor", ".cursor/mcp.json", hash.clone());
        let mut member = output_ws("cursor", ".cursor/mcp.json", hash);
        member.entry = Some("/mcpServers/x".to_string());
        for (shape, out) in [("whole file", whole_file), ("member", member)] {
            assert!(
                matches!(
                    out.presence(ArtifactKind::Mcp, &roots(&ws), Containment::Strict),
                    Ok(Presence::Unreadable(_))
                ),
                "{shape}"
            );
            for force in [false, true] {
                let mut state = InstallState::empty(&ws.join("state.json"));
                record_mcp(&mut state, "x", vec![out.clone()]);

                let (acted, logs) = capture_warnings(|| {
                    reap_dropped_clients(&mut state, &[ClientTarget::Claude], &roots(&ws), force).unwrap()
                });

                let ctx = format!("{shape} force={force}");
                assert!(acted.is_empty(), "{ctx}: {acted:?}");
                assert_eq!(state.get(ArtifactKind::Mcp, "x").unwrap().outputs.len(), 1, "{ctx}");
                assert_eq!(
                    logs.matches("keeping dropped-client output").count(),
                    1,
                    "{ctx}: {logs}"
                );
            }
        }
    }

    /// A member already gone leaves nothing to report: `abandoned_entries`
    /// names only what is still in the file.
    #[test]
    fn an_adopted_entry_already_gone_drops_without_a_report() {
        let dir = tempfile::tempdir().unwrap();
        let ws = dunce::canonicalize(dir.path()).unwrap();
        let cfg = write_mcp_config(&ws, &[("user", "x")]);
        let mut state = InstallState::empty(&ws.join("state.json"));
        record_mcp(&mut state, "mine", vec![entry_output("copilot", "mine", true)]);

        let acted = reap_dropped_clients(&mut state, &[ClientTarget::Claude], &roots(&ws), false).unwrap();

        assert_eq!(acted[0].reaped, vec!["copilot".to_string()]);
        assert!(acted[0].abandoned_entries.is_empty(), "{:?}", acted[0]);
        assert_eq!(mcp_servers(&cfg), serde_json::json!({"user": {"command": "x"}}));
        assert!(state.get(ArtifactKind::Mcp, "mine").is_none());
    }

    /// `abandoned_entries` means nothing records the member any more, so a
    /// surviving client that still records it rules the report out.
    #[test]
    fn an_adopted_entry_a_surviving_client_records_is_not_abandoned() {
        let dir = tempfile::tempdir().unwrap();
        let ws = dunce::canonicalize(dir.path()).unwrap();
        let cfg = write_mcp_config(&ws, &[("mine", "grim")]);
        let mut state = InstallState::empty(&ws.join("state.json"));
        record_mcp(
            &mut state,
            "mine",
            vec![
                entry_output("claude", "mine", true),
                entry_output("copilot", "mine", true),
            ],
        );

        let acted = reap_dropped_clients(&mut state, &[ClientTarget::Claude], &roots(&ws), false).unwrap();

        assert_eq!(acted[0].reaped, vec!["copilot".to_string()]);
        assert!(acted[0].abandoned_entries.is_empty(), "{:?}", acted[0]);
        assert_eq!(mcp_servers(&cfg), serde_json::json!({"mine": {"command": "grim"}}));
        let rec = state.get(ArtifactKind::Mcp, "mine").expect("claude still records it");
        assert_eq!(
            rec.outputs.iter().map(|o| o.client.as_str()).collect::<Vec<_>>(),
            vec!["claude"]
        );
    }

    /// Copilot's two project files, `(relative, container)`, in the order
    /// `mcp_config_paths` lists them.
    const COPILOT_MCP_FILES: [(&str, &str); 2] = [(".vscode/mcp.json", "servers"), (".github/mcp.json", "mcpServers")];

    /// Write Copilot's two files, each holding member `name` as `{"command": <command>}`.
    fn write_copilot_configs(ws: &std::path::Path, name: &str, commands: [&str; 2]) -> [std::path::PathBuf; 2] {
        std::array::from_fn(|i| {
            let ((relative, container), command) = (COPILOT_MCP_FILES[i], commands[i]);
            let path = ws.join(relative);
            std::fs::create_dir_all(path.parent().unwrap()).unwrap();
            let doc = serde_json::json!({ container: { name: { "command": command } } });
            std::fs::write(&path, serde_json::to_string_pretty(&doc).unwrap()).unwrap();
            path
        })
    }

    /// One Copilot entry output per file, each recorded as `{"command": "grim"}`.
    fn copilot_outputs(name: &str) -> Vec<ClientOutput> {
        COPILOT_MCP_FILES
            .iter()
            .map(|(relative, container)| {
                let mut out = entry_output("copilot", name, false);
                out.target.relative = (*relative).to_string();
                out.entry = Some(format!("/{container}/{name}"));
                out
            })
            .collect()
    }

    /// Reaping works per output: the edited file stays recorded beside the
    /// unedited one that goes, so a later `--force` can still reach it.
    #[test]
    fn a_dropped_client_keeps_its_modified_output_recorded_while_the_intact_one_is_reaped() {
        let dir = tempfile::tempdir().unwrap();
        let ws = dunce::canonicalize(dir.path()).unwrap();
        let [vscode, github] = write_copilot_configs(&ws, "srv", ["grim", "edited"]);
        let edited = std::fs::read(&github).unwrap();
        let mut state = InstallState::empty(&ws.join("state.json"));
        record_mcp(&mut state, "srv", copilot_outputs("srv"));

        let acted = reap_dropped_clients(&mut state, &[ClientTarget::Claude], &roots(&ws), false).unwrap();

        assert_eq!(acted[0].reaped, vec!["copilot".to_string()], "{:?}", acted[0]);
        assert_eq!(acted[0].kept_modified, vec!["copilot".to_string()], "{:?}", acted[0]);
        let doc: serde_json::Value = serde_json::from_str(&std::fs::read_to_string(&vscode).unwrap()).unwrap();
        assert!(
            doc["servers"].get("srv").is_none(),
            "the intact member is spliced out: {doc}"
        );
        assert_eq!(std::fs::read(&github).unwrap(), edited, "the edited file is untouched");
        let rec = state
            .get(ArtifactKind::Mcp, "srv")
            .expect("the modified output was not reaped, so it stays recorded");
        assert_eq!(rec.outputs, copilot_outputs("srv")[1..].to_vec());

        let forced = reap_dropped_clients(&mut state, &[ClientTarget::Claude], &roots(&ws), true).unwrap();

        assert_eq!(forced[0].reaped, vec!["copilot".to_string()], "{:?}", forced[0]);
        assert!(state.get(ArtifactKind::Mcp, "srv").is_none(), "--force reaps the rest");
        let doc: serde_json::Value = serde_json::from_str(&std::fs::read_to_string(&github).unwrap()).unwrap();
        assert!(doc["mcpServers"].get("srv").is_none(), "{doc}");
    }

    /// A client is one client however many outputs it has: each list names
    /// it once, sorted beside the others.
    #[test]
    fn a_two_output_client_is_listed_once_in_each_list() {
        for (command, intact) in [("grim", true), ("edited", false)] {
            let dir = tempfile::tempdir().unwrap();
            let ws = dunce::canonicalize(dir.path()).unwrap();
            write_mcp_config(&ws, &[("srv", command)]);
            write_copilot_configs(&ws, "srv", [command, command]);
            let mut state = InstallState::empty(&ws.join("state.json"));
            let mut outputs = copilot_outputs("srv");
            outputs.push(entry_output("claude", "srv", false));
            record_mcp(&mut state, "srv", outputs);

            let acted = reap_dropped_clients(&mut state, &[ClientTarget::Cursor], &roots(&ws), false).unwrap();

            let both = vec!["claude".to_string(), "copilot".to_string()];
            let (listed, other) = if intact {
                (&acted[0].reaped, &acted[0].kept_modified)
            } else {
                (&acted[0].kept_modified, &acted[0].reaped)
            };
            assert_eq!(*listed, both, "intact={intact}: {:?}", acted[0]);
            assert!(other.is_empty(), "intact={intact}: {:?}", acted[0]);
        }
    }

    // ARCH-4/SC-03: a SECURITY-CLASS AnchorError (a tampered `../` relative)
    // on a dropped-client output is FATAL — it propagates as
    // PruneError::Anchor (→ DataError 65) and is never reaped.
    #[test]
    fn security_class_traversal_on_dropped_client_propagates() {
        let dir = tempfile::tempdir().unwrap();
        let ws = dir.path();
        let mut state = InstallState::empty(&ws.join("state.json"));
        state.record(InstallRecord {
            kind: ArtifactKind::Rule,
            name: "evil".to_string(),
            source: crate::lock::locked_source::LockedSource::Registry(pinned("evil")),
            dev: false,
            outputs: vec![ClientOutput {
                client: "copilot".to_string(),
                target: AnchoredPath {
                    anchor: PathAnchor::Workspace,
                    relative: "../escape/target.md".to_string(),
                },
                content_hash: Digest::Sha256("d".repeat(64)),
                support_dir: None,
                entry: None,
                adopted: false,
                element: None,
            }],
        });

        let err = reap_dropped_clients(&mut state, &[ClientTarget::Claude], &roots(ws), false)
            .expect_err("a security-class traversal must propagate, not be reaped");
        assert!(matches!(err, PruneError::Anchor { .. }), "expected Anchor, got {err:?}");
        assert!(
            state.get(ArtifactKind::Rule, "evil").is_some(),
            "a fatal error never reaps the record"
        );
    }

    // ── Relocated ancestors on the prune paths (adr_anchor_escape_recovery §D2) ──

    /// DATA-LOSS REGRESSION GUARD. `shared_by_surviving_sibling` mutates
    /// nothing: its only effect is to PREVENT a delete, and an unresolvable
    /// sibling falls through to "non-sharing" — so `delete_output` runs. The
    /// failure direction is therefore unsafe in exactly one way: a sibling that
    /// is invisible because it is reachable only through a relocated ancestor
    /// makes grim delete a shared footprint that the surviving record still
    /// claims.
    ///
    /// The layout is a user unifying their skill pools by symlinking
    /// `~/.claude/skills` at `~/.agents/skills`: the codex output resolves
    /// directly, the claude output reaches the SAME directory through the
    /// relocated ancestor. Dropping codex must keep the directory, because
    /// claude still records it.
    #[cfg(unix)]
    #[test]
    fn refcount_guard_sees_sibling_reachable_only_through_a_relocated_ancestor() {
        use std::os::unix::fs::symlink;

        let dir = tempfile::tempdir().unwrap();
        let ws = dunce::canonicalize(dir.path()).unwrap();

        // The real shared pool, plus a `~/.claude/skills` symlink onto it.
        let pool = ws.join(".agents/skills");
        std::fs::create_dir_all(pool.join("s")).unwrap();
        let claude_root = ws.join(".claude");
        std::fs::create_dir_all(&claude_root).unwrap();
        symlink(&pool, claude_root.join("skills")).unwrap();

        let mut roots = roots(&ws);
        roots.agents_skills = Some(pool.clone());
        roots.vendor_roots.insert("claude", claude_root);

        // codex resolves straight to `<pool>/s`; claude reaches the identical
        // directory via `<claude_root>/skills` -> `<pool>`, which escapes the
        // claude anchor root.
        let reaping = pool_output("codex", "s");
        let surviving = ClientOutput {
            client: "claude".to_string(),
            target: AnchoredPath {
                anchor: PathAnchor::VendorRoot("claude"),
                relative: "skills/s".to_string(),
            },
            content_hash: Digest::Sha256("a".repeat(64)),
            support_dir: None,
            entry: None,
            adopted: false,
            element: None,
        };
        let outputs = [reaping.clone(), surviving];

        assert!(
            shared_by_surviving_sibling(&reaping, &outputs, &["codex".to_string()], &roots),
            "a surviving sibling behind a relocated ancestor must still be DETECTED as sharing — \
             missing it deletes a shared footprint that claude still records"
        );
    }

    /// A4 / design-record item 8, path 1 of 2. An orphan whose output sits
    /// behind a symlinked ancestor must not wedge `grim update`: the record is
    /// dropped, the files are left in place (the delete stays `Strict`, so a
    /// record can never direct a delete outside its anchor root), and the pass
    /// completes instead of exiting 65.
    #[cfg(unix)]
    #[test]
    fn prune_orphans_through_relocated_ancestor_drops_record_and_leaves_files() {
        use std::os::unix::fs::symlink;

        let dir = tempfile::tempdir().unwrap();
        let tmp = dunce::canonicalize(dir.path()).unwrap();

        // The store sits OUTSIDE the workspace anchor root — `.claude/rules`
        // is the relocated ancestor pointing at it.
        let ws = tmp.join("ws");
        std::fs::create_dir_all(ws.join(".claude")).unwrap();
        let store = tmp.join("elsewhere/rules");
        std::fs::create_dir_all(&store).unwrap();
        symlink(&store, ws.join(".claude/rules")).unwrap();
        let file = store.join("orphan.md");
        std::fs::write(&file, b"# orphan\n").unwrap();

        let mut state = InstallState::empty(&ws.join("state.json"));
        state.record(InstallRecord {
            kind: ArtifactKind::Rule,
            name: "orphan".to_string(),
            source: crate::lock::locked_source::LockedSource::Registry(pinned("orphan")),
            dev: false,
            outputs: vec![ClientOutput {
                client: "claude".to_string(),
                target: AnchoredPath {
                    anchor: PathAnchor::Workspace,
                    relative: ".claude/rules/orphan.md".to_string(),
                },
                content_hash: content_hash(&file).unwrap(),
                support_dir: None,
                entry: None,
                adopted: false,
                element: None,
            }],
        });

        // An empty lock declares nothing, so the record is an orphan.
        let acted = prune_orphans(&mut state, &lock_of(vec![]), &roots(&ws), None, false)
            .expect("a relocated ancestor must not turn a prune pass into exit 65");
        assert_eq!(acted.len(), 1);
        assert_eq!(acted[0].name, "orphan");
        assert_eq!(acted[0].outcome, PruneOutcome::Pruned);
        assert!(
            acted[0].removed.is_empty(),
            "nothing was deleted, so nothing is reported removed"
        );
        assert!(file.is_file(), "the file outside the anchor root must survive");
        assert_eq!(
            acted[0].retained,
            vec![file.clone()],
            "the skipped delete must be REPORTED — reported divergence is acceptable, silent divergence is not"
        );
        assert!(
            state.get(ArtifactKind::Rule, "orphan").is_none(),
            "the record must drop, matching uninstall — silent divergence is what this fixes"
        );
    }

    /// An unresolvable output must NOT answer for its siblings. Tolerating
    /// `EscapedAnchor` un-gated a delete indirectly: a record-wide
    /// `return Ok(false)` let the first unreadable output declare the whole
    /// record unmodified, so [`prune_orphans`]'s preserve-user-edits gate was
    /// skipped and every RESOLVABLE sibling — including a hand-edited one —
    /// was deleted without `--force`. Site 1 of 2: the `resolved_target` arm.
    #[cfg(unix)]
    #[test]
    fn an_unresolvable_output_cannot_vouch_for_a_modified_sibling() {
        use std::os::unix::fs::symlink;

        let dir = tempfile::tempdir().unwrap();
        let tmp = dunce::canonicalize(dir.path()).unwrap();

        // claude's rules dir is relocated OUTSIDE the workspace (the #57
        // layout); codex's is an ordinary in-root directory.
        let ws = tmp.join("ws");
        std::fs::create_dir_all(ws.join(".claude")).unwrap();
        let store = tmp.join("elsewhere/rules");
        std::fs::create_dir_all(&store).unwrap();
        symlink(&store, ws.join(".claude/rules")).unwrap();
        let escaping = store.join("x.md");
        std::fs::write(&escaping, b"# x\n").unwrap();

        let codex_dir = ws.join(".codex/rules");
        std::fs::create_dir_all(&codex_dir).unwrap();
        let edited = codex_dir.join("x.md");
        std::fs::write(&edited, b"# x\n").unwrap();
        let recorded = content_hash(&edited).unwrap();
        // The user hand-edits the codex copy AFTER install.
        std::fs::write(&edited, b"# x\n\nmy notes\n").unwrap();

        let mut state = InstallState::empty(&ws.join("state.json"));
        state.record(InstallRecord {
            kind: ArtifactKind::Rule,
            name: "x".to_string(),
            source: crate::lock::locked_source::LockedSource::Registry(pinned("x")),
            dev: false,
            outputs: vec![
                // The escaping output is FIRST — it is what used to short-circuit.
                ClientOutput {
                    client: "claude".to_string(),
                    target: AnchoredPath {
                        anchor: PathAnchor::Workspace,
                        relative: ".claude/rules/x.md".to_string(),
                    },
                    content_hash: content_hash(&escaping).unwrap(),
                    support_dir: None,
                    entry: None,
                    adopted: false,
                    element: None,
                },
                ClientOutput {
                    client: "codex".to_string(),
                    target: AnchoredPath {
                        anchor: PathAnchor::Workspace,
                        relative: ".codex/rules/x.md".to_string(),
                    },
                    content_hash: recorded,
                    support_dir: None,
                    entry: None,
                    adopted: false,
                    element: None,
                },
            ],
        });

        assert!(
            is_modified(&state, ArtifactKind::Rule, "x", &roots(&ws)).expect("not a security-class failure"),
            "the drifted codex sibling must be seen even though the claude output is unreadable"
        );

        // End to end: the preserve-user-edits gate fires, so the edit survives.
        let acted = prune_orphans(&mut state, &lock_of(vec![]), &roots(&ws), None, false).expect("prune completes");
        assert_eq!(acted.len(), 1);
        assert_eq!(acted[0].outcome, PruneOutcome::KeptModified);
        assert_eq!(
            std::fs::read_to_string(&edited).unwrap(),
            "# x\n\nmy notes\n",
            "the user's edit must NOT be deleted"
        );
    }

    /// Site 2 of 2: the `current_hash` arm. An output that RESOLVES but cannot
    /// be hashed (here: its support dir sits behind a relocated ancestor) had
    /// the identical record-wide early return, so fixing only the
    /// `resolved_target` arm leaves the same data loss reachable.
    #[cfg(unix)]
    #[test]
    fn an_unhashable_output_cannot_vouch_for_a_modified_sibling() {
        use std::os::unix::fs::symlink;

        let dir = tempfile::tempdir().unwrap();
        let tmp = dunce::canonicalize(dir.path()).unwrap();

        let ws = tmp.join("ws");
        std::fs::create_dir_all(ws.join(".claude/rules")).unwrap();
        // The TARGET is in-root and present (so `resolved.exists()` holds and
        // the hash arm is reached); only its support dir escapes.
        let target = ws.join(".claude/rules/x.md");
        std::fs::write(&target, b"# x\n").unwrap();
        let support_store = tmp.join("elsewhere/x");
        std::fs::create_dir_all(&support_store).unwrap();
        symlink(&support_store, ws.join(".claude/rules/x")).unwrap();

        let codex_dir = ws.join(".codex/rules");
        std::fs::create_dir_all(&codex_dir).unwrap();
        let edited = codex_dir.join("x.md");
        std::fs::write(&edited, b"# x\n").unwrap();
        let recorded = content_hash(&edited).unwrap();
        std::fs::write(&edited, b"# x\n\nmy notes\n").unwrap();

        let mut state = InstallState::empty(&ws.join("state.json"));
        state.record(InstallRecord {
            kind: ArtifactKind::Rule,
            name: "x".to_string(),
            source: crate::lock::locked_source::LockedSource::Registry(pinned("x")),
            dev: false,
            outputs: vec![
                ClientOutput {
                    client: "claude".to_string(),
                    target: AnchoredPath {
                        anchor: PathAnchor::Workspace,
                        relative: ".claude/rules/x.md".to_string(),
                    },
                    content_hash: content_hash(&target).unwrap(),
                    support_dir: Some(AnchoredPath {
                        anchor: PathAnchor::Workspace,
                        relative: ".claude/rules/x".to_string(),
                    }),
                    entry: None,
                    adopted: false,
                    element: None,
                },
                ClientOutput {
                    client: "codex".to_string(),
                    target: AnchoredPath {
                        anchor: PathAnchor::Workspace,
                        relative: ".codex/rules/x.md".to_string(),
                    },
                    content_hash: recorded,
                    support_dir: None,
                    entry: None,
                    adopted: false,
                    element: None,
                },
            ],
        });

        assert!(
            is_modified(&state, ArtifactKind::Rule, "x", &roots(&ws)).expect("not a security-class failure"),
            "an output that resolves but cannot be hashed must not declare the record unmodified"
        );
    }

    /// An orphan Codex output whose `config.toml` is not TOML is skipped, and
    /// the skip warning names the parse error, not just the path that failed.
    #[test]
    fn an_orphan_codex_config_that_is_not_toml_is_skipped_naming_the_parse_error() {
        let dir = tempfile::tempdir().unwrap();
        let ws = dunce::canonicalize(dir.path()).unwrap();
        std::fs::create_dir_all(ws.join(".codex")).unwrap();
        std::fs::write(ws.join(".codex/config.toml"), b"[mcp_servers.x").unwrap();
        let mut out = output_ws("codex", ".codex/config.toml", Digest::Sha256("b".repeat(64)));
        out.entry = Some("/mcp_servers/x".to_string());
        let mut state = InstallState::empty(&ws.join("state.json"));
        record_mcp(&mut state, "x", vec![out]);

        let (modified, logs) =
            capture_warnings(|| is_modified(&state, ArtifactKind::Mcp, "x", &roots(&ws)).expect("not security-class"));

        assert!(!modified);
        assert!(logs.contains("skipping unhashable output of orphan 'x'"), "{logs}");
        assert!(
            logs.contains("content is not TOML grim can edit"),
            "the warning names the parse error: {logs}"
        );
    }

    /// A4 / design-record item 8, path 2 of 2. `reap_dropped_clients` must
    /// reach the SAME decision as `prune_orphans` above: record dropped, files
    /// left. The two paths diverging (one dropping the record, the other
    /// keeping it) is the silent inconsistency item 8 exists to prevent.
    #[cfg(unix)]
    #[test]
    fn reap_dropped_client_through_relocated_ancestor_drops_record_and_leaves_files() {
        use std::os::unix::fs::symlink;

        let dir = tempfile::tempdir().unwrap();
        let tmp = dunce::canonicalize(dir.path()).unwrap();

        // The store sits OUTSIDE the workspace anchor root — `.claude/rules`
        // is the relocated ancestor pointing at it.
        let ws = tmp.join("ws");
        std::fs::create_dir_all(ws.join(".claude")).unwrap();
        let store = tmp.join("elsewhere/rules");
        std::fs::create_dir_all(&store).unwrap();
        symlink(&store, ws.join(".claude/rules")).unwrap();
        let file = store.join("dropped.md");
        std::fs::write(&file, b"# dropped\n").unwrap();

        let mut state = InstallState::empty(&ws.join("state.json"));
        state.record(InstallRecord {
            kind: ArtifactKind::Rule,
            name: "dropped".to_string(),
            source: crate::lock::locked_source::LockedSource::Registry(pinned("dropped")),
            dev: false,
            outputs: vec![ClientOutput {
                client: "claude".to_string(),
                target: AnchoredPath {
                    anchor: PathAnchor::Workspace,
                    relative: ".claude/rules/dropped.md".to_string(),
                },
                content_hash: content_hash(&file).unwrap(),
                support_dir: None,
                entry: None,
                adopted: false,
                element: None,
            }],
        });

        // claude is no longer in the desired client set, so its output is a
        // dropped-client output.
        let acted = reap_dropped_clients(&mut state, &[ClientTarget::Copilot], &roots(&ws), false)
            .expect("a relocated ancestor must not turn a reap pass into exit 65");
        assert_eq!(acted.len(), 1);
        assert_eq!(acted[0].reaped, vec!["claude".to_string()]);
        assert!(acted[0].kept_modified.is_empty());
        assert!(file.is_file(), "the file outside the anchor root must survive");
        assert_eq!(
            acted[0].retained,
            vec![file.clone()],
            "both prune paths must report retention identically — `is_modified` and \
             `reap_dropped_clients` must not diverge"
        );
        assert!(
            state.get(ArtifactKind::Rule, "dropped").is_none(),
            "every output reaped ⇒ the record drops whole, exactly as prune_orphans does"
        );
    }

    /// The shared-pool dedup, reap side. Several dropped-client outputs of one
    /// record — one per client, fanning out to the same pooled destination —
    /// can share a single escaping `AnchoredPath`. Each independently pushes
    /// its resolved path to `retained`, so a naive collect duplicates it once
    /// per client. `retained` must name each escaping footprint exactly once,
    /// sorted — the same guarantee `uninstall` gives.
    #[cfg(unix)]
    #[test]
    fn reap_dropped_clients_dedupes_retained_across_clients_sharing_one_escaping_path() {
        use std::os::unix::fs::symlink;

        let dir = tempfile::tempdir().unwrap();
        let tmp = dunce::canonicalize(dir.path()).unwrap();
        let ws = tmp.join("ws");
        std::fs::create_dir_all(&ws).unwrap();

        // Two relocated ancestors: `elsewhere` sorts before `elsewhere2`, so
        // pushing them out of order below exercises the sort, not just the
        // dedup.
        std::fs::create_dir_all(ws.join(".claude")).unwrap();
        let store_a = tmp.join("elsewhere/pooled");
        std::fs::create_dir_all(&store_a).unwrap();
        symlink(&store_a, ws.join(".claude/pooled")).unwrap();
        let file_a = store_a.join("hello.md");
        std::fs::write(&file_a, b"a\n").unwrap();

        std::fs::create_dir_all(ws.join(".other")).unwrap();
        let store_b = tmp.join("elsewhere2/pooled");
        std::fs::create_dir_all(&store_b).unwrap();
        symlink(&store_b, ws.join(".other/pooled")).unwrap();
        let file_b = store_b.join("hello.md");
        std::fs::write(&file_b, b"b\n").unwrap();

        let mut state = InstallState::empty(&ws.join("state.json"));
        state.record(InstallRecord {
            kind: ArtifactKind::Skill,
            name: "hello".to_string(),
            source: crate::lock::locked_source::LockedSource::Registry(pinned("hello")),
            dev: false,
            outputs: vec![
                // Pushed first, but sorts second — proves the fix sorts
                // rather than merely preserving push order.
                output_ws("zed", ".other/pooled/hello.md", content_hash(&file_b).unwrap()),
                // Two clients pooled onto the identical target: the dedup
                // must collapse these two pushes into one entry.
                output_ws("codex", ".claude/pooled/hello.md", content_hash(&file_a).unwrap()),
                output_ws("gemini", ".claude/pooled/hello.md", content_hash(&file_a).unwrap()),
            ],
        });

        // None of codex/gemini/zed are in the desired set, so all three are
        // dropped-client outputs.
        let acted = reap_dropped_clients(&mut state, &[ClientTarget::Copilot], &roots(&ws), false)
            .expect("a relocated ancestor must not turn a reap pass into exit 65");
        assert_eq!(acted.len(), 1);
        assert_eq!(
            acted[0].reaped,
            vec!["codex".to_string(), "gemini".to_string(), "zed".to_string()]
        );
        assert!(acted[0].kept_modified.is_empty());
        assert!(
            file_a.is_file(),
            "the pooled footprint outside the anchor root survives"
        );
        assert!(file_b.is_file(), "the second escaping footprint survives");
        assert_eq!(
            acted[0].retained,
            vec![file_a.clone(), file_b.clone()],
            "each escaping footprint must be reported exactly once, sorted"
        );
        assert!(
            state.get(ArtifactKind::Skill, "hello").is_none(),
            "every output reaped ⇒ the record drops whole"
        );
    }

    /// Design-record item 11, reap side, revised for issue #117. A relocated
    /// `entry` output is the user's own dotfiles layout, and an entry is only
    /// ever spliced, never deleted — so the reap removes the managed member
    /// from the config file where it really lives, and neither `retained`
    /// (grim's own footprint) nor `abandoned_entries` (an entry grim could not
    /// reach) names the user's `.mcp.json`. `uninstall` draws the same line;
    /// the reap path must not diverge.
    #[cfg(unix)]
    #[test]
    fn a_relocated_entry_output_is_reaped_by_splicing_the_real_config() {
        use std::os::unix::fs::symlink;

        let dir = tempfile::tempdir().unwrap();
        let tmp = dunce::canonicalize(dir.path()).unwrap();

        // The user keeps their MCP config in a synced dir and symlinks the
        // file in — the issue #117 per-file layout.
        let ws = tmp.join("ws");
        std::fs::create_dir_all(&ws).unwrap();
        let store = tmp.join("elsewhere");
        std::fs::create_dir_all(&store).unwrap();
        let cfg = store.join(".mcp.json");
        std::fs::write(
            &cfg,
            "{\n  \"theme\": \"dark\",\n  \"mcpServers\": {\n    \"grim\": {\"command\": \"grim\"}\n  }\n}\n",
        )
        .unwrap();
        symlink(&cfg, ws.join(".mcp.json")).unwrap();

        let mut state = InstallState::empty(&ws.join("state.json"));
        let recorded =
            crate::install::install_state::entry_value_hash(&serde_json::json!({"command": "grim"})).unwrap();
        let mut out = output_ws("copilot", ".mcp.json", recorded);
        out.entry = Some("/mcpServers/grim".to_string());
        state.record(InstallRecord {
            kind: ArtifactKind::Mcp,
            name: "grim".to_string(),
            source: crate::lock::locked_source::LockedSource::Registry(pinned("mcp/grim")),
            dev: false,
            outputs: vec![out],
        });

        let acted = reap_dropped_clients(&mut state, &[ClientTarget::Claude], &roots(&ws), false)
            .expect("a relocated entry must not turn a reap pass into exit 65");
        assert_eq!(acted[0].reaped, vec!["copilot".to_string()]);
        assert!(
            acted[0].kept_modified.is_empty(),
            "an intact entry is not locally modified"
        );
        assert!(
            acted[0].retained.is_empty(),
            "the user's config file is not grim's footprint"
        );
        assert!(
            acted[0].abandoned_entries.is_empty(),
            "the entry was reached and removed"
        );
        let after: serde_json::Value = serde_json::from_str(&std::fs::read_to_string(&cfg).unwrap()).unwrap();
        assert_eq!(
            after,
            serde_json::json!({"theme": "dark"}),
            "spliced out of the real file, rest intact"
        );
        assert!(ws.join(".mcp.json").is_symlink(), "the user's link is untouched");
        assert!(
            state.get(ArtifactKind::Mcp, "grim").is_none(),
            "every output reaped ⇒ the record drops whole"
        );
    }

    /// A settings output names a shared harness file, so a generic seam that
    /// took it for a footprint would delete or splice a file the user owns.
    #[test]
    fn generic_removal_seams_skip_settings_records() {
        let dir = tempfile::tempdir().unwrap();
        let ws = dir.path();
        let mut state = InstallState::empty(&ws.join("state.json"));
        let cfg = write_mcp_config(ws, &[("team", "grim")]);
        let before_bytes = std::fs::read(&cfg).unwrap();
        state.record(InstallRecord {
            kind: ArtifactKind::Settings,
            name: "team".to_string(),
            source: crate::lock::locked_source::LockedSource::Registry(pinned("team")),
            dev: false,
            outputs: vec![entry_output("claude", "team", false)],
        });
        // Positive control: the same pass prunes and reaps a rule.
        let orphan = install_rule(&mut state, ws, "orphan");
        let lock = lock_of(vec![]);

        let pruned = prune_orphans(&mut state, &lock, &roots(ws), None, true).unwrap();
        assert_eq!(pruned.len(), 1, "{pruned:?}");
        assert_eq!(pruned[0].kind, ArtifactKind::Rule);
        assert!(!orphan.exists());
        assert!(state.get(ArtifactKind::Settings, "team").is_some());

        let kept = install_rule(&mut state, ws, "kept");
        let reaped = reap_dropped_clients(&mut state, &[ClientTarget::Cursor], &roots(ws), true).unwrap();
        assert_eq!(reaped.len(), 1, "{reaped:?}");
        assert_eq!(reaped[0].kind, ArtifactKind::Rule);
        assert!(!kept.exists());
        let record = state.get(ArtifactKind::Settings, "team").expect("still recorded");
        assert_eq!(record.outputs.len(), 1);
        assert_eq!(std::fs::read(&cfg).unwrap(), before_bytes);

        let before = state.clone();
        state.remove(ArtifactKind::Settings, "team");
        assert!(
            crate::install::install_state::retired_outputs(&before, &state).is_empty(),
            "a settings output never reaches a vendor sync as retired"
        );
    }
}
