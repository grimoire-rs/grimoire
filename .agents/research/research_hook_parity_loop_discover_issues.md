# Issue acceptance criteria #417-#434

Date: 2026-12-02
Source: `gh issue view <N> --repo grimoire-rs/grimoire --json number,title,body,labels,comments,state` (grimoire-rs/grimoire)

Tags: [live] = needs a real client run. [file] = checkable from files or tests.
No issue in the range has a comment. All 18 issues are OPEN, label `area/cli`.

### #417 Track hook parity with native client hook systems (area/cli; OPEN)
- Problem: tracking issue. Hook packages cannot do on each client what a hand-written client hook can do. Grim covers four events and allow/deny/ask.
- Direction: one common layer every client understands, plus a passthrough for vendor-specific features.
- No Acceptance Criteria section and no batch-level criteria. Tracking structure only:
  - Defects: #418 (Codex runs a denied call), #419 (grim status keeps approved Codex hook at client-trust-pending).
  - Re-verify against current client versions: #420 (Codex), #433 (Copilot), #432 (Qoder, see also #169).
  - Common layer: #422 (observer context), #425 (user message and stop), #426 (common payload fields), #423 (pattern matchers), #427 (mutator on shell tools), #428 (tool result rewrite at PostToolUse).
  - Vendor-specific layer: #421 (vendor-native events), #430 (vendor response fields), #429 (vendor registration fields), #431 (non-command handler types).
  - Reach: #424 (project scope on Codex, Copilot, Qoder), #434 (renderers for more clients).
  - Related: #252 (move Claude and Qoder hooks to exec form), #247 (live-verify Copilot and Codex hooks on Windows).
- Acceptance criteria count: 0.

### #418 Codex runs a tool call that a hook denied (area/cli; OPEN)
- Problem: Codex 0.173.0 shows `hook: PreToolUse Failed` and runs the command after a grim gatekeeper denies it. Claude Code blocks.
- Scope:
  - Write the reason to both `reason` and `hookSpecificOutput.permissionDecisionReason` for Codex `PreToolUse`.
  - Let a projection row carry more than one reason path, as it already does for the verdict.
  - Not included: the other Codex rows (covered by the Codex re-verify issue).
- Current answer (quoted): `{"decision":"block","hookSpecificOutput":{"hookEventName":"PreToolUse","permissionDecision":"deny"},"reason":"<reason>"}`
- Codex error (quoted): `PreToolUse hook returned permissionDecision:deny without a non-empty permissionDecisionReason`
- Files named: `crates/grimoire-hook-core/src/projection.rs` (Codex `PreToolUse` row), `projector.rs`.
- Repro: `echo '{"hook_event_name":"PreToolUse","tool_name":"Bash","tool_input":{"command":"<a command the hook denies>"}}' | grim-hook codex PreToolUse <root>`
- Acceptance criteria (4):
  1. [file] A regression test fails before the fix: the Codex `PreToolUse` deny answer carries a non-empty `hookSpecificOutput.permissionDecisionReason`.
  2. [file] The top-level `reason` is still written.
  3. [live] A live run on the current Codex CLI shows that a denied command does not run.
  4. [file] The client translation table in `docs/src/content/docs/hooks.md` matches the new output.
- Docs: `docs/src/content/docs/hooks.md`.

### #419 grim status keeps an approved Codex hook at client-trust-pending (area/cli; OPEN)
- Problem: after the user approves a grim hook in Codex, `grim status` still shows `untrusted`, cause `client-trust-pending`.
- Scope:
  - Read Codex's hook trust record, read-only, and compare it with the registration grim wrote.
  - Report the hook as armed when the record matches, and keep `client-trust-pending` when it is absent or stale.
  - Not included: approving a hook on the user's behalf. Grim never writes the trust record.
- Context (user-reported, unverified): Codex stores `[hooks.state."<CODEX_HOME>/hooks.json:pre_tool_use:0:0"]` with a `trusted_hash` in `config.toml`.
- Files named: `src/command/status.rs` (`requires_client_approval`).
- Acceptance criteria (4):
  1. [file] With a matching trust record, `grim status` and `grim hook list` no longer report `client-trust-pending` for Codex.
  2. [file] With no record, or a record for another command hash, the state stays `untrusted`.
  3. [file] An unreadable or unknown record format keeps the current answer and logs one line.
  4. [file] The record format is written down in `.agents/upstream-watchlist.md` with the Codex version it was read from.
- Docs/records: `.agents/upstream-watchlist.md`.

