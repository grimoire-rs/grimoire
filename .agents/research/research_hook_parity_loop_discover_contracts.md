# Research: Hook parity loop, shared contract surfaces

Date: 2026-12-02
Scope: read-only discover pass at origin/main 0d23f02f (worktree HEAD 803048a9 adds only `.agents/` files).
Purpose: document the exact current shape of the nine contract surfaces the 17 hook-parity issues
(grimoire-rs/grimoire #418 to #434) share, so one contract wave can land the shared lines and the later
pipelines never edit the same lines. Per-issue mapping lives in `research_hook_parity_loop_recon.md`
and is not redone here. Owner decisions in `.agents/discussions/hook-parity-loop.md` are binding.

Conventions: `P` = `crates/grimoire-hook-core/src`, `S` = `src`. Line numbers are as observed at this commit.
"Unverified" marks claims I did not confirm by reading the code in this pass.

Released-launcher baseline: tag `v0.17.0` is an ancestor of HEAD, and `git diff --stat v0.17.0 HEAD -- crates/`
printed no `crates/` lines (only `S/install/hook_registrar.rs`, `S/install/vendor.rs`, `S/oci/hook.rs` differ).
So the CURRENT released launcher and hook-core equal the `crates/` tree in this worktree. Everything
said below about `table.rs`, `argv.rs` and `crates/grim-hook` is therefore also the old-reader behaviour.

---

## 1. `ProjectionRow` and `RESPONSE_PROJECTION`

Definition: `P/projection.rs:91-135`, `#[derive(Debug, Clone, Copy, PartialEq, Eq)]`. Doc at :88-90 says
"Columns are append-only and their positions are frozen".

Nine fields, all `Copy` and `'static`:

```
client: &'static str
event: CanonicalEvent
verdict: &'static [&'static str]
reason: Option<&'static str>
context: Option<&'static str>
mutation: Option<&'static str>
forbidden: &'static [&'static str]
verdict_tokens: &'static [VerdictTokens]
event_echo: Option<&'static str>
```

Table: `pub const RESPONSE_PROJECTION: &[ProjectionRow]` `P/projection.rs:154-408`, 16 literals
(4 clients x 4 events): claude Pre :155, Post :173, SessionStart :188, Stop :199; codex :218, :242, :259, :270;
copilot :288, :310, :322, :336; qoder :360, :375, :386, :397 (qoder verdict `&[]`). Every literal lists all
nine fields. No `..base` struct update is used today. Codex Pre carries two verdict targets and one `reason: Some("reason")` (:218-241).

Lookup: `pub fn projection_for(client: &str, event: CanonicalEvent) -> Option<&'static ProjectionRow>`
`P/projection.rs:416`, a linear find. `VerdictTokens` :30-43, `EVENT_ECHO_FIELD` :55.

Re-exports: `S/oci/hook.rs:65` (`pub use grimoire_hook_core::{EVENT_ECHO_FIELD, RESPONSE_PROJECTION, VerdictTokens}`).

Readers of the row (the "queries not copies" set, C-004 and C-021):
- `P/projector.rs:171-175` (`permitted_fields`: reason, context, mutation, event_echo), :185 (`forbidden_fields`), :230, :258 (verdict + verdict_tokens), :294 (reason), :341 (mutation), :349 (context), :371 (event_echo).
- `P/event.rs:57` (`admits_verdict`: any row with this event and non-empty verdict), :73 (`admits_mutation`: any row with mutation).
- `S/install/vendor.rs:906-916` (`hook_tier_support`: verdict non-empty for gatekeeper, mutation for mutator, `context.is_none()` gives Degraded).
- `S/command/hook/projector.rs` (display of the same query; ~:43-49).
- `P/argv/contract_tests.rs:195` (collects `row.client` into the client set).
- Unverified: whether `S/command/hook/list.rs` reads rows.

Pinning tests:
- `S/oci/hook.rs:1721-1737` `projection_table_has_one_row_per_client_and_event` asserts `RESPONSE_PROJECTION.len() == 16`. Adding a row (for example native-event rows under #421) breaks this assertion in one place.
- `S/oci/hook.rs:1757-1770` `verdict_tokens_align_with_their_targets` (verdict.len() == verdict_tokens.len()).
- `S/oci/hook.rs:1787-1792` `only_claude_codex_and_qoder_rows_echo_the_firing_event` (reads `event_echo`).
- `S/oci/hook.rs:1801-1882` `c122_qoder_rows_...` and the per-field assertions at :1876-1882 (`row.verdict`, `reason`, `context`, `mutation`, `forbidden`, `verdict_tokens`, `event_echo`); :1891 asserts one `context` literal.
- `P/projector.rs:629-647`, :839-847: `every_shipped_pair_permits_its_own_verdict_and_reason` (verdict non-empty iff reason is `Some`; this couples #418's "reason as a slice" change), :853ff `permitted_and_forbidden_never_overlap`.
- `S/command/hook/projector.rs` test `hook_tier_support_is_a_query_over_the_projection_table_c021` re-derives the expected `KindSupport` from the row for every client x event x tier.
- No struct-literal `ProjectionRow {` exists outside `projection.rs` (grep).

Default-column answer: YES. The table is a `const` slice of `const`-evaluable literals, so a
`const BASE: ProjectionRow = ProjectionRow { client: "", event: CanonicalEvent::PreToolUse, verdict: &[], reason: None, context: None, mutation: None, forbidden: &[], verdict_tokens: &[], event_echo: None, /* new columns default here */ }`
and `ProjectionRow { client: "claude", event: ..., ..BASE }` is valid Rust in a const initializer
(struct update from a const value; all fields are `Copy`). It is not used today. Converting the 16 rows once, in the
contract wave, lets each later issue add a column by editing only `BASE` plus the rows that differ; rows that keep the default are not touched.
Cost: that one wave rewrites every row (a mechanical diff across :155-408). Without it, every added column edits all 16 literals.
Note two issues change the type of an existing column (#418 reason becomes a slice per the recon), which `..BASE` does not absorb.

Additivity: `ProjectionRow` is compiled in; nothing is parsed from disk. Old launcher and old grim never see it.

---

## 2. `CanonicalResponse`

`P/response.rs:75-99`, `#[serde(try_from = "StrictValue")]`. Members: `decision: Decision`, `reason`, `context`,
`user_message`, `stop: bool`, `updated_input: Option<serde_json::Value>`. `Decision` :20.

Parse: `StrictValue` (`P/table.rs:286-352`) refuses duplicate keys; hand-written
`TryFrom<serde_json::Value>` `P/response.rs:125-164`:
- a known member of the wrong type gives `BadMember`;
- UNKNOWN members are IGNORED (no `deny_unknown_fields`);
- `null` reads as absent.

`no_opinion()` :173 equals `Default`. Tests at :190, :201 (unverified content).

Consumers: `P/pipeline.rs:655` `serde_json::from_slice::<CanonicalResponse>(&stdout)`; an error gives a `warn`
diagnostic, `AuditOutcome::ResponseRejected`, `no_opinion` with `WithheldCause::PayloadFailed` (:656-668).
Exit 0 with empty or whitespace stdout is `no_opinion`, not a rejection (:652).
Tier enforcement right after parse (:693-709): a non-mutator's `updated_input` is `take()`n and warned; a non-gatekeeper's
non-`None` decision is warned and later filtered.

Additivity: a payload emitting a new member is accepted by an old grim; the member is dropped silently (so a payload that
sets, say, a vendor-field member under #430 against an old grim loses it with no diagnostic). A new member needs a
field on the struct plus an arm in `TryFrom` at :125-164 (one edit site). `CanonicalResponse` has no `#[non_exhaustive]`;
struct literals exist in tests and in `assemble` (`pipeline.rs:775-818`) and `projector.rs:590-606` test helper
`response_the_row_can_express`, so adding a field breaks every full struct literal unless they use `..Default::default()` (unverified how many).

---

## 3. `assemble` and `compose`

`compose(plan: &TierPlan<'_>, invocation: &Invocation<'_>, raw: &[u8], diagnostics: &mut Vec<Diagnostic>) -> Composition` `P/pipeline.rs:250-333`.
Supporting: `TierPlan` :83, `Invocation` :169, `order` :199, `aggregate` :227 (gatekeepers only), `withheld_cause` :341,
`invocation_budget` :359, `invoke` :503-717 (per-hook envelope build :559, run, parse, tier enforcement, audit).

Phases (Decision O): mutators run serially and each sees the previous rewrite; gatekeepers and observers then run on the
final input. `aggregate` folds only gatekeeper verdicts.

Merge site: `fn assemble(outcomes: &[HookOutcome], input: Option<&[u8]>, rewrote: &[String]) -> CanonicalResponse`
`P/pipeline.rs:775-818`. The single place that builds the composed response. Tier filters:
- :798-803 context: contributed by the tiers allowed to add context (observers are excluded today, which #422 changes);
- :809-812 `user_message` and :813-815 `stop` have the same exclusion.
So #422 and #425 edit the same three blocks (matches the recon).

Tests (recon-cited, unverified by me): `pipeline.rs:1741`, `:2217`. `DispatchEntry {` literals: `pipeline.rs` x4, `table.rs` x2,
`table/select_contract.rs` x2, `S/install/hook_dispatch.rs` x4, `S/install/hook_registrar.rs` x5. A new `DispatchEntry` field is
a compile break at all 17 literals unless the struct gains a constructor or `Default` (unverified whether it has one).

---

## 4. `project`, `write_at`, `permitted_fields`, forbidden post-condition, `audit::sanitize`

`P/projector.rs`: `permitted_fields` :169, `forbidden_fields` :184 (both queries over `projection_for`).
`pub fn project(client: &str, event: CanonicalEvent, native_event: &str, response: &CanonicalResponse, diagnostics: &mut Vec<Diagnostic>) -> Result<serde_json::Value, ProjectionError>` :202-394.

Order inside `project` (by column, each is one `if let`/`match` block):
1. verdict targets with `verdict_tokens` (:230, :258), reason (:294);
2. `audit::sanitize` on reason at :307, and on context at :353; `updated_input` is NOT sanitized (:340-345);
3. mutation (:341), context (:349), event echo (:371-ish, writes `native_event` to `row.event_echo`);
4. `user_message` and `stop` have no column, so a `warn` is always emitted when set (:360-368);
5. forbidden post-condition :384-392: the output is scanned and any `row.forbidden` path present is a `ProjectionError`.

`write_at` :405 and `read_at` :428 are the path writers. `ProjectionError::NoSurface` when `projection_for` is `None`.
Caller: `P/run.rs:275-298`: `project` is called after `compose`; a projection error means no verdict emitted (:291).
Because `projection_for` returns `None` for a non-canonical event, a native-event answer (#421) has no surface today: it needs a row mechanism keyed
on a native name, or a rewrite of the first lines of `project`.

Tests: `projector.rs:472-873` (verdict reaches every target `:a_verdict_reaches_every_target_its_row_names_c004`, :549-606 reason/context/updated_input, :629-647,
:676-714 fixture assumptions about empty verdict, absent mutation, absent context, :762-775 event echo, :817 mutation only on Pre).
Unverified: `audit::sanitize` implementation.

Edit-site coupling: a new column (#425 user_message/stop, #428 tool-result rewrite, #430 vendor fields) adds one block in `project` and one line in `permitted_fields`
(:171-175). #418's `reason` becomes a slice: edits :294 and :172.

---

## 5. Dispatch table, selection, and the OLD launcher

Rows: `DispatchEntry` `P/table.rs:109-193`, fields `artifact, id, client, event: CanonicalEvent, tier, matcher, handler, timeout, payload, payload_dir, resolved_digest, policy`.
`DISPATCH_SCHEMA = 1` :22, `MAX_TABLE_BYTES` :30, `RootToken` :52-96.

Row reader: `TryFrom<serde_json::Value>` :212-279.
- Unknown members are IGNORED.
- `event` is read as a string through `canonical_event(..).ok_or(BadField("event"))`. `pub fn canonical_event(spelling: &str) -> Option<CanonicalEvent>` `P/event.rs:154-156`; `CanonicalEvent` `P/event.rs:20-30`, `ALL` :34.
- `accept_row` :380-395; `parse_table` :525-569 SKIPS an unreadable row with a debug diagnostic (only a Recheck fault gives `DispatchDegrade::RowRejected`).

Selection: `select(bytes: &[u8], inv: &crate::argv::Invocation) -> Result<Selection, TableError>` `P/table.rs:690-765`:
- a non-canonical invocation event returns an EMPTY selection at :737 (exit 0, nothing spawned);
- no projection row for (client, event) returns an empty selection at :747;
- candidate rows are probed by string compare of client and canonical event at :755-756 (the addressed-versus-unaddressed rule: a row not addressed to this invocation is skipped unread);
- an ADDRESSED unreadable row gives `TableError::Row` and the launcher exits 65 (fail closed).

Argv: `P/argv.rs` `Invocation` :27, `ArgvError` :40 (non_exhaustive), `render` :73, `parse` :84, grammar :93-102. `<client> <event> <root>`, exactly three operands, no flags.
Registration side: `S/install/hook_command.rs:239` `dispatcher_call` uses `argv::parse`, so a registration whose event is not a canonical spelling cannot be built by this path without a grammar change.

What the CURRENT released launcher does (code plus tests):
- Invocation `grim-hook claude PermissionRequest <root>`: argv parses (the event operand is any non-empty token), `select` returns an empty selection (:737). Exit 0, stdout empty, no payload spawned. Pinned by `P/table/select_contract.rs:77-82` `an_event_with_no_canonical_event_selects_nothing`, `crates/grim-hook/tests/launcher.rs:278-296` (the nothing-selected test lists `claude PermissionRequest`) and `test/tests/test_hook_launcher.py:277-300` (parametrized `("claude", "PermissionRequest", token)` at :292).
- A table row whose `event` is a native string such as `"PermissionRequest"`: never addressed (the invocation event is not canonical, so `select` returns before row probing). The row is also unreadable to `parse_table` (`BadField("event")`) and is skipped with a debug diagnostic, not degraded. No exit 65. Pinned by the skip-unaddressed tests `test/tests/test_hooks_fixes_table_forward_compat.py:121` and `P/table/select_contract.rs`; the selected-unreadable 65 case at `launcher.rs:298-310` and `test_hooks_fixes_table_forward_compat.py:164` applies only to a row that IS addressed.
  Consequence: a native-event row sitting in `dispatch.json` is inert and harmless for an old launcher (safe), BUT a hook registered at a native event with an old launcher silently never fires (exit 0, no verdict). That is a silent no-op, not a failure; for a gatekeeper it is a missed guard. This is the one behaviour an additive wave cannot repair for an old launcher on disk: it needs the new `grim` to rewrite the launcher (the launcher is embedded and `ensure` rewrites it when the bytes differ; unverified end to end here).
- An addressed canonical-event row carrying a NEW optional field: accepted, field ignored (unknown members ignored at :212-279). Pinned by `test_hooks_fixes_table_forward_compat.py:208, :234, :252` (unverified exact scenarios).
- A newer `schema` than 1: whole-table error, exit 65 (`test_hooks_fixes_table_forward_compat.py:193`, `select_contract.rs:116`). So the schema number must stay 1.
- A new handler shape or unknown `tier` value on an addressed row: parse fails, exit 65 (fail closed). A new `tier` enum value or new `HookHandler` variant is therefore NOT additive for rows an old launcher addresses.
- Frozen contracts: `stability.md:544-565` (argv, exit codes 0/1/64/65/74/79 never 2, table read rule, registration shape); `P/../tests/frozen_interface.rs:52`.

Launcher deps are serde plus serde_json only (`product-tech-strategy.md`), size budget 512 KiB, 640 KiB musl (`task rust:hook:size`).

---

## 6. `HookEntry`, `HookHandler`, `vendor`, `HookRegistration`, the four writers

`S/oci/hook.rs`:
- `HookEntry` :329-386: `#[serde(flatten)] handler: HookHandler` (:348) and `#[serde(flatten)] vendor: BTreeMap<String, serde_json::Value>` (:384-385). NO `deny_unknown_fields` on the entry (it is the reserved-key design); `HookManifest` :397 is `deny_unknown_fields`. Golden: `src/command/testdata/hook.schema.json:28-` shows `required: ["id","tier"]`, `event` optional `anyOf [CanonicalEvent, null]`, `oneOf` argv or command, and `unevaluatedProperties: true`.
- `HookHandler { Argv(Vec<String>), Command(String) }` in `P/manifest.rs`; `first_token()`.
- Validation :700-782: `vendor.contains_key("argv")` or `"command"` rejected (:722); each vendor key must parse as a `ClientTarget` and be an object (:729-733); native-event rule :738-755; `declares_native_event` :795-800 (`self.vendor` at :796).
- `HookRegistration` :1004-1016: `event: String, matcher: Option<String>, command: HookCommand, shell: Option<HookShell>, timeout: Option<u64>`. `HookError` :1029. 11 struct-literal sites in `src` (grep `HookRegistration {`).

Is `vendor` preserved end to end? In the manifest, yes: it round-trips through serde flatten. Into the dispatch row, NO: `S/install/hook_registrar.rs:2389-2519` `desired_entries` builds `DesiredHook { manifest, event, entry }` and skips a native-only entry (:2481-2490); the `DispatchEntry` it writes has no vendor field. Into the vendor registration, NO: `HookRegistration` has no vendor member, and `Vendor::hook_registration` (see 7) takes the entry but `hook_registration_command_ignores_every_entry_field` (`vendor.rs:2752`) asserts the COMMAND ignores every entry field. Readers of `HookEntry.vendor` in `src` (grep): `oci/hook.rs:722, 729, 796, 1545-1547, 1582, 2391` (validation and tests only) and `command/hook/list.rs:320-345` (`events_of`, display of `<vendor>.<native>` for `<vendor>.event`). No code applies a vendor `timeout` override to the registration or table in the lines I read; the test at `oci/hook.rs:2391` (`entry.vendor["claude"] == {"timeout": 90}`) only checks parsing. Unverified: whether some other path (for example `hook_registrar.rs` timeout resolution) reads `vendor` through a differently named accessor. #429 (vendor-specific registration fields) and #421 (native events) are the readers to add.

Four registration writers (per-vendor splice or file document):
- Claude: `vendor_claude.rs:326` surface, :330 config path, :338 command form, `hook_spliced_handler` :366-396 (writes `type`, `command`, optional `args`, `shell: powershell`, `timeout` :383-385, then the ownership marker `HOOK_MARKER_KEY`).
- Codex: `vendor_codex.rs:265` surface, :269 path, :274 command form, `hook_file_document` :303 (timeout key `timeout` seconds :314).
- Copilot: `vendor_copilot.rs:293` surface, :297 path, :304 form, `hook_file_document` :330 (key `timeoutSec` :351).
- Qoder: `vendor_qoder.rs:201` surface, :205 path, `hook_spliced_handler` :217 (timeout in milliseconds, :192).
Any new registration field (#429, #431) edits all four writers.

`one_per_matcher` `S/install/hook_registrar.rs:1382` and `same_element` :1403, `owned_element` :2044: element identity is matched by the ownership marker plus command/matcher; a new registration field that changes the written element must be considered in `same_element` or an update will look like drift (unverified details).

Golden tests: `vendor.rs:2629` `hook_registration_goldens` (byte-for-byte registrations for claude/qoder/codex/copilot x unix/windows x bare/quoted path; Codex hashes the raw command text for its trust record, so the bytes must not change), :2752 `hook_registration_command_ignores_every_entry_field`, :2784 `hook_registration_declines_every_client_without_a_hook_surface`, helpers `observer_entry` :2585, `registered` ~:2600, `ROOT` :2599, `shell()`; per-writer tests `vendor_claude.rs:782-806, 1020-1029`, `vendor_codex.rs:1304`, `vendor_copilot.rs:1337`, `vendor_qoder.rs:378`.
Commands are built by `dispatcher_call` from `(launcher, client, event, root)` only, which is why the goldens are stable: any new field must not enter the command (C-018b).

---

## 7. `hook_registration` and its neighbours

`S/install/vendor.rs`:
- `HookDecline` :166-232; `MatcherForm` :251; `classify_matcher` :302; `SHELL_COMMAND_TOOLS` :385-394; `shell_command_tools` :398; `matcher_may_select_shell_command_tool` :436.
- `hook_surface` :796; `hook_event_name` :842; `hook_tier_support` :888 (context-less row gives Degraded at :916); `hook_command_form` :925.
- `hook_registration` :956-1027. Check order:
  1. surface (`hook_surface`) :956;
  2. event name (`hook_event_name`, canonical to native) ;
  3. projection row (`projection_for`) ;
  4. tier support (`hook_tier_support`) ;
  5. Decision K: mutator on a shell-command tool is `MutatorOnShellCommandTool` :997-1001;
  6. matcher classification (`classify_matcher`) :1005-1010;
  7. render the command (`dispatcher_call`/launcher quoting) :1011-1019;
  8. build `HookRegistration` :1020-1026.
- Callers of `hook_registration(`: 9 sites: `client_target.rs` x1 (the hook-cell probe, `hook_cell_probe_arms` :809-828, probes both scopes, any-arms), `hook_registrar.rs` x5, `vendor.rs` x3 (tests).
- `SCOPE_GAPS` `vendor.rs:1674-1690`: `("codex", Hook, Project)`, `("copilot", Hook, Project)`, `("qoder", Hook, Project)` plus junie rule global and openclaw skill project. Pinning test `kind_surface_is_true_everywhere_except_the_declared_scope_gaps` :1694-1730 loops every client, kind and scope against `kind_surface`.
- Probe fixtures: `client_target.rs:637` `HOOK_CELL_PROBE_LAUNCHER`, :664 `HOOK_CELL_PROBE_MATCHERS = [Some("Read"), None]`, :809 `hook_cell_probe_arms`, :838 `hook_cell_probe_entry` (filler entry; order reads tier and matcher only). The probe feeds the clients.md hook matrix parity test (`client_target.rs:1076`).
- Other tests: `classify_matcher_admits_exactly_the_three_translatable_forms` :2511, `decision_k_predicate_follows_the_documented_rule_table` :2546, `every_mutator_capable_client_names_its_shell_command_tools` :1444.

Which lines each issue would change (derived from the owner decisions and the recon; #423 and #429 shapes are not decided in the discussion, so those two are the recon's reading):
- #421 (open passthrough for `<vendor>.event`): `hook_event_name` :842 (accept an unmapped native name), the projection-row step (:~977, must not require a canonical row), `hook_tier_support` :888 (a native row has no projection column), `desired_entries` native-only skip `hook_registrar.rs:2481-2490`, `oci/hook.rs:738-755` rule, `dispatcher_call` / `argv::parse` grammar, `table.rs:212-279` (event type), `select` :737-756, `projector.rs` `project` entry (NoSurface), `projection.rs` (or a native row mechanism), `hook.schema.json` (event description).
- #423 (pattern matchers): `classify_matcher` :302 and `MatcherForm` :251 (new forms), :1005-1010, `oci/hook.rs:876` `validate_matcher`, `matcher_admits` `run.rs:327`, `crates ... manifest::matcher_char_allowed`; `classify_matcher_admits_exactly_the_three_translatable_forms` :2511 changes.
- #427 (lift mutator refusal on shell tools): delete or relax the Decision K step :997-1001, `HookDecline::MutatorOnShellCommandTool` :166-232 (variant is part of status/hook list tokens: `artifact_status.rs` causes, additive removal only per Principle 9, so keep the variant and stop returning it), `SHELL_COMMAND_TOOLS` :385-394 and `matcher_may_select_shell_command_tool` :436 (may become dead), tests :1444 and :2546, `oci/hook.rs:122` doc on `HookTier::Mutator` ("Declined per client for tools whose input is a shell-command string"; this text is in the published `hook.schema.json` golden, so the schema golden byte changes).
- #429 (vendor-specific registration fields): `HookRegistration` `oci/hook.rs:1004-1016` (new optional fields), all 11 literals, the four writers, `same_element`, `hook_registration` step 8 :1020-1026, the goldens (must stay byte-identical for entries without overrides), `oci/hook.rs:700-782` vendor validation.
- #431 (native handler passthrough): `HookHandler` (`manifest.rs`) and `HookEntry` flatten (:348; adding a variant changes the `oneOf` in `hook.schema.json`), `HookRegistration.command` shape (`HookCommand` enum), `desired_entries`, the writers, the dispatch handler type (`DispatchEntry.handler`; an old launcher gives exit 65 on an addressed row with an unknown handler shape, section 5, so a passthrough handler must not reach the dispatch table), `vendor.rs:925` `hook_command_form`.

---

## 8. Envelope

`P/envelope.rs`: `EnvelopeMeta` :111-156; `build` :212-258, fixed member order `schema, event, native_event, client, scope, hook, tier, cwd, session_id, correlation_id, tool, raw`; `tool_from_raw` :335 (reads `tool_name`/`tool_input` via constants at :443); `ClientPayload` :345; `read_client_payload` :366-393; `ENV_ALLOWLIST` :84.
Constructors: `EnvelopeMeta {` literals at `envelope.rs:556` (test) and `pipeline.rs:559` (the one production site).
Additivity: the envelope is grim-to-payload JSON; a payload that ignores unknown members is unaffected by a new member, so #426 (common payload fields) is an append at the end of the fixed order. A payload using a strict parser is not under grim's control.
Schema golden: `hook.schema.json` (`src/command/testdata/hook.schema.json`) pinned byte-for-byte by `S/command/schema.rs:559-562` `hook_schema_stdout_is_byte_identical_to_the_golden` (`format!("{}\n", generate(SchemaKind::Hook))` vs `include_str!`). It covers `HookManifest`, `HookEntry` (all optional field descriptions), `HookTier` (descriptions at golden :138 and following), `CanonicalEvent`, `HookPayloadMode`. Any new optional `HookEntry` field, new enum value, or doc-comment edit on these types changes the golden: one shared file, so the contract wave should land every schema-visible field and doc change in one commit and regenerate the golden once.
Not covered by the golden: the envelope and the dispatch table (no schema file for them; unverified).

---

## 9. Reusable helpers, fixtures, builders

Rust:
- `P/table/select_contract.rs`: `inv` :14, `entry` :18, `row` :35 (JSON row builder), `table` :39, `one_root` :43, `select_ids` :47; 33 tests in the file. Best place to add selection-contract tests for new row fields.
- `crates/grim-hook/tests/launcher.rs`: `Fixture` :41-98 (real launcher plus table plus payload scripts), tests :278-310.
- `P/projector.rs:590-606` `response_the_row_can_express(client, event)` builds a maximal response from a row; new columns extend it.
- `S/install/vendor.rs`: `observer_entry` :2585, `registered` helper, `token`, `shell` (tests); `client_target.rs:838` `hook_cell_probe_entry`.
- `S/install/hook_dispatch.rs`: `converge_root` :686 (read-modify-write of `dispatch.json` under the advisory lock, splices into the STORED JSON so a newer grim's rows are preserved, refuses over `MAX_TABLE_BYTES`; a new `DispatchEntry` field serializes through `DispatchRoot`); test at :1414.
Python (`test/`):
- `test/src/stdio_drivers.py`: `entry(...)` :37 (single construction point for a `DispatchEntry` dict, with `event`, `tier`, `matcher`, `timeout`, `digest`, `client`), `write_table(grim_home, entries, schema=1, root=ROOT)` :72, `payload(tmp_path, name, response)` :86 (recording script; marker file proves the spawn).
- `test/src/hook_launcher.py`: `publish_hook` :44, `install_launcher` :54, `run_launcher(launcher, *operands, stdin, env, cwd, timeout)` :75 (passes malformed operands through unchecked).
- `test/tests/conftest.py:262` `launcher` fixture (real `$GRIM_HOME/hooks/grim-hook`).
- Tests to extend: `test_hook_launcher.py` (imports `entry`, `payload`, `write_table` at :14-16), `test_hooks_fixes_table_forward_compat.py` (helpers :60, :78, :90, :97, :116), `test_hooks_upgrade.py` (old shim and old grim upgrade fixtures: `OLD_SHIM` :43, `OLD_GRIM` :235), `test_hooks_qoder.py`, `test_hooks_copilot.py`, `test_hook_list.py`.
- Windows: Python launcher tests are skipped on `nt` (`test_hook_launcher.py:22`); the herdr host has no Windows (`herdr-host-has-no-windows`), so Windows proof needs a CI deep run.

---

## Summary for the contract wave (read first)

1. Rows are const: one `const BASE: ProjectionRow` plus `..BASE` rewrite of all 16 rows (`P/projection.rs:91-135, :154-408`) makes later column adds non-conflicting. Row count is pinned at 16 in one test (`S/oci/hook.rs:1737`).
2. Old launcher: a row with a native `event` string is skipped unread (`P/table.rs:212-279, :737, :747, :755-756`), an invocation `claude PermissionRequest <root>` exits 0 with nothing spawned (`select_contract.rs:77`, `launcher.rs:278-296`, `test_hook_launcher.py:292`). A hook on a native event is a SILENT NO-OP on an old launcher. New optional fields on a canonical row are ignored; a new `tier` or handler shape on an addressed row exits 65; `schema` must stay 1.
3. `assemble` (`P/pipeline.rs:775-818`) is the single merge site; #422 and #425 both edit the three filters at :798-815. `CanonicalResponse` ignores unknown members (`P/response.rs:125-164`), so a new member is a one-site add.
4. `hook_registration` (`S/install/vendor.rs:956-1027`) is a fixed 8-step order; #421, #423, #427, #429 and #431 all edit it, plus `HookRegistration` (`S/oci/hook.rs:1004`, 11 literals) and four writers. `vendor` overrides reach neither the dispatch row (`hook_registrar.rs:2481-2519`) nor the registration today.
5. `hook.schema.json` is a byte golden (`S/command/schema.rs:559`); every schema-visible field, enum value or doc edit shares it, so land them together.
