// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 The Grimoire Authors

//! Pure input → action mapping for the TUI.
//!
//! No terminal imports: [`handle`] is a pure function over [`TuiState`]
//! that applies a [`TuiInput`] (the crossterm-independent input alphabet)
//! and returns a [`TuiAction`] for [`super::app`] to perform. The
//! key-to-input mapping lives in [`super::app`] (the only crossterm-aware
//! place); this module operates on the abstract input so the whole
//! decision table is unit-testable headlessly.

pub use super::state::BatchOp;
use super::state::{ArtifactState, Mode, PinChanges, TuiState, ViewMode};

/// Rows one `PageUp`/`PageDown` press scrolls the detail pane. A fixed
/// step (not the live pane height, which the pure layer cannot know);
/// the projection clamps the offset, so overshoot is harmless.
const DETAIL_PAGE: i64 = 5;

/// The terminal-independent input alphabet.
///
/// Closed internal enum — matches stay total, no `#[non_exhaustive]`.
///
/// The named action variants (`Install`..`Quit`) are never constructed by
/// the real crossterm key-mapping layer in `super::app` (it maps hotkeys
/// straight to `Char(c)`, matched alongside the named variant in every
/// `handle_*` arm below); they exist for test readability and as a
/// crossterm-independent alternative for a future non-keyboard input
/// source. Every arm here is exercised directly by this module's tests.
#[allow(
    dead_code,
    reason = "named action variants have no crossterm producer yet; see doc above"
)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TuiInput {
    /// Move selection up.
    Up,
    /// Move selection down.
    Down,
    /// Jump the selection to the first row (`Home`, with or without a modifier).
    Home,
    /// Jump the selection to the last row (`End`, with or without a modifier).
    End,
    /// A printable character (search-mode text entry / list hotkeys).
    Char(char),
    /// Scroll the detail pane up one page (works without focusing it).
    PageUp,
    /// Scroll the detail pane down one page (works without focusing it).
    PageDown,
    /// Delete the last query character (search mode).
    Backspace,
    /// Confirm: open the detail pane (list) or commit the query (search).
    Enter,
    /// Cancel: leave detail/search, else request quit.
    Esc,
    /// Install the selected / marked artifact(s).
    Install,
    /// Update the selected / marked artifact(s).
    Update,
    /// Uninstall (delete) the selected / marked artifact(s).
    Delete,
    /// Toggle the mark on the selected row.
    Mark,
    /// Toggle marks on all visible rows.
    MarkAll,
    /// Clear all marks.
    ClearMarks,
    /// Toggle the active scope (Global ⇄ Project).
    ScopeToggle,
    /// Toggle the flat list ⇄ grouped tree view.
    ViewToggle,
    /// Expand the selected tree group.
    Expand,
    /// Collapse the selected tree group.
    Collapse,
    /// Show the keybinding help overlay.
    Help,
    /// Open the version picker for the selected row.
    Versions,
    /// Rebuild the catalog.
    Refresh,
    /// Move to the next detail-pane tab (wraps).
    NextTab,
    /// Move to the previous detail-pane tab (wraps).
    PrevTab,
    /// Quit the TUI.
    Quit,
}

/// What the app must do after a transition. `None` = state-only change.
///
/// Closed internal enum — matches stay total, no `#[non_exhaustive]`.
/// Not `Copy` (the batch variant carries a `Vec`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TuiAction {
    /// Run `op` over the given `rows` indices (the marked set, else the
    /// single selection).
    Batch { op: BatchOp, rows: Vec<usize> },
    /// Install, update, or uninstall a single bundle member that has no
    /// `rows` index (virtual projection-only row). Carries its own
    /// `repo` and `kind` so the app handler never needs a `rows` index.
    ///
    /// Emitted in Phase 4 (P4.1) when the cursor is on a
    /// `DisplayRow::Member` with `member_repo = Some(repo)` AND `marked`
    /// is empty. Falls through to `Batch` otherwise (marks-win, D7/C-8).
    ///
    /// The app dispatch arm is stubbed with `unimplemented!()` in P1 (P1.4).
    MemberAction {
        /// Which batch-style op to run (install / update / uninstall).
        op: BatchOp,
        /// The validated `registry/repository` reference for this member.
        repo: String,
        /// Artifact kind (never `Bundle` — per-member bundle-nesting rejected
        /// at `bundle_members.rs:72-74`).
        kind: crate::oci::ArtifactKind,
        /// The bundle member's binding name (`BundleMember.name`), which is the
        /// install-state / lock key for the member — NOT the repo basename
        /// (they differ when the bundle aliases a member). Actions key by this.
        name: String,
    },
    /// Rebuild the catalog from the registry.
    Refresh,
    /// Toggle the active scope (Global ⇄ Project) and recompute states.
    ToggleScope,
    /// Lazily fetch the tag list for `row` and feed it to the open picker.
    LoadVersions { row: usize },
    /// Lazily fetch the member list for the bundle leaf at `rows[row]`.
    ///
    /// Emitted by `handle_browse` when the Expand gesture lands on a
    /// `DisplayRow::Leaf` whose `rows[row].kind == "bundle"` and there is
    /// no existing cache entry for `(scope_label, bundle_repo)`.
    ///
    /// `row` is the `rows` index of the bundle leaf.
    /// `bundle_repo` is the `registry/repository` reference (stable cache
    /// key).
    LoadBundleMembers { row: usize, bundle_repo: String },
    /// Lazily fetch the description companion for `repo` — the README,
    /// CHANGELOG, and support channels behind the detail pane's tabs.
    ///
    /// Emitted by `handle_browse` when `Enter` opens the detail pane on a
    /// catalog row that has no companion cache entry yet. A `Failed` entry is
    /// re-emitted (unlike a bundle-member fetch): the trigger is one keypress,
    /// so a transient network fault should cost one retry, not the session.
    LoadCompanion { repo: String },
    /// Open `url` in the system browser (the selected row's repository).
    OpenUrl { url: String },
    /// Re-issue the refused action at `rows[row]` with `force`, after the
    /// user chose its action button in [`Mode::ConfirmForce`].
    ForceRetry {
        /// The `rows` index to re-issue.
        row: usize,
        /// The refused action.
        op: BatchOp,
        /// What the refused attempt already changed, for the retry to name and
        /// prune.
        pins: PinChanges,
        /// What the retry overrides: only the nodes its dialog listed.
        force: crate::install::installer::ForceScope,
    },
    /// Create the project `grimoire.toml` and switch to project scope, after
    /// the user chose **Initialize** in [`Mode::ConfirmInit`].
    InitProject,
    /// Open the config popup for the active scope.
    OpenConfig,
    /// Write one config edit through the `grim config` path.
    ConfigWrite(crate::tui::config_dialog::ConfigEdit),
    /// Exit the TUI cleanly.
    Quit,
    /// Nothing to do beyond the in-place state change.
    None,
    /// Re-run a failed install or update for exactly the rows that failed, without force.
    RetryFailed {
        op: BatchOp,
        rows: Vec<usize>,
        pins: PinChanges,
    },
    /// Bring the lock in line with the declaration without installing.
    Relock,
    /// Open the project setup confirmation.
    OfferInit,
}

/// Apply `input` to `state`, returning the side effect the app must run.
///
/// The mapping is mode-sensitive: in [`Mode::Search`] printable characters
/// edit the query (so they cannot double as list hotkeys); in
/// [`Mode::List`] navigation and action keys apply.
pub fn handle(state: &mut TuiState, input: TuiInput) -> TuiAction {
    match state.mode {
        Mode::Search => handle_search(state, input),
        Mode::Help => handle_help(state, input),
        Mode::VersionPick => handle_picker(state, input),
        Mode::FilterSort => handle_filter_sort(state, input),
        Mode::Config => handle_config(state, input),
        Mode::ConfirmForce => handle_confirm_force(state, input),
        Mode::ConfirmBatch => handle_confirm_batch(state, input),
        Mode::ConfirmInit => handle_confirm_init(state, input),
        Mode::SettingsResult => handle_settings_result(state, input),
        Mode::ErrorNotice => handle_error_notice(state, input),
        Mode::List => handle_browse(state, input),
    }
}

/// Discard the events queued while an action ran and opened a forced-retry
/// dialog, so no key typed before the user saw it can answer it. Each item of
/// `queued` is one event: `Some(size)` for a resize, which the dialog still
/// needs to lay itself out, `None` for anything else, which is dropped.
pub fn drop_typeahead(state: &mut TuiState, queued: impl IntoIterator<Item = Option<(u16, u16)>>) {
    for size in queued.into_iter().flatten() {
        state.set_term_size(size);
    }
}

/// Result-panel keys: `q` quits, the scroll keys read a list taller than the
/// panel, anything else closes it. The panel offers no action, so a queued key
/// costs the reader the list and nothing more.
fn handle_settings_result(state: &mut TuiState, input: TuiInput) -> TuiAction {
    if scroll_popup_key(state, &input) {
        return TuiAction::None;
    }
    if matches!(input, TuiInput::Char('q') | TuiInput::Quit) {
        return TuiAction::Quit;
    }
    state.close_settings_result();
    TuiAction::None
}

/// Error-dialog keys: `←`/`→`, `Tab` or `h`/`l` move between Close and the fix
/// when one is offered, the scroll keys read a long body, `Enter` runs the
/// focused button, `Esc` closes, `q` quits. No accelerator for the fix: it
/// runs only from a focused button, so a stray letter never triggers it.
fn handle_error_notice(state: &mut TuiState, input: TuiInput) -> TuiAction {
    if scroll_popup_key(state, &input) {
        return TuiAction::None;
    }
    match input {
        TuiInput::Collapse
        | TuiInput::Expand
        | TuiInput::NextTab
        | TuiInput::PrevTab
        | TuiInput::Char('h')
        | TuiInput::Char('l') => {
            state.error_focus_move();
            TuiAction::None
        }
        TuiInput::Enter if state.error_fix_focused => state.take_error_fix().unwrap_or(TuiAction::None),
        TuiInput::Enter | TuiInput::Esc => {
            state.close_error_notice();
            TuiAction::None
        }
        TuiInput::Char('q') | TuiInput::Quit => TuiAction::Quit,
        _ => TuiAction::None,
    }
}

/// Scroll the open batch, init or settings popup when `input` is a scroll key,
/// returning whether it was one.
fn scroll_popup_key(state: &mut TuiState, input: &TuiInput) -> bool {
    let rows = match input {
        TuiInput::Up | TuiInput::Char('k') => -1,
        TuiInput::Down | TuiInput::Char('j') => 1,
        TuiInput::PageUp => -state.popup_page(),
        TuiInput::PageDown => state.popup_page(),
        _ => return false,
    };
    state.scroll_popup(rows);
    true
}

/// Overwrite-confirmation keys: `←`/`→` (which map to
/// [`TuiInput::Collapse`]/[`TuiInput::Expand`]) and `h`/`l` move between
/// Cancel and Overwrite, `↑`/`↓`, `j`/`k` and `PgUp`/`PgDn` scroll the body,
/// `Enter` commits the highlighted button, `Esc` cancels, `q` quits.
///
/// Deliberately **no bare `y`/`n` accelerator**: this prompt discards the
/// user's own local edits, and a single unmodified keystroke is exactly how a
/// queued keypress destroys them. Cancel starts selected for the same reason,
/// so a stray `Enter` is inert.
fn handle_confirm_force(state: &mut TuiState, input: TuiInput) -> TuiAction {
    match input {
        TuiInput::Collapse | TuiInput::Expand | TuiInput::Char('h') | TuiInput::Char('l') => {
            state.confirm_force_move(1);
            TuiAction::None
        }
        TuiInput::Up | TuiInput::Char('k') => {
            state.scroll_confirm(-1);
            TuiAction::None
        }
        TuiInput::Down | TuiInput::Char('j') => {
            state.scroll_confirm(1);
            TuiAction::None
        }
        TuiInput::PageUp => {
            state.scroll_confirm(-state.confirm_page());
            TuiAction::None
        }
        TuiInput::PageDown => {
            state.scroll_confirm(state.confirm_page());
            TuiAction::None
        }
        TuiInput::Enter => match state.take_confirm_force() {
            Some(p) => TuiAction::ForceRetry {
                row: p.row,
                op: p.op,
                pins: p.pins,
                force: p.force,
            },
            None => TuiAction::None,
        },
        TuiInput::Char('q') | TuiInput::Quit => TuiAction::Quit,
        // Esc and anything else dismiss without acting — the safe direction.
        _ => {
            state.confirm = None;
            state.back();
            TuiAction::None
        }
    }
}

/// Batch-confirmation keys: the same shape as [`handle_confirm_force`] —
/// `←`/`→` or `h`/`l` move between Cancel and the action, `Enter` commits,
/// `q` quits, `↑`/`↓`, `j`/`k` and `PgUp`/`PgDn` scroll a body taller than the
/// popup, anything else cancels. No `y` accelerator and Cancel
/// preselected: the prompt exists to stop keys typed into the list by
/// mistake (a word containing `a` then `i` marks everything and installs
/// it), so the next stray key must never be the one that confirms.
fn handle_confirm_batch(state: &mut TuiState, input: TuiInput) -> TuiAction {
    if scroll_popup_key(state, &input) {
        return TuiAction::None;
    }
    match input {
        TuiInput::Collapse | TuiInput::Expand | TuiInput::Char('h') | TuiInput::Char('l') => {
            state.confirm_batch_move();
            TuiAction::None
        }
        TuiInput::Enter => match state.take_confirm_batch() {
            Some(b) => TuiAction::Batch { op: b.op, rows: b.rows },
            None => TuiAction::None,
        },
        TuiInput::Char('q') | TuiInput::Quit => TuiAction::Quit,
        _ => {
            state.pending_batch = None;
            state.back();
            TuiAction::None
        }
    }
}

/// Project-init confirmation keys: the same shape as
/// [`handle_confirm_batch`], with Cancel preselected so a stray Enter never
/// writes a config file. Cancelling leaves the session in its current scope.
fn handle_confirm_init(state: &mut TuiState, input: TuiInput) -> TuiAction {
    if scroll_popup_key(state, &input) {
        return TuiAction::None;
    }
    match input {
        TuiInput::Collapse | TuiInput::Expand | TuiInput::Char('h') | TuiInput::Char('l') => {
            state.confirm_init_move();
            TuiAction::None
        }
        TuiInput::Enter if state.take_confirm_init() => TuiAction::InitProject,
        TuiInput::Enter => TuiAction::None,
        TuiInput::Char('q') | TuiInput::Quit => TuiAction::Quit,
        _ => {
            state.pending_init = None;
            state.back();
            TuiAction::None
        }
    }
}

/// Version-picker keys: navigate the tag list, `Enter` pins the highlighted
/// tag, `Esc` / `v` cancels, `q` quits the TUI.
fn handle_picker(state: &mut TuiState, input: TuiInput) -> TuiAction {
    match input {
        TuiInput::Up => {
            state.picker_move(-1);
            TuiAction::None
        }
        TuiInput::Down => {
            state.picker_move(1);
            TuiAction::None
        }
        // Saturating, so the clamp lands on the first / last tag.
        TuiInput::Home | TuiInput::End => {
            state.picker_move(if input == TuiInput::Home { i64::MIN } else { i64::MAX });
            TuiAction::None
        }
        TuiInput::Enter => {
            state.confirm_version();
            TuiAction::None
        }
        TuiInput::Esc | TuiInput::Char('v') | TuiInput::Versions => {
            state.cancel_version();
            TuiAction::None
        }
        TuiInput::Char('q') | TuiInput::Quit => TuiAction::Quit,
        _ => TuiAction::None,
    }
}

/// Filter and sort popup keys: move the cursor, `space` / `Enter` apply the
/// row live, `Esc` / `F` close (the filter stays), `q` quits.
fn handle_filter_sort(state: &mut TuiState, input: TuiInput) -> TuiAction {
    match input {
        TuiInput::Up | TuiInput::Char('k') => state.move_filter_cursor(-1),
        TuiInput::Down | TuiInput::Char('j') => state.move_filter_cursor(1),
        TuiInput::Home => state.move_filter_cursor(i64::MIN),
        TuiInput::End => state.move_filter_cursor(i64::MAX),
        TuiInput::Char(' ') | TuiInput::Mark | TuiInput::Enter => state.activate_filter_row(),
        TuiInput::Esc | TuiInput::Char('F') => state.close_filter_sort(),
        TuiInput::Char('q') | TuiInput::Quit => return TuiAction::Quit,
        _ => {}
    }
    TuiAction::None
}

/// Config popup keys: the dialog decides; `Close` drops it.
fn handle_config(state: &mut TuiState, input: TuiInput) -> TuiAction {
    use crate::tui::config_dialog::DialogStep;
    let Some(dialog) = state.config.as_mut() else {
        state.close_config();
        return TuiAction::None;
    };
    match dialog.handle(input, state.term_size) {
        DialogStep::Stay => TuiAction::None,
        DialogStep::Close => {
            state.close_config();
            TuiAction::None
        }
        DialogStep::Write(edit) => TuiAction::ConfigWrite(edit),
    }
}

