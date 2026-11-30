// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 The Grimoire Authors

//! The render projection.
//!
//! [`frame`] is a *pure* function turning a [`TuiState`] into a plain
//! [`RenderModel`] (a description of what to draw — no ratatui types, no
//! decisions). [`draw`] is the only ratatui-aware code: it lays the model
//! out into widgets with zero logic of its own. Splitting the projection
//! out keeps the decision surface (state/event) headlessly testable and
//! makes the ratatui code a trivial, decision-free sink.

use ratatui::Frame;
use ratatui::layout::{Alignment, Constraint, Direction, Layout, Rect};
use ratatui::style::Modifier;
use ratatui::text::{Line, Span};
use ratatui::widgets::{Block, Borders, Clear, List, ListItem, ListState, Padding, Paragraph, Wrap};
use unicode_width::{UnicodeWidthChar as _, UnicodeWidthStr as _};

use crate::catalog::SortMode;
use crate::config::registry_resolve::RowSource;
use crate::config::scope::Invocation;
use crate::oci::ArtifactKind;
use crate::tui::theme::{self, ScopeTone};

use super::confirm;
use super::detail::{
    BULLET_PREFIX, CODE_PREFIX, DETAIL_MIN_WIDTH, DetailLine, W_DEPRECATED, W_DOWNLOADS, W_KIND, W_RATING, W_REGISTRY,
    W_REPO, W_STATUS, W_TAG, catalog_width, detail_lines_naming, scroll_max,
};
use super::list_popup::{self, ListPopupView, Mark, PopupRow};
use super::state::{ArtifactState, BatchSource, FilterRow, Mode, StatusSeverity, TuiState, filter_rows};

/// A pure, ratatui-free color tag for a status cell. [`draw`] maps it to a
/// concrete ratatui [`Color`]; keeping it abstract preserves the headless
/// testability of [`frame`].
///
/// Closed internal enum — matches stay total, no `#[non_exhaustive]`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ColorKey {
    /// Installed and intact.
    Installed,
    /// A bundle member present only because the bundle provides it.
    ViaBundle,
    /// Not present in this scope.
    NotInstalled,
    /// A newer pin is locked than what is on disk.
    Outdated,
    /// On-disk content drifted from the recorded hash.
    Modified,
    /// Intact at the locked pin, but an install would still write an output
    /// the record never covered (materialization drift).
    Pending,
    /// Recorded but outputs missing/unreadable.
    IntegrityMissing,
    /// A settings package held back by a gate the user can answer.
    Gated,
    /// A settings package grim refuses to write here.
    NotArmed,
    /// A settings package whose declaration moved on from the lock.
    Stale,
}

/// Glyph + label + color for an [`ArtifactState`], as projected for
/// display. Plain Unicode (no font dependency).
fn status_view(state: ArtifactState) -> (&'static str, &'static str, ColorKey) {
    match state {
        ArtifactState::Installed => ("✓", "installed", ColorKey::Installed),
        ArtifactState::ViaBundle => ("◆", "via-bundle", ColorKey::ViaBundle),
        ArtifactState::ViaDependency => ("◆", "via-dependency", ColorKey::ViaBundle),
        ArtifactState::NotInstalled => ("·", "not-installed", ColorKey::NotInstalled),
        ArtifactState::Outdated => ("↑", "outdated", ColorKey::Outdated),
        ArtifactState::Modified => ("✱", "modified", ColorKey::Modified),
        ArtifactState::Pending => ("+", "pending", ColorKey::Pending),
        ArtifactState::IntegrityMissing => ("✘", "integrity-missing", ColorKey::IntegrityMissing),
        ArtifactState::Gated => ("○", "gated", ColorKey::Gated),
        ArtifactState::NotArmed => ("⊘", "not-armed", ColorKey::NotArmed),
        ArtifactState::Stale => ("≠", "stale", ColorKey::Stale),
    }
}

/// Truncate `s` to `width` *display chars* (ellipsis on overflow) then
/// left-pad to exactly `width`, so every cell is the same width and the
/// table never skews on a long repository path.
fn fit(s: &str, width: usize) -> String {
    let n = s.chars().count();
    if n > width {
        let keep: String = s.chars().take(width.saturating_sub(1)).collect();
        format!("{keep}…")
    } else {
        format!("{s:<width$}")
    }
}

/// [`fit`] for the Repo column: the ellipsis leads and the *tail* survives,
/// because on `registry.host/org/name` the name is the part a reader needs
/// and the registry prefix is what they can spare.
fn fit_tail(s: &str, width: usize) -> String {
    let n = s.chars().count();
    if n > width {
        let tail: String = s.chars().skip(n - width.saturating_sub(1)).collect();
        format!("…{tail}")
    } else {
        format!("{s:<width$}")
    }
}

/// Cut `s` to at most `width` terminal columns, ending in `…` when anything
/// was dropped. Measures display columns, not chars, so a wide glyph in an
/// error message cannot push the result past `width`.
pub(super) fn ellipsize(s: &str, width: usize) -> String {
    if s.width() <= width {
        return s.to_string();
    }
    let Some(budget) = width.checked_sub(1) else {
        return String::new();
    };
    let mut used = 0;
    let mut out = String::new();
    for c in s.chars() {
        let w = c.width().unwrap_or(0);
        if used + w > budget {
            break;
        }
        used += w;
        out.push(c);
    }
    out.push('…');
    out
}

/// `s` cut to `width` display columns with a `…` in the middle; unchanged when
/// it fits. The head takes the extra column of an uneven split.
fn fit_middle(s: &str, width: usize) -> String {
    if s.width() <= width {
        return s.to_string();
    }
    let Some(budget) = width.checked_sub(1) else {
        return String::new();
    };
    let take = |chars: &mut dyn Iterator<Item = char>, room: usize| {
        let mut used = 0;
        let mut out = Vec::new();
        for c in chars {
            let w = c.width().unwrap_or(0);
            if used + w > room {
                break;
            }
            used += w;
            out.push(c);
        }
        out
    };
    let head: String = take(&mut s.chars(), budget.div_ceil(2)).into_iter().collect();
    let tail: String = take(&mut s.chars().rev(), budget / 2).into_iter().rev().collect();
    format!("{head}…{tail}")
}

/// The flat Name cell as `(name, namespace)`: the leaf leads and the namespace
/// follows, middle-cut to what is left. Together they fill `width` columns so
/// no other column moves.
fn name_cell(text: &str, width: usize) -> (String, String) {
    let (namespace, leaf) = text.rsplit_once('/').unwrap_or(("", text));
    let name = if leaf.width() > width {
        ellipsize(leaf, width)
    } else {
        leaf.to_string()
    };
    let remaining = width.saturating_sub(name.width());
    // Under 6 columns the namespace would be little more than an ellipsis.
    let rest = if namespace.is_empty() || remaining < 6 {
        " ".repeat(remaining)
    } else {
        let body = format!("  {}", fit_middle(namespace, remaining - 2));
        let pad = remaining.saturating_sub(body.width());
        format!("{body}{}", " ".repeat(pad))
    };
    (name, rest)
}

/// [`fit_tail`] for a tree row's Repo cell: `prefix` (indent and arrow) stays
/// put and only `label` is cut, so a long label cannot swallow the structure
/// that places the row under its parent. Falls back to cutting the whole text
/// when the prefix alone leaves no room for a label.
fn fit_label(prefix: &str, label: &str, width: usize) -> String {
    match width.checked_sub(prefix.chars().count()) {
        Some(room) if room >= 2 => format!("{prefix}{}", fit_tail(label, room)),
        _ => fit_tail(&format!("{prefix}{label}"), width),
    }
}

/// A right-aligned count cell. An absent count is `-`, not `0`: the sidecar
/// signals are *unknown* on every source that publishes none, and a column
/// of zeroes would say every artifact was measured and found idle. The same
/// placeholder a Local row's empty Tag cell shows.
fn count_cell(n: Option<u64>, width: usize) -> String {
    let text = n.map_or_else(|| "-".to_string(), |n| n.to_string());
    fit(&format!("{text:>width$}"), width)
}

/// Sanitize a bundle member label before display (the display boundary).
///
/// Applied to `MemberNode.label` **before** [`fit`] in `tree_render_rows`
/// and in `detail_lines_for_member`. The cache holds the raw label; this
/// function is the load-bearing terminal-injection guard.
///
/// # Contract (C-2)
///
/// Strips:
/// - All C0/C1 control characters (`char::is_control()`)
/// - ANSI/CSI escape sequences (`ESC` + following CSI parameter bytes)
/// - Bidi override and isolate code points (U+202A–U+202E, U+2066–U+2069)
/// - Zero-width code points (U+200B ZWSP, U+FEFF BOM, U+200C ZWNJ,
///   U+200D ZWJ)
///
/// Path-traversal-like names (`../`) pass through unchanged at display
/// (not a display threat; data boundary already rejected them for install
/// via `SkillName::parse`).
///
/// Must not be O(n²) — see contract table in the plan.
pub fn sanitize_member_label(s: &str) -> String {
    // Linear time: one-pass character scan, no repeated allocations.
    //
    // State machine for ANSI/CSI escape sequences:
    //   Normal    → ESC char → AfterEsc
    //   AfterEsc  → '[' → InCsi  | anything else → Normal (drop both)
    //   InCsi     → CSI parameter (0x30–0x3F), intermediate (0x20–0x2F),
    //               or final (0x40–0x7E) bytes → stay/exit on final
    //
    // Bidi overrides and isolates (U+202A–U+202E, U+2066–U+2069) and
    // zero-width code points (U+200B, U+200C, U+200D, U+FEFF) are dropped
    // by the `is_stripped` predicate below. Control chars are stripped by
    // `char::is_control()`.
    //
    // Path-traversal text (`../`) is NOT stripped — not a display threat.

    #[inline]
    fn is_stripped(c: char) -> bool {
        // All C0 and C1 controls (char::is_control covers \x00-\x1F and \x7F-\x9F).
        if c.is_control() {
            return true;
        }
        let cp = c as u32;
        // Bidi override/embedding code points (U+202A–U+202E).
        if (0x202A..=0x202E).contains(&cp) {
            return true;
        }
        // Bidi isolate code points (U+2066–U+2069).
        if (0x2066..=0x2069).contains(&cp) {
            return true;
        }
        // Zero-width space (U+200B), ZWNJ (U+200C), ZWJ (U+200D).
        if matches!(cp, 0x200B..=0x200D) {
            return true;
        }
        // BOM / zero-width no-break space (U+FEFF).
        if cp == 0xFEFF {
            return true;
        }
        false
    }

    enum State {
        Normal,
        AfterEsc,
        InCsi,
    }

    let mut out = String::with_capacity(s.len());
    let mut state = State::Normal;

    for c in s.chars() {
        match state {
            State::Normal => {
                if c == '\x1b' {
                    // ESC: enter the escape-sequence consumer, drop this char.
                    state = State::AfterEsc;
                } else if is_stripped(c) {
                    // Drop control chars, bidi overrides, zero-widths.
                } else {
                    out.push(c);
                }
            }
            State::AfterEsc => {
                if c == '[' {
                    // ESC + '[' = CSI introducer — enter CSI consumer.
                    state = State::InCsi;
                } else {
                    // ESC + anything else: drop both, resume normal.
                    // (We already dropped the ESC; drop this char too.)
                    //
                    // INTENTIONAL: OSC (ESC ']'), DCS (ESC 'P'), APC (ESC '_'),
                    // PM (ESC '^'), and SS3 (ESC 'O') body text passes through
                    // as printable chars after the leading ESC is dropped here.
                    // This is NOT a terminal injection risk: ratatui renders styled
                    // text via crossterm using structured APIs, not raw byte
                    // injection into the terminal stream. CSI (ESC '[') is the
                    // relevant in-scope injection vector and is consumed by the
                    // InCsi arm above. Follow-up: optionally consume OSC/DCS until
                    // ST/BEL for defense-in-depth (low priority, YAGNI).
                    state = State::Normal;
                }
            }
            State::InCsi => {
                // CSI parameter bytes: 0x30–0x3F (includes digits, ';', ':').
                // CSI intermediate bytes: 0x20–0x2F (space through '/').
                // CSI final byte: 0x40–0x7E → sequence ends.
                // Anything else (including multi-byte characters): treat as
                // end of CSI (fail-safe) and resume normal, dropping this char.
                let byte = c as u32;
                if (0x20..=0x3F).contains(&byte) {
                    // Parameter or intermediate — consume, stay in CSI.
                } else if (0x40..=0x7E).contains(&byte) {
                    // Final byte — sequence ends; drop this char, go Normal.
                    state = State::Normal;
                } else {
                    // Unexpected — exit CSI, drop this char (fail-safe).
                    state = State::Normal;
                }
            }
        }
    }

    out
}

/// A group row's tri-state mark, rolled up from its descendant leaves.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MarkState {
    /// No descendant leaf is marked.
    None,
    /// Some — but not all — descendant leaves are marked.
    Partial,
    /// Every descendant leaf is marked.
    All,
}

/// Tree-group-specific display data carried by a [`RenderRow`] when the row
/// projects a group node (absent for leaf / flat rows).
///
/// The arrow glyph (▾/▸) and the rollup label are already pre-formatted
/// into `RenderRow.columns[0]` and `columns[2]` respectively, so
/// `GroupRow` carries only the data that [`draw`] cannot recover from the
/// columns — the tri-state mark, consumed to render the leftmost glyph
/// column (`▣`/`▨`/blank) for group rows.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GroupRow {
    /// The tri-state mark rolled up from descendant leaves.
    /// [`draw`] renders this as the leftmost-column glyph:
    /// `▣` (All) / `▨` (Partial) / blank (None).
    pub mark: MarkState,
}

/// One table row in the render model.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RenderRow {
    /// The visible columns, already formatted (name, kind, tag, status).
    /// In tree mode, `columns[0]` carries the indent prefix (two spaces per
    /// depth level) and the arrow glyph for groups — the single canonical
    /// representation of tree position.
    pub columns: [String; 6],
    /// Whether this row is the current selection.
    pub selected: bool,
    /// Whether this row is marked for a batch action.
    pub marked: bool,
    /// The color the status cell should render in.
    pub status_color: ColorKey,
    /// Group-display data when this row projects a tree group; `None` for
    /// leaf rows and every flat-view row.
    pub group: Option<GroupRow>,
    /// The Registry column value for flat-view multi-registry mode.
    ///
    /// Set to the registry display label (alias or URL) when
    /// [`RenderModel::show_registry_column`] is true; `None` for tree rows
    /// and single-registry flat rows (where the column is elided).
    pub registry: Option<String>,
    /// Whether this row is deprecated. Drives the trailing, header-less `†`
    /// indicator column (rendered in yellow by [`draw`]); orthogonal to the
    /// install-status glyph. Leaf and flat rows carry it; group and member
    /// rows are always `false`.
    pub deprecated: bool,
    /// The dimmed namespace that follows the name in a flat row; empty in tree rows.
    pub namespace: String,
}

/// The modal version-picker overlay, projected for display.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PickerView {
    /// The popup title (e.g. `Versions — r/alpha`).
    pub title: String,
    /// Whether the tag list is still loading.
    pub loading: bool,
    /// The orderable tag list (highest version near the top).
    pub tags: Vec<String>,
    /// Selection index into `tags`.
    pub selected: usize,
    /// The row's currently-pinned tag, marked in the list when present.
    pub pinned: Option<String>,
}

/// A modal two-button confirmation overlay (Cancel / action), projected for
/// display. Serves both the Overwrite prompt and the multi-artifact batch
/// prompt.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ConfirmView {
    /// The popup title (e.g. `Overwrite r/alpha?`, `Confirm`).
    pub title: String,
    /// The consequence sentence, first line of the body.
    pub message: String,
    /// Supporting text under it: grim's refusal verbatim, or the targets.
    pub detail: String,
    /// The label of the button that backs out (`Cancel`, or `Close` beside a fix).
    pub cancel: &'static str,
    /// The action button's label (`Overwrite`, `Install`, …).
    pub action: &'static str,
    /// Whether the action button (not Cancel) is highlighted.
    pub action_selected: bool,
    /// A panel to read and dismiss: the action is the only button.
    pub notice: bool,
    /// The body's scroll offset when the popup scrolls; `None` for a popup that does not.
    pub scroll: Option<u16>,
    /// Whether the action waits until the body's last row has been on screen,
    /// the forced-retry dialog's gate.
    pub gated: bool,
    /// Whether the action cannot be chosen yet: the body's last row has not
    /// been on screen.
    pub locked: bool,
}

impl ConfirmView {
    /// The popup as a `screen`-sized terminal draws it, and as the state scrolls
    /// and gates it.
    pub(super) fn layout(&self, screen: (u16, u16)) -> confirm::Layout {
        if self.gated {
            confirm::gated_layout(screen, &self.message, &self.detail, self.action)
        } else {
            confirm::layout(screen, &self.message, &self.detail, self.action, self.notice)
        }
    }
}

/// A plain, ratatui-free description of the whole screen.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RenderModel {
    /// The title bar text.
    pub title: String,
    /// The search input line (the query, or a placeholder hint).
    pub search: String,
    /// Whether `search` is the grayed-out placeholder (no query yet, not
    /// editing) rather than a real query.
    pub search_placeholder: bool,
    /// The active scope label (`project` / `global`), shown in its own
    /// box beside the search; empty when no scope is resolvable.
    pub scope: String,
    /// The active scope's effective selected clients, pre-joined as
    /// `clients: a, b` for the legend line; empty when none are selected
    /// (the span is then omitted entirely).
    pub clients: String,
    /// Static column headers for the list.
    pub headers: [&'static str; 6],
    /// The visible (filtered) rows.
    pub rows: Vec<RenderRow>,
    /// The detail-pane content for the selected row, as semantic lines
    /// ([`draw`] maps each kind to its styling).
    pub detail: Vec<DetailLine>,
    /// The detail pane's vertical scroll offset, already clamped to the
    /// content's post-wrap height in the live viewport
    /// (see [`super::detail::scroll_max`]).
    pub detail_scroll: u16,
    /// Every detail tab in strip order, each flagged with whether content sits
    /// behind it. Empty when the selection is a tree group or a virtual bundle
    /// member, which is the only case that paints no strip — a catalog row
    /// always shows all three, so the pane never resizes as a fetch lands.
    pub detail_tabs: Vec<(super::detail::DetailTab, bool)>,
    /// Which of [`Self::detail_tabs`] is showing.
    pub detail_tab: super::detail::DetailTab,
    /// The bottom status line — transient only (loading, counts, batch
    /// results, marked-set actions). Empty when idle.
    pub status: String,
    /// How [`Self::status`] is to be read; `Info` for every fallback text.
    pub status_severity: StatusSeverity,
    /// Whether the drawn error status ends with the `e` hint: the list is in
    /// front, so the key works, and a failure is kept for it to reopen.
    pub error_hint: bool,
    /// The persistent compact keybinding summary (the widest tier),
    /// right-aligned on the legend line so `? help` is always visible (it
    /// no longer lives in `status`, which transient messages overwrite).
    pub hint: String,
    /// Hint variants widest → narrowest. [`draw`] picks the widest tier
    /// that fits the current terminal width, degrading down to `? help`
    /// on a very narrow terminal. Pure data — the width fit is mechanical.
    pub hint_tiers: Vec<String>,
    /// The one-line glyph legend (what each status symbol means), as plain
    /// text. Derived from [`legend_line`] — the very line [`draw`] paints,
    /// truncation hint included — because its only job is to be measured by
    /// `draw`'s width gate. A restated literal here silently fell behind
    /// `legend_entries` (it measured six glyphs against seven plus the
    /// deprecation span) and the legend rendered clipped.
    pub legend: String,
    /// A short, unobtrusive hint shown when a listing is incomplete (the row
    /// list / search may be too); empty when the listing is exhaustive. Rendered as a quiet span on the legend line.
    pub truncation_hint: String,
    /// Whether the help overlay is showing.
    pub show_help: bool,
    /// Vertical scroll offset of the help overlay (rows).
    pub help_scroll: u16,
    /// The `grim` the help overlay's settings legend names.
    pub invocation: Invocation,
    /// The version-picker overlay, when [`Mode::VersionPick`].
    pub picker: Option<PickerView>,
    /// The filter and sort popup, when [`Mode::FilterSort`].
    pub list_popup: Option<ListPopupView>,
    /// The confirmation overlay, when [`Mode::ConfirmForce`] or
    /// [`Mode::ConfirmBatch`].
    pub confirm: Option<ConfirmView>,
    /// Whether the flat-view list should prepend a Registry column.
    ///
    /// True when more than one registry is in scope (the column tells the user
    /// which registry each artifact came from). False for single-registry
    /// sessions where every row shares the same origin.
    pub show_registry_column: bool,
    /// The active browse order, painted into the Catalog block's top border
    /// (`sort: rating desc`); empty in the default order and direction.
    pub sort_label: String,
    /// The `f` kind filter painted into the Catalog block's top border
    /// (`kind: agent`); empty with no filter.
    pub kind_label: String,
}

/// Pick the widest hint tier whose text (plus a one-cell right margin)
/// fits in `avail` columns. Falls back to the narrowest tier (`? help`)
/// when even that does not fit, so help stays discoverable at any width.
fn fit_hint(tiers: &[String], avail: usize) -> String {
    tiers
        .iter()
        // `count + 1 <= avail` (text + one-cell right margin), simplified.
        .find(|h| h.chars().count() < avail)
        .or_else(|| tiers.last())
        .cloned()
        .unwrap_or_default()
}

/// The Tag-column cell for a "Local" row (path declaration or dev record): the
/// short content hash (`version`), since a local artifact has no registry tag.
/// The path itself renders in the Repo cell. A not-installed row carries no
/// hash yet, so an empty `version` renders as a `-` placeholder rather than a
/// blank cell.
fn local_tag_cell(r: &super::state::TuiRow) -> String {
    if r.version.is_empty() {
        "-".to_string()
    } else {
        r.version.clone()
    }
}

/// Build the visible cells for one catalog row. `repo_text` is the
/// Repo-column content (the full reference, default registry elided).
/// `registry` is the Registry-column label in flat multi-registry mode;
/// `None` in single-registry and all tree modes.
fn render_leaf(
    r: &super::state::TuiRow,
    repo_text: &str,
    selected: bool,
    marked: bool,
    registry: Option<String>,
) -> RenderRow {
    let (glyph, label, color) = status_view(r.state);
    // A user-pinned version shows with a leading `*`; otherwise the
    // explicit highest version, falling back to the tag. A "Local" row has no
    // registry tag — its Tag cell shows the short content hash instead (the
    // path shows in the Repo cell).
    let tag_cell = match &r.pinned_version {
        Some(p) => format!("*{p}"),
        None if matches!(r.source, RowSource::Local) => local_tag_cell(r),
        None if !r.version.is_empty() => r.version.clone(),
        None => r.latest_tag.clone(),
    };
    // Deprecation is flagged by a dedicated trailing `†` column (rendered in
    // `draw`), not a Repo-cell prefix — so the Repo cell stays clean and
    // left-aligned with every other row.
    let (name, namespace) = name_cell(repo_text, W_REPO);
    RenderRow {
        columns: [
            name,
            fit(&r.kind, W_KIND),
            fit(&tag_cell, W_TAG),
            count_cell(r.rating.map(u64::from), W_RATING),
            count_cell(r.downloads.as_ref().map(|d| d.total), W_DOWNLOADS),
            format!("{glyph} {label}"),
        ],
        selected,
        marked,
        status_color: color,
        group: None,
        registry,
        deprecated: r.deprecated.is_some(),
        namespace,
    }
}

/// Compute the tri-state mark for a group given its descendant row indices
/// and the set of currently-marked rows.
fn group_mark_state(descendant_rows: &[usize], marked: &std::collections::BTreeSet<usize>) -> MarkState {
    if descendant_rows.is_empty() {
        return MarkState::None;
    }
    let marked_count = descendant_rows.iter().filter(|i| marked.contains(i)).count();
    if marked_count == 0 {
        MarkState::None
    } else if marked_count == descendant_rows.len() {
        MarkState::All
    } else {
        MarkState::Partial
    }
}

/// Project the tree view's flattened display rows into [`RenderRow`]s.
///
/// Pure: groups render an arrow + label + rollup label + tri-state mark;
/// leaves render the bare final-segment label indented to their depth.
///
/// `flat` is the caller-owned result of [`TuiState::flattened`]; threading it
/// in avoids a redundant rebuild when `frame()` also needs it for the detail
/// branch (P1 dedup: compute once, thread to both).
fn tree_render_rows(state: &TuiState, flat: &[super::tree::DisplayRow]) -> Vec<RenderRow> {
    flat.iter()
        .enumerate()
        .map(|(pos, display_row)| match display_row {
            super::tree::DisplayRow::Group {
                key,
                label,
                depth,
                collapsed,
                rollup,
                rows: descendant_rows,
                ..
            } => {
                // Single status_view call — used for both the color tag and col 3.
                let (worst_glyph, worst_label, color) = status_view(rollup.worst());
                let mark = group_mark_state(descendant_rows, &state.marked);
                // F6: shorten rollup badge from "x/n installed" to "x/n" — less
                // visual clutter; meaning is clear from position (Tag/col 2).
                let rollup_label = format!("{}/{}", rollup.installed, rollup.total);
                // Arrow: ▾ expanded, ▸ collapsed.
                let arrow = if *collapsed { "▸" } else { "▾" };
                let indent = "  ".repeat(*depth);
                // B: registry-root groups show the alias when one was
                // configured, or the plain locator otherwise — the row-cell
                // form; the full `alias (locator)` sits in the group's detail
                // pane. Non-registry groups (org, path segment) keep their
                // existing label unchanged.
                let display_label = if state.registry_labels.contains_key(key.as_str()) {
                    state.registry_cell_label(key)
                } else {
                    label.clone()
                };
                let prefix = format!("{indent}{arrow} ");
                // Col 3 (Status): group status glyph from rollup.worst(), optionally
                // prefixed with the tri-state mark glyph. The rollup label belongs in
                // col 2 (Tag) only — NOT duplicated here.
                let status_col = match mark {
                    MarkState::None => format!("{worst_glyph} {worst_label}"),
                    MarkState::Partial => format!("▨ {worst_glyph} {worst_label}"),
                    MarkState::All => format!("▣ {worst_glyph} {worst_label}"),
                };
                RenderRow {
                    columns: [
                        fit_label(&prefix, &display_label, W_REPO),
                        fit("", W_KIND),
                        fit(&rollup_label, W_TAG),
                        fit("", W_RATING),
                        fit("", W_DOWNLOADS),
                        status_col,
                    ],
                    selected: pos == state.selected,
                    marked: mark != MarkState::None,
                    status_color: color,
                    group: Some(GroupRow { mark }),
                    registry: None,
                    // Group rollups don't carry a deprecation indicator.
                    deprecated: false,
                    namespace: String::new(),
                }
            }
            super::tree::DisplayRow::Leaf {
                label,
                depth,
                row,
                state: leaf_state,
                expandable,
                collapsed,
                ..
            } => {
                let (glyph, status_label, color) = status_view(*leaf_state);
                let indent = "  ".repeat(*depth);
                let r = state.rows.get(*row);
                // Deprecation is flagged by the dedicated trailing `†` column
                // (rendered in `draw`), not a label prefix — keeping the tree
                // label clean and aligned with the bundle arrow.
                let leaf_deprecated = r.is_some_and(|row| row.deprecated.is_some());
                // P3.2: expandable leaves (bundles, artifacts with requires) carry
                // an expand/collapse arrow glyph.
                // F4: use UTF-8 ▸/▾ (same glyphs as group rows) — no ASCII fallback.
                // Other leaves are rendered without prefix (unchanged).
                let prefix = if *expandable {
                    let arrow = if *collapsed { "▸" } else { "▾" };
                    format!("{indent}{arrow} ")
                } else {
                    indent
                };
                let tag_cell = r
                    .map(|row| match &row.pinned_version {
                        Some(p) => format!("*{p}"),
                        None if !row.version.is_empty() => row.version.clone(),
                        None => row.latest_tag.clone(),
                    })
                    .unwrap_or_default();
                RenderRow {
                    columns: [
                        fit_label(&prefix, label, W_REPO),
                        fit(r.map(|r| r.kind.as_str()).unwrap_or(""), W_KIND),
                        fit(&tag_cell, W_TAG),
                        count_cell(r.and_then(|r| r.rating).map(u64::from), W_RATING),
                        count_cell(r.and_then(|r| r.downloads.as_ref()).map(|d| d.total), W_DOWNLOADS),
                        format!("{glyph} {status_label}"),
                    ],
                    selected: pos == state.selected,
                    marked: state.is_row_marked(*row),
                    status_color: color,
                    group: None,
                    registry: None,
                    deprecated: leaf_deprecated,
                    namespace: String::new(),
                }
            }
            super::tree::DisplayRow::Member {
                label,
                depth,
                kind,
                state: member_state,
                related,
                expandable,
                expanded,
                repeated,
                ..
            } => {
                let (glyph, status_label, color) = status_view(*member_state);
                let indent = "  ".repeat(*depth);
                // Sanitize at the display boundary — cache holds raw label.
                // F5: removed "(via bundle)" suffix — visual noise; member rows
                // are structurally distinct (indented child of bundle leaf).
                let mut sanitized = sanitize_member_label(label);
                if *repeated {
                    sanitized.push_str(" (repeated)");
                }
                let prefix = if *expandable {
                    format!("{indent}{} ", if *expanded { "▾" } else { "▸" })
                } else {
                    format!("{indent}  ")
                };
                // Related members are highlighted — the `related` flag drives
                // any future related-highlight styling at the draw layer.
                // For now we expose it through `marked: false`; the draw layer
                // can read `related` from the DisplayRow directly when needed.
                let _ = related; // consumed by draw layer, not render layer
                RenderRow {
                    columns: [
                        fit_label(&prefix, &sanitized, W_REPO),
                        fit(&kind.to_string(), W_KIND),
                        fit("", W_TAG),
                        fit("", W_RATING),
                        fit("", W_DOWNLOADS),
                        format!("{glyph} {status_label}"),
                    ],
                    selected: pos == state.selected,
                    marked: false,
                    status_color: color,
                    group: None,
                    registry: None,
                    // Bundle-member rows don't carry a deprecation indicator.
                    deprecated: false,
                    namespace: String::new(),
                }
            }
        })
        .collect()
}

/// Build the detail-pane lines for a selected tree group (rollup summary),
/// used in place of [`detail_lines_naming`] when the selection is a group node.
///
/// `flat` is the caller-owned result of [`TuiState::flattened`]; threading it
/// The detail pane's tab strip, painted **into the block's top border**.
///
/// Each label is framed by the border's own `\u{2500}` glyphs so the strip reads as
/// part of the frame rather than as a row of content — it costs no content
/// line, it cannot be confused for the document below it, and the pane's height
/// no longer changes with what is selected.
///
/// Three tiers, so the strip answers two questions at a glance: which tab am I
/// on, and which of the others have anything to show. Styling reuses the
/// catalog list's own selection idiom — the theme's selection style —
/// rather than an underline, which renders inconsistently across terminals and
/// reads as a link.
fn tab_strip_line(tabs: &[(super::detail::DetailTab, bool)], active: super::detail::DetailTab) -> Line<'static> {
    let t = theme::current();
    if tabs.is_empty() {
        // The leading rule belongs to the frame, so it takes the border colour
        // — bundling it into the accent span painted a stray accent dash in
        // front of the title.
        return Line::from(vec![
            Span::styled("\u{2500}", t.border),
            Span::styled("Detail", t.accent),
        ]);
    }
    let mut spans = Vec::with_capacity(tabs.len() * 2 + 1);
    for (i, (tab, live)) in tabs.iter().enumerate() {
        // A single rule glyph between labels, and one before the first, so the
        // strip starts flush against the block's corner instead of floating.
        spans.push(Span::styled(
            if i == 0 { "\u{2500}" } else { "\u{2500}\u{2500}" },
            t.border,
        ));
        let style = if *tab == active {
            t.selection
        } else if *live {
            t.tab_inactive
        } else {
            // Nothing published behind it. Still selectable — landing on it
            // says so, which beats a key that does nothing on most of a catalog.
            t.muted_dim
        };
        spans.push(Span::styled(format!(" {} ", tab.label()), style));
    }
    Line::from(spans)
}

/// The binding that moves between tabs, painted into the block's **bottom**
/// border.
///
/// A strip that shows tabs but not how to reach them is a puzzle, and the
/// bottom border is the one place a hint costs nothing: no content row, and out
/// of the way of the document being read. Empty when no strip is painted.
fn tab_hint_line(tabs: &[(super::detail::DetailTab, bool)]) -> Line<'static> {
    if tabs.is_empty() {
        return Line::default();
    }
    Line::from(Span::styled(
        format!("\u{2500} {TAB_HINT} \u{2500}"),
        theme::current().muted,
    ))
}

/// The key hint painted into the tab strip's bottom border.
const TAB_HINT: &str = "(shift) tab  switch panel";

/// in avoids a redundant rebuild (P1 dedup: shared with `tree_render_rows`).
fn group_detail_lines(state: &TuiState, flat: &[super::tree::DisplayRow]) -> Vec<DetailLine> {
    let Some(super::tree::DisplayRow::Group {
        key,
        rollup,
        rows: descendant_rows,
        ..
    }) = flat.get(state.selected)
    else {
        return vec![DetailLine::Text("no group selected".to_string())];
    };

    let mut lines = vec![
        DetailLine::Blank,
        // Through `registry_label`, not raw: at depth 0 the node key IS the
        // group's root key, and a registry root's key is TAGGED
        // (`"alias:acme/ghcr.io/acme"`) — drawn verbatim it puts the internal
        // encoding on the screen, which `RowSource::root_key`'s own contract
        // forbids. For every other group the key is untagged, and
        // `registry_label` passes an untagged key through unchanged, so the
        // cumulative path a deeper group shows is unaffected.
        DetailLine::Identifier(state.registry_label(key)),
        DetailLine::Blank,
        DetailLine::SectionLabel("Group Summary:"),
        DetailLine::Blank,
        DetailLine::MetaEntry {
            label: "Total:",
            value: rollup.total.to_string(),
        },
        DetailLine::MetaEntry {
            label: "Installed:",
            value: rollup.installed.to_string(),
        },
    ];
    if rollup.outdated > 0 {
        lines.push(DetailLine::MetaEntry {
            label: "Outdated:",
            value: rollup.outdated.to_string(),
        });
    }
    if rollup.modified > 0 {
        lines.push(DetailLine::MetaEntry {
            label: "Modified:",
            value: rollup.modified.to_string(),
        });
    }
    if rollup.integrity_missing > 0 {
        lines.push(DetailLine::MetaEntry {
            label: "Integrity missing:",
            value: rollup.integrity_missing.to_string(),
        });
    }
    if rollup.not_installed > 0 {
        lines.push(DetailLine::MetaEntry {
            label: "Not installed:",
            value: rollup.not_installed.to_string(),
        });
    }
    if rollup.pending > 0 {
        lines.push(DetailLine::MetaEntry {
            label: "Pending:",
            value: rollup.pending.to_string(),
        });
    }
    lines.push(DetailLine::Blank);
    lines.push(DetailLine::MetaEntry {
        label: "Members:",
        value: descendant_rows.len().to_string(),
    });
    lines
}