### #420 Re-verify the Codex hook projection on the current Codex CLI (area/cli; OPEN)
- Problem: several grim Codex assumptions no longer match Codex docs; each can fail silently. None confirmed by a live run.
- Context points to probe:
  - `approve` and `ask` at `PreToolUse`: grim emits `decision: "approve"` for allow and `permissionDecision: "ask"` for ask. Codex docs say both unsupported (hook run fails, tool call continues).
  - `codex exec` and hook trust: user reports `codex exec` does not run an approved user-level hook unless `--dangerously-bypass-hook-trust` is passed; `/hooks` shows nothing to approve.
  - `[features] hooks = false`: grim does not read the flag and would report a disabled hook as armed.
  - Input rewrite on shell tools: docs describe `updatedInput` for Bash and `apply_patch`.
  - Stdin fields: `turn_id`, `permission_mode`, `model`, `transcript_path` documented; which reach a handler is unchecked.
- Scope:
  - Probe each point on the current Codex CLI and record the result.
  - Fix a mismatch here when the fix is one projection row; file a separate issue otherwise.
- Acceptance criteria (3):
  1. [live] Each point above has a recorded live result in `.agents/upstream-watchlist.md`, with the Codex version.
  2. [live] An allow and an ask verdict from a grim hook behave on Codex as `docs/src/content/docs/hooks.md` says.
  3. [file] `grim status` does not report a hook as armed when Codex has hooks disabled.
- Docs/records: `.agents/upstream-watchlist.md`, `docs/src/content/docs/hooks.md`.