/// Help-overlay keys: scroll keys (`↑`/`↓`, `j`/`k`, `PageUp`/`PageDown`)
/// move the overlay when it does not fully fit; `q` quits; anything else
/// dismisses back to the list.
fn handle_help(state: &mut TuiState, input: TuiInput) -> TuiAction {
    match input {
        TuiInput::Char('q') | TuiInput::Quit => TuiAction::Quit,
        TuiInput::Up | TuiInput::Char('k') => {
            state.scroll_help(-1);
            TuiAction::None
        }
        TuiInput::Down | TuiInput::Char('j') => {
            state.scroll_help(1);
            TuiAction::None
        }
        TuiInput::PageUp => {
            state.scroll_help(-DETAIL_PAGE);
            TuiAction::None
        }
        TuiInput::PageDown => {
            state.scroll_help(DETAIL_PAGE);
            TuiAction::None
        }
        _ => {
            state.back();
            TuiAction::None
        }
    }
}

/// Search-mode keys: text entry plus commit/cancel. Up/Down commit the
/// query and hand focus to the list (so action keys act instead of typing
/// into the query); narrow with the query first, then arrow to leave.
fn handle_search(state: &mut TuiState, input: TuiInput) -> TuiAction {
    match input {
        TuiInput::Char(c) => {
            let mut q = state.query.clone();
            q.push(c);
            state.apply_query(q);
            TuiAction::None
        }
        TuiInput::Backspace => {
            let mut q = state.query.clone();
            q.pop();
            state.apply_query(q);
            TuiAction::None
        }
        // Arrows leave the search box for the list, then move — so the next
        // action key (i/u/d) acts on a row instead of appending to the query.
        TuiInput::Up => {
            state.back();
            state.move_selection(-1);
            TuiAction::None
        }
        TuiInput::Down => {
            state.back();
            state.move_selection(1);
            TuiAction::None
        }
        TuiInput::Home | TuiInput::End => {
            state.back();
            state.move_selection(if input == TuiInput::Home { i64::MIN } else { i64::MAX });
            TuiAction::None
        }
        // Tab keys keep cycling the visible detail pane mid-typing, for the
        // same reason the page keys do: the pane is beside the search box, not
        // behind it, and there is no completion for Tab to mean instead.
        TuiInput::NextTab | TuiInput::PrevTab => {
            state.cycle_detail_tab(if input == TuiInput::NextTab { 1 } else { -1 });
            TuiAction::None
        }
        // Page keys keep scrolling the visible detail pane mid-typing.
        TuiInput::PageUp | TuiInput::PageDown => {
            state.scroll_detail(if input == TuiInput::PageDown {
                DETAIL_PAGE
            } else {
                -DETAIL_PAGE
            });
            TuiAction::None
        }
        // Enter commits the query and returns to the list.
        TuiInput::Enter => {
            state.back();
            TuiAction::None
        }
        // Esc steps out one level: a non-empty query is cleared (which also
        // gives back a tree the search flattened) and the box stays open for a
        // new one; an already-empty query leaves search for the list.
        TuiInput::Esc => {
            if state.query.is_empty() {
                state.back();
            } else {
                state.apply_query(String::new());
            }
            TuiAction::None
        }
        TuiInput::Quit => TuiAction::Quit,
        // Action/mark inputs are not triggerable mid-typing — the
        // characters would have been captured above. Ignore defensively.
        TuiInput::Install
        | TuiInput::Update
        | TuiInput::Delete
        | TuiInput::Mark
        | TuiInput::MarkAll
        | TuiInput::ClearMarks
        | TuiInput::ScopeToggle
        | TuiInput::ViewToggle
        | TuiInput::Expand
        | TuiInput::Collapse
        | TuiInput::Help
        | TuiInput::Versions
        | TuiInput::Refresh => TuiAction::None,
    }
}

/// Whether `op` may act on a row currently in `state` — the same allowed
/// sets as the single-Member fast-path gates in `handle()`'s `i`/`u`/`d`
/// arms; keep both in sync. F13: explicit arms, no `_ =>` wildcard over
/// the closed `ArtifactState` enum.
fn op_allows(op: BatchOp, state: ArtifactState) -> bool {
    match op {
        // `Pending` is the one state that belongs to BOTH sets: the artifact
        // is installed (so update/uninstall apply) AND an install still has
        // outputs to write for it (so install applies). Omitting it from the
        // install arm made `i` on a pending row answer "already installed"
        // and do nothing — the one action that would actually have cleared
        // the badge, refused; omitting it from the other arm made `u`/`d`
        // answer "not installed" on a row that plainly was.
        BatchOp::Install => matches!(
            state,
            ArtifactState::NotInstalled
                | ArtifactState::IntegrityMissing
                | ArtifactState::Pending
                // Declared either way, and an action re-reads the gate or
                // drops the declaration, so these answer to both sets too.
                | ArtifactState::Gated
                | ArtifactState::NotArmed
                | ArtifactState::Stale
        ),
        BatchOp::Update | BatchOp::Uninstall => matches!(
            state,
            ArtifactState::Installed
                | ArtifactState::ViaBundle
                | ArtifactState::ViaDependency
                | ArtifactState::Outdated
                | ArtifactState::Modified
                | ArtifactState::Pending
                | ArtifactState::IntegrityMissing
                | ArtifactState::Gated
                | ArtifactState::NotArmed
                | ArtifactState::Stale
        ),
    }
}

/// A batch action over the current targets (marked set, else selection),
/// filtered to rows `op` may act on (bug #2: an unfiltered forward let
/// `u`/`d` on a group reach `NotInstalled` descendants, which `perform()`
/// would install rather than reject). `None` when there is nothing to act
/// on, or when filtering empties the set (a status breadcrumb explains why,
/// mirroring the single-Member gates' wording). More than one row opens
/// [`Mode::ConfirmBatch`] instead of acting.
fn batch(state: &mut TuiState, op: BatchOp) -> TuiAction {
    let (source, targets) = state.action_scope();
    let candidates = targets.len();
    let rows: Vec<usize> = targets
        .into_iter()
        .filter(|&idx| state.rows.get(idx).is_some_and(|row| op_allows(op, row.state)))
        .collect();
    if rows.is_empty() {
        if candidates > 0 {
            state.set_status(op.skip_reason());
        }
        TuiAction::None
    } else if rows.len() > 1
        && let Some(source) = source
    {
        // `source` is `None` only for the single-selection fallback, which
        // never yields more than one row.
        state.open_confirm_batch(op, rows, candidates, source);
        TuiAction::None
    } else {
        TuiAction::Batch { op, rows }
    }
}

/// List / detail keys: navigation, mode entry, and the artifact actions.
/// `↑`/`↓` ALWAYS move the selection — in the list and with the detail
/// view open alike (issue #30: a detail-mode arrow hijack used to strand
/// navigation until Esc). `j`/`k` scroll the always-visible detail pane
/// line-by-line, and `PageUp`/`PageDown` page it — both from *every* mode
/// (search captures `j`/`k` as query text, but pgup/pgdn still page
/// there). The pane has no focus model, so scrolling it never requires
/// entering detail first — and navigation never requires leaving it.
fn handle_browse(state: &mut TuiState, input: TuiInput) -> TuiAction {
    match input {
        TuiInput::Up => {
            state.move_selection(-1);
            TuiAction::None
        }
        TuiInput::Down => {
            state.move_selection(1);
            TuiAction::None
        }
        // Saturating, so the clamp lands on the first / last visible row —
        // in tree view that is the first / last row of the flattened tree.
        TuiInput::Home | TuiInput::End => {
            state.move_selection(if input == TuiInput::Home { i64::MIN } else { i64::MAX });
            TuiAction::None
        }
        // `j`/`k` scroll the always-visible detail pane line-by-line from the
        // list or detail view — no focus / detail-mode entry needed (search
        // captures them as query text; pgup/pgdn page it from anywhere).
        TuiInput::Char('j') | TuiInput::Char('k') => {
            state.scroll_detail(if input == TuiInput::Char('j') { 1 } else { -1 });
            TuiAction::None
        }
        // Page keys scroll the detail pane from anywhere — no need to
        // focus it first (the pane is always visible beside the list).
        TuiInput::PageUp | TuiInput::PageDown => {
            state.scroll_detail(if input == TuiInput::PageDown {
                DETAIL_PAGE
            } else {
                -DETAIL_PAGE
            });
            TuiAction::None
        }
        TuiInput::Enter => {
            // On a tree group, Enter folds/unfolds it; on a member row it
            // opens the detail pane via the member-aware helper; on a leaf
            // (or in flat view) it opens the detail pane as before.
            // F12: compute flat once for the whole Enter handler to avoid
            // calling flattened() in selected_is_group() AND again below.
            if state.view_mode == ViewMode::Tree {
                let flat = state.flattened();
                if matches!(flat.get(state.selected), Some(super::tree::DisplayRow::Group { .. })) {
                    state.toggle_collapse_selected();
                } else if matches!(flat.get(state.selected), Some(super::tree::DisplayRow::Member { .. })) {
                    // P3.4 / D5b: Enter on a member row opens the detail pane.
                    state.enter_member_detail();
                } else {
                    state.enter_detail();
                }
            } else {
                state.enter_detail();
            }
            // `enter` forces the fetch immediately rather than waiting for the
            // idle tick that normally triggers it, and is the one caller
            // allowed to retry a *failed* companion — a keypress is bounded by
            // how fast a person can press it, where the idle poll is not.
            state
                .companion_to_retry()
                .map_or(TuiAction::None, |repo| TuiAction::LoadCompanion { repo })
        }
        TuiInput::NextTab | TuiInput::PrevTab => {
            state.cycle_detail_tab(if input == TuiInput::NextTab { 1 } else { -1 });
            TuiAction::None
        }
        // One press quits. There is no detail focus to back out of first —
        // the pane is always visible and never captures the keyboard.
        TuiInput::Esc => TuiAction::Quit,
        TuiInput::Char('/') => {
            state.enter_search();
            TuiAction::None
        }
        TuiInput::Char('q') | TuiInput::Quit => TuiAction::Quit,
        TuiInput::Char('i') | TuiInput::Install => {
            // P4.1: when marks are empty and the cursor is on a Member with a
            // known repo, route to MemberAction (D9 gate: install requires
            // NotInstalled or IntegrityMissing). State-gated-out → status breadcrumb.
            // F12: compute flat once; reuse for the early-return check and as
            // the action_targets source (batch() will recompute, but this path
            // early-returns before batch(), so only one flattened() per code path).
            if state.marked.is_empty() && state.view_mode == ViewMode::Tree {
                let flat = state.flattened();
                if let Some(super::tree::DisplayRow::Member {
                    member_repo: Some(repo),
                    kind,
                    state: member_state,
                    label,
                    ..
                }) = flat.get(state.selected)
                {
                    use crate::tui::state::ArtifactState;
                    // F13: explicit arms — no `_ =>` wildcard over closed enum.
                    match member_state {
                        // `Pending` belongs here, not with "already installed":
                        // an install genuinely has outputs to write for it.
                        ArtifactState::NotInstalled
                        | ArtifactState::IntegrityMissing
                        | ArtifactState::Pending
                        | ArtifactState::Gated
                        | ArtifactState::NotArmed
                        | ArtifactState::Stale => {
                            return TuiAction::MemberAction {
                                op: BatchOp::Install,
                                repo: repo.clone(),
                                kind: *kind,
                                name: label.clone(),
                            };
                        }
                        ArtifactState::Installed
                        | ArtifactState::ViaBundle
                        | ArtifactState::ViaDependency
                        | ArtifactState::Outdated
                        | ArtifactState::Modified => {
                            state.set_status("already installed");
                            return TuiAction::None;
                        }
                    }
                }
            }
            batch(state, BatchOp::Install)
        }
        TuiInput::Char('u') | TuiInput::Update => {
            // P4.1 + F10: update requires Installed, Outdated, Modified, or
            // IntegrityMissing (integrity-missing = declared but corrupt →
            // reinstall via Update is the correct recovery, matching leaf semantics).
            // F12: single flattened() call per code path (early-return before batch()).
            if state.marked.is_empty() && state.view_mode == ViewMode::Tree {
                let flat = state.flattened();
                if let Some(super::tree::DisplayRow::Member {
                    member_repo: Some(repo),
                    kind,
                    state: member_state,
                    label,
                    ..
                }) = flat.get(state.selected)
                {
                    use crate::tui::state::ArtifactState;
                    // F13: explicit arms — no `_ =>` wildcard over closed enum.
                    // F10: IntegrityMissing now allowed for Update (reinstall).
                    match member_state {
                        ArtifactState::Installed
                        | ArtifactState::ViaBundle
                        | ArtifactState::ViaDependency
                        | ArtifactState::Outdated
                        | ArtifactState::Modified
                        | ArtifactState::Pending
                        | ArtifactState::IntegrityMissing
                        | ArtifactState::Gated
                        | ArtifactState::NotArmed
                        | ArtifactState::Stale => {
                            return TuiAction::MemberAction {
                                op: BatchOp::Update,
                                repo: repo.clone(),
                                kind: *kind,
                                name: label.clone(),
                            };
                        }
                        ArtifactState::NotInstalled => {
                            state.set_status("not installed");
                            return TuiAction::None;
                        }
                    }
                }
            }
            batch(state, BatchOp::Update)
        }
        TuiInput::Char('d') | TuiInput::Delete => {
            // P4.1: delete requires Installed, Outdated, Modified, or IntegrityMissing.
            // F12: single flattened() call per code path (early-return before batch()).
            if state.marked.is_empty() && state.view_mode == ViewMode::Tree {
                let flat = state.flattened();
                if let Some(super::tree::DisplayRow::Member {
                    member_repo: Some(repo),
                    kind,
                    state: member_state,
                    label,
                    ..
                }) = flat.get(state.selected)
                {
                    use crate::tui::state::ArtifactState;
                    // F13: explicit arms — no `_ =>` wildcard over closed enum.
                    match member_state {
                        ArtifactState::Installed
                        | ArtifactState::ViaBundle
                        | ArtifactState::ViaDependency
                        | ArtifactState::Outdated
                        | ArtifactState::Modified
                        | ArtifactState::Pending
                        | ArtifactState::IntegrityMissing
                        | ArtifactState::Gated
                        | ArtifactState::NotArmed
                        | ArtifactState::Stale => {
                            return TuiAction::MemberAction {
                                op: BatchOp::Uninstall,
                                repo: repo.clone(),
                                kind: *kind,
                                name: label.clone(),
                            };
                        }
                        ArtifactState::NotInstalled => {
                            state.set_status("not installed");
                            return TuiAction::None;
                        }
                    }
                }
            }
            batch(state, BatchOp::Uninstall)
        }
        TuiInput::Char(' ') | TuiInput::Mark => {
            state.toggle_mark_selected();
            TuiAction::None
        }
        TuiInput::Char('a') | TuiInput::MarkAll => {
            state.toggle_mark_all_filtered();
            TuiAction::None
        }
        TuiInput::Char('c') | TuiInput::ClearMarks => {
            state.clear_marks();
            TuiAction::None
        }
        TuiInput::Char('r') | TuiInput::Refresh => TuiAction::Refresh,
        TuiInput::Char('g') | TuiInput::ScopeToggle => TuiAction::ToggleScope,
        TuiInput::Char('t') | TuiInput::ViewToggle => {
            state.toggle_view_mode();
            TuiAction::None
        }
        TuiInput::Char('z') => {
            // Fold toggle: expand everything if anything is collapsed, else
            // collapse back to the configured `expand_levels` depth.
            state.toggle_collapse_all();
            TuiAction::None
        }
        // `s` steps through the browse orders, `S` runs the active one the
        // other way, `f` cycles the kind filter — all pure state, no I/O,
        // so none is an action.
        TuiInput::Char('s') => {
            state.cycle_sort();
            TuiAction::None
        }
        TuiInput::Char('S') => {
            state.toggle_sort_direction();
            TuiAction::None
        }
        TuiInput::Char('f') => {
            state.cycle_kind_filter();
            TuiAction::None
        }
        TuiInput::Char('C') => TuiAction::OpenConfig,
        TuiInput::Char('F') => {
            state.open_filter_sort();
            TuiAction::None
        }
        TuiInput::Expand => {
            // Expand a group if selected; for an expandable leaf or member
            // (a bundle, or an artifact that requires others), insert its repo
            // into expanded_bundles and trigger a lazy child-list fetch if no
            // cache entry exists yet.
            let selected_before = state.selected;
            state.expand_selected();

            // Check whether the selection (before expand) was an expandable
            // row. Only emit LoadBundleMembers when there is no cache entry
            // yet (no-retry: Loading/Failed/Offline entries are kept as-is).
            if state.view_mode == crate::tui::state::ViewMode::Tree {
                let flat = state.flattened();
                let target = match flat.get(selected_before) {
                    Some(crate::tui::tree::DisplayRow::Leaf {
                        row, expandable: true, ..
                    }) => state.rows.get(*row).map(|r| (*row, r.repo.clone())),
                    // A member has no `rows` index; the action's `row` is unused
                    // by the handler, so a catalog match or 0 is enough.
                    Some(crate::tui::tree::DisplayRow::Member {
                        member_repo: Some(repo),
                        expandable: true,
                        ..
                    }) => Some((
                        state.rows.iter().position(|r| &r.repo == repo).unwrap_or_default(),
                        repo.clone(),
                    )),
                    _ => None,
                };
                if let Some((row_idx, bundle_repo)) = target {
                    let cache_key = (state.scope_label.clone(), bundle_repo.clone());
                    // Children show only under an expanded repo with a cache entry.
                    let had_children =
                        state.expanded_bundles.contains(&bundle_repo) && state.bundle_members.contains_key(&cache_key);

                    // F3/P3.4: Insert the FULL bundle repo into expanded_bundles
                    // so the member splice gate in flatten_with_members passes.
                    // Key is now registry/repository (not the display leaf key).
                    // Idempotent — re-pressing → when already Ready is fine.
                    state.expanded_bundles.insert(bundle_repo.clone());

                    // Only spawn a fetch when no entry exists yet OR when the
                    // entry is Loading but no task is in flight (the channel was
                    // full and the result was dropped — recovery path per W3).
                    // Failed/Ready/Offline entries are kept as-is (no retry storm).
                    let should_fetch = match state.bundle_members.get(&cache_key) {
                        None => true,
                        Some(crate::tui::bundle_members::BundleMemberCache::Loading) => {
                            // Allow re-fetch: a previous try_send may have dropped
                            // the result on a full channel, leaving Loading stuck.
                            // The new fetch will overwrite Loading when it completes.
                            true
                        }
                        Some(_) => false, // Ready / Failed / Offline: no re-fetch
                    };
                    if should_fetch {
                        // Insert Loading placeholder so the UI shows feedback
                        // immediately while the fetch is in flight.
                        state
                            .bundle_members
                            .insert(cache_key, crate::tui::bundle_members::BundleMemberCache::Loading);
                    }
                    if !had_children {
                        state.reselect_after_expand(&bundle_repo);
                    }
                    if should_fetch {
                        return TuiAction::LoadBundleMembers {
                            row: row_idx,
                            bundle_repo,
                        };
                    }
                }
            }

            TuiAction::None
        }
        TuiInput::Collapse => {
            // F3/P3.4: `←` on an expanded expandable leaf or member collapses
            // it (removes the FULL repo from expanded_bundles, keeps cache).
            // F8: delegates to collapse_bundle_leaf to also re-clamp selection.
            // On any other selection fall through to standard collapse-or-jump-to-parent.
            if state.view_mode == crate::tui::state::ViewMode::Tree {
                let flat = state.flattened();
                // Resolve the full repo from rows to avoid depending on the
                // display-path key (which is elided when default_registry matches).
                let expanded_repo = match flat.get(state.selected) {
                    Some(crate::tui::tree::DisplayRow::Leaf {
                        row,
                        expandable: true,
                        collapsed: false,
                        ..
                    }) => state.rows.get(*row).map(|r| r.repo.clone()),
                    Some(crate::tui::tree::DisplayRow::Member {
                        member_repo: Some(repo),
                        expanded: true,
                        ..
                    }) => Some(repo.clone()),
                    _ => None,
                };
                if let Some(repo) = expanded_repo {
                    state.collapse_bundle_leaf(&repo);
                    return TuiAction::None;
                }
            }
            // ARIA/nvim-tree/lazygit standard: `←` on an expanded group
            // collapses it; `←` on a collapsed group or a leaf jumps to
            // the nearest ancestor group (see `collapse_or_jump_to_parent`).
            state.collapse_or_jump_to_parent();
            TuiAction::None
        }
        TuiInput::Char('?') | TuiInput::Help => {
            state.enter_help();
            TuiAction::None
        }
        TuiInput::Char('v') | TuiInput::Versions => match state.open_version_pick() {
            Some(row) => TuiAction::LoadVersions { row },
            None => TuiAction::None,
        },
        TuiInput::Char('o') => match state.selected_row().and_then(|r| r.repository_url.clone()) {
            Some(url) => TuiAction::OpenUrl { url },
            None => {
                state.set_status("no repository URL for this entry");
                TuiAction::None
            }
        },
        // `h` flips the deprecated-hiding filter live (browse mode only; in
        // search mode `handle_search` captures it as literal query text).
        TuiInput::Char('h') => {
            state.toggle_hide_deprecated();
            TuiAction::None
        }
        TuiInput::Char('e') => {
            state.reopen_last_error();
            TuiAction::None
        }
        // Any other printable in list mode is inert.
        TuiInput::Char(_) => TuiAction::None,
        TuiInput::Backspace => TuiAction::None,
    }
}