/// Build detail lines for a selected virtual [`DisplayRow::Member`] row.
///
/// Looks the `MemberNode` up from the bundle-member cache using the row's
/// `parent_bundle_repo` and the active scope label. When the member is itself
/// a catalog row (its `member_repo` resolves to a `state.rows` entry), render
/// the **rich** [`detail_lines_naming`] pane — the same Summary/Description/metadata
/// a standalone selection gets — with a trailing `Via bundle:` (or `Required by:`) provenance
/// line. Otherwise (non-catalog / offline / foreign-registry member) fall back
/// to the sparse [`detail_lines_for_member`]. Falls back to a generic "no
/// selection" text when the cache entry is absent (race between display and
/// cache eviction).
fn member_detail_lines_from_state(state: &TuiState, row: Option<&super::tree::DisplayRow>) -> Vec<DetailLine> {
    use super::bundle_members::BundleMemberCache;
    use super::tree::DisplayRow;
    use crate::tui::detail::{dependency_lines, detail_lines_for_member, parent_label};

    let Some(DisplayRow::Member {
        label,
        kind,
        parent_bundle_repo,
        ..
    }) = row
    else {
        return vec![DetailLine::Text("no member selected".to_string())];
    };

    let key = (state.scope_label.clone(), parent_bundle_repo.clone());
    if let Some(BundleMemberCache::Ready(members)) = state.bundle_members.get(&key) {
        // Match by label AND kind to handle duplicate labels across different
        // artifact kinds (W4: label-only lookup could return the wrong member).
        if let Some(node) = members.iter().find(|m| &m.label == label && m.kind == *kind) {
            // Only a locked artifact's `requires` fill a cache without a registry
            // fetch, and a registry fetch serves bundles alone.
            let parent_kind = state
                .deps
                .kind(parent_bundle_repo)
                .unwrap_or(crate::oci::ArtifactKind::Bundle);
            // A member that is itself a catalog artifact gets the full detail
            // pane (Summary/Description/OCI metadata), keyed by the exact repo
            // catalog rows are found by, plus a `Via bundle:` / `Required by:` provenance line.
            if let Some(repo) = node.member_repo.as_deref()
                && let Some(catalog_row) = state.rows.iter().find(|r| r.repo == repo)
            {
                let mut lines = detail_lines_naming(Some(catalog_row), None, &state.invocation);
                lines.push(DetailLine::MetaEntry {
                    label: parent_label(parent_kind),
                    value: sanitize_member_label(parent_bundle_repo),
                });
                extend_with_dependencies(&mut lines, dependency_lines(&state.deps, repo));
                return lines;
            }
            let mut lines = detail_lines_for_member(node, parent_bundle_repo, parent_kind);
            if let Some(repo) = node.member_repo.as_deref() {
                extend_with_dependencies(&mut lines, dependency_lines(&state.deps, repo));
            }
            return lines;
        }
    }

    // Cache miss or loading/failed: show a minimal identifier from the label.
    let sanitized = sanitize_member_label(label);
    vec![
        DetailLine::Blank,
        DetailLine::Identifier(sanitized),
        DetailLine::Blank,
        DetailLine::Text("(member details unavailable)".to_string()),
    ]
}

/// Append a member's `deps` rows to `lines`, keeping one `Required by:` row:
/// the dependency row when it lists parents as `kind/name`, else the requiring
/// parent's own row, which names it where the lock's graph cannot.
fn extend_with_dependencies(lines: &mut Vec<DetailLine>, mut deps: Vec<DetailLine>) {
    let required_by = |l: &DetailLine| {
        matches!(
            l,
            DetailLine::MetaEntry {
                label: "Required by:",
                ..
            }
        )
    };
    let lists_parents = deps
        .iter()
        .any(|l| matches!(l, DetailLine::MetaEntry { label: "Required by:", value } if value != "?" && value != "-"));
    if lists_parents {
        lines.retain(|l| !required_by(l));
    } else if lines.iter().any(required_by) {
        deps.retain(|l| !required_by(l));
    }
    lines.extend(deps);
}

/// Byte length of the longest `/`-terminated prefix shared by every path's
/// namespace (all segments but the last); 0 when there is none or no path.
fn common_namespace_len<'a>(paths: impl IntoIterator<Item = &'a str>) -> usize {
    let mut prefix: Option<&str> = None;
    for path in paths {
        let ns = path.rfind('/').map_or("", |i| &path[..=i]);
        prefix = Some(match prefix {
            None => ns,
            Some(p) => {
                let mut len = 0;
                for (a, b) in p.split_inclusive('/').zip(ns.split_inclusive('/')) {
                    if a != b {
                        break;
                    }
                    len += a.len();
                }
                &p[..len]
            }
        });
    }
    prefix.map_or(0, str::len)
}

/// The flat list's `(root key, name text)` for one row, before prefix stripping.
fn display_path(state: &TuiState, r: &super::state::TuiRow, configured: &[&str], multi: bool) -> (String, String) {
    let (root, path) = super::tree::display_split(r, configured);
    let text = match &r.index_path {
        Some(p) if r.source != RowSource::Local => p.clone(),
        // D-ELIDE by root-key equality, as `tree::segments` does; a literal
        // `strip_prefix` on `repo` can never match a root key.
        _ if multi || Some(root.as_str()) == state.default_registry.as_deref() => path,
        _ => r.repo.clone(),
    };
    (root, text)
}

/// Project `state` into a [`RenderModel`]. Pure — no I/O, no ratatui.
pub fn frame(state: &TuiState) -> RenderModel {
    let title = if state.offline {
        "Grimoire [offline]".to_string()
    } else {
        "Grimoire".to_string()
    };

    // Search shows the live query (cursor `_` while editing); when there
    // is no query and we are not editing, a grayed placeholder advertises
    // the `/` shortcut so the box never looks dead.
    let (search, search_placeholder) = if state.mode == Mode::Search {
        (format!("{}_", state.query), false)
    } else if state.query.is_empty() {
        ("type '/' to search".to_string(), true)
    } else {
        (state.query.clone(), false)
    };

    // P1: compute the flat display list ONCE in tree mode — shared between the
    // row projection (tree_render_rows) and the detail branch below, avoiding
    // 2-3 redundant rebuilds per frame. In flat mode the list is never needed
    // so the allocation is skipped entirely.
    //
    // `flat_ref` defaults to an empty slice in flat mode; it is never read
    // in that mode, so no `expect` is needed — no allocation occurs for
    // the non-Tree case and no lint suppression is required.
    let tree_flat: Vec<super::tree::DisplayRow> = if state.view_mode == crate::tui::state::ViewMode::Tree {
        state.flattened()
    } else {
        Vec::new()
    };
    let flat_ref: &[super::tree::DisplayRow] = &tree_flat;

    let rows: Vec<RenderRow> = if state.view_mode == crate::tui::state::ViewMode::Tree && !state.loading {
        // Tree view is a pure projection over the flattened, collapse-aware
        // tree (itself built over the `filtered` row set).
        tree_render_rows(state, flat_ref)
    } else {
        // A: In multi-registry flat mode, add a Registry column showing the
        // display label (alias or URL) and shorten Repo to the registry-relative
        // `repository` path.  Single-registry behavior is unchanged (D-ELIDE).
        let multi = state.is_multi_registry();
        // The attribution set, hoisted out of the per-row closure: it is one
        // value for the whole frame, and it is exactly what `tree::build`
        // passes to the same `display_split` (E-15.1 — `default_registry` is a
        // root key, so chaining it in here would be inert).
        let configured: Vec<&str> = state.registry_locators.iter().map(String::as_str).collect();
        // The namespace every row of a group shares is noise in a flat list.
        // Groups are per source only with a Registry column to tell them apart,
        // else one group, so two roots never collapse to one leaf. Computed over
        // all rows, not `filtered`, so a query never changes how a row reads.
        let mut by_root: std::collections::BTreeMap<String, Vec<String>> = std::collections::BTreeMap::new();
        for r in state.rows.iter().filter(|r| r.source != RowSource::Local) {
            let (root, text) = display_path(state, r, &configured, multi);
            by_root
                .entry(if multi { root } else { String::new() })
                .or_default()
                .push(text);
        }
        let strip: std::collections::BTreeMap<String, usize> = by_root
            .iter()
            .map(|(root, texts)| (root.clone(), common_namespace_len(texts.iter().map(String::as_str))))
            .collect();
        state
            .filtered
            .iter()
            .enumerate()
            .filter_map(|(pos, &i)| state.rows.get(i).map(|r| (pos, i, r)))
            .map(|(pos, i, r)| {
                // The row's `(root, path)` split — the same seam the tree uses,
                // so the Registry column and the shortened Repo cell attribute
                // identically to it. Using `r.registry` directly would show the
                // bare host and an un-shortened repo.
                let (root, text) = display_path(state, r, &configured, multi);
                let skip = if r.source == RowSource::Local {
                    0
                } else {
                    strip.get(if multi { root.as_str() } else { "" }).copied().unwrap_or(0)
                };
                let registry = multi.then(|| state.registry_cell_label(&root));
                render_leaf(
                    r,
                    &text[skip..],
                    pos == state.selected,
                    state.is_row_marked(i),
                    registry,
                )
            })
            .collect()
    };

    // The offset is already clamped at mutation time
    // (`TuiState::scroll_detail`); the re-clamp here covers direct field
    // writes (the field is public for tests).
    let detail = if state.view_mode == crate::tui::state::ViewMode::Tree {
        // In tree mode, selection can be a group, a bundle-member virtual row,
        // or a regular leaf. Each dispatches to its own detail builder.
        match flat_ref.get(state.selected) {
            Some(super::tree::DisplayRow::Group { .. }) => group_detail_lines(state, flat_ref),
            Some(super::tree::DisplayRow::Member { .. }) => {
                // Member rows are virtual; fetch the MemberNode from the cache
                // and delegate to detail_lines_for_member.
                member_detail_lines_from_state(state, flat_ref.get(state.selected))
            }
            // Leaf: delegate to the active-tab builder, which folds in the
            // live companion (support channels, README, CHANGELOG).
            Some(super::tree::DisplayRow::Leaf { .. }) => state.active_detail_lines(),
            // No selection (empty or out-of-range display list).
            None => state.active_detail_lines(),
        }
    } else {
        state.active_detail_lines()
    };
    // A group or virtual member row has no companion, so its strip is never
    // painted — but `detail_tabs` already answers `Overview`-only for those,
    // because it reads `selected_row`, which is `None` for both.
    let detail_tabs = state.detail_tabs();
    let detail_scroll = state
        .detail_scroll
        .min(scroll_max(&detail, state.detail_viewport(state.term_size)));

    // Status is transient only — loading / counts / batch results, or the
    // marked-set action keys (contextual). The always-on key summary lives
    // in `hint` so a transient message can never hide `? help`.
    // C6 / D-DEGRADE: compose registry health degradation message when any
    // registry is offline, truncated, or emptied by its own browse filter
    // (shown when no higher-priority transient message overrides — takes
    // precedence over marked count).
    // H5: the `filtered` clause is the only place a TUI session can learn why
    // a 0/0 root is 0/0 — the CLI's C-019 warning is a `tracing::warn!`, and
    // the whole alt-screen session's tracing output goes to `$GRIM_HOME/tui.log`.
    // P2: short-circuit to avoid any allocation when every list is empty.
    // SEC1: map each name through `sanitize_member_label` before joining so
    // registry names from the catalog cannot inject terminal escape sequences.
    let registry_health_status = {
        let h = &state.registry_health;
        if h.offline.is_empty() && h.truncated.is_empty() && h.filtered.is_empty() {
            String::new()
        } else {
            // B: show the alias-based label (SEC1: sanitize against escape
            // injection). The lists hold ROOT KEYS, not urls (C-024), so the
            // `registry_label` hop is what keeps the tag off the screen.
            let clause = |label: &str, keys: &[String]| {
                (!keys.is_empty()).then(|| {
                    let names: Vec<String> = keys
                        .iter()
                        .map(|key| sanitize_member_label(&state.registry_label(key)))
                        .collect();
                    format!("{label}: {}", names.join(", "))
                })
            };
            [
                clause("offline", &h.offline),
                clause("truncated", &h.truncated),
                clause("filtered", &h.filtered),
            ]
            .into_iter()
            .flatten()
            .collect::<Vec<String>>()
            .join(" · ")
        }
    };

    let status = if !state.status_line.is_empty() {
        state.status_line.clone()
    } else if state.loading {
        "loading catalog…".to_string()
    } else if !registry_health_status.is_empty() {
        registry_health_status
    } else if state.hidden_by_relevance > 0 {
        // Below every message that already claims the line: it explains a
        // missing row, it never reports an outcome.
        match state.hidden_by_relevance {
            1 => "1 weaker match hidden".to_string(),
            n => format!("{n} weaker matches hidden"),
        }
    } else if state.marked.is_empty() {
        String::new()
    } else {
        format!(
            "{} marked — i install · u update · d uninstall · a all · c clear",
            state.marked.len()
        )
    };
    // Only the sticky status line carries a severity; the fallbacks above are
    // never failures.
    let status_severity = if state.status_line.is_empty() {
        StatusSeverity::Info
    } else {
        state.status_severity
    };
    // The one sink: its messages quote registry text unescaped.
    let status = sanitize_member_label(&status);

    // Widest → narrowest. `draw` picks the widest that fits; the last
    // (`? help`) is the irreducible minimum so help is always discoverable.
    //
    // C5: hint tiers are view-mode-aware.
    //   - `t tree` always appears (always available to toggle).
    //   - `→/← expand/collapse` appears only in tree mode (inert in flat mode).
    // The hint line advertises what is NOT guessable. Arrow-key movement,
    // `/` search and `→/←` expand/collapse are conventions a user already
    // tries unprompted, and spending the widest tier on them pushed the
    // things nobody guesses (`v`, `o`, `g`, `z`) into tiers that only appear
    // on a wide terminal. They stay documented in `?`, which now also carries
    // a Status-column legend.
    let hint_tiers = if state.view_mode == crate::tui::state::ViewMode::Tree {
        vec![
            "space mark · i/u/d act · v versions · o open · s/F sort · g scope · t tree · z fold · C config · ? help · q quit"
                .to_string(),
            "space mark · i/u/d act · v versions · s/F sort · g scope · t tree · z fold · ? help · q quit".to_string(),
            "i/u/d act · v ver · s/F sort · g scope · t tree · z fold · ? help · q quit".to_string(),
            "i/u/d g t z ? help q".to_string(),
            "i/u/d v g t ? q".to_string(),
            "? help".to_string(),
        ]
    } else {
        // Flat mode: `z` fold is inert — omit it to avoid misleading users.
        vec![
            "space mark · i/u/d act · v versions · o open · s/F sort · g scope · t tree · C config · ? help · q quit"
                .to_string(),
            "space mark · i/u/d act · v versions · s/F sort · g scope · t tree · ? help · q quit".to_string(),
            "i/u/d act · v ver · s/F sort · g scope · t tree · ? help · q quit".to_string(),
            "i/u/d g t ? help q".to_string(),
            "i/u/d v g t ? q".to_string(),
            "? help".to_string(),
        ]
    };
    let hint = hint_tiers[0].clone();

    let picker = state.picker.as_ref().map(|p| {
        let repo = state.rows.get(p.row).map(|r| r.repo.clone()).unwrap_or_default();
        PickerView {
            title: format!("Versions — {repo}"),
            loading: p.loading,
            tags: p.tags.clone(),
            selected: p.selected,
            pinned: state.rows.get(p.row).and_then(|r| r.pinned_version.clone()),
        }
    });

    let list_popup = match (state.mode, &state.config) {
        (Mode::FilterSort, _) => Some(filter_popup_view(state)),
        (Mode::Config, Some(dialog)) => Some(sanitized(dialog.view(state.term_size))),
        _ => None,
    };

    let confirm = state
        .confirm
        .as_ref()
        .map(|c| ConfirmView {
            title: format!("{} {}?", c.action(), sanitize_member_label(&c.repo)),
            message: c.message(),
            detail: sanitize_lines(&c.detail),
            cancel: "Cancel",
            action: c.action(),
            action_selected: c.overwrite_selected,
            notice: false,
            scroll: Some(c.scroll),
            gated: true,
            locked: !state.confirm_force_ready(),
        })
        .or_else(|| plain_popup_view(state));

    // Selected clients render as a quiet span on the legend line; empty
    // selection omits the span (no stray `clients:` label).
    let clients = if state.clients.is_empty() {
        String::new()
    } else {
        format!("clients: {}", state.clients.join(", "))
    };

    // An incomplete listing gets a quiet hint so the list is not read as
    // exhaustive; omitted entirely when the listing is complete.
    let truncation_hint = if state.truncated {
        "(list truncated)".to_string()
    } else {
        String::new()
    };

    RenderModel {
        title,
        search,
        search_placeholder,
        scope: state.scope_label.clone(),
        clients,
        headers: ["Name", "Kind", "Tag", "Rating", "Downloads", "Status"],
        rows,
        detail,
        detail_scroll,
        detail_tabs,
        detail_tab: state.detail_tab,
        status,
        status_severity,
        error_hint: state.mode == Mode::List && state.last_error.is_some(),
        hint,
        hint_tiers,
        legend: legend_line(&truncation_hint)
            .spans
            .iter()
            .map(|s| s.content.as_ref())
            .collect(),
        truncation_hint,
        show_help: state.mode == Mode::Help,
        help_scroll: state.help_scroll,
        invocation: state.invocation.clone(),
        picker,
        list_popup,
        confirm,
        // A: only show Registry column when more than one registry is in scope;
        // the tree view never needs it (registry roots are already tree nodes).
        show_registry_column: state.show_registry_column(),
        sort_label: state.sort_label(),
        kind_label: state.kind_label(),
    }
}

/// Columns the filter and sort popup takes, borders and padding included.
const FILTER_POPUP_WIDTH: u16 = 30;

/// The section a popup row opens, when it is the first of its section.
fn filter_header(row: FilterRow) -> Option<&'static str> {
    match row {
        FilterRow::Kind(k) if k == ArtifactKind::ALL[0] => Some("Kinds"),
        FilterRow::Sort(None) => Some("Sort"),
        FilterRow::Deprecated => Some("Show"),
        _ => None,
    }
}

/// `view` with the title and every value, note and message that can carry
/// file or error text stripped of terminal control sequences.
fn sanitized(mut view: ListPopupView) -> ListPopupView {
    view.title = sanitize_lines(&view.title);
    for row in &mut view.rows {
        row.label = sanitize_lines(&row.label);
        row.value = sanitize_lines(&row.value);
    }
    view.notes = view.notes.iter().map(|n| sanitize_lines(n)).collect();
    view.message = view.message.map(|(text, error)| (sanitize_lines(&text), error));
    view
}

/// The filter and sort popup as rows: every selectable [`filter_rows`] entry
/// reads its mark from the live state, with section headers between them.
fn filter_popup_view(state: &TuiState) -> ListPopupView {
    let mut rows = Vec::new();
    let mut cursor = None;
    for (i, row) in filter_rows().into_iter().enumerate() {
        if let Some(label) = filter_header(row) {
            rows.push(PopupRow {
                mark: Mark::None,
                label: label.to_string(),
                header: true,
                muted: false,
                value: String::new(),
                modified: false,
            });
        }
        if i == state.filter_cursor {
            cursor = Some(rows.len());
        }
        let (mark, label, muted) = match row {
            FilterRow::Kind(k) => (
                Mark::Check(state.kind_filter.contains(&k)),
                k.kind_str().to_string(),
                !state.rows.iter().any(|r| r.kind == k.kind_str()),
            ),
            FilterRow::Sort(m) => (
                Mark::Radio(state.sort == m),
                m.map_or("default", SortMode::as_str).to_string(),
                false,
            ),
            FilterRow::Direction => (Mark::None, format!("order: {}", state.sort_direction().as_str()), false),
            FilterRow::Deprecated => (Mark::Check(state.hide_deprecated), "hide deprecated".to_string(), false),
        };
        rows.push(PopupRow {
            mark,
            label,
            header: false,
            muted,
            value: String::new(),
            modified: false,
        });
    }
    ListPopupView {
        title: "Filter & sort".to_string(),
        rows,
        cursor,
        hint: "space toggle · esc close".to_string(),
        notes: Vec::new(),
        message: None,
        reserve_message: 0,
        centered: None,
        buttons: Vec::new(),
        button_cursor: None,
    }
}

/// Split the title row into the room left of the centered title (selected
/// clients), the title itself, and the room right of it (status), each
/// separated from the title by one blank column.
fn title_row_areas(row: Rect, title_width: usize) -> (Rect, Rect, Rect) {
    let title_w = u16::try_from(title_width).unwrap_or(u16::MAX).min(row.width);
    let side = (row.width - title_w) / 2;
    let title = Rect {
        x: row.x + side,
        width: title_w,
        ..row
    };
    let left = Rect {
        width: side.saturating_sub(1),
        ..row
    };
    let right_x = title.right().saturating_add(1).min(row.right());
    let right = Rect {
        x: right_x,
        width: row.right() - right_x,
        ..row
    };
    (left, title, right)
}

/// Draw `model` into the frame. The *only* ratatui-specific code; it makes
/// no decisions — every choice was already made in [`frame`].
pub fn draw(f: &mut Frame, model: &RenderModel) {
    let chunks = Layout::default()
        .direction(Direction::Vertical)
        .constraints([
            Constraint::Length(1), // title
            Constraint::Length(3), // search box
            Constraint::Min(3),    // content (list [+ detail])
            Constraint::Length(1), // legend
        ])
        .split(f.area());

    // Responsive content split: on a wide terminal the Detail pane sits to
    // the right of the Catalog (taller, more readable); on a narrow one it
    // falls back to a short band below it.
    // Side-by-side once there is room for the full Catalog plus a usable
    // Detail column; the Catalog takes exactly its natural width and
    // Detail absorbs all remaining space. The Catalog width includes the
    // Registry column when the flat multi-registry view shows it, so a wider
    // catalog pushes the stacked fallback in earlier instead of clipping.
    let catalog_w = catalog_width(model.show_registry_column);
    let (list_area, detail_area) = if chunks[2].width >= catalog_w + DETAIL_MIN_WIDTH {
        let cols = Layout::default()
            .direction(Direction::Horizontal)
            .constraints([Constraint::Length(catalog_w), Constraint::Min(DETAIL_MIN_WIDTH)])
            .split(chunks[2]);
        (cols[0], cols[1])
    } else {
        // Stacked (narrow terminal): split evenly so Detail is not pinned to a
        // short fixed band below the list. Computed `Length` (not Percentage)
        // so `detail::viewport` can mirror the split with plain arithmetic.
        let top = chunks[2].height / 2;
        let rows = Layout::default()
            .direction(Direction::Vertical)
            .constraints([Constraint::Length(top), Constraint::Min(0)])
            .split(chunks[2]);
        (rows[0], rows[1])
    };
    let legend_chunk = chunks[3];

    let t = theme::current();
    let accent = t.accent;

    // Title row: the title stays centered; the selected clients and the
    // transient status each get only the room beside it, measured in display
    // columns and ellipsized to fit. A status wider than that room used to be
    // painted over the title.
    let (clients_area, title_area, status_area) = title_row_areas(chunks[0], model.title.width());
    f.render_widget(
        Paragraph::new(Line::from(Span::styled(model.title.clone(), t.title))),
        title_area,
    );
    // The `!` marker carries the severity where colour is absent (`NO_COLOR`,
    // monochrome terminals); it goes in before the ellipsis so a cut keeps it.
    // The `e` hint goes in after it, so a cut takes the message, never the hint.
    let (status_text, status_style) = match model.status_severity {
        StatusSeverity::Error(_) if !model.status.is_empty() => {
            let hint = if model.error_hint { ERROR_HINT } else { "" };
            let room = usize::from(status_area.width).saturating_sub(hint.width());
            let text = format!("{}{hint}", ellipsize(&format!("! {}", model.status), room));
            (text, t.status_error)
        }
        _ => (model.status.clone(), t.status_message),
    };
    f.render_widget(
        Paragraph::new(Span::styled(
            ellipsize(&status_text, status_area.width.into()),
            status_style,
        ))
        .alignment(Alignment::Right),
        status_area,
    );
    f.render_widget(
        Paragraph::new(Span::styled(
            ellipsize(&model.clients, clients_area.width.into()),
            t.muted,
        )),
        clients_area,
    );

    // Search row: scope-mode box on the left, query box on the right.
    let search_row = Layout::default()
        .direction(Direction::Horizontal)
        .constraints([Constraint::Length(26), Constraint::Min(20)])
        .split(chunks[1]);

    // Scope box: just the active mode in caps. The toggle key lives in
    // the legend hint and the help overlay, not here.
    let (scope_text, scope_tone) = match model.scope.as_str() {
        "project" => ("PROJECT MODE", ScopeTone::Project),
        "global" => ("GLOBAL MODE", ScopeTone::Global),
        _ => ("— no scope —", ScopeTone::None),
    };
    f.render_widget(
        Paragraph::new(Line::from(Span::styled(
            scope_text,
            t.scope(scope_tone).add_modifier(Modifier::BOLD),
        )))
        .alignment(Alignment::Center)
        .block(
            Block::default()
                .borders(Borders::ALL)
                .border_style(t.scope(scope_tone))
                .title(Span::styled("Scope", accent)),
        ),
        search_row[0],
    );

    let search_style = if model.search_placeholder { t.hint } else { t.text };
    f.render_widget(
        Paragraph::new(Span::styled(model.search.clone(), search_style)).block(
            Block::default()
                .borders(Borders::ALL)
                .border_style(t.border)
                .title(Span::styled("Search", accent)),
        ),
        search_row[1],
    );

    // A: when more than one registry is in scope, prepend a Registry column to
    // the header and each flat-view row.  Tree-mode rows never carry a registry
    // (they express it via the group node label), so the column is flat-only.
    //
    // The Status header reserves its full region — `W_STATUS` plus the
    // deprecation marker (`W_DEPRECATED`) that deprecated rows append — so
    // the underlined header spans the whole Catalog box width (which always
    // reserves that room via `CATALOG_WIDTH`), instead of stopping short.
    let status_header_w = W_STATUS + W_DEPRECATED;
    let header_text = if model.show_registry_column {
        format!(
            "  {:<gw$}  {:<rw$}  {:<kw$}  {:<tw$}  {:>aw$}  {:>dw$}  {:<sw$}",
            "Registry",
            model.headers[0],
            model.headers[1],
            model.headers[2],
            model.headers[3],
            model.headers[4],
            model.headers[5],
            gw = W_REGISTRY,
            rw = W_REPO,
            kw = W_KIND,
            tw = W_TAG,
            aw = W_RATING,
            dw = W_DOWNLOADS,
            sw = status_header_w,
        )
    } else {
        format!(
            "  {:<rw$}  {:<kw$}  {:<tw$}  {:>aw$}  {:>dw$}  {:<sw$}",
            model.headers[0],
            model.headers[1],
            model.headers[2],
            model.headers[3],
            model.headers[4],
            model.headers[5],
            rw = W_REPO,
            kw = W_KIND,
            tw = W_TAG,
            aw = W_RATING,
            dw = W_DOWNLOADS,
            sw = status_header_w,
        )
    };
    // The header is its own widget above the list, not the list's first
    // item, so it stays put while the rows scroll under it.
    let header = Paragraph::new(Line::from(Span::styled(
        header_text,
        accent.add_modifier(Modifier::UNDERLINED),
    )));
    let mut items: Vec<ListItem> = Vec::with_capacity(model.rows.len());
    let mut selected_index: Option<usize> = None;
    for (idx, r) in model.rows.iter().enumerate() {
        if r.selected {
            selected_index = Some(idx);
        }
        // Every cell is its own colored span; columns are already
        // fixed-width from `fit()` so the table never skews.
        //
        // Leftmost-column glyph: group rows render tri-state from `GroupRow.mark`
        // (▣ All / ▨ Partial / blank None); leaf and flat rows use the binary
        // `marked` flag (▣ / blank). This is the single canonical source for the
        // leftmost mark column — `r.marked` is still accurate for batch-action
        // detection but the glyph must reflect the tri-state for groups.
        let mark_glyph = if let Some(group) = &r.group {
            match group.mark {
                MarkState::All => "▣ ",
                MarkState::Partial => "▨ ",
                MarkState::None => "  ",
            }
        } else if r.marked {
            "▣ "
        } else {
            "  "
        };
        // A: registry span (flat multi-registry mode only).
        let mut spans = vec![Span::styled(mark_glyph.to_string(), t.accent)];
        if model.show_registry_column {
            // `fit`, not a pad: a label longer than the column pushed every
            // cell to its right out of alignment on that one row.
            let reg_label = fit(r.registry.as_deref().unwrap_or(""), W_REGISTRY);
            spans.push(Span::styled(format!("{reg_label}  "), t.column_registry));
        }
        spans.extend([
            Span::styled(r.columns[0].clone(), t.text),
            // On the selection bar the name's own style keeps the highlight
            // continuous; `muted` (DIM) would break it.
            Span::styled(format!("{}  ", r.namespace), if r.selected { t.text } else { t.muted }),
            Span::styled(format!("{}  ", r.columns[1]), t.column_kind),
            Span::styled(format!("{}  ", r.columns[2]), t.column_version),
            Span::styled(format!("{}  ", r.columns[3]), t.column_rating),
            Span::styled(format!("{}  ", r.columns[4]), t.column_downloads),
            Span::styled(
                r.columns[5].clone(),
                t.status(r.status_color).add_modifier(Modifier::BOLD),
            ),
        ]);
        // Deprecation rides in the Status column: a space-separated yellow `†`
        // appended after the install-status label (orthogonal to its color; the
        // legend names it, the full notice lives in the detail pane). The bare
        // glyph, not `† deprecated`: the word cost every row 11 blank columns
        // of reserve. CATALOG_WIDTH reserves the glyph so the border never clips it.
        if r.deprecated {
            spans.push(Span::styled(" †".to_string(), t.deprecated_bold));
        }
        items.push(ListItem::new(Line::from(spans)));
    }
    // The active kind filter and order sit in the top border beside the title,
    // the way the detail pane's tabs do: it names how the rows below are
    // arranged without spending a content row, and it is absent until the user
    // changes it.
    let mut catalog_block = Block::default()
        .borders(Borders::ALL)
        .border_style(t.border)
        .title(Span::styled("Catalog", accent));
    let border_label = [model.kind_label.as_str(), model.sort_label.as_str()]
        .iter()
        .filter(|p| !p.is_empty())
        .copied()
        .collect::<Vec<_>>()
        .join(" · ");
    if !border_label.is_empty() {
        catalog_block = catalog_block
            .title_top(Line::from(Span::styled(format!(" {border_label} "), t.muted)).alignment(Alignment::Right));
    }
    let catalog_inner = catalog_block.inner(list_area);
    f.render_widget(catalog_block, list_area);
    let catalog_rows = Layout::default()
        .direction(Direction::Vertical)
        .constraints([Constraint::Length(1), Constraint::Min(0)])
        .split(catalog_inner);
    f.render_widget(header, catalog_rows[0]);
    let rows_area = catalog_rows[1];
    let list = List::new(items)
        .highlight_symbol("")
        .highlight_style(t.selection)
        // Half the viewport of padding keeps the selection centered while
        // the rows scroll under it; ratatui shrinks the padding at either end
        // so the cursor walks to the edge instead of the list over-scrolling.
        // The `ListState` is rebuilt each frame from offset 0, so the window is
        // a pure function of the selection — the same whichever way it moved.
        .scroll_padding(usize::from(rows_area.height / 2));
    let mut list_state = ListState::default();
    list_state.select(selected_index);
    f.render_stateful_widget(list, rows_area, &mut list_state);

    let detail_block = Block::default()
        .borders(Borders::ALL)
        .border_style(t.border)
        // The tabs ARE the pane's title: they name what is showing and sit in
        // the top border, so they cost no content row and cannot be mistaken
        // for content. A pane beside a block titled "Catalog" does not also
        // need to say "Detail".
        .title_top(tab_strip_line(&model.detail_tabs, model.detail_tab))
        .title_bottom(tab_hint_line(&model.detail_tabs).alignment(Alignment::Right));
    // Mechanical mapping only — the layout decisions live in
    // `detail_lines` (the pure projection).
    let detail_text: Vec<Line> = model
        .detail
        .iter()
        .map(|l| match l {
            DetailLine::Blank => Line::from(""),
            DetailLine::Identifier(s) => Line::from(Span::styled(s.clone(), t.accent)).alignment(Alignment::Center),
            DetailLine::SectionLabel(label) => Line::from(Span::styled((*label).to_string(), t.detail_section)),
            DetailLine::MetaEntry { label, value } => Line::from(vec![
                Span::styled(format!("{label} "), t.detail_label),
                Span::styled(value.clone(), t.text),
            ]),
            DetailLine::Text(s) => Line::from(Span::styled(s.clone(), t.text)),
            // Companion-document lines. One style axis, so the heading ramp is
            // emphasis and color, never indentation — the pane is too narrow to
            // spend columns on nesting.
            DetailLine::Heading { level, text } => Line::from(Span::styled(text.clone(), t.heading(*level))),
            DetailLine::Bullet(s) => Line::from(vec![
                Span::styled(BULLET_PREFIX, t.bullet),
                Span::styled(s.clone(), t.text),
            ]),
            DetailLine::Code(s) => Line::from(Span::styled(format!("{CODE_PREFIX}{s}"), t.code)),
            // Painted to the pane's inner width, which is why `detail_line_text`
            // measures a rule as empty: it is exactly one row, never wrapped.
            DetailLine::Rule => Line::from(Span::styled(
                "─".repeat(usize::from(detail_area.width.saturating_sub(2))),
                t.rule,
            )),
            DetailLine::Notice(s) => Line::from(Span::styled(s.clone(), t.hint)),
        })
        .collect();
    f.render_widget(
        Paragraph::new(detail_text)
            .block(detail_block)
            .wrap(Wrap { trim: false })
            .scroll((model.detail_scroll, 0)),
        detail_area,
    );

    // Legend left, persistent key summary right — same line, so `? help`
    // is always on screen. Width-responsive: pick the widest hint tier
    // that fits; if the glyph legend then has no room, drop it and give
    // the whole line to the hint (still degrading down to `? help`).
    let avail = legend_chunk.width as usize;
    let hint = fit_hint(&model.hint_tiers, avail);
    let hint_w = hint.chars().count() as u16;
    // `model.legend` is the plain text of the very line rendered below, so the
    // fit decision measures what is actually painted.
    let legend_w = model.legend.chars().count();
    if legend_w + 2 + hint.chars().count() <= avail {
        let legend_row = Layout::default()
            .direction(Direction::Horizontal)
            .constraints([Constraint::Min(10), Constraint::Length(hint_w + 1)])
            .split(legend_chunk);
        f.render_widget(Paragraph::new(legend_line(&model.truncation_hint)), legend_row[0]);
        f.render_widget(
            Paragraph::new(Span::styled(hint, t.key_hint)).alignment(Alignment::Right),
            legend_row[1],
        );
    } else {
        // Too narrow for the glyph legend — keep only the key hint.
        f.render_widget(
            Paragraph::new(Span::styled(hint, t.key_hint)).alignment(Alignment::Right),
            legend_chunk,
        );
    }

    if model.show_help {
        draw_help(f, model.help_scroll, &model.invocation);
    }
    if let Some(p) = &model.list_popup {
        let area = match p.centered {
            Some((w, h)) => list_popup::centered(f.area(), w, h),
            None => {
                let rows = u16::try_from(p.rows.len()).unwrap_or(u16::MAX);
                let height = rows.saturating_add(2 + 2 * confirm::PAD_ROWS);
                list_popup::anchored(chunks[2], FILTER_POPUP_WIDTH, height)
            }
        };
        list_popup::draw(f, area, p);
    }
    if let Some(p) = &model.picker {
        draw_picker(f, p);
    }
    if let Some(c) = &model.confirm {
        draw_confirm(f, c);
    }
    theme::paint_canvas(f.buffer_mut());
}

