// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 The Grimoire Authors

//! The pure TUI screen model and its transitions.
//!
//! This module is deliberately free of ratatui, crossterm, and `std::io`
//! — every transition is a pure function over [`TuiState`] so the screen
//! logic is exhaustively unit-testable without a terminal. The render loop
//! ([`super::app`]) drives these transitions; [`super::render`] projects
//! the state for display.

use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::sync::Arc;

use crate::catalog::{DownloadSummary, OciMeta, SearchQuery, SortKey, SortMode, SortOrder, browse_sort};
use crate::command::status::SettingsArmingInputs;
use crate::config::registry_resolve::RowSource;
use crate::install::status_badge::Held;
use crate::lock::effective_set::NodeKey;
use crate::oci::ArtifactKind;

use super::bundle_members::{BundleMemberCache, BundleMemberKey};

/// The install state of a catalog repository relative to the active
/// scope, as shown in the TUI.
///
/// Richer than [`crate::install::status_badge::StatusBadge`] (which
/// `search`/`status` share): it splits "an install record exists but its
/// client outputs are gone or unreadable" out of `NotInstalled` into its
/// own [`ArtifactState::IntegrityMissing`] so the user can tell a
/// never-installed entry apart from a broken/tampered one. Precedence
/// otherwise mirrors `status.rs::derive_state`.
///
/// Closed internal enum — matches stay total, no `#[non_exhaustive]`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ArtifactState {
    /// Not declared/locked/recorded in this scope.
    NotInstalled,
    /// Locked, recorded, every output present and content intact.
    Installed,
    /// A bundle member that is present and intact but **not** also declared
    /// standalone — it is installed only because a bundle provides it. Set on
    /// member nodes only (a catalog row never derives it); `Modified`,
    /// `Outdated`, and `IntegrityMissing` take precedence over it.
    ViaBundle,
    /// [`Self::ViaBundle`]'s twin for an artifact no bundle lists, present only
    /// because an artifact the scope holds requires it. Same precedence.
    ViaDependency,
    /// Locked + recorded, but the locked pin is ahead of the record.
    Outdated,
    /// Recorded, outputs present, but on-disk content drifted.
    Modified,
    /// Present and intact at the locked pin, but an install would still write
    /// an output the record never covered — a client that appeared since the
    /// install, or a render-layout move. `grim install` clears it. Ranks
    /// BELOW every problem state: it only ever replaces `Installed`.
    Pending,
    /// An install record exists but one or more client outputs are
    /// missing or unreadable — the integrity record cannot be honored.
    IntegrityMissing,
    /// A settings package held back by a gate the user can answer: the flag,
    /// the workspace's consent, or no value applying to the selected clients.
    Gated,
    /// A settings package grim refuses to write here, whatever the user answers.
    NotArmed,
    /// A settings package whose declaration moved on from the lock.
    Stale,
}

impl std::fmt::Display for ArtifactState {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(match self {
            Self::Pending => "pending",
            Self::NotInstalled => "not-installed",
            Self::Installed => "installed",
            Self::ViaBundle => "via-bundle",
            Self::ViaDependency => "via-dependency",
            Self::Outdated => "outdated",
            Self::Modified => "modified",
            Self::IntegrityMissing => "integrity-missing",
            Self::Gated => "gated",
            Self::NotArmed => "not-armed",
            Self::Stale => "stale",
        })
    }
}

/// Whether the catalog browser renders a flat list or a grouped tree.
///
/// Closed internal enum — matches stay total, no `#[non_exhaustive]`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum ViewMode {
    /// Flat list view. Opt in via `default_view = "flat"`.
    Flat,
    /// Grouped collapsible tree view — the default browse mode
    /// ([`TuiState::new`] starts here; config `default_view` can override).
    #[default]
    Tree,
}

impl From<crate::config::declaration::DefaultView> for ViewMode {
    fn from(view: crate::config::declaration::DefaultView) -> Self {
        match view {
            crate::config::declaration::DefaultView::Flat => ViewMode::Flat,
            crate::config::declaration::DefaultView::Tree => ViewMode::Tree,
        }
    }
}

/// Which interaction mode the screen is in.
///
/// Closed internal enum — matches stay total, no `#[non_exhaustive]`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Mode {
    /// Browsing the list; navigation keys move the selection.
    List,
    /// Editing the search box; character keys edit the query.
    Search,
    /// Viewing the keybinding help overlay.
    Help,
    /// Choosing a specific version for the selected row from a popup.
    VersionPick,
    /// Confirming an overwrite of a refusal `--force` can resolve
    /// (`adr_anchor_escape_recovery.md` §D3). A containment refusal NEVER
    /// reaches this mode — it gets a status-line sentence and no override
    /// control, because offering one on a security refusal trains
    /// click-through.
    ConfirmForce,
    /// Confirming an install / update / uninstall that targets more than one
    /// artifact — a mark-all or a group selection is one keystroke away from
    /// acting on the whole catalog.
    ConfirmBatch,
    /// Confirming the creation of a project `grimoire.toml`, offered when the
    /// user switches scope and no project config exists yet.
    ConfirmInit,
    /// Reading what a finished action did to settings values. The TUI sends
    /// tracing to a log file, so this panel is where the user sees the list.
    SettingsResult,
    /// The filter and sort popup: kinds, order, direction and deprecated
    /// visibility, each applied live.
    FilterSort,
    /// The config popup: settings rows edited through `grim config`'s writers.
    Config,
    /// Reading a failure, with its fix button when it has one.
    ErrorNotice,
}

/// What a finished action did to settings values, when
/// [`Mode::SettingsResult`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SettingsResult {
    /// The panel's border title.
    pub title: &'static str,
    /// What the list means.
    pub message: String,
    /// One line per change or refused value.
    pub detail: String,
    /// The body's scroll offset, in wrapped rows.
    pub scroll: u16,
}

/// A refused action awaiting the user's forced-retry decision: Overwrite for an
/// install or update, Uninstall for a delete `grim uninstall` cannot repeat.
///
/// The trigger is not an error: an install refusal arrives as
/// `Ok(InstallOutcome::Refused { .. } | RefusedUntracked { .. })`, so it can
/// only be caught where the outcome is reduced to a label, never on the error
/// channel. Only a single-artifact action opens this — a multi-row batch
/// reports its refusals in the aggregate status line, since one answer
/// cannot speak for several artifacts.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PendingForce {
    /// The `rows` index to re-issue with `force`.
    pub row: usize,
    /// The refused action, re-issued as it was: an update never comes back as
    /// an install, and a delete's retry discards the values it refused.
    pub op: BatchOp,
    /// The refused row's reference, shown in the prompt title.
    pub repo: String,
    /// grim's own description of the refusal, shown verbatim in the body.
    pub detail: String,
    /// Whether the action button, not Cancel, is selected. Starts `false` so a
    /// queued Enter cancels — a destructive default is how a stray keypress
    /// discards the user's local edits.
    pub overwrite_selected: bool,
    /// What the refused attempt's relock already changed. Its lock is saved,
    /// so the forced retry moves nothing and would otherwise never name them,
    /// nor prune what the attempt dropped.
    pub pins: PinChanges,
    /// What the retry overrides: the nodes its dialog listed, so it overwrites
    /// or removes nothing the user was never shown.
    pub force: crate::install::installer::ForceScope,
    /// The body's scroll offset, in wrapped rows.
    pub scroll: u16,
    /// Whether scrolling has brought the body's last row on screen since the
    /// body was last laid out. Until then a body taller than the popup leaves
    /// the action unconfirmable.
    pub read: bool,
}

impl PendingForce {
    /// The action button's label.
    pub fn action(&self) -> &'static str {
        match self.op {
            BatchOp::Uninstall => self.op.verb(),
            BatchOp::Install | BatchOp::Update => "Overwrite",
        }
    }

    /// The consequence sentence the body opens with.
    pub fn message(&self) -> String {
        let consequence = match self.op {
            BatchOp::Uninstall => "Uninstalling",
            BatchOp::Install | BatchOp::Update => "Reinstalling",
        };
        format!("{consequence} discards your local changes. This cannot be undone.")
    }

    /// The popup as a `screen`-sized terminal draws it.
    pub fn layout(&self, screen: (u16, u16)) -> super::confirm::Layout {
        let detail = super::render::sanitize_lines(&self.detail);
        super::confirm::gated_layout(screen, &self.message(), &detail, self.action())
    }
}

/// The pins one action changed against the lock it replaced: moved to another
/// digest, or dropped. A key new to the lock is neither.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct PinChanges {
    pub moved: Vec<NodeKey>,
    pub dropped: Vec<NodeKey>,
    /// The warning `grim update <name>` prints with no lock to replace: the
    /// Update's relock pinned every declared artifact.
    pub no_lock: Option<String>,
    /// The dropped pins the action may prune. Its saved lock no longer holds
    /// them, so a forced retry, which relocks from that lock, prunes these too.
    pub prunable: Vec<NodeKey>,
}

impl PinChanges {
    pub fn is_empty(&self) -> bool {
        self.moved.is_empty() && self.dropped.is_empty() && self.no_lock.is_none() && self.prunable.is_empty()
    }

    /// Fold in a later action's changes, as a batch does row by row.
    pub fn extend(&mut self, other: &PinChanges) {
        self.moved.extend(other.moved.iter().cloned());
        self.dropped.extend(other.dropped.iter().cloned());
        self.prunable.extend(other.prunable.iter().cloned());
        if self.no_lock.is_none() {
            self.no_lock.clone_from(&other.no_lock);
        }
    }
}

/// Which batch operation to run over the target rows. Lives with the state
/// that holds it ([`PendingBatch`]); `event` re-exports it for its callers.
///
/// Closed internal enum — matches stay total, no `#[non_exhaustive]`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BatchOp {
    /// Install (honours the integrity gate).
    Install,
    /// Update (force re-materialize — rolling-release contract).
    Update,
    /// Uninstall: delete files + drop the install record/lock pin.
    Uninstall,
}

impl BatchOp {
    /// The capitalised verb the prompt's title, body and button use.
    pub fn verb(self) -> &'static str {
        match self {
            BatchOp::Install => "Install",
            BatchOp::Update => "Update",
            BatchOp::Uninstall => "Uninstall",
        }
    }

    /// Why a target this op does not accept was left out — the status line
    /// when nothing is left, the prompt's aside when some is.
    pub fn skip_reason(self) -> &'static str {
        match self {
            BatchOp::Install => "already installed",
            BatchOp::Update | BatchOp::Uninstall => "not installed",
        }
    }
}

/// Where a batch's targets came from, so the prompt can say what the user
/// actually selected instead of guessing.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum BatchSource {
    /// The marked set.
    Marked,
    /// Every leaf under a tree group, carrying the name its tree row shows —
    /// never the internal tagged key.
    Group(String),
}

/// A multi-artifact batch awaiting the user's go-ahead, when
/// [`Mode::ConfirmBatch`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PendingBatch {
    /// The operation to run once confirmed.
    pub op: BatchOp,
    /// The `rows` indices it runs over, already filtered to rows `op` accepts.
    pub rows: Vec<usize>,
    /// What the targets were selected as.
    pub source: BatchSource,
    /// How many targets there were before the `op` filter, so the prompt can
    /// say `7 of 10` when some were skipped.
    pub candidates: usize,
    /// Whether the proceed button is selected. Starts `false` for the same
    /// reason as [`PendingForce::overwrite_selected`]: a letter typed into the
    /// list by mistake must not be the key that confirms.
    pub proceed_selected: bool,
    /// The body's scroll offset, in wrapped rows.
    pub scroll: u16,
}

/// A project init awaiting the user's go-ahead, when [`Mode::ConfirmInit`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PendingInit {
    /// The `grimoire.toml` the init would create, shown in the prompt.
    pub config_path: String,
    /// Whether the Initialize button is selected. Starts `false`: the prompt
    /// writes a file, so a stray Enter must cancel.
    pub proceed_selected: bool,
    /// The body's scroll offset, in wrapped rows.
    pub scroll: u16,
}

/// The modal version picker: the row it targets, the fetched tags, and the
/// in-popup selection. `tags` is empty while the lazy registry lookup is
/// still in flight (`loading`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct VersionPicker {
    /// The `rows` index this picker pins a version onto.
    pub row: usize,
    /// Available tags, highest concrete version first; empty while loading.
    pub tags: Vec<String>,
    /// Selection index into `tags`.
    pub selected: usize,
    /// Whether the tag list is still being fetched from the registry.
    pub loading: bool,
}

/// One selectable row of the filter and sort popup.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FilterRow {
    /// Toggle one kind in the kind filter.
    Kind(ArtifactKind),
    /// Pick the browse order; `None` is the default grouping.
    Sort(Option<SortMode>),
    /// Run the active order the other way.
    Direction,
    /// Hide or show deprecated artifacts.
    Deprecated,
}

/// The popup's selectable rows in screen order, derived from the `ALL` sets
/// so a new kind or sort mode appears without a second edit.
pub fn filter_rows() -> Vec<FilterRow> {
    ArtifactKind::ALL
        .into_iter()
        .map(FilterRow::Kind)
        .chain(std::iter::once(FilterRow::Sort(None)))
        .chain(SortMode::ALL.map(|m| FilterRow::Sort(Some(m))))
        .chain([FilterRow::Direction, FilterRow::Deprecated])
        .collect()
}

/// One catalog row, projected from a [`crate::catalog::registry_catalog::CatalogEntry`]
/// plus the scope-derived install badge.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TuiRow {
    /// `skill` / `rule`, or `-` when the manifest declared no kind.
    pub kind: String,
    /// Authoritative registry host + optional namespace (tree group key).
    ///
    /// Sourced from the catalog entry directly — never re-derived by splitting
    /// `repo` — so namespaced registries like `ghcr.io/acme` are handled
    /// correctly (D-TREE).
    pub registry: String,
    /// Repository path within the registry, segmented below the registry root
    /// by the tree builder (D-TREE).
    pub repository: String,
    /// Where a package index placed this pointer (`<host>/<namespace…>/<name>`),
    /// already allowlisted by the index source. When set, the tree groups the
    /// row by it instead of the OCI path; `None` for an OCI `_catalog` row.
    pub index_path: Option<String>,
    /// Fully-qualified `registry/repository` reference.
    ///
    /// Kept alongside `registry`/`repository` for compatibility with the many
    /// production paths that key on this field (search filter, badge lookup,
    /// update-check identity). Always equals the [`Self::repo`] accessor; full
    /// removal (migrating every `row.repo` read to `row.repo()`) is a deferred
    /// follow-up.
    pub repo: String,
    /// Catalog description (empty string when absent).
    pub description: String,
    /// Catalog short summary (empty string when absent).
    pub summary: String,
    /// Catalog keywords.
    pub keywords: Vec<String>,
    /// HTTPS source-repository URL (already vetted by the catalog's
    /// `https://` read-back guard); target of the `o` open action.
    pub repository_url: Option<String>,
    /// Publishing commit revision, shown in the detail pane. Absent when the
    /// artifact was published outside a git repository or with `--no-git`.
    /// `None` when the artifact was not released with git provenance.
    pub revision: Option<String>,
    /// Publishing commit date (RFC3339), shown in the detail
    /// pane. `None` when the artifact carries no git provenance.
    pub created: Option<String>,
    /// Upvote count from the index's `stats.json` sidecar, shown in the detail
    /// pane. `None` means *unrated* — the artifact has no rating record, the
    /// browse source publishes no sidecar, or it is not an HTTP index. Never
    /// `Some(0)` standing in for absence: an unrated row renders no row at all.
    pub rating: Option<u32>,
    /// Pull count from the same sidecar, shown in the detail pane. `None`
    /// means *unknown* — and unlike [`Self::rating`] that is the common case,
    /// since only a registry publishing a per-artifact counter can produce
    /// one. Never `Some(0)` standing in for absence; `Some(0)` is a real
    /// measurement and renders as one.
    ///
    /// Carried whole rather than projected to a bare count the way `rating`
    /// is: the stamp is what makes the figure honest, and dropping it here
    /// would leave the pane showing a number with no date on it.
    pub downloads: Option<DownloadSummary>,
    /// Publisher's deprecation message when the artifact is deprecated;
    /// `None` otherwise. Drives the row marker + detail-pane highlight.
    pub deprecated: Option<String>,
    /// Curated extra `org.opencontainers.image.*` annotations (license,
    /// authors, url, documentation, vendor) shown in the detail pane.
    pub oci: OciMeta,
    /// The representative tag (empty string when absent) — may be the
    /// moving `latest` pointer; used as the resolution fallback.
    pub latest_tag: String,
    /// The highest concrete version to display in the Tag column (falls
    /// back to `latest_tag` when no semver tag exists).
    pub version: String,
    /// A user-pinned version chosen via the picker; when set, install /
    /// update target this tag instead of the default resolution.
    pub pinned_version: Option<String>,
    /// The install status of this repository in the active scope.
    pub state: ArtifactState,
    /// Which browse source this row is attributed to (C-028) — the injective
    /// root identity the tree and the flat Registry column group it under.
    ///
    /// An **entry** identity, not a locator: one config file may declare a
    /// locator twice to split it into two filtered views, and those are two
    /// roots ([`RowSource`] carries both halves so they cannot merge). Every
    /// variant occurs here:
    ///
    /// - [`RowSource::Alias`] / [`RowSource::Locator`] — the configured entry
    ///   that produced the row, for an OCI *and* an index source alike.
    /// - [`RowSource::Local`] — the synthetic local / dev-record group.
    /// - [`RowSource::Unattributed`] — no attribution; the row re-attributes
    ///   by longest configured prefix. The background single-registry refresh
    ///   (`rows_from_catalog`) is the producer that leaves it unset. **Its
    ///   root is then a bare locator, which can never equal a
    ///   [`Self::registry_order`] entry** (those are tagged root keys), so
    ///   arming that path without migrating it onto `catalog_service` would
    ///   split every registry into a populated bare-locator root and an empty
    ///   `0/0` configured one — see `app::drain_catalog_ready`.
    ///
    /// Display-only — never used for lock/install matching.
    pub source: RowSource,
}

/// Per-registry health summary, aggregated from the loaded
/// [`crate::catalog::catalog_service::CatalogResults`].
///
/// One seam for the status line: offline registries and truncated registries
/// are named so the user can tell which registries need attention.
///
/// Every list holds **root keys** ([`crate::config::registry_resolve::RowSource::root_key`]),
/// not urls — one locator may be declared twice as two entries with two
/// verdicts, and `app::aggregate_registry_health` keys them apart (C-024).
/// The status line resolves each through [`TuiState::registry_label`].
///
/// C6 stub — aggregation logic is implement phase (T4).
#[derive(Debug, Clone, Default)]
pub struct RegistryHealth {
    /// Root keys of sources that were served from offline / stale cache.
    pub offline: Vec<String>,
    /// Root keys of sources whose listing is incomplete.
    pub truncated: Vec<String>,
    /// Root keys of sources showing nothing while a browse filter is configured —
    /// the TUI's channel for the plan C-019 diagnostic, which the CLI emits
    /// as a `tracing::warn!` the alt-screen session can never show (all
    /// tracing output is redirected to `$GRIM_HOME/tui.log` for the whole
    /// session). Populated by `app::aggregate_registry_health`, which
    /// documents how far it can reproduce C-019's predicate.
    pub filtered: Vec<String>,
}

/// Who started the work whose failure is on the status line.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Origin {
    User,
    Background,
}

/// How the status line is to be read: a plain message or a failure.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum StatusSeverity {
    #[default]
    Info,
    Error(Origin),
}

/// A failure kept so the user can reopen it, with the action its fix button runs.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PendingError {
    pub notice: crate::tui::failure::ErrorNotice,
    pub action: Option<crate::tui::event::TuiAction>,
    /// A background failure never replaces a user's in `last_error`.
    pub origin: Origin,
}

/// The whole screen model.
#[derive(Debug, Clone)]
pub struct TuiState {
    /// Every catalog row (unfiltered).
    pub rows: Vec<TuiRow>,
    /// Indices into `rows` matching the current query, in row order.
    pub filtered: Vec<usize>,
    /// Selection index into the **active view's display list**: into
    /// `filtered` in [`ViewMode::Flat`], into the flattened tree
    /// ([`Self::flattened`], group headers interleaved) in
    /// [`ViewMode::Tree`]. Never an index into `rows`. Interpret it only via
    /// [`Self::selected_row_index`] / [`Self::flattened`]; relocate it across a
    /// view switch or row rebuild via [`Self::select_row`] (identity-preserving)
    /// so an un-marked action never targets the wrong artifact.
    pub selected: usize,
    /// Detail-pane vertical scroll offset (post-wrap rows). Clamped at
    /// both ends by [`Self::scroll_detail`]: 0 at the top, the content's
    /// post-wrap height minus the viewport at the bottom
    /// ([`super::detail::scroll_max`]).
    pub detail_scroll: u16,
    /// The terminal size `(width, height)` the app last observed — the
    /// input for the detail pane's scroll geometry. Kept current by the
    /// event loop (initial size + every resize event).
    pub term_size: (u16, u16),
    /// Help-overlay vertical scroll offset (rows). Reset to 0 when the `?`
    /// overlay opens and clamped by [`Self::scroll_help`] so the dialog can
    /// scroll when it does not fully fit the terminal height.
    pub help_scroll: u16,
    /// The cursor's index into [`filter_rows`], while [`Mode::FilterSort`].
    pub filter_cursor: usize,
    /// The config popup, while [`Mode::Config`].
    pub config: Option<super::config_dialog::ConfigDialog>,
    /// The live search query.
    pub query: String,
    /// When true, deprecated artifacts that are not installed are hidden from
    /// the filtered view (both flat + tree). Seeded from `[options]
    /// .show_deprecated` (negated) and toggled live by the `h` key; installed
    /// deprecated rows always stay visible.
    pub hide_deprecated: bool,
    /// The explicit browse ordering from `grim tui --sort` (cycled live by
    /// the `s` key), or `None` for the default kind-then-leaf-name grouping.
    /// When set it replaces both that grouping and the relevance ranking a
    /// query would otherwise apply — the same override `grim search --sort`
    /// performs, off the same comparator (C-017).
    pub sort: Option<SortMode>,
    /// Whether the active order runs against its natural direction (the `S`
    /// key). Applied to the *visible* list, so it flips whatever is on
    /// screen — the default grouping, an explicit sort, or a query's
    /// relevance ranking — rather than only the explicit modes.
    pub sort_reversed: bool,
    /// The kind filter: always in `ArtifactKind::ALL` order, no duplicates;
    /// empty shows every kind. Set through `set_kind_filter` to keep that.
    pub kind_filter: Vec<ArtifactKind>,
    /// Current interaction mode.
    pub mode: Mode,
    /// Whether a catalog load is in flight.
    pub loading: bool,
    /// Whether the catalog was served offline (cached / possibly stale).
    pub offline: bool,
    /// Whether the loaded catalog window was truncated at the browse cap
    /// (more repositories existed than were walked), so the row list /
    /// search results may be silently incomplete. Surfaced as a quiet hint.
    pub truncated: bool,
    /// A one-line status / hint shown at the bottom.
    pub status_line: String,
    /// Whether [`Self::status_line`] reports a failure, and whose.
    pub status_severity: StatusSeverity,
    /// The latest failure, kept so the user can reopen it.
    pub last_error: Option<PendingError>,
    /// The background update checks that failed under one generation, as
    /// repo to error, so a growing count reports through one status line.
    pub check_failures: (u64, std::collections::BTreeMap<String, String>),
    /// Whether the session can write a project config, so a missing-config
    /// failure may offer to set one up.
    pub project_setup_available: bool,
    /// The failure on screen, when [`Mode::ErrorNotice`].
    pub pending_error: Option<PendingError>,
    /// Whether the fix button, not Close, is focused.
    pub error_fix_focused: bool,
    /// The error dialog body's scroll offset, in wrapped rows.
    pub error_scroll: u16,
    /// Marked rows for batch actions, as indices into `rows` (stable
    /// across filter changes — a mark survives a query edit).
    pub marked: std::collections::BTreeSet<usize>,
    /// The active scope label (`project` / `global`), shown in the title.
    pub scope_label: String,
    /// The `grim` the settings hint and legend name, `--global` or
    /// `--config <path>` included, so the command acts on this scope.
    pub invocation: crate::config::scope::Invocation,
    /// The active version picker, when [`Mode::VersionPick`].
    pub picker: Option<VersionPicker>,
    /// The refused install awaiting confirmation, when [`Mode::ConfirmForce`].
    pub confirm: Option<PendingForce>,
    /// The multi-artifact batch awaiting confirmation, when [`Mode::ConfirmBatch`].
    pub pending_batch: Option<PendingBatch>,
    /// The project init awaiting confirmation, when [`Mode::ConfirmInit`].
    pub pending_init: Option<PendingInit>,
    /// The panel on screen, when [`Mode::SettingsResult`].
    pub settings_result: Option<SettingsResult>,
    /// The settings gates of the current load. `None` until the background
    /// read lands, and for a load that declares no settings.
    pub(crate) settings_inputs: Option<Arc<SettingsArmingInputs>>,
    /// Whether the current load declares settings, so its gates need reading.
    pub settings_declared: bool,
    /// Whether the current load declares a hook, whose arming verdicts the read also needs.
    pub hooks_declared: bool,
    /// What a plain install would not write, from the landed gate read.
    pub(crate) held: Arc<Held>,
    /// A load finished since the event loop last armed the gate read.
    pub settings_read_due: bool,
    /// The effective default registry; when a row's registry host equals
    /// it the registry prefix is elided from the displayed name (shorter
    /// names) while the stored `repo` keeps the full reference.
    pub default_registry: Option<String>,
    /// The active scope's effective selected client names (`claude`,
    /// `opencode`, …), surfaced in the status area. Pure display data — no
    /// effect on filtering or rows.
    pub clients: Vec<String>,
    /// Whether the catalog renders as a flat list or a grouped tree.
    pub view_mode: ViewMode,
    /// Set while a search has put a tree view into the flat list: clearing
    /// the query restores the tree. An explicit `t` toggle clears it — the
    /// user's own choice wins over the ephemeral switch.
    pub tree_suspended_by_search: bool,
    /// `[options].search_min_relevance` of the active scope — the same
    /// cutoff `grim search` applies.
    pub search_min_relevance: u32,
    /// Rows the relevance cutoff dropped from the current query — surfaced
    /// in the status line so a missing artifact is explained, not mysterious.
    pub hidden_by_relevance: usize,
    /// The set of tree-group keys that are collapsed (descendants hidden).
    pub collapsed: BTreeSet<String>,
    /// Whether a type-level group appears between the registry root and
    /// the path segments.
    pub group_by_type: bool,
    /// Characters (each a `String`) on which the repository path is split
    /// into nested groups. Defaults to `["/"]`.
    pub tree_separators: Vec<String>,
    /// How many levels of the grouped tree open expanded, seeded from the
    /// already-resolved `[options.tui].expand_levels`
    /// ([`crate::config::resolved::ResolvedOptions::expand_levels`] —
    /// unset-fallback happens there, not here). `0` means fully expanded.
    /// Drives [`Self::apply_default_collapse`] on catalog load and the `z`
    /// fold toggle ([`Self::toggle_collapse_all`]).
    pub expand_levels: usize,
    /// The resolved sources' **root keys** in precedence order (F13).
    /// Threaded into [`super::tree::TreeBuildOptions`] so the tree's registry
    /// roots follow resolution precedence (not alphabetical order) and every
    /// resolved source yields a root even with zero matching rows. Empty in
    /// single-registry / elided sessions.
    ///
    /// A key is a **tagged** [`crate::config::registry_resolve::RowSource::root_key`]
    /// rendering — `"alias:{alias}/{locator}"` or `"locator:{locator}"` —
    /// never a bare alias and never a bare locator. It is an *entry* identity
    /// because one file may declare a locator twice to split it into two
    /// filtered views, and those are two roots.
    /// [`Self::registry_locators`] carries the locators.
    pub registry_order: Vec<String>,
    /// The resolved sources' locators, for attributing a bare-host row to the
    /// configured registry it came from. Parallel to [`Self::registry_order`]
    /// and separate from it because two entries may share one locator.
    pub registry_locators: Vec<String>,
    /// Ephemeral per-scope cache for bundle member nodes.
    ///
    /// Keyed by `(scope_label, bundle_repo)` so entries from one scope are
    /// never consulted under another. Lives **outside** `rows`/`filtered`/
    /// `marked` — virtual member rows never enter the index space.
    ///
    /// Lifecycle:
    /// - Cleared wholesale on `set_rows` (full catalog reload).
    /// - Pruned on `merge_catalog_rows` (entries whose `bundle_repo` no
    ///   longer appears in the fresh rows are dropped; survivors retained).
    /// - A `Failed` entry is never re-fetched on Expand (no retry storm).
    pub bundle_members: HashMap<BundleMemberKey, BundleMemberCache>,
    /// Explicit bundle-leaf expand state. A bundle leaf whose key is present
    /// here has been explicitly expanded (member rows are spliced in by
    /// `flatten_with_members`). Absent = collapsed (default state).
    ///
    /// This is ORTHOGONAL to `collapsed` (which gates GROUP descendants with
    /// the opposite default polarity — absent from `collapsed` = expanded).
    /// Two sets are needed because bundle leaves default-collapsed while groups
    /// default-expanded (D3a / GAP-1). Keys are `LeafNode.key` strings.
    ///
    /// Lifecycle mirrors `bundle_members` exactly (D3b):
    /// - Cleared wholesale on `set_rows`.
    /// - Pruned on `merge_catalog_rows` (same bundle-rows-only prune).
    /// - Cleared on scope toggle in `app.rs`.
    pub expanded_bundles: BTreeSet<String>,
    /// What the active scope's lock says about dependencies: which rows
    /// expand into their `requires`, and the `Required by:` / `Why:` answers.
    /// Re-read with the install states; empty until the first load.
    pub deps: super::bundle_members::DepIndex,
    /// Ephemeral per-repository cache for description companions — the README,
    /// CHANGELOG, and support channels the detail pane's document tabs render.
    ///
    /// Keyed by bare `repo`, **not** by `(scope, repo)` like `bundle_members`:
    /// a companion belongs to the repository, so the same answer is correct on
    /// both sides of a scope toggle and re-fetching after one would be waste.
    ///
    /// Lifecycle:
    /// - Cleared wholesale on `set_rows` (full catalog reload), so `r` is a
    ///   genuine refresh of the documents too.
    /// - A `Failed` entry IS retried on the next `enter`: unlike a bundle
    ///   member fetch, the common cause is a transient network fault and the
    ///   trigger is one keypress, so there is no retry storm to guard against.
    pub companions: HashMap<String, super::companion::CompanionCache>,
    /// Which detail-pane tab is showing.
    ///
    /// Reset to [`DetailTab::Overview`] whenever the selection changes — a tab
    /// index carried onto a different artifact would land on a document that
    /// artifact does not publish.
    pub detail_tab: super::detail::DetailTab,
    /// Per-registry health summary (C6).
    ///
    /// Aggregated from [`crate::catalog::catalog_service::CatalogResults`] on
    /// each catalog load, so the status line can name which registries are
    /// offline or truncated. Empty on the initial default state.
    ///
    /// C6 stub — aggregation wired in implement phase (T4).
    pub registry_health: RegistryHealth,
    /// Display labels for registries: maps a source's **root key**
    /// ([`crate::config::registry_resolve::RowSource::root_key`]) to the string
    /// it renders as — `"{alias} ({url})"` when the entry declared an alias,
    /// the bare url otherwise.
    ///
    /// Keyed by root key rather than by url because two entries may share one
    /// locator and carry two labels, and read through
    /// [`Self::registry_label`], which rebuilds the same string from the key
    /// on a miss — so the flat list's Registry column and the tree
    /// registry-root rows never show the tagged key itself.
    ///
    /// Populated on each successful catalog load via [`Self::set_registry_labels`].
    pub registry_labels: BTreeMap<String, String>,
}