### #421 Run hooks declared on a vendor-native event (area/cli; OPEN)
- Problem: hooks run only on `PreToolUse`, `PostToolUse`, `SessionStart`, `Stop`. Native events (`UserPromptSubmit`, `SessionEnd`, `PostToolUseFailure`, `PermissionRequest`, `SubagentStop`, `PreCompact`, `Notification`) cannot run a grim hook.
- Context: the `<vendor>.event` override is accepted; `grim build` only checks key presence; `src/install/hook_registrar.rs` skips it with `declares a native-only moment; not dispatchable in v1` because the dispatch table is keyed on `CanonicalEvent`. Docs and authoring skill describe the override as usable.
- Scope:
  - A dispatch key that can name a native event.
  - Registration of the launcher under the native event name, per client.
  - A rule for how a handler answer reaches the client at a native event (pairs with #430).
  - Tiers `observer` and `gatekeeper`.
  - Needs an ADR.
- Acceptance criteria (4):
  1. [live] A hook that declares `claude.event = "UserPromptSubmit"` runs on Claude Code and its answer reaches the client.
  2. [live] The same works for one native event each on Codex, Copilot and Qoder.
  3. [file] A client that has no such event declines the entry with a named reason, visible in `grim status`.
  4. [file] `docs/src/content/docs/hooks.md` and the `grim-authoring` hook spec list which native events are dispatchable.
- Docs: `docs/src/content/docs/hooks.md`, `grim-authoring` hook spec.

### #422 Let an observer hook add context (area/cli; OPEN)
- Problem: observer `context` is discarded, so session context injection is impossible on every client. `SessionStart` admits only the observer tier.
- Context: `assemble` in `crates/grimoire-hook-core/src/pipeline.rs` filters out all observer outcomes before joining `context`, `user_message`, `stop`. Projection rows for `SessionStart` already map `hookSpecificOutput.additionalContext` on Claude Code, Codex, Copilot, Qoder.
- Scope:
  - Keep an observer's `context` in the composed answer.
  - An observer still cannot give a verdict or rewrite input.
  - Decide in the same change whether an observer's `user_message` is kept too.
- Acceptance criteria (3):
  1. [live] A `SessionStart` observer that returns `context` has that text in the client answer on all four clients.
  2. [file] An observer that returns a `deny` is still ignored.
  3. [file] The tier table in `docs/src/content/docs/hooks.md` and the `grim-authoring` hook spec describe the new meaning of `observer`.
- Docs: `docs/src/content/docs/hooks.md`, `grim-authoring` hook spec.

### #423 Support pattern matchers so a hook can select MCP tools (area/cli; OPEN)
- Problem: a hook cannot select a group of tools by pattern (e.g. `mcp__github__*`); the author must list every tool name.
- Context: authored matcher is a glob. A glob builds and the launcher matches it, but `classify_matcher` in `src/install/vendor.rs` accepts only exact names or `A|B` alternation, declining anything else as `MatcherNotLossless`. All four clients take a regular expression natively; the launcher cannot link a regex crate, so the authored form stays a glob. Clients also match non-tool fields on non-tool events; grim matcher is tool-name only.
- Scope:
  - Translate the glob into each client's regex at registration.
  - The launcher applies the same pattern, so a weaker-dialect client still gets the right set.
  - Not included: matchers on non-tool events (track with native event dispatch).
- Acceptance criteria (3):
  1. [live] A hook with a pattern that selects every tool of one MCP server is armed on all four clients and runs only for those tools.
  2. [file] A pattern a client cannot express is declined with a named reason, not approximated.
  3. [file] `grim build` rejects an invalid pattern.

### #424 Arm hooks at project scope on Codex, Copilot and Qoder (area/cli; OPEN)
- Problem: hooks for Codex, Copilot, Qoder arm at global scope only, though each loads project hook files (`.codex/hooks.json`, `.github/hooks/*.json`, `.qoder/settings.json`).
- Context: grim writes an absolute launcher path, which would be wrong in a tracked file on any other clone. Claude Code has project scope via untracked `.claude/settings.local.json`.
  - Qoder also loads `.qoder/settings.local.json`.
  - Copilot did not expand `{{project_dir}}` in a hook command when last probed.
  - Codex loads project hooks from trusted project layers only.
- Scope:
  - A launcher reference valid on every clone, or an untracked per-client file.
  - One client at a time, starting where an untracked file exists.
  - Needs an ADR.
- Acceptance criteria (3):
  1. [live] A project-scope hook runs on at least one of the three clients after a plain `grim install`.
  2. [file] Nothing grim writes into a tracked file holds a machine-specific path.
  3. [file] Each client that stays global-only has its reason in `docs/src/content/docs/hooks.md`.
- Docs: `docs/src/content/docs/hooks.md`.

### #425 Carry a hook's user message and stop request to the client (area/cli; OPEN)
- Problem: `user_message` (`systemMessage` native) and `stop` (`continue: false` with `stopReason` native) are dropped with a warning; no projection column carries them.
- Context: `assemble` in `crates/grimoire-hook-core/src/pipeline.rs` already merges both (first message, any stop). Claude Code accepts `hookSpecificOutput.additionalContext` at `Stop`; grim's Claude `Stop` row has no context field.
- Scope:
  - Projection columns for user message and stop request, per client and event.
  - The Claude `Stop` context row.
  - A client or event with no such field keeps the current warning.
- Acceptance criteria (4):
  1. [live] A handler's `user_message` is shown to the user on each client that has a field for it.
  2. [live] A handler's `stop` ends the run on each client that has a field for it.
  3. [live] A `Stop` hook on Claude Code can return context.
  4. [file] The response member table in `docs/src/content/docs/hooks.md` no longer says that no client carries these members.
- Docs: `docs/src/content/docs/hooks.md`.

### #426 Expose common client payload fields in the hook envelope (area/cli; OPEN)
- Problem: a portable hook cannot read common call facts (tool result at `PostToolUse`, transcript path, permission mode, last assistant message at `Stop`, session start source) without parsing each client's payload.
- Context: canonical envelope `crates/grimoire-hook-core/src/envelope.rs` carries event, client, working dir, session id, tool name and input only.
- Scope:
  - Add optional canonical fields: tool result, tool call id, transcript path, permission mode, last assistant message, stop-hook-active flag, session start source.
  - Additive only: existing envelope fields keep names and meaning.
  - A field a client does not send is absent, never guessed.
- Acceptance criteria (3):
  1. [live] A `PostToolUse` hook reads the tool result from one field name on every client that sends it.
  2. [file] The envelope schema and `docs/src/content/docs/hooks.md` list each new field and which clients fill it.
  3. [file] A hook written against the current envelope still works unchanged.
- Docs: envelope schema, `docs/src/content/docs/hooks.md`.

### #427 Allow a mutator hook on shell-command tools (area/cli; OPEN)
- Problem: a `mutator` cannot rewrite a shell command (add flag, wrap in sandbox, redirect output).
- Context: `hook_registration` in `src/install/vendor.rs` declines a mutator whose matcher could select a shell-command tool (`MutatorOnShellCommandTool`); match-all is declined too. Claude Code, Codex, Copilot document an input rewrite for their shell tool. Copilot transcript shows the original command while the rewritten one runs.
- Scope:
  - Decide whether to lift the refusal for all clients, per client, or behind an explicit author opt-in.
  - Update the decision record that introduced the refusal.
- Acceptance criteria (3):
  1. [file] The decision is recorded.
  2. [live] If lifted: a mutator that rewrites a shell command runs on each client that supports it, verified live.
  3. [file] `docs/src/content/docs/hooks.md` states the rule and each client's behaviour.
- Docs: `docs/src/content/docs/hooks.md`; the decision record for the refusal.

### #428 Let a hook rewrite a tool result at PostToolUse (area/cli; OPEN)
- Problem: a hook cannot change the tool result the agent sees (redact secret, shorten output).
- Context: clients support it: `updatedToolOutput` and `updatedMCPToolOutput` (Claude Code and Qoder), `modifiedResult` (Copilot). The `mutator` tier is an input rewrite, valid at `PreToolUse` only (`crates/grimoire-hook-core/src/event.rs`). Handler response has `updated_input` and no result member. Several hooks can share an event, so an order rule is needed.
- Scope:
  - A response member for a rewritten result, and the tier that may return it.
  - A composition rule when more than one hook rewrites the result.
  - Projection rows per client; a client without the field declines the hook.
- Acceptance criteria (3):
  1. [live] A hook rewrites a tool result on at least Claude Code and Copilot, verified live.
  2. [file] Two rewriting hooks on one call compose in a documented order.
  3. [file] `grim build` rejects the member at an event that cannot carry it.
- Docs: `docs/src/content/docs/hooks.md`.

### #429 Pass vendor-specific registration fields through to the client (area/cli; OPEN)
- Problem: hook authors cannot use client registration options: `if` (condition), `async` (background), `env`, `cwd`, `statusMessage`, `onFailure`.
- Context: `[hooks.<client>]` override tables are read only for an `event` key; other keys ignored. Registration carries launcher command and timeout only. Several hooks share one entry, so a shared field needs a merge rule (as `timeout` already does: longest wins). A background hook cannot return a verdict.
- Scope:
  - Pass unknown `[hooks.<client>]` fields through to that client's registration.
  - A default merge rule for hooks sharing an entry, and a way to give a hook its own entry when fields conflict.
  - `grim build` rejects a combination that cannot work, such as a gatekeeper with a background run.
- Acceptance criteria (3):
  1. [file] A hook that sets a vendor field has that field in the written registration for that client only.
  2. [file] Two hooks with conflicting fields are both armed, each with its own value.
  3. [file] The override section of `docs/src/content/docs/hooks.md` and the `grim-authoring` hook spec describe the passthrough and the merge rule.
- Docs: `docs/src/content/docs/hooks.md`, `grim-authoring` hook spec.

### #430 Pass vendor-specific response fields through to the client (area/cli; OPEN)
- Problem: a handler returns only grim-defined members (`decision`, `reason`, `context`, `updated_input`). Clients accept more (session title, watch paths, desktop notification, classifier note, permission updates).
- Context: launcher builds the answer from `crates/grimoire-hook-core/src/projection.rs` and writes only mapped fields.
- Scope:
  - A per-client object in the handler response whose content merges into that client's answer as written.
  - Merge rule: later hooks win over earlier; grim's composed verdict fields win over a raw field with the same path.
  - The object for another client is ignored.
- Acceptance criteria (3):
  1. [file] A handler returns a Claude-only field; it appears in the answer to Claude Code and in no other client's answer.
  2. [file] A raw field cannot replace the composed verdict.
  3. [file] The handler response table in `docs/src/content/docs/hooks.md` describes the per-client object.
- Docs: `docs/src/content/docs/hooks.md`.

### #431 Support hook handler types other than a command (area/cli; OPEN)
- Problem: clients offer prompt, agent, http, MCP-tool handlers that need no script; a grim hook can only be a command.
- Context: launcher runs every matching handler and composes one answer; a native non-command handler runs in the client and cannot join that composition. Support: Claude Code and Qoder have `prompt`, `agent`, `http`; Codex has an MCP tool handler; Copilot has `http` and `prompt`.
- Scope:
  - Decide whether a non-command handler is registered beside the launcher as its own client entry.
  - Define what a tier means for a handler grim does not run.
  - Needs an ADR.
- Acceptance criteria (2):
  1. [file] The decision is recorded.
  2. [file] If accepted: a hook with a prompt handler is armed on one client and declined, with a named reason, on a client without that handler type.
- Docs: ADR (decision record).

### #432 Enable the Qoder Stop gatekeeper and live-verify a Qoder hook (area/cli; OPEN)
- Problem: a gatekeeper at `Stop` is declined on Qoder. No grim hook has been observed firing on Qoder; all Qoder rows rest on reading the schema.
- Context: Qoder `Stop` row in `crates/grimoire-hook-core/src/projection.rs` has no verdict field. Current Qoder docs describe a block at `Stop` (`decision: "block"` with `reason` in IDE; exit code 2 in CLI). Rows were read from an older Qoder CLI schema. Input rewrite on Qoder: #169.
- Scope:
  - Run one logged-in probe showing a grim hook firing on Qoder.
  - Re-read current schema and add the `Stop` verdict row if the probe confirms it.
- Acceptance criteria (3):
  1. [live] A recorded live run shows a grim `PreToolUse` gatekeeper blocking a call on Qoder.
  2. [live] A `Stop` gatekeeper is armed on Qoder, or the row stays empty with the probe result as the reason.
  3. [file] `.agents/upstream-watchlist.md` carries the Qoder version and date of the run.
- Docs/records: `.agents/upstream-watchlist.md`.

### #433 Re-verify Copilot hook event names and input rewrite on the current CLI (area/cli; OPEN)
- Problem: Copilot hook support rests on behaviour last checked on an old CLI; if it changed, hooks stop working silently.
- Context:
  - Grim registers PascalCase (`PreToolUse`, `PostToolUse`, `SessionStart`, `Stop`); Copilot docs describe camelCase (`preToolUse`, `agentStop`). PascalCase confirmed on CLI 1.0.80 to 1.0.88.
  - Grim writes input rewrite as `hookSpecificOutput.updatedInput`; docs name the field `modifiedArgs`.
  - Grim emits `additionalContext` at `preToolUse`, which docs do not list.
  - `docs/src/content/docs/clients.md` and the `grim-authoring` hook spec say Copilot covers three events; the projection table has a `Stop` row.
- Scope:
  - Probe each point on the current Copilot CLI.
  - Fix a mismatch here when it is one projection row; file a separate issue otherwise.
- Acceptance criteria (3):
  1. [live] A recorded live run on the current CLI shows a grim hook firing at each of the four events, or names the ones that do not.
  2. [live] An input rewrite from a grim mutator is applied.
  3. [file] The docs and the projection table agree on which events Copilot covers.
- Docs: `docs/src/content/docs/clients.md`, `grim-authoring` hook spec.

### #434 Add hook renderers for Droid, Cursor, Junie, Antigravity, Gemini CLI and Kiro (area/cli; OPEN)
- Problem: grim arms hooks on four clients; six others that grim supports for skills/rules/MCP now have hook systems, so hook packages reach fewer users.
- Context (per client, unverified): Droid: settings file, close to Claude Code, tool names differ. Cursor: `hooks.json`, project and user, camelCase events, docs not verified. Junie: CLI config file, user scope, four matching events, verdict and input rewrite. Antigravity: `hooks.json`, workspace and user, four matching events, no input rewrite documented. Gemini CLI: settings file, events `BeforeTool`, `AfterTool`, `AfterAgent`. Kiro: own hook files, verdict semantics undocumented.
- Out of scope: plugin-code clients (OpenCode, Kilo, Amp, OpenClaw, Cline).
- Scope:
  - One renderer per client, each its own change, starting with the closest fit.
  - Each client gets projection rows and a live run before it is listed as supported.
- Acceptance criteria (2):
  1. [live] Each client above is either armed by `grim install`, or has a recorded reason why not.
  2. [file] `docs/src/content/docs/hooks.md` lists each new client and its limits.
- Docs: `docs/src/content/docs/hooks.md`.

---

## Summary

| Issue | AC items | [live] | [file] |
|---|---|---|---|
| #417 | 0 (no AC section) | 0 | 0 |
| #418 | 4 | 1 | 3 |
| #419 | 4 | 0 | 4 |
| #420 | 3 | 2 | 1 |
| #421 | 4 | 2 | 2 |
| #422 | 3 | 1 | 2 |
| #423 | 3 | 1 | 2 |
| #424 | 3 | 1 | 2 |
| #425 | 4 | 3 | 1 |
| #426 | 3 | 1 | 2 |
| #427 | 3 | 1 | 2 |
| #428 | 3 | 1 | 2 |
| #429 | 3 | 0 | 3 |
| #430 | 3 | 0 | 3 |
| #431 | 2 | 0 | 2 |
| #432 | 3 | 2 | 1 |
| #433 | 3 | 2 | 1 |
| #434 | 2 | 1 | 1 |

Total: 56 items (#417 excluded).

## Cross-issue contradictions

- #430 lists the handler response members as `decision`, `reason`, `context`, `updated_input`. #425 says a handler may already return `user_message` and `stop`. The member list in #430 omits both.
- #433 says the Copilot docs and the `grim-authoring` spec cover three events, while the projection table has a `Stop` row. The same conflict is noted inside #433 itself; no other issue contradicts it.
