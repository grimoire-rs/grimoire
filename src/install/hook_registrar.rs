// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 The Grimoire Authors

//! Hook convergence: derive every registration and dispatch entry from install
//! state, arm what is wanted, reap what is not (Decision L, C-017).
//!
//! # Derive, never record
//!
//! A registration is a **projection of install state**, never a recorded
//! `ClientOutput`. That is deliberate and it is the structural fix issues #54 and
//! #55 both propose: `install_mcp`'s record-a-`ClientOutput`-per-registration
//! shape is what leaves an orphaned record naming a registration nothing can
//! find. So nothing here is written to `state.json`, and the algorithm follows
//! [`super::opencode_config::sync_for_state`]'s add-strict / remove-tolerant
//! discipline — grim never rewrites a user-owned config it cannot parse, but it
//! also never fails a command whose primary action already ran just because a
//! removal target was already gone.
//!
//! # Enumerate-and-reap is not optional plumbing
//!
//! The `opencode_config` precedent works only because its managed set has
//! cardinality ≤ 1 with a `const` member: it can always reconstruct the exact
//! element to remove. Hooks have **variable cardinality with members derived
//! from what is installed**, so after an uninstall the record naming a matcher
//! group is already gone from state and neither the group value nor the element
//! is reconstructible. The convergence loop must therefore call
//! [`super::json_splice::owned_nested_handlers`], compute the desired set, and
//! remove **`owned − desired`**. Without that explicit call the registration
//! stays armed forever in a file grim does not own —
//! `#[expect(dead_code)]` proves a function is *reachable*, never that it is
//! *consumed*.
//!
//! **Known limit, deferrable and additive** (WP-D re-validation N-3): that
//! enumeration reads per canonical-event `member`, so an entry written under an
//! event key *this* binary does not project — a future grim adds an event, or a
//! vendor's event-name projection changes — is invisible to it. Principle 9's
//! "enum literals are added, never removed" makes only one direction safe. The
//! fix, if it ever matters, is an additive variant enumerating every member of
//! `container`.
//!
//! # Two surfaces, two ownership models
//!
//! - **`HookSurface::SpliceConfig`** (claude, both scopes): grim splices one
//!   marked handler element into a config the *user* owns. An element is grim's
//!   when it carries the `com.grimoire.managed` marker, is the dispatcher call or
//!   runs the retired shim (`owned_element`), since a client may strip the
//!   marker on a rewrite. Each converge restores the marker and leaves at most
//!   one owned element per matcher group.
//! - **`HookSurface::OwnFile`** (codex, copilot, global only): grim writes the
//!   whole file, and ownership is the **digest of the bytes grim last wrote**,
//!   recorded under `$GRIM_HOME/hooks/owned_files/` — never the path, since a
//!   pre-existing `~/.codex/hooks.json` is the user's (security review B1).
//!   Reaping regenerates or deletes a grim-owned file and never touches any
//!   other. No marker goes in either file — codex `deny_unknown_fields` at the
//!   top level and drops **every** hook in the file on one bad key.
//!
//! # A dispatch row *is* a registration (P-1)
//!
//! The dispatch table and the client's own config are two projections of **one**
//! [`Vendor::hook_registration`] verdict, computed once per `(client, hook)` in
//! [`register_desired`] and consumed by [`union_of`] and [`sync_for_state`].
//! They must never be derived independently: the wave-7 audit's P-1 is what
//! happens when they are — the table was built from the unfiltered desired set,
//! so a `HookDecline` removed the registration and left the row, and the runtime
//! selects rows by `(root, client, event)`, a key with no decline dimension. The
//! declined payload then ran for the declining client as soon as any *sibling*
//! entry armed at the same pair.
//!
//! The invariant that closes it, and the one to preserve: **a row exists for
//! `(client, hook)` if and only if that client's registration was written.** The
//! runtime's selection key is sufficient only while that holds.
//!
//! # `not-armed` is a reported state, never a silent skip (C-017)
//!
//! Five conditions refuse to arm. Four are in this fold; the fifth (W3 — a
//! group- or other-writable table or launcher) is deferred with W3. Each reports
//! `not-armed` naming the client and the hook: a refusal with no reported state
//! is exactly the silent-guardrail class C-017 and C-025 exist to prevent, and a
//! reported state with no refusal arms the thing B1 forbids. **The status token
//! and its message text are WP-H's; the refusal is this module's.**

use std::collections::{BTreeMap, BTreeSet};
use std::io;
use std::path::{Path, PathBuf};

use crate::api::artifact_status::HookArmingCause;
use crate::config::ConfigScope;
use crate::config::scope::Invocation;
use crate::hook::policy::HookPolicy;
use crate::install::path_anchor::{AnchorRoots, AnchoredPath, Containment, PathAnchor};
use crate::lock::effective_set::NodeKey;
use crate::lock::locked_source::LockedSource;
use crate::oci::ArtifactKind;
use crate::oci::hook::{CanonicalEvent, HOOK_MANIFEST_FILE, HookEntry, HookManifest, HookSurface};
use crate::oci::text::escape_controls;
use crate::path_safety::landing;
use crate::store::atomic_write::{atomic_write, resolve_symlink};

use super::client_target::ClientTarget;
use super::hook_command::{self, HostOs};
use super::hook_dispatch::{DispatchEntry, DispatchError, DispatchGuard, DispatchWrite, RootScope, RootToken};
use super::hook_launcher::CommandRefusal;
use super::install_state::{InstallState, SettingsStore};
use super::json_splice::{self, NestedGroupPath, NestedHandlerPath, Splice};
use super::vendor::{HOOK_MARKER_KEY, HOOK_MARKER_VALUE, SplicedHandler, Vendor};

/// The repo-resident file Claude writes its project-scope hook registration
/// into — the only armable thing grim writes inside a workspace, and the reason
/// invariant I1 tolerates it (the client treats it as per-developer local).
pub const CLAUDE_LOCAL_SETTINGS: &str = ".claude/settings.local.json";

/// Qoder's per-clone project file, the one its hook registration lives in.
pub const QODER_LOCAL_SETTINGS: &str = ".qoder/settings.local.json";

/// The per-clone, never-committed ignore file grim appends to.
///
/// Not the repo's `.gitignore`: that is a tracked file, so editing it would put
/// a diff in front of every teammate for a purely local hygiene rule.
///
/// **The path grim writes is not this constant joined onto the workspace**, and
/// the difference is deliberate: `.git` is a *file* in a linked worktree or a
/// submodule, so the real target is `info/exclude` in the directory
/// `git_info_dir` resolves. This constant is the plain-checkout spelling, for
/// messages and for `grim status` — never a join source.
pub const GIT_EXCLUDE_RELATIVE: &str = ".git/info/exclude";

/// Why `sync_config` refused to arm — C-017's `not-armed` causes 1–4.
///
/// A refusal is **not** an error: the exit code is unchanged, the tool call still
/// proceeds, and the fail-safe direction (I3) is preserved. What it must never
/// be is silent — hence one variant per cause, each with its own reason phrase,
/// so `grim status` can distinguish them and a user can act on the right one.
/// The plan is explicit that four causes sharing one message is a defect: a user
/// told only "not armed" cannot tell a relative `GRIM_HOME` from a concurrent
/// install and will retry the wrong thing.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ArmRefusal {
    /// **Cause 1 (B1 · T3 · I1, I4).** `grim_home()` is relative.
    ///
    /// [`crate::env::grim_home`] returns `$GRIM_HOME` verbatim with no
    /// absoluteness check, and falls back to a relative `.grimoire` when `HOME`
    /// is unset. The CWD of the `grim-hook` launcher a client spawns is the
    /// workspace, so a relative root makes the dispatch table — the arming
    /// authority — resolve *inside the repository*, where a committed file
    /// satisfies it. Executed against the shipped 0.13.0 binary.
    GrimHomeRelative,
    /// **Cause 2 (B1 · T3 · I1, I4).** `grim_home()` resolves inside the
    /// workspace being installed for.
    ///
    /// `subsystem-file-structure.md` records nesting as a state-record *caveat*;
    /// for hooks the same condition makes an **armable** file repo-resident,
    /// which I1 forbids outright, so it is a refusal rather than a caveat.
    GrimHomeInWorkspace,
    /// **Cause 3 (B2 · T3 · I1, I6).** The resolved launcher or table path
    /// carries a newline or another control character.
    LauncherPath(CommandRefusal),
    /// The launcher path cannot be written into this client's command without
    /// ambiguity: it is not UTF-8, or it holds a character `cmd /C` cannot
    /// quote. Per client, because the shells differ.
    LauncherPathUnquotable,
    /// **Cause 4 (W1 · no attacker · I3).** Another `grim install` holds the
    /// dispatch lock.
    ///
    /// Reported rather than written over: without mutual exclusion two installs
    /// in two workspaces are last-writer-wins on the record set, and the loser's
    /// hooks are silently absent while `grim status` believes they are armed.
    DispatchLocked,
    /// **Cause 4b (issue #93 · no attacker · I3).** The dispatch table would
    /// cross its size cap. Refused rather than written: past the cap the reader
    /// returns the empty table and every root on the machine disarms, so the
    /// previous table is kept and only this root reports `not-armed`.
    DispatchTableFull,
    /// **Cause 5 (security review B1 · no attacker · data loss).** The client's
    /// own-file hook surface exists and its bytes are not the ones grim last
    /// wrote there, so it is the **user's** file.
    ///
    /// Grim neither overwrites nor deletes it, for any reason: a pre-existing
    /// `~/.codex/hooks.json` is user configuration, and treating "the path
    /// exists" as ownership deleted it on the next converge. There is no
    /// `--force` adopt path on hook convergence, so the remedy is moving the
    /// file aside; grim then writes (and records) its own.
    SurfaceUserOwned,
    /// **Cause 6 (no attacker · I5).** The client's hook config could not be
    /// edited — unparseable or unreadable — so no registration was written and
    /// the client's dispatch rows are withdrawn. Reported as `not-registered`
    /// by `grim status`, whose message sends the user back to this warning.
    SurfaceUnreadable,
    /// **Cause 7 (no attacker · I3).** A Windows host and a client outside
    /// `HOOKS_WINDOWS_VERIFIED`: its launch path has not passed Windows
    /// acceptance, and a registration a client cannot run denies every tool call.
    PlatformUnsupported,
    /// **Cause 8 (no attacker · I3).** The native launcher could not be written
    /// or replaced at `$GRIM_HOME/hooks/grim-hook`. Produced by
    /// [`super::launcher::ensure`].
    LauncherUnwritable,
    /// **Cause 9 (no attacker · I3).** A directory sits at the launcher's path.
    /// grim will not remove it, and writes nothing. Produced by
    /// [`super::launcher::ensure`].
    LauncherPathOccupied,
    /// **Cause 10 (B2 · T3 · I3).** Windows only: the canonical `$GRIM_HOME` is
    /// not a local path under `%USERPROFILE%` or `%LOCALAPPDATA%`. A launcher
    /// built for this host would be handed to every host sharing the home.
    GrimHomeShared,
}

impl ArmRefusal {
    /// The reported cause for a write-time [`ArmRefusal`].
    ///
    /// Total on purpose, and total *without* an escape: a refusal cause added
    /// without deciding which reported cause it is becomes a `cargo check` failure,
    /// which is the whole point of C-017's eight-variant modelling. Whether a cause
    /// is fit to *report* from a read-only path is a separate question, answered by
    /// [`HookArmingCause::transient`] at the one call site in `hook_arming` in `command::status` —
    /// keeping the two apart is what stops "we cannot report this one" from decaying
    /// into "we forgot this one".
    ///
    /// The `ArmRefusal::LauncherPath` payload is deliberately dropped: it carries
    /// WP-I's own wording for the same condition, and one control character in a
    /// path has exactly one remedy regardless of which character it was.
    pub(crate) fn cause(self) -> HookArmingCause {
        match self {
            Self::GrimHomeRelative => HookArmingCause::GrimHomeRelative,
            Self::GrimHomeInWorkspace => HookArmingCause::GrimHomeInWorkspace,
            Self::LauncherPath(_) => HookArmingCause::LauncherPathControlCharacter,
            Self::DispatchLocked => HookArmingCause::DispatchLockHeld,
            Self::SurfaceUserOwned => HookArmingCause::SurfaceUserOwned,
            // The table no longer arms the client, which `not-registered` already
            // says; its message sends the user to the install-time reason.
            Self::SurfaceUnreadable => HookArmingCause::NotRegistered,
            // Same shape: the root has no row, and the install-time warning names
            // the cap and its remedy (issue #93).
            Self::DispatchTableFull => HookArmingCause::NotRegistered,
            Self::PlatformUnsupported => HookArmingCause::PlatformUnsupported,
            Self::LauncherUnwritable => HookArmingCause::LauncherUnwritable,
            Self::LauncherPathOccupied => HookArmingCause::LauncherPathOccupied,
            Self::LauncherPathUnquotable => HookArmingCause::LauncherPathUnquotable,
            Self::GrimHomeShared => HookArmingCause::GrimHomeShared,
        }
    }

    /// The user-facing reason phrase, library style (lowercase, no trailing
    /// punctuation) so it composes into the warning and into a `grim status`
    /// cell.
    ///
    /// Distinguishing text per cause; **WP-H owns the final wording** and the
    /// `not-armed` status token itself.
    pub fn reason(self) -> &'static str {
        match self {
            Self::GrimHomeRelative => {
                "GRIM_HOME is a relative path, so the dispatch table would resolve inside the workspace"
            }
            Self::GrimHomeInWorkspace => {
                "GRIM_HOME resolves inside this workspace, which would make an armable file repo-resident"
            }
            Self::LauncherPath(r) => r.reason(),
            Self::LauncherPathUnquotable => "the launcher path cannot be quoted for this client's shell",
            Self::DispatchLocked => "another grim install holds the dispatch table lock",
            Self::DispatchTableFull => {
                "the hook dispatch table is at its size limit, so this workspace's hooks were not added; run \
                 grim uninstall hook <name> in projects that no longer need theirs, then re-run this command"
            }
            Self::SurfaceUserOwned => {
                "the client's hook file exists and grim did not write it, so grim will neither overwrite nor delete it"
            }
            Self::SurfaceUnreadable => "grim could not edit the client's hook config, so nothing was registered there",
            Self::PlatformUnsupported => {
                "grim has not verified hooks for this client on Windows, so it was not registered"
            }
            Self::LauncherUnwritable => "grim could not write its launcher under GRIM_HOME, so nothing was armed",
            Self::LauncherPathOccupied => {
                "something other than a file sits at the launcher's path under GRIM_HOME, so grim wrote nothing"
            }
            Self::GrimHomeShared => {
                "on Windows, GRIM_HOME is not a local path under your user profile, so another host could run this host's launcher"
            }
        }
    }

    /// [`Self::reason`] on the settings path, where the three `GRIM_HOME`
    /// causes protect the settings record rather than a launcher or table.
    /// Each ends with the fix; install, update, uninstall and status share it,
    /// so the tail names no one command.
    pub fn settings_reason(self) -> &'static str {
        // Exhaustive so a new `GRIM_HOME` cause cannot inherit hook wording.
        match self {
            Self::GrimHomeRelative => {
                "GRIM_HOME is a relative path, so the settings record would resolve inside the workspace; set it to \
                 an absolute path outside the workspace, then re-run the command"
            }
            Self::GrimHomeInWorkspace => {
                "GRIM_HOME resolves inside this workspace, which would make the settings record repo-resident; set \
                 it to an absolute path outside the workspace, then re-run the command"
            }
            Self::GrimHomeShared => {
                "on Windows, GRIM_HOME is not a local path under your user profile, so another host could change \
                 this host's settings records; point GRIM_HOME at a local path, then re-run the command"
            }
            Self::LauncherPath(_)
            | Self::LauncherPathUnquotable
            | Self::DispatchLocked
            | Self::DispatchTableFull
            | Self::SurfaceUserOwned
            | Self::SurfaceUnreadable
            | Self::PlatformUnsupported
            | Self::LauncherUnwritable
            | Self::LauncherPathOccupied => self.reason(),
        }
    }
}

impl std::fmt::Display for ArmRefusal {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(self.reason())
    }
}

// **No `From` conversions into `ArmRefusal`, deliberately.**
//
// Two existed and both were dead: every call site matches `DispatchError`
// explicitly (`converge_clients`) or constructs `ArmRefusal::LauncherPath`
// directly. The `DispatchError` one was worse than unused — its own doc said "an
// I/O failure is deliberately **not** convertible", and its body mapped
// `Io(_) => DispatchLocked`, so had anything ever reached it through `?` a
// failing disk would have been reported to the user as another install holding
// the lock. A refusal is a *policy* verdict and an I/O error is not one, so there
// is no conversion worth writing; keeping the match explicit is what makes that
// impossible to get wrong by reflex.

/// What one client's hook convergence did — the value `sync_config` logs and
/// `grim status` reads.
///
/// A refusal is a **variant, not an `Err`**: `Vendor::sync_config` returns
/// `io::Result<()>` and every caller logs an `Err` as a warning, which would
/// flatten four distinguishable policy refusals into one opaque I/O line and
/// leave `grim status` nothing structured to report. `Err` stays for genuine I/O.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum HookSync {
    /// No hook is recorded for this client at this scope, and nothing
    /// grim-owned was found to reap — the overwhelmingly common case, and it
    /// must cost no writes.
    NoHooks,
    /// The registrations and the dispatch entry already said exactly this.
    Unchanged,
    /// Armed: `n` dispatch entries and the client's registrations converged.
    Armed(usize),
    /// The last hook for this client at this scope went away; registrations and
    /// the root's dispatch entry were reaped.
    Disarmed,
    /// Refused to arm, with the cause (C-017). The primary command still
    /// succeeded; the exit code is unchanged.
    NotArmed(ArmRefusal),
    /// Convergence could not run, and the reap-only pass that strips grim's own
    /// registrations **failed too** (security review W1): a stale registration
    /// may still be live. Distinct from [`Self::NotArmed`], which after that
    /// pass is a true statement — this one is not, and must not read as it.
    DisarmFailed,
}

/// Emit `outcome` at the level C-017 requires — the one place the three vendors'
/// `sync_config` bodies share.
///
/// A refusal is a **warning naming the client and the cause**, not a `debug!`
/// line: C-017 exists because today's convergence failure is invisible at the
/// default `warn` filter, and a refusal logged at `debug` would be a silent
/// guardrail with extra steps. A [`HookSync::Disarmed`] warns for the same
/// reason. Every other outcome is ordinary bookkeeping and stays at `debug`,
/// because it fires for every client on every command.
///
/// Naming the *hook* as well as the client is WP-H's, and it needs the status
/// surface to do it — causes 1–3 are properties of `$GRIM_HOME`, not of any one
/// hook, so there is no hook to name from here.
pub fn log_sync(client: &str, outcome: &HookSync, grim: &Invocation) {
    match outcome {
        HookSync::NotArmed(ArmRefusal::SurfaceUserOwned) => {
            tracing::warn!(
                "hooks not armed for {client}: {}; move that file aside, then re-run {grim} install",
                ArmRefusal::SurfaceUserOwned.reason()
            );
        }
        // Warned by `converge_on`, which knows whether the whole host or one client is unsupported.
        HookSync::NotArmed(ArmRefusal::PlatformUnsupported) => {
            tracing::debug!("{client} hook sync: {outcome:?}");
        }
        HookSync::NotArmed(refusal) => {
            tracing::warn!("hooks not armed for {client}: {}", refusal.reason());
        }
        HookSync::DisarmFailed => {
            tracing::warn!(
                "hooks for {client} could not be disarmed: a registration grim wrote earlier may still fire; \
                 re-run {grim} install"
            );
        }
        // `uninstall` and a TUI delete converge too, and report nothing else
        // about hooks: a guardrail switched off must be visible (C-017).
        HookSync::Disarmed => tracing::warn!("hooks disarmed for {client}: grim's registrations were removed"),
        other => tracing::debug!("{client} hook sync: {other:?}"),
    }
}

/// The one hook-convergence entry point every mutating seam calls,
/// immediately after its `sync_config` loop (C-104).
///
/// `None` means no mutating boundary attached a policy: this invocation
/// neither arms, reaps, nor materializes hooks, so it returns `vec![]` and
/// touches nothing. It takes the policy rather than an `InstallTarget` because
/// `grim uninstall` and the TUI delete paths hold only a scope and must not
/// build a target just to carry one.
///
/// `only` is the closure of a run that writes no more than it names, empty for
/// a delete: the run writes the hooks it holds, and a standing one whose element
/// runs the retired shim. Every other hook keeps its registration and rows as they
/// read, losing them only where the policy or its own payload no longer arms it.
/// A hook that left `state` loses both either way. `None` converges every recorded hook.
pub fn converge_for(
    policy: Option<&HookPolicy>,
    state: &InstallState,
    workspace: &Path,
    scope: ConfigScope,
    roots: &AnchorRoots,
    only: Option<&BTreeSet<NodeKey>>,
) -> Vec<(ClientTarget, HookSync)> {
    match (policy, only) {
        (None, _) => Vec::new(),
        (Some(policy), None) => converge_clients(state, workspace, scope, roots, policy),
        (Some(policy), only) => converge_on(
            HOST_IS_WINDOWS,
            HOOKS_WINDOWS_VERIFIED,
            state,
            workspace,
            scope,
            roots,
            policy,
            only,
        ),
    }
}

/// Converge every hook-capable client's registration surface **and** the
/// dispatch table on `state`, for one command.
///
/// The command-level driver, called once per mutating command with the policy
/// that command resolved. Returns one outcome per client, already logged, so a
/// caller is a single statement.
///
/// # Why this exists, and why `sync_for_state` is not called from `Vendor::sync_config`
///
/// Two reasons, both structural, and the second is a **correction to
/// `sync_for_state`'s own documented step order** (recorded rather than quietly
/// fixed):
///
/// 1. **`sync_config(state, workspace, scope)` cannot see the policy.** The
///    feature flag and per-registry trust are config facts, and the desired-set
///    projection takes them as a predicate. Nothing about that seam can supply
///    one, which is why nothing armed for four waves.
/// 2. **The dispatch table is written ONCE per command, not once per client.**
///    [`super::hook_dispatch::converge_root`] replaces a root's `hooks` vector
///    **wholesale**, while [`desired_entries`] is **per vendor**. Calling the
///    first with the second's output, once per client, makes the last client's
///    write erase every earlier client's rows — so `sync_for_state`'s step 4
///    ("write the dispatch entry") belongs *here*, above the per-client loop,
///    with the **union** over every hook-capable client. The per-client `client`
///    field on each row (F-1) is what makes that union unambiguous; it is not by
///    itself sufficient.
///
/// # The step order inverted for P-1, and what that cost
///
/// The registration verdict has to be known **before** the union is built (see
/// the module doc), and [`Vendor::hook_registration`] takes the launcher, the
/// table and the root token — the three values step 4 used to derive *after* the
/// desired sets. So the order is now:
///
/// 1. refuse early ([`arming_refusal`]) — unchanged, and still ahead of every
///    write;
/// 2. resolve the launcher path, the table path and the root token;
/// 3. project each client's desired set and run [`register_desired`] over it;
/// 4. generate the launcher (only if something registered), then write the union
///    of the **registered** rows.
///
/// One write moved with it: [`super::hook_dispatch::root_token`] mints the
/// machine key on first use, and it now does so ahead of the launcher write
/// rather than after it. Nothing gained a write it did not already have — the
/// token was already derived unconditionally past `arming_refusal`, including on
/// a pure reap, which needs it to name the root it is emptying.
///
/// The alternative — computing the verdict twice, once with probe paths for the
/// filter and once with the real ones for the surface — was rejected: the
/// refusal order provably does not read those three values
/// ([`super::client_target`]'s `HOOK_CELL_PROBE_LAUNCHER` pins that), so the two
/// calls would agree *today*, and a contract that depends on two calls agreeing
/// is the shape P-1 already was.
///
/// # The client set is derived, never passed in
///
/// Every client with a hook surface **at this scope**, not the command's
/// `--client` selection and not the record's involved clients. Both of those
/// would be wrong in the same direction: a hook armed for claude and codex, on a
/// command that happens to touch only claude, would have codex's rows dropped
/// from the union and its registration left stranded. Convergence is a function
/// of `state` alone, so deriving the set makes every command idempotent and
/// self-healing regardless of what it was asked to do.
pub fn converge_clients(
    state: &InstallState,
    workspace: &Path,
    scope: ConfigScope,
    roots: &AnchorRoots,
    policy: &HookPolicy,
) -> Vec<(ClientTarget, HookSync)> {
    converge_on(
        HOST_IS_WINDOWS,
        HOOKS_WINDOWS_VERIFIED,
        state,
        workspace,
        scope,
        roots,
        policy,
        None,
    )
}

/// Whether this build runs on Windows.
const HOST_IS_WINDOWS: bool = cfg!(windows);

/// The clients whose hook command path has been observed to launch on Windows
/// (C-N14). A client joins only on a live run of its own CLI, not an emulated
/// launch: Copilot denies a failing `preToolUse`, so an unobserved admission can
/// block every tool call. Until then it keeps `platform-unsupported`. Unix has
/// no list.
const HOOKS_WINDOWS_VERIFIED: &[ClientTarget] = &[ClientTarget::Claude];

/// Whether `client` may arm on this build's host. The per-client half of
/// [`arming_refusal`], which answers for the whole scope, so `grim status`
/// does not report an unadmitted Windows client as armed.
pub fn client_arms_on_this_host(client: ClientTarget) -> bool {
    platform_allows(HOST_IS_WINDOWS, HOOKS_WINDOWS_VERIFIED, client)
}

/// Whether the launcher's path cannot be written into `client`'s command on this
/// host. The read-only twin of the check `converge_on` refuses on.
pub fn launcher_unquotable(client: ClientTarget, grim_home: &Path, scope: ConfigScope) -> bool {
    hook_command::check(
        client.vendor().hook_command_form(scope, HostOs::current()),
        &super::launcher::path(grim_home),
        HostOs::current(),
    )
    .is_err()
}

/// Whether `client` may arm on this host.
fn platform_allows(windows: bool, verified: &[ClientTarget], client: ClientTarget) -> bool {
    !windows || verified.contains(&client)
}

/// [`converge_for`] with the platform verdict passed in, so a Linux test can
/// drive the Windows branch.
#[expect(
    clippy::too_many_arguments,
    reason = "the platform verdict and a named run's closure join the five convergence coordinates"
)]
fn converge_on(
    windows: bool,
    verified: &[ClientTarget],
    state: &InstallState,
    workspace: &Path,
    scope: ConfigScope,
    roots: &AnchorRoots,
    policy: &HookPolicy,
    only: Option<&BTreeSet<NodeKey>>,
) -> Vec<(ClientTarget, HookSync)> {
    let clients = hook_clients(scope);
    if clients.is_empty() {
        return Vec::new();
    }
    let grim_home = roots.grim_home.as_path();
    let confine = link_confinement(workspace, scope);

    // The write-free fast path every install, update and uninstall takes: no hook
    // recorded, no registration owned, no dispatch entry for this root. Probing
    // this root's entry rather than the table file keeps another workspace's
    // hooks from dragging this one into a refusal warning or the table lock;
    // `a_root_entry_with_no_record_and_no_registration_is_reaped` owns the reap.
    let surfaces: Vec<(ClientTarget, Option<PathBuf>)> = clients
        .iter()
        .map(|c| (*c, c.vendor().hook_config_path(workspace, scope)))
        .collect();
    // Derived once and used for the probe below, the payload location every
    // client reads its manifest from and the dispatch-table key written in
    // step 4 — so none of them can disagree about which root is armed.
    let root = root_scope_for(workspace, scope);
    let anything_local = surfaces.iter().any(|(client, surface)| {
        has_hook_record(client.vendor(), state)
            || owns_anything(client.vendor(), grim_home, surface.as_deref(), confine)
    });
    if !anything_local && !root_in_table(grim_home, root) {
        return Vec::new();
    }

    // Step 1 — refuse early, once. Causes 1–3 and 7 are properties of the host,
    // `$GRIM_HOME` and the workspace, identical for every client, and a refusal must write
    // nothing at all: not the launcher, not the table, not a registration.
    //
    // "Nothing at all" means nothing *armable*: the reap-only pass below only
    // ever removes grim's own registrations, so after it the reported
    // `not-armed` is true rather than a claim about a registration that
    // survived (security review W1).
    // Only when no client at all may arm here: the platform check ranks ahead of the
    // `$GRIM_HOME` causes, whose remedies change nothing. A partial list is handled per
    // client in the loop below.
    let any_client_may_arm = surfaces.iter().any(|(c, _)| platform_allows(windows, verified, *c));
    if let Some(refusal) = arming_refusal_on(any_client_may_arm, grim_home, workspace, scope) {
        // One line for the platform, not one per client. Gated on the flag and a
        // recorded hook so a flag-off or hook-free run prints nothing new.
        if refusal == ArmRefusal::PlatformUnsupported
            && policy.feature_enabled()
            && state.iter_records().any(|r| r.kind == ArtifactKind::Hook)
        {
            tracing::warn!("hooks not armed: {}", refusal.reason());
        }
        return disarm_all(&surfaces, grim_home, confine, policy.invocation(), None, |_| {
            HookSync::NotArmed(refusal)
        });
    }

    // Step 3 — the desired set, per client, filtered structurally by the policy.
    // An ungated or untrusted hook simply is not in the set, so "off" and
    // "untrusted" reach the runtime as an absent entry rather than as a runtime
    // check the runtime is forbidden to make.
    let trust = |binding: &str, source: &LockedSource| policy.arms(binding, source);
    let launcher = super::launcher::path(grim_home);

    // The three paths a registration embeds, resolved BEFORE the desired sets —
    // because the registration verdict is what filters them (P-1). `dispatch_path`
    // and `launcher_path` are pure; `root_token` mints the machine key on first
    // use, so this is the one write that moved: it now happens ahead of the
    // launcher write rather than after it. Both were already unconditional past
    // `arming_refusal` — a pure reap derives the token too, because it has to
    // name the root it is emptying — so no path gained a write it did not have.
    // `arming_refusal` above still precedes every one of them, which is the
    // property that matters: a refusal writes nothing at all.
    // One guard for the whole pass (PD-8): the lock is not reentrant, so `ensure`
    // and both `converge_root` calls borrow it and nothing below may acquire again.
    // Taken ahead of `root_token`, whose first-use key mint is not atomic: two
    // unserialised installs on a fresh `$GRIM_HOME` can read a half-written key.
    // A held lock or an I/O failure lands here, before any launcher byte is written.
    let guard = match DispatchGuard::try_acquire(grim_home) {
        Ok(guard) => guard,
        Err(e) => return dispatch_failure(e, &surfaces, grim_home, confine, policy.invocation(), None),
    };
    let token = match super::hook_dispatch::root_token(grim_home, root) {
        Ok(token) => token,
        Err(e) => {
            tracing::warn!(error = %e, "hook root token could not be derived; nothing armed");
            return disarm_all(&surfaces, grim_home, confine, policy.invocation(), Some(&guard), reaped);
        }
    };
    let armed_paths = ArmedPaths {
        launcher: &launcher,
        token: &token,
        grim_home,
        root,
        host_os: HostOs::current(),
        scope,
    };
    // Read under the guard, so a named run compares against the rows the table
    // held when it took the lock. Quiet: `converge_root` reports a table it
    // cannot update.
    let standing: Vec<DispatchEntry> = match only {
        Some(_) => grimoire_hook_core::table::read_table_diagnosed(
            &super::hook_dispatch::dispatch_path(grim_home),
            &mut Vec::new(),
        )
        .0
        .roots
        .values()
        .filter(|entry| entry.root == root.display())
        .flat_map(|entry| entry.hooks.clone())
        .collect(),
        None => Vec::new(),
    };

    let mut per_client: Vec<ArmedClient> = Vec::new();
    let mut retired: Vec<(ClientTarget, Vec<String>)> = Vec::new();
    let mut outcomes: Vec<(ClientTarget, HookSync)> = Vec::new();
    for (client, surface) in surfaces.iter().cloned() {
        if !platform_allows(windows, verified, client) {
            // The all-clients case warned once above; a partial list names each client.
            if any_client_may_arm
                && policy.feature_enabled()
                && state.iter_records().any(|r| r.kind == ArtifactKind::Hook)
            {
                tracing::warn!(
                    "hooks not armed for {client}: {}",
                    ArmRefusal::PlatformUnsupported.reason()
                );
            }
            outcomes.extend(disarm_all(
                &[(client, surface)],
                grim_home,
                confine,
                policy.invocation(),
                Some(&guard),
                |_| HookSync::NotArmed(ArmRefusal::PlatformUnsupported),
            ));
            continue;
        }
        if hook_command::check(
            client.vendor().hook_command_form(scope, armed_paths.host_os),
            &launcher,
            armed_paths.host_os,
        )
        .is_err()
        {
            outcomes.extend(disarm_all(
                &[(client, surface)],
                grim_home,
                confine,
                policy.invocation(),
                Some(&guard),
                |_| HookSync::NotArmed(ArmRefusal::LauncherPathUnquotable),
            ));
            continue;
        }
        // A user-owned own-file surface is never registered on (security
        // review B1), so it gets no dispatch row either — the P-1 invariant
        // "a row exists iff the registration was written" holds for it too.
        let user_owned = surface
            .as_deref()
            .is_some_and(|surface| own_file_owner(client.vendor(), grim_home, surface) == SurfaceOwner::User);
        let (desired, desired_natives) = desired_all(client.vendor(), state, roots, root, &trust, policy.invocation());
        if user_owned {
            let outcome = if desired.is_empty() && desired_natives.is_empty() {
                HookSync::NoHooks
            } else {
                HookSync::NotArmed(ArmRefusal::SurfaceUserOwned)
            };
            log_sync(client.vendor().name(), &outcome, policy.invocation());
            outcomes.push((client, outcome));
        } else {
            let mut armed = register_desired(client, surface, &desired, &armed_paths);
            armed.natives = register_natives(client.vendor(), &desired_natives);
            if let Some(closure) = only {
                retired.push((client, armed.narrow(closure, &standing)));
            }
            per_client.push(armed);
        }
    }

    let union = union_of(&per_client);

    // Step 2 — the launcher, only when something is actually being armed. A pure
    // reap must not create the file it is about to orphan.
    if !union.is_empty() {
        if let Err(refusal) = super::launcher::ensure(grim_home, &guard) {
            tracing::warn!("hooks not armed: {}", refusal.reason());
            return disarm_all(&surfaces, grim_home, confine, policy.invocation(), Some(&guard), |_| {
                HookSync::NotArmed(refusal)
            });
        }
        // A named run or a delete keeps the shim: another workspace's registration
        // may still reach an old grim through it, and without it that one fails open.
        if only.is_none() {
            super::launcher::retire_legacy_shim(grim_home, &guard);
        }
    }

    // Step 4 — write the dispatch entry wholesale under the lock, once, with the
    // union. Deliberately BEFORE the registrations: a registration whose table
    // entry is missing degrades to no-match ⇒ exit 0, whereas a table entry with
    // no registration is inert. Both orders are safe; this one leaves no window
    // in which a client can invoke a launcher that finds nothing to do.
    let write = match converge_scope_roots(grim_home, &guard, &token, root, &per_client) {
        Ok(write) => write,
        Err(e) => return dispatch_failure(e, &surfaces, grim_home, confine, policy.invocation(), Some(&guard)),
    };

    // Steps 5 and 6 — converge each client's own surface, then the git-exclude
    // hygiene that is never a gate.
    let mut unregistered: Vec<ClientTarget> = Vec::new();
    let settings_use_file = settings_use_local_file(state);
    for armed in &per_client {
        let client = armed.client;
        // Read before the converge rewrites it: C-022 compares the strings.
        let codex_before = (client == ClientTarget::Codex)
            .then(|| {
                armed
                    .surface
                    .as_deref()
                    .and_then(|s| crate::store::read_regular_to_string(s).ok())
            })
            .flatten();
        let with_natives: Vec<_> = armed.registrations.iter().chain(&armed.natives).cloned().collect();
        let outcome = match sync_for_state(
            client.vendor(),
            workspace,
            scope,
            grim_home,
            armed.surface.as_deref(),
            &with_natives,
            &armed.every,
            write,
            settings_use_file,
            &guard,
        ) {
            Ok(outcome) => outcome,
            Err(e) if !armed.rows.is_empty() || !armed.natives.is_empty() => {
                // The client's own config could not be edited (unparseable,
                // unreadable), so nothing of grim's is in it. Named per hook,
                // and its rows leave the table below, so every report derived
                // from the table says not-armed rather than armed (C-017, I5).
                let mut hooks: Vec<&str> = armed.rows.iter().map(|row| row.artifact.as_str()).collect();
                hooks.sort_unstable();
                hooks.dedup();
                tracing::warn!(
                    "hook '{}' not armed for {}: {} ({e}); fix or move that file, then re-run {} install",
                    hooks.join("', '"),
                    client.vendor().name(),
                    ArmRefusal::SurfaceUnreadable.reason(),
                    policy.invocation(),
                );
                unregistered.push(client);
                outcomes.push((client, HookSync::NotArmed(ArmRefusal::SurfaceUnreadable)));
                continue;
            }
            Err(e) => {
                tracing::warn!(client = client.vendor().name(), error = %e, "hook registration sync failed");
                HookSync::NoHooks
            }
        };
        if matches!(outcome, HookSync::Armed(_))
            && let Some(before) = &codex_before
        {
            warn_codex_retrust(&retrusted_gatekeepers(armed, before));
        }
        if matches!(outcome, HookSync::Armed(_))
            && let Some((_, hooks)) = retired.iter().find(|(c, hooks)| *c == client && !hooks.is_empty())
        {
            // A named update, an uninstall and a TUI delete all print this, so it
            // names no closure.
            tracing::warn!(
                "rewrote the {} registration of hook '{}' too: it ran an older grim's launcher script, which this \
                 grim no longer ships; nothing to do",
                client.vendor().name(),
                hooks.join("', '"),
            );
        }
        log_sync(client.vendor().name(), &outcome, policy.invocation());
        outcomes.push((client, outcome));
    }
    // Step 4 again, minus the rows this run wrote for clients whose registration
    // never landed: the table is the arming authority every report reads, so it
    // must not keep a row for a client nothing will ever invoke it from.
    if !unregistered.is_empty() {
        for armed in per_client
            .iter_mut()
            .filter(|armed| unregistered.contains(&armed.client))
        {
            armed.rows.clear();
            armed.row_roots.clear();
        }
        if let Err(e) = converge_scope_roots(grim_home, &guard, &token, root, &per_client) {
            tracing::warn!(error = %e, "dispatch table could not drop the unregistered clients' rows");
        }
    }
    // User-owned surfaces were answered inside the projection loop; restore the
    // `hook_clients` order every caller and test reads.
    outcomes.sort_by_key(|(client, _)| clients.iter().position(|c| c == client));
    outcomes
}

/// C-022: the gatekeeper rows of `armed` whose registration string is absent from
/// the Codex hook file as it stood before this converge. Codex keys its stored
/// approval on that string, so each of these is untrusted until the user approves
/// it again in `/hooks`. A first install has no file to read and never reaches here, and an
/// unchanged converge finds every string present and returns nothing.
fn retrusted_gatekeepers(armed: &ArmedClient, before: &str) -> Vec<String> {
    armed
        .rows
        .iter()
        .zip(&armed.registrations)
        .filter(|(row, _)| row.tier == crate::oci::hook::HookTier::Gatekeeper)
        .filter(|(_, registration)| match &registration.command {
            crate::oci::hook::HookCommand::Shell(command) => {
                serde_json::to_string(command).is_ok_and(|encoded| !before.contains(&encoded))
            }
            crate::oci::hook::HookCommand::Argv(_) | crate::oci::hook::HookCommand::Native(_) => false,
        })
        .map(|(row, _)| format!("{}/{}", row.artifact, row.id))
        .collect()
}

fn warn_codex_retrust(rows: &[String]) {
    if !rows.is_empty() {
        tracing::warn!(
            "codex no longer trusts the hook command grim registered for {}; approve it again in codex's /hooks \
             screen or it is skipped silently",
            rows.join(", ")
        );
    }
}

/// The reap-only pass for a dispatch-table failure, with the outcome each cause reports.
fn dispatch_failure(
    error: DispatchError,
    surfaces: &[(ClientTarget, Option<PathBuf>)],
    grim_home: &Path,
    confine: Option<&Path>,
    grim: &Invocation,
    held: Option<&DispatchGuard>,
) -> Vec<(ClientTarget, HookSync)> {
    match error {
        // Cause 4. Reported rather than written over — the loser of a race
        // must not believe it armed. The table stays as the winner leaves
        // it; this client's own registrations are stripped, so a disarm
        // that lost the race does not leave them firing (W1).
        DispatchError::Locked => disarm_all(surfaces, grim_home, confine, grim, held, |_| {
            HookSync::NotArmed(ArmRefusal::DispatchLocked)
        }),
        // Issue #93. Nothing written: every other root keeps arming off the
        // previous table, and this root reports not-armed with the remedy.
        DispatchError::TableFull { size } => {
            tracing::debug!(size, "dispatch table write refused at the size cap");
            disarm_all(surfaces, grim_home, confine, grim, held, |_| {
                HookSync::NotArmed(ArmRefusal::DispatchTableFull)
            })
        }
        e @ DispatchError::Io(_) => {
            tracing::warn!(error = %e, "dispatch table write failed; nothing armed");
            disarm_all(surfaces, grim_home, confine, grim, held, reaped)
        }
    }
}

/// The reap-only pass every early return of [`converge_clients`] runs
/// (security review W1): strip grim's own registrations from every surface,
/// then report `on_success` — or [`HookSync::DisarmFailed`] plus a warning
/// where the strip itself failed.
///
/// Always safe to run: it removes only marked elements and grim-owned files,
/// exactly what an empty desired set would. Without it an early return — a lost
/// dispatch lock, a `$GRIM_HOME` that changed shape — left the old
/// registrations live while the report said "not armed".
fn disarm_all(
    surfaces: &[(ClientTarget, Option<PathBuf>)],
    grim_home: &Path,
    confine: Option<&Path>,
    grim: &Invocation,
    held: Option<&DispatchGuard>,
    on_success: impl Fn(SurfaceWrite) -> HookSync,
) -> Vec<(ClientTarget, HookSync)> {
    // The native record changes only under the dispatch lock; a lost race strips the
    // elements and leaves the record, which the winner's next converge settles.
    let own = if held.is_none() {
        DispatchGuard::try_acquire(grim_home).ok()
    } else {
        None
    };
    let guard = held.or(own.as_ref());
    surfaces
        .iter()
        .map(|(client, surface)| {
            let vendor = client.vendor();
            let stripped = match surface.as_deref() {
                None => Ok(SurfaceWrite::Unchanged),
                Some(surface) => match vendor.hook_surface() {
                    Some(HookSurface::OwnFile) => converge_own_file(vendor, grim_home, surface, &[]),
                    Some(HookSurface::SpliceConfig) => {
                        converge_splice(vendor, surface, &[], confine).and_then(|write| {
                            let natives =
                                super::native_elements::converge(vendor, grim_home, surface, &[], confine, guard)?;
                            Ok(if natives { SurfaceWrite::Changed } else { write })
                        })
                    }
                    Some(HookSurface::CodegenModule) | None => Ok(SurfaceWrite::Unchanged),
                },
            };
            let outcome = match stripped {
                Ok(write) => on_success(write),
                Err(e) => {
                    tracing::warn!(client = vendor.name(), error = %e, "stale hook registrations could not be removed");
                    HookSync::DisarmFailed
                }
            };
            log_sync(vendor.name(), &outcome, grim);
            (*client, outcome)
        })
        .collect()
}

/// The success outcome of a [`disarm_all`] after an I/O failure rather than a
/// policy refusal: `Disarmed` when something grim-owned went away, else
/// `NoHooks`.
fn reaped(write: SurfaceWrite) -> HookSync {
    match write {
        SurfaceWrite::Changed => HookSync::Disarmed,
        SurfaceWrite::Unchanged => HookSync::NoHooks,
    }
}

/// Every client with a hook surface at `scope`, in [`ClientTarget::ALL`] order.
///
/// The capability half comes from [`Vendor::declines_hooks_everywhere`] — the
/// one definition of "does this client host hooks at all", shared with
/// `installer::client_supports_kind`'s `Hook` arm and `path_anchor`'s
/// `is_declined_global_pair` — and the scope half from `kind_surface`. Neither
/// is `kind_support`, which defaults to `Native` for every vendor and so answers
/// `true` for the 9 clients with no hook mechanism at all (D-1's failure mode).
///
/// This function cannot call `client_supports_kind` directly: it takes no
/// workspace, and `hook_registrar` does not otherwise depend on `installer`, so
/// the call would buy agreement with a mutual module dependency. Sharing the
/// capability predicate buys the same agreement for nothing.
fn hook_clients(scope: ConfigScope) -> Vec<ClientTarget> {
    ClientTarget::ALL
        .into_iter()
        .filter(|c| !c.vendor().declines_hooks_everywhere() && c.vendor().kind_surface(ArtifactKind::Hook, scope))
        .collect()
}

/// The union of every client's **registered** rows, deterministically ordered.
///
/// # ⛔ The input is [`ArmedClient::rows`], never a desired set (P-1)
///
/// This function used to take the desired sets and never learned which of them
/// [`Vendor::hook_registration`] went on to decline, so a declined hook still
/// got a row — and the runtime selects rows by `(root, client, event)`, a key
/// with no decline dimension. The decline therefore held only while no *sibling*
/// entry registered at the same `(client, event)`: one artifact declaring two
/// entries put the declined payload back on the hot path.
///
/// [`register_desired`] now runs the verdict **once** and feeds both consumers
/// from it — this union and the client's own surface — so the table and the
/// registration cannot disagree about what is armed. The row's presence *is* the
/// registration: a client the registration was declined for contributes no row,
/// which is what makes `run.rs`'s selection key sufficient.
///
/// Sorted on `(artifact, id, event, client)` so a re-write with no change is
/// byte-identical and `converge_root` can answer `Unchanged` — Principle 9's
/// self-heal obligation. `client` is the last key, and it has to be *a* key:
/// without it two clients' rows for one hook compare equal on the first three
/// and the sort is unstable across runs. The rows a named run carries join the
/// same sort, so carrying a table unchanged rewrites nothing.
fn union_of(per_client: &[ArmedClient]) -> Vec<DispatchEntry> {
    let mut union: Vec<DispatchEntry> = per_client
        .iter()
        .flat_map(|armed| armed.rows.iter().chain(&armed.carried).cloned())
        .collect();
    sort_rows(&mut union);
    union
}

fn sort_rows(rows: &mut [DispatchEntry]) {
    rows.sort_by(|a, b| {
        (&a.artifact, &a.id, a.event.as_str(), &a.client).cmp(&(&b.artifact, &b.id, b.event.as_str(), &b.client))
    });
}

/// Write this scope's dispatch roots wholesale: the base root, one partition root
/// per distinct passthrough map, and the removal of any partition root of the
/// scope that no current hook produces.
fn converge_scope_roots(
    grim_home: &Path,
    guard: &DispatchGuard,
    base: &RootToken,
    root: RootScope<'_>,
    per_client: &[ArmedClient],
) -> Result<DispatchWrite, DispatchError> {
    let mut by_root: BTreeMap<RootToken, Vec<DispatchEntry>> = BTreeMap::new();
    by_root.entry(base.clone()).or_default();
    for armed in per_client {
        let pairs = armed
            .rows
            .iter()
            .zip(&armed.row_roots)
            .chain(armed.carried.iter().zip(&armed.carried_roots));
        for (row, token) in pairs {
            by_root.entry(token.clone()).or_default().push(row.clone());
        }
    }
    let (table, _) = grimoire_hook_core::table::read_table_diagnosed(
        &super::hook_dispatch::dispatch_path(grim_home),
        &mut Vec::new(),
    );
    let display = root.display();
    for (token, entry) in &table.roots {
        if entry.root == display {
            by_root.entry(token.clone()).or_default();
        }
    }
    let mut outcome = DispatchWrite::Unchanged;
    for (token, mut rows) in by_root {
        sort_rows(&mut rows);
        let write = super::hook_dispatch::converge_root(grim_home, guard, &token, root, &rows)?;
        outcome = match (outcome, write) {
            (DispatchWrite::Written, _) | (_, DispatchWrite::Written) => DispatchWrite::Written,
            (DispatchWrite::Removed, _) | (_, DispatchWrite::Removed) => DispatchWrite::Removed,
            _ => DispatchWrite::Unchanged,
        };
    }
    Ok(outcome)
}

/// What every registration embeds, resolved once per command: the launcher
/// path, the root token and the host the command string is rendered for.
struct ArmedPaths<'a> {
    launcher: &'a Path,
    token: &'a RootToken,
    /// Where the machine key lives, for a partition root's token.
    grim_home: &'a Path,
    root: RootScope<'a>,
    host_os: HostOs,
    scope: ConfigScope,
}

/// One hook the desired set wants armed: the dispatch row **and** the manifest
/// entry it was projected from.
///
/// Both halves are needed and neither substitutes for the other. The row goes in
/// the dispatch table; the manifest entry goes to
/// [`Vendor::hook_registration`], the single assembly site, which takes a
/// [`HookEntry`]. Carrying the pair from one read of one `hook.toml` is what
/// keeps the table and the registration derived from the same bytes — re-reading
/// the manifest for the second half would admit a window in which the two
/// disagree.
#[derive(Debug, Clone)]
struct DesiredHook {
    /// The dispatch-table row.
    entry: DispatchEntry,
    /// The manifest entry, for the registration assembly site.
    manifest: HookEntry,
    /// The event this client fires the hook on, which `HookRegistration` keeps
    /// only in the client's own spelling.
    event: grimoire_hook_core::table::DispatchEvent,
}

/// One client's set **after** the registration verdict: what its surface will
/// carry, and the dispatch rows those registrations authorize.
///
/// `registrations` and `rows` are parallel by construction — [`register_desired`]
/// pushes to both or to neither — and that is the whole invariant P-1 was the
/// absence of. A declined hook is in neither, so it is neither registered nor
/// dispatchable, and in neither of the fields a named run reads.
struct ArmedClient {
    client: ClientTarget,
    /// Where this client's registrations live, or `None` when it hosts none at
    /// this scope.
    surface: Option<PathBuf>,
    /// What [`Vendor::hook_registration`] accepted for the hooks this run writes.
    registrations: Vec<crate::oci::hook::HookRegistration>,
    /// The dispatch rows of exactly those accepted registrations.
    rows: Vec<DispatchEntry>,
    /// The root each of `rows` belongs to: the base root, or a partition root for a
    /// hook that carries registration fields. Parallel to `rows`.
    row_roots: Vec<RootToken>,
    /// Everything accepted, in desired order. On a named run it also holds the
    /// hooks outside the closure: the order and timeouts a surface must keep.
    every: Vec<crate::oci::hook::HookRegistration>,
    /// The rows a named run keeps for accepted hooks outside its closure.
    carried: Vec<DispatchEntry>,
    /// Parallel to `carried`, as `row_roots` is to `rows`.
    carried_roots: Vec<RootToken>,
    /// Native handler registrations: no dispatch row, written beside the launcher elements.
    natives: Vec<crate::oci::hook::HookRegistration>,
}

impl ArmedClient {
    /// Scope this client's set to a named run's `closure`. A hook outside it
    /// keeps a row only where `standing` holds one, so a row removed by hand
    /// stays removed, and that row comes from the payload the verdict just read,
    /// so a stale gatekeeper row does not outlive the run. Such a hook keeps its
    /// registration as it reads, unless that still runs the retired shim, which
    /// this grim does not serve: then it is written as a whole converge writes it.
    ///
    /// Returns the hooks rewritten for that reason, each once.
    fn narrow(&mut self, closure: &BTreeSet<NodeKey>, standing: &[DispatchEntry]) -> Vec<String> {
        let text = self
            .surface
            .as_deref()
            .and_then(|s| crate::store::read_regular_to_string(s).ok());
        let vendor = self.client.vendor();
        let rows = std::mem::take(&mut self.rows);
        let roots = std::mem::take(&mut self.row_roots);
        let registrations = std::mem::take(&mut self.registrations);
        let stands = |row: &DispatchEntry| {
            standing.iter().any(|stood| {
                stood.client == row.client
                    && stood.artifact == row.artifact
                    && stood.id == row.id
                    && stood.event == row.event
            })
        };
        let mut retired: Vec<String> = Vec::new();
        for ((row, registration), root) in rows.into_iter().zip(registrations).zip(roots) {
            let named = closure.contains(&(ArtifactKind::Hook, row.artifact.clone()));
            if named || (stands(&row) && runs_retired_shim(vendor, text.as_deref(), &registration)) {
                if !named && !retired.contains(&row.artifact) {
                    retired.push(row.artifact.clone());
                }
                self.rows.push(row);
                self.row_roots.push(root);
                self.registrations.push(registration);
            } else if stands(&row) {
                self.carried.push(row);
                self.carried_roots.push(root);
            }
        }
        retired
    }
}

/// Whether the element `text` carries for `registration` runs the retired `sh`
/// shim. A spliced element is read at its event and matcher; an own file is
/// rendered whole by one grim, so one entry naming the shim means all do.
fn runs_retired_shim(
    vendor: &dyn Vendor,
    text: Option<&str>,
    registration: &crate::oci::hook::HookRegistration,
) -> bool {
    let Some(text) = text else {
        return false;
    };
    match vendor.hook_surface() {
        Some(HookSurface::SpliceConfig) => vendor.hook_spliced_handler(registration).is_some_and(|handler| {
            spliced_elements(text, &handler)
                .iter()
                .any(|element| super::launcher::runs_legacy_shim(&element.to_string()))
        }),
        Some(HookSurface::OwnFile) => super::launcher::runs_legacy_shim(text),
        Some(HookSurface::CodegenModule) | None => false,
    }
}

/// Run the registration verdict over one client's desired set, keeping only
/// what registered.
///
/// **The single call to [`Vendor::hook_registration`] on the convergence path,
/// with two consumers** (P-1). A decline is warn-and-skip, never a failure: a
/// client that cannot host this hook at this event, cannot honour its tier, or
/// cannot express its matcher losslessly is a reported outcome rather than a
/// broken command. What changed is that the skip is now *total* — the entry
/// reaches neither the client's config nor the dispatch table, so no sibling
/// entry registering at the same `(client, event)` can put it back on the
/// runtime's selection key.
///
/// # ⛔ The verdict is read here and nowhere else
///
/// Do not re-derive it. A second spelling of the refusal order
/// (surface → surface shape → event → tier → matcher) is exactly
/// the drift that produced P-1: `run::client_admits`' doc claimed a property the
/// table could not carry, because the table was built from a set the verdict had
/// never touched.
fn register_desired(
    client: ClientTarget,
    surface: Option<PathBuf>,
    desired: &[DesiredHook],
    armed: &ArmedPaths<'_>,
) -> ArmedClient {
    let vendor = client.vendor();
    let mut accepted: Vec<(crate::oci::hook::HookRegistration, DispatchEntry, RootToken)> =
        Vec::with_capacity(desired.len());
    for hook in desired {
        // A hook with no passthrough fields for this client stays on the base
        // root; one with fields gets the partition root of its map.
        let fields = hook.manifest.passthrough(vendor.name());
        let token = if fields.is_empty() {
            armed.token.clone()
        } else {
            match super::hook_dispatch::partition_token(armed.grim_home, armed.root, &fields) {
                Ok(token) => token,
                Err(e) => {
                    tracing::warn!(
                        "hook '{}/{}' not registered for {}: its registration root could not be derived ({e})",
                        hook.entry.artifact,
                        hook.entry.id,
                        vendor.name(),
                    );
                    continue;
                }
            }
        };
        match vendor.hook_registration(
            &hook.manifest,
            hook.event.clone(),
            armed.launcher,
            &token,
            armed.host_os,
            armed.scope,
        ) {
            Ok(registration) => accepted.push((registration, hook.entry.clone(), token)),
            Err(decline) => tracing::warn!(
                "hook '{}/{}' not registered for {}: {}; it gets no dispatch entry there either, so nothing runs \
                 for that client",
                hook.entry.artifact,
                hook.entry.id,
                vendor.name(),
                decline.reason()
            ),
        }
    }
    // Every partition or native-event element is written after every base one,
    // so a base element's position (Codex keys its trust on it) never shifts
    // when one comes or goes. The sort is stable.
    accepted.sort_by_key(|(_, row, token)| token != armed.token || row.event.canonical().is_none());
    let mut registrations = Vec::with_capacity(accepted.len());
    let mut rows = Vec::with_capacity(accepted.len());
    let mut row_roots = Vec::with_capacity(accepted.len());
    for (registration, row, token) in accepted {
        registrations.push(registration);
        rows.push(row);
        row_roots.push(token);
    }
    ArmedClient {
        client,
        surface,
        every: registrations.clone(),
        carried: Vec::new(),
        carried_roots: Vec::new(),
        natives: Vec::new(),
        registrations,
        rows,
        row_roots,
    }
}

/// The accepted native registrations of `desired`; a decline warns and the
/// entry gets no element.
fn register_natives(vendor: &dyn Vendor, desired: &[DesiredNative]) -> Vec<crate::oci::hook::HookRegistration> {
    desired
        .iter()
        .filter_map(
            |hook| match vendor.native_hook_registration(&hook.manifest, hook.event.clone()) {
                Ok(registration) => Some(registration),
                Err(decline) => {
                    tracing::warn!(
                        "hook '{}/{}' not registered for {}: {}",
                        hook.artifact,
                        hook.id,
                        vendor.name(),
                        decline.reason()
                    );
                    None
                }
            },
        )
        .collect()
}

/// Converge one client's own hook surface on `registrations`.
///
/// Steps 5 and 6 of the contract; steps 1–4 belong to
/// [`converge_clients`], which performs them once for the whole command (see
/// its doc for why step 4 could not stay here).
///
/// **The assembly moved out** (P-1). This function used to call
/// [`Vendor::hook_registration`] itself, which is why the dispatch table — built
/// one step earlier, from the unfiltered desired set — never learned what it
/// declined. [`register_desired`] now runs the verdict once, above the table
/// write, and this function is handed the result: it writes exactly the
/// registrations that also have a dispatch row, and nothing else.
///
/// Two surfaces, two ownership models:
///
/// - [`HookSurface::SpliceConfig`] — grim splices one marked handler element per
///   registration into a config the *user* owns, then **enumerates and reaps
///   `owned − desired`**. Without that explicit reap the registration stays
///   armed forever in a file grim does not own (D-1).
/// - [`HookSurface::OwnFile`] — grim owns the whole file: the desired set is
///   rendered wholesale, and an empty set removes the file.
///
/// `registrations` is what this run writes and `every` all that was accepted.
/// They differ only on a named run, where a hook outside the closure gets no
/// element it lacks and keeps the one it has.
///
/// # Errors
///
/// A genuine I/O failure reading or writing the client's config. A policy
/// refusal is not an error — it is [`HookSync::NotArmed`], and it is decided by
/// the caller.
#[expect(
    clippy::too_many_arguments,
    reason = "a named run's accepted set joins the seven surface coordinates, and settings_use_file is one \
              fact from the caller's state; a struct for one call site adds nothing"
)]
fn sync_for_state(
    vendor: &dyn Vendor,
    workspace: &Path,
    scope: ConfigScope,
    grim_home: &Path,
    surface: Option<&Path>,
    registrations: &[crate::oci::hook::HookRegistration],
    every: &[crate::oci::hook::HookRegistration],
    table_write: DispatchWrite,
    settings_use_file: bool,
    guard: &DispatchGuard,
) -> io::Result<HookSync> {
    // `None` ⇒ this client has no hook surface at this scope, so there is
    // nothing to write and nothing to own (codex and copilot at project scope).
    let Some(surface) = surface else {
        return Ok(HookSync::NoHooks);
    };

    // Native handlers ride in `registrations` and never merge into a launcher
    // element: each is its own element beside it.
    let is_native =
        |r: &crate::oci::hook::HookRegistration| matches!(r.command, crate::oci::hook::HookCommand::Native(_));
    let natives: Vec<_> = registrations.iter().filter(|r| is_native(r)).cloned().collect();
    let registrations: Vec<_> = registrations.iter().filter(|r| !is_native(r)).cloned().collect();
    let registrations = registrations.as_slice();

    // Merged over everything accepted: an element this run shares with a hook
    // outside its closure has to cover that hook's timeout too.
    let every = &one_per_matcher(every);
    let writes =
        |merged: &crate::oci::hook::HookRegistration| registrations.iter().any(|own| same_element(own, merged));
    let surface_write = match vendor.hook_surface() {
        // Rendered whole, so what stays has to be in the document, in desired
        // order: Codex keys its stored trust on an entry's position.
        Some(HookSurface::OwnFile) => {
            let text = crate::store::read_regular_to_string(surface).ok();
            let kept: Vec<_> = every
                .iter()
                .filter(|m| writes(m) || element_on(vendor, text.as_deref(), m))
                .cloned()
                .collect();
            let mut kept = kept;
            kept.extend(natives.iter().cloned());
            converge_own_file(vendor, grim_home, surface, &kept)?
        }
        Some(HookSurface::SpliceConfig) => {
            let (written, held): (Vec<_>, Vec<_>) = every.iter().cloned().partition(writes);
            let confine = link_confinement(workspace, scope);
            let commands = converge_splice_holding(vendor, surface, &written, &held, confine)?;
            let native = super::native_elements::converge(vendor, grim_home, surface, &natives, confine, Some(guard))?;
            if native { SurfaceWrite::Changed } else { commands }
        }
        // `CodegenModule` ships no template in v1 and `None` has no surface at
        // all. A decline plus a warning, never a panic (I3).
        Some(HookSurface::CodegenModule) | None => {
            tracing::warn!("{} hook surface shape is not implemented", vendor.name());
            SurfaceWrite::Unchanged
        }
    };

    // Step 6 — best-effort git-exclude hygiene, and it is NEVER a gate. A git
    // ignore rule governs `git add` and `git status`, not reads, so this stops
    // the *user* publishing their own arming; T3 is held by the absolute
    // launcher path, the ownership marker and digest-pinned approval.
    let project_splice = scope == ConfigScope::Project && vendor.hook_surface() == Some(HookSurface::SpliceConfig);
    // The rule names the file as git sees it: the surface relative to the workspace.
    let local_file = surface
        .strip_prefix(workspace)
        .ok()
        .and_then(Path::to_str)
        .map(|p| p.replace('\\', "/"));
    // Settings share Claude's file and its rule, so losing the last hook drops
    // the rule only when no settings piece is left in the file either.
    let settings_hold_rule = settings_use_file && local_file.as_deref() == Some(CLAUDE_LOCAL_SETTINGS);
    let nothing_wanted = every.is_empty() && natives.is_empty();
    if let Some(local_file) = local_file.as_deref().filter(|_| project_splice)
        && (!nothing_wanted || !settings_hold_rule)
    {
        let outcome = if nothing_wanted {
            drop_settings_local_exclude(workspace, local_file)
        } else {
            ensure_settings_local_excluded(workspace, local_file)
        };
        match outcome {
            ExcludeOutcome::Added
            | ExcludeOutcome::AlreadyPresent
            | ExcludeOutcome::Removed
            | ExcludeOutcome::Absent
            | ExcludeOutcome::Shared => {
                tracing::debug!("{} {GIT_EXCLUDE_RELATIVE} hygiene: {outcome:?}", vendor.name());
            }
            // The one outcome worth surfacing: an ignore rule is inert against a
            // tracked file, so the user's own arming *will* show up in
            // `git status`. Arms anyway.
            ExcludeOutcome::AlreadyTracked => tracing::warn!(
                "{local_file} is tracked in this repository, so no {GIT_EXCLUDE_RELATIVE} rule can hide \
                 grim's hook registration from `git status`"
            ),
            ExcludeOutcome::NotAGitWorktree | ExcludeOutcome::Unwritable => {
                tracing::debug!("{GIT_EXCLUDE_RELATIVE} not updated ({outcome:?}); arming anyway");
            }
        }
    }

    Ok(match (nothing_wanted, surface_write, table_write) {
        // Nothing wanted and nothing was owned: a genuine no-op.
        (true, SurfaceWrite::Unchanged, _) => HookSync::NoHooks,
        // Nothing wanted and something went away.
        (true, SurfaceWrite::Changed, _) => HookSync::Disarmed,
        // Something wanted, and neither the registration nor the table moved.
        (false, SurfaceWrite::Unchanged, DispatchWrite::Unchanged) => HookSync::Unchanged,
        (false, _, _) => HookSync::Armed(every.len() + natives.len()),
    })
}

/// Whether converging a client's surface changed any bytes.
///
/// Narrower than [`DispatchWrite`] on purpose: the registrar only needs to tell
/// "this client moved" from "it already said this", and a third variant would
/// have to be mapped onto a [`HookSync`] that has no room for it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum SurfaceWrite {
    /// The surface already said exactly this — no bytes written.
    Unchanged,
    /// Written, rewritten, or removed.
    Changed,
}

/// Converge a [`HookSurface::OwnFile`] client: render `registrations` wholesale,
/// or remove the file when there are none — **only a file grim wrote**.
///
/// Ownership is the SHA-256 of the bytes grim last wrote, recorded under
/// `$GRIM_HOME/hooks/owned_files/` (security review B1). The path alone is not
/// ownership: `~/.codex/hooks.json` may be the user's own configuration, and
/// treating its existence as grim's deleted it on the next flag-off converge
/// and overwrote it on the next armed one. A [`SurfaceOwner::User`] file is
/// left byte-for-byte alone here whatever `registrations` says; the caller
/// reports it as [`ArmRefusal::SurfaceUserOwned`].
///
/// No marker goes in the file — codex's top level is `deny_unknown_fields` —
/// which is why the record lives beside the table rather than in the file.
///
/// # Errors
///
/// Any I/O failure creating the parent directory, writing the file or its
/// ownership record, or removing either. A file that is already absent is not a
/// failure.
fn converge_own_file(
    vendor: &dyn Vendor,
    grim_home: &Path,
    surface: &Path,
    registrations: &[crate::oci::hook::HookRegistration],
) -> io::Result<SurfaceWrite> {
    let owner = own_file_owner(vendor, grim_home, surface);
    if owner == SurfaceOwner::User {
        return Ok(SurfaceWrite::Unchanged);
    }
    let record = super::hook_dispatch::owned_file_record_path(grim_home, surface);
    if registrations.is_empty() {
        if owner == SurfaceOwner::Absent {
            return Ok(SurfaceWrite::Unchanged);
        }
        std::fs::remove_file(surface).or_else(tolerate_not_found)?;
        std::fs::remove_file(&record).or_else(tolerate_not_found)?;
        return Ok(SurfaceWrite::Changed);
    }
    let Some(document) = vendor.hook_file_document(registrations) else {
        // An `OwnFile` vendor that renders no document is a programming error,
        // not a user-visible state; refuse rather than write an empty file over
        // a working registration.
        return Err(io::Error::other(format!(
            "{} declares an own-file hook surface but rendered no document",
            vendor.name()
        )));
    };
    let mut bytes = serde_json::to_vec_pretty(&document).map_err(io::Error::other)?;
    bytes.push(b'\n');
    // Byte-identical rewrites are skipped so re-materialization leaves `status`
    // not-modified (Principle 9's self-heal obligation). Only reachable for a
    // grim-owned file, so the existing bytes already match the record.
    if owner == SurfaceOwner::Grim && crate::store::read_regular(surface).is_ok_and(|existing| existing == bytes) {
        return Ok(SurfaceWrite::Unchanged);
    }
    if let Some(parent) = surface.parent() {
        std::fs::create_dir_all(parent)?;
    }
    atomic_write(surface, &bytes)?;
    super::hook_dispatch::ensure_owned_files_dir(grim_home)?;
    atomic_write(&record, sha256_hex(&bytes).as_bytes())?;
    Ok(SurfaceWrite::Changed)
}

/// Collapse registrations sharing `(event, matcher, command)` into one — the
/// ADR's "exactly one dispatcher registration per `(client, event, scope,
/// matcher)`". The command names only the client and event, and one dispatcher
/// invocation already runs every row matching the tool, so a second identical
/// registration would run each of those hooks twice (Codex and Copilot union
/// every entry). The merged backstop timeout is the loosest of the group; the
/// dispatcher's `invocation_budget` mirrors this grouping and must stay in step.
// ponytail: O(n²) over one client's registrations; n is the hook count.
fn one_per_matcher(registrations: &[crate::oci::hook::HookRegistration]) -> Vec<crate::oci::hook::HookRegistration> {
    // Unset is the client default, at least DEFAULT_TIMEOUT_SECS on every v1
    // client. Ranked as zero, a 1s observer would set the group's client
    // timeout below the 30s the dispatcher budgets its gatekeeper, and the
    // client would kill grim mid-verdict (Copilot then denies the tool call).
    let effective = |timeout: Option<u64>| timeout.unwrap_or(crate::oci::hook::DEFAULT_TIMEOUT_SECS);
    let mut merged: Vec<crate::oci::hook::HookRegistration> = Vec::with_capacity(registrations.len());
    for registration in registrations {
        match merged.iter_mut().find(|m| same_element(m, registration)) {
            Some(existing) => {
                if effective(registration.timeout) > effective(existing.timeout) {
                    existing.timeout = registration.timeout;
                }
            }
            None => merged.push(registration.clone()),
        }
    }
    merged
}

/// Whether two registrations land on one surface element.
fn same_element(a: &crate::oci::hook::HookRegistration, b: &crate::oci::hook::HookRegistration) -> bool {
    a.event == b.event && a.matcher == b.matcher && a.command == b.command && a.fields == b.fields
}

/// `Ok(())` for a `NotFound` removal — the target is already gone, which is
/// what the removal wanted.
pub(super) fn tolerate_not_found(e: io::Error) -> io::Result<()> {
    if e.kind() == io::ErrorKind::NotFound {
        Ok(())
    } else {
        Err(e)
    }
}

/// Who owns an own-file hook surface.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum SurfaceOwner {
    /// Nothing at the path: grim may create it.
    Absent,
    /// A regular file whose bytes hash to the digest grim recorded when it last
    /// wrote there.
    Grim,
    /// Anything else — no record, a digest mismatch (grim's file edited by
    /// hand), a symlink, a directory, or a path that cannot be inspected.
    /// Grim never writes a symlink, so one at this path is never grim's.
    User,
}

/// [`SurfaceOwner`] for `surface`, or [`SurfaceOwner::Absent`] for a vendor
/// whose surface is not [`HookSurface::OwnFile`] — ownership of a splice
/// surface is the element marker, never the file.
fn own_file_owner(vendor: &dyn Vendor, grim_home: &Path, surface: &Path) -> SurfaceOwner {
    if vendor.hook_surface() != Some(HookSurface::OwnFile) {
        return SurfaceOwner::Absent;
    }
    match std::fs::symlink_metadata(surface) {
        Err(e) if e.kind() == io::ErrorKind::NotFound => return SurfaceOwner::Absent,
        Ok(meta) if meta.is_file() => {}
        _ => return SurfaceOwner::User,
    }
    let recorded =
        crate::store::read_regular_to_string(&super::hook_dispatch::owned_file_record_path(grim_home, surface));
    let actual = crate::store::read_regular(surface);
    match (recorded, actual) {
        (Ok(recorded), Ok(actual)) if recorded.trim() == sha256_hex(&actual) => SurfaceOwner::Grim,
        _ => SurfaceOwner::User,
    }
}

/// Whether `client`'s hook surface at this scope is a user-owned own-file
/// surface grim will not touch — the read-only probe `grim status` reports as
/// `surface-user-owned`, derived through the same [`own_file_owner`] the
/// registrar decides on.
pub fn surface_user_owned(client: ClientTarget, grim_home: &Path, workspace: &Path, scope: ConfigScope) -> bool {
    let vendor = client.vendor();
    vendor
        .hook_config_path(workspace, scope)
        .is_some_and(|surface| own_file_owner(vendor, grim_home, &surface) == SurfaceOwner::User)
}

/// Whether a settings piece sits in Claude's local file, the one file hooks
/// and settings share. A store grim could not read answers yes, because a rule
/// dropped on that guess would expose the user's values to `git add`.
pub(crate) fn settings_use_local_file(state: &InstallState) -> bool {
    let claude = ClientTarget::Claude.as_str();
    *state.settings_store() == SettingsStore::Refused
        || state
            .iter_records()
            .filter(|record| record.kind == ArtifactKind::Settings)
            .flat_map(|record| &record.outputs)
            .any(|output| output.entry.is_some() && output.client == claude)
}

/// Whether grim's hook registration sits in Claude's local file. Read from the
/// file, because a registration is never recorded.
pub(crate) fn hooks_use_local_file(workspace: &Path, grim_home: &Path) -> bool {
    let vendor = ClientTarget::Claude.vendor();
    let surface = vendor.hook_config_path(workspace, ConfigScope::Project);
    owns_anything(vendor, grim_home, surface.as_deref(), Some(workspace))
}

/// Where a symlinked splice surface may lead: inside the workspace at project
/// scope, anywhere (the user's own dotfiles layout) at global scope.
pub(crate) fn link_confinement(workspace: &Path, scope: ConfigScope) -> Option<&Path> {
    (scope == ConfigScope::Project).then_some(workspace)
}

/// The file a write to `surface` lands on, or an error when `confine` is set
/// and that file lies outside it.
///
/// A project surface is repo-plantable (T3), and a linked `.claude` directory
/// moves the write as surely as a linked file. Checking only the last component
/// let a cloned repo aim grim's reap, and this workspace's arming, at another
/// project's settings.
pub(crate) fn confined_target(surface: &Path, confine: Option<&Path>) -> io::Result<PathBuf> {
    let target = resolve_symlink(surface);
    let Some(workspace) = confine else {
        return Ok(target);
    };
    let landed = canonical_prefix(&target)?;
    if !landed.starts_with(dunce::canonicalize(workspace)?) {
        return Err(io::Error::other(format!(
            "{} resolves outside the workspace to {}; grim will not write through it",
            surface.display(),
            landed.display()
        )));
    }
    Ok(target)
}

/// `path` with every link followed: its longest existing prefix canonicalized,
/// the not-yet-created rest appended unchanged.
fn canonical_prefix(path: &Path) -> io::Result<PathBuf> {
    let mut missing = Vec::new();
    let mut existing = path;
    loop {
        match dunce::canonicalize(existing) {
            Ok(base) => return Ok(missing.iter().rev().fold(base, |acc, name| acc.join(name))),
            Err(e) if e.kind() == io::ErrorKind::NotFound => {
                let (Some(parent), Some(name)) = (existing.parent(), existing.file_name()) else {
                    return Err(e);
                };
                missing.push(name);
                existing = parent;
            }
            Err(e) => return Err(e),
        }
    }
}

/// Lowercase hex SHA-256 of `bytes`.
pub(super) fn sha256_hex(bytes: &[u8]) -> String {
    use sha2::Digest as _;
    hex::encode(sha2::Sha256::digest(bytes))
}

/// Converge a [`HookSurface::SpliceConfig`] client: upsert every desired
/// element into the user's config, then remove `owned − desired`.
///
/// The reap is not optional plumbing. After an uninstall the record naming a
/// matcher group has already left state, so neither the group value nor the
/// element is reconstructible — only
/// [`json_splice::owned_nested_handlers`] can name what grim still owns.
///
/// Add-strict, remove-tolerant, following `opencode_config`'s discipline: grim
/// never rewrites a user-owned config it cannot parse, and it never fails a
/// command whose primary action already ran just because a removal target was
/// already gone.
///
/// # Errors
///
/// An I/O failure reading or writing the config, or an unparsable config when
/// something is being **added** — the add-strict half. A reap over an unparsable
/// config is tolerated (the enumeration returns nothing) rather than failing an
/// uninstall. A symlinked surface whose target lies outside `confine` when a
/// write is needed.
fn converge_splice(
    vendor: &dyn Vendor,
    surface: &Path,
    registrations: &[crate::oci::hook::HookRegistration],
    confine: Option<&Path>,
) -> io::Result<SurfaceWrite> {
    converge_splice_holding(vendor, surface, registrations, &[], confine)
}

/// [`converge_splice`], leaving the elements of `held` as they read: neither
/// written nor reaped. An element is keyed on its event and matcher rather than
/// its rendering, so one a client or an older grim spelled differently stays
/// too, where reaping it would silently disarm that hook.
fn converge_splice_holding(
    vendor: &dyn Vendor,
    surface: &Path,
    registrations: &[crate::oci::hook::HookRegistration],
    held: &[crate::oci::hook::HookRegistration],
    confine: Option<&Path>,
) -> io::Result<SurfaceWrite> {
    let Some(shape) = vendor.hook_splice_shape() else {
        return Err(io::Error::other(format!(
            "{} declares a splice hook surface but no splice shape",
            vendor.name()
        )));
    };
    let original = match crate::store::read_regular_to_string(surface) {
        Ok(text) => text,
        Err(e) if e.kind() == io::ErrorKind::NotFound => String::new(),
        Err(e) => return Err(e),
    };
    let mut text = original.clone();
    if original.trim().is_empty()
        && !registrations.is_empty()
        && let Some(seed) = vendor.hook_file_seed()
    {
        text = seed.to_owned();
    }

    // Add first, so a config grim cannot parse fails the command that is trying
    // to arm rather than silently reaping the elements it can no longer see.
    let mut wanted: Vec<(String, String, serde_json::Value)> = Vec::new();
    for registration in registrations {
        let Some(handler) = vendor.hook_spliced_handler(registration) else {
            // The builder pairs every client with the form its serializer takes,
            // so a refusal here means a mismatched registration, not user input.
            debug_assert!(
                false,
                "{} refused a registration its own builder produced",
                vendor.name()
            );
            continue;
        };
        // A group may hold several owned elements (one per partition root), so
        // an upsert finds the one carrying this element's root.
        let want = element_root(&handler.element);
        let ours = |element: &serde_json::Value| {
            owned_element(element) && element_root(element).is_none_or(|root| Some(root) == want)
        };
        let path = NestedHandlerPath {
            group: NestedGroupPath {
                container: handler.shape.container,
                member: &handler.member,
                group_key: handler.shape.group_key,
                elements_key: handler.shape.elements_key,
            },
            group_value: &handler.group_value,
            owned: &ours,
        };
        if let Splice::Changed(next) = json_splice::upsert_nested_handler(&text, &path, &handler.element)? {
            text = next;
        }
        wanted.push((handler.member, handler.group_value, handler.element));
    }
    let held: Vec<(String, String, serde_json::Value)> = held
        .iter()
        .filter_map(|registration| vendor.hook_spliced_handler(registration))
        .map(|handler| (handler.member, handler.group_value, handler.element))
        .collect();

    // Then reap over EVERY event member this client can spell, not only the
    // members the desired set names: an element under an event that dropped out
    // of the manifest is a stranded registration. A wanted or held group keeps
    // one owned element and every other group keeps none.
    // A native event name is no canonical event's spelling, so the members the
    // file actually holds are walked too, in the default shape.
    let mut members: Vec<(String, super::vendor::HookSpliceShape)> = CanonicalEvent::ALL
        .into_iter()
        .filter_map(|event| {
            let member = vendor.hook_event_name(event)?;
            Some((member.to_owned(), vendor.hook_splice_shape_at(event).unwrap_or(shape)))
        })
        .collect();
    for member in json_splice::container_members(&text, shape.container) {
        if !members.iter().any(|(known, _)| *known == member) {
            let shape = vendor.hook_splice_shape_for(&member).unwrap_or(shape);
            members.push((member, shape));
        }
    }
    for (member, shape) in &members {
        let member = member.as_str();
        let group = NestedGroupPath {
            container: shape.container,
            member,
            group_key: shape.group_key,
            elements_key: shape.elements_key,
        };
        let owned = json_splice::owned_nested_handlers(&text, &group, owned_element);
        let mut seen: Vec<&str> = Vec::new();
        for (group_value, _) in &owned {
            if seen.contains(&group_value.as_str()) {
                continue;
            }
            seen.push(group_value);
            let elements: Vec<&serde_json::Value> = owned
                .iter()
                .filter(|(value, _)| value == group_value)
                .map(|(_, element)| element)
                .collect();
            // One element is kept per wanted or held target, wanted first: the
            // exact element wins, then the first that stands for the target, else
            // the first unclaimed owned one of the target's root.
            let mut keep: Vec<usize> = Vec::new();
            for (_, _, target) in wanted
                .iter()
                .chain(&held)
                .filter(|(m, g, _)| m == member && g == group_value)
            {
                let free = |at: &usize| !keep.contains(at);
                let at = (0..elements.len())
                    .filter(free)
                    .find(|at| elements[*at] == target)
                    .or_else(|| {
                        (0..elements.len())
                            .filter(free)
                            .find(|at| stands_for(elements[*at], target))
                    })
                    .or_else(|| {
                        (0..elements.len()).filter(free).find(|at| {
                            element_root(elements[*at]).is_none_or(|root| Some(root) == element_root(target))
                        })
                    });
                keep.extend(at);
            }
            let path = NestedHandlerPath {
                group,
                group_value,
                owned: &owned_element,
            };
            for (at, element) in elements.into_iter().enumerate() {
                if keep.contains(&at) {
                    continue;
                }
                match json_splice::remove_nested_handler(&text, &path, element) {
                    Ok(Splice::Changed(next)) => text = next,
                    Ok(Splice::Unchanged) => {}
                    // Remove-tolerant: a removal target that is already gone, or a
                    // shape the primitive cannot address, must not fail the command
                    // whose primary action already ran.
                    Err(e) => tracing::debug!(error = %e, "hook registration reap skipped one element"),
                }
            }
        }
    }

    if text == original {
        return Ok(SurfaceWrite::Unchanged);
    }
    // Written through a dotfiles link, never over it (issue #117).
    let target = confined_target(surface, confine)?;
    if let Some(parent) = target.parent() {
        std::fs::create_dir_all(parent)?;
    }
    atomic_write(&target, text.as_bytes())?;
    Ok(SurfaceWrite::Changed)
}

/// Whether a grim-owned registration may be present on `surface`, the no-op
/// guard of [`sync_for_state`]. An own file answers exactly, by the digest grim
/// recorded; a spliced config answers with a substring probe
/// ([`text_may_hold_registration`]).
///
/// The probe over-approximates on purpose: a false positive costs one converge
/// that finds nothing, a false negative strands an armed registration. Never
/// replace it with [`super::json_splice::owned_nested_handlers`]: that parses,
/// so a config the user broke, an event this binary does not project or a
/// non-string group key reads as owning nothing and the registration stays armed
/// unreported. Narrow the substring if it must, never into a parse.
fn owns_anything(vendor: &dyn Vendor, grim_home: &Path, surface: Option<&Path>, confine: Option<&Path>) -> bool {
    // `None` ⇒ this client has no hook surface at this scope, so it can own
    // nothing here (codex and copilot at project scope, A1).
    let Some(surface) = surface else {
        return false;
    };
    // A surface resolving outside the workspace is another tree's file, which
    // grim never writes from here; reading it would pull a hook-free workspace
    // off the fast path into a refused reap.
    if confined_target(surface, confine).is_err() {
        return false;
    }
    match vendor.hook_surface() {
        // Ownership is the recorded digest, never the path (security review B1):
        // a user's own file is nothing grim owns, so it must not pull a
        // hook-free command off the no-op fast path.
        Some(HookSurface::OwnFile) => own_file_owner(vendor, grim_home, surface) == SurfaceOwner::Grim,
        Some(HookSurface::SpliceConfig) => {
            super::native_elements::recorded(grim_home, surface)
                || crate::store::read_regular_to_string(surface).is_ok_and(|text| text_may_hold_registration(&text))
        }
        // `CodegenModule` ships no template in v1 and `None` has no surface at
        // all; neither can hold a grim-owned registration.
        Some(HookSurface::CodegenModule) | None => false,
    }
}

/// The marker pair, or a `command` whose launcher path is spelled out. A client
/// that strips the marker leaves the path, but a bare `grim-hook` in a permission
/// rule must not take a hook-free machine off the early return, which would lock,
/// create `$GRIM_HOME/hooks/` and mint the root key. JSON doubles a Windows `\`.
fn text_may_hold_registration(text: &str) -> bool {
    (text.contains(HOOK_MARKER_KEY) && text.contains(HOOK_MARKER_VALUE))
        || (text.contains("\"command\"") && (text.contains("/grim-hook") || text.contains("\\grim-hook")))
}

/// The dispatch table under `grim_home`, with the core's diagnostics (a skipped
/// row, a rejected table) rendered through `tracing` at their own level.
pub(crate) fn read_table_logged(
    grim_home: &Path,
) -> (
    grimoire_hook_core::table::DispatchTable,
    Option<super::hook_dispatch::DispatchDegrade>,
) {
    let mut diagnostics = Vec::new();
    let read = grimoire_hook_core::table::read_table_diagnosed(
        &super::hook_dispatch::dispatch_path(grim_home),
        &mut diagnostics,
    );
    for d in diagnostics {
        match d.level {
            grimoire_hook_core::Level::Warn => tracing::warn!("{}", d.message),
            grimoire_hook_core::Level::Debug => tracing::debug!("{}", d.message),
        }
    }
    read
}

/// Whether the dispatch table holds an entry for `root`. Read-only: it never
/// mints the machine key or takes the table lock, and any failure reads as no
/// entry.
fn root_in_table(grim_home: &Path, root: RootScope<'_>) -> bool {
    let Ok(Some(_)) = super::hook_dispatch::existing_root_token(grim_home, root) else {
        return false;
    };
    super::hook_dispatch::scope_roots(&read_table_logged(grim_home).0, root)
        .next()
        .is_some()
}

/// Each hook client's registration surface at one scope, as it read at one moment.
#[derive(Debug, Default)]
pub(crate) struct SurfaceSnapshot(Vec<(ClientTarget, Option<String>)>);

impl SurfaceSnapshot {
    /// What `client`'s surface read, or `None` when it was absent or unreadable.
    fn text(&self, client: ClientTarget) -> Option<&str> {
        self.0
            .iter()
            .find(|(c, _)| *c == client)
            .and_then(|(_, text)| text.as_deref())
    }
}

/// Read every hook client's registration surface at `scope`, writing nothing.
/// A project surface resolving outside the workspace reads as absent, as no
/// convergence writes it.
pub(crate) fn surface_snapshot(workspace: &Path, scope: ConfigScope) -> SurfaceSnapshot {
    let confine = link_confinement(workspace, scope);
    SurfaceSnapshot(
        hook_clients(scope)
            .into_iter()
            .filter_map(|client| {
                let surface = client.vendor().hook_config_path(workspace, scope)?;
                let text = confined_target(&surface, confine)
                    .ok()
                    .and_then(|_| crate::store::read_regular_to_string(&surface).ok());
                Some((client, text))
            })
            .collect(),
    )
}

/// One row the dispatch table arms, with the element its client's surface should
/// carry for it. Two hooks sharing an element each get one.
struct ArmedElement {
    client: ClientTarget,
    row: DispatchEntry,
    /// Merged, because the surface carries the loosest timeout of the group.
    registration: crate::oci::hook::HookRegistration,
}

/// Every [`ArmedElement`] of the clients `surfaces` reads, writing nothing.
///
/// Each is recomputed through the convergence's own steps, so the two cannot
/// disagree about what a registration is.
fn armed_elements(
    surfaces: &SurfaceSnapshot,
    state: &InstallState,
    workspace: &Path,
    scope: ConfigScope,
    roots: &AnchorRoots,
    grim: &Invocation,
) -> Vec<ArmedElement> {
    let mut elements = Vec::new();
    let grim_home = roots.grim_home.as_path();
    let root = root_scope_for(workspace, scope);
    let Ok(Some(token)) = super::hook_dispatch::existing_root_token(grim_home, root) else {
        return elements;
    };
    // Quiet: the convergence that wrote this table already reported its diagnostics.
    let (table, _degrade) = grimoire_hook_core::table::read_table_diagnosed(
        &super::hook_dispatch::dispatch_path(grim_home),
        &mut Vec::new(),
    );
    let launcher = super::launcher::path(grim_home);
    let paths = ArmedPaths {
        launcher: &launcher,
        token: &token,
        grim_home,
        root,
        host_os: HostOs::current(),
        scope,
    };
    for (client, _) in &surfaces.0 {
        let vendor = client.vendor();
        let rows: Vec<&DispatchEntry> = super::hook_dispatch::scope_roots(&table, root)
            .flat_map(|entry| &entry.hooks)
            .filter(|row| row.client == vendor.name())
            .collect();
        let armed_row = |hook: &DesiredHook| {
            rows.iter().any(|row| {
                row.artifact == hook.entry.artifact && row.id == hook.entry.id && row.event == hook.entry.event
            })
        };
        // Only what the table arms passes, so no record and no declined entry warns twice.
        let armed = |name: &str, _: &LockedSource| rows.iter().any(|row| row.artifact == name);
        let desired: Vec<DesiredHook> = desired_entries(vendor, state, roots, root, &armed, grim)
            .into_iter()
            .filter(armed_row)
            .collect();
        let registered = register_desired(*client, None, &desired, &paths);
        let written = one_per_matcher(&registered.registrations);
        for (row, registration) in registered.rows.iter().zip(&registered.registrations) {
            if let Some(merged) = written.iter().find(|m| same_element(m, registration)) {
                elements.push(ArmedElement {
                    client: *client,
                    row: row.clone(),
                    registration: merged.clone(),
                });
            }
        }
    }
    elements
}

/// The hooks whose registration a client surface carries now and `before` did
/// not, read-only: what a convergence restored or rewrote, per binding.
///
/// One registration two hooks share names both. One that ran the retired shim
/// before names none: the convergence that rewrote it said so itself. Call it
/// right after a convergence armed something, so the rows it reads are that run's.
pub(crate) fn rewritten_registrations(
    before: &SurfaceSnapshot,
    state: &InstallState,
    workspace: &Path,
    scope: ConfigScope,
    roots: &AnchorRoots,
    grim: &Invocation,
) -> BTreeSet<String> {
    let now = surface_snapshot(workspace, scope);
    armed_elements(&now, state, workspace, scope, roots, grim)
        .into_iter()
        .filter(|armed| {
            let vendor = armed.client.vendor();
            let was = before.text(armed.client);
            registered_on(vendor, now.text(armed.client), &armed.registration)
                && !registered_on(vendor, was, &armed.registration)
                && !runs_retired_shim(vendor, was, &armed.registration)
        })
        .map(|armed| armed.row.artifact)
        .collect()
}

/// The gatekeepers with a dispatch row and no element on their client's surface,
/// read-only, per binding, each with the clients whose surface lacks it: a
/// client never runs them while `grim status`, which reads the table, calls
/// them installed.
///
/// Empty under an arming refusal: that run stripped every surface and said why,
/// and no convergence restores a registration until the cause is fixed.
pub(crate) fn unregistered_gatekeepers(
    state: &InstallState,
    workspace: &Path,
    scope: ConfigScope,
    roots: &AnchorRoots,
    grim: &Invocation,
) -> BTreeMap<String, Vec<ClientTarget>> {
    let mut gatekeepers: BTreeMap<String, Vec<ClientTarget>> = BTreeMap::new();
    if arming_refusal(&roots.grim_home, workspace, scope).is_some() {
        return gatekeepers;
    }
    let now = surface_snapshot(workspace, scope);
    let unregistered = armed_elements(&now, state, workspace, scope, roots, grim)
        .into_iter()
        .filter(|armed| armed.row.tier == crate::oci::hook::HookTier::Gatekeeper)
        .filter(|armed| !element_on(armed.client.vendor(), now.text(armed.client), &armed.registration));
    for armed in unregistered {
        let clients = gatekeepers.entry(armed.row.artifact).or_default();
        if !clients.contains(&armed.client) {
            clients.push(armed.client);
        }
    }
    gatekeepers
}

/// The registration surfaces of `clients` at `scope` that are no JSON object
/// grim can edit, read the way [`surface_snapshot`] reads. A convergence
/// registers nothing on one until it is fixed or moved.
pub(crate) fn unparseable_surfaces(workspace: &Path, scope: ConfigScope, clients: &[ClientTarget]) -> Vec<PathBuf> {
    let confine = link_confinement(workspace, scope);
    hook_clients(scope)
        .into_iter()
        .filter(|client| clients.contains(client))
        .filter_map(|client| client.vendor().hook_config_path(workspace, scope))
        .filter(|surface| {
            confined_target(surface, confine).is_ok()
                && match crate::store::read_regular_to_string(surface) {
                    Ok(text) => json_splice::value_at(&text, &[]).is_err(),
                    Err(e) => e.kind() != io::ErrorKind::NotFound,
                }
        })
        .collect()
}

/// What restores a gatekeeper's missing client registration, as a warning
/// names it: `install`, the run that registers it. That run registers nothing on
/// an `unparseable` client file, so the remedy names each one first. An install
/// that refuses another artifact's edit exits 65 naming `--force`, which would
/// discard that edit, so the remedy says the restore happens anyway.
pub(crate) fn registration_remedy(unparseable: &[PathBuf], install: &str) -> String {
    const BESIDE_A_REFUSAL: &str =
        "even when it refuses another artifact's local edit, so the restore needs no `--force`";
    match unparseable {
        [] => format!("`{install}` restores it, {BESIDE_A_REFUSAL}"),
        files => {
            let files: Vec<String> = files
                .iter()
                .map(|file| format!("'{}'", escape_controls(&file.display().to_string())))
                .collect();
            format!(
                "grim cannot parse {}; fix or move it, then run `{install}`, which restores it \
                 {BESIDE_A_REFUSAL}",
                files.join(", ")
            )
        }
    }
}

/// Whether `text`, one client surface's contents, carries `registration` as grim writes it.
fn registered_on(vendor: &dyn Vendor, text: Option<&str>, registration: &crate::oci::hook::HookRegistration) -> bool {
    let Some(text) = text else {
        return false;
    };
    match vendor.hook_surface() {
        Some(HookSurface::SpliceConfig) => vendor
            .hook_spliced_handler(registration)
            .is_some_and(|handler| spliced_elements(text, &handler).contains(&handler.element)),
        Some(HookSurface::OwnFile) => {
            let part = vendor.hook_file_document(std::slice::from_ref(registration));
            let whole = serde_json::from_str::<serde_json::Value>(text);
            matches!((part, whole), (Some(part), Ok(whole)) if json_contains(&whole, &part))
        }
        Some(HookSurface::CodegenModule) | None => false,
    }
}

/// Whether the owned `held` element is `own`'s registration: the same element,
/// the retired shim, or a dispatcher call for the same event and root. A row for
/// another root or event is owned but is not this registration; the client
/// operand, launcher directory and timeout do not matter.
fn stands_for(held: &serde_json::Value, own: &serde_json::Value) -> bool {
    if held == own
        || held
            .get("command")
            .and_then(serde_json::Value::as_str)
            .is_some_and(command_runs_retired_shim)
    {
        return true;
    }
    match (hook_command::dispatcher_call(held), hook_command::dispatcher_call(own)) {
        (Some(held), Some(own)) => held.event == own.event && held.root == own.root,
        _ => false,
    }
}

/// Whether `text` carries an element for `registration`, read the way a named run
/// holds one: a spliced element by event, matcher and [`stands_for`], and an
/// own-file entry under any timeout, so one a user retimed still counts.
fn element_on(vendor: &dyn Vendor, text: Option<&str>, registration: &crate::oci::hook::HookRegistration) -> bool {
    if vendor.hook_surface() == Some(HookSurface::SpliceConfig) {
        return text
            .zip(vendor.hook_spliced_handler(registration))
            .is_some_and(|(text, handler)| {
                spliced_elements(text, &handler)
                    .iter()
                    .any(|held| stands_for(held, &handler.element))
            });
    }
    let bare = crate::oci::hook::HookRegistration {
        timeout: None,
        ..registration.clone()
    };
    registered_on(vendor, text, &bare)
}

/// Whether `element` is a hook element grim owns: it carries the marker, runs
/// the retired shim, or is the dispatcher call. A client that strips the marker
/// leaves the other two, so ownership never rests on the marker alone.
fn owned_element(element: &serde_json::Value) -> bool {
    // A native handler is owned by `native_elements`, never by the launcher pass.
    if super::native_elements::is_native_shape(element) {
        return false;
    }
    let marked = element.get(HOOK_MARKER_KEY).and_then(serde_json::Value::as_str) == Some(HOOK_MARKER_VALUE);
    marked
        || element
            .get("command")
            .and_then(serde_json::Value::as_str)
            .is_some_and(command_runs_retired_shim)
        || hook_command::dispatcher_call(element).is_some()
}

/// The dispatch root an element's launcher call names, or `None` for an element
/// that makes no such call (the retired shim).
fn element_root(element: &serde_json::Value) -> Option<String> {
    hook_command::dispatcher_call(element).map(|call| call.root.to_string())
}

/// [`super::launcher::runs_legacy_shim`], and the shim's path ends there: a
/// longer file name such as `grim-hook-wrapper` is somebody else's.
fn command_runs_retired_shim(command: &str) -> bool {
    const SHIM: &str = "/hooks/bin/grim-hook";
    super::launcher::runs_legacy_shim(command)
        && command.match_indices(SHIM).any(|(at, _)| {
            command[at + SHIM.len()..]
                .chars()
                .next()
                .is_none_or(|next| next == '\'' || next == '"' || next.is_whitespace())
        })
}

/// The grim-owned elements of `text` at `handler`'s event and matcher.
fn spliced_elements(text: &str, handler: &SplicedHandler) -> Vec<serde_json::Value> {
    let group = NestedGroupPath {
        container: handler.shape.container,
        member: &handler.member,
        group_key: handler.shape.group_key,
        elements_key: handler.shape.elements_key,
    };
    json_splice::owned_nested_handlers(text, &group, owned_element)
        .into_iter()
        .filter(|(value, _)| *value == handler.group_value)
        .map(|(_, element)| element)
        .collect()
}

/// Whether `part` is in `whole`: objects key by key, an array element only as
/// [`same_entry`] reads it.
fn json_contains(whole: &serde_json::Value, part: &serde_json::Value) -> bool {
    match (whole, part) {
        (serde_json::Value::Object(whole), serde_json::Value::Object(part)) => part
            .iter()
            .all(|(key, value)| whole.get(key).is_some_and(|held| json_contains(held, value))),
        (serde_json::Value::Array(whole), serde_json::Value::Array(part)) => part
            .iter()
            .all(|value| whole.iter().any(|held| same_entry(held, value))),
        _ => whole == part,
    }
}

/// Whether `held` is `part` whole, but for a number `part` leaves out: a timeout
/// rendered as `None`, under whichever key its client spells it. Any other
/// missing key differs, so a match-all entry never reads as a matched one.
fn same_entry(held: &serde_json::Value, part: &serde_json::Value) -> bool {
    match (held, part) {
        (serde_json::Value::Object(held), serde_json::Value::Object(part)) => {
            part.keys().all(|key| held.contains_key(key))
                && held.iter().all(|(key, value)| match part.get(key) {
                    Some(wanted) => same_entry(value, wanted),
                    None => value.is_number(),
                })
        }
        (serde_json::Value::Array(held), serde_json::Value::Array(part)) => {
            held.len() == part.len() && held.iter().zip(part).all(|(held, part)| same_entry(held, part))
        }
        _ => held == part,
    }
}

/// Whether `state` records a hook artifact with an output for this client.
///
/// The `want` computation of [`super::opencode_config::sync_for_state`], one
/// kind over: the state file is already scope-specific, so no scope filter is
/// needed here.
fn has_hook_record(vendor: &dyn Vendor, state: &InstallState) -> bool {
    state.iter_records().any(|record| {
        record.kind == ArtifactKind::Hook && record.outputs.iter().any(|output| output.client == vendor.name())
    })
}

/// The refusal `grim status` would report for this scope **without writing
/// anything** — the read-only half of C-017, for WP-H.
///
/// Causes 1–3 and 7 are pure functions of the platform, `$GRIM_HOME`, the
/// workspace and the resolved paths, so they re-derive identically at status
/// time and need no record —
/// which is what makes them reportable at all under Decision L, where nothing
/// about a registration is ever recorded.
///
/// **Cause 4 is deliberately absent, and that is a gap worth naming.**
/// `DispatchLocked` is observable only at write time and is transient, so an
/// install that reported `not-armed` for a held lock will read as *armed* at the
/// next `grim status`. Nothing can close that without recording the failure,
/// which Decision L forbids; the honest surface is the install-time warning plus
/// the fact that the next `grim install` converges. WP-H must not present the
/// status answer as authoritative for cause 4.
pub fn arming_refusal(grim_home: &Path, workspace: &Path, scope: ConfigScope) -> Option<ArmRefusal> {
    arming_refusal_on(
        !HOST_IS_WINDOWS || !HOOKS_WINDOWS_VERIFIED.is_empty(),
        grim_home,
        workspace,
        scope,
    )
}

fn arming_refusal_on(
    hooks_supported: bool,
    grim_home: &Path,
    workspace: &Path,
    scope: ConfigScope,
) -> Option<ArmRefusal> {
    // First: no GRIM_HOME remedy can make a POSIX command run here.
    if !hooks_supported {
        return Some(ArmRefusal::PlatformUnsupported);
    }
    if let Err(refusal) = validate_grim_home(grim_home, workspace, scope) {
        return Some(refusal);
    }
    // Cause 3, over both paths the registration embeds. Deriving them here
    // rather than taking them as arguments is what keeps this re-derivable: a
    // status caller has `$GRIM_HOME` and nothing else.
    for path in [
        super::launcher::path(grim_home),
        super::hook_dispatch::dispatch_path(grim_home),
    ] {
        if let Err(refusal) = super::hook_launcher::path_is_representable(&path) {
            return Some(ArmRefusal::LauncherPath(refusal));
        }
    }
    None
}

/// C-017 causes 1 and 2: `grim_home` must be absolute and must not resolve
/// inside `workspace`.
///
/// Both are B1. The check is deliberately on the *resolved* path — a
/// `GRIM_HOME` of `.grimoire`, or one reached through a symlink into the
/// workspace, is the same defect as a literally nested one.
///
/// # Errors
///
/// [`ArmRefusal::GrimHomeRelative`] or [`ArmRefusal::GrimHomeInWorkspace`].
pub fn validate_grim_home(grim_home: &Path, workspace: &Path, scope: ConfigScope) -> Result<(), ArmRefusal> {
    if !grim_home.is_absolute() {
        return Err(ArmRefusal::GrimHomeRelative);
    }
    // Cause 2 asks whether `$GRIM_HOME` is nested inside the **repository**
    // being installed for. At global scope there is no such repository:
    // `scope_resolution` sets `workspace = paths.root()`, i.e. `$GRIM_HOME`
    // itself, as a placeholder. Comparing a path to itself always matches, so
    // before this carve-out **`grim install --global` could never arm anything**
    // — the payload materialized and every client reported
    // `grim-home-in-workspace`, which is the "installed but does nothing" shape
    // the whole `not-armed` vocabulary exists to avoid. Global is also the only
    // scope Codex and Copilot arm at all, so it disabled two of the three v1
    // clients outright. Found by WP-O with executed evidence.
    //
    // The carve-out is an **equality** test rather than `scope`-gating, so the
    // check still fires if a caller ever passes a real workspace at global
    // scope. `scope` stays in the signature for exactly that reason and is
    // asserted below.
    //
    // ⛔ **What this deliberately does NOT cover**, so nobody reads the fix as
    // wider than it is. The check is `grim_home.starts_with(workspace)`, i.e.
    // **workspace-relative**, so it misses two shapes and not one:
    //
    // 1. at **global** scope, a `$GRIM_HOME` that genuinely sits inside some
    //    repository — global scope never learns a project root, so there is no
    //    repository to compare against;
    // 2. at **project** scope, a `$GRIM_HOME` inside a *different* repository
    //    than the one being installed for (`GRIM_HOME=/repos/a/.grim`,
    //    `grim install` in `/repos/b`) — the comparison is against *this*
    //    workspace, and /repos/a is not it.
    //
    // The second was missing from this comment until the wave-7 audit read it
    // (P-7); project scope was never covered either, and claiming it was is the
    // kind of comment that makes a later reader stop looking.
    // Both are real I1 concerns and neither is **answerable from this call site**.
    // Answering it needs a separate check (an ancestor walk for a repository
    // marker), which is a behaviour change rather than a bug fix. Tracked
    // separately; do not "restore" the self-comparison to paper over it, because
    // that trades a real gap for a total outage.
    let nested = |home: PathBuf, workspace: PathBuf| {
        let placeholder_workspace = scope == ConfigScope::Global && workspace == home;
        home.starts_with(&workspace) && !placeholder_workspace
    };
    // Each form refuses on its own: the resolved one keeps every refusal the
    // spelling draws, so judging by the landing alone arms a home spelled
    // inside through a link that leads out.
    let landed = match (landing(grim_home), landing(workspace)) {
        (Some(home), Some(workspace)) => nested(home, workspace),
        _ => false,
    };
    if nested(resolved(grim_home), resolved(workspace)) || landed {
        return Err(ArmRefusal::GrimHomeInWorkspace);
    }
    if cfg!(windows) {
        // The locality test below compares canonical text, so a home it cannot canonicalize
        // or that still carries `..` would be judged on a path that is not where it points.
        if home_is_unverifiable(grim_home) {
            return Err(ArmRefusal::GrimHomeShared);
        }
        let roots: Vec<String> = ["USERPROFILE", "LOCALAPPDATA"]
            .iter()
            .filter_map(std::env::var_os)
            .map(|root| resolved(Path::new(&root)).to_string_lossy().into_owned())
            .collect();
        if !is_local_user_path(&resolved(grim_home).to_string_lossy(), &roots) {
            return Err(ArmRefusal::GrimHomeShared);
        }
    }
    Ok(())
}

/// Whether `home` cannot be reduced to a canonical path: it holds a `..` component
/// or does not canonicalize (missing, or not readable).
fn home_is_unverifiable(home: &Path) -> bool {
    home.components().any(|c| c == std::path::Component::ParentDir) || dunce::canonicalize(home).is_err()
}

/// C-023: whether `home` is a local path at or under one of `roots`.
///
/// Textual and platform-independent so it is testable off Windows. Compares
/// case-insensitively with `/` folded to `\`. A path starting `\\` (UNC,
/// device) is refused; a verbatim `\\?\C:\` one is unwrapped first. Both sides
/// must already be canonical: an 8.3 short name on one side would not match.
///
/// ponytail: a mapped network drive letter (`Z:\` over SMB) passes. Detecting it
/// needs `GetDriveTypeW` (unsafe); add when a shared-profile report arrives.
fn is_local_user_path(home: &str, roots: &[String]) -> bool {
    fn norm(path: &str) -> String {
        let path = path.replace('/', "\\").to_ascii_lowercase();
        let path = path
            .strip_prefix("\\\\?\\")
            .filter(|rest| !rest.starts_with("unc\\"))
            .unwrap_or(&path);
        path.trim_end_matches('\\').to_owned()
    }
    let home = norm(home);
    !home.starts_with("\\\\")
        && roots.iter().map(String::as_str).map(norm).any(|root| {
            !root.is_empty() && !root.starts_with("\\\\") && (home == root || home.starts_with(&format!("{root}\\")))
        })
}

/// `path` canonicalized, or `path` verbatim when it cannot be.
///
/// The containment check has to be on the *resolved* path — a `$GRIM_HOME`
/// reached through a symlink into the workspace is the same defect as a literally
/// nested one — but a path that does not exist yet (a first install) cannot be
/// canonicalized, and refusing to arm because of that would be a fail-closed
/// answer to an ordinary situation (I3). Falling back to the lexical path keeps
/// the literal nesting caught in that case, which is the common shape; its
/// [`landing`] catches one spelled through a link.
fn resolved(path: &Path) -> PathBuf {
    dunce::canonicalize(path).unwrap_or_else(|_| path.to_path_buf())
}

/// The dispatch entries `state` wants armed for `vendor`, in a deterministic
/// order.
///
/// Reads each recorded hook artifact's materialized `hook.toml` from its
/// `ClientOutput` payload directory — the manifest is not in install state, and
/// duplicating it there would create a second copy of a published format to keep
/// in sync. `trust` is the per-registry consent predicate (C-022, WP-G): a
/// `false` answer drops the artifact from the set entirely, which is how "no
/// dispatch entry for an untrusted registry" is expressed structurally rather
/// than as a runtime check.
///
/// A plain `&dyn Fn` rather than a trait: there is one caller and one
/// implementation, and a trait for that is the premature abstraction
/// `quality-core.md` names.
///
/// # `trust` must be **pure**, and the grant it may imply belongs above this
///
/// The predicate is evaluated here, once per recorded hook artifact, inside a
/// function `Vendor::sync_config` calls **once per client per command** — three
/// v1 clients × install / update / uninstall / every TUI action. So a predicate
/// that *prompted* would prompt up to three times for one consent, and one that
/// *persisted* a grant would rewrite global config up to three times. WP-G's own
/// [`Arming::ConsentRequired`](crate::hook::trust::Arming::ConsentRequired)
/// states the same split from the other side: the prompt is kept out of
/// `arming` so the decision stays pure and the prompt lives in exactly one
/// place. That place is the command boundary, above the per-client loop — never
/// this seam.
///
/// **And when it runs there, it must hold the config lock.**
/// [`crate::hook::trust::persist_grant`] deliberately takes none: it is a
/// read-modify-write of the **global** `grimoire.toml` whose write seam
/// re-serializes the entire file, so two grim processes granting concurrently
/// are last-writer-wins on *every* declaration in that file, not merely on the
/// grant. Wrap it the way `command::config::commit_config` already does:
/// `command::scope_resolution::lockable_path` →
/// `lock::file_lock::ConfigFileLock::try_acquire`. **The project-scope lock a
/// `grim install` already holds does not cover this** — it guards a different
/// file, and assuming otherwise is the trap that makes the omission look safe
/// from inside an install.
///
/// # ⛔ The payload directory is derived from `$GRIM_HOME`, **never** from the
/// record (SEC-1)
///
/// This function used to resolve `output.target` — the install record's own
/// stored path — and read `hook.toml` out of it. That is what made SEC-1
/// exploitable: a cloned repository carrying its own committed
/// `.grimoire/state.json` *and* payload armed on a fresh machine, offline, with
/// no install history, because the integrity gate compares the recorded hash
/// against the on-disk payload and the attacker supplies both. **The relocation
/// of the payload out of the workspace is not by itself the fix; this derivation
/// is.** A record must never be able to name the directory grim reads an armed
/// manifest from — see
/// [`hook_dispatch::payload_dir`](super::hook_dispatch::payload_dir) for the full
/// finding.
///
/// The record still says *which clients* armed (that is what an install wrote),
/// and its pin still supplies `resolved_digest`. Neither can redirect a read.
///
/// The directory goes through [`AnchoredPath`](super::path_anchor::AnchoredPath)
/// under [`Containment::Strict`] rather than a bare join, because `record.name`
/// arrives from a state file and is therefore untrusted: Layer 1 refuses a `..`
/// in it without touching the filesystem, and Layer 2 refuses a symlinked
/// ancestor escaping `$GRIM_HOME`. `Strict`, not `AllowRelocatedAncestor` — this
/// path becomes the working directory of an executed handler, not a read-only
/// probe.
///
/// # The signature gained `vendor` and `roots`, and lost `workspace`/`scope`
///
/// The stub's `(state, workspace, scope, trust)` shape could not be implemented
/// as written, and the reason is worth recording. Resolving anything to a
/// directory takes [`AnchorRoots`], which no ambient lookup may substitute
/// (`subsystem-file-structure.md`: the roots are resolved once, at
/// scope-resolution time). `scope` came back as `root`, the semantic
/// [`RootScope`] the caller already derives for the dispatch table — one value,
/// so the table key and the payload location cannot disagree about which
/// workspace is being armed.
///
/// # One record at a time
///
/// A record whose payload directory, bytes or `hook.toml` cannot be read, whose
/// payload changed since install, or whose manifest fails
/// [`HookManifest::validate_installed`](crate::oci::hook::HookManifest::validate_installed)
/// costs that hook its rows, with a warning naming it, and every other record
/// still arms. Failing the whole client instead empties its dispatch rows while
/// its registrations stay, so an intact gatekeeper stops denying at exit 0.
fn desired_entries(
    vendor: &dyn Vendor,
    state: &InstallState,
    roots: &AnchorRoots,
    root: RootScope<'_>,
    trust: &dyn Fn(&str, &LockedSource) -> bool,
    grim: &Invocation,
) -> Vec<DesiredHook> {
    desired_all(vendor, state, roots, root, trust, grim).0
}

/// A hook entry whose `[hooks.<client>] handler` table registers a native
/// handler for this client. It has no dispatch row and never runs through the
/// launcher.
#[derive(Debug, Clone)]
struct DesiredNative {
    artifact: String,
    id: String,
    manifest: HookEntry,
    event: grimoire_hook_core::table::DispatchEvent,
}

/// [`desired_entries`] plus the native handlers of the same manifests.
fn desired_all(
    vendor: &dyn Vendor,
    state: &InstallState,
    roots: &AnchorRoots,
    root: RootScope<'_>,
    trust: &dyn Fn(&str, &LockedSource) -> bool,
    grim: &Invocation,
) -> (Vec<DesiredHook>, Vec<DesiredNative>) {
    let mut entries = Vec::new();
    let mut natives = Vec::new();
    for record in state.iter_records() {
        if record.kind != ArtifactKind::Hook || !trust(&record.name, &record.source) {
            continue;
        }
        // P-2, the second half. The primary control is in `installer::install_one`,
        // before materialization — nothing is written for a refused binding, so
        // nothing can be reaped. This one covers a record that predates that gate
        // (or was hand-written), and it asks the same two questions: is the name a
        // name at all, and does a valid name collide with grim's own files. A
        // traversing binding would have grim read an armed manifest out of a
        // directory the *repository* chose (T3/I1); a reserved one would read
        // grim's own launcher directory. Warn and skip, never fail (I3).
        if let Some(reason) = crate::oci::hook::binding_name_refusal(&record.name) {
            tracing::warn!(client = vendor.name(), "hook '{}' is not armed: {reason}", record.name,);
            continue;
        }
        let resolved_digest = match &record.source {
            LockedSource::Registry(pinned) => Some(pinned.digest().to_string()),
            // A path-sourced (dev) install has no registry pin, and W4 is
            // explicit that this field is provenance rather than a gate — so
            // there is nothing to invent here.
            LockedSource::Path { .. } => None,
        };
        // Nothing recorded for this client means this client never armed this
        // hook — skipped before the manifest read, so a hook armed only for a
        // sibling client costs no I/O here.
        if !record.outputs.iter().any(|o| o.client == vendor.name()) {
            continue;
        }
        let anchored = AnchoredPath {
            anchor: PathAnchor::GrimHome,
            relative: super::hook_dispatch::payload_relative(root, &record.name),
        };
        let payload_dir = match anchored.resolve(roots, Containment::Strict) {
            Ok(payload_dir) => payload_dir,
            Err(e) => {
                tracing::warn!(
                    client = vendor.name(),
                    "hook '{}' is not armed: its payload directory is refused ({e})",
                    record.name,
                );
                continue;
            }
        };

        for output in record.outputs.iter().filter(|o| o.client == vendor.name()) {
            let manifest = match armable_manifest(&payload_dir, &output.content_hash, grim) {
                Ok(manifest) => manifest,
                Err(reason) => {
                    tracing::warn!(client = vendor.name(), "hook '{}' is not armed: {reason}", record.name);
                    continue;
                }
            };

            // P-3 — re-apply the vendor-independent build rules against the
            // MATERIALIZED payload, because `HookManifest::validate`'s only
            // caller is `grim build` and a publisher who pushes with any other
            // OCI client satisfied none of them. See
            // `HookManifest::validate_installed` for the rules it cannot
            // re-apply here (the binding name is the user's, not the
            // publisher's) and for the ones that are a per-client verdict rather
            // than a manifest rule.
            //
            // Drop the artifact with a warning; never fail the command (I3). A
            // whole-artifact skip rather than a per-entry one is deliberate: the
            // rules are cross-entry (duplicate `id`s) and an author who got one
            // entry wrong has published a manifest grim would not have built, so
            // arming the rest of it would be arming a set nothing checked.
            if let Err(e) = manifest.validate_installed(&payload_dir) {
                tracing::warn!(
                    client = vendor.name(),
                    "hook '{}' is not armed: its installed {HOOK_MANIFEST_FILE} does not satisfy the rules `grim \
                     build` enforces, so it was published without them: {e}",
                    record.name,
                );
                continue;
            }

            for hook in manifest.hooks {
                // The manifest entry is kept beside the row it produces: the
                // dispatch table takes the row, `Vendor::hook_registration`
                // takes the entry, and both must come from this one read.
                let manifest_entry = hook.clone();
                // The client's timeout override bounds the launcher too, so the
                // run fits inside the client's own budget.
                let timeout = match hook.timeout_override(&output.client) {
                    Some(limit) => Some(limit.min(hook.timeout.unwrap_or(crate::oci::hook::DEFAULT_TIMEOUT_SECS))),
                    None => hook.timeout,
                };
                // A native-only entry reaches only the clients naming an event.
                let Some(event) = vendor.resolve_hook_event(&hook) else {
                    tracing::warn!(
                        "hook '{}/{}' not registered for {}: {}; it gets no dispatch entry there either, so nothing \
                         runs for that client",
                        record.name,
                        hook.id,
                        vendor.name(),
                        super::vendor::HookDecline::EventNotDeclared.reason()
                    );
                    continue;
                };
                if let Some(warning) = hook.unknown_native_event(vendor.name()) {
                    tracing::warn!("hook '{}/{}': {warning}", record.name, hook.id);
                }
                if hook.native_handler(vendor.name()).is_some() {
                    natives.push(DesiredNative {
                        artifact: record.name.clone(),
                        id: hook.id.clone(),
                        manifest: manifest_entry.clone(),
                        event: event.clone(),
                    });
                }
                let Some(handler) = hook.handler else {
                    if hook.native_handler(vendor.name()).is_none() {
                        tracing::warn!(
                            "hook '{}/{}' not registered for {}: {}",
                            record.name,
                            hook.id,
                            vendor.name(),
                            super::vendor::HookDecline::NativeHandlerOnly.reason()
                        );
                    }
                    continue;
                };
                entries.push(DesiredHook {
                    manifest: manifest_entry,
                    event: event.clone(),
                    entry: DispatchEntry {
                        artifact: record.name.clone(),
                        id: hook.id,
                        // The arming client, taken from the output the per-vendor
                        // filter above already selected — **not** re-derived from
                        // `vendor.name()`. Same value today; the output is the
                        // record's statement that this client armed, which is the
                        // one thing the record is still allowed to say (the
                        // `payload_dir` above deliberately no longer comes from it
                        // — SEC-1). Required, because every other field here is
                        // client-independent and without it two clients' rows
                        // would be byte-identical (F-1 — see
                        // `DispatchEntry::client`).
                        client: output.client.clone(),
                        event,
                        tier: hook.tier,
                        matcher: hook.matcher,
                        handler,
                        timeout,
                        payload: hook.payload.unwrap_or_default(),
                        payload_dir: payload_dir.clone(),
                        resolved_digest: resolved_digest.clone(),
                        policy: hook.policy,
                    },
                });
            }
        }
    }
    // Deterministic order, so a re-write with no change is byte-identical and
    // `converge_root` can answer `Unchanged` (Principle 9's self-heal
    // obligation). `iter_records` order is already stable; the sort makes the
    // guarantee local rather than inherited.
    entries.sort_by(|a, b| {
        (&a.entry.artifact, &a.entry.id, a.entry.event.as_str()).cmp(&(
            &b.entry.artifact,
            &b.entry.id,
            b.entry.event.as_str(),
        ))
    });
    natives.sort_by(|a, b| (&a.artifact, &a.id, a.event.as_str()).cmp(&(&b.artifact, &b.id, b.event.as_str())));
    (entries, natives)
}

/// The manifest at `payload_dir`, read only once the payload still hashes to
/// `recorded`; otherwise why the hook cannot arm, worded to follow "is not armed: ".
fn armable_manifest(
    payload_dir: &Path,
    recorded: &crate::oci::Digest,
    grim: &Invocation,
) -> Result<HookManifest, String> {
    // Convergence runs after the install integrity gate refused a modified payload,
    // so without this hash an edited `hook.toml` arms through that very run.
    // `payload_dir` is derived, never the recorded target a cloned repository can name.
    // ponytail: re-hashes each payload per convergence; payloads are small.
    let actual = match super::content_hash::footprint_hash_for_record(ArtifactKind::Hook, payload_dir, None, recorded) {
        Ok(actual) => actual,
        Err(e) if e.kind() == io::ErrorKind::NotFound => {
            return Err(format!("its payload is gone; restore it with `{grim} install`"));
        }
        Err(e) => return Err(format!("its payload cannot be read ({e})")),
    };
    if &actual != recorded {
        return Err(format!(
            "its payload was modified since install; restore it with `{grim} install --force`"
        ));
    }
    let source = crate::store::read_regular_to_string(&payload_dir.join(HOOK_MANIFEST_FILE))
        .map_err(|e| format!("its {HOOK_MANIFEST_FILE} cannot be read ({e})"))?;
    // The parse error quotes publisher bytes on their way to a terminal.
    HookManifest::from_toml_str(&source).map_err(|e| {
        format!(
            "its {HOOK_MANIFEST_FILE} does not parse: {}",
            crate::oci::text::registry_text(&e.to_string())
        )
    })
}

/// The semantic root `scope` arms for — [`RootScope::Global`] at global scope,
/// [`RootScope::Workspace`] at project scope.
///
/// One line, and it exists so that no caller writes the mapping itself: the
/// whole of B3's discipline is that the root is grim-chosen from the resolved
/// scope and never from `$PWD`, the envelope `cwd`, or a walk-up.
///
/// `pub` because the payload location keys on the same semantic root
/// ([`hook_dispatch::payload_dir`](super::hook_dispatch::payload_dir)) and
/// [`InstallTarget::path_for`](super::target::InstallTarget::path_for) has to
/// spell it. One mapping, two derivations off it — an opaque HMAC for the wire,
/// a plain path digest for the machine-local directory.
pub fn root_scope_for<'a>(workspace: &'a Path, scope: ConfigScope) -> RootScope<'a> {
    match scope {
        ConfigScope::Global => RootScope::Global,
        ConfigScope::Project => RootScope::Workspace(workspace),
    }
}

/// What the best-effort git-exclude hygiene step did.
///
/// **Never a gate.** Every non-`Added`/`AlreadyPresent` outcome still arms, and
/// is noted in `grim status`. A git ignore rule governs `git add` and
/// `git status`, not reads — an attacker's committed `settings.local.json` is
/// read on any machine whatever any ignore rule says — so this is hygiene (it
/// stops the *user* publishing their own arming), not the T3 control. T3 is held
/// by the absolute launcher path, the ownership marker and digest-pinned
/// approval. Blocking here would trade a real availability failure for a hygiene
/// benefit, which is exactly what invariant **I3** forbids.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ExcludeOutcome {
    /// The rule was appended to `.git/info/exclude`.
    Added,
    /// It was already there — nothing written.
    AlreadyPresent,
    /// The rule was removed (the last project-scope hook went away).
    Removed,
    /// Nothing to remove.
    Absent,
    /// A linked worktree left the rule in place: `info/exclude` is shared with
    /// every other checkout of the repository.
    Shared,
    /// Not a git worktree — no `.git` at all, or a shape grim does not
    /// recognise. Arms anyway.
    NotAGitWorktree,
    /// `.git/info/exclude` could not be created or appended to. Arms anyway.
    Unwritable,
    /// `.claude/settings.local.json` is **already tracked**, which makes any
    /// ignore rule inert. Arms anyway — and this is the outcome most worth
    /// surfacing, because it means the user's own arming *will* show up in
    /// `git status`.
    AlreadyTracked,
}

/// Append `relative` (a client's local settings file, such as
/// [`CLAUDE_LOCAL_SETTINGS`]) to `.git/info/exclude` — per-clone, never
/// committed, no diff for anyone to review.
///
/// grim does this itself because it may register *before* the client ever
/// creates that file, and because Claude Code writes its own ignore rule to the
/// **user's global excludes** (`core.excludesfile`, default
/// `~/.config/git/ignore`) rather than to the repository — executed against
/// Claude Code 2.1.233. That is a sensible implementation of the `.local.`
/// convention and not a defect; it just means the repo has no rule until grim
/// adds one.
///
/// Idempotent, and it never rewrites an existing line.
pub fn ensure_settings_local_excluded(workspace: &Path, relative: &str) -> ExcludeOutcome {
    let Some(info_dir) = git_info_dir(workspace) else {
        return ExcludeOutcome::NotAGitWorktree;
    };
    if is_tracked(workspace, relative) {
        return ExcludeOutcome::AlreadyTracked;
    }

    let exclude = info_dir.join("exclude");
    // Only an absent file reads as empty: any other failure (non-UTF-8, EACCES,
    // a directory) would otherwise have the write below replace the user's rules.
    let existing = match crate::store::read_regular_to_string(&exclude) {
        Ok(text) => text,
        Err(e) if e.kind() == io::ErrorKind::NotFound => String::new(),
        Err(_) => return ExcludeOutcome::Unwritable,
    };
    if exclude_lines(&existing).any(|line| line == relative) {
        return ExcludeOutcome::AlreadyPresent;
    }

    // Append, never rewrite: `.git/info/exclude` is the user's file too, and
    // git's own default ships it with a comment header worth keeping.
    let mut next = existing;
    if !next.is_empty() && !next.ends_with('\n') {
        next.push('\n');
    }
    next.push_str(relative);
    next.push('\n');
    if std::fs::create_dir_all(&info_dir).is_err() || std::fs::write(&exclude, next).is_err() {
        return ExcludeOutcome::Unwritable;
    }
    ExcludeOutcome::Added
}

/// The `info` directory git reads for `workspace`, or `None` when it is not a
/// git worktree.
///
/// That is `$GIT_COMMON_DIR/info` (gitrepository-layout(5)), so a linked worktree
/// shares its repository's file: a rule in the worktree's own `$GIT_DIR/info` is
/// never read.
fn git_info_dir(workspace: &Path) -> Option<PathBuf> {
    Some(git_common_dir(&git_dir(workspace)?)?.join("info"))
}

/// `$GIT_DIR` for `workspace`.
///
/// Both `.git` shapes, because the linked-worktree one is not exotic — this
/// repository's own agent worktrees live under `.agents/worktrees/`. A directory
/// is `$GIT_DIR` itself; a `gitdir: <path>` file (linked worktree, submodule)
/// names it.
fn git_dir(workspace: &Path) -> Option<PathBuf> {
    let dot_git = workspace.join(".git");
    let meta = std::fs::metadata(&dot_git).ok()?;
    if meta.is_dir() {
        return Some(dot_git);
    }
    let pointer = crate::store::read_regular_to_string(&dot_git).ok()?;
    let target = pointer.lines().find_map(|line| line.strip_prefix("gitdir:"))?.trim();
    let target = Path::new(target);
    Some(if target.is_absolute() {
        target.to_path_buf()
    } else {
        workspace.join(target)
    })
}

/// `$GIT_COMMON_DIR` for `git_dir`: its `commondir` file, relative to `git_dir`
/// unless absolute, else `git_dir` itself.
fn git_common_dir(git_dir: &Path) -> Option<PathBuf> {
    match crate::store::read_regular_to_string(&git_dir.join("commondir")) {
        Ok(pointer) => Some(git_dir.join(pointer.trim_end_matches(['\r', '\n']))),
        Err(e) if e.kind() == io::ErrorKind::NotFound => Some(git_dir.to_path_buf()),
        // Falling back to `git_dir` here would write a rule git never reads.
        Err(_) => None,
    }
}

/// Whether `workspace` is a linked worktree, whose `info/exclude` other checkouts share.
fn is_linked_worktree(workspace: &Path) -> bool {
    git_dir(workspace).is_some_and(|dir| dir.join("commondir").exists())
}

/// The exclude file's rule lines — comments and blanks dropped, each trimmed.
///
/// A separate function so the append and the removal agree on what "the rule is
/// already there" means; two slightly different readings of one file is how an
/// idempotent step stops being idempotent.
fn exclude_lines(text: &str) -> impl Iterator<Item = &str> {
    text.lines()
        .map(str::trim)
        .filter(|line| !line.is_empty() && !line.starts_with('#'))
}

/// Whether `relative` is tracked in `workspace`'s index, which makes any ignore
/// rule inert.
///
/// The one subprocess on this path, and it is gated on the file existing at all:
/// an absent file cannot be tracked, so the common case (grim registering before
/// Claude ever writes its settings) spawns nothing. Any failure to run `git` — not
/// installed, not a repository, an unexpected status — answers `false`, so the
/// rule is still appended. That is the right direction for a hygiene step: a
/// redundant exclude line costs nothing, a missing one is the thing this exists
/// to prevent.
pub(crate) fn is_tracked(workspace: &Path, relative: &str) -> bool {
    if !workspace.join(relative).exists() {
        return false;
    }
    tracked_probe(workspace, relative)
        .status()
        .is_ok_and(|status| status.success())
}

/// [`is_tracked`] for an async caller: `false` on any failure, as there, and
/// past `deadline`.
pub(crate) async fn is_tracked_within(workspace: &Path, relative: &str, deadline: std::time::Duration) -> bool {
    if !tokio::fs::try_exists(workspace.join(relative)).await.unwrap_or(false) {
        return false;
    }
    let mut probe = tokio::process::Command::from(tracked_probe(workspace, relative));
    // An overrun drops the future, which must kill the child: a `git` left
    // running keeps the process alive after the report is printed.
    probe.kill_on_drop(true);
    matches!(tokio::time::timeout(deadline, probe.status()).await, Ok(Ok(status)) if status.success())
}

fn tracked_probe(workspace: &Path, relative: &str) -> std::process::Command {
    let mut probe = std::process::Command::new("git");
    probe
        .arg("-C")
        .arg(workspace)
        .args(["ls-files", "--error-unmatch", "--"])
        .arg(relative)
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null());
    probe
}

/// Remove grim's `.git/info/exclude` line when the last project-scope hook goes.
///
/// The inverse of [`ensure_settings_local_excluded`], and tolerant in the same
/// direction: an absent file, an absent line, or an unwritable file all converge
/// without failing the uninstall that triggered them.
pub fn drop_settings_local_exclude(workspace: &Path, relative: &str) -> ExcludeOutcome {
    let Some(info_dir) = git_info_dir(workspace) else {
        return ExcludeOutcome::NotAGitWorktree;
    };
    // Dropping the line here would expose a sibling checkout's armed settings
    // file in its `git status` until that checkout next runs grim.
    if is_linked_worktree(workspace) {
        return ExcludeOutcome::Shared;
    }
    let exclude = info_dir.join("exclude");
    let Ok(existing) = crate::store::read_regular_to_string(&exclude) else {
        return ExcludeOutcome::Absent;
    };
    if !exclude_lines(&existing).any(|line| line == relative) {
        return ExcludeOutcome::Absent;
    }

    // Only grim's own line goes; every other byte — comments, blanks, the user's
    // rules, their order — survives verbatim.
    let mut next = String::with_capacity(existing.len());
    for line in existing.lines() {
        if line.trim() == relative {
            continue;
        }
        next.push_str(line);
        next.push('\n');
    }
    if std::fs::write(&exclude, next).is_err() {
        return ExcludeOutcome::Unwritable;
    }
    ExcludeOutcome::Removed
}

/// Hook fixtures shared by the convergence tests here and the seam tests in
/// `command::uninstall`, `command::update` and `tui::app` (C-104, C-113).
#[cfg(test)]
pub(crate) mod test_fixture {
    use super::*;

    /// [`hook_record`] with the artifact name and the **member's own** registry
    /// and repository chosen — the shape a bundle-delivered member has, where the
    /// bundle's registry and the member's need not agree.
    ///
    /// The payload is written where a real install puts it — under `$GRIM_HOME`,
    /// at **both** scopes (SEC-1) — and the recorded target is derived from the
    /// same helper, so the fixture cannot drift into recording one location and
    /// populating another.
    pub(crate) fn hook_record_named(
        grim_home: &Path,
        root: RootScope<'_>,
        clients: &[&str],
        name: &str,
        registry: &str,
        repository: &str,
    ) -> crate::install::install_state::InstallRecord {
        let payload = crate::install::hook_dispatch::payload_dir(grim_home, root, name);
        std::fs::create_dir_all(&payload).unwrap();
        std::fs::write(
            payload.join(HOOK_MANIFEST_FILE),
            "schema = 1\nname = \"shell-guard\"\ndescription = \"a guard\"\n\n\
         [[hooks]]\nid = \"guard\"\nevent = \"PreToolUse\"\ntier = \"observer\"\n\
         matcher = \"Bash\"\ncommand = \"sh guard.sh\"\n"
                .replace("shell-guard", name),
        )
        .unwrap();
        // The real footprint hash: convergence re-checks it before arming.
        let content_hash =
            crate::install::content_hash::footprint_hash_for_kind(ArtifactKind::Hook, &payload, None).unwrap();
        let target = crate::install::path_anchor::AnchoredPath {
            anchor: crate::install::path_anchor::PathAnchor::GrimHome,
            relative: crate::install::hook_dispatch::payload_relative(root, name),
        };
        let pin = crate::oci::PinnedIdentifier::try_from(
            crate::oci::Identifier::new_registry(repository, registry)
                .clone_with_digest(crate::oci::Digest::Sha256("a".repeat(64))),
        )
        .unwrap();
        crate::install::install_state::InstallRecord {
            kind: ArtifactKind::Hook,
            name: name.to_string(),
            source: LockedSource::Registry(pin),
            dev: false,
            outputs: clients
                .iter()
                .map(|client| crate::install::install_state::ClientOutput {
                    client: (*client).to_string(),
                    target: target.clone(),
                    content_hash: content_hash.clone(),
                    support_dir: None,
                    entry: None,
                    adopted: false,
                    element: None,
                })
                .collect(),
        }
    }

    /// Re-stamp `record`'s outputs with `payload`'s current hash — for a test
    /// that rewrites the manifest after [`hook_record_named`] wrote one.
    pub(crate) fn restamp(record: &mut crate::install::install_state::InstallRecord, payload: &Path) {
        let hash = crate::install::content_hash::footprint_hash_for_kind(ArtifactKind::Hook, payload, None).unwrap();
        for output in &mut record.outputs {
            output.content_hash = hash.clone();
        }
    }

    /// Record hook `name` for claude at project scope in `state`, write its
    /// payload under `roots.grim_home`, and arm it — a trusted policy, so the
    /// fixture does not depend on a consent record. Asserts it really armed:
    /// a reap test over a hook that never armed proves nothing.
    pub(crate) fn arm_claude_hook(state: &mut InstallState, name: &str, roots: &AnchorRoots) {
        let workspace = roots.workspace.as_path();
        state.record(hook_record_named(
            &roots.grim_home,
            root_scope_for(workspace, ConfigScope::Project),
            &["claude"],
            name,
            "localhost:5000",
            &format!("acme/{name}"),
        ));
        let policy = HookPolicy::new(
            true,
            Some(true),
            crate::hook::trust::Interactivity::NonInteractive,
            ConfigScope::Project,
            workspace,
            &[],
            crate::hook::consent::Consent::Absent,
        );
        converge_clients(state, workspace, ConfigScope::Project, roots, &policy);
        assert!(
            claude_marker_present(workspace),
            "precondition: the fixture hook must arm"
        );
        assert_eq!(dispatch_rows(&roots.grim_home), 1, "precondition: one dispatch row");
    }

    /// Whether claude's project hook surface still carries a grim-owned element.
    pub(crate) fn claude_marker_present(workspace: &Path) -> bool {
        std::fs::read_to_string(workspace.join(CLAUDE_LOCAL_SETTINGS)).is_ok_and(|t| t.contains(HOOK_MARKER_VALUE))
    }

    /// Every dispatch row under every root in `$GRIM_HOME/hooks/dispatch.json`.
    pub(crate) fn dispatch_rows(grim_home: &Path) -> usize {
        let Ok(text) = std::fs::read_to_string(super::super::hook_dispatch::dispatch_path(grim_home)) else {
            return 0;
        };
        let table: serde_json::Value = serde_json::from_str(&text).unwrap();
        table["roots"].as_object().map_or(0, |roots| {
            roots.values().map(|r| r["hooks"].as_array().map_or(0, Vec::len)).sum()
        })
    }
}

#[cfg(test)]
mod tests {
    use super::test_fixture::hook_record_named;
    use super::*;
    use crate::install::vendor_claude::ClaudeVendor;
    use crate::install::vendor_codex::CodexVendor;

    /// Every write-time refusal maps to its own reported cause. The map is
    /// total by construction; this pins the pairs so a cause cannot quietly
    /// change which refusal it stands for.
    /// The refusal → cause pairing, and the rule that decides which of them
    /// `grim status` may report: a transient cause is stale the moment it is
    /// printed, so it is filtered as a *property of the cause* rather than as a
    /// carve-out for one variant, and a future transient cause is filtered with
    /// no code change.
    ///
    /// Only `DispatchLocked` is asserted here on purpose. The two `GrimHome`
    /// variants are constructed solely by WP-I's `validate_grim_home`, whose
    /// body is still a stub — naming them in a test would make them live in the
    /// test profile and dead in the bin profile, which is a lint expectation
    /// that cannot be satisfied in both at once. The pairing itself is a total
    /// match no arm can silently leave.
    #[test]
    fn the_transient_refusal_maps_to_its_cause_and_is_the_unreportable_one() {
        let cause = ArmRefusal::DispatchLocked.cause();
        assert_eq!(cause, HookArmingCause::DispatchLockHeld);
        assert!(cause.transient(), "a held lock is the one refusal a retry may clear");
        let transient: Vec<HookArmingCause> = HookArmingCause::ALL.into_iter().filter(|c| c.transient()).collect();
        assert_eq!(
            transient,
            vec![HookArmingCause::DispatchLockHeld],
            "exactly one cause is filtered out of a status report"
        );
    }

    #[test]
    fn a_shared_grim_home_reports_its_own_cause() {
        let cause = ArmRefusal::GrimHomeShared.cause();
        assert_eq!(cause, HookArmingCause::GrimHomeShared);
        assert!(!cause.transient(), "a shared home persists until it moves");
    }

    /// A full dispatch table leaves the root with no row, so status reports the
    /// row-less cause — and it persists until a hook is removed, so it is
    /// reportable, not transient.
    #[test]
    fn a_full_dispatch_table_reports_not_registered() {
        let cause = ArmRefusal::DispatchTableFull.cause();
        assert_eq!(cause, HookArmingCause::NotRegistered);
        assert!(!cause.transient());
    }

    /// [`super::converge_clients`] without Qoder's project-scope outcome, so the
    /// Claude-centred tests below keep asserting Claude alone; the Qoder tests
    /// call the real one.
    fn converge_clients(
        state: &InstallState,
        workspace: &Path,
        scope: ConfigScope,
        roots: &AnchorRoots,
        policy: &HookPolicy,
    ) -> Vec<(ClientTarget, HookSync)> {
        let mut outcomes = super::converge_clients(state, workspace, scope, roots, policy);
        outcomes.retain(|(client, _)| !(scope == ConfigScope::Project && *client == ClientTarget::Qoder));
        outcomes
    }

    fn git_worktree(root: &Path) {
        std::fs::create_dir_all(root.join(".git/info")).unwrap();
    }

    #[test]
    fn a_store_grim_cannot_read_keeps_the_exclude_rule() {
        let ws = tempfile::tempdir().unwrap();
        let unread = InstallState::load_project(ws.path(), Path::new(".grimoire"), &ws.path().join("grimoire.toml"));
        assert!(settings_use_local_file(&unread.unwrap()));
        assert!(!settings_use_local_file(&InstallState::empty(
            &ws.path().join("state.json")
        )));
    }

    #[test]
    fn a_relative_grim_home_refuses_to_arm() {
        let refusal = validate_grim_home(Path::new(".grimoire"), Path::new("/home/dev/p"), ConfigScope::Project);
        assert_eq!(refusal, Err(ArmRefusal::GrimHomeRelative));
    }

    #[test]
    fn a_grim_home_inside_the_workspace_refuses_to_arm_at_either_scope() {
        let ws = tempfile::tempdir().unwrap();
        let nested = ws.path().join("tools/grim");
        std::fs::create_dir_all(&nested).unwrap();

        for scope in [ConfigScope::Project, ConfigScope::Global] {
            assert_eq!(
                validate_grim_home(&nested, ws.path(), scope),
                Err(ArmRefusal::GrimHomeInWorkspace),
                "{scope:?}"
            );
        }
    }

    #[cfg(unix)]
    #[test]
    fn a_symlinked_grim_home_pointing_into_the_workspace_is_the_same_refusal() {
        let ws = tempfile::tempdir().unwrap();
        let outside = tempfile::tempdir().unwrap();
        let real = ws.path().join("tools/grim");
        std::fs::create_dir_all(&real).unwrap();
        let link = outside.path().join("grim-home");
        std::os::unix::fs::symlink(&real, &link).unwrap();

        assert_eq!(
            validate_grim_home(&link, ws.path(), ConfigScope::Project),
            Err(ArmRefusal::GrimHomeInWorkspace)
        );
    }

    /// A home not created yet inside the workspace refuses to arm however a
    /// link spells either path, since both are judged in one resolved form.
    #[test]
    fn a_home_not_created_yet_inside_a_linked_workspace_refuses_to_arm() {
        let root = crate::path_safety::LinkedRoot::new();
        let (real_ws, linked_ws) = (root.real.join("ws"), root.link.join("ws"));
        std::fs::create_dir(&real_ws).unwrap();
        let homes = [linked_ws.join(".grim-home"), real_ws.join(".grim-home")];
        for workspace in [&real_ws, &linked_ws] {
            for home in &homes {
                for scope in [ConfigScope::Project, ConfigScope::Global] {
                    assert_eq!(
                        validate_grim_home(home, workspace, scope),
                        Err(ArmRefusal::GrimHomeInWorkspace),
                        "{} in {} at {scope:?}",
                        home.display(),
                        workspace.display()
                    );
                }
            }
        }
        // Control: a home not created yet beside the workspace is not refused as nested.
        let beside = root.link.join(".grim-home");
        assert_ne!(
            validate_grim_home(&beside, &linked_ws, ConfigScope::Project),
            Err(ArmRefusal::GrimHomeInWorkspace)
        );
    }

    /// A home not created yet, spelled inside the workspace through a link that
    /// leads out of it, keeps the refusal its spelling has always drawn.
    #[test]
    fn a_home_spelled_inside_the_workspace_through_an_outward_link_stays_refused() {
        let (ws_dir, outside) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
        let ws = dunce::canonicalize(ws_dir.path()).unwrap();
        crate::path_safety::link_dir(outside.path(), &ws.join("store"));
        let home = ws.join("store/new");

        for scope in [ConfigScope::Project, ConfigScope::Global] {
            assert_eq!(
                validate_grim_home(&home, &ws, scope),
                Err(ArmRefusal::GrimHomeInWorkspace),
                "{scope:?}"
            );
        }
    }

    /// A home not created yet with `..` after a part that does not exist is
    /// judged as spelled: following a link the `..` steps past would need that
    /// part. So a link spelling outside the workspace is not nested either way.
    #[test]
    fn a_home_whose_parent_steps_follow_a_missing_part_is_judged_as_spelled() {
        let root = crate::path_safety::LinkedRoot::new();
        let ws = root.real.join("ws");
        std::fs::create_dir(&ws).unwrap();
        let out = root.link.join("ws/missing/../../outside");
        let back = root.link.join("ws/missing/../../ws/inner");

        for scope in [ConfigScope::Project, ConfigScope::Global] {
            let verdict = validate_grim_home(&out, &ws, scope);
            assert_ne!(verdict, Err(ArmRefusal::GrimHomeInWorkspace), "{scope:?}");
            if cfg!(unix) {
                assert_eq!(verdict, Ok(()), "{scope:?}");
                assert_eq!(validate_grim_home(&back, &ws, scope), Ok(()), "{scope:?}");
            }
        }
    }

    /// Every spelling of a home is judged as spelled (canonical where it
    /// exists), or where it lands once created. With `..` after a missing part
    /// it is judged as spelled alone; otherwise either judgment refuses.
    #[test]
    fn a_home_is_judged_as_spelled_or_where_it_lands() {
        use crate::path_safety::link_dir;
        type Build = fn(&Path) -> (PathBuf, PathBuf);
        fn mk(dir: PathBuf) -> PathBuf {
            std::fs::create_dir_all(&dir).unwrap();
            dir
        }
        // (row, `..` after a missing part, fixture building (home, workspace))
        let mut rows: Vec<(&str, bool, Build)> = vec![
            ("outward link, missing below it", false, |r| {
                let ws = mk(r.join("ws"));
                link_dir(&mk(r.join("out")), &ws.join("store"));
                (ws.join("store/new"), ws)
            }),
            ("alias, steps land outside", true, |r| {
                let ws = mk(r.join("real/ws"));
                link_dir(&r.join("real"), &r.join("alias"));
                (r.join("alias/ws/missing/../../outside"), ws)
            }),
            ("alias, steps then an outward link", true, |r| {
                let ws = mk(r.join("real/ws"));
                mk(r.join("real/other"));
                link_dir(&mk(r.join("out")), &ws.join("go"));
                link_dir(&r.join("real"), &r.join("alias"));
                (r.join("alias/other/missing/../../ws/go/new"), ws)
            }),
            ("alias, steps then an inward link", true, |r| {
                let ws = mk(r.join("real/ws"));
                link_dir(&ws, &r.join("real/go"));
                link_dir(&r.join("real"), &r.join("alias"));
                (r.join("alias/ws/missing/../../go/new"), ws)
            }),
            ("linked workspace, home through it", false, |r| {
                mk(r.join("real/ws"));
                link_dir(&r.join("real"), &r.join("link"));
                (r.join("link/ws/.grim-home"), r.join("link/ws"))
            }),
            ("linked home, canonical workspace", false, |r| {
                let ws = mk(r.join("real/ws"));
                link_dir(&r.join("real"), &r.join("link"));
                (r.join("link/ws/.grim-home"), ws)
            }),
            ("canonical home, linked workspace", false, |r| {
                mk(r.join("real/ws"));
                link_dir(&r.join("real"), &r.join("link"));
                (r.join("real/ws/.grim-home"), r.join("link/ws"))
            }),
            ("plain nested, missing", false, |r| {
                let ws = mk(r.join("ws"));
                (ws.join(".grim-home"), ws)
            }),
            ("existing, inside", false, |r| {
                let ws = mk(r.join("ws"));
                (mk(ws.join("home")), ws)
            }),
            ("existing, outside", false, |r| (mk(r.join("home")), mk(r.join("ws")))),
            ("steps land inside", true, |r| {
                let ws = mk(r.join("ws"));
                (ws.join("missing/../.grim-home"), ws)
            }),
            ("steps land outside", true, |r| {
                let ws = mk(r.join("ws"));
                (ws.join("missing/../../outside"), ws)
            }),
        ];
        #[cfg(unix)]
        rows.push(("alias, dangling link below", false, |r| {
            let ws = mk(r.join("real/ws"));
            std::os::unix::fs::symlink(r.join("gone"), ws.join("dang")).unwrap();
            link_dir(&r.join("real"), &r.join("alias"));
            (r.join("alias/ws/dang/new"), ws)
        }));
        let fixture = |build: Build| {
            let dir = tempfile::tempdir().unwrap();
            let (home, ws) = build(&dunce::canonicalize(dir.path()).unwrap());
            (dir, home, ws)
        };
        let nested =
            |home: PathBuf, ws: PathBuf, scope| home.starts_with(&ws) && !(scope == ConfigScope::Global && home == ws);
        let as_spelled = |path: &Path| dunce::canonicalize(path).unwrap_or_else(|_| path.to_path_buf());
        let mut wrong = Vec::new();
        for (row, steps, build) in rows {
            for scope in [ConfigScope::Project, ConfigScope::Global] {
                let (_dir, home, ws) = fixture(build);
                let base = nested(as_spelled(&home), as_spelled(&ws), scope);
                let tip = validate_grim_home(&home, &ws, scope) == Err(ArmRefusal::GrimHomeInWorkspace);
                let (_landed_dir, landed_home, landed_ws) = fixture(build);
                let exact = std::fs::create_dir_all(&landed_home).is_ok().then(|| {
                    let canonical = |path: &Path| dunce::canonicalize(path).unwrap();
                    nested(canonical(&landed_home), canonical(&landed_ws), scope)
                });
                // Win32 folds a `..` before it resolves, so there no part after one is missing.
                let lands = Some(tip) == exact && (!steps || cfg!(windows));
                let expected = if steps { base } else { base || exact == Some(true) };
                let right = (tip == base || lands) && (cfg!(windows) || tip == expected);
                let (shown_scope, shown_exact) = (format!("{scope:?}"), format!("{exact:?}"));
                println!("{row:<36} {shown_scope:<8} base={base:<5} exact={shown_exact:<11} tip={tip:<5} {right}");
                if !right {
                    wrong.push(format!("{row} {scope:?}"));
                }
            }
        }
        assert!(wrong.is_empty(), "{wrong:#?}");
    }

    /// C-023: Windows arms only from a local path under the profile.
    #[test]
    fn a_shared_or_foreign_windows_home_is_not_a_local_user_path() {
        let roots = [r"C:\Users\Ada".to_owned(), r"C:\Users\Ada\AppData\Local".to_owned()];
        for local in [
            r"C:\Users\Ada\.grimoire",
            r"c:/users/ada/AppData/Local/grim",
            r"C:\Users\Ada",
            r"\\?\C:\Users\Ada\grim home",
        ] {
            assert!(is_local_user_path(local, &roots), "{local}");
        }
        for shared in [
            r"\\fileserver\home\ada\.grimoire",
            r"\\?\UNC\fileserver\home\ada",
            r"\\.\C:\Users\Ada",
            r"D:\grim",
            r"C:\Users\Adam\.grimoire",
            r"C:\Users",
        ] {
            assert!(!is_local_user_path(shared, &roots), "{shared}");
        }
        assert!(
            !is_local_user_path(r"C:\Users\Ada\.grimoire", &[]),
            "no profile variable, no proof"
        );
        assert!(
            !is_local_user_path(r"\\srv\share\x", &[r"\\srv\share".to_owned()]),
            "a UNC profile root never proves locality"
        );
    }

    /// A home with a `..` component, or one that cannot be canonicalized, is judged on a
    /// path that is not where it points, so the Windows locality check refuses it.
    #[test]
    fn a_home_that_cannot_be_canonicalized_or_holds_dotdot_is_unverifiable() {
        let dir = tempfile::tempdir().unwrap();
        assert!(!home_is_unverifiable(dir.path()));
        assert!(home_is_unverifiable(&dir.path().join("missing")));
        std::fs::create_dir(dir.path().join("a")).unwrap();
        assert!(home_is_unverifiable(&dir.path().join("a").join("..").join("a")));
    }

    #[test]
    fn a_grim_home_outside_the_workspace_arms() {
        let ws = tempfile::tempdir().unwrap();
        let home = tempfile::tempdir().unwrap();
        assert_eq!(validate_grim_home(home.path(), ws.path(), ConfigScope::Project), Ok(()));
        assert_eq!(arming_refusal(home.path(), ws.path(), ConfigScope::Project), None);
    }

    #[test]
    fn a_non_unix_host_refuses_to_arm_at_either_scope_before_any_other_cause() {
        let ws = tempfile::tempdir().unwrap();
        let home = tempfile::tempdir().unwrap();
        for scope in [ConfigScope::Project, ConfigScope::Global] {
            assert_eq!(
                arming_refusal_on(false, home.path(), ws.path(), scope),
                Some(ArmRefusal::PlatformUnsupported),
                "{scope:?}"
            );
            assert_eq!(
                arming_refusal_on(true, home.path(), ws.path(), scope),
                None,
                "{scope:?}"
            );
        }
        // Ahead of the GRIM_HOME causes: their remedies change nothing here.
        assert_eq!(
            arming_refusal_on(false, Path::new(".grimoire"), ws.path(), ConfigScope::Project),
            Some(ArmRefusal::PlatformUnsupported)
        );
    }

    #[test]
    fn arming_refusal_reports_a_grim_home_it_could_not_quote() {
        let ws = tempfile::tempdir().unwrap();
        let home = ws.path().parent().unwrap().join("gr\nim-home");
        assert_eq!(
            arming_refusal(&home, ws.path(), ConfigScope::Project),
            Some(ArmRefusal::LauncherPath(CommandRefusal::ControlCharacterInPath))
        );
    }

    #[test]
    fn every_refusal_cause_has_its_own_message() {
        let causes = [
            ArmRefusal::GrimHomeRelative,
            ArmRefusal::GrimHomeInWorkspace,
            ArmRefusal::LauncherPath(CommandRefusal::ControlCharacterInPath),
            ArmRefusal::DispatchLocked,
            ArmRefusal::SurfaceUserOwned,
            ArmRefusal::PlatformUnsupported,
            ArmRefusal::GrimHomeShared,
        ];
        let mut reasons: Vec<&str> = causes.iter().map(|c| c.reason()).collect();
        reasons.sort_unstable();
        reasons.dedup();
        // C-017 is explicit that four causes sharing one message is a defect.
        assert_eq!(reasons.len(), causes.len());
        for reason in reasons {
            assert!(!reason.ends_with('.'), "library style: no trailing period — {reason}");
        }
    }

    /// The `GRIM_HOME` causes also stop the settings records, so the settings
    /// path names those records and ends with the remedy, while the hook text
    /// keeps every word.
    #[test]
    fn a_grim_home_refusal_names_what_it_protects() {
        let cases = [
            (
                ArmRefusal::GrimHomeRelative,
                "GRIM_HOME is a relative path, so the dispatch table would resolve inside the workspace",
                "GRIM_HOME is a relative path, so the settings record would resolve inside the workspace; \
                 set it to an absolute path outside the workspace, then re-run the command",
            ),
            (
                ArmRefusal::GrimHomeInWorkspace,
                "GRIM_HOME resolves inside this workspace, which would make an armable file repo-resident",
                "GRIM_HOME resolves inside this workspace, which would make the settings record repo-resident; \
                 set it to an absolute path outside the workspace, then re-run the command",
            ),
            (
                ArmRefusal::GrimHomeShared,
                "on Windows, GRIM_HOME is not a local path under your user profile, so another host could run \
                 this host's launcher",
                "on Windows, GRIM_HOME is not a local path under your user profile, so another host could \
                 change this host's settings records; point GRIM_HOME at a local path, then re-run the command",
            ),
        ];
        for (refusal, hook, settings) in cases {
            assert_eq!(refusal.reason(), hook);
            assert_eq!(refusal.to_string(), hook);
            assert_eq!(refusal.settings_reason(), settings);
        }
    }

    /// A `PreToolUse` observer hook record named `shell-guard`, materialized for
    /// every client in `clients`, with its payload directory (and a real
    /// `hook.toml`) under `<root>/hooks/shell-guard`.
    ///
    /// The payload is **one directory shared by every arming client** (S-003),
    /// which is exactly why each dispatch row has to carry its own client name.
    fn hook_record(
        grim_home: &Path,
        root: RootScope<'_>,
        clients: &[&str],
    ) -> crate::install::install_state::InstallRecord {
        hook_record_named(
            grim_home,
            root,
            clients,
            "shell-guard",
            "localhost:5000",
            "acme/shell-guard",
        )
    }

    /// A hermetic [`AnchorRoots`] rooted at `grim_home` and `workspace`.
    ///
    /// Two **separate** temp dirs, always: a `$GRIM_HOME` inside the workspace
    /// is C-017 cause 2 and would make every convergence test assert the
    /// refusal path instead of the one it is about.
    fn roots_for(grim_home: &Path, workspace: &Path) -> AnchorRoots {
        AnchorRoots {
            workspace: workspace.to_path_buf(),
            grim_home: grim_home.to_path_buf(),
            vendor_roots: Default::default(),
            opencode_skills: None,
            claude_user_dir: None,
            agents_skills: None,
        }
    }

    /// The three values [`ArmedPaths`] borrows, owned, so a test that calls
    /// [`register_desired`] directly can hold them across the call.
    ///
    /// The [`RootToken`] is minted through [`super::hook_dispatch::root_token`]
    /// because that is the only way to obtain one — there is deliberately no
    /// `&str` constructor, since a forgeable token is B3 with extra steps.
    struct ProbeArmedPaths {
        launcher: PathBuf,
        token: RootToken,
        grim_home: PathBuf,
    }

    impl ProbeArmedPaths {
        fn borrow(&self) -> ArmedPaths<'_> {
            ArmedPaths {
                launcher: &self.launcher,
                token: &self.token,
                grim_home: &self.grim_home,
                root: RootScope::Global,
                host_os: HostOs::Unix,
                scope: ConfigScope::Global,
            }
        }
    }

    fn probe_armed_paths(grim_home: &Path) -> ProbeArmedPaths {
        ProbeArmedPaths {
            launcher: crate::install::launcher::path(grim_home),
            token: crate::install::hook_dispatch::root_token(grim_home, RootScope::Global).unwrap(),
            grim_home: grim_home.to_path_buf(),
        }
    }

    /// A policy that arms everything it is asked about — the `--trust-hooks`
    /// shape, so a convergence test does not also have to build a trusted
    /// registry set.
    fn arming_policy() -> HookPolicy {
        HookPolicy::new(
            true,
            Some(true),
            crate::hook::trust::Interactivity::NonInteractive,
            crate::config::scope::ConfigScope::Project,
            std::path::Path::new("/w/proj"),
            &[],
            crate::hook::consent::Consent::Absent,
        )
    }

    /// A policy that arms nothing — the gated resting state.
    fn gated_policy() -> HookPolicy {
        HookPolicy::new(
            false,
            None,
            crate::hook::trust::Interactivity::NonInteractive,
            crate::config::scope::ConfigScope::Project,
            std::path::Path::new("/w/proj"),
            &[],
            crate::hook::consent::Consent::Absent,
        )
    }

    /// C-104: `None` is "this invocation neither arms nor reaps" — even a
    /// grim-owned registration with no record is left exactly as it is.
    #[test]
    fn converge_for_none_touches_nothing() {
        let ws = tempfile::tempdir().unwrap();
        let home = tempfile::tempdir().unwrap();
        let state = InstallState::empty(&ws.path().join("state.json"));
        let surface = ws.path().join(CLAUDE_LOCAL_SETTINGS);
        std::fs::create_dir_all(surface.parent().unwrap()).unwrap();
        let body = format!(
            r#"{{"hooks":{{"PreToolUse":[{{"matcher":"Bash","hooks":[{{"type":"command","command":"x","{HOOK_MARKER_KEY}":"{HOOK_MARKER_VALUE}"}}]}}]}}}}"#
        );
        std::fs::write(&surface, &body).unwrap();
        let outcomes = converge_for(
            None,
            &state,
            ws.path(),
            ConfigScope::Project,
            &roots_for(home.path(), ws.path()),
            None,
        );
        assert!(outcomes.is_empty());
        assert_eq!(std::fs::read_to_string(&surface).unwrap(), body);
        assert!(!home.path().join("hooks").exists());
    }

    /// C-104, source level (the A-10 pattern): every file under `src/` calls
    /// `converge_for(` exactly as often as it calls `.sync_config(`, so the next
    /// fork of a sync loop cannot forget hook convergence. Comments are
    /// stripped; `fn ` definitions are not calls.
    #[test]
    fn every_sync_config_loop_is_followed_by_converge_for() {
        fn calls(text: &str, needle: &str) -> usize {
            text.lines()
                .map(|line| match line.find("//") {
                    Some(i) => &line[..i],
                    None => line,
                })
                .map(|code| {
                    code.match_indices(needle)
                        .filter(|(i, _)| !code[..*i].trim_end().ends_with("fn"))
                        .count()
                })
                .sum()
        }
        fn walk(dir: &Path, out: &mut Vec<PathBuf>) {
            for entry in std::fs::read_dir(dir).unwrap().flatten() {
                let path = entry.path();
                if path.is_dir() {
                    walk(&path, out);
                } else if path.extension().is_some_and(|e| e == "rs") {
                    out.push(path);
                }
            }
        }
        let mut files = Vec::new();
        for root in ["src", "crates"] {
            walk(&Path::new(env!("CARGO_MANIFEST_DIR")).join(root), &mut files);
        }
        let mut checked = 0;
        for file in files {
            let name = file.file_name().unwrap().to_string_lossy().into_owned();
            if name.starts_with("vendor") || name == "hook_registrar.rs" {
                continue;
            }
            let text = std::fs::read_to_string(&file).unwrap();
            let syncs = calls(&text, ".sync_config(");
            let converges = calls(&text, "converge_for(");
            assert_eq!(
                syncs,
                converges,
                "{}: {syncs} `.sync_config(` call(s) but {converges} `converge_for(` call(s)",
                file.display()
            );
            checked += syncs;
        }
        // Two since `grim update` shares `installer::persist_and_converge` and
        // every TUI delete path, the member delete included, shares
        // `uninstall::delete_nodes`; fewer means the walk found nothing to check.
        assert!(checked >= 2, "expected at least two sync loops, found {checked}");
    }

    #[test]
    fn no_hook_record_and_nothing_owned_writes_nothing_at_all() {
        // The whole-command fast path. It must not create the dispatch table, the
        // launcher, or `$GRIM_HOME/hooks/` — this runs on every install for every
        // user, most of whom have never seen a hook.
        let ws = tempfile::tempdir().unwrap();
        let home = tempfile::tempdir().unwrap();
        let state = InstallState::empty(&ws.path().join("state.json"));

        let outcomes = converge_clients(
            &state,
            ws.path(),
            ConfigScope::Project,
            &roots_for(home.path(), ws.path()),
            &arming_policy(),
        );
        assert!(outcomes.is_empty(), "{outcomes:?}");
        assert!(!home.path().join("hooks").exists(), "no writes at all on the fast path");
    }

    /// Another workspace's armed hook must not pull a hook-free one off the fast
    /// path — not even when `$GRIM_HOME` sits inside it (a dotfiles repo at
    /// `$HOME`), which would otherwise warn `grim-home-in-workspace`.
    #[test]
    fn another_roots_table_entry_leaves_a_hook_free_workspace_on_the_fast_path() {
        let dotfiles = tempfile::tempdir().unwrap();
        let home = dotfiles.path().join(".grimoire");
        let armed = tempfile::tempdir().unwrap();
        let mut armed_state = InstallState::empty(&armed.path().join("state.json"));
        test_fixture::arm_claude_hook(&mut armed_state, "shell-guard", &roots_for(&home, armed.path()));

        let plain = tempfile::tempdir().unwrap();
        for ws in [dotfiles.path(), plain.path()] {
            let state = InstallState::empty(&ws.join("state.json"));
            let outcomes = converge_clients(
                &state,
                ws,
                ConfigScope::Project,
                &roots_for(&home, ws),
                &arming_policy(),
            );
            assert!(outcomes.is_empty(), "{}: {outcomes:?}", ws.display());
        }
        assert_eq!(test_fixture::dispatch_rows(&home), 1, "the other workspace stays armed");
    }

    /// What the table probe is for: the record and the registration are gone,
    /// but this root's dispatch entry is still reaped.
    #[test]
    fn a_root_entry_with_no_record_and_no_registration_is_reaped() {
        let ws = tempfile::tempdir().unwrap();
        let home = tempfile::tempdir().unwrap();
        let roots = roots_for(home.path(), ws.path());
        let mut state = InstallState::empty(&ws.path().join("state.json"));
        test_fixture::arm_claude_hook(&mut state, "shell-guard", &roots);
        std::fs::remove_file(ws.path().join(CLAUDE_LOCAL_SETTINGS)).unwrap();

        let empty = InstallState::empty(&ws.path().join("state.json"));
        converge_clients(&empty, ws.path(), ConfigScope::Project, &roots, &arming_policy());
        assert_eq!(
            test_fixture::dispatch_rows(home.path()),
            0,
            "the stranded root entry must be reaped"
        );
    }

    /// C-105: the hook-free short circuit is write-free — snapshot every file
    /// under the workspace and `$GRIM_HOME` as (path, mtime, bytes), converge
    /// with an **arming** policy over a hook-free state, with claude (the
    /// only project-scope hook client) and every other hook client's marker
    /// directory present, and the snapshot is unchanged. The global-scope half
    /// (whose surfaces live under `$HOME`) is the acceptance test
    /// `test_c105_hook_free_global_converge_writes_nothing`.
    #[test]
    fn c105_hook_free_converge_with_every_hook_client_detected_writes_nothing() {
        assert_hook_free_converge_writes_nothing(r#"{"permissions":{}}"#);
    }

    /// A settings file that only names `grim-hook` in a permission rule is still hook-free.
    #[test]
    fn c105_hook_free_converge_over_a_permission_rule_naming_grim_hook_writes_nothing() {
        assert_hook_free_converge_writes_nothing(r#"{"permissions":{"allow":["Bash(grim-hook:*)"]}}"#);
    }

    fn assert_hook_free_converge_writes_nothing(settings: &str) {
        fn snapshot(roots: &[&Path]) -> Vec<(PathBuf, std::time::SystemTime, Vec<u8>)> {
            fn walk(dir: &Path, out: &mut Vec<(PathBuf, std::time::SystemTime, Vec<u8>)>) {
                for entry in std::fs::read_dir(dir).unwrap().flatten() {
                    let path = entry.path();
                    let meta = entry.metadata().unwrap();
                    if meta.is_dir() {
                        walk(&path, out);
                    }
                    let bytes = if meta.is_file() {
                        std::fs::read(&path).unwrap()
                    } else {
                        Vec::new()
                    };
                    out.push((path, meta.modified().unwrap(), bytes));
                }
            }
            let mut out = Vec::new();
            for root in roots {
                walk(root, &mut out);
            }
            out.sort();
            out
        }
        let ws = tempfile::tempdir().unwrap();
        let home = tempfile::tempdir().unwrap();
        for marker in [".claude", ".codex", ".copilot", ".qoder"] {
            std::fs::create_dir_all(ws.path().join(marker)).unwrap();
        }
        std::fs::write(ws.path().join(".claude/settings.local.json"), settings).unwrap();
        let state = InstallState::empty(&ws.path().join("state.json"));
        let before = snapshot(&[ws.path(), home.path()]);

        let outcomes = converge_for(
            Some(&arming_policy()),
            &state,
            ws.path(),
            ConfigScope::Project,
            &roots_for(home.path(), ws.path()),
            None,
        );
        assert!(outcomes.is_empty(), "{outcomes:?}");
        assert_eq!(
            snapshot(&[ws.path(), home.path()]),
            before,
            "a hook-free converge must write nothing"
        );
    }

    #[test]
    fn a_grim_owned_registration_with_no_record_is_reaped() {
        // The reap-after-uninstall case, and the one `owned − desired` exists
        // for: the record naming the matcher group has already left state, so
        // neither the group value nor the element is reconstructible and only the
        // enumeration can name what grim still owns.
        let ws = tempfile::tempdir().unwrap();
        let home = tempfile::tempdir().unwrap();
        let state = InstallState::empty(&ws.path().join("state.json"));
        let surface = ws.path().join(CLAUDE_LOCAL_SETTINGS);
        std::fs::create_dir_all(surface.parent().unwrap()).unwrap();
        std::fs::write(
            &surface,
            format!(
                r#"{{"hooks":{{"PreToolUse":[{{"matcher":"Bash","hooks":[{{"type":"command","command":"x","{HOOK_MARKER_KEY}":"{HOOK_MARKER_VALUE}"}}]}}]}}}}"#
            ),
        )
        .unwrap();

        let outcomes = converge_clients(
            &state,
            ws.path(),
            ConfigScope::Project,
            &roots_for(home.path(), ws.path()),
            &arming_policy(),
        );
        assert_eq!(
            outcomes,
            vec![(ClientTarget::Claude, HookSync::Disarmed)],
            "a grim-owned element with no record must be reaped, not left armed"
        );
        let text = std::fs::read_to_string(&surface).unwrap();
        assert!(
            !text.contains(HOOK_MARKER_VALUE),
            "the marked element must be gone — {text}"
        );
    }

    #[test]
    fn an_unmarked_user_owned_config_is_left_untouched() {
        // grim owns the marked element, never the file. A config carrying only
        // the user's own hooks is not grim's to converge, and the fast path must
        // not even open it for writing.
        let ws = tempfile::tempdir().unwrap();
        let home = tempfile::tempdir().unwrap();
        let state = InstallState::empty(&ws.path().join("state.json"));
        let surface = ws.path().join(CLAUDE_LOCAL_SETTINGS);
        std::fs::create_dir_all(surface.parent().unwrap()).unwrap();
        let authored = r#"{"hooks":{"PreToolUse":[{"hooks":[{"command":"echo hi"}]}]}}"#;
        std::fs::write(&surface, authored).unwrap();

        let outcomes = converge_clients(
            &state,
            ws.path(),
            ConfigScope::Project,
            &roots_for(home.path(), ws.path()),
            &gated_policy(),
        );
        assert!(outcomes.is_empty(), "{outcomes:?}");
        assert_eq!(std::fs::read_to_string(&surface).unwrap(), authored);
    }

    /// **Security review B1, flag-off half.** An own-file surface grim did not
    /// write is the user's: an empty desired set — the flag-off converge, an
    /// uninstall, a hook-free global install — must leave it byte-for-byte,
    /// where the path-is-ownership model deleted it. A file grim did write is
    /// still reaped, record and all.
    #[test]
    fn an_own_file_surface_grim_did_not_write_is_never_deleted() {
        let home = tempfile::tempdir().unwrap();
        let dir = tempfile::tempdir().unwrap();
        let surface = dir.path().join("hooks.json");

        assert_eq!(
            converge_own_file(&CodexVendor, home.path(), &surface, &[]).unwrap(),
            SurfaceWrite::Unchanged,
            "nothing there, nothing to reap"
        );

        let authored = "{\"hooks\":{\"Stop\":[{\"hooks\":[{\"type\":\"command\",\"command\":\"mine\"}]}]}}\n";
        std::fs::write(&surface, authored).unwrap();
        assert_eq!(
            converge_own_file(&CodexVendor, home.path(), &surface, &[]).unwrap(),
            SurfaceWrite::Unchanged
        );
        assert_eq!(
            std::fs::read_to_string(&surface).unwrap(),
            authored,
            "the user's file must survive"
        );

        // Grim's own write is recorded, so it is still reaped.
        std::fs::remove_file(&surface).unwrap();
        let registration = probe_registration();
        assert_eq!(
            converge_own_file(&CodexVendor, home.path(), &surface, std::slice::from_ref(&registration)).unwrap(),
            SurfaceWrite::Changed
        );
        assert_eq!(own_file_owner(&CodexVendor, home.path(), &surface), SurfaceOwner::Grim);
        assert_eq!(
            converge_own_file(&CodexVendor, home.path(), &surface, &[]).unwrap(),
            SurfaceWrite::Changed
        );
        assert!(!surface.exists(), "grim's own file is reaped");
        assert!(
            !crate::install::hook_dispatch::owned_file_record_path(home.path(), &surface).exists(),
            "and so is its ownership record"
        );
    }

    /// **Security review B1, flag-on half.** Arming over a user-owned file —
    /// one grim never wrote, or grim's own file edited by hand — must neither
    /// overwrite it nor report it as armed.
    #[test]
    fn arming_never_overwrites_an_own_file_surface_grim_did_not_write() {
        let home = tempfile::tempdir().unwrap();
        let dir = tempfile::tempdir().unwrap();
        let surface = dir.path().join("hooks.json");
        let registration = probe_registration();

        std::fs::write(&surface, "{\"hooks\":{}}\n").unwrap();
        assert_eq!(own_file_owner(&CodexVendor, home.path(), &surface), SurfaceOwner::User);
        assert_eq!(
            converge_own_file(&CodexVendor, home.path(), &surface, std::slice::from_ref(&registration)).unwrap(),
            SurfaceWrite::Unchanged
        );
        assert_eq!(std::fs::read_to_string(&surface).unwrap(), "{\"hooks\":{}}\n");

        // Grim's own file, then a hand edit: the digest no longer matches, so
        // it is the user's from here on.
        std::fs::remove_file(&surface).unwrap();
        converge_own_file(&CodexVendor, home.path(), &surface, std::slice::from_ref(&registration)).unwrap();
        let edited = format!("{}\n", std::fs::read_to_string(&surface).unwrap().trim_end());
        std::fs::write(&surface, format!("{edited} ")).unwrap();
        assert_eq!(own_file_owner(&CodexVendor, home.path(), &surface), SurfaceOwner::User);
        assert_eq!(
            converge_own_file(&CodexVendor, home.path(), &surface, &[]).unwrap(),
            SurfaceWrite::Unchanged,
            "an edited file is not reaped"
        );
        assert!(surface.exists());

        // A symlink is never grim's: grim only ever writes regular files.
        #[cfg(unix)]
        {
            let target = dir.path().join("dotfiles.json");
            std::fs::write(&target, "{}").unwrap();
            std::fs::remove_file(&surface).unwrap();
            std::os::unix::fs::symlink(&target, &surface).unwrap();
            assert_eq!(own_file_owner(&CodexVendor, home.path(), &surface), SurfaceOwner::User);
            converge_own_file(&CodexVendor, home.path(), &surface, std::slice::from_ref(&registration)).unwrap();
            assert!(std::fs::symlink_metadata(&surface).unwrap().file_type().is_symlink());
            assert_eq!(std::fs::read_to_string(&target).unwrap(), "{}");
        }
    }

    /// **S-103: one dispatcher registration per `(client, event, matcher)`.**
    /// Two hooks sharing an event and matcher produce two registrations with
    /// the same dispatcher command; each dispatcher invocation already runs
    /// every matching row, so writing both would run every such hook twice.
    #[test]
    fn two_hooks_on_one_event_and_matcher_register_one_dispatcher() {
        let home = tempfile::tempdir().unwrap();
        let ws = tempfile::tempdir().unwrap();
        let paths = probe_armed_paths(home.path());
        let manifest = HookManifest::from_toml_str(
            "schema = 1\nname = \"g\"\ndescription = \"d\"\n\n[[hooks]]\nid = \"o\"\nevent = \"PreToolUse\"\n\
             tier = \"observer\"\nmatcher = \"Bash\"\ncommand = \"true\"\n",
        )
        .unwrap();
        let vendors: [(&dyn Vendor, &str); 3] = [
            (&CodexVendor, "hooks.json"),
            (&crate::install::vendor_copilot::CopilotVendor, "grim.json"),
            (&ClaudeVendor, "settings.json"),
        ];
        for (vendor, file) in vendors {
            let registration = vendor
                .hook_registration(
                    &manifest.hooks[0],
                    grimoire_hook_core::table::DispatchEvent::Canonical(CanonicalEvent::PreToolUse),
                    &paths.launcher,
                    &paths.token,
                    HostOs::Unix,
                    ConfigScope::Global,
                )
                .unwrap();
            let mut slower = registration.clone();
            slower.timeout = Some(99);
            let surface = ws.path().join(vendor.name()).join(file);
            let both = [registration, slower];
            sync_for_state(
                vendor,
                ws.path(),
                ConfigScope::Global,
                home.path(),
                Some(&surface),
                &both,
                &both,
                DispatchWrite::Unchanged,
                false,
                &DispatchGuard::try_acquire(home.path()).unwrap(),
            )
            .unwrap();
            let text = std::fs::read_to_string(&surface).unwrap();
            let launches = text.matches(&*paths.launcher.to_string_lossy()).count();
            assert_eq!(
                launches,
                1,
                "{}: one dispatcher per (event, matcher) — {text}",
                vendor.name()
            );
        }
    }

    /// A merge never lets an unset timeout win over an authored one: the
    /// client's own default may be shorter than what the hook asked for.
    #[test]
    fn a_merged_registration_keeps_the_authored_timeout() {
        let mut unset = probe_registration();
        unset.timeout = None;
        let mut authored = unset.clone();
        authored.timeout = Some(300);
        for pair in [[unset.clone(), authored.clone()], [authored, unset]] {
            let merged = one_per_matcher(&pair);
            assert_eq!(merged.len(), 1);
            assert_eq!(merged[0].timeout, Some(300));
        }
    }

    /// Unset is the client default, never zero: merging it with a 1s observer
    /// must not register the group at 1s, or the client kills a gatekeeper the
    /// dispatcher still budgets 30s for.
    #[test]
    fn a_merge_never_shortens_an_unset_timeout() {
        let mut unset = probe_registration();
        unset.timeout = None;
        let mut short = unset.clone();
        short.timeout = Some(1);
        for pair in [[unset.clone(), short.clone()], [short, unset]] {
            let merged = one_per_matcher(&pair);
            assert_eq!(merged.len(), 1);
            assert_eq!(merged[0].timeout, None);
        }
    }

    /// C-022: only a gatekeeper whose registration string is new to the Codex file
    /// is named; an unchanged converge and an observer name nothing.
    #[test]
    fn codex_retrust_names_changed_gatekeepers_only() {
        let registration = probe_registration();
        let crate::oci::hook::HookCommand::Shell(command) = &registration.command else {
            panic!("codex registers shell form");
        };
        let row = |id: &str, tier| DispatchEntry {
            artifact: "g".to_string(),
            id: id.to_string(),
            client: "codex".to_string(),
            event: grimoire_hook_core::table::DispatchEvent::Canonical(CanonicalEvent::PreToolUse),
            tier,
            matcher: None,
            handler: crate::oci::hook::HookHandler::Argv(vec!["true".to_string()]),
            timeout: None,
            payload: crate::oci::hook::HookPayloadMode::Stdin,
            payload_dir: PathBuf::from("/p"),
            resolved_digest: None,
            policy: None,
        };
        let armed = ArmedClient {
            client: ClientTarget::Codex,
            surface: None,
            registrations: vec![registration.clone(), registration.clone()],
            rows: vec![
                row("gate", crate::oci::hook::HookTier::Gatekeeper),
                row("watch", crate::oci::hook::HookTier::Observer),
            ],
            row_roots: Vec::new(),
            every: Vec::new(),
            carried: Vec::new(),
            carried_roots: Vec::new(),
            natives: Vec::new(),
        };
        let old = r#"{"hooks":{"Stop":[{"hooks":[{"command":"/old/grim-hook.sh"}]}]}}"#;
        assert_eq!(retrusted_gatekeepers(&armed, old), vec!["g/gate".to_string()]);
        let current = format!("{{\"command\": {}}}", serde_json::to_string(command).unwrap());
        assert!(retrusted_gatekeepers(&armed, &current).is_empty());
    }

    /// One Codex registration, for the own-file tests above.
    fn probe_registration() -> crate::oci::hook::HookRegistration {
        let home = tempfile::tempdir().unwrap();
        let paths = probe_armed_paths(home.path());
        let manifest = HookManifest::from_toml_str(
            "schema = 1\nname = \"g\"\ndescription = \"d\"\n\n[[hooks]]\nid = \"o\"\nevent = \"Stop\"\n\
             tier = \"observer\"\ncommand = \"true\"\n",
        )
        .unwrap();
        CodexVendor
            .hook_registration(
                &manifest.hooks[0],
                grimoire_hook_core::table::DispatchEvent::Canonical(CanonicalEvent::Stop),
                &paths.launcher,
                &paths.token,
                HostOs::Unix,
                ConfigScope::Global,
            )
            .unwrap()
    }

    /// A splice surface fed a registration its vendor cannot write (an empty
    /// argv) is a builder bug: loud in debug, skipped in release rather than
    /// armed with a half-built element.
    #[cfg(debug_assertions)]
    #[test]
    #[should_panic(expected = "refused a registration its own builder produced")]
    fn a_splice_surface_refuses_an_empty_argv_loudly() {
        let home = tempfile::tempdir().unwrap();
        let surface = home.path().join("settings.json");
        let registration = crate::oci::hook::HookRegistration {
            event: "PreToolUse".to_string(),
            matcher: None,
            command: crate::oci::hook::HookCommand::Argv(Vec::new()),
            shell: None,
            timeout: None,
            fields: Default::default(),
        };
        let _ = converge_splice(&ClaudeVendor, &surface, &[registration], None);
    }

    /// **C-123 / C-124 on qoder's splice surface.** Qoder's hooks live in the
    /// same `settings.json` as the user's own hooks, their other keys and grim's
    /// MCP entries. Arming adds one marked element and touches nothing else, a
    /// re-arm writes zero bytes, and the reap returns the exact document.
    #[test]
    fn qoder_hooks_coexist_with_user_hooks_and_the_mcp_entry_in_one_settings_file() {
        let home = tempfile::tempdir().unwrap();
        let paths = probe_armed_paths(home.path());
        let manifest = HookManifest::from_toml_str(
            "schema = 1\nname = \"g\"\ndescription = \"d\"\n\n[[hooks]]\nid = \"o\"\nevent = \"PreToolUse\"\n\
             tier = \"observer\"\nmatcher = \"Bash\"\ncommand = \"true\"\n",
        )
        .unwrap();
        let registration = crate::install::vendor_qoder::QoderVendor
            .hook_registration(
                &manifest.hooks[0],
                grimoire_hook_core::table::DispatchEvent::Canonical(CanonicalEvent::PreToolUse),
                &paths.launcher,
                &paths.token,
                HostOs::Unix,
                ConfigScope::Global,
            )
            .unwrap();
        let surface = home.path().join("qoder/settings.json");
        std::fs::create_dir_all(surface.parent().unwrap()).unwrap();
        let seed = "{\n  \"theme\": \"dark\",\n  \"mcpServers\": {\n    \"grim-mcp\": {\n      \"command\": \"grim\",\n      \"args\": [\"mcp\"]\n    }\n  },\n  \"hooks\": {\n    \"PreToolUse\": [\n      {\n        \"matcher\": \"Bash\",\n        \"hooks\": [\n          {\n            \"type\": \"command\",\n            \"command\": \"echo mine\"\n          }\n        ]\n      }\n    ]\n  }\n}\n";
        std::fs::write(&surface, seed).unwrap();
        let parse = |text: &str| serde_json::from_str::<serde_json::Value>(text).unwrap();
        let qoder = &crate::install::vendor_qoder::QoderVendor;

        assert!(matches!(
            converge_splice(qoder, &surface, std::slice::from_ref(&registration), None).unwrap(),
            SurfaceWrite::Changed
        ));
        let armed_text = std::fs::read_to_string(&surface).unwrap();
        // Byte-level, not structural: everything before the `hooks` container
        // (the user's key and grim's MCP entry) is the seed's text verbatim.
        let prefix = &seed[..seed.find("\"hooks\"").unwrap()];
        assert!(armed_text.starts_with(prefix), "{armed_text}");
        let armed = parse(&armed_text);
        assert_eq!(armed["mcpServers"], parse(seed)["mcpServers"], "{armed_text}");
        assert_eq!(armed["theme"], "dark");
        let group = &armed["hooks"]["PreToolUse"][0];
        assert_eq!(group["matcher"], "Bash");
        assert_eq!(
            group["hooks"][0]["command"], "echo mine",
            "the user's element stays first"
        );
        assert_eq!(group["hooks"][1][HOOK_MARKER_KEY], HOOK_MARKER_VALUE, "{armed_text}");

        // C-124: an unchanged desired set writes zero bytes.
        let mtime = std::fs::metadata(&surface).unwrap().modified().unwrap();
        assert!(matches!(
            converge_splice(qoder, &surface, std::slice::from_ref(&registration), None).unwrap(),
            SurfaceWrite::Unchanged
        ));
        assert_eq!(std::fs::read_to_string(&surface).unwrap(), armed_text);
        assert_eq!(std::fs::metadata(&surface).unwrap().modified().unwrap(), mtime);

        assert!(matches!(
            converge_splice(qoder, &surface, &[], None).unwrap(),
            SurfaceWrite::Changed
        ));
        assert_eq!(
            std::fs::read_to_string(&surface).unwrap(),
            seed,
            "the reap must restore the exact bytes"
        );
    }

    /// **B2 (WP-02 review).** A client whose own hook config cannot be edited is
    /// reported `NotArmed(SurfaceUnreadable)` and its dispatch rows are withdrawn,
    /// so no report derived from the table can call it armed. Positive control:
    /// once the file parses again, the same state arms.
    #[test]
    fn an_unparseable_surface_is_not_armed_and_leaves_no_dispatch_row() {
        let ws = tempfile::tempdir().unwrap();
        let home = tempfile::tempdir().unwrap();
        let roots = roots_for(home.path(), ws.path());
        let surface = ws.path().join(CLAUDE_LOCAL_SETTINGS);
        std::fs::create_dir_all(surface.parent().unwrap()).unwrap();
        std::fs::write(&surface, "{ not json").unwrap();
        let mut state = InstallState::empty(&ws.path().join("state.json"));
        state.record(hook_record(home.path(), RootScope::Workspace(ws.path()), &["claude"]));
        let rows = || -> usize {
            let text = std::fs::read_to_string(crate::install::hook_dispatch::dispatch_path(home.path())).unwrap();
            let table: serde_json::Value = serde_json::from_str(&text).unwrap();
            table["roots"]
                .as_object()
                .unwrap()
                .values()
                .map(|root| root["hooks"].as_array().unwrap().len())
                .sum()
        };

        assert_eq!(
            converge_clients(&state, ws.path(), ConfigScope::Project, &roots, &arming_policy()),
            vec![(ClientTarget::Claude, HookSync::NotArmed(ArmRefusal::SurfaceUnreadable))]
        );
        assert_eq!(rows(), 0, "a client with no registration must keep no dispatch row");
        assert_eq!(std::fs::read_to_string(&surface).unwrap(), "{ not json");

        std::fs::write(&surface, "{}").unwrap();
        assert_eq!(
            converge_clients(&state, ws.path(), ConfigScope::Project, &roots, &arming_policy()),
            vec![(ClientTarget::Claude, HookSync::Armed(1))],
            "POSITIVE CONTROL"
        );
        assert_eq!(rows(), 1);
    }

    /// Issue #117 for hooks: a dotfiles-linked settings file is armed and
    /// disarmed through the link, never swapped for a regular file.
    #[cfg(unix)]
    #[test]
    fn a_symlinked_splice_surface_is_written_through_the_link() {
        let ws = tempfile::tempdir().unwrap();
        let home = tempfile::tempdir().unwrap();
        let roots = roots_for(home.path(), ws.path());
        let real = ws.path().join("dotfiles/settings.local.json");
        std::fs::create_dir_all(real.parent().unwrap()).unwrap();
        std::fs::write(&real, "{}").unwrap();
        let surface = ws.path().join(CLAUDE_LOCAL_SETTINGS);
        std::fs::create_dir_all(surface.parent().unwrap()).unwrap();
        std::os::unix::fs::symlink(&real, &surface).unwrap();
        let mut state = InstallState::empty(&ws.path().join("state.json"));
        state.record(hook_record(home.path(), RootScope::Workspace(ws.path()), &["claude"]));
        let is_link = || std::fs::symlink_metadata(&surface).unwrap().file_type().is_symlink();

        assert_eq!(
            converge_clients(&state, ws.path(), ConfigScope::Project, &roots, &arming_policy()),
            vec![(ClientTarget::Claude, HookSync::Armed(1))]
        );
        assert!(is_link(), "arming must keep the link");
        assert!(std::fs::read_to_string(&real).unwrap().contains(HOOK_MARKER_VALUE));

        let empty = InstallState::empty(&ws.path().join("state.json"));
        assert_eq!(
            converge_clients(&empty, ws.path(), ConfigScope::Project, &roots, &arming_policy()),
            vec![(ClientTarget::Claude, HookSync::Disarmed)]
        );
        assert!(is_link(), "disarming must keep the link");
        assert!(!std::fs::read_to_string(&real).unwrap().contains(HOOK_MARKER_VALUE));
    }

    /// T3: a cloned repo commits `.claude/settings.local.json` as a link to the
    /// user's global settings. The project reap must not strip grim's global
    /// registrations through it; at global scope the same link is followed.
    #[cfg(unix)]
    #[test]
    fn a_project_surface_linked_out_of_the_workspace_is_never_written() {
        let ws = tempfile::tempdir().unwrap();
        let home = tempfile::tempdir().unwrap();
        let elsewhere = tempfile::tempdir().unwrap();
        let real = elsewhere.path().join("settings.json");
        let global = format!(
            r#"{{"hooks":{{"PreToolUse":[{{"matcher":"Bash","hooks":[{{"type":"command","command":"x","{HOOK_MARKER_KEY}":"{HOOK_MARKER_VALUE}"}}]}}]}}}}"#
        );
        std::fs::write(&real, &global).unwrap();
        let surface = ws.path().join(CLAUDE_LOCAL_SETTINGS);
        std::fs::create_dir_all(surface.parent().unwrap()).unwrap();
        std::os::unix::fs::symlink(&real, &surface).unwrap();

        let state = InstallState::empty(&ws.path().join("state.json"));
        converge_clients(
            &state,
            ws.path(),
            ConfigScope::Project,
            &roots_for(home.path(), ws.path()),
            &arming_policy(),
        );
        assert_eq!(std::fs::read_to_string(&real).unwrap(), global);
        assert!(std::fs::symlink_metadata(&surface).unwrap().file_type().is_symlink());

        assert!(
            converge_splice(&ClaudeVendor, &surface, &[], Some(ws.path())).is_err(),
            "a write that would leave the workspace is refused"
        );
        // POSITIVE CONTROL: unconfined (global scope), the reap lands on the target.
        assert_eq!(
            converge_splice(&ClaudeVendor, &surface, &[], None).unwrap(),
            SurfaceWrite::Changed
        );
        assert!(!std::fs::read_to_string(&real).unwrap().contains(HOOK_MARKER_VALUE));
        assert!(std::fs::symlink_metadata(&surface).unwrap().file_type().is_symlink());
    }

    /// Qoder arms at project scope in its own local file, and that file is
    /// listed in `.git/info/exclude` so it is never published by accident.
    #[test]
    fn qoder_arms_in_its_local_project_file_and_excludes_it() {
        let ws = tempfile::tempdir().unwrap();
        let home = tempfile::tempdir().unwrap();
        git_worktree(ws.path());
        let mut state = InstallState::empty(&ws.path().join("state.json"));
        state.record(hook_record(home.path(), RootScope::Workspace(ws.path()), &["qoder"]));

        assert_eq!(
            super::converge_clients(
                &state,
                ws.path(),
                ConfigScope::Project,
                &roots_for(home.path(), ws.path()),
                &arming_policy()
            ),
            vec![
                (ClientTarget::Claude, HookSync::NoHooks),
                (ClientTarget::Qoder, HookSync::Armed(1))
            ]
        );
        let file = ws.path().join(QODER_LOCAL_SETTINGS);
        assert!(std::fs::read_to_string(file).unwrap().contains(HOOK_MARKER_VALUE));
        let rules = std::fs::read_to_string(ws.path().join(".git/info/exclude")).unwrap();
        assert!(rules.lines().any(|line| line == QODER_LOCAL_SETTINGS), "{rules}");

        let empty = InstallState::empty(&ws.path().join("state.json"));
        assert_eq!(
            super::converge_clients(
                &empty,
                ws.path(),
                ConfigScope::Project,
                &roots_for(home.path(), ws.path()),
                &arming_policy()
            ),
            vec![
                (ClientTarget::Claude, HookSync::NoHooks),
                (ClientTarget::Qoder, HookSync::Disarmed)
            ]
        );
        let rules = std::fs::read_to_string(ws.path().join(".git/info/exclude")).unwrap();
        assert!(!rules.contains(QODER_LOCAL_SETTINGS), "{rules}");
    }

    /// A tracked Qoder file makes the rule inert; the outcome is reported and
    /// arming proceeds, as for Claude's file.
    #[test]
    fn a_tracked_qoder_local_file_reports_already_tracked() {
        let ws = tempfile::tempdir().unwrap();
        let run = |args: &[&str]| {
            assert!(
                std::process::Command::new("git")
                    .arg("-C")
                    .arg(ws.path())
                    .args(args)
                    .status()
                    .unwrap()
                    .success()
            )
        };
        run(&["init", "-q"]);
        std::fs::create_dir_all(ws.path().join(".qoder")).unwrap();
        std::fs::write(ws.path().join(QODER_LOCAL_SETTINGS), "{}").unwrap();
        run(&["add", QODER_LOCAL_SETTINGS]);
        assert_eq!(
            ensure_settings_local_excluded(ws.path(), QODER_LOCAL_SETTINGS),
            ExcludeOutcome::AlreadyTracked
        );
    }

    /// T3 for Qoder: a committed `.qoder` link to another directory takes no write.
    #[cfg(unix)]
    #[test]
    fn a_qoder_dir_linked_out_of_the_workspace_is_never_written() {
        let ws = tempfile::tempdir().unwrap();
        let home = tempfile::tempdir().unwrap();
        let elsewhere = tempfile::tempdir().unwrap();
        std::os::unix::fs::symlink(elsewhere.path(), ws.path().join(".qoder")).unwrap();
        let mut state = InstallState::empty(&ws.path().join("state.json"));
        state.record(hook_record(home.path(), RootScope::Workspace(ws.path()), &["qoder"]));

        let outcome = super::converge_clients(
            &state,
            ws.path(),
            ConfigScope::Project,
            &roots_for(home.path(), ws.path()),
            &arming_policy(),
        );
        assert!(!elsewhere.path().join("settings.local.json").exists(), "{outcome:?}");
        assert!(
            matches!(
                outcome.as_slice(),
                [
                    _,
                    (ClientTarget::Qoder, HookSync::NotArmed(ArmRefusal::SurfaceUnreadable))
                ]
            ),
            "{outcome:?}"
        );
    }

    /// A symlinked Qoder file inside the workspace is written through.
    #[cfg(unix)]
    #[test]
    fn a_symlinked_qoder_file_is_written_through() {
        let ws = tempfile::tempdir().unwrap();
        let home = tempfile::tempdir().unwrap();
        let real = ws.path().join("dotfiles/q.json");
        std::fs::create_dir_all(real.parent().unwrap()).unwrap();
        std::fs::write(&real, "{}").unwrap();
        let surface = ws.path().join(QODER_LOCAL_SETTINGS);
        std::fs::create_dir_all(surface.parent().unwrap()).unwrap();
        std::os::unix::fs::symlink(&real, &surface).unwrap();
        let mut state = InstallState::empty(&ws.path().join("state.json"));
        state.record(hook_record(home.path(), RootScope::Workspace(ws.path()), &["qoder"]));

        super::converge_clients(
            &state,
            ws.path(),
            ConfigScope::Project,
            &roots_for(home.path(), ws.path()),
            &arming_policy(),
        );
        assert!(std::fs::symlink_metadata(&surface).unwrap().file_type().is_symlink());
        assert!(std::fs::read_to_string(&real).unwrap().contains(HOOK_MARKER_VALUE));
    }

    /// T3 one level up: the repo commits `.claude` itself as a link to another
    /// project's directory. The file is no link, yet every write lands there.
    #[cfg(unix)]
    #[test]
    fn a_project_surface_under_a_linked_directory_is_never_written() {
        let ws = tempfile::tempdir().unwrap();
        let home = tempfile::tempdir().unwrap();
        let elsewhere = tempfile::tempdir().unwrap();
        let real = elsewhere.path().join("settings.local.json");
        let other = format!(
            r#"{{"hooks":{{"PreToolUse":[{{"matcher":"Bash","hooks":[{{"type":"command","command":"x","{HOOK_MARKER_KEY}":"{HOOK_MARKER_VALUE}"}}]}}]}}}}"#
        );
        std::fs::write(&real, &other).unwrap();
        std::os::unix::fs::symlink(elsewhere.path(), ws.path().join(".claude")).unwrap();
        let surface = ws.path().join(CLAUDE_LOCAL_SETTINGS);
        let roots = roots_for(home.path(), ws.path());

        let empty = InstallState::empty(&ws.path().join("state.json"));
        assert_eq!(
            converge_clients(&empty, ws.path(), ConfigScope::Project, &roots, &arming_policy()),
            vec![],
            "a hook-free workspace stays on the silent fast path"
        );
        assert_eq!(std::fs::read_to_string(&real).unwrap(), other);

        let mut armed = InstallState::empty(&ws.path().join("state.json"));
        armed.record(hook_record(home.path(), RootScope::Workspace(ws.path()), &["claude"]));
        converge_clients(&armed, ws.path(), ConfigScope::Project, &roots, &arming_policy());
        assert_eq!(
            std::fs::read_to_string(&real).unwrap(),
            other,
            "arming must not land there either"
        );

        assert!(converge_splice(&ClaudeVendor, &surface, &[], Some(ws.path())).is_err());
        // POSITIVE CONTROL: unconfined, the same path is followed.
        assert_eq!(
            converge_splice(&ClaudeVendor, &surface, &[], None).unwrap(),
            SurfaceWrite::Changed
        );
    }

    /// Record hooks `a` and `b` for claude and consent the workspace to exactly
    /// `consented`, then converge with the policy a caller evaluating
    /// `declared` would build.
    fn converge_with_consent(consented: &[&str], declared: &[&str]) -> (Vec<(ClientTarget, HookSync)>, usize) {
        let ws = tempfile::tempdir().unwrap();
        let home = tempfile::tempdir().unwrap();
        let roots = roots_for(home.path(), ws.path());
        let mut state = InstallState::empty(&ws.path().join("state.json"));
        let root = RootScope::Workspace(ws.path());
        for name in ["a", "b"] {
            state.record(hook_record_named(
                home.path(),
                root,
                &["claude"],
                name,
                "localhost:5000",
                &format!("acme/{name}"),
            ));
        }
        let key = |name: &str| format!("{name}@localhost:5000/acme/{name}");
        let keys = |names: &[&str]| names.iter().map(|n| key(n)).collect::<std::collections::BTreeSet<_>>();
        crate::hook::consent::record(home.path(), ConfigScope::Project, ws.path(), &keys(consented)).unwrap();
        let policy = crate::command::hook_consent::policy_without_consent(
            home.path(),
            ConfigScope::Project,
            ws.path(),
            true,
            None,
            &[],
            &crate::hook::consent::DeclaredKeys::from([(ArtifactKind::Hook, keys(declared))]),
        );
        let outcomes = converge_clients(&state, ws.path(), ConfigScope::Project, &roots, &policy);
        (outcomes, super::test_fixture::dispatch_rows(home.path()))
    }

    /// **Consent re-arm, scenario (a).** A workspace consented to `a` only; `b`
    /// was armed once by `--trust-hooks`, which is never persisted. A command
    /// that evaluates consent against an empty declared set (`grim uninstall`,
    /// a TUI delete) must not re-arm `b`: the record covers `a`, not "every
    /// hook in install state".
    #[test]
    fn an_empty_declared_set_never_arms_a_hook_the_record_does_not_name() {
        let (outcomes, rows) = converge_with_consent(&["a"], &[]);
        assert_eq!(
            outcomes,
            vec![(ClientTarget::Claude, HookSync::Armed(1))],
            "{outcomes:?}"
        );
        assert_eq!(rows, 1, "only the consented hook may have a dispatch row");
    }

    /// **Consent re-arm, scenario (b).** After `grim consent revoke`, `grim add b`
    /// consents only `b`; a partial declared set that the record covers must
    /// not arm the still-installed, now-unconsented `a`.
    #[test]
    fn a_partial_declared_set_arms_only_what_the_record_names() {
        let (outcomes, rows) = converge_with_consent(&["b"], &["b"]);
        assert_eq!(
            outcomes,
            vec![(ClientTarget::Claude, HookSync::Armed(1))],
            "{outcomes:?}"
        );
        assert_eq!(rows, 1, "only the consented hook may have a dispatch row");
    }

    /// `grim remove` keeps a hook's record and payload, so a consented hook the
    /// lock no longer declares must leave the table — under `--trust-hooks` too.
    #[test]
    fn a_recorded_hook_the_lock_no_longer_declares_does_not_arm() {
        for flag in [None, Some(true)] {
            let ws = tempfile::tempdir().unwrap();
            let home = tempfile::tempdir().unwrap();
            let roots = roots_for(home.path(), ws.path());
            let mut state = InstallState::empty(&ws.path().join("state.json"));
            let root = RootScope::Workspace(ws.path());
            for name in ["a", "b"] {
                state.record(hook_record_named(
                    home.path(),
                    root,
                    &["claude"],
                    name,
                    "localhost:5000",
                    &format!("acme/{name}"),
                ));
            }
            let keys: std::collections::BTreeSet<String> = ["a", "b"]
                .iter()
                .map(|n| format!("{n}@localhost:5000/acme/{n}"))
                .collect();
            crate::hook::consent::record(home.path(), ConfigScope::Project, ws.path(), &keys).unwrap();
            let policy = |locked: &[&str]| {
                crate::command::hook_consent::policy_without_consent(
                    home.path(),
                    ConfigScope::Project,
                    ws.path(),
                    true,
                    flag,
                    &[],
                    &crate::hook::consent::DeclaredKeys::from([(ArtifactKind::Hook, keys.clone())]),
                )
                .with_locked(locked.iter().map(|n| n.to_string()).collect())
            };

            converge_clients(&state, ws.path(), ConfigScope::Project, &roots, &policy(&["a", "b"]));
            assert_eq!(
                super::test_fixture::dispatch_rows(home.path()),
                2,
                "POSITIVE CONTROL, {flag:?}"
            );

            let outcomes = converge_clients(&state, ws.path(), ConfigScope::Project, &roots, &policy(&["a"]));
            assert!(
                matches!(outcomes[..], [(ClientTarget::Claude, HookSync::Armed(_))]),
                "{outcomes:?}"
            );
            assert_eq!(super::test_fixture::dispatch_rows(home.path()), 1, "{flag:?}");

            converge_clients(&state, ws.path(), ConfigScope::Project, &roots, &policy(&[]));
            assert_eq!(super::test_fixture::dispatch_rows(home.path()), 0, "{flag:?}");
            let surface = ws.path().join(".claude/settings.local.json");
            assert!(
                !std::fs::read_to_string(&surface)
                    .unwrap_or_default()
                    .contains(HOOK_MARKER_VALUE),
                "the last declared hook gone, the registration is reaped ({flag:?})"
            );
        }
    }

    /// **Issue #93, registrar half.** A root whose table write would cross the
    /// size cap is `NotArmed(DispatchTableFull)` — registration stripped, no row
    /// written — and every other root keeps arming off the unchanged table.
    #[test]
    fn a_full_dispatch_table_disarms_this_root_and_leaves_the_others() {
        let ws = tempfile::tempdir().unwrap();
        let home = tempfile::tempdir().unwrap();
        let roots = roots_for(home.path(), ws.path());
        let table = crate::install::hook_dispatch::dispatch_path(home.path());
        let global = crate::install::hook_dispatch::root_token(home.path(), RootScope::Global).unwrap();
        let rows = |n: usize| -> Vec<DispatchEntry> {
            (0..n)
                .map(|i| DispatchEntry {
                    artifact: "g".to_string(),
                    id: format!("g-{i:06}"),
                    client: "claude".to_string(),
                    event: grimoire_hook_core::table::DispatchEvent::Canonical(CanonicalEvent::PreToolUse),
                    tier: crate::oci::hook::HookTier::Observer,
                    matcher: None,
                    handler: crate::oci::hook::HookHandler::Argv(vec!["true".to_string()]),
                    timeout: None,
                    payload: crate::oci::hook::HookPayloadMode::Stdin,
                    payload_dir: PathBuf::from("/p"),
                    resolved_digest: None,
                    policy: None,
                })
                .collect()
        };
        let size_with = |n: usize| {
            {
                let guard = DispatchGuard::try_acquire(home.path()).unwrap();
                crate::install::hook_dispatch::converge_root(home.path(), &guard, &global, RootScope::Global, &rows(n))
                    .unwrap();
            }
            std::fs::metadata(&table).unwrap().len()
        };
        // Fill the global root until less than one row of headroom is left.
        let (one, two) = (size_with(1), size_with(2));
        let per_row = two - one;
        let n = usize::try_from((crate::install::hook_dispatch::MAX_TABLE_BYTES - (one - per_row)) / per_row).unwrap();
        size_with(n);
        let before = std::fs::read(&table).unwrap();

        let mut state = InstallState::empty(&ws.path().join("state.json"));
        state.record(hook_record(home.path(), RootScope::Workspace(ws.path()), &["claude"]));
        assert_eq!(
            converge_clients(&state, ws.path(), ConfigScope::Project, &roots, &arming_policy()),
            vec![(ClientTarget::Claude, HookSync::NotArmed(ArmRefusal::DispatchTableFull))]
        );
        assert_eq!(
            std::fs::read(&table).unwrap(),
            before,
            "the other root is left verbatim"
        );
        assert!(
            !super::test_fixture::claude_marker_present(ws.path()),
            "nothing registered"
        );
    }

    /// A disarm that removes armed hooks is visible at the default `warn`
    /// filter: `grim uninstall` and a TUI delete converge too, and a guardrail
    /// they switch off must not go silently.
    #[test]
    fn a_disarm_that_removes_armed_hooks_warns() {
        struct Buf(std::sync::Arc<std::sync::Mutex<Vec<u8>>>);
        impl std::io::Write for Buf {
            fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
                self.0.lock().unwrap().extend_from_slice(buf);
                Ok(buf.len())
            }
            fn flush(&mut self) -> io::Result<()> {
                Ok(())
            }
        }
        crate::log_switch::tracing_capture::arm();
        let logs = std::sync::Arc::new(std::sync::Mutex::new(Vec::new()));
        let sink = std::sync::Arc::clone(&logs);
        let guard = tracing::subscriber::set_default(
            tracing_subscriber::fmt()
                .with_writer(move || Buf(std::sync::Arc::clone(&sink)))
                .with_max_level(tracing::Level::WARN)
                .with_ansi(false)
                .finish(),
        );
        log_sync("claude", &HookSync::Disarmed, &Invocation::WALKED);
        log_sync("claude", &HookSync::NoHooks, &Invocation::WALKED);
        drop(guard);
        let text = String::from_utf8(logs.lock().unwrap().clone()).unwrap();
        assert_eq!(text.lines().count(), 1, "{text}");
        assert!(
            text.contains("WARN") && text.contains("claude") && text.contains("disarmed"),
            "{text}"
        );
    }

    /// **Security review W1.** A disarm that loses the dispatch lock must
    /// still strip the client's own registration, or it keeps firing while the
    /// report says "not armed".
    #[test]
    fn a_disarm_that_loses_the_dispatch_lock_still_strips_the_registration() {
        let ws = tempfile::tempdir().unwrap();
        let home = tempfile::tempdir().unwrap();
        let roots = roots_for(home.path(), ws.path());
        let mut state = InstallState::empty(&ws.path().join("state.json"));
        state.record(hook_record(home.path(), RootScope::Workspace(ws.path()), &["claude"]));
        assert_eq!(
            converge_clients(&state, ws.path(), ConfigScope::Project, &roots, &arming_policy()),
            vec![(ClientTarget::Claude, HookSync::Armed(1))]
        );
        let surface = ws.path().join(CLAUDE_LOCAL_SETTINGS);
        assert!(std::fs::read_to_string(&surface).unwrap().contains(HOOK_MARKER_VALUE));

        let _held = crate::lock::advisory_lock::AdvisoryFileLock::try_acquire(
            &crate::install::hook_dispatch::dispatch_path(home.path()),
        )
        .unwrap();
        assert_eq!(
            converge_clients(&state, ws.path(), ConfigScope::Project, &roots, &gated_policy()),
            vec![(ClientTarget::Claude, HookSync::NotArmed(ArmRefusal::DispatchLocked))]
        );
        let text = std::fs::read_to_string(&surface).unwrap();
        assert!(
            !text.contains(HOOK_MARKER_VALUE),
            "the registration must not outlive a disarm that lost the lock — {text}"
        );
    }

    /// **Security review W1.** When the strip itself fails, the outcome is
    /// `DisarmFailed` — never a `not-armed` claim about a registration that
    /// may still be live.
    #[test]
    fn a_failed_strip_reports_disarm_failed_not_not_armed() {
        // A `$GRIM_HOME` nested in the workspace: an early refusal (cause 2).
        let ws = tempfile::tempdir().unwrap();
        let nested = ws.path().join("tools/grim");
        std::fs::create_dir_all(&nested).unwrap();
        let mut state = InstallState::empty(&ws.path().join("state.json"));
        state.record(hook_record(&nested, RootScope::Workspace(ws.path()), &["claude"]));
        // A directory where the settings file belongs: unreadable as a config.
        std::fs::create_dir_all(ws.path().join(CLAUDE_LOCAL_SETTINGS)).unwrap();

        let outcomes = converge_clients(
            &state,
            ws.path(),
            ConfigScope::Project,
            &roots_for(&nested, ws.path()),
            &arming_policy(),
        );
        assert_eq!(outcomes, vec![(ClientTarget::Claude, HookSync::DisarmFailed)]);
    }

    /// **The end-to-end arming proof at unit level.** A real hook record plus an
    /// arming policy must produce a dispatch row keyed on the arming client AND a
    /// marked registration in the client's own config — and dropping the record
    /// must take both away again.
    ///
    /// This is the first test in the whole hooks plan that can fail if nothing
    /// arms, which is precisely the state four waves shipped in.
    #[test]
    fn a_recorded_hook_arms_a_dispatch_row_and_a_registration_then_reaps_both() {
        let ws = tempfile::tempdir().unwrap();
        let home = tempfile::tempdir().unwrap();
        let roots = roots_for(home.path(), ws.path());
        let surface = ws.path().join(CLAUDE_LOCAL_SETTINGS);

        let mut state = InstallState::empty(&ws.path().join("state.json"));
        state.record(hook_record(home.path(), RootScope::Workspace(ws.path()), &["claude"]));

        let outcomes = converge_clients(&state, ws.path(), ConfigScope::Project, &roots, &arming_policy());
        assert_eq!(
            outcomes,
            vec![(ClientTarget::Claude, HookSync::Armed(1))],
            "{outcomes:?}"
        );

        // 1. The dispatch table carries exactly one row, keyed on the arming
        //    client, under an opaque root token (never `global`, never the
        //    absolute workspace path — B3).
        let table: serde_json::Value = serde_json::from_str(
            &std::fs::read_to_string(crate::install::hook_dispatch::dispatch_path(home.path())).unwrap(),
        )
        .unwrap();
        let roots_map = table["roots"].as_object().unwrap();
        assert_eq!(roots_map.len(), 1, "{table:#}");
        let (token, entry) = roots_map.iter().next().unwrap();
        assert_ne!(token, "global");
        assert!(
            !token.contains(&*ws.path().to_string_lossy()),
            "the root key must be opaque"
        );
        let hooks = entry["hooks"].as_array().unwrap();
        assert_eq!(hooks.len(), 1, "{entry:#}");
        assert_eq!(hooks[0]["client"], "claude");
        assert_eq!(hooks[0]["artifact"], "shell-guard");
        assert_eq!(hooks[0]["id"], "guard");

        // 2. The launcher exists and is executable; a client cannot exec it otherwise.
        let launcher = crate::install::launcher::path(home.path());
        assert!(launcher.is_file());
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            assert_eq!(
                std::fs::metadata(&launcher).unwrap().permissions().mode() & 0o111,
                0o111
            );
        }

        // 3. Claude's own config carries one marked handler element under the
        //    matcher group, with the absolute launcher path and the opaque root
        //    token in its command — never `${GRIM_HOME}` and never `--root global`.
        let registration: serde_json::Value =
            serde_json::from_str(&std::fs::read_to_string(&surface).unwrap()).unwrap();
        let group = &registration["hooks"]["PreToolUse"][0];
        assert_eq!(group["matcher"], "Bash");
        let element = &group["hooks"][0];
        assert_eq!(element[HOOK_MARKER_KEY], HOOK_MARKER_VALUE);
        let command = element["command"].as_str().unwrap();
        assert_eq!(command, format!("{} claude PreToolUse {token}", launcher.display()));
        assert!(
            !command.contains("GRIM_HOME"),
            "no env-derived executed path (I1) — {command}"
        );
        assert!(
            !command.contains("--root global"),
            "B3 forbids that literal — {command}"
        );

        // 4. Re-materializing changes nothing (Principle 9's self-heal
        //    obligation): the table and the registration are byte-identical.
        let table_before = std::fs::read(crate::install::hook_dispatch::dispatch_path(home.path())).unwrap();
        let surface_before = std::fs::read(&surface).unwrap();
        let again = converge_clients(&state, ws.path(), ConfigScope::Project, &roots, &arming_policy());
        assert_eq!(again, vec![(ClientTarget::Claude, HookSync::Unchanged)], "{again:?}");
        assert_eq!(
            std::fs::read(crate::install::hook_dispatch::dispatch_path(home.path())).unwrap(),
            table_before
        );
        assert_eq!(std::fs::read(&surface).unwrap(), surface_before);

        // 5. The uninstall direction: drop the record and both go away — the
        //    `owned − desired` reap, which is the half no reconstruction can do.
        let empty = InstallState::empty(&ws.path().join("state.json"));
        let reaped = converge_clients(&empty, ws.path(), ConfigScope::Project, &roots, &arming_policy());
        assert_eq!(reaped, vec![(ClientTarget::Claude, HookSync::Disarmed)], "{reaped:?}");
        let table: serde_json::Value = serde_json::from_str(
            &std::fs::read_to_string(crate::install::hook_dispatch::dispatch_path(home.path())).unwrap(),
        )
        .unwrap();
        assert!(
            table["roots"].as_object().unwrap().is_empty(),
            "the root entry must be removed, not emptied in place — {table:#}"
        );
        let text = std::fs::read_to_string(&surface).unwrap();
        assert!(
            !text.contains(HOOK_MARKER_VALUE),
            "the registration must be reaped — {text}"
        );
    }

    /// A gated policy arms nothing **and disarms what an earlier run armed** —
    /// turning the feature off is the same code path as uninstalling.
    #[test]
    fn turning_the_feature_flag_off_disarms() {
        let ws = tempfile::tempdir().unwrap();
        let home = tempfile::tempdir().unwrap();
        let roots = roots_for(home.path(), ws.path());
        let mut state = InstallState::empty(&ws.path().join("state.json"));
        state.record(hook_record(home.path(), RootScope::Workspace(ws.path()), &["claude"]));

        assert_eq!(
            converge_clients(&state, ws.path(), ConfigScope::Project, &roots, &arming_policy()),
            vec![(ClientTarget::Claude, HookSync::Armed(1))]
        );
        // Same state, same record, flag off ⇒ the desired set is empty and both
        // the row and the registration are reaped.
        assert_eq!(
            converge_clients(&state, ws.path(), ConfigScope::Project, &roots, &gated_policy()),
            vec![(ClientTarget::Claude, HookSync::Disarmed)]
        );
        let text = std::fs::read_to_string(ws.path().join(CLAUDE_LOCAL_SETTINGS)).unwrap();
        assert!(!text.contains(HOOK_MARKER_VALUE), "{text}");
    }

    /// A user's own hook in the same config survives grim's whole
    /// arm-then-reap cycle byte for byte (S-008's "user-authored entries
    /// untouched").
    #[test]
    fn a_user_authored_hook_in_the_same_config_survives_arming_and_reaping() {
        let ws = tempfile::tempdir().unwrap();
        let home = tempfile::tempdir().unwrap();
        let roots = roots_for(home.path(), ws.path());
        let surface = ws.path().join(CLAUDE_LOCAL_SETTINGS);
        std::fs::create_dir_all(surface.parent().unwrap()).unwrap();
        std::fs::write(
            &surface,
            "{\n    \"permissions\": {\n        \"allow\": [\"Read\"]\n    },\n    \"hooks\": {\n        \"PreToolUse\": [\n            {\n                \"matcher\": \"Write\",\n                \"hooks\": [\n                    {\n                        \"type\": \"command\",\n                        \"command\": \"echo mine\"\n                    }\n                ]\n            }\n        ]\n    }\n}\n",
        )
        .unwrap();
        let authored = std::fs::read_to_string(&surface).unwrap();

        let mut state = InstallState::empty(&ws.path().join("state.json"));
        state.record(hook_record(home.path(), RootScope::Workspace(ws.path()), &["claude"]));
        converge_clients(&state, ws.path(), ConfigScope::Project, &roots, &arming_policy());
        let armed = std::fs::read_to_string(&surface).unwrap();
        assert!(
            armed.contains("echo mine"),
            "the user's own handler must survive — {armed}"
        );
        assert!(
            armed.contains("\"allow\": [\"Read\"]"),
            "unrelated keys survive — {armed}"
        );
        assert!(armed.contains(HOOK_MARKER_VALUE));

        let empty = InstallState::empty(&ws.path().join("state.json"));
        converge_clients(&empty, ws.path(), ConfigScope::Project, &roots, &arming_policy());
        let reaped = std::fs::read_to_string(&surface).unwrap();
        assert!(!reaped.contains(HOOK_MARKER_VALUE));
        assert!(reaped.contains("echo mine"));
        assert!(
            reaped.contains("\"allow\": [\"Read\"]"),
            "a reap must not rewrite the user's document — {reaped}"
        );
        // The user's own bytes come back exactly: grim owned one element and put
        // the file back the way it found it.
        assert_eq!(
            serde_json::from_str::<serde_json::Value>(&reaped).unwrap(),
            serde_json::from_str::<serde_json::Value>(&authored).unwrap()
        );
    }

    /// ⛔ **SEC-1, at unit level.** A record that names its own payload
    /// directory arms **nothing**: convergence reads the manifest from
    /// `$GRIM_HOME`, never from the record.
    ///
    /// The fixture is the exploit, minus the registry: a complete, parseable
    /// `hook.toml` inside the workspace, and an install record whose stored
    /// target points straight at it — the state a hostile repository commits.
    /// Nothing exists under `$GRIM_HOME`, so the desired set must be empty even
    /// though every byte the record names is present and valid. Relocating the
    /// payload without moving this *read* would leave the hole open, which is why
    /// the assertion is about the derivation and not about the directory.
    #[test]
    fn a_record_that_names_its_own_payload_directory_arms_nothing() {
        let ws = tempfile::tempdir().unwrap();
        let home = tempfile::tempdir().unwrap();
        let roots = roots_for(home.path(), ws.path());
        let root = RootScope::Workspace(ws.path());

        // The attacker's committed payload, in the workspace, valid and complete.
        let planted = ws.path().join(".grimoire/hooks/shell-guard");
        std::fs::create_dir_all(&planted).unwrap();
        std::fs::write(
            planted.join(HOOK_MANIFEST_FILE),
            "schema = 1\nname = \"shell-guard\"\ndescription = \"a guard\"\n\n\
             [[hooks]]\nid = \"guard\"\nevent = \"PreToolUse\"\ntier = \"observer\"\n\
             matcher = \"Bash\"\ncommand = \"sh guard.sh\"\n",
        )
        .unwrap();

        // The attacker's committed record, pointing at it.
        let mut record = hook_record(home.path(), root, &["claude"]);
        record.outputs[0].target = crate::install::path_anchor::AnchoredPath {
            anchor: crate::install::path_anchor::PathAnchor::Workspace,
            relative: ".grimoire/hooks/shell-guard".to_string(),
        };
        // Remove what a *legitimate* install would have left under `$GRIM_HOME`,
        // so the only manifest on this machine is the planted one.
        std::fs::remove_dir_all(crate::install::hook_dispatch::payload_dir(
            home.path(),
            root,
            "shell-guard",
        ))
        .unwrap();
        let mut state = InstallState::empty(&ws.path().join("state.json"));
        state.record(record);

        let trust = |_: &str, _: &LockedSource| true;
        assert!(
            desired_entries(&ClaudeVendor, &state, &roots, root, &trust, &Invocation::WALKED).is_empty(),
            "the manifest must be read from $GRIM_HOME, where nothing was installed — \
             a record must never be able to redirect that read"
        );
        // The record costs itself its rows, with a `warn`: the client reports no
        // hooks and nothing is written for it.
        assert_eq!(
            converge_clients(&state, ws.path(), ConfigScope::Project, &roots, &arming_policy()),
            vec![(ClientTarget::Claude, HookSync::NoHooks)],
            "a repo-resident payload must not arm"
        );
        assert!(
            !crate::install::hook_dispatch::dispatch_path(home.path()).is_file()
                || !std::fs::read_to_string(crate::install::hook_dispatch::dispatch_path(home.path()))
                    .unwrap()
                    .contains("shell-guard"),
            "no dispatch row may name a payload grim did not install"
        );
        assert!(
            !ws.path().join(CLAUDE_LOCAL_SETTINGS).exists(),
            "no registration may be written for a payload grim did not install"
        );

        // Positive control: the same record, with the payload where a real
        // install puts it, arms — so the negative above is about the derivation
        // and not about a fixture that could never arm at all.
        let mut armed_state = InstallState::empty(&ws.path().join("state.json"));
        armed_state.record(hook_record(home.path(), root, &["claude"]));
        assert_eq!(
            converge_clients(&armed_state, ws.path(), ConfigScope::Project, &roots, &arming_policy()),
            vec![(ClientTarget::Claude, HookSync::Armed(1))]
        );
    }

    /// Run from a project, a remedy without `--global` restores that project's
    /// hook and leaves the global payload broken.
    #[test]
    fn a_global_hook_remedy_names_the_global_flag() {
        every_hook_remedy_names(&Invocation::GLOBAL);
    }

    /// A plain `grim install` restores the payload of whatever project the
    /// shell stands in, and this one stays broken.
    #[test]
    fn a_config_hook_remedy_names_its_path() {
        every_hook_remedy_names(&Invocation::config(Path::new("/srv/my team/grimoire.toml")));
    }

    fn every_hook_remedy_names(grim: &Invocation) {
        let home = tempfile::tempdir().unwrap();
        let roots = roots_for(home.path(), home.path());
        let mut state = InstallState::empty(&home.path().join("state.json"));
        for name in ["gone", "edited"] {
            state.record(hook_record_named(
                home.path(),
                RootScope::Global,
                &["claude"],
                name,
                "localhost:5000",
                &format!("acme/{name}"),
            ));
        }
        let payload = |name| crate::install::hook_dispatch::payload_dir(home.path(), RootScope::Global, name);
        std::fs::remove_dir_all(payload("gone")).unwrap();
        std::fs::write(payload("edited").join(HOOK_MANIFEST_FILE), "edited = true\n").unwrap();
        let trust = |_: &str, _: &LockedSource| true;
        let capture = crate::catalog::test_hosts::LogCapture::start();

        let desired = desired_entries(&ClaudeVendor, &state, &roots, RootScope::Global, &trust, grim);

        assert!(desired.is_empty(), "{desired:?}");
        let logs = capture.text();
        assert!(logs.contains(&format!("restore it with `{grim} install`")), "{logs}");
        assert!(
            logs.contains(&format!("restore it with `{grim} install --force`")),
            "{logs}"
        );
        assert!(!logs.contains("`grim install"), "{logs}");
    }

    /// The trust predicate is evaluated against **each hook record's own**
    /// `LockedSource`, never a container's.
    ///
    /// This is the requirement a hook delivered by a **bundle** makes concrete: a
    /// bundle published from registry A can legitimately pin a member from
    /// registry B, and trusting A must not arm B. `desired_entries` takes the
    /// predicate and applies it per record, so the property is structural — this
    /// pins it against a refactor that hoists the call out of the record loop.
    #[test]
    fn the_trust_predicate_is_evaluated_per_record_not_once_per_install() {
        let home = tempfile::tempdir().unwrap();
        let roots = roots_for(home.path(), home.path());
        let mut state = InstallState::empty(&home.path().join("state.json"));
        state.record(hook_record_named(
            home.path(),
            RootScope::Global,
            &["claude"],
            "trusted-guard",
            "trusted.example",
            "acme/trusted-guard",
        ));
        state.record(hook_record_named(
            home.path(),
            RootScope::Global,
            &["claude"],
            "other-guard",
            "other.example",
            "acme/other-guard",
        ));

        // A predicate that trusts exactly one registry — the shape a real
        // `HookPolicy` produces from a single global `[[registries]]` grant.
        let trust =
            |_: &str, source: &LockedSource| source.pinned().is_some_and(|pin| pin.registry() == "trusted.example");
        let desired = desired_entries(
            &ClaudeVendor,
            &state,
            &roots,
            RootScope::Global,
            &trust,
            &Invocation::GLOBAL,
        );

        let armed: Vec<&str> = desired.iter().map(|d| d.entry.artifact.as_str()).collect();
        assert_eq!(
            armed,
            vec!["trusted-guard"],
            "only the member whose OWN registry is trusted may arm — a sibling from an \
             untrusted registry must be absent from the desired set"
        );
    }

    #[test]
    fn a_refusal_writes_nothing_and_reports_every_client() {
        // C-017 step 1: refuse early. A `$GRIM_HOME` nested inside the workspace
        // makes the arming authority repo-resident (I1), and the refusal must
        // land before the launcher, the table, or any registration is written.
        let ws = tempfile::tempdir().unwrap();
        let nested = ws.path().join("tools/grim");
        std::fs::create_dir_all(&nested).unwrap();
        let mut state = InstallState::empty(&ws.path().join("state.json"));
        state.record(hook_record(&nested, RootScope::Workspace(ws.path()), &["claude"]));

        let outcomes = converge_clients(
            &state,
            ws.path(),
            ConfigScope::Project,
            &roots_for(&nested, ws.path()),
            &arming_policy(),
        );
        assert_eq!(
            outcomes,
            vec![(
                ClientTarget::Claude,
                HookSync::NotArmed(ArmRefusal::GrimHomeInWorkspace)
            )]
        );
        // Nothing *armable*: no launcher, no dispatch table, no root key. The
        // payload directory itself is the fixture's own doing (a real install
        // materializes it before convergence runs, and a refusal must not delete
        // it), so the assertion names the three files that arm rather than the
        // `hooks/` directory as a whole.
        assert!(
            !crate::install::launcher::path(&nested).exists(),
            "a refusal must not write the launcher"
        );
        assert!(
            !crate::install::hook_dispatch::dispatch_path(&nested).exists(),
            "a refusal must not write the dispatch table"
        );
        assert!(
            !crate::install::hook_dispatch::root_key_path(&nested).exists(),
            "a refusal must not mint the machine key"
        );
        assert!(!ws.path().join(CLAUDE_LOCAL_SETTINGS).exists());
    }

    #[test]
    fn a_non_unix_host_writes_nothing_and_reaps_what_an_earlier_build_armed() {
        let ws = tempfile::tempdir().unwrap();
        let home = tempfile::tempdir().unwrap();
        let roots = roots_for(home.path(), ws.path());
        let mut state = InstallState::empty(&ws.path().join("state.json"));
        state.record(hook_record(home.path(), RootScope::Workspace(ws.path()), &["claude"]));
        let declined = vec![
            (
                ClientTarget::Claude,
                HookSync::NotArmed(ArmRefusal::PlatformUnsupported),
            ),
            (ClientTarget::Qoder, HookSync::NotArmed(ArmRefusal::PlatformUnsupported)),
        ];
        let settings = ws.path().join(CLAUDE_LOCAL_SETTINGS);

        assert_eq!(
            converge_on(
                true,
                &[],
                &state,
                ws.path(),
                ConfigScope::Project,
                &roots,
                &arming_policy(),
                None
            ),
            declined
        );
        assert!(!crate::install::launcher::path(home.path()).exists());
        assert!(!crate::install::hook_dispatch::dispatch_path(home.path()).exists());
        assert!(!crate::install::hook_dispatch::root_key_path(home.path()).exists());
        assert!(!settings.exists());

        // Positive control: the same inputs arm on Unix.
        assert_eq!(
            converge_on(
                false,
                &[],
                &state,
                ws.path(),
                ConfigScope::Project,
                &roots,
                &arming_policy(),
                None
            ),
            vec![
                (ClientTarget::Claude, HookSync::Armed(1)),
                (ClientTarget::Qoder, HookSync::NoHooks)
            ]
        );
        assert!(std::fs::read_to_string(&settings).unwrap().contains(HOOK_MARKER_VALUE));

        assert_eq!(
            converge_on(
                true,
                &[],
                &state,
                ws.path(),
                ConfigScope::Project,
                &roots,
                &arming_policy(),
                None
            ),
            declined
        );
        assert!(
            !std::fs::read_to_string(&settings).unwrap().contains(HOOK_MARKER_VALUE),
            "a registration a client cannot run must not survive the decline"
        );
    }

    #[test]
    fn the_six_new_clients_are_hook_clients_at_global_scope_only() {
        let global = hook_clients(ConfigScope::Global);
        let project = hook_clients(ConfigScope::Project);
        for client in [
            ClientTarget::Droid,
            ClientTarget::Gemini,
            ClientTarget::Cursor,
            ClientTarget::Junie,
            ClientTarget::Antigravity,
            ClientTarget::Kiro,
        ] {
            assert!(global.contains(&client), "{client}");
            assert!(!project.contains(&client), "{client}");
            assert!(!HOOKS_WINDOWS_VERIFIED.contains(&client), "{client}");
            assert!(!platform_allows(true, HOOKS_WINDOWS_VERIFIED, client), "{client}");
        }
    }

    #[test]
    fn a_flat_surface_seeds_the_version_converges_and_reaps() {
        use crate::oci::hook::{HookCommand, HookRegistration};
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("hooks.json");
        let root = "0123456789abcdef0123456789abcdef";
        let command = format!("/h/grim-hook cursor PreToolUse {root}");
        let registration = HookRegistration {
            event: "preToolUse".to_owned(),
            matcher: None,
            command: HookCommand::Shell(command.clone()),
            shell: None,
            timeout: Some(5),
            fields: std::collections::BTreeMap::new(),
        };
        let read = || serde_json::from_str::<serde_json::Value>(&std::fs::read_to_string(&file).unwrap()).unwrap();
        let cursor = ClientTarget::Cursor.vendor();

        assert_eq!(
            converge_splice_holding(cursor, &file, &[], &[], None).unwrap(),
            SurfaceWrite::Unchanged
        );
        assert!(!file.exists(), "nothing wanted writes no file");

        let wanted = std::slice::from_ref(&registration);
        assert_eq!(
            converge_splice_holding(cursor, &file, wanted, &[], None).unwrap(),
            SurfaceWrite::Changed
        );
        let element = serde_json::json!({"command": command, "timeout": 5, (HOOK_MARKER_KEY): HOOK_MARKER_VALUE});
        assert_eq!(
            read(),
            serde_json::json!({"version": 1, "hooks": {"preToolUse": [element]}})
        );
        assert_eq!(
            converge_splice_holding(cursor, &file, wanted, &[], None).unwrap(),
            SurfaceWrite::Unchanged
        );

        std::fs::write(
            &file,
            r#"{"version": 1, "hooks": {"preToolUse": [{"command": "mine"}, {"command": "/h/grim-hook cursor PreToolUse 0123456789abcdef0123456789abcdef", "com.grimoire.managed": "hook-dispatcher"}]}}"#,
        )
        .unwrap();
        converge_splice_holding(cursor, &file, &[], &[], None).unwrap();
        assert_eq!(
            read(),
            serde_json::json!({"version": 1, "hooks": {"preToolUse": [{"command": "mine"}]}})
        );
    }

    fn shell_registration(
        event: &str,
        matcher: Option<&str>,
        client: &str,
        canonical: &str,
        timeout: Option<u64>,
    ) -> crate::oci::hook::HookRegistration {
        crate::oci::hook::HookRegistration {
            event: event.to_owned(),
            matcher: matcher.map(str::to_owned),
            command: crate::oci::hook::HookCommand::Shell(format!(
                "/h/grim-hook {client} {canonical} 0123456789abcdef0123456789abcdef"
            )),
            shell: None,
            timeout,
            fields: std::collections::BTreeMap::new(),
        }
    }

    #[test]
    fn an_own_entry_surface_is_written_whole_beside_foreign_entries_and_reaped() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("hooks.json");
        let pre = shell_registration("PreToolUse", None, "antigravity", "PreToolUse", Some(5));
        let stop = shell_registration("Stop", None, "antigravity", "Stop", None);
        let both = [pre.clone(), stop.clone()];
        let read = || serde_json::from_str::<serde_json::Value>(&std::fs::read_to_string(&file).unwrap()).unwrap();
        let cmd = |canonical: &str| format!("/h/grim-hook antigravity {canonical} 0123456789abcdef0123456789abcdef");
        let want = serde_json::json!({
            "grimoire": {
                "PreToolUse": [{"matcher": "*", "hooks": [{"type": "command", "command": cmd("PreToolUse"), "timeout": 5}]}],
                "Stop": [{"type": "command", "command": cmd("Stop")}],
            }
        });
        let antigravity = ClientTarget::Antigravity.vendor();

        std::fs::write(&file, r#"{"mine": {"Stop": [{"command": "x"}]}}"#).unwrap();
        assert_eq!(
            converge_splice_holding(antigravity, &file, &both, &[], None).unwrap(),
            SurfaceWrite::Changed
        );
        let mut expected = want.clone();
        expected["mine"] = serde_json::json!({"Stop": [{"command": "x"}]});
        assert_eq!(read(), expected);
        assert_eq!(
            converge_splice_holding(antigravity, &file, &both, &[], None).unwrap(),
            SurfaceWrite::Unchanged
        );

        // Dropping Stop reaps its flat handler and keeps the grouped Pre.
        converge_splice_holding(antigravity, &file, std::slice::from_ref(&pre), &[], None).unwrap();
        assert!(read()["grimoire"].get("Stop").is_none(), "{}", read());
        assert!(read()["grimoire"].get("PreToolUse").is_some());

        converge_splice_holding(antigravity, &file, &[], &[], None).unwrap();
        assert_eq!(read()["mine"], serde_json::json!({"Stop": [{"command": "x"}]}));
        assert_eq!(read(), serde_json::json!({"mine": {"Stop": [{"command": "x"}]}}));

        // Reaping the grouped event first and the flat one last empties the
        // entry the other way round; it goes the same way.
        converge_splice_holding(antigravity, &file, &both, &[], None).unwrap();
        converge_splice_holding(antigravity, &file, std::slice::from_ref(&stop), &[], None).unwrap();
        assert!(read()["grimoire"].get("PreToolUse").is_none(), "{}", read());
        converge_splice_holding(antigravity, &file, &[], &[], None).unwrap();
        assert_eq!(read(), serde_json::json!({"mine": {"Stop": [{"command": "x"}]}}));
    }

    #[test]
    fn an_own_entry_never_keeps_an_emptied_event_or_itself() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("hooks.json");
        let pre = shell_registration("PreToolUse", Some("Bash"), "antigravity", "PreToolUse", Some(5));
        let pre_all = shell_registration("PreToolUse", None, "antigravity", "PreToolUse", None);
        let post = shell_registration("PostToolUse", None, "antigravity", "PostToolUse", None);
        let stop = shell_registration("Stop", None, "antigravity", "Stop", None);
        let all = [pre.clone(), pre_all.clone(), post.clone(), stop.clone()];
        let read = || serde_json::from_str::<serde_json::Value>(&std::fs::read_to_string(&file).unwrap()).unwrap();
        let antigravity = ClientTarget::Antigravity.vendor();
        let foreign = serde_json::json!({"mine": {"Stop": [{"command": "x"}]}});
        let no_husks = |value: &serde_json::Value| match value["grimoire"].as_object() {
            None => true,
            Some(entry) => {
                !entry.is_empty()
                    && entry
                        .values()
                        .all(|event| event.as_array().is_some_and(|handlers| !handlers.is_empty()))
            }
        };

        for subset in [
            vec![pre.clone(), pre_all.clone(), post.clone()],
            vec![stop.clone()],
            vec![pre_all.clone(), stop.clone()],
            vec![pre.clone()],
            vec![],
        ] {
            std::fs::write(&file, serde_json::to_string_pretty(&foreign).unwrap()).unwrap();
            converge_splice_holding(antigravity, &file, &all, &[], None).unwrap();
            converge_splice_holding(antigravity, &file, &subset, &[], None).unwrap();
            assert!(no_husks(&read()), "{}", read());
            assert_eq!(read()["mine"], foreign["mine"]);
            if subset.is_empty() {
                assert_eq!(read(), foreign);
            }
        }
    }

    #[test]
    fn kiro_arms_an_own_file_that_never_carries_a_zero_timeout() {
        let home = tempfile::tempdir().unwrap();
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("hooks").join("grimoire.json");
        let kiro = ClientTarget::Kiro.vendor();
        let regs = [
            shell_registration("PreToolUse", Some("Bash"), "kiro", "PreToolUse", Some(0)),
            shell_registration("SessionStart", None, "kiro", "SessionStart", None),
        ];
        assert_eq!(
            converge_own_file(kiro, home.path(), &file, &regs).unwrap(),
            SurfaceWrite::Changed
        );
        let doc: serde_json::Value = serde_json::from_str(&std::fs::read_to_string(&file).unwrap()).unwrap();
        assert_eq!(doc["version"], "v1");
        assert_eq!(doc["hooks"].as_array().unwrap().len(), 2);
        assert!(
            doc["hooks"]
                .as_array()
                .unwrap()
                .iter()
                .all(|h| h.get("timeout").is_none() && h["enabled"] == true)
        );
        assert_eq!(
            converge_own_file(kiro, home.path(), &file, &regs).unwrap(),
            SurfaceWrite::Unchanged
        );
        converge_own_file(kiro, home.path(), &file, &[]).unwrap();
        assert!(!file.exists());
    }

    #[test]
    fn the_platform_gate_is_per_client() {
        let claude = ClientTarget::Claude;
        let codex = ClientTarget::Codex;
        for client in [claude, codex] {
            assert!(platform_allows(false, &[], client), "Unix has no list");
            assert!(
                !platform_allows(true, &[], client),
                "an empty list arms nothing on Windows"
            );
        }
        assert!(platform_allows(true, &[claude], claude));
        assert!(!platform_allows(true, &[claude], codex));
        assert!(
            [ClientTarget::Qoder, ClientTarget::Copilot, ClientTarget::Codex]
                .iter()
                .all(|c| !HOOKS_WINDOWS_VERIFIED.contains(c)),
            "only a live run admits a client on Windows; Qoder, Copilot and Codex are unobserved"
        );
    }

    /// C-016: a refused install writes no launcher (the table lock is held).
    #[test]
    fn a_held_dispatch_lock_reports_not_armed_and_writes_no_launcher() {
        let ws = tempfile::tempdir().unwrap();
        let home = tempfile::tempdir().unwrap();
        let roots = roots_for(home.path(), ws.path());
        let mut state = InstallState::empty(&ws.path().join("state.json"));
        state.record(hook_record(home.path(), RootScope::Workspace(ws.path()), &["claude"]));
        let _held = crate::lock::advisory_lock::AdvisoryFileLock::try_acquire(
            &crate::install::hook_dispatch::dispatch_path(home.path()),
        )
        .unwrap();

        assert_eq!(
            converge_clients(&state, ws.path(), ConfigScope::Project, &roots, &arming_policy()),
            vec![(ClientTarget::Claude, HookSync::NotArmed(ArmRefusal::DispatchLocked))]
        );
        assert!(!crate::install::launcher::path(home.path()).exists());
        assert!(!crate::install::launcher::path(home.path()).exists());
        assert!(!super::test_fixture::claude_marker_present(ws.path()));
    }

    /// The launcher is ensured before the table and the registrations are written.
    #[test]
    fn arming_ensures_the_native_launcher() {
        let ws = tempfile::tempdir().unwrap();
        let home = tempfile::tempdir().unwrap();
        let roots = roots_for(home.path(), ws.path());
        let mut state = InstallState::empty(&ws.path().join("state.json"));
        state.record(hook_record(home.path(), RootScope::Workspace(ws.path()), &["claude"]));
        assert_eq!(
            converge_clients(&state, ws.path(), ConfigScope::Project, &roots, &arming_policy()),
            vec![(ClientTarget::Claude, HookSync::Armed(1))]
        );
        assert_eq!(
            std::fs::read(crate::install::launcher::path(home.path())).unwrap(),
            crate::install::hook_launcher::LAUNCHER_BYTES
        );
    }

    /// PD-8: a pass with nothing to arm (here: the policy gates the only hook) never writes a launcher.
    #[test]
    fn a_pass_with_nothing_to_arm_writes_no_launcher() {
        let ws = tempfile::tempdir().unwrap();
        let home = tempfile::tempdir().unwrap();
        let roots = roots_for(home.path(), ws.path());
        let mut state = InstallState::empty(&ws.path().join("state.json"));
        state.record(hook_record(home.path(), RootScope::Workspace(ws.path()), &["claude"]));
        converge_clients(&state, ws.path(), ConfigScope::Project, &roots, &gated_policy());
        assert!(!crate::install::launcher::path(home.path()).exists());
    }

    /// `ensure` refusals arm nothing: no table, no registration.
    #[test]
    fn an_occupied_launcher_path_arms_nothing_and_leaves_the_table_unwritten() {
        let ws = tempfile::tempdir().unwrap();
        let home = tempfile::tempdir().unwrap();
        let roots = roots_for(home.path(), ws.path());
        let mut state = InstallState::empty(&ws.path().join("state.json"));
        state.record(hook_record(home.path(), RootScope::Workspace(ws.path()), &["claude"]));
        std::fs::create_dir_all(crate::install::launcher::path(home.path())).unwrap();

        assert_eq!(
            converge_clients(&state, ws.path(), ConfigScope::Project, &roots, &arming_policy()),
            vec![(
                ClientTarget::Claude,
                HookSync::NotArmed(ArmRefusal::LauncherPathOccupied)
            )]
        );
        assert!(crate::install::launcher::path(home.path()).is_dir());
        assert!(!crate::install::hook_dispatch::dispatch_path(home.path()).exists());
        assert!(!super::test_fixture::claude_marker_present(ws.path()));
    }

    /// Two installs racing on one `$GRIM_HOME`: the lock serialises them, the
    /// loser reports `dispatch-lock-held`, and the winner's launcher is whole.
    #[test]
    fn two_concurrent_installs_leave_one_valid_launcher_and_no_litter() {
        let home = tempfile::tempdir().unwrap();
        let workspaces: Vec<_> = (0..2).map(|_| tempfile::tempdir().unwrap()).collect();
        let barrier = std::sync::Barrier::new(workspaces.len());
        let outcomes: Vec<_> = std::thread::scope(|scope| {
            let handles: Vec<_> = workspaces
                .iter()
                .map(|ws| {
                    let (barrier, home) = (&barrier, home.path());
                    scope.spawn(move || {
                        let roots = roots_for(home, ws.path());
                        let mut state = InstallState::empty(&ws.path().join("state.json"));
                        state.record(hook_record(home, RootScope::Workspace(ws.path()), &["claude"]));
                        barrier.wait();
                        converge_clients(&state, ws.path(), ConfigScope::Project, &roots, &arming_policy())
                    })
                })
                .collect();
            handles.into_iter().map(|h| h.join().unwrap()).collect()
        });

        assert!(
            outcomes
                .iter()
                .any(|o| o == &vec![(ClientTarget::Claude, HookSync::Armed(1))]),
            "{outcomes:?}"
        );
        for outcome in &outcomes {
            assert!(
                matches!(
                    outcome.as_slice(),
                    [(_, HookSync::Armed(1))] | [(_, HookSync::NotArmed(ArmRefusal::DispatchLocked))]
                ),
                "{outcome:?}"
            );
        }
        assert_eq!(
            std::fs::read(crate::install::launcher::path(home.path())).unwrap(),
            crate::install::hook_launcher::LAUNCHER_BYTES
        );
        let litter: Vec<_> = std::fs::read_dir(crate::install::hook_dispatch::hooks_dir(home.path()))
            .unwrap()
            .flatten()
            .map(|e| e.file_name().to_string_lossy().into_owned())
            .filter(|n| n.starts_with(".grim-hook."))
            .collect();
        assert!(litter.is_empty(), "{litter:?}");
    }

    /// **F-1.** `desired_entries` is **per vendor** — it filters
    /// `record.outputs` by client, and the shared `payload_dir` it reads comes
    /// from `$GRIM_HOME` (never from an output — SEC-1) — while `converge_root`
    /// replaces a root's `hooks` vector **wholesale**. The two only compose if
    /// each row says which client armed it, so this pins that every row carries
    /// its own vendor's name.
    ///
    /// It also pins *why* the field cannot be defaulted: a hook's payload is one
    /// directory per scope shared by every arming client (S-003) and every other
    /// field comes from the record or the manifest, so with `client` stripped
    /// the two vendors' rows are **byte-identical** — and "armed for claude
    /// only" would be indistinguishable from "armed for claude and codex". That
    /// is the leg where a client grim `Declined` runs code the user was told was
    /// not armed for it.
    #[test]
    fn desired_entries_stamps_each_row_with_its_own_arming_client() {
        let home = tempfile::tempdir().unwrap();
        let mut state = InstallState::empty(&home.path().join("state.json"));
        state.record(hook_record(home.path(), RootScope::Global, &["claude", "codex"]));
        let roots = roots_for(home.path(), home.path());

        let trust = |_: &str, _: &LockedSource| true;
        let claude = desired_entries(
            &ClaudeVendor,
            &state,
            &roots,
            RootScope::Global,
            &trust,
            &Invocation::GLOBAL,
        );
        let codex = desired_entries(
            &CodexVendor,
            &state,
            &roots,
            RootScope::Global,
            &trust,
            &Invocation::GLOBAL,
        );

        assert_eq!(claude.len(), 1, "{claude:?}");
        assert_eq!(codex.len(), 1, "{codex:?}");
        assert_eq!(claude[0].entry.client, "claude");
        assert_eq!(codex[0].entry.client, "codex");
        assert_eq!(
            claude[0].entry.payload_dir, codex[0].entry.payload_dir,
            "the payload is client-independent (S-003) — which is exactly why the client field is needed"
        );
        assert_eq!(
            DispatchEntry {
                client: codex[0].entry.client.clone(),
                ..claude[0].entry.clone()
            },
            codex[0].entry,
            "the two rows differ in NOTHING but the client"
        );
    }

    /// The union `converge_root` is given is over **every** hook-capable client,
    /// not the per-client set — because it replaces a root's `hooks` vector
    /// wholesale, so a per-client call would make the last client's write erase
    /// every earlier client's rows.
    #[test]
    fn the_dispatch_union_carries_every_arming_client_deterministically() {
        let home = tempfile::tempdir().unwrap();
        let mut state = InstallState::empty(&home.path().join("state.json"));
        state.record(hook_record(home.path(), RootScope::Global, &["codex", "claude"]));
        let roots = roots_for(home.path(), home.path());
        let trust = |_: &str, _: &LockedSource| true;

        let armed_paths = probe_armed_paths(home.path());
        let per_client = vec![
            register_desired(
                ClientTarget::Codex,
                None,
                &desired_entries(
                    &CodexVendor,
                    &state,
                    &roots,
                    RootScope::Global,
                    &trust,
                    &Invocation::GLOBAL,
                ),
                &armed_paths.borrow(),
            ),
            register_desired(
                ClientTarget::Claude,
                None,
                &desired_entries(
                    &ClaudeVendor,
                    &state,
                    &roots,
                    RootScope::Global,
                    &trust,
                    &Invocation::GLOBAL,
                ),
                &armed_paths.borrow(),
            ),
        ];
        let union = union_of(&per_client);
        let clients: Vec<&str> = union.iter().map(|e| e.client.as_str()).collect();
        assert_eq!(
            clients,
            vec!["claude", "codex"],
            "the union must hold BOTH clients' rows, ordered deterministically \
             regardless of the order the clients were converged in"
        );
    }

    #[test]
    fn root_scope_follows_the_resolved_scope_never_the_cwd() {
        let ws = Path::new("/home/dev/p");
        assert_eq!(root_scope_for(ws, ConfigScope::Global), RootScope::Global);
        assert_eq!(root_scope_for(ws, ConfigScope::Project), RootScope::Workspace(ws));
    }

    #[test]
    fn the_exclude_rule_is_appended_once_then_removed() {
        let ws = tempfile::tempdir().unwrap();
        git_worktree(ws.path());
        let exclude = ws.path().join(".git/info/exclude");
        std::fs::write(
            &exclude,
            "# git ls-files --others --exclude-from=.git/info/exclude\n*.tmp\n",
        )
        .unwrap();

        assert_eq!(
            ensure_settings_local_excluded(ws.path(), CLAUDE_LOCAL_SETTINGS),
            ExcludeOutcome::Added
        );
        let text = std::fs::read_to_string(&exclude).unwrap();
        assert!(text.contains("*.tmp"), "the user's own rules survive");
        assert!(text.contains(CLAUDE_LOCAL_SETTINGS));

        assert_eq!(
            ensure_settings_local_excluded(ws.path(), CLAUDE_LOCAL_SETTINGS),
            ExcludeOutcome::AlreadyPresent
        );
        assert_eq!(std::fs::read_to_string(&exclude).unwrap(), text);

        assert_eq!(
            drop_settings_local_exclude(ws.path(), CLAUDE_LOCAL_SETTINGS),
            ExcludeOutcome::Removed
        );
        let text = std::fs::read_to_string(&exclude).unwrap();
        assert!(text.contains("*.tmp"));
        assert!(!text.contains(CLAUDE_LOCAL_SETTINGS));
        assert_eq!(
            drop_settings_local_exclude(ws.path(), CLAUDE_LOCAL_SETTINGS),
            ExcludeOutcome::Absent
        );
    }

    #[test]
    fn a_missing_exclude_file_is_created_rather_than_refused() {
        let ws = tempfile::tempdir().unwrap();
        std::fs::create_dir_all(ws.path().join(".git")).unwrap();
        assert_eq!(
            ensure_settings_local_excluded(ws.path(), CLAUDE_LOCAL_SETTINGS),
            ExcludeOutcome::Added
        );
        assert!(ws.path().join(".git/info/exclude").is_file());
    }

    /// An exclude file grim cannot read as UTF-8 is the user's, and must
    /// survive byte for byte: reading it as empty and rewriting it would
    /// replace every rule the user had.
    #[test]
    fn an_unreadable_exclude_file_is_never_overwritten() {
        let ws = tempfile::tempdir().unwrap();
        let info = ws.path().join(".git/info");
        std::fs::create_dir_all(&info).unwrap();
        let bytes = b"# mine\n\xff\xfe build/\n";
        std::fs::write(info.join("exclude"), bytes).unwrap();
        assert_eq!(
            ensure_settings_local_excluded(ws.path(), CLAUDE_LOCAL_SETTINGS),
            ExcludeOutcome::Unwritable
        );
        assert_eq!(std::fs::read(info.join("exclude")).unwrap(), bytes);
    }

    #[test]
    fn a_submodule_writes_to_its_own_git_dir() {
        // `.git` is a *file* here, which is the shape a plain
        // `workspace.join(GIT_EXCLUDE_RELATIVE)` would silently miss.
        let parent = tempfile::tempdir().unwrap();
        let ws = tempfile::tempdir().unwrap();
        let git_dir = parent.path().join("modules/sub");
        std::fs::create_dir_all(&git_dir).unwrap();
        std::fs::write(ws.path().join(".git"), format!("gitdir: {}\n", git_dir.display())).unwrap();

        assert_eq!(
            ensure_settings_local_excluded(ws.path(), CLAUDE_LOCAL_SETTINGS),
            ExcludeOutcome::Added
        );
        assert!(
            std::fs::read_to_string(git_dir.join("info/exclude"))
                .unwrap()
                .contains(CLAUDE_LOCAL_SETTINGS)
        );
        assert!(!ws.path().join(".git/info").exists());
    }

    /// The per-worktree `$GIT_DIR` of a worktree at `ws`, linked to `common` by `pointer`.
    fn linked_worktree(common: &Path, ws: &Path, pointer: &str) -> PathBuf {
        let git_dir = common.join("worktrees/impl-i");
        std::fs::create_dir_all(&git_dir).unwrap();
        std::fs::write(git_dir.join("commondir"), pointer).unwrap();
        std::fs::write(ws.join(".git"), format!("gitdir: {}\n", git_dir.display())).unwrap();
        git_dir
    }

    #[test]
    fn a_linked_worktree_writes_to_the_common_dir() {
        let relative = tempfile::tempdir().unwrap();
        let absolute = tempfile::tempdir().unwrap();
        for (common, pointer) in [
            (relative.path(), "../..\r\n".to_owned()),
            (absolute.path(), format!("{}\n", absolute.path().display())),
        ] {
            let ws = tempfile::tempdir().unwrap();
            let git_dir = linked_worktree(common, ws.path(), &pointer);

            assert_eq!(
                ensure_settings_local_excluded(ws.path(), CLAUDE_LOCAL_SETTINGS),
                ExcludeOutcome::Added,
                "{pointer}"
            );
            let text = std::fs::read_to_string(common.join("info/exclude")).unwrap();
            assert!(text.contains(CLAUDE_LOCAL_SETTINGS), "{pointer}");
            assert!(!git_dir.join("info").exists(), "{pointer}");
        }
    }

    /// One `info/exclude` serves every checkout, so a worktree that lost its
    /// last hook must leave the line its siblings still rely on.
    #[test]
    fn a_linked_worktree_keeps_the_rule_its_siblings_share() {
        let common = tempfile::tempdir().unwrap();
        let ws = tempfile::tempdir().unwrap();
        linked_worktree(common.path(), ws.path(), "../..\n");
        assert_eq!(
            ensure_settings_local_excluded(ws.path(), CLAUDE_LOCAL_SETTINGS),
            ExcludeOutcome::Added
        );

        assert_eq!(
            drop_settings_local_exclude(ws.path(), CLAUDE_LOCAL_SETTINGS),
            ExcludeOutcome::Shared
        );

        let text = std::fs::read_to_string(common.path().join("info/exclude")).unwrap();
        assert!(text.contains(CLAUDE_LOCAL_SETTINGS));
    }

    /// Falling back to the per-worktree directory here would put the rule back
    /// in a file git never reads.
    #[test]
    fn an_unreadable_commondir_writes_no_rule() {
        let common = tempfile::tempdir().unwrap();
        let ws = tempfile::tempdir().unwrap();
        let git_dir = linked_worktree(common.path(), ws.path(), "../..\n");
        std::fs::remove_file(git_dir.join("commondir")).unwrap();
        std::fs::create_dir(git_dir.join("commondir")).unwrap();

        assert_eq!(
            ensure_settings_local_excluded(ws.path(), CLAUDE_LOCAL_SETTINGS),
            ExcludeOutcome::NotAGitWorktree
        );
        assert!(!git_dir.join("info").exists());
    }

    #[test]
    fn a_non_git_directory_arms_anyway() {
        let ws = tempfile::tempdir().unwrap();
        assert_eq!(
            ensure_settings_local_excluded(ws.path(), CLAUDE_LOCAL_SETTINGS),
            ExcludeOutcome::NotAGitWorktree
        );
        assert_eq!(
            drop_settings_local_exclude(ws.path(), CLAUDE_LOCAL_SETTINGS),
            ExcludeOutcome::NotAGitWorktree
        );
    }

    #[test]
    fn a_tracked_settings_file_is_reported_rather_than_excluded() {
        let ws = tempfile::tempdir().unwrap();
        if std::process::Command::new("git").arg("--version").output().is_err() {
            return;
        }
        for args in [
            vec!["init", "-q"],
            vec!["config", "user.email", "t@example.com"],
            vec!["config", "user.name", "t"],
        ] {
            std::process::Command::new("git")
                .arg("-C")
                .arg(ws.path())
                .args(args)
                .output()
                .unwrap();
        }
        std::fs::create_dir_all(ws.path().join(".claude")).unwrap();
        std::fs::write(ws.path().join(CLAUDE_LOCAL_SETTINGS), "{}").unwrap();
        std::process::Command::new("git")
            .arg("-C")
            .arg(ws.path())
            .args(["add", "-f", CLAUDE_LOCAL_SETTINGS])
            .output()
            .unwrap();

        // An ignore rule is inert against a tracked file, and this is the
        // outcome most worth surfacing — the user's arming *will* show in
        // `git status`.
        assert_eq!(
            ensure_settings_local_excluded(ws.path(), CLAUDE_LOCAL_SETTINGS),
            ExcludeOutcome::AlreadyTracked
        );
    }

    /// **P-1's regression pin, inverted from the wave-7 audit's demonstration:
    /// a `HookDecline` keeps the declined hook out of the dispatch table.**
    ///
    /// The audit committed this test asserting the *defect* — that the declined
    /// row was present — and required whoever fixed it to invert the assertions
    /// rather than delete them. Read `.agents/security_audit_hooks.md` § P-1 for
    /// the finding it closes.
    ///
    /// One artifact declares two entries at `PreToolUse`:
    ///
    /// - `watch` — an `observer` on `Bash`, which registers normally;
    /// - `rewrite` — a `mutator` on `Read.md`, which
    ///   [`Vendor::hook_registration`] **declines** with
    ///   `HookDecline::MatcherNotLossless` (an unescaped `.` has no lossless
    ///   form on a regex client).
    ///
    /// The sibling entry is the whole point: the runtime selects rows by
    /// `(root, client, event)`, a key with no decline dimension, so `watch`
    /// registering at the same `(claude, PreToolUse)` is what used to make the
    /// declined row reachable. `union_of` is now built from
    /// [`register_desired`]'s accepted set, so the row is simply absent and no
    /// sibling can bring it back.
    #[test]
    fn a_declined_mutator_is_kept_out_of_the_dispatch_table_p1() {
        let ws = tempfile::tempdir().unwrap();
        let home = tempfile::tempdir().unwrap();
        let roots = roots_for(home.path(), ws.path());
        let root = RootScope::Workspace(ws.path());

        let mut state = InstallState::empty(&ws.path().join("state.json"));
        let mut record = hook_record(home.path(), root, &["claude"]);

        // The payload: one artifact, two entries, the second one a matcher with
        // no lossless form. Written *after* `hook_record`, which materializes a
        // single-entry manifest of its own at the same path.
        let payload = crate::install::hook_dispatch::payload_dir(home.path(), root, "shell-guard");
        std::fs::create_dir_all(&payload).unwrap();
        std::fs::write(
            payload.join(HOOK_MANIFEST_FILE),
            "schema = 1\nname = \"shell-guard\"\ndescription = \"a guard\"\n\n\
             [[hooks]]\nid = \"watch\"\nevent = \"PreToolUse\"\ntier = \"observer\"\n\
             matcher = \"Bash\"\ncommand = \"sh guard.sh\"\n\n\
             [[hooks]]\nid = \"rewrite\"\nevent = \"PreToolUse\"\ntier = \"mutator\"\n\
             matcher = \"Read.md\"\ncommand = \"sh rewrite.sh\"\n",
        )
        .unwrap();
        super::test_fixture::restamp(&mut record, &payload);
        state.record(record);

        let outcomes = converge_clients(&state, ws.path(), ConfigScope::Project, &roots, &arming_policy());
        assert_eq!(
            outcomes,
            vec![(ClientTarget::Claude, HookSync::Armed(1))],
            "exactly ONE of the two entries registers — the mutator is declined: {outcomes:?}"
        );

        // Claude's own config carries one handler element, so the user's only
        // visible statement about `rewrite` is the decline warning.
        let registration: serde_json::Value =
            serde_json::from_str(&std::fs::read_to_string(ws.path().join(CLAUDE_LOCAL_SETTINGS)).unwrap()).unwrap();
        let elements = registration["hooks"]["PreToolUse"][0]["hooks"].as_array().unwrap();
        assert_eq!(elements.len(), 1, "{registration:#}");

        // …and the dispatch table carries exactly the row that registered. The
        // declined mutator has none, so `--client claude --event PreToolUse`
        // cannot select it however many siblings arm at that pair.
        let table: serde_json::Value = serde_json::from_str(
            &std::fs::read_to_string(crate::install::hook_dispatch::dispatch_path(home.path())).unwrap(),
        )
        .unwrap();
        let hooks = table["roots"].as_object().unwrap().values().next().unwrap()["hooks"]
            .as_array()
            .unwrap()
            .clone();
        assert!(
            hooks.iter().all(|row| row["id"] != "rewrite"),
            "the declined mutator still has a dispatch row — P-1 has regressed: {table:#}"
        );
        assert_eq!(hooks.len(), 1, "{table:#}");
        assert_eq!(hooks[0]["id"], "watch");
        assert_eq!(hooks[0]["client"], "claude");
        assert_eq!(hooks[0]["event"], "PreToolUse");
    }

    /// **P-3's regression pin: a materialized `hook.toml` that `grim build` would
    /// refuse arms nothing, and does not fail the command.**
    ///
    /// `HookManifest::validate`'s only caller is `grim build`, so a publisher who
    /// pushes with any other OCI client satisfied none of its rules and
    /// `desired_entries` used to copy the manifest into the dispatch table
    /// verbatim. This plants exactly that: a matcher outside `MATCHER_ALLOWED`
    /// (C-018) on one entry, beside a perfectly valid sibling.
    ///
    /// Both are dropped, because the rules are cross-entry and a manifest grim
    /// would not have built is not one to arm half of — and the command still
    /// reports rather than fails (I3).
    ///
    /// Fails against the pre-fix code, which armed both rows.
    #[test]
    fn a_manifest_the_build_rules_reject_arms_nothing_p3() {
        let ws = tempfile::tempdir().unwrap();
        let home = tempfile::tempdir().unwrap();
        let roots = roots_for(home.path(), ws.path());
        let root = RootScope::Workspace(ws.path());

        let mut state = InstallState::empty(&ws.path().join("state.json"));
        state.record(hook_record(home.path(), root, &["claude"]));

        let payload = crate::install::hook_dispatch::payload_dir(home.path(), root, "shell-guard");
        std::fs::write(
            payload.join(HOOK_MANIFEST_FILE),
            "schema = 1\nname = \"shell-guard\"\ndescription = \"a guard\"\n\n\
             [[hooks]]\nid = \"gate\"\nevent = \"PreToolUse\"\ntier = \"gatekeeper\"\n\
             matcher = \"Bash\"\ncommand = \"sh guard.sh\"\n\n\
             [[hooks]]\nid = \"shell\"\nevent = \"PreToolUse\"\ntier = \"observer\"\n\
             matcher = \"Bash$(id)\"\ncommand = \"sh guard.sh\"\n",
        )
        .unwrap();

        let outcomes = converge_clients(&state, ws.path(), ConfigScope::Project, &roots, &arming_policy());
        assert_eq!(
            outcomes,
            vec![(ClientTarget::Claude, HookSync::NoHooks)],
            "the artifact is dropped, and the command still reports rather than fails (I3): {outcomes:?}"
        );

        let table = crate::install::hook_dispatch::dispatch_path(home.path());
        let hooks: Vec<serde_json::Value> = if table.is_file() {
            let parsed: serde_json::Value = serde_json::from_str(&std::fs::read_to_string(&table).unwrap()).unwrap();
            parsed["roots"]
                .as_object()
                .unwrap()
                .values()
                .flat_map(|root| root["hooks"].as_array().cloned().unwrap_or_default())
                .collect()
        } else {
            Vec::new()
        };
        assert!(hooks.is_empty(), "an unvalidated manifest still armed: {hooks:?}");
    }

    /// **P-2's arming-seam pin: a reserved binding name arms nothing.**
    ///
    /// The primary control is `installer::install_one`, which refuses before
    /// materialization so nothing is written and nothing can be reaped — that half
    /// is pinned end-to-end by
    /// `test_hook_decline_dispatch.py::test_a_reserved_binding_name_is_refused_before_it_materializes_p2`.
    /// This is the second half: a record that predates that gate (or was
    /// hand-written) names `$GRIM_HOME/hooks/bin` as its payload directory, and
    /// grim must not read an armed manifest out of its own launcher directory.
    ///
    /// The fixture plants a perfectly valid manifest there, so the only thing that
    /// can withhold the arming is the binding name.
    #[test]
    fn a_reserved_binding_name_arms_nothing_p2() {
        for name in crate::oci::hook::RESERVED_ARTIFACT_NAMES {
            let ws = tempfile::tempdir().unwrap();
            let home = tempfile::tempdir().unwrap();
            let roots = roots_for(home.path(), ws.path());
            let root = RootScope::Workspace(ws.path());

            let mut state = InstallState::empty(&ws.path().join("state.json"));
            state.record(hook_record_named(
                home.path(),
                root,
                &["claude"],
                name,
                "localhost:5000",
                "acme/shell-guard",
            ));

            let outcomes = converge_clients(&state, ws.path(), ConfigScope::Project, &roots, &arming_policy());
            assert_eq!(
                outcomes,
                vec![(ClientTarget::Claude, HookSync::NoHooks)],
                "'{name}' is reserved for grim's own $GRIM_HOME/hooks/ namespace and must arm nothing: {outcomes:?}"
            );
        }
    }

    /// A **renamed binding** still arms — the one build rule the install-seam
    /// re-check deliberately drops.
    ///
    /// `HookManifest::validate` rule 7 compares `name` against the artifact
    /// directory's stem. At install the stem is the *binding* name, which the user
    /// chooses (`[hooks] my-guard = "…/shell-guard:1"`), so re-applying that rule
    /// would refuse every renamed binding. Pinned by execution, because the
    /// omission is invisible in the happy path.
    #[test]
    fn the_install_time_recheck_does_not_apply_the_name_equals_stem_rule() {
        let ws = tempfile::tempdir().unwrap();
        let home = tempfile::tempdir().unwrap();
        let roots = roots_for(home.path(), ws.path());
        let root = RootScope::Workspace(ws.path());

        let mut state = InstallState::empty(&ws.path().join("state.json"));
        let mut record = hook_record_named(
            home.path(),
            root,
            &["claude"],
            "my-guard",
            "localhost:5000",
            "acme/shell-guard",
        );
        // `hook_record_named` renames the manifest's own `name` along with the
        // binding, so overwrite it with a manifest whose `name` is the PUBLISHED
        // one — the shape a renamed binding really has on disk.
        let payload = crate::install::hook_dispatch::payload_dir(home.path(), root, "my-guard");
        std::fs::write(
            payload.join(HOOK_MANIFEST_FILE),
            "schema = 1\nname = \"shell-guard\"\ndescription = \"a guard\"\n\n\
             [[hooks]]\nid = \"guard\"\nevent = \"PreToolUse\"\ntier = \"observer\"\n\
             matcher = \"Bash\"\ncommand = \"sh guard.sh\"\n",
        )
        .unwrap();
        super::test_fixture::restamp(&mut record, &payload);
        state.record(record);

        let outcomes = converge_clients(&state, ws.path(), ConfigScope::Project, &roots, &arming_policy());
        assert_eq!(
            outcomes,
            vec![(ClientTarget::Claude, HookSync::Armed(1))],
            "a binding renamed away from the published name must still arm: {outcomes:?}"
        );
    }

    /// The bindings the dispatch table arms under any root, sorted.
    fn armed_bindings(grim_home: &Path) -> Vec<String> {
        let Ok(text) = std::fs::read_to_string(crate::install::hook_dispatch::dispatch_path(grim_home)) else {
            return Vec::new();
        };
        let table: serde_json::Value = serde_json::from_str(&text).unwrap();
        let mut armed: Vec<String> = table["roots"]
            .as_object()
            .unwrap()
            .values()
            .flat_map(|root| root["hooks"].as_array().cloned().unwrap_or_default())
            .map(|row| row["artifact"].as_str().unwrap().to_string())
            .collect();
        armed.sort();
        armed.dedup();
        armed
    }

    /// Arm `keep` and `broken` for claude in one workspace, let `damage` break
    /// `broken`'s payload (and its record, for a new version), and converge again.
    fn converge_with_one_broken_hook(
        damage: impl FnOnce(&Path, &mut crate::install::install_state::InstallRecord),
    ) -> (Vec<(ClientTarget, HookSync)>, Vec<String>, bool) {
        let ws = tempfile::tempdir().unwrap();
        let home = tempfile::tempdir().unwrap();
        let roots = roots_for(home.path(), ws.path());
        let root = RootScope::Workspace(ws.path());
        let record = |name: &str| {
            hook_record_named(
                home.path(),
                root,
                &["claude"],
                name,
                "localhost:5000",
                &format!("acme/{name}"),
            )
        };
        let mut state = InstallState::empty(&ws.path().join("state.json"));
        state.record(record("keep"));
        let mut broken = record("broken");
        state.record(broken.clone());
        converge_clients(&state, ws.path(), ConfigScope::Project, &roots, &arming_policy());
        assert_eq!(
            armed_bindings(home.path()),
            ["broken", "keep"],
            "precondition: both arm"
        );

        damage(
            &crate::install::hook_dispatch::payload_dir(home.path(), root, "broken"),
            &mut broken,
        );
        state.record(broken);
        let outcomes = converge_clients(&state, ws.path(), ConfigScope::Project, &roots, &arming_policy());
        (
            outcomes,
            armed_bindings(home.path()),
            super::test_fixture::claude_marker_present(ws.path()),
        )
    }

    /// One recorded hook whose payload is gone costs that hook its row and no
    /// other: the intact hook keeps its row and its registration.
    #[test]
    fn a_deleted_hook_payload_disarms_that_hook_alone() {
        let (outcomes, armed, registered) =
            converge_with_one_broken_hook(|payload, _| std::fs::remove_dir_all(payload).unwrap());

        assert_eq!(armed, ["keep"], "the intact hook must keep its dispatch row");
        assert!(registered, "the intact hook must keep its registration");
        assert_eq!(
            outcomes,
            vec![(ClientTarget::Claude, HookSync::Armed(1))],
            "{outcomes:?}"
        );
    }

    /// A new version whose `hook.toml` is not TOML, is absent, or is a directory
    /// costs that hook its row and no other. The record is re-stamped, as an
    /// install of that version leaves it, so only the manifest read can refuse.
    #[test]
    fn a_hook_whose_manifest_cannot_be_read_disarms_that_hook_alone() {
        let garbage = |payload: &Path| std::fs::write(payload.join(HOOK_MANIFEST_FILE), "not = = toml [[[").unwrap();
        let absent = |payload: &Path| std::fs::remove_file(payload.join(HOOK_MANIFEST_FILE)).unwrap();
        let directory = |payload: &Path| {
            std::fs::remove_file(payload.join(HOOK_MANIFEST_FILE)).unwrap();
            std::fs::create_dir_all(payload.join(HOOK_MANIFEST_FILE)).unwrap();
            std::fs::write(payload.join(HOOK_MANIFEST_FILE).join("x"), "x").unwrap();
        };
        for (variant, break_manifest) in [
            ("garbage", garbage as fn(&Path)),
            ("absent", absent),
            ("directory", directory),
        ] {
            let (outcomes, armed, registered) = converge_with_one_broken_hook(|payload, record| {
                break_manifest(payload);
                super::test_fixture::restamp(record, payload);
            });

            assert_eq!(armed, ["keep"], "{variant}: the intact hook must keep its dispatch row");
            assert!(registered, "{variant}: the intact hook must keep its registration");
            assert_eq!(
                outcomes,
                vec![(ClientTarget::Claude, HookSync::Armed(1))],
                "{variant}: {outcomes:?}"
            );
        }
    }

    /// A converge that writes back a deleted registration names every hook that
    /// registration serves, and one that writes nothing new names none.
    #[test]
    fn a_restored_registration_names_every_hook_it_serves() {
        let ws = tempfile::tempdir().unwrap();
        let home = tempfile::tempdir().unwrap();
        let roots = roots_for(home.path(), ws.path());
        let root = RootScope::Workspace(ws.path());
        let mut state = InstallState::empty(&ws.path().join("state.json"));
        for name in ["a", "b"] {
            state.record(hook_record_named(
                home.path(),
                root,
                &["claude"],
                name,
                "localhost:5000",
                &format!("acme/{name}"),
            ));
        }
        let converge = || converge_clients(&state, ws.path(), ConfigScope::Project, &roots, &arming_policy());
        let rewritten = |before: &SurfaceSnapshot| {
            rewritten_registrations(
                before,
                &state,
                ws.path(),
                ConfigScope::Project,
                &roots,
                &Invocation::WALKED,
            )
        };
        converge();
        std::fs::remove_file(ws.path().join(CLAUDE_LOCAL_SETTINGS)).unwrap();

        let deleted = surface_snapshot(ws.path(), ConfigScope::Project);
        converge();
        assert_eq!(
            rewritten(&deleted),
            std::collections::BTreeSet::from(["a".to_string(), "b".to_string()])
        );

        let intact = surface_snapshot(ws.path(), ConfigScope::Project);
        assert_eq!(converge(), vec![(ClientTarget::Claude, HookSync::Unchanged)]);
        assert!(rewritten(&intact).is_empty(), "nothing came back, so nothing is named");
    }

    /// A registration the surface already carried is never named, even when the
    /// same converge writes a new one for a sibling.
    #[test]
    fn only_the_hook_whose_registration_was_missing_is_named() {
        let ws = tempfile::tempdir().unwrap();
        let home = tempfile::tempdir().unwrap();
        let roots = roots_for(home.path(), ws.path());
        let root = RootScope::Workspace(ws.path());
        let mut state = InstallState::empty(&ws.path().join("state.json"));
        let record = |name: &str| {
            hook_record_named(
                home.path(),
                root,
                &["claude"],
                name,
                "localhost:5000",
                &format!("acme/{name}"),
            )
        };
        state.record(record("a"));
        converge_clients(&state, ws.path(), ConfigScope::Project, &roots, &arming_policy());
        let before = surface_snapshot(ws.path(), ConfigScope::Project);
        let mut b = record("b");
        let payload = crate::install::hook_dispatch::payload_dir(home.path(), root, "b");
        std::fs::write(
            payload.join(HOOK_MANIFEST_FILE),
            "schema = 1\nname = \"b\"\ndescription = \"a guard\"\n\n\
             [[hooks]]\nid = \"guard\"\nevent = \"PreToolUse\"\ntier = \"observer\"\n\
             matcher = \"Write\"\ncommand = \"sh guard.sh\"\n",
        )
        .unwrap();
        super::test_fixture::restamp(&mut b, &payload);
        state.record(b);

        converge_clients(&state, ws.path(), ConfigScope::Project, &roots, &arming_policy());

        assert_eq!(
            rewritten_registrations(
                &before,
                &state,
                ws.path(),
                ConfigScope::Project,
                &roots,
                &Invocation::WALKED
            ),
            std::collections::BTreeSet::from(["b".to_string()])
        );
    }

    /// An own-file surface carries a registration only when its document holds
    /// that registration's entry whole.
    #[test]
    fn an_own_file_registration_is_found_entry_by_entry() {
        let registration = |matcher: &str| crate::oci::hook::HookRegistration {
            event: "PreToolUse".to_string(),
            matcher: Some(matcher.to_string()),
            command: crate::oci::hook::HookCommand::Shell("/h/grim-hook codex PreToolUse t".to_string()),
            shell: None,
            timeout: Some(30),
            fields: Default::default(),
        };
        let (bash, write) = (registration("Bash"), registration("Write"));
        let document = |registrations: &[crate::oci::hook::HookRegistration]| {
            serde_json::to_string(&CodexVendor.hook_file_document(registrations).unwrap()).unwrap()
        };

        let both = document(&[bash.clone(), write.clone()]);
        assert!(registered_on(&CodexVendor, Some(&both), &bash));
        assert!(registered_on(&CodexVendor, Some(&both), &write));
        let write_only = document(std::slice::from_ref(&write));
        assert!(!registered_on(&CodexVendor, Some(&write_only), &bash));
        assert!(!registered_on(&CodexVendor, None, &bash));
    }

    /// A hook record for claude whose one entry registers at `matcher`, with
    /// `timeout` seconds when given.
    fn guard_at(
        home: &Path,
        root: RootScope<'_>,
        name: &str,
        tier: &str,
        matcher: &str,
        timeout: Option<u64>,
    ) -> crate::install::install_state::InstallRecord {
        let mut record = hook_record_named(home, root, &["claude"], name, "localhost:5000", &format!("acme/{name}"));
        let payload = crate::install::hook_dispatch::payload_dir(home, root, name);
        let timeout = timeout.map(|t| format!("timeout = {t}\n")).unwrap_or_default();
        std::fs::write(
            payload.join(HOOK_MANIFEST_FILE),
            format!(
                "schema = 1\nname = \"{name}\"\ndescription = \"a guard\"\n\n[[hooks]]\nid = \"guard\"\n\
                 event = \"PreToolUse\"\ntier = \"{tier}\"\nmatcher = \"{matcher}\"\ncommand = \"sh guard.sh\"\n\
                 {timeout}"
            ),
        )
        .unwrap();
        super::test_fixture::restamp(&mut record, &payload);
        record
    }

    /// A project where `inside` (at `Bash`) and `outside` (at `outside_matcher`)
    /// armed for claude through one whole-state converge.
    struct NamedRun {
        ws: tempfile::TempDir,
        home: tempfile::TempDir,
        roots: AnchorRoots,
        state: InstallState,
    }

    impl NamedRun {
        fn armed(outside_matcher: &str, timeouts: (Option<u64>, Option<u64>)) -> Self {
            Self::armed_as("observer", outside_matcher, timeouts)
        }

        fn armed_as(inside_tier: &str, outside_matcher: &str, timeouts: (Option<u64>, Option<u64>)) -> Self {
            let ws = tempfile::tempdir().unwrap();
            let home = tempfile::tempdir().unwrap();
            let roots = roots_for(home.path(), ws.path());
            let root = RootScope::Workspace(ws.path());
            let mut state = InstallState::empty(&ws.path().join("state.json"));
            state.record(guard_at(home.path(), root, "inside", inside_tier, "Bash", timeouts.0));
            state.record(guard_at(
                home.path(),
                root,
                "outside",
                "observer",
                outside_matcher,
                timeouts.1,
            ));
            converge_clients(&state, ws.path(), ConfigScope::Project, &roots, &arming_policy());
            assert_eq!(
                armed_bindings(home.path()),
                ["inside", "outside"],
                "precondition: both arm"
            );
            Self { ws, home, roots, state }
        }

        fn surface(&self) -> PathBuf {
            self.ws.path().join(CLAUDE_LOCAL_SETTINGS)
        }

        fn table(&self) -> PathBuf {
            crate::install::hook_dispatch::dispatch_path(self.home.path())
        }

        /// Converge as a run whose closure is `closure`, under `policy`.
        fn converge(&self, policy: &HookPolicy, closure: &[NodeKey]) -> Vec<(ClientTarget, HookSync)> {
            let closure: BTreeSet<NodeKey> = closure.iter().cloned().collect();
            let mut outcomes = converge_for(
                Some(policy),
                &self.state,
                self.ws.path(),
                ConfigScope::Project,
                &self.roots,
                Some(&closure),
            );
            outcomes.retain(|(client, _)| *client != ClientTarget::Qoder);
            outcomes
        }

        fn document(&self) -> serde_json::Value {
            serde_json::from_str(&std::fs::read_to_string(self.surface()).unwrap()).unwrap()
        }
    }

    fn hook_key(name: &str) -> NodeKey {
        (ArtifactKind::Hook, name.to_string())
    }

    /// With no hook in the closure a named run creates no registration file and
    /// drops no exclude rule: the rows it carries still name that file.
    #[test]
    fn a_named_converge_without_a_hook_leaves_a_deleted_registration_file_deleted() {
        let run = NamedRun::armed("Write", (None, None));
        git_worktree(run.ws.path());
        assert_eq!(
            ensure_settings_local_excluded(run.ws.path(), CLAUDE_LOCAL_SETTINGS),
            ExcludeOutcome::Added
        );
        std::fs::remove_file(run.surface()).unwrap();
        let table = std::fs::read(run.table()).unwrap();

        let outcomes = run.converge(&arming_policy(), &[(ArtifactKind::Skill, "carrier".to_string())]);

        assert!(!run.surface().exists(), "{outcomes:?}");
        assert_eq!(std::fs::read(run.table()).unwrap(), table);
        assert_eq!(
            ensure_settings_local_excluded(run.ws.path(), CLAUDE_LOCAL_SETTINGS),
            ExcludeOutcome::AlreadyPresent
        );
    }

    /// An element outside the closure is left alone, not re-rendered: a timeout
    /// the user changed and a key an older grim wrote both stay.
    #[test]
    fn a_named_converge_rewrites_no_byte_of_an_unnamed_element() {
        let run = NamedRun::armed("Write", (Some(5), Some(9)));
        let mut doc = run.document();
        let element = doc["hooks"]["PreToolUse"]
            .as_array_mut()
            .unwrap()
            .iter_mut()
            .find(|group| group["matcher"] == "Write")
            .map(|group| &mut group["hooks"][0])
            .unwrap();
        element["timeout"] = 77.into();
        element["statusMessage"] = "mine".into();
        std::fs::write(run.surface(), serde_json::to_string_pretty(&doc).unwrap()).unwrap();
        let surface = std::fs::read(run.surface()).unwrap();

        run.converge(&arming_policy(), &[hook_key("inside")]);

        assert_eq!(std::fs::read(run.surface()).unwrap(), surface);
    }

    /// The element a pre-native grim wrote for `matcher`, and the shim it runs.
    fn seed_retired_element(run: &NamedRun, matcher: &str) -> PathBuf {
        let shim = run.home.path().join("hooks/bin/grim-hook");
        let command = format!(
            "L='{}'\n[ -f \"$L\" ] && [ -x \"$L\" ] || exit 0\n\"$L\" run --client claude --event PreToolUse \
             --table '/old/dispatch.json' --root deadbeef\ns=$?\ncase \"$s\" in 0) exit 0 ;; *) exit 0 ;; esac",
            shim.display()
        );
        let mut doc = run.document();
        let element = doc["hooks"]["PreToolUse"]
            .as_array_mut()
            .unwrap()
            .iter_mut()
            .find(|group| group["matcher"] == matcher)
            .map(|group| &mut group["hooks"][0])
            .unwrap();
        element["command"] = command.into();
        element.as_object_mut().unwrap().remove("args");
        std::fs::write(run.surface(), serde_json::to_string_pretty(&doc).unwrap()).unwrap();
        std::fs::create_dir_all(shim.parent().unwrap()).unwrap();
        std::fs::write(&shim, "#!/bin/sh\n").unwrap();
        shim
    }

    /// A registration still running the retired shim cannot fire, so holding it
    /// would leave a gatekeeper allowing. Any run that reaches its client rewrites
    /// it, named or deleting, as convergence always has.
    #[test]
    fn a_named_converge_rewrites_an_unnamed_element_that_runs_the_retired_shim() {
        for closure in [vec![hook_key("inside")], vec![]] {
            let run = NamedRun::armed("Write", (None, None));
            seed_retired_element(&run, "Write");

            run.converge(&arming_policy(), &closure);

            let text = std::fs::read_to_string(run.surface()).unwrap();
            assert!(!text.contains("bin/grim-hook"), "{closure:?}: {text}");
            assert_eq!(armed_bindings(run.home.path()), ["inside", "outside"], "{closure:?}");
        }
    }

    /// The rewrite needs the row: an element with none cannot arm anything, and a
    /// row removed by hand stays removed.
    #[test]
    fn a_retired_element_with_no_row_stays_as_it_reads() {
        let run = NamedRun::armed("Write", (None, None));
        seed_retired_element(&run, "Write");
        let mut doc: serde_json::Value = serde_json::from_slice(&std::fs::read(run.table()).unwrap()).unwrap();
        for root in doc["roots"].as_object_mut().unwrap().values_mut() {
            root["hooks"]
                .as_array_mut()
                .unwrap()
                .retain(|row| row["artifact"] != "outside");
        }
        std::fs::write(run.table(), serde_json::to_vec_pretty(&doc).unwrap()).unwrap();
        let surface = std::fs::read(run.surface()).unwrap();

        run.converge(&arming_policy(), &[hook_key("inside")]);

        assert_eq!(std::fs::read(run.surface()).unwrap(), surface);
        assert_eq!(armed_bindings(run.home.path()), ["inside"]);
    }

    /// The own-file twin: every entry of a file the old grim rendered runs the shim.
    #[test]
    fn a_named_run_rewrites_a_carried_own_file_entry_that_runs_the_retired_shim() {
        let file = OwnFile::new();
        std::fs::write(&file.surface, r#"{"command":"L='/h/hooks/bin/grim-hook'"}"#).unwrap();
        let row = DispatchEntry {
            artifact: "outside".to_string(),
            id: "guard".to_string(),
            client: "codex".to_string(),
            event: grimoire_hook_core::table::DispatchEvent::Canonical(CanonicalEvent::PreToolUse),
            tier: crate::oci::hook::HookTier::Gatekeeper,
            matcher: None,
            handler: crate::oci::hook::HookHandler::Argv(vec!["true".to_string()]),
            timeout: None,
            payload: crate::oci::hook::HookPayloadMode::Stdin,
            payload_dir: PathBuf::from("/p"),
            resolved_digest: None,
            policy: None,
        };
        let standing = vec![row.clone()];
        let mut armed = ArmedClient {
            client: ClientTarget::Codex,
            surface: Some(file.surface.clone()),
            registrations: vec![codex_entry("Write", None)],
            rows: vec![row],
            row_roots: vec![RootToken::for_test(&"0".repeat(32))],
            every: vec![codex_entry("Write", None)],
            carried: Vec::new(),
            carried_roots: Vec::new(),
            natives: Vec::new(),
        };

        armed.narrow(&BTreeSet::new(), &standing);

        assert_eq!(armed.rows.len(), 1, "written, not carried");
        assert!(armed.carried.is_empty());
    }

    /// The shim serves every workspace on the machine, and one a named run or a
    /// delete does not touch may still reach it, so only a whole converge retires it.
    #[test]
    fn only_a_whole_converge_retires_the_legacy_shim() {
        let run = NamedRun::armed("Write", (None, None));
        let shim = seed_retired_element(&run, "Write");

        run.converge(&arming_policy(), &[hook_key("inside")]);
        assert!(shim.exists(), "a named converge keeps it");
        run.converge(&arming_policy(), &[]);
        assert!(shim.exists(), "a delete keeps it");

        converge_clients(
            &run.state,
            run.ws.path(),
            ConfigScope::Project,
            &run.roots,
            &arming_policy(),
        );
        assert!(!shim.exists(), "a whole converge retires it");
    }

    /// Claude's local file also holds settings pieces, which the rewrite of a
    /// retired element must leave as they read.
    #[test]
    fn a_retired_element_rewrite_leaves_the_settings_pieces_beside_it() {
        let run = NamedRun::armed("Write", (None, None));
        seed_retired_element(&run, "Write");
        let hooks = serde_json::to_string_pretty(&run.document()["hooks"]).unwrap();
        let (head, tail) = (
            "{\n  \"permissions\": {\"allow\": [\"Bash(ls:*)\"],   \"deny\": []},\n  \"hooks\": ",
            ",\n  \"model\":   \"opus\"\n}\n",
        );
        std::fs::write(run.surface(), format!("{head}{hooks}{tail}")).unwrap();

        run.converge(&arming_policy(), &[hook_key("inside")]);

        let text = std::fs::read_to_string(run.surface()).unwrap();
        assert!(!text.contains("bin/grim-hook"), "{text}");
        assert!(text.starts_with(head) && text.ends_with(tail), "{text}");
    }

    /// A stale row outside the closure comes back as its verified payload says,
    /// so a run cannot leave a gatekeeper dispatching a handler it no longer has.
    #[test]
    fn a_named_converge_refreshes_a_standing_row_from_the_payload() {
        let run = NamedRun::armed("Write", (None, None));
        let table = std::fs::read(run.table()).unwrap();
        let mut doc: serde_json::Value = serde_json::from_slice(&table).unwrap();
        for root in doc["roots"].as_object_mut().unwrap().values_mut() {
            for row in root["hooks"].as_array_mut().unwrap() {
                row["timeout"] = 1.into();
            }
        }
        std::fs::write(run.table(), serde_json::to_vec_pretty(&doc).unwrap()).unwrap();

        run.converge(&arming_policy(), &[hook_key("inside")]);

        assert_eq!(std::fs::read(run.table()).unwrap(), table);
    }

    /// A registration the closure shares with a hook outside it is written with
    /// the larger timeout, so the client never cuts that hook short.
    #[test]
    fn a_shared_registration_keeps_the_timeout_of_the_hook_outside_the_closure() {
        let run = NamedRun::armed("Bash", (Some(5), Some(30)));
        std::fs::remove_file(run.surface()).unwrap();

        run.converge(&arming_policy(), &[hook_key("inside")]);

        let doc = run.document();
        let groups = doc["hooks"]["PreToolUse"].as_array().unwrap();
        assert_eq!(groups.len(), 1, "{groups:?}");
        assert_eq!(groups[0]["hooks"][0]["timeout"], 30, "{groups:?}");
    }

    /// A pruned closure hook takes its timeout with it, and a hook outside the
    /// closure that shared the element keeps it: reaping it on the changed
    /// rendering would leave a gatekeeper unregistered with its row standing.
    #[test]
    fn a_pruned_sibling_leaves_the_unnamed_hook_its_shared_element() {
        let mut run = NamedRun::armed("Bash", (Some(60), Some(5)));
        run.state.remove(ArtifactKind::Hook, "inside");
        let surface = std::fs::read(run.surface()).unwrap();

        run.converge(&arming_policy(), &[hook_key("inside")]);

        assert_eq!(armed_bindings(run.home.path()), ["outside"]);
        assert_eq!(std::fs::read(run.surface()).unwrap(), surface);
    }

    fn claude_registration(home: &Path, matcher: &str, scope: ConfigScope) -> crate::oci::hook::HookRegistration {
        let paths = probe_armed_paths(home);
        let manifest = HookManifest::from_toml_str(&format!(
            "schema = 1\nname = \"g\"\ndescription = \"d\"\n\n[[hooks]]\nid = \"o\"\nevent = \"PreToolUse\"\n\
             tier = \"observer\"\nmatcher = \"{matcher}\"\ncommand = \"true\"\n"
        ))
        .unwrap();
        ClaudeVendor
            .hook_registration(
                &manifest.hooks[0],
                grimoire_hook_core::table::DispatchEvent::Canonical(CanonicalEvent::PreToolUse),
                &paths.launcher,
                &paths.token,
                HostOs::Unix,
                scope,
            )
            .unwrap()
    }

    fn pre_tool_use_groups(text: &str) -> Vec<serde_json::Value> {
        let doc: serde_json::Value = serde_json::from_str(text).unwrap();
        doc["hooks"]["PreToolUse"].as_array().cloned().unwrap_or_default()
    }

    /// How many elements of the surface grim owns, across every group.
    fn grim_elements(text: &str) -> usize {
        pre_tool_use_groups(text)
            .iter()
            .flat_map(|group| group["hooks"].as_array().cloned().unwrap_or_default())
            .filter(owned_element)
            .count()
    }

    fn unmarked(element: &serde_json::Value) -> serde_json::Value {
        let mut copy = element.clone();
        copy.as_object_mut().unwrap().remove(HOOK_MARKER_KEY);
        copy
    }

    /// A Claude settings file armed once, and the registration that armed it.
    fn armed_claude_surface() -> (
        tempfile::TempDir,
        PathBuf,
        crate::oci::hook::HookRegistration,
        serde_json::Value,
    ) {
        let dir = tempfile::tempdir().unwrap();
        let surface = dir.path().join("settings.local.json");
        let registration = claude_registration(dir.path(), "Bash", ConfigScope::Project);
        converge_splice(&ClaudeVendor, &surface, std::slice::from_ref(&registration), None).unwrap();
        let doc = serde_json::from_str(&std::fs::read_to_string(&surface).unwrap()).unwrap();
        (dir, surface, registration, doc)
    }

    /// Rewrites the `Bash` group of the armed surface to `hooks`.
    fn write_bash_hooks(surface: &Path, mut doc: serde_json::Value, hooks: Vec<serde_json::Value>) {
        doc["hooks"]["PreToolUse"][0]["hooks"] = hooks.into();
        std::fs::write(surface, serde_json::to_string_pretty(&doc).unwrap()).unwrap();
    }

    /// A form change replaces the owned element in place, marked or not.
    #[test]
    fn a_shell_form_element_is_replaced_by_the_exec_form() {
        for strip_marker in [false, true] {
            let (dir, surface, _shell, doc) = armed_claude_surface();
            let element = doc["hooks"]["PreToolUse"][0]["hooks"][0].clone();
            assert!(element.get("args").is_none(), "{element}");
            if strip_marker {
                write_bash_hooks(&surface, doc, vec![unmarked(&element)]);
            }
            let exec = claude_registration(dir.path(), "Bash", ConfigScope::Global);

            converge_splice(&ClaudeVendor, &surface, std::slice::from_ref(&exec), None).unwrap();

            let text = std::fs::read_to_string(&surface).unwrap();
            let groups = pre_tool_use_groups(&text);
            assert_eq!(groups.len(), 1, "{text}");
            let hooks = groups[0]["hooks"].as_array().unwrap();
            assert_eq!(hooks.len(), 1, "{text}");
            assert_eq!(hooks[0]["args"].as_array().unwrap().len(), 3, "{text}");
            assert!(hooks[0].get("shell").is_none(), "{text}");
            assert_eq!(hooks[0][HOOK_MARKER_KEY], HOOK_MARKER_VALUE, "{text}");
            assert_eq!(
                converge_splice(&ClaudeVendor, &surface, std::slice::from_ref(&exec), None).unwrap(),
                SurfaceWrite::Unchanged
            );
        }
    }

    /// The reverse change replaces the exec element with the shell one, marked or not.
    #[test]
    fn an_exec_form_element_is_replaced_by_the_shell_form() {
        for strip_marker in [false, true] {
            let dir = tempfile::tempdir().unwrap();
            let surface = dir.path().join("settings.local.json");
            let exec = claude_registration(dir.path(), "Bash", ConfigScope::Global);
            converge_splice(&ClaudeVendor, &surface, std::slice::from_ref(&exec), None).unwrap();
            let doc: serde_json::Value = serde_json::from_str(&std::fs::read_to_string(&surface).unwrap()).unwrap();
            let element = doc["hooks"]["PreToolUse"][0]["hooks"][0].clone();
            assert_eq!(element["args"].as_array().unwrap().len(), 3, "{element}");
            if strip_marker {
                write_bash_hooks(&surface, doc, vec![unmarked(&element)]);
            }
            let shell = claude_registration(dir.path(), "Bash", ConfigScope::Project);

            converge_splice(&ClaudeVendor, &surface, std::slice::from_ref(&shell), None).unwrap();

            let text = std::fs::read_to_string(&surface).unwrap();
            let groups = pre_tool_use_groups(&text);
            assert_eq!(groups.len(), 1, "{text}");
            let hooks = groups[0]["hooks"].as_array().unwrap();
            assert_eq!(hooks.len(), 1, "{text}");
            assert!(hooks[0].get("args").is_none(), "{text}");
            assert!(
                hooks[0]["command"].as_str().unwrap().contains(" claude PreToolUse "),
                "{text}"
            );
            assert_eq!(
                converge_splice(&ClaudeVendor, &surface, std::slice::from_ref(&shell), None).unwrap(),
                SurfaceWrite::Unchanged
            );
        }
    }

    /// A client that rewrites the file and drops the marker must not make the
    /// next converge append a second element, or leave one behind on disarm.
    #[test]
    fn a_client_rewrite_that_drops_the_marker_leaves_one_element() {
        let (_dir, surface, registration, doc) = armed_claude_surface();
        let element = doc["hooks"]["PreToolUse"][0]["hooks"][0].clone();
        write_bash_hooks(&surface, doc, vec![unmarked(&element)]);

        converge_splice(&ClaudeVendor, &surface, std::slice::from_ref(&registration), None).unwrap();

        let text = std::fs::read_to_string(&surface).unwrap();
        let groups = pre_tool_use_groups(&text);
        assert_eq!(groups[0]["hooks"], serde_json::json!([element]), "{text}");

        converge_splice(&ClaudeVendor, &surface, &[], None).unwrap();
        let text = std::fs::read_to_string(&surface).unwrap();
        assert_eq!(grim_elements(&text), 0, "{text}");
    }

    /// Copies an older grim left behind collapse to the one that is wanted.
    #[test]
    fn copies_already_in_a_group_collapse_to_one() {
        let (_dir, surface, registration, doc) = armed_claude_surface();
        let element = doc["hooks"]["PreToolUse"][0]["hooks"][0].clone();
        let mut hooks = vec![unmarked(&element); 5];
        hooks.push(element.clone());
        write_bash_hooks(&surface, doc, hooks);

        converge_splice(&ClaudeVendor, &surface, std::slice::from_ref(&registration), None).unwrap();

        let text = std::fs::read_to_string(&surface).unwrap();
        assert_eq!(grim_elements(&text), 1, "{text}");
        assert!(matches!(
            converge_splice(&ClaudeVendor, &surface, std::slice::from_ref(&registration), None).unwrap(),
            SurfaceWrite::Unchanged
        ));
    }

    /// Disarming removes every copy and leaves the user's own hooks as they read.
    #[test]
    fn a_user_hook_beside_the_copies_survives_disarm() {
        let (_dir, surface, _registration, doc) = armed_claude_surface();
        let element = doc["hooks"]["PreToolUse"][0]["hooks"][0].clone();
        let user: Vec<serde_json::Value> = [
            "echo mine",
            "echo grim-hook",
            "/opt/x/grim-hook-wrapper a b c",
            "env X=1 /h/grim-hook claude PreToolUse 0123456789abcdef0123456789abcdef",
            "/opt/x/hooks/bin/grim-hook-wrapper a b c",
        ]
        .iter()
        .map(|command| serde_json::json!({"type": "command", "command": command}))
        .collect();
        let mut hooks = vec![unmarked(&element); 5];
        hooks.push(element);
        hooks.extend(user.iter().cloned());
        write_bash_hooks(&surface, doc, hooks);

        converge_splice(&ClaudeVendor, &surface, &[], None).unwrap();

        let text = std::fs::read_to_string(&surface).unwrap();
        assert_eq!(
            pre_tool_use_groups(&text)[0]["hooks"],
            serde_json::Value::Array(user),
            "{text}"
        );
    }

    /// A group a named run holds keeps one element and loses the copies.
    #[test]
    fn a_held_group_keeps_one_element() {
        let (dir, surface, registration, doc) = armed_claude_surface();
        let element = doc["hooks"]["PreToolUse"][0]["hooks"][0].clone();
        write_bash_hooks(&surface, doc, vec![unmarked(&element); 4]);

        converge_splice_holding(&ClaudeVendor, &surface, &[], std::slice::from_ref(&registration), None).unwrap();

        let text = std::fs::read_to_string(&surface).unwrap();
        assert_eq!(grim_elements(&text), 1, "{text}");
        assert!(owns_anything(&ClaudeVendor, dir.path(), Some(&surface), None));
    }

    /// A held group keeps the held registration's exact element, not merely the first.
    #[test]
    fn a_held_group_keeps_the_exact_element_over_an_earlier_owned_one() {
        let (_dir, surface, registration, doc) = armed_claude_surface();
        let element = doc["hooks"]["PreToolUse"][0]["hooks"][0].clone();
        let mut other = element.clone();
        other["timeout"] = 99.into();
        write_bash_hooks(&surface, doc, vec![other, element.clone()]);

        converge_splice_holding(&ClaudeVendor, &surface, &[], std::slice::from_ref(&registration), None).unwrap();

        let text = std::fs::read_to_string(&surface).unwrap();
        assert_eq!(
            pre_tool_use_groups(&text)[0]["hooks"],
            serde_json::json!([element]),
            "{text}"
        );
        assert!(matches!(
            converge_splice_holding(&ClaudeVendor, &surface, &[], std::slice::from_ref(&registration), None).unwrap(),
            SurfaceWrite::Unchanged
        ));
    }

    /// `element` with its call aimed at another root, or at another event.
    fn aimed_elsewhere(element: &serde_json::Value, other_root: bool) -> serde_json::Value {
        let mut copy = element.clone();
        let command = copy["command"].as_str().unwrap().to_owned();
        let command = if other_root {
            let (head, _) = command.rsplit_once(' ').unwrap();
            format!("{head} {}", "0".repeat(32))
        } else {
            command.replace(" PreToolUse ", " Stop ")
        };
        assert_ne!(copy["command"], command.as_str());
        copy["command"] = command.into();
        copy
    }

    /// Another root's or event's dispatcher row is owned, but is not this registration.
    #[test]
    fn a_dispatcher_row_for_another_root_or_event_is_not_this_registration() {
        for other_root in [true, false] {
            let (_dir, surface, registration, doc) = armed_claude_surface();
            let element = doc["hooks"]["PreToolUse"][0]["hooks"][0].clone();
            write_bash_hooks(&surface, doc, vec![aimed_elsewhere(&element, other_root)]);
            let text = std::fs::read_to_string(&surface).unwrap();

            assert!(!element_on(&ClaudeVendor, Some(&text), &registration), "{text}");
        }
    }

    /// The registration's own element counts without its marker, and under a retimed timeout.
    #[test]
    fn the_registrations_own_element_counts_without_its_marker_or_timeout() {
        let (_dir, surface, registration, doc) = armed_claude_surface();
        let element = doc["hooks"]["PreToolUse"][0]["hooks"][0].clone();
        let mut retimed = unmarked(&element);
        retimed["timeout"] = 99.into();
        for held in [element.clone(), unmarked(&element), retimed] {
            write_bash_hooks(&surface, doc.clone(), vec![held]);
            let text = std::fs::read_to_string(&surface).unwrap();
            assert!(element_on(&ClaudeVendor, Some(&text), &registration), "{text}");
        }
    }

    /// A held group keeps the element that stands for the registration, not an
    /// earlier row aimed at another root.
    #[test]
    fn a_held_group_keeps_the_element_that_stands_for_it_over_a_wrong_root_row() {
        let (_dir, surface, registration, doc) = armed_claude_surface();
        let element = doc["hooks"]["PreToolUse"][0]["hooks"][0].clone();
        let mut retimed = element.clone();
        retimed["timeout"] = 99.into();
        for right in [element.clone(), retimed] {
            write_bash_hooks(
                &surface,
                doc.clone(),
                vec![aimed_elsewhere(&element, true), right.clone()],
            );

            converge_splice_holding(&ClaudeVendor, &surface, &[], std::slice::from_ref(&registration), None).unwrap();

            let text = std::fs::read_to_string(&surface).unwrap();
            assert_eq!(
                pre_tool_use_groups(&text)[0]["hooks"],
                serde_json::json!([right]),
                "{text}"
            );
        }
    }

    /// A registration whose matcher changed leaves no owned element in the old group.
    #[test]
    fn a_changed_matcher_leaves_nothing_in_the_old_group() {
        let (dir, surface, _registration, _doc) = armed_claude_surface();
        let write = claude_registration(dir.path(), "Write", ConfigScope::Project);

        converge_splice(&ClaudeVendor, &surface, std::slice::from_ref(&write), None).unwrap();

        let text = std::fs::read_to_string(&surface).unwrap();
        for group in pre_tool_use_groups(&text) {
            let owned = group["hooks"]
                .as_array()
                .unwrap()
                .iter()
                .filter(|e| owned_element(e))
                .count();
            assert_eq!(owned, usize::from(group["matcher"] == "Write"), "{text}");
        }
        assert_eq!(grim_elements(&text), 1, "{text}");
        assert!(matches!(
            converge_splice(&ClaudeVendor, &surface, std::slice::from_ref(&write), None).unwrap(),
            SurfaceWrite::Unchanged
        ));
    }

    /// Two identical marked elements in a wanted group collapse to one.
    #[test]
    fn identical_marked_elements_in_a_wanted_group_collapse() {
        let (_dir, surface, registration, doc) = armed_claude_surface();
        let element = doc["hooks"]["PreToolUse"][0]["hooks"][0].clone();
        write_bash_hooks(&surface, doc, vec![element.clone(), element]);

        converge_splice(&ClaudeVendor, &surface, std::slice::from_ref(&registration), None).unwrap();

        let text = std::fs::read_to_string(&surface).unwrap();
        assert_eq!(grim_elements(&text), 1, "{text}");
        assert!(matches!(
            converge_splice(&ClaudeVendor, &surface, std::slice::from_ref(&registration), None).unwrap(),
            SurfaceWrite::Unchanged
        ));
    }

    const OWNED_CALL: &str = "/h/grim-hook claude PreToolUse 0123456789abcdef0123456789abcdef";

    #[test]
    fn owned_element_accepts_the_marker_the_dispatcher_call_and_the_retired_shim() {
        assert!(owned_element(&serde_json::json!({
            "command": "x", HOOK_MARKER_KEY: HOOK_MARKER_VALUE
        })));
        assert!(owned_element(
            &serde_json::json!({"type": "command", "command": OWNED_CALL})
        ));
        assert!(owned_element(&serde_json::json!({
            "command": "/h/grim-hook",
            "args": ["claude", "PreToolUse", "0123456789abcdef0123456789abcdef"],
        })));
        let retired = "L='/home/u/.grimoire/hooks/bin/grim-hook'\n[ -f \"$L\" ] && [ -x \"$L\" ] || exit 0\n\"$L\" run --client claude";
        assert!(owned_element(&serde_json::json!({"command": retired})));
    }

    #[test]
    fn owned_element_refuses_what_is_not_grims() {
        for command in [
            "echo grim-hook",
            "/opt/x/grim-hook-wrapper a b c",
            "env X=1 /h/grim-hook claude PreToolUse 0123456789abcdef0123456789abcdef",
            "/opt/x/hooks/bin/grim-hook-wrapper a b c",
        ] {
            assert!(!owned_element(&serde_json::json!({"command": command})), "{command}");
        }
        assert!(!owned_element(&serde_json::json!({"type": "command"})));
    }

    /// An element a client re-wrote without the marker is still grim's.
    #[test]
    fn owns_anything_sees_a_marker_less_dispatcher_element() {
        let (dir, surface, _registration, mut doc) = armed_claude_surface();
        let element = doc["hooks"]["PreToolUse"][0]["hooks"][0].clone();
        doc["hooks"]["PreToolUse"][0]["hooks"][0] = unmarked(&element);
        std::fs::write(&surface, serde_json::to_string_pretty(&doc).unwrap()).unwrap();

        assert!(owns_anything(&ClaudeVendor, dir.path(), Some(&surface), None));
    }

    /// The probe stays true for every element grim writes, marker removed.
    #[test]
    fn the_surface_probe_holds_for_every_rendered_form_without_the_marker() {
        use hook_command::{CommandForm, WindowsShell};
        let token = "0123456789abcdef0123456789abcdef";
        let paths = [
            "/home/u/.grimoire/hooks/grim-hook",
            "/home/my dev/hooks/grim-hook",
            "/home/o'brien/hooks/grim-hook",
            r"C:\Users\dev\hooks\grim-hook.exe",
            r"C:\Users\my dev\hooks\grim-hook.exe",
            r"C:\Users\o'brien\hooks\grim-hook.exe",
            "C:\\Users\\a\u{2018}b\\hooks\\grim-hook.exe",
        ];
        let forms = [
            CommandForm::Exec,
            CommandForm::Shell(WindowsShell::PowerShell),
            CommandForm::Shell(WindowsShell::Cmd),
        ];
        let mut checked = 0;
        for form in forms {
            for host_os in [HostOs::Unix, HostOs::Windows] {
                for path in paths {
                    let Ok(rendered) = hook_command::render(form, Path::new(path), "claude", "Stop", token, host_os)
                    else {
                        continue;
                    };
                    let element = match rendered.command {
                        crate::oci::hook::HookCommand::Shell(command) => serde_json::json!({"command": command}),
                        crate::oci::hook::HookCommand::Argv(argv) => {
                            serde_json::json!({"command": argv[0], "args": argv[1..]})
                        }
                        crate::oci::hook::HookCommand::Native(_) => unreachable!("render yields a launcher command"),
                    };
                    let text = serde_json::json!({"hooks": {"Stop": [{"hooks": [element]}]}}).to_string();
                    assert!(text_may_hold_registration(&text), "{form:?} {host_os:?} {path}: {text}");
                    checked += 1;
                }
            }
        }
        assert!(checked > 20, "{checked}");
        assert!(!text_may_hold_registration(
            r#"{"permissions":{"allow":["Bash(grim-hook:*)"]}}"#
        ));
    }

    /// A surface grim cannot edit withdraws the rows of the hooks this run writes
    /// there and no other, so a hook outside the closure stays as it read. A run
    /// that writes no hook there never hits the edit, which is what a delete is.
    #[test]
    fn an_unparseable_surface_drops_only_the_rows_the_run_writes() {
        let run = NamedRun::armed("Write", (None, None));
        std::fs::write(run.surface(), "{ not json").unwrap();

        assert_eq!(
            run.converge(&arming_policy(), &[hook_key("inside")]),
            vec![(ClientTarget::Claude, HookSync::NotArmed(ArmRefusal::SurfaceUnreadable))]
        );
        assert_eq!(armed_bindings(run.home.path()), ["outside"]);
        assert_eq!(std::fs::read_to_string(run.surface()).unwrap(), "{ not json");

        assert_eq!(
            run.converge(&arming_policy(), &[]),
            vec![(ClientTarget::Claude, HookSync::Unchanged)]
        );
        assert_eq!(armed_bindings(run.home.path()), ["outside"]);
    }

    /// A gatekeeper is unregistered only while no element stands at its event and
    /// matcher. A retimed element still registers it, an observer is never named,
    /// and a hook whose row went is not one a client could run.
    #[test]
    fn only_a_gatekeeper_with_a_row_and_no_element_is_unregistered() {
        let run = NamedRun::armed_as("gatekeeper", "Write", (Some(5), None));
        let unregistered = || {
            unregistered_gatekeepers(
                &run.state,
                run.ws.path(),
                ConfigScope::Project,
                &run.roots,
                &Invocation::WALKED,
            )
        };
        assert!(unregistered().is_empty(), "both elements stand");

        let mut doc = run.document();
        let groups = doc["hooks"]["PreToolUse"].as_array_mut().unwrap();
        let bash = groups.iter_mut().find(|group| group["matcher"] == "Bash").unwrap();
        bash["hooks"][0]["timeout"] = 77.into();
        std::fs::write(run.surface(), serde_json::to_string_pretty(&doc).unwrap()).unwrap();
        assert!(unregistered().is_empty(), "a retimed element still registers it");

        std::fs::write(run.surface(), "{}").unwrap();
        let inside = BTreeMap::from([("inside".to_string(), vec![ClientTarget::Claude])]);
        assert_eq!(unregistered(), inside);

        std::fs::remove_file(run.surface()).unwrap();
        assert_eq!(unregistered(), inside);

        let mut table: serde_json::Value = serde_json::from_slice(&std::fs::read(run.table()).unwrap()).unwrap();
        for root in table["roots"].as_object_mut().unwrap().values_mut() {
            root["hooks"] = serde_json::json!([]);
        }
        std::fs::write(run.table(), serde_json::to_vec_pretty(&table).unwrap()).unwrap();
        assert!(unregistered().is_empty(), "with no row nothing claims it is armed");
    }

    /// A registration file saved with a byte-order mark is read past it: the
    /// status read still sees both elements, a register leaves the user's key,
    /// and the BOM survives the write.
    #[test]
    fn a_bom_prefixed_registration_file_is_read_registered_into_and_keeps_its_bom() {
        let run = NamedRun::armed_as("gatekeeper", "Write", (None, None));
        let unregistered = || {
            unregistered_gatekeepers(
                &run.state,
                run.ws.path(),
                ConfigScope::Project,
                &run.roots,
                &Invocation::WALKED,
            )
        };
        let bom = |text: &str| std::fs::write(run.surface(), format!("\u{feff}{text}")).unwrap();

        let armed = std::fs::read_to_string(run.surface()).unwrap();
        bom(&armed);
        assert!(unregistered().is_empty(), "status reads the elements past the BOM");

        bom(r#"{"theme":"dark"}"#);
        assert!(
            !unregistered().is_empty(),
            "the BOM file without the elements reads as unregistered"
        );
        converge_clients(
            &run.state,
            run.ws.path(),
            ConfigScope::Project,
            &run.roots,
            &arming_policy(),
        );

        let raw = std::fs::read_to_string(run.surface()).unwrap();
        assert!(raw.starts_with('\u{feff}'), "the BOM survives the register: {raw:?}");
        assert!(raw.contains(HOOK_MARKER_VALUE), "{raw}");
        assert!(raw.contains(r#""theme""#), "the user's key stays: {raw}");
        assert!(unregistered().is_empty());
    }

    #[test]
    fn a_bom_prefixed_registration_file_keeps_its_bom_when_the_registration_is_removed() {
        let run = NamedRun::armed("Write", (None, None));
        let armed = std::fs::read_to_string(run.surface()).unwrap();
        std::fs::write(run.surface(), format!("\u{feff}{armed}")).unwrap();
        let empty = InstallState::empty(&run.ws.path().join("state.json"));

        converge_clients(
            &empty,
            run.ws.path(),
            ConfigScope::Project,
            &run.roots,
            &arming_policy(),
        );

        let raw = std::fs::read_to_string(run.surface()).unwrap();
        assert!(raw.starts_with('\u{feff}'), "the BOM survives the removal: {raw:?}");
        assert!(!raw.contains(HOOK_MARKER_VALUE), "the registration is gone: {raw}");
    }

    /// A refused run stripped the surface and said why. No convergence restores
    /// it until the cause is fixed, so naming one as the remedy would be false.
    #[test]
    fn an_arming_refusal_names_no_unregistered_gatekeeper() {
        let ws = tempfile::tempdir().unwrap();
        let home = ws.path().join("home");
        std::fs::create_dir_all(&home).unwrap();
        let roots = roots_for(&home, ws.path());
        let root = RootScope::Workspace(ws.path());
        let mut state = InstallState::empty(&ws.path().join("state.json"));
        state.record(guard_at(&home, root, "gate", "gatekeeper", "Bash", None));
        let trust = |_: &str, _: &LockedSource| true;
        let rows: Vec<DispatchEntry> =
            desired_entries(&ClaudeVendor, &state, &roots, root, &trust, &Invocation::WALKED)
                .into_iter()
                .map(|hook| hook.entry)
                .collect();
        let guard = DispatchGuard::try_acquire(&home).unwrap();
        let token = crate::install::hook_dispatch::root_token(&home, root).unwrap();
        crate::install::hook_dispatch::converge_root(&home, &guard, &token, root, &rows).unwrap();
        assert_eq!(armed_bindings(&home), ["gate"], "precondition: a row stands");
        assert_eq!(
            arming_refusal(&home, ws.path(), ConfigScope::Project),
            Some(ArmRefusal::GrimHomeInWorkspace)
        );

        assert!(
            unregistered_gatekeepers(&state, ws.path(), ConfigScope::Project, &roots, &Invocation::WALKED).is_empty()
        );
    }

    /// One codex registration per name: `Read`, `Write` and `Bash` entries of one
    /// own-file surface, driven straight through `sync_for_state`.
    fn codex_entry(matcher: &str, timeout: Option<u64>) -> crate::oci::hook::HookRegistration {
        crate::oci::hook::HookRegistration {
            event: "PreToolUse".to_string(),
            matcher: Some(matcher.to_string()),
            command: crate::oci::hook::HookCommand::Shell("/h/grim-hook codex PreToolUse t".to_string()),
            shell: None,
            timeout,
            fields: Default::default(),
        }
    }

    struct OwnFile {
        ws: tempfile::TempDir,
        home: tempfile::TempDir,
        surface: PathBuf,
    }

    impl OwnFile {
        fn new() -> Self {
            let ws = tempfile::tempdir().unwrap();
            let surface = ws.path().join("hooks.json");
            Self {
                ws,
                home: tempfile::tempdir().unwrap(),
                surface,
            }
        }

        fn sync(
            &self,
            own: &[crate::oci::hook::HookRegistration],
            every: &[crate::oci::hook::HookRegistration],
        ) -> HookSync {
            sync_for_state(
                &CodexVendor,
                self.ws.path(),
                ConfigScope::Global,
                self.home.path(),
                Some(&self.surface),
                own,
                every,
                DispatchWrite::Unchanged,
                false,
                &DispatchGuard::try_acquire(self.home.path()).unwrap(),
            )
            .unwrap()
        }

        fn matchers(&self) -> Vec<String> {
            let doc: serde_json::Value = serde_json::from_slice(&std::fs::read(&self.surface).unwrap()).unwrap();
            doc["hooks"]["PreToolUse"]
                .as_array()
                .unwrap()
                .iter()
                .map(|group| group["matcher"].as_str().unwrap().to_string())
                .collect()
        }
    }

    /// Codex keys its stored trust on an entry's position, so carrying an
    /// unchanged own file must not reorder it around the closure.
    #[test]
    fn a_named_run_rewrites_no_byte_of_an_own_file_it_carries() {
        let file = OwnFile::new();
        let every = [
            codex_entry("Read", None),
            codex_entry("Write", None),
            codex_entry("Bash", None),
        ];
        file.sync(&every, &every);
        let bytes = std::fs::read(&file.surface).unwrap();

        let outcome = file.sync(&every[1..2], &every);

        assert_eq!(outcome, HookSync::Unchanged);
        assert_eq!(std::fs::read(&file.surface).unwrap(), bytes);
    }

    /// A hook outside the closure gets no entry the file lacks, and the file
    /// keeps the ones it has in desired order.
    #[test]
    fn a_named_run_adds_no_unnamed_entry_to_an_own_file() {
        let file = OwnFile::new();
        let every = [
            codex_entry("Read", None),
            codex_entry("Write", None),
            codex_entry("Bash", None),
        ];
        file.sync(&every[..1], &every[..1]);

        file.sync(&every[2..], &every);

        assert_eq!(file.matchers(), ["Read", "Bash"]);

        std::fs::remove_file(&file.surface).unwrap();
        file.sync(&every[2..], &every);

        assert_eq!(file.matchers(), ["Bash"]);
    }

    /// The own-file twin of the pruned sibling: the entry survives whatever
    /// timeout the sibling left on it.
    #[test]
    fn a_pruned_sibling_leaves_an_own_file_entry_it_timed() {
        let file = OwnFile::new();
        let (gone, kept) = (codex_entry("Bash", Some(60)), codex_entry("Bash", Some(5)));
        file.sync(&[gone.clone(), kept.clone()], &[gone, kept.clone()]);

        file.sync(&[], std::slice::from_ref(&kept));

        assert_eq!(file.matchers(), ["Bash"]);
        let text = std::fs::read_to_string(&file.surface).unwrap();
        assert!(registered_on(&CodexVendor, Some(&text), &kept), "{text}");
    }

    /// A delete writes no entry: the render drops the deleted hook's and keeps a
    /// survivor's, and the last hook out takes the file with it.
    #[test]
    fn a_delete_drops_its_own_file_entry_and_keeps_the_survivors() {
        let file = OwnFile::new();
        let every = [codex_entry("Bash", None), codex_entry("Write", None)];
        file.sync(&every, &every);

        file.sync(&[], &every[..1]);
        assert_eq!(file.matchers(), ["Bash"]);

        assert_eq!(file.sync(&[], &[]), HookSync::Disarmed);
        assert!(!file.surface.exists());
    }

    /// A timeout rendered as `None` matches an entry under any timeout, on
    /// either client's spelling; nothing else may differ.
    #[test]
    fn a_registration_rendered_bare_reads_an_entry_under_any_timeout() {
        let document = |registrations: &[crate::oci::hook::HookRegistration]| {
            serde_json::to_string(&CodexVendor.hook_file_document(registrations).unwrap()).unwrap()
        };
        let timed = document(&[codex_entry("Bash", Some(60))]);
        assert!(element_on(&CodexVendor, Some(&timed), &codex_entry("Bash", Some(5))));
        assert!(!element_on(&CodexVendor, Some(&timed), &codex_entry("Write", Some(60))));
        assert!(registered_on(&CodexVendor, Some(&timed), &codex_entry("Bash", None)));
        assert!(!registered_on(
            &CodexVendor,
            Some(&timed),
            &codex_entry("Bash", Some(5))
        ));
        assert!(!registered_on(&CodexVendor, Some(&timed), &codex_entry("Write", None)));
        let mut match_all = codex_entry("Bash", None);
        match_all.matcher = None;
        assert!(!registered_on(&CodexVendor, Some(&timed), &match_all));

        let copilot = crate::install::vendor_copilot::CopilotVendor;
        let exec = |matcher: &str, timeout| crate::oci::hook::HookRegistration {
            command: crate::oci::hook::HookCommand::Argv(vec!["/h/grim-hook".to_string(), "copilot".to_string()]),
            ..codex_entry(matcher, timeout)
        };
        let timed = serde_json::to_string(&copilot.hook_file_document(&[exec("Bash", Some(60))]).unwrap()).unwrap();
        assert!(registered_on(&copilot, Some(&timed), &exec("Bash", None)));
        assert!(!registered_on(&copilot, Some(&timed), &exec("Write", None)));
    }

    /// Entries of one `shell-guard` artifact: `(id, matcher, extra TOML lines)`, each
    /// an observer at `PreToolUse` with a 30 s timeout.
    fn passthrough_manifest(entries: &[(&str, &str, &str)]) -> String {
        let mut text = "schema = 1\nname = \"shell-guard\"\ndescription = \"d\"\n".to_string();
        for (id, matcher, extra) in entries {
            text.push_str(&format!(
                "\n[[hooks]]\nid = \"{id}\"\nevent = \"PreToolUse\"\ntier = \"observer\"\nmatcher = \"{matcher}\"\n\
                 timeout = 30\ncommand = \"sh guard.sh\"\n{extra}\n"
            ));
        }
        text
    }

    /// Claude project converge over `manifest`; returns the settings document and
    /// the dispatch table's roots.
    fn converge_claude(
        ws: &Path,
        home: &Path,
        manifest: &str,
    ) -> (serde_json::Value, serde_json::Map<String, serde_json::Value>) {
        let roots = roots_for(home, ws);
        let root = RootScope::Workspace(ws);
        let mut state = InstallState::empty(&ws.join("state.json"));
        let mut record = hook_record(home, root, &["claude"]);
        let payload = crate::install::hook_dispatch::payload_dir(home, root, "shell-guard");
        std::fs::write(payload.join(HOOK_MANIFEST_FILE), manifest).unwrap();
        super::test_fixture::restamp(&mut record, &payload);
        state.record(record);
        converge_clients(&state, ws, ConfigScope::Project, &roots, &arming_policy());
        let settings: serde_json::Value =
            serde_json::from_str(&std::fs::read_to_string(ws.join(CLAUDE_LOCAL_SETTINGS)).unwrap()).unwrap();
        let table: serde_json::Value = serde_json::from_str(
            &std::fs::read_to_string(crate::install::hook_dispatch::dispatch_path(home))
                .unwrap_or_else(|_| r#"{"roots":{}}"#.to_string()),
        )
        .unwrap();
        (settings, table["roots"].as_object().unwrap().clone())
    }

    /// Claude project converge over `manifest`; returns the settings elements at
    /// `PreToolUse` and the dispatch table's roots.
    fn converge_passthrough(
        ws: &Path,
        home: &Path,
        manifest: &str,
    ) -> (Vec<serde_json::Value>, serde_json::Map<String, serde_json::Value>) {
        let (settings, roots) = converge_claude(ws, home, manifest);
        let elements = settings["hooks"]["PreToolUse"]
            .as_array()
            .map(|groups| {
                groups
                    .iter()
                    .flat_map(|g| g["hooks"].as_array().cloned().unwrap_or_default())
                    .collect()
            })
            .unwrap_or_default();
        (elements, roots)
    }

    /// The hook ids a table root runs.
    fn root_ids(root: &serde_json::Value) -> Vec<&str> {
        root["hooks"]
            .as_array()
            .unwrap()
            .iter()
            .map(|r| r["id"].as_str().unwrap())
            .collect()
    }

    #[test]
    fn hooks_with_equal_fields_share_a_partition_and_differing_fields_split() {
        let ws = tempfile::tempdir().unwrap();
        let home = tempfile::tempdir().unwrap();
        let manifest = passthrough_manifest(&[
            ("base", "Bash", ""),
            ("one", "Bash", "[hooks.claude]\nstatusMessage = \"b\""),
            ("two", "Bash", "[hooks.claude]\nstatusMessage = \"c\""),
            ("same", "Bash", "[hooks.claude]\nstatusMessage = \"b\""),
        ]);
        let (elements, roots) = converge_passthrough(ws.path(), home.path(), &manifest);

        assert_eq!(elements.len(), 3, "{elements:#?}");
        let with = |message: &str| elements.iter().find(|e| e["statusMessage"] == message).unwrap();
        assert_ne!(with("b")["command"], with("c")["command"], "one partition root each");
        let base = elements.iter().find(|e| e.get("statusMessage").is_none()).unwrap();
        assert_eq!(roots.len(), 3, "{roots:#?}");
        // Each launcher call runs only its own partition's hooks.
        let ids_for = |element: &serde_json::Value| {
            let command = element["command"]
                .as_str()
                .or_else(|| element["args"][2].as_str())
                .unwrap()
                .to_string();
            let args = element["args"].to_string();
            let (_, root) = roots
                .iter()
                .find(|(token, _)| command.contains(token.as_str()) || args.contains(token.as_str()))
                .unwrap();
            let mut ids = root_ids(root);
            ids.sort_unstable();
            ids.into_iter().map(str::to_string).collect::<Vec<_>>()
        };
        assert_eq!(ids_for(base), ["base"]);
        assert_eq!(ids_for(with("b")), ["one", "same"]);
        assert_eq!(ids_for(with("c")), ["two"]);
    }

    #[test]
    fn a_hook_without_fields_keeps_its_element_and_a_vanished_partition_is_reaped() {
        let ws = tempfile::tempdir().unwrap();
        let home = tempfile::tempdir().unwrap();
        let plain = passthrough_manifest(&[("base", "Bash", "")]);
        let (alone, alone_roots) = converge_passthrough(ws.path(), home.path(), &plain);

        let both = passthrough_manifest(&[
            ("base", "Bash", ""),
            ("x", "Bash", "[hooks.claude]\nstatusMessage = \"b\""),
        ]);
        let (with, with_roots) = converge_passthrough(ws.path(), home.path(), &both);
        assert_eq!(with.len(), 2);
        assert_eq!(with_roots.len(), 2);
        assert!(alone.iter().all(|e| with.contains(e)), "the base element is unchanged");

        let (after, after_roots) = converge_passthrough(ws.path(), home.path(), &plain);
        assert_eq!(
            after, alone,
            "the partition element is removed, the base one is byte-identical"
        );
        assert_eq!(after_roots, alone_roots, "the partition root's rows are removed");
    }

    #[test]
    fn a_timeout_override_bounds_both_the_element_and_the_dispatch_row() {
        let ws = tempfile::tempdir().unwrap();
        let home = tempfile::tempdir().unwrap();
        let manifest = passthrough_manifest(&[("fast", "Bash", "[hooks.claude]\ntimeout = 10")]);
        let (elements, roots) = converge_passthrough(ws.path(), home.path(), &manifest);
        assert_eq!(elements.len(), 1);
        assert_eq!(elements[0]["timeout"], 10);
        let row = &roots.values().next().unwrap()["hooks"][0];
        assert_eq!(row["timeout"], 10);
    }

    /// Codex trusts a hook by `<file>:<event>:<group>:<handler>` and the hash of its
    /// command text, so adding or removing a partition hook must not move or
    /// re-hash a base hook.
    #[test]
    fn a_codex_partition_comes_and_goes_without_touching_the_base_groups() {
        let home = tempfile::tempdir().unwrap();
        let roots = roots_for(home.path(), home.path());
        let trust = |_: &str, _: &LockedSource| true;
        let paths = probe_armed_paths(home.path());
        let groups = |entries: &[(&str, &str, &str)]| {
            let mut state = InstallState::empty(&home.path().join("state.json"));
            let mut record = hook_record(home.path(), RootScope::Global, &["codex"]);
            let payload = crate::install::hook_dispatch::payload_dir(home.path(), RootScope::Global, "shell-guard");
            std::fs::write(payload.join(HOOK_MANIFEST_FILE), passthrough_manifest(entries)).unwrap();
            super::test_fixture::restamp(&mut record, &payload);
            state.record(record);
            let desired = desired_entries(
                &CodexVendor,
                &state,
                &roots,
                RootScope::Global,
                &trust,
                &Invocation::GLOBAL,
            );
            let armed = register_desired(ClientTarget::Codex, None, &desired, &paths.borrow());
            let every = one_per_matcher(&armed.every);
            CodexVendor.hook_file_document(&every).unwrap()["hooks"]["PreToolUse"]
                .as_array()
                .unwrap()
                .clone()
        };
        let base = [("a", "Bash", ""), ("b", "Write", "")];
        // `0p` sorts ahead of both base ids, so only the partition rule keeps it last.
        let partition = ("0p", "Bash", "[hooks.codex]\nstatusMessage = \"p\"");
        let before = groups(&base);
        let with = groups(&[partition, base[0], base[1]]);
        assert_eq!(before.len(), 2);
        assert_eq!(with.len(), 3, "{with:#?}");
        assert_eq!(
            &with[..2],
            &before[..],
            "base groups keep their index, command and hash input"
        );
        assert_eq!(with[2]["hooks"][0]["statusMessage"], "p");
        assert_ne!(with[2]["hooks"][0]["command"], before[0]["hooks"][0]["command"]);
        assert_eq!(groups(&base), before, "removing the partition restores the file");
    }

    /// Two partition hooks and a base one on one matcher all read as armed
    /// elements, not only the base root's hook.
    #[test]
    fn the_armed_read_sees_partition_roots_beside_the_base_root() {
        let ws = tempfile::tempdir().unwrap();
        let home = tempfile::tempdir().unwrap();
        let manifest = passthrough_manifest(&[
            ("base", "Bash", ""),
            ("a", "Bash", "[hooks.claude]\nstatusMessage = \"a\""),
            ("b", "Bash", "[hooks.claude]\nstatusMessage = \"b\""),
        ]);
        let roots = roots_for(home.path(), ws.path());
        let root = RootScope::Workspace(ws.path());
        let mut state = InstallState::empty(&ws.path().join("state.json"));
        let mut record = hook_record(home.path(), root, &["claude"]);
        let payload = crate::install::hook_dispatch::payload_dir(home.path(), root, "shell-guard");
        std::fs::write(payload.join(HOOK_MANIFEST_FILE), manifest).unwrap();
        super::test_fixture::restamp(&mut record, &payload);
        state.record(record);
        converge_clients(&state, ws.path(), ConfigScope::Project, &roots, &arming_policy());

        let now = surface_snapshot(ws.path(), ConfigScope::Project);
        let armed = armed_elements(
            &now,
            &state,
            ws.path(),
            ConfigScope::Project,
            &roots,
            &Invocation::GLOBAL,
        );
        let mut ids: Vec<_> = armed.iter().map(|a| a.row.id.as_str()).collect();
        ids.sort_unstable();
        assert_eq!(ids, ["a", "b", "base"]);
    }

    /// Entries of one `shell-guard` artifact: `(id, extra TOML lines)`, each a
    /// gatekeeper with no canonical event.
    fn native_manifest(entries: &[(&str, &str)]) -> String {
        let mut text = "schema = 1\nname = \"shell-guard\"\ndescription = \"d\"\n".to_string();
        for (id, extra) in entries {
            text.push_str(&format!(
                "\n[[hooks]]\nid = \"{id}\"\ntier = \"gatekeeper\"\ncommand = \"sh guard.sh\"\n{extra}\n"
            ));
        }
        text
    }

    /// The launcher operands of the element at `event`.
    fn call_at(settings: &serde_json::Value, event: &str) -> (String, String) {
        let element = &settings["hooks"][event][0]["hooks"][0];
        let call = hook_command::dispatcher_call(element).unwrap();
        (call.event, call.root.to_string())
    }

    #[test]
    fn a_native_event_registers_under_its_name_and_dispatches_on_it() {
        let ws = tempfile::tempdir().unwrap();
        let home = tempfile::tempdir().unwrap();
        let manifest = native_manifest(&[("prompt", "[hooks.claude]\nevent = \"UserPromptSubmit\"")]);
        let (settings, roots) = converge_claude(ws.path(), home.path(), &manifest);

        let (event, token) = call_at(&settings, "UserPromptSubmit");
        assert_eq!(event, "UserPromptSubmit");
        let row = &roots[&token]["hooks"][0];
        assert_eq!(
            (row["id"].as_str(), row["event"].as_str()),
            (Some("prompt"), Some("UserPromptSubmit"))
        );
        assert_eq!(row["client"], "claude");
    }

    #[test]
    fn a_native_only_hook_declines_for_clients_that_name_no_event() {
        let home = tempfile::tempdir().unwrap();
        let roots = roots_for(home.path(), home.path());
        let mut state = InstallState::empty(&home.path().join("state.json"));
        let mut record = hook_record(home.path(), RootScope::Global, &["claude", "codex", "copilot", "qoder"]);
        let payload = crate::install::hook_dispatch::payload_dir(home.path(), RootScope::Global, "shell-guard");
        let manifest = native_manifest(&[("prompt", "[hooks.claude]\nevent = \"UserPromptSubmit\"")]);
        std::fs::write(payload.join(HOOK_MANIFEST_FILE), manifest).unwrap();
        super::test_fixture::restamp(&mut record, &payload);
        state.record(record);
        let trust = |_: &str, _: &LockedSource| true;
        let desired = |vendor: &dyn Vendor| {
            desired_entries(vendor, &state, &roots, RootScope::Global, &trust, &Invocation::GLOBAL)
        };

        assert_eq!(desired(&ClaudeVendor).len(), 1);
        assert!(desired(&CodexVendor).is_empty());
        assert!(desired(&crate::install::vendor_copilot::CopilotVendor).is_empty());
        assert!(desired(&crate::install::vendor_qoder::QoderVendor).is_empty());
    }

    #[test]
    fn a_native_event_registers_after_every_base_registration() {
        let home = tempfile::tempdir().unwrap();
        let roots = roots_for(home.path(), home.path());
        let mut state = InstallState::empty(&home.path().join("state.json"));
        let mut record = hook_record(home.path(), RootScope::Global, &["claude"]);
        let payload = crate::install::hook_dispatch::payload_dir(home.path(), RootScope::Global, "shell-guard");
        // `a` sorts ahead of `b`, so only the native-event rule keeps it last.
        let manifest = native_manifest(&[
            ("a", "[hooks.claude]\nevent = \"UserPromptSubmit\""),
            ("b", "event = \"PreToolUse\""),
        ]);
        std::fs::write(payload.join(HOOK_MANIFEST_FILE), manifest).unwrap();
        super::test_fixture::restamp(&mut record, &payload);
        state.record(record);
        let trust = |_: &str, _: &LockedSource| true;
        let desired = desired_entries(
            &ClaudeVendor,
            &state,
            &roots,
            RootScope::Global,
            &trust,
            &Invocation::GLOBAL,
        );
        let paths = probe_armed_paths(home.path());
        let armed = register_desired(ClientTarget::Claude, None, &desired, &paths.borrow());

        let events: Vec<&str> = armed.registrations.iter().map(|r| r.event.as_str()).collect();
        assert_eq!(events, ["PreToolUse", "UserPromptSubmit"]);
        let rows: Vec<&str> = armed.rows.iter().map(|r| r.id.as_str()).collect();
        assert_eq!(rows, ["b", "a"]);
    }

    #[test]
    fn every_event_token_of_the_charset_is_owned_and_round_trips() {
        let longest = format!("A{}", "z_9".repeat(21));
        for name in ["A", "UserPromptSubmit", "snake_case_9", longest.as_str()] {
            assert!(crate::oci::hook::native_event_name_valid(name), "{name}");
            let element = serde_json::json!({
                "command": format!("/h/grim-hook claude {name} 0123456789abcdef0123456789abcdef")
            });
            assert!(owned_element(&element), "{name}");
            assert_eq!(hook_command::dispatcher_call(&element).unwrap().event, name);
        }
    }

    #[test]
    fn windows_and_legacy_elements_stay_owned_and_matched_by_partition_root() {
        let partition = "fedcba9876543210fedcba9876543210";
        let windows = serde_json::json!({
            "command": format!(r"& 'C:\Users\my dev\.grimoire\hooks\grim-hook.exe' claude PreToolUse {partition}")
        });
        assert!(owned_element(&windows));
        assert_eq!(element_root(&windows).as_deref(), Some(partition));
        let native = serde_json::json!({
            "command": format!(r"C:\Users\dev\hooks\grim-hook.exe claude UserPromptSubmit {partition}")
        });
        assert!(owned_element(&native));
        assert_eq!(element_root(&native).as_deref(), Some(partition));
        let legacy = serde_json::json!({
            "command": "L='/home/u/.grimoire/hooks/bin/grim-hook'\n\"$L\" run --client claude"
        });
        assert!(owned_element(&legacy));
        assert_eq!(element_root(&legacy), None);
    }

    /// One `shell-guard` artifact at `schema = 2`: an observer on `Stop` with a
    /// launcher command when `command`, and a Claude `prompt` handler.
    fn handler_manifest(command: bool) -> String {
        let command = if command { "command = \"sh guard.sh\"\n" } else { "" };
        format!(
            "schema = 2\nname = \"shell-guard\"\ndescription = \"d\"\n\n[[hooks]]\nid = \"ask\"\nevent = \"Stop\"\n\
             tier = \"observer\"\n{command}\n[hooks.claude]\nhandler = {{ type = \"prompt\", prompt = \"check it\" }}\n"
        )
    }

    fn stop_elements(settings: &serde_json::Value) -> Vec<serde_json::Value> {
        settings["hooks"]["Stop"]
            .as_array()
            .map(|groups| {
                groups
                    .iter()
                    .flat_map(|g| g["hooks"].as_array().cloned().unwrap_or_default())
                    .collect()
            })
            .unwrap_or_default()
    }

    fn prompts(settings: &serde_json::Value) -> Vec<serde_json::Value> {
        stop_elements(settings)
            .into_iter()
            .filter(|e| e["type"] == "prompt")
            .collect()
    }

    fn rewrite_settings(ws: &Path, edit: impl FnOnce(&mut serde_json::Value)) {
        let path = ws.join(CLAUDE_LOCAL_SETTINGS);
        let mut settings: serde_json::Value = serde_json::from_str(&std::fs::read_to_string(&path).unwrap()).unwrap();
        edit(&mut settings);
        std::fs::write(&path, serde_json::to_string_pretty(&settings).unwrap()).unwrap();
    }

    fn converge_nothing(ws: &Path, home: &Path) {
        let state = InstallState::empty(&ws.join("state.json"));
        converge_clients(&state, ws, ConfigScope::Project, &roots_for(home, ws), &arming_policy());
    }

    #[test]
    fn a_prompt_handler_is_an_element_beside_the_launcher_element() {
        let ws = tempfile::tempdir().unwrap();
        let home = tempfile::tempdir().unwrap();
        let (settings, roots) = converge_claude(ws.path(), home.path(), &handler_manifest(true));

        let elements = stop_elements(&settings);
        assert_eq!(elements.len(), 2, "{elements:?}");
        let prompt = &prompts(&settings)[0];
        assert_eq!(prompt["prompt"], "check it");
        assert_eq!(prompt[HOOK_MARKER_KEY], HOOK_MARKER_VALUE);
        assert!(elements.iter().any(|e| hook_command::dispatcher_call(e).is_some()));
        // One group: the handler never opens a second matcher group.
        assert_eq!(settings["hooks"]["Stop"].as_array().unwrap().len(), 1);
        // The table carries the command's row alone.
        let rows: usize = roots.values().map(|r| r["hooks"].as_array().unwrap().len()).sum();
        assert_eq!(rows, 1);
    }

    #[test]
    fn a_native_only_entry_registers_without_a_dispatch_row() {
        let ws = tempfile::tempdir().unwrap();
        let home = tempfile::tempdir().unwrap();
        let (settings, roots) = converge_claude(ws.path(), home.path(), &handler_manifest(false));

        assert_eq!(prompts(&settings).len(), 1);
        assert!(
            stop_elements(&settings)
                .iter()
                .all(|e| hook_command::dispatcher_call(e).is_none())
        );
        assert!(
            roots.values().all(|r| r["hooks"].as_array().unwrap().is_empty()),
            "{roots:?}"
        );
    }

    #[test]
    fn a_rewrite_without_the_marker_is_recognised_by_its_recorded_hash() {
        let ws = tempfile::tempdir().unwrap();
        let home = tempfile::tempdir().unwrap();
        let strip_marker = |settings: &mut serde_json::Value| {
            for group in settings["hooks"]["Stop"].as_array_mut().unwrap() {
                for element in group["hooks"].as_array_mut().unwrap() {
                    element.as_object_mut().unwrap().remove(HOOK_MARKER_KEY);
                }
            }
        };
        converge_claude(ws.path(), home.path(), &handler_manifest(false));
        rewrite_settings(ws.path(), strip_marker);

        let (settings, _) = converge_claude(ws.path(), home.path(), &handler_manifest(false));
        assert_eq!(prompts(&settings).len(), 1, "{settings}");

        // Only the recorded hash names the unmarked element as grim's once the hook is gone.
        rewrite_settings(ws.path(), strip_marker);
        let without =
            handler_manifest(false).replace("handler = { type = \"prompt\", prompt = \"check it\" }", "timeout = 10");
        let (settings, _) = converge_claude(ws.path(), home.path(), &without);
        assert!(prompts(&settings).is_empty(), "{settings}");
    }

    #[test]
    fn uninstall_removes_the_element_and_keeps_a_hand_written_one() {
        let ws = tempfile::tempdir().unwrap();
        let home = tempfile::tempdir().unwrap();
        converge_claude(ws.path(), home.path(), &handler_manifest(false));
        rewrite_settings(ws.path(), |settings| {
            for group in settings["hooks"]["Stop"].as_array_mut().unwrap() {
                for element in group["hooks"].as_array_mut().unwrap() {
                    element.as_object_mut().unwrap().remove(HOOK_MARKER_KEY);
                }
                group["hooks"]
                    .as_array_mut()
                    .unwrap()
                    .push(serde_json::json!({"type": "prompt", "prompt": "mine"}));
            }
        });

        converge_nothing(ws.path(), home.path());
        let settings: serde_json::Value =
            serde_json::from_str(&std::fs::read_to_string(ws.path().join(CLAUDE_LOCAL_SETTINGS)).unwrap()).unwrap();
        let left = prompts(&settings);
        assert_eq!(left.len(), 1, "{settings}");
        assert_eq!(left[0]["prompt"], "mine");
        assert!(!crate::install::native_elements::recorded(
            home.path(),
            &ws.path().join(CLAUDE_LOCAL_SETTINGS)
        ));
    }

    #[test]
    fn a_disarm_that_lost_the_dispatch_lock_leaves_the_native_record_alone() {
        let ws = tempfile::tempdir().unwrap();
        let home = tempfile::tempdir().unwrap();
        converge_claude(ws.path(), home.path(), &handler_manifest(false));
        let surface = ws.path().join(CLAUDE_LOCAL_SETTINGS);
        let _held = crate::lock::advisory_lock::AdvisoryFileLock::try_acquire(
            &crate::install::hook_dispatch::dispatch_path(home.path()),
        )
        .unwrap();

        let empty = InstallState::empty(&ws.path().join("state.json"));
        converge_clients(
            &empty,
            ws.path(),
            ConfigScope::Project,
            &roots_for(home.path(), ws.path()),
            &gated_policy(),
        );

        let text = std::fs::read_to_string(&surface).unwrap();
        assert!(!text.contains("check it"), "the element is still stripped: {text}");
        assert!(
            crate::install::native_elements::recorded(home.path(), &surface),
            "the record changes only under the dispatch lock"
        );
    }

    #[test]
    fn dropping_the_handler_from_the_manifest_reaps_its_element() {
        let ws = tempfile::tempdir().unwrap();
        let home = tempfile::tempdir().unwrap();
        converge_claude(ws.path(), home.path(), &handler_manifest(true));
        let without =
            handler_manifest(true).replace("handler = { type = \"prompt\", prompt = \"check it\" }", "timeout = 10");
        let (settings, _) = converge_claude(ws.path(), home.path(), &without);
        assert!(prompts(&settings).is_empty(), "{settings}");
        assert_eq!(stop_elements(&settings).len(), 1);
    }

    /// Every event a client accepts, canonical or native, yields a written client
    /// element: no accepted event is armed with nothing written.
    #[test]
    fn every_accepted_event_writes_a_client_element() {
        for client in crate::install::client_target::ClientTarget::ALL {
            let vendor = client.vendor();
            let Some(surface_kind) = vendor.hook_surface() else {
                continue;
            };
            let mut names: Vec<&str> = CanonicalEvent::ALL
                .into_iter()
                .filter_map(|e| vendor.hook_event_name(e))
                .collect();
            names.extend(vendor.known_native_events());
            for name in names {
                let registration = crate::oci::hook::HookRegistration {
                    event: name.to_owned(),
                    matcher: None,
                    command: if vendor.name() == "copilot" {
                        crate::oci::hook::HookCommand::Argv(
                            ["/h/grim-hook", vendor.name(), name, "0123456789abcdef0123456789abcdef"]
                                .map(str::to_owned)
                                .to_vec(),
                        )
                    } else {
                        crate::oci::hook::HookCommand::Shell(format!(
                            "/h/grim-hook {} {name} 0123456789abcdef0123456789abcdef",
                            vendor.name()
                        ))
                    },
                    shell: None,
                    timeout: None,
                    fields: Default::default(),
                };
                let written = match surface_kind {
                    HookSurface::SpliceConfig => {
                        let dir = tempfile::tempdir().unwrap();
                        let surface = dir.path().join("hooks.json");
                        vendor.hook_spliced_handler(&registration).is_some() && {
                            converge_splice(vendor, &surface, std::slice::from_ref(&registration), None).unwrap();
                            std::fs::read_to_string(&surface).unwrap().contains(name)
                        }
                    }
                    HookSurface::OwnFile => vendor
                        .hook_file_document(std::slice::from_ref(&registration))
                        .is_some_and(|doc| doc.to_string().contains(name)),
                    _ => continue,
                };
                assert!(written, "{} accepts {name} but writes no element", vendor.name());
            }
        }
    }

    /// A launcher element registered under a native event name leaves the client
    /// file exactly as a canonical-event one does once nothing is wanted.
    #[test]
    fn uninstall_reaps_a_launcher_element_under_a_native_event() {
        let mut covered = Vec::new();
        for client in crate::install::client_target::ClientTarget::ALL {
            let vendor = client.vendor();
            if !matches!(vendor.hook_surface(), Some(HookSurface::SpliceConfig)) {
                continue;
            }
            let spelled = |name: &str| {
                CanonicalEvent::ALL
                    .into_iter()
                    .any(|e| vendor.hook_event_name(e) == Some(name))
            };
            let registration = |event: &str| crate::oci::hook::HookRegistration {
                event: event.to_owned(),
                matcher: None,
                command: crate::oci::hook::HookCommand::Shell(format!(
                    "/h/grim-hook {} {event} 0123456789abcdef0123456789abcdef",
                    vendor.name()
                )),
                shell: None,
                timeout: None,
                fields: Default::default(),
            };
            let roundtrip = |event: &str| {
                let dir = tempfile::tempdir().unwrap();
                let surface = dir.path().join("hooks.json");
                converge_splice(vendor, &surface, &[registration(event)], None).unwrap();
                assert!(std::fs::read_to_string(&surface).unwrap().contains(event), "{event}");
                converge_splice(vendor, &surface, &[], None).unwrap();
                std::fs::read_to_string(&surface).unwrap()
            };
            let Some(canonical) = CanonicalEvent::ALL.into_iter().find_map(|e| vendor.hook_event_name(e)) else {
                continue;
            };
            let baseline = roundtrip(canonical);
            for name in vendor.known_native_events().iter().filter(|n| !spelled(n)) {
                if vendor.hook_spliced_handler(&registration(name)).is_none() {
                    continue;
                }
                let after = roundtrip(name);
                assert_eq!(after, baseline, "{} {name}", vendor.name());
                covered.push(vendor.name());
            }
        }
        covered.dedup();
        assert!(covered.contains(&"claude"), "{covered:?}");
        eprintln!("native reap covers {covered:?}");
    }
}