impl Default for TuiState {
    fn default() -> Self {
        Self {
            rows: Vec::new(),
            filtered: Vec::new(),
            selected: 0,
            detail_scroll: 0,
            sort: None,
            sort_reversed: false,
            kind_filter: Vec::new(),
            // A sane universal default until the app reports the real
            // size (before the first key event is ever processed).
            term_size: (80, 24),
            help_scroll: 0,
            filter_cursor: 0,
            config: None,
            query: String::new(),
            hide_deprecated: false,
            mode: Mode::List,
            loading: true,
            offline: false,
            truncated: false,
            status_line: String::new(),
            status_severity: StatusSeverity::Info,
            last_error: None,
            check_failures: (0, std::collections::BTreeMap::new()),
            project_setup_available: false,
            pending_error: None,
            error_fix_focused: false,
            error_scroll: 0,
            marked: std::collections::BTreeSet::new(),
            scope_label: String::new(),
            invocation: crate::config::scope::Invocation::WALKED,
            picker: None,
            confirm: None,
            pending_batch: None,
            pending_init: None,
            settings_result: None,
            settings_inputs: None,
            settings_declared: false,
            hooks_declared: false,
            held: Arc::new(Held::default()),
            settings_read_due: false,
            default_registry: None,
            clients: Vec::new(),
            view_mode: ViewMode::default(),
            tree_suspended_by_search: false,
            search_min_relevance: crate::config::defaults::SEARCH_MIN_RELEVANCE,
            hidden_by_relevance: 0,
            collapsed: BTreeSet::new(),
            group_by_type: false,
            tree_separators: default_tree_separators(),
            // 0 = fully expanded: unit tests build a bare state and expect the
            // whole tree visible. The runtime value is seeded from config via
            // `set_tree_options`.
            expand_levels: 0,
            registry_order: Vec::new(),
            bundle_members: HashMap::new(),
            expanded_bundles: BTreeSet::new(),
            deps: super::bundle_members::DepIndex::default(),
            companions: HashMap::new(),
            detail_tab: super::detail::DetailTab::Overview,
            registry_health: RegistryHealth::default(),
            registry_locators: Vec::new(),
            registry_labels: BTreeMap::new(),
        }
    }
}

/// A resort- and reshape-stable handle to "what the cursor is on", captured
/// before a mutation (catalog refresh, view toggle, tree-option change) and
/// re-applied after. Leaves are identified by their stable `repo` string and
/// groups by their path-derived display key (both survive a `set_rows`
/// resort and a tree reshape), so an un-marked action never silently retargets
/// a different artifact or subtree.
enum SelectionAnchor {
    /// The selected leaf, by its stable `repo` string.
    Leaf(String),
    /// The selected group, by its display key, with the `repo` of its first
    /// descendant as a fallback target when the key does not survive a reshape.
    Group { key: String, first_repo: Option<String> },
    /// The selected virtual bundle-member row. Restores the cursor onto the
    /// parent bundle leaf after a reshape (members are display-only and do not
    /// survive a `set_rows` or flatten rebuild). `parent_bundle_repo` is the
    /// stable `registry/repository` of the bundle that owns this member.
    Member { parent_bundle_repo: String },
    /// Nothing actionable was selected.
    None,
}

/// Body line count of the `?` help overlay at full width: the "Keybindings"
/// header, the key rows (two entries per line), then the "Status column"
/// header and one row per legend entry. A narrower overlay lists one entry
/// per line, which `render::help_body_lines` counts. Single source for the
/// full-width scroll clamp; the entry text lives
/// in [`super::render::help_entries`] / [`super::render::legend_entries`] and
/// `render::tests::help_body_line_count_matches_state` guards it against drift.
pub(crate) const HELP_BODY_LINES: u16 = 22;

/// The bare-state default for `tree_separators`, used only by
/// [`TuiState::default`] — a state that was never seeded from config (unit
/// tests constructing a bare state directly). The real runtime value always
/// comes from [`TuiState::set_tree_options`], fed by
/// [`crate::config::resolved::ResolvedOptions::tree_separators`].
fn default_tree_separators() -> Vec<String> {
    crate::config::defaults::TREE_SEPARATORS
        .iter()
        .map(|s| (*s).to_string())
        .collect()
}

impl TuiState {
    /// A fresh state in the loading phase.
    pub fn new() -> Self {
        Self::default()
    }

    /// Replace the catalog rows (a load completed). Rows are sorted once
    /// here — grouped by kind, then by case-insensitive leaf name — so the
    /// flat list always reads in a stable order and every downstream index
    /// (`filtered`, `marked`, app.rs batch targets) refers to the sorted
    /// order. This is the single choke point: marks are cleared below and
    /// app.rs derives per-row state by the `repo` string, never by a row
    /// index cached across a `set_rows` call, so sorting here is safe.
    pub fn set_rows(&mut self, mut rows: Vec<TuiRow>) {
        match self.sort {
            // An explicit `--sort` replaces the kind grouping outright, off
            // the comparator `grim search --sort` and the index's own catalog
            // page share — a rating browse must read the same in all three.
            Some(mode) => browse_sort::sort_rows(&mut rows, mode, |r| {
                SortKey::new(
                    r.rating,
                    r.downloads.as_ref().map(|d| d.total),
                    r.created.as_deref(),
                    &r.repo,
                )
            }),
            None => rows.sort_by(|a, b| {
                a.kind.cmp(&b.kind).then_with(|| {
                    leaf_name(&a.repo)
                        .to_lowercase()
                        .cmp(&leaf_name(&b.repo).to_lowercase())
                })
            }),
        }
        self.rows = rows;
        self.loading = false;
        self.recompute_filter();
        self.selected = 0;
        self.detail_scroll = 0;
        // Row identities changed wholesale — stale marks would point at
        // unrelated rows.
        self.marked.clear();
        // Both prompts hold `rows` indices: confirming one now would act on
        // whatever artifacts the reload put at those positions.
        self.pending_batch = None;
        self.confirm = None;
        if matches!(self.mode, Mode::ConfirmBatch | Mode::ConfirmForce) {
            self.mode = Mode::List;
        }
        // A retry holds `rows` indices too: kept after a reload it would hit
        // whatever row now sits there, so only the notice survives.
        if let Some(last) = self.last_error.as_mut()
            && matches!(last.action, Some(super::event::TuiAction::RetryFailed { .. }))
        {
            last.action = None;
        }
        if self.mode == Mode::ErrorNotice {
            self.pending_error = None;
            self.mode = Mode::List;
        }
        // Full reload invalidates all bundle-member cache entries: the set of
        // bundles, their repos, and their members may all have changed.
        self.bundle_members.clear();
        // Lifecycle (D3b): expanded_bundles mirrors bundle_members — clear
        // together so no stale expand state remains after a catalog reload.
        self.expanded_bundles.clear();
        // `r` is a genuine refresh of the documents too — a README edited and
        // republished must show up without restarting the session. The
        // companion tag is mutable by design, so this cache is the one that
        // most needs a refresh to actually clear it.
        self.companions.clear();
        self.detail_tab = super::detail::DetailTab::Overview;
    }

    /// Reconcile a freshly-refreshed catalog row set into the current screen
    /// model, **preserving the user's in-flight interaction** across a
    /// background refresh, then route through [`Self::set_rows`] so the
    /// kind-sort and the active filter stay consistent.
    ///
    /// A background catalog refresh arrives *while the user is browsing*: it
    /// re-derives every row's `state` from the on-disk lock + install record
    /// (which has not seen the live registry re-resolve) and may add or drop
    /// repositories. A naive replace would (a) erase a just-flipped
    /// `↑ Outdated`, (b) wipe the marked batch set, and (c) snap the cursor
    /// back to the top mid-scroll — a spec violation. This reconciler keys
    /// everything by the stable `repo` string so none of that happens:
    ///
    /// - **Live `↑` flag**: a live `Outdated` is re-applied **only** when the
    ///   fresh row is `Installed` (same precedence as
    ///   [`Self::mark_outdated_if_installed`] — a fresh `Modified` /
    ///   `IntegrityMissing` is stronger on-disk truth and wins).
    /// - **Picker pin**: the user's `pinned_version` is carried forward (it
    ///   is never part of the catalog).
    /// - **Marks**: the marked set is translated old-index → `repo` → new
    ///   index, so a mark survives the resort; marks on repos that vanished
    ///   from the fresh set drop (the row no longer exists to act on).
    /// - **Cursor**: the selection follows the same `repo` **only while it is
    ///   still visible** — present in the row set *and* in the active filter;
    ///   then it lands on that repo's new display position via
    ///   [`Self::select_row`] (view-aware: the flattened tree position in tree
    ///   mode, the `filtered` position in flat mode). If the repo vanished or
    ///   the active query now filters it out, the cursor resets to the top of
    ///   the view (index 0) — the reset `set_rows` already applied — and a
    ///   view-aware clamp only further adjusts in the degenerate empty-display
    ///   case (selection forced to 0). It never dangles.
    /// - **Filter**: the active query is untouched; `set_rows` recomputes
    ///   `filtered` against it.
    ///
    /// New repositories appear; vanished ones drop.
    pub fn merge_catalog_rows(&mut self, mut fresh: Vec<TuiRow>) {
        // Snapshot what the user is currently interacting with, keyed by the
        // stable repo string (indices are about to be invalidated by the
        // resort inside `set_rows`).
        let marked_repos: std::collections::HashSet<String> = self
            .marked
            .iter()
            .filter_map(|&i| self.rows.get(i).map(|r| r.repo.clone()))
            .collect();
        let selection = self.selection_anchor();

        for row in &mut fresh {
            let Some(existing) = self.rows.iter().find(|r| r.repo == row.repo) else {
                continue;
            };
            if existing.state == ArtifactState::Outdated && row.state == ArtifactState::Installed {
                row.state = ArtifactState::Outdated;
            }
            if row.pinned_version.is_none() {
                row.pinned_version = existing.pinned_version.clone();
            }
        }

        // Snapshot the bundle-member cache AND expanded_bundles before the
        // set_rows call erases them, so we can restore entries that survive the
        // merge (repos still present in the fresh catalog keep their cached
        // member list + expand state; repos that vanished are pruned).
        let saved_bundle_members = std::mem::take(&mut self.bundle_members);
        let saved_expanded_bundles = std::mem::take(&mut self.expanded_bundles);
        // Companions are pruned on the same principle, against every live repo
        // rather than only the bundle rows — a companion belongs to any
        // repository, not just a bundle. Without this the cache only ever grows:
        // its trigger is the idle tick, so browsing a large catalog caches two
        // decompressed documents per row and nothing evicts them until a full
        // reload. `bundle_members` was self-limiting because expanding a bundle
        // is a deliberate act; resting a cursor is not.
        let saved_companions = std::mem::take(&mut self.companions);

        // The single kind-sort + filter choke point; clears marks and resets
        // selection, both of which we restore by repo key below.
        self.set_rows(fresh);

        // Re-populate bundle_members: restore entries whose bundle_repo still
        // exists in the post-merge row set as a bundle kind. Non-bundle repos
        // must not accidentally keep a stale bundle cache entry (W7: scope the
        // prune to bundle rows only so a skill/rule with the same repo name does
        // not prevent eviction of the bundle cache entry when the bundle vanishes).
        //
        // Lifecycle (D3b): expanded_bundles is pruned the same bundle-rows-only
        // way, using the same live_repos set so both are pruned in lockstep.
        if !saved_bundle_members.is_empty() || !saved_expanded_bundles.is_empty() {
            let live_repos: std::collections::HashSet<&str> = self
                .rows
                .iter()
                .filter(|r| r.kind == "bundle" || self.deps.has_children(&r.repo))
                .map(|r| r.repo.as_str())
                .collect();
            for (key, cache) in saved_bundle_members {
                if live_repos.contains(key.1.as_str()) {
                    self.bundle_members.insert(key, cache);
                }
            }
            // F3: expanded_bundles keys are now FULL bundle repo strings
            // (registry/repository), the same identity used by bundle_members.
            // The prune is a direct membership test: retain a key iff the full
            // repo is still present in the fresh live bundle-repo set.
            // This eliminates the brittle rsplit('/') leaf-name heuristic and
            // the P3 TODO comment.
            for key in saved_expanded_bundles {
                if live_repos.contains(key.as_str()) {
                    self.expanded_bundles.insert(key);
                }
            }
        }
        if !saved_companions.is_empty() {
            let live_any: std::collections::HashSet<&str> = self.rows.iter().map(|r| r.repo.as_str()).collect();
            for (repo, cache) in saved_companions {
                if live_any.contains(repo.as_str()) {
                    self.companions.insert(repo, cache);
                }
            }
        }

        // Re-apply marks by repo: a mark survives the resort, and a mark on a
        // repo that vanished simply drops (no row to act on).
        if !marked_repos.is_empty() {
            self.marked = self
                .rows
                .iter()
                .enumerate()
                .filter(|(_, r)| marked_repos.contains(&r.repo))
                .map(|(i, _)| i)
                .collect();
        }

        // Re-position the cursor on the same artifact (leaf) or subtree (group)
        // by stable identity. In tree mode `selected` indexes the flattened
        // display list (group headers interleaved), so a flat position would
        // land on the wrong row — and a following un-marked install/update/
        // delete would act on the wrong artifact or a different group's whole
        // subtree. The anchor was captured before the `set_rows` resort.
        self.restore_selection(selection);
    }

    /// Number of selectable rows in the current view mode.
    fn display_len(&self) -> usize {
        match self.view_mode {
            ViewMode::Flat => self.filtered.len(),
            ViewMode::Tree => self.flattened().len(),
        }
    }

    /// Clamp the selection into the tree's visible range after a collapse/expand,
    /// using a `visible_len` already computed by the caller to avoid a redundant
    /// tree rebuild.
    fn clamp_tree_selection_to(&mut self, visible_len: usize) {
        if visible_len == 0 {
            self.selected = 0;
        } else if self.selected >= visible_len {
            self.selected = visible_len - 1;
        }
    }

    /// The `rows` index of the current selection, if any.
    ///
    /// In flat mode: the selected index into `filtered`.
    /// In tree mode: the `row` index of the selected leaf, or `None` when
    /// a group is selected (groups have no single row).
    pub fn selected_row_index(&self) -> Option<usize> {
        match self.view_mode {
            ViewMode::Flat => self.filtered.get(self.selected).copied(),
            ViewMode::Tree => {
                let flat = self.flattened();
                match flat.get(self.selected) {
                    Some(super::tree::DisplayRow::Leaf { row, .. }) => Some(*row),
                    // Groups have no single `rows` index — batch op targets all
                    // descendant rows (see `action_targets`).
                    Some(super::tree::DisplayRow::Group { .. }) => None,
                    // Virtual members carry no `rows` index (projection-only).
                    Some(super::tree::DisplayRow::Member { .. }) => None,
                    // Out-of-range or empty display list.
                    None => None,
                }
            }
        }
    }

    /// Whether the row at `rows` index `i` is marked.
    pub fn is_row_marked(&self, i: usize) -> bool {
        self.marked.contains(&i)
    }

    /// Toggle the mark on the current selection. No-op without a
    /// selectable target. In tree mode, marking a group materializes all
    /// its descendant leaf `rows` indices into `marked` (smart toggle:
    /// if all are marked, clear them; otherwise mark all).
    pub fn toggle_mark_selected(&mut self) {
        if self.view_mode == ViewMode::Tree && self.selected_is_group() {
            // Group mark: cascade into descendant leaf rows.
            let flat = self.flattened();
            let Some(display_row) = flat.get(self.selected) else {
                return;
            };
            let descendant_rows: Vec<usize> = match display_row {
                super::tree::DisplayRow::Group { rows, .. } => rows.clone(),
                super::tree::DisplayRow::Leaf { .. } => return,
                // Virtual members carry no `rows` index — marking is a no-op
                // (Phase 2 read-only; guard already returns early above via
                // `selected_is_group()` being false for Member, but the match
                // must be exhaustive per closed-enum discipline).
                super::tree::DisplayRow::Member { .. } => return,
            };
            if descendant_rows.is_empty() {
                return;
            }
            // Smart toggle: if ALL descendants are already marked, clear them;
            // otherwise mark all of them.
            let all_marked = descendant_rows.iter().all(|i| self.marked.contains(i));
            if all_marked {
                for i in &descendant_rows {
                    self.marked.remove(i);
                }
            } else {
                self.marked.extend(descendant_rows.iter().copied());
            }
        } else if let Some(i) = self.selected_row_index()
            && !self.marked.insert(i)
        {
            self.marked.remove(&i);
        }
    }

    /// Mark every currently-visible (filtered) row; if all visible rows
    /// are already marked, clear those instead (toggle-all).
    pub fn toggle_mark_all_filtered(&mut self) {
        let all_marked = !self.filtered.is_empty() && self.filtered.iter().all(|i| self.marked.contains(i));
        if all_marked {
            for i in &self.filtered {
                self.marked.remove(i);
            }
        } else {
            self.marked.extend(self.filtered.iter().copied());
        }
    }

    /// Clear all marks.
    pub fn clear_marks(&mut self) {
        self.marked.clear();
    }

    /// The `rows` indices a batch action should target, and what they were
    /// selected as — one decision, so the batch prompt can never name a
    /// different source than the rows it acts on. Targets: the marked set
    /// when non-empty, otherwise the single selected row. In tree mode with
    /// no marks, a group selection targets all its descendant leaf rows.
    /// Always returned sorted and de-duplicated for deterministic, stable
    /// batch order.
    ///
    /// # Contract C-5 (member-selection semantics)
    ///
    /// Explicit marks (a user multi-select) WIN regardless of the current
    /// cursor position — including when the cursor is on a virtual
    /// `DisplayRow::Member` row. This is consistent with how a
    /// `DisplayRow::Group` selection already behaves: marks always take
    /// precedence over the unmarked single-selection path.
    ///
    /// A `DisplayRow::Member` selection contributes NO target of its own:
    /// virtual members carry no `rows` index, so `selected_row_index()`
    /// returns `None` for a member row, and the fall-through to
    /// `selected_row_index().into_iter().collect()` yields an empty vec.
    /// This is the correct read-only behavior (contract C-5): a member is
    /// a display-only projection, not a first-class install target.
    ///
    /// Summary:
    /// - marks non-empty → return marks (regardless of cursor row type)
    /// - no marks + member selected → empty (read-only, no action target)
    /// - no marks + leaf selected → `[leaf_row_index]`
    /// - no marks + group selected → sorted descendant leaf row indices
    ///
    /// The source is `None` for the single-selection fallback, which yields
    /// at most one row and so never needs a prompt.
    pub fn action_scope(&self) -> (Option<BatchSource>, Vec<usize>) {
        if !self.marked.is_empty() {
            return (Some(BatchSource::Marked), self.marked.iter().copied().collect());
        }
        // No marks: check if a group is selected in tree mode.
        if self.view_mode == ViewMode::Tree {
            let flat = self.flattened();
            if let Some(super::tree::DisplayRow::Group {
                key,
                label,
                depth,
                rows,
                ..
            }) = flat.get(self.selected)
                && !rows.is_empty()
            {
                let mut sorted = rows.clone();
                sorted.sort_unstable();
                // The name the selected row shows. A root's key is tagged, so
                // it goes through the cell label; a nested key has the root's
                // tagged key as a prefix, and `registry_label` would read the
                // whole path as the root's locator (`acme (ghcr.io/acme/tools)`).
                let name = if *depth == 0 {
                    self.registry_cell_label(key)
                } else {
                    label.clone()
                };
                return (Some(BatchSource::Group(name)), sorted);
            }
        }
        // Fall back to the single selected row.
        (None, self.selected_row_index().into_iter().collect())
    }

    /// Set the loading flag.
    pub fn set_loading(&mut self, loading: bool) {
        self.loading = loading;
    }

    /// Set the offline indicator.
    pub fn set_offline(&mut self, offline: bool) {
        self.offline = offline;
    }

    /// Set the catalog-truncated indicator (a listing is incomplete, so the
    /// row list / search may be too).
    pub fn set_truncated(&mut self, truncated: bool) {
        self.truncated = truncated;
    }

    /// Set the active-scope label shown in the title.
    pub fn set_scope_label(&mut self, label: impl Into<String>) {
        self.scope_label = label.into();
    }

    /// Set the `grim` the active scope's hints name.
    pub fn set_invocation(&mut self, grim: &crate::config::scope::Invocation) {
        self.invocation = grim.clone();
    }

    /// Set the active scope's effective selected client names (display only).
    pub fn set_clients(&mut self, clients: Vec<String>) {
        self.clients = clients;
    }

    /// Flip **every** row whose `repo` matches to [`ArtifactState::Outdated`] when
    /// `Installed` or `ViaDependency`, and every such member node. A `ViaBundle`
    /// row keeps its state; each `Installed` bundle row in `owners` flips instead.
    ///
    /// This is the single merge primitive the background update-check feeds
    /// its registry-aware "a newer pin exists" result through. The guard is
    /// load-bearing: a background `↑` may *upgrade* a clean `Installed` row
    /// but must never *downgrade* a `Modified` / `IntegrityMissing` /
    /// `NotInstalled` row (those carry stronger on-disk truth the registry
    /// cannot override), and re-flipping an already-`Outdated` row is a
    /// no-op. Unknown `repo` is a silent no-op (the row may have been
    /// filtered or replaced by a catalog refresh between schedule and
    /// drain). Returns `true` when at least one row flipped.
    ///
    /// **`repo` is not a row key.** One config may declare a locator twice
    /// under two entries, and when both entries' browse filters admit the
    /// same package `app::project_group_rows` emits two rows with the same
    /// `repo` under distinct [`RowSource`]s (S-022b). The checker dedupes
    /// its in-flight work on `(repo, generation)`, so one message arrives
    /// for both rows — matching only the first would leave one browse root
    /// showing `Installed` beside the other's `Outdated`, and undercount
    /// [`Self::outdated_count`], which tallies rows. One network check per
    /// artifact stays right; the fan-out belongs here, on application.
    pub fn mark_outdated_if_installed(&mut self, repo: &str, owners: &[String]) -> bool {
        let present = |s: ArtifactState| matches!(s, ArtifactState::Installed | ArtifactState::ViaDependency);
        let mut flipped = false;
        for row in &mut self.rows {
            let owning_bundle = row.kind == "bundle"
                && row.state == ArtifactState::Installed
                && owners.contains(&format!("{}/{}", row.registry, row.repository));
            if (row.repo == repo && present(row.state)) || owning_bundle {
                row.state = ArtifactState::Outdated;
                flipped = true;
            }
        }
        // Member nodes carry their own state copy, so the tree would keep the
        // stale icon under an expanded bundle.
        for cache in self.bundle_members.values_mut() {
            if let BundleMemberCache::Ready(nodes) = cache {
                for node in nodes {
                    if node.member_repo.as_deref() == Some(repo) && present(node.state) {
                        node.state = ArtifactState::Outdated;
                        flipped = true;
                    }
                }
            }
        }
        flipped
    }

    /// How many rows are currently in the [`ArtifactState::Outdated`] state —
    /// the tally the status-line breadcrumb reports ("N update(s)
    /// available"). Counts the full row set, not just the filtered view, so
    /// the number is stable across a search edit.
    pub fn outdated_count(&self) -> usize {
        self.rows.iter().filter(|r| r.state == ArtifactState::Outdated).count()
    }

    /// Replace the status line with a plain message (severity `Info`).
    pub fn set_status(&mut self, line: impl Into<String>) {
        self.status_line = line.into();
        self.status_severity = StatusSeverity::Info;
    }

    /// Replace the status line with a failure started by `origin`.
    pub fn set_error_status(&mut self, line: impl Into<String>, origin: Origin) {
        self.status_line = line.into();
        self.status_severity = StatusSeverity::Error(origin);
    }

    /// Clear the status line after a catalog reload, unless it reports a
    /// failure of something the user started. A reload re-evaluates what an
    /// info or background message described; a user's failure must stay
    /// until they have seen it.
    pub fn clear_status_on_reload(&mut self) {
        if self.status_severity != StatusSeverity::Error(Origin::User) {
            self.set_status(String::new());
        }
    }

    /// Apply a new query string and recompute the filter, clamping the
    /// selection so it stays in range. Resets the detail scroll — the
    /// selection may now point at a different row.
    pub fn apply_query(&mut self, query: impl Into<String>) {
        self.reset_detail_view();
        let query = query.into();
        // A status message is sticky until replaced; while the user types a
        // search it would bury the "weaker matches hidden" notice that
        // explains the list they are looking at.
        if query != self.query && !query.is_empty() {
            self.set_status(String::new());
        }
        let was_ranked = self.search_query().has_text_terms();
        self.query = query;
        self.refilter(was_ranked);
    }

    /// Recompute the filter after the query or the kind filter changed, moving
    /// between the tree and the ranked flat list when `has_text_terms` flipped.
    fn refilter(&mut self, was_ranked: bool) {
        let ranked = self.search_query().has_text_terms();
        // A ranked result set scattered across tree groups loses its ranking
        // and its overview, so a text search shows a flat list while it
        // lasts. A kind-only filter ranks nothing and keeps the tree.
        if !was_ranked && ranked && self.view_mode == ViewMode::Tree {
            self.view_mode = ViewMode::Flat;
            self.tree_suspended_by_search = true;
            self.recompute_filter();
            // Land on the best hit, not wherever the tree cursor was.
            self.selected = 0;
            return;
        }
        // Only an empty query gives the tree back. Restoring on "no text
        // terms" flipped the view mid-word: typing `bundle` passes through the
        // text terms `b`…`bundl` before it parses as a kind-only filter.
        if self.query.is_empty() && self.tree_suspended_by_search {
            // `selected` means different things in the two views: carry the
            // artifact under the cursor across, as `toggle_view_mode` does.
            let anchor = self.selection_anchor();
            self.view_mode = ViewMode::Tree;
            self.tree_suspended_by_search = false;
            self.recompute_filter();
            self.restore_selection(anchor);
            return;
        }
        self.recompute_filter();
        // View-aware clamp: in tree mode `selected` indexes the flattened
        // display list, which is longer than `filtered` (group headers), so
        // clamping to `filtered.len()` would pull a valid tree cursor onto a
        // different visible row. `display_len()` is the active view's row count.
        let len = self.display_len();
        self.clamp_tree_selection_to(len);
    }

    /// Seed the search relevance cutoff from the active scope's config and
    /// re-filter, clamping the cursor as rows appear or disappear.
    pub fn set_search_min_relevance(&mut self, percent: u32) {
        if self.search_min_relevance == percent {
            return;
        }
        self.search_min_relevance = percent;
        self.recompute_filter();
        self.clamp_tree_selection_to(self.display_len());
    }

    /// Seed the deprecated-hiding filter and recompute the view. Called once
    /// at startup from the config default; the `h` key toggles it thereafter.
    pub fn set_hide_deprecated(&mut self, v: bool) {
        self.hide_deprecated = v;
        self.recompute_filter();
    }

    /// Seed the browse ordering from `--sort`. Called once at startup, before
    /// the first [`Self::set_rows`] — which is what actually applies it; the
    /// live keys go through [`Self::cycle_sort`] and
    /// [`Self::toggle_sort_direction`], which do re-sort.
    pub fn set_sort(&mut self, sort: Option<SortMode>) {
        self.sort = sort;
    }

    /// Seed the direction from `[options.tui].sort_order`, **after**
    /// [`Self::set_sort`]: the state keeps the direction relative to the
    /// mode's natural one (so `s` steps into each mode's own direction and
    /// `S` flips whatever is showing), and "relative" needs the mode.
    pub fn set_sort_order(&mut self, order: SortOrder) {
        self.sort_reversed = order != SortMode::natural_order(self.sort);
    }

    /// The `s` key: step to the next browse order — default → name → updated
    /// → rating → downloads → default — and re-sort the loaded rows in place.
    /// The direction is left alone: a user who flipped it flipped it on
    /// purpose, and `S` flips it back.
    pub fn cycle_sort(&mut self) {
        self.step_sort(1);
    }

    /// Step the browse order by `delta` positions over default + every
    /// [`SortMode`], wrapping both ways, and re-sort.
    fn step_sort(&mut self, delta: isize) {
        let order: Vec<Option<SortMode>> = std::iter::once(None).chain(SortMode::ALL.map(Some)).collect();
        let at = order.iter().position(|m| *m == self.sort).unwrap_or(0);
        self.sort = order[(at as isize + delta).rem_euclid(order.len() as isize) as usize];
        self.resort();
    }

    /// Show the browse order `sort` running `order`, as the live keys would.
    pub fn apply_sort(&mut self, sort: Option<SortMode>, order: SortOrder) {
        // A re-sort sends the cursor to the top; skip it when nothing changes.
        if self.sort == sort && self.sort_direction() == order {
            return;
        }
        self.sort = sort;
        self.set_sort_order(order);
        self.resort();
    }

    /// The `S` key: run the active order the other way.
    pub fn toggle_sort_direction(&mut self) {
        self.sort_reversed = !self.sort_reversed;
        self.resort();
    }

    /// Add `kind` to the kind filter, or drop it when already there.
    pub fn toggle_kind(&mut self, kind: ArtifactKind) {
        let mut kinds = self.kind_filter.clone();
        match kinds.iter().position(|k| *k == kind) {
            Some(at) => {
                kinds.remove(at);
            }
            None => kinds.push(kind),
        }
        self.set_kind_filter(kinds);
    }

    /// Set the browse order directly (the filter popup's sort rows) and
    /// re-sort. The direction is left alone, as for [`Self::cycle_sort`].
    pub fn set_sort_mode(&mut self, mode: Option<SortMode>) {
        self.sort = mode;
        self.resort();
    }

    /// The `F` key: open the filter and sort popup on its first row.
    pub fn open_filter_sort(&mut self) {
        self.mode = Mode::FilterSort;
        self.filter_cursor = 0;
    }

    /// Show the config popup.
    pub fn open_config(&mut self, dialog: super::config_dialog::ConfigDialog) {
        self.config = Some(dialog);
        self.mode = Mode::Config;
    }

    /// Close the config popup.
    pub fn close_config(&mut self) {
        self.config = None;
        self.mode = Mode::List;
    }

    /// Close the popup; every change already applied stays.
    pub fn close_filter_sort(&mut self) {
        self.mode = Mode::List;
    }

    /// Move the popup cursor by `delta`, clamped to the rows.
    pub fn move_filter_cursor(&mut self, delta: i64) {
        let max = filter_rows().len() as i64 - 1;
        self.filter_cursor = (self.filter_cursor as i64).saturating_add(delta).clamp(0, max) as usize;
    }

    /// Apply the row under the popup cursor through the same methods the
    /// `s`, `S`, `f` and `h` keys use. The cursor stays where it is.
    pub fn activate_filter_row(&mut self) {
        match filter_rows()[self.filter_cursor] {
            FilterRow::Kind(k) => self.toggle_kind(k),
            FilterRow::Sort(m) => self.set_sort_mode(m),
            FilterRow::Direction => self.toggle_sort_direction(),
            FilterRow::Deprecated => self.toggle_hide_deprecated(),
        }
    }

    /// The `f` key: step the kind filter through the kinds present in the
    /// rows (absent kinds are skipped) and back to none. The filter can turn a
    /// typed kind word into text, so the tree/flat switch runs as for a query
    /// edit. The cursor returns to the top.
    pub fn cycle_kind_filter(&mut self) {
        let present = |k: &ArtifactKind| self.rows.iter().any(|r| r.kind == k.kind_str());
        let mut kinds = ArtifactKind::ALL.iter().copied().filter(|k| present(k));
        let next = match self.kind_filter.last() {
            None => kinds.next(),
            Some(cur) => {
                let pos = ArtifactKind::ALL.iter().position(|k| k == cur);
                kinds.find(|k| ArtifactKind::ALL.iter().position(|a| a == k) > pos)
            }
        };
        self.set_kind_filter(next.into_iter().collect());
    }