/// The batch, init or settings popup that is open: no forced action, so it
/// scrolls but waits for nothing to be read.
pub(super) fn plain_popup_view(state: &TuiState) -> Option<ConfirmView> {
    state
        .pending_batch
        .as_ref()
        .map(|b| confirm_batch_view(state, b))
        .or_else(|| state.pending_init.as_ref().map(confirm_init_view))
        .or_else(|| state.settings_result.as_ref().map(settings_result_view))
        .or_else(|| state.pending_error.as_ref().map(|p| error_notice_view(state, p)))
}

/// Names shown in the batch prompt before the rest collapse into a count.
const CONFIRM_BATCH_NAMES: usize = 5;

/// Display width one name may take in the batch prompt: a readability cap,
/// so one registry-supplied name cannot fill the list. The popup grows to fit
/// the wrapped names (`draw_confirm`); this width is not what keeps them on
/// screen.
const CONFIRM_NAME_WIDTH: usize = 24;

/// The batch prompt: a generic title (the message already says the op and
/// count, so restating them in the border only repeats it), what the targets
/// were selected as (and what the op filter skipped) in the message, and the
/// first few artifact names so a mark-all is recognisable at a glance.
fn confirm_batch_view(state: &TuiState, b: &super::state::PendingBatch) -> ConfirmView {
    let action = b.op.verb();
    let n = b.rows.len();
    let skipped = b.candidates.saturating_sub(n);
    let of = format!("{n} of {}", b.candidates);
    let reason = b.op.skip_reason();
    let message = match (&b.source, skipped) {
        (BatchSource::Marked, 0) => format!("{action} all {n} marked artifacts:"),
        (BatchSource::Marked, k) => format!("{action} {of} marked artifacts ({k} {reason}):"),
        (BatchSource::Group(path), k) => {
            let group = sanitize_member_label(path);
            if k == 0 {
                format!("{action} every artifact in {group}:")
            } else {
                format!("{action} {of} artifacts in {group} ({k} {reason}):")
            }
        }
    };
    let mut names: Vec<String> = b
        .rows
        .iter()
        .filter_map(|&i| state.rows.get(i))
        .take(CONFIRM_BATCH_NAMES)
        .map(|r| {
            let leaf = r.repository.rsplit('/').next().unwrap_or(&r.repository);
            fit(&sanitize_member_label(leaf), CONFIRM_NAME_WIDTH)
                .trim_end()
                .to_string()
        })
        .collect();
    let rest = n.saturating_sub(names.len());
    if rest > 0 {
        names.push(format!("and {rest} more"));
    }
    ConfirmView {
        title: "Confirm".to_string(),
        message,
        detail: names.join(", "),
        cancel: "Cancel",
        action,
        action_selected: b.proceed_selected,
        notice: false,
        scroll: Some(b.scroll),
        gated: false,
        locked: false,
    }
}

/// The project-init prompt: the file it creates, then what creating it does.
/// It names the folder rather than saying "this project" — to a user who
/// launched the TUI from a plain directory, nothing is a project yet.
fn confirm_init_view(p: &super::state::PendingInit) -> ConfirmView {
    let path = std::path::Path::new(&p.config_path);
    let folder = path.parent().unwrap_or(path).display().to_string();
    ConfirmView {
        title: "Set up a project".to_string(),
        message: format!("Create {}?", sanitize_member_label(&p.config_path)),
        detail: format!(
            "This makes {} a grim project. Installs you make here go into its client folders, \
             like .claude/, and are recorded in grimoire.toml. Commit that file to share the \
             setup. Your global installs stay as they are.",
            sanitize_member_label(&folder)
        ),
        cancel: "Cancel",
        action: "Initialize",
        action_selected: p.proceed_selected,
        notice: false,
        scroll: Some(p.scroll),
        gated: false,
        locked: false,
    }
}

/// The panel a settings run leaves behind. The title stays generic because the
/// message says what the list is.
fn settings_result_view(r: &super::state::SettingsResult) -> ConfirmView {
    ConfirmView {
        title: r.title.to_string(),
        message: sanitize_member_label(&r.message),
        detail: sanitize_lines(&r.detail),
        cancel: "Cancel",
        action: "Close",
        action_selected: true,
        notice: true,
        scroll: Some(r.scroll),
        gated: false,
        locked: false,
    }
}

/// The failure dialog: the summary, then the chain lines, then the remedy,
/// each section only when it has text. With a fix it is a Close / fix pair;
/// without one, a panel to read and close.
fn error_notice_view(state: &TuiState, p: &super::state::PendingError) -> ConfirmView {
    let n = &p.notice;
    let mut detail: Vec<String> = n.detail.iter().map(|l| sanitize_member_label(l)).collect();
    if let Some(remedy) = &n.remedy {
        if !detail.is_empty() {
            detail.push(String::new());
        }
        detail.push(sanitize_member_label(remedy));
    }
    let fix = state.error_fix();
    ConfirmView {
        title: "Error".to_string(),
        message: sanitize_member_label(&n.summary),
        detail: detail.join("\n"),
        cancel: "Close",
        action: fix.map_or("Close", super::failure::FixKind::label),
        action_selected: fix.is_none() || state.error_fix_focused,
        notice: fix.is_none(),
        scroll: Some(state.error_scroll),
        gated: false,
        locked: false,
    }
}

/// [`sanitize_member_label`] per line, so a multi-line detail keeps its breaks.
pub fn sanitize_lines(text: &str) -> String {
    text.split('\n')
        .map(sanitize_member_label)
        .collect::<Vec<_>>()
        .join("\n")
}

/// A centered confirmation popup: the consequence sentence, the supporting
/// detail, and a Cancel / action button row. Cancel is highlighted until the
/// user moves off it. The body is laid out by [`confirm::layout`], or for the
/// forced-retry dialog by [`confirm::gated_layout`], the rows the state scrolls
/// and gates the action by.
fn draw_confirm(f: &mut Frame, c: &ConfirmView) {
    let screen = f.area();
    let layout = c.layout((screen.width, screen.height));
    // The action cannot be chosen while the body is unread (the forced-retry
    // dialog) or while the screen clips it: draw it dimmed, never chosen.
    let locked = !c.notice && (c.locked || layout.narrow);
    // A strong fill plus a pointer, not the list's subtle selection: on a
    // popup with no other cue, a faint highlight reads as "nothing is
    // selected", which is exactly the doubt a confirm prompt cannot leave.
    let t = theme::current();
    let button = |label: &str, chosen: bool, dimmed: bool| {
        let style = if chosen && !dimmed {
            t.button_selected
        } else if dimmed {
            t.button_dimmed
        } else {
            t.button
        };
        Span::styled(confirm::button_label(label, chosen && !dimmed), style)
    };
    let cancel = button(c.cancel, !c.action_selected, false);
    let action = button(c.action, c.action_selected, locked);
    let buttons = if c.notice {
        vec![Line::from(action)]
    } else if layout.inline {
        vec![Line::from(vec![cancel, Span::raw("  "), action])]
    } else {
        vec![Line::from(cancel), Line::from(action)]
    };
    let body: Vec<Line> = layout
        .rows
        .iter()
        .map(|row| {
            let style = if row.message { t.text } else { t.muted };
            Line::from(Span::styled(row.text.clone(), style))
        })
        .collect();

    let area = Rect {
        x: screen.x + layout.x,
        y: screen.y + layout.y,
        width: layout.width,
        height: layout.height,
    };
    let block = Block::default()
        .borders(Borders::ALL)
        .border_style(t.border_confirm)
        .padding(Padding::new(
            confirm::PAD,
            confirm::PAD,
            confirm::PAD_ROWS,
            confirm::PAD_ROWS,
        ))
        .title(Span::styled(format!(" {} ", c.title), t.title));
    // The buttons keep the bottom rows of their own, so no amount of body text
    // can push the choice the user is about to confirm off the popup.
    let inner = block.inner(area);
    let text_area = Rect {
        height: layout.view.min(inner.height),
        ..inner
    };
    let button_area = Rect {
        y: inner.y + inner.height.saturating_sub(layout.button_rows),
        height: layout.button_rows.min(inner.height),
        ..inner
    };
    let scroll = c.scroll.unwrap_or(0).min(layout.scroll_max());
    f.render_widget(Clear, area);
    f.render_widget(block, area);
    f.render_widget(Paragraph::new(body).scroll((scroll, 0)), text_area);
    f.render_widget(Paragraph::new(buttons).alignment(Alignment::Center), button_area);
    let hint_area = Rect {
        x: area.x + confirm::HINT_INSET,
        y: area.y + area.height.saturating_sub(1),
        width: area.width.saturating_sub(2 * confirm::HINT_INSET),
        height: 1,
    };
    let scrolls = c.scroll.is_some() && layout.scroll_max() > 0;
    let hint = match (c.notice, scrolls, locked) {
        (true, true, _) => "↑↓ scroll · enter close",
        (true, false, _) => "enter close",
        (false, _, true) => locked_hint(&layout),
        (false, true, false) => "↑↓ scroll · enter confirm · esc cancel",
        (false, false, false) => "enter confirm · esc cancel",
    };
    f.render_widget(Paragraph::new(Span::styled(hint, t.key_hint)), hint_area);
}

/// What the key hint says while the action cannot be chosen: what unlocks it.
fn locked_hint(layout: &confirm::Layout) -> &'static str {
    if layout.narrow {
        "widen terminal"
    } else if layout.view == 0 {
        "enlarge terminal"
    } else {
        "↓ scroll to the end to confirm · esc cancel"
    }
}

/// A centered version-picker popup: the tag list (highest version near the
/// top), the current pin marked, the selection highlighted.
fn draw_picker(f: &mut Frame, p: &PickerView) {
    let t = theme::current();
    let body: Vec<ListItem> = if p.loading {
        vec![ListItem::new(Line::from(Span::styled("  loading versions…", t.hint)))]
    } else {
        p.tags
            .iter()
            .enumerate()
            .map(|(i, tag)| {
                let is_pinned = p.pinned.as_deref() == Some(tag.as_str());
                let mark = if is_pinned { "● " } else { "  " };
                let style = if i == p.selected {
                    t.selection
                } else if is_pinned {
                    t.pinned
                } else {
                    t.text
                };
                ListItem::new(Line::from(Span::styled(format!("{mark}{tag}"), style)))
            })
            .collect()
    };
    let area = centered_rect(50, 60, f.area());
    f.render_widget(Clear, area);
    f.render_widget(
        List::new(body).block(
            Block::default()
                .borders(Borders::ALL)
                .border_style(t.border_popup)
                .title(Span::styled(format!(" {} ", p.title), t.title)),
        ),
        area,
    );
    // One-line footer hint inside the popup's bottom border region.
    let hint_area = Rect {
        x: area.x + 2,
        y: area.y + area.height.saturating_sub(1),
        width: area.width.saturating_sub(4),
        height: 1,
    };
    f.render_widget(
        Paragraph::new(Span::styled("↑↓ select · enter pin · esc cancel", t.muted)),
        hint_area,
    );
}

/// The status-glyph legend as colored spans (each glyph in its state
/// color), so the legend itself demonstrates the palette. A non-empty
/// `truncation_hint` is appended as a quiet trailing span so an incomplete
/// listing is flagged without crowding the title-row status.
fn legend_line(truncation_hint: &str) -> Line<'static> {
    // Built from [`legend_entries`] through [`status_view`], never restated:
    // this list was previously hand-written and silently fell behind, missing
    // `pending` entirely once that state shipped — a user met a `+` glyph the
    // legend directly beneath it did not explain. Deriving it means a new
    // state cannot be added without appearing here.
    let t = theme::current();
    let mut spans: Vec<Span<'static>> = legend_entries()
        .into_iter()
        .enumerate()
        .map(|(i, (state, _))| {
            let (glyph, label, key) = status_view(state);
            let sep = if i == 0 { "" } else { "  " };
            Span::styled(format!("{sep}{glyph} {label}"), t.status(key))
        })
        .collect();
    // Deprecation is orthogonal to install status (no `ColorKey`); append it
    // with the deprecated role so the trailing `†` indicator is explained.
    spans.push(Span::styled("  † deprecated".to_string(), t.deprecated));
    if !truncation_hint.is_empty() {
        spans.push(Span::styled(format!("   {truncation_hint}"), t.muted));
    }
    Line::from(spans)
}

/// Every browse-mode keybinding shown in the `?` help overlay, as
/// Appended to an error status the `e` key can open.
const ERROR_HINT: &str = " (e: details)";

/// `(keys, description)` rows. Sibling keys share a row (`i / u / d`) and the
/// description names each. Left column first, then right: nine rows each, so
/// the overlay and the status legend fit 80×24. A free function so a unit test can assert the
/// overlay documents every key `handle_browse` binds.
fn help_entries() -> &'static [(&'static str, &'static str)] {
    &[
        ("↑ / ↓", "move selection"),
        ("j / k", "scroll detail"),
        ("enter", "open / fold"),
        ("→ / ←", "expand / collapse"),
        ("z", "fold / unfold all"),
        ("/", "search"),
        ("space", "mark / unmark"),
        ("a / c", "mark all / clear"),
        ("? / C", "help / config"),
        ("home / end", "first / last row"),
        ("pgup/pgdn", "page detail"),
        ("(shift) tab", "switch detail panel"),
        ("i / u / d", "install/update/uninstall"),
        ("v / o", "pick version / open repo"),
        ("g / t / e", "scope / view / error"),
        ("s / S", "cycle sort / flip order"),
        ("f / F", "kind / filter popup"),
        ("h/r/q/esc", "deprecated/refresh/quit"),
    ]
}

/// What each status glyph in the Status column means, in the order a row is
/// most likely to reach it. The glyph and label are taken from
/// [`status_view`] rather than restated, so the legend cannot drift from what
/// is actually rendered — a legend that disagrees with the screen is worse
/// than no legend.
fn legend_entries() -> [(ArtifactState, &'static str); 8] {
    [
        (ArtifactState::Installed, "present, intact, at the locked version"),
        (ArtifactState::NotInstalled, "not installed in this scope"),
        (
            ArtifactState::Pending,
            "installed, but a configured client has no copy yet — `i` writes it",
        ),
        (
            ArtifactState::Outdated,
            "a newer version is locked than what is on disk",
        ),
        (
            ArtifactState::Modified,
            "you edited the installed copy; `u` asks before overwriting",
        ),
        (ArtifactState::ViaBundle, "present only because a bundle provides it"),
        (
            ArtifactState::ViaDependency,
            "present only because an installed artifact requires it",
        ),
        (
            ArtifactState::IntegrityMissing,
            "recorded as installed, but its files are gone or unreadable",
        ),
    ]
}

/// What each status only a settings row reaches means, naming `grim`. The `?`
/// overlay lists these and the status bar does not: the kind is experimental, and
/// three more entries would push the bar past its width gate on every settings-free screen.
fn settings_legend_entries(grim: &Invocation) -> [(ArtifactState, String); 3] {
    [
        (
            ArtifactState::Gated,
            "settings held back: flag off, no consent, or nothing applies here".to_string(),
        ),
        (
            ArtifactState::NotArmed,
            format!("settings grim refuses to write here; `{grim} status` says why"),
        ),
        (
            ArtifactState::Stale,
            format!("settings changed in grimoire.toml since the lock; `{grim} lock` updates it"),
        ),
    ]
}

/// Overlay width, as a percentage of the terminal: at 80 columns it holds
/// two key columns, and the legend's `grim --global …` spelling still runs
/// past its border there, so the 80-column frame stays one shape.
const HELP_WIDTH_PCT: u16 = 85;
const HELP_INDENT: usize = 2;
const HELP_GAP: usize = 3;

/// `text` padded with spaces to `width` display columns.
fn help_pad(text: &str, width: usize) -> String {
    format!("{text}{}", " ".repeat(width.saturating_sub(text.width())))
}

/// The widest key (plus a two-cell gutter) and widest description of a column.
fn help_column(entries: &[(&str, &str)]) -> (usize, usize) {
    let key = entries.iter().map(|(k, _)| k.width()).max().unwrap_or(0) + 2;
    let desc = entries.iter().map(|(_, d)| d.width()).max().unwrap_or(0);
    (key, desc)
}

/// The key rows: two key/description pairs per line when `inner` columns hold
/// them, else one pair per line.
fn help_key_lines(inner: usize) -> Vec<Line<'static>> {
    let t = theme::current();
    let entries = help_entries();
    let rows = entries.len().div_ceil(2);
    let (left, right) = entries.split_at(rows);
    let (left_key, left_desc) = help_column(left);
    let (right_key, right_desc) = help_column(right);
    if HELP_INDENT + left_key + left_desc + HELP_GAP + right_key + right_desc > inner {
        let (key_w, _) = help_column(entries);
        return entries
            .iter()
            .map(|(k, d)| {
                Line::from(vec![
                    Span::styled(format!("  {}", help_pad(k, key_w)), t.accent),
                    Span::styled(*d, t.text),
                ])
            })
            .collect();
    }
    left.iter()
        .enumerate()
        .map(|(i, (k, d))| {
            let mut spans = vec![Span::styled(format!("  {}", help_pad(k, left_key)), t.accent)];
            match right.get(i) {
                Some((rk, rd)) => {
                    spans.push(Span::styled(help_pad(d, left_desc + HELP_GAP), t.text));
                    spans.push(Span::styled(help_pad(rk, right_key), t.accent));
                    spans.push(Span::styled(*rd, t.text));
                }
                None => spans.push(Span::styled(*d, t.text)),
            }
            Line::from(spans)
        })
        .collect()
}

/// The help body at full width (two key columns). The count must equal
/// [`crate::tui::state::HELP_BODY_LINES`], guarded by
/// `tests::help_body_line_count_matches_state`.
#[cfg(test)]
fn help_lines(grim: &Invocation) -> Vec<Line<'static>> {
    help_lines_for(grim, usize::MAX)
}

/// The content lines of the `?` help overlay for `inner` columns: a
/// "Keybindings" header, the key rows, then a "Status column" legend. The
/// settings legend names `grim`.
fn help_lines_for(grim: &Invocation, inner: usize) -> Vec<Line<'static>> {
    // No blank separators: each one costs a row a short terminal does not have.
    let t = theme::current();
    let mut lines: Vec<Line<'static>> = vec![Line::from(Span::styled("Keybindings", t.title))];
    lines.extend(help_key_lines(inner));
    lines.push(Line::from(Span::styled("Status column", t.title)));
    let legend = || {
        let lifecycle = legend_entries()
            .into_iter()
            .map(|(state, meaning)| (state, meaning.to_string()));
        lifecycle.chain(settings_legend_entries(grim))
    };
    let label_w = legend()
        .map(|(s, _)| status_view(s).1.chars().count())
        .max()
        .unwrap_or(0)
        + 2;
    for (state, meaning) in legend() {
        let (glyph, label, color) = status_view(state);
        lines.push(Line::from(vec![
            Span::styled(
                format!("  {glyph} {label:<label_w$}"),
                t.status(color).add_modifier(Modifier::BOLD),
            ),
            Span::styled(meaning, t.text),
        ]));
    }
    lines
}

/// Columns inside the help overlay's border on a `term_width` terminal.
fn help_inner_width(term_width: u16) -> usize {
    let area = centered_area_rows(Rect::new(0, 0, term_width, 1), HELP_WIDTH_PCT, 1);
    usize::from(area.width.saturating_sub(2))
}

/// Body lines of the help overlay on a `term_width` terminal, for the scroll
/// clamp: the full-width count while two key columns fit, else one key per row.
pub(crate) fn help_body_lines(term_width: u16) -> u16 {
    let inner = help_inner_width(term_width);
    let wide = help_lines_for(&Invocation::WALKED, usize::MAX).len();
    let lines = help_lines_for(&Invocation::WALKED, inner).len();
    if lines == wide {
        crate::tui::state::HELP_BODY_LINES
    } else {
        u16::try_from(lines).unwrap_or(u16::MAX)
    }
}

/// Height (rows) for the help overlay: `content_lines` body rows plus the top
/// and bottom border, clamped to the available terminal height so the box
/// never exceeds the screen. Sized to content so the full key map shows on a
/// standard terminal (the previous fixed 50%-height box clipped ~7 rows at
/// 80×24); on a shorter terminal the overlay scrolls (`↑`/`↓`, `j`/`k`).
fn help_overlay_height(content_lines: usize, term_height: u16) -> u16 {
    // body rows + top & bottom border.
    let needed = u16::try_from(content_lines).unwrap_or(u16::MAX).saturating_add(2);
    needed.min(term_height.max(1))
}

/// A centered help overlay listing every keybinding. Sized to its content so
/// the full key map shows on a standard terminal; scrolls (offset `scroll`)
/// when the terminal is too short to fit it all.
fn draw_help(f: &mut Frame, scroll: u16, grim: &Invocation) {
    let t = theme::current();
    let full = f.area();
    let lines = help_lines_for(grim, help_inner_width(full.width));
    let height = help_overlay_height(lines.len(), full.height);
    let area = centered_area_rows(full, HELP_WIDTH_PCT, height);
    f.render_widget(Clear, area);
    f.render_widget(
        Paragraph::new(lines).scroll((scroll, 0)).block(
            Block::default()
                .borders(Borders::ALL)
                .border_style(t.border_popup)
                .title(Span::styled(" help — ↑↓/j/k scroll, any key closes ", t.title)),
        ),
        area,
    );
}

/// A `width_pct`-wide, `height_rows`-tall rectangle centered in `area`. Unlike
/// [`centered_rect`], the height is an absolute row count (clamped to `area`)
/// rather than a percentage, so a content-sized overlay neither clips nor
/// over-grows on tall terminals.
/// A `width_pct`-percent-wide, `height_rows`-tall rectangle centered in
/// `area`. Computes the split via ratatui `Layout` (u32 internally), so it
/// never overflows on very wide terminals.
pub fn centered_area_rows(area: Rect, width_pct: u16, height_rows: u16) -> Rect {
    let height = height_rows.min(area.height);
    let top = area.height.saturating_sub(height) / 2;
    let vert = Layout::default()
        .direction(Direction::Vertical)
        .constraints([Constraint::Length(top), Constraint::Length(height), Constraint::Min(0)])
        .split(area);
    Layout::default()
        .direction(Direction::Horizontal)
        .constraints([
            Constraint::Percentage((100 - width_pct) / 2),
            Constraint::Percentage(width_pct),
            Constraint::Percentage((100 - width_pct) / 2),
        ])
        .split(vert[1])[1]
}

