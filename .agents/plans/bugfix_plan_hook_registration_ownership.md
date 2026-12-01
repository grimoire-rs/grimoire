# Bug Fix Plan: One hook dispatcher entry per event after a client rewrites its settings

## Status

- **Plan:** bugfix_hook_registration_ownership
- **Active phase:** 5 — Verify (P1, P2, P3 merged)
- **Step:** finalized
- **Last update:** 2026-12-01 (/hex-finalize: release gate green on the rebased tree, series recomposed onto main; the merge is the owner's)
- State:   review
- Tier:    high
- Tier-grammar: 5
- Updated: 2026-12-01
- Next:    merge the pull request (the owner's step)
- Reviewed: 13db334ff552a2194c8522b5edc2a858972dfdc9

---

## Overview

- **Issues:** [#409](https://github.com/grimoire-rs/grimoire/issues/409) (bug, fixed here), [#252](https://github.com/grimoire-rs/grimoire/issues/252) (exec form, planned here behind probes).
- **Scope:** small, two-way door. The hook kind is experimental, so no frozen surface moves and no migration machinery is built.
- **One branch, one PR:** `fix/hook-registration-ownership`.
- **Research:** `.agents/research/research_hook_exec_form_and_ownership.md`.
- **Severity:** low. The extra entries are inert after uninstall, and the kind is experimental.

## Bug report

`grim install --global` and `grim update --global` add one more identical `grim-hook` entry per event to Claude's `settings.json` each time Claude Code has rewritten that file in between. `grim uninstall` then logs that the registrations were removed and leaves the copies.

Reproduced with grim 0.17.0 and Claude Code 2.1.332: one entry after the first install, six after five cycles of a Claude settings write followed by a grim run, five left after uninstall. Two grim runs with no Claude write between them add nothing.

## Root cause

> grim recognises its own element in `hooks.<Event>[].hooks[]` only by the member `"com.grimoire.managed": "hook-dispatcher"`, and Claude Code drops members its schema does not know on every settings write.

| File | Lines | Role |
|---|---|---|
| `src/install/hook_registrar.rs` | 1559-1669 | `converge_splice_holding` upserts and reaps with the marker as the only identity and owner |
| `src/install/json_splice.rs` | 886-894, 943-957 | `identity_matches`, `find_element`: no match without the marker |
| `src/install/json_splice.rs` | 586-591 | the append arm that adds the copy |
| `src/install/json_splice.rs` | 808-852 | `owned_nested_handlers`: the reap never lists an unmarked element |
| `src/install/json_splice.rs` | 653-746 | `remove_nested_handler` removes the first owned element, not the one named |
| `src/install/hook_registrar.rs` | 1722-1751 | `owns_anything`: a substring probe for the marker, so a marker-less file reads as "grim owns nothing" |

Facts established for this plan:

| Fact | Evidence |
|---|---|
| Claude Code 2.1.332 drops the marker on any settings write and keeps `type`, `command`, `args`, `timeout` | local probes, 2026-11-30 |
| The same loss is an open upstream report | anthropics/claude-code#88113 (research file) |
| `qodercli` 1.1.102 keeps the marker and `args` on an `mcp add` rewrite | local probe, 2026-11-30 |
| Qoder shares Claude's splice code | `src/install/vendor_qoder.rs:212-218` |
| Codex and Copilot are not affected | own-file surface, ownership by digest (`hook_registrar.rs:50-54`) |
| No other splice identifies its entry by an added member | grep of the nested-handler primitives: hook callers only |
| Two owned elements in one group already persist today | upsert replaces the first, the reap keeps every element equal to a wanted one |

## Design

### Decisions

| # | Decision | Why |
|---|---|---|
| D1 | An element is grim's when it carries the marker, or runs the retired shim (`launcher::runs_legacy_shim`), or its command is a dispatcher invocation | The command is the one thing every client keeps. The marker stays as a hint and for older grim versions. |
| D2 | "Dispatcher invocation" means: the program's file name is `grim-hook` or `grim-hook.exe`, and the three operands pass the launcher's own grammar (`grimoire_hook_core::argv::parse`) | One grammar shared by the launcher and the recogniser. Matching the operands from the right makes shell quoting irrelevant. |
| D3 | The directory of the launcher is not compared | The marker is one constant for every `GRIM_HOME` today, so this claims no more than the marker did, and a moved `GRIM_HOME` leaves no dead entry. |
| D4 | The client name in the command is not compared | `qodercli hooks migrate` copies Claude rows into Qoder's file; such a row must be collapsed into Qoder's own, as the marker rule does today. |
| D5 | Ownership is one predicate passed to the splice primitives, replacing `identity_keys` and the `owner` key/value list | Upsert, remove and enumerate agree by construction. `json_splice.rs` stays vendor-neutral. |
| D6 | After a converge a group holds at most one owned element: the wanted one, or the first owned one in a held group, or none | Repairs files that already hold copies, on install, update and uninstall. |
| D7 | Old shapes kept: the retired `bin/grim-hook` shim only, through the function that already exists | Experimental kind, no museum. A future shape change adds one arm and one literal fixture. |
| D8 | Exec form (#252) flips per client and scope, and only where a probe on this branch shows the client runs it and no other client misreads the row | The cost of a wrong flip is every Copilot tool call denied; the gain is one `sh` per hook call. |

Rejected: a sidecar record of what grim wrote (heavier, cannot repair files that already hold copies); matching only the current `GRIM_HOME` path (leaves dead entries after a home move); a marker in another place (Claude drops unknown members in hook groups and hook items alike).

### Component contracts

**C-001 `hook_command::dispatcher_call(element: &serde_json::Value) -> Option<Invocation>`** (new, `src/install/hook_command.rs`)

- Shell form: `command` is a string and `args` is absent. Split on ASCII whitespace; the last three words are the operands; the text before them, trimmed, is the program. Strip a leading `& `. The program must then be either one unquoted word with no whitespace, or text that begins and ends with the same quote character (`'` or `"`), which is stripped. The program's last path component, split on `/` and `\`, must equal `grim-hook` or `grim-hook.exe`.
- Exec form: `command` is a string whose last path component is `grim-hook` or `grim-hook.exe`, and `args` is an array of exactly three strings.
- In both forms the operands must pass `argv::parse`. Anything else returns `None`: a non-object, a missing or non-string `command`, two or four operands, `echo grim-hook`, `/x/grim-hook-wrapper claude PreToolUse <token>`, `env X=1 /h/grim-hook claude PreToolUse <token>`, `echo /x/grim-hook claude PreToolUse <token>`, an operand outside the grammar.
- Every string `hook_command::render` can return is recognised, for every `CommandForm`, both `HostOs` values, and launcher paths with spaces and quotes.

**C-002 `owned_element(element: &serde_json::Value) -> bool`** (new, `src/install/hook_registrar.rs`)

- True when the element carries `HOOK_MARKER_KEY` with `HOOK_MARKER_VALUE`, or its `command` runs the retired shim, or `dispatcher_call` returns `Some`.
- "Runs the retired shim" means `launcher::runs_legacy_shim` holds for the `command` and the `/hooks/bin/grim-hook` substring is followed by the end of the text, a quote or whitespace. `/opt/x/hooks/bin/grim-hook-wrapper a b c` is not owned.
- It is the only ownership test on the spliced surface. Every site that built the marker pair uses it.

**C-003 Splice primitives take a predicate** (`src/install/json_splice.rs`)

- `NestedHandlerPath.identity_keys` is replaced by `owned: fn(&serde_json::Value) -> bool`. A plain function pointer keeps the struct `Copy` and `Debug`. `owned_nested_handlers` takes the same predicate in place of `owner`, and its empty-owner guard goes.
- `upsert_nested_handler` refuses with `InvalidData` when `owned(handler)` is false. This replaces `validate_identity`.
- Upsert is otherwise unchanged: in the first group with the group value it replaces the first owned element, appends when there is none, and returns `Unchanged` when that element already equals the handler.
- `owned_nested_handlers` returns every element the predicate accepts, in document order, and still returns nothing for text it cannot parse.

**C-004 `remove_nested_handler` removes the element named** (`src/install/json_splice.rs`)

- It removes the first element in the group that is owned and equal to the `handler` argument, not the first owned element. No such element returns `Unchanged`.
- The cascade to empty groups and members is unchanged.

**C-005 At most one owned element per group** (`converge_splice_holding`, `src/install/hook_registrar.rs`)

- After the upserts, for each event member and each group value, in document order:
  - a wanted group ends with exactly one owned element, equal to its wanted element;
  - a held group (a named `grim update`) ends with exactly one owned element: the one equal to the held registration's element when present, else the first as it reads;
  - any other group loses every owned element.
- Which of several equal elements survives, and so its position among the user's own hooks, is not specified.
- Residual, recorded and not fixed: `find_group` addresses only the first group object with a given matcher, so an owned element in a second group with the same matcher is not reached. grim never writes such a group.
- A non-owned element is never touched. Add-first, reap-second order and the remove-tolerant error handling stay.
- A second converge on the result returns `SurfaceWrite::Unchanged`.

**C-006 `owns_anything` sees a marker-less file** (`src/install/hook_registrar.rs`)

- For a spliced surface it is true when the text contains the marker pair or the substring `grim-hook`. It stays parse-free.

**C-007 Readers use the same predicate**

- `spliced_elements`, `element_on`, `registered_on`, `unregistered_gatekeepers` and `runs_retired_shim` read owned elements through C-002.
- An element that is present without its marker is not reported by `unregistered_gatekeepers`. `registered_on` stays an exact comparison, so that element is rewritten with the marker by the next converge.

**C-008 Shape fixtures** (tests in `src/install/hook_command.rs`)

- A literal table of every command shape grim has shipped, one row per shape and shell form, each asserted to be owned: the current shell-form strings, the retired shim string, and the exec-form element once C-009 ships.
- A round-trip test asserts `dispatcher_call` accepts the output of `render` for each `CommandForm` and `HostOs`. A `Shell` output is wrapped as `{"command": <string>}`, an `Argv` output as `{"command": argv[0], "args": argv[1..]}`; a row where `render` returns `Err` is skipped. Changing `render` without a new recogniser arm and a new fixture row fails.

**C-009 Exec-form registration, gated by D8** (`src/install/vendor.rs`, `vendor_claude.rs`)

- `Vendor::hook_command_form` takes the scope. A client and scope pair returns `CommandForm::Exec` only when the probe table in § Probes marks it green; every other pair keeps today's form.
- The scope reaches it through `Vendor::hook_registration`, which gains a scope parameter, fed from a new `scope` field on `ArmedPaths` (`hook_registrar.rs:989`). Callers to update: `hook_registrar.rs:505`, `:664`, `:1132`, `client_target.rs:817`, `command/status.rs:2388`.
- `ClaudeVendor::hook_spliced_handler` gains the `Argv` arm: `{"type":"command","command":<launcher>,"args":[client,event,root],"timeout"?,<marker>}`, with no `shell` member. Qoder follows by delegation.
- Claude at project scope keeps the shell form whatever the probes say: Copilot reads `.claude/settings.local.json` and ran such a row with no arguments.

**C-010 Form change is a replace**

- A converge that wants the exec form over an owned shell-form element, or the reverse, replaces it in place. The group holds one element afterwards (follows from C-001 and C-005).

No exit code, report field, `status` state or flag changes. The launcher crate is not edited.

### User-experience scenarios

| ID | Action | Expected |
|---|---|---|
| S-001 | Install a hook for Claude, drop every member a client would not keep from the element, install again | One owned element in the group, and it carries the marker |
| S-002 | Start from a settings file with five identical unmarked dispatcher elements and one marked, run `grim install` or `grim update` | One element left |
| S-003 | In the S-002 file, add a hook of the user's own to the same group, then `grim uninstall hook <name>` | No dispatcher element left; the user's hook unchanged; the group survives because it is not empty |
| S-004 | A user hook whose command is `echo grim-hook`, `/opt/x/grim-hook-wrapper a b c`, `env X=1 /h/grim-hook claude PreToolUse <token>` or `/opt/x/hooks/bin/grim-hook-wrapper a b c` | Never changed, on install, update or uninstall |
| S-005 | `grim update <name>` where a hook outside the closure has copies in its group | That group keeps its first dispatcher element and loses the copies; the hook outside the closure stays registered |
| S-006 | S-001 for Qoder at global scope | Same result |
| S-007 | The settings file is not parseable | As today: the arming command fails on the add, a pure reap changes nothing |
| S-008 | (C-009 shipped) upgrade over a shell-form element | Replaced by the exec-form element in place; one element; a later Claude rewrite keeps `args` and S-001 still holds |
| S-009 | A gatekeeper hook and a second artifact are installed; the gatekeeper's element loses its marker; `grim uninstall` the second artifact (the gatekeeper's group is held, so nothing rewrites it) | No "registered nowhere" warning for the gatekeeper, and its group still holds one element |

Error cases: none new. A caller that upserts a handler the predicate rejects gets `InvalidData`, which is a programming error and covered by a unit test.

### Constitution check

No deviation. Principle 9: hooks are experimental (`docs/src/content/docs/hooks.md:7`), and no JSON shape, exit code or schema moves. Principle 2: the red tests of step 1.1 come first.

## Probes for #252

Run by the orchestrator in scratch homes before step 2.2. Results go into the research file and the watchlist.

| ID | Question | Needs | Decides |
|---|---|---|---|
| E-1 | Does Claude Code 2.1.332 run a `command` + `args` row with three operands? | one `claude -p` run with `--settings <scratch file>` under the existing login | Claude global, together with E-2 |
| E-2 | Does the current Copilot CLI read `~/.claude/settings.json`, and what does it pass for a `command` + `args` row? | Copilot CLI with a login; not installed on this host | Claude global |
| E-3 | Does `qodercli` run a `command` + `args` row with three operands? | a logged-in `qodercli`; this host reports "Not logged in" | Qoder |

Already known: `args` survives a Claude 2.1.332 and a `qodercli` 1.1.102 settings rewrite (local probes). Claude 2.1.310 ran an exec row with all operands, and Copilot CLI 1.0.91 ran a Claude exec row from the project files with none (`.agents/research/research_hook_native_dispatcher_wp0_probes.md`). A third-party report saw the same on Copilot CLI 1.0.109 (research file).

Results, 2026-11-30 (detail in the research file):

| ID | Result |
|---|---|
| E-1 | Green. Claude Code 2.1.332 ran exec rows on `SessionStart`, `UserPromptSubmit` and `PreToolUse` with all three operands. |
| E-2 | Green for Claude global scope. Copilot CLI 1.0.117 fired no row from the user-level `~/.claude/settings.json`. It still reads the project `.claude/settings.local.json` and still drops `args` there (`argc=0`). |
| E-3 | Not run (`qodercli` not logged in). Not green. |

Decision: Claude at global scope on Linux and macOS takes the exec form. Windows keeps the shell form, because no exec row has run on a Windows Claude and this host has no Windows. Claude at project scope and Qoder keep the shell form.

Outcome rule: Claude global flips only with E-1 and E-2 green. Qoder flips only with E-3 green. A probe that cannot be run counts as not green. With nothing green, steps 2.2 to 2.4 are skipped, #252 stays open, and step 3.4 drafts a comment for it with the evidence.

Accepted consequence of a flip: a Claude Code older than 2.1.139 does not know `args`, runs the launcher with no operands, gets exit 64, and treats that as a non-blocking hook error. Hooks stop running on such a client until it updates. This goes into `upgrading.md` if exec ships.

## Parallelization

| Pipeline | Scope | Expected Files | Wave | Depends on | Marks | Status |
|---|---|---|---|---|---|---|
| P1 fix | C-001 to C-008; S-001 to S-007, S-009 | `src/install/hook_command.rs`, `src/install/json_splice.rs`, `src/install/hook_registrar.rs`, `src/install/vendor.rs` (marker doc only), `test/src/helpers.py`, `test/tests/test_hook_arming.py`, `test/tests/test_hooks_qoder.py` | 1 | — | | merged |
| P2 exec form | C-009, C-010; S-008 | `src/install/vendor.rs`, `src/install/vendor_claude.rs`, `src/install/vendor_qoder.rs`, `src/install/vendor_copilot.rs`, `src/install/vendor_codex.rs`, `src/install/hook_command.rs`, `src/oci/hook.rs`, `src/install/hook_registrar.rs`, `src/install/client_target.rs`, `src/command/status.rs`, `test/tests/test_hook_arming.py`, `test/tests/test_hooks_qoder.py`, `.agents/research/research_hook_exec_form_and_ownership.md` | 2 | P1 | | merged |
| P3 records | docs and records for what P1 and P2 shipped | `.agents/upstream-watchlist.md`, `.claude/rules/subsystem-install-layout-hooks.md`, `catalog/hooks/README.md`, `docs/src/content/docs/hooks.md`, `docs/src/content/docs/hooks-troubleshooting.md`, `docs/src/content/docs/upgrading.md`, `.agents/adr/adr_hooks_support.md`, `.agents/adr/adr_hook_native_dispatcher.md` | 3 | P1, P2 | | merged |

```mermaid
graph TD
  subgraph W1[Wave 1]
    P1[P1 fix #409]
  end
  subgraph W2[Wave 2]
    P2[P2 exec form #252, probe-gated]
  end
  subgraph W3[Wave 3]
    P3[P3 records]
  end
  P1 --> P2 --> P3
  P1 --> P3
```

- **Critical path:** P1 → P2 → P3.
- **Shippable after wave: 1** — #409 is fixed for Claude and Qoder; P3 then runs with P2 marked skipped.
- **Serial by necessity:** P1 and P2 share `hook_command.rs`, `hook_registrar.rs` and both acceptance files, and P3 describes what they shipped. No contract wave: there is one code pipeline at a time, and step 1.1 is its contract test.
- **Worktree:** one, the branch's own. Tests run there only.

## Implementation Steps

### P1 fix

1. **Red tests.** No production change.
   - `src/install/hook_registrar.rs`: `a_client_rewrite_that_drops_the_marker_leaves_one_element` (converge, delete the marker member from the text, converge, assert one element and that it is marked; then converge with no registrations and assert none). `copies_already_in_a_group_collapse_to_one` (S-002). `a_user_hook_beside_the_copies_survives_disarm` (S-003, S-004). `a_held_group_keeps_one_element` (S-005). `owns_anything_sees_a_marker_less_dispatcher_element` (C-006). For S-007, grep the module for a test that asserts both halves (the add refuses, a pure reap changes nothing) on an unparseable file; add `an_unparseable_config_refuses_the_add_and_survives_the_reap` only if none does.
   - `src/install/json_splice.rs`: `remove_nested_handler_removes_the_named_element` (two owned elements, remove the second, the first stays).
   - `test/src/helpers.py`: `strip_unknown_hook_members(path)`, which keeps only `type`, `command`, `args`, `timeout` and `shell` on every hook item, as a Claude rewrite does.
   - `test/tests/test_hook_arming.py`: `test_marker_loss_keeps_one_registration` (S-001 then uninstall leaves none), `test_marker_loss_leaves_no_registered_nowhere_warning` (S-009, in the shape that scenario gives: on HEAD a plain `grim update` re-adds a marked element first and would pass). `test/tests/test_hooks_qoder.py`: the same S-001 body over `_surfaces` (S-006).
   - Show them red: `cargo test a_client_rewrite_that_drops_the_marker`, `cargo test copies_already_in_a_group`, `cargo test remove_nested_handler_removes_the_named_element`, `task test:parallel --force -- tests/test_hook_arming.py tests/test_hooks_qoder.py`. Every test named in this step compiles on HEAD and must fail there.
2. **Recogniser (C-001, C-008).** Add `dispatcher_call` and its tests to `hook_command.rs`: the literal fixture table (shell forms and the retired shim string, copied from what `seed_retired_element` at `hook_registrar.rs:5903` writes; the shim row asserts through C-002 in step 4), the `render` round-trip over every form and host, and the negative rows of C-001.
3. **Predicate API (C-003, C-004).** Change `NestedHandlerPath`, `owned_nested_handlers`, `find_element`, `remove_nested_handler`; delete `validate_identity`, `identity_matches`, `owner_matches`. Move the `json_splice.rs` tests (2671-3260) to a marker predicate. Three cannot keep their assertion and are rewritten: the empty and missing identity-key tests (2955-2964) become `upsert_refuses_a_handler_the_predicate_rejects`; `nested_splice_reads_no_element_field_but_the_identity_keys` (3125) asserts the predicate is the only thing read; the test-only `nested_handler_value` (759) calls the predicate. `cargo test json_splice`.
4. **Converge (C-002, C-005, C-006, C-007).** Add `owned_element`; use it at `hook_registrar.rs` 1584-1611, 1633-1657 and 2027-2038; rewrite the reap to the at-most-one rule; widen `owns_anything`. Update the module doc at 43-50 and the `HOOK_MARKER_KEY` doc in `vendor.rs` in the same edit: state the present rule, drop the "unverified" sentence and the passage that rules out the command as identity, and do not raise the over-cap line count (`python3 .claude/rules/code-docs/checks/comment_census.py --root . --check .code-docs-length.json`).
5. **Green.** Step 1 commands pass. `task rust:verify`. Then the full hook acceptance set: `task test:parallel --force -- tests/test_hook_arming.py tests/test_hooks_qoder.py tests/test_hooks_upgrade.py tests/test_hooks_lifecycle.py tests/test_hooks_fixes_symlink.py tests/test_hooks_fixes_remove_disarm.py tests/test_hooks_fixes_hook_free.py tests/test_hooks_fixes_worktree_exclude.py`. The last two cover a hook-free run, which the wider `owns_anything` probe must leave on its fast path.
6. **Commit.** `fix(hooks): keep one dispatcher entry when a client rewrites its settings`, signed off, body `Fixes #409`.

### P2 exec form

1. **Probes.** Run E-1. Run E-2 and E-3 only if the owner has granted what they need (§ Open questions). Record each result with the client version and date in the research file. Apply the outcome rule; if nothing is green, stop this pipeline here and mark it skipped.
2. **Red tests.** `hook_registrar.rs`: `a_shell_form_element_is_replaced_by_the_exec_form` (S-008, C-010). `vendor.rs` goldens at 2715-2735: the green pairs expect `Argv`, every other pair stays `shell(...)`. `hook_command.rs`: the exec-form element joins the fixture table. Acceptance: in the green client's test file, assert the written element has `args` with three entries and no `shell`, and that S-001 still holds on it.
3. **Writer (C-009).** `hook_command_form(scope)` on the trait with today's default; the override for each green pair; the `Argv` arm in `ClaudeVendor::hook_spliced_handler`. Fix the comments that say Claude has no exec form (`vendor_claude.rs:309-328`, `:370-372`, `vendor_qoder.rs:209-211`, `oci/hook.rs:962-963`, `hook_command.rs:3-4`, `:50-57`, `vendor.rs:1012-1013`).
4. **Green and commit.** `task rust:verify`, the two acceptance files, then `feat(hooks): register hooks in exec form where the client runs it`, signed off, body `Refs #252` (or `Closes #252` only when Claude global and Qoder both flipped).

### P3 records

One pass after the last code commit.

1. `.agents/upstream-watchlist.md`: a new Claude row "drops unknown members inside hook entries on a settings write" (verified 2.1.332, 2026-11-30, upstream report linked); amend the Claude marker row (line 264) and the Qoder hook row (line 258, 1.1.102 keeps the marker on `mcp add`); amend the Copilot row (line 249) with the probe results.
2. `.claude/rules/subsystem-install-layout-hooks.md` lines 109-111: ownership rule and the form per client and scope.
3. `catalog/hooks/README.md:183-185`, `docs/src/content/docs/hooks.md`, `hooks-troubleshooting.md` (duplicate entries repair themselves on the next install), `upgrading.md` (the Claude 2.1.139 floor, only if exec shipped). Run `task catalog:verify` and `task docs:check`.
4. ADR notes: an amendment paragraph in `adr_hooks_support.md` (ownership is marker or command shape) and, if exec shipped, in `adr_hook_native_dispatcher.md` at the Claude and Qoder form decision. Draft the #252 comment text for the owner.
5. Commit `docs(hooks): ...` for the site and catalog, `chore(agents): ...` for records. Final gate: `env -u OCX_GLOBAL task verify`.

## Verification checklist

- [x] The marker-loss unit and acceptance tests fail on the branch point and pass at the end
- [x] `task rust:verify` green after P1 and after P2
- [x] `env -u OCX_GLOBAL task verify`, `task catalog:verify`, `task docs:check` green on the final tree
- [x] The #409 reproduction (grim, Claude write, grim, five times, then uninstall) ends at one entry and then none, with a real Claude Code
- [ ] Windows shapes are covered by the `HostOs::Windows` unit rows; this host has no Windows, so a CI deep run is the only live proof and is the owner's to ask for

## Risks

| Risk | Mitigation |
|---|---|
| The recogniser claims a user's own entry | Only an exact `grim-hook[.exe]` file name with three grammar-valid operands counts; S-004 pins the near misses |
| `remove_nested_handler` semantics change breaks a caller | It has one production caller, the reap; the json_splice tests are moved in step 3 |
| A named update removes something a held hook needs | A held group always keeps one owned element (C-005); `a_held_group_keeps_one_element` |
| An exec flip denies Copilot tool calls | D8: no flip without E-2; project scope never flips |
| A repository commits a dispatcher-shaped row with its own launcher path into a tracked `.claude/settings.local.json` | No new reach: Claude already runs any row in that file, and a planted marked row was owned under the marker rule too. The held-group rule prefers the element equal to grim's own (C-005) |

## Open questions

- [NEEDS CLARIFICATION: E-2 needs a Copilot CLI session. May the run install Copilot CLI into a scratch directory and start one short session with the GitHub login stored on this host?] Recommended: yes — without it Claude stays on the shell form and #252 stays open for Claude.
- [NEEDS CLARIFICATION: E-3 needs a logged-in `qodercli`. Will the owner log in on this host before the run?] Recommended: only if Qoder matters now — no Qoder hook has ever been observed firing, so Qoder can stay on the shell form and #252 stays open for Qoder.

## Review record

One spec review, plan-artifact scope, 2026-11-30: no Block, two High and six Warn findings, all applied above (the S-009 test shape, scope threading for C-009, the function-pointer predicate, the rewritten json_splice tests, the reworded C-005, the tightened C-001 and shim rules, the C-006 test). Declined: renaming the `Plan:` slug, which follows the existing `bugfix_<topic>` convention.

Code review, one call, 2026-11-30, over the branch diff from `011f5299` (P1 and P2): three native seats (ownership fix, exec form, seams and security) and one cross-model pass (codex, `gpt-6.1-sol`, on a scratch copy of the touched sources). The native seats approved with no Block. Findings taken into the one fix pass:

| # | Source | Finding | Rating |
|---|---|---|---|
| 1 | codex | `dispatcher_call` accepts shell text that is not one program word (`'/usr/bin/printf' '/x/grim-hook' …`, `true;#/x/grim-hook …`), so a hand-written row could be taken as grim's | codex Block; triaged Warn (needs a hand-written row ending in a 32-hex token), fixed |
| 2 | seams seat | the `grim-hook` substring in `owns_anything` takes a hook-free machine off its write-nothing path when its settings only mention the word | Warn, fixed |
| 3 | codex | a dispatcher row for another root or event counts as "this hook is registered" and is kept in a held group | codex Block; triaged Warn (a planted marked row did the same under the marker rule), fixed by comparing event and root |
| 4 | exec-form seat | no test for exec to shell, none through the real scope plumbing, the launcher test did not prove dispatch | Warn, tests added |

Fix pass, one, committed as `4b025f33`; the full gate was green after it. Not added from finding 4: a Rust unit test through the global scope plumbing, because Claude's global surface path comes from `HOME` and no hermetic helper takes a scope. The global acceptance tests cover that path. The fix-pass diff itself had no second review call.

Recorded, not changed: only the first group with a given matcher is addressed (C-005 residual; a second group's copy survives a collapse but never grows); a user script literally named `grim-hook` that takes three grammar-valid operands is taken as grim's; a global `CLAUDE_CONFIG_DIR` pointed into a repository puts an exec row where Copilot may read it.

## Spec Deltas

Target: this plan.

- MODIFIED C-001: the shell-form program must be exactly what `render` emits (the bare charset, or one quoted word under the renderer's own escapes). "Begins and ends with the same quote character" was too wide.
- MODIFIED C-006: the spliced-surface probe is the marker pair, or `"command"` together with `/grim-hook` or `\grim-hook`. The bare substring was too wide.
- MODIFIED C-007: `element_on` counts an owned element only when it runs the retired shim or its dispatcher call carries the registration's event and root token.
- MODIFIED C-009: `Vendor::hook_command_form` takes the scope and the host. Claude takes the exec form at global scope on Linux and macOS only.

## Schedule log