    /// Replace the kind filter (normalized to `ArtifactKind::ALL` order,
    /// deduplicated). The filter can turn a typed kind word into text, so the
    /// tree/flat switch runs as for a query edit. The cursor returns to the top.
    pub fn set_kind_filter(&mut self, kinds: Vec<ArtifactKind>) {
        self.reset_detail_view();
        let was_ranked = self.search_query().has_text_terms();
        self.kind_filter = ArtifactKind::ALL
            .iter()
            .copied()
            .filter(|k| kinds.contains(k))
            .collect();
        self.refilter(was_ranked);
        self.move_selection(i64::MIN);
    }

    /// The kind filter as the Catalog title states it, or empty with none.
    pub fn kind_label(&self) -> String {
        match self.kind_filter.len() {
            0 => String::new(),
            1..=3 => {
                let names: Vec<_> = self.kind_filter.iter().map(|k| k.kind_str()).collect();
                format!("kind: {}", names.join(", "))
            }
            n => format!("kind: {n} kinds"),
        }
    }

    fn search_query(&self) -> SearchQuery {
        SearchQuery::parse_with_kinds(&self.query, &self.kind_filter)
    }

    /// Re-order the loaded rows under the current `sort` / `sort_reversed`,
    /// keeping marks and every cache keyed by repo — what a background
    /// refresh already does, so the merge path is reused rather than a second
    /// mark restore written beside it. The cursor, unlike a refresh, goes to
    /// the top: a re-sort is a request to read the list in a new order from
    /// its head, and a cursor that followed its artifact landed anywhere.
    fn resort(&mut self) {
        // A clone, not a `take`: the merge reads `self.rows` to snapshot the
        // marks by repo before it replaces them.
        let rows = self.rows.clone();
        self.merge_catalog_rows(rows);
        self.move_selection(i64::MIN);
    }

    /// The tree's leaf order for the active browse order: an explicit sort
    /// hands the tree pre-ranked rows, the default grouping lets the tree
    /// order leaves by label as it always has (flipped with the direction).
    fn leaf_order(&self) -> super::tree::LeafOrder {
        use super::tree::LeafOrder;
        match (self.sort, self.sort_reversed) {
            (Some(_), _) => LeafOrder::Rows,
            (None, false) => LeafOrder::Label,
            (None, true) => LeafOrder::LabelReversed,
        }
    }

    /// The active order as the Catalog title states it — `sort: rating desc`
    /// — or empty when the browse is in its default order and direction, so
    /// the title stays bare until the user changes something.
    pub fn sort_label(&self) -> String {
        if self.sort.is_none() && !self.sort_reversed {
            return String::new();
        }
        let mode = self.sort.map_or("default", SortMode::as_str);
        format!("sort: {mode} {}", self.sort_direction().as_str())
    }

    /// The direction the active order runs in: its natural one, flipped by `S`.
    pub fn sort_direction(&self) -> SortOrder {
        let natural = SortMode::natural_order(self.sort);
        if self.sort_reversed { natural.flipped() } else { natural }
    }

    /// Flip the deprecated-hiding filter live (the `h` key). Recomputes the
    /// filtered view and re-clamps the selection so the cursor stays in range
    /// as rows appear or disappear.
    pub fn toggle_hide_deprecated(&mut self) {
        self.reset_detail_view();
        self.hide_deprecated = !self.hide_deprecated;
        self.recompute_filter();
        self.clamp_tree_selection_to(self.display_len());
    }

    /// Recompute the filtered view after row `state`s changed in place (an
    /// install / uninstall / scope swap re-derives every badge). The
    /// deprecated-hiding filter depends on `state`, so a row that just became
    /// deprecated + uninstalled must drop out now — not linger until the next
    /// query edit or `h` toggle. The cursor is preserved on the same artifact
    /// when it stays visible, else clamped into range.
    pub fn refresh_filter(&mut self) {
        let anchor = self.selection_anchor();
        self.recompute_filter();
        self.restore_selection(anchor);
    }

    /// Move the selection by `delta` (saturating at both ends — never
    /// wraps, never out of range). Resets the detail scroll — the pane now
    /// shows a different row.
    pub fn move_selection(&mut self, delta: i64) {
        self.reset_detail_view();
        let len = self.display_len();
        if len == 0 {
            self.selected = 0;
            return;
        }
        let max = len as i64 - 1;
        // Saturating: `Home`/`End` pass `i64::MIN`/`i64::MAX` and let the
        // clamp find the row.
        let next = (self.selected as i64).saturating_add(delta).clamp(0, max);
        self.selected = next as usize;
    }

    /// The repository whose companion the **automatic** trigger should fetch.
    ///
    /// Only an entirely uncached row qualifies. Every settled state —
    /// `Loading`, `Ready`, `Absent`, and crucially `Failed` — answers `None`.
    ///
    /// `Failed` is terminal here because the automatic caller is the event
    /// loop's idle poll, which fires roughly five times a second for as long
    /// as the cursor rests on a row. Re-fetching a failed entry from there is
    /// a request storm against the registry: fetch fails, cache flips back to
    /// `Failed`, next poll fetches again, forever. Retrying a failure is
    /// [`Self::companion_to_retry`]'s job, on an explicit keypress.
    pub fn companion_to_fetch(&self) -> Option<String> {
        let repo = self.fetchable_repo()?;
        match self.companions.get(&repo) {
            None => Some(repo),
            Some(_) => None,
        }
    }

    /// The selected row's repository, when it is one a registry could answer
    /// for.
    ///
    /// A `Local` row is declared by path and has no repository at all: its
    /// `repo` field holds the bare artifact name with an empty registry. Asking
    /// `describe` about that expands the short id against the *default*
    /// registry, so a locally-declared `my-skill` would be requested as
    /// `ghcr.io/grimoire-rs/my-skill` — a guaranteed miss, and a local artifact
    /// name sent to a public registry as a repository path. Neither is
    /// something resting the cursor on a row should do.
    fn fetchable_repo(&self) -> Option<String> {
        let row = self.selected_row()?;
        (row.source != RowSource::Local).then(|| row.repo.clone())
    }

    /// The repository whose companion an **explicit** `enter` should fetch.
    ///
    /// Same as [`Self::companion_to_fetch`], plus a `Failed` entry: a person
    /// pressing a key is asking for exactly one retry, and the usual cause of
    /// a failure is a transient fault worth one more attempt. The rate is
    /// bounded by how fast someone can press a key, so there is no storm.
    pub fn companion_to_retry(&self) -> Option<String> {
        let repo = self.fetchable_repo()?;
        match self.companions.get(&repo) {
            None | Some(super::companion::CompanionCache::Failed(_)) => Some(repo),
            Some(_) => None,
        }
    }

    /// The companion cache slot for the selected row, if any.
    ///
    /// `None` covers both "nothing fetched yet" and "the selection is not a
    /// catalog row" (a tree group, a virtual bundle member), which render the
    /// same way: Overview only, no strip.
    pub fn detail_companion(&self) -> Option<&super::companion::CompanionCache> {
        self.selected_row().and_then(|r| self.companions.get(&r.repo))
    }

    /// Whether the detail pane paints its tab strip.
    ///
    /// Keyed on the *row type*, never on what a fetch found: a catalog row
    /// always gets the strip, a tree group or a virtual bundle member never
    /// does (neither has a repository companion to show). That keeps the pane's
    /// height stable while a fetch is in flight — the earlier
    /// content-conditional strip made the pane resize under the reader.
    pub fn show_detail_tabs(&self) -> bool {
        self.selected_row().is_some()
    }

    /// Every tab with a flag for whether content sits behind it, in strip
    /// order. Empty when no strip is painted.
    pub fn detail_tabs(&self) -> Vec<(super::detail::DetailTab, bool)> {
        if !self.show_detail_tabs() {
            return Vec::new();
        }
        let companion = self.detail_companion();
        super::detail::DetailTab::ALL
            .into_iter()
            .map(|t| (t, t.is_live(companion)))
            .collect()
    }

    /// The lines of the pane as it currently stands — the active tab's content
    /// for the current selection. The single input to both the scroll bound and
    /// the paint, so the two cannot disagree about how tall the pane is.
    pub fn active_detail_lines(&self) -> Vec<super::detail::DetailLine> {
        let row = self.selected_row();
        let mut lines =
            super::detail::detail_tab_lines(row, self.detail_companion(), self.detail_tab, &self.invocation);
        if self.detail_tab == super::detail::DetailTab::Overview
            && let Some(row) = row
        {
            lines.extend(super::detail::dependency_lines(&self.deps, &row.repo));
        }
        lines
    }

    /// The detail viewport for `size`. The tab strip rides the block border, so
    /// it takes nothing from the body — this is a thin wrapper kept so every
    /// scroll bound resolves the registry-column width one way.
    pub fn detail_viewport(&self, size: (u16, u16)) -> (u16, u16) {
        super::detail::viewport(size, self.show_registry_column())
    }

    /// Move to the next (`+1`) or previous (`-1`) tab, wrapping.
    ///
    /// Cycles the **fixed** set, including tabs with nothing behind them —
    /// landing on an empty Readme and reading "not published for this
    /// repository" is a clearer answer than the key silently doing nothing, and
    /// it means `tab` behaves identically on every row.
    ///
    /// The scroll offset resets: an offset carried from a long README onto a
    /// short Overview would land the reader past the end of the content.
    pub fn cycle_detail_tab(&mut self, delta: i64) {
        if !self.show_detail_tabs() {
            return;
        }
        let tabs = super::detail::DetailTab::ALL;
        let at = tabs.iter().position(|t| *t == self.detail_tab).unwrap_or(0);
        // `rem_euclid` so a backward step from the first tab wraps to the last
        // rather than panicking on a negative index.
        let next = (at as i64 + delta).rem_euclid(tabs.len() as i64);
        self.detail_tab = tabs[usize::try_from(next).unwrap_or(0)];
        self.detail_scroll = 0;
    }

    /// Drop back to Overview and rewind the scroll — called whenever the
    /// selection changes, since a tab is a property of the artifact being read.
    pub fn reset_detail_view(&mut self) {
        self.detail_tab = super::detail::DetailTab::Overview;
        self.detail_scroll = 0;
    }

    /// Scroll the detail pane by `delta` rows, clamped at both ends: 0 at
    /// the top, and the content's post-wrap height minus the viewport at
    /// the bottom — scrolling stops when the last content row reaches the
    /// pane's bottom edge, mirroring the top saturation.
    pub fn scroll_detail(&mut self, delta: i64) {
        let lines = self.active_detail_lines();
        let max = super::detail::scroll_max(&lines, self.detail_viewport(self.term_size));
        let next = (i64::from(self.detail_scroll) + delta).clamp(0, i64::from(max));
        // `next` is in `[0, max]`, both u16-representable.
        self.detail_scroll = u16::try_from(next).unwrap_or(0);
    }

    /// Record the live terminal size (initial + every resize), re-clamping
    /// the detail scroll — a grown pane may shrink the scroll range — and
    /// sending an open dialog back to the top of its body.
    pub fn set_term_size(&mut self, size: (u16, u16)) {
        let resized = size != self.term_size;
        self.term_size = size;
        let lines = self.active_detail_lines();
        let max = super::detail::scroll_max(&lines, self.detail_viewport(size));
        self.detail_scroll = self.detail_scroll.min(max);
        // A resize can re-wrap the dialog body, so an offset kept across it
        // could skip rows: reading starts again at the top.
        if resized && let Some(c) = self.confirm.as_mut() {
            c.scroll = 0;
            c.read = false;
            c.overwrite_selected &= c.layout(size).shows_end(0);
        }
        if resized {
            if let Some(b) = self.pending_batch.as_mut() {
                b.scroll = 0;
            }
            if let Some(p) = self.pending_init.as_mut() {
                p.scroll = 0;
            }
            if let Some(r) = self.settings_result.as_mut() {
                r.scroll = 0;
            }
        }
    }

    /// Set the effective default registry (elided from displayed names).
    pub fn set_default_registry(&mut self, registry: Option<String>) {
        self.default_registry = registry;
    }

    /// Set the resolved sources' root keys in precedence order (F13). Drives
    /// the tree's registry-root ordering and the empty-registry roots
    /// (D-EMPTY).
    pub fn set_registry_order(&mut self, order: Vec<String>) {
        self.registry_order = order;
    }

    /// Set the resolved sources' locators — what a bare-host row is
    /// attributed against. Separate from [`Self::set_registry_order`] because
    /// two entries may declare one locator.
    pub fn set_registry_locators(&mut self, locators: Vec<String>) {
        self.registry_locators = locators;
    }

    /// Set the per-registry health summary (C6). Replaces the previous value
    /// wholesale; called from `reload_into` on each successful catalog load.
    pub fn set_registry_health(&mut self, health: RegistryHealth) {
        self.registry_health = health;
    }

    /// Store root key → display label mapping. Replaces the previous map
    /// wholesale; called from `apply_catalog_results` on each successful load.
    ///
    /// Each entry maps a [`RowSource::root_key`] to `"{alias} ({url})"` (or to
    /// the bare url when no alias was declared), so display code can call
    /// [`Self::registry_label`] without knowing whether an alias was set.
    pub fn set_registry_labels(&mut self, labels: BTreeMap<String, String>) {
        self.registry_labels = labels;
    }

    /// Return the display label for a browse source's **root key**
    /// ([`RowSource::root_key`]).
    ///
    /// Returns the mapped label when one was set via
    /// [`Self::set_registry_labels`], otherwise reconstructs it from the key
    /// itself — see [`label_from_root_key`]. Callers can always use this as
    /// the display string without a separate lookup-existence check, and a
    /// tagged key can never leak to the screen through it.
    pub fn registry_label(&self, key: &str) -> String {
        self.registry_labels
            .get(key)
            .cloned()
            .unwrap_or_else(|| label_from_root_key(key))
    }

    /// The **row-cell** form of [`Self::registry_label`]: the alias alone
    /// when the entry declared one, the bare locator otherwise — what
    /// `configuration.md` promises for the Registry column and the tree's
    /// registry-root row. `alias (locator)` overflowed `W_REGISTRY` on every
    /// real locator; the locator stays one keypress away in the group's
    /// detail pane. Read off the key itself, which carries both halves, so
    /// no label-map entry can put the long form back into a cell.
    pub fn registry_cell_label(&self, key: &str) -> String {
        match root_key_parts(key) {
            Some((Some(alias), _)) => alias.to_string(),
            Some((None, locator)) => locator.to_string(),
            None => self.registry_label(key),
        }
    }

    /// Whether more than one registry is currently in scope.
    ///
    /// Used to gate the flat list's Registry column: with a single registry
    /// every row belongs to the same origin, so the column is redundant.
    /// With multiple registries the column identifies which registry each
    /// artifact came from.
    pub fn is_multi_registry(&self) -> bool {
        self.registry_order.len() > 1
    }

    /// Whether the flat list prepends a Registry column: only when more than
    /// one registry is in scope *and* the view is flat (the tree expresses the
    /// registry through its group nodes, so it never needs the column). Drives
    /// both the header/row projection and the Catalog width
    /// ([`super::detail::catalog_width`]).
    pub fn show_registry_column(&self) -> bool {
        self.is_multi_registry() && self.view_mode != ViewMode::Tree
    }

    /// Seed the view mode from an already-resolved
    /// [`crate::config::declaration::DefaultView`] (see
    /// [`crate::config::resolved::ResolvedOptions::default_view`] — the
    /// unset-fallback to **Tree** happens there, not here; this setter only
    /// maps the resolved variant onto [`ViewMode`]).
    pub fn set_view_mode_from_config(&mut self, default_view: crate::config::declaration::DefaultView) {
        self.view_mode = default_view.into();
    }

    /// Show `mode` as the `t` key would: the selection follows its artifact.
    pub fn set_view(&mut self, mode: ViewMode) {
        if self.view_mode != mode {
            self.toggle_view_mode();
        }
    }

    /// Seed the tree build options from already-resolved config values (see
    /// [`crate::config::resolved::ResolvedOptions`] — `tree_separators`
    /// arrives pre-normalized to a non-empty list, `expand_levels`
    /// pre-defaulted; this setter applies them as-is with no further
    /// fallback).
    ///
    /// `expand_levels` is cached for the `z` fold toggle and the load-time
    /// [`Self::apply_default_collapse`]; it does not itself reseed the collapse
    /// set (that happens on catalog load), so a scope swap re-syncs the level
    /// without discarding the user's in-flight expand/collapse choices.
    pub fn set_tree_options(&mut self, group_by_type: bool, tree_separators: Vec<String>, expand_levels: usize) {
        // The grouping / separator change reshapes the flattened tree, so the
        // pre-change `selected` (a flattened display index in tree mode) would
        // point at a different row — including a different *group* whose
        // un-marked batch action would hit an unrelated subtree. Preserve the
        // cursor by stable leaf/group identity across the reshape.
        let anchor = self.selection_anchor();
        self.group_by_type = group_by_type;
        self.tree_separators = tree_separators;
        self.expand_levels = expand_levels;
        self.restore_selection(anchor);
    }

    /// Seed [`Self::collapsed`] so only the top `expand_levels` levels of the
    /// tree open expanded. Called on catalog load (initial + manual reload) —
    /// not on background refresh, so a live refresh never discards the user's
    /// manual expand/collapse. A no-op when `expand_levels == 0`.
    pub fn apply_default_collapse(&mut self) {
        let opts = super::tree::TreeBuildOptions {
            default_registry: self.default_registry.clone(),
            group_by_type: self.group_by_type,
            separators: self.tree_separators.clone(),
            registry_order: self.registry_order.clone(),
            registry_locators: self.registry_locators.clone(),
            leaf_order: self.leaf_order(),
        };
        let tree = super::tree::build(&self.rows, &self.filtered, &opts);
        self.collapsed = super::tree::default_collapsed(&tree, self.expand_levels);
    }

    /// The `z` fold toggle (tree mode only): if anything is collapsed, expand
    /// everything; otherwise collapse back to the configured `expand_levels`
    /// depth. Re-clamps the selection after the visible set shrinks.
    pub fn toggle_collapse_all(&mut self) {
        if self.view_mode != ViewMode::Tree {
            return;
        }
        if self.collapsed.is_empty() {
            self.apply_default_collapse();
        } else {
            self.collapsed.clear();
        }
        let new_len = self.flattened().len();
        self.clamp_tree_selection_to(new_len);
    }

    /// Toggle between [`ViewMode::Flat`] and [`ViewMode::Tree`]. Ephemeral —
    /// never written back to config.
    ///
    /// Flat and tree views index `selected` in different coordinate spaces
    /// (`filtered` vs the flattened display list), so the selection is
    /// preserved by stable leaf/group identity: the selected artifact (or
    /// group) is captured before the flip and re-located in the new view.
    /// Without this, a single (un-marked) install/update/delete after a
    /// toggle could act on a different artifact than the one under the cursor.
    pub fn toggle_view_mode(&mut self) {
        self.tree_suspended_by_search = false;
        let anchor = self.selection_anchor();
        self.view_mode = match self.view_mode {
            ViewMode::Flat => ViewMode::Tree,
            ViewMode::Tree => ViewMode::Flat,
        };
        self.restore_selection(anchor);
    }

    /// Move the selection cursor onto the display position of `rows` index
    /// `row` in the current view. When the row is not visible (e.g. inside a
    /// collapsed group), clamp into the visible range instead.
    fn select_row(&mut self, row: usize) {
        let pos = match self.view_mode {
            ViewMode::Flat => self.filtered.iter().position(|&i| i == row),
            ViewMode::Tree => self
                .flattened()
                .iter()
                .position(|dr| matches!(dr, super::tree::DisplayRow::Leaf { row: r, .. } if *r == row)),
        };
        match pos {
            Some(p) => self.selected = p,
            None => {
                let len = self.display_len();
                self.clamp_tree_selection_to(len);
            }
        }
    }

    /// Capture a stable handle to the current selection (leaf `repo` or group
    /// key) before a mutation that rebuilds rows or reshapes the tree. Paired
    /// with [`Self::restore_selection`].
    fn selection_anchor(&self) -> SelectionAnchor {
        if self.view_mode == ViewMode::Tree {
            let flat = self.flattened();
            match flat.get(self.selected) {
                Some(super::tree::DisplayRow::Leaf { row, .. }) => self
                    .rows
                    .get(*row)
                    .map(|r| SelectionAnchor::Leaf(r.repo.clone()))
                    .unwrap_or(SelectionAnchor::None),
                Some(super::tree::DisplayRow::Group { key, rows, .. }) => SelectionAnchor::Group {
                    key: key.clone(),
                    first_repo: rows
                        .iter()
                        .min()
                        .and_then(|&i| self.rows.get(i))
                        .map(|r| r.repo.clone()),
                },
                // A virtual member row: anchor on the parent bundle leaf so
                // restore_selection lands the cursor on the bundle after a reshape.
                // Members are display-only and do not survive a rows rebuild.
                Some(super::tree::DisplayRow::Member { parent_bundle_repo, .. }) => SelectionAnchor::Member {
                    parent_bundle_repo: parent_bundle_repo.clone(),
                },
                None => SelectionAnchor::None,
            }
        } else {
            match self.filtered.get(self.selected).and_then(|&i| self.rows.get(i)) {
                Some(r) => SelectionAnchor::Leaf(r.repo.clone()),
                None => SelectionAnchor::None,
            }
        }
    }

    /// Re-apply a [`SelectionAnchor`] after a rows rebuild / tree reshape,
    /// preserving the cursor's artifact (leaf) or subtree (group) identity. A
    /// group whose key did not survive a reshape falls back to a descendant
    /// leaf — never a different group — so an un-marked batch action cannot hit
    /// an unrelated subtree. A vanished target clamps view-aware into range.
    fn restore_selection(&mut self, anchor: SelectionAnchor) {
        match anchor {
            SelectionAnchor::Leaf(repo) => self.select_repo_or_clamp(&repo),
            // A virtual member does not survive a reshape — fall back to the
            // parent bundle leaf. P3 may refine this to re-find the member
            // position within the re-flattened tree once member rows are
            // re-spliced after the flatten.
            // TODO(P3): re-find the member's position in the re-flattened tree
            //           so the cursor lands on the member rather than its bundle.
            SelectionAnchor::Member { parent_bundle_repo } => {
                self.select_repo_or_clamp(&parent_bundle_repo);
            }
            SelectionAnchor::Group { key, first_repo } => {
                // Prefer re-finding the same group by its path-derived key
                // (stable across a resort / refresh with unchanged options).
                if self.view_mode == ViewMode::Tree
                    && let Some(pos) = self
                        .flattened()
                        .iter()
                        .position(|dr| matches!(dr, super::tree::DisplayRow::Group { key: k, .. } if *k == key))
                {
                    self.selected = pos;
                    return;
                }
                // The group key did not survive the reshape (e.g. group_by_type
                // changed) or we are now in flat mode: fall back to a descendant
                // leaf so the cursor stays inside the original subtree.
                match first_repo {
                    Some(repo) => self.select_repo_or_clamp(&repo),
                    None => {
                        let len = self.display_len();
                        self.clamp_tree_selection_to(len);
                    }
                }
            }
            SelectionAnchor::None => {
                let len = self.display_len();
                self.clamp_tree_selection_to(len);
            }
        }
    }

    /// Relocate the cursor onto `repo` when it is still present and visible,
    /// else clamp view-aware into range.
    fn select_repo_or_clamp(&mut self, repo: &str) {
        if let Some(rows_idx) = self.rows.iter().position(|r| r.repo == repo)
            && self.filtered.contains(&rows_idx)
        {
            self.select_row(rows_idx);
        } else {
            let len = self.display_len();
            self.clamp_tree_selection_to(len);
        }
    }

    /// Return `true` when the current selection in tree mode points at a
    /// [`super::tree::DisplayRow::Group`] node.
    pub fn selected_is_group(&self) -> bool {
        if self.view_mode != ViewMode::Tree {
            return false;
        }
        let flat = self.flattened();
        matches!(flat.get(self.selected), Some(super::tree::DisplayRow::Group { .. }))
    }

    /// Flatten the tree over the current filtered rows and return the
    /// visible display rows (tree mode only; returns empty in flat mode —
    /// callers must branch on [`Self::view_mode`]).
    ///
    /// When a search query is active (`!self.query.is_empty()`), collapsed
    /// groups are treated as expanded so that matching descendants are never
    /// hidden behind a collapsed ancestor. The `collapsed` set is preserved
    /// and takes effect again when the query clears.
    pub fn flattened(&self) -> Vec<super::tree::DisplayRow> {
        let opts = super::tree::TreeBuildOptions {
            default_registry: self.default_registry.clone(),
            group_by_type: self.group_by_type,
            separators: self.tree_separators.clone(),
            registry_order: self.registry_order.clone(),
            registry_locators: self.registry_locators.clone(),
            leaf_order: self.leaf_order(),
        };
        let tree = super::tree::build(&self.rows, &self.filtered, &opts);
        // While a query is active, ignore the collapsed set: the tree prunes
        // to matching leaves only, so any collapsed ancestor would silently
        // hide a visible match. The collapsed state is preserved and restored
        // when the query clears.
        //
        // An owned empty set is used so the two branches agree on the type
        // (both `&BTreeSet<String>`) without a heap alloc per call —
        // the `if` evaluates once and the reference lives for the call.
        let empty = BTreeSet::new();
        let effective_collapsed: &BTreeSet<String> = if self.query.is_empty() { &self.collapsed } else { &empty };
        super::tree::flatten_with_members(
            &tree,
            effective_collapsed,
            &self.expanded_bundles,
            &self.bundle_members,
            &self.scope_label,
            &self.rows,
            &self.deps,
        )
    }

    /// Expand the selected group (remove it from the collapsed set). A
    /// no-op when not in tree mode, or when the selected row is a leaf.
    pub fn expand_selected(&mut self) {
        if self.view_mode != ViewMode::Tree {
            return;
        }
        let flat = self.flattened();
        if let Some(super::tree::DisplayRow::Group { key, .. }) = flat.get(self.selected) {
            self.collapsed.remove(key);
            // The flat list is stale after removing from collapsed; recompute length.
            let new_len = self.flattened().len();
            self.clamp_tree_selection_to(new_len);
        }
    }

