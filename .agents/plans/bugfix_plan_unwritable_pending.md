# Bug Fix Plan: grim reports work that `grim install` cannot do

## Status

- **Plan:** bugfix_unwritable_pending
- **Active phase:** 5 — Verify
- **Step:** awaiting /finalize
- **Last update:** 2026-12-15 (after 486e800d: fix(hook): leave a held-back hook or settings package out of pending work)

---

## Overview

**Status:** In Progress
**Author:** Claude, approved by the owner in plan mode on 2026-12-15
**Date:** 2026-12-15
**GitHub Issue:** N/A
**Severity:** Medium

## Bug Report

### Observed Behavior

After a fresh bundle install, the bundle reads `pending` in `grim search` and the TUI, and
some rows read `missing` or list `outputs_pending` in `grim status`. A second `grim install`
changes nothing.

### Expected Behavior

A read path reports install work only when `grim install` would write something.

### Reproduction Steps

Declined kind:

1. `grim init` in a directory with no AI client marker.
2. `grim add ghcr.io/ocx-sh/lore/rust-essentials` (4 skills, 3 rules).
3. `grim search --kind bundle --format json` shows the bundle `pending`; `grim status`
   shows the rule rows `missing`.

Held-back kind:

1. A project with `.claude/`, `[options.experimental] hooks` unset.
2. `grim add ghcr.io/michael-herwig/arcana/hex-native` (agents, one hook, one settings package).
3. The bundle reads `pending`; the hook row lists `outputs_pending: [claude]`.

### Environment

| Factor | Value |
|--------|-------|
| Platform | Linux x86_64 |
| Grimoire version | 0.17.2 (no `src` diff to main at d686924b) |
| Registry | `https://index.grimoire.rs`, `https://lore.ocx.sh` |
| Configuration | `[options].clients` unset |

### Frequency

Always.

## Root Cause Analysis

### Investigation Log

1. **Symptom**: bundle badge `pending`, rule row `missing`, gated hook in `outputs_pending`.
2. **Proximate cause**: a zero-output member returns `NotInstalled` and the bundle fold
   maps that to `pending`; `footprint_with` maps an empty record to `Missing`.
3. **Root cause**: three read paths count a zero-output artifact as install work without
   asking whether an install would write it. The installer records `outputs: []` on purpose
   for a kind no selected client hosts, and skips a hook or settings package a gate holds back.
4. **Introduced by**: d8c1c2c9 (TUI fold, 2026-08-12), 3b5eeef1 (search fold, 2026-11-18),
   e396a913 (footprint classification, 2026-08-01), 82b6c9f4 (hook kind without a pending gate, 2026-10-04).

### Root Cause Statement

> A bundle or row reports pending or missing work because the read side never consults the
> seam that says what an install would write, introduced when the bundle fold and the hook
> kind landed on top of the zero-output record.

### Related Code

| File | Lines | Role |
|------|-------|------|
| `src/install/installer.rs` | 1125-1137 | Writes the zero-output record for an unhosted kind |
| `src/install/status_badge.rs` | 130-138, 238 | Empty outputs read `NotInstalled`; the fold makes it `pending` |
| `src/tui/app.rs` | 2077, 2196-2199 | The TUI twin of both |
| `src/command/status.rs` | 4856-4857 | Empty record reads `Missing` |
| `src/command/status.rs` | 731, 901 | Hook `arming` never filters `outputs_pending` |

### Pattern Check

- [x] Searched similar code with same defect: 2 fold sites, 3 empty-outputs sites, 4 `pending_outputs` callers
- [x] Checked: regression from recent change? No single regression; see "Introduced by"
- [x] Checked: other callers affected by same root cause? `grim search`, MCP `grim_search`, `grim status`, `grim tui`

## Regression Test Specification

> Tests written BEFORE fix. Must FAIL on current code.

### Unit Tests

| Test | File | Asserts |
|------|------|---------|
| `unhosted` cases | `src/install/expected_outputs.rs` | true for a rule under `Agents` and `Codex`; false for a skill and for a mod |
| bundle badge cases | `src/install/status_badge.rs` | unhosted rule member with an empty record reads `Installed`; no record stays `Pending`; a wholly held hook member reads `Installed`; a hook held on one client is not `Pending` |
| `derive_state_with` cases | `src/command/status.rs` | empty record with an unhosting target reads `Installed`, a differing pin `Outdated`, no target `Missing` |
| bundle rollup cases | `src/tui/app.rs` | the TUI mirror of the badge cases |

