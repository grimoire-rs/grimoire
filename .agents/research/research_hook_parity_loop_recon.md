# Research: Hook parity issues #418 to #434 — codebase map and coupling

## Metadata

**Date:** 2026-12-02
**Domain:** cli, packaging, testing
**Triggered by:** `.agents/discussions/hook-parity-loop.md` — one PR for all 17 children of tracking issue 417 (grim's experimental `hook` kind), linear history, one issue per commit. Needs: what each issue touches, which units can run in parallel, what order commits can sit in.
**Expires:** 2027-03-02 (code lines drift fast; vendor facts expire sooner — re-verify with `/upstream-refresh`)

Read-only recon on the `duo` worktree at `origin/main` 0d23f02f (branch `duo`, 2026-12-02). No build, no test run, no web. Line numbers are for that tree. "unverified" marks a claim not read from code or docs. No recommendation here, by request.

## Direct Answer

Findings only. The headline facts that shape any split:

1. `fix/hook-registration-ownership` is not an ancestor of `origin/main`, but its content is on `origin/main` under rewritten SHAs (section 7). It is not a pending dependency.
2. Three files carry most of the coupling: `crates/grimoire-hook-core/src/projection.rs` (the `ProjectionRow` struct plus 16 rows), `src/install/vendor.rs` (`hook_registration`, `classify_matcher`) and `crates/grimoire-hook-core/src/pipeline.rs` (`assemble`). Section 2.
3. Four issues say "needs an ADR" or "decision recorded" in their own text (#421, #424, #427, #431). Two more need a recorded rule that the issue does not name (#428 composition order, #422 redefines the `observer` tier). Section 4.
4. Live clients on this host: `claude` 2.1.334, `codex` 0.172.0, `qodercli` 1.1.102. `copilot` is not on PATH. Issue #418 was reported on Codex 0.173.0, one minor ahead of the host's Codex. Section 6.
5. Several issue descriptions do not match the code. Section 9.

## 1. Per-issue map

Legend: P = `crates/grimoire-hook-core/src/projection.rs`, PJ = `projector.rs`, PL = `pipeline.rs`, V = `src/install/vendor.rs`, H = `src/oci/hook.rs`, R = `src/install/hook_registrar.rs`, S = `src/command/status.rs`, D = `docs/src/content/docs/hooks.md`, HS = `catalog/skills/grim-authoring/references/hook-spec.md`, W = `.agents/upstream-watchlist.md`, ADR = `.agents/adr/adr_hooks_support.md`.

### #418 Codex runs a denied call (defect)
- Code: P:219-242 (codex `PreToolUse` row; `reason: Some("reason")` only). `ProjectionRow.reason` is `Option<&'static str>` (P:~118-124); a second reason path means a type change to a slice. Readers of that field: PJ:172 (`permitted_fields`), PJ:294-309 (the write), tests PJ:505 and PJ:549 (`row.reason.expect(..)`).
- Tests that pin current behaviour: Rust only. `crates/grimoire-hook-core/src/projector.rs` `a_verdict_reaches_every_target_its_row_names_c004` (:625), `every_shipped_pair_permits_its_own_verdict_and_reason` (:833), `permitted_and_forbidden_never_overlap` (:859). No Python test in `test/tests/` asserts a Codex deny shape (grep for `"approve"` and `"block"` returns nothing). A new regression test is needed (the issue's repro is `grim-hook codex PreToolUse <root>`; the launcher harness is `crates/grim-hook/tests/launcher.rs`).
- Docs stating current behaviour: D:341-351 (client translation table: Codex row lists the two verdict fields, not the reason fields); ADR C-004 table at `.agents/adr/adr_hooks_support.md:1306`.

### #419 status keeps approved Codex hook at client-trust-pending (defect)
- Code: S:3395-3420 `requires_client_approval` (returns `true` only for Codex; doc says "Grim cannot observe the approval"); S:2148-2152 and S:2188-2189 (the two places the cause is produced); cause enum `src/api/artifact_status.rs:129-132`, state map :270, message :326-330, `ALL` array of 29 at :694, count asserted at :931. Path helper for Codex `config.toml` already exists: `src/install/vendor_codex.rs:389-390` (`settings`/MCP config path, honours `CODEX_HOME`).
- The trust key is positional: `<file>:<event>:<group_index>:<handler_index>`; the hash covers event name, matcher and the normalized handler (`.agents/research/research_hooks_codex_surface.md:74-114`). Grim writes one group per registration: `src/install/vendor_codex.rs:296-335`. So a comparison needs the group index grim wrote and a reimplementation of Codex's hash (unverified whether the current Codex still hashes this way).
- Tests: `test/tests/test_hooks_upgrade.py:354-392` (asserts `client-trust-pending` after upgrade); S unit tests 6724-6785, 6951, 7015; `src/api/hook_report.rs:219`.
- Docs/records: `docs/src/content/docs/hooks-troubleshooting.md:205-216`; `docs/src/content/docs/json-interface.md:825`; W row 251 ("Client-side hook approval | Codex ... none"); `.claude/rules/subsystem-install-layout-hooks.md` (no claim on trust). The issue's AC asks for the record format in W.
- Related existing code: R:827-851 (`retrusted_gatekeepers`, `warn_codex_retrust`) already guesses re-trust by string comparison with the old `hooks.json`.

### #420 Re-verify Codex projection on current CLI (probe, may change rows)
- Code: P:219-242 (`approve`/`ask` tokens in `verdict_tokens`; same row as #418), P:243-259, P:260-270, P:271-288 (Codex rows); S (hooks-disabled feature flag: new gate near S:2160-2190, new cause in `artifact_status.rs`); `vendor_codex.rs` (no read of `[features] hooks`; unverified whether any exists); envelope fields (`turn_id`, `permission_mode`, `model`, `transcript_path`) only reach handlers inside `raw`.
- Tests: same as #418 plus `PJ:359-...` projection-pair tests; `test/tests/test_hook_launcher.py:162-220` (Codex shell form fires launcher).
- Docs/records: D:341-351; W rows 247-265 (Hook-kind watchlist, all `verified 2026-08-17` / `2026-09-28`); `.agents/research/research_hooks_codex_surface.md`. The AC needs new W rows with the Codex version.

### #421 Hooks on vendor-native events
- Code: R:2481-2490 (`desired_entries` skips an entry with no canonical `event`; debug line "not dispatchable in v1"); `crates/grimoire-hook-core/src/table.rs:111-175` (`DispatchEntry.event: CanonicalEvent`, selection key `(root, client, event)`); `crates/grimoire-hook-core/src/event.rs:151-156` (`canonical_event`, native names resolve to `None` by design); `crates/grimoire-hook-core/src/argv.rs` (launcher grammar); P:96-105 and P:148-154 (rows exist only for the four canonical events; doc says native moments are "projected by that vendor's native passthrough, not by this table"); V:842 `hook_event_name` (derived from canonical events only); V:956-1011 `hook_registration`; H:329-336 (`HookEntry.event: Option`), H:726-760 (rules 2, 9; `mutator` on a native-only moment refused at build), H:795-800 (`declares_native_event` reads only key presence); `src/command/hook/list.rs:327-346` (`events_of` already lists `<vendor>.<native>`).
- Tests that pin current behaviour: `test/tests/test_hook_launcher.py:277-300` (an event the launcher cannot map selects nothing, exit 0, incl. `claude PermissionRequest` at :292); `test/tests/test_hook_run_runtime.py:432` (`test_an_unknown_event_and_an_empty_client_spawn_nothing_c007`); `crates/grimoire-hook-core/tests/frozen_interface.rs:52` (launcher argv grammar); `crates/grim-hook/tests/launcher.rs:287-307`; H tests near :1965 (native-only moment must build).
- Docs/catalog stating it: HS:114-132 and :318-340 (override example uses `codex.event = "PermissionRequest"`, "reached natively"); `src/command/testdata/hook.schema.json:69` (published schema text "native-only moment"); `docs/src/content/docs/hooks.md` (no override section at all — grep finds none).

### #422 Observer hook can add context
- Code: PL:775-818 `assemble`, the filter at PL:798-803 (`tier != Observer`) and the matching `user_message`/`stop` filters at PL:809-815; PL:84-96 (`TierPlan` doc: observers "cannot change what happens"); `event.rs:93` (tier doc string, also in published schema: `src/command/testdata/hook.schema.json:138`); `src/install/client_target.rs:695-699` (the matrix doc argues an observer emitting context "would contradict its own tier definition").
- Tests: PL:1741 `an_observer_cannot_deny_through_compose`, PL:2217 `an_observer_verdict_is_ignored`; PL tests around 2110. Schema golden: `src/command/schema.rs:559` `hook_schema_stdout_is_byte_identical_to_the_golden` (moves if the `HookTier::Observer` doc string changes).
- Docs: D:261-272 (tier table: observer "nothing ... answers are discarded"); HS:134-165 (`observer | Read the event; its response changes nothing`); `catalog/hooks/README.md:13-16` and `catalog/hooks/tool-call-logger/hook.toml:6,10` ("response is discarded by design"); ADR:1311 (notes "`pipeline::assemble` drops observer context" for Copilot SessionStart); ADR risk row 12 at :1651 (observer "output ignored, safe by design").

### #423 Pattern matchers
- Code: V:302-330 `classify_matcher` and `MatcherForm` (V:250-262); V:385-440 (`SHELL_COMMAND_TOOLS`, `matcher_may_select_shell_command_tool`, treats `NotTranslatable` as "could select a shell tool"); V:984-993 (`MatcherNotLossless`); `crates/grimoire-hook-core/src/glob.rs:14-60` (launcher's own `*`/`?` glob, `.` is literal); `crates/grimoire-hook-core/src/run.rs:327-337` (`matcher_admits`); `crates/grimoire-hook-core/src/manifest.rs:20-24,60` (charset `A-Za-z0-9_*?./-|`, 256-byte cap); H:876-900 (`validate_matcher`, already rejects characters outside the charset at `grim build`); `table.rs:382`.
- Tests: V:2511 `classify_matcher_admits_exactly_the_three_translatable_forms`, V:2546 `decision_k_predicate_follows_the_documented_rule_table`, V:2629 `hook_registration_goldens`; H:1644-1685; `test/tests/test_hook_run_runtime.py:258` (alternation).
- Docs: HS:184-209; `docs/src/content/docs/artifacts.md:90`; `src/command/testdata/hook.schema.json:76`; ADR C-018/C-025 (matcher translation, lossless-or-decline).

### #424 Project scope for Codex, Copilot, Qoder
- Code: `vendor_codex.rs:343` (`kind_surface` false for Hook at Project) and :691-693 (`hook_config_path` None at Project); `vendor_copilot.rs:372`, :781-783; `vendor_qoder.rs:223`, :205-211; V:777-795 (the roster table in the `hook_surface` doc) and V:1680-1725 (`SCOPE_GAPS` + `kind_surface_is_true_everywhere_except_the_declared_scope_gaps`); R:948-952 (`hook_clients` filters on `kind_surface`); R:1456-1500 (project confinement, symlink rules); R:2639-2800 (`ensure_settings_local_excluded`, the untracked-file approach Claude uses); S:2206-2240 (`arming_message` appends "install with --global").
- Tests: V:1680-1725; `test/tests/test_hooks_qoder.py:243-265` (S-104, "global-only", points at `--global`); `test/tests/test_hook_arming.py:619` (project hook arms with nothing armable in the workspace — Claude).
- Docs/records: D:361-391; `docs/src/content/docs/clients.md:234-245`; HS:426-440; `.claude/rules/subsystem-install-layout-hooks.md:123-135`; W row 252; ADR A1 at `.agents/adr/adr_hooks_support.md:340-353`, Decision I at :851; `.claude/rules/arch-threat-model.md:67-80` (I1).

### #425 User message and stop request reach the client
- Code: P struct (needs two new columns; all 16 rows get a literal edit); PJ:360-366 (the warning "names no target for `user_message` or `stop`"); P:200-217 (claude `Stop` row, `context: None`; the AC adds a context target); `event.rs:51-75` and V:888-919 (`hook_tier_support` rule 3 degrades on absent `context`; a new column may alter that rule); `src/command/hook/projector.rs:34-70` (test recomputes the rule from the row, must follow any rule change). `assemble` already merges both members (PL:809-815).
- Tests: PJ:711 `a_context_with_no_target_is_dropped_not_an_error` (pattern to copy); `crates/grimoire-hook-core/src/response.rs:182-206`; `src/command/hook/projector.rs` (C-021 test).
- Docs: D:238-250 (response table: "`user_message` ... no client carries it, so grim drops it with a warning"; same for `stop`); HS:242-268; ADR C-004 table (:1298-1316).

### #426 Common payload fields in the envelope
- Code: `crates/grimoire-hook-core/src/envelope.rs:109-125` (`EnvelopeMeta`), :212-250 (`build`, fixed member order), :345-398 (`ClientPayload`, `read_client_payload`: reads only `cwd`, `session_id`, tool); `run.rs` (builds `EnvelopeMeta`); `envelope.rs:74` (`ENVELOPE_SCHEMA = HOOK_SCHEMA_VERSION = 1`, `manifest.rs:12`).
- Tests: `envelope.rs:609` `the_envelope_carries_grims_own_fields_beside_raw_c002` and the other tests in `envelope.rs:522-759`; `test/tests/test_hook_run_runtime.py:152` (envelope on stdin); `test/tests/test_hooks_port_contracts.py:205` (env vars).
- Docs: D:192-216 ("these members in this order"); HS:242-262; ADR C-002. No JSON Schema file for the envelope exists (grep); the AC's "envelope schema" means the docs table (unverified that the issue means something else).

### #427 Mutator on shell-command tools
- Code: V:956-1000 (block at ~977-983, `MutatorOnShellCommandTool`), V:165-200 (variant doc quotes ADR decision K), V:385-460 (`SHELL_COMMAND_TOOLS`, predicate); R:961-985 (comment on the P-1 row-leak the refusal exists to prevent); `src/install/client_target.rs:640-700` (`HOOK_CELL_PROBE_MATCHERS = [Some("Read"), None]`: the `None` probe is refused only because of K) and :769 `hook_matrix_cell`.
- Tests: V:1444 `every_mutator_capable_client_names_its_shell_command_tools`, V:2546, V:2629; `test/tests/test_hook_decline_dispatch.py:122` (`test_a_declined_mutator_is_not_dispatched_p1`) and :251 (every-entry-declined case); R tests near :5365-5380; `src/command/hook/projector.rs` (C-021).
- Docs/records: ADR Decision K `.agents/adr/adr_hooks_support.md:927-946` (and C-004/C-011 rows :1221-1228); `docs/src/content/docs/clients.md:257-259`; HS:440-445; `catalog/hooks/README.md:22-25`; W rows 247-248; D (no direct K statement; the Copilot transcript effect is in ADR/W only).

### #428 Rewrite a tool result at PostToolUse
- Code: `response.rs:77-100,113-160` (`CanonicalResponse`, strict parse, new member); `event.rs:96-130` (`HookTier`, `is_valid_at`, `admits_mutation` is a query over P); PL:250-331 `compose` (phases: mutators, then gatekeepers and observers; a result rewrite needs its own phase or reuse of the mutator threading) and PL:775-818 `assemble`; P (new column; today `mutation: None` at PostToolUse, with comments P:249 and P:316 naming `updatedMCPToolOutput` and `modifiedResult` as "native-only"); PJ:341-348; H:726-760 (build-time tier/event validation, "rejects the member at an event that cannot carry it"); V:888-919.
- Tests: `event.rs` test pinning "a mutation target outside PreToolUse would widen the mutator tier" (PJ:378 region, `a_mutation_target_outside_pretooluse_would_widen_the_mutator_tier`); PL compose tests; `src/command/hook/projector.rs`; H tests for rule 2.
- Docs: D:238-272; HS:134-182 (tier table "valid at"); ADR C-004 table (:1298-1316, "`updatedMCPToolOutput` is a *result* rewrite ... native-only").

### #429 Vendor-specific registration fields
- Code: H:329-395 (`HookEntry.vendor` flattened map, validated only as "is a client name, value is an object", H:722-735), H:1004-1016 (`HookRegistration { event, matcher, command, shell, timeout }`); V:1000-1011 (assembly of the registration); R:1382-1410 (`one_per_matcher`, `same_element`: the merge point for hooks sharing an entry, "longest timeout wins"); writers `vendor_claude.rs:366-410` (`hook_spliced_handler`), `vendor_codex.rs:296-335`, `vendor_copilot.rs:330-362`, `vendor_qoder.rs:217-222`; `src/install/json_splice.rs` (element identity after landed ownership fix); `src/command/hook/list.rs:327-346`. Today nothing reads `[hooks.<client>] timeout` outside validation (grep of `.vendor` finds H and `list.rs` only) — see section 9.
- Tests: V:2629 `hook_registration_goldens`, V:2752 `hook_registration_command_ignores_every_entry_field`; vendor writer tests (`vendor_claude.rs:782`); `test/tests/test_hook_arming.py:1317-1384` (marker/identity, exec form); H:1545-1547 (asserts `entry.vendor` empty in a case); H:1990 (typo'd namespace).
- Docs: HS:318-350 (override tables, "no free-form escape hatch", "reaches that vendor's own structured field or nothing"); `src/oci/hook.rs` doc on `vendor` field (C-018b); `docs/src/content/docs/artifacts.md:64-100`.
- Interaction: Codex's trust hash includes the normalized handler (async, status message ...) per `.agents/research/research_hooks_codex_surface.md:74-100`, so a Codex passthrough field changes the approval hash.

### #430 Vendor-specific response fields
- Code: `response.rs:113-160` (strict reader; `unknown members are ignored` today), PJ:202-390 `project` (post-condition forbidden-field check at PJ:380-390, `write_at` :405), P:96-105 doc ("projected by that vendor's native passthrough"), PL:775-818 (`assemble` order rule); `crates/grimoire-hook-core/src/audit.rs` (`sanitize`, CWE-117 handling for `reason` and `context`; PJ:310-335 comment).
- Tests: PJ tests at :833-873 (permitted/forbidden consistency), PJ:711; `crates/grimoire-hook-core/src/response.rs:182-206`.
- Docs: D:238-250; HS:242-268; ADR:1307 (codex `PermissionRequest` forbids `updatedInput`, `updatedPermissions`, `interrupt`, "fail closed if present").

### #431 Non-command handler types
- Code: `crates/grimoire-hook-core/src/manifest.rs` (`HookHandler`: `argv` / `command` only, flattened into `HookEntry`), H:722-724 (rule 1, ambiguous handler), H:329-395; `table.rs` (`DispatchEntry.handler`); `HookRegistration.command` (H:1004-1016) and the four writers; R (`one_per_matcher`, entry identity); `pipeline.rs` (the whole compose model assumes grim runs every handler: PL:250-331). Schema golden `src/command/testdata/hook.schema.json` moves if `HookHandler` gains a variant (`schema.rs:559`).
- Tests: schema golden; H tests for rule 1; `test/tests/test_hooks_fixes_table_forward_compat.py` (dispatch table read rule); `crates/grimoire-hook-core/tests/frozen_interface.rs`.
- Docs/records: ADR D1 "dispatcher entry per (client, event)" at `.agents/adr/adr_hooks_support.md:313-318` and D2; `.agents/adr/adr_hook_native_dispatcher.md` (launcher contract); `.claude/rules/arch-threat-model.md:126-133` (I2: identity is content, re-checked at use — a client-run `prompt`/`http` handler has no grim re-check; unverified whether that is an I2 violation or only a recorded trade).

### #432 Qoder Stop gatekeeper and live probe
- Code: P:398-410 (qoder `Stop` row, `verdict: &[]`), P:361-397 (other Qoder rows), comment P:348-360 ("every cell read off `qodercli` 1.1.64's schema"); `vendor_qoder.rs:201-222`.
- Tests: `test/tests/test_hooks_qoder.py` (5 tests, S-103..S-106; :166-238 install/status, :243 global-only); P-pair tests in PJ; `src/command/hook/projector.rs`.
- Docs/records: `docs/src/content/docs/clients.md:269-277`; D:361-391 ("Qoder is unverified"); HS:426-440; W rows 258-259 (Qoder unverified, "no login available"); `docs/src/content/docs/hooks.md:341-359`.

### #433 Re-verify Copilot event names and input rewrite
- Code: P:289-336 (copilot rows incl. `Stop` at :337-352? the `Stop` row starts at P:337); V:822-841 (event-name derivation doc, PascalCase trap), V:842 `hook_event_name` (a camelCase switch would be an override in `vendor_copilot.rs`); `vendor_copilot.rs:330-362` (`hook_file_document` writes event key straight from the registration, `timeoutSec`, `exec`/`args`).
- Tests: `test/tests/test_hooks_copilot.py:84` (S-107, only `updatedInput`), :99 (S-108, SessionStart flat form); V:2629 goldens; PJ pair tests.
- Docs/records: `docs/src/content/docs/clients.md:247-259` (says Copilot "projects PreToolUse, PostToolUse, and SessionStart"); HS:437-445 (same sentence); ADR C-130..C-132 (live gate 2026-09-28, CLI 1.0.88); W rows 247-249, 260; P comments P:300-310.

### #434 Renderers for Droid, Cursor, Junie, Antigravity, Gemini, Kiro
- Code (per new client): a new `src/install/vendor_<client>.rs` (the Vendor trait impl, V:777-1100), registration in `src/install/client_target.rs`; P (append rows; the table doc says "Adding a client means adding rows here" and columns are append-only); V:385-398 (`SHELL_COMMAND_TOOLS` row required per client, "adding the row is part of adding the client" V:429-435), V:777-795 (roster doc table), V:1680-1725 (`SCOPE_GAPS`); R:487-500 (`HOOKS_WINDOWS_VERIFIED = [Claude]`), R:948; `src/install/client_target.rs:1076-1100` (clients.md matrix parity test).
- Tests: V:2784 `hook_registration_declines_every_client_without_a_hook_surface` (enumerates declining clients: must shrink), `client_target.rs:2100` `hook_matrix_cell_declines_every_client_with_no_hook_surface`, the matrix parity test, `crates/grimoire-hook-core/src/argv/contract_tests.rs:195` (iterates the clients in the projection table), `src/command/hook/projector.rs`.
- Docs/records: `docs/src/content/docs/clients.md` (Hook column, generated-parity), HS:426-456, D:361-391; W rows 242-246 (the deferred 12 clients, "grim-side schedule"); V:777-795; ADR "Explicitly out of scope" and D7.

## 2. Hot files (three or more issues)

| File | Issues | Same function or table, or separate regions |
|---|---|---|
| `crates/grimoire-hook-core/src/projection.rs` | #418, #420, #425, #428, #432, #433, #434 (and #421 if native rows are tabled) | True conflict at the `ProjectionRow` struct (P:~96-150: #418 turns `reason` into a slice, #425 and #428 each add columns) because each new column forces an edit to all 16 row literals, so it collides with every per-row edit. Per-row edits: Codex `PreToolUse` P:219-242 is shared by #418 and #420 (same row); Qoder `Stop` P:398 is #432 alone; Copilot rows P:289-352 are #433; Claude `Stop` P:200 is #425 alone. #434 appends rows at the end (after the Qoder rows). |
| `src/install/vendor.rs` | #421, #423, #424, #427, #429, #431, #433, #434 | `hook_registration` (V:956-1011) is shared by #421 (event name), #427 (block at ~977), #423 (matcher classification ~987), #429/#431 (registration assembly ~1000): one function, contiguous separate regions, textual conflicts likely. `classify_matcher`/`MatcherForm` (V:250-330) and the predicate (V:385-440) are shared by #423 and #427 (true conflict: the predicate branches on `MatcherForm`). `SHELL_COMMAND_TOOLS` (V:385) is #434 (rows) and #427. `SCOPE_GAPS` test table (V:1680) is #424 and #434. |
| `crates/grimoire-hook-core/src/pipeline.rs` | #422, #425, #428, #430, #431 | `assemble` (PL:775-818) is edited by #422 (filter at :798-803), #425 (user_message/stop merge :809-815, if the observer decision changes), #428 (result member) and #430 (raw merge): one function, true conflict. `compose` (PL:250-331) is #428 (a new phase) and #431 (non-grim handlers). |
| `src/oci/hook.rs` | #421, #423, #428, #429, #431 | Separate regions: `validate` rules (H:726-760: #421, #428), `validate_matcher` (H:876: #423), `HookRegistration` (H:1004: #429, #431), `HookEntry`/`HookHandler` (H:329-395: #429, #431). `HookError` enum (H:1029+) gets variants from several. |
| `src/install/hook_registrar.rs` | #419, #421, #424, #427 (tests), #429, #431 | Separate: `desired_entries` native skip R:2481 (#421), `one_per_matcher`/`same_element` R:1382-1410 (#429, #431), `hook_clients` R:948 and confinement R:1456-1500 (#424), `retrusted_gatekeepers` R:827-851 (#419). Tests in the same 4000-line module block. |
| `src/command/status.rs` | #419, #420, #421, #424 | `hook_arming` ladder S:2085-2200 is shared by #419 (rung 5 / `requires_client_approval` S:3412) and #420 (new "hooks disabled" gate) and #421 (visible decline reason): same function. `arming_message` S:2226-2240 is #424 alone. |
| `src/api/artifact_status.rs` | #419, #420, #421, #423, #431 (new causes or decline text) | Enum, `state()`, `message()`, token, and `ALL` (array length 29, asserted at :931): each new cause edits the same five places; pure merge conflicts, no semantic overlap. |
| `docs/src/content/docs/hooks.md` | #418, #420, #421, #422, #423, #424, #425, #426, #428, #430, #432, #433 | Tables: response table :238-250 (#425, #428, #430), tiers :261-272 (#422, #428), translation :341-359 (#418, #420, #428, #432, #433), global-only :361-391 (#424, #432), envelope :192-206 (#426, #421). Same-table true conflicts are likely for the three tables. |
| `catalog/skills/grim-authoring/references/hook-spec.md` | same as the docs plus #429 and #431 | Events :114-132 (#421), tiers :134-165 (#422, #428), overrides :318-350 (#421, #429), which clients :426-456 (#424, #432, #433, #434). The catalog drift review (`task catalog:verify`, `AGENTS.md` "First-Party Catalog") applies to every docs change. |
| `.agents/upstream-watchlist.md` | #419, #420, #424, #427, #432, #433, #434 | Separate rows (:229-265); only #420 and #433 add several rows each. |
| `docs/src/content/docs/clients.md` | #424, #427, #432, #433, #434 | Separate subsections (:234, :247, :269); the Hook matrix column is parity-tested (`client_target.rs:1076`). |

Files edited by exactly two issues (not hot): `envelope.rs` (#426, and #421 only if the `event` member changes meaning), `vendor_codex.rs` (#419, #424, #420), `response.rs` (#428, #430, #425 only if a member changes), `table.rs` (#421, #429, #431: three if each adds a table field; the table read rule allows optional fields).

Size gate, shared by every change in `crates/grimoire-hook-core` and `crates/grim-hook`: the launcher has a byte budget (512 KiB, 640 KiB musl; `.agents/adr/adr_hook_native_dispatcher.md` D1; `task rust:hook:size`, CI `.github/workflows/verify-basic.yml:204-227`) and a dependency allowlist (`.claude/rules/product-tech-strategy.md`: `serde` and `serde_json` only; no regex crate). Any issue that adds launcher code consumes the one budget (#421, #423, #425, #426, #428, #430). A regex form for #423 cannot use a regex crate in the launcher.

## 3. Dependencies

Code-order dependencies (A needs B first or shares the same code with B):

- #420 after #418: both edit the Codex `PreToolUse` row (P:219-242); #418 changes the reason column, #420 may change the `approve`/`ask` tokens in the same row.
- #421 needs a way to project an answer at a non-canonical event. `projection_for` returns `None` for native names, so `project` returns `NoSurface` (PJ:209-215). Either a row mechanism keyed on a native name, or #430 (raw per-client fields), must exist first for "its answer reaches the client" (#421 AC 1). The issue says it "pairs with" #430. Evidence against a hard dependency: an observer needs no answer, so a native observer could land alone.
- #421 interacts with #423 only through "matchers on non-tool events" which #423 explicitly excludes.
- #422 and #425 share a decision (observer `user_message`/`stop`, issue #422 scope bullet 3) and the same lines in `assemble` (PL:809-815). Either order works if one carries the decision; doing #425 first leaves the observer filter as the only open edit for #422.
- #428 builds on the column set of #425 (both add `ProjectionRow` columns) and on the order rule in `compose`; if #430 is also in play, "grim's composed fields win over a raw field" (#430 scope) means #428's composed result field exists before the merge rule can name it. Not a hard dependency (a raw `updatedMCPToolOutput` would work as a stopgap).
- #426 before #428 is soft: a result-rewrite handler can read the tool result from `raw` today; #426 makes it portable.
- #427 and #423 share `MatcherForm`/predicate code (V:302-440). #427's "lifted" outcome changes which `NotTranslatable`/`All` cases refuse; #423 adds a new matcher form that the predicate must classify. Same function family, order-sensitive for tests (V:2546).
- #429 and #431 both change `HookRegistration` (H:1004-1016) and the four writers; #431's "register beside the launcher as its own client entry" depends on #429's "give a hook its own entry when fields conflict" (the issue text for #429 scope bullet 2). #429 first, if both land.
- #429 changes Codex's approval hash (handler fields are hashed, `research_hooks_codex_surface.md:74-100`), which is the thing #419 compares. #419 and #429 are order-independent in code but #419's test fixtures would move.
- #424 changes the Codex hook file's path and so the Codex trust key source (`hook_key(key_source,...)`, same research file); #419 reads that key. Soft coupling.
- #434 depends on the column set being final: each new client carries rows for all columns. Adding #434 rows before #425/#428 means touching the new rows again.
- #432 and #433 are pure data plus probes; no code dependency, but each can invalidate a row that #425/#428 would extend (Qoder `Stop`, Copilot `PostToolUse`).

Independent pairs (no shared function, table or test): #418 and #423; #418 and #426; #419 and #423; #419 and #425; #422 and #424; #423 and #426; #424 and #425, #426, #428, #430; #426 and #427; #427 and #430; #431 and #422, #423, #425, #426, #432, #433; #432 and #433 (separate rows, separate clients); #434 and #418, #419, #422.

## 4. Decision records that must change with the code

| Issue | Record and identifier | What it says now | What changes |
|---|---|---|---|
| #418 | `.agents/adr/adr_hooks_support.md:1306` C-004 row "codex · PreToolUse"; `crates/grimoire-hook-core/src/projection.rs:219-242` | One `reason` per row | Row gains a second reason path (the ADR table row names `reason` only) |
| #420 | same C-004 table; W rows 247-265 | `approve` for allow; `ask` unsupported in `decision`, `ask` in `permissionDecision` | Depends on probe outcome |
| #421 | ADR D3 (`.agents/adr/adr_hooks_support.md:321`): "canonical breadth exactly four events, everything else native via `<vendor>.event` (D3)"; `src/install/hook_registrar.rs:2481`; HS:125-129 ("There is no fifth canonical event, and there never will be one by addition"); `.claude/rules/subsystem-install-layout-hooks.md` | Native moments are not dispatchable in v1; an ADR is required by the issue itself | New ADR or amendment: dispatch key, registration under native names, answer path |
| #422 | ADR D4 tier definitions (:322) and `HookTier::Observer` doc (`event.rs:93`: "its response cannot change what happens"); ADR risk row 12 (:1651); `client_target.rs:695-699` (argues the opposite); consent prompt wording (ADR :1134, :1502, tiers shown in approval) | Observer output is discarded | Tier redefined; the schema text moves (`hook.schema.json:138`); the consent/risk text that calls observer "safe by design" is affected |
| #423 | ADR C-018/C-025 (matcher charset and lossless-or-decline); `src/oci/hook.rs:329-345` doc ("an exact name or a glob, never a regex"); `.claude/rules/product-tech-strategy.md` (launcher dependencies) | Only exact or `A|B` translates | New form and its per-client meaning; launcher dialect (glob) vs client regex |
| #424 | ADR amendment A1 (`:340-353`): "Project scope is Claude-only. Codex and Copilot ship global-only" and "Widening stays additive ... requires a client offering a *non-environment-derived* launcher reference"; ADR Decision I (:851); `arch-threat-model.md:67` I1; ADR A8 (Qoder global-only); `subsystem-install-layout-hooks.md:123-135`; W row 252 | Global-only by security decision | New ADR (named in the issue); A1/A8/I1 text amended |
| #425 | ADR C-004 text (the table has no column for either); `crates/grimoire-hook-core/src/projector.rs:360-366` | Dropped with warning | Table gains columns; docs sentence "no client carries it" (D:247-248) removed |
| #426 | ADR C-002 (envelope); D:192-206 | Fixed member list | Additive fields, `schema` stays 1 |
| #427 | ADR Decision K (`.agents/adr/adr_hooks_support.md:927-946`): "`mutator` is `Declined` per tool shape, not per client ... enforced ... pinned by a test"; W rows 247-248; `clients.md:257` | Refused | Lifted wholly, per client or by author opt-in; the issue requires the decision to be recorded |
| #428 | ADR D4 (mutator "an input rewrite"), `event.rs:96-130` tier docs, ADR C-004 rows "⊘ (`updatedMCPToolOutput` is a *result* rewrite ... native-only)" | Result rewrite is native-only | New response member, tier rule, composition order (ADR :1225 holds the existing O composition invariant for input) |
| #429 | HS:349 and `src/oci/hook.rs` `vendor` field doc: "there is deliberately no free-form escape hatch"; C-018b (override never interpolated into a command string) | Overrides are validated by namespace only | Passthrough keeps C-018b if it lands in structured fields; tension with the "no free-form escape hatch" wording (HS:340-346) |
| #430 | `projector.rs` module doc ("never a `match` on a client name"; projection is table-driven); `projection.rs:96-105` ("native passthrough"); ADR :1307 forbidden set for Codex `PermissionRequest`; `audit::sanitize` rule at PJ:310-335 | Only mapped fields are written | A raw object bypasses the `sanitize` text control and the forbidden-field post-condition (PJ:380-390) is the only guard; new rule needed |
| #431 | ADR D1 (dispatcher entry per `(client, event)`), D2; `adr_hook_native_dispatcher.md` launcher contract; `arch-threat-model.md:126-133` I2 | One command per entry, run by the launcher | New ADR (named in the issue) |
| #432/#433 | ADR amendment A8 and C-122 (Qoder rows read off 1.1.64's schema); ADR C-130..C-132 (Copilot PascalCase and `updatedInput`, live 2026-09-28, CLI 1.0.88); W rows 247-249, 258-260 | Rows as recorded | Only if probes contradict them; otherwise W rows get new versions |
| #434 | ADR "Explicitly out of scope" and the deferred-12 roster (V:777-795); W rows 242-246 | Declined | Rows flip per client; ADR phase-3 text |
| #419 | ADR D7a: "grim **never** writes a vendor's trust record" (`.agents/adr/adr_hooks_support.md:331`); W row 251; `status.rs:3395-3410` doc | Read-only access is not forbidden by D7a | W row 251 and the `requires_client_approval` doc change; no ADR contradiction found |

## 5. Stability

What the documents say about the hook kind:
- `docs/src/content/docs/stability.md:530-580` (section "Unstable", first bullet): hooks are "experimental pre-1.0. These may change in any minor release, in ways that are not always additive", listing the `hook.toml` authoring surface, the config tables, the lock `[[hook]]` array, every `grim hook` verb and report JSON, `grim schema --kind hook`, and the dispatch table's on-disk shape.
- Four launcher contracts "built to be frozen" (:545-562): launcher argv `grim-hook <client> <event> <root>` (can gain new `<client>`/`<event>` values, never an operand); exit codes `0,1,64,65,74,79` (never `2`); dispatch table read rule (`schema` stays 1, readers ignore unknown keys, "New capability arrives as optional table fields, never as argv"); registration shape (Copilot `exec`/`args`, Claude global `command`/`args` on Unix, Claude elsewhere, Codex and Qoder one shell string; "The same grim writes the same bytes every run. Codex keys its stored approval on that text").
- Frozen even though the kind is experimental (:561-575): hook literals already shipped inside frozen reports (`install` row `armed`; `status`/`hook list` `state` and `cause` tokens; `export` hook-admission `reason` literals) under the additive policy; and the OCI wire format ("a `schema = 1` `hook.toml` pushed today stays readable by every future grim. An incompatible manifest change ships as a new `schema` version and never changes what `schema = 1` means" :575-579).
- `docs/src/content/docs/json-interface.md:885-889` ("The hook kind's closed list of report additions") and :880-883 (new causes are additive; an unknown `cause` is "not armed, reason unknown").
- The handler envelope, handler response and projection table are not named in `stability.md` (grep for "envelope", "projection" finds no hook statement). They fall under "experimental parts" only by implication (unverified reading).
- `.agents/adr/adr_render_layout_stability.md:112`: vendor render layout is outside the 1.0 contract. Hook registration files are renders, but `stability.md:555-562` separately freezes the registration shape, so the two documents overlap and no document says which wins for hooks (unverified).
- `AGENTS.md` Principle 9 ("Stabilization freeze ... breaking changes are prohibited ... Layout moves ship automatic state migration, an old-path reaper, and an upgrade fixture; renderer changes prove self-heal"). The hook kind's own ADR says no compatibility machinery for it (`adr_hook_native_dispatcher.md` Decision Drivers: "Experimental: no backwards-compatibility machinery", owner decision 2026-10-25).

Per issue, what touches a stated contract:
- #418: rendered output for Codex (additive field); registration unchanged. Codex approval hash unchanged (hash covers the registration, not the answer; unverified for 0.173.0).
- #419: adds no cause if reusing `client-trust-pending`/armed; read-only parse of Codex `config.toml`.
- #420: may add a cause (`hooks disabled`), additive under the closed-list policy; may change `approve`/`ask` rows (rendered output).
- #421: dispatch table `event` field type (read rule says optional fields only: an event string outside the four is a value change, not a field add; unverified how an old launcher reads it, `table.rs` read rule skips an unreadable entry but exits `65` when an invocation selects one); launcher argv event token (allowed by :547); registration under native names (new rendered output).
- #422: changes the meaning of an existing tier (published in `hook.schema.json:138`, golden-pinned) — schema text only; behaviour change for existing `observer` hooks (context now delivered).
- #423: changes what `matcher` values mean on the wire (`schema = 1`); if existing `*`/`?` glob entries or `.` change meaning that conflicts with :575-579. A new accepted form that was rejected at build before is additive.
- #424: new files written at project scope for three clients and a new launcher reference in a registration (registration shape contract :555-562, Codex hash note).
- #425, #426: additive output and envelope members.
- #427: relaxes a build-time refusal (additive); new rewrites change what runs on user machines.
- #428: new response member, new tier rule (additive); `hook.toml` unchanged unless the tier valid-at set is exposed in the schema golden.
- #429, #431: manifest fields captured verbatim (additive) and registration contents (registration shape contract; Codex hash).
- #430: additive response member.
- #432, #433: row data; Copilot event-name change (if probe shows camelCase) would change the registered event keys, a layout move for existing installs needing self-heal (Principle 9 text above; the hook kind's own "no compat machinery" decision applies).
- #434: new clients (additive; new files).

## 6. Live clients

On PATH (checked with `command -v`, `--version`; no login, no session):
- `claude` /home/mherwig/.local/bin/claude, version 2.1.334 (Claude Code).
- `codex` /home/mherwig/.local/bin/codex, `codex-cli 0.172.0`. Issue #418's report is on 0.173.0. `~/.codex` exists with an `auth.json` (not read).
- `qodercli` /home/mherwig/.local/bin/qodercli, 1.1.102. Last recorded grim probes: 1.1.64 (W row 258). Whether a login works is unverified (the discussion file lists it as "if its login works").
- `copilot`: not on PATH. Last live probe recorded: CLI 1.0.88 on 2026-09-28 (`projection.rs:289-310`, W row 260).
- Host is Linux; no Windows (`/mnt/c` is absent per the owner's memory notes; unverified here).

Acceptance criteria that name a live run:
- #418: "A live run on the current Codex CLI shows that a denied command does not run" (Codex).
- #420: "Each point ... has a recorded live result in W, with the Codex version" (Codex); allow/ask behave as documented (Codex).
- #421: "runs on Claude Code and its answer reaches the client"; "same works for one native event each on Codex, Copilot and Qoder" (Claude, Codex, Copilot, Qoder).
- #424: "A project-scope hook runs on at least one of the three clients" (Codex, Copilot or Qoder; Codex project trust "trusted project layers only" is a probe item).
- #427: "If lifted: ... verified live" on each client that supports it (Claude, Codex, Copilot).
- #428: "verified live" on at least Claude Code and Copilot.
- #432: "A recorded live run shows a grim `PreToolUse` gatekeeper blocking a call on Qoder" (Qoder, needs a login).
- #433: "A recorded live run on the current CLI shows a grim hook firing at each of the four events" (Copilot).
- #434: "Each client ... armed by `grim install`, or has a recorded reason" and the scope line "a live run before it is listed as supported" (Droid, Cursor, Junie, Antigravity, Gemini CLI, Kiro; none on PATH).
- #419: AC is verifiable against a fixture `config.toml`; "format ... read from" a Codex version implies one real Codex approval (interactive `/hooks`, host cannot drive it unattended; unverified).
- #422, #423, #425, #426, #429, #430, #431: ACs are launcher-output and registration-file level; some say "on all four clients" (#422, #423, #425) which a unit test can cover from the projection table. #423 "armed on all four clients and runs only for those tools" and #429 "written registration for that client only" read as file-level. #425 "shown to the user" and "ends the run" read as live (unverified; Claude/Codex locally).

## 7. The unmerged-branch question

`fix/hook-registration-ownership` (tip 33cee76c):
- Ancestry: `git merge-base --is-ancestor fix/hook-registration-ownership origin/main` fails (not an ancestor). It has 4 commits not reachable from `origin/main`: 33cee76c, c6093b72, a04bd868, 44af97df.
- `origin/main` carries the same work under other SHAs: 73b58141 `fix(hooks): keep one dispatcher entry when a client rewrites its settings` (same subject as 44af97df), a70ef6ad `feat(hooks): register Claude hooks in exec form at global scope` (a04bd868), b8386e80 `docs(hooks): ...` (c6093b72), 9ab3615c `chore(agents): record the hook ownership fix and the exec-form probes` (33cee76c). The ordering shows a rebase or recomposition (`/hex-finalize`, per the plan's Status block `Step: finalized`).
- Added files (status `A` in `git diff --name-status origin/main...fix/hook-registration-ownership`): `.agents/plans/bugfix_plan_hook_registration_ownership.md` and `.agents/research/research_hook_exec_form_and_ownership.md`. Both exist on `origin/main` (`git cat-file -e` passes).
- Content check: `git diff --stat origin/main fix/hook-registration-ownership -- src/install src/oci/hook.rs src/command/status.rs test/tests/test_hook* docs/src/content/docs/hooks.md crates` prints no file: hook files are identical. (The wider diff shows differences only in files unrelated to hooks, e.g. `src/command/publish.rs`, because `origin/main` moved on.)
- Consequence: the exec-form registration, the marker-loss repair and `hook_command.rs`/`hook_registrar.rs` rewrites are already in this tree (e.g. V:925 `hook_command_form`, V:956 takes `scope`; R:1382 one-per-matcher registration; `vendor_claude.rs:338` exec form). The discussion file's statement that it "is not an ancestor of `origin/main` and changes hook registration code" is literally true but the changes are on `origin/main`.
- Branch not yet deleted locally; plan State is `review` and its Next line says "merge the pull request" (owner's step). The merge landed (unverified whether via PR; not checked with `gh`).

Other local branches touching hook or vendor files (`git diff --name-only origin/main...<branch>` filtered for `hook|vendor_`; none is an ancestor of `origin/main`; none checked for squash-landing):
- `fix/transitive-followups` (22 commits ahead, tip c9b5b0c6 2026-11-19): `.agents/adr/adr_hook_workspace_consent.md`, `docs/src/content/docs/hooks.md`, `src/command/hook_consent.rs`, `src/hook/policy.rs`, `test/tests/test_hook_consent.py`, `test/tests/test_hooks_port_contracts.py`. Overlaps the consent surface; no overlap with the 17 issues' code.
- `hex/issue-sweep` (24 ahead, tip 8cb9c41b 2026-11-10): `src/command/hook/list.rs`, `src/install/vendor_claude.rs`, `test/tests/test_hooks_qoder.py`, `.agents/adr/adr_vendor_config_and_selection.md`.
- `hex/repository-split` (9 ahead, worktree `uno`, tip 82f4982e 2026-11-26) and `hex/artifact-mirroring` (9 ahead, tip eaa7da0b 2026-11-24): `src/install/vendor_claude.rs`, `src/install/vendor_inverse.rs`.
- `hex/adr-mod-artifact-kind` (checked out under `.agents/worktrees/adr-mod-artifact-kind`, 44 hook-file hits), `hex/config-artifact-type` (39), `hex/lock-pin-stability*` (22-27): large, old branches; their hook-file hits are likely stale divergence from `origin/main` (unverified; not inspected).
- `hex/plan-error-presenter` (worktree `tri`) and `quo`: 0 hook-file hits for the former.
- `backup/*` refs exist, including `backup/fix/hook-registration-ownership-85d5fded` and `-c8b306d6`. Per `.claude/rules/hex-state.md`, an armed `backup/<branch>-pre-finalize` ref is checked for the checked-out branch only; none for `duo` was seen (unverified: exact ref names not matched).

## 8. Existing verification commands

From `taskfile.yml`, `taskfiles/rust.taskfile.yml`, `test/taskfile.yml`, `catalog/taskfile.yml`:
- `task rust:verify` (:20-35 of `taskfiles/rust.taskfile.yml`): `cargo fmt --all --check`, `cargo clippy --workspace --locked --all-targets -- -D warnings`, `cargo-deny`, `cargo build --release`, `cargo nextest run --workspace --release --locked {{.CLI_ARGS}}` (`rust:test:unit`, :72). Covers `grimoire-hook-core`, `grim-hook` and the main crate in one run. A single crate: `task rust:test:unit CLI_ARGS="-p grimoire-hook-core"` (the task passes `CLI_ARGS` through; unverified that `-p` composes with `--workspace`).
- `task rust:hook:size TARGET=<triple> BUDGET=<bytes> [BUILD=...]` (:118) and `task rust:hook:audit` (:133): launcher size budget and dependency audit; CI runs them in `.github/workflows/verify-basic.yml:204-227` and `verify-deep.yml:98`.
- `task test` (`test/taskfile.yml:20-31`, via root `taskfile.yml`): builds `grim` and runs `ocx exec -- uv run pytest -m "not index_e2e and not bench"`. Hook acceptance modules: `test/tests/test_hook_*.py`, `test_hooks_*.py`, `test_example_hooks.py`, `test_guide_agent_hooks.py` (28 files). `task test:quick` and `task test:parallel` exist (:155, :163); `task test:floor` judges the suite floor (`test/SUITE_FLOOR`, `SKIP_CEILING`, `XFAIL_CEILING`).
- `task verify` (root :69): full gate, run before commit; the project note says `env -u OCX_GLOBAL task verify` and a commit-verified stamp under 300 s (owner memory; not re-checked here).
- `task catalog:verify` (catalog drift gate; `AGENTS.md` "First-Party Catalog": CLI or docs-page changes need a drift review of the catalog skills; hook files under `catalog/hooks/` are built with `grim build --kind hook` in `catalog/taskfile.yml:64-73`).
- `task claude:tests` (structural tests for `.claude/` config; relevant if a rule file changes) and `task docs:check` (needs Node 24; not part of `task verify`).
- Schema golden: no separate task; `cargo nextest` runs `hook_schema_stdout_is_byte_identical_to_the_golden` (`src/command/schema.rs:559`).
- Windows: `task test:*` is Linux; Windows proof is a CI deep run (the local `run.sh` path does not exist on this host per owner memory; unverified). `HOOKS_WINDOWS_VERIFIED = [Claude]` at R:487-492.
- Benchmarks touching the launcher: `task bench:hooks` (`taskfiles/bench.taskfile.yml:71`).
- Manual live walkthrough scripts: `test/manual/README.md` (settings env roots `CODEX_HOME`, `COPILOT_HOME`; no hook probe scripts found there — unverified; probe evidence lives in `.agents/research/research_hooks_*`).

## 9. Negative findings and contradictions with issue text

- #433 says `docs/src/content/docs/hooks.md` states Copilot covers three events. The three-event sentence is in `docs/src/content/docs/clients.md:249` and `catalog/skills/grim-authoring/references/hook-spec.md:437`; `hooks.md` has no such sentence (grep). Code: the Copilot `Stop` row exists (`projection.rs:337-352`).
- #429 says grim "reads a small fixed set" (`event`, `timeout`) from `[hooks.<client>]` tables. In code only `event` presence is inspected (`src/oci/hook.rs:795-800` for validation, `src/command/hook/list.rs:327-346` for display); no code reads a `<client>.timeout` value for registration (R and `vendor_*` use `entry.timeout`, `src/install/vendor.rs:1010`). HS:326-331 shows `[hooks.claude] timeout = 10` in the example (grep `vendor.get`/`.vendor` finds no reader: unverified for a reader through `serde_json` indexing, not searched by that pattern).
- #429 also says `timeout` merges "longest wins": that is `one_per_matcher` (R:1382-1403) and `invocation_budget` (PL:351-375) using the entry's own timeout, not an override value.
- #421 text: "`grim build` validates it" — validation checks only that a `<vendor>.event` key exists (`declares_native_event`, `src/oci/hook.rs:795-800`; value not inspected). So a misspelled native event name passes build and is never dispatched (R:2481).
- #423: the issue's example `mcp__github__.*` is a regex. Grim's dialect is glob (`glob.rs:14-60`: `*` any run, `?` one character, `.` literal), so `mcp__github__.*` would not match `mcp__github__create_issue` in the launcher; the glob spelling `mcp__github__*` is already accepted by `grim build` (charset includes `*`) and already matched by the launcher, and declines only at client registration (`MatcherNotLossless`, V:984-993). Whether the new "pattern form" is the glob (translation problem) or a regex (new dialect, launcher needs its own engine without a regex crate) is open in the issue text.
- #425 says `assemble` "already merges both members across hooks (first message, any stop)": true (PL:809-815) but both filter out the observer tier, which #422 also changes. The issue does not mention the coupling beyond #422's bullet 3.
- #418 says the Codex row "names two verdict fields but one reason field" — confirmed (`projection.rs:219-242`). The same table doc claims `reason` is `None` exactly when `verdict` is empty (`projection.rs:~118-124`); a second reason path changes that doc and an invariant test (PJ:833 area).
- #419: "reads `[hooks.state."<CODEX_HOME>/hooks.json:pre_tool_use:0:0"]`". The key uses the snake_case event label (`hook_event_key_label`), not the PascalCase name in `hooks.json` (`research_hooks_codex_surface.md:74-114`); the group index is positional per event array, which grim controls because it owns the file (`vendor_codex.rs:296-335`, one group per registration).
- #432 says the Qoder `Stop` row "has no verdict field", confirmed (`projection.rs:398-410`). The comment above the Qoder rows records they were read from 1.1.64 and that the mutator is declined "whatever the schema says" (`projection.rs:348-360`); #169 (Qoder input rewrite) is outside this set.
- #427: the refusal is `MutatorOnShellCommandTool` at `src/install/vendor.rs:977-983`. The issue's "Update the decision record that introduced the refusal" points at ADR Decision K (`.agents/adr/adr_hooks_support.md:927`), which is also tied to C-011 and a test pin; HS:440-445 and `catalog/hooks/README.md:22-25` restate it.
- Discussion file `.agents/discussions/hook-parity-loop.md:41-43` says the ownership branch "is not an ancestor of `origin/main`"; true but its content is on `origin/main` (section 7).
- Discussion file line "no capability limit is justified by distrust of a consented publisher" is the owner's direction; ADR K (`:927`) and ADR risk row 3 (:1640) justify the shell-command refusal as a tool-shape control (CVE-2023-22809 shape), not as publisher distrust. Noted for the #427 decision; no ruling made here.
- Dead ends: no Python test asserts a Codex deny JSON shape; no envelope JSON Schema file exists; no existing code reads any Codex `config.toml` hook state; `hooks.md` has no override or native-event section.

## 10. Leads (follow-up research lanes)

- competitive/vendor: current Codex, Copilot, Qoder hook docs and `hooks.state` key format (#419, #420, #432, #433); the claims in the issues are "read from documentation, not confirmed by live runs".
- repo archaeology: `.agents/research/research_hooks_*` and `.agents/plans/plan_hooks_*` for why observer context was dropped (ADR:1311) and why `SHELL_COMMAND_TOOLS` and `HOOK_CELL_PROBE_MATCHERS` look as they do (#422, #427).
- community threads: `openai/codex#21615` (self-written trust records, `research_hooks_trampoline.md:634`), `github/copilot-cli#2013` (`modifiedArgs` vs `updatedInput`, `projection.rs:300`), `anthropics/claude-code#88113` (dropped unknown members) for #419, #433, #429.
- SOTA: how other hook-multiplexing tools model per-vendor passthrough and result rewriting (#428, #429, #430, #431).
- adjacent fields: matcher dialect design across clients (glob versus regex translation) for #423.

## Key Findings

1. `fix/hook-registration-ownership` is landed under new SHAs; no hook file differs between it and `origin/main` (section 7).
2. `ProjectionRow` (`crates/grimoire-hook-core/src/projection.rs`) is the highest-coupling edit surface; each new column touches all 16 rows (section 2).
3. #418 and #420 edit the same Codex `PreToolUse` row; #422 and #425 edit the same `assemble` lines; #423 and #427 share `MatcherForm`/predicate code; #429 and #431 share `HookRegistration` and four writers (section 3).
4. Six issues need a recorded decision change; four say so themselves (section 4).
5. Live proof is possible on this host for Claude, Codex and Qoder (login unverified); Copilot and the six #434 clients are not installed (section 6).
6. Several issue statements differ from the code (section 9).

## Sources

| Source | Type | Date | Relevance |
|--------|------|------|-----------|
| `gh issue view 417..434 --repo grimoire-rs/grimoire` | GitHub issues | read 2026-12-02 | Issue scope and acceptance criteria |
| `crates/grimoire-hook-core/src/` | Repo code | tree 0d23f02f | Projection, projector, pipeline, envelope, response |
| `src/install/vendor.rs`, `vendor_{claude,codex,copilot,qoder}.rs`, `hook_registrar.rs` | Repo code | tree 0d23f02f | Registration, matcher, scope gating |
| `docs/src/content/docs/hooks.md`, `stability.md`, `clients.md`, `json-interface.md` | Repo docs | tree 0d23f02f | Stated behaviour and stability tiers |
| `.agents/adr/adr_hooks_support.md`, `adr_hook_native_dispatcher.md` | ADRs | 2026-08..10 | Decisions D1-D4, A1, A8, I, K, C-002, C-004 |
| `.agents/research/research_hooks_codex_surface.md`, `research_hooks_trampoline.md` | Research | 2026-08 | Codex trust key and hash |
| `.agents/upstream-watchlist.md` rows 229-265 | Watchlist | 2026-08..09 | Verified vendor facts and dates |