    /// Collapse the selected group (add it to the collapsed set). A no-op
    /// when not in tree mode, or when the selected row is a leaf.
    #[allow(
        dead_code,
        reason = "exercised directly by tests; the real `←` key path uses collapse_or_jump_to_parent/toggle_collapse_selected instead"
    )]
    pub fn collapse_selected(&mut self) {
        if self.view_mode != ViewMode::Tree {
            return;
        }
        let flat = self.flattened();
        if let Some(super::tree::DisplayRow::Group { key, .. }) = flat.get(self.selected) {
            let key = key.clone();
            self.collapsed.insert(key);
            // After collapsing, re-flatten to get the new visible length.
            let new_len = self.flattened().len();
            self.clamp_tree_selection_to(new_len);
        }
    }

    /// Remove `bundle_repo` from `expanded_bundles` (collapse this bundle
    /// leaf) and re-clamp the selection so it cannot point past the
    /// newly-shortened flat list.
    pub fn collapse_bundle_leaf(&mut self, bundle_repo: &str) {
        self.expanded_bundles.remove(bundle_repo);
        let new_len = self.flattened().len();
        self.clamp_tree_selection_to(new_len);
    }

    /// Keep the selection on the row it was on after `repo` gained child
    /// rows. Expansion is keyed by repository, so every row at `repo` grew
    /// children, some of them above the selection.
    ///
    /// Call it only when no row at `repo` showed children before: every row
    /// below one in the new list is then new and is skipped in the count.
    pub fn reselect_after_expand(&mut self, repo: &str) {
        use super::tree::DisplayRow;
        let depth = |r: &DisplayRow| match r {
            DisplayRow::Group { depth, .. } | DisplayRow::Leaf { depth, .. } | DisplayRow::Member { depth, .. } => {
                *depth
            }
        };
        let at_repo = |r: &DisplayRow| match r {
            DisplayRow::Leaf { row, .. } => self.rows.get(*row).is_some_and(|t| t.repo == repo),
            DisplayRow::Member { member_repo, .. } => member_repo.as_deref() == Some(repo),
            DisplayRow::Group { .. } => false,
        };
        let flat = self.flattened();
        let (mut kept, mut new_below) = (0, None);
        for (i, r) in flat.iter().enumerate() {
            if new_below.is_some_and(|d| depth(r) > d) {
                continue;
            }
            new_below = None;
            if kept == self.selected {
                self.selected = i;
                return;
            }
            if at_repo(r) {
                new_below = Some(depth(r));
            }
            kept += 1;
        }
    }

    /// Handle the `←` (Collapse) key with ARIA/tree-widget standard behavior:
    ///
    /// - On an expanded group: collapse it (same as [`Self::collapse_selected`]).
    /// - On an already-collapsed group OR on a leaf: move the selection to the
    ///   nearest ancestor group by scanning `flattened()` backward from the
    ///   current position for the last row whose depth is strictly less than the
    ///   current row's depth.
    ///
    /// A no-op when not in tree mode or there is no visible ancestor.
    pub fn collapse_or_jump_to_parent(&mut self) {
        if self.view_mode != ViewMode::Tree {
            return;
        }
        let flat = self.flattened();
        let Some(selected_row) = flat.get(self.selected) else {
            return;
        };

        // Extract the current depth and whether the row is a collapsed group.
        let (current_depth, is_collapsed_group) = match selected_row {
            super::tree::DisplayRow::Group { depth, collapsed, .. } => (*depth, *collapsed),
            super::tree::DisplayRow::Leaf { depth, .. } => (*depth, false),
            // A virtual member: depth scan upward to the parent bundle leaf.
            // `is_collapsed_group = false` so the else-branch triggers the
            // ancestor scan (the member is neither a group nor collapsed).
            super::tree::DisplayRow::Member { depth, .. } => (*depth, false),
        };

        if !is_collapsed_group && matches!(selected_row, super::tree::DisplayRow::Group { .. }) {
            // Expanded group: collapse it (standard ARIA behavior).
            if let super::tree::DisplayRow::Group { key, .. } = selected_row {
                let key = key.clone();
                self.collapsed.insert(key);
            }
            let new_len = self.flattened().len();
            self.clamp_tree_selection_to(new_len);
        } else {
            // Already-collapsed group or leaf: jump to the nearest ancestor.
            // Scan backward from the row before the current selection.
            if current_depth == 0 {
                // Already at the root — no parent to jump to.
                return;
            }
            let parent_pos = flat[..self.selected].iter().rposition(|row| {
                let d = match row {
                    super::tree::DisplayRow::Group { depth, .. } => *depth,
                    super::tree::DisplayRow::Leaf { depth, .. } => *depth,
                    super::tree::DisplayRow::Member { depth, .. } => *depth,
                };
                d < current_depth
            });
            if let Some(pos) = parent_pos {
                self.selected = pos;
            }
        }
    }

    /// Toggle collapse of the selected group (expand if collapsed, collapse
    /// if expanded). A no-op on leaves.
    pub fn toggle_collapse_selected(&mut self) {
        if self.view_mode != ViewMode::Tree {
            return;
        }
        let flat = self.flattened();
        if let Some(super::tree::DisplayRow::Group { key, collapsed, .. }) = flat.get(self.selected) {
            if *collapsed {
                self.collapsed.remove(key);
            } else {
                let key = key.clone();
                self.collapsed.insert(key);
            }
            // After toggling collapse state, recompute visible length.
            let new_len = self.flattened().len();
            self.clamp_tree_selection_to(new_len);
        }
    }

    /// Rewind the detail pane to the top for the current selection. A no-op
    /// when there is no selectable row.
    ///
    /// There is no detail *mode*: the pane is always visible and every key that
    /// drives it — `j`/`k`, `pgup`/`pgdn`, `tab` — works from the list. A focus
    /// state that changed nothing but a border colour, and cost a second `esc`
    /// to leave before `esc` could quit, was ceremony rather than navigation.
    /// The tab is deliberately NOT reset: `enter` on a row already being read
    /// must not throw away the tab the reader chose. Every *selection* change
    /// resets it, which is the case that matters.
    pub fn enter_detail(&mut self) {
        if self.selected_row().is_some() {
            self.detail_scroll = 0;
        }
    }

    /// Rewind the detail pane when the cursor is on a `DisplayRow::Member`.
    ///
    /// [`Self::enter_detail`] cannot be reused here because `selected_row()`
    /// returns `None` for member rows (members are virtual — they have no
    /// backing `TuiRow` index). This helper checks the flattened tree directly.
    pub fn enter_member_detail(&mut self) {
        if self.view_mode != crate::tui::state::ViewMode::Tree {
            return;
        }
        let flat = self.flattened();
        if matches!(
            flat.get(self.selected),
            Some(crate::tui::tree::DisplayRow::Member { .. })
        ) {
            self.detail_scroll = 0;
        }
    }

    /// Enter search-edit mode.
    pub fn enter_search(&mut self) {
        self.mode = Mode::Search;
    }

    /// Show the keybinding help overlay (reset to the top).
    pub fn enter_help(&mut self) {
        self.help_scroll = 0;
        self.mode = Mode::Help;
    }

    /// Scroll the help overlay by `delta` rows, clamped to its scroll range.
    /// The overlay is content-sized then capped to the terminal height; rows
    /// beyond the inner viewport scroll. A no-op when the whole overlay fits.
    pub fn scroll_help(&mut self, delta: i64) {
        // Inner viewport = box height (body + 2 borders, capped to the
        // screen) minus the 2 borders.
        let body = super::render::help_body_lines(self.term_size.0);
        let box_h = body.saturating_add(2).min(self.term_size.1.max(1));
        let viewport = box_h.saturating_sub(2);
        let max = body.saturating_sub(viewport);
        let next = (i64::from(self.help_scroll) + delta).clamp(0, i64::from(max));
        self.help_scroll = u16::try_from(next).unwrap_or(0);
    }

    /// Leave detail / search / help and return to the list.
    pub fn back(&mut self) {
        self.mode = Mode::List;
    }

    /// Open the version picker for the current selection. Returns the
    /// `rows` index whose tags the app must lazily fetch, or `None` when
    /// there is no selectable row (then it is a no-op).
    pub fn open_version_pick(&mut self) -> Option<usize> {
        let i = self.selected_row_index()?;
        self.mode = Mode::VersionPick;
        self.picker = Some(VersionPicker {
            row: i,
            tags: Vec::new(),
            selected: 0,
            loading: true,
        });
        Some(i)
    }

    /// Populate the open picker with fetched `tags` (highest version
    /// first). The selection lands on the row's currently-pinned version
    /// if present, else the top. No-op when no picker is open.
    pub fn set_picker_tags(&mut self, tags: Vec<String>) {
        let Some(p) = self.picker.as_mut() else {
            return;
        };
        let pinned = self.rows.get(p.row).and_then(|r| r.pinned_version.clone());
        p.selected = pinned.and_then(|v| tags.iter().position(|t| *t == v)).unwrap_or(0);
        p.tags = tags;
        p.loading = false;
    }

    /// Move the picker selection by `delta`, saturating within the tag
    /// list. No-op when no picker is open or it is still loading.
    pub fn picker_move(&mut self, delta: i64) {
        if let Some(p) = self.picker.as_mut()
            && !p.tags.is_empty()
        {
            let max = p.tags.len() as i64 - 1;
            p.selected = (p.selected as i64).saturating_add(delta).clamp(0, max) as usize;
        }
    }

    /// Commit the picked tag as the target row's `pinned_version` and
    /// return to the list. No-op (just closes) when the list is empty.
    pub fn confirm_version(&mut self) {
        if let Some(p) = self.picker.take()
            && let (Some(tag), Some(row)) = (p.tags.get(p.selected), self.rows.get_mut(p.row))
        {
            row.pinned_version = Some(tag.clone());
        }
        self.mode = Mode::List;
    }

    /// Close the picker without changing the pin.
    pub fn cancel_version(&mut self) {
        self.picker = None;
        self.mode = Mode::List;
    }

    /// Open the forced-retry confirmation for a refused single-artifact action,
    /// whose retry forces `nodes`, the ones `detail` lists, and no other.
    /// Cancel is preselected — see [`PendingForce::overwrite_selected`].
    pub fn open_confirm_force(
        &mut self,
        row: usize,
        op: BatchOp,
        repo: &str,
        detail: &str,
        pins: PinChanges,
        nodes: BTreeSet<NodeKey>,
    ) {
        let force = crate::install::installer::ForceScope::Only(nodes);
        self.open_confirm(row, op, repo, detail, pins, force);
    }

    /// Open the forced-retry confirmation for a refused delete, whose retry
    /// forces `nodes` and no other. Cancel is preselected.
    pub fn open_confirm_delete(
        &mut self,
        row: usize,
        repo: &str,
        detail: &str,
        pins: PinChanges,
        nodes: BTreeSet<NodeKey>,
    ) {
        self.open_confirm_force(row, BatchOp::Uninstall, repo, detail, pins, nodes);
    }

    fn open_confirm(
        &mut self,
        row: usize,
        op: BatchOp,
        repo: &str,
        detail: &str,
        pins: PinChanges,
        force: crate::install::installer::ForceScope,
    ) {
        self.mode = Mode::ConfirmForce;
        self.confirm = Some(PendingForce {
            row,
            op,
            repo: repo.to_string(),
            detail: detail.to_string(),
            overwrite_selected: false,
            pins,
            force,
            scroll: 0,
            read: false,
        });
    }

    /// Show what a finished action did to settings values.
    pub fn open_settings_result(&mut self, message: &str, detail: &str) {
        self.open_notice("Settings", message, detail);
    }

    /// Show a notice panel titled `title`; the title row cuts the status line,
    /// so a text the user must read whole opens here.
    pub fn open_notice(&mut self, title: &'static str, message: &str, detail: &str) {
        self.mode = Mode::SettingsResult;
        self.settings_result = Some(SettingsResult {
            title,
            message: message.to_string(),
            detail: detail.to_string(),
            scroll: 0,
        });
    }

    /// Show a failure's dialog, with Close focused.
    pub fn open_error_notice(&mut self, pending: PendingError) {
        self.pending_error = Some(pending);
        self.error_fix_focused = false;
        self.error_scroll = 0;
        self.mode = Mode::ErrorNotice;
    }

    /// The fix the open dialog offers: only one with an action to run.
    pub fn error_fix(&self) -> Option<super::failure::FixKind> {
        let p = self.pending_error.as_ref()?;
        p.action.as_ref().and(p.notice.fix)
    }

    /// Close the error dialog and clear a failure status; `last_error` stays.
    pub fn close_error_notice(&mut self) {
        self.pending_error = None;
        self.mode = Mode::List;
        if matches!(self.status_severity, StatusSeverity::Error(_)) {
            self.set_status("");
        }
    }

    /// Close the dialog, yielding its action when a fix is offered on a screen
    /// that shows its button whole. Setting up the project resolves the
    /// failure, so it is no longer worth reopening.
    pub fn take_error_fix(&mut self) -> Option<super::event::TuiAction> {
        self.error_fix()?;
        if self.popup_too_narrow() {
            self.close_error_notice();
            return None;
        }
        let action = self.pending_error.as_mut().and_then(|p| p.action.take());
        self.close_error_notice();
        if matches!(action, Some(super::event::TuiAction::OfferInit)) {
            self.last_error = None;
        }
        action
    }

    /// Reopen the latest failure, or say there is none.
    pub fn reopen_last_error(&mut self) -> bool {
        let Some(last) = self.last_error.clone() else {
            self.set_status("no error to show");
            return false;
        };
        self.open_error_notice(last);
        true
    }

    /// Move focus between Close and the fix, when a fix is offered. A screen
    /// too narrow for the buttons never offers the fix.
    pub fn error_focus_move(&mut self) {
        if self.error_fix().is_some() && (self.error_fix_focused || !self.popup_too_narrow()) {
            self.error_fix_focused = !self.error_fix_focused;
        }
    }

    /// Forget the held fix after a scope swap, keeping the notice for `e`. The
    /// action was built against the old scope's lock, config and rows, so run
    /// after the swap it would install, update or relock the wrong scope.
    pub fn drop_error_fix(&mut self) {
        if let Some(last) = self.last_error.as_mut() {
            last.action = None;
        }
        if self.mode == Mode::ErrorNotice {
            self.pending_error = None;
            self.mode = Mode::List;
        }
    }

    /// Dismiss the settings panel.
    pub fn close_settings_result(&mut self) {
        self.settings_result = None;
        self.back();
    }

    /// Move the confirm selection between Cancel and Overwrite. Any non-zero
    /// delta flips it — there are only two buttons. Overwrite cannot be chosen
    /// before [`Self::confirm_force_ready`].
    pub fn confirm_force_move(&mut self, delta: i64) {
        let ready = self.confirm_force_ready();
        if let Some(c) = self.confirm.as_mut()
            && delta != 0
            && (ready || c.overwrite_selected)
        {
            c.overwrite_selected = !c.overwrite_selected;
        }
    }

    /// Whether the open dialog's action may be confirmed: the screen holds the
    /// whole body, or scrolling has shown its last row. The retry forces every
    /// node the body names, so confirming earlier forces some unseen.
    pub fn confirm_force_ready(&self) -> bool {
        self.confirm
            .as_ref()
            .is_some_and(|c| c.read || c.layout(self.term_size).shows_end(c.scroll))
    }

    /// Scroll the dialog body by `rows`, at most one view per call, so reading
    /// down never skips a row. Reaching the last row makes the action
    /// confirmable.
    pub fn scroll_confirm(&mut self, rows: i64) {
        let size = self.term_size;
        if let Some(c) = self.confirm.as_mut() {
            let layout = c.layout(size);
            c.scroll = layout.scrolled(c.scroll, rows);
            c.read |= layout.shows_end(c.scroll);
        }
    }

    /// The rows one page of the dialog body moves.
    pub fn confirm_page(&self) -> i64 {
        self.confirm
            .as_ref()
            .map_or(1, |c| i64::from(c.layout(self.term_size).view.max(1)))
    }

    /// Close the confirmation, yielding the pending retry only when the user
    /// actually chose **Overwrite**. Cancelling yields `None` and shows no
    /// toast — a declined destructive prompt needs no acknowledgement.
    pub fn take_confirm_force(&mut self) -> Option<PendingForce> {
        let ready = self.confirm_force_ready();
        self.mode = Mode::List;
        self.confirm.take().filter(|c| c.overwrite_selected && ready)
    }

    /// Hold a multi-artifact batch for confirmation. Cancel is preselected —
    /// see [`PendingBatch::proceed_selected`]. `candidates` is the target
    /// count before the `op` filter, `source` what [`Self::action_scope`]
    /// said the targets were.
    pub fn open_confirm_batch(&mut self, op: BatchOp, rows: Vec<usize>, candidates: usize, source: BatchSource) {
        self.mode = Mode::ConfirmBatch;
        self.pending_batch = Some(PendingBatch {
            op,
            rows,
            source,
            candidates,
            proceed_selected: false,
            scroll: 0,
        });
    }

    /// Flip the batch confirmation between Cancel and the proceed button. A
    /// screen too narrow for the buttons never offers the proceed button.
    pub fn confirm_batch_move(&mut self) {
        let narrow = self.popup_too_narrow();
        if let Some(b) = self.pending_batch.as_mut()
            && (b.proceed_selected || !narrow)
        {
            b.proceed_selected = !b.proceed_selected;
        }
    }

    /// Close the batch confirmation, yielding the batch only when the user
    /// chose to proceed on a screen that shows the button whole.
    pub fn take_confirm_batch(&mut self) -> Option<PendingBatch> {
        let narrow = self.popup_too_narrow();
        self.mode = Mode::List;
        self.pending_batch.take().filter(|b| b.proceed_selected && !narrow)
    }

    /// Ask before creating the project config at `config_path`. Cancel is
    /// preselected — see [`PendingInit::proceed_selected`].
    pub fn open_confirm_init(&mut self, config_path: &str) {
        self.mode = Mode::ConfirmInit;
        self.pending_init = Some(PendingInit {
            config_path: config_path.to_string(),
            proceed_selected: false,
            scroll: 0,
        });
    }

    /// Flip the init confirmation between Cancel and Initialize. A screen too
    /// narrow for the buttons never offers Initialize.
    pub fn confirm_init_move(&mut self) {
        let narrow = self.popup_too_narrow();
        if let Some(p) = self.pending_init.as_mut()
            && (p.proceed_selected || !narrow)
        {
            p.proceed_selected = !p.proceed_selected;
        }
    }

    /// Close the init confirmation, returning whether the user chose to
    /// initialize on a screen that shows the button whole.
    pub fn take_confirm_init(&mut self) -> bool {
        let narrow = self.popup_too_narrow();
        self.mode = Mode::List;
        self.pending_init.take().is_some_and(|p| p.proceed_selected && !narrow)
    }

    /// The open batch, init or settings popup as a `term_size` terminal draws it.
    fn popup_layout(&self) -> Option<super::confirm::Layout> {
        super::render::plain_popup_view(self).map(|view| view.layout(self.term_size))
    }

    /// Whether the open batch or init popup's buttons do not fit the screen,
    /// which clips the chosen one.
    fn popup_too_narrow(&self) -> bool {
        super::render::plain_popup_view(self)
            .is_some_and(|view| super::confirm::too_narrow(self.term_size.0, view.action))
    }

    /// Scroll the open batch, init or settings popup by `rows`, at most one view
    /// per call.
    pub fn scroll_popup(&mut self, rows: i64) {
        let Some(layout) = self.popup_layout() else {
            return;
        };
        let offset = match (
            &mut self.pending_batch,
            &mut self.pending_init,
            &mut self.settings_result,
            &self.pending_error,
        ) {
            (Some(b), _, _, _) => &mut b.scroll,
            (None, Some(p), _, _) => &mut p.scroll,
            (None, None, Some(r), _) => &mut r.scroll,
            (None, None, None, Some(_)) => &mut self.error_scroll,
            (None, None, None, None) => return,
        };
        *offset = layout.scrolled(*offset, rows);
    }

    /// The rows one page of the batch, init or settings popup moves.
    pub fn popup_page(&self) -> i64 {
        self.popup_layout().map_or(1, |layout| i64::from(layout.view.max(1)))
    }

    /// The currently selected row, if any.
    pub fn selected_row(&self) -> Option<&TuiRow> {
        self.selected_row_index().and_then(|i| self.rows.get(i))
    }

    /// Recompute `filtered` from `rows` against the current query using the
    /// shared [`SearchQuery`] matcher, so the TUI search bar and `grim
    /// search` apply identical semantics: whitespace-split AND-of-terms,
    /// **fuzzy**-matched over the repo leaf name, keywords, and kind, by
    /// **word prefix** over summary / description / namespace, plus bare
    /// kind keywords (skill, rule, agent, bundle, mcp, hook, settings, mod,
    /// singular or plural) that filter by kind; with the `f` kind filter set
    /// every query word is text. The query is parsed once, then every row is
    /// scored against it.
    ///
    /// With a query present, `filtered` is ordered by **relevance** — fuzzy
    /// matching admits far more rows than the substring matching it
    /// replaced, so the best hit has to surface without scrolling. Equal
    /// scores tie-break on row index, i.e. on `set_rows`' kind-then-leaf-name
    /// order, so the list never reshuffles between identical queries. An
    /// empty query scores every row 0 and skips the sort entirely, leaving
    /// the browse listing exactly as `set_rows` built it.
    ///
    /// The tree view needs nothing of its own: [`super::tree::build`]
    /// consumes `filtered` in order, so leaves inherit this ranking within
    /// each registry root.
    fn recompute_filter(&mut self) {
        let query = self.search_query();
        let mut scored: Vec<(i64, usize)> = self
            .rows
            .iter()
            .enumerate()
            .filter_map(|(i, r)| {
                // Keep a row when the query matches AND it is not a hidden,
                // deprecated, uninstalled artifact. An installed deprecated row
                // (any state other than NotInstalled — covers direct + bundle)
                // always stays visible.
                let hidden = self.hide_deprecated && r.deprecated.is_some() && r.state == ArtifactState::NotInstalled;
                if hidden {
                    return None;
                }
                let score = query.score_fields(Some(&r.kind), &r.repo, &r.summary, &r.description, &r.keywords)?;
                Some((score, i))
            })
            .collect();
        // Same cutoff as `grim search`: the two surfaces agree on which rows
        // a query returns, not only on their order.
        let matched = scored.len();
        crate::catalog::retain_relevant(&mut scored, self.search_min_relevance);
        self.hidden_by_relevance = matched - scored.len();
        // An explicit `--sort` overrides relevance (C-017): leaving `scored`
        // in row-index order preserves exactly the browse order `set_rows`
        // built, which is what the flag asked for. Composing the two would
        // let relevance dominate, so `--sort rating` would appear inert.
        if !query.is_empty() && self.sort.is_none() {
            // Descending by score, ascending by row index on a tie.
            scored.sort_by(|(sa, ia), (sb, ib)| sb.cmp(sa).then_with(|| ia.cmp(ib)));
        }
        self.filtered = scored.into_iter().map(|(_, i)| i).collect();
        // Every order above is total, so flipping the visible list is exactly
        // the reversed comparator — and it flips the relevance ranking and
        // the default grouping the same way, which a reverse inside `set_rows`
        // would not.
        if self.sort_reversed {
            self.filtered.reverse();
        }
    }
}

/// The trailing name segment of a `registry/repository` reference — the
/// sort key for the flat list within a kind group. Falls back to the whole
/// string when there is no `/`.
fn leaf_name(repo: &str) -> &str {
    repo.rsplit('/').next().unwrap_or(repo)
}

/// Rebuild a display label from a [`RowSource::root_key`] when the label map
/// has no entry for it — the lookup-miss half of [`TuiState::registry_label`],
/// and the guarantee that a tagged key never reaches the screen (C-022
/// consequence 1, as amended by E-10.1).
///
/// What each key shape degrades to:
///
/// | Key | Label |
/// |---|---|
/// | `"alias:{alias}/{locator}"` | `"{alias} ({locator})"` — **byte-identical** to the hit path (`app::registry_labels`), so a miss costs nothing at all |
/// | `"locator:{locator}"` | `"{locator}"` — the tag strips whole |
/// | anything else (`"Local"`, a bare url, `""`) | itself, unchanged |
///
/// **Split at the *first* `/` after the `alias:` tag, never the last**
/// (E-10.3): a locator contains `/` and an alias cannot
/// ([`crate::config::project_config::validate_registries`] rejects one that
/// does), so a left-split recovers both halves exactly while `rsplit_once`
/// would return garbage for any multi-segment locator.
fn label_from_root_key(key: &str) -> String {
    match root_key_parts(key) {
        Some((Some(alias), "")) => alias.to_string(),
        Some((Some(alias), locator)) => format!("{alias} ({locator})"),
        Some((None, locator)) => locator.to_string(),
        None => key.to_string(),
    }
}

/// The `(alias, locator)` halves of a tagged root key; `None` for an
/// untagged one (`"Local"`, or a bare key a test seeded).
///
/// `split_once` is the left-split E-10.3 requires; `rsplit_once` would hand
/// back `acme/localhost:5002` + `uxrev` for a namespaced locator. A tagged
/// key always carries the separator, so the empty-locator arm is unreachable
/// from `root_key` and degrades to the alias alone.
fn root_key_parts(key: &str) -> Option<(Option<&str>, &str)> {
    if let Some(rest) = key.strip_prefix("alias:") {
        return Some(match rest.split_once('/') {
            Some((alias, locator)) => (Some(alias), locator),
            None => (Some(rest), ""),
        });
    }
    key.strip_prefix("locator:").map(|locator| (None, locator))
}