/// A `pct_x` × `pct_y` percent rectangle centered in `area`.
fn centered_rect(pct_x: u16, pct_y: u16, area: Rect) -> Rect {
    let vert = Layout::default()
        .direction(Direction::Vertical)
        .constraints([
            Constraint::Percentage((100 - pct_y) / 2),
            Constraint::Percentage(pct_y),
            Constraint::Percentage((100 - pct_y) / 2),
        ])
        .split(area);
    Layout::default()
        .direction(Direction::Horizontal)
        .constraints([
            Constraint::Percentage((100 - pct_x) / 2),
            Constraint::Percentage(pct_x),
            Constraint::Percentage((100 - pct_x) / 2),
        ])
        .split(vert[1])[1]
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tui::detail::detail_line_text;
    use crate::tui::state::{ArtifactState, BatchOp, TuiRow};

    /// Flatten the semantic detail lines to one plain string for
    /// contains-style assertions (styling is irrelevant to content tests).
    fn detail_text(m: &RenderModel) -> String {
        m.detail.iter().map(detail_line_text).collect::<Vec<_>>().join("\n")
    }

    fn row(repo: &str, state: ArtifactState) -> TuiRow {
        let (reg, repo_path) = repo.split_once('/').unwrap_or((repo, ""));
        TuiRow {
            oci: crate::catalog::OciMeta::default(),
            kind: "skill".to_string(),
            registry: reg.to_string(),
            repository: repo_path.to_string(),
            index_path: None,
            repo: repo.to_string(),
            description: "review code".to_string(),
            summary: String::new(),
            keywords: vec!["rust".to_string(), "lint".to_string()],
            repository_url: None,
            revision: None,
            created: None,
            rating: None,
            downloads: None,
            latest_tag: "latest".to_string(),
            version: "2.1.0".to_string(),
            deprecated: None,
            pinned_version: None,
            state,
            source: RowSource::Unattributed,
        }
    }

    #[test]
    fn common_namespace_len_stops_at_segment_boundaries() {
        assert_eq!(common_namespace_len(std::iter::empty()), 0);
        assert_eq!(common_namespace_len(["a/bc/x", "a/bd/y"]), 2);
        assert_eq!(common_namespace_len(["a/b/c"]), 4);
        assert_eq!(common_namespace_len(["c"]), 0);
        assert_eq!(common_namespace_len(["a/b", "a/b"]), 2);
        assert_eq!(common_namespace_len(["x/a", "y/a"]), 0);
        assert_eq!(
            common_namespace_len(["reg/bu-x/team/a", "reg/bu-x/other/b"]),
            "reg/bu-x/".len()
        );
    }

    fn flat_state(rows: Vec<TuiRow>) -> TuiState {
        let mut s = TuiState::new();
        s.view_mode = crate::tui::state::ViewMode::Flat;
        s.set_rows(rows);
        s
    }

    #[test]
    fn flat_row_shows_index_placement_not_oci_reference() {
        let mut a = row("registry.example.com/bu-x/skills/alpha", ArtifactState::NotInstalled);
        a.index_path = Some("github.com/acme/tools/alpha".to_string());
        let mut b = row("registry.example.com/bu-x/skills/beta", ArtifactState::NotInstalled);
        b.index_path = Some("github.com/acme/beta".to_string());
        let m = frame(&flat_state(vec![a, b]));
        assert_eq!(m.rows[0].columns[0], "alpha");
        assert_eq!(m.rows[0].namespace, format!("{:<w$}", "  tools", w = W_REPO - 5));
        assert_eq!(m.rows[1].columns[0], "beta");
        assert_eq!(m.rows[1].namespace, " ".repeat(W_REPO - 4));
    }

    #[test]
    fn flat_rows_drop_the_prefix_their_source_shares() {
        let m = frame(&flat_state(vec![
            row("registry.example.com/bu-x/team/alpha", ArtifactState::NotInstalled),
            row("registry.example.com/bu-x/other/beta", ArtifactState::NotInstalled),
        ]));
        assert_eq!(m.rows[0].columns[0], "alpha");
        assert_eq!(m.rows[0].namespace, format!("{:<w$}", "  team", w = W_REPO - 5));
        assert_eq!(m.rows[1].columns[0], "beta");
        assert_eq!(m.rows[1].namespace, format!("{:<w$}", "  other", w = W_REPO - 4));
    }

    #[test]
    fn a_search_query_does_not_change_a_flat_row_name() {
        let mut s = flat_state(vec![
            row("registry.example.com/bu-x/team/alpha", ArtifactState::NotInstalled),
            row("registry.example.com/bu-x/other/beta", ArtifactState::NotInstalled),
        ]);
        let before = frame(&s).rows[0].columns[0].clone();
        s.filtered = vec![0];
        let m = frame(&s);
        assert_eq!(m.rows.len(), 1);
        assert_eq!(m.rows[0].columns[0], before);
    }

    #[test]
    fn fit_middle_keeps_both_ends() {
        assert_eq!(fit_middle("abc", 5), "abc");
        assert_eq!(fit_middle("abcde", 5), "abcde");
        assert_eq!(fit_middle("abcdefghij", 5), "ab…ij");
        assert_eq!(fit_middle("abcdefghij", 6), "abc…ij");
        assert_eq!(fit_middle("abcdefghij", 0), "");
        assert_eq!(fit_middle("abcdefghij", 1), "…");
        for width in 1..12 {
            let cut = fit_middle("日本語のテキストです", width);
            assert!(cut.width() <= width, "{cut:?} wider than {width}");
        }
    }

    #[test]
    fn name_cell_always_fills_its_width() {
        let long_ns = "very/long/namespace/that/is/far/wider/than/the/cell";
        let cases: [(&str, usize); 7] = [
            ("alpha", 40),
            ("team/alpha", 40),
            (&format!("{long_ns}/alpha"), 40),
            (&format!("team/{}", "l".repeat(50)), 40),
            ("xx/yy/abcdefghij", 15),
            ("xx/yy/abcdefghij", 16),
            ("xx/yy/abcdefghij", 17),
        ];
        for (text, width) in cases {
            let (name, ns) = name_cell(text, width);
            assert_eq!(name.width() + ns.width(), width, "{text:?} at {width}: {name:?} {ns:?}");
        }
        let (name, ns) = name_cell(&format!("{long_ns}/alpha"), 40);
        assert_eq!(name, "alpha");
        assert!(ns.contains('…'), "{ns:?}");
        let (_, five) = name_cell("xx/yy/abcdefghij", 15);
        assert_eq!(five, " ".repeat(5), "remaining 5 is too tight for a namespace");
        let (_, six) = name_cell("xx/yy/abcdefghij", 16);
        assert_eq!(six, "  xx…y".to_string(), "remaining 6 fits two spaces and 4 columns");
    }

    #[test]
    fn flat_row_leads_with_the_name_and_keeps_the_namespace_apart() {
        let m = frame(&flat_state(vec![
            row("reg/team/alpha", ArtifactState::NotInstalled),
            row("reg/other/beta", ArtifactState::NotInstalled),
        ]));
        assert_eq!(m.rows[0].columns[0], "alpha");
        assert_eq!(m.rows[0].namespace, format!("{:<w$}", "  team", w = W_REPO - 5));
    }

    #[test]
    fn draw_long_namespace_leaves_the_kind_column_in_place() {
        use ratatui::Terminal;
        use ratatui::backend::TestBackend;

        let long_ns = "wide-namespace/".repeat(6);
        let s = flat_state(vec![
            row(&format!("reg/{long_ns}alpha"), ArtifactState::Installed),
            row("reg/beta", ArtifactState::Installed),
        ]);
        let model = frame(&s);
        let w = catalog_width(false) + DETAIL_MIN_WIDTH + 4;
        let mut term = Terminal::new(TestBackend::new(w, 12)).unwrap();
        term.draw(|f| draw(f, &model)).unwrap();
        let buf = term.backend().buffer();
        let cols = buf.area.width as usize;
        let lines: Vec<String> = buf
            .content()
            .chunks(cols)
            .map(|row| row.iter().map(|c| c.symbol()).collect::<String>())
            .collect();
        let col = |needle: &str, cell: &str| {
            lines
                .iter()
                .find(|l| l.contains(needle))
                .and_then(|l| l.find(cell).map(|b| l[..b].chars().count()))
                .unwrap_or_else(|| panic!("row {needle} shows {cell}"))
        };
        assert_eq!(col("alpha", "skill"), col("beta", "skill"));
        assert!(col("alpha", "alpha") < col("alpha", "wide-namespace"));
    }

    #[test]
    fn tree_rows_carry_no_namespace() {
        let mut s = flat_state(vec![
            row("reg/acme/alpha", ArtifactState::Installed),
            row("reg/acme/beta", ArtifactState::NotInstalled),
        ]);
        s.set_default_registry(Some("reg".to_string()));
        s.toggle_view_mode();
        let m = frame(&s);
        assert!(m.rows.len() >= 3);
        assert!(m.rows.iter().all(|r| r.namespace.is_empty()));
    }

    #[test]
    fn render_leaf_flags_deprecated_without_touching_repo_cell() {
        let mut r = row("r/alpha", ArtifactState::NotInstalled);
        r.deprecated = Some("use r/alpha-2".to_string());
        let leaf = render_leaf(&r, "r/alpha", false, false, None);
        // The flag drives the trailing indicator column (`draw`); the Repo
        // cell stays clean and left-aligned (no inline glyph).
        assert!(leaf.deprecated, "a deprecated row must set the deprecated flag");
        assert!(
            !leaf.columns[0].contains('†'),
            "the Repo cell must stay clean; got {:?}",
            leaf.columns[0]
        );
        assert!(leaf.columns[0].starts_with("alpha"), "name text is unshifted");
        assert_eq!(leaf.namespace.trim(), "r");
        // A non-deprecated row sets neither the flag nor any marker.
        let plain = row("r/beta", ArtifactState::NotInstalled);
        let leaf2 = render_leaf(&plain, "r/beta", false, false, None);
        assert!(!leaf2.deprecated, "non-deprecated row must not set the flag");
        assert!(!leaf2.columns[0].contains('†'), "non-deprecated row must not be marked");
    }

    // Design record: local_bundles_tui_group plan, "TUI Local group" — a
    // "Local" row (path declaration or dev record) has no registry tag; its
    // Tag cell must show the short content hash instead, never the
    // `latest_tag`/`version` registry-resolution fallback a catalog row uses.
    #[test]
    fn render_leaf_local_row_tag_cell_shows_hash_not_registry_tag() {
        let mut r = row("ghcr.io/should-be-ignored", ArtifactState::Installed);
        r.source = RowSource::Local;
        r.repository = "./local-skill".to_string();
        r.version = "deadbee1".to_string();
        r.latest_tag = "latest".to_string();
        r.pinned_version = None;
        let leaf = render_leaf(&r, "./local-skill", false, false, None);
        assert_eq!(
            leaf.columns[2].trim(),
            "deadbee1",
            "a Local row's Tag cell must show the short content hash: {:?}",
            leaf.columns[2]
        );
    }

    // A not-installed Local row carries no pinned hash yet; its Tag cell shows
    // a `-` placeholder instead of a blank (or a stale registry-tag fallback).
    #[test]
    fn local_tag_cell_empty_hash_shows_placeholder() {
        let mut r = row("ghcr.io/should-be-ignored", ArtifactState::NotInstalled);
        r.source = RowSource::Local;
        r.repository = "./local-skill".to_string();
        r.version = String::new();
        r.pinned_version = None;
        assert_eq!(local_tag_cell(&r), "-", "an empty hash must render as a placeholder");
        r.version = "deadbee1".to_string();
        assert_eq!(local_tag_cell(&r), "deadbee1", "a present hash renders verbatim");
    }

    // Regression: the trailing `†` must land INSIDE the Catalog box, not be
    // clipped by its right border. `CATALOG_WIDTH` reserves a column for it.
    #[test]
    fn draw_renders_deprecation_indicator_inside_catalog_box() {
        use ratatui::Terminal;
        use ratatui::backend::TestBackend;

        let mut s = TuiState::new();

        s.view_mode = crate::tui::state::ViewMode::Flat;
        let mut dep = row("r/alpha", ArtifactState::Installed);
        dep.deprecated = Some("use r/alpha-2".to_string());
        s.set_rows(vec![dep]);
        let model = frame(&s);

        // Side-by-side layout: Catalog gets exactly CATALOG_WIDTH columns.
        let w = catalog_width(false) + DETAIL_MIN_WIDTH + 4;
        let mut term = Terminal::new(TestBackend::new(w, 12)).unwrap();
        term.draw(|f| draw(f, &model)).unwrap();
        let buf = term.backend().buffer();
        // Reconstruct each screen row to confirm the whole `† deprecated`
        // marker lands on the catalog row, not just the leading glyph.
        let cols = buf.area.width as usize;
        let lines: Vec<String> = buf
            .content()
            .chunks(cols)
            .map(|row| row.iter().map(|c| c.symbol()).collect::<String>())
            .collect();
        let row_line = lines
            .iter()
            .find(|l| l.contains("alpha"))
            .expect("the catalog row is rendered");
        assert!(
            row_line.contains("installed †"),
            "the `†` marker must render unclipped on the row: {row_line:?}"
        );
    }

    // Regression: with the flat multi-registry Registry column shown, the
    // Catalog block must widen by that column's width so the rightmost Status
    // label and its deprecation marker still fit. Before the fix the block was
    // fixed at the single-registry `CATALOG_WIDTH` and the Registry column
    // pushed Status (and `† deprecated`) off the right border.
    #[test]
    fn draw_multi_registry_row_keeps_status_and_marker_unclipped() {
        use ratatui::Terminal;
        use ratatui::backend::TestBackend;

        let mut s = TuiState::new();

        s.view_mode = crate::tui::state::ViewMode::Flat;
        // Two registries → is_multi_registry, and the default flat view keeps
        // show_registry_column true so the Registry column is prepended.
        s.set_registry_order(vec!["reg-one".into(), "reg-two".into()]);
        // Longest status label + a deprecation marker: the tightest fit.
        let mut dep = row("reg-one/alpha", ArtifactState::IntegrityMissing);
        dep.deprecated = Some("use reg-one/alpha-2".to_string());
        s.set_rows(vec![dep]);
        let model = frame(&s);
        assert!(
            model.show_registry_column,
            "two registries in the flat view must show the Registry column"
        );

        // Wide enough for side-by-side at the *widened* catalog width.
        let w = catalog_width(true) + DETAIL_MIN_WIDTH + 4;
        let mut term = Terminal::new(TestBackend::new(w, 12)).unwrap();
        term.draw(|f| draw(f, &model)).unwrap();
        let buf = term.backend().buffer();
        let cols = buf.area.width as usize;
        let row_line = buf
            .content()
            .chunks(cols)
            .map(|row| row.iter().map(|c| c.symbol()).collect::<String>())
            .find(|l| l.contains("alpha"))
            .expect("the catalog row is rendered");
        assert!(
            row_line.contains("integrity-missing"),
            "the full Status label must render unclipped in multi-registry view: {row_line:?}"
        );
        assert!(
            row_line.contains("integrity-missing †"),
            "the `†` marker must render unclipped in multi-registry view: {row_line:?}"
        );
    }

    // The selection bar restyles the Status cell like the rest of the row: the
    // terminal theme's `not-installed` DIM survived the highlight and faded it.
    #[test]
    fn selected_row_status_cell_takes_the_selection_style() {
        use ratatui::Terminal;
        use ratatui::backend::TestBackend;

        let mut s = TuiState::new();
        s.view_mode = crate::tui::state::ViewMode::Flat;
        s.set_rows(vec![row("r/alpha", ArtifactState::NotInstalled)]);
        let model = frame(&s);
        assert!(model.rows[0].selected, "the only row is selected");

        let catalog = catalog_width(false);
        let w = catalog + DETAIL_MIN_WIDTH + 4;
        let mut term = Terminal::new(TestBackend::new(w, 12)).unwrap();
        term.draw(|f| draw(f, &model)).unwrap();
        let buf = term.backend().buffer();
        let cells = buf
            .content()
            .chunks(buf.area.width as usize)
            .map(|r| &r[..catalog as usize])
            .find(|r| {
                // The status label ties the match to the list row, not to a
                // detail-pane line that also names the artifact.
                let line = r.iter().map(|c| c.symbol()).collect::<String>();
                line.contains("alpha") && line.contains("not-installed")
            })
            .expect("the catalog row is rendered");
        let symbols: Vec<&str> = cells.iter().map(|c| c.symbol()).collect();
        let at = |text: &str| {
            (0..symbols.len())
                .find(|&i| symbols[i..].iter().take(text.len()).copied().collect::<String>() == text)
                .unwrap_or_else(|| panic!("{text:?} is on the row: {symbols:?}"))
        };
        let name = &cells[at("alpha")];
        let status = &cells[at("not-installed")];
        assert!(
            !status.modifier.contains(Modifier::DIM),
            "the selected Status cell must not stay dimmed: {:?}",
            status.modifier
        );
        assert_eq!(
            (status.fg, status.bg, status.modifier),
            (name.fg, name.bg, name.modifier),
            "the selected Status cell must match the rest of the selection bar"
        );
    }

    // Regression: the underlined header must span the full Catalog box width —
    // the Status header reserves the deprecation-marker region, so the
    // underline reaches the box's right border instead of stopping short.
    #[test]
    fn draw_header_underline_spans_full_catalog_width() {
        use ratatui::Terminal;
        use ratatui::backend::TestBackend;
        use ratatui::style::Modifier;

        let mut s = TuiState::new();

        s.view_mode = crate::tui::state::ViewMode::Flat;
        let mut dep = row("r/alpha", ArtifactState::Installed);
        dep.deprecated = Some("use r/alpha-2".to_string());
        s.set_rows(vec![dep]);
        let model = frame(&s);

        let w = catalog_width(false) + DETAIL_MIN_WIDTH + 4;
        let mut term = Terminal::new(TestBackend::new(w, 12)).unwrap();
        term.draw(|f| draw(f, &model)).unwrap();
        let buf = term.backend().buffer();
        let cols = buf.area.width as usize;
        let cells = buf.content();
        let header_y = (0..buf.area.height as usize)
            .find(|&y| {
                let line: String = (0..cols).map(|x| cells[y * cols + x].symbol()).collect();
                line.contains("Name") && line.contains("Status")
            })
            .expect("the header row is rendered");
        // Last column inside the Catalog box's right border.
        let last_inner = catalog_width(false) as usize - 2;
        assert!(
            cells[header_y * cols + last_inner]
                .modifier
                .contains(Modifier::UNDERLINED),
            "the header underline must reach the Catalog box border (full table width)"
        );
    }

    /// The Catalog box's screen rows (top border through bottom border) of a
    /// drawn 60-row flat catalog, and the header's index among them.
    fn draw_long_catalog(selected: usize) -> (Vec<String>, usize) {
        use ratatui::Terminal;
        use ratatui::backend::TestBackend;

        let mut s = TuiState::new();
        s.view_mode = crate::tui::state::ViewMode::Flat;
        s.set_rows(
            (0..60)
                .map(|i| row(&format!("r/datarow{i:02}"), ArtifactState::Installed))
                .collect(),
        );
        s.selected = selected;
        let model = frame(&s);

        // Stacked layout (narrow): the Catalog is the top half — 30 rows of a
        // 60-row terminal — so its list viewport is well shorter than the data.
        let mut term = Terminal::new(TestBackend::new(catalog_width(false), 60)).unwrap();
        term.draw(|f| draw(f, &model)).unwrap();
        let buf = term.backend().buffer();
        let cols = buf.area.width as usize;
        let screen: Vec<String> = buf
            .content()
            .chunks(cols)
            .map(|row| row.iter().map(|c| c.symbol()).collect::<String>())
            .collect();
        // Only the Catalog box: the Detail pane below repeats the selected
        // repo's name, which would skew any "last row" search.
        let top = screen
            .iter()
            .position(|l| l.starts_with("┌Catalog"))
            .expect("catalog box");
        let bottom = top
            + screen[top..]
                .iter()
                .position(|l| l.starts_with('└'))
                .expect("catalog bottom");
        let lines = screen[top..=bottom].to_vec();
        let header_y = lines
            .iter()
            .position(|l| l.contains("Name") && l.contains("Status"))
            .expect("the header row is rendered");
        (lines, header_y)
    }

    // The selection is kept at the vertical center of the list while there
    // are rows on both sides to scroll, and the header never scrolls away.
    #[test]
    fn draw_keeps_selection_centered_under_a_fixed_header() {
        let (lines, header_y) = draw_long_catalog(30);
        let first_row_y = header_y + 1;
        let last_row_y = lines
            .iter()
            .rposition(|l| l.contains("datarow"))
            .expect("catalog rows are rendered");
        let viewport = last_row_y - first_row_y + 1;
        let selected_y = lines
            .iter()
            .position(|l| l.contains("datarow30"))
            .expect("the selected row is on screen");
        assert!(
            viewport < 60 && (selected_y - first_row_y).abs_diff(viewport / 2) <= 1,
            "row 30 must sit mid-viewport (viewport {viewport}, header y {header_y}, selected y {selected_y})"
        );
        assert_eq!(
            header_y, 1,
            "the header stays on the first Catalog row, it does not scroll off"
        );
    }

    // At the list's end the window stops scrolling and the cursor walks down
    // to the last row instead of the list over-scrolling into blank space.
    #[test]
    fn draw_walks_the_cursor_to_the_edge_at_the_list_end() {
        let (lines, _) = draw_long_catalog(59);
        let last_row_y = lines
            .iter()
            .rposition(|l| l.contains("datarow"))
            .expect("catalog rows are rendered");
        assert!(
            lines[last_row_y].contains("datarow59"),
            "the last data row is the last visible row"
        );
        assert!(
            lines[last_row_y + 1].starts_with('└'),
            "no blank rows between the last data row and the Catalog border: {:?}",
            lines[last_row_y + 1]
        );
    }

    #[test]
    fn frame_projects_known_state_snapshot() {
        let mut s = TuiState::new();
        s.view_mode = crate::tui::state::ViewMode::Flat;
        s.set_rows(vec![
            row("r/alpha", ArtifactState::Installed),
            row("r/beta", ArtifactState::NotInstalled),
        ]);
        let m = frame(&s);
        assert_eq!(m.title, "Grimoire");
        assert_eq!(m.search, "type '/' to search");
        assert!(m.search_placeholder);
        assert_eq!(m.scope, "");
        assert_eq!(m.headers, ["Name", "Kind", "Tag", "Rating", "Downloads", "Status"]);
        assert_eq!(m.rows.len(), 2);
        // Columns are fixed-width (padded/truncated by `fit`) so the
        // table aligns; status keeps its glyph+label verbatim. Repo is
        // the first column, kind second.
        assert_eq!(m.rows[0].columns[0], "alpha");
        assert_eq!(m.rows[0].namespace, " ".repeat(W_REPO - 5));
        assert_eq!(m.rows[0].columns[1], fit("skill", W_KIND));
        // The Tag column shows the explicit version, not `latest`.
        assert_eq!(m.rows[0].columns[2], fit("2.1.0", W_TAG));
        assert_eq!(m.rows[0].columns[5], "✓ installed");
        assert_eq!(
            m.rows[0].columns[0].chars().count() + m.rows[0].namespace.chars().count(),
            W_REPO
        );
        assert_eq!(m.rows[0].status_color, ColorKey::Installed);
        assert_eq!(m.rows[1].status_color, ColorKey::NotInstalled);
        assert!(m.rows[0].selected, "first row selected by default");
        assert!(!m.rows[1].selected);
        let detail = detail_text(&m);
        assert!(detail.contains("r/alpha"));
        assert!(detail.contains("Keywords: rust, lint"));
        // Version + status live on the catalog row (Tag column, status
        // glyph) — the detail pane does not repeat them.
        assert!(!detail.contains("Version:"));
        assert!(!detail.contains("Status:"));
        // Idle: status is empty; the key summary lives in `hint`.
        assert_eq!(m.status, "");
        assert!(m.hint.contains("quit"));
        assert!(m.hint.contains("? help"));
        assert!(m.legend.contains("integrity-missing"));
    }

    #[test]
    fn status_view_maps_every_state() {
        for (st, glyph, label, color) in [
            (ArtifactState::Installed, "✓", "installed", ColorKey::Installed),
            (ArtifactState::ViaBundle, "◆", "via-bundle", ColorKey::ViaBundle),
            (ArtifactState::ViaDependency, "◆", "via-dependency", ColorKey::ViaBundle),
            (
                ArtifactState::NotInstalled,
                "·",
                "not-installed",
                ColorKey::NotInstalled,
            ),
            (ArtifactState::Outdated, "↑", "outdated", ColorKey::Outdated),
            (ArtifactState::Modified, "✱", "modified", ColorKey::Modified),
            (
                ArtifactState::IntegrityMissing,
                "✘",
                "integrity-missing",
                ColorKey::IntegrityMissing,
            ),
            (ArtifactState::Gated, "○", "gated", ColorKey::Gated),
            (ArtifactState::NotArmed, "⊘", "not-armed", ColorKey::NotArmed),
            (ArtifactState::Stale, "≠", "stale", ColorKey::Stale),
        ] {
            assert_eq!(status_view(st), (glyph, label, color));
        }
    }

    #[test]
    fn fit_pads_short_and_ellipsizes_long() {
        assert_eq!(fit("abc", 6), "abc   ");
        assert_eq!(fit("abc", 3), "abc");
        // Over-long: last char becomes the ellipsis, exact width kept.
        let long = "registry.example.com/very/long/repository/path";
        let out = fit(long, 10);
        assert_eq!(out.chars().count(), 10);
        assert!(out.ends_with('…'));
    }

    #[test]
    fn fit_tail_keeps_the_name_end() {
        assert_eq!(fit_tail("abc", 6), "abc   ");
        assert_eq!(fit_tail("abc", 3), "abc");
        // Over-long: the ellipsis leads and the trailing name segment survives.
        let long = "registry.example.com/very/long/repository/path";
        let out = fit_tail(long, 10);
        assert_eq!(out, "…tory/path");
        assert_eq!(out.chars().count(), 10);
    }

    /// The drawn cells carry the dependency rows: the frame's detail pane, not
    /// just the line list, shows `Required by:` and `Why:`.
    #[test]
    fn detail_pane_draws_required_by_and_why() {
        use crate::tui::bundle_members::{
            DepIndex,
            test_support::{declared, lock_of},
        };
        use ratatui::Terminal;
        use ratatui::backend::TestBackend;

        let lock = lock_of(
            &[
                ("top", "ghcr.io/acme/top", &[("skill", "leaf", "./leaf:1")]),
                ("leaf", "ghcr.io/acme/leaf", &[]),
            ],
            "",
        );
        let mut s = TuiState::new();
        s.view_mode = crate::tui::state::ViewMode::Flat;
        s.deps = DepIndex::build(&declared(&[("top", "ghcr.io/acme/top:1")]), Some(&lock));
        s.set_rows(vec![
            row("ghcr.io/acme/leaf", ArtifactState::Installed),
            row("ghcr.io/acme/top", ArtifactState::Installed),
        ]);
        let leaf = s.rows.iter().position(|r| r.repo == "ghcr.io/acme/leaf").unwrap();
        s.selected = s.filtered.iter().position(|&i| i == leaf).unwrap();

        let mut term = Terminal::new(TestBackend::new(160, 40)).unwrap();
        term.draw(|f| draw(f, &frame(&s))).unwrap();
        let buf = term.backend().buffer();
        let cols = buf.area.width as usize;
        let screen: Vec<String> = buf
            .content()
            .chunks(cols)
            .map(|r| r.iter().map(|c| c.symbol()).collect::<String>())
            .collect();
        assert!(
            screen
                .iter()
                .any(|l| l.contains("Required by:") && l.contains("skill/top")),
            "Required by row not drawn: {screen:#?}"
        );
        assert!(
            screen
                .iter()
                .any(|l| l.contains("Why:") && l.contains("skill/top -> skill/leaf")),
            "Why row not drawn: {screen:#?}"
        );
    }

    /// Draw `model` at `width` columns and return the title row as text.
    fn top_row(model: &RenderModel, width: u16) -> String {
        use ratatui::Terminal;
        use ratatui::backend::TestBackend;

        let mut term = Terminal::new(TestBackend::new(width, 24)).unwrap();
        term.draw(|f| draw(f, model)).unwrap();
        let buf = term.backend().buffer();
        (0..width).map(|x| buf[(x, 0)].symbol()).collect()
    }

    // Regression: the status was painted over the whole title row, so a long
    // message (the global-scope notice is 87 columns) overwrote the centered
    // title. It now gets only the room beside the title and is ellipsized.
    #[test]
    fn long_status_never_overwrites_the_title() {
        let mut s = TuiState::new();
        s.set_clients(vec!["claude".to_string(), "codex".to_string()]);
        let mut model = frame(&s);
        model.status = "no grimoire.toml here, so this is your global setup · press g to set up a project".to_string();
        for width in [60, 80, 100, 130, 200] {
            let row = top_row(&model, width);
            assert!(row.contains(&model.title), "title lost at width {width}: {row:?}");
            assert!(
                row.contains("clients: claude, codex"),
                "clients lost at width {width}: {row:?}"
            );
            let title_end = row.find(&model.title).unwrap() + model.title.len();
            assert!(
                row[title_end..].trim().starts_with("no grimoire.toml"),
                "status must sit right of the title at width {width}: {row:?}"
            );
        }
        // Too long for the room beside the title at 80 columns: cut, not clipped mid-word.
        assert!(top_row(&model, 80).trim_end().ends_with('…'));
        // Room to spare at 200 columns: shown whole.
        assert!(top_row(&model, 200).contains("press g to set up a project"));
    }

    // Width is display columns, not chars: a wide-glyph status must still
    // leave the title intact.
    #[test]
    fn wide_glyph_status_is_measured_in_columns() {
        let mut s = TuiState::new();
        s.set_clients(vec!["claude".to_string()]);
        let mut model = frame(&s);
        model.status = "字".repeat(60);
        let row = top_row(&model, 80);
        assert!(row.contains(&model.title), "title lost: {row:?}");
    }

    #[test]
    fn ellipsize_measures_display_columns() {
        assert_eq!(ellipsize("abc", 5), "abc");
        assert_eq!(ellipsize("abcdef", 4), "abc…");
        assert_eq!(ellipsize("abcdef", 1), "…");
        assert_eq!(ellipsize("abcdef", 0), "");
        // Two-column glyphs: 3 fit in 7 columns with the ellipsis, not 6 chars.
        let out = ellipsize("字字字字字字", 7);
        assert_eq!(out, "字字字…");
    }

    // Regression: an over-long tree label was tail-fitted together with its
    // indent and arrow, so the row lost both and started with `…` in the
    // first column instead of under its parent.
    #[test]
    fn tree_labels_keep_indent_and_arrow_when_truncated() {
        let mut s = TuiState::new();
        s.view_mode = crate::tui::state::ViewMode::Flat;
        let long = "n".repeat(60);
        s.set_rows(vec![row(&format!("reg/{long}/{long}/leaf"), ArtifactState::Installed)]);
        s.set_default_registry(Some("reg".to_string()));
        s.toggle_view_mode();
        let m = frame(&s);
        let cells: Vec<&str> = m.rows.iter().map(|r| r.columns[0].as_str()).collect();
        assert!(cells.len() >= 2, "expected a group and a leaf: {cells:?}");
        for r in &m.rows {
            let cell = r.columns[0].as_str();
            assert_eq!(cell.chars().count(), W_REPO, "cell width: {cell:?}");
            if r.group.is_some() {
                assert!(
                    cell.starts_with("▾ …") || cell.starts_with("▸ …"),
                    "group lost its arrow: {cell:?}"
                );
            } else {
                assert!(cell.starts_with("  "), "leaf lost its indent: {cell:?}");
            }
        }
    }

    fn config_state(w: u16, h: u16, exists: bool, path: &str) -> TuiState {
        let rows =
            crate::command::config::collect_entries(true, &crate::config::declaration::ConfigOptions::default(), &[]);
        let mut s = named_rows(&["alpha"]);
        s.set_term_size((w, h));
        s.open_config(crate::tui::config_dialog::ConfigDialog::new(
            "global",
            path.to_string(),
            exists,
            rows,
            Vec::new(),
        ));
        s
    }

    #[test]
    fn config_dialog_title_names_scope_and_file() {
        let s = config_state(100, 30, true, "/home/u/.grimoire/grimoire.toml");
        let out = screen(&draw_sized(&s, 100, 30));
        assert!(
            out.contains("Config · global · /home/u/.grimoire/grimoire.toml"),
            "{out}"
        );
        let long = format!("/{}/grimoire.toml", "d".repeat(120));
        let out = screen(&draw_sized(&config_state(100, 30, true, &long), 100, 30));
        assert!(
            out.contains("…") && out.contains("/grimoire.toml "),
            "path cut from the left:\n{out}"
        );
        assert!(out.contains("Config · global · …"), "{out}");
    }

    #[test]
    fn config_dialog_marks_absent_file_not_created() {
        let s = config_state(100, 30, false, "/g/grimoire.toml");
        let out = screen(&draw_sized(&s, 100, 30));
        assert!(out.contains("/g/grimoire.toml · not created yet"), "{out}");
    }

    #[test]
    fn config_dialog_pads_rows_inside_border() {
        let s = config_state(100, 30, true, "/g/grimoire.toml");
        let buf = draw_sized(&s, 100, 30);
        let w = usize::from(buf.area.width);
        let rows: Vec<Vec<String>> = buf
            .content()
            .chunks(w)
            .map(|r| r.iter().map(|c| c.symbol().to_string()).collect())
            .collect();
        let top = rows
            .iter()
            .position(|r| r.concat().contains("Config ·"))
            .expect("title");
        let title_at = rows[top].concat().find("Config ·").unwrap();
        let left = (0..title_at).rev().find(|&x| rows[top][x] == "┌").expect("corner");
        let right = (title_at..w).find(|&x| rows[top][x] == "┐").expect("corner");
        let pad = usize::from(confirm::PAD);
        for row in &rows[top + 1..top + 10] {
            for x in (left + 1..left + 1 + pad).chain(right - pad..right) {
                assert_eq!(row[x], " ", "touches the border:\n{}", screen(&buf));
            }
        }
        assert!(rows[top + 1][left + 1..right].iter().all(|c| c == " "), "padding row");
    }

    #[test]
    fn config_dialog_shows_description_of_selected_row() {
        let s = config_state(100, 30, true, "/g/grimoire.toml");
        let model = frame(&s);
        let popup = model.list_popup.as_ref().expect("popup");
        assert!(!popup.notes.is_empty() && popup.notes.len() <= 3);
        let out = screen(&draw_sized(&s, 100, 30));
        assert!(out.contains(popup.notes[0].trim_end()), "{out}");
    }

    #[test]
    fn config_dialog_asks_to_enlarge_when_too_small() {
        let s = config_state(40, 20, true, "/g/grimoire.toml");
        let out = screen(&draw_sized(&s, 40, 20));
        assert!(out.contains("enlarge the terminal"), "{out}");
        assert!(!out.contains("options.clients"), "{out}");
    }

    #[test]
    fn config_dialog_fits_80x24() {
        let s = config_state(80, 24, true, "/g/grimoire.toml");
        let out = screen(&draw_sized(&s, 80, 24));
        assert!(out.contains("Config · global"), "{out}");
        assert!(
            out.contains("enter edit · space toggle · x reset · tab buttons · esc close"),
            "{out}"
        );
        assert!(out.contains("[ Reset all ]"), "{out}");
        assert!(out.contains("options."), "{out}");
    }

    fn registry_state(w: u16, h: u16) -> TuiState {
        use crate::config::declaration::{ConfigOptions, RegistryConfig};
        let registries = vec![
            RegistryConfig {
                alias: Some("acme".to_string()),
                oci: Some("ghcr.io/acme".to_string()),
                default: true,
                ..Default::default()
            },
            RegistryConfig {
                alias: Some("idx".to_string()),
                index: Some("https://index.example".to_string()),
                ..Default::default()
            },
        ];
        let rows = crate::command::config::collect_entries(true, &ConfigOptions::default(), &registries);
        let mut s = named_rows(&["alpha"]);
        s.set_term_size((w, h));
        s.open_config(crate::tui::config_dialog::ConfigDialog::new(
            "global",
            "/g/grimoire.toml".to_string(),
            true,
            rows,
            registries,
        ));
        s
    }

    fn press_config(s: &mut TuiState, keys: &[crate::tui::event::TuiInput]) {
        let size = s.term_size;
        for key in keys {
            s.config.as_mut().unwrap().handle(*key, size);
        }
    }

    /// The add form open, with the cursor `downs` rows into it.
    fn add_form_state(w: u16, h: u16, downs: usize) -> TuiState {
        use crate::tui::event::TuiInput;
        let mut s = registry_state(w, h);
        press_config(&mut s, &[TuiInput::End, TuiInput::Enter]);
        press_config(&mut s, &vec![TuiInput::Down; downs]);
        s
    }

    fn cell_rows(buf: &ratatui::buffer::Buffer) -> Vec<Vec<String>> {
        let w = usize::from(buf.area.width);
        buf.content()
            .chunks(w)
            .map(|r| r.iter().map(|c| c.symbol().to_string()).collect())
            .collect()
    }

    #[test]
    fn registry_form_buttons_centered() {
        let s = add_form_state(100, 30, 7);
        let buf = draw_sized(&s, 100, 30);
        let rows = cell_rows(&buf);
        let row = rows
            .iter()
            .find(|r| r.concat().contains("[ Save ]"))
            .unwrap_or_else(|| panic!("no buttons:\n{}", screen(&buf)));
        let top = rows.iter().find(|r| r.concat().contains("Config ·")).unwrap();
        let title_at = top.concat().find("Config ·").unwrap();
        let left = (0..title_at).rev().find(|&x| top[x] == "┌").expect("corner");
        let right = (title_at..top.len()).find(|&x| top[x] == "┐").expect("corner");
        let first = (left + 1..right).find(|&x| row[x] != " ").unwrap();
        let last = (left + 1..right).rev().find(|&x| row[x] != " ").unwrap();
        let (gap_l, gap_r) = (first - left - 1, right - last - 1);
        assert!(gap_l.abs_diff(gap_r) <= 2, "{gap_l} vs {gap_r}:\n{}", screen(&buf));
        assert!(gap_l >= usize::from(confirm::PAD), "touches the border");
    }

    /// The config popup's top and bottom border rows in the drawn cells.
    fn config_bounds(buf: &ratatui::buffer::Buffer) -> (usize, usize) {
        let rows = cell_rows(buf);
        let top = rows
            .iter()
            .position(|r| r.concat().contains("Config ·"))
            .unwrap_or_else(|| panic!("no popup:\n{}", screen(buf)));
        let title_at = rows[top].concat().find("Config ·").unwrap();
        let left = (0..title_at).rev().find(|&x| rows[top][x] == "┌").expect("corner");
        let bottom = (top + 1..rows.len())
            .find(|&y| rows[y][left] == "└")
            .unwrap_or_else(|| panic!("no bottom border:\n{}", screen(buf)));
        (top, bottom)
    }

    #[test]
    fn config_dialog_is_as_tall_as_its_content_on_a_large_terminal() {
        let s = config_state(160, 70, true, "/g/grimoire.toml");
        let model = frame(&s);
        let rows = model.list_popup.as_ref().expect("popup").rows.len();
        // list rows, 3 note lines, 3 message lines, one button row, borders and padding
        let needed = rows + 3 + 3 + 1 + 2 + 2 * usize::from(confirm::PAD_ROWS);
        let (top, bottom) = config_bounds(&draw_sized(&s, 160, 70));
        assert_eq!(bottom - top + 1, needed);
        assert!(bottom < 66, "well above the screen bottom: {bottom}");
    }

    #[test]
    fn config_dialog_height_is_stable_across_cursor_moves_and_messages() {
        use crate::tui::event::TuiInput;
        let mut s = config_state(100, 50, true, "/g/grimoire.toml");
        let before = config_bounds(&draw_sized(&s, 100, 50));
        for _ in 0..4 {
            press_config(&mut s, &[TuiInput::Down]);
            assert_eq!(config_bounds(&draw_sized(&s, 100, 50)), before);
        }
        // A message, and the plugin-only refusal's long wording, add no rows.
        press_config(&mut s, &[TuiInput::Char('A')]);
        assert!(dialog_has_message(&s));
        assert_eq!(config_bounds(&draw_sized(&s, 100, 50)), before);
        press_config(&mut s, &[TuiInput::End]);
        assert_eq!(
            config_bounds(&draw_sized(&s, 100, 50)),
            before,
            "the add row has no note"
        );
    }

    fn dialog_has_message(s: &TuiState) -> bool {
        s.config.as_ref().unwrap().view(s.term_size).message.is_some()
    }

    #[test]
    fn config_dialog_keeps_its_size_when_a_pick_list_opens() {
        use crate::tui::event::TuiInput;
        let mut s = config_state(100, 50, true, "/g/grimoire.toml");
        let before = config_bounds(&draw_sized(&s, 100, 50));
        let rows = frame(&s).list_popup.unwrap().rows;
        let target = rows
            .iter()
            .position(|r| r.label == "options.tui.theme")
            .expect("theme row");
        let downs = rows[..target].iter().filter(|r| !r.header).count();
        press_config(&mut s, &vec![TuiInput::Down; downs]);
        press_config(&mut s, &[TuiInput::Enter]);
        let open = frame(&s).list_popup.unwrap();
        assert!(
            open.rows[0].header && open.rows[0].label == "options.tui.theme",
            "pick list is open"
        );
        assert_eq!(config_bounds(&draw_sized(&s, 100, 50)), before);
        press_config(&mut s, &[TuiInput::Esc]);
        assert_eq!(config_bounds(&draw_sized(&s, 100, 50)), before);
        // The registry form is a view too.
        let mut s = registry_state(100, 50);
        let before = config_bounds(&draw_sized(&s, 100, 50));
        press_config(&mut s, &[TuiInput::End, TuiInput::Enter]);
        assert_eq!(config_bounds(&draw_sized(&s, 100, 50)), before);
    }

    #[test]
    fn config_dialog_buttons_are_centered() {
        let s = config_state(100, 40, true, "/g/grimoire.toml");
        let buf = draw_sized(&s, 100, 40);
        let rows = cell_rows(&buf);
        let row = rows
            .iter()
            .find(|r| r.concat().contains("[ Reset all ]"))
            .unwrap_or_else(|| panic!("no buttons:\n{}", screen(&buf)));
        let text = row.concat();
        assert!(text.contains("[ Reset ]") && text.contains("[ Close ]"), "{text}");
        let top = rows.iter().find(|r| r.concat().contains("Config ·")).unwrap();
        let title_at = top.concat().find("Config ·").unwrap();
        let left = (0..title_at).rev().find(|&x| top[x] == "┌").expect("corner");
        let right = (title_at..top.len()).find(|&x| top[x] == "┐").expect("corner");
        let first = (left + 1..right).find(|&x| row[x] != " ").unwrap();
        let last = (left + 1..right).rev().find(|&x| row[x] != " ").unwrap();
        let (gap_l, gap_r) = (first - left - 1, right - last - 1);
        assert!(gap_l.abs_diff(gap_r) <= 2, "{gap_l} vs {gap_r}:\n{}", screen(&buf));
        assert!(gap_l >= usize::from(confirm::PAD), "touches the border");
    }

    #[test]
    fn registry_form_pads_rows_inside_border() {
        let s = add_form_state(100, 30, 0);
        let buf = draw_sized(&s, 100, 30);
        let rows = cell_rows(&buf);
        let w = rows[0].len();
        let top = rows
            .iter()
            .position(|r| r.concat().contains("Config ·"))
            .expect("title");
        let title_at = rows[top].concat().find("Config ·").unwrap();
        let left = (0..title_at).rev().find(|&x| rows[top][x] == "┌").expect("corner");
        let right = (title_at..w).find(|&x| rows[top][x] == "┐").expect("corner");
        let pad = usize::from(confirm::PAD);
        for row in &rows[top + 1..top + 10] {
            for x in (left + 1..left + 1 + pad).chain(right - pad..right) {
                assert_eq!(row[x], " ", "touches the border:\n{}", screen(&buf));
            }
        }
        assert!(rows[top + 1][left + 1..right].iter().all(|c| c == " "), "padding row");
        assert!(screen(&buf).contains("New registry"), "{}", screen(&buf));
    }

    #[test]
    fn registries_section_fits_80x24() {
        use crate::tui::event::TuiInput;
        let mut s = registry_state(80, 24);
        press_config(&mut s, &[TuiInput::End]);
        let out = screen(&draw_sized(&s, 80, 24));
        assert!(out.contains("Registries"), "{out}");
        assert!(out.contains("idx"), "{out}");
        assert!(out.contains("+ add registry"), "{out}");
        assert!(out.contains("enter add · tab buttons · esc close"), "{out}");
    }

    #[test]
    fn pattern_list_shows_the_comma_note() {
        use crate::tui::event::TuiInput;
        let mut s = add_form_state(100, 30, 5);
        press_config(&mut s, &[TuiInput::Enter]);
        let out = screen(&draw_sized(&s, 100, 30));
        assert!(out.contains("a comma is glob alternation, not a separator"), "{out}");
        assert!(out.contains("+ add pattern"), "{out}");
        assert!(out.contains("enter add · x remove · esc back"), "{out}");
    }

    fn filter_popup_state() -> TuiState {
        let mut s = named_rows(&["alpha", "beta"]);
        s.open_filter_sort();
        s
    }

    #[test]
    fn filter_popup_pads_rows_inside_border() {
        let s = filter_popup_state();
        let buf = draw_sized(&s, 80, 24);
        let w = usize::from(buf.area.width);
        let rows: Vec<Vec<String>> = buf
            .content()
            .chunks(w)
            .map(|r| r.iter().map(|c| c.symbol().to_string()).collect())
            .collect();
        let (top, title_at) = rows
            .iter()
            .enumerate()
            .find_map(|(y, r)| r.concat().find("Filter & sort").map(|at| (y, at)))
            .unwrap_or_else(|| panic!("popup title is drawn:\n{}", screen(&buf)));
        let left = (0..title_at)
            .rev()
            .find(|&x| rows[top][x] == "┌")
            .expect("popup corner");
        let right = (title_at..w).find(|&x| rows[top][x] == "┐").expect("popup corner");
        assert!(
            rows[top][left + 1..right].concat().starts_with(" Filter & sort "),
            "title names the popup, not its body"
        );
        let bottom = (top + 1..rows.len())
            .find(|&y| rows[y][left] == "└")
            .expect("popup bottom");
        let pad = usize::from(confirm::PAD);
        assert!(
            rows[top + 1][left + 1..right].iter().all(|c| c == " "),
            "the row under the top border is padding:\n{}",
            screen(&buf)
        );
        for (y, row) in rows.iter().enumerate().take(bottom).skip(top + 1) {
            for x in (left + 1..left + 1 + pad).chain(right - pad..right) {
                assert_eq!(row[x], " ", "row {y} touches the border:\n{}", screen(&buf));
            }
        }
        assert!(
            rows[top + 2..bottom]
                .iter()
                .any(|r| r[left + 1 + pad..right - pad].concat().contains("skill")),
            "rows are drawn:\n{}",
            screen(&buf)
        );
    }

    #[test]
    fn filter_popup_leaves_catalog_title_visible() {
        let mut s = filter_popup_state();
        s.close_filter_sort();
        s.set_kind_filter(vec![ArtifactKind::Skill, ArtifactKind::Rule]);
        s.open_filter_sort();
        let text = screen(&draw_sized(&s, 80, 24));
        assert!(text.contains("Filter & sort"), "{text}");
        assert!(text.contains("kind: skill, rule"), "{text}");
    }

    #[test]
    fn filter_popup_marks_selected_kinds_and_sort() {
        let mut s = filter_popup_state();
        s.set_kind_filter(vec![ArtifactKind::Rule]);
        s.set_sort_mode(Some(SortMode::Rating));
        let text = screen(&draw_sized(&s, 80, 30));
        for want in [
            "[x] rule",
            "[ ] skill",
            "(•) rating",
            "( ) name",
            "order: desc",
            "[ ] hide deprecated",
        ] {
            assert!(text.contains(want), "missing {want:?}:\n{text}");
        }
    }

    #[test]
    fn filter_popup_scrolls_to_cursor_on_short_terminal() {
        let mut s = filter_popup_state();
        s.move_filter_cursor(i64::MAX);
        let text = screen(&draw_sized(&s, 80, 12));
        assert!(text.contains("hide deprecated"), "{text}");
    }

    #[test]
    fn help_mode_sets_show_help() {
        let mut s = TuiState::new();
        s.view_mode = crate::tui::state::ViewMode::Flat;
        s.set_rows(vec![row("r/a", ArtifactState::Installed)]);
        assert!(!frame(&s).show_help);
        s.enter_help();
        assert!(frame(&s).show_help);
    }

    // The `?` help overlay is sized to its content: every body line plus the
    // border shows once the terminal has the rows , and a shorter terminal scrolls (`help_body_lines` clamps it).
    #[test]
    fn help_overlay_is_content_sized_and_never_taller_than_the_terminal() {
        let lines = help_lines(&Invocation::WALKED).len();
        assert_eq!(help_overlay_height(lines, 40), lines as u16 + 2, "fits whole");
        assert_eq!(help_overlay_height(lines, 24), 24, "clamps and scrolls");
    }

    #[test]
    fn help_fits_80x24_without_scrolling() {
        let mut s = TuiState::new();
        s.set_rows(vec![row("r/a", ArtifactState::Installed)]);
        s.enter_help();
        let text = screen(&draw_sized(&s, 80, 24));
        assert!(
            text.contains("Keybindings") && text.contains("integrity-missing") && text.contains("stale"),
            "the last legend row is on screen at scroll 0:\n{text}"
        );
        s.set_term_size((80, 24));
        s.scroll_help(100);
        assert_eq!(s.help_scroll, 0, "nothing left to scroll at 24 rows");
    }

    #[test]
    fn help_scrolls_on_a_shorter_terminal() {
        let mut s = TuiState::new();
        s.enter_help();
        s.set_term_size((80, 20));
        s.scroll_help(100);
        assert_eq!(s.help_scroll, 4, "22 body lines in an 18-row viewport");
    }

    /// Every key `handle_browse` binds, one per row of the key column.
    const BROWSE_KEYS: [&str; 34] = [
        "↑", "↓", "home", "end", "pgup", "pgdn", "j", "k", "enter", "tab", "→", "←", "z", "/", "space", "a", "c", "q",
        "esc", "?", "i", "u", "d", "v", "o", "g", "t", "s", "S", "f", "F", "h", "r", "C",
    ];

    /// The keys one help row names: `↑ / ↓` and `pgup/pgdn` carry two.
    fn help_row_keys(key: &str) -> Vec<String> {
        let key = key.replace("(shift) ", "");
        if key == "/" {
            return vec![key];
        }
        key.split('/').map(|k| k.trim().to_string()).collect()
    }

    #[test]
    fn help_lists_every_browse_key() {
        let named: Vec<String> = help_entries().iter().flat_map(|(k, _)| help_row_keys(k)).collect();
        for key in BROWSE_KEYS {
            assert!(
                named.iter().any(|k| k == key),
                "{key} has no key-column entry: {named:?}"
            );
        }
        for (key, desc) in help_entries() {
            assert!(!desc.is_empty(), "{key} has no description");
        }
        let mut s = named_rows(&["alpha"]);
        s.enter_help();
        let text = screen(&draw_sized(&s, 80, 24));
        for (key, desc) in help_entries() {
            assert!(
                text.contains(key) && text.contains(desc),
                "{key} {desc} not drawn at 80x24:\n{text}"
            );
        }
    }

    #[test]
    fn help_draws_two_key_columns_at_80_columns() {
        let lines = help_lines_for(&Invocation::WALKED, help_inner_width(80));
        assert_eq!(lines.len(), usize::from(crate::tui::state::HELP_BODY_LINES));
        let keys = lines[1]
            .spans
            .iter()
            .filter(|sp| sp.style == theme::current().accent)
            .count();
        assert_eq!(keys, 2, "two key/description pairs on the first key row");
        let mut s = named_rows(&["alpha"]);
        s.enter_help();
        for (w, h) in [(80, 24), (200, 60)] {
            let rows = cell_rows(&draw_sized(&s, w, h));
            let overlay: Vec<String> = rows.iter().map(|r| r.concat()).collect();
            let first = overlay
                .iter()
                .position(|r| r.contains("move selection"))
                .expect("first key row");
            assert!(
                overlay[first].contains("first / last row"),
                "second column shares the row: {}",
                overlay[first]
            );
        }
    }

    #[test]
    fn help_falls_back_to_one_column_when_narrow() {
        let entries = help_entries().len();
        let lines = help_lines_for(&Invocation::WALKED, 40);
        assert_eq!(lines.len(), 1 + entries + 1 + 11);
        assert!(
            lines[1..=entries].iter().all(|l| l.spans.len() == 2),
            "one pair per row"
        );
        assert_eq!(usize::from(help_body_lines(60)), lines.len());
        assert_eq!(help_body_lines(80), crate::tui::state::HELP_BODY_LINES);
        let mut s = named_rows(&["alpha"]);
        s.enter_help();
        for (w, h) in [(60, 24), (45, 12), (20, 6)] {
            draw_sized(&s, w, h);
        }
        s.set_term_size((60, 24));
        s.scroll_help(100);
        assert_eq!(
            usize::from(s.help_scroll),
            lines.len() - 22,
            "scrolls to the one-column bottom"
        );
    }

    // The overlay must never grow past a short terminal (it clamps and scrolls;
    // the box stays on-screen).
    #[test]
    fn help_overlay_height_clamps_to_short_terminal() {
        assert_eq!(help_overlay_height(18, 8), 8, "clamp to a short terminal height");
        assert_eq!(help_overlay_height(18, 1), 1, "never collapse below one row");
    }

    // The overlay must document the keys that were previously missing or newly
    // added — j/k detail scroll and the tree expand/collapse + view toggle.
    #[test]
    fn the_tab_strip_names_every_tab_and_blends_into_the_border() {
        use crate::tui::detail::DetailTab;
        let tabs = [
            (DetailTab::Overview, true),
            (DetailTab::Readme, false),
            (DetailTab::Changelog, false),
        ];
        let line = tab_strip_line(&tabs, DetailTab::Overview);
        let text: String = line.spans.iter().map(|s| s.content.to_string()).collect();
        for label in ["Overview", "Readme", "Changelog"] {
            assert!(text.contains(label), "{label} missing from {text:?}");
        }
        // Rule glyphs join the labels to the block's own frame, so the strip
        // reads as the border rather than as a row of content.
        assert!(
            text.starts_with('\u{2500}'),
            "the strip must sit flush against the corner: {text:?}"
        );
        assert!(
            text.contains("\u{2500}\u{2500}"),
            "labels are separated by the border rule: {text:?}"
        );
    }

    #[test]
    fn the_strips_rule_glyphs_take_the_border_colour_not_the_accent() {
        use crate::tui::detail::DetailTab;
        // A rule glyph is frame, not text. Painting one in the title's accent
        // put a stray cyan dash in front of the label.
        let accent_is_frame = |line: Line<'_>| {
            line.spans
                .iter()
                .any(|s| s.content.chars().all(|c| c == '\u{2500}') && s.style == theme::current().accent)
        };
        assert!(!accent_is_frame(tab_strip_line(&[], DetailTab::Overview)));
        assert!(!accent_is_frame(tab_strip_line(
            &[(DetailTab::Overview, true), (DetailTab::Readme, false)],
            DetailTab::Overview
        )));
    }

    #[test]
    fn a_row_without_tabs_keeps_the_plain_detail_title() {
        // Tree groups and virtual bundle members have no repository companion,
        // so the block falls back to naming itself.
        let line = tab_strip_line(&[], crate::tui::detail::DetailTab::Overview);
        let text: String = line.spans.iter().map(|s| s.content.to_string()).collect();
        assert!(text.contains("Detail"));
        assert!(tab_hint_line(&[]).spans.is_empty(), "no strip ⇒ no key hint");
    }

    #[test]
    fn the_key_hint_names_both_directions() {
        use crate::tui::detail::DetailTab;
        let text: String = tab_hint_line(&[(DetailTab::Overview, true)])
            .spans
            .iter()
            .map(|s| s.content.to_string())
            .collect();
        assert!(
            text.contains("shift"),
            "the hint must name the backward key too: {text:?}"
        );
        assert!(text.contains("tab"));
    }

    #[test]
    fn help_overlay_documents_detail_scroll_and_tree_keys() {
        // Asserts the binding is DOCUMENTED, not that it occupies a row of its
        // own: entries merge as the list is condensed to keep the overlay
        // inside a standard terminal, and an exact key-column match would fail
        // on a purely cosmetic merge while a genuinely dropped binding slipped
        // through elsewhere.
        let text: String = help_entries().iter().map(|(k, d)| format!("{k}\t{d}\n")).collect();
        for (needle, what) in [
            ("home / end", "first/last row jump"),
            ("j / k", "detail-scroll j/k"),
            ("pgup/pgdn", "detail-scroll by page"),
            ("(shift) tab", "detail panel switch"),
            ("→ / ←", "tree expand/collapse"),
            ("z", "tree fold"),
            ("t", "view toggle"),
            ("g", "scope toggle"),
            ("/", "search"),
            ("h", "deprecated toggle"),
            ("r", "catalog refresh"),
            ("q", "quit"),
            ("filter popup", "F filter popup"),
        ] {
            assert!(text.contains(needle), "{what} must be documented; overlay text: {text}");
        }
    }

    /// The settings legend names the command as the TUI was invoked: a bare
    /// `grim` reads whatever project the shell stands in, not this scope.
    #[test]
    fn the_settings_legend_names_the_runs_grim() {
        let config = Invocation::config(std::path::Path::new("/srv/team/grimoire.toml"));
        for (grim, spelled) in [
            (&config, "grim --config /srv/team/grimoire.toml"),
            (&Invocation::GLOBAL, "grim --global"),
        ] {
            let text: String = help_lines(grim)
                .iter()
                .flat_map(|line| line.spans.iter().map(|span| span.content.to_string()))
                .collect();
            assert!(text.contains(&format!("`{spelled} status` says why")), "{text}");
            assert!(text.contains(&format!("`{spelled} lock` updates it")), "{text}");
        }
    }

    /// Every drawn row of `buffer`, its box borders and padding dropped and
    /// wrapped runs joined by one space, so a wrapped sentence reads whole.
    fn drawn_text(buffer: &ratatui::buffer::Buffer) -> String {
        let cols = buffer.area.width as usize;
        let rows: Vec<String> = buffer
            .content()
            .chunks(cols)
            .map(|row| row.iter().map(|cell| cell.symbol()).collect::<String>())
            .map(|row| row.trim_matches(|c: char| c == '│' || c.is_whitespace()).to_string())
            .collect();
        rows.join(" ").split_whitespace().collect::<Vec<_>>().join(" ")
    }

    /// At 80 columns the detail pane wraps the longer hint a `--config` run
    /// prints and still shows it whole.
    #[test]
    fn draw_wraps_the_settings_hint_of_a_config_run_at_80_columns() {
        use ratatui::Terminal;
        use ratatui::backend::TestBackend;

        let mut s = TuiState::new();
        s.view_mode = crate::tui::state::ViewMode::Flat;
        s.set_rows(vec![row("r/team", ArtifactState::NotArmed)]);
        s.set_invocation(&Invocation::config(std::path::Path::new("/srv/team/grimoire.toml")));
        let mut term = Terminal::new(TestBackend::new(80, 48)).unwrap();

        term.draw(|f| draw(f, &frame(&s))).unwrap();

        let text = drawn_text(term.backend().buffer());
        assert!(
            text.contains("`grim --config /srv/team/grimoire.toml status` names the cause"),
            "{text}"
        );
    }

    /// The help overlay names the run's `grim` where it has the room, and at
    /// 80 columns the longer spelling changes nothing on screen: the overlay
    /// clips each row at its border, before the legend's command.
    #[test]
    fn draw_help_names_the_runs_grim_and_keeps_its_80_column_frame() {
        use ratatui::Terminal;
        use ratatui::backend::TestBackend;

        let drawn = |grim: &Invocation, width: u16, height: u16| {
            let mut s = TuiState::new();
            s.view_mode = crate::tui::state::ViewMode::Flat;
            s.set_rows(vec![row("r/team", ArtifactState::NotArmed)]);
            s.set_invocation(grim);
            s.enter_help();
            let mut term = Terminal::new(TestBackend::new(width, height)).unwrap();
            term.draw(|f| draw(f, &frame(&s))).unwrap();
            term.backend().buffer().clone()
        };

        let wide = drawn_text(&drawn(&Invocation::GLOBAL, 200, 40));
        assert!(wide.contains("`grim --global status` says why"), "{wide}");
        assert!(wide.contains("`grim --global lock` updates it"), "{wide}");
        assert_eq!(
            drawn(&Invocation::GLOBAL, 80, 24),
            drawn(&Invocation::WALKED, 80, 24),
            "the 80-column help frame must not change with the spelling"
        );
    }

    /// Every status a row can actually display must appear in the `?` legend.
    /// A user meeting an unexplained glyph is exactly the failure the legend
    /// exists to prevent — and `Pending` is the one that prompted it.
    #[test]
    fn the_legend_explains_every_status_a_row_can_show() {
        let explained: Vec<ArtifactState> = legend_entries()
            .into_iter()
            .map(|(s, _)| s)
            .chain(settings_legend_entries(&Invocation::WALKED).map(|(s, _)| s))
            .collect();
        for state in [
            ArtifactState::Installed,
            ArtifactState::NotInstalled,
            ArtifactState::Outdated,
            ArtifactState::Modified,
            ArtifactState::Pending,
            ArtifactState::ViaBundle,
            ArtifactState::ViaDependency,
            ArtifactState::IntegrityMissing,
            ArtifactState::Gated,
            ArtifactState::NotArmed,
            ArtifactState::Stale,
        ] {
            assert!(explained.contains(&state), "{state} has no legend entry");
        }
    }

    /// The status-bar legend and the `?` overlay legend must explain the same
    /// set, bar the settings states the overlay alone carries — they are two
    /// views of one list, and the status-bar one had already drifted (no
    /// `pending`) before it was derived.
    #[test]
    fn the_status_bar_legend_explains_every_status_too() {
        let line = legend_line("");
        let text: String = line.spans.iter().map(|s| s.content.to_string()).collect();
        for (state, _) in legend_entries() {
            let (glyph, label, _) = status_view(state);
            assert!(
                text.contains(glyph) && text.contains(label),
                "status-bar legend must explain {state} ({glyph} {label}); got: {text}"
            );
        }
        assert!(text.contains("† deprecated"), "the deprecation marker stays explained");
    }

    /// The legend must render the SAME glyph and label the row renders.
    /// Restating them by hand is how a legend silently starts lying.
    #[test]
    fn the_legend_uses_the_rendered_glyph_and_label() {
        let body = help_lines(&Invocation::WALKED);
        let text: String = body
            .iter()
            .flat_map(|l| l.spans.iter().map(|sp| sp.content.to_string()))
            .collect();
        for (state, _) in legend_entries() {
            let (glyph, label, _) = status_view(state);
            assert!(
                text.contains(glyph) && text.contains(label),
                "legend must show {state}'s own glyph {glyph:?} and label {label:?}"
            );
        }
    }

    // Every key and every legend label ends at least two cells before its
    // description starts — the widest of each column used to butt straight
    // into its text.
    #[test]
    fn help_columns_keep_a_gutter_before_every_description() {
        let plain = |line: &Line<'_>| -> Vec<String> { line.spans.iter().map(|s| s.content.to_string()).collect() };
        for inner in [usize::MAX, 40] {
            let rows: Vec<Vec<String>> = help_lines_for(&Invocation::WALKED, inner)
                .iter()
                .map(plain)
                .filter(|s| s.len() >= 2)
                .collect();
            assert!(rows.len() >= help_entries().len().div_ceil(2) + legend_entries().len());
            for row in &rows {
                for key in row.iter().step_by(2) {
                    assert!(
                        key.ends_with("  "),
                        "a key column must end in a two-cell gutter: {row:?}"
                    );
                }
            }
            // Every first column within one section is the same width, so the
            // descriptions line up.
            let widths: std::collections::BTreeSet<usize> = rows.iter().map(|s| s[0].width()).collect();
            assert_eq!(widths.len(), 2, "one width per section (keys, legend): {widths:?}");
        }
    }

    // The scroll-clamp source of truth (`state::HELP_BODY_LINES`) must match the
    // overlay's actual body line count, or help scroll mis-clamps.
    #[test]
    fn help_body_line_count_matches_state() {
        assert_eq!(
            help_lines(&Invocation::WALKED).len() as u16,
            crate::tui::state::HELP_BODY_LINES,
            "HELP_BODY_LINES must equal the overlay's body line count"
        );
    }

    #[test]
    fn frame_marks_offline_and_loading() {
        let mut s = TuiState::new();
        s.view_mode = crate::tui::state::ViewMode::Flat;
        s.set_offline(true);
        assert!(s.loading);
        let m = frame(&s);
        assert_eq!(m.title, "Grimoire [offline]");
        assert_eq!(m.status, "loading catalog…");
        assert!(m.rows.is_empty());
        assert_eq!(m.detail, vec![DetailLine::Text("no selection".to_string())]);
    }

    #[test]
    fn frame_search_mode_shows_cursor_and_focus() {
        let mut s = TuiState::new();
        s.view_mode = crate::tui::state::ViewMode::Flat;
        s.set_rows(vec![row("r/alpha", ArtifactState::Installed)]);
        s.enter_search();
        s.apply_query("al");
        let m = frame(&s);
        assert_eq!(m.search, "al_");
        assert!(!m.search_placeholder);
        s.back();
        assert_eq!(
            m.search, "al_",
            "the search box keeps the query while the pane stays live"
        );
    }

    #[test]
    fn frame_projects_scope_label_and_persistent_hint() {
        let mut s = TuiState::new();
        s.view_mode = crate::tui::state::ViewMode::Flat;
        s.set_rows(vec![row("r/a", ArtifactState::Installed)]);
        s.set_scope_label("project");
        let m = frame(&s);
        assert_eq!(m.scope, "project");
        // The key summary is always present even with an empty status.
        assert!(m.status.is_empty());
        assert!(m.hint.contains("g scope"));
    }

    #[test]
    fn fit_hint_degrades_to_minimum() {
        let m = frame(&{
            let mut s = TuiState::new();
            s.view_mode = crate::tui::state::ViewMode::Flat;
            s.set_rows(vec![row("r/a", ArtifactState::Installed)]);
            s
        });
        let t = &m.hint_tiers;
        assert!(t.len() >= 2);
        assert_eq!(t.last().unwrap(), "? help");
        // `o open` lives only in the widest tier, so it is the first thing
        // dropped when the terminal narrows. (Conventional keys — arrows,
        // `/`, pgup/pgdn — are not advertised here at all; they live in `?`.)
        assert!(t[0].contains("o open"));
        assert!(!t[1].contains("o open"));
        // Wide terminal ⇒ the full (widest) tier.
        assert_eq!(fit_hint(t, 200), t[0]);
        // Zero width ⇒ still the minimum, never empty.
        assert_eq!(fit_hint(t, 0), "? help");
        // A mid width picks a middle tier (narrower than full, fits).
        let mid = fit_hint(t, 40);
        assert!(mid.chars().count() < 40);
        assert!(mid.contains("? help"));
    }

    #[test]
    fn frame_projects_picker_and_pinned_tag() {
        let mut s = TuiState::new();
        s.view_mode = crate::tui::state::ViewMode::Flat;
        s.set_rows(vec![row("r/alpha", ArtifactState::Installed)]);
        // No picker when not in version-pick mode.
        assert!(frame(&s).picker.is_none());
        s.open_version_pick();
        s.set_picker_tags(vec!["latest".to_string(), "2.1.0".to_string()]);
        let m = frame(&s);
        let p = m.picker.expect("picker projected in version-pick mode");
        assert!(p.title.contains("r/alpha"));
        assert!(!p.loading);
        assert_eq!(p.tags, vec!["latest".to_string(), "2.1.0".to_string()]);
        // Pin the second tag; the Tag column shows it with a `*` marker.
        s.picker_move(1);
        s.confirm_version();
        let m2 = frame(&s);
        assert_eq!(m2.rows[0].columns[2], fit("*2.1.0", W_TAG));
        assert!(detail_text(&m2).contains("Pinned: 2.1.0"));
    }

    /// A7 / W3. `draw_confirm_force` is untestable without a terminal, so the
    /// projection is the whole testable surface of the Overwrite modal: it must
    /// name the row, carry grim's refusal text VERBATIM (the user decides on
    /// it), and start with Cancel selected — a preselected destructive button
    /// is a click-through trap.
    #[test]
    fn frame_projects_the_overwrite_confirm_with_cancel_preselected() {
        let mut s = TuiState::new();
        s.view_mode = crate::tui::state::ViewMode::Flat;
        s.set_rows(vec![row("r/alpha", ArtifactState::Installed)]);
        // No confirm overlay until one is opened.
        assert!(frame(&s).confirm.is_none());

        let detail = "installed artifact was modified locally: recorded sha256:aaa, found sha256:bbb";
        s.open_confirm_force(
            0,
            BatchOp::Install,
            "r/alpha",
            detail,
            crate::tui::state::PinChanges::default(),
            std::collections::BTreeSet::new(),
        );
        let c = frame(&s).confirm.expect("confirm projected once opened");
        assert_eq!(c.title, "Overwrite r/alpha?");
        assert_eq!(c.detail, detail, "grim's refusal text is shown verbatim");
        assert!(!c.action_selected, "Cancel is preselected");

        // Moving the selection flips the highlight onto Overwrite.
        s.confirm_force_move(1);
        assert!(frame(&s).confirm.unwrap().action_selected);

        // A refused delete's retry deletes: its button says so.
        let detail = "1 settings value(s) were set or changed outside grim";
        s.open_confirm_force(
            0,
            BatchOp::Uninstall,
            "r/pack",
            detail,
            crate::tui::state::PinChanges::default(),
            std::collections::BTreeSet::new(),
        );
        let c = frame(&s).confirm.expect("confirm projected once opened");
        assert_eq!((c.title.as_str(), c.action), ("Uninstall r/pack?", "Uninstall"));
        assert!(c.message.starts_with("Uninstalling discards"), "{}", c.message);
        assert!(!c.action_selected, "Cancel is preselected");
    }

    #[test]
    fn frame_projects_the_batch_confirm_with_names_and_a_count() {
        let mut s = TuiState::new();
        s.view_mode = crate::tui::state::ViewMode::Flat;
        let names = ["a1", "a2", "a3", "a4", "a5", "a6", "a7"];
        s.set_rows(
            names
                .iter()
                .map(|n| row(&format!("r/{n}"), ArtifactState::Installed))
                .collect(),
        );
        open_marked(&mut s, BatchOp::Uninstall, (0..names.len()).collect(), names.len());
        let c = frame(&s).confirm.expect("batch confirm projected once opened");
        assert_eq!(c.title, "Confirm");
        assert_eq!(c.action, "Uninstall");
        assert!(c.detail.starts_with("a1, a2"), "names shown: {}", c.detail);
        assert!(c.detail.ends_with("and 2 more"), "overflow counted: {}", c.detail);
        assert!(!c.action_selected, "Cancel is preselected");
        s.confirm_batch_move();
        assert!(frame(&s).confirm.unwrap().action_selected);
    }

    /// Mark every row, then open the batch prompt as the marked set.
    fn open_marked(s: &mut TuiState, op: BatchOp, rows: Vec<usize>, candidates: usize) {
        s.marked = (0..s.rows.len()).collect();
        s.open_confirm_batch(op, rows, candidates, BatchSource::Marked);
    }

    fn named_rows(names: &[&str]) -> TuiState {
        let mut s = TuiState::new();
        s.view_mode = crate::tui::state::ViewMode::Flat;
        s.set_rows(
            names
                .iter()
                .map(|n| row(&format!("r/{n}"), ArtifactState::Installed))
                .collect(),
        );
        s
    }

    #[test]
    fn batch_confirm_lists_exactly_five_names_before_counting_the_rest() {
        let five = ["a1", "a2", "a3", "a4", "a5"];
        let mut s = named_rows(&five);
        open_marked(&mut s, BatchOp::Uninstall, (0..5).collect(), 5);
        let c = frame(&s).confirm.unwrap();
        assert_eq!(c.detail, "a1, a2, a3, a4, a5", "five names fit with no overflow clause");

        let six = ["a1", "a2", "a3", "a4", "a5", "a6"];
        let mut s = named_rows(&six);
        open_marked(&mut s, BatchOp::Uninstall, (0..6).collect(), 6);
        assert_eq!(frame(&s).confirm.unwrap().detail, "a1, a2, a3, a4, a5, and 1 more");
    }

    // A registry-sourced name reaches the prompt: it must be stripped of
    // terminal controls and kept short enough not to crowd out the buttons.
    #[test]
    fn batch_confirm_names_are_sanitized_and_truncated() {
        let long = "x".repeat(80);
        let mut s = named_rows(&["evil\u{1b}[31mred", &long]);
        open_marked(&mut s, BatchOp::Uninstall, vec![0, 1], 2);
        let d = frame(&s).confirm.unwrap().detail;
        assert!(!d.contains('\u{1b}'), "escape stripped: {d:?}");
        assert!(d.contains('…'), "a long name is truncated: {d:?}");
        assert!(d.chars().count() < 80, "{d:?}");
    }

    #[test]
    fn batch_confirm_message_names_the_marked_set() {
        let mut s = named_rows(&["a1", "a2", "a3"]);
        s.toggle_mark_all_filtered();
        open_marked(&mut s, BatchOp::Install, vec![0, 1, 2], 3);
        assert_eq!(frame(&s).confirm.unwrap().message, "Install all 3 marked artifacts:");
    }

    #[test]
    fn batch_confirm_message_says_how_many_the_filter_skipped() {
        let mut s = named_rows(&["a1", "a2", "a3", "a4"]);
        s.toggle_mark_all_filtered();
        open_marked(&mut s, BatchOp::Install, vec![1, 2], 4);
        assert_eq!(
            frame(&s).confirm.unwrap().message,
            "Install 2 of 4 marked artifacts (2 already installed):"
        );
        open_marked(&mut s, BatchOp::Uninstall, vec![1, 2], 3);
        assert_eq!(
            frame(&s).confirm.unwrap().message,
            "Uninstall 2 of 3 marked artifacts (1 not installed):"
        );
    }

    #[test]
    fn batch_confirm_message_names_the_group() {
        let mut s = named_rows(&["a1", "a2", "a3"]);
        s.toggle_view_mode(); // → Tree; row 0 is the registry group
        s.selected = 0;
        let src = s.action_scope().0.expect("a group selection has a source");
        s.open_confirm_batch(BatchOp::Uninstall, vec![0, 1, 2], 3, src.clone());
        assert_eq!(frame(&s).confirm.unwrap().message, "Uninstall every artifact in r:");
        s.open_confirm_batch(BatchOp::Update, vec![0, 1], 3, src);
        assert_eq!(
            frame(&s).confirm.unwrap().message,
            "Update 2 of 3 artifacts in r (1 not installed):"
        );
    }

    // A nested group's key carries its registry root's tagged key as a
    // prefix; reading it whole as a root key named the group
    // `acme (ghcr.io/acme/ghcr.io/acme/tools)`. The prompt uses the name the
    // selected tree row shows.
    #[test]
    fn batch_confirm_names_a_nested_group_by_its_path() {
        let source = RowSource::Alias {
            alias: "acme".to_string(),
            locator: "ghcr.io/acme".to_string(),
        };
        let mut s = TuiState::new();
        s.view_mode = crate::tui::state::ViewMode::Flat;
        s.set_rows(
            ["a1", "a2"]
                .iter()
                .map(|n| {
                    let mut r = row(&format!("ghcr.io/acme/tools/{n}"), ArtifactState::Installed);
                    r.registry = "ghcr.io".to_string();
                    r.repository = format!("acme/tools/{n}");
                    r.source = source.clone();
                    r
                })
                .collect(),
        );
        s.toggle_view_mode(); // → Tree
        let flat = s.flattened();
        s.selected = flat
            .iter()
            .position(|dr| matches!(dr, crate::tui::tree::DisplayRow::Group { depth, .. } if *depth > 0))
            .unwrap_or_else(|| panic!("a nested group: {flat:?}"));
        let (src, rows) = s.action_scope();
        s.open_confirm_batch(BatchOp::Uninstall, rows, 2, src.expect("a group has a source"));
        assert_eq!(
            frame(&s).confirm.unwrap().message,
            "Uninstall every artifact in ghcr.io/acme/tools:"
        );
    }

    /// Draw `s` on an 80×24 test terminal and return the buffer.
    fn draw_80x24(s: &TuiState) -> ratatui::buffer::Buffer {
        draw_sized(s, 80, 24)
    }

    /// The row holding both buttons, and the background of the chosen one.
    fn button_row(buf: &ratatui::buffer::Buffer, action: &str) -> (String, ratatui::style::Modifier) {
        let cols = buf.area.width as usize;
        let rows: Vec<&[ratatui::buffer::Cell]> = buf.content().chunks(cols).collect();
        let line = rows
            .iter()
            .map(|r| r.iter().map(|c| c.symbol()).collect::<String>())
            .find(|l| l.contains("[ Cancel ]") && l.contains(&format!("[ {action} ]")))
            .unwrap_or_else(|| panic!("the button row must be on screen:\n{}", screen(buf)));
        let row = rows
            .iter()
            .find(|r| r.iter().map(|c| c.symbol()).collect::<String>() == line)
            .unwrap();
        let chosen = row
            .iter()
            .find(|c| c.symbol() == "▸")
            .map(|c| c.modifier)
            .unwrap_or_default();
        (line, chosen)
    }

    /// Whether a cell's modifiers carry the theme's chosen-button look.
    fn is_chosen_button(modifier: ratatui::style::Modifier) -> bool {
        modifier.contains(theme::current().button_selected.add_modifier)
    }

    fn screen(buf: &ratatui::buffer::Buffer) -> String {
        buf.content()
            .chunks(buf.area.width as usize)
            .map(|r| r.iter().map(|c| c.symbol()).collect::<String>())
            .collect::<Vec<_>>()
            .join("\n")
    }

    // The regression: five long names wrapped inside the fixed-height popup
    // and pushed the button row out of it, so arrow + Enter confirmed a
    // choice the user could not see.
    #[test]
    fn batch_confirm_buttons_stay_visible_at_80x24_with_long_names() {
        let names: Vec<String> = (1..=6)
            .map(|i| format!("n{i}-very-long-artifact-name-{}", "z".repeat(40)))
            .collect();
        let refs: Vec<&str> = names.iter().map(String::as_str).collect();
        let mut s = named_rows(&refs);
        s.set_term_size((80, 24));
        s.toggle_mark_all_filtered();
        open_marked(&mut s, BatchOp::Uninstall, (0..6).collect(), 6);

        // Every listed name and the overflow count are on screen — the
        // popup grows for them rather than clipping the tail silently.
        let buf = draw_80x24(&s);
        let shown = screen(&buf);
        for needle in ["n1-very-long", "n5-very-long", "and 1 more"] {
            assert!(shown.contains(needle), "{needle:?} must be visible:\n{shown}");
        }
        let (line, chosen) = button_row(&buf, "Uninstall");
        assert!(line.contains("▸ [ Cancel ]"), "Cancel is the chosen button: {line:?}");
        assert!(
            is_chosen_button(chosen),
            "the chosen button takes the theme's button_selected style"
        );

        s.confirm_batch_move();
        let (line, chosen) = button_row(&draw_80x24(&s), "Uninstall");
        assert!(line.contains("▸ [ Uninstall ]"), "{line:?}");
        assert!(is_chosen_button(chosen));
    }

    /// A project-init popup whose text is taller than the screen scrolls to its
    /// last row; its text was clipped with no way to read the rest.
    #[test]
    fn a_popup_taller_than_the_screen_scrolls_to_its_last_row() {
        let mut s = named_rows(&["alpha"]);
        s.set_term_size((60, 12));
        s.open_confirm_init("/home/someone/projects/example/grimoire.toml");
        let layout = |s: &TuiState| plain_popup_view(s).unwrap().layout((60, 12));
        let last = layout(&s).rows.last().unwrap().text.trim().to_string();
        let first = screen(&draw_sized(&s, 60, 12));
        assert!(!first.contains(&last), "the fixture overflows the popup:\n{first}");

        let mut seen = first;
        for _ in 0..layout(&s).rows.len() {
            s.scroll_popup(s.popup_page());
            seen.push_str(&screen(&draw_sized(&s, 60, 12)));
        }

        assert!(seen.contains(&last), "{last:?} was never drawn:\n{seen}");
        assert!(seen.contains("↑↓ scroll · enter confirm"), "{seen}");
    }

    /// The settings panel is a list of changes, long on a big edit: it scrolls
    /// rather than clipping the tail.
    #[test]
    fn the_settings_panel_scrolls_to_its_last_line() {
        let mut s = named_rows(&["alpha"]);
        s.set_term_size((60, 12));
        let detail = (0..30)
            .map(|i| format!("setting{i} changed"))
            .collect::<Vec<_>>()
            .join("\n");
        s.open_settings_result("30 values changed:", &detail);
        assert!(!screen(&draw_sized(&s, 60, 12)).contains("setting29"));

        let mut seen = String::new();
        for _ in 0..30 {
            s.scroll_popup(s.popup_page());
            seen.push_str(&screen(&draw_sized(&s, 60, 12)));
        }

        assert!(seen.contains("setting29 changed"), "{seen}");
    }

    /// The title row cuts the status line, so a mod's full remedy opens in a
    /// `Mods` notice that has to draw whole at 80x24.
    #[test]
    fn a_mods_notice_draws_the_full_plugin_api_remedy() {
        let mut s = named_rows(&["alpha"]);
        s.set_term_size((80, 24));
        s.open_notice(
            "Mods",
            "These were not written.",
            "mod 'hello-mod' not installed for opencode: this scope sets options.vendors.opencode.plugin_api \
             = \"v1\", and a mod needs the OpenCode V2 plugin API; remove the key if this OpenCode runs V2",
        );

        let text = screen(&draw_sized(&s, 80, 24));

        assert!(text.contains("Mods"), "{text}");
        assert!(text.contains("plugin_api"), "{text}");
        assert!(text.contains("OpenCode runs V2"), "{text}");
    }

    /// Enter runs the chosen button whether or not the screen shows it whole, so
    /// a screen narrower than the buttons offers no action at all.
    #[test]
    fn a_batch_or_init_popup_on_a_screen_narrower_than_its_buttons_offers_no_action() {
        for (width, offered) in [(19, false), (80, true)] {
            let mut batch = named_rows(&["alpha", "beta"]);
            batch.set_term_size((width, 24));
            open_marked(&mut batch, BatchOp::Install, vec![0, 1], 2);
            batch.confirm_batch_move();
            if !offered {
                let text = screen(&draw_sized(&batch, width, 24));
                assert!(text.contains("widen terminal"), "{text}");
            }
            assert_eq!(
                batch.take_confirm_batch().is_some(),
                offered,
                "batch at {width} columns"
            );

            let mut init = named_rows(&["alpha"]);
            init.set_term_size((width, 24));
            init.open_confirm_init("/home/someone/grimoire.toml");
            init.confirm_init_move();
            assert_eq!(init.take_confirm_init(), offered, "init at {width} columns");
        }
    }

    /// The forced-retry dialog's action reads as locked until its body is read:
    /// dimmed, with what unlocks it said beside the buttons.
    #[test]
    fn a_locked_force_confirm_draws_its_action_dimmed_with_the_reason() {
        let detail = (0..60)
            .map(|i| format!("refused skill{i}"))
            .collect::<Vec<_>>()
            .join("\n");
        let open = |w: u16, h: u16| {
            let mut s = named_rows(&["alpha"]);
            s.set_term_size((w, h));
            s.open_confirm_force(
                0,
                BatchOp::Update,
                "r/alpha",
                &detail,
                crate::tui::state::PinChanges::default(),
                std::collections::BTreeSet::new(),
            );
            s
        };
        let action_dimmed = |buf: &ratatui::buffer::Buffer| {
            let label = "[ Overwrite ]";
            let text: Vec<String> = buf
                .content()
                .chunks(buf.area.width as usize)
                .map(|r| r.iter().map(|c| c.symbol()).collect())
                .collect();
            let (y, row) = text
                .iter()
                .enumerate()
                .find(|(_, l)| l.contains(label))
                .unwrap_or_else(|| panic!("the action is on screen:\n{}", screen(buf)));
            let x = row[..row.find(label).unwrap()].chars().count();
            buf[(u16::try_from(x).unwrap(), u16::try_from(y).unwrap())]
                .modifier
                .contains(theme::current().button_dimmed.add_modifier)
        };

        let mut s = open(80, 24);
        let buf = draw_80x24(&s);
        assert!(action_dimmed(&buf), "locked: {}", screen(&buf));
        assert!(
            screen(&buf).contains("scroll to the end to confirm"),
            "{}",
            screen(&buf)
        );
        while !s.confirm_force_ready() {
            s.scroll_confirm(s.confirm_page());
        }
        assert!(!action_dimmed(&draw_80x24(&s)), "unlocked once the body is read");

        let narrow = draw_sized(&open(21, 24), 21, 24);
        assert!(action_dimmed(&narrow), "{}", screen(&narrow));
        assert!(screen(&narrow).contains("widen terminal"), "{}", screen(&narrow));
    }

    // The popup's body text sat flush against the left border and the
    // buttons hugged the left edge. Text keeps `confirm::PAD` blank columns off
    // the border; the button row is centered between the borders.
    #[test]
    fn batch_confirm_text_is_padded_and_buttons_centered() {
        let mut s = named_rows(&["alpha", "beta"]);
        s.set_term_size((80, 24));
        s.toggle_mark_all_filtered();
        open_marked(&mut s, BatchOp::Install, vec![0, 1], 2);
        let buf = draw_80x24(&s);
        let rows: Vec<Vec<char>> = screen(&buf).lines().map(|l| l.chars().collect()).collect();
        let (y, msg_x) = rows
            .iter()
            .enumerate()
            .find_map(|(y, r)| r.iter().collect::<String>().find("Install all").map(|_| (y, r)))
            .map(|(y, r)| {
                (
                    y,
                    r.iter().collect::<String>().chars().take_while(|c| *c != 'I').count(),
                )
            })
            .expect("message on screen");
        let border_x = rows[y][..msg_x].iter().rposition(|c| *c == '│').expect("popup border");
        assert_eq!(msg_x - border_x - 1, usize::from(confirm::PAD), "{}", screen(&buf));

        let (line, _) = button_row(&buf, "Install");
        let chars: Vec<char> = line.chars().collect();
        let first = chars.iter().position(|c| *c == '▸').unwrap();
        let last = chars.iter().rposition(|c| *c == ']').unwrap();
        let left = chars[..first].iter().rposition(|c| *c == '│').unwrap();
        let right = last + chars[last..].iter().position(|c| *c == '│').unwrap();
        let (gap_l, gap_r) = (first - left - 1, right - last - 1);
        assert!(
            gap_l.abs_diff(gap_r) <= 2,
            "buttons centered ({gap_l} vs {gap_r}): {line:?}"
        );
    }

    // The init prompt is where a user first meets the project/global split,
    // so its explanation must be readable in full on a standard terminal —
    // a clipped last sentence would drop "your global installs stay".
    #[test]
    fn init_prompt_shows_the_path_its_explanation_and_both_buttons() {
        let mut s = named_rows(&["alpha"]);
        s.set_term_size((80, 24));
        s.open_confirm_init("/home/u/repo/grimoire.toml");
        let buf = draw_80x24(&s);
        let text: String = screen(&buf).split_whitespace().collect::<Vec<_>>().join(" ");
        assert!(text.contains("Create /home/u/repo/grimoire.toml?"), "{}", screen(&buf));
        assert!(
            text.contains("This makes /home/u/repo a grim project."),
            "{}",
            screen(&buf)
        );
        for word in ["client", "global", "installs", "stay", "are."] {
            assert!(text.contains(word), "{word:?} missing:\n{}", screen(&buf));
        }
        let (line, _) = button_row(&buf, "Initialize");
        assert!(
            line.contains("▸ [ Cancel ]"),
            "Cancel is the highlighted default: {line:?}"
        );
    }

    fn error_dialog_state(summary: &str, detail: &str, fix: bool) -> TuiState {
        use crate::tui::event::TuiAction;
        use crate::tui::failure::{ErrorNotice, FixKind};
        let mut s = named_rows(&["alpha"]);
        s.set_term_size((80, 24));
        s.open_error_notice(crate::tui::state::PendingError {
            notice: ErrorNotice {
                summary: summary.to_string(),
                detail: vec![detail.to_string()],
                remedy: Some("Run grim lock again.".to_string()),
                fix: fix.then_some(FixKind::Retry),
                auto_open: false,
            },
            action: fix.then_some(TuiAction::Relock),
            origin: crate::tui::state::Origin::User,
        });
        s
    }

    // The error dialog shares the confirm popup's layout, so its padding and
    // centred buttons are proved on the drawn cells, not on the model.
    #[test]
    fn error_dialog_shows_every_section_padded_with_centred_buttons() {
        let s = error_dialog_state("install failed", "registry said no", true);
        let buf = draw_80x24(&s);
        let text = screen(&buf);
        for want in ["Error", "install failed", "registry said no", "Run grim lock again."] {
            assert!(text.contains(want), "{want:?} missing:\n{text}");
        }
        let rows: Vec<Vec<char>> = text.lines().map(|l| l.chars().collect()).collect();
        for want in ["install failed", "registry said no", "Run grim lock again."] {
            let row = rows
                .iter()
                .find(|r| r.iter().collect::<String>().contains(want))
                .unwrap();
            let line: String = row.iter().collect();
            let x = line[..line.find(want).unwrap()].chars().count();
            let border = row[..x].iter().rposition(|c| *c == '│').expect("popup border");
            assert_eq!(x - border - 1, usize::from(confirm::PAD), "{want:?} touches the border");
        }
        let line = text
            .lines()
            .find(|l| l.contains("[ Close ]") && l.contains("[ Retry ]"))
            .unwrap_or_else(|| panic!("Close and Retry share a row:\n{text}"));
        let chars: Vec<char> = line.chars().collect();
        let first = chars.iter().position(|c| *c == '[').unwrap();
        let last = chars.iter().rposition(|c| *c == ']').unwrap();
        let left = chars[..first].iter().rposition(|c| *c == '│').unwrap();
        let right = last + chars[last..].iter().position(|c| *c == '│').unwrap();
        let (gap_l, gap_r) = (first - left - 1, right - last - 1);
        assert!(
            gap_l.abs_diff(gap_r) <= 2,
            "buttons centered ({gap_l} vs {gap_r}): {line:?}"
        );
        assert!(line.contains("▸ [ Close ]"), "Close is focused first: {line:?}");
    }

    #[test]
    fn error_dialog_without_a_fix_has_only_close() {
        let s = error_dialog_state("install failed", "registry said no", false);
        let text = screen(&draw_80x24(&s));
        assert!(text.contains("[ Close ]"), "{text}");
        assert!(!text.contains("Retry") && !text.contains("Cancel"), "{text}");
    }

    #[test]
    fn error_dialog_strips_terminal_control_sequences() {
        let s = error_dialog_state("bad \u{1b}[31mred\u{1b}[0m news", "chain \u{1b} link", true);
        let buf = draw_80x24(&s);
        assert!(buf.content().iter().all(|c| !c.symbol().contains('\u{1b}')));
        let text = screen(&buf);
        assert!(text.contains("bad red news"), "{text}");
        assert!(!text.contains("[31m"), "{text}");
    }

    #[test]
    fn help_names_the_error_key_without_growing_the_body() {
        let lines = help_lines_for(&Invocation::WALKED, help_inner_width(80));
        assert_eq!(lines.len(), usize::from(crate::tui::state::HELP_BODY_LINES));
        let mut s = named_rows(&["alpha"]);
        s.enter_help();
        let text = screen(&draw_sized(&s, 80, 24));
        assert!(text.contains("scope / view / error"), "{text}");
    }

    /// Draw `s` on a `w`×`h` test terminal and return the buffer.
    fn draw_sized(s: &TuiState, w: u16, h: u16) -> ratatui::buffer::Buffer {
        use ratatui::Terminal;
        use ratatui::backend::TestBackend;
        let model = frame(s);
        let mut term = Terminal::new(TestBackend::new(w, h)).unwrap();
        term.draw(|f| draw(f, &model)).unwrap();
        term.backend().buffer().clone()
    }

    /// Both button labels are whole on screen (on one row or stacked), and
    /// the pointer sits on `chosen` with a solid cyan fill.
    fn assert_buttons_whole(buf: &ratatui::buffer::Buffer, action: &str, chosen: &str) {
        let cols = buf.area.width as usize;
        let rows: Vec<&[ratatui::buffer::Cell]> = buf.content().chunks(cols).collect();
        let text = |r: &[ratatui::buffer::Cell]| r.iter().map(|c| c.symbol()).collect::<String>();
        for label in ["Cancel", action] {
            assert!(
                rows.iter().any(|r| text(r).contains(&format!("[ {label} ]"))),
                "{label:?} must be fully on screen:\n{}",
                screen(buf)
            );
        }
        let pointed = rows
            .iter()
            .find(|r| text(r).contains('▸'))
            .unwrap_or_else(|| panic!("the chosen button must be on screen:\n{}", screen(buf)));
        assert!(
            text(pointed).contains(&format!("▸ [ {chosen} ]")),
            "the pointer must sit on {chosen:?}:\n{}",
            screen(buf)
        );
        let chosen = pointed.iter().find(|c| c.symbol() == "▸").map(|c| c.modifier);
        assert!(
            chosen.is_some_and(is_chosen_button),
            "the chosen button takes the theme's button_selected style"
        );
    }

    // The regression: at 40 columns the popup was ~22 columns inside, the
    // ~31-column button row was clipped, and Enter confirmed an action whose
    // button was cut off. 30 columns cannot fit the row at all, so the
    // buttons stack.
    #[test]
    fn batch_confirm_buttons_stay_whole_on_narrow_screens() {
        for (w, h) in [(80, 24), (40, 20), (30, 20)] {
            let mut s = named_rows(&["alpha", "beta"]);
            s.set_term_size((w, h));
            s.toggle_mark_all_filtered();
            open_marked(&mut s, BatchOp::Uninstall, vec![0, 1], 2);
            assert_buttons_whole(&draw_sized(&s, w, h), "Uninstall", "Cancel");
            s.confirm_batch_move();
            assert_buttons_whole(&draw_sized(&s, w, h), "Uninstall", "Uninstall");
        }
    }

    #[test]
    fn overwrite_confirm_buttons_stay_whole_on_narrow_screens() {
        for (w, h) in [(80, 24), (40, 20), (30, 20)] {
            let mut s = named_rows(&["alpha"]);
            s.set_term_size((w, h));
            s.open_confirm_force(
                0,
                BatchOp::Install,
                "r/alpha",
                "installed artifact was modified locally",
                crate::tui::state::PinChanges::default(),
                std::collections::BTreeSet::new(),
            );
            assert_buttons_whole(&draw_sized(&s, w, h), "Overwrite", "Cancel");
            s.confirm_force_move(1);
            assert_buttons_whole(&draw_sized(&s, w, h), "Overwrite", "Overwrite");

            s.open_confirm_force(
                0,
                BatchOp::Uninstall,
                "r/alpha",
                "1 settings value(s) were set or changed outside grim",
                crate::tui::state::PinChanges::default(),
                std::collections::BTreeSet::new(),
            );
            assert_buttons_whole(&draw_sized(&s, w, h), "Uninstall", "Cancel");
        }
    }

    #[test]
    fn overwrite_confirm_buttons_stay_visible_at_80x24_with_a_long_refusal() {
        let mut s = named_rows(&["alpha"]);
        let detail = "installed artifact was modified locally: ".repeat(12);
        s.open_confirm_force(
            0,
            BatchOp::Install,
            "r/alpha",
            &detail,
            crate::tui::state::PinChanges::default(),
            std::collections::BTreeSet::new(),
        );
        let (line, chosen) = button_row(&draw_80x24(&s), "Overwrite");
        assert!(line.contains("▸ [ Cancel ]"), "{line:?}");
        assert!(is_chosen_button(chosen));
    }

    /// A refusal taller than an 80x24 popup scrolls inside it. The text keeps
    /// its padding and the buttons their row, every line is drawn on the way
    /// down, and Overwrite stays unchoosable until the last one has been.
    #[test]
    fn a_force_confirm_taller_than_80x24_scrolls_to_its_last_line_before_overwrite() {
        let mut s = named_rows(&["alpha"]);
        s.set_term_size((80, 24));
        let names: Vec<String> = (0..60).map(|n| format!("refused skill{n:02}")).collect();
        s.open_confirm_force(
            0,
            BatchOp::Update,
            "r/alpha",
            &names.join("\n"),
            crate::tui::state::PinChanges::default(),
            std::collections::BTreeSet::new(),
        );
        let first = screen(&draw_80x24(&s));
        assert!(
            !first.contains("refused skill59"),
            "the fixture overflows the popup:\n{first}"
        );
        assert!(first.contains("↓ scroll to the end to confirm"), "{first}");
        s.confirm_force_move(1);
        let (line, _) = button_row(&draw_80x24(&s), "Overwrite");
        assert!(
            line.contains("▸ [ Cancel ]"),
            "Overwrite cannot be chosen yet: {line:?}"
        );

        let mut seen = first;
        while !s.confirm_force_ready() {
            s.scroll_confirm(s.confirm_page());
            seen.push_str(&screen(&draw_80x24(&s)));
        }
        for name in &names {
            assert!(seen.contains(name.as_str()), "{name} was never drawn");
        }
        let buf = draw_80x24(&s);
        let last = screen(&buf);
        assert!(last.contains("↑↓ scroll · enter confirm"), "{last}");
        let row = last
            .lines()
            .find(|l| l.contains("refused skill59"))
            .expect("the last line is drawn");
        let chars: Vec<char> = row.chars().collect();
        let text_x = row[..row.find("refused skill59").unwrap()].chars().count();
        let border_x = chars[..text_x].iter().rposition(|c| *c == '│').unwrap();
        assert_eq!(text_x - border_x - 1, usize::from(confirm::PAD), "{last}");

        s.confirm_force_move(1);
        let (line, chosen) = button_row(&draw_80x24(&s), "Overwrite");
        assert!(line.contains("▸ [ Overwrite ]"), "{line:?}");
        assert!(is_chosen_button(chosen));
        let chars: Vec<char> = line.chars().collect();
        let (first_b, last_b) = (
            chars.iter().position(|c| *c == '[').unwrap(),
            chars.iter().rposition(|c| *c == ']').unwrap(),
        );
        let left = chars[..first_b].iter().rposition(|c| *c == '│').unwrap();
        let right = last_b + chars[last_b..].iter().position(|c| *c == '│').unwrap();
        let (gap_l, gap_r) = (first_b - left - 1, right - last_b - 1);
        assert!(
            gap_l.abs_diff(gap_r) <= 3,
            "buttons centered ({gap_l} vs {gap_r}): {line:?}"
        );
    }

    /// The open forced-retry dialog's body rows that `buf` draws whole, by
    /// index into the rows its gate counts, each with the text drawn.
    fn force_rows_drawn_whole(s: &TuiState, buf: &ratatui::buffer::Buffer) -> Vec<(usize, String)> {
        use ratatui::buffer::CellWidth as _;
        let c = s.confirm.as_ref().expect("a dialog is open");
        let l = c.layout(s.term_size);
        let (x0, y0) = (l.x + 1 + confirm::PAD, l.y + 2);
        let end = x0 + l.width.saturating_sub(2 + 2 * confirm::PAD);
        let scroll = c.scroll.min(l.scroll_max());
        (0..l.view)
            .filter_map(|k| {
                let i = usize::from(scroll + k);
                let want = &l.rows.get(i)?.text;
                let mut got = String::new();
                let mut x = x0;
                while x < end {
                    let symbol = buf[(x, y0 + k)].symbol();
                    got.push_str(symbol);
                    // As ratatui steps: it counts a halfwidth sound mark a column that `width` does not.
                    x += symbol.cell_width().max(1);
                }
                (got.trim_end() == want.trim_end()).then_some((i, got))
            })
            .collect()
    }

    /// Opens `detail`'s forced-retry dialog at each of `sizes` for an Update
    /// and a delete, reads it a page per frame, and tries the action after
    /// every frame. Returns each confirm that came before every body row was
    /// drawn whole or before every forced name was drawn, and the cases that
    /// confirmed at all.
    fn force_confirms_unread(detail: &str, sizes: &[(u16, u16)]) -> (Vec<String>, Vec<(&'static str, u16, u16)>) {
        use crate::oci::ArtifactKind;
        let forced = [
            (ArtifactKind::Skill, "alpha"),
            (ArtifactKind::Settings, "team"),
            (ArtifactKind::Mcp, "srv"),
        ]
        .into_iter()
        .map(|(kind, name)| (kind, name.to_string()))
        .collect();
        force_confirms_unread_of(detail, sizes, forced)
    }

    /// [`force_confirms_unread`] for a retry that forces `forced`.
    fn force_confirms_unread_of(
        detail: &str,
        sizes: &[(u16, u16)],
        forced: std::collections::BTreeSet<crate::oci::NodeKey>,
    ) -> (Vec<String>, Vec<(&'static str, u16, u16)>) {
        let (mut unread, mut confirmed) = (Vec::new(), Vec::new());
        for op in [BatchOp::Update, BatchOp::Uninstall] {
            for &(w, h) in sizes {
                let mut s = named_rows(&["alpha"]);
                s.set_term_size((w, h));
                let pins = crate::tui::state::PinChanges::default();
                s.open_confirm_force(0, op, "r/alpha", detail, pins, forced.clone());
                let mut drawn = std::collections::BTreeMap::new();
                loop {
                    drawn.extend(force_rows_drawn_whole(&s, &draw_sized(&s, w, h)));
                    let mut choose = s.clone();
                    choose.confirm_force_move(1);
                    if let Some(retry) = choose.take_confirm_force() {
                        let rows = s.confirm.as_ref().unwrap().layout((w, h)).rows.len();
                        let text: String = drawn.values().flat_map(|t: &String| t.chars()).collect();
                        let text: String = text.split_whitespace().collect();
                        let crate::install::installer::ForceScope::Only(nodes) = retry.force else {
                            panic!("a retry forces only what its dialog listed");
                        };
                        let unseen: Vec<&String> = nodes
                            .iter()
                            .map(|(_, name)| name)
                            .filter(|name| !text.contains(&format!("'{name}'")))
                            .collect();
                        if drawn.len() < rows || !unseen.is_empty() {
                            unread.push(format!(
                                "{} {w}x{h}: {} of {rows} rows not drawn whole, names never drawn {unseen:?}",
                                op.verb(),
                                rows - drawn.len()
                            ));
                        }
                        confirmed.push((op.verb(), w, h));
                        break;
                    }
                    let before = s.confirm.as_ref().map(|c| c.scroll);
                    s.scroll_confirm(s.confirm_page());
                    if s.confirm.as_ref().map(|c| c.scroll) == before {
                        break;
                    }
                }
            }
        }
        (unread, confirmed)
    }

    /// At any screen size the forced-retry dialog confirms only after every
    /// row of its body was drawn whole and every node its retry forces was
    /// named. A screen too narrow for the popup draws no body, so there it
    /// never offers the action; from that width up it does.
    #[test]
    fn a_force_confirm_draws_every_row_whole_before_it_confirms_at_any_width() {
        let detail = "Overwrite changes 3 artifact(s): skill 'alpha', settings 'team', mcp 'srv'\n\
                      refused settings 'team': modified\n  now: 字字字 opus";
        let sizes: Vec<(u16, u16)> = [8u16, 12, 24]
            .into_iter()
            .flat_map(|h| (1u16..=40).map(move |w| (w, h)))
            .collect();
        let (unread, confirmed) = force_confirms_unread(detail, &sizes);
        assert!(
            unread.is_empty(),
            "{} dialogs confirmed text never drawn:\n{}",
            unread.len(),
            unread.join("\n")
        );
        for &(w, h) in sizes.iter().filter(|(w, _)| *w >= 22) {
            for verb in ["Update", "Uninstall"] {
                assert!(
                    confirmed.contains(&(verb, w, h)),
                    "{verb} at {w}x{h} never became confirmable"
                );
            }
        }
    }

    /// A text-default emoji with VS16, or a curly quote with VS2, draws two
    /// columns. The dialog wraps it at that width, so no row is drawn in part
    /// while its gate counts it read.
    #[test]
    fn a_force_confirm_wraps_a_variation_sequence_at_the_width_it_draws() {
        // Halfwidth katakana sound marks have no width to `unicode-width`, and ratatui draws each as a column.
        // A selector after a sound mark is one unit that keeps the column the mark draws.
        let value = "❤\u{FE0F}⚠\u{FE0F}1\u{FE0F}\u{20E3}\u{2019}\u{FE01}ｶﾞﾊﾟｶﾞ\u{FE0F}ﾊﾟ\u{FE01}".repeat(12);
        let detail =
            format!("Overwrite changes 3 artifact(s): skill 'alpha', settings 'team', mcp 'srv'\n  now: {value}");
        let sizes = [(22, 24), (30, 24), (40, 12), (80, 24), (120, 8)];
        let (unread, confirmed) = force_confirms_unread(&detail, &sizes);
        assert!(
            unread.is_empty(),
            "{} dialogs confirmed text never drawn:\n{}",
            unread.len(),
            unread.join("\n")
        );
        assert_eq!(confirmed.len(), 2 * sizes.len(), "{confirmed:?}");
    }

    /// A forced MCP node named in halfwidth katakana with sound marks confirms only
    /// once its name was drawn whole: the marks draw a column each, and a gate that
    /// counted none would call a clipped row read.
    #[test]
    fn a_force_confirm_names_a_sound_mark_node_whole_before_it_confirms() {
        use crate::oci::ArtifactKind;
        let name = "ｶﾞ".repeat(30);
        let detail = format!("Overwrite changes 1 artifact(s): mcp '{name}'\nrefused mcp '{name}': modified");
        let forced = std::collections::BTreeSet::from([(ArtifactKind::Mcp, name)]);
        let sizes = [(22, 24), (30, 24), (40, 24), (40, 12), (80, 24), (120, 8)];

        let (unread, confirmed) = force_confirms_unread_of(&detail, &sizes, forced);

        assert!(
            unread.is_empty(),
            "{} dialogs confirmed text never drawn:\n{}",
            unread.len(),
            unread.join("\n")
        );
        assert_eq!(confirmed.len(), 2 * sizes.len(), "{confirmed:?}");
    }

    // The status line names what the relevance cutoff hid, below any
    // message that already claims the line.
    #[test]
    fn status_line_reports_weaker_matches_hidden_by_the_cutoff() {
        let mut s = TuiState::new();
        s.view_mode = crate::tui::state::ViewMode::Flat;
        let mut named = row("acme/review", ArtifactState::NotInstalled);
        named.description = "unrelated blurb".to_string();
        let mut decoy = row("acme/aaa-decoy", ArtifactState::NotInstalled);
        decoy.description = "does a review of things".to_string();
        s.set_rows(vec![decoy, named]);
        s.set_status("installed r/a"); // sticky from an earlier action
        s.apply_query("review");
        assert_eq!(
            frame(&s).status,
            "1 weaker match hidden",
            "typing a query clears the old message so the notice shows"
        );
        s.set_status("installed r/a");
        assert_eq!(frame(&s).status, "installed r/a", "a transient message wins");
    }

    #[test]
    fn marked_legend_says_uninstall_like_the_prompt() {
        let mut s = named_rows(&["a1", "a2"]);
        s.toggle_mark_all_filtered();
        let status = frame(&s).status;
        assert!(status.contains("d uninstall"), "{status:?}");
        assert!(!status.contains("delete"), "{status:?}");
    }

    #[test]
    fn detail_lines_follow_the_section_layout() {
        let mut s = TuiState::new();
        s.view_mode = crate::tui::state::ViewMode::Flat;
        let mut r = row("r/alpha", ArtifactState::Installed);
        r.summary = "short blurb".to_string();
        r.repository_url = Some("https://github.com/acme/alpha".to_string());
        s.set_rows(vec![r]);
        let m = frame(&s);
        assert_eq!(
            m.detail,
            vec![
                DetailLine::Blank,
                DetailLine::Identifier("r/alpha".to_string()),
                DetailLine::Blank,
                DetailLine::SectionLabel("Summary:"),
                DetailLine::Blank,
                DetailLine::Text("short blurb".to_string()),
                DetailLine::Blank,
                DetailLine::SectionLabel("Description:"),
                DetailLine::Blank,
                DetailLine::Text("review code".to_string()),
                DetailLine::Blank,
                DetailLine::SectionLabel("Metadata:"),
                DetailLine::Blank,
                DetailLine::MetaEntry {
                    label: "Keywords:",
                    value: "rust, lint".to_string()
                },
                DetailLine::MetaEntry {
                    label: "Repository:",
                    value: "https://github.com/acme/alpha".to_string()
                },
            ]
        );
    }

    #[test]
    fn detail_lines_fall_back_to_dashes() {
        // No summary, no description, no repository ⇒ `-` placeholders and
        // the Description section is omitted entirely.
        let mut s = TuiState::new();
        s.view_mode = crate::tui::state::ViewMode::Flat;
        let mut r = row("r/alpha", ArtifactState::Installed);
        r.description = String::new();
        s.set_rows(vec![r]);
        let m = frame(&s);
        let detail = detail_text(&m);
        assert!(!detail.contains("Description:"), "empty description omits the section");
        assert!(detail.contains("Repository: -"));
        assert!(m.detail.contains(&DetailLine::Text("-".to_string())), "summary dash");
    }

    /// Build a `DisplayRow::Member` plus a matching `Ready` bundle-member
    /// cache entry, for the member-detail pane tests.
    fn member_row_and_cache(
        parent_bundle_repo: &str,
        label: &str,
        member_repo: Option<&str>,
    ) -> (crate::tui::tree::DisplayRow, crate::tui::bundle_members::MemberNode) {
        use crate::oci::ArtifactKind;
        let node = crate::tui::bundle_members::MemberNode {
            kind: ArtifactKind::Skill,
            label: label.to_string(),
            member_repo: member_repo.map(str::to_string),
            state: ArtifactState::NotInstalled,
            related: member_repo.is_some(),
        };
        let member = crate::tui::tree::DisplayRow::Member {
            label: label.to_string(),
            depth: 1,
            kind: ArtifactKind::Skill,
            state: ArtifactState::NotInstalled,
            related: node.related,
            parent_bundle_repo: parent_bundle_repo.to_string(),
            member_repo: member_repo.map(str::to_string),
            expandable: false,
            expanded: false,
            repeated: false,
        };
        (member, node)
    }

    #[test]
    fn catalog_backed_member_gets_rich_detail_with_provenance() {
        // A bundle member that is itself a catalog row must render the full
        // Summary/Description/Metadata pane (the same one a standalone
        // selection gets) plus a `Via bundle:` provenance line — not the
        // sparse Kind/State/Via set.
        use crate::tui::bundle_members::BundleMemberCache;
        let bundle_repo = "reg/acme/bundles/pack";
        let mut r = row("reg/acme/skill-a", ArtifactState::NotInstalled);
        r.summary = "the member blurb".to_string();

        let mut s = TuiState::new();
        s.set_rows(vec![r]);
        let (member, node) = member_row_and_cache(bundle_repo, "skill-a", Some("reg/acme/skill-a"));
        s.bundle_members.insert(
            (s.scope_label.clone(), bundle_repo.to_string()),
            BundleMemberCache::Ready(vec![node]),
        );

        let lines = member_detail_lines_from_state(&s, Some(&member));
        let text = lines.iter().map(detail_line_text).collect::<Vec<_>>().join("\n");
        assert!(text.contains("Summary:"), "rich pane renders the Summary section");
        assert!(text.contains("the member blurb"), "rich pane renders the row's summary");
        assert!(
            lines.contains(&DetailLine::MetaEntry {
                label: "Via bundle:",
                value: bundle_repo.to_string(),
            }),
            "the bundle provenance line is appended"
        );
    }

    #[test]
    fn non_catalog_member_keeps_sparse_detail() {
        // A member whose repo is not a catalog row (foreign / offline) falls
        // back to the sparse Kind/State/Via pane.
        use crate::tui::bundle_members::BundleMemberCache;
        let bundle_repo = "reg/acme/bundles/pack";
        let mut s = TuiState::new();
        s.set_rows(vec![row("reg/acme/skill-a", ArtifactState::NotInstalled)]);
        // Member repo points at something NOT in `rows`.
        let (member, node) = member_row_and_cache(bundle_repo, "foreign", Some("reg/other/foreign"));
        s.bundle_members.insert(
            (s.scope_label.clone(), bundle_repo.to_string()),
            BundleMemberCache::Ready(vec![node]),
        );

        let lines = member_detail_lines_from_state(&s, Some(&member));
        let text = lines.iter().map(detail_line_text).collect::<Vec<_>>().join("\n");
        assert!(!text.contains("Summary:"), "sparse pane has no Summary section");
        assert!(text.contains("Kind:"), "sparse pane shows Kind");
        assert!(text.contains("State:"), "sparse pane shows State");
        assert!(text.contains("Via bundle:"), "sparse pane still shows provenance");
    }

    /// A child shown under an artifact that requires it names that parent in
    /// one `Required by:` row, on the sparse pane and the rich one alike: the
    /// dependency row's `kind/name`, or the parent's location where the lock's
    /// graph cannot be computed.
    #[test]
    fn a_requires_parent_is_labelled_required_by() {
        use crate::config::DeclaredSource;
        use crate::oci::Identifier;
        use crate::tui::bundle_members::{
            BundleMemberCache, DepIndex,
            test_support::{declared, lock_of},
        };
        let lock = lock_of(
            &[
                ("top", "ghcr.io/acme/top", &[("skill", "leaf", "./leaf:1")]),
                ("leaf", "ghcr.io/acme/leaf", &[]),
            ],
            "",
        );
        for (catalog, unknown) in [(false, false), (true, false), (false, true), (true, true)] {
            let mut set = declared(&[("top", "ghcr.io/acme/top:1")]);
            if unknown {
                // A declared bundle the lock has no snapshot of: `Required by: ?`.
                set.bundles.insert(
                    "pack".to_string(),
                    DeclaredSource::Registry(Identifier::parse("ghcr.io/acme/pack:1").unwrap()),
                );
            }
            let mut s = TuiState::new();
            s.deps = DepIndex::build(&set, Some(&lock));
            if catalog {
                s.set_rows(vec![row("ghcr.io/acme/leaf", ArtifactState::Installed)]);
            }
            let (member, node) = member_row_and_cache("ghcr.io/acme/top", "leaf", Some("ghcr.io/acme/leaf"));
            s.bundle_members.insert(
                (s.scope_label.clone(), "ghcr.io/acme/top".to_string()),
                BundleMemberCache::Ready(vec![node]),
            );

            let lines = member_detail_lines_from_state(&s, Some(&member));
            let required_by: Vec<&str> = lines
                .iter()
                .filter_map(|l| match l {
                    DetailLine::MetaEntry {
                        label: "Required by:",
                        value,
                    } => Some(value.as_str()),
                    _ => None,
                })
                .collect();
            let parent = if unknown { "ghcr.io/acme/top" } else { "skill/top" };
            assert_eq!(
                required_by,
                [parent],
                "catalog={catalog} unknown={unknown}: one row names the requiring parent: {lines:?}"
            );
            assert!(
                !lines.iter().any(|l| matches!(
                    l,
                    DetailLine::MetaEntry {
                        label: "Via bundle:",
                        ..
                    }
                )),
                "catalog={catalog}: a requires parent is no bundle: {lines:?}"
            );
        }
    }

    #[test]
    fn frame_clamps_detail_scroll_to_content_height() {
        let mut s = TuiState::new();
        s.view_mode = crate::tui::state::ViewMode::Flat;
        s.set_rows(vec![row("r/alpha", ArtifactState::Installed)]);
        // A small terminal so the content overflows its pane.
        s.set_term_size((40, 13));
        s.enter_detail();
        // Way past the end: the state clamp stops at the content bottom.
        for _ in 0..500 {
            s.scroll_detail(1);
        }
        let m = frame(&s);
        let max = scroll_max(
            &m.detail,
            crate::tui::detail::viewport(s.term_size, s.show_registry_column()),
        );
        assert_eq!(m.detail_scroll, max);
        assert!(max > 0, "an overflowing pane has a non-zero scroll range");
        // Within range: passed through untouched.
        s.detail_scroll = 1;
        assert_eq!(frame(&s).detail_scroll, 1);
        // A direct field write past the end (no clamp in between) is
        // still caught by the projection's defensive re-clamp.
        s.detail_scroll = u16::MAX;
        assert_eq!(frame(&s).detail_scroll, max);
    }

    #[test]
    fn frame_status_line_overrides_hint() {
        let mut s = TuiState::new();
        s.view_mode = crate::tui::state::ViewMode::Flat;
        s.set_rows(vec![row("r/a", ArtifactState::Installed)]);
        s.set_status("installed r/a");
        assert_eq!(frame(&s).status, "installed r/a");
    }

    /// The title row cells of the drawn status, as text and the first cell's style.
    fn status_cells(s: &TuiState, w: u16) -> (String, ratatui::style::Style) {
        let buf = draw_sized(s, w, 24);
        let row: String = (0..w).map(|x| buf[(x, 0)].symbol()).collect();
        let at = row
            .find('!')
            .or_else(|| row.find("installed"))
            .expect("a status is drawn");
        let cell = &buf[(at as u16, 0)];
        (
            row,
            ratatui::style::Style::new().fg(cell.fg).add_modifier(cell.modifier),
        )
    }

    #[test]
    fn error_status_draws_a_marker_in_the_error_style() {
        use crate::tui::state::Origin;
        let mut s = TuiState::new();
        s.set_error_status("install failed", Origin::User);
        let (row, style) = status_cells(&s, 80);
        assert!(row.contains("! install failed"), "{row:?}");
        let want = theme::current().status_error;
        assert_eq!(style.fg, want.fg);
        assert!(style.add_modifier.contains(want.add_modifier));
    }

    #[test]
    fn long_error_status_keeps_its_marker_and_ends_in_an_ellipsis() {
        use crate::tui::state::Origin;
        let mut s = TuiState::new();
        s.set_error_status("registry unreachable ".repeat(10), Origin::Background);
        let (row, _) = status_cells(&s, 80);
        let status = row[row.find('!').expect("marker kept")..].trim_end();
        assert!(status.starts_with("! "), "{status:?}");
        assert!(status.ends_with('…'), "{status:?}");
    }

    fn kept_error(summary: &str, detail: Vec<String>) -> crate::tui::state::PendingError {
        crate::tui::state::PendingError {
            notice: crate::tui::failure::ErrorNotice {
                summary: summary.to_string(),
                detail,
                remedy: None,
                fix: Some(crate::tui::failure::FixKind::Retry),
                auto_open: true,
            },
            action: None,
            origin: crate::tui::state::Origin::User,
        }
    }

    #[test]
    fn a_kept_error_status_ends_with_the_e_hint_the_ellipsis_never_cuts() {
        use crate::tui::state::Origin;
        let mut s = TuiState::new();
        let summary = "registry unreachable ".repeat(10);
        s.last_error = Some(kept_error(&summary, vec![]));
        s.set_error_status(summary, Origin::User);
        let (row, _) = status_cells(&s, 80);
        let status = row[row.find('!').expect("marker kept")..].trim_end();
        assert!(status.ends_with("… (e: details)"), "{status:?}");

        s.enter_help();
        let model = frame(&s);
        assert!(!model.error_hint, "`e` does nothing over another dialog");
        s.last_error = None;
        s.mode = Mode::List;
        assert!(!frame(&s).error_hint);
    }

    /// A fix kind with no action held draws the Close-only notice.
    #[test]
    fn an_error_dialog_without_a_held_action_draws_close_alone() {
        let mut s = TuiState::new();
        s.open_error_notice(kept_error("install failed", vec![]));
        let text = screen(&draw_sized(&s, 80, 24));
        assert!(text.contains("Close"), "{text}");
        assert!(!text.contains("Retry"), "{text}");
    }

    #[test]
    fn a_long_error_body_draws_scrolled_at_80x24() {
        let detail: Vec<String> = (0..60).map(|i| format!("cause line {i:02}")).collect();
        let mut s = TuiState::new();
        s.set_term_size((80, 24));
        s.open_error_notice(kept_error("install failed", detail));
        let top = screen(&draw_sized(&s, 80, 24));
        assert!(top.contains("cause line 00"), "{top}");
        s.scroll_popup(10);
        assert!(s.error_scroll > 0);
        let scrolled = screen(&draw_sized(&s, 80, 24));
        assert!(!scrolled.contains("cause line 00"), "{scrolled}");
        assert!(scrolled.contains("cause line 1"), "{scrolled}");
    }

    #[test]
    fn info_status_draws_without_a_marker_in_the_message_style() {
        let mut s = TuiState::new();
        s.set_status("installed r/a");
        let (row, style) = status_cells(&s, 80);
        assert!(!row.contains('!'), "{row:?}");
        let want = theme::current().status_message;
        assert_eq!(style.fg, want.fg);
        assert!(style.add_modifier.contains(want.add_modifier));
    }

    #[test]
    fn fallback_status_text_is_always_info() {
        let s = TuiState::new();
        assert!(s.loading && s.status_line.is_empty());
        let model = frame(&s);
        assert_eq!(model.status, "loading catalog…");
        assert_eq!(model.status_severity, StatusSeverity::Info);
    }

    #[test]
    fn frame_clears_the_status_line_of_terminal_control_sequences() {
        let mut s = TuiState::new();
        s.set_status("no tags for ghcr.io/\u{1b}[2Jacme\u{202E}/a · r/a: 2/3…");
        assert_eq!(frame(&s).status, "no tags for ghcr.io/acme/a · r/a: 2/3…");
    }

    #[test]
    fn frame_projects_selected_clients_and_omits_when_empty() {
        let mut s = TuiState::new();
        s.view_mode = crate::tui::state::ViewMode::Flat;
        s.set_rows(vec![row("r/a", ArtifactState::Installed)]);
        // No clients selected ⇒ the span is omitted (empty string).
        assert_eq!(frame(&s).clients, "");
        s.set_clients(vec!["claude".to_string(), "opencode".to_string()]);
        assert_eq!(frame(&s).clients, "clients: claude, opencode");
    }

    #[test]
    fn frame_projects_truncation_hint_and_omits_when_complete() {
        let mut s = TuiState::new();
        s.view_mode = crate::tui::state::ViewMode::Flat;
        s.set_rows(vec![row("r/a", ArtifactState::Installed)]);
        // An exhaustive window omits the hint entirely.
        assert_eq!(frame(&s).truncation_hint, "");
        // A capped window surfaces the quiet hint.
        s.set_truncated(true);
        assert_eq!(frame(&s).truncation_hint, "(list truncated)");
        // The hint lives on the legend line, separate from the transient
        // status (which stays its own, un-clobbered field).
        assert_eq!(frame(&s).status, "", "truncation never touches the status line");
    }

    #[test]
    fn legend_line_appends_truncation_hint_only_when_present() {
        // No hint ⇒ one span per status glyph plus the deprecation span.
        // Counted from `legend_entries` rather than hardcoded: a hardcoded
        // count is a tripwire that fires on every new state without saying
        // anything about the behaviour under test.
        let glyphs = legend_entries().len();
        let base = legend_line("");
        assert_eq!(
            base.spans.len(),
            glyphs + 1,
            "one span per status glyph + deprecation, no trailing hint"
        );
        assert!(
            base.spans.iter().any(|s| s.content.contains("† deprecated")),
            "the legend explains the deprecation indicator"
        );
        // A non-empty hint adds one trailing span carrying the hint text.
        let with_hint = legend_line("(list truncated)");
        assert_eq!(
            with_hint.spans.len(),
            glyphs + 2,
            "glyphs + deprecation + the truncation span"
        );
        assert!(
            with_hint.spans.last().unwrap().content.contains("(list truncated)"),
            "the trailing span carries the hint text"
        );
    }

    #[test]
    fn legend_width_gate_matches_what_legend_line_actually_renders() {
        // Regression (C-012): `draw()` decides whether the glyph legend fits
        // beside the key hint by measuring `model.legend.chars().count()` —
        // but `model.legend` is a hardcoded string set in `frame()`, while the
        // line actually painted is `legend_line(...)`, built from
        // `legend_entries()` (now seven states, including `Pending`) plus a
        // literal `† deprecated` span. The hardcoded string is narrower than
        // what is drawn, so the gate can believe the legend fits when it does
        // not, and the real line gets clipped — silently dropping the
        // `Pending` explanation it exists to carry.
        // `legend_line_appends_truncation_hint_only_when_present` (above)
        // exercises `legend_line` itself but never touches the gate.
        let mut s = TuiState::new();
        s.view_mode = crate::tui::state::ViewMode::Flat;
        s.set_rows(vec![row("r/a", ArtifactState::Installed)]);
        let model = frame(&s);

        // Same measurement the gate uses (`draw()`'s `legend_w`).
        let gate_width = model.legend.chars().count();
        // Same content the gate is supposed to be measuring: what
        // `legend_line` actually renders on screen, no truncation hint.
        let rendered_width: usize = legend_line("").spans.iter().map(|s| s.content.chars().count()).sum();

        assert_eq!(
            gate_width, rendered_width,
            "the width gate must measure the same string `legend_line` renders, not a stale hardcoded one \
             (model.legend = {:?})",
            model.legend
        );

        // The hint is part of the painted line, so it is part of what the gate
        // must measure. Without this case, deriving `legend` from
        // `legend_line("")` while `draw` keeps painting
        // `legend_line(&model.truncation_hint)` passes — under-measuring by the
        // hint's width, which is the same clipping bug one branch over.
        s.truncated = true;
        let truncated = frame(&s);
        assert!(!truncated.truncation_hint.is_empty(), "precondition: a hint is set");
        let rendered_truncated: usize = legend_line(&truncated.truncation_hint)
            .spans
            .iter()
            .map(|s| s.content.chars().count())
            .sum();
        assert_eq!(
            truncated.legend.chars().count(),
            rendered_truncated,
            "the gate must also cover the truncation hint the same line carries"
        );
    }

    #[test]
    fn flat_view_strips_default_registry_prefix() {
        let mut s = TuiState::new();
        s.view_mode = crate::tui::state::ViewMode::Flat;
        s.set_default_registry(Some("localhost:5000".to_string()));
        s.set_rows(vec![
            row("localhost:5000/acme/tool", ArtifactState::Installed),
            row("ghcr.io/other/tool", ArtifactState::Installed),
        ]);
        let m = frame(&s);
        // Default registry dropped for display…
        assert_eq!(m.rows[0].columns[0], "tool");
        assert_eq!(m.rows[0].namespace, format!("{:<w$}", "  acme", w = W_REPO - 4));
        // …but a non-default registry keeps its host.
        assert_eq!(m.rows[1].columns[0], "tool");
        assert_eq!(
            m.rows[1].namespace,
            format!("{:<w$}", "  ghcr.io/other", w = W_REPO - 4)
        );
    }

    #[test]
    fn flat_rows_from_different_roots_keep_what_tells_them_apart() {
        let mut s = TuiState::new();
        s.view_mode = crate::tui::state::ViewMode::Flat;
        s.set_default_registry(Some("localhost:5000".to_string()));
        s.set_rows(vec![
            row("localhost:5000/acme/tool", ArtifactState::Installed),
            row("ghcr.io/other/tool", ArtifactState::Installed),
        ]);
        let m = frame(&s);
        assert_ne!(
            (&m.rows[0].columns[0], &m.rows[0].namespace),
            (&m.rows[1].columns[0], &m.rows[1].namespace)
        );
    }

    #[test]
    fn frame_flat_view_drops_the_shared_namespace() {
        let mut s = TuiState::new();
        s.view_mode = crate::tui::state::ViewMode::Flat;
        s.set_rows(vec![row("reg/acme/tool", ArtifactState::Installed)]);
        let m = frame(&s);
        assert_eq!(m.rows.len(), 1);
        assert_eq!(
            m.rows[0].columns[0], "tool",
            "a lone row's namespace is shared by definition"
        );
        assert_eq!(m.rows[0].namespace, " ".repeat(W_REPO - 4));
    }

    // ── Step 3.4: tree frame spec tests ──────────────────────────────────────

    // Tree frame projects group rows with arrow glyph (▾/▸), indent, and
    // leaf rows with the bare label at non-zero depth.
    #[test]
    fn tree_frame_produces_group_rows_with_non_null_group_field() {
        let mut s = TuiState::new();
        s.view_mode = crate::tui::state::ViewMode::Flat;
        s.set_rows(vec![
            row("reg/acme/alpha", ArtifactState::Installed),
            row("reg/acme/beta", ArtifactState::NotInstalled),
        ]);
        s.set_default_registry(Some("reg".to_string()));
        // Switch to tree mode
        s.toggle_view_mode();
        assert_eq!(s.view_mode, crate::tui::state::ViewMode::Tree);
        // In tree mode the frame must include the "acme" group header row, so at
        // least one render row carries `group.is_some()`.
        let m = frame(&s);
        assert!(
            m.rows.iter().any(|r| r.group.is_some()),
            "tree frame must include at least one group row (group.is_some())"
        );
    }

    // Tree group rows must have non-zero indent for leaf children.
    // The indent is baked into `columns[0]` as two-space prefixes ("  " per depth
    // level), which is the canonical single representation of tree depth — the
    // `depth` field has been removed from `RenderRow` to eliminate the duplicate.
    #[test]
    fn tree_frame_leaves_have_nonzero_indent() {
        let mut s = TuiState::new();
        s.view_mode = crate::tui::state::ViewMode::Flat;
        s.set_rows(vec![row("reg/acme/alpha", ArtifactState::Installed)]);
        s.set_default_registry(Some("reg".to_string()));
        s.toggle_view_mode();
        assert_eq!(s.view_mode, crate::tui::state::ViewMode::Tree);
        let m = frame(&s);
        // Leaf rows must be indented (columns[0] starts with "  " — at least one
        // two-space indent level, since they are children of a group).
        let leaves: Vec<&RenderRow> = m.rows.iter().filter(|r| r.group.is_none()).collect();
        assert!(
            leaves.iter().all(|r| r.columns[0].starts_with("  ")),
            "leaf rows in tree view must be indented in columns[0]; cols: {:?}",
            leaves.iter().map(|r| r.columns[0].as_str()).collect::<Vec<_>>()
        );
    }

    // A deprecated leaf sets the deprecated flag in tree view too (parity with
    // the flat view's render_leaf), driving the trailing `†` column — without
    // injecting a glyph into the (indented, arrow-bearing) label cell.
    #[test]
    fn tree_frame_flags_deprecated_leaf() {
        let mut s = TuiState::new();
        s.view_mode = crate::tui::state::ViewMode::Flat;
        let mut dep = row("reg/acme/alpha", ArtifactState::NotInstalled);
        dep.deprecated = Some("use reg/acme/alpha-2".to_string());
        s.set_rows(vec![dep, row("reg/acme/beta", ArtifactState::NotInstalled)]);
        s.set_default_registry(Some("reg".to_string()));
        s.toggle_view_mode();
        assert_eq!(s.view_mode, crate::tui::state::ViewMode::Tree);
        let m = frame(&s);
        let leaves: Vec<&RenderRow> = m.rows.iter().filter(|r| r.group.is_none()).collect();
        assert!(
            leaves.iter().any(|r| r.deprecated && r.columns[0].contains("alpha")),
            "the deprecated leaf must set the flag; rows: {:?}",
            leaves
                .iter()
                .map(|r| (r.columns[0].as_str(), r.deprecated))
                .collect::<Vec<_>>()
        );
        // No leaf injects the glyph into the label cell.
        assert!(
            leaves.iter().all(|r| !r.columns[0].contains('†')),
            "no label cell carries the glyph; cols: {:?}",
            leaves.iter().map(|r| r.columns[0].as_str()).collect::<Vec<_>>()
        );
        assert!(
            leaves
                .iter()
                .filter(|r| r.columns[0].contains("beta"))
                .all(|r| !r.deprecated),
            "the non-deprecated leaf must not set the flag"
        );
    }

    // Tri-state mark: when no descendants are marked, the group's MarkState
    // must be None. When all are marked, it must be All. When some, Partial.
    #[test]
    fn tree_frame_group_mark_state_tri_state() {
        let mut s = TuiState::new();
        s.view_mode = crate::tui::state::ViewMode::Flat;
        s.set_rows(vec![
            row("reg/acme/alpha", ArtifactState::Installed),
            row("reg/acme/beta", ArtifactState::NotInstalled),
        ]);
        s.set_default_registry(Some("reg".to_string()));
        s.toggle_view_mode();
        assert_eq!(s.view_mode, crate::tui::state::ViewMode::Tree);

        // No marks → group must show MarkState::None
        let m_no_marks = frame(&s);
        let group_rows: Vec<&RenderRow> = m_no_marks.rows.iter().filter(|r| r.group.is_some()).collect();
        assert!(
            group_rows
                .iter()
                .all(|r| r.group.as_ref().unwrap().mark == MarkState::None),
            "no marks → group MarkState must be None"
        );

        // Mark all descendants
        s.toggle_mark_all_filtered();
        let m_all_marks = frame(&s);
        let group_rows_all: Vec<&RenderRow> = m_all_marks.rows.iter().filter(|r| r.group.is_some()).collect();
        assert!(
            group_rows_all
                .iter()
                .all(|r| r.group.as_ref().unwrap().mark == MarkState::All),
            "all descendants marked → group MarkState must be All"
        );

        // Mark only one → Partial
        s.clear_marks();
        s.marked.insert(0); // mark only alpha
        let m_partial = frame(&s);
        let group_rows_partial: Vec<&RenderRow> = m_partial.rows.iter().filter(|r| r.group.is_some()).collect();
        assert!(
            group_rows_partial
                .iter()
                .all(|r| r.group.as_ref().unwrap().mark == MarkState::Partial),
            "only one descendant marked → group MarkState must be Partial"
        );
    }

    // Group detail pane: when the selection is a group in tree mode,
    // group_detail_lines() is called and must return non-empty detail.
    #[test]
    fn tree_group_detail_pane_returns_non_empty_lines() {
        let mut s = TuiState::new();
        s.view_mode = crate::tui::state::ViewMode::Flat;
        s.set_rows(vec![
            row("reg/acme/alpha", ArtifactState::Installed),
            row("reg/acme/beta", ArtifactState::NotInstalled),
        ]);
        s.set_default_registry(Some("reg".to_string()));
        s.toggle_view_mode();
        assert_eq!(s.view_mode, crate::tui::state::ViewMode::Tree);
        // Manually select position 0 (expected to be the "acme" group)
        s.selected = 0;
        // When the selection is a group, frame() routes to group_detail_lines().
        let m = frame(&s);
        if s.selected_is_group() {
            assert!(
                !m.detail.is_empty(),
                "group detail pane must return non-empty lines when a group is selected"
            );
        }
    }

    /// The group summary counts `Pending` rows like every other state.
    #[test]
    fn tree_group_detail_counts_pending_rows() {
        let mut s = TuiState::new();
        s.view_mode = crate::tui::state::ViewMode::Flat;
        s.set_rows(vec![
            row("reg/acme/alpha", ArtifactState::Installed),
            row("reg/acme/beta", ArtifactState::Pending),
        ]);
        s.set_default_registry(Some("reg".to_string()));
        s.toggle_view_mode();
        s.selected = 0;
        assert!(s.selected_is_group(), "row 0 is the group");

        let lines = group_detail_lines(&s, &s.flattened());
        assert!(
            lines.contains(&DetailLine::MetaEntry {
                label: "Pending:",
                value: "1".to_string(),
            }),
            "the pending row is counted: {lines:?}"
        );
    }

    // SEC-W1: the group detail pane draws the selected node's key. At depth 0
    // that key is the group's ROOT KEY, and a registry root's root key is
    // tagged — so drawing it raw put `alias:acme/ghcr.io/acme` on the first
    // frame of a real session, falsifying `RowSource::root_key`'s "a tagged
    // key must never be displayed" and `registry_label`'s "can never leak to
    // the screen through it". Routing through `registry_label` is what makes
    // both true.
    #[test]
    fn tree_group_detail_identifier_never_shows_a_tagged_root_key() {
        let sourced = |repo: &str| TuiRow {
            source: RowSource::Alias {
                alias: "acme".to_string(),
                locator: "ghcr.io/acme".to_string(),
            },
            ..row(repo, ArtifactState::Installed)
        };
        let mut s = TuiState::new();
        s.view_mode = crate::tui::state::ViewMode::Tree;
        s.set_rows(vec![
            sourced("ghcr.io/acme/skills/alpha"),
            sourced("ghcr.io/acme/skills/beta"),
        ]);
        s.set_registry_order(vec!["alias:acme/ghcr.io/acme".into(), "locator:ghcr.io/other".into()]);
        s.set_registry_locators(vec!["ghcr.io/acme".into(), "ghcr.io/other".into()]);
        s.set_registry_labels(
            [("alias:acme/ghcr.io/acme".to_string(), "acme (ghcr.io/acme)".to_string())]
                .into_iter()
                .collect(),
        );
        // Position 0 is the registry root — the node whose key carries the tag.
        s.selected = 0;
        assert!(s.selected_is_group(), "position 0 must be the registry-root group");

        let identifier = frame(&s)
            .detail
            .iter()
            .find_map(|l| match l {
                DetailLine::Identifier(v) => Some(v.clone()),
                _ => None,
            })
            .expect("the group detail pane always opens with an Identifier line");
        assert_eq!(
            identifier, "acme (ghcr.io/acme)",
            "the registry root's Identifier must be its display label"
        );
        assert!(
            !identifier.contains("alias:") && !identifier.contains("locator:"),
            "no internal root-key tag may reach the screen: {identifier:?}"
        );
    }

    // Group-row col 3 must show the status glyph for rollup.worst(), NOT a
    // second copy of the rollup label. For an unmarked group, no mark prefix.
    // For a marked group (all descendants), the mark glyph prefixes it.
    #[test]
    fn tree_group_col3_shows_status_glyph_not_rollup_label() {
        let mut s = TuiState::new();
        s.view_mode = crate::tui::state::ViewMode::Flat;
        s.set_rows(vec![
            row("reg/acme/alpha", ArtifactState::Installed),
            row("reg/acme/beta", ArtifactState::Installed),
        ]);
        s.set_default_registry(Some("reg".to_string()));
        s.toggle_view_mode();

        // Unmarked group: col 3 must be "✓ installed" (rollup.worst() = Installed),
        // NOT the rollup label like "2/2 installed".
        let m_unmarked = frame(&s);
        let group_row = m_unmarked
            .rows
            .iter()
            .find(|r| r.group.is_some())
            .expect("must have a group row");
        assert_eq!(
            group_row.columns[5], "✓ installed",
            "unmarked group col 3 must be the status glyph, not the rollup label; got: {:?}",
            group_row.columns[5]
        );
        // Col 3 must NOT contain the rollup label format.
        assert!(
            !group_row.columns[5].contains('/'),
            "col 3 must not contain the rollup label fraction; got: {:?}",
            group_row.columns[5]
        );

        // All-marked group: col 3 must include the mark glyph prefix.
        s.toggle_mark_all_filtered();
        let m_marked = frame(&s);
        let group_row_marked = m_marked
            .rows
            .iter()
            .find(|r| r.group.is_some())
            .expect("must have a group row");
        assert!(
            group_row_marked.columns[5].starts_with('▣'),
            "all-marked group col 3 must start with the ▣ mark glyph; got: {:?}",
            group_row_marked.columns[5]
        );
        assert!(
            group_row_marked.columns[5].contains("installed"),
            "all-marked group col 3 must still show the status label; got: {:?}",
            group_row_marked.columns[5]
        );
    }

    // C1.5: A partial-marked group and a fully-marked group must render different
    // leftmost-column glyphs. `draw()` consumes `GroupRow.mark` (the tri-state)
    // for the leftmost column, not the binary `r.marked` field.
    #[test]
    fn draw_leftmost_col_partial_vs_full_group_mark_differ() {
        let mut s = TuiState::new();
        s.view_mode = crate::tui::state::ViewMode::Flat;
        s.set_rows(vec![
            row("reg/acme/alpha", ArtifactState::Installed),
            row("reg/acme/beta", ArtifactState::Installed),
        ]);
        s.set_default_registry(Some("reg".to_string()));
        s.toggle_view_mode();

        // Mark only one leaf → Partial
        s.marked.insert(0);
        let m_partial = frame(&s);
        let group_partial = m_partial
            .rows
            .iter()
            .find(|r| r.group.is_some())
            .expect("must have a group row");
        assert_eq!(
            group_partial.group.as_ref().unwrap().mark,
            MarkState::Partial,
            "one-of-two marked must be Partial"
        );

        // Mark both leaves → All
        s.marked.insert(1);
        let m_all = frame(&s);
        let group_all = m_all
            .rows
            .iter()
            .find(|r| r.group.is_some())
            .expect("must have a group row");
        assert_eq!(
            group_all.group.as_ref().unwrap().mark,
            MarkState::All,
            "both marked must be All"
        );

        // The two MarkState values must be distinct — the leftmost glyph differs.
        assert_ne!(
            group_partial.group.as_ref().unwrap().mark,
            group_all.group.as_ref().unwrap().mark,
            "Partial and All groups must differ in mark state (leftmost glyph)"
        );
    }

    // ── C-2 sanitize_member_label ─────────────────────────────────────────────
    //
    // Each test row corresponds to one row in the C-2 contract table: control
    // chars, bidi overrides/isolates, and zero-width chars are stripped before
    // a raw member label reaches the terminal.

    /// Helper: assert no control chars, no bidi overrides/isolates, no zero-width
    /// code points in the sanitized output.
    fn assert_clean(output: &str, input_desc: &str) {
        for ch in output.chars() {
            assert!(
                !ch.is_control(),
                "C-2 invariant: sanitized output must not contain control chars; \
                 input={input_desc:?}, output={output:?}, offending char={ch:?} (U+{:04X})",
                ch as u32
            );
            // Bidi override / isolate block: U+202A–U+202E, U+2066–U+2069
            let cp = ch as u32;
            assert!(
                !(0x202A..=0x202E).contains(&cp) && !(0x2066..=0x2069).contains(&cp),
                "C-2 invariant: bidi override/isolate stripped; \
                 input={input_desc:?}, offending char=U+{cp:04X}"
            );
            // Zero-width: ZWSP U+200B, BOM U+FEFF, ZWNJ U+200C, ZWJ U+200D
            assert!(
                !matches!(cp, 0x200B | 0x200C | 0x200D | 0xFEFF),
                "C-2 invariant: zero-width code point stripped; \
                 input={input_desc:?}, offending char=U+{cp:04X}"
            );
        }
    }

    #[test]
    fn sanitize_plain_ascii_passes_through() {
        // C-2 row 1: plain ASCII must survive unchanged.
        let out = sanitize_member_label("hello");
        assert_eq!(out, "hello", "plain ASCII must pass through unchanged");
        assert_clean(&out, "hello");
    }

    #[test]
    fn sanitize_strips_c0_control_and_bel() {
        // C-2 row 2: C0 (U+0000) and BEL (U+0007) stripped → "abc".
        let out = sanitize_member_label("a\x00b\x07c");
        assert_eq!(out, "abc", "C0 NUL + BEL must be stripped");
        assert_clean(&out, "C0+BEL");
    }

    #[test]
    fn sanitize_strips_c1_control() {
        // C-2 row 3: C1 control (U+009F) stripped → "ab".
        let out = sanitize_member_label("a\u{009F}b");
        assert_eq!(out, "ab", "C1 control must be stripped");
        assert_clean(&out, "C1");
    }

    #[test]
    fn sanitize_strips_ansi_csi_escape_sequences() {
        // C-2 row 4: ANSI/CSI → "\x1b[31m" prefix and "\x1b[0m" suffix stripped,
        // leaving only the visible text "red".
        let out = sanitize_member_label("\x1b[31mred\x1b[0m");
        assert_eq!(out, "red", "ANSI/CSI escape sequences must be stripped");
        assert_clean(&out, "ANSI/CSI");
    }

    #[test]
    fn sanitize_strips_rtl_override_bidi() {
        // C-2 row 5: RTL override U+202E stripped → "ab".
        let out = sanitize_member_label("a\u{202E}b");
        assert_eq!(out, "ab", "RTL override U+202E must be stripped");
        assert_clean(&out, "RTL override U+202E");
    }

    #[test]
    fn sanitize_strips_zwsp_and_bom() {
        // C-2 row 6: ZWSP U+200B and BOM U+FEFF stripped → "abc".
        let out = sanitize_member_label("a\u{200B}b\u{FEFF}c");
        assert_eq!(out, "abc", "ZWSP + BOM must be stripped");
        assert_clean(&out, "ZWSP+BOM");
    }

    #[test]
    fn sanitize_strips_bidi_isolates() {
        // C-2 row 7: LRI U+2066 and PDI U+2069 stripped → "ab".
        let out = sanitize_member_label("a\u{2066}b\u{2069}");
        assert_eq!(out, "ab", "bidi isolates U+2066/U+2069 must be stripped");
        assert_clean(&out, "bidi isolates");
    }

    // ── T1: individual bidi embedding / isolate coverage ──────────────────────
    //
    // C-2 row 5 / row 7 tested a single representative; T1 covers every
    // code point in the ranges individually so the strip-set is fully validated.

    #[test]
    fn sanitize_strips_bidi_embedding_u202a() {
        // U+202A LEFT-TO-RIGHT EMBEDDING
        let out = sanitize_member_label("a\u{202A}b");
        assert_eq!(out, "ab", "U+202A LRE must be stripped");
        assert_clean(&out, "U+202A");
    }

    #[test]
    fn sanitize_strips_bidi_embedding_u202b() {
        // U+202B RIGHT-TO-LEFT EMBEDDING
        let out = sanitize_member_label("a\u{202B}b");
        assert_eq!(out, "ab", "U+202B RLE must be stripped");
        assert_clean(&out, "U+202B");
    }

    #[test]
    fn sanitize_strips_bidi_embedding_u202c() {
        // U+202C POP DIRECTIONAL FORMATTING
        let out = sanitize_member_label("a\u{202C}b");
        assert_eq!(out, "ab", "U+202C PDF must be stripped");
        assert_clean(&out, "U+202C");
    }

    #[test]
    fn sanitize_strips_bidi_embedding_u202d() {
        // U+202D LEFT-TO-RIGHT OVERRIDE
        let out = sanitize_member_label("a\u{202D}b");
        assert_eq!(out, "ab", "U+202D LRO must be stripped");
        assert_clean(&out, "U+202D");
    }

    #[test]
    fn sanitize_strips_bidi_isolate_u2067() {
        // U+2067 RIGHT-TO-LEFT ISOLATE
        let out = sanitize_member_label("a\u{2067}b");
        assert_eq!(out, "ab", "U+2067 RLI must be stripped");
        assert_clean(&out, "U+2067");
    }

    #[test]
    fn sanitize_strips_bidi_isolate_u2068() {
        // U+2068 FIRST STRONG ISOLATE
        let out = sanitize_member_label("a\u{2068}b");
        assert_eq!(out, "ab", "U+2068 FSI must be stripped");
        assert_clean(&out, "U+2068");
    }

    #[test]
    fn sanitize_100k_char_input_does_not_panic() {
        // C-2 row 8: 100 000-char input returns without panic.
        // The sanitizer must not be O(n²) and must not truncate (width clamping
        // is later `fit()`'s job, not the sanitizer's).
        let big = "x".repeat(100_000);
        let out = sanitize_member_label(&big);
        // Must have processed every character (no truncation by sanitizer).
        assert_eq!(
            out.chars().count(),
            100_000,
            "sanitizer must not truncate; truncation is fit()'s job"
        );
        assert_clean(&out, "100k 'x'");
    }

    #[test]
    fn sanitize_path_traversal_like_name_passes_through() {
        // C-2 row 9: path-traversal-like names are NOT a display threat;
        // the data boundary (SkillName::parse in the resolver) rejects them for
        // install. At display time they pass through unchanged.
        let out = sanitize_member_label("../etc/passwd");
        assert_eq!(out, "../etc/passwd", "path-traversal name passes through at display");
        assert_clean(&out, "../etc/passwd");
    }

    // C5: Hint tiers are view-mode-aware.
    // In tree mode: `t tree` and `→/← expand/collapse` both appear.
    // In flat mode: `t tree` appears, but `→/←` / `expand` are ABSENT (those keys
    //   are inert in flat mode and must not be advertised).
    #[test]
    fn hint_tiers_are_view_mode_aware() {
        let mut s = TuiState::new();
        s.view_mode = crate::tui::state::ViewMode::Flat;
        s.set_rows(vec![row("reg/acme/alpha", ArtifactState::Installed)]);
        s.set_default_registry(Some("reg".to_string()));

        // ── Flat mode (default) ───────────────────────────────────────────────
        assert_eq!(s.view_mode, crate::tui::state::ViewMode::Flat);
        let m_flat = frame(&s);
        let widest_flat = &m_flat.hint_tiers[0];
        // `t tree` always present.
        assert!(
            widest_flat.contains("t tree"),
            "flat: widest tier must contain 't tree'; tier: {widest_flat:?}"
        );
        // `→/←` / `expand` must NOT appear in flat mode.
        assert!(
            !widest_flat.contains("expand"),
            "flat: widest tier must NOT contain 'expand' (inert key); tier: {widest_flat:?}"
        );
        assert!(
            m_flat.hint_tiers.iter().all(|t| !t.contains("expand")),
            "flat: NO tier must contain 'expand'; tiers: {:?}",
            m_flat.hint_tiers
        );
        // `z` fold is inert in flat mode and must not be advertised.
        assert!(
            m_flat.hint_tiers.iter().all(|t| !t.contains("z fold")),
            "flat: NO tier must contain 'z fold'; tiers: {:?}",
            m_flat.hint_tiers
        );

        // ── Tree mode ──────────────────────────────────────────────────────────
        s.toggle_view_mode();
        let m_tree = frame(&s);
        let widest_tree = &m_tree.hint_tiers[0];
        // `t tree` always present.
        assert!(
            widest_tree.contains("t tree"),
            "tree: widest tier must contain 't tree'; tier: {widest_tree:?}"
        );
        // `z` fold must be advertised in tree mode. (`→/←` expand/collapse is
        // deliberately NOT advertised — arrow keys on a tree are a convention
        // users try unprompted, and the hint line is reserved for what is not
        // guessable. It stays documented in `?`.)
        assert!(
            widest_tree.contains("z fold"),
            "tree: widest tier must contain 'z fold'; tier: {widest_tree:?}"
        );
        // At least two tiers must mention "t tree".
        let tiers_with_tree = m_tree.hint_tiers.iter().filter(|t| t.contains("t tree")).count();
        assert!(
            tiers_with_tree >= 2,
            "tree: at least two hint tiers must contain 't tree'; tiers: {:?}",
            m_tree.hint_tiers
        );
    }
}

// ── P2 Specify tests — C-1 bundle-leaf arrow glyph ───────────────────────────
//
// These tests encode contract C-1 from plan_tui_member_nodes.
// They MUST compile. They will pass only after P3 implements the bundle-leaf
// glyph branch in `tree_render_rows`.
#[cfg(test)]
mod p2_render_member_node_tests {
    use super::*;
    use crate::tui::state::{ArtifactState, TuiRow, TuiState, ViewMode};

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

    fn skill_tui_row(repo: &str) -> TuiRow {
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
            state: ArtifactState::Installed,
            source: RowSource::Unattributed,
        }
    }

    // C-1: bundle leaf collapsed=true renders `▸ ` prefix in the repo column
    // (after stripping leading indent spaces). F4: UTF-8 only, no ASCII fallback.

    #[test]
    fn c1_bundle_leaf_arrow_glyph_collapsed_shows_right_arrow() {
        // Directly call tree_render_rows on a synthetic state containing a
        // collapsed bundle leaf at depth 0 (no group above it).
        let mut s = TuiState::new();
        s.view_mode = crate::tui::state::ViewMode::Flat;
        // Use a no-default-registry setup so the bundle leaf is at depth 0.
        s.set_rows(vec![bundle_tui_row("acme/bundle-x")]);
        s.toggle_view_mode();
        assert_eq!(s.view_mode, ViewMode::Tree);

        let flat = s.flattened();
        let render_rows = tree_render_rows(&s, &flat);

        // Find the leaf row (non-group).
        let leaf_row = render_rows.iter().find(|r| r.group.is_none());
        assert!(leaf_row.is_some(), "C-1: must have at least one leaf render row");
        let repo_col = &leaf_row.unwrap().columns[0];
        // F4: collapsed bundle leaf must render the UTF-8 ▸ glyph (same as groups).
        let trimmed = repo_col.trim_start();
        assert!(
            trimmed.starts_with('▸'),
            "C-1: collapsed bundle leaf must render ▸ arrow prefix; got: {repo_col:?}"
        );
    }

    #[test]
    fn c1_bundle_leaf_arrow_glyph_expanded_shows_down_arrow() {
        // A bundle leaf that IS in expanded_bundles must show ▾.
        let mut s = TuiState::new();
        s.view_mode = crate::tui::state::ViewMode::Flat;
        s.set_rows(vec![bundle_tui_row("acme/bundle-x")]);
        s.toggle_view_mode();
        assert_eq!(s.view_mode, ViewMode::Tree);

        // Seed expanded_bundles so the leaf is "expanded" (collapsed = false).
        // F3: key = full bundle repo. "acme/bundle-x" has no default_registry,
        // so the full repo IS "acme/bundle-x".
        s.expanded_bundles.insert("acme/bundle-x".to_string());

        let flat = s.flattened();
        let render_rows = tree_render_rows(&s, &flat);

        let leaf_row = render_rows.iter().find(|r| r.group.is_none());
        assert!(leaf_row.is_some(), "C-1: must have at least one leaf render row");
        let repo_col = &leaf_row.unwrap().columns[0];
        let trimmed = repo_col.trim_start();
        // F4: expanded bundle leaf must render the UTF-8 ▾ glyph.
        assert!(
            trimmed.starts_with('▾'),
            "C-1: expanded bundle leaf must render ▾ arrow prefix; got: {repo_col:?}"
        );
    }

    #[test]
    fn c1_non_bundle_leaf_has_no_arrow_prefix() {
        // A non-bundle leaf must NOT have a leading arrow. The prefix must be
        // byte-identical to indent + label (no ▸/▾/>/v insertion).
        let mut s = TuiState::new();
        s.view_mode = crate::tui::state::ViewMode::Flat;
        s.set_rows(vec![skill_tui_row("acme/my-skill")]);
        s.toggle_view_mode();
        assert_eq!(s.view_mode, ViewMode::Tree);

        let flat = s.flattened();
        let render_rows = tree_render_rows(&s, &flat);

        let leaf_row = render_rows.iter().find(|r| r.group.is_none());
        assert!(leaf_row.is_some(), "C-1: must have at least one leaf render row");
        let repo_col = &leaf_row.unwrap().columns[0];
        let trimmed = repo_col.trim_start();
        // F4: Must NOT start with the UTF-8 arrow glyphs used by bundle leaves.
        assert!(
            !trimmed.starts_with('▸') && !trimmed.starts_with('▾'),
            "C-1: non-bundle leaf must NOT have an arrow prefix; got: {repo_col:?}"
        );
    }

    // C-1: Directly test the DisplayRow → RenderRow mapping for a synthetic
    // collapsed bundle Leaf, bypassing state.flattened().
    // This test exercises the render arm directly via tree_render_rows on a state
    // we craft to contain a bundle leaf in its flattened output.

    #[test]
    fn c1_bundle_leaf_and_non_bundle_leaf_prefix_differ() {
        // Bundle + non-bundle side-by-side in the same tree.
        // After P3: the bundle leaf gets an arrow, the non-bundle leaf does not.
        let mut s = TuiState::new();
        s.view_mode = crate::tui::state::ViewMode::Flat;
        s.set_rows(vec![
            bundle_tui_row("reg/acme/bundle-x"),
            skill_tui_row("reg/acme/my-skill"),
        ]);
        s.set_default_registry(Some("reg".to_string()));
        s.toggle_view_mode();
        assert_eq!(s.view_mode, ViewMode::Tree);

        let flat = s.flattened();
        let render_rows = tree_render_rows(&s, &flat);

        // Gather leaf rows (non-group).
        let leaf_rows: Vec<&RenderRow> = render_rows.iter().filter(|r| r.group.is_none()).collect();
        assert!(
            leaf_rows.len() >= 2,
            "C-1: must have at least 2 leaf render rows; rows={leaf_rows:?}"
        );

        // F4: At least one leaf must have the UTF-8 arrow prefix (the bundle leaf).
        let any_has_arrow = leaf_rows.iter().any(|r| {
            let t = r.columns[0].trim_start();
            t.starts_with('▸') || t.starts_with('▾')
        });
        // At least one leaf must NOT have an arrow prefix (the skill leaf).
        let any_no_arrow = leaf_rows.iter().any(|r| {
            let t = r.columns[0].trim_start();
            !t.starts_with('▸') && !t.starts_with('▾')
        });

        assert!(
            any_has_arrow,
            "C-1/F4: at least one leaf must have a UTF-8 ▸/▾ arrow prefix (the bundle leaf); rows={:?}",
            leaf_rows.iter().map(|r| r.columns[0].as_str()).collect::<Vec<_>>()
        );
        assert!(
            any_no_arrow,
            "C-1: at least one leaf must have NO arrow prefix (the skill leaf)"
        );
    }
}

