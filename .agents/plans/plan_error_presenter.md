# Plan: Error presenter with reason-keyed fix actions (TUI and VS Code)

## Status

- **Plan:** plan_error_presenter
- **Active phase:** all pipelines merged, reviewed and finalized
- **Step:** finalized
- **Last update:** 2026-11-30 (finalized onto `main` at `011f5299`)
- State:   review
- Tier:    high
- Tier-grammar: 5
- Updated: 2026-11-30
- Next:    merge the pull request (the owner's step)
- Finalize: 2026-11-30, recomposed into three commits on `main` `011f5299`; release gate `task --force verify` plus `task docs:check`, results in the pull request's ledger

---

## Header

- **Origin:** root cause analysis run on 2026-11-26 in this session (not persisted). Verdict: bug in the TUI's error presentation plus an enhancement in both frontends.
- **Research:** [`research_error_presentation_patterns.md`](../research/research_error_presentation_patterns.md).
- **Binding prior decisions:** [`adr_anchor_escape_recovery.md`](../adr/adr_anchor_escape_recovery.md) Decision 3 (lines 153-160) and lines 32-44; [`adr_hook_workspace_consent.md`](../adr/adr_hook_workspace_consent.md) lines 248-253; `.claude/rules/arch-threat-model.md` I4 and I6; `.claude/rules/subsystem-cli.md` lines 53-66 (TUI popups).
- **Classification:** scope medium (about one week) · reversibility two-way (TUI text, keys and appearance carry no compatibility promise, `docs/src/content/docs/stability.md:635-657`; no frozen surface is touched) · tier high, `architect=inline`, `research=1`, `adversary=off`.
- **Two repositories, two pull requests.** Part A is this repository. Part B is `grimoire-rs/grimoire-vscode`, checked out at `/home/mherwig/dev/grimoire-rs/vscode`. `hex.md` has no `Federation:` entry, so the plan carries no `Repo` column and Part B has its own table (open question 1).
- **Branch:** `hex/plan-error-presenter` in both repositories. Part A: created from `origin/main` at `72d3fce1` (v0.17.0) on 2026-11-30, in the `tri` herdr worktree. Part B: created from `origin/main` at `9230dcd`, worktree `/home/mherwig/dev/grimoire-rs/vscode-wt-error-presenter`.
- **Line numbers are stale.** Every `file:line` in this plan was read at `92ebcf23`. Trunk has since added 966 lines to `src/tui/app.rs` and 401 to `src/tui/render.rs`. Steps locate each site by symbol or by the quoted message text, never by line.
- **Commits.** The commit guard needs a `task verify` stamp younger than 300 seconds for every commit in this repository. Steps therefore leave their work uncommitted; the orchestrator saves a patch per step under its scratch directory and commits once per pipeline after the integration gate.
- **Approval state:** the owner ran `/hex-plan` on the topic. The rulings in Key decisions are the planner's, not owner decisions. The three open questions run at their recommended answers unless the owner says otherwise.

## Objective

A failure in the TUI or in the VS Code extension is visible as a failure, keeps its full text, and offers the one safe next step when grim's own classification names one.

Today the TUI paints every failure in the success style on one ellipsized line of the title row, loses it on the next refresh or search, and never opens a dialog for an `Err`. The extension shows 27 failure toasts with no button. Both frontends read only a fraction of the classification grim already ships (`reason`, `retryable`, `forceable`, the `code` slug).

### In scope

- TUI: an error severity on the status line, a kept last error, an error dialog with at most one fix action, and a key to reopen it.
- TUI: three fix actions (`Retry`, `Relock`, `Set up project`) and the two background failures that are dropped today.
- VS Code: one failure presenter that picks buttons from the grim result, the call-site migration, a guard around the three webview message handlers, and a toast for the user-triggered failures that only reach the output channel today.
- Docs and the TUI rule section that describe the changed behaviour.

### Out of scope

- Any change to grim's CLI, exit codes, or the JSON error document. No new `reason` value (follow-up F-2).
- A `remedy` or `command` field in the error document. Rejected by `adr_anchor_escape_recovery.md:32,41-44`.
- Any button that grants hook or settings consent, passes `--force`, `--trust-workspace` or `--allow-downgrade`, or handles a credential.
- An inline "action failed" state inside the extension's webviews (follow-up F-3). `src/notify.ts:1-4` keeps banners out of the webviews on purpose.
- A sweep of the TUI's `.ok()` probe sites (follow-up F-1).

## Research

**Research artifact:** [`research_error_presentation_patterns.md`](../research/research_error_presentation_patterns.md).

- VS Code's guidelines define an error notification as "a failure, with an action to resolve it", and reserve modals for an immediate decision. `vscode-languageclient` routes every message through one helper that ends with `Go to output`.
- gitui opens a blocking error popup, k9s flashes with a severity level, helix colours the status line with the theme's `error` style. None of the four tools read offers a fix action inside the error or a way to reopen it. Both are additions here.
- Colour must not be the only signal (WCAG 1.4.1, `NO_COLOR`). The error status therefore carries a text marker.
- Not verified by the research: the number of toast buttons before overflow, and `modal: true` rendering per OS. The plan stays at three buttons and uses no new modal, so neither fact is load-bearing.

## Technical Approach

### Architecture changes

```
TUI (grimoire)                                   VS Code (grimoire-vscode)

anyhow::Error                                    GrimResult { ok: false, ... }
   │ crate::error::classify                         │
   ▼                                                ▼
src/tui/failure.rs  notice_for()  (new, pure)    src/failureActions.ts  failureActions()  (new, pure)
   │ ErrorNotice { summary, detail,                 │ ordered action kinds, at most 3
   │   remedy, fix: Option<FixKind> }               ▼
   ▼                                             src/notify.ts  reportGrimFailure / notifyError
app.rs  report_failure()                            │ showErrorMessage(text, ...labels)
   ├─ tracing::error!  → tui.log                    ▼
   ├─ state.last_error                           registered commands (installGrim, initProject,
   ├─ set_error_status  → title row, `! ` + red     refresh, showOutput) or the caller's retry closure
   └─ Mode::ErrorNotice dialog (user actions)
        └─ fix button → TuiAction
```

Each frontend gets one pure table from classification to remedy, and one presenter that every failure site calls. Remedy routing stops being hand-wired per site.

### Key decisions

All rows are the planner's rulings.

| # | Decision | Rationale and alternative |
|---|----------|---------------------------|
| R-1 | The status line stays a `String`; severity is a separate field. | 82 assertions in `src/tui/app.rs` compare status text. A separate field leaves them untouched. Alternative: a `Status` struct, which rewrites every assertion. |
| R-2 | Status text of existing failures is unchanged. | Same reason. Only the style, the marker and the persistence change. |
| R-3 | The dialog opens by itself only for a failure of an action the user just started. Background failures set the error status only. | The owner asked for real dialogs. One dialog per user action cannot spam. Alternative from the research: dialog on demand only (open question 3). |
| R-4 | One dialog per batch, never one per row. | Research finding on batch aggregation; a 12-row batch must not raise 12 dialogs. |
| R-5 | A fix button appears only when every failure in the batch maps to the same fix. | A `Retry` that repeats only part of what the dialog lists would mislead. |
| R-6 | The TUI detects auth, offline and unreachable-registry failures by the typed `ExitCode` that `classify` returns. | These classes carry no `reason`. See Constitution Deviations D-1. Alternative: add `reason` values in grim (F-2), which touches a frozen surface. |
| R-7 | The extension detects the same classes by the `code` slug (`auth`, `offline-blocked`, `unavailable`). | The slug is frozen (`json-interface.md:1070-1082`) and the extension already branches on `code === 'not-found'`. |
| R-8 | `Close` holds the default focus; the fix needs a move and `Enter`. | Same rule as the Overwrite dialog (`adr_anchor_escape_recovery.md:155-160`): a queued `Enter` must never run an action. |
| R-9 | Extension toasts stay non-modal, at most three buttons, `Show Output` last. | VS Code guidelines; mirrors the `vscode-languageclient` convention. The existing modal Overwrite flow is not touched. |
| R-10 | An anchor-escape failure never opens a dialog by itself and never gets a button besides `Close` or `Show Output`. | `adr_anchor_escape_recovery.md:158`: "no override control of any kind". |
| R-11 | No contract wave. | P1 and P3 share no code and live in different repositories; P2 is documentation. Contract tests are the first step of each pipeline. |

## Constitution Deviations

| # | Rule | Deviation | Justification |
|---|------|-----------|---------------|
| D-1 | "Keyed on grim's own reason classification, never on the error text or an exit code" (`src/tui/app.rs:5123-5132`), from `adr_anchor_escape_recovery.md:34-38`; `src/error.rs:236-243` says the same about exit 75. | C-005 reads `classify(e).exit` for `AuthError`, `OfflineBlocked` and `Unavailable`. C-014 reads the matching `code` slugs. | The rule exists because exit 65 mixes forceable and non-forceable causes, and exit 75 mixes a held lock with a credential-helper timeout. The three codes used here never decide an overwrite, and each maps to a text remedy or a plain retry. Exit 65, 75, 78 and 79 are never read by the TUI table. A test pins that list. **Needs the owner** (open question 2). |
| D-2 | A containment refusal gets "no override control of any kind — not a popup, not a button" (`src/tui/app.rs:5126`); Decision 3 of the same ADR says "non-modal". | `e` opens a `Close`-only notice for an anchor-escape failure (C-009, S-006). | The notice holds no override and never opens by itself. Without it the full text is readable nowhere, because the status line is ellipsized. Step 4 updates the comment. **Needs the owner** (open question 2). |

Principle 9 (preserve compatibility): no schema, layout, renderer, exit code or JSON field changes. Nothing to deviate from.

## Component Contracts

### Part A — TUI (`grimoire`)

- **C-001 Status severity.** `TuiState` carries `status_severity: StatusSeverity` (`Info` | `Error(Origin)`, with `Origin::{User, Background}`) beside `status_line`. `set_status(text)` sets `Info`. New `set_error_status(text, origin)` sets `Error(origin)`. `set_status("")` clears the line and resets to `Info`. `RenderModel` exposes the severity.
- **C-002 Error rendering.** An `Error` status is drawn with the new theme role `status_error` and starts with the marker `! `. The ellipsis is applied after the marker, so the marker is never cut. An `Info` status is drawn exactly as today. `status_error` is red bold in the terminal theme and the palette's red, bold, in palette themes. No raw colour outside `theme.rs`.
- **C-003 Persistence.** `apply_catalog_results` clears an `Info` status and an `Error(Background)` status (the reload re-evaluates its source), and leaves an `Error(User)` status in place. A search edit (`apply_query`) clears every status, as today. Closing the error dialog clears the `Error` status. In each of these cases `last_error` keeps the notice. `last_error` is replaced by a newer failure. It is cleared when the user starts a new batch, member action or project setup, when a `Relock` succeeds, and when the `Set up project` fix is activated. A background failure replaces `last_error` only when it is empty or already holds a background failure.
- **C-004 Notice type.** New module `src/tui/failure.rs`:
  ```rust
  pub enum FixKind { Retry, Relock, OfferInit }
  pub struct ErrorNotice {
      pub summary: String,          // the one-line status text, unchanged wording
      pub detail: Vec<String>,      // every line of the error chain, outermost first
      pub remedy: Option<String>,   // one sentence
      pub fix: Option<FixKind>,
      pub auto_open: bool,
  }
  pub fn notice_for(summary: &str, detail: Vec<String>, class: Classification, locked: bool) -> ErrorNotice;
  ```
  `notice_for` is pure and does no I/O. `class` is `crate::error::classify(e)`. `locked` is the session's `--locked` / `GRIM_LOCKED` state. The caller builds `detail` with a helper in `app.rs` that shares `failure_line`'s context stripping (step 4); the context types are private to `app.rs`. `failure.rs` owns the anchor-escape repair sentence as a constant, and `failure_line` uses it from step 4 on. (Signature changed at execution start, 2026-11-30: the first form took the `anyhow::Error` and could not reach the private context types.)
- **C-005 Classification table.** `notice_for` takes the first matching row:

  | # | Match on `classify(e)` | Remedy sentence | Fix | `auto_open` |
  |---|---|---|---|---|
  | 1 | reason `AnchorEscape` | the existing repair text of `failure_line` | none | false |
  | 2 | reason `LocalModified` or `UntrackedDestination` | "The destination holds content grim did not write. Rerun the command with `--force` in a shell to overwrite it." | none | true |
  | 3 | reason `Locked` | "Another grim run holds the lock." | `Retry` | true |
  | 4 | reason `StaleLock` | "grimoire.lock is out of step with grimoire.toml." | `Relock` | true |
  | 5 | reason `NoLock` | "There is no grimoire.lock yet." | `Relock` | true |
  | 6 | reason `NoConfig` | "There is no grimoire.toml here." | `OfferInit` | true |
  | 7 | reason `MajorDowngrade` | "Run `grim lock --allow-downgrade` in a shell to accept the lower major version." | none | true |
  | 8 | reason `UnsupportedLayerMediaType` or `UnsupportedArtifactFeature` | "This artifact needs a newer grim. Upgrade grim." | none | true |
  | 9 | exit `AuthError` | "Run `grim login <registry>` in a shell, then retry." | `Retry` | true |
  | 10 | exit `OfflineBlocked` | "grim is offline. Restart without `--offline` or `GRIM_OFFLINE`." | none | true |
  | 11 | exit `Unavailable` | "The registry did not answer." | `Retry` | true |
  | 12 | anything else | none | none | true |

  The match over `ErrorReason` is exhaustive, with no wildcard. `SkillPluginManifest` (added on trunk after this plan was written) takes row 12.

  No row reads exit 65, 75, 78 or 79. No row offers an overwrite. When `locked` is true, rows 4 and 5 offer no fix and their remedy is "Run `grim lock` without `--locked` or `GRIM_LOCKED`." A relock under `--locked` would fail on the same check, and skipping the check would bypass a stricter-only switch.
- **C-006 Error dialog.** New `Mode::ErrorNotice` with state `PendingError { notice, action: Option<TuiAction> }`. It renders through the existing `ConfirmView` and `draw_confirm`. Title: `Error`. Body: summary, blank line, detail lines, blank line, remedy. With no action it is a notice with the single button `Close`. With an action it has `Close` (default focus) and the fix label: `Retry`, `Relock` or `Set up project`. Activating the fix closes the dialog and emits the action. Keys follow `handle_confirm_force`: `Tab` and the arrows move, `Enter` activates the focused button, `Esc` closes, scroll keys scroll, no letter accelerators. There is no read gate. Keys queued before the dialog opened are dropped, as for `ConfirmForce` (`drop_typeahead`, `app.rs:716`). The body passes the same control-sequence filter as the status line. The dialog fits 80x24 and follows `subsystem-cli.md:53-66` (padding, centred button row).
- **C-007 `report_failure`.** One function in `app.rs`:
  `report_failure(state, origin: Origin, notice: ErrorNotice, action: Option<TuiAction>)` with `Origin::{User, Background}`. It logs the full chain to `tui.log` with `tracing::error!`, stores `last_error` under the C-003 rule, and calls `set_error_status(notice.summary, origin)`. An `Origin::Background` report does not touch the status while an `Error(User)` status shows. For `Origin::User` with `auto_open` it opens the dialog, but only when `state.mode == Mode::List` at that moment. A fix whose action is `None` is dropped, so the dialog is a notice.
- **C-008 Batch aggregation.** A batch reports once, after it settles and after its existing dialogs (Overwrite, delete retry, settings ledger) were raised. The batch `Err` arm (`app.rs:2956-2985`) keeps each failed row's `anyhow::Error` instead of only a string. The dialog body lists up to five failed rows as their `failure_line` text, then `… and N more in tui.log`. The fix is offered only when every failed row maps to the same `FixKind`. The batch's `auto_open` is the AND of its rows': one anchor-escape row means no dialog opens by itself, and `e` shows the list. `Retry` is offered for install and update only, never for a delete. It re-runs the same operation for exactly the failed rows with `ForceScope::None`, and carries the pins the failed attempt moved, as `ForceRetry` does (`app.rs:487`). The final status text stays `batch_line`'s.
- **C-009 Reopen key.** In list mode `e` opens the dialog for `last_error`. In every other mode `e` keeps its present meaning. With none it sets the `Info` status `no error to show`. `e` is listed in `help_entries()` on a shared row so that `HELP_BODY_LINES` stays 22. A catalog reload closes an open error dialog (as it closes `ConfirmForce`, `state.rs:855-860`) and drops a `Retry` action that holds row indices; `e` then reopens the notice with `Close` only.
- **C-010 Fix actions.**
  - `TuiAction::RetryFailed { op, rows, pins }` runs `run_batch_scoped` as C-008 states. For a failed catalog load the retry action is the existing `TuiAction::Refresh`; a failed tag lookup holds no retry (amended during execution: the row index goes stale on a catalog reload and the version picker is closed by then; the user presses the version key again).
  - `TuiAction::Relock` writes the lock without installing. It mirrors `command/lock.rs:61-101` with default arguments, built from the pieces `app.rs` already holds (`config_guard` `:3233`, `require_in_line` `:3570`, `load_scope_declaration` `:5988`, the `target_lock` call of `relock_row` `:4644-4659`, `save_relock` `:4667`): the config-file lock, the settings-conflict refusal, the dropped-pin proof and the warning when a bundle pin moves. It never passes `--allow-downgrade`. Success sets the `Info` status `lock updated` and reloads install state. A failure goes through `report_failure`; its retry action is `Relock` again.
  - `TuiAction::OfferInit` opens the existing `PendingInit` confirmation (`open_confirm_init`). It never maps to the existing `TuiAction::InitProject` (`event.rs:163`), which writes the config at once. It is offered only when project setup is available in this session.
- **C-011 Site migration.** These sites call `report_failure` with `Origin::User`: the `Err` arm of `app.rs:641` (open failed; the success arm stays `Info`), `657` (config unavailable), `702` (project setup failed), `1479` (catalog load failed, retry `Refresh`), `2719` (tag lookup failed, no retry), `3008` (batch), `7036` (member action). `app.rs:2429` (lock unreadable) uses `Origin::Background`. These refusal literals call `set_error_status(.., Origin::User)` and nothing else: `app.rs:502`, `2855`, `2707`, `6135`. `app.rs:2715` (`no tags`) is an empty result and stays `Info`. The guard notes in `event.rs` (`already installed`, `not installed`, skip reasons, `no repository URL`) stay `Info`.
- **C-012 Background failures.** `CheckMsg::Failed` (`app.rs:1069`) is dropped today, and its sender discards the error (`Err(_)` at `src/tui/update_check.rs:357`). The message carries the error; each one is logged with `tracing::warn!`. Per check generation there is one `Origin::Background` report, `update check failed for N artifacts (tui.log)`, whose count is updated as further failures of that generation arrive. No dialog. A showing user error is not replaced (C-007). `update_check.rs:274` is dead code (`#[allow(dead_code)]` at `:258-261`) and is not touched.
- **C-013 Docs and rule.** `docs/src/content/docs/commands.md` (the `grim tui` section, status-line sentences at 3897-3913, 4187-4212, 4359-4381, and a paragraph on the error dialog and `e`) and `docs/src/content/docs/browse.md:245-248` describe the new behaviour. `.claude/rules/subsystem-cli.md` (TUI section) states: a failure goes through `report_failure`, never a bare `set_status`. The catalog drift review covers `catalog/skills/grim-usage/references/registries.md` (status-line sentences at 955, 972, 981) and is recorded in the plan's Notes. Checks: `task docs:check`, `task claude:tests`, `task catalog:verify`.

### Part B — VS Code (`grimoire-vscode`)

- **C-014 Action table.** New pure module `src/failureActions.ts`, no `vscode` import:
  ```ts
  export type FailureActionKind = 'install-grim' | 'init-project' | 'retry' | 'show-output';
  export function failureActions(
    failure: Extract<GrimResult<unknown>, { ok: false }>,
    opts: { canRetry: boolean },
  ): { actions: FailureActionKind[]; remedy?: string };
  ```
  First matching row; `show-output` is always last; at most three kinds:

  | # | Match | Actions before `show-output` | Remedy sentence |
  |---|---|---|---|
  | 1 | `kind === 'not-found'` (binary missing) | `install-grim` | none |
  | 2 | `reason` is `anchor-escape` (trimmed, lower-cased) | none | none |
  | 3 | `forceable === true` | none | none |
  | 4 | `reason === 'no-config'` | `init-project` | none |
  | 5 | `isRetryable(failure)` | `retry` | none |
  | 6 | `code === 'unavailable'` | `retry` | none |
  | 7 | `code === 'auth'` | `retry` | "Run `grim login <registry>` in a terminal, then retry." |
  | 8 | `code === 'offline-blocked'` | none | "grim is in offline mode." |
  | 9 | anything else, unknown `reason` or `code` included | none | none |

  `retry` is dropped when `opts.canRetry` is false. `kind: 'not-found'` (binary missing) and `code: 'not-found'` (exit 79) are different things and only the first matches row 1.
- **C-015 `reportGrimFailure`.** Signature gains a fourth parameter: `opts?: { retry?: () => unknown }`. It logs to the output channel as today, builds the text `Grimoire: <context>: <dialogText(message, 1000)>` plus the remedy sentence, and shows it through `notifyError` with `actions` (C-016), so the last-message record that feeds the dedupe of background echoes is kept. The labels are `Install grim`, `Initialize Project`, `Retry`, `Show Output`. It returns `void` at once; the toast is not awaited by the caller. A click runs `grimoire.installGrim`, `grimoire.initProject`, the `retry` closure, or `grimoire.showOutput`. A dismissed toast (`undefined`) runs nothing. The closure runs at most once per toast.
- **C-016 `notifyError`.** `opts` gains `actions?: readonly { label: string; run: () => unknown }[]`. With no `actions` the call behaves exactly as today. Dedupe and the boolean return value are unchanged.
- **C-017 Site migration.**
  - `reportGrimFailure` with a `retry` closure: `views/sidebar.ts:664`, `views/details.ts:990`, `views/pickVersion.ts:71`.
  - Moved from `notifyError` to `reportGrimFailure`, with `retry`: `extension.ts:293` (pin), `757` (update all), `842` (init project), `views/settings.ts:559`, `604`. Without `retry` (two-step operation): `views/switchReplacement.ts:87`, `104`.
  - `reportGrimFailure` without `retry`, because the site is itself a retry: `views/forceRetry.ts:72`, `views/staleLock.ts:82`, `145`, `views/hookPrompt.ts:111`.
  - `reportGrimFailure` without `retry`, because the site runs the steps of the consent prompt (`grim hook allow`, then install): `views/hookPrompt.ts:133`. A retry there would grant consent again without the re-check at `hookPrompt.ts:107-121`.
  - `notifyError` with actions: `extension.ts:268` (`Retry` runs `grimoire.installGrim`, `Show Output`); `views/sidebar.ts:902`, `views/details.ts:1695` and `1708` (`Retry` runs `grimoire.refresh`, `Show Output`, dedupe kept; all three carry the same buttons, so the deduped toast does not depend on which view fires first); `views/settings.ts:544` (`Show Output`); `views/settings.ts:601`, `610` (`Initialize Project`).
  - `offerLock` runs before the failure toast in `views/pickVersion.ts` and in the pin path of `extension.ts`, as it does in the sidebar and details paths.
- **C-018 Handler guard.** One helper wraps the three webview message handlers (`views/sidebar.ts:331-333`, `views/details.ts:451-456`, `views/settings.ts:138-140`). A rejection is logged to the output channel and shown through `notifyError` with `Show Output`. No unhandled rejection is left.
- **C-019 Output-only failures.** These user-triggered failures gain a toast with `Show Output`:
  - `views/hookPrompt.ts:115-127` (consent not recorded), `views/staleLock.ts:101`, `152`, `views/updateRefusal.ts:147`.
  - A refresh round the user started. `RefreshOptions` gains `notify?: true`, merged as OR by `mergeRefreshOptions` (`extension.ts:190`). Only the `grimoire.refresh` command and the manual update check (`checkNow`, `extension.ts:569`, through the scheduler callback in `src/checkScheduler.ts:53-57`) pass it. When a round fails, the drain's catch at `extension.ts:208-212` calls `notifyError` with `Show Output` only if that round's merged options carry `notify`. The drain still resolves, so VS Code reports no second command failure. The catch at `extension.ts:558-561` stays output-only.

### Both frontends

- **C-020 Safety invariant.** No fix action runs `grim hook allow`, passes `--force`, `--trust-workspace` or `--allow-downgrade`, handles a credential, or executes text taken from an error message. An anchor-escape failure gets no control other than `Close` (TUI) or `Show Output` (extension). A forceable failure gets no overwrite from the presenter; the existing modal flows own it. A step that runs after a consent prompt or a flag prompt never gets a `retry`. Tests in both repositories enumerate every action kind and assert this.

## User-Experience Scenarios

| ID | Action | Expected outcome | Error and edge cases |
|----|--------|------------------|----------------------|
| S-001 | TUI: install one artifact while the registry is unreachable. | Dialog `Error` with the full chain, the remedy and `Retry`. Title row shows `! …` in the error style. `Retry` re-runs that row. | The retry fails again: a new dialog. At 80 columns the marker is still visible. |
| S-002 | TUI: a batch of 12 where 3 rows fail for different causes. | One dialog that lists the 3 rows. No fix button, `Close` only. Status text is the unchanged `batch_line`. | 7 failed rows: 5 listed, then `… and 2 more in tui.log`. All failed rows locked: `Retry` is offered. |
| S-003 | TUI: an install fails on an anchor escape (no dialog opens). Press `r`, then type a search, then press `e`. | The error status survives `r`. The search edit clears it. `e` opens the notice with the full text. | No error yet: `e` shows `no error to show`. A background error status is cleared by a successful `r`. |
| S-004 | TUI: update with a lock that is out of step. | Dialog with `Relock`. It writes the lock; status `lock updated`; `e` then shows `no error to show`. The user runs Update again. | The relock fails: a dialog whose `Retry` repeats the relock. A downgrade is never accepted by the button. Under `--locked` or `GRIM_LOCKED`: no `Relock` button, and the remedy names the switch. |
| S-005 | TUI: an action fails for a missing `grimoire.toml`. | Dialog with `Set up project`, which opens the existing setup confirmation. | Project setup is not available in this session: `Close` only. |
| S-006 | TUI: an install fails on an anchor escape. | Error status with the existing repair text. No dialog opens. `e` shows the notice with `Close` only. | No button of any other kind, ever. A batch with one anchor-escape row and other failures opens no dialog by itself. |
| S-007 | TUI: one batch holds a forceable refusal and a failure. | The Overwrite dialog shows as today. The failure stays reachable with `e`. | Cancelling Overwrite does not open the error dialog. |
| S-008 | TUI: the background update check fails for 4 rows. | One error status `update check failed for 4 artifacts (tui.log)`. No dialog. | A user error is showing: it is not replaced. |
| S-009 | TUI: an install fails on registry authentication. | Dialog with the `grim login` sentence and `Retry`. | No credential prompt in the TUI. |
| S-010 | TUI: keys were queued before the dialog opened; the error text holds terminal control sequences. | Queued keys are dropped and no fix runs. The body shows the text with the sequences neutralised. The dialog fits 80x24. | A long chain scrolls. |
| S-011 | TUI: the catalog reloads while the dialog is open. | The dialog closes. `e` reopens it with `Close` only when the action was a row `Retry`. | `Relock` and `Set up project` actions survive the reload. |
| S-012 | VS Code: run an action while the grim binary is missing. | Toast with `Install grim` and `Show Output`. | Exit 79 from grim (`code: 'not-found'`) does not offer `Install grim`. |
| S-013 | VS Code: install from the sidebar while another grim holds the lock. | Toast with `Retry` and `Show Output`. `Retry` re-runs the same command once. | Dismissing the toast runs nothing. |
| S-014 | VS Code: open the config file when the project has none. | Toast with `Initialize Project`. | — |
| S-015 | VS Code: an action fails on registry authentication. | Toast with the `grim login` sentence, `Retry` and `Show Output`. | No login or credential button. |
| S-016 | VS Code: an anchor-escape or a forceable failure reaches the presenter. | `Show Output` only. | The existing modal Overwrite flow is unchanged. |
| S-017 | VS Code: the catalog refresh fails in all three views at once. | One toast (dedupe) with `Retry` and `Show Output`, whichever view fires first. | A user-action failure followed by the same message from a background run shows one toast. |
| S-018 | VS Code: a webview message handler throws. | A toast names the failure with `Show Output`; the output channel has the detail. | No unhandled rejection. |
| S-019 | VS Code: the user answers Yes to the hook prompt and consent is not recorded. | A toast says so, with `Show Output`. | No button grants consent. A failed step of the consent prompt offers no `Retry`. |
| S-020 | VS Code: a newer grim sends an unknown `reason` or `code`. | The plain toast with `Show Output`. | — |

## Parallelization

### Part A — `grimoire`

| Pipeline | Scope | Expected Files | Wave | Depends on | Marks | Status |
|----------|-------|----------------|------|------------|-------|--------|
| P1 TUI presenter | C-001 to C-012, C-020 (TUI half); S-001 to S-011 | `src/tui/failure.rs` (new), the `tui` module declaration, `src/tui/theme.rs`, `src/tui/state.rs`, `src/tui/render.rs`, `src/tui/event.rs`, `src/tui/app.rs`, `src/tui/update_check.rs` | 1 | — | hard | merged |
| P2 Docs and rule | C-013 | `docs/src/content/docs/commands.md`, `docs/src/content/docs/browse.md`, `.claude/rules/subsystem-cli.md`, `catalog/skills/grim-usage/references/registries.md` (only if the drift review finds a stale sentence) | 2 | P1 | | merged |

### Part B — `grimoire-vscode` (executed in that checkout)

| Pipeline | Scope | Expected Files | Wave | Depends on | Marks | Status |
|----------|-------|----------------|------|------------|-------|--------|
| P3 VS Code presenter | C-014 to C-019, C-020 (extension half); S-012 to S-020 | `src/failureActions.ts` (new), `src/notify.ts`, `src/extension.ts`, `src/checkScheduler.ts`, `src/views/sidebar.ts`, `src/views/details.ts`, `src/views/settings.ts`, `src/views/pickVersion.ts`, `src/views/switchReplacement.ts`, `src/views/staleLock.ts`, `src/views/hookPrompt.ts`, `src/views/updateRefusal.ts`, `src/views/forceRetry.ts`, `src/test/failureActions.test.ts` (new), `src/test/notify.test.ts`, `src/test/extension.test.ts` | 1 | — | | merged |

```mermaid
graph TD
  subgraph "Wave 1"
    P1["P1 TUI presenter (grimoire)"]
    P3["P3 VS Code presenter (grimoire-vscode)"]
  end
  subgraph "Wave 2"
    P2["P2 Docs and rule (grimoire)"]
  end
  P1 --> P2
```

- **Critical path:** P1 → P2.
- **Shippable after wave: 1** — the TUI presenter and the VS Code presenter each ship alone. Wave 2 adds the docs for Part A and lands in the same pull request as P1.
- **Under-parallelization:** the TUI work is one pipeline because every step edits `app.rs`, `state.rs` or `render.rs`, and their tests are inline in the same files. The extension work is one pipeline because `notify.ts` and `extension.test.ts` are shared by every step.
- **Hub files:** none of `Cargo.lock`, `package-lock.json` or `CHANGELOG.md` is edited. The extension's `CHANGELOG.md` is generated; a hand edit is a defect there.

## Implementation Steps

Contract-first inside each step: stub, tests from the contracts above (red), then the implementation (green). Step feedback is the narrowest test command, never the gate wrapper.

### Contract wave

None (R-11).

### Pipeline steps

**P1 TUI presenter** (`hard`)

1. **Notice table.** `src/tui/failure.rs` and its module declaration. Tests first: one per row of C-005, rows 4 and 5 with `locked: true`, the stripped context layers of C-004, and C-020 (anchor escape and forceable reasons return no fix; no row reads exit 65, 75, 78 or 79). Covers C-004, C-005, C-020. Feedback: `cargo test tui::failure`.
2. **Severity, style, persistence.** `theme.rs`, `state.rs`, `render.rs`, `app.rs` (`apply_catalog_results` at `:1602` and its test at `:7533`). This step adds the `last_error` field. Tests first: the status cell carries the `status_error` style and starts with `! ` (a `draw_sized` buffer test); the marker survives the ellipsis at 80 columns; `apply_catalog_results` keeps an `Error(User)` status and clears `Info` and `Error(Background)`; `apply_query` clears every status; `last_error` outlives both. The existing `apply_catalog_results_clears_status_and_sets_all_fields` (`app.rs:7533`) and `render.rs:4582` keep passing unchanged. Covers C-001, C-002, C-003.
3. **Dialog and reopen key.** `state.rs`, `render.rs`, `event.rs`. This step also adds the `TuiAction` variants `RetryFailed`, `Relock` and `OfferInit` with dispatch arms that are stubs until step 6. Tests first, on the templates `event.rs:~995` (`handle_settings_result`) and `event.rs:~1500` (`queued_enter_on_the_force_confirm_cancels_and_does_not_retry`): `Close` has the default focus; `Enter` on `Close` closes and emits nothing; the fix needs a move and `Enter`, then closes the dialog and returns the held action; control sequences are filtered; the 80x24 `TestBackend` fit; `e` with and without a last error, and S-003's sequence; the help body stays 22 lines; a catalog reload closes the dialog and drops a row `Retry`. Covers C-006, C-009; S-003, S-010, S-011.
4. **`report_failure` and the single sites.** `app.rs`. Tests first: a failed member action opens `Mode::ErrorNotice` and writes to `tui.log`; a background report does not replace a user error status; an anchor-escape failure opens no dialog; each single site of C-011 has the stated origin and severity; the held action for a failed catalog load is `Refresh`. Update the comment at `app.rs:5123-5132` per D-2. Covers C-007, C-011; S-006.
5. **Batch aggregation.** `app.rs` (`run_batch_scoped`). Tests first, on the template `tui_forced_retry_keeps_the_pins_the_refused_attempt_moved` (`app.rs:12560`): a failed install opens the dialog and holds a `RetryFailed` for exactly that row with the moved pins; a mixed batch lists rows and has no fix; more than five rows add the `tui.log` line; a batch that also raised Overwrite opens no error dialog; a batch with one anchor-escape row opens no dialog; a failed delete holds no retry; an auth failure holds the `grim login` remedy and a retry; the batch `Err` arm writes to `tui.log`. These tests assert which action the dialog holds, not what it does. Covers C-008; S-001, S-002, S-007, S-009.
6. **Fix actions.** `app.rs` (the dispatch arms and the lock-only path). Tests first: `RetryFailed` re-runs only the failed rows with `ForceScope::None` and the carried pins; `Relock` writes the lock, installs nothing, never moves a pin to a lower major, refuses a settings conflict as `grim lock` does, and clears `last_error`; a failed relock reports with `Relock` as its retry; a locked session gets no `Relock`; `OfferInit` opens `PendingInit`, never writes the config by itself, and is absent without project setup. Covers C-010; S-004, S-005.
7. **Background failures.** `app.rs` (`CheckMsg::Failed`), `update_check.rs:357`. Tests first: N failed checks in one generation produce one status whose count grows, and no dialog; a user error is not replaced. Covers C-012; S-008.

**P2 Docs and rule** (after P1 merges)

1. `commands.md` and `browse.md` per C-013, written against the merged code. Follow `docs-style.md` and the docs-quality gate.
2. `.claude/rules/subsystem-cli.md` TUI section per C-013; review `catalog/skills/grim-usage/references/registries.md:955,972,981` against the new behaviour and record the result in Notes. C-013 has no unit test: its checks are `task docs:check`, `task claude:tests` and `task catalog:verify`, run at integration. Covers C-013.

**P3 VS Code presenter** (in `/home/mherwig/dev/grimoire-rs/vscode`; read that repository's `AGENTS.md` and `CONTRIBUTING.md` first)

1. **Action table.** `src/failureActions.ts`, `src/test/failureActions.test.ts`. Tests first: one per row of C-014, the `canRetry: false` case, the two meanings of not-found, unknown `reason` and `code`, and C-020. Covers C-014, C-020; S-016, S-020.
2. **Presenter.** `src/notify.ts`, `src/test/notify.test.ts`. Tests first, on the template `extension.test.ts:2739`: labels per failure, the remedy sentence, a click runs the right command, a dismissed toast runs nothing, the retry closure runs once, `notifyError` without `actions` is unchanged, dedupe unchanged, and a `reportGrimFailure` toast arms the dedupe for a background repeat of the same message. Covers C-015, C-016; S-012, S-015.
3. **Site migration.** The view files and `extension.ts` per C-017; flows in `src/test/extension.test.ts` on the template at `:2337` (canned error document, stubbed toast, argv sequence). One test asserts that a failed step of the consent prompt (`hookPrompt.ts:133`) offers no `Retry`. Covers C-017, C-020; S-013, S-014, S-017, S-019.
4. **Handler guard and output-only failures.** The three handler sites and the sites of C-019. Tests first: a throwing handler produces one toast and no unhandled rejection; consent not recorded produces a toast with `Show Output` only; a failed refresh round that holds only background requests shows no toast; a failed round that also holds a `notify` request shows exactly one. Covers C-018, C-019; S-018, S-019.
5. `npm run format`; update `README.md` or `docs/` only where a sentence describes error notifications.

### Integration and review

- **Part A gate:** `env -u OCX_GLOBAL task verify`, then `task docs:check` (Node 24). On this host `python3` and `gh` shims are broken; use `/usr/bin/python3` where a task's last step calls it.
- **Part B gate:** `task verify` in the extension checkout (`npm run check`, then `npm run test:headless`).
- One review call per pull request. Stability is a review perspective for Part A even though no frozen surface is touched. `doc-reviewer` is not triggered (`src/command/**` is untouched).

## Rollback Plan

1. Each part is one pull request; revert it. No state, schema or layout is migrated, so nothing persists on disk.
2. The TUI falls back to the plain status line; the extension to button-less toasts.
3. Verify with `task verify` in the reverted repository.

## Risks

| Risk | Mitigation |
|------|------------|
| A dialog on every failed action trains click-through. | One dialog per user action, never for background failures, `Close` is the default, and `e` reopens it. Open question 3 keeps the alternative on the table. |
| `Retry` loops on a permanent failure. | Each retry is one explicit gesture and ends in a new dialog; nothing retries by itself. |
| A stale row index after a catalog reload makes `Retry` hit the wrong row. | C-009: a reload drops a row `Retry`. Step 3 tests it. |
| Registry-sourced text reaches the dialog body. | C-006: the body uses the status line's control-sequence filter. Step 3 tests it. |
| `app.rs` (22,671 lines) conflicts with `hex/plan-install-record-cache`, which is reviewed but not landed. | Create the P1 branch after that branch lands, or rebase once before the gate. |
| The help overlay no longer fits 80x24. | `e` shares a row; step 3 asserts 22 body lines. |
| The lock-only path drifts from `grim lock` (`command::lock::run` takes `&Context`, which the TUI does not hold). | The review confirmed every piece exists in `app.rs` (C-010). Step 6 tests the settings-conflict refusal and the downgrade refusal. It stops and reports before it edits `src/command/lock.rs`. |
| The extension's tests need a VS Code host. | `npm run test:headless` under `xvfb-run`; the pure table of step 1 keeps most logic out of the host-bound flows. |

## Open Questions

1. `[NEEDS CLARIFICATION: where Part B runs]` `hex.md` has no `Federation:` entry for `grimoire-vscode`. **Recommended:** run `/hex-execute` for P3 from the extension checkout with this plan's absolute path — one plan stays the single design record. Alternative: register the federation with `/hex-init` first, which pays off only if cross-repository plans recur.
2. `[NEEDS CLARIFICATION: two deviations from the anchor-escape ADR]` D-1: the TUI reads exits 69, 80 and 81, and the extension the matching `code` slugs, although `adr_anchor_escape_recovery.md:37-38` tells clients to stop keying on exit codes. D-2: `e` opens a `Close`-only notice for an anchor-escape failure, although the ADR says "non-modal". **Recommended:** accept both — neither decides an overwrite, each leads only to a remedy sentence, a plain retry or a read-only notice. Alternative for D-1: add `reason` values in grim first (F-2). Alternative for D-2: keep anchor-escape text on the status line only.
3. `[NEEDS CLARIFICATION: dialog opens by itself]` **Recommended:** yes, for a failure of an action the user just started — the owner asked for real dialogs. Alternative from the research: error status plus `e` only, and a dialog only when a decision is needed.

## Notes

- **Follow-ups, not in this plan.**
  - F-1: audit the TUI's config-load `.ok()` sites (`app.rs:4913`, `5977`, `6270`, `6588`, `6638`, `6678`, `6690`). An earlier read inferred that a malformed `grimoire.toml` degrades silently there; this was not verified.
  - F-2: `reason` values for auth and registry failures in grim's error document. Additive, but a frozen surface, so it needs its own decision.
  - F-3: an inline "action failed" state in the extension's webviews.
  - F-4: a way to open `tui.log` from the TUI (`open_url` accepts `https://` only, pinned by `open_url_rejects_non_https`).
- **Facts corrected during planning.** The grim slugs are `auth` and `offline-blocked` (`src/cli/exit_code.rs:66-81`); a fixture in the extension uses the string `offline`, which grim never emits. `e` is unbound in the TUI today.
- **Review (2026-11-30, one spec round, plan-artifact scope).** Coverage 39 of 40 IDs before fixes. One Block (a `Retry` on the consent-prompt steps would have re-run `grim hook allow`), two High (a `Relock` loop under `--locked`; step order) and thirteen Warns, all applied. The reviewer confirmed every line number cited in C-011, C-012 and C-017, that `e` is unbound in list mode, and that the lock-only path is buildable inside `app.rs`. The re-validation pass closed the Block and both Highs (coverage 40 of 40) and found one new High in the rewritten C-019: the first rewrite gave no way to tell a user-started refresh round from a background one. C-019 now carries the reviewer's exact wording (`notify` on `RefreshOptions`). That last rewrite was not reviewed again.
- **Step 3 note.** The S-003 test seeds `last_error` and the `Error(User)` status directly; the anchor-escape report path only exists after step 4.
- **Catalog drift.** `catalog/skills/grim-usage/references/registries.md` holds three status-line sentences (955, 972, 981). P2 reviews them.
- **Not verified.** Whether the TUI honours `NO_COLOR`; the `! ` marker makes the answer irrelevant for C-002. Whether a forceable reason can reach the TUI as an `Err` rather than as `Ok(Refused)`; row 2 of C-005 covers it either way.

## Schedule log

- 2026-11-30: execution started. Feature branch `hex/plan-error-presenter` in both repositories. No contract wave (R-11). P1 runs its steps directly on the feature branch in the `tri` worktree, because the commit guard needs a `task verify` stamp per commit; its work stays uncommitted until the integration gate. P3 runs in the extension worktree and commits per step.
- 2026-11-30: P3 complete at `e319f6c` (four commits). `npm run check` exit 0. The host suite ran in a local container with a virtual display (this host has no `xvfb-run`): 1776 passing, 0 failing, 42 pending; the live-registry suite did not run (`GRIM_LIVE_BIN` unset). Step 5: the changed files pass `prettier --check`; 16 files on the base already fail it and were left alone; `README.md` and `docs/` hold no sentence on error notifications.
- 2026-11-30: P1 steps 1 to 6 done, uncommitted; `cargo test -p grimoire tui::` 1141 passed, clippy clean.

### Deviations found during execution

- **C-004 / C-005.** `ErrorReason` has 12 variants on the base (`SkillPluginManifest` and `InvalidMod` are new). Both take row 12.
- **C-009.** The help row for `e` is `g / t / e` with the text `scope / view / error`; the former text `scope / tree-flat` is gone. `ConfirmView` gained a `cancel` label so the dialog can say `Close`.
- **C-007.** `PendingError` carries the report's `origin`, so the rule "a background failure replaces `last_error` only when it is empty or already background" can be applied.
- **C-007 / C-008.** `report_failure` is the last statement of every failure path. A batch or member action that also raised the Overwrite dialog, a delete retry, or a settings or mods panel therefore opens no error dialog; the failure stays on the status line and behind `e`. A retry action passed with a notice that offers no fix is dropped.
- **C-008.** The aggregate notice offers a fix only when every failed row has the same one, and opens by itself only when every row's notice would. A failed delete holds no retry.
- **C-010.** `Relock` mirrors `command::lock::run` from pieces `app.rs` already had. Its settings-conflict refusal is the TUI's own (`tui_hook_policy` preflight), because the CLI one needs a CLI `Context`. A failed relock holds `Relock` again as its retry when the table offers a fix. The success status names moved pins.
- **C-011.** The tag-lookup failure holds no retry: the row index goes stale on a catalog reload and the version picker is closed by then. The member-action failure holds the same `MemberAction` for install and update, none for a delete. `OfferInit` is offered only where project setup is available (`TuiState::project_setup_available`).
- **Test terminals.** In a 12-row terminal the error dialog covers the title row; three existing tests now read the title row through a helper that hides the dialog.
- **C-015.** The extension's `failureActions` omits the `remedy` key when there is none (`exactOptionalPropertyTypes`).
- **C-017.** In the sidebar and the details panel, `Retry` resumes at the step that failed and does not repeat an `init` that already succeeded. `views/settings.ts` (config write) and the exit-64 collision toast of `views/switchReplacement.ts` have no failed grim result to hand over and keep `notifyError` with `Show Output`. `Initialize Project` at `views/settings.ts` is offered for project scope only. The three catalog-error sites share one exported constant for their buttons.
- **C-019.** A refresh participant that fails inside `runRefresh` is still output-only: `allSettled` absorbs it before the drain's catch, and the views already show a catalog-error toast with `Retry`. The second "consent not recorded" line of `views/hookPrompt.ts` (the re-prompt branch) stays output-only.
- 2026-11-30: Docs and catalog drift. Changed `docs/src/content/docs/commands.md` (new `#tui-errors` subsection, `e` in the highlights), `docs/src/content/docs/browse.md` (`e` key, one paragraph), `.claude/rules/subsystem-cli.md` (TUI Failures), `.claude/rules/subsystem-cli-commands.md` (the TUI delete's settings-conflict check is the TUI's own). Catalog: `grim-usage` (`references/registries.md`, `SKILL.md`, `references/consume.md`) and `grim-authoring` hold no TUI error-dialog or key-map text, and the three status-line sentences stay true; no catalog change.

### Review call 1 and fix pass 1 (2026-11-30)

One `/hex-review` call in loop mode, tier high: seven seats plus the cross-model pass. Verdict: Needs Work, no Block. One fix pass followed; the integration gate ran after it.

Fixed in the TUI (`00b5e5db`): a kept fix is dropped on a scope switch; no `Retry` after the Overwrite confirmation; queued keys are dropped whenever the dialog opens (refresh, tag lookup and startup included); the fix button obeys the narrow-terminal guard; update-check failures are keyed by repository; `report_failure` derives the action itself; the status line ends with ` (e: details)`; remedy texts reworded; tests added for "no retry for a delete", retry row indices and dialog scroll.

Fixed in the extension (`a366502`): Update All's `Retry` reruns only the failed scope; a `Retry` that throws is logged and shown; the anchor-escape toast carries the repair sentence; catalog error text is screened; a user-started refresh that fails shows one toast with `Retry`; eight tests added for rules the review found unproven.

Gate after the fix pass: `task verify` exit 0 (7948 unit tests, 4271 acceptance tests passed, 291 skipped); `task docs:check` exit 0; extension host suite 1789 passing, 0 failing, 42 pending. The first gate run failed on three `install::settings_phase` tests because the shared host has a stray `/tmp/.git`; the gate passes with `TMPDIR` outside it. This branch does not touch that code.

Left open for the owner (not fixed, by design of the review):

- **Retry of a declaring Install of a hook or mod.** The cross-model reviewer rated it Block: the retry reruns the install and can record consent. The security seat rated it as holding: the retry is a second explicit keypress on the same row and operation, in the same scope, and records what the first press would have. Not changed.
- **The two clients differ.** For `stale-lock` the TUI offers `Relock`, the extension `Show Output` only. Under `--locked` the extension still offers `grim lock`, which then refuses. The extension offers `Retry` for a failed delete and for exit 75 without a reason; the TUI does not. `Set up project` opens a confirmation in the TUI; `Initialize Project` runs at once in the extension.
- **Wording.** `Relock` against `Update lock`; `Set up project` against `Initialize Project`; a mixed batch names no next step per row; the background update-check line is red and names a log file.
- **Help overlay.** `e` shares a row (`g / t / e`, `scope / view / error`); a clearer text breaks five help layout tests at 80 columns.
- **Untested glue.** The main-loop wiring of the typeahead decision and the tracing output of `report_failure` have no test; the decision itself is tested as a pure function.
- Fold-Back: not performed, the plan carries no `## Spec Deltas` block.