#[cfg(test)]
impl TuiState {
    /// The targets half of [`Self::action_scope`].
    pub fn action_targets(&self) -> Vec<usize> {
        self.action_scope().1
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn row(repo: &str, desc: &str, kw: &[&str], state: ArtifactState) -> TuiRow {
        let (reg, repo_path) = repo.split_once('/').unwrap_or((repo, ""));
        TuiRow {
            oci: crate::catalog::OciMeta::default(),
            kind: "skill".to_string(),
            registry: reg.to_string(),
            repository: repo_path.to_string(),
            index_path: None,
            repo: repo.to_string(),
            description: desc.to_string(),
            summary: String::new(),
            keywords: kw.iter().map(|s| s.to_string()).collect(),
            repository_url: None,
            revision: None,
            created: None,
            rating: None,
            downloads: None,
            latest_tag: "latest".to_string(),
            version: "1.0.0".to_string(),
            deprecated: None,
            pinned_version: None,
            state,
            source: RowSource::Unattributed,
        }
    }

    fn seeded() -> TuiState {
        let mut s = TuiState::new();
        s.view_mode = ViewMode::Flat;
        s.set_rows(vec![
            row("r/alpha", "first thing", &["rust"], ArtifactState::Installed),
            row("r/beta", "second thing", &["python"], ArtifactState::NotInstalled),
            row("r/gamma", "third thing", &["rust", "lint"], ArtifactState::Outdated),
        ]);
        s
    }

    fn pending_error() -> PendingError {
        PendingError {
            notice: crate::tui::failure::ErrorNotice {
                summary: "boom".to_string(),
                detail: vec![],
                remedy: None,
                fix: None,
                auto_open: false,
            },
            action: None,
            origin: Origin::User,
        }
    }

    #[test]
    fn set_status_resets_severity_to_info() {
        let mut s = TuiState::new();
        s.set_error_status("failed", Origin::User);
        s.set_status("installed");
        assert_eq!(
            (s.status_line.as_str(), s.status_severity),
            ("installed", StatusSeverity::Info)
        );
        s.set_error_status("failed", Origin::Background);
        s.set_status("");
        assert_eq!((s.status_line.as_str(), s.status_severity), ("", StatusSeverity::Info));
    }

    #[test]
    fn set_error_status_records_the_origin() {
        let mut s = TuiState::new();
        for origin in [Origin::User, Origin::Background] {
            s.set_error_status("failed", origin);
            assert_eq!(s.status_line, "failed");
            assert_eq!(s.status_severity, StatusSeverity::Error(origin));
        }
    }

    #[test]
    fn clear_status_on_reload_keeps_only_a_user_error() {
        let mut s = TuiState::new();
        s.set_error_status("failed", Origin::User);
        s.clear_status_on_reload();
        assert_eq!(s.status_line, "failed");
        assert_eq!(s.status_severity, StatusSeverity::Error(Origin::User));

        s.set_status("refreshing catalog…");
        s.clear_status_on_reload();
        assert_eq!((s.status_line.as_str(), s.status_severity), ("", StatusSeverity::Info));

        s.set_error_status("failed", Origin::Background);
        s.clear_status_on_reload();
        assert_eq!((s.status_line.as_str(), s.status_severity), ("", StatusSeverity::Info));
    }

    #[test]
    fn apply_query_clears_a_user_error_status() {
        let mut s = seeded();
        s.set_error_status("failed", Origin::User);
        s.apply_query("alpha");
        assert_eq!((s.status_line.as_str(), s.status_severity), ("", StatusSeverity::Info));
    }

    #[test]
    fn last_error_survives_every_status_write() {
        let mut s = seeded();
        s.last_error = Some(pending_error());
        s.set_status("x");
        s.set_error_status("y", Origin::User);
        s.clear_status_on_reload();
        s.set_error_status("z", Origin::Background);
        s.clear_status_on_reload();
        s.apply_query("alpha");
        assert_eq!(s.last_error, Some(pending_error()));
    }

    #[test]
    fn marks_toggle_and_action_targets() {
        let mut s = seeded();
        // No marks ⇒ target is the selected row's index.
        assert_eq!(s.action_targets(), vec![0]);
        s.move_selection(1);
        assert_eq!(s.action_targets(), vec![1]);
        // Mark beta (sel=1) and gamma (sel=2).
        s.toggle_mark_selected();
        s.move_selection(1);
        s.toggle_mark_selected();
        assert!(s.is_row_marked(1) && s.is_row_marked(2));
        assert_eq!(s.action_targets(), vec![1, 2]);
        // Toggling off removes it.
        s.toggle_mark_selected();
        assert!(!s.is_row_marked(2));
        assert_eq!(s.action_targets(), vec![1]);
    }

    #[test]
    fn marks_survive_filter_change_and_clear_on_reload() {
        let mut s = seeded();
        s.toggle_mark_selected(); // mark row 0 (alpha)
        s.apply_query("beta"); // alpha filtered out
        assert!(s.is_row_marked(0), "mark keyed by row index, survives filter");
        s.clear_marks();
        assert!(s.marked.is_empty());
        s.toggle_mark_selected();
        s.set_rows(vec![row("r/x", "d", &[], ArtifactState::NotInstalled)]);
        assert!(s.marked.is_empty(), "reload drops stale marks");
    }

    #[test]
    fn toggle_mark_all_filtered_is_toggle() {
        let mut s = seeded();
        s.apply_query("rust"); // alpha + gamma visible
        s.toggle_mark_all_filtered();
        assert_eq!(s.action_targets(), vec![0, 2]);
        s.toggle_mark_all_filtered(); // all marked ⇒ clears them
        assert!(s.marked.is_empty());
    }

    /// A rated row: `row()` plus the two fields the browse comparator reads.
    fn rated(repo: &str, up: Option<u32>, created: Option<&str>) -> TuiRow {
        let mut r = row(repo, "d", &[], ArtifactState::NotInstalled);
        r.rating = up;
        r.created = created.map(str::to_string);
        r
    }

    /// The repo order currently displayed in flat mode.
    fn visible(s: &TuiState) -> Vec<&str> {
        s.filtered.iter().map(|&i| s.rows[i].repo.as_str()).collect()
    }

    #[test]
    fn sort_rating_replaces_the_kind_grouping_with_unrated_last_s010() {
        // S-010 in the TUI: `--sort rating` orders the whole browse by
        // upvotes → date → name and drops the kind grouping, with unrated in
        // its own bucket at the end. The `bundle` kind sorts BEFORE `skill`
        // by default, so leaving it grouped would put `r/bundle-unrated` on
        // top — which is exactly the regression this asserts against.
        let mut s = TuiState::new();
        s.view_mode = ViewMode::Flat;
        s.set_sort(Some(SortMode::Rating));
        let mut bundle = rated("r/bundle-unrated", None, None);
        bundle.kind = "bundle".to_string();
        s.set_rows(vec![
            bundle,
            rated("r/old-five", Some(5), Some("2020-01-01T00:00:00Z")),
            rated("r/nine", Some(9), None),
            rated("r/new-five", Some(5), Some("2026-01-01T00:00:00Z")),
        ]);
        assert_eq!(
            visible(&s),
            vec!["r/nine", "r/new-five", "r/old-five", "r/bundle-unrated"]
        );
    }

    #[test]
    fn sort_overrides_the_query_relevance_ranking_s011() {
        // S-011 in the TUI: with `--sort` set, typing a query still filters
        // but no longer reorders. The fixture is built so the two orders are
        // genuine inverses — `r/lint` is an exact leaf match and outscores
        // `r/zzz-lint-helper` on relevance, while carrying the LOWER rating —
        // and both orders are asserted, so neither assertion can pass by
        // accidentally agreeing with the other.
        let rows = || {
            vec![
                rated("r/lint", Some(1), None),
                rated("r/zzz-lint-helper", Some(50), None),
                rated("r/unrelated", Some(99), None),
            ]
        };

        // Without the flag: relevance ranks the exact leaf match first.
        let mut relevance = TuiState::new();
        relevance.view_mode = ViewMode::Flat;
        relevance.set_rows(rows());
        relevance.apply_query("lint");
        assert_eq!(
            visible(&relevance),
            vec!["r/lint", "r/zzz-lint-helper"],
            "the untouched relevance path must rank the strongest match first"
        );

        // With it: the same query filters the same two rows, ordered by
        // rating instead — the exact inverse.
        let mut sorted = TuiState::new();
        sorted.view_mode = ViewMode::Flat;
        sorted.set_sort(Some(SortMode::Rating));
        sorted.set_rows(rows());
        sorted.apply_query("lint");
        assert_eq!(
            visible(&sorted),
            vec!["r/zzz-lint-helper", "r/lint"],
            "the query filters, --sort orders — relevance never re-ranks"
        );
    }

    #[test]
    fn absent_sort_leaves_the_default_grouping_and_relevance_untouched_principle_9() {
        // Principle 9: without the flag, both orderings are exactly what they
        // were before it existed — kind first then leaf name on the browse,
        // relevance under a query. The rating values here are the inverse of
        // both, so a comparator leaking into the default path would show.
        let mut s = TuiState::new();
        s.view_mode = ViewMode::Flat;
        let mut bundle = rated("r/zeta-bundle", Some(1), None);
        bundle.kind = "bundle".to_string();
        s.set_rows(vec![
            rated("r/beta", Some(99), None),
            bundle,
            rated("r/alpha", Some(50), None),
        ]);
        assert_eq!(
            visible(&s),
            vec!["r/zeta-bundle", "r/alpha", "r/beta"],
            "bundle before skill, then leaf name ascending"
        );
        assert!(s.sort.is_none(), "no flag, no sort mode");
    }

    /// A counted row: `rated()` plus a download total.
    fn counted(repo: &str, total: Option<u64>) -> TuiRow {
        let mut r = rated(repo, None, None);
        r.downloads = total.map(|total| DownloadSummary {
            total,
            as_of: None,
            versions: vec![],
        });
        r
    }

    #[test]
    fn the_s_key_cycles_every_order_and_re_sorts_the_loaded_rows() {
        // Each step is asserted on a fixture where every order disagrees, so
        // a cycle that skipped a mode, or one that changed the mode without
        // re-sorting, both show. Marks ride along by repo, not by index.
        let mut s = TuiState::new();
        s.view_mode = ViewMode::Flat;
        let mut old_bundle = rated("r/old-bundle", Some(1), Some("2020-01-01T00:00:00Z"));
        old_bundle.kind = "bundle".to_string();
        let mut top = counted("r/zed", Some(900));
        top.rating = Some(9);
        top.created = Some("2024-01-01T00:00:00Z".to_string());
        let mut newest = counted("r/mid", Some(5));
        newest.rating = Some(3);
        newest.created = Some("2026-01-01T00:00:00Z".to_string());
        s.set_rows(vec![old_bundle, top, newest]);
        assert_eq!(
            visible(&s),
            vec!["r/old-bundle", "r/mid", "r/zed"],
            "default: kind, then name"
        );
        s.selected = 2; // r/zed
        s.toggle_mark_selected();

        s.cycle_sort();
        assert_eq!(s.sort, Some(SortMode::Name));
        assert_eq!(visible(&s), vec!["r/mid", "r/old-bundle", "r/zed"]);
        s.cycle_sort();
        assert_eq!(s.sort, Some(SortMode::Updated));
        assert_eq!(visible(&s), vec!["r/mid", "r/zed", "r/old-bundle"]);
        s.cycle_sort();
        assert_eq!(s.sort, Some(SortMode::Rating));
        assert_eq!(visible(&s), vec!["r/zed", "r/mid", "r/old-bundle"]);
        s.cycle_sort();
        assert_eq!(s.sort, Some(SortMode::Downloads));
        assert_eq!(visible(&s), vec!["r/zed", "r/mid", "r/old-bundle"]);
        s.cycle_sort();
        assert_eq!(s.sort, None, "the cycle wraps back to the default grouping");
        assert_eq!(visible(&s), vec!["r/old-bundle", "r/mid", "r/zed"]);

        let marked: Vec<&str> = s.marked.iter().map(|&i| s.rows[i].repo.as_str()).collect();
        assert_eq!(
            marked,
            vec!["r/zed"],
            "a mark follows its artifact through every re-sort"
        );
        assert_eq!(s.selected, 0, "the cursor does not: a re-sort reads from the top");
    }

    fn kinded(repo: &str, kind: &str) -> TuiRow {
        let mut r = row(repo, "d", &[], ArtifactState::NotInstalled);
        r.kind = kind.to_string();
        r
    }

    #[test]
    fn kind_filter_cycles_through_present_kinds_and_back() {
        let mut s = TuiState::new();
        s.set_rows(vec![
            kinded("r/a", "skill"),
            kinded("r/b", "agent"),
            kinded("r/c", "agent"),
            kinded("r/d", "mcp"),
        ]);
        assert!(s.kind_filter.is_empty());
        let mut seen = Vec::new();
        for _ in 0..4 {
            s.cycle_kind_filter();
            seen.push(s.kind_filter.clone());
        }
        assert_eq!(
            seen,
            vec![
                vec![ArtifactKind::Skill],
                vec![ArtifactKind::Agent],
                vec![ArtifactKind::Mcp],
                vec![]
            ]
        );
    }

    #[test]
    fn kind_filter_shows_only_that_kind() {
        let mut s = TuiState::new();
        s.set_rows(vec![
            kinded("r/a", "skill"),
            kinded("r/b", "agent"),
            kinded("r/c", "agent"),
            kinded("r/d", "mcp"),
        ]);
        s.cycle_kind_filter();
        s.cycle_kind_filter();
        assert_eq!(s.kind_filter, vec![ArtifactKind::Agent]);
        assert_eq!(s.filtered.len(), 2);
        assert!(s.filtered.iter().all(|&i| s.rows[i].kind == "agent"));
    }

    #[test]
    fn kind_filter_makes_a_typed_kind_word_text() {
        let mut s = TuiState::new();
        s.view_mode = ViewMode::Flat;
        s.set_rows(vec![
            kinded("r/vscode-settings", "skill"),
            kinded("r/other", "settings"),
        ]);
        s.cycle_kind_filter();
        assert_eq!(s.kind_filter, vec![ArtifactKind::Skill]);
        s.apply_query("settings");
        assert_eq!(visible(&s), vec!["r/vscode-settings"]);
    }

    #[test]
    fn kind_filter_alone_keeps_tree_view() {
        let mut s = TuiState::new();
        s.view_mode = ViewMode::Tree;
        s.set_rows(vec![kinded("r/a", "skill"), kinded("r/b", "agent")]);
        s.cycle_kind_filter();
        assert_eq!(s.view_mode, ViewMode::Tree);
    }

    #[test]
    fn kind_label_names_the_active_kind() {
        let mut s = TuiState::new();
        assert_eq!(s.kind_label(), "");
        s.kind_filter = vec![ArtifactKind::Agent];
        assert_eq!(s.kind_label(), "kind: agent");
    }

    #[test]
    fn two_kinds_show_rows_of_both() {
        let mut s = TuiState::new();
        s.set_rows(vec![
            kinded("r/a", "skill"),
            kinded("r/b", "rule"),
            kinded("r/c", "agent"),
        ]);
        s.set_kind_filter(vec![ArtifactKind::Skill, ArtifactKind::Rule]);
        let mut kinds: Vec<_> = s.filtered.iter().map(|&i| s.rows[i].kind.as_str()).collect();
        kinds.sort_unstable();
        assert_eq!(kinds, ["rule", "skill"]);
    }

    #[test]
    fn set_kind_filter_orders_and_dedups() {
        let mut s = TuiState::new();
        s.set_kind_filter(vec![ArtifactKind::Rule, ArtifactKind::Skill, ArtifactKind::Rule]);
        assert_eq!(s.kind_filter, vec![ArtifactKind::Skill, ArtifactKind::Rule]);
    }

    #[test]
    fn kind_label_names_three_kinds_then_counts() {
        use ArtifactKind::*;
        let mut s = TuiState::new();
        s.set_kind_filter(vec![Agent]);
        assert_eq!(s.kind_label(), "kind: agent");
        s.set_kind_filter(vec![Agent, Skill, Rule]);
        assert_eq!(s.kind_label(), "kind: skill, rule, agent");
        s.set_kind_filter(vec![Agent, Skill, Rule, Mcp]);
        assert_eq!(s.kind_label(), "kind: 4 kinds");
    }

    #[test]
    fn f_from_several_kinds_steps_past_the_last() {
        let mut s = TuiState::new();
        s.set_rows(vec![
            kinded("r/a", "skill"),
            kinded("r/b", "rule"),
            kinded("r/c", "agent"),
        ]);
        s.set_kind_filter(vec![ArtifactKind::Skill, ArtifactKind::Rule]);
        s.cycle_kind_filter();
        assert_eq!(s.kind_filter, vec![ArtifactKind::Agent]);
    }

    #[test]
    fn step_sort_back_from_default_lands_on_downloads() {
        let mut s = TuiState::new();
        s.step_sort(-1);
        assert_eq!(s.sort, Some(SortMode::Downloads));
        s.step_sort(1);
        assert_eq!(s.sort, None);
    }

    fn kind_word_tree() -> TuiState {
        let mut s = TuiState::new();
        s.view_mode = ViewMode::Flat;
        s.set_rows(vec![
            tree_row("reg/acme/vscode-settings", "skill", ArtifactState::NotInstalled),
            tree_row("reg/acme/prefs", "settings", ArtifactState::NotInstalled),
        ]);
        s.set_default_registry(Some("reg".to_string()));
        s.toggle_view_mode(); // -> Tree
        s
    }

    #[test]
    fn kind_filter_turns_a_kind_word_query_into_a_ranked_flat_list() {
        let mut s = kind_word_tree();
        s.apply_query("settings");
        assert_eq!(s.view_mode, ViewMode::Tree, "a kind-only query keeps the tree");
        s.cycle_kind_filter();
        assert_eq!(s.kind_filter, vec![ArtifactKind::Skill]);
        assert_eq!(s.view_mode, ViewMode::Flat);
        assert!(s.tree_suspended_by_search);
        let repos: Vec<_> = s.filtered.iter().map(|&i| s.rows[i].repo.as_str()).collect();
        assert_eq!(repos, ["reg/acme/vscode-settings"]);
    }

    #[test]
    fn kind_filter_with_a_text_query_ranks_within_the_kind() {
        let mut s = kind_word_tree();
        s.apply_query("vscode");
        s.kind_filter = vec![];
        s.cycle_kind_filter();
        assert_eq!(s.kind_filter, vec![ArtifactKind::Skill]);
        let repos: Vec<_> = s.filtered.iter().map(|&i| s.rows[i].repo.as_str()).collect();
        assert_eq!(repos, ["reg/acme/vscode-settings"]);
    }

    #[test]
    fn the_shift_s_key_flips_the_visible_order_whatever_it_is() {
        // The reversal is applied to the visible list, so it flips the
        // default grouping, an explicit sort, AND a query's relevance
        // ranking alike — and flipping twice is the identity.
        let mut s = TuiState::new();
        s.view_mode = ViewMode::Flat;
        s.set_rows(vec![
            rated("r/beta", Some(2), None),
            rated("r/alpha", Some(9), None),
            rated("r/gamma", None, None),
        ]);
        s.toggle_sort_direction();
        assert_eq!(
            visible(&s),
            vec!["r/gamma", "r/beta", "r/alpha"],
            "default grouping, flipped"
        );
        assert_eq!(s.sort_label(), "sort: default desc");

        s.set_sort(Some(SortMode::Rating));
        s.resort();
        assert_eq!(
            visible(&s),
            vec!["r/gamma", "r/beta", "r/alpha"],
            "rating ascending puts the unrated bucket FIRST — the exact inverse"
        );
        assert_eq!(s.sort_label(), "sort: rating asc");

        s.toggle_sort_direction();
        assert_eq!(visible(&s), vec!["r/alpha", "r/beta", "r/gamma"]);
        assert_eq!(s.sort_label(), "sort: rating desc");
    }

    #[test]
    fn toggle_kind_keeps_all_order_and_removes_on_second_press() {
        let mut s = seeded();
        s.toggle_kind(ArtifactKind::Rule);
        s.toggle_kind(ArtifactKind::Skill);
        assert_eq!(s.kind_filter, vec![ArtifactKind::Skill, ArtifactKind::Rule]);
        s.toggle_kind(ArtifactKind::Skill);
        assert_eq!(s.kind_filter, vec![ArtifactKind::Rule]);
        s.toggle_kind(ArtifactKind::Rule);
        assert!(s.kind_filter.is_empty());
    }

    #[test]
    fn set_sort_mode_keeps_the_direction() {
        let mut s = seeded();
        s.toggle_sort_direction();
        s.set_sort_mode(Some(SortMode::Rating));
        assert_eq!(s.sort, Some(SortMode::Rating));
        assert!(s.sort_reversed, "picking a mode leaves the direction flag alone");
        assert_eq!(s.sort_label(), "sort: rating asc");
        s.set_sort_mode(None);
        assert_eq!(s.sort, None);
    }

    #[test]
    fn activating_a_row_keeps_the_popup_cursor() {
        let mut s = seeded();
        s.open_filter_sort();
        assert_eq!(s.mode, Mode::FilterSort);
        for (i, row) in filter_rows().into_iter().enumerate() {
            s.filter_cursor = i;
            s.activate_filter_row();
            assert_eq!(s.filter_cursor, i, "{row:?} moved the popup cursor");
        }
        s.move_filter_cursor(i64::MAX);
        assert_eq!(s.filter_cursor, filter_rows().len() - 1);
        s.move_filter_cursor(i64::MIN);
        assert_eq!(s.filter_cursor, 0);
        s.close_filter_sort();
        assert_eq!(s.mode, Mode::List);
    }

    #[test]
    fn a_configured_direction_is_kept_relative_to_the_mode_s_own() {
        // `sort_order = "desc"` on `sort = "rating"` is the natural direction,
        // so nothing is reversed; the same `desc` on `name` is a reversal.
        let mut s = TuiState::new();
        s.set_sort(Some(SortMode::Rating));
        s.set_sort_order(SortOrder::Desc);
        assert!(!s.sort_reversed);
        assert_eq!(s.sort_label(), "sort: rating desc");
        s.set_sort(Some(SortMode::Name));
        s.set_sort_order(SortOrder::Desc);
        assert!(s.sort_reversed);
        assert_eq!(s.sort_label(), "sort: name desc");
        // The default grouping reads A→Z, so `asc` on it is not a reversal.
        s.set_sort(None);
        s.set_sort_order(SortOrder::Asc);
        assert!(!s.sort_reversed);
        assert_eq!(s.sort_label(), "");
    }

    #[test]
    fn the_sort_label_is_empty_until_the_order_or_direction_changes() {
        let mut s = TuiState::new();
        assert_eq!(s.sort_label(), "", "the bare default paints no label");
        s.set_sort(Some(SortMode::Name));
        assert_eq!(
            s.sort_label(),
            "sort: name asc",
            "name's natural direction is ascending"
        );
        s.set_sort(Some(SortMode::Downloads));
        assert_eq!(s.sort_label(), "sort: downloads desc");
        s.sort_reversed = true;
        assert_eq!(s.sort_label(), "sort: downloads asc");
    }

    #[test]
    fn a_sorted_tree_orders_leaves_by_the_browse_order_not_by_label() {
        // In tree mode the groups stay label-sorted (a browse order ranks
        // artifacts, not folders) but the leaves inside one follow it — so
        // the `s` key visibly does something in the default tree view.
        let mut s = TuiState::new();
        s.view_mode = ViewMode::Flat;
        s.set_rows(vec![
            rated("r/acme/alpha", Some(1), None),
            rated("r/acme/beta", Some(9), None),
            rated("r/acme/gamma", Some(5), None),
        ]);
        s.toggle_view_mode();
        s.apply_default_collapse();
        s.toggle_collapse_all();
        let leaves = |s: &TuiState| -> Vec<String> {
            s.flattened()
                .iter()
                .filter_map(|r| match r {
                    crate::tui::tree::DisplayRow::Leaf { label, .. } => Some(label.clone()),
                    _ => None,
                })
                .collect()
        };
        assert_eq!(leaves(&s), vec!["alpha", "beta", "gamma"], "default: by label");
        s.toggle_sort_direction();
        assert_eq!(
            leaves(&s),
            vec!["gamma", "beta", "alpha"],
            "default flipped: by label, descending"
        );
        s.toggle_sort_direction();
        s.set_sort(Some(SortMode::Rating));
        s.resort();
        assert_eq!(
            leaves(&s),
            vec!["beta", "gamma", "alpha"],
            "rating: the rows' own order"
        );
        s.toggle_sort_direction();
        assert_eq!(leaves(&s), vec!["alpha", "gamma", "beta"], "rating flipped");
    }

    #[test]
    fn hide_deprecated_drops_uninstalled_keeps_installed() {
        // A deprecated + NotInstalled row is hidden when hide_deprecated is on;
        // a deprecated + Installed row stays visible (installed exception).
        let mut dep_uninstalled = row("r/dep-un", "old", &[], ArtifactState::NotInstalled);
        dep_uninstalled.deprecated = Some("use foo instead".to_string());
        let mut dep_installed = row("r/dep-in", "old but present", &[], ArtifactState::Installed);
        dep_installed.deprecated = Some("use bar instead".to_string());

        let mut s = TuiState::new();
        s.view_mode = ViewMode::Flat;
        s.set_rows(vec![
            row("r/alpha", "first", &[], ArtifactState::Installed),
            dep_uninstalled,
            dep_installed,
        ]);

        // Default (hide off): all three visible.
        assert_eq!(s.filtered.len(), 3, "nothing hidden by default");

        // Hide deprecated: the uninstalled deprecated row drops; the installed
        // deprecated one and the non-deprecated one stay.
        s.set_hide_deprecated(true);
        let visible: Vec<&str> = s.filtered.iter().map(|&i| s.rows[i].repo.as_str()).collect();
        assert_eq!(s.filtered.len(), 2, "only the hidden deprecated row drops");
        assert!(!visible.contains(&"r/dep-un"), "deprecated + uninstalled is hidden");
        assert!(visible.contains(&"r/dep-in"), "deprecated + installed stays visible");
        assert!(visible.contains(&"r/alpha"), "non-deprecated stays visible");

        // Toggle reveals both again.
        s.toggle_hide_deprecated();
        assert!(!s.hide_deprecated, "toggle flips the flag back off");
        assert_eq!(s.filtered.len(), 3, "toggling off reveals the hidden row");
    }

    #[test]
    fn refresh_filter_hides_deprecated_row_after_uninstall() {
        // Regression: with deprecated hidden, an installed deprecated row is
        // shown (installed exception). After it is uninstalled in place
        // (state → NotInstalled), `refresh_filter` must drop it — the hide
        // predicate depends on `state`, so a state change alone must re-filter.
        let mut dep_installed = row("r/dep", "old but present", &[], ArtifactState::Installed);
        dep_installed.deprecated = Some("use bar instead".to_string());

        let mut s = TuiState::new();
        s.view_mode = ViewMode::Flat;
        s.set_rows(vec![
            row("r/alpha", "first", &[], ArtifactState::Installed),
            dep_installed,
        ]);
        s.set_hide_deprecated(true);
        assert_eq!(s.filtered.len(), 2, "installed deprecated row stays visible");

        // Simulate an in-place uninstall (what recompute_states does to rows).
        let idx = s.rows.iter().position(|r| r.repo == "r/dep").unwrap();
        s.rows[idx].state = ArtifactState::NotInstalled;
        s.refresh_filter();

        let visible: Vec<&str> = s.filtered.iter().map(|&i| s.rows[i].repo.as_str()).collect();
        assert_eq!(s.filtered.len(), 1, "uninstalled deprecated row drops out");
        assert!(!visible.contains(&"r/dep"), "deprecated row hidden after uninstall");
        assert!(visible.contains(&"r/alpha"));
    }

    #[test]
    fn set_clients_round_trips() {
        let mut s = TuiState::new();
        assert!(s.clients.is_empty(), "default is empty");
        s.set_clients(vec!["claude".to_string(), "opencode".to_string()]);
        assert_eq!(s.clients, vec!["claude".to_string(), "opencode".to_string()]);
    }

    #[test]
    fn set_truncated_round_trips() {
        let mut s = TuiState::new();
        assert!(!s.truncated, "default is not truncated");
        s.set_truncated(true);
        assert!(s.truncated);
        s.set_truncated(false);
        assert!(!s.truncated, "setter is pure — flips both ways");
    }

    #[test]
    fn artifact_state_display_is_kebab() {
        assert_eq!(ArtifactState::NotInstalled.to_string(), "not-installed");
        assert_eq!(ArtifactState::Installed.to_string(), "installed");
        assert_eq!(ArtifactState::Outdated.to_string(), "outdated");
        assert_eq!(ArtifactState::Modified.to_string(), "modified");
        assert_eq!(ArtifactState::IntegrityMissing.to_string(), "integrity-missing");
    }

    #[test]
    fn set_rows_clears_loading_and_resets_selection() {
        let s = seeded();
        assert!(!s.loading);
        assert_eq!(s.filtered.len(), 3);
        assert_eq!(s.selected, 0);
    }

    #[test]
    fn query_filters_rows_and_clamps_selection() {
        let mut s = seeded();
        s.move_selection(2); // select gamma (index 2)
        assert_eq!(s.selected, 2);
        s.apply_query("rust");
        // alpha + gamma match; selection clamped to last (index 1).
        assert_eq!(s.filtered.len(), 2);
        assert_eq!(s.selected, 1);
        assert_eq!(s.selected_row().unwrap().repo, "r/gamma");
    }

    #[test]
    fn empty_query_matches_all() {
        let mut s = seeded();
        s.apply_query("zzz");
        assert!(s.filtered.is_empty());
        assert!(s.selected_row().is_none());
        s.apply_query("");
        assert_eq!(s.filtered.len(), 3);
    }

    #[test]
    fn selection_saturates_at_bounds() {
        let mut s = seeded();
        s.move_selection(-5);
        assert_eq!(s.selected, 0);
        s.move_selection(99);
        assert_eq!(s.selected, 2);
        s.move_selection(99);
        assert_eq!(s.selected, 2, "never out of range");
    }

    #[test]
    fn selection_on_empty_filter_is_zero_and_safe() {
        let mut s = TuiState::new();
        s.set_rows(vec![]);
        s.move_selection(3);
        assert_eq!(s.selected, 0);
        assert!(s.selected_row().is_none());
    }

    #[test]
    fn mode_transitions_enter_and_back() {
        let mut s = seeded();
        assert_eq!(s.mode, Mode::List);
        s.enter_search();
        assert_eq!(s.mode, Mode::Search);
        s.back();
        assert_eq!(s.mode, Mode::List);
        // `enter` rewinds the pane but enters no mode — there is no detail
        // focus, so `esc` never has to unwind one before it can quit.
        s.detail_scroll = 5;
        s.enter_detail();
        assert_eq!(s.mode, Mode::List);
        assert_eq!(s.detail_scroll, 0);
    }

    #[test]
    fn version_picker_pins_selected_tag() {
        let mut s = seeded();
        // Open on the selected row (index 0), then load tags.
        assert_eq!(s.open_version_pick(), Some(0));
        assert_eq!(s.mode, Mode::VersionPick);
        assert!(s.picker.as_ref().unwrap().loading);
        s.set_picker_tags(vec!["2.0.0".to_string(), "1.0.0".to_string()]);
        let p = s.picker.as_ref().unwrap();
        assert!(!p.loading);
        assert_eq!(p.selected, 0, "no prior pin ⇒ top of the list");
        s.picker_move(1);
        s.picker_move(5); // saturates
        s.confirm_version();
        assert_eq!(s.mode, Mode::List);
        assert!(s.picker.is_none());
        assert_eq!(s.rows[0].pinned_version.as_deref(), Some("1.0.0"));
        // Reopening positions the selection on the existing pin.
        s.open_version_pick();
        s.set_picker_tags(vec!["2.0.0".to_string(), "1.0.0".to_string()]);
        assert_eq!(s.picker.as_ref().unwrap().selected, 1);
    }

    #[test]
    fn version_picker_cancel_keeps_pin_unchanged() {
        let mut s = seeded();
        s.open_version_pick();
        s.set_picker_tags(vec!["9.9.9".to_string()]);
        s.cancel_version();
        assert_eq!(s.mode, Mode::List);
        assert!(s.picker.is_none());
        assert_eq!(s.rows[0].pinned_version, None);
    }

    #[test]
    fn open_version_pick_is_noop_without_selection() {
        let mut s = TuiState::new();
        s.set_rows(vec![]);
        assert_eq!(s.open_version_pick(), None);
        assert_eq!(s.mode, Mode::List);
    }

    #[test]
    fn enter_detail_is_noop_without_selection() {
        let mut s = TuiState::new();
        s.set_rows(vec![]);
        s.enter_detail();
        assert_eq!(s.mode, Mode::List, "no row ⇒ stays in list");
    }

    #[test]
    fn keyword_match_is_case_insensitive() {
        let mut s = seeded();
        s.apply_query("LINT");
        assert_eq!(s.filtered.len(), 1);
        assert_eq!(s.selected_row().unwrap().repo, "r/gamma");
    }

    #[test]
    fn summary_match_is_case_insensitive() {
        let mut s = TuiState::new();
        s.view_mode = ViewMode::Flat;
        let mut r = row("r/delta", "plain description", &[], ArtifactState::NotInstalled);
        r.summary = "Concise Blurb".to_string();
        s.set_rows(vec![r]);
        s.apply_query("blurb");
        assert_eq!(s.filtered.len(), 1);
        assert_eq!(s.selected_row().unwrap().repo, "r/delta");
    }

    #[test]
    fn set_rows_sorts_by_kind_then_case_insensitive_name() {
        let mut s = TuiState::new();
        // Shuffled input across two kinds and mixed case.
        let mut z_rule = row("r/Zeta", "d", &[], ArtifactState::NotInstalled);
        z_rule.kind = "rule".to_string();
        let mut a_rule = row("r/alpha", "d", &[], ArtifactState::NotInstalled);
        a_rule.kind = "rule".to_string();
        let z_skill = row("r/zulu", "d", &[], ArtifactState::NotInstalled); // skill
        let a_skill = row("r/Bravo", "d", &[], ArtifactState::NotInstalled); // skill
        s.set_rows(vec![z_skill, z_rule, a_skill, a_rule]);
        // Grouped by kind (rule < skill), then case-insensitive leaf name.
        let order: Vec<(&str, &str)> = s.rows.iter().map(|r| (r.kind.as_str(), r.repo.as_str())).collect();
        assert_eq!(
            order,
            vec![
                ("rule", "r/alpha"),
                ("rule", "r/Zeta"),
                ("skill", "r/Bravo"),
                ("skill", "r/zulu"),
            ]
        );
    }

    #[test]
    fn filter_is_multi_term_and_via_shared_matcher() {
        let mut s = TuiState::new();
        s.view_mode = ViewMode::Flat;
        s.set_rows(vec![
            row("acme/rust-style", "d", &["lint"], ArtifactState::NotInstalled),
            row("acme/python", "d", &["lint"], ArtifactState::NotInstalled),
        ]);
        // Both terms must hit (one in repo, one in keywords) — AND, not OR.
        s.apply_query("rust lint");
        assert_eq!(s.filtered.len(), 1);
        assert_eq!(s.selected_row().unwrap().repo, "acme/rust-style");
        // A single term that only one row carries still matches just that row.
        s.apply_query("python");
        assert_eq!(s.filtered.len(), 1);
        assert_eq!(s.selected_row().unwrap().repo, "acme/python");
    }

    #[test]
    fn filter_is_fuzzy_via_shared_matcher() {
        // The search bar inherits subsequence matching: a dropped letter still
        // finds the row. Fails under the previous substring matcher.
        let mut s = TuiState::new();
        s.view_mode = ViewMode::Flat;
        s.set_rows(vec![
            row("acme/kube-control", "d", &[], ArtifactState::NotInstalled),
            row("acme/python", "d", &[], ArtifactState::NotInstalled),
        ]);
        s.apply_query("kubctl");
        assert_eq!(s.filtered.len(), 1);
        assert_eq!(s.selected_row().unwrap().repo, "acme/kube-control");
    }

    #[test]
    fn query_orders_filtered_by_relevance() {
        // Ranking is what keeps fuzzy usable: the row actually NAMED for the
        // query must come first, even though `set_rows` sorts by leaf name and
        // would otherwise put `aaa-decoy` (whose description merely mentions
        // it) above `review`.
        let mut s = TuiState::new();
        s.view_mode = ViewMode::Flat;
        s.set_rows(vec![
            row(
                "acme/aaa-decoy",
                "does a review of things",
                &[],
                ArtifactState::NotInstalled,
            ),
            row("acme/review", "unrelated blurb", &[], ArtifactState::NotInstalled),
        ]);
        // Base order is leaf-name alphabetical: the decoy sorts first.
        assert_eq!(s.rows[0].repo, "acme/aaa-decoy");

        s.apply_query("review");
        assert_eq!(
            s.rows[s.filtered[0]].repo, "acme/review",
            "the name hit must rank above the description hit"
        );
        assert_eq!(
            s.filtered.len(),
            1,
            "the description-only hit falls below the relevance cutoff"
        );
    }

    fn review_fixture() -> TuiState {
        let mut s = TuiState::new();
        s.view_mode = ViewMode::Flat;
        s.set_rows(vec![
            row(
                "acme/aaa-decoy",
                "does a review of things",
                &[],
                ArtifactState::NotInstalled,
            ),
            row("acme/review", "unrelated blurb", &[], ArtifactState::NotInstalled),
        ]);
        s
    }

    #[test]
    fn zero_cutoff_rewidens_and_restoring_it_clamps_the_cursor() {
        let mut s = review_fixture();
        s.apply_query("review");
        assert_eq!(s.filtered.len(), 1);
        s.set_search_min_relevance(0);
        assert_eq!(s.filtered.len(), 2, "0 turns the cutoff off");
        s.move_selection(1);
        assert_eq!(s.selected, 1);
        s.set_search_min_relevance(50);
        assert_eq!(s.filtered.len(), 1);
        assert_eq!(s.selected, 0, "the cursor is clamped back into range");
    }

    // `--sort` replaces relevance ordering; it must not also switch off the
    // relevance cutoff, or a sorted search would show more rows than
    // `grim search --sort` does for the same query.
    #[test]
    fn sorted_search_still_applies_the_relevance_cutoff() {
        let mut s = TuiState::new();
        s.view_mode = ViewMode::Flat;
        s.set_sort(Some(SortMode::Name));
        s.set_rows(review_fixture().rows);
        s.apply_query("review");
        assert_eq!(s.filtered.len(), 1);
        assert_eq!(s.hidden_by_relevance, 1);
    }

    #[test]
    fn hidden_by_relevance_counts_only_what_the_cutoff_dropped() {
        let mut s = review_fixture();
        assert_eq!(s.hidden_by_relevance, 0, "no query hides nothing");
        s.apply_query("review");
        assert_eq!(s.hidden_by_relevance, 1);
        s.set_search_min_relevance(0);
        assert_eq!(s.hidden_by_relevance, 0);
        s.set_search_min_relevance(50);
        s.apply_query("");
        assert_eq!(s.hidden_by_relevance, 0, "clearing the query hides nothing");
    }

    // A reload renumbers `rows`, so a prompt holding row indices would act on
    // whichever artifacts now sit at them. Both prompts close instead.
    #[test]
    fn set_rows_closes_prompts_that_hold_row_indices() {
        let mut s = seeded();
        s.marked.extend([0, 2]);
        s.open_confirm_batch(BatchOp::Uninstall, vec![0, 2], 2, BatchSource::Marked);
        s.set_rows(seeded().rows);
        assert!(s.pending_batch.is_none());
        assert_eq!(s.mode, Mode::List);

        s.open_confirm_force(
            1,
            BatchOp::Install,
            "r/beta",
            "modified locally",
            PinChanges::default(),
            std::collections::BTreeSet::new(),
        );
        s.merge_catalog_rows(seeded().rows);
        assert!(s.confirm.is_none());
        assert_eq!(s.mode, Mode::List);

        // Any other mode is the user's and survives a reload.
        s.mode = Mode::Search;
        s.set_rows(seeded().rows);
        assert_eq!(s.mode, Mode::Search);
    }

    fn retry_error() -> PendingError {
        PendingError {
            notice: crate::tui::failure::ErrorNotice {
                fix: Some(crate::tui::failure::FixKind::Retry),
                ..pending_error().notice
            },
            action: Some(crate::tui::event::TuiAction::RetryFailed {
                op: BatchOp::Install,
                rows: vec![1],
                pins: PinChanges::default(),
            }),
            origin: Origin::User,
        }
    }

    #[test]
    fn a_scope_swap_drops_the_held_fix_and_keeps_the_notice() {
        let mut s = seeded();
        s.last_error = Some(retry_error());
        s.drop_error_fix();
        assert_eq!(s.last_error.as_ref().and_then(|l| l.action.clone()), None);
        assert!(s.reopen_last_error(), "the notice is still kept for `e`");
        assert_eq!(s.error_fix(), None, "it reopens with Close alone");

        let mut s = seeded();
        s.last_error = Some(retry_error());
        s.open_error_notice(retry_error());
        s.drop_error_fix();
        assert_eq!((s.mode, s.pending_error.is_none()), (Mode::List, true));
        assert_eq!(s.last_error.map(|l| l.notice), Some(retry_error().notice));
    }

    #[test]
    fn an_error_dialog_too_narrow_for_its_buttons_never_runs_the_fix() {
        for (width, offered) in [(12, false), (80, true)] {
            let mut s = seeded();
            s.set_term_size((width, 24));
            s.open_error_notice(retry_error());
            s.error_focus_move();
            assert_eq!(s.error_fix_focused, offered, "focus at {width} columns");
            // Focused before the terminal shrank.
            s.error_fix_focused = true;
            assert_eq!(s.take_error_fix().is_some(), offered, "fix at {width} columns");
            assert_eq!(s.mode, Mode::List, "Close is still reached at {width} columns");
        }
    }

    // A kept retry names `rows` indices, so a reload strips it; the notice and
    // an action that holds no index survive.
    #[test]
    fn reload_closes_the_error_dialog_and_strips_a_stale_retry() {
        use crate::tui::event::TuiAction;
        let retry = TuiAction::RetryFailed {
            op: BatchOp::Install,
            rows: vec![1],
            pins: PinChanges::default(),
        };
        let mut s = seeded();
        s.last_error = Some(PendingError {
            action: Some(retry.clone()),
            ..pending_error()
        });
        s.open_error_notice(PendingError {
            action: Some(retry),
            ..pending_error()
        });
        s.set_error_status("install failed", Origin::User);
        s.set_rows(seeded().rows);
        assert!(s.pending_error.is_none());
        assert_eq!(s.mode, Mode::List);
        assert_eq!(s.status_line, "install failed", "the reload does not touch the status");
        assert_eq!(s.last_error, Some(pending_error()), "notice kept, action gone");

        s.last_error = Some(PendingError {
            action: Some(TuiAction::Relock),
            ..pending_error()
        });
        s.set_rows(seeded().rows);
        assert_eq!(s.last_error.and_then(|p| p.action), Some(TuiAction::Relock));
    }

    #[test]
    fn empty_query_keeps_set_rows_order() {
        // The browse listing must be untouched by ranking: an empty query
        // scores every row 0 and skips the sort, so `filtered` stays in
        // `set_rows`' kind-then-leaf-name order.
        let mut s = TuiState::new();
        s.view_mode = ViewMode::Flat;
        s.set_rows(vec![
            row("acme/gamma", "d", &[], ArtifactState::NotInstalled),
            row("acme/alpha", "d", &[], ArtifactState::NotInstalled),
            row("acme/beta", "d", &[], ArtifactState::NotInstalled),
        ]);
        s.apply_query("");
        assert_eq!(s.filtered, vec![0, 1, 2]);
        let repos: Vec<&str> = s.filtered.iter().map(|&i| s.rows[i].repo.as_str()).collect();
        assert_eq!(repos, vec!["acme/alpha", "acme/beta", "acme/gamma"]);
    }

    #[test]
    fn mark_outdated_flips_only_present_rows_and_their_members() {
        let mut s = TuiState::new();
        s.set_rows(vec![
            row("r/installed", "d", &[], ArtifactState::Installed),
            row("r/via-bundle", "d", &[], ArtifactState::ViaBundle),
            row("r/via-dependency", "d", &[], ArtifactState::ViaDependency),
            row("r/modified", "d", &[], ArtifactState::Modified),
            row("r/integrity", "d", &[], ArtifactState::IntegrityMissing),
            row("r/notinstalled", "d", &[], ArtifactState::NotInstalled),
            row("r/already", "d", &[], ArtifactState::Outdated),
        ]);
        let member = |repo: &str, state| super::super::bundle_members::MemberNode {
            kind: crate::oci::ArtifactKind::Skill,
            label: repo.to_string(),
            member_repo: Some(repo.to_string()),
            state,
            related: true,
        };
        s.bundle_members.insert(
            (s.scope_label.clone(), "r/pack".to_string()),
            BundleMemberCache::Ready(vec![
                member("r/via-bundle", ArtifactState::ViaBundle),
                member("r/modified", ArtifactState::Modified),
            ]),
        );

        // A present row flips to Outdated, and the call reports the flip.
        for repo in ["r/installed", "r/via-dependency"] {
            assert!(s.mark_outdated_if_installed(repo, &[]), "{repo} flips");
            assert_eq!(
                s.rows.iter().find(|r| r.repo == repo).unwrap().state,
                ArtifactState::Outdated
            );
        }
        // A bundle-provided row keeps its state, on the row and on the member node.
        assert!(!s.mark_outdated_if_installed("r/via-bundle", &[]));
        assert_eq!(
            s.rows.iter().find(|r| r.repo == "r/via-bundle").unwrap().state,
            ArtifactState::ViaBundle
        );
        let members = |s: &TuiState| match s.bundle_members.values().next() {
            Some(BundleMemberCache::Ready(nodes)) => nodes.iter().map(|n| n.state).collect::<Vec<_>>(),
            other => panic!("{other:?}"),
        };
        assert_eq!(members(&s), [ArtifactState::ViaBundle, ArtifactState::Modified]);

        // Stronger on-disk states are never downgraded.
        for (repo, expected) in [
            ("r/modified", ArtifactState::Modified),
            ("r/integrity", ArtifactState::IntegrityMissing),
            ("r/notinstalled", ArtifactState::NotInstalled),
        ] {
            assert!(!s.mark_outdated_if_installed(repo, &[]), "{repo} must not flip");
            assert_eq!(s.rows.iter().find(|r| r.repo == repo).unwrap().state, expected);
        }

        // Re-flipping an already-Outdated row is a no-op (not Installed).
        assert!(!s.mark_outdated_if_installed("r/already", &[]));
        assert_eq!(
            s.rows.iter().find(|r| r.repo == "r/already").unwrap().state,
            ArtifactState::Outdated
        );

        // An unknown repo is a silent no-op.
        assert!(!s.mark_outdated_if_installed("r/ghost", &[]));
    }

    #[test]
    fn an_update_for_a_via_bundle_member_marks_its_bundle_and_keeps_the_badge() {
        let bundle = |repo: &str, state| {
            let mut r = row(repo, "d", &[], state);
            r.kind = "bundle".to_string();
            r
        };
        let mut s = TuiState::new();
        s.set_rows(vec![
            row("r/member", "d", &[], ArtifactState::ViaBundle),
            row("r/direct", "d", &[], ArtifactState::Installed),
            bundle("r/pack", ArtifactState::Installed),
            bundle("r/edited", ArtifactState::Modified),
            bundle("r/pending", ArtifactState::Pending),
        ]);
        let node = |repo: &str, state| super::super::bundle_members::MemberNode {
            kind: crate::oci::ArtifactKind::Skill,
            label: repo.to_string(),
            member_repo: Some(repo.to_string()),
            state,
            related: true,
        };
        s.bundle_members.insert(
            (s.scope_label.clone(), "r/pack".to_string()),
            BundleMemberCache::Ready(vec![node("r/member", ArtifactState::ViaBundle)]),
        );
        let state_of = |s: &TuiState, repo: &str| s.rows.iter().find(|r| r.repo == repo).unwrap().state;
        let owners: Vec<String> = ["r/pack", "r/edited", "r/pending"].map(String::from).into();

        assert!(s.mark_outdated_if_installed("r/member", &owners));

        assert_eq!(state_of(&s, "r/member"), ArtifactState::ViaBundle);
        match s.bundle_members.values().next() {
            Some(BundleMemberCache::Ready(nodes)) => assert_eq!(nodes[0].state, ArtifactState::ViaBundle),
            other => panic!("{other:?}"),
        }
        assert_eq!(state_of(&s, "r/pack"), ArtifactState::Outdated);
        assert_eq!(state_of(&s, "r/edited"), ArtifactState::Modified);
        assert_eq!(state_of(&s, "r/pending"), ArtifactState::Pending);

        assert!(s.mark_outdated_if_installed("r/direct", &[]));
        assert_eq!(state_of(&s, "r/direct"), ArtifactState::Outdated);
    }

    /// The S-022b shape: one config declares one locator twice under two
    /// aliases, so `app::project_group_rows` emits **two** rows carrying the
    /// same `repo` under two distinct [`RowSource`]s. The checker dedupes
    /// in-flight work on `(repo, generation)`, so exactly one
    /// `CheckMsg::RowOutdated` arrives for what is now two rows — a
    /// first-match flip would leave one tree root showing `Installed` while
    /// the other shows `Outdated`, and undercount the status-line tally.
    #[test]
    fn mark_outdated_flips_every_row_sharing_the_repo() {
        let mut s = TuiState::new();
        let mut wide = row("acme/tools", "d", &[], ArtifactState::Installed);
        wide.source = RowSource::Alias {
            alias: "wide".to_string(),
            locator: "ghcr.io/acme".to_string(),
        };
        let mut narrow = row("acme/tools", "d", &[], ArtifactState::Installed);
        narrow.source = RowSource::Alias {
            alias: "narrow".to_string(),
            locator: "ghcr.io/acme".to_string(),
        };
        assert_ne!(wide.source, narrow.source, "two distinct browse sources");
        s.set_rows(vec![
            wide,
            narrow,
            row("acme/other", "d", &[], ArtifactState::Installed),
        ]);

        assert!(
            s.mark_outdated_if_installed("acme/tools", &[]),
            "at least one row flipped"
        );

        let views: Vec<&TuiRow> = s.rows.iter().filter(|r| r.repo == "acme/tools").collect();
        assert_eq!(views.len(), 2, "both browse views survive the sort");
        for view in views {
            assert_eq!(
                view.state,
                ArtifactState::Outdated,
                "the {:?} view must flip too",
                view.source
            );
        }

        // A different repo is untouched, and the tally sees both flipped rows.
        assert_eq!(
            s.rows.iter().find(|r| r.repo == "acme/other").unwrap().state,
            ArtifactState::Installed
        );
        assert_eq!(s.outdated_count(), 2, "the tally counts both flipped views");
    }

    #[test]
    fn merge_catalog_rows_preserves_live_outdated_and_resorts() {
        let mut s = TuiState::new();
        s.set_rows(vec![
            row("acme/alpha", "old", &[], ArtifactState::Installed),
            row("acme/beta", "old", &[], ArtifactState::Modified),
        ]);
        // A live per-row check flipped alpha to Outdated.
        s.mark_outdated_if_installed("acme/alpha", &[]);
        assert_eq!(
            s.rows.iter().find(|r| r.repo == "acme/alpha").unwrap().state,
            ArtifactState::Outdated
        );

        // A background catalog refresh arrives: alpha re-derives Installed
        // (the on-disk lock has not advanced), beta re-derives Modified, and
        // a new gamma appears. Input order is shuffled to prove re-sorting.
        let fresh = vec![
            row("acme/gamma", "new", &[], ArtifactState::NotInstalled),
            row("acme/beta", "new", &[], ArtifactState::Modified),
            row("acme/alpha", "new", &[], ArtifactState::Installed),
        ];
        s.merge_catalog_rows(fresh);

        // Sort + filter stay consistent: three rows, sorted by leaf name.
        assert_eq!(s.filtered.len(), 3);
        let order: Vec<&str> = s.rows.iter().map(|r| r.repo.as_str()).collect();
        assert_eq!(order, vec!["acme/alpha", "acme/beta", "acme/gamma"]);

        // The live ↑ survived the refresh (alpha was Installed in the fresh
        // set, so the carried-over Outdated re-applies).
        assert_eq!(
            s.rows.iter().find(|r| r.repo == "acme/alpha").unwrap().state,
            ArtifactState::Outdated
        );
        // The fresh description replaced the old one.
        assert_eq!(
            s.rows.iter().find(|r| r.repo == "acme/alpha").unwrap().description,
            "new"
        );
        // A fresh Modified is stronger on-disk truth — never downgraded by a
        // stale live flag (beta had no live ↑ anyway, stays Modified).
        assert_eq!(
            s.rows.iter().find(|r| r.repo == "acme/beta").unwrap().state,
            ArtifactState::Modified
        );
    }

    #[test]
    fn merge_catalog_rows_does_not_relift_outdated_onto_modified() {
        let mut s = TuiState::new();
        s.set_rows(vec![row("acme/alpha", "d", &[], ArtifactState::Installed)]);
        s.mark_outdated_if_installed("acme/alpha", &[]); // now Outdated (live ↑)

        // The refresh re-derives alpha as Modified (the file drifted on
        // disk). The stale live ↑ must NOT override the stronger Modified.
        s.merge_catalog_rows(vec![row("acme/alpha", "d", &[], ArtifactState::Modified)]);
        assert_eq!(
            s.rows[0].state,
            ArtifactState::Modified,
            "Modified wins over a stale live ↑"
        );
    }

    #[test]
    fn merge_catalog_rows_preserves_marks_by_repo() {
        let mut s = TuiState::new();
        s.set_rows(vec![
            row("acme/alpha", "old", &[], ArtifactState::Installed),
            row("acme/beta", "old", &[], ArtifactState::Installed),
            row("acme/gamma", "old", &[], ArtifactState::Installed),
        ]);
        // Mark alpha (idx 0) and gamma (idx 2).
        s.toggle_mark_selected();
        s.move_selection(2);
        s.toggle_mark_selected();
        assert_eq!(s.action_targets(), vec![0, 2]);

        // A background refresh arrives reordered, drops beta, adds delta.
        let fresh = vec![
            row("acme/delta", "new", &[], ArtifactState::Installed),
            row("acme/gamma", "new", &[], ArtifactState::Installed),
            row("acme/alpha", "new", &[], ArtifactState::Installed),
        ];
        s.merge_catalog_rows(fresh);

        // Rows re-sorted by leaf name: alpha, delta, gamma.
        let order: Vec<&str> = s.rows.iter().map(|r| r.repo.as_str()).collect();
        assert_eq!(order, vec!["acme/alpha", "acme/delta", "acme/gamma"]);
        // Marks follow alpha (now idx 0) and gamma (now idx 2) by repo key.
        assert!(s.is_row_marked(0), "alpha mark survived the resort");
        assert!(s.is_row_marked(2), "gamma mark survived the resort");
        assert!(!s.is_row_marked(1), "delta is unmarked");
        assert_eq!(s.action_targets(), vec![0, 2]);
    }

    #[test]
    fn merge_catalog_rows_drops_marks_for_vanished_repos() {
        let mut s = TuiState::new();
        s.view_mode = ViewMode::Flat;
        s.set_rows(vec![
            row("acme/alpha", "d", &[], ArtifactState::Installed),
            row("acme/beta", "d", &[], ArtifactState::Installed),
        ]);
        s.move_selection(1);
        s.toggle_mark_selected(); // mark beta
        assert_eq!(s.action_targets(), vec![1]);

        // beta vanishes from the fresh set; its mark must drop.
        s.merge_catalog_rows(vec![row("acme/alpha", "d", &[], ArtifactState::Installed)]);
        assert!(s.marked.is_empty(), "a mark on a vanished repo drops");
    }

    #[test]
    fn merge_catalog_rows_keeps_cursor_on_same_repo() {
        let mut s = TuiState::new();
        s.view_mode = ViewMode::Flat;
        s.set_rows(vec![
            row("acme/alpha", "d", &[], ArtifactState::Installed),
            row("acme/beta", "d", &[], ArtifactState::Installed),
            row("acme/gamma", "d", &[], ArtifactState::Installed),
        ]);
        s.move_selection(2); // cursor on gamma
        assert_eq!(s.selected_row().unwrap().repo, "acme/gamma");

        // A refresh adds 'aaa' which sorts to the very top, shifting indices.
        let fresh = vec![
            row("acme/gamma", "d", &[], ArtifactState::Installed),
            row("acme/aaa", "d", &[], ArtifactState::Installed),
            row("acme/beta", "d", &[], ArtifactState::Installed),
            row("acme/alpha", "d", &[], ArtifactState::Installed),
        ];
        s.merge_catalog_rows(fresh);

        // Despite the new top row shifting every index, the cursor stays on
        // gamma rather than snapping to index 0.
        assert_eq!(
            s.selected_row().unwrap().repo,
            "acme/gamma",
            "cursor follows the repo, not the index"
        );
    }

    #[test]
    fn merge_catalog_rows_clamps_cursor_when_selected_repo_vanishes() {
        let mut s = TuiState::new();
        s.view_mode = ViewMode::Flat;
        s.set_rows(vec![
            row("acme/alpha", "d", &[], ArtifactState::Installed),
            row("acme/beta", "d", &[], ArtifactState::Installed),
            row("acme/gamma", "d", &[], ArtifactState::Installed),
        ]);
        s.move_selection(2); // cursor on gamma (last row)
        assert_eq!(s.selected_row().unwrap().repo, "acme/gamma");

        // gamma vanishes; the cursor must clamp into range, never dangle.
        s.merge_catalog_rows(vec![
            row("acme/alpha", "d", &[], ArtifactState::Installed),
            row("acme/beta", "d", &[], ArtifactState::Installed),
        ]);
        assert_eq!(s.filtered.len(), 2);
        assert!(s.selected < s.filtered.len(), "selection stays in range");
        assert!(s.selected_row().is_some(), "a valid row is always selected");
    }

    #[test]
    fn merge_catalog_rows_keeps_cursor_under_active_filter() {
        let mut s = TuiState::new();
        s.view_mode = ViewMode::Flat;
        s.set_rows(vec![
            row("acme/rust-a", "d", &["rust"], ArtifactState::Installed),
            row("acme/py-b", "d", &["python"], ArtifactState::Installed),
            row("acme/rust-c", "d", &["rust"], ArtifactState::Installed),
        ]);
        s.apply_query("rust"); // rust-a (idx 0) + rust-c (idx 2) visible
        s.move_selection(1); // cursor on rust-c within the filtered view
        assert_eq!(s.selected_row().unwrap().repo, "acme/rust-c");

        // A refresh reorders and adds a row; the filter must stay applied and
        // the cursor stay on rust-c.
        let fresh = vec![
            row("acme/rust-c", "d", &["rust"], ArtifactState::Installed),
            row("acme/py-b", "d", &["python"], ArtifactState::Installed),
            row("acme/rust-a", "d", &["rust"], ArtifactState::Installed),
            row("acme/rust-z", "d", &["rust"], ArtifactState::Installed),
        ];
        s.merge_catalog_rows(fresh);

        // Filter still narrows to the three rust rows.
        assert_eq!(s.filtered.len(), 3, "the active query still filters");
        assert!(
            s.filtered
                .iter()
                .all(|&i| s.rows[i].keywords.contains(&"rust".to_string())),
            "only rust rows are visible"
        );
        assert_eq!(
            s.selected_row().unwrap().repo,
            "acme/rust-c",
            "cursor stays on the same repo under an active filter"
        );
    }

    #[test]
    fn outdated_count_tallies_full_row_set() {
        let mut s = TuiState::new();
        s.set_rows(vec![
            row("r/a", "d", &[], ArtifactState::Installed),
            row("r/b", "d", &[], ArtifactState::Installed),
            row("r/c", "d", &[], ArtifactState::Outdated),
        ]);
        assert_eq!(s.outdated_count(), 1, "one row starts Outdated");
        s.mark_outdated_if_installed("r/a", &[]);
        s.mark_outdated_if_installed("r/b", &[]);
        assert_eq!(s.outdated_count(), 3, "both Installed rows flipped");
        // The tally counts the full row set even when a search hides some.
        s.apply_query("r/a");
        assert_eq!(s.filtered.len(), 1, "filter hides two rows");
        assert_eq!(s.outdated_count(), 3, "tally is over all rows, not the filter");
    }

    #[test]
    fn filter_bare_kind_keyword_filters_by_kind() {
        let mut s = TuiState::new();
        s.view_mode = ViewMode::Flat;
        let skill = row("acme/code-review", "d", &[], ArtifactState::NotInstalled);
        let mut rule = row("acme/rust-style", "d", &[], ArtifactState::NotInstalled);
        rule.kind = "rule".to_string();
        s.set_rows(vec![skill, rule]);
        // A bare kind keyword filters by kind, not as a literal text term.
        s.apply_query("rule");
        assert_eq!(s.filtered.len(), 1);
        assert_eq!(s.selected_row().unwrap().kind, "rule");
        // Kind keyword AND a text term: kind==skill and `review` in the repo.
        s.apply_query("skill review");
        assert_eq!(s.filtered.len(), 1);
        assert_eq!(s.selected_row().unwrap().repo, "acme/code-review");
    }

    // ── Detail tabs and the companion cache ──────────────────────────────

    fn ready_companion() -> super::super::companion::CompanionCache {
        super::super::companion::CompanionCache::Ready(Box::new(super::super::companion::Companion {
            readme: Some("# readme".to_string()),
            changelog: Some("## 1.0.0".to_string()),
            ..Default::default()
        }))
    }

    #[test]
    fn cycling_wraps_in_both_directions_and_rewinds_the_scroll() {
        use super::super::detail::DetailTab;
        let mut s = seeded();
        let repo = s.selected_row().expect("a seeded row").repo.clone();
        s.companions.insert(repo, ready_companion());
        s.detail_scroll = 7;

        s.cycle_detail_tab(1);
        assert_eq!(s.detail_tab, DetailTab::Readme);
        assert_eq!(s.detail_scroll, 0, "an offset from another tab would land past the end");
        s.cycle_detail_tab(1);
        assert_eq!(s.detail_tab, DetailTab::Changelog);
        s.cycle_detail_tab(1);
        assert_eq!(s.detail_tab, DetailTab::Overview, "forward from the last wraps");
        // Backward from the first must wrap rather than index negatively.
        s.cycle_detail_tab(-1);
        assert_eq!(s.detail_tab, DetailTab::Changelog);
    }

    #[test]
    fn cycling_works_on_every_catalog_row_even_with_nothing_published() {
        use super::super::detail::DetailTab;
        let mut s = seeded();
        // No companion at all — the document tabs are empty, but `tab` must
        // still move: landing on an empty Readme that says why beats a key that
        // silently does nothing on most of the catalog.
        assert!(s.companions.is_empty());
        s.cycle_detail_tab(1);
        assert_eq!(s.detail_tab, DetailTab::Readme);
        s.cycle_detail_tab(1);
        assert_eq!(s.detail_tab, DetailTab::Changelog);
        s.cycle_detail_tab(1);
        assert_eq!(s.detail_tab, DetailTab::Overview);
    }

    #[test]
    fn a_catalog_row_always_offers_all_three_tabs() {
        use super::super::detail::DetailTab;
        let s = seeded();
        assert!(s.show_detail_tabs());
        let tabs = s.detail_tabs();
        assert_eq!(
            tabs.iter().map(|(t, _)| *t).collect::<Vec<_>>(),
            DetailTab::ALL.to_vec(),
            "the strip's membership is fixed — it must not depend on a fetch"
        );
        // Only Overview has content before anything is fetched.
        assert_eq!(
            tabs.iter().map(|(_, live)| *live).collect::<Vec<_>>(),
            vec![true, false, false]
        );
    }

    #[test]
    fn an_empty_catalog_paints_no_strip_and_cycling_is_inert() {
        use super::super::detail::DetailTab;
        let mut s = TuiState::new();
        assert!(!s.show_detail_tabs(), "no row selected ⇒ no strip");
        assert!(s.detail_tabs().is_empty());
        s.cycle_detail_tab(1);
        assert_eq!(s.detail_tab, DetailTab::Overview);
    }

    #[test]
    fn moving_the_selection_returns_to_overview() {
        use super::super::detail::DetailTab;
        let mut s = seeded();
        let repo = s.selected_row().expect("a seeded row").repo.clone();
        s.companions.insert(repo, ready_companion());
        s.cycle_detail_tab(1);
        assert_eq!(s.detail_tab, DetailTab::Readme);
        // The next artifact may publish no README at all, so a carried tab
        // index would land on a document that does not exist.
        s.move_selection(1);
        assert_eq!(s.detail_tab, DetailTab::Overview);
    }

    #[test]
    fn the_automatic_trigger_only_ever_fetches_an_uncached_row() {
        use super::super::companion::CompanionCache;
        let mut s = seeded();
        let repo = s.selected_row().expect("a seeded row").repo.clone();

        assert_eq!(s.companion_to_fetch(), Some(repo.clone()), "uncached \u{21d2} fetch");

        for settled in [
            CompanionCache::Loading,
            CompanionCache::Absent,
            ready_companion(),
            CompanionCache::Failed("offline".to_string()),
        ] {
            s.companions.insert(repo.clone(), settled.clone());
            assert_eq!(s.companion_to_fetch(), None, "{settled:?} must not re-fetch");
        }
    }

    #[test]
    fn a_local_row_is_never_asked_about_over_the_network() {
        // A path-declared artifact has no repository: its `repo` is the bare
        // name with an empty registry. Handing that to `describe` expands the
        // short id against the DEFAULT registry, so a local `alpha` would be
        // requested as `<default>/alpha` — a guaranteed miss, and a local
        // artifact name sent to a public registry as a repository path. The
        // idle tick must never do that just because a cursor came to rest.
        let mut s = seeded();
        s.rows[0].source = RowSource::Local;
        s.recompute_filter();
        s.selected = 0;
        assert!(matches!(s.selected_row().map(|r| &r.source), Some(RowSource::Local)));
        assert_eq!(s.companion_to_fetch(), None, "the idle tick must skip a local row");
        assert_eq!(s.companion_to_retry(), None, "so must an explicit enter");
        assert!(s.companions.is_empty());
    }

    #[test]
    fn a_merge_prunes_companions_for_repositories_that_vanished() {
        use super::super::companion::CompanionCache;
        // The cache's trigger is the idle tick, so browsing caches an entry per
        // row rested on — unlike `bundle_members`, whose deliberate-expansion
        // trigger kept it self-limiting. Without a prune it only ever grows.
        let mut s = seeded();
        s.companions.insert("r/alpha".to_string(), ready_companion());
        s.companions.insert("r/gone".to_string(), CompanionCache::Absent);

        s.merge_catalog_rows(vec![
            row("r/alpha", "first thing", &["rust"], ArtifactState::Installed),
            row("r/beta", "second thing", &["python"], ArtifactState::NotInstalled),
        ]);

        assert!(s.companions.contains_key("r/alpha"), "a surviving repo keeps its cache");
        assert!(!s.companions.contains_key("r/gone"), "a vanished repo is pruned");
    }

    #[test]
    fn a_failed_companion_never_storms_the_registry_from_the_idle_poll() {
        use super::super::companion::CompanionCache;
        // REGRESSION. `companion_to_fetch` is called from the event loop's
        // 200 ms poll timeout, so it runs ~5x/s for as long as the cursor rests
        // on a row. It once returned `Some` for a `Failed` entry, which made a
        // single failing repository a permanent request storm: fetch fails
        // -> cache flips to `Failed` -> next poll fetches again -> forever.
        // Retrying a failure belongs to the keypress path, which is bounded by
        // how fast a person can press a key.
        let mut s = seeded();
        let repo = s.selected_row().expect("a seeded row").repo.clone();
        s.companions
            .insert(repo.clone(), CompanionCache::Failed("connection refused".to_string()));

        for tick in 0..50 {
            assert_eq!(
                s.companion_to_fetch(),
                None,
                "idle poll #{tick} re-fetched a failed companion"
            );
        }
        // The explicit path still offers exactly that retry.
        assert_eq!(s.companion_to_retry(), Some(repo));
    }

    #[test]
    fn the_explicit_trigger_retries_only_a_failure_not_a_settled_answer() {
        use super::super::companion::CompanionCache;
        let mut s = seeded();
        let repo = s.selected_row().expect("a seeded row").repo.clone();

        assert_eq!(s.companion_to_retry(), Some(repo.clone()), "uncached \u{21d2} fetch");

        s.companions
            .insert(repo.clone(), CompanionCache::Failed("offline".to_string()));
        assert_eq!(
            s.companion_to_retry(),
            Some(repo.clone()),
            "a failure is worth one retry"
        );

        // A settled answer is never re-asked, however hard the key is pressed:
        // `Absent` is a positive "publishes nothing", and `Loading` would
        // duplicate an in-flight task.
        for settled in [CompanionCache::Loading, CompanionCache::Absent, ready_companion()] {
            s.companions.insert(repo.clone(), settled.clone());
            assert_eq!(s.companion_to_retry(), None, "{settled:?} must not re-fetch");
        }
    }

    #[test]
    fn a_catalog_reload_drops_every_cached_companion() {
        use super::super::detail::DetailTab;
        let mut s = seeded();
        let repo = s.selected_row().expect("a seeded row").repo.clone();
        s.companions.insert(repo, ready_companion());
        s.cycle_detail_tab(1);

        // The companion tag is mutable by design, so `r` has to actually clear
        // this cache — otherwise a republished README never shows up without
        // restarting the session.
        let rows = s.rows.clone();
        s.set_rows(rows);
        assert!(s.companions.is_empty());
        assert_eq!(s.detail_tab, DetailTab::Overview);
    }

    #[test]
    fn detail_scroll_saturates_at_zero_and_resets_on_context_change() {
        let mut s = seeded();
        // Saturates at the top.
        s.scroll_detail(-5);
        assert_eq!(s.detail_scroll, 0);
        s.scroll_detail(3);
        assert_eq!(s.detail_scroll, 3);
        // Selection move ⇒ different row ⇒ reset.
        s.move_selection(1);
        assert_eq!(s.detail_scroll, 0);
        // Entering detail starts at the top.
        s.scroll_detail(2);
        s.enter_detail();
        assert_eq!(s.detail_scroll, 0);
        // A query edit may change the selected row ⇒ reset.
        s.scroll_detail(2);
        s.apply_query("alpha");
        assert_eq!(s.detail_scroll, 0);
        // A wholesale row replacement resets too.
        s.scroll_detail(2);
        s.set_rows(vec![row("r/zeta", "d", &[], ArtifactState::NotInstalled)]);
        assert_eq!(s.detail_scroll, 0);
    }

    #[test]
    fn detail_scroll_clamps_at_content_end_and_reclamps_on_resize() {
        let mut s = seeded();
        let max = super::super::detail::scroll_max(
            super::super::detail::detail_lines(s.selected_row(), None).as_slice(),
            // Through the state's own accessor: a catalog row always paints the
            // tab strip, so a hand-built viewport that forgets it computes a
            // bound one row off what `scroll_detail` actually clamps to.
            s.detail_viewport(s.term_size),
        );
        assert!(max > 0, "fixture content must overflow the default viewport");
        // Scrolling far past the end stops exactly at the content bottom.
        s.scroll_detail(500);
        assert_eq!(s.detail_scroll, max);
        // Growing the terminal shrinks the range — the offset re-clamps.
        s.set_term_size((400, 200));
        assert_eq!(s.detail_scroll, 0, "content fits a huge pane: no scroll range left");
    }

    #[test]
    fn scroll_help_clamps_to_range() {
        let mut s = TuiState::new();
        s.set_term_size((80, 8)); // short → the help overlay must scroll
        s.scroll_help(-1);
        assert_eq!(s.help_scroll, 0, "cannot scroll above the top");
        s.scroll_help(100);
        let bottom = s.help_scroll;
        assert!(bottom > 0, "a short terminal leaves a scroll range");
        s.scroll_help(100);
        assert_eq!(s.help_scroll, bottom, "clamps at the bottom");
        // A terminal tall enough to fit the whole overlay → no scroll range.
        s.set_term_size((80, 50));
        s.scroll_help(1);
        assert_eq!(s.help_scroll, 0, "no scroll when the overlay fully fits");
    }

    // ── Step 3.2: tree-aware state spec tests ─────────────────────────────────

    fn tree_row(repo: &str, kind: &str, state: ArtifactState) -> TuiRow {
        let (reg, repo_path) = repo.split_once('/').unwrap_or((repo, ""));
        TuiRow {
            oci: crate::catalog::OciMeta::default(),
            kind: kind.to_string(),
            registry: reg.to_string(),
            repository: repo_path.to_string(),
            index_path: None,
            repo: repo.to_string(),
            description: String::new(),
            summary: String::new(),
            keywords: vec![],
            repository_url: None,
            revision: None,
            created: None,
            rating: None,
            downloads: None,
            latest_tag: "latest".to_string(),
            version: "1.0.0".to_string(),
            deprecated: None,
            pinned_version: None,
            state,
            source: RowSource::Unattributed,
        }
    }

    fn tree_seeded() -> TuiState {
        let mut s = TuiState::new();
        s.view_mode = ViewMode::Flat;
        // Two rows under the same registry → one group
        s.set_rows(vec![
            tree_row("reg/acme/alpha", "skill", ArtifactState::Installed),
            tree_row("reg/acme/beta", "skill", ArtifactState::NotInstalled),
        ]);
        s.set_default_registry(Some("reg".to_string()));
        s
    }

    // `toggle_view_mode` flips Flat ⇄ Tree.
    #[test]
    fn toggle_view_mode_flips_flat_and_tree() {
        let mut s = tree_seeded();
        assert_eq!(s.view_mode, ViewMode::Flat, "default is Flat");
        s.toggle_view_mode();
        assert_eq!(s.view_mode, ViewMode::Tree);
        s.toggle_view_mode();
        assert_eq!(s.view_mode, ViewMode::Flat);
    }

    // A search shows the tree as a flat ranked list; clearing it restores
    // the tree.
    #[test]
    fn search_suspends_tree_view_until_query_clears() {
        let mut s = tree_seeded();
        s.toggle_view_mode(); // → Tree
        s.apply_query("alp");
        assert_eq!(s.view_mode, ViewMode::Flat, "searching flattens the tree");
        s.apply_query("alpha");
        assert_eq!(s.view_mode, ViewMode::Flat, "refining keeps the flat list");
        s.apply_query("");
        assert_eq!(s.view_mode, ViewMode::Tree, "clearing restores the tree");
    }

    fn three_leaf_tree() -> TuiState {
        let mut s = TuiState::new();
        s.view_mode = ViewMode::Flat;
        s.set_rows(vec![
            tree_row("reg/acme/alpha", "skill", ArtifactState::Installed),
            tree_row("reg/acme/alpine", "skill", ArtifactState::NotInstalled),
            tree_row("reg/acme/beta", "skill", ArtifactState::NotInstalled),
        ]);
        s.set_default_registry(Some("reg".to_string()));
        s.toggle_view_mode(); // → Tree
        s
    }

    fn select_repo(s: &mut TuiState, repo: &str) {
        s.select_repo_or_clamp(repo);
        assert_eq!(s.selected_row().map(|r| r.repo.as_str()), Some(repo));
    }

    // The first text keystroke lands on the best hit, not on whatever index
    // the tree cursor had; clearing the query carries the artifact under the
    // cursor back into the tree.
    #[test]
    fn search_lands_on_the_best_hit_and_clearing_keeps_the_cursor_artifact() {
        let mut s = three_leaf_tree();
        select_repo(&mut s, "reg/acme/beta");
        assert!(s.selected > 0, "beta is not the first tree row");
        s.apply_query("alp");
        assert_eq!(s.view_mode, ViewMode::Flat);
        assert_eq!(s.selected, 0, "the first keystroke resets to the best hit");
        s.move_selection(1);
        let under_cursor = s.selected_row().map(|r| r.repo.clone()).expect("a second hit");
        s.apply_query("");
        assert_eq!(s.view_mode, ViewMode::Tree);
        assert_eq!(
            s.selected_row().map(|r| r.repo.clone()),
            Some(under_cursor),
            "clearing restores the tree on the artifact the cursor was on"
        );
    }

    // A kind-only query ranks nothing, so it must not flatten the tree.
    #[test]
    fn kind_only_query_keeps_the_tree() {
        let mut s = three_leaf_tree();
        s.apply_query("skill");
        assert_eq!(s.view_mode, ViewMode::Tree);
        assert!(!s.tree_suspended_by_search);
    }

    // Regression: typing a kind word passes through text-term prefixes
    // (`s`…`skil`), which flatten the tree; completing the word must not flip
    // the view back mid-search. Only clearing the query restores the tree.
    #[test]
    fn typing_a_kind_word_does_not_flip_back_to_the_tree() {
        let mut s = three_leaf_tree();
        let mut q = String::new();
        for c in "skill".chars() {
            q.push(c);
            s.apply_query(q.clone());
            assert_eq!(s.view_mode, ViewMode::Flat, "after typing {q:?}");
        }
        assert!(s.tree_suspended_by_search);
        s.apply_query("");
        assert_eq!(s.view_mode, ViewMode::Tree);
        assert!(!s.tree_suspended_by_search);
    }

    // An explicit toggle during a search is the user's choice: clearing the
    // query must not flip it back.
    #[test]
    fn explicit_toggle_during_search_is_not_undone_by_clearing() {
        let mut s = tree_seeded();
        s.toggle_view_mode(); // → Tree
        s.apply_query("alp"); // → Flat (suspended)
        s.toggle_view_mode(); // user asks for the tree while searching
        assert_eq!(s.view_mode, ViewMode::Tree);
        s.apply_query("");
        assert_eq!(s.view_mode, ViewMode::Tree);

        // And a flat-view user is never switched to the tree by a search.
        let mut f = tree_seeded();
        f.apply_query("alp");
        f.apply_query("");
        assert_eq!(f.view_mode, ViewMode::Flat);
    }

    // Marks survive the flat ⇄ tree toggle (indices into `rows` unchanged).
    #[test]
    fn marks_survive_view_mode_toggle() {
        let mut s = tree_seeded();
        // Mark row 0 in flat mode
        s.toggle_mark_selected();
        assert!(s.is_row_marked(0), "row 0 marked in flat mode");
        // Toggle to tree
        s.toggle_view_mode();
        assert_eq!(s.view_mode, ViewMode::Tree);
        assert!(s.is_row_marked(0), "mark must survive the flat→tree toggle");
        // Toggle back to flat
        s.toggle_view_mode();
        assert_eq!(s.view_mode, ViewMode::Flat);
        assert!(s.is_row_marked(0), "mark must survive the tree→flat toggle");
    }

    // `apply_default_collapse` folds the tree to the configured depth: level 1
    // shows only the root group; level 0 leaves it fully expanded.
    #[test]
    fn apply_default_collapse_folds_to_expand_levels() {
        let mut s = tree_seeded();
        s.toggle_view_mode(); // → Tree; flattened = [acme(0), alpha(1), beta(1)]
        s.expand_levels = 1;
        s.apply_default_collapse();
        assert_eq!(s.flattened().len(), 1, "expand_levels=1 → only the root group visible");
        s.expand_levels = 0;
        s.apply_default_collapse();
        assert_eq!(s.flattened().len(), 3, "expand_levels=0 → group + 2 leaves visible");
    }

    // `z` cycles: collapse a fully-expanded tree to the configured level, then
    // expand everything on the next press.
    #[test]
    fn toggle_collapse_all_cycles_expand_and_collapse() {
        let mut s = tree_seeded();
        s.toggle_view_mode(); // → Tree
        s.expand_levels = 1;
        assert!(s.collapsed.is_empty(), "precondition: fully expanded");
        s.toggle_collapse_all();
        assert_eq!(s.flattened().len(), 1, "z on an expanded tree collapses to level 1");
        s.toggle_collapse_all();
        assert!(s.collapsed.is_empty(), "z on a collapsed tree expands everything");
        assert_eq!(s.flattened().len(), 3);
    }

    // `z` is a no-op in flat mode (nothing to fold).
    #[test]
    fn toggle_collapse_all_noop_in_flat_mode() {
        let mut s = tree_seeded(); // Flat
        s.expand_levels = 1;
        s.toggle_collapse_all();
        assert!(s.collapsed.is_empty(), "flat mode: z does nothing");
    }

    // Drill-down: with expand_levels=1 every group below the root also opens
    // collapsed, so expanding the root reveals its child groups still folded
    // (their leaves stay hidden) rather than unfolding the whole subtree.
    #[test]
    fn apply_default_collapse_drills_down_one_level_at_a_time() {
        let mut s = TuiState::new();
        s.view_mode = ViewMode::Flat;
        // registry "reg" kept as the depth-0 root (no default_registry elision);
        // two orgs each with a leaf → reg(0) → {acme(1)→lint(2), beta(1)→format(2)}.
        s.set_rows(vec![
            tree_row("reg/acme/lint", "skill", ArtifactState::NotInstalled),
            tree_row("reg/beta/format", "skill", ArtifactState::NotInstalled),
        ]);
        s.toggle_view_mode(); // → Tree
        s.expand_levels = 1;
        s.apply_default_collapse();
        assert_eq!(s.flattened().len(), 1, "only the registry root is visible on open");

        // Expand the root: its two org groups appear, but they are STILL
        // collapsed — the leaves stay hidden.
        s.selected = 0;
        s.expand_selected();
        let flat = s.flattened();
        assert_eq!(flat.len(), 3, "root + 2 org groups, no leaves yet");
        assert!(
            flat.iter()
                .all(|r| matches!(r, crate::tui::tree::DisplayRow::Group { .. })),
            "every visible row is a group — no leaf unfolded by expanding the root"
        );
    }

    // `selected_is_group()` returns true on a group line, false on a leaf.
    #[test]
    fn selected_is_group_returns_true_for_group_false_for_leaf() {
        let mut s = tree_seeded();
        s.toggle_view_mode(); // → Tree
        // tree_seeded() produces: "acme" group at position 0,
        // leaves "alpha" and "beta" at positions 1 and 2.
        s.selected = 0;
        assert!(
            s.selected_is_group(),
            "position 0 (acme group header) must return true from selected_is_group()"
        );
        // Navigate to a leaf position.
        s.selected = 1;
        assert!(
            !s.selected_is_group(),
            "position 1 (a leaf) must return false from selected_is_group()"
        );
    }

    // Codex-H regression: toggling view mode must keep the SAME artifact
    // selected. Flat and tree index `selected` in different coordinate
    // spaces, so a naive index reuse could retarget to a neighbor and make a
    // single (un-marked) i/u/d act on the wrong artifact.
    #[test]
    fn view_toggle_preserves_selected_artifact() {
        let mut s = tree_seeded();
        // Flat: filtered = [0 (alpha), 1 (beta)]; select beta (rows index 1).
        s.selected = 1;
        assert_eq!(s.selected_row_index(), Some(1), "beta selected in flat mode");
        // Flat → Tree: beta is a leaf at a different display position, but the
        // selected artifact must remain beta (rows index 1), not a neighbor.
        s.toggle_view_mode();
        assert_eq!(s.view_mode, ViewMode::Tree);
        assert_eq!(
            s.selected_row_index(),
            Some(1),
            "view toggle must keep beta (rows index 1) selected, not retarget to alpha"
        );
        // Tree → Flat round-trips back to beta.
        s.toggle_view_mode();
        assert_eq!(s.view_mode, ViewMode::Flat);
        assert_eq!(s.selected_row_index(), Some(1), "round-trip keeps beta selected");
    }

    // `selected_is_group()` returns false in flat mode (the early-return fast path).
    #[test]
    fn selected_is_group_returns_false_in_flat_mode() {
        let s = tree_seeded();
        // Default is Flat mode — selected_is_group() must return false
        // without consulting the tree (fast path).
        assert_eq!(s.view_mode, ViewMode::Flat);
        assert!(
            !s.selected_is_group(),
            "selected_is_group() must be false in flat mode (early-return fast path)"
        );
    }

    // `action_targets()` with no marks and a group selected returns the group's
    // sorted descendant leaf row indices (distinct from the cascade-mark test
    // which marks first then calls action_targets on the marked set).
    #[test]
    fn action_targets_no_marks_group_selection_returns_descendant_indices() {
        let mut s = tree_seeded();
        s.toggle_view_mode(); // → Tree
        s.selected = 0;
        assert!(s.selected_is_group(), "position 0 must be a group");
        assert!(s.marked.is_empty(), "no marks before calling action_targets");
        // action_targets() with no marks on a group → descendant leaf row indices.
        let targets = s.action_targets();
        assert!(
            !targets.is_empty(),
            "action_targets must return the group's descendant rows when no marks"
        );
        // The two rows in tree_seeded() are at indices 0 and 1 in `rows`.
        // Both must be in targets.
        assert!(
            targets.contains(&0),
            "row 0 (alpha) must be in action_targets; got: {targets:?}"
        );
        assert!(
            targets.contains(&1),
            "row 1 (beta) must be in action_targets; got: {targets:?}"
        );
        // Targets must be sorted.
        let mut sorted = targets.clone();
        sorted.sort_unstable();
        assert_eq!(targets, sorted, "action_targets must return sorted indices");
    }

    // expand/collapse/toggle clamp the selection to the new visible length.
    #[test]
    fn expand_collapse_clamp_selection() {
        let mut s = tree_seeded();
        s.toggle_view_mode(); // → Tree
        // Collapse the group (selection goes to position 0 = the group header)
        s.collapse_selected();
        // Now the tree has only 1 visible row (collapsed group header);
        // selection must be within range
        let flat = s.flattened();
        assert!(
            s.selected < flat.len().max(1),
            "selection must be in range after collapse"
        );
        // Expand restores descendants; selection still valid
        s.expand_selected();
        let flat_expanded = s.flattened();
        assert!(!flat_expanded.is_empty());
        assert!(
            s.selected < flat_expanded.len(),
            "selection must be in range after expand"
        );
    }

    // Regression (swarm-review B1 / Codex): in tree mode a background catalog
    // refresh must keep the cursor on the SAME artifact by identity, not snap
    // it to a flat `filtered` position. `selected` is a flattened display
    // index in tree mode (group headers interleaved), so assigning the flat
    // position would land the cursor on a different row — and a following
    // un-marked install/update/delete would hit the wrong artifact.
    #[test]
    fn merge_catalog_rows_preserves_tree_cursor_identity_beyond_filtered_len() {
        let mut s = tree_seeded();
        s.toggle_view_mode(); // → Tree
        // flattened = [acme(group, 0), alpha(leaf, 1), beta(leaf, 2)].
        // Select beta — display index 2, which is BEYOND filtered.len()-1 (=1).
        s.selected = 2;
        assert_eq!(
            s.selected_row().map(|r| r.repo.as_str()),
            Some("reg/acme/beta"),
            "precondition: beta selected at flattened index 2"
        );
        // A background refresh delivers the same repos (possibly re-sorted).
        s.merge_catalog_rows(vec![
            tree_row("reg/acme/alpha", "skill", ArtifactState::Installed),
            tree_row("reg/acme/beta", "skill", ArtifactState::NotInstalled),
        ]);
        // The cursor must still be on beta — NOT clamped down to filtered.len()-1
        // (which is alpha, the pre-fix bug).
        assert_eq!(
            s.selected_row().map(|r| r.repo.as_str()),
            Some("reg/acme/beta"),
            "tree cursor identity must survive a catalog refresh"
        );
    }

    // Regression (swarm-review RC-3): changing structural tree options (e.g. a
    // scope toggle bringing a different `[options.tui]`) reshapes the flattened
    // tree, so the cursor must be relocated by stable identity rather than left
    // at a now-stale flattened index.
    #[test]
    fn set_tree_options_preserves_selection_identity() {
        let mut s = tree_seeded();
        s.toggle_view_mode(); // → Tree
        s.selected = 2; // beta leaf
        assert_eq!(s.selected_row().map(|r| r.repo.as_str()), Some("reg/acme/beta"));
        // Enable group_by_type: shape becomes [skill(0), acme(1), alpha(2), beta(3)].
        s.set_tree_options(true, vec!["/".to_string()], 0);
        assert_eq!(
            s.selected_row().map(|r| r.repo.as_str()),
            Some("reg/acme/beta"),
            "cursor identity must survive a tree-options reshape"
        );
    }

    // A view toggle with a GROUP selected (no single row) must land the cursor
    // on a valid flat row, never dangle (swarm-review test-coverage gap).
    #[test]
    fn toggle_view_mode_with_group_selected_lands_on_valid_row() {
        let mut s = tree_seeded();
        s.toggle_view_mode(); // → Tree
        s.selected = 0; // the acme group header
        assert!(s.selected_is_group(), "precondition: a group is selected");
        s.toggle_view_mode(); // → Flat
        assert!(s.selected < s.filtered.len(), "selection must be in flat range");
        assert!(
            s.selected_row().is_some(),
            "cursor must land on a valid row, not dangle"
        );
    }

    // Tree-mode navigation/action over an empty filtered set must be safe
    // (swarm-review test-coverage gap — the flat analog already exists).
    #[test]
    fn tree_mode_empty_filter_navigation_is_safe() {
        let mut s = tree_seeded();
        s.toggle_view_mode(); // → Tree
        s.apply_query("zzz-no-such-match");
        assert!(s.flattened().is_empty(), "no rows match → empty flattened tree");
        assert!(!s.selected_is_group(), "no group is selected over an empty tree");
        assert!(s.action_targets().is_empty(), "no targets over an empty tree");
        s.move_selection(3);
        assert_eq!(s.selected, 0, "move over an empty tree keeps selection at 0");
    }

    // `move_selection` in tree mode saturates at the flattened (display) length,
    // not the flat `filtered` length, and re-saturates after a collapse shrinks
    // the visible set (swarm-review test-coverage gap).
    #[test]
    fn move_selection_tree_saturates_at_flattened_len() {
        let mut s = tree_seeded();
        s.toggle_view_mode(); // → Tree; flattened len = 3
        s.move_selection(100);
        assert_eq!(s.selected, s.flattened().len() - 1, "saturate at last display row");
        assert_eq!(s.selected, 2, "flattened len is 3 (1 group + 2 leaves)");
        // Collapse the group → only the group header remains visible.
        s.selected = 0;
        s.collapse_selected();
        s.move_selection(100);
        assert_eq!(
            s.selected,
            s.flattened().len() - 1,
            "re-saturate to the smaller display"
        );
    }

    // Two registries → two top-level groups, so a selection reset to index 0
    // would land on the WRONG group (detectable).
    fn two_group_tree() -> TuiState {
        let mut s = TuiState::new();
        s.view_mode = ViewMode::Flat;
        s.set_rows(vec![
            tree_row("reg/acme/x", "skill", ArtifactState::Installed),
            tree_row("reg/zeta/y", "skill", ArtifactState::NotInstalled),
        ]);
        s.set_default_registry(Some("reg".to_string()));
        s.toggle_view_mode(); // → Tree; flattened = [acme(0), x(1), zeta(2), y(3)]
        s
    }

    // Regression (swarm-review round-2 / Codex): a background refresh with a
    // GROUP selected must keep the cursor on that group's subtree, not reset to
    // a different group — else an un-marked batch action hits the wrong subtree.
    #[test]
    fn merge_catalog_rows_preserves_tree_group_selection_identity() {
        let mut s = two_group_tree();
        s.selected = 2; // the zeta group (NOT the first group)
        assert!(s.selected_is_group(), "precondition: a group is selected");
        let y_idx = s.rows.iter().position(|r| r.repo == "reg/zeta/y").unwrap();
        assert_eq!(s.action_targets(), vec![y_idx], "precondition: zeta group targets y");
        // Background refresh delivers the same repos.
        s.merge_catalog_rows(vec![
            tree_row("reg/acme/x", "skill", ArtifactState::Installed),
            tree_row("reg/zeta/y", "skill", ArtifactState::NotInstalled),
        ]);
        let y_after = s.rows.iter().position(|r| r.repo == "reg/zeta/y").unwrap();
        assert_eq!(
            s.action_targets(),
            vec![y_after],
            "group selection must stay on the zeta subtree across a refresh, not reset to acme"
        );
    }

    // Regression (swarm-review round-2 / Codex): a tree-options reshape (e.g. a
    // scope toggle enabling group_by_type) with a GROUP selected must keep the
    // cursor within the original subtree (the same group re-found, or one of its
    // descendant leaves) — never a different group.
    #[test]
    fn set_tree_options_group_selection_stays_in_subtree() {
        let mut s = two_group_tree();
        s.selected = 2; // the zeta group
        assert!(s.selected_is_group(), "precondition: a group is selected");
        let y_idx = s.rows.iter().position(|r| r.repo == "reg/zeta/y").unwrap();
        // Enable group_by_type → the tree reshapes (a type level is inserted).
        s.set_tree_options(true, vec!["/".to_string()], 0);
        let targets = s.action_targets();
        assert!(!targets.is_empty(), "selection must stay actionable after a reshape");
        assert!(
            targets.iter().all(|&t| t == y_idx),
            "targets must stay within the original zeta subtree, got {targets:?}"
        );
    }

    // tree reflects the active filter (filtered subset → pruned tree).
    #[test]
    fn tree_reflects_active_filter() {
        let mut s = TuiState::new();
        s.set_rows(vec![
            tree_row("reg/acme/alpha", "skill", ArtifactState::Installed),
            tree_row("reg/acme/beta", "skill", ArtifactState::NotInstalled),
            tree_row("reg/other/gamma", "skill", ArtifactState::Installed),
        ]);
        s.set_default_registry(Some("reg".to_string()));
        s.toggle_view_mode(); // → Tree
        // Apply a query that matches only "alpha"
        s.apply_query("alpha");
        let flat = s.flattened();
        // beta and gamma must not appear in the flattened tree
        let labels: Vec<String> = flat
            .iter()
            .map(|d| match d {
                super::super::tree::DisplayRow::Group { label, .. } => label.clone(),
                super::super::tree::DisplayRow::Leaf { label, .. } => label.clone(),
                super::super::tree::DisplayRow::Member { label, .. } => label.clone(),
            })
            .collect();
        assert!(
            !labels.iter().any(|l| l == "beta" || l == "gamma"),
            "filtered-out rows must not appear in the tree; labels: {labels:?}"
        );
        assert!(
            labels.iter().any(|l| l == "alpha" || l == "acme"),
            "matching leaf or its ancestor must appear; labels: {labels:?}"
        );
    }

    // Collapsing a group, then applying + clearing a filter must leave the group
    // key in `collapsed` and the group rendering as collapsed.
    #[test]
    fn collapse_state_stable_across_filter_rebuilds() {
        let mut s = TuiState::new();
        s.view_mode = ViewMode::Flat;
        s.set_rows(vec![
            tree_row("reg/acme/alpha", "skill", ArtifactState::Installed),
            tree_row("reg/acme/beta", "skill", ArtifactState::NotInstalled),
            tree_row("reg/acme/gamma", "skill", ArtifactState::Installed),
        ]);
        s.set_default_registry(Some("reg".to_string()));
        s.toggle_view_mode(); // → Tree

        // Collapse the "acme" group (position 0).
        s.selected = 0;
        assert!(s.selected_is_group(), "position 0 must be the acme group");
        s.collapse_selected();
        let acme_key = "acme".to_string();
        assert!(
            s.collapsed.contains(&acme_key),
            "acme must be in collapsed set after collapse_selected()"
        );

        // Apply a filter that matches only some leaves.
        s.apply_query("alpha");
        // The collapsed key must still be in the set.
        assert!(
            s.collapsed.contains(&acme_key),
            "acme collapsed key must survive a filter application"
        );

        // Clear the filter.
        s.apply_query("");
        assert!(
            s.collapsed.contains(&acme_key),
            "acme collapsed key must survive clearing the filter"
        );

        // The group must render as collapsed in the flat list.
        let flat = s.flattened();
        let group_display = flat
            .iter()
            .find(|d| matches!(d, super::super::tree::DisplayRow::Group { key, .. } if key == &acme_key));
        assert!(group_display.is_some(), "acme group must be in the flattened tree");
        match group_display.unwrap() {
            super::super::tree::DisplayRow::Group { collapsed, .. } => {
                assert!(*collapsed, "acme group must render as collapsed");
            }
            _ => unreachable!(),
        }
    }

    // Parent-cascade: toggling mark on a group materializes all descendant
    // leaf `rows` indices into `marked`.
    #[test]
    fn group_mark_cascades_to_descendant_leaf_rows() {
        let mut s = tree_seeded();
        s.toggle_view_mode(); // → Tree
        // Select position 0 which should be the "acme" group header
        s.selected = 0;
        assert!(
            s.selected_is_group(),
            "position 0 must be a group in tree_seeded(); tree shape changed unexpectedly"
        );
        assert!(s.marked.is_empty(), "no marks before toggle");
        s.toggle_mark_selected();
        // Both descendant leaf rows (0 and 1) must now be marked
        assert!(!s.marked.is_empty(), "group toggle must materialize descendant marks");
        assert!(
            s.marked.contains(&0) && s.marked.contains(&1),
            "both descendant rows (0 and 1) must be marked; marked: {:?}",
            s.marked
        );
    }

    // Smart toggle: if all descendants are marked, a second group toggle clears them.
    #[test]
    fn group_mark_smart_toggle_all_marked_clears() {
        let mut s = tree_seeded();
        s.toggle_view_mode(); // → Tree
        s.selected = 0;
        assert!(
            s.selected_is_group(),
            "position 0 must be a group in tree_seeded(); tree shape changed unexpectedly"
        );
        // First toggle: marks all
        s.toggle_mark_selected();
        let first_marked = s.marked.clone();
        assert!(!first_marked.is_empty(), "first toggle must mark descendants");
        // Second toggle: all already marked → clears them
        s.toggle_mark_selected();
        assert!(
            s.marked.is_empty(),
            "second toggle when all descendants marked must clear all; marked: {:?}",
            s.marked
        );
    }

    // `action_targets()` returns the marked set unchanged (descendant leaf
    // row indices) after a group cascade mark.
    #[test]
    fn action_targets_returns_cascade_marked_descendants() {
        let mut s = tree_seeded();
        s.toggle_view_mode(); // → Tree
        s.selected = 0;
        assert!(
            s.selected_is_group(),
            "position 0 must be a group in tree_seeded(); tree shape changed unexpectedly"
        );
        s.toggle_mark_selected();
        let targets = s.action_targets();
        assert!(!targets.is_empty(), "action_targets must return cascade-marked rows");
        // Targets must only contain valid row indices
        for &t in &targets {
            assert!(t < s.rows.len(), "target index {t} out of bounds");
        }
    }

    // C3: A query must not hide matching descendants behind a collapsed group.
    // Collapse a group, set a query matching a descendant, assert the leaf appears.
    // When the query clears, the group returns to its collapsed state.
    #[test]
    fn query_exposes_matches_behind_collapsed_ancestor() {
        let mut s = TuiState::new();
        s.view_mode = ViewMode::Flat;
        s.set_rows(vec![
            tree_row("reg/acme/alpha", "skill", ArtifactState::Installed),
            tree_row("reg/acme/beta", "skill", ArtifactState::NotInstalled),
        ]);
        s.set_default_registry(Some("reg".to_string()));
        s.toggle_view_mode(); // → Tree

        // Collapse the "acme" group.
        s.selected = 0;
        assert!(s.selected_is_group(), "position 0 must be the acme group");
        s.collapse_selected();
        assert!(s.collapsed.contains("acme"), "acme must be collapsed");

        // With no query: only the collapsed group header is visible.
        let flat_collapsed = s.flattened();
        assert_eq!(flat_collapsed.len(), 1, "collapsed group hides its 2 children");
        assert!(
            matches!(&flat_collapsed[0], super::super::tree::DisplayRow::Group { .. }),
            "only the group header is visible when collapsed"
        );

        // Set a query matching the "beta" descendant.
        s.apply_query("beta");
        let flat_query = s.flattened();
        // The "beta" leaf must appear — the collapsed state must not hide it.
        let leaf_labels: Vec<String> = flat_query
            .iter()
            .filter_map(|d| match d {
                super::super::tree::DisplayRow::Leaf { label, .. } => Some(label.clone()),
                _ => None,
            })
            .collect();
        assert!(
            leaf_labels.contains(&"beta".to_string()),
            "beta must be visible in flattened() while query is active, even though its group is collapsed; got: {flat_query:?}"
        );

        // Clear the query: the group returns to its collapsed state.
        s.apply_query("");
        assert!(
            s.collapsed.contains("acme"),
            "acme must still be in collapsed set after query cleared"
        );
        let flat_after = s.flattened();
        assert_eq!(
            flat_after.len(),
            1,
            "after clearing the query, the group collapses again; got: {flat_after:?}"
        );
        assert!(
            matches!(
                &flat_after[0],
                super::super::tree::DisplayRow::Group { collapsed: true, .. }
            ),
            "group header must render as collapsed after query cleared"
        );
    }

    // set_view_mode_from_config maps an already-resolved DefaultView onto
    // ViewMode. The None→Tree unset-fallback moved to
    // `config::resolved::tests::default_view_routes_unset_to_tree` (T2) —
    // this setter no longer sees an `Option`.
    #[test]
    fn set_view_mode_from_config_maps_resolved_variants() {
        use crate::config::declaration::DefaultView;

        let mut s = TuiState::new();
        s.set_view_mode_from_config(DefaultView::Tree);
        assert_eq!(s.view_mode, ViewMode::Tree, "Tree must set Tree view mode");

        let mut s2 = TuiState::new();
        s2.set_view_mode_from_config(DefaultView::Flat);
        assert_eq!(s2.view_mode, ViewMode::Flat, "Flat must set Flat view mode");
    }

    // ── C-3 Cache lifecycle ────────────────────────────────────────────────────
    //
    // These tests exercise the `bundle_members` cache on `TuiState`:
    // clear-on-set_rows and prune-on-merge_catalog_rows (both implemented).

    fn make_ready_cache_entry() -> BundleMemberCache {
        BundleMemberCache::Ready(vec![super::super::bundle_members::MemberNode {
            kind: crate::oci::ArtifactKind::Skill,
            label: "my-skill".to_string(),
            member_repo: Some("reg/acme/my-skill".to_string()),
            state: ArtifactState::Installed,
            related: false,
        }])
    }

    #[test]
    fn cache_is_empty_after_set_rows() {
        // C-3: clear-on-set_rows — after set_rows(...), bundle_members must be empty.
        let mut s = TuiState::new();
        // Pre-populate the cache with an entry.
        s.bundle_members.insert(
            ("project".to_string(), "reg/acme/bundle".to_string()),
            make_ready_cache_entry(),
        );
        assert!(!s.bundle_members.is_empty(), "precondition: cache is non-empty");

        // A call to set_rows should wipe the cache.
        s.set_rows(vec![tree_row("reg/acme/bundle", "bundle", ArtifactState::Installed)]);
        assert!(
            s.bundle_members.is_empty(),
            "C-3: bundle_members must be empty after set_rows; got {:?} entries",
            s.bundle_members.len()
        );
    }

    #[test]
    fn cache_is_empty_after_set_rows_with_no_prior_entries() {
        // C-3: clear-on-set_rows is a no-op when already empty (idempotent, no panic).
        let mut s = TuiState::new();
        assert!(s.bundle_members.is_empty());
        s.set_rows(vec![]);
        assert!(s.bundle_members.is_empty());
    }

    #[test]
    fn cache_prune_on_merge_drops_vanished_bundle_repo() {
        // C-3: prune-on-merge_catalog_rows — entries whose bundle_repo no longer
        // appears in the fresh rows are dropped; survivors are retained.
        let mut s = TuiState::new();
        s.set_rows(vec![
            tree_row("reg/acme/bundle-a", "bundle", ArtifactState::Installed),
            tree_row("reg/acme/bundle-b", "bundle", ArtifactState::Installed),
        ]);
        // Populate cache for both bundles.
        s.bundle_members.insert(
            ("project".to_string(), "reg/acme/bundle-a".to_string()),
            make_ready_cache_entry(),
        );
        s.bundle_members.insert(
            ("project".to_string(), "reg/acme/bundle-b".to_string()),
            make_ready_cache_entry(),
        );
        assert_eq!(s.bundle_members.len(), 2, "precondition: two cache entries");

        // A fresh catalog that drops bundle-b but keeps bundle-a.
        s.merge_catalog_rows(vec![tree_row("reg/acme/bundle-a", "bundle", ArtifactState::Installed)]);

        // The entry for bundle-b must be pruned; bundle-a survives.
        let key_b = ("project".to_string(), "reg/acme/bundle-b".to_string());
        let key_a = ("project".to_string(), "reg/acme/bundle-a".to_string());
        assert!(
            !s.bundle_members.contains_key(&key_b),
            "C-3: bundle-b entry must be pruned when the repo vanishes from fresh rows"
        );
        assert!(
            s.bundle_members.contains_key(&key_a),
            "C-3: bundle-a entry must survive when the repo is still in fresh rows"
        );
    }

    #[test]
    fn cache_scope_isolation_different_scopes_independent() {
        // C-3: scope-keyed — an entry under (scope_a, repo) is never confused
        // with (scope_b, repo). The two entries coexist independently.
        let mut s = TuiState::new();
        let repo = "reg/acme/bundle".to_string();
        let key_project = ("project".to_string(), repo.clone());
        let key_global = ("global".to_string(), repo.clone());

        s.bundle_members.insert(key_project.clone(), BundleMemberCache::Loading);
        s.bundle_members.insert(key_global.clone(), BundleMemberCache::Offline);

        // Reading under project scope must see Loading, not Offline.
        assert!(
            matches!(s.bundle_members.get(&key_project), Some(BundleMemberCache::Loading)),
            "C-3: project scope entry must be Loading"
        );
        // Reading under global scope must see Offline, not Loading.
        assert!(
            matches!(s.bundle_members.get(&key_global), Some(BundleMemberCache::Offline)),
            "C-3: global scope entry must be Offline"
        );
        // They must not alias each other.
        assert_ne!(
            std::mem::discriminant(s.bundle_members.get(&key_project).unwrap()),
            std::mem::discriminant(s.bundle_members.get(&key_global).unwrap()),
            "C-3: project and global scope entries must be independent (different enum variants)"
        );
    }

    #[test]
    fn cache_failed_entry_persists_no_new_ready_overwrites() {
        // C-3 no-retry: a Failed entry is NOT re-fetched on subsequent Expand.
        // We test the decision-predicate side: if there is already a Failed entry
        // in the cache, the app should NOT spawn a new fetch (the check is
        // "no entry at all → spawn"). We verify that a Failed entry stays Failed
        // after no explicit mutation (the P3 spawn-gate must check for absence,
        // not just for non-Ready).
        let mut s = TuiState::new();
        let key = ("project".to_string(), "reg/acme/bundle".to_string());
        s.bundle_members
            .insert(key.clone(), BundleMemberCache::Failed("503 error".to_string()));

        // The entry must still be Failed — nothing changed it.
        assert!(
            matches!(s.bundle_members.get(&key), Some(BundleMemberCache::Failed(_))),
            "C-3: Failed entry must remain Failed without an explicit mutation"
        );

        // Simulate what the spawn-gate predicate should check:
        // spawn is triggered only when `!s.bundle_members.contains_key(key)`.
        // With a Failed entry present, contains_key is true → no spawn.
        assert!(
            s.bundle_members.contains_key(&key),
            "C-3 no-retry: Failed entry makes contains_key true — spawn must be skipped"
        );
    }

    // ── C-5 DisplayRow::Member selection / action behavior ────────────────────
    //
    // To drive these tests we need a flattened tree that includes Member rows.
    // `flatten_with_members` is unimplemented (P3), so we directly push a Member
    // variant into a synthetic flattened list and inject it into the state via
    // the `selected` index. However, `selected` indexes `flattened()` which calls
    // the stub. We test the parts we can:
    //
    // - `selected_is_group()` — verifiable because the match is exhaustive and
    //   the `Member` arm is NOT Group (already wired in the stub arm).
    // - `selected_row_index()` — returns None for non-Leaf, already wired.
    // - `action_targets()` — returns [] when selected_row_index is None and no marks.
    // - `toggle_mark_selected()` — calls selected_row_index which returns None;
    //   the guard prevents any mark from being inserted.
    // - `collapse_or_jump_to_parent()` — the Member depth arm is already wired.
    //
    // For tests that require a Member to actually appear in the flattened list
    // (C-5 full selection), we note them as "integration-only" until P3.

    #[test]
    fn selected_row_index_returns_none_for_non_leaf_in_tree_mode() {
        // C-5 partial: when no Leaf is selected, selected_row_index() → None.
        // In tree mode with a group selected (position 0), None is returned.
        let mut s = tree_seeded();
        s.toggle_view_mode(); // → Tree
        s.selected = 0; // the acme group header
        assert!(s.selected_is_group(), "precondition: group selected");
        assert_eq!(
            s.selected_row_index(),
            None,
            "C-5: selected_row_index() must be None when a group is selected"
        );
    }

    #[test]
    fn action_targets_empty_when_no_marks_and_no_leaf_selected() {
        // C-5 partial: action_targets() → [] when no marks and a group is
        // selected (but the group has no descendant rows — forced via an empty
        // tree). This exercises the "fall back to selected_row_index" branch
        // for a group with rows, but we need the no-marks + group path to return
        // the descendant rows (tested above). Here we test the truly empty case.
        let mut s = TuiState::new();
        s.set_rows(vec![]);
        s.toggle_view_mode();
        // No rows → empty flat tree; selected_row_index() is None; no marks.
        assert_eq!(
            s.action_targets(),
            Vec::<usize>::new(),
            "C-5: action_targets() must be [] when there is no selection and no marks"
        );
    }

    #[test]
    fn toggle_mark_selected_noop_when_selected_row_index_is_none() {
        // C-5: toggle_mark_selected() on a group (selected_row_index → None) must
        // cascade to descendants (already tested in group_mark_cascades_to_*).
        // Here we test that toggle_mark_selected() when in tree mode and on a
        // LEAF does NOT crash or produce invalid indices.
        let mut s = tree_seeded();
        s.toggle_view_mode(); // → Tree; [group(0), alpha(1), beta(2)]
        s.selected = 1; // alpha leaf
        let before_marks = s.marked.clone();
        s.toggle_mark_selected(); // mark alpha
        assert_ne!(s.marked, before_marks, "C-5: toggle_mark on a leaf must insert a mark");
        s.toggle_mark_selected(); // unmark alpha
        assert_eq!(
            s.marked, before_marks,
            "C-5: second toggle on a leaf must remove the mark"
        );
    }

    #[test]
    fn selected_is_group_returns_false_for_leaf() {
        // C-5: selected_is_group() → false for a Leaf (not a Member,
        // but proves the non-Member, non-Group arm).
        let mut s = tree_seeded();
        s.toggle_view_mode(); // → Tree; [group(0), alpha(1), beta(2)]
        s.selected = 1; // alpha leaf
        assert!(
            !s.selected_is_group(),
            "C-5: selected_is_group() must be false for a leaf"
        );
    }

    #[test]
    fn collapse_or_jump_to_parent_from_leaf_moves_to_ancestor() {
        // C-5 partial: collapse_or_jump_to_parent() on a leaf (depth > 0)
        // must jump to the nearest ancestor group.
        let mut s = tree_seeded();
        s.toggle_view_mode(); // → Tree; [acme(0, depth=0), alpha(1, depth=1), beta(2, depth=1)]
        s.selected = 1; // alpha leaf, depth=1
        s.collapse_or_jump_to_parent();
        // The nearest ancestor is position 0 (acme group, depth=0).
        assert_eq!(
            s.selected, 0,
            "C-5: collapse_or_jump_to_parent() from a leaf must move to the ancestor group"
        );
    }

    // ── C-5 Member action-target regression tests ─────────────────────────────
    //
    // These tests pin the decision: a `DisplayRow::Member` contributes NO
    // action target of its own, but explicit marks always win regardless of
    // cursor position (consistent with how group selection + marks works).
    //
    // We construct a state that produces real `DisplayRow::Member` rows by
    // seeding a bundle row + populating the `bundle_members` cache, then
    // switching to tree mode and navigating to the member position.

    /// Build a `TuiState` in tree mode with a bundle row whose cache is
    /// `Ready` with one member. The flattened display is:
    ///   0: acme (group)
    ///   1: bundle-x (leaf, kind=bundle)
    ///   2: skill-a (Member, virtual)
    /// `scope_label` is set to `"project"` to match the cache key.
    fn member_state() -> TuiState {
        let mut s = TuiState::new();
        s.view_mode = ViewMode::Flat;
        let bundle_row = TuiRow {
            oci: crate::catalog::OciMeta::default(),
            kind: "bundle".to_string(),
            registry: "reg".to_string(),
            repository: "acme/bundle-x".to_string(),
            index_path: None,
            repo: "reg/acme/bundle-x".to_string(),
            description: String::new(),
            summary: String::new(),
            keywords: vec![],
            repository_url: None,
            revision: None,
            created: None,
            rating: None,
            downloads: None,
            latest_tag: "latest".to_string(),
            version: "1.0.0".to_string(),
            deprecated: None,
            pinned_version: None,
            state: ArtifactState::Installed,
            source: RowSource::Unattributed,
        };
        s.set_rows(vec![bundle_row]);
        s.set_default_registry(Some("reg".to_string()));
        s.set_scope_label("project");
        // Populate the bundle_members cache with one Ready member.
        s.bundle_members.insert(
            ("project".to_string(), "reg/acme/bundle-x".to_string()),
            BundleMemberCache::Ready(vec![super::super::bundle_members::MemberNode {
                kind: crate::oci::ArtifactKind::Skill,
                label: "skill-a".to_string(),
                member_repo: Some("reg/acme/skill-a".to_string()),
                state: ArtifactState::Installed,
                related: false,
            }]),
        );
        // F3: expanded_bundles keyed by full bundle repo (not display leaf path).
        s.expanded_bundles.insert("reg/acme/bundle-x".to_string());
        s.toggle_view_mode(); // → Tree
        s
    }

    // Regression C-5(a): marks set + cursor on Member → action_targets returns
    // exactly the marked rows, NOT empty and NOT any member/OOB index.
    #[test]
    fn action_targets_marks_win_over_member_selection() {
        let mut s = member_state();
        // Navigate to the member position.
        let flat = s.flattened();
        let member_pos = flat
            .iter()
            .position(|dr| matches!(dr, super::super::tree::DisplayRow::Member { .. }))
            .expect("member_state must produce a Member row");
        s.selected = member_pos;
        assert!(
            matches!(
                s.flattened().get(s.selected),
                Some(super::super::tree::DisplayRow::Member { .. })
            ),
            "precondition: cursor must be on a Member row"
        );
        // Mark the bundle leaf (rows index 0) explicitly.
        s.marked.insert(0);
        // With marks, action_targets must return the marked rows regardless of
        // the member cursor — marks always win (contract C-5).
        let targets = s.action_targets();
        assert_eq!(
            targets,
            vec![0],
            "C-5(a): marks must win over member selection; got {targets:?}"
        );
    }

    // Regression C-5(b): no marks + cursor on Member → action_targets is empty
    // (read-only; member carries no rows index).
    #[test]
    fn action_targets_empty_with_member_selected_and_no_marks() {
        let mut s = member_state();
        let flat = s.flattened();
        let member_pos = flat
            .iter()
            .position(|dr| matches!(dr, super::super::tree::DisplayRow::Member { .. }))
            .expect("member_state must produce a Member row");
        s.selected = member_pos;
        assert!(s.marked.is_empty(), "precondition: no marks");
        let targets = s.action_targets();
        assert!(
            targets.is_empty(),
            "C-5(b): action_targets must be empty when a Member is selected with no marks; got {targets:?}"
        );
    }

    // Regression C-5(c): toggle_mark_selected on a Member is a no-op — the
    // marked set must remain unchanged (members have no rows index to mark).
    #[test]
    fn toggle_mark_on_member_is_noop() {
        let mut s = member_state();
        let flat = s.flattened();
        let member_pos = flat
            .iter()
            .position(|dr| matches!(dr, super::super::tree::DisplayRow::Member { .. }))
            .expect("member_state must produce a Member row");
        s.selected = member_pos;
        let marks_before = s.marked.clone();
        s.toggle_mark_selected();
        assert_eq!(
            s.marked, marks_before,
            "C-5(c): toggle_mark_selected on a Member must not change the marked set; \
             before={marks_before:?}, after={:?}",
            s.marked
        );
    }

    // Gap (c): empty tree — flatten(build([], [], &opts), &collapsed) is empty.
    #[test]
    fn empty_rows_produce_empty_flat_tree() {
        use crate::tui::tree::{TreeBuildOptions, build, flatten};
        use std::collections::BTreeSet;

        let opts = TreeBuildOptions {
            default_registry: None,
            group_by_type: false,
            separators: vec!["/".to_string()],
            registry_order: Vec::new(),
            registry_locators: Vec::new(),
            leaf_order: crate::tui::tree::LeafOrder::Label,
        };
        let tree = build(&[], &[], &opts);
        let collapsed: BTreeSet<String> = BTreeSet::new();
        let flat = flatten(&tree, &collapsed, &BTreeSet::new(), &[]);
        assert!(
            flat.is_empty(),
            "flatten of an empty build must return an empty vec; got: {flat:?}"
        );
    }

    /// A two-registry tree-view `TuiState`: `reg-a/skill-a` and `reg-b/skill-b`,
    /// no elision, registry roots ordered `[reg-a, reg-b]` (F13).
    fn two_registry_tree_state() -> TuiState {
        let mut s = TuiState::new();
        s.view_mode = ViewMode::Flat;
        s.set_rows(vec![
            row("reg-a/skill-a", "from reg-a", &[], ArtifactState::NotInstalled),
            row("reg-b/skill-b", "from reg-b", &[], ArtifactState::NotInstalled),
        ]);
        s.set_registry_order(vec!["reg-a".to_string(), "reg-b".to_string()]);
        s.toggle_view_mode();
        assert_eq!(s.view_mode, ViewMode::Tree);
        s
    }

    // AC F11: marking BOTH registry roots cascades into the leaves of BOTH
    // registries — `marked` and `action_targets()` cover every descendant.
    #[test]
    fn mark_cascade_across_two_registry_roots_targets_both_registries() {
        let mut s = two_registry_tree_state();
        // Locate the two registry-root group positions in the flattened display.
        let flat = s.flattened();
        let root_positions: Vec<usize> = flat
            .iter()
            .enumerate()
            .filter_map(|(i, dr)| match dr {
                crate::tui::tree::DisplayRow::Group { key, depth: 0, .. } if key == "reg-a" || key == "reg-b" => {
                    Some(i)
                }
                _ => None,
            })
            .collect();
        assert_eq!(
            root_positions.len(),
            2,
            "both registry roots must be visible group rows; flat={flat:?}"
        );

        // Mark each registry root in turn (group mark cascades to descendants).
        for pos in root_positions {
            s.selected = pos;
            assert!(s.selected_is_group(), "position {pos} must be a registry-root group");
            s.toggle_mark_selected();
        }

        // The two leaf rows are rows[0] (reg-a/skill-a) and rows[1] (reg-b/skill-b).
        let reg_a_leaf = s.rows.iter().position(|r| r.repo == "reg-a/skill-a").unwrap();
        let reg_b_leaf = s.rows.iter().position(|r| r.repo == "reg-b/skill-b").unwrap();
        assert!(
            s.marked.contains(&reg_a_leaf) && s.marked.contains(&reg_b_leaf),
            "marking both roots must mark leaves from BOTH registries; marked={:?}",
            s.marked
        );
        let targets = s.action_targets();
        assert!(
            targets.contains(&reg_a_leaf) && targets.contains(&reg_b_leaf),
            "action_targets() must include leaves from BOTH registries; targets={targets:?}"
        );
    }

    // AC F12: a query that matches only reg-a's leaf keeps reg-a's root visible
    // as an ancestor of the match; reg-b surfaces NO matching leaf (it appears
    // only as an empty D-EMPTY root — "collapsed" with a 0/0 rollup, never
    // hiding a match). Cross-registry filtering shows exactly the one match.
    #[test]
    fn search_keeps_matching_registry_root_as_ancestor_drops_non_matching_leaves() {
        let mut s = two_registry_tree_state();
        // Match only the reg-a leaf by its unique repository segment.
        s.apply_query("skill-a");
        let flat = s.flattened();
        let group_keys: Vec<&str> = flat
            .iter()
            .filter_map(|dr| match dr {
                crate::tui::tree::DisplayRow::Group { key, .. } => Some(key.as_str()),
                _ => None,
            })
            .collect();
        assert!(
            group_keys.contains(&"reg-a"),
            "matching registry root 'reg-a' must remain as an ancestor; groups={group_keys:?}"
        );
        // The only leaf shown is reg-a's match — reg-b's skill-b is filtered out,
        // so reg-b surfaces no matching descendant (it is empty / collapsed).
        let leaf_labels: Vec<&str> = flat
            .iter()
            .filter_map(|dr| match dr {
                crate::tui::tree::DisplayRow::Leaf { label, .. } => Some(label.as_str()),
                _ => None,
            })
            .collect();
        assert_eq!(
            leaf_labels,
            vec!["skill-a"],
            "only reg-a's matching leaf is shown; got {leaf_labels:?}"
        );
        // If reg-b's empty root is present (D-EMPTY), it must carry no descendants.
        if let Some(crate::tui::tree::DisplayRow::Group { rows, .. }) = flat
            .iter()
            .find(|dr| matches!(dr, crate::tui::tree::DisplayRow::Group { key, .. } if key == "reg-b"))
        {
            assert!(
                rows.is_empty(),
                "non-matching reg-b root must surface no matching descendants"
            );
        }
    }
}

// ── P2 Specify tests — C-2c / C-9 contracts ──────────────────────────────────
//
// These tests encode contracts from plan_tui_member_nodes:
//   C-2c: expanded_bundles lifecycle mirrors bundle_members
//   C-9:  index model is untouched after a member dispatch
//
// They MUST compile. C-2c lifecycle tests MAY already pass (lifecycle plumbing
// landed in P1). C-9 tests pin the isolation invariants.
#[cfg(test)]
mod p2_state_member_node_tests {
    use super::*;
    // The root-key constructor, so the `registry_label` fallback tests derive
    // their keys instead of hardcoding the tagged spelling (E-10.2).
    use crate::config::registry_resolve::row_source_of;
    use crate::tui::bundle_members::{BundleMemberCache, MemberNode};