// ── Multi-registry render projection + RegistryHealth status line ──────────
//
// These tests synthesize a multi-registry TuiState and assert the RenderModel
// produced by `frame()`: two registry root rows in tree view, registry-root
// elision in single-registry mode, and the RegistryHealth (offline / truncated)
// status-line composition.
#[cfg(test)]
mod spec_multi_registry_render_tests {
    use super::*;
    use crate::tui::state::{ArtifactState, RegistryHealth, TuiRow, TuiState, ViewMode};

    fn row_with_reg(registry: &str, repository: &str, state: ArtifactState) -> TuiRow {
        TuiRow {
            oci: crate::catalog::OciMeta::default(),
            kind: "skill".to_string(),
            registry: registry.to_string(),
            repository: repository.to_string(),
            index_path: None,
            repo: format!("{registry}/{repository}"),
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

    // AC L1: 2-registry tree view → RenderModel has 2 registry root rows (group rows).
    // Proves multi-registry tree projection end-to-end (headlessly), including
    // F13 precedence ordering and the D-EMPTY gate (multi_registry = default_registry.is_none()
    // && !registry_order.is_empty() — both conditions must hold for registry roots to appear).
    #[test]
    fn spec_frame_two_registry_tree_yields_two_registry_root_rows() {
        let mut s = TuiState::new();
        s.view_mode = crate::tui::state::ViewMode::Flat;
        s.set_rows(vec![
            row_with_reg("ghcr.io/acme", "skill-a", ArtifactState::NotInstalled),
            row_with_reg("ghcr.io/other", "skill-b", ArtifactState::NotInstalled),
        ]);
        // Multi-registry → no elision (default_registry stays None)
        assert!(
            s.default_registry.is_none(),
            "precondition: no elision for 2-registry set"
        );
        // SPEC-W1 / GAP-1: set_registry_order activates the F13/D-EMPTY gate
        // (multi_registry = default_registry.is_none() && !registry_order.is_empty()).
        // Without this call the gate is false and registry roots would not appear
        // in F13 precedence order (the old test missed this path).
        s.set_registry_order(vec!["ghcr.io/acme".into(), "ghcr.io/other".into()]);
        // Switch to tree view to exercise the registry-grouped tree projection
        s.toggle_view_mode();
        assert_eq!(s.view_mode, ViewMode::Tree);
        let m = frame(&s);
        // Two registry roots must appear as group rows in the RenderModel.
        let group_rows: Vec<_> = m.rows.iter().filter(|r| r.group.is_some()).collect();
        assert!(
            group_rows.len() >= 2,
            "2-registry tree must render at least 2 group rows (one per registry root); got {} group rows",
            group_rows.len()
        );
        // The group labels must include the two registry names
        let group_labels: Vec<&str> = group_rows.iter().map(|r| r.columns[0].trim()).collect();
        assert!(
            group_labels.iter().any(|l| l.contains("ghcr.io/acme")),
            "ghcr.io/acme registry root must appear in rendered rows; got: {group_labels:?}"
        );
        assert!(
            group_labels.iter().any(|l| l.contains("ghcr.io/other")),
            "ghcr.io/other registry root must appear in rendered rows; got: {group_labels:?}"
        );
        // F13 / SPEC-W1: ghcr.io/acme is first in registry_order, so its group row
        // must appear before ghcr.io/other in the rendered output.
        let first_group_label = group_labels[0];
        assert!(
            first_group_label.contains("ghcr.io/acme"),
            "F13: ghcr.io/acme (first in registry_order) must be the first group row; got: {first_group_label:?}"
        );
    }

    // D-EMPTY: a registry declared in registry_order but with zero matching rows
    // still renders a 0/0 group root in tree mode (so the user knows the registry
    // was resolved even when empty).
    #[test]
    fn spec_frame_empty_registry_in_order_renders_zero_zero_group_root() {
        let mut s = TuiState::new();
        s.view_mode = crate::tui::state::ViewMode::Flat;
        // No rows from "ghcr.io/empty"; one row from another registry.
        s.set_rows(vec![row_with_reg(
            "ghcr.io/acme",
            "skill-a",
            ArtifactState::NotInstalled,
        )]);
        // D-EMPTY gate: both conditions must hold — no elision AND non-empty order.
        // "ghcr.io/empty" has zero matching rows; it must still get a group root.
        s.set_registry_order(vec!["ghcr.io/empty".into(), "ghcr.io/acme".into()]);
        s.toggle_view_mode();
        assert_eq!(s.view_mode, ViewMode::Tree);
        let m = frame(&s);
        let group_rows: Vec<_> = m.rows.iter().filter(|r| r.group.is_some()).collect();
        let group_labels: Vec<&str> = group_rows.iter().map(|r| r.columns[0].trim()).collect();
        // "ghcr.io/empty" must appear as a group root despite having zero rows.
        assert!(
            group_labels.iter().any(|l| l.contains("ghcr.io/empty")),
            "D-EMPTY: a registry with zero rows must still render a group root; group_labels: {group_labels:?}"
        );
        // Verify the empty registry group shows a 0/0 rollup (Tag column).
        let empty_group = group_rows
            .iter()
            .find(|r| r.columns[0].contains("ghcr.io/empty"))
            .expect("ghcr.io/empty group row must exist");
        assert_eq!(
            empty_group.columns[2].trim(),
            "0/0",
            "D-EMPTY: empty registry group must show 0/0 rollup; got: {:?}",
            empty_group.columns[2]
        );
    }

    // AC L1: 1-registry tree view → 0 registry root rows (registry root is elided).
    #[test]
    fn spec_frame_single_registry_tree_yields_zero_registry_root_rows() {
        let mut s = TuiState::new();
        s.view_mode = crate::tui::state::ViewMode::Flat;
        s.set_rows(vec![
            row_with_reg("registry.example", "acme/alpha", ArtifactState::NotInstalled),
            row_with_reg("registry.example", "acme/beta", ArtifactState::NotInstalled),
        ]);
        // Single registry → elide (default_registry = Some(primary))
        s.set_default_registry(Some("registry.example".to_string()));
        s.toggle_view_mode();
        assert_eq!(s.view_mode, ViewMode::Tree);
        let m = frame(&s);
        // No row should have "registry.example" as its group label
        let registry_root_rows: Vec<_> = m
            .rows
            .iter()
            .filter(|r| r.group.is_some() && r.columns[0].contains("registry.example"))
            .collect();
        assert!(
            registry_root_rows.is_empty(),
            "single-registry (elided) tree must have no 'registry.example' registry root row; got: {registry_root_rows:?}"
        );
    }

    // C6 / D-DEGRADE: registry_health.offline non-empty → status line names offline registry.
    #[test]
    fn spec_frame_offline_registry_appears_in_status_line() {
        let mut s = TuiState::new();
        s.view_mode = crate::tui::state::ViewMode::Flat;
        s.set_rows(vec![]);
        s.registry_health = RegistryHealth {
            offline: vec!["ghcr.io/acme".to_string()],
            truncated: vec![],
            filtered: vec![],
        };
        let m = frame(&s);
        assert!(
            m.status.contains("ghcr.io/acme"),
            "status line must name the offline registry 'ghcr.io/acme'; got: {:?}",
            m.status
        );
    }

    // C6 / D-DEGRADE: all registries offline → status line indicates all-offline.
    #[test]
    fn spec_frame_all_registries_offline_status_message() {
        let mut s = TuiState::new();
        s.view_mode = crate::tui::state::ViewMode::Flat;
        s.set_rows(vec![]);
        s.registry_health = RegistryHealth {
            offline: vec!["ghcr.io/acme".to_string(), "ghcr.io/other".to_string()],
            truncated: vec![],
            filtered: vec![],
        };
        let m = frame(&s);
        // When all registries are offline, the status must signal it
        assert!(
            m.status.to_lowercase().contains("offline"),
            "status line must indicate offline state when all registries are offline; got: {:?}",
            m.status
        );
    }

    // C6: registry_health.truncated non-empty → status line mentions truncation.
    #[test]
    fn spec_frame_truncated_registry_appears_in_status_line() {
        let mut s = TuiState::new();
        s.view_mode = crate::tui::state::ViewMode::Flat;
        s.set_rows(vec![]);
        s.registry_health = RegistryHealth {
            offline: vec![],
            truncated: vec!["ghcr.io/other".to_string()],
            filtered: vec![],
        };
        let m = frame(&s);
        assert!(
            m.status.contains("ghcr.io/other"),
            "status line must name the truncated registry; got: {:?}",
            m.status
        );
    }

    // H5: registry_health.filtered non-empty → status line names the source and
    // says why it is showing nothing. This is the whole point of the field: the
    // CLI emits that reason as a `tracing::warn!`, which in an alt-screen
    // session goes to `$GRIM_HOME/tui.log` and is never seen. Without this
    // clause a TUI user with a mis-aimed filter has a 0/0 root and no reason.
    #[test]
    fn spec_frame_filtered_registry_appears_in_status_line() {
        let mut s = TuiState::new();
        s.view_mode = crate::tui::state::ViewMode::Flat;
        s.set_rows(vec![]);
        s.registry_health = RegistryHealth {
            offline: vec![],
            truncated: vec![],
            filtered: vec!["ghcr.io/acme".to_string()],
        };
        let m = frame(&s);
        assert!(
            m.status.contains("ghcr.io/acme"),
            "status line must name the filtered registry; got: {:?}",
            m.status
        );
        assert!(
            m.status.contains("filtered"),
            "status line must say the rows are missing because of a filter; got: {:?}",
            m.status
        );
    }

    // H5: the third clause composes with the other two in the established
    // `a · b` style, and never displaces them.
    #[test]
    fn spec_frame_all_three_health_clauses_compose() {
        let mut s = TuiState::new();
        s.view_mode = crate::tui::state::ViewMode::Flat;
        s.set_rows(vec![]);
        s.registry_health = RegistryHealth {
            offline: vec!["ghcr.io/down".to_string()],
            truncated: vec!["ghcr.io/big".to_string()],
            filtered: vec!["ghcr.io/acme".to_string()],
        };
        let m = frame(&s);
        assert_eq!(
            m.status, "offline: ghcr.io/down · truncated: ghcr.io/big · filtered: ghcr.io/acme",
            "all three clauses compose in declaration order"
        );
    }

    // AC F11: mark-cascade on a registry root (multi-registry tree) materializes
    // all descendant leaf indices into `marked`.
    //
    // This complements the existing single-registry cascade test. The registry
    // root is a group node in the multi-registry tree; marking it must cascade
    // to all descendants across both registries when multiple roots share the
    // same multi-registry tree.
    #[test]
    fn spec_mark_cascade_on_registry_root_marks_all_descendants() {
        let mut s = TuiState::new();
        s.view_mode = crate::tui::state::ViewMode::Flat;
        s.set_rows(vec![
            row_with_reg("ghcr.io/acme", "alpha", ArtifactState::NotInstalled),
            row_with_reg("ghcr.io/acme", "beta", ArtifactState::Installed),
        ]);
        // No elision — 2 registries (even if same here, the point is a group root exists)
        assert!(s.marked.is_empty(), "precondition: no marks");
        s.toggle_view_mode(); // → Tree mode
        s.selected = 0; // position 0 should be the "ghcr.io/acme" registry root
        assert!(s.selected_is_group(), "position 0 must be a group (registry root)");
        s.toggle_mark_selected();
        assert!(
            !s.marked.is_empty(),
            "marking the registry root group must cascade to descendant leaves"
        );
        assert!(
            s.marked.contains(&0) && s.marked.contains(&1),
            "both descendant rows (0 and 1) must be marked after registry-root cascade; marked: {:?}",
            s.marked
        );
    }

    // Edge 5/14: selection anchor fallback when anchor registry is absent after reload.
    // After a reload that removes one registry, the anchor should fall back to the
    // first visible row of the next registry root in precedence order.
    #[test]
    fn spec_selection_anchor_fallback_when_registry_absent_after_reload() {
        let mut s = TuiState::new();
        s.view_mode = crate::tui::state::ViewMode::Flat;
        // Initial state: 2 registries, cursor on something in the first registry
        s.set_rows(vec![
            row_with_reg("ghcr.io/acme", "skill-a", ArtifactState::NotInstalled),
            row_with_reg("ghcr.io/other", "skill-b", ArtifactState::NotInstalled),
        ]);
        s.toggle_view_mode(); // → Tree
        // Move selection to the first leaf (ghcr.io/acme registry)
        s.selected = 1; // position 1 should be the leaf under ghcr.io/acme
        // Simulate reload that removes ghcr.io/acme entirely
        s.set_rows(vec![row_with_reg(
            "ghcr.io/other",
            "skill-b",
            ArtifactState::NotInstalled,
        )]);
        // After reload, the anchor (ghcr.io/acme) is absent.
        // The cursor must fall back to the first visible row of ghcr.io/other.
        let flat = s.flattened();
        let first_visible_idx = 0;
        assert_eq!(
            s.selected,
            first_visible_idx,
            "selection must fall back to the first visible row when anchor registry is absent; \
             got selected={}, flattened length={}",
            s.selected,
            flat.len()
        );
    }

    // A: flat multi-registry view → show_registry_column true, rows carry
    // registry label, Repo cell shortened to registry-relative `repository`.
    #[test]
    fn spec_flat_multi_registry_shows_registry_column() {
        let mut s = TuiState::new();
        s.view_mode = crate::tui::state::ViewMode::Flat;
        s.set_rows(vec![
            row_with_reg("ghcr.io/acme", "skill-a", ArtifactState::Installed),
            row_with_reg("ghcr.io/other", "skill-b", ArtifactState::NotInstalled),
        ]);
        // Multi-registry: no elision, two entries in registry_order.
        s.set_registry_order(vec!["ghcr.io/acme".into(), "ghcr.io/other".into()]);
        // Flat view (default after TuiState::new).
        assert_eq!(s.view_mode, ViewMode::Flat);
        let m = frame(&s);

        assert!(
            m.show_registry_column,
            "flat multi-registry must set show_registry_column"
        );
        // Repo cell must be the registry-relative path only.
        assert_eq!(
            m.rows[0].columns[0].trim(),
            fit("skill-a", W_REPO).trim(),
            "Repo cell must be registry-relative (no host prefix)"
        );
        assert_eq!(
            m.rows[1].columns[0].trim(),
            fit("skill-b", W_REPO).trim(),
            "Repo cell for second registry must be registry-relative"
        );
        // Each row must carry its registry label (URL fallback — no alias set).
        assert_eq!(
            m.rows[0].registry.as_deref(),
            Some("ghcr.io/acme"),
            "row 0 must carry registry label"
        );
        assert_eq!(
            m.rows[1].registry.as_deref(),
            Some("ghcr.io/other"),
            "row 1 must carry registry label"
        );
    }

    // Bare-host namespaced rows (exactly what the catalog produces:
    // registry = host, namespace folded into the repository) must attribute to
    // their configured registry in flat multi-registry mode — the Repo cell is
    // registry-relative (namespace stripped) and the Registry column shows the
    // configured registry, NOT the bare host. Guards the same duplicate-roots
    // bug as the tree tests, on the flat-list path.
    #[test]
    fn spec_flat_multi_registry_bare_host_row_attributes_to_configured() {
        let mut s = TuiState::new();
        s.view_mode = crate::tui::state::ViewMode::Flat;
        s.set_rows(vec![
            row_with_reg("localhost:5050", "grimoire/skills/a", ArtifactState::NotInstalled),
            row_with_reg("localhost:5051", "tools/skills/b", ArtifactState::NotInstalled),
        ]);
        s.set_registry_order(vec!["localhost:5050/grimoire".into(), "localhost:5051/tools".into()]);
        // E-15.1: the flat renderer attributes through `registry_locators`
        // alone now that the `registry_order` fold is gone.
        s.set_registry_locators(vec!["localhost:5050/grimoire".into(), "localhost:5051/tools".into()]);
        assert_eq!(s.view_mode, ViewMode::Flat);
        let m = frame(&s);
        assert!(
            m.show_registry_column,
            "flat multi-registry must set show_registry_column"
        );
        // Repo cell relative to the configured registry (namespace stripped).
        assert_eq!(
            m.rows[0].columns[0].trim(),
            fit("a", W_REPO).trim(),
            "Repo cell must be relative to localhost:5050/grimoire, shared namespace dropped"
        );
        assert_eq!(
            m.rows[1].columns[0].trim(),
            fit("b", W_REPO).trim(),
            "Repo cell must be relative to localhost:5051/tools, shared namespace dropped"
        );
        // Registry column shows the configured registry (full url), not bare host.
        assert_eq!(
            m.rows[0].registry.as_deref(),
            Some("localhost:5050/grimoire"),
            "Registry column must show the configured registry, not the bare host"
        );
        assert_eq!(m.rows[1].registry.as_deref(), Some("localhost:5051/tools"));
    }

    // A: single-registry flat view → show_registry_column false, behavior unchanged.
    #[test]
    fn spec_flat_single_registry_no_registry_column() {
        let mut s = TuiState::new();
        s.view_mode = crate::tui::state::ViewMode::Flat;
        s.set_rows(vec![row_with_reg(
            "registry.example",
            "acme/skill-a",
            ArtifactState::Installed,
        )]);
        // Single-registry elision.
        s.set_default_registry(Some("registry.example".into()));
        s.set_registry_order(vec!["registry.example".into()]);
        assert_eq!(s.view_mode, ViewMode::Flat);
        let m = frame(&s);

        assert!(
            !m.show_registry_column,
            "single-registry flat view must not show Registry column"
        );
        // Row must not carry a registry label.
        assert_eq!(
            m.rows[0].registry, None,
            "single-registry flat row must have registry: None"
        );
        // Repo cell must be the elided form (no host prefix).
        assert_eq!(
            m.rows[0].columns[0].trim(),
            fit("skill-a", W_REPO).trim(),
            "single-registry flat Repo cell must strip the default registry host and shared namespace"
        );
    }

    // B: tree registry-root label shows "alias (url)" when alias configured.
    #[test]
    fn spec_tree_registry_root_shows_alias_label_when_alias_set() {
        use std::collections::BTreeMap;
        let mut s = TuiState::new();
        s.view_mode = crate::tui::state::ViewMode::Flat;
        s.set_rows(vec![
            row_with_reg("ghcr.io/acme", "skill-a", ArtifactState::Installed),
            row_with_reg("ghcr.io/other", "skill-b", ArtifactState::NotInstalled),
        ]);
        s.set_registry_order(vec!["ghcr.io/acme".into(), "ghcr.io/other".into()]);
        // Map ghcr.io/acme to alias "acme" — label becomes "acme (ghcr.io/acme)".
        let mut labels = BTreeMap::new();
        labels.insert("ghcr.io/acme".to_string(), "acme (ghcr.io/acme)".to_string());
        labels.insert("ghcr.io/other".to_string(), "ghcr.io/other".to_string());
        s.set_registry_labels(labels);
        s.toggle_view_mode();
        assert_eq!(s.view_mode, ViewMode::Tree);
        let m = frame(&s);

        let group_labels: Vec<&str> = m
            .rows
            .iter()
            .filter(|r| r.group.is_some())
            .map(|r| r.columns[0].trim())
            .collect();
        assert!(
            group_labels.iter().any(|l| l.contains("acme (ghcr.io/acme)")),
            "aliased registry root must show 'alias (url)' in tree label; got: {group_labels:?}"
        );
        // Other registry (no alias) shows raw URL.
        assert!(
            group_labels.iter().any(|l| l.contains("ghcr.io/other")),
            "non-aliased registry root must show raw URL; got: {group_labels:?}"
        );
    }

    // B: tree registry-root label shows plain URL when no alias is configured.
    #[test]
    fn spec_tree_registry_root_shows_url_when_no_alias() {
        let mut s = TuiState::new();
        s.view_mode = crate::tui::state::ViewMode::Flat;
        s.set_rows(vec![row_with_reg("ghcr.io/acme", "skill-a", ArtifactState::Installed)]);
        s.set_registry_order(vec!["ghcr.io/acme".into(), "ghcr.io/other".into()]);
        // No alias set — registry_labels empty, fallback is the URL itself.
        assert!(s.registry_labels.is_empty(), "precondition: no labels set");
        s.toggle_view_mode();
        assert_eq!(s.view_mode, ViewMode::Tree);
        let m = frame(&s);

        let group_labels: Vec<&str> = m
            .rows
            .iter()
            .filter(|r| r.group.is_some())
            .map(|r| r.columns[0].trim())
            .collect();
        assert!(
            group_labels.iter().any(|l| l.contains("ghcr.io/acme")),
            "tree registry root without alias must show raw URL; got: {group_labels:?}"
        );
    }

    /// A production-shaped aliased row: `source` is the tagged key the
    /// resolver hands out, so the frame attributes it the way a live browse
    /// does rather than through the bare-host fallback.
    fn aliased_row(alias: &str, locator: &str, repository: &str) -> TuiRow {
        let mut r = row_with_reg(locator, repository, ArtifactState::NotInstalled);
        r.source = crate::config::registry_resolve::row_source_of(Some(alias), locator);
        r
    }

    // The row cells carry the alias ALONE — `configuration.md` promises the
    // alias as the Registry-column and tree-root label, and `alias (locator)`
    // overflowed `W_REGISTRY` on every real locator. The long form is still
    // the group's detail-pane identifier, so nothing is lost.
    #[test]
    fn registry_cells_show_the_alias_alone_and_the_detail_pane_keeps_the_locator() {
        let mut s = TuiState::new();
        s.view_mode = crate::tui::state::ViewMode::Flat;
        s.set_rows(vec![
            aliased_row("index", "http://localhost:5052", "grimoire/skills/a"),
            aliased_row("primary", "localhost:5050/grimoire", "skills/b"),
        ]);
        let keys: Vec<String> = s.rows.iter().map(|r| r.source.root_key()).collect();
        s.set_registry_order(keys.clone());
        s.set_registry_locators(vec!["http://localhost:5052".into(), "localhost:5050/grimoire".into()]);
        s.set_registry_labels(
            keys.iter()
                .cloned()
                .zip([
                    "index (http://localhost:5052)".to_string(),
                    "primary (localhost:5050/grimoire)".to_string(),
                ])
                .collect(),
        );

        let flat = frame(&s);
        let cells: Vec<&str> = flat.rows.iter().filter_map(|r| r.registry.as_deref()).collect();
        assert_eq!(
            cells,
            ["index", "primary"],
            "the flat Registry column is the alias alone"
        );

        s.toggle_view_mode();
        // The toggle re-anchors the cursor on the leaf; the first tree row is
        // the `index` root, whose detail pane is the one under test.
        s.selected = 0;
        let tree = frame(&s);
        // Depth 0 only — the registry roots; deeper groups are indented.
        let roots: Vec<&str> = tree
            .rows
            .iter()
            .filter(|r| r.group.is_some() && !r.columns[0].starts_with(' '))
            .map(|r| r.columns[0].trim().trim_start_matches(['▾', '▸', ' ']))
            .collect();
        assert_eq!(roots, ["index", "primary"], "a tree registry root is the alias alone");
        assert!(
            tree.detail
                .contains(&DetailLine::Identifier("index (http://localhost:5052)".to_string())),
            "the selected root's detail pane still names the locator: {:?}",
            tree.detail
        );
    }

    // Regression: a Registry cell longer than its column was padded, never
    // truncated, so every cell to its right slid out of alignment on that
    // one row. `fit` clips it to `W_REGISTRY` like every other cell.
    #[test]
    fn draw_clips_an_overlong_registry_cell_so_the_columns_stay_aligned() {
        use ratatui::Terminal;
        use ratatui::backend::TestBackend;

        let mut s = TuiState::new();
        s.view_mode = crate::tui::state::ViewMode::Flat;
        s.set_registry_order(vec!["reg-one".into(), "reg-two".into()]);
        s.set_rows(vec![
            row_with_reg(
                "a-registry-locator-far-wider-than-the-column",
                "alpha",
                ArtifactState::Installed,
            ),
            row_with_reg("short", "beta", ArtifactState::Installed),
        ]);
        let model = frame(&s);
        let w = catalog_width(true) + DETAIL_MIN_WIDTH + 4;
        let mut term = Terminal::new(TestBackend::new(w, 12)).unwrap();
        term.draw(|f| draw(f, &model)).unwrap();
        let buf = term.backend().buffer();
        let cols = buf.area.width as usize;
        let lines: Vec<String> = buf
            .content()
            .chunks(cols)
            .map(|row| row.iter().map(|c| c.symbol()).collect::<String>())
            .collect();
        // A screen column, so counted in chars — `find` is a byte offset and
        // the ellipsis is three bytes wide.
        let col = |needle: &str, cell: &str| {
            lines
                .iter()
                .find(|l| l.contains(needle))
                .and_then(|l| l.find(cell).map(|b| l[..b].chars().count()))
                .unwrap_or_else(|| panic!("row {needle} shows {cell}"))
        };
        assert_eq!(
            col("alpha", "✓ installed"),
            col("beta", "✓ installed"),
            "the Status column must start at the same screen column on both rows"
        );
        assert!(
            lines.iter().any(|l| l.contains("a-registry-locator-…")),
            "the overlong cell is clipped with an ellipsis: {lines:?}"
        );
    }

    // The active order is painted into the Catalog's top border, and only
    // once the user has changed something — the bare default names nothing.
    #[test]
    fn draw_names_the_active_sort_in_the_catalog_border() {
        use ratatui::Terminal;
        use ratatui::backend::TestBackend;

        let top_border = |s: &TuiState| -> String {
            let model = frame(s);
            let w = catalog_width(false) + DETAIL_MIN_WIDTH + 4;
            let mut term = Terminal::new(TestBackend::new(w, 12)).unwrap();
            term.draw(|f| draw(f, &model)).unwrap();
            let buf = term.backend().buffer();
            let cols = buf.area.width as usize;
            buf.content()
                .chunks(cols)
                .map(|row| row.iter().map(|c| c.symbol()).collect::<String>())
                .find(|l| l.contains("Catalog"))
                .expect("the Catalog block is rendered")
        };
        let mut s = TuiState::new();
        s.view_mode = crate::tui::state::ViewMode::Flat;
        s.set_rows(vec![row_with_reg("ghcr.io/acme", "alpha", ArtifactState::Installed)]);
        assert!(!top_border(&s).contains("sort:"), "the default order paints no label");
        s.cycle_sort();
        s.toggle_sort_direction();
        assert!(
            top_border(&s).contains("sort: name desc"),
            "the border names the order and its direction: {:?}",
            top_border(&s)
        );
    }

    #[test]
    fn catalog_title_shows_the_kind_filter_before_the_sort() {
        use ratatui::Terminal;
        use ratatui::backend::TestBackend;

        let drawn = |s: &TuiState| -> String {
            let model = frame(s);
            let w = catalog_width(false) + DETAIL_MIN_WIDTH + 4;
            let mut term = Terminal::new(TestBackend::new(w, 12)).unwrap();
            term.draw(|f| draw(f, &model)).unwrap();
            let buf = term.backend().buffer();
            let cols = buf.area.width as usize;
            buf.content()
                .chunks(cols)
                .map(|row| row.iter().map(|c| c.symbol()).collect::<String>())
                .find(|l| l.contains("Catalog"))
                .expect("the Catalog block is rendered")
        };
        let mut s = TuiState::new();
        s.view_mode = crate::tui::state::ViewMode::Flat;
        s.set_rows(vec![row_with_reg("ghcr.io/acme", "alpha", ArtifactState::Installed)]);
        let bare = drawn(&s);
        assert!(!bare.contains("kind:") && !bare.contains("sort:"), "{bare:?}");
        s.cycle_sort();
        s.kind_filter = vec![crate::oci::ArtifactKind::Agent];
        let text = drawn(&s);
        assert!(text.contains("kind: agent · sort:"), "{text:?}");
    }

    #[test]
    fn catalog_title_counts_four_kinds() {
        use crate::oci::ArtifactKind::*;
        use ratatui::Terminal;
        use ratatui::backend::TestBackend;

        let mut s = TuiState::new();
        s.view_mode = crate::tui::state::ViewMode::Flat;
        s.set_rows(vec![row_with_reg("ghcr.io/acme", "alpha", ArtifactState::Installed)]);
        s.set_kind_filter(vec![Skill, Rule, Agent, Mcp]);
        let model = frame(&s);
        let mut term = Terminal::new(TestBackend::new(80, 12)).unwrap();
        term.draw(|f| draw(f, &model)).unwrap();
        let buf = term.backend().buffer();
        let cols = buf.area.width as usize;
        let line = buf
            .content()
            .chunks(cols)
            .map(|row| row.iter().map(|c| c.symbol()).collect::<String>())
            .find(|l| l.contains("Catalog"))
            .expect("the Catalog block is rendered");
        assert!(line.contains("kind: 4 kinds"), "{line:?}");
    }

    // The two sidecar-signal columns: right-aligned counts, `-` when the
    // source published none — a `0` would claim a measurement nobody made.
    #[test]
    fn rating_and_downloads_columns_are_right_aligned_counts_or_a_dash() {
        let mut s = TuiState::new();
        s.view_mode = crate::tui::state::ViewMode::Flat;
        let mut counted = row_with_reg("ghcr.io/acme", "counted", ArtifactState::NotInstalled);
        counted.rating = Some(42);
        counted.downloads = Some(crate::catalog::DownloadSummary {
            total: 1416,
            as_of: None,
            versions: vec![],
        });
        let mut zero = row_with_reg("ghcr.io/acme", "zero", ArtifactState::NotInstalled);
        zero.rating = Some(0);
        zero.downloads = Some(crate::catalog::DownloadSummary {
            total: 0,
            as_of: None,
            versions: vec![],
        });
        // `set_rows` orders by name: counted, unknown, zero.
        s.set_rows(vec![
            counted,
            zero,
            row_with_reg("ghcr.io/acme", "unknown", ArtifactState::NotInstalled),
        ]);
        let m = frame(&s);
        let cells: Vec<(String, String)> = m
            .rows
            .iter()
            .map(|r| (r.columns[3].clone(), r.columns[4].clone()))
            .collect();
        assert_eq!(
            cells,
            [
                ("    42".to_string(), "     1416".to_string()),
                ("     -".to_string(), "        -".to_string()),
                ("     0".to_string(), "        0".to_string()),
            ]
        );
        assert_eq!(m.rows[0].columns[3].chars().count(), W_RATING);
        assert_eq!(m.rows[0].columns[4].chars().count(), W_DOWNLOADS);
    }

    // B: registry health status line shows alias label when alias configured.
    #[test]
    fn spec_health_status_shows_alias_label() {
        use std::collections::BTreeMap;
        let mut s = TuiState::new();
        s.view_mode = crate::tui::state::ViewMode::Flat;
        s.set_rows(vec![]);
        s.registry_health = RegistryHealth {
            offline: vec!["ghcr.io/acme".to_string()],
            truncated: vec![],
            filtered: vec![],
        };
        // Map ghcr.io/acme → "acme (ghcr.io/acme)" alias label.
        let mut labels = BTreeMap::new();
        labels.insert("ghcr.io/acme".to_string(), "acme (ghcr.io/acme)".to_string());
        s.set_registry_labels(labels);
        let m = frame(&s);

        assert!(
            m.status.contains("acme (ghcr.io/acme)"),
            "health status must show alias label when alias configured; got: {:?}",
            m.status
        );
    }
}