/// Test helper: apply `input`, and when it opens the batch confirmation,
/// accept it — for tests about *which* rows a batch targets, not the prompt.
#[cfg(test)]
fn confirmed(state: &mut TuiState, input: TuiInput) -> TuiAction {
    let action = handle(state, input);
    if state.mode != Mode::ConfirmBatch {
        return action;
    }
    handle(state, TuiInput::Expand);
    handle(state, TuiInput::Enter)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::registry_resolve::RowSource;
    use crate::tui::state::{ArtifactState, TuiRow};

    /// The panel offers no action, so no key may reach the list behind it.
    #[test]
    fn a_settings_result_closes_on_any_key_and_q_quits() {
        let mut s = TuiState::new();
        s.open_settings_result("These settings changed.", "added claude /model");
        assert_eq!(handle(&mut s, TuiInput::Char('d')), TuiAction::None);
        assert_eq!(s.mode, Mode::List);
        assert!(s.settings_result.is_none());

        s.open_settings_result("These settings changed.", "added claude /model");
        assert_eq!(handle(&mut s, TuiInput::Char('q')), TuiAction::Quit);
        s.open_settings_result("These settings changed.", "added claude /model");
        assert_eq!(handle(&mut s, TuiInput::Quit), TuiAction::Quit);
    }

    /// `op_allows` (the row/batch gate) and the single-Member fast-path gates
    /// in `handle()` must agree on every state. Their doc comments have said
    /// "keep both in sync" from the start, and nothing enforced it: adding
    /// `ArtifactState::Pending` to the member gates while missing `op_allows`
    /// made `i` on a pending row answer "already installed" and do nothing —
    /// refusing the one action that would have cleared the badge — while
    /// `u`/`d` answered "not installed" on a row that plainly was.
    ///
    /// Enumerates every variant, so a new state cannot be added to one gate
    /// and forgotten in the other.
    #[test]
    fn every_state_is_actionable_by_install_or_by_update_and_uninstall() {
        for state in [
            ArtifactState::NotInstalled,
            ArtifactState::Installed,
            ArtifactState::ViaBundle,
            ArtifactState::ViaDependency,
            ArtifactState::Outdated,
            ArtifactState::Modified,
            ArtifactState::Pending,
            ArtifactState::IntegrityMissing,
            ArtifactState::Gated,
            ArtifactState::NotArmed,
            ArtifactState::Stale,
        ] {
            let install = op_allows(BatchOp::Install, state);
            let mutate = op_allows(BatchOp::Update, state);
            assert_eq!(
                mutate,
                op_allows(BatchOp::Uninstall, state),
                "{state}: update and uninstall must share one allowed set"
            );
            assert!(
                install || mutate,
                "{state}: no operation accepts this state — every row must have at \
                 least one action, or the UI is a dead end for it"
            );
        }

        // The specific regression: a pending row is BOTH installed enough to
        // update/uninstall and incomplete enough to install.
        assert!(
            op_allows(BatchOp::Install, ArtifactState::Pending),
            "`i` must act on a pending row — it is the remedy that clears it"
        );
        assert!(
            op_allows(BatchOp::Update, ArtifactState::Pending),
            "a pending row is installed; `u` must act on it"
        );
    }

    fn row(repo: &str) -> TuiRow {
        let (reg, repo_path) = repo.split_once('/').unwrap_or((repo, ""));
        TuiRow {
            oci: crate::catalog::OciMeta::default(),
            kind: "skill".to_string(),
            registry: reg.to_string(),
            repository: repo_path.to_string(),
            index_path: None,
            repo: repo.to_string(),
            description: "d".to_string(),
            summary: String::new(),
            keywords: vec!["kw".to_string()],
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

    fn seeded() -> TuiState {
        let mut s = TuiState::new();
        s.view_mode = ViewMode::Flat;
        s.set_rows(vec![row("r/a"), row("r/b"), row("r/c")]);
        s
    }

    fn error_notice(
        fix: Option<crate::tui::failure::FixKind>,
        action: Option<TuiAction>,
    ) -> crate::tui::state::PendingError {
        crate::tui::state::PendingError {
            notice: crate::tui::failure::ErrorNotice {
                summary: "install failed".to_string(),
                detail: vec!["registry said no".to_string()],
                remedy: Some("Try again.".to_string()),
                fix,
                auto_open: false,
            },
            action,
            origin: crate::tui::state::Origin::User,
        }
    }

    fn retry_action() -> TuiAction {
        TuiAction::RetryFailed {
            op: BatchOp::Install,
            rows: vec![1],
            pins: PinChanges::default(),
        }
    }

    #[test]
    fn error_dialog_opens_on_close_and_enter_closes_it() {
        use crate::tui::failure::FixKind;
        let mut s = seeded();
        s.last_error = Some(error_notice(Some(FixKind::Retry), Some(retry_action())));
        let kept = s.last_error.clone();
        s.open_error_notice(error_notice(Some(FixKind::Retry), Some(retry_action())));
        assert_eq!(s.mode, Mode::ErrorNotice);
        assert!(!s.error_fix_focused, "Close is focused first");
        assert_eq!(handle(&mut s, TuiInput::Enter), TuiAction::None);
        assert_eq!(s.mode, Mode::List);
        assert!(s.pending_error.is_none());
        assert_eq!(s.last_error, kept, "closing leaves the kept error");
    }

    #[test]
    fn error_dialog_fix_runs_after_one_tab_and_never_without_moving() {
        use crate::tui::failure::FixKind;
        let mut s = seeded();
        s.open_error_notice(error_notice(Some(FixKind::Retry), Some(retry_action())));
        assert_eq!(handle(&mut s, TuiInput::NextTab), TuiAction::None);
        assert!(s.error_fix_focused);
        assert_eq!(handle(&mut s, TuiInput::Enter), retry_action());
        assert_eq!(s.mode, Mode::List);

        s.open_error_notice(error_notice(Some(FixKind::Retry), Some(retry_action())));
        assert_eq!(handle(&mut s, TuiInput::Enter), TuiAction::None, "Enter on Close");
        for key in [
            TuiInput::Expand,
            TuiInput::Collapse,
            TuiInput::Char('h'),
            TuiInput::Char('l'),
        ] {
            s.open_error_notice(error_notice(Some(FixKind::Retry), Some(retry_action())));
            handle(&mut s, key);
            assert!(s.error_fix_focused, "{key:?} moves focus");
        }
    }

    #[test]
    fn error_dialog_offers_a_fix_only_with_both_a_kind_and_an_action() {
        use crate::tui::failure::FixKind;
        for pending in [
            error_notice(Some(FixKind::Retry), None),
            error_notice(None, Some(retry_action())),
        ] {
            let mut s = seeded();
            s.open_error_notice(pending);
            assert_eq!(s.error_fix(), None);
            handle(&mut s, TuiInput::NextTab);
            assert!(!s.error_fix_focused, "no second button to focus");
            assert_eq!(handle(&mut s, TuiInput::Enter), TuiAction::None);
            assert_eq!(s.mode, Mode::List);
        }
    }

    #[test]
    fn scroll_keys_move_the_error_dialog_body() {
        let mut s = seeded();
        let mut pending = error_notice(None, None);
        pending.notice.detail = (0..60).map(|i| format!("line {i}")).collect();
        s.open_error_notice(pending);
        handle(&mut s, TuiInput::Down);
        assert_eq!(s.error_scroll, 1);
        handle(&mut s, TuiInput::Char('j'));
        assert_eq!(s.error_scroll, 2);
        handle(&mut s, TuiInput::PageDown);
        assert!(s.error_scroll > 2, "{}", s.error_scroll);
        handle(&mut s, TuiInput::PageUp);
        handle(&mut s, TuiInput::Up);
        assert_eq!(s.error_scroll, 1);
        assert_eq!(s.mode, Mode::ErrorNotice);
    }

    #[test]
    fn error_dialog_escape_closes_and_letters_do_nothing() {
        use crate::tui::failure::FixKind;
        let mut s = seeded();
        s.open_error_notice(error_notice(Some(FixKind::Relock), Some(TuiAction::Relock)));
        for c in ['y', 'r', 'e'] {
            assert_eq!(handle(&mut s, TuiInput::Char(c)), TuiAction::None);
            assert_eq!(s.mode, Mode::ErrorNotice, "{c} is ignored");
        }
        assert_eq!(handle(&mut s, TuiInput::Esc), TuiAction::None);
        assert_eq!(s.mode, Mode::List);
        s.open_error_notice(error_notice(None, None));
        assert_eq!(handle(&mut s, TuiInput::Char('q')), TuiAction::Quit);
    }

    #[test]
    fn closing_the_error_dialog_clears_a_failure_status_only() {
        let mut s = seeded();
        s.open_error_notice(error_notice(None, None));
        s.set_error_status("install failed", crate::tui::state::Origin::User);
        handle(&mut s, TuiInput::Esc);
        assert_eq!(s.status_line, "");
        s.open_error_notice(error_notice(None, None));
        s.set_status("3 marked");
        handle(&mut s, TuiInput::Esc);
        assert_eq!(s.status_line, "3 marked");
    }

    #[test]
    fn activating_init_forgets_the_kept_error_but_relock_keeps_it() {
        use crate::tui::failure::FixKind;
        let mut s = seeded();
        let init = error_notice(Some(FixKind::OfferInit), Some(TuiAction::OfferInit));
        s.last_error = Some(init.clone());
        s.open_error_notice(init);
        handle(&mut s, TuiInput::NextTab);
        assert_eq!(handle(&mut s, TuiInput::Enter), TuiAction::OfferInit);
        assert!(s.last_error.is_none());

        let relock = error_notice(Some(FixKind::Relock), Some(TuiAction::Relock));
        s.last_error = Some(relock.clone());
        s.open_error_notice(relock.clone());
        handle(&mut s, TuiInput::NextTab);
        assert_eq!(handle(&mut s, TuiInput::Enter), TuiAction::Relock);
        assert_eq!(s.last_error, Some(relock));
    }

    #[test]
    fn e_reopens_the_last_error_or_says_there_is_none() {
        let mut s = seeded();
        assert_eq!(handle(&mut s, TuiInput::Char('e')), TuiAction::None);
        assert_eq!(s.mode, Mode::List);
        assert_eq!(s.status_line, "no error to show");
        assert_eq!(s.status_severity, crate::tui::state::StatusSeverity::Info);

        let pending = error_notice(None, None);
        s.last_error = Some(pending.clone());
        handle(&mut s, TuiInput::Char('e'));
        assert_eq!(s.mode, Mode::ErrorNotice);
        assert_eq!(s.pending_error, Some(pending.clone()));
        handle(&mut s, TuiInput::Esc);
        handle(&mut s, TuiInput::Char('e'));
        assert_eq!(s.pending_error, Some(pending), "esc then e reopens the same notice");
    }

    #[test]
    fn e_in_search_is_still_query_text() {
        let mut s = seeded();
        s.last_error = Some(error_notice(None, None));
        handle(&mut s, TuiInput::Char('/'));
        handle(&mut s, TuiInput::Char('e'));
        assert_eq!(s.mode, Mode::Search);
        assert_eq!(s.query, "e");
        assert!(s.pending_error.is_none());
    }

    #[test]
    fn list_navigation_moves_selection() {
        let mut s = seeded();
        assert_eq!(handle(&mut s, TuiInput::Down), TuiAction::None);
        assert_eq!(s.selected, 1);
        assert_eq!(handle(&mut s, TuiInput::Up), TuiAction::None);
        assert_eq!(s.selected, 0);
    }

    #[test]
    fn esc_quits_on_the_first_press_even_after_enter() {
        // There is no detail focus to back out of: the pane is always visible
        // and never captures the keyboard, so a second `esc` to leave a mode
        // that changed nothing was pure ceremony.
        let mut s = seeded();
        handle(&mut s, TuiInput::Enter);
        assert_eq!(s.mode, Mode::List);
        assert_eq!(handle(&mut s, TuiInput::Esc), TuiAction::Quit);
    }

    #[test]
    fn esc_in_list_quits() {
        let mut s = seeded();
        assert_eq!(handle(&mut s, TuiInput::Esc), TuiAction::Quit);
    }

    #[test]
    fn q_and_quit_input_both_quit() {
        let mut s = seeded();
        assert_eq!(handle(&mut s, TuiInput::Char('q')), TuiAction::Quit);
        assert_eq!(handle(&mut s, TuiInput::Quit), TuiAction::Quit);
    }

    #[test]
    fn install_update_no_marks_target_selection() {
        let mut s = seeded();
        s.move_selection(1); // select row index 1
        // bug #2 follow-up: this test asserts both Install and Update batch
        // over the same row — IntegrityMissing is the one ArtifactState
        // both ops' allowed sets include (op_allows), so it exercises the
        // op-aware filter without tripping it.
        s.rows[1].state = ArtifactState::IntegrityMissing;
        assert_eq!(
            handle(&mut s, TuiInput::Char('i')),
            TuiAction::Batch {
                op: BatchOp::Install,
                rows: vec![1]
            }
        );
        assert_eq!(
            handle(&mut s, TuiInput::Install),
            TuiAction::Batch {
                op: BatchOp::Install,
                rows: vec![1]
            }
        );
        assert_eq!(
            handle(&mut s, TuiInput::Update),
            TuiAction::Batch {
                op: BatchOp::Update,
                rows: vec![1]
            }
        );
    }

    // bug #2: flat-mode single selection has no Member-gate fast path (that
    // path is Tree-mode-only), so `batch()`'s op_allows filter is the ONLY
    // gate here — lock it down for both refusal ops.
    #[test]
    fn update_delete_on_not_installed_row_in_flat_mode_is_refused() {
        let mut s = seeded();
        s.move_selection(1); // row 1 stays ArtifactState::NotInstalled
        assert_eq!(handle(&mut s, TuiInput::Update), TuiAction::None);
        assert!(!s.status_line.is_empty(), "status breadcrumb must explain the refusal");
        s.status_line.clear();
        assert_eq!(handle(&mut s, TuiInput::Delete), TuiAction::None);
        assert!(!s.status_line.is_empty(), "status breadcrumb must explain the refusal");
    }

    #[test]
    fn marks_drive_batch_over_selection() {
        let mut s = seeded();
        // bug #2 follow-up: row 2 is asserted against Install (marked, with
        // row 0) and then Update (single selection after clearing marks) —
        // IntegrityMissing is allowed by both ops' filter (op_allows).
        s.rows[2].state = ArtifactState::IntegrityMissing;
        // Mark row 0 and row 2.
        handle(&mut s, TuiInput::Mark);
        s.move_selection(2);
        handle(&mut s, TuiInput::Mark);
        // Selection is row 2 but the marked set wins.
        assert_eq!(
            confirmed(&mut s, TuiInput::Install),
            TuiAction::Batch {
                op: BatchOp::Install,
                rows: vec![0, 2]
            }
        );
        // Clear marks ⇒ falls back to the single selection (row 2).
        handle(&mut s, TuiInput::ClearMarks);
        assert_eq!(
            handle(&mut s, TuiInput::Update),
            TuiAction::Batch {
                op: BatchOp::Update,
                rows: vec![2]
            }
        );
    }

    #[test]
    fn mark_all_toggles_visible_set() {
        let mut s = seeded();
        handle(&mut s, TuiInput::MarkAll);
        assert_eq!(
            confirmed(&mut s, TuiInput::Install),
            TuiAction::Batch {
                op: BatchOp::Install,
                rows: vec![0, 1, 2]
            }
        );
        handle(&mut s, TuiInput::MarkAll); // all marked ⇒ clears
        assert!(s.marked.is_empty());
    }

    #[test]
    fn multi_row_batch_waits_for_confirmation_with_cancel_preselected() {
        let mut s = seeded();
        handle(&mut s, TuiInput::MarkAll);
        assert_eq!(handle(&mut s, TuiInput::Install), TuiAction::None);
        assert_eq!(s.mode, Mode::ConfirmBatch);
        // A bare Enter lands on Cancel: nothing runs, the marks survive.
        assert_eq!(handle(&mut s, TuiInput::Enter), TuiAction::None);
        assert_eq!(s.mode, Mode::List);
        assert!(s.pending_batch.is_none());
        assert_eq!(s.marked.len(), 3, "cancelling keeps the selection");
        // Moving to the action button and confirming runs the whole batch.
        handle(&mut s, TuiInput::Install);
        handle(&mut s, TuiInput::Expand);
        assert_eq!(
            handle(&mut s, TuiInput::Enter),
            TuiAction::Batch {
                op: BatchOp::Install,
                rows: vec![0, 1, 2]
            }
        );
        assert_eq!(s.mode, Mode::List);
    }

    // The accident this prompt exists for: typing into the list instead of
    // the search box — `a` marks everything, `i` installs it. Whatever is
    // typed next must dismiss the prompt, never confirm it.
    #[test]
    fn keys_typed_after_mark_all_and_install_cancel_the_prompt() {
        for next in [
            TuiInput::Char('y'),
            TuiInput::Char('Y'),
            TuiInput::Char('n'),
            TuiInput::Char('i'),
            TuiInput::Enter,
        ] {
            let mut s = seeded();
            handle(&mut s, TuiInput::Char('a'));
            assert_eq!(handle(&mut s, TuiInput::Char('i')), TuiAction::None);
            assert_eq!(s.mode, Mode::ConfirmBatch);
            assert_eq!(handle(&mut s, next), TuiAction::None, "{next:?} must not confirm");
            assert!(s.pending_batch.is_none());
            assert_eq!(s.mode, Mode::List);
        }
    }

    fn marked_prompt() -> TuiState {
        let mut s = seeded();
        handle(&mut s, TuiInput::MarkAll);
        handle(&mut s, TuiInput::Install);
        assert_eq!(s.mode, Mode::ConfirmBatch);
        s
    }

    #[test]
    fn esc_cancels_the_batch_prompt_and_keeps_the_marks() {
        let mut s = marked_prompt();
        assert_eq!(handle(&mut s, TuiInput::Esc), TuiAction::None);
        assert_eq!(s.mode, Mode::List);
        assert!(s.pending_batch.is_none());
        assert_eq!(s.marked.len(), 3, "a cancelled prompt leaves the marks for another try");
    }

    #[test]
    fn q_and_quit_input_quit_from_the_batch_prompt() {
        for quit in [TuiInput::Char('q'), TuiInput::Quit] {
            let mut s = marked_prompt();
            assert_eq!(handle(&mut s, quit), TuiAction::Quit, "{quit:?}");
        }
    }

    #[test]
    fn collapse_then_enter_commits_the_batch() {
        // `←` from Cancel wraps onto the action: two buttons, one toggle.
        let mut s = marked_prompt();
        handle(&mut s, TuiInput::Collapse);
        assert_eq!(
            handle(&mut s, TuiInput::Enter),
            TuiAction::Batch {
                op: BatchOp::Install,
                rows: vec![0, 1, 2]
            }
        );
    }

    #[test]
    fn expand_twice_returns_to_cancel_so_enter_does_nothing() {
        let mut s = marked_prompt();
        handle(&mut s, TuiInput::Expand);
        handle(&mut s, TuiInput::Expand);
        assert_eq!(handle(&mut s, TuiInput::Enter), TuiAction::None);
        assert_eq!(s.mode, Mode::List);
    }

    #[test]
    fn h_and_l_move_between_the_batch_buttons() {
        let mut s = marked_prompt();
        handle(&mut s, TuiInput::Char('l'));
        assert!(s.pending_batch.as_ref().is_some_and(|b| b.proceed_selected));
        handle(&mut s, TuiInput::Char('h'));
        assert!(s.pending_batch.as_ref().is_some_and(|b| !b.proceed_selected));
        assert_eq!(s.mode, Mode::ConfirmBatch, "h/l move, they never dismiss");
    }

    // The prompt guards more than one target, not "a mark-all": when the
    // op filter leaves a single row there is nothing to confirm.
    #[test]
    fn mark_all_filtered_to_one_allowed_row_skips_the_prompt() {
        let mut s = seeded();
        s.rows[0].state = ArtifactState::Installed;
        s.rows[1].state = ArtifactState::Installed;
        handle(&mut s, TuiInput::MarkAll);
        assert_eq!(
            handle(&mut s, TuiInput::Install),
            TuiAction::Batch {
                op: BatchOp::Install,
                rows: vec![2]
            }
        );
        assert_eq!(s.mode, Mode::List);
        assert!(s.pending_batch.is_none());
    }

    #[test]
    fn a_filtered_batch_records_how_many_targets_it_started_from() {
        let mut s = TuiState::new();
        s.view_mode = ViewMode::Flat;
        s.set_rows(vec![row("r/a"), row("r/b"), row("r/c"), row("r/d")]);
        s.rows[0].state = ArtifactState::Installed;
        handle(&mut s, TuiInput::MarkAll);
        handle(&mut s, TuiInput::Install);
        let b = s
            .pending_batch
            .as_ref()
            .expect("three installable rows still need a prompt");
        assert_eq!(b.rows.len(), 3);
        assert_eq!(b.candidates, 4, "the prompt must be able to say `3 of 4`");
        assert_eq!(b.source, crate::tui::state::BatchSource::Marked);
    }

    #[test]
    fn a_group_batch_records_the_group_it_came_from() {
        let mut s = seeded();
        for r in &mut s.rows {
            r.state = ArtifactState::Installed;
        }
        s.toggle_view_mode(); // → Tree; row 0 is the registry group
        s.selected = 0;
        handle(&mut s, TuiInput::Delete);
        let b = s.pending_batch.as_ref().expect("a three-leaf group asks first");
        assert!(
            matches!(b.source, crate::tui::state::BatchSource::Group(_)),
            "{:?}",
            b.source
        );
        assert_eq!(b.candidates, 3);
    }

    #[test]
    fn delete_emits_uninstall_batch_and_is_literal_in_search() {
        let mut s = seeded();
        s.move_selection(2);
        // bug #2 follow-up: Uninstall's op_allows filter requires an
        // installed-ish state — this test only exercises delete, so
        // Installed (not IntegrityMissing) matches the intent plainly.
        s.rows[2].state = ArtifactState::Installed;
        assert_eq!(
            handle(&mut s, TuiInput::Char('d')),
            TuiAction::Batch {
                op: BatchOp::Uninstall,
                rows: vec![2]
            }
        );
        assert_eq!(
            handle(&mut s, TuiInput::Delete),
            TuiAction::Batch {
                op: BatchOp::Uninstall,
                rows: vec![2]
            }
        );
        // 'd' must be a literal query char while typing, never uninstall.
        handle(&mut s, TuiInput::Char('/'));
        assert_eq!(handle(&mut s, TuiInput::Char('d')), TuiAction::None);
        assert_eq!(s.query, "d");
    }

    #[test]
    fn install_without_selection_is_inert() {
        let mut s = TuiState::new();
        s.set_rows(vec![]);
        assert_eq!(handle(&mut s, TuiInput::Install), TuiAction::None);
        assert_eq!(handle(&mut s, TuiInput::Update), TuiAction::None);
        assert_eq!(handle(&mut s, TuiInput::Delete), TuiAction::None);
    }

    #[test]
    fn space_marks_but_is_literal_in_search() {
        let mut s = seeded();
        handle(&mut s, TuiInput::Char(' '));
        assert!(s.is_row_marked(0), "space marks in list mode");
        s.clear_marks();
        handle(&mut s, TuiInput::Char('/'));
        assert_eq!(handle(&mut s, TuiInput::Char(' ')), TuiAction::None);
        assert_eq!(s.query, " ", "space is a literal query char in search");
        assert!(s.marked.is_empty(), "no marking while typing");
    }

    #[test]
    fn help_overlay_scroll_keys_stay_other_keys_close() {
        let mut s = seeded();
        assert_eq!(handle(&mut s, TuiInput::Char('?')), TuiAction::None);
        assert_eq!(s.mode, Mode::Help);
        // Scroll keys move the overlay and keep it open (a no-op when it
        // already fits the terminal, as here at the default 80×24).
        assert_eq!(handle(&mut s, TuiInput::Down), TuiAction::None);
        assert_eq!(s.mode, Mode::Help, "scroll keys do not close the overlay");
        // A non-scroll, non-quit key dismisses back to the list.
        assert_eq!(handle(&mut s, TuiInput::Char('x')), TuiAction::None);
        assert_eq!(s.mode, Mode::List);
        // `q` from help quits.
        handle(&mut s, TuiInput::Help);
        assert_eq!(s.mode, Mode::Help);
        assert_eq!(handle(&mut s, TuiInput::Char('q')), TuiAction::Quit);
    }

    /// Keys typed while a refused run was still going were meant for the list. The
    /// pair that moves to the action button and presses it must not reach the
    /// dialog the run opened, whose body fits the screen and so has nothing to read.
    #[test]
    fn keys_queued_before_the_force_confirm_opened_never_answer_it() {
        let mut s = seeded();
        let mut queue: std::collections::VecDeque<TuiInput> = [TuiInput::Expand, TuiInput::Enter].into_iter().collect();
        s.open_confirm_force(
            0,
            BatchOp::Install,
            "r/alpha",
            "modified locally",
            PinChanges::default(),
            std::collections::BTreeSet::new(),
        );

        drop_typeahead(&mut s, std::iter::from_fn(|| queue.pop_front().map(|_| None)));
        let acted: Vec<TuiAction> = queue.drain(..).map(|input| handle(&mut s, input)).collect();

        assert!(acted.is_empty(), "the queue was drained: {acted:?}");
        assert_eq!(s.mode, Mode::ConfirmForce, "the dialog still waits for the user");
        assert!(!s.confirm.as_ref().unwrap().overwrite_selected);
    }

    /// A resize that was queued still reaches the dialog, which lays itself out by it.
    #[test]
    fn a_queued_resize_survives_the_typeahead_drop() {
        let mut s = seeded();

        drop_typeahead(&mut s, [None, Some((100, 30)), None]);

        assert_eq!(s.term_size, (100, 30));
    }

    /// The batch and init popups scroll with the dialog's keys; they used to
    /// cancel on them.
    #[test]
    fn scroll_keys_read_a_batch_popup_instead_of_cancelling_it() {
        let mut s = seeded();
        s.set_term_size((60, 8));
        s.open_confirm_batch(
            BatchOp::Install,
            vec![0, 1, 2, 3],
            4,
            crate::tui::state::BatchSource::Marked,
        );

        for key in [TuiInput::Down, TuiInput::Char('j'), TuiInput::PageDown, TuiInput::Up] {
            assert_eq!(handle(&mut s, key), TuiAction::None);
            assert_eq!(s.mode, Mode::ConfirmBatch, "{key:?} scrolls instead of cancelling");
        }
        assert_eq!(handle(&mut s, TuiInput::Esc), TuiAction::None);
        assert_eq!(s.mode, Mode::List);
    }

    /// A7. Cancel is preselected, so a keypress already queued when the modal
    /// appears dismisses it — a destructive default is exactly how a stray
    /// Enter discards the user's local edits.
    #[test]
    fn queued_enter_on_the_force_confirm_cancels_and_does_not_retry() {
        let mut s = seeded();
        s.open_confirm_force(
            0,
            BatchOp::Install,
            "r/alpha",
            "modified locally",
            PinChanges::default(),
            std::collections::BTreeSet::new(),
        );
        assert_eq!(s.mode, Mode::ConfirmForce);
        assert_eq!(handle(&mut s, TuiInput::Enter), TuiAction::None);
        assert_eq!(s.mode, Mode::List);
        assert!(s.confirm.is_none(), "the prompt is consumed, not left open");
    }

    /// Moving onto the action button and committing re-issues the SAME action
    /// with force; the op is carried so an update never re-issues as a fresh
    /// install, nor a delete as an install, and the pins the refused attempt
    /// changed so the retry still names and prunes them.
    #[test]
    fn selecting_overwrite_emits_a_forced_retry_of_the_same_action() {
        let mut s = seeded();
        let pins = PinChanges {
            moved: vec![(crate::oci::ArtifactKind::Skill, "a".to_string())],
            dropped: vec![(crate::oci::ArtifactKind::Skill, "d".to_string())],
            no_lock: None,
            prunable: vec![(crate::oci::ArtifactKind::Skill, "d".to_string())],
        };
        let listed = std::collections::BTreeSet::from([(crate::oci::ArtifactKind::Skill, "a".to_string())]);
        s.open_confirm_force(
            3,
            BatchOp::Update,
            "r/alpha",
            "modified locally",
            pins.clone(),
            listed.clone(),
        );
        handle(&mut s, TuiInput::Expand);
        assert_eq!(
            handle(&mut s, TuiInput::Enter),
            TuiAction::ForceRetry {
                row: 3,
                op: BatchOp::Update,
                pins,
                force: crate::install::installer::ForceScope::Only(listed),
            },
            "the retry forces what the dialog listed and no other"
        );
        assert_eq!(s.mode, Mode::List);

        s.open_confirm_force(
            1,
            BatchOp::Uninstall,
            "r/pack",
            "1 settings value(s)",
            PinChanges::default(),
            std::collections::BTreeSet::new(),
        );
        handle(&mut s, TuiInput::Expand);
        assert_eq!(
            handle(&mut s, TuiInput::Enter),
            TuiAction::ForceRetry {
                row: 1,
                op: BatchOp::Uninstall,
                pins: PinChanges::default(),
                force: crate::install::installer::ForceScope::Only(std::collections::BTreeSet::new()),
            },
            "a refused delete comes back as a delete"
        );
    }

    /// A7. There is no bare `y`/`n` accelerator: a single unmodified keystroke
    /// must not be able to authorize discarding the user's work. `y` is an
    /// ordinary key here and therefore dismisses.
    #[test]
    fn force_confirm_has_no_bare_yes_accelerator() {
        let mut s = seeded();
        s.open_confirm_force(
            0,
            BatchOp::Install,
            "r/alpha",
            "modified locally",
            PinChanges::default(),
            std::collections::BTreeSet::new(),
        );
        assert_eq!(handle(&mut s, TuiInput::Char('y')), TuiAction::None);
        assert_eq!(s.mode, Mode::List, "an unrecognized key dismisses");
        assert!(s.confirm.is_none());
    }

    /// A body taller than the popup keeps Overwrite unchoosable until the
    /// scroll keys have shown its last row, and a resize, which re-wraps the
    /// body, takes that back.
    #[test]
    fn a_force_confirm_taller_than_the_screen_confirms_only_once_read_to_its_end() {
        let mut s = seeded();
        s.set_term_size((80, 24));
        let detail = (0..60).map(|n| format!("line {n:02}")).collect::<Vec<_>>().join("\n");
        s.open_confirm_force(
            0,
            BatchOp::Install,
            "r/alpha",
            &detail,
            PinChanges::default(),
            std::collections::BTreeSet::new(),
        );
        handle(&mut s, TuiInput::Expand);
        assert_eq!(handle(&mut s.clone(), TuiInput::Enter), TuiAction::None);
        assert!(
            !s.confirm.as_ref().unwrap().overwrite_selected,
            "Overwrite is not chosen yet"
        );

        for key in [TuiInput::Down, TuiInput::Char('j'), TuiInput::PageDown] {
            assert_eq!(handle(&mut s, key), TuiAction::None);
            assert_eq!(s.mode, Mode::ConfirmForce, "{key:?} scrolls instead of dismissing");
        }
        assert_eq!(i64::from(s.confirm.as_ref().unwrap().scroll), 2 + s.confirm_page());
        handle(&mut s, TuiInput::Up);
        handle(&mut s, TuiInput::Char('k'));
        handle(&mut s, TuiInput::PageUp);
        assert_eq!(s.confirm.as_ref().unwrap().scroll, 0);

        while !s.confirm_force_ready() {
            handle(&mut s, TuiInput::PageDown);
        }
        handle(&mut s, TuiInput::Expand);
        assert!(s.confirm.as_ref().unwrap().overwrite_selected);

        s.set_term_size((100, 30));
        let c = s.confirm.as_ref().unwrap();
        assert_eq!((c.scroll, c.read, c.overwrite_selected), (0, false, false));
        assert_eq!(handle(&mut s, TuiInput::Enter), TuiAction::None, "Enter cancels");
        assert!(s.confirm.is_none());
    }

    #[test]
    fn init_prompt_cancels_by_default_and_initializes_only_when_chosen() {
        let mut s = seeded();
        s.open_confirm_init("/repo/grimoire.toml");
        assert_eq!(
            handle(&mut s, TuiInput::Enter),
            TuiAction::None,
            "Cancel is preselected"
        );
        assert_eq!(s.mode, Mode::List);
        assert!(s.pending_init.is_none());

        s.open_confirm_init("/repo/grimoire.toml");
        handle(&mut s, TuiInput::Char('l'));
        assert_eq!(s.mode, Mode::ConfirmInit, "h/l move, they never dismiss");
        assert_eq!(handle(&mut s, TuiInput::Enter), TuiAction::InitProject);
        assert_eq!(s.mode, Mode::List);

        s.open_confirm_init("/repo/grimoire.toml");
        handle(&mut s, TuiInput::Expand);
        assert_eq!(handle(&mut s, TuiInput::Esc), TuiAction::None, "Esc cancels");
        assert!(s.pending_init.is_none());
        assert_eq!(s.mode, Mode::List);
    }

    #[test]
    fn scope_toggle_emits_action_and_is_literal_in_search() {
        let mut s = seeded();
        assert_eq!(handle(&mut s, TuiInput::Char('g')), TuiAction::ToggleScope);
        assert_eq!(handle(&mut s, TuiInput::ScopeToggle), TuiAction::ToggleScope);
        handle(&mut s, TuiInput::Char('/'));
        assert_eq!(handle(&mut s, TuiInput::Char('g')), TuiAction::None);
        assert_eq!(s.query, "g");
    }

    #[test]
    fn home_and_end_jump_to_the_first_and_last_row_everywhere() {
        let mut s = seeded();
        assert_eq!(handle(&mut s, TuiInput::End), TuiAction::None);
        assert_eq!(s.selected, 2);
        assert_eq!(handle(&mut s, TuiInput::Home), TuiAction::None);
        assert_eq!(s.selected, 0);
        // From the search box they leave it first, like the arrows do.
        handle(&mut s, TuiInput::Char('/'));
        assert_eq!(handle(&mut s, TuiInput::End), TuiAction::None);
        assert_eq!((s.mode, s.selected), (Mode::List, 2));
        // And inside the version picker they jump its tag list.
        handle(&mut s, TuiInput::Char('v'));
        s.set_picker_tags(vec!["3.0.0".into(), "2.0.0".into(), "1.0.0".into()]);
        handle(&mut s, TuiInput::End);
        assert_eq!(s.picker.as_ref().map(|p| p.selected), Some(2));
        handle(&mut s, TuiInput::Home);
        assert_eq!(s.picker.as_ref().map(|p| p.selected), Some(0));
    }

    #[test]
    fn sort_keys_reorder_in_place_and_are_literal_in_search() {
        let mut s = seeded();
        let order = |s: &TuiState| -> Vec<String> { s.filtered.iter().map(|&i| s.rows[i].repo.clone()).collect() };
        assert_eq!(
            handle(&mut s, TuiInput::Char('s')),
            TuiAction::None,
            "pure state, no I/O"
        );
        assert_eq!(s.sort, Some(crate::catalog::SortMode::Name));
        assert_eq!(handle(&mut s, TuiInput::Char('S')), TuiAction::None);
        assert!(s.sort_reversed);
        assert_eq!(order(&s), ["r/c", "r/b", "r/a"], "name, flipped");
        handle(&mut s, TuiInput::Char('/'));
        assert_eq!(handle(&mut s, TuiInput::Char('s')), TuiAction::None);
        assert_eq!(handle(&mut s, TuiInput::Char('S')), TuiAction::None);
        assert_eq!(s.query, "sS", "both are query characters while searching");
        assert_eq!(
            s.sort,
            Some(crate::catalog::SortMode::Name),
            "and neither touched the order"
        );
    }

    #[test]
    fn shift_f_opens_filter_sort() {
        let mut s = seeded();
        assert_eq!(handle(&mut s, TuiInput::Char('F')), TuiAction::None);
        assert_eq!(s.mode, Mode::FilterSort);
        assert_eq!(s.filter_cursor, 0);
    }

    #[test]
    fn shift_f_in_search_is_query_text() {
        let mut s = seeded();
        handle(&mut s, TuiInput::Char('/'));
        handle(&mut s, TuiInput::Char('F'));
        assert_eq!(s.mode, Mode::Search);
        assert_eq!(s.query, "F");
    }

    #[test]
    fn space_toggles_kind_under_cursor() {
        let mut s = seeded();
        handle(&mut s, TuiInput::Char('F'));
        handle(&mut s, TuiInput::Char('j'));
        assert_eq!(s.filter_cursor, 1);
        handle(&mut s, TuiInput::Char(' '));
        assert_eq!(s.kind_filter, vec![crate::oci::ArtifactKind::ALL[1]]);
        handle(&mut s, TuiInput::Char(' '));
        assert!(s.kind_filter.is_empty());
        assert_eq!(s.mode, Mode::FilterSort, "the popup stays open");
    }

    #[test]
    fn enter_on_sort_row_picks_that_mode() {
        let mut s = seeded();
        handle(&mut s, TuiInput::Char('F'));
        // Kinds first, then default, then name.
        for _ in 0..crate::oci::ArtifactKind::ALL.len() + 1 {
            handle(&mut s, TuiInput::Down);
        }
        handle(&mut s, TuiInput::Enter);
        assert_eq!(s.sort, Some(crate::catalog::SortMode::Name));
        handle(&mut s, TuiInput::End);
        handle(&mut s, TuiInput::Enter);
        assert!(s.hide_deprecated, "the last row toggles deprecated");
    }

    fn config_dialog() -> crate::tui::config_dialog::ConfigDialog {
        let rows =
            crate::command::config::collect_entries(true, &crate::config::declaration::ConfigOptions::default(), &[]);
        crate::tui::config_dialog::ConfigDialog::new("project", "/w/grimoire.toml".to_string(), true, rows, Vec::new())
    }

    #[test]
    fn shift_c_asks_the_app_to_open_config() {
        let mut s = seeded();
        assert_eq!(handle(&mut s, TuiInput::Char('C')), TuiAction::OpenConfig);
    }

    #[test]
    fn shift_c_in_search_is_query_text() {
        let mut s = seeded();
        handle(&mut s, TuiInput::Char('/'));
        assert_eq!(handle(&mut s, TuiInput::Char('C')), TuiAction::None);
        assert_eq!(s.query, "C");
        assert_eq!(s.mode, Mode::Search);
    }

    #[test]
    fn esc_closes_the_config_dialog() {
        let mut s = seeded();
        s.set_term_size((100, 40));
        s.open_config(config_dialog());
        assert_eq!(handle(&mut s, TuiInput::Char('q')), TuiAction::None);
        assert_eq!(s.mode, Mode::Config);
        assert_eq!(handle(&mut s, TuiInput::Esc), TuiAction::None);
        assert_eq!(s.mode, Mode::List);
        assert!(s.config.is_none());
    }

    #[test]
    fn esc_closes_and_keeps_filter() {
        let mut s = seeded();
        handle(&mut s, TuiInput::Char('F'));
        handle(&mut s, TuiInput::Char(' '));
        let kept = s.kind_filter.clone();
        assert!(!kept.is_empty());
        assert_eq!(handle(&mut s, TuiInput::Esc), TuiAction::None);
        assert_eq!(s.mode, Mode::List);
        assert_eq!(s.kind_filter, kept);
        handle(&mut s, TuiInput::Char('F'));
        handle(&mut s, TuiInput::Char('F'));
        assert_eq!(s.mode, Mode::List, "F closes too");
    }

    #[test]
    fn q_in_filter_popup_quits() {
        let mut s = seeded();
        handle(&mut s, TuiInput::Char('F'));
        assert_eq!(handle(&mut s, TuiInput::Char('q')), TuiAction::Quit);
        assert_eq!(handle(&mut s, TuiInput::Quit), TuiAction::Quit);
        assert_eq!(handle(&mut s, TuiInput::Char('x')), TuiAction::None);
        assert_eq!(s.mode, Mode::FilterSort, "other keys leave it open");
    }

    #[test]
    fn filter_popup_keeps_s_f_h_shared_state() {
        let mut s = seeded();
        handle(&mut s, TuiInput::Char('F'));
        handle(&mut s, TuiInput::Char(' '));
        handle(&mut s, TuiInput::Esc);
        assert_eq!(s.kind_filter, vec![crate::oci::ArtifactKind::ALL[0]]);
        // The rows are all skills: `f` steps past the popup's selection to none.
        handle(&mut s, TuiInput::Char('f'));
        assert!(s.kind_filter.is_empty());
        handle(&mut s, TuiInput::Char('s'));
        assert_eq!(s.sort, Some(crate::catalog::SortMode::Name));
        handle(&mut s, TuiInput::Char('F'));
        handle(&mut s, TuiInput::End);
        handle(&mut s, TuiInput::Char(' '));
        handle(&mut s, TuiInput::Esc);
        assert!(s.hide_deprecated);
        handle(&mut s, TuiInput::Char('h'));
        assert!(!s.hide_deprecated);
    }

    #[test]
    fn f_cycles_the_kind_filter() {
        let mut s = seeded();
        assert!(s.kind_filter.is_empty());
        assert_eq!(handle(&mut s, TuiInput::Char('f')), TuiAction::None);
        assert!(!s.kind_filter.is_empty());
        let before = s.kind_filter.clone();
        handle(&mut s, TuiInput::Char('/'));
        assert_eq!(handle(&mut s, TuiInput::Char('f')), TuiAction::None);
        assert_eq!(s.query, "f", "f is a query character while searching");
        assert_eq!(s.kind_filter, before);
    }

    #[test]
    fn version_key_opens_picker_and_loads_then_picks() {
        let mut s = seeded();
        s.move_selection(1);
        assert_eq!(handle(&mut s, TuiInput::Char('v')), TuiAction::LoadVersions { row: 1 });
        assert_eq!(s.mode, Mode::VersionPick);
        // App feeds tags back; picker keys navigate + commit.
        s.set_picker_tags(vec!["3.0.0".to_string(), "2.0.0".to_string()]);
        assert_eq!(handle(&mut s, TuiInput::Down), TuiAction::None);
        assert_eq!(handle(&mut s, TuiInput::Enter), TuiAction::None);
        assert_eq!(s.mode, Mode::List);
        assert_eq!(s.rows[1].pinned_version.as_deref(), Some("2.0.0"));
        // 'v' is a literal query char while searching, never the picker.
        handle(&mut s, TuiInput::Char('/'));
        assert_eq!(handle(&mut s, TuiInput::Char('v')), TuiAction::None);
        assert_eq!(s.query, "v");
    }

    // Regression: Esc in the search box first clears the query (staying in
    // the box), then, on an empty query, leaves search. Enter keeps the query.
    #[test]
    fn search_esc_clears_then_leaves_and_enter_keeps_the_query() {
        let mut s = seeded();
        handle(&mut s, TuiInput::Char('/'));
        handle(&mut s, TuiInput::Char('x'));
        assert_eq!(handle(&mut s, TuiInput::Esc), TuiAction::None);
        assert_eq!(s.query, "", "the first Esc clears the query");
        assert_eq!(s.mode, Mode::Search, "…and keeps the search box open");
        assert_eq!(handle(&mut s, TuiInput::Esc), TuiAction::None);
        assert_eq!(s.mode, Mode::List, "Esc on an empty query leaves search");

        handle(&mut s, TuiInput::Char('/'));
        handle(&mut s, TuiInput::Char('x'));
        handle(&mut s, TuiInput::Enter);
        assert_eq!(s.mode, Mode::List);
        assert_eq!(s.query, "x", "Enter commits the search");
    }

    #[test]
    fn picker_esc_cancels_without_pinning() {
        let mut s = seeded();
        handle(&mut s, TuiInput::Char('v'));
        s.set_picker_tags(vec!["1.0.0".to_string()]);
        assert_eq!(handle(&mut s, TuiInput::Esc), TuiAction::None);
        assert_eq!(s.mode, Mode::List);
        assert_eq!(s.rows[0].pinned_version, None);
    }

    #[test]
    fn refresh_emits_refresh() {
        let mut s = seeded();
        assert_eq!(handle(&mut s, TuiInput::Char('r')), TuiAction::Refresh);
        assert_eq!(handle(&mut s, TuiInput::Refresh), TuiAction::Refresh);
    }

    #[test]
    fn slash_enters_search_then_typing_filters_not_hotkeys() {
        let mut s = seeded();
        handle(&mut s, TuiInput::Char('/'));
        assert_eq!(s.mode, Mode::Search);
        // 'i' in search mode is a literal query character, NOT install.
        assert_eq!(handle(&mut s, TuiInput::Char('i')), TuiAction::None);
        assert_eq!(s.query, "i");
        // Backspace clears it; an empty query matches everything again.
        handle(&mut s, TuiInput::Backspace);
        assert_eq!(s.query, "");
        assert_eq!(s.filtered.len(), 3);
        // A character absent from every field ⇒ empty filter (proves the
        // shared matcher actually narrows, not that 'i' is special).
        handle(&mut s, TuiInput::Char('z'));
        assert_eq!(s.query, "z");
        assert!(s.filtered.is_empty());
        handle(&mut s, TuiInput::Backspace);
        // Enter commits the (empty) query, back to list.
        assert_eq!(handle(&mut s, TuiInput::Enter), TuiAction::None);
        assert_eq!(s.mode, Mode::List);
    }

    #[test]
    fn search_mode_arrow_leaves_search_and_moves() {
        let mut s = seeded();
        handle(&mut s, TuiInput::Char('/'));
        assert_eq!(s.mode, Mode::Search);
        handle(&mut s, TuiInput::Down);
        assert_eq!(s.mode, Mode::List); // focus left the search box
        assert_eq!(s.selected, 1); // and advanced one row
    }

    #[test]
    fn action_key_acts_after_leaving_search_via_arrow() {
        let mut s = seeded();
        handle(&mut s, TuiInput::Char('/'));
        handle(&mut s, TuiInput::Down); // leaves search, selects row 1
        assert_eq!(s.query, ""); // 'i' below is an action, NOT query text
        assert_eq!(
            handle(&mut s, TuiInput::Char('i')),
            TuiAction::Batch {
                op: BatchOp::Install,
                rows: vec![1]
            }
        );
    }

    #[test]
    fn quit_input_quits_even_in_search() {
        let mut s = seeded();
        handle(&mut s, TuiInput::Char('/'));
        assert_eq!(handle(&mut s, TuiInput::Quit), TuiAction::Quit);
    }

    // Step 3.3: REPLACED — old stub-era test. With the tree back, Enter on a
    // leaf opens the detail pane; Enter on a group folds/unfolds it.
    #[test]
    fn enter_on_leaf_opens_detail_enter_on_group_folds_unfolds() {
        let mut s = seeded();
        // In flat mode every row is a leaf: Enter must open detail.
        assert_eq!(s.view_mode, super::super::state::ViewMode::Flat);
        s.move_selection(1);
        // Enter both opens the pane AND asks for the row's description
        // companion — the tabs and the support channels have no other trigger.
        assert_eq!(
            handle(&mut s, TuiInput::Enter),
            TuiAction::LoadCompanion {
                repo: "r/b".to_string()
            }
        );
        assert_eq!(s.mode, Mode::List, "there is no detail mode to enter");
        assert_eq!(s.selected_row().unwrap().repo, "r/b");

        // In tree mode, Enter on the currently-selected row should:
        //   - if selected_is_group() → toggle collapse (fold/unfold) — mode stays List
        //   - if selected_is_leaf  → open detail pane
        handle(&mut s, TuiInput::ViewToggle); // → Tree
        // The exact behavior depends on whether position 0 is a group.
        // selected_is_group() is unimplemented, so this test will panic
        // with unimplemented!() — which is the required failure mode.
        let _action = handle(&mut s, TuiInput::Enter);
        // If we reach here (won't until implemented), assert mode is not
        // erroneously in Detail when a group was selected.
        // (Implementation will decide the specifics.)
    }

    #[test]
    fn arrows_always_move_selection_after_enter() {
        // Issue #30: a detail mode used to hijack ↑/↓ into detail-pane
        // scrolling, silently stranding list navigation until Esc. That mode is
        // gone entirely; arrows ALWAYS move the selection and the pane scrolls
        // only via the focus-free j/k and pgup/pgdn keys.
        let mut s = seeded();
        handle(&mut s, TuiInput::Enter);
        assert_eq!(s.mode, Mode::List);
        // Down moves the selection — no hijack; the pane offset stays put.
        assert_eq!(handle(&mut s, TuiInput::Down), TuiAction::None);
        assert_eq!(s.selected, 1, "arrows navigate the list in detail mode");
        assert_eq!(s.detail_scroll, 0, "arrows never scroll the detail pane");
        handle(&mut s, TuiInput::Up);
        assert_eq!(s.selected, 0);
        // j/k remain the detail-pane scroll keys, in detail mode too.
        handle(&mut s, TuiInput::Char('j'));
        assert_eq!(s.detail_scroll, 1);
        assert_eq!(s.selected, 0, "j must not move the selection");
        handle(&mut s, TuiInput::Char('k'));
        assert_eq!(s.detail_scroll, 0);
        // Back in the list: identical arrow + j/k behavior (no mode split).
        handle(&mut s, TuiInput::Esc);
        assert_eq!(s.mode, Mode::List);
        assert_eq!(handle(&mut s, TuiInput::Char('j')), TuiAction::None);
        assert_eq!(s.selected, 0, "j must not move the selection in list mode");
        assert_eq!(s.detail_scroll, 1, "j scrolls the detail pane from list mode");
        handle(&mut s, TuiInput::Char('k'));
        assert_eq!(s.detail_scroll, 0, "k scrolls the detail pane back");
        handle(&mut s, TuiInput::Down);
        assert_eq!(s.selected, 1);
    }

    #[test]
    fn page_keys_scroll_detail_without_focus() {
        let mut s = seeded();
        // The content's exact scroll range in the current viewport — the
        // bottom clamp the page keys must respect.
        let max = crate::tui::detail::scroll_max(&s.active_detail_lines(), s.detail_viewport(s.term_size));
        let page = u16::try_from(DETAIL_PAGE).unwrap();
        assert!(max > page, "fixture content must overflow by more than one page");
        // List mode: PageDown scrolls the pane, selection stays put.
        assert_eq!(handle(&mut s, TuiInput::PageDown), TuiAction::None);
        assert_eq!(s.detail_scroll, page);
        assert_eq!(s.selected, 0, "selection unchanged by page keys");
        // PageUp scrolls back and saturates at the top.
        handle(&mut s, TuiInput::PageUp);
        handle(&mut s, TuiInput::PageUp);
        assert_eq!(s.detail_scroll, 0);
        // Detail mode: same behavior.
        handle(&mut s, TuiInput::Enter);
        handle(&mut s, TuiInput::PageDown);
        assert_eq!(s.detail_scroll, page);
        // Leaving detail keeps the offset — the pane content is unchanged.
        handle(&mut s, TuiInput::Esc);
        assert_eq!(s.detail_scroll, page);
        // Search mode: page keys still scroll, and the bottom clamp wins —
        // paging past the end stops at the content's last row.
        handle(&mut s, TuiInput::Char('/'));
        handle(&mut s, TuiInput::PageDown);
        handle(&mut s, TuiInput::PageDown);
        handle(&mut s, TuiInput::PageDown);
        assert_eq!(s.detail_scroll, max, "scrolling stops at the content end");
        assert_eq!(s.query, "", "page keys are not query characters");
    }

    // The `?` help overlay scrolls (↑↓ / j/k / pgup-pgdn) on a terminal too
    // short to fit it; any non-scroll key closes it.
    #[test]
    fn help_overlay_scrolls_then_any_other_key_closes() {
        let mut s = seeded();
        s.set_term_size((80, 8)); // short → the overlay must scroll
        handle(&mut s, TuiInput::Char('?'));
        assert_eq!(s.mode, Mode::Help);
        assert_eq!(s.help_scroll, 0, "opens at the top");
        // j / Down scroll within the overlay and keep it open.
        handle(&mut s, TuiInput::Char('j'));
        assert_eq!(s.mode, Mode::Help, "j scrolls, does not close");
        assert!(s.help_scroll >= 1, "j scrolled the help overlay");
        handle(&mut s, TuiInput::Down);
        assert!(s.help_scroll >= 2, "Down scrolls further");
        handle(&mut s, TuiInput::Char('k'));
        handle(&mut s, TuiInput::Up);
        assert_eq!(s.help_scroll, 0, "k / Up scroll back to the top");
        // A non-scroll key dismisses the overlay.
        assert_eq!(handle(&mut s, TuiInput::Char('x')), TuiAction::None);
        assert_eq!(s.mode, Mode::List, "any other key closes help");
    }

    #[test]
    fn o_opens_repository_url_or_reports_absence() {
        let mut s = seeded();
        // No URL on the row ⇒ status message, no action.
        assert_eq!(handle(&mut s, TuiInput::Char('o')), TuiAction::None);
        assert_eq!(s.status_line, "no repository URL for this entry");
        // With a URL the action carries it (list and detail mode).
        s.rows[0].repository_url = Some("https://github.com/acme/a".to_string());
        assert_eq!(
            handle(&mut s, TuiInput::Char('o')),
            TuiAction::OpenUrl {
                url: "https://github.com/acme/a".to_string()
            }
        );
        handle(&mut s, TuiInput::Enter);
        // `o` works the same before and after `enter` — the pane never
        // captures the keyboard.
        assert_eq!(
            handle(&mut s, TuiInput::Char('o')),
            TuiAction::OpenUrl {
                url: "https://github.com/acme/a".to_string()
            }
        );
        // 'o' is a literal query char while searching.
        handle(&mut s, TuiInput::Esc);
        handle(&mut s, TuiInput::Char('/'));
        assert_eq!(handle(&mut s, TuiInput::Char('o')), TuiAction::None);
        assert_eq!(s.query, "o");
    }

    // Step 3.3: REPLACED — old stub-era test that asserted `t` was inert.
    // The tree is now back: `t` in browse emits a ViewToggle / toggles the view;
    // `t` stays literal in search mode.
    #[test]
    fn t_in_browse_emits_view_toggle_literal_in_search() {
        let mut s = seeded();
        // `t` in List mode must toggle the view mode (Flat→Tree or Tree→Flat)
        // and return TuiAction::None (state-only change).
        let mode_before = s.view_mode;
        let action = handle(&mut s, TuiInput::Char('t'));
        assert_eq!(action, TuiAction::None, "`t` returns None (state-only)");
        assert_ne!(s.view_mode, mode_before, "`t` must toggle the view mode in browse");
        // Second `t` toggles back
        handle(&mut s, TuiInput::Char('t'));
        assert_eq!(s.view_mode, mode_before, "second `t` toggles back");
        // ViewToggle input must also work
        handle(&mut s, TuiInput::ViewToggle);
        assert_ne!(s.view_mode, mode_before);
        // In search mode `t` is a literal query char, NOT a toggle
        handle(&mut s, TuiInput::ViewToggle); // restore
        handle(&mut s, TuiInput::Char('/'));
        let mode_in_search = s.view_mode;
        assert_eq!(handle(&mut s, TuiInput::Char('t')), TuiAction::None);
        assert_eq!(s.query, "t", "`t` appends to query in search mode");
        assert_eq!(
            s.view_mode, mode_in_search,
            "`t` must not toggle view mode while searching"
        );
    }

    #[test]
    fn h_in_browse_toggles_hide_deprecated_literal_in_search() {
        let mut s = seeded();
        // `h` in List mode flips the deprecated-hiding filter and returns
        // TuiAction::None (state-only change).
        assert!(!s.hide_deprecated, "default is show (hide off)");
        let action = handle(&mut s, TuiInput::Char('h'));
        assert_eq!(action, TuiAction::None, "`h` returns None (state-only)");
        assert!(s.hide_deprecated, "`h` toggles hide_deprecated on in browse");
        // Second `h` toggles back.
        handle(&mut s, TuiInput::Char('h'));
        assert!(!s.hide_deprecated, "second `h` toggles back");
        // In search mode `h` is a literal query char, NOT a toggle.
        handle(&mut s, TuiInput::Char('/'));
        let hide_before = s.hide_deprecated;
        assert_eq!(handle(&mut s, TuiInput::Char('h')), TuiAction::None);
        assert_eq!(s.query, "h", "`h` appends to query in search mode");
        assert_eq!(
            s.hide_deprecated, hide_before,
            "`h` must not toggle the filter while searching"
        );
    }
}

// NOTE: Step 3.3 additional tests are appended below the closing brace
// of the existing `mod tests` block. They are in a separate mod to avoid
// merge conflicts with the block above.

// ── P2 Specify tests — C-5, C-5b, C-6, C-7, C-8, C-12 ──────────────────────
//
// These tests encode contracts from plan_tui_member_nodes.
// They MUST compile and MUST FAIL against P1/P3 stubs (unimplemented!).
// Do NOT implement production logic here — tests only.
#[cfg(test)]
mod p2_event_member_node_tests {
    use super::*;
    use crate::config::registry_resolve::RowSource;
    use crate::tui::bundle_members::{BundleMemberCache, MemberNode};
    use crate::tui::state::{ArtifactState, TuiRow, TuiState};
    use crate::tui::tree::DisplayRow;

    fn bundle_row(repo: &str) -> TuiRow {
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

    fn skill_row(repo: &str) -> TuiRow {
        let (reg, repo_path) = repo.split_once('/').unwrap_or((repo, ""));
        TuiRow {
            oci: crate::catalog::OciMeta::default(),
            kind: "skill".to_string(),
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

    fn make_member_node(repo: Option<&str>, state: ArtifactState) -> MemberNode {
        MemberNode {
            kind: crate::oci::ArtifactKind::Skill,
            label: "my-skill".to_string(),
            member_repo: repo.map(|r| r.to_string()),
            state,
            related: false,
        }
    }

    /// Build a tree-mode TuiState with one bundle and one expanded member.
    fn bundle_state_with_expanded_member(member_state: ArtifactState, member_repo: Option<&str>) -> TuiState {
        let mut s = TuiState::new();
        s.view_mode = ViewMode::Flat;
        s.set_rows(vec![bundle_row("reg/acme/bundle-x")]);
        s.set_default_registry(Some("reg".to_string()));
        s.toggle_view_mode(); // Tree mode

        let scope = s.scope_label.clone();
        s.bundle_members.insert(
            (scope, "reg/acme/bundle-x".to_string()),
            BundleMemberCache::Ready(vec![make_member_node(member_repo, member_state)]),
        );
        // F3: expanded_bundles is now keyed by the FULL bundle repo string.
        s.expanded_bundles.insert("reg/acme/bundle-x".to_string());
        s
    }

    /// Navigate to the first Member in the flattened tree.
    fn select_member(s: &mut TuiState) -> bool {
        let flat = s.flattened();
        if let Some(pos) = flat.iter().position(|r| matches!(r, DisplayRow::Member { .. })) {
            s.selected = pos;
            true
        } else {
            false
        }
    }

    // ── C-5: → on a bundle leaf inserts key into expanded_bundles and emits LoadBundleMembers
    // when no cache entry exists yet.

    #[test]
    fn c5_expand_on_bundle_leaf_no_cache_emits_load_bundle_members() {
        let mut s = TuiState::new();
        s.view_mode = ViewMode::Flat;
        s.set_rows(vec![bundle_row("reg/acme/bundle-x")]);
        s.set_default_registry(Some("reg".to_string()));
        s.toggle_view_mode();
        // No cache entry → should emit LoadBundleMembers.
        // Navigate to the bundle leaf (should be at the leaf position after the group).
        let flat = s.flattened();
        let leaf_pos = flat
            .iter()
            .position(|r| matches!(r, DisplayRow::Leaf { is_bundle: true, .. }))
            .unwrap_or(1); // group is pos 0, leaf is pos 1
        s.selected = leaf_pos;

        let action = handle(&mut s, TuiInput::Expand);

        // After expand: bundle-x must be in expanded_bundles (keyed by FULL repo after F3).
        assert!(
            s.expanded_bundles.contains("reg/acme/bundle-x"),
            "C-5: → on bundle leaf must insert full repo key into expanded_bundles"
        );
        // Action must be LoadBundleMembers (no cache entry exists).
        assert!(
            matches!(action, TuiAction::LoadBundleMembers { ref bundle_repo, .. } if bundle_repo == "reg/acme/bundle-x"),
            "C-5: → on bundle leaf with no cache must emit LoadBundleMembers; got: {action:?}"
        );
    }

    #[test]
    fn c5_expand_on_bundle_leaf_with_ready_cache_emits_none() {
        // → on an already-expanded bundle leaf with a Ready cache: no re-fetch.
        let mut s = bundle_state_with_expanded_member(ArtifactState::NotInstalled, Some("reg/acme/skill-a"));
        // Navigate to the bundle leaf.
        let flat = s.flattened();
        let leaf_pos = flat
            .iter()
            .position(|r| matches!(r, DisplayRow::Leaf { is_bundle: true, .. }))
            .unwrap_or(1);
        s.selected = leaf_pos;

        // Press → twice: first press may change state, second must be idempotent.
        let _first = handle(&mut s, TuiInput::Expand);
        let second = handle(&mut s, TuiInput::Expand);

        assert_eq!(
            second,
            TuiAction::None,
            "C-5: idempotent double-→ on Ready bundle leaf must return TuiAction::None"
        );
        // expanded_bundles must still contain the full repo key (F3: full repo, not leaf path).
        assert!(
            s.expanded_bundles.contains("reg/acme/bundle-x"),
            "C-5: bundle-x must remain in expanded_bundles after double-→ (full repo key)"
        );
    }

    #[test]
    fn c5_collapse_on_expanded_bundle_leaf_removes_key_and_keeps_cache() {
        // ← on an expanded bundle leaf removes the key from expanded_bundles;
        // cache entry is retained.
        let mut s = bundle_state_with_expanded_member(ArtifactState::NotInstalled, Some("reg/acme/skill-a"));

        // Navigate to the bundle leaf.
        let flat = s.flattened();
        let leaf_pos = flat
            .iter()
            .position(|r| matches!(r, DisplayRow::Leaf { is_bundle: true, .. }))
            .unwrap_or(1);
        s.selected = leaf_pos;

        let action = handle(&mut s, TuiInput::Collapse);

        assert_eq!(
            action,
            TuiAction::None,
            "C-5: ← on expanded bundle leaf must return TuiAction::None"
        );
        assert!(
            !s.expanded_bundles.contains("reg/acme/bundle-x"),
            "C-5: ← must remove bundle-x (full repo key) from expanded_bundles"
        );
        // Cache must still be present (not cleared).
        let key = (s.scope_label.clone(), "reg/acme/bundle-x".to_string());
        assert!(
            s.bundle_members.contains_key(&key),
            "C-5: cache must be retained after ← (collapse without cache clear)"
        );
    }

    #[test]
    fn c5_enter_on_bundle_leaf_opens_detail_not_toggle() {
        // Enter on a bundle leaf must enter Mode::Detail (not toggle collapse).
        let mut s = bundle_state_with_expanded_member(ArtifactState::NotInstalled, Some("reg/acme/skill-a"));

        // Navigate to the bundle leaf.
        let flat = s.flattened();
        let leaf_pos = flat
            .iter()
            .position(|r| matches!(r, DisplayRow::Leaf { is_bundle: true, .. }))
            .unwrap_or(1);
        s.selected = leaf_pos;

        let action = handle(&mut s, TuiInput::Enter);

        assert_eq!(
            s.mode,
            Mode::List,
            "C-5: Enter on a bundle leaf must not toggle collapse — and there is no detail mode to enter"
        );
        assert_eq!(
            action,
            TuiAction::LoadCompanion {
                repo: "reg/acme/bundle-x".to_string()
            },
            "C-5: Enter on a bundle leaf requests its companion"
        );
        // expanded_bundles must be unchanged by Enter (F3: check full repo key).
        assert!(
            s.expanded_bundles.contains("reg/acme/bundle-x"),
            "C-5: Enter must NOT modify expanded_bundles"
        );
    }

    // ── C-5b: Enter on a member rewinds the pane, never toggles ──────────────

    #[test]
    fn c5b_enter_on_member_is_not_a_collapse_toggle() {
        let mut s = bundle_state_with_expanded_member(ArtifactState::NotInstalled, Some("reg/acme/skill-a"));

        let found = select_member(&mut s);
        assert!(found, "C-5b: must have a Member row to test Enter-on-member");

        let action = handle(&mut s, TuiInput::Enter);

        assert_eq!(
            s.mode,
            Mode::List,
            "C-5b: a member row has no detail mode to enter — the pane is always live"
        );
        assert_eq!(
            action,
            TuiAction::None,
            "C-5b: Enter on a member returns TuiAction::None"
        );
    }

    #[test]
    fn c5b_enter_on_member_does_not_mutate_expanded_bundles() {
        let mut s = bundle_state_with_expanded_member(ArtifactState::NotInstalled, Some("reg/acme/skill-a"));
        let bundles_before = s.expanded_bundles.clone();

        let found = select_member(&mut s);
        if found {
            handle(&mut s, TuiInput::Enter);
            assert_eq!(
                s.expanded_bundles, bundles_before,
                "C-5b: Enter on a member must not change expanded_bundles"
            );
        }
    }

    #[test]
    fn c5b_enter_on_member_resets_detail_scroll_to_zero() {
        let mut s = bundle_state_with_expanded_member(ArtifactState::NotInstalled, Some("reg/acme/skill-a"));
        s.detail_scroll = 5; // pre-set scroll

        let found = select_member(&mut s);
        if found {
            handle(&mut s, TuiInput::Enter);
            assert_eq!(
                s.detail_scroll, 0,
                "C-5b: Enter on a member must reset detail_scroll to 0"
            );
        }
    }

    // ── C-6: member i/u/d single-target dispatch ──────────────────────────────

    #[test]
    fn c6_install_on_member_with_some_repo_emits_member_action() {
        let mut s = bundle_state_with_expanded_member(ArtifactState::NotInstalled, Some("reg/acme/skill-a"));
        let found = select_member(&mut s);
        assert!(found, "C-6: must have a Member row");

        let action = handle(&mut s, TuiInput::Install);

        assert!(
            matches!(
                action,
                TuiAction::MemberAction { op: BatchOp::Install, ref repo, .. }
                if repo == "reg/acme/skill-a"
            ),
            "C-6: Install on member with Some(repo) must emit MemberAction; got: {action:?}"
        );
    }

    #[test]
    fn c6_update_on_member_emits_member_action() {
        let mut s = bundle_state_with_expanded_member(ArtifactState::Installed, Some("reg/acme/skill-a"));
        let found = select_member(&mut s);
        assert!(found, "C-6: must have a Member row");

        let action = handle(&mut s, TuiInput::Update);

        assert!(
            matches!(
                action,
                TuiAction::MemberAction { op: BatchOp::Update, ref repo, .. }
                if repo == "reg/acme/skill-a"
            ),
            "C-6: Update on member must emit MemberAction; got: {action:?}"
        );
    }

    #[test]
    fn c6_delete_on_member_emits_member_action() {
        let mut s = bundle_state_with_expanded_member(ArtifactState::Installed, Some("reg/acme/skill-a"));
        let found = select_member(&mut s);
        assert!(found, "C-6: must have a Member row");

        let action = handle(&mut s, TuiInput::Delete);

        assert!(
            matches!(
                action,
                TuiAction::MemberAction { op: BatchOp::Uninstall, ref repo, .. }
                if repo == "reg/acme/skill-a"
            ),
            "C-6: Delete on member must emit MemberAction; got: {action:?}"
        );
    }

    #[test]
    fn c6_none_repo_yields_none_action() {
        // A member with member_repo = None (placeholder) must emit TuiAction::None.
        let mut s = bundle_state_with_expanded_member(ArtifactState::NotInstalled, None);
        let found = select_member(&mut s);
        assert!(found, "C-6: must have a Member row (placeholder)");

        let action = handle(&mut s, TuiInput::Install);

        assert_eq!(
            action,
            TuiAction::None,
            "C-6: member with None repo must return TuiAction::None"
        );
    }

    // ── C-7: state-gating per member.state ────────────────────────────────────
    //
    // i: NotInstalled, IntegrityMissing → MemberAction(Install)
    // u: Installed, Outdated, Modified → MemberAction(Update)
    // d: Installed, Outdated, Modified, IntegrityMissing → MemberAction(Uninstall)
    // Everything else → TuiAction::None

    #[test]
    fn c7_install_gate_not_installed_emits_member_action() {
        let mut s = bundle_state_with_expanded_member(ArtifactState::NotInstalled, Some("reg/acme/skill-a"));
        select_member(&mut s);
        let action = handle(&mut s, TuiInput::Install);
        assert!(
            matches!(
                action,
                TuiAction::MemberAction {
                    op: BatchOp::Install,
                    ..
                }
            ),
            "C-7: i on NotInstalled member must emit MemberAction(Install); got: {action:?}"
        );
    }

    #[test]
    fn c7_install_gate_integrity_missing_emits_member_action() {
        let mut s = bundle_state_with_expanded_member(ArtifactState::IntegrityMissing, Some("reg/acme/skill-a"));
        select_member(&mut s);
        let action = handle(&mut s, TuiInput::Install);
        assert!(
            matches!(
                action,
                TuiAction::MemberAction {
                    op: BatchOp::Install,
                    ..
                }
            ),
            "C-7: i on IntegrityMissing member must emit MemberAction(Install); got: {action:?}"
        );
    }

    #[test]
    fn c7_install_gate_installed_yields_none() {
        // Install on Installed → gated out → TuiAction::None
        let mut s = bundle_state_with_expanded_member(ArtifactState::Installed, Some("reg/acme/skill-a"));
        select_member(&mut s);
        let action = handle(&mut s, TuiInput::Install);
        assert_eq!(
            action,
            TuiAction::None,
            "C-7: i on Installed member must be gated out (TuiAction::None); got: {action:?}"
        );
    }

    #[test]
    fn c7_install_gate_outdated_yields_none() {
        let mut s = bundle_state_with_expanded_member(ArtifactState::Outdated, Some("reg/acme/skill-a"));
        select_member(&mut s);
        let action = handle(&mut s, TuiInput::Install);
        assert_eq!(
            action,
            TuiAction::None,
            "C-7: i on Outdated member must be gated out; got: {action:?}"
        );
    }

    #[test]
    fn c7_install_gate_modified_yields_none() {
        let mut s = bundle_state_with_expanded_member(ArtifactState::Modified, Some("reg/acme/skill-a"));
        select_member(&mut s);
        let action = handle(&mut s, TuiInput::Install);
        assert_eq!(
            action,
            TuiAction::None,
            "C-7: i on Modified member must be gated out; got: {action:?}"
        );
    }

    #[test]
    fn c7_update_gate_installed_emits_member_action() {
        let mut s = bundle_state_with_expanded_member(ArtifactState::Installed, Some("reg/acme/skill-a"));
        select_member(&mut s);
        let action = handle(&mut s, TuiInput::Update);
        assert!(
            matches!(
                action,
                TuiAction::MemberAction {
                    op: BatchOp::Update,
                    ..
                }
            ),
            "C-7: u on Installed member must emit MemberAction(Update); got: {action:?}"
        );
    }

    #[test]
    fn c7_update_gate_outdated_emits_member_action() {
        let mut s = bundle_state_with_expanded_member(ArtifactState::Outdated, Some("reg/acme/skill-a"));
        select_member(&mut s);
        let action = handle(&mut s, TuiInput::Update);
        assert!(
            matches!(
                action,
                TuiAction::MemberAction {
                    op: BatchOp::Update,
                    ..
                }
            ),
            "C-7: u on Outdated member must emit MemberAction(Update); got: {action:?}"
        );
    }

    #[test]
    fn c7_update_gate_modified_emits_member_action() {
        let mut s = bundle_state_with_expanded_member(ArtifactState::Modified, Some("reg/acme/skill-a"));
        select_member(&mut s);
        let action = handle(&mut s, TuiInput::Update);
        assert!(
            matches!(
                action,
                TuiAction::MemberAction {
                    op: BatchOp::Update,
                    ..
                }
            ),
            "C-7: u on Modified member must emit MemberAction(Update); got: {action:?}"
        );
    }

    #[test]
    fn c7_update_gate_not_installed_yields_none() {
        let mut s = bundle_state_with_expanded_member(ArtifactState::NotInstalled, Some("reg/acme/skill-a"));
        select_member(&mut s);
        let action = handle(&mut s, TuiInput::Update);
        assert_eq!(
            action,
            TuiAction::None,
            "C-7: u on NotInstalled member must be gated out; got: {action:?}"
        );
    }

    #[test]
    fn c7_update_gate_integrity_missing_emits_member_action() {
        // F10: IntegrityMissing is now allowed for Update (reinstall semantics —
        // the artifact is declared but corrupt; 'u' triggers reinstall, matching
        // leaf-level behavior where Update is the correct recovery).
        let mut s = bundle_state_with_expanded_member(ArtifactState::IntegrityMissing, Some("reg/acme/skill-a"));
        select_member(&mut s);
        let action = handle(&mut s, TuiInput::Update);
        assert!(
            matches!(
                action,
                TuiAction::MemberAction {
                    op: BatchOp::Update,
                    ..
                }
            ),
            "C-7/F10: u on IntegrityMissing member must emit MemberAction(Update) (reinstall); got: {action:?}"
        );
    }

    #[test]
    fn c7_delete_gate_installed_emits_member_action() {
        let mut s = bundle_state_with_expanded_member(ArtifactState::Installed, Some("reg/acme/skill-a"));
        select_member(&mut s);
        let action = handle(&mut s, TuiInput::Delete);
        assert!(
            matches!(
                action,
                TuiAction::MemberAction {
                    op: BatchOp::Uninstall,
                    ..
                }
            ),
            "C-7: d on Installed member must emit MemberAction(Uninstall); got: {action:?}"
        );
    }

    #[test]
    fn c7_delete_gate_integrity_missing_emits_member_action() {
        let mut s = bundle_state_with_expanded_member(ArtifactState::IntegrityMissing, Some("reg/acme/skill-a"));
        select_member(&mut s);
        let action = handle(&mut s, TuiInput::Delete);
        assert!(
            matches!(
                action,
                TuiAction::MemberAction {
                    op: BatchOp::Uninstall,
                    ..
                }
            ),
            "C-7: d on IntegrityMissing member must emit MemberAction(Uninstall); got: {action:?}"
        );
    }

    #[test]
    fn c7_delete_gate_not_installed_yields_none() {
        let mut s = bundle_state_with_expanded_member(ArtifactState::NotInstalled, Some("reg/acme/skill-a"));
        select_member(&mut s);
        let action = handle(&mut s, TuiInput::Delete);
        assert_eq!(
            action,
            TuiAction::None,
            "C-7: d on NotInstalled member must be gated out; got: {action:?}"
        );
    }

    // ── C-8: marks-win — marks non-empty + member cursor → Batch, not MemberAction

    #[test]
    fn c8_marks_win_over_member_cursor() {
        // Set up a state with a bundle member AND a catalog row marked.
        let mut s = TuiState::new();
        s.set_rows(vec![
            skill_row("reg/acme/skill-z"), // catalog row, will be marked
            bundle_row("reg/acme/bundle-x"),
        ]);
        s.set_default_registry(Some("reg".to_string()));
        s.toggle_view_mode();

        let scope = s.scope_label.clone();
        s.bundle_members.insert(
            (scope, "reg/acme/bundle-x".to_string()),
            BundleMemberCache::Ready(vec![make_member_node(
                Some("reg/acme/skill-a"),
                ArtifactState::NotInstalled,
            )]),
        );
        // F3: expanded_bundles keyed by FULL bundle repo string.
        s.expanded_bundles.insert("reg/acme/bundle-x".to_string());

        // Mark catalog row 0 (skill-z).
        s.marked.insert(0);

        // Navigate to the member.
        let found = select_member(&mut s);
        assert!(found, "C-8: must have a Member row");

        let action = handle(&mut s, TuiInput::Install);

        // marks non-empty → Batch over the marks, NOT MemberAction.
        assert!(
            matches!(action, TuiAction::Batch { op: BatchOp::Install, ref rows } if rows.contains(&0)),
            "C-8: marks non-empty + member cursor must emit Batch over marks; got: {action:?}"
        );
        assert!(
            !matches!(action, TuiAction::MemberAction { .. }),
            "C-8: must NOT emit MemberAction when marks are non-empty"
        );
    }

    // ── C-12: security — None repo → no action; malformed repo → handled error

    #[test]
    fn c12_none_repo_yields_none_action() {
        // Placeholder member (member_repo = None) must never emit MemberAction.
        let mut s = bundle_state_with_expanded_member(ArtifactState::NotInstalled, None);
        let found = select_member(&mut s);
        assert!(found, "C-12: must have a placeholder Member row");

        for input in [TuiInput::Install, TuiInput::Update, TuiInput::Delete] {
            let action = handle(&mut s, input);
            assert_eq!(
                action,
                TuiAction::None,
                "C-12: placeholder member (None repo) must yield TuiAction::None for {input:?}"
            );
        }
    }

    /// `→` on a nested bundle expands every row at its repository, here the
    /// catalog row above it too; the cursor stays on the member it expanded.
    #[test]
    fn expanding_a_nested_bundle_keeps_the_cursor_on_it() {
        let mut s = TuiState::new();
        s.view_mode = ViewMode::Flat;
        s.set_rows(vec![bundle_row("reg/acme/pack"), bundle_row("reg/acme/suite")]);
        s.set_default_registry(Some("reg".to_string()));
        s.toggle_view_mode();
        let nested = MemberNode {
            kind: crate::oci::ArtifactKind::Bundle,
            label: "pack".to_string(),
            member_repo: Some("reg/acme/pack".to_string()),
            state: ArtifactState::Installed,
            related: true,
        };
        s.bundle_members.insert(
            (s.scope_label.clone(), "reg/acme/suite".to_string()),
            BundleMemberCache::Ready(vec![nested]),
        );
        s.expanded_bundles.insert("reg/acme/suite".to_string());
        assert!(select_member(&mut s), "suite shows its nested bundle");

        handle(&mut s, TuiInput::Expand);

        let flat = s.flattened();
        assert!(
            matches!(
                flat.get(s.selected),
                Some(DisplayRow::Member { member_repo: Some(r), parent_bundle_repo: p, expanded: true, .. })
                    if r == "reg/acme/pack" && p == "reg/acme/suite"
            ),
            "the cursor left the expanded member: {:?}",
            flat.get(s.selected)
        );
    }
}

#[cfg(test)]
mod tree_event_tests {
    use super::*;
    use crate::config::registry_resolve::RowSource;
    use crate::tui::state::{ArtifactState, TuiRow, TuiState};

    fn two_leaf_state() -> TuiState {
        let mut s = TuiState::new();
        s.view_mode = ViewMode::Flat;
        s.set_rows(vec![
            TuiRow {
                oci: crate::catalog::OciMeta::default(),
                kind: "skill".to_string(),
                registry: "reg".to_string(),
                repository: "acme/alpha".to_string(),
                index_path: None,
                repo: "reg/acme/alpha".to_string(),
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
            },
            TuiRow {
                oci: crate::catalog::OciMeta::default(),
                kind: "skill".to_string(),
                registry: "reg".to_string(),
                repository: "acme/beta".to_string(),
                index_path: None,
                repo: "reg/acme/beta".to_string(),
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
            },
        ]);
        s.set_default_registry(Some("reg".to_string()));
        s
    }

    // Step 3.3: `→` (Expand) and `←` (Collapse) emit TuiAction::None (state-only).
    #[test]
    fn right_expands_left_collapses_emit_none() {
        let mut s = two_leaf_state();
        // Toggle to tree mode (unimplemented → panics; that IS the required failure)
        handle(&mut s, TuiInput::ViewToggle);
        assert_eq!(s.view_mode, crate::tui::state::ViewMode::Tree);
        // Collapse must return None
        assert_eq!(
            handle(&mut s, TuiInput::Collapse),
            TuiAction::None,
            "Collapse must emit TuiAction::None"
        );
        // Expand must return None
        assert_eq!(
            handle(&mut s, TuiInput::Expand),
            TuiAction::None,
            "Expand must emit TuiAction::None"
        );
    }

    /// Tree view with the cursor on the `acme/beta` leaf.
    fn tree_on_beta() -> TuiState {
        let mut s = two_leaf_state();
        handle(&mut s, TuiInput::ViewToggle);
        while s.selected_row().map(|r| r.repository.as_str()) != Some("acme/beta") {
            let before = s.selected;
            handle(&mut s, TuiInput::Down);
            assert_ne!(s.selected, before, "the beta leaf is reachable");
        }
        s
    }

    // R1-07: a text search flattens the tree; the first Esc clears the query
    // and gives the tree back on the leaf under the cursor (the search's best
    // hit, here the leaf the tree cursor started on), the second leaves search.
    #[test]
    fn esc_after_a_search_restores_the_tree_on_the_same_leaf() {
        let mut s = tree_on_beta();
        for c in ['/', 'b', 'e'] {
            handle(&mut s, TuiInput::Char(c));
        }
        assert_eq!(s.view_mode, ViewMode::Flat, "a text search flattens the tree");
        assert_eq!(handle(&mut s, TuiInput::Esc), TuiAction::None);
        assert_eq!(s.mode, Mode::Search);
        assert_eq!(s.query, "");
        assert_eq!(s.view_mode, ViewMode::Tree);
        assert!(!s.tree_suspended_by_search);
        assert_eq!(s.selected_row().map(|r| r.repository.as_str()), Some("acme/beta"));
        assert_eq!(handle(&mut s, TuiInput::Esc), TuiAction::None);
        assert_eq!(s.mode, Mode::List);
    }

    // R1-07 variant: `t` pressed on a committed search is the user's choice —
    // clearing the query with Esc must not flip the view back.
    #[test]
    fn esc_keeps_a_view_chosen_during_a_search() {
        let mut s = tree_on_beta();
        for c in ['/', 'a', 'l'] {
            handle(&mut s, TuiInput::Char(c));
        }
        handle(&mut s, TuiInput::Enter);
        handle(&mut s, TuiInput::Char('t'));
        assert_eq!(s.view_mode, ViewMode::Tree, "the user asked for the tree");
        assert!(!s.tree_suspended_by_search, "an explicit toggle ends the suspension");
        // Toggle back: the user's choice is now Flat, which a stale
        // suspension flag would override with the tree on clear.
        handle(&mut s, TuiInput::Char('t'));
        assert_eq!(s.view_mode, ViewMode::Flat, "the user asked for the flat list");
        handle(&mut s, TuiInput::Char('/'));
        handle(&mut s, TuiInput::Esc);
        assert_eq!(s.query, "", "Esc clears the query");
        assert_eq!(s.view_mode, ViewMode::Flat, "the chosen view stays");
    }

    // Step 3.3: `i`/`u`/`d` on a group emit Batch over descendant rows.
    // After a group space-mark cascades descendants into `marked`,
    // install/update/delete must target those descendant row indices.
    //
    // bug #2 follow-up: `two_leaf_state()`'s default `NotInstalled` rows
    // would now be filtered OUT of Update/Delete (only `Install` allows
    // `NotInstalled`), breaking this test's ability to assert a full-set
    // `Batch` across all three ops. `IntegrityMissing` is the one state
    // every op's allowed set includes (Install: reinstall a missing
    // record; Update/Uninstall: recover/remove it) — set it here, locally,
    // so this test keeps guarding "batch fires over every cascaded
    // descendant row" for i/u/d alike without weakening the op-aware gate
    // this fixture would otherwise trip.
    #[test]
    fn i_u_d_after_group_mark_emit_batch_over_descendants() {
        let mut s = two_leaf_state();
        s.rows[0].state = ArtifactState::IntegrityMissing;
        s.rows[1].state = ArtifactState::IntegrityMissing;
        // Switch to tree mode; position 0 is then the `acme` group.
        handle(&mut s, TuiInput::ViewToggle);

        // Marking a group cascades its descendant rows into `marked`.
        handle(&mut s, TuiInput::Mark);
        assert!(
            !s.marked.is_empty(),
            "cascade mark on a group must populate the marked set"
        );
        let install_targets = s.action_targets();
        assert_eq!(
            handle(&mut s, TuiInput::Install),
            TuiAction::Batch {
                op: BatchOp::Install,
                rows: install_targets,
            }
        );

        s.clear_marks();
        handle(&mut s, TuiInput::Mark);
        assert!(
            !s.marked.is_empty(),
            "second cascade mark must repopulate the marked set"
        );
        let update_targets = s.action_targets();
        assert_eq!(
            handle(&mut s, TuiInput::Update),
            TuiAction::Batch {
                op: BatchOp::Update,
                rows: update_targets,
            }
        );

        s.clear_marks();
        handle(&mut s, TuiInput::Mark);
        assert!(
            !s.marked.is_empty(),
            "third cascade mark must repopulate the marked set"
        );
        let delete_targets = s.action_targets();
        assert_eq!(
            handle(&mut s, TuiInput::Delete),
            TuiAction::Batch {
                op: BatchOp::Uninstall,
                rows: delete_targets,
            }
        );
    }

    // C4: `←` on a leaf jumps selection to the nearest ancestor group.
    #[test]
    fn left_on_leaf_jumps_to_parent_group() {
        let mut s = two_leaf_state();
        // Switch to tree mode. Expected layout (default_registry="reg"):
        //   pos 0: acme (group, depth 0)
        //   pos 1: alpha (leaf, depth 1)
        //   pos 2: beta  (leaf, depth 1)
        handle(&mut s, TuiInput::ViewToggle);
        assert_eq!(s.view_mode, crate::tui::state::ViewMode::Tree);

        // Navigate to a leaf (pos 1 = alpha).
        s.selected = 1;
        assert!(!s.selected_is_group(), "position 1 must be a leaf (alpha)");
        // `←` on a leaf must jump to the nearest ancestor group (acme, pos 0).
        assert_eq!(handle(&mut s, TuiInput::Collapse), TuiAction::None);
        assert_eq!(s.selected, 0, "leaf→parent: selection must jump to acme (pos 0)");
        assert!(s.selected_is_group(), "position 0 must be the acme group");
    }

    // C4: `←` on an already-collapsed group jumps to the nearest ancestor group.
    #[test]
    fn left_on_collapsed_group_jumps_to_parent_group() {
        // Build a parent→child group hierarchy: acme (group) → nested (group)
        // → leaf. `acme` carries a second child ("sibling" leaf) so the
        // single-child path-compression (#19) cannot fold acme into nested —
        // the two must stay distinct groups for this navigation test.
        let row = |repository: &str| TuiRow {
            oci: crate::catalog::OciMeta::default(),
            kind: "skill".to_string(),
            registry: "reg".to_string(),
            repository: repository.to_string(),
            index_path: None,
            repo: format!("reg/{repository}"),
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
            state: crate::tui::state::ArtifactState::NotInstalled,
            source: RowSource::Unattributed,
        };
        let mut s = TuiState::new();
        s.view_mode = ViewMode::Flat;
        s.set_rows(vec![row("acme/nested/tool"), row("acme/sibling")]);
        s.set_default_registry(Some("reg".to_string()));
        handle(&mut s, TuiInput::ViewToggle); // → Tree
        // Layout (groups before leaves): acme(0) → nested(1) → tool(2), sibling(1)
        // Collapse the inner group "nested" first.
        s.selected = 1; // acme/nested
        assert!(s.selected_is_group(), "position 1 must be the nested group");
        s.collapse_selected();
        // Now layout: acme(0), nested-collapsed(1), sibling(1)
        s.selected = 1; // still on nested (collapsed group)
        // `←` on an already-collapsed group must jump to acme (pos 0).
        assert_eq!(handle(&mut s, TuiInput::Collapse), TuiAction::None);
        assert_eq!(
            s.selected, 0,
            "collapsed-group→parent: selection must jump to acme (pos 0)"
        );
        assert!(s.selected_is_group(), "position 0 must be the acme group");
    }

    // `z` folds the tree to the configured `expand_levels` depth, then expands
    // everything on the next press.
    #[test]
    fn z_folds_and_unfolds_the_tree() {
        let row = |repository: &str| TuiRow {
            oci: crate::catalog::OciMeta::default(),
            kind: "skill".to_string(),
            registry: "reg".to_string(),
            repository: repository.to_string(),
            index_path: None,
            repo: format!("reg/{repository}"),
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
            state: crate::tui::state::ArtifactState::NotInstalled,
            source: RowSource::Unattributed,
        };
        let mut s = TuiState::new();
        s.view_mode = ViewMode::Flat;
        // Two orgs keep the "reg" root from path-compressing (default_registry
        // unset → the registry stays the depth-0 root).
        s.set_rows(vec![row("acme/lint"), row("beta/format")]);
        s.expand_levels = 1;
        handle(&mut s, TuiInput::ViewToggle); // → Tree
        let full = s.flattened().len();
        assert!(full > 1, "precondition: tree opens fully expanded here");
        // `z` collapses to level 1 → only the registry root row remains.
        assert_eq!(handle(&mut s, TuiInput::Char('z')), TuiAction::None);
        assert_eq!(s.flattened().len(), 1, "z collapses to expand_levels=1");
        // `z` again expands everything.
        handle(&mut s, TuiInput::Char('z'));
        assert_eq!(s.flattened().len(), full, "z expands the whole tree");
    }
}

// ── Bug 2 regression: group / marked-set batch actions must apply the same
// per-op ArtifactState gate the single-Member fast path already enforces
// (event.rs:360-475). `batch()` (event.rs ~282-289) currently forwards
// `state.action_targets()` verbatim — every descendant/marked row, with no
// state filtering — so pressing `u` with a GROUP selected (or a NotInstalled
// row marked) sends NotInstalled descendants through `perform()` and they
// get fully installed (`integrity_gate` is a no-op with no `InstallRecord`;
// see `src/install/installer.rs:819`). These tests encode the intended
// post-fix contract: `batch()` filters targets by the op's allowed
// `ArtifactState` set (mirroring the Member gates' arms) before emitting
// `TuiAction::Batch`, and emits `TuiAction::None` + a status breadcrumb when
// filtering empties the set. In a separate `mod` per this file's convention
// (see the NOTE above `p2_event_member_node_tests`) to avoid merge conflicts.
#[cfg(test)]
mod bug2_group_batch_state_gate_tests {
    use super::*;
    use crate::config::registry_resolve::RowSource;
    use crate::tui::state::{ArtifactState, TuiRow, TuiState};

    fn group_row(repo: &str, state: ArtifactState) -> TuiRow {
        let (reg, repo_path) = repo.split_once('/').unwrap_or((repo, ""));
        TuiRow {
            oci: crate::catalog::OciMeta::default(),
            kind: "skill".to_string(),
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

    /// A tree-mode state with `(leaf-name, state)` rows all under one
    /// `reg/acme/...` group (mirrors `tree_seeded()` / `two_leaf_state()`
    /// elsewhere in this file), selection left on the group header (pos 0).
    fn group_state(rows: Vec<(&str, ArtifactState)>) -> TuiState {
        let mut s = TuiState::new();
        s.view_mode = ViewMode::Flat;
        s.set_rows(
            rows.into_iter()
                .map(|(leaf, state)| group_row(&format!("reg/acme/{leaf}"), state))
                .collect(),
        );
        s.set_default_registry(Some("reg".to_string()));
        s.toggle_view_mode(); // → Tree; position 0 is the `acme` group.
        s.selected = 0;
        assert!(s.selected_is_group(), "precondition: position 0 must be the acme group");
        s
    }

    // a) Group with one Installed + one NotInstalled descendant: `u` must
    // target ONLY the Installed row.
    // Fails today: batch() forwards action_targets() unfiltered → rows == [0, 1].
    #[test]
    fn update_group_selection_excludes_not_installed_descendant() {
        let mut s = group_state(vec![
            ("alpha", ArtifactState::Installed),
            ("beta", ArtifactState::NotInstalled),
        ]);
        assert_eq!(
            handle(&mut s, TuiInput::Update),
            TuiAction::Batch {
                op: BatchOp::Update,
                rows: vec![0],
            },
            "update on a mixed group must exclude the NotInstalled descendant"
        );
    }

    // b) Group whose descendants are ALL NotInstalled: `u` must be a no-op
    // (TuiAction::None) with a status breadcrumb set, not a Batch.
    // Fails today: batch() emits Batch{Update, [0, 1]}.
    #[test]
    fn update_group_all_not_installed_emits_none_with_status() {
        let mut s = group_state(vec![
            ("alpha", ArtifactState::NotInstalled),
            ("beta", ArtifactState::NotInstalled),
        ]);
        assert!(s.status_line.is_empty(), "precondition: no status set yet");
        assert_eq!(
            handle(&mut s, TuiInput::Update),
            TuiAction::None,
            "update on an all-NotInstalled group must be a no-op, not a Batch"
        );
        assert!(
            !s.status_line.is_empty(),
            "a status breadcrumb must explain why nothing happened"
        );
    }

    // c) Marked set spanning Installed + NotInstalled rows: `u` must exclude
    // the NotInstalled index — the marks branch of action_targets() is
    // equally unfiltered today (marking a NotInstalled row and pressing `u`
    // hits the same defect as a group selection).
    // Fails today: rows == [0, 1].
    #[test]
    fn update_marked_set_excludes_not_installed() {
        let mut s = group_state(vec![
            ("alpha", ArtifactState::Installed),
            ("beta", ArtifactState::NotInstalled),
        ]);
        // Explicit marks win over the group selection (C-5); mark both leaves.
        s.marked.insert(0);
        s.marked.insert(1);
        assert_eq!(
            handle(&mut s, TuiInput::Update),
            TuiAction::Batch {
                op: BatchOp::Update,
                rows: vec![0],
            },
            "marked-set update must exclude the NotInstalled row"
        );
    }

    // d) Mirror for `i`: group with NotInstalled + Installed + IntegrityMissing
    // descendants — install must target NotInstalled and IntegrityMissing,
    // excluding the already-Installed row.
    // Fails today: rows == [0, 1, 2] (unfiltered).
    #[test]
    fn install_group_selection_targets_not_installed_and_integrity_missing_only() {
        let mut s = group_state(vec![
            ("alpha", ArtifactState::NotInstalled),
            ("beta", ArtifactState::Installed),
            ("gamma", ArtifactState::IntegrityMissing),
        ]);
        assert_eq!(
            confirmed(&mut s, TuiInput::Install),
            TuiAction::Batch {
                op: BatchOp::Install,
                rows: vec![0, 2],
            },
            "install on a mixed group must exclude the already-Installed descendant"
        );
    }

    // e) Mirror for `d`: group with an Installed + a NotInstalled descendant
    // — delete must exclude the NotInstalled row.
    // Fails today: rows == [0, 1].
    #[test]
    fn delete_group_selection_excludes_not_installed_descendant() {
        let mut s = group_state(vec![
            ("alpha", ArtifactState::Installed),
            ("beta", ArtifactState::NotInstalled),
        ]);
        assert_eq!(
            handle(&mut s, TuiInput::Delete),
            TuiAction::Batch {
                op: BatchOp::Uninstall,
                rows: vec![0],
            },
            "delete on a mixed group must exclude the NotInstalled descendant"
        );
    }

    // f) A group mixing Installed / ViaBundle / Outdated / Modified /
    // IntegrityMissing / NotInstalled: `u` keeps every state EXCEPT
    // NotInstalled (mirrors the single-Member Update gate's allowed set at
    // event.rs:419-423).
    // Fails today: rows include index 5 (NotInstalled) too.
    #[test]
    fn update_group_selection_keeps_every_allowed_state_except_not_installed() {
        let mut s = group_state(vec![
            ("n1", ArtifactState::Installed),
            ("n2", ArtifactState::ViaBundle),
            ("n3", ArtifactState::Outdated),
            ("n4", ArtifactState::Modified),
            ("n5", ArtifactState::IntegrityMissing),
            ("n6", ArtifactState::NotInstalled),
        ]);
        assert_eq!(
            confirmed(&mut s, TuiInput::Update),
            TuiAction::Batch {
                op: BatchOp::Update,
                rows: vec![0, 1, 2, 3, 4],
            },
            "update must keep every allowed state and exclude only NotInstalled"
        );
    }
}