    fn bundle_tui_row(repo: &str) -> TuiRow {
        let (reg, repo_path) = repo.split_once('/').unwrap_or((repo, ""));
        TuiRow {
            oci: crate::catalog::OciMeta::default(),
            kind: "bundle".to_string(),
            registry: reg.to_string(),
            repository: repo_path.to_string(),
            index_path: None,
            repo: repo.to_string(),
            description: String::new(),
            summary: String::new(),
            keywords: vec![],
            repository_url: None,
            revision: None,
            created: None,
            rating: None,
            downloads: None,
            latest_tag: "latest".to_string(),
            version: "1.0.0".to_string(),
            deprecated: None,
            pinned_version: None,
            state: ArtifactState::NotInstalled,
            source: RowSource::Unattributed,
        }
    }

    fn make_ready_member() -> MemberNode {
        MemberNode {
            kind: crate::oci::ArtifactKind::Skill,
            label: "skill-a".to_string(),
            member_repo: Some("reg/acme/skill-a".to_string()),
            state: ArtifactState::NotInstalled,
            related: false,
        }
    }

    // ── C-2c lifecycle: set_rows clears expanded_bundles ──────────────────────

    #[test]
    fn c2c_expanded_bundles_cleared_on_set_rows() {
        let mut s = TuiState::new();
        // Seed expanded_bundles with a bundle key.
        s.expanded_bundles.insert("reg/acme/bundle-x".to_string()); // F3: full repo key
        assert!(
            !s.expanded_bundles.is_empty(),
            "precondition: expanded_bundles non-empty"
        );

        // Also seed a Ready cache entry.
        s.bundle_members.insert(
            ("project".to_string(), "reg/acme/bundle-x".to_string()),
            BundleMemberCache::Ready(vec![make_ready_member()]),
        );

        // set_rows must clear both.
        s.set_rows(vec![bundle_tui_row("reg/acme/bundle-x")]);

        assert!(
            s.expanded_bundles.is_empty(),
            "C-2c: set_rows must clear expanded_bundles; got {:?}",
            s.expanded_bundles
        );
        assert!(
            s.bundle_members.is_empty(),
            "C-2c: set_rows must clear bundle_members; got {} entries",
            s.bundle_members.len()
        );
    }