### Acceptance Tests

| Scenario | File | Steps |
|----------|------|-------|
| `test_a_bundle_with_an_unhostable_rule_reads_installed` | `test/tests/test_clients.py` | bare project, bundle of skill and rule, lock, install; bundle badge `installed`, rule row `installed` with no outputs |
| `test_a_gated_hook_member_leaves_no_pending_work` | `test/tests/test_bundle_hook_members.py` | flag off; hook row `gated`, `outputs_pending == []`, bundle badge `installed` |
| `test_an_unconsented_hook_member_leaves_no_pending_work` | `test/tests/test_bundle_hook_members.py` | flag on, no consent; same asserts with `workspace-not-consented` |

## Fix Approach

### Proposed Change

One predicate per trigger, asked at the three derivations.

- **`unhosted(kind, name, target)`** in `src/install/expected_outputs.rs`: no selected client
  hosts the kind. A record with zero outputs under such a target reads `installed` (or
  `outdated` on a differing pin) in the badge, the TUI state and the status row.
- **`Held`** in `src/install/status_badge.rs`: the hook clients with a standing arming verdict
  and the settings packages held whole, built in `src/command/status.rs` from the existing
  arming seam. A held client leaves `outputs_pending` and the pending badge; a wholly held
  member no longer makes its bundle `pending`.
- `HookArmingInputs::resolve` gains a scope-free constructor so the TUI gate task can build it.

Deviation from the approved plan: a hook client is held only for the five install-gate causes, not for every non-transient verdict, because the installer records an output for every hook-capable client once the gate passes.

### Files to Modify

| File | Change |
|------|--------|
| `src/install/expected_outputs.rs` | `unhosted` |
| `src/install/status_badge.rs` | `Held`, both uses in `artifact_badge`, one in `bundle_badge` |
| `src/command/status.rs` | `derive_state_with` target parameter, hook `outputs_pending` filter, `held` builder, `HookArmingInputs::read` |
| `src/catalog/catalog_service.rs` | `BadgeContext.held` |
| `src/command/search.rs`, `src/command/rate.rs` | pass `Held` |
| `src/tui/app.rs`, `src/tui/state.rs` | gate task builds hook inputs; state and badge context carry `Held` |
| `docs/src/content/docs/{commands,json-interface,stability,upgrading}.md` | the changed values |
| `catalog/skills/grim-usage/references/{consume,registries}.md` | drift |

### Alternatives Considered

| Approach | Rejected Because |
|----------|-----------------|
| Change only the fold at `status_badge.rs:238` | Leaves the member row and both `grim status` values wrong |
| Treat every zero-output record as installed | Wrong after the user adds a client or grants consent: install then has work |
| A new `unsupported` state literal | Every consumer of `state` meets an unknown value; owner chose `installed` |
| A `gated` badge literal for the hook's own row | Additive contract change, a separate decision; the row keeps `not-installed` |

### Risk Assessment

| Risk | Mitigation |
|------|------------|
| A released `--format json` value moves | Only toward `installed` or an emptier `outputs_pending`; no literal added or removed; recorded in `upgrading.md` |
| `grim search` reads arming inputs | Only when the lock holds a hook or settings package; a failed read degrades to no held set |
| A row reads `installed` with no files | Owner ruling; the install-time warning names the skip |
| Windows | Not run: `platform-unsupported` holds nothing after the narrowing, so no Windows-only value moves; CI is the gate |

## Verification Checklist

- [x] Regression test fail on current code (prove bug exist): 3 acceptance tests failed on the worktree build, 4 unit tests red before the unhosted-kind fix
- [x] Fix applied — regression test now pass
- [x] All existing tests still pass (`task verify`): 8453 unit tests and 4482 acceptance tests passed, 312 skipped, exit 0
- [x] Manual reproduction steps no longer reproduce bug: four scratch projects re-run on the final build, plus the consent flip check
- [x] No scope creep — fix minimal, no drive-by changes

## Notes

Excluded: the Antigravity and Gemini global-scope detection overlap (unconfirmed, a
different defect), and a `gated` label for a held-back hook's own row in search and the TUI.