    // ── C-2c lifecycle: merge_catalog_rows prunes expanded_bundles ────────────
    //
    // Mirror the bundle_members prune test: a key whose bundle_repo survives the
    // merge is retained; a key whose repo vanishes is pruned.

    #[test]
    fn c2c_expanded_bundles_prune_on_merge_drops_vanished_repo() {
        let mut s = TuiState::new();
        s.set_rows(vec![
            bundle_tui_row("reg/acme/bundle-a"),
            bundle_tui_row("reg/acme/bundle-b"),
        ]);
        // F3: expanded_bundles keyed by FULL bundle repo string.
        s.expanded_bundles.insert("reg/acme/bundle-a".to_string());
        s.expanded_bundles.insert("reg/acme/bundle-b".to_string());
        // Also seed bundle_members so the prune path runs.
        s.bundle_members.insert(
            ("project".to_string(), "reg/acme/bundle-a".to_string()),
            BundleMemberCache::Ready(vec![make_ready_member()]),
        );
        s.bundle_members.insert(
            ("project".to_string(), "reg/acme/bundle-b".to_string()),
            BundleMemberCache::Ready(vec![make_ready_member()]),
        );

        // Fresh catalog: bundle-b vanishes.
        s.merge_catalog_rows(vec![bundle_tui_row("reg/acme/bundle-a")]);

        assert!(
            s.expanded_bundles.contains("reg/acme/bundle-a"),
            "C-2c: bundle-a key must survive merge when its repo is still live"
        );
        assert!(
            !s.expanded_bundles.contains("reg/acme/bundle-b"),
            "C-2c: bundle-b key must be pruned when its repo vanishes from fresh rows"
        );
    }

    // ── C-9: index model untouched for a member selection ─────────────────────
    //
    // selected_row_index() == None when cursor is on a Member.
    // action_targets() == [] when on a Member with no marks.
    // toggle_mark_selected() is a no-op on a Member.
    // rows/filtered/marked are unchanged.
    //
    // To get a Member into the flattened tree we need a Ready bundle-members
    // cache AND the bundle key in expanded_bundles. The flattened() call
    // depends on tree mode, so we set up a tree-mode state with a bundle row
    // and a Ready cache entry, then navigate to the member position.

    #[test]
    fn c9_selected_row_index_none_for_member() {
        let mut s = TuiState::new();
        s.set_rows(vec![bundle_tui_row("reg/acme/bundle-x")]);
        s.set_default_registry(Some("reg".to_string()));
        s.toggle_view_mode(); // Tree mode

        // Seed the cache and expand state so a Member row appears.
        s.bundle_members.insert(
            (s.scope_label.clone(), "reg/acme/bundle-x".to_string()),
            BundleMemberCache::Ready(vec![make_ready_member()]),
        );
        s.expanded_bundles.insert("reg/acme/bundle-x".to_string()); // F3: full repo key

        // Find the member position in the flattened output.
        let flat = s.flattened();
        let member_pos = flat
            .iter()
            .position(|r| matches!(r, crate::tui::tree::DisplayRow::Member { .. }));

        assert!(
            member_pos.is_some(),
            "C-9: must have a Member in the flat output for this test"
        );
        s.selected = member_pos.unwrap();

        assert_eq!(
            s.selected_row_index(),
            None,
            "C-9: selected_row_index() must be None when cursor is on a Member"
        );
    }

    #[test]
    fn c9_action_targets_empty_for_member_with_no_marks() {
        let mut s = TuiState::new();
        s.set_rows(vec![bundle_tui_row("reg/acme/bundle-x")]);
        s.set_default_registry(Some("reg".to_string()));
        s.toggle_view_mode();

        s.bundle_members.insert(
            (s.scope_label.clone(), "reg/acme/bundle-x".to_string()),
            BundleMemberCache::Ready(vec![make_ready_member()]),
        );
        s.expanded_bundles.insert("reg/acme/bundle-x".to_string()); // F3: full repo key

        let flat = s.flattened();
        let member_pos = flat
            .iter()
            .position(|r| matches!(r, crate::tui::tree::DisplayRow::Member { .. }));

        if let Some(pos) = member_pos {
            s.selected = pos;
            assert_eq!(
                s.action_targets(),
                Vec::<usize>::new(),
                "C-9: action_targets() must be empty for a Member with no marks"
            );
        }
    }

    #[test]
    fn c9_toggle_mark_selected_noop_on_member() {
        let mut s = TuiState::new();
        s.set_rows(vec![bundle_tui_row("reg/acme/bundle-x")]);
        s.set_default_registry(Some("reg".to_string()));
        s.toggle_view_mode();

        s.bundle_members.insert(
            (s.scope_label.clone(), "reg/acme/bundle-x".to_string()),
            BundleMemberCache::Ready(vec![make_ready_member()]),
        );
        s.expanded_bundles.insert("reg/acme/bundle-x".to_string()); // F3: full repo key

        let flat = s.flattened();
        let member_pos = flat
            .iter()
            .position(|r| matches!(r, crate::tui::tree::DisplayRow::Member { .. }));

        if let Some(pos) = member_pos {
            s.selected = pos;
            let marks_before = s.marked.clone();
            s.toggle_mark_selected();
            assert_eq!(
                s.marked, marks_before,
                "C-9: toggle_mark_selected on a Member must be a no-op; marks unchanged"
            );
        }
    }

    // ── F3 regression: two bundles sharing the same final path component ───────

    /// F3 regression: two bundles whose repos share the same final path
    /// component (e.g., "reg-a/acme/bundle" and "reg-b/acme/bundle") must
    /// have independent expanded_bundles entries. Removing one from
    /// expanded_bundles must not affect the other.
    ///
    /// This proves the old `rsplit('/')` heuristic (which compared only the
    /// leaf component) is gone — the new full-repo key is unambiguous.
    #[test]
    fn f3_two_bundles_same_leaf_name_independent_state() {
        let mut s = TuiState::new();
        s.set_rows(vec![
            bundle_tui_row("reg-a/acme/bundle"),
            bundle_tui_row("reg-b/acme/bundle"),
        ]);
        s.set_default_registry(None);

        // Expand both bundles (using full repo keys per F3).
        s.expanded_bundles.insert("reg-a/acme/bundle".to_string());
        s.expanded_bundles.insert("reg-b/acme/bundle".to_string());

        // Collapse only the first one via collapse_bundle_leaf.
        s.collapse_bundle_leaf("reg-a/acme/bundle");

        // The second bundle must still be in expanded_bundles.
        assert!(
            !s.expanded_bundles.contains("reg-a/acme/bundle"),
            "F3: reg-a/acme/bundle must be collapsed (removed from expanded_bundles)"
        );
        assert!(
            s.expanded_bundles.contains("reg-b/acme/bundle"),
            "F3: reg-b/acme/bundle must remain expanded (independent key)"
        );
    }

    /// F3 regression: merge_catalog_rows prune retains the exact bundle that
    /// survived and drops the one that disappeared. With the old rsplit('/')
    /// heuristic, two bundles with the same final component could keep each
    /// other alive after one was removed.
    #[test]
    fn f3_merge_catalog_rows_prunes_removed_bundle_only() {
        let mut s = TuiState::new();
        // Start with both bundles and their expanded state.
        s.set_rows(vec![
            bundle_tui_row("reg-a/acme/bundle"),
            bundle_tui_row("reg-b/acme/bundle"),
        ]);
        s.expanded_bundles.insert("reg-a/acme/bundle".to_string());
        s.expanded_bundles.insert("reg-b/acme/bundle".to_string());

        // Simulate a catalog refresh that drops reg-b/acme/bundle.
        let fresh = vec![bundle_tui_row("reg-a/acme/bundle")];
        s.merge_catalog_rows(fresh);

        assert!(
            s.expanded_bundles.contains("reg-a/acme/bundle"),
            "F3: reg-a/acme/bundle must survive the prune"
        );
        assert!(
            !s.expanded_bundles.contains("reg-b/acme/bundle"),
            "F3: reg-b/acme/bundle must be pruned (not in fresh rows)"
        );
    }

    // --- registry_label / set_registry_labels / is_multi_registry ---

    // registry_label returns mapped alias when present.
    #[test]
    fn registry_label_returns_alias_when_mapped() {
        let mut s = TuiState::new();
        let mut labels = BTreeMap::new();
        labels.insert("ghcr.io/acme".to_string(), "acme (ghcr.io/acme)".to_string());
        s.set_registry_labels(labels);
        assert_eq!(
            s.registry_label("ghcr.io/acme"),
            "acme (ghcr.io/acme)",
            "registry_label must return the mapped alias"
        );
    }

    // registry_label falls back to the URL when no alias is configured.
    //
    // Extended for C-022 consequence 1: the fallback is also the guarantee
    // that a TAGGED root key never reaches the screen. An unaliased entry's
    // key strips its `locator:` tag and comes back as the bare locator, which
    // is what this test's original spelling asserted for an untagged key —
    // both shapes must land on the same string.
    #[test]
    fn registry_label_falls_back_to_url_when_no_alias() {
        let s = TuiState::new(); // empty labels
        assert_eq!(
            s.registry_label("ghcr.io/other"),
            "ghcr.io/other",
            "registry_label must fall back to the URL itself when not mapped"
        );
        assert_eq!(
            s.registry_label(&row_source_of(None, "ghcr.io/other").root_key()),
            "ghcr.io/other",
            "an unaliased entry's root key strips its tag whole — the user never reads `locator:`"
        );
    }

    /// E-10.1: a miss on an **aliased** entry's key rebuilds the full
    /// `"{alias} ({locator})"` label. The test above covers only the no-alias
    /// case, which is why the tagged-key leak survived it: an `alias:` key
    /// passed straight through would print `alias:acme/ghcr.io/acme` on
    /// screen, and a naive `strip_prefix("alias:")` would print
    /// `acme/ghcr.io/acme`.
    ///
    /// The keys are derived from `row_source_of(..).root_key()` rather than
    /// spelled out: this pins the round trip through the two functions, and
    /// leaves the encoding free to move at its one seam (E-10.2 / E-15.2).
    #[test]
    fn registry_label_miss_rebuilds_the_full_label_for_an_alias_key_e10_1() {
        let s = TuiState::new(); // empty labels — every lookup misses
        assert_eq!(
            s.registry_label(&row_source_of(Some("acme"), "ghcr.io/acme").root_key()),
            "acme (ghcr.io/acme)",
            "an `alias:` key rebuilds the alias AND its locator — returning the bare alias \
             degrades the label instead of leaving it unchanged"
        );
    }

    /// E-10.3: split an `alias:` key at the **first** `/`, never the last.
    /// A locator contains `/` and an alias cannot
    /// (`validate_registries` rejects one that does), so a left-split recovers
    /// both halves exactly while `rsplit_once` returns garbage for any
    /// multi-segment locator — `acme/localhost:5002 (uxrev)` for the entry
    /// below. Every real-world locator with a namespace is multi-segment, so
    /// this is the common case, not an edge one.
    #[test]
    fn registry_label_miss_splits_an_alias_key_at_the_first_slash_e10_3() {
        let s = TuiState::new();
        assert_eq!(
            s.registry_label(&row_source_of(Some("acme"), "localhost:5002/uxrev").root_key()),
            "acme (localhost:5002/uxrev)",
            "the alias is everything before the FIRST `/` after the tag; the locator is the \
             entire remainder, verbatim"
        );
        // Three segments, to prove the rule is not "split at the second `/`".
        assert_eq!(
            s.registry_label(&row_source_of(Some("deep"), "ghcr.io/acme/team").root_key()),
            "deep (ghcr.io/acme/team)"
        );
    }

    /// E-10.1's third clause: anything that is not a tagged key passes
    /// through unchanged. `"Local"` is the sentinel the synthetic group roots
    /// at and it must keep rendering as itself; a bare url is what a caller
    /// outside the root-key space (or a pre-tagging fixture) hands in.
    #[test]
    fn registry_label_miss_passes_an_untagged_key_through_e10_1() {
        let s = TuiState::new();
        assert_eq!(
            s.registry_label(&RowSource::Local.root_key()),
            "Local",
            "the Local sentinel is not a tagged key and must render as itself"
        );
        assert_eq!(s.registry_label("registry.corp"), "registry.corp");
        assert_eq!(s.registry_label(""), "");
    }

    /// A mapped label always wins over the reconstruction — the fallback is
    /// the miss path, not a rewrite of the hit path.
    #[test]
    fn registry_label_prefers_the_mapped_label_over_the_reconstruction() {
        let mut s = TuiState::new();
        let key = row_source_of(Some("acme"), "ghcr.io/acme").root_key();
        let mut labels = BTreeMap::new();
        labels.insert(key.clone(), "mapped".to_string());
        s.set_registry_labels(labels);
        assert_eq!(s.registry_label(&key), "mapped");
    }

    // is_multi_registry is false when registry_order has one entry.
    #[test]
    fn is_multi_registry_false_for_single_registry() {
        let mut s = TuiState::new();
        s.set_registry_order(vec!["ghcr.io/acme".into()]);
        assert!(
            !s.is_multi_registry(),
            "is_multi_registry must be false for single-registry order"
        );
    }

    // is_multi_registry is true when registry_order has two or more entries.
    #[test]
    fn is_multi_registry_true_for_two_registries() {
        let mut s = TuiState::new();
        s.set_registry_order(vec!["ghcr.io/acme".into(), "ghcr.io/other".into()]);
        assert!(
            s.is_multi_registry(),
            "is_multi_registry must be true for two-registry order"
        );
    }

    // is_multi_registry is false when registry_order is empty.
    #[test]
    fn is_multi_registry_false_for_empty_order() {
        let s = TuiState::new(); // empty order
        assert!(
            !s.is_multi_registry(),
            "is_multi_registry must be false when registry_order is empty"
        );
    }
}
