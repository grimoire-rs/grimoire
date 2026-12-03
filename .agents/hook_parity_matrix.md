# Native hook parity matrix

Purpose: for every native hook capability of each supported client, record how grim reaches it or the mechanical reason it does not. Rows were checked against the code as it stands on this branch, not against plan intent.

Date: 2026-12-03.

Sources: `.agents/research/research_hook_parity_matrix_vendor.md` (Claude Code, Codex, Copilot, Qoder), `.agents/research/research_hook_parity_loop_r434.md` (Kiro, Antigravity, Droid, Cursor, Junie, Gemini CLI), and `.agents/.tmp/hook-parity/live/rows.md` for live results.

Evidence keys: `H` is `src/oci/hook.rs`, `V` is `src/install/vendor.rs`, `P` is `crates/grimoire-hook-core/src/projection.rs`, `doc` is the vendor page named in the research. A live result names client, version and date. A fact no run has proven reads "documented, not verified 2026-12-03" with its reason. No client other than Claude Code and Codex was run: Qoder 1.1.102 was not logged in, and the six newer clients are not installed on the test host.

Reachable means grim writes it through a canonical member, a projection column, a native event, a `[hooks.<client>]` registration field, the `vendor` response object, or the `handler` table (`schema = 2`). A mechanical reason is a fact about the client or the wire. A row that is neither is marked `NEITHER` with what is missing.

Per-client counts (reachable / mechanical reason / neither):

- Claude Code: 72 / 6 / 0
- Codex: 32 / 13 / 0
- Copilot: 32 / 8 / 0
- Qoder: 53 / 5 / 0
- Kiro: 9 / 5 / 0
- Antigravity: 9 / 3 / 0
- Droid: 9 / 4 / 0
- Cursor: 10 / 2 / 0
- Junie: 11 / 1 / 0
- Gemini CLI: 10 / 3 / 0
- Total: 247 / 50 / 0

Rows reachable only by the `vendor` object (grim owns no canonical member for them) are listed under Uncovered rows.

## Claude Code

### Events

| item | native meaning | reachable via | mechanical reason if not | evidence |
|---|---|---|---|---|
| `SessionStart` | context; initialUserMessage, sessionTitle, watchPaths, reloadSkills | canonical `SessionStart` event | - | doc; P projection row |
| `Setup` | none | `claude.event = "Setup"` + `vendor.claude` response object | - | doc; src H:915 (name rule), vendor_claude.rs KNOWN_NATIVE_EVENTS |
| `UserPromptSubmit` | blocks prompt; context | `claude.event = "UserPromptSubmit"` + `vendor.claude` response object | - | doc; src H:915 (name rule), vendor_claude.rs KNOWN_NATIVE_EVENTS |
| `UserPromptExpansion` | blocks expansion | `claude.event = "UserPromptExpansion"` + `vendor.claude` response object | - | doc; src H:915 (name rule), vendor_claude.rs KNOWN_NATIVE_EVENTS |
| `PreSkillShellCommand` | blocks command | `claude.event = "PreSkillShellCommand"` + `vendor.claude` response object | - | doc; src H:915 (name rule), vendor_claude.rs KNOWN_NATIVE_EVENTS |
| `PreToolUse` | allow/deny/ask/defer, rewrite, context | canonical `PreToolUse` event | - | doc; P projection row |
| `PermissionRequest` | allow/deny via decision object | `claude.event = "PermissionRequest"` + `vendor.claude` response object | - | doc; src H:915 (name rule), vendor_claude.rs KNOWN_NATIVE_EVENTS |
| `PermissionDenied` | retry | `claude.event = "PermissionDenied"` + `vendor.claude` response object | - | doc; src H:915 (name rule), vendor_claude.rs KNOWN_NATIVE_EVENTS |
| `PostToolUse` | block, context, replace output | canonical `PostToolUse` event | - | doc; P projection row |
| `PostToolUseFailure` | context | `claude.event = "PostToolUseFailure"` + `vendor.claude` response object | - | doc; src H:915 (name rule), vendor_claude.rs KNOWN_NATIVE_EVENTS |
| `PostToolBatch` | stop loop | `claude.event = "PostToolBatch"` + `vendor.claude` response object | - | doc; src H:915 (name rule), vendor_claude.rs KNOWN_NATIVE_EVENTS |
| `Notification` | none | `claude.event = "Notification"` + `vendor.claude` response object | - | doc; src H:915 (name rule), vendor_claude.rs KNOWN_NATIVE_EVENTS |
| `MessageDisplay` | displayContent | `claude.event = "MessageDisplay"` + `vendor.claude` response object | - | doc; src H:915 (name rule), vendor_claude.rs KNOWN_NATIVE_EVENTS |
| `SubagentStart` | context | `claude.event = "SubagentStart"` + `vendor.claude` response object | - | doc; src H:915 (name rule), vendor_claude.rs KNOWN_NATIVE_EVENTS |
| `SubagentStop` | keep subagent running | `claude.event = "SubagentStop"` + `vendor.claude` response object | - | doc; src H:915 (name rule), vendor_claude.rs KNOWN_NATIVE_EVENTS |
| `TaskCreated` | roll back | `claude.event = "TaskCreated"` + `vendor.claude` response object | - | doc; src H:915 (name rule), vendor_claude.rs KNOWN_NATIVE_EVENTS |
| `TaskCompleted` | keep open | `claude.event = "TaskCompleted"` + `vendor.claude` response object | - | doc; src H:915 (name rule), vendor_claude.rs KNOWN_NATIVE_EVENTS |
| `Stop` | prevent stopping; context | canonical `Stop` event | - | doc; P projection row |
| `StopFailure` | none | `claude.event = "StopFailure"` + `vendor.claude` response object | - | doc; src H:915 (name rule), vendor_claude.rs KNOWN_NATIVE_EVENTS |
| `TeammateIdle` | keep working | `claude.event = "TeammateIdle"` + `vendor.claude` response object | - | doc; src H:915 (name rule), vendor_claude.rs KNOWN_NATIVE_EVENTS |
| `InstructionsLoaded` | none | `claude.event = "InstructionsLoaded"` + `vendor.claude` response object | - | doc; src H:915 (name rule), vendor_claude.rs KNOWN_NATIVE_EVENTS |
| `ConfigChange` | blocks change | `claude.event = "ConfigChange"` + `vendor.claude` response object | - | doc; src H:915 (name rule), vendor_claude.rs KNOWN_NATIVE_EVENTS |
| `CwdChanged` | none | `claude.event = "CwdChanged"` + `vendor.claude` response object | - | doc; src H:915 (name rule), vendor_claude.rs KNOWN_NATIVE_EVENTS |
| `DirectoryAdded` | none | `claude.event = "DirectoryAdded"` + `vendor.claude` response object | - | doc; src H:915 (name rule), vendor_claude.rs KNOWN_NATIVE_EVENTS |
| `FileChanged` | none | `claude.event = "FileChanged"` + `vendor.claude` response object | - | doc; src H:915 (name rule), vendor_claude.rs KNOWN_NATIVE_EVENTS |
| `WorktreeCreate` | non-zero fails; path answer | `claude.event = "WorktreeCreate"` + `vendor.claude` response object | - | doc; src H:915 (name rule), vendor_claude.rs KNOWN_NATIVE_EVENTS |
| `WorktreeRemove` | non-zero fails | `claude.event = "WorktreeRemove"` + `vendor.claude` response object | - | doc; src H:915 (name rule), vendor_claude.rs KNOWN_NATIVE_EVENTS |
| `PreCompact` | blocks; compaction instructions | `claude.event = "PreCompact"` + `vendor.claude` response object | - | doc; src H:915 (name rule), vendor_claude.rs KNOWN_NATIVE_EVENTS |
| `PostCompact` | none | `claude.event = "PostCompact"` + `vendor.claude` response object | - | doc; src H:915 (name rule), vendor_claude.rs KNOWN_NATIVE_EVENTS |
| `PreModelSwitch` | allow/deny/ask | `claude.event = "PreModelSwitch"` + `vendor.claude` response object | - | doc; src H:915 (name rule), vendor_claude.rs KNOWN_NATIVE_EVENTS |
| `PostModelSwitch` | context | `claude.event = "PostModelSwitch"` + `vendor.claude` response object | - | doc; src H:915 (name rule), vendor_claude.rs KNOWN_NATIVE_EVENTS |
| `Elicitation` | accept/decline/cancel | `claude.event = "Elicitation"` + `vendor.claude` response object | - | doc; src H:915 (name rule), vendor_claude.rs KNOWN_NATIVE_EVENTS |
| `ElicitationResult` | override | `claude.event = "ElicitationResult"` + `vendor.claude` response object | - | doc; src H:915 (name rule), vendor_claude.rs KNOWN_NATIVE_EVENTS |
| `SessionEnd` | none | `claude.event = "SessionEnd"` + `vendor.claude` response object | - | doc; src H:915 (name rule), vendor_claude.rs KNOWN_NATIVE_EVENTS |

### Registration fields

| item | native meaning | reachable via | mechanical reason if not | evidence |
|---|---|---|---|---|
| `matcher` | tool/event filter; grim dialect translated | `matcher` of the hook entry (globs become anchored regex) | - | doc; V:334 classify_matcher; live claude 2.1.335 2026-12-03: `mcp__alpha__*` fires once |
| `type`,`command`,`args`,`shell`,`hooks` | handler and group shape | - | grim owns the element: it must write its own launcher call and keep the element identifiable (reserved keys) | H:926 RESERVED_REGISTRATION_KEYS |
| `if` | permission-rule filter | `[hooks.claude] if`; warns when the event is outside the six that honour it (hook never runs) | - | doc; H:956 CLAUDE_IF_EVENTS, H:1012 |
| `timeout` | seconds | `[hooks.claude] timeout` or the entry `timeout` | - | doc; V:1029 |
| `statusMessage` | spinner text | `[hooks.claude] statusMessage` | - | live claude 2.1.335 2026-12-03: element written, text not visible in `-p` |
| `once` | run once per session | - | Claude honours it only in skill frontmatter, never in a settings hook | doc; not guarded in code (H:926-1012), a publisher may still write it |
| `async`,`asyncRewake` | background command | `[hooks.claude] async` / `asyncRewake`, observer tier only (a verdict from a backgrounded hook never arrives) | - | doc; H:993 AsyncVerdictTier |
| `onFailure` | continue/block on hook failure | `[hooks.claude] onFailure` (command, http, mcp_tool) | - | doc (v2.1.295+ http, v2.1.328+ mcp_tool); documented, not verified 2026-12-03: no live probe |
| `url`,`headers`,`allowedEnvVars` | http handler | `handler` table, `type = "http"`, `schema = 2` | - | doc; H:67 NATIVE_HANDLER_TYPES |
| `server`,`tool`,`input` | mcp_tool handler | `handler` table, `type = "mcp_tool"` | - | doc; vendor_claude.rs:408 |
| `prompt`,`model`,`continueOnBlock` | prompt/agent handler | `handler` table, `type = "prompt"` or `"agent"` | - | live claude 2.1.335 2026-12-03: `schema = 2` prompt handler at Stop ran |
| `env`,`cwd` | process environment | - | Claude documents neither field for handlers | doc |
| any field on a mutator | registration passthrough on a rewrite hook | - | two client-merged input rewrites have no defined order, so a mutator carries no registration field | V:1025 PartitionedMutator |

### Response fields

| item | native meaning | reachable via | mechanical reason if not | evidence |
|---|---|---|---|---|
| `continue`,`stopReason` | stop everything; reason | `stop`, `stop_reason` (every canonical row) | - | P:249-303; doc (does not block a PreToolUse call) |
| `suppressOutput` | hide output | - | vendor documents no effect | doc |
| `systemMessage` | user warning | `user_message` | - | P:249-303 |
| `terminalSequence` | OSC/BEL to terminal | `vendor.claude.terminalSequence` | - | doc; documented, not verified 2026-12-03: no live probe |
| Pre `permissionDecision` allow/deny/ask | tool verdict | verdict `allow`/`deny`/`ask` | - | P:249 |
| Pre `permissionDecision` `defer` | hand to client flow | `vendor.claude.hookSpecificOutput.permissionDecision = "defer"` from a gatekeeper (vendor verdict passthrough) | - | live claude 2.1.335 2026-12-03: `-p` run ended `tool_deferred`, command not run; projector.rs vendor verdict; client-specific tokens outrank `allow`, yield to `deny`/`ask`, the first of two differing tokens is kept with a warning |
| Pre `permissionDecisionReason` | reason | `reason` | - | P:249 |
| Pre `updatedInput` | full input rewrite | `updated_input` (mutator tier) | - | P:249; live claude+codex: mutator `updated_input.command` applied |
| Pre `additionalContext` | context | `context` | - | P:249 |
| Pre top-level `decision` approve/block (deprecated) | legacy verdict | `vendor.claude.decision` (not grim-owned on Pre) | - | doc |
| PermissionRequest `decision` object (behavior, updatedInput, updatedPermissions, message, interrupt) | allow/deny a permission prompt | `claude.event = "PermissionRequest"` + `vendor.claude` response object at `hookSpecificOutput.decision` | - | doc; documented, not verified 2026-12-03: no live probe |
| PermissionDenied `retry` | retry the denied call | `claude.event = "PermissionDenied"` + `vendor.claude` response object | - | doc |
| Post `decision:"block"` + `reason` | feedback after the tool ran | verdict `deny` (token `block`) + `reason` | - | P:270 |
| Post `updatedToolOutput` | replace tool output | `updated_result` (mutator tier); a string is wrapped in the `tool_response` shape | - | P:270; live claude 2.1.335 2026-12-03: bare string ignored, object shape applied; wrapped string re-probe applied |
| Post `updatedMCPToolOutput` | replace MCP output | workaround: `vendor.claude.hookSpecificOutput.updatedMCPToolOutput` (outside mutator composition) | - | doc; documented, not verified 2026-12-03 |
| Post `additionalContext`, `classifierContext` | context | `context`; `classifierContext` via `vendor.claude.hookSpecificOutput.classifierContext` | - | P:270; doc |
| Stop/SubagentStop `decision:"block"` + `reason` | keep going | Stop: verdict `deny` + `reason`; SubagentStop: native event + vendor object | - | P:292; doc |
| Stop `additionalContext` | context | `context` | - | P:292 |
| UserPromptSubmit `decision`, `reason`, `additionalContext`, `sessionTitle`, `suppressOriginalPrompt` | block prompt, context, title | `claude.event = "UserPromptSubmit"` + `vendor.claude` response object | - | live claude 2.1.335 2026-12-03: `vendor.claude.decision:"block"` blocks |
| SessionStart `additionalContext` | context | `context` | - | P:303 |
| SessionStart `initialUserMessage`,`sessionTitle`,`watchPaths`,`reloadSkills` | session setup | `vendor.claude.hookSpecificOutput.<field>` | - | live claude 2.1.335 2026-12-03: `sessionTitle` applied |
| SubagentStart/PostModelSwitch `additionalContext` | context | `claude.event = "SubagentStart"` + `vendor.claude` response object | - | doc |
| Elicitation `action`,`content` | answer an MCP elicitation | `claude.event = "Elicitation"` + `vendor.claude` response object | - | doc |
| WorktreeCreate path (command prints it) | worktree location on stdout | `claude.event = "WorktreeCreate"` + canonical `context` (printed as plain stdout) | - | live claude 2.1.335 2026-12-03: the printed directory became the session cwd (the hook must create it as a git repository); run.rs project_native; plain `context` is printed only at this event, Claude `UserPromptSubmit` and Kiro `UserPromptSubmit`; two hooks' contexts join, so install one per workspace |
| `hookSpecificOutput.hookEventName` | echo of the firing event | `event_echo`, native spelling of the firing event | - | P:249-303; live claude 2.1.335 2026-12-03 |
| exit code 2 / non-zero as a verdict | block via exit code | - | grim writes JSON only; a verdict in the exit code reads to the client as a launcher crash (src arch-threat-model.md I3) | doc |

### Handler types

| item | native meaning | reachable via | mechanical reason if not | evidence |
|---|---|---|---|---|
| `command` | shell or exec | launcher element | - | doc; live claude 2.1.335 2026-12-03 |
| `http` | POST to url | `handler` table, `schema = 2` | - | vendor_claude.rs:408 |
| `mcp_tool` | call an MCP tool | `handler` table, `schema = 2` | - | vendor_claude.rs:408 |
| `prompt` | LLM verdict `{ok,reason}` | `handler` table, `schema = 2`; not on a mutator (a client-run handler cannot join grim's rewrite composition) | - | H:`validate_native_handlers`; live claude 2.1.335 2026-12-03: prompt handler at Stop ran |
| `agent` | multi-turn verdict (experimental) | `handler` table, `schema = 2` | - | vendor_claude.rs:408 |

## Codex

### Events

| item | native meaning | reachable via | mechanical reason if not | evidence |
|---|---|---|---|---|
| `SessionStart` | context | canonical `SessionStart` event | - | doc; P projection row |
| `SessionEnd` | advisory | `codex.event = "SessionEnd"` + `vendor.codex` response object | - | doc; src H:915 (name rule), vendor_codex.rs KNOWN_NATIVE_EVENTS |
| `SubagentStart` | context | `codex.event = "SubagentStart"` + `vendor.codex` response object | - | doc; src H:915 (name rule), vendor_codex.rs KNOWN_NATIVE_EVENTS |
| `PreToolUse` | deny, rewrite, context | canonical `PreToolUse` event | - | doc; P projection row |
| `PermissionRequest` | allow/deny, no rewrite | `codex.event = "PermissionRequest"` + `vendor.codex` response object | - | doc; src H:915 (name rule), vendor_codex.rs KNOWN_NATIVE_EVENTS |
| `PostToolUse` | feedback, no undo | canonical `PostToolUse` event | - | doc; P projection row |
| `PreModelRequest` | diagnostic | `codex.event = "PreModelRequest"` + `vendor.codex` response object | - | doc; src H:915 (name rule), vendor_codex.rs KNOWN_NATIVE_EVENTS |
| `PostModelRequest` | diagnostic | `codex.event = "PostModelRequest"` + `vendor.codex` response object | - | doc; src H:915 (name rule), vendor_codex.rs KNOWN_NATIVE_EVENTS |
| `PreCompact` | continue:false | `codex.event = "PreCompact"` + `vendor.codex` response object | - | doc; src H:915 (name rule), vendor_codex.rs KNOWN_NATIVE_EVENTS; plain `context` not printed here (Codex rejects non-JSON stdout, `codex.md:505-511`): stdout empty, audit line `plain context is not written at this native event` |
| `PostCompact` | continue:false | `codex.event = "PostCompact"` + `vendor.codex` response object | - | doc; src H:915 (name rule), vendor_codex.rs KNOWN_NATIVE_EVENTS |
| `UserPromptSubmit` | block, context | `codex.event = "UserPromptSubmit"` + `vendor.codex` response object | - | doc; src H:915 (name rule), vendor_codex.rs KNOWN_NATIVE_EVENTS |
| `SubagentStop` | force continuation | `codex.event = "SubagentStop"` + `vendor.codex` response object | - | doc; src H:915 (name rule), vendor_codex.rs KNOWN_NATIVE_EVENTS |
| `Stop` | force continuation | canonical `Stop` event | - | doc; P projection row |
| `Interrupt` | cannot prevent | `codex.event = "Interrupt"` + `vendor.codex` response object | - | doc; src H:915 (name rule), vendor_codex.rs KNOWN_NATIVE_EVENTS |
| hosted tools, `write_stdin` | tools that fire no hook | - | Codex fires no tool hook for hosted tools or `write_stdin` | doc |

### Registration fields

| item | native meaning | reachable via | mechanical reason if not | evidence |
|---|---|---|---|---|
| `matcher` | group filter | `matcher` (absent for match-all) | - | doc; vendor_codex.rs |
| `type`,`command`,`commandWindows`,`command_windows`,`hooks` | handler and group shape | - | grim owns the element and its single launcher command, so it stays identifiable | H:926; vendor_codex.rs |
| `timeout` | seconds, default 600 | `[hooks.codex] timeout` or entry `timeout` | - | V:1029; doc |
| `statusMessage` | text | `[hooks.codex] statusMessage` | - | doc; documented, not verified 2026-12-03: no live probe |
| `async` | background command | `[hooks.codex] async`, observer tier only | - | H:993 |
| `additionalContextLimit` | tokens, default 2500 | `[hooks.codex] additionalContextLimit` | - | doc; documented, not verified 2026-12-03: no live probe at 0.173 |
| `onFailure` | block on hook failure | `[hooks.codex] onFailure` | - | release 0.173.0 notes only; documented, not verified 2026-12-03 |
| `server`,`tool`,`input` | mcp_tool handler | `handler` table, `type = "mcp_tool"` | - | vendor_codex.rs:237 |
| persisted hook trust | user approves a hook once | no grim write | The trust record is Codex's own approval store, written by the user's approval in Codex. Grim reads it and reports `client-trust-pending` until it matches | live codex 0.173.0 2026-12-03: unapproved hook skipped silently; src vendor_codex trust read |
| any field on a mutator | registration passthrough | - | two client-merged rewrites have no defined order | V:1025 |

### Response fields

| item | native meaning | reachable via | mechanical reason if not | evidence |
|---|---|---|---|---|
| `continue`,`stopReason` | stop | `stop`, `stop_reason` on Post, SessionStart and Stop | - | P:353-384 |
| `continue:false` on PreToolUse/PermissionRequest | stop | - | Codex rejects `continue:false` and `stopReason` there as unsupported | doc output_parser.rs @0.173.0; live codex 2026-12-03: gatekeeper `stop:true` dropped with a warning |
| `systemMessage` | warning | `user_message` | - | P:325-384 |
| `suppressOutput`:true | hide output | - | a true value fails the hook on Pre, Post and PermissionRequest | doc output_parser.rs @0.173.0 |
| `decision:"block"` + `reason` | block (Pre legacy, Post, Stop, UserPromptSubmit, SubagentStop) | verdict `deny` (token `block`) + `reason`; UserPromptSubmit and SubagentStop via native event | - | P:325; live codex 2026-12-03: native `UserPromptSubmit` `vendor.codex.decision:"block"` blocks |
| `decision:"approve"` | legacy allow | - | Codex marks it unsupported and invalid | doc |
| Pre `permissionDecision` deny + required reason | block | verdict `deny` writes both `decision` and `permissionDecision` and both reasons | - | P:325; live codex 0.173.0 and 0.172.0 2026-12-03: deny blocks |
| Pre `permissionDecision` allow | allow | verdict `allow` only together with `updated_input` (`allow_requires_mutation`) | - | P:325; doc |
| Pre `permissionDecision` ask | ask the user | - | Codex marks `ask` unsupported | doc |
| Pre `updatedInput` | rewrite | `updated_input` | - | live codex 2026-12-03: mutator `updated_input.command` applied |
| `additionalContext` | developer context | `context` (Pre, Post, SessionStart) | - | P:325-373 |
| Stop `reason` | continuation prompt | verdict `deny` + `reason`; no `hookSpecificOutput` is written | - | P:384; live codex 0.173.0 2026-12-03: any `hookSpecificOutput` at Stop is Failed, bare answer "Stop Stopped" |
| PermissionRequest `decision.behavior`,`message` | allow/deny | `codex.event = "PermissionRequest"` + `vendor.codex` response object | - | doc; documented, not verified 2026-12-03 |
| PermissionRequest `updatedInput`,`updatedPermissions`,`interrupt` | reserved | - | Codex reserves them and fails closed | doc |
| Post `updatedMCPToolOutput` | replace MCP output | - | Codex parses it and fails the hook, so no answer can carry it (no `result_rewrite` on the Codex Post row) | P:353; doc output_parser.rs @0.173.0 |
| exit code as a verdict | block via exit code | - | grim writes JSON only; a verdict in the exit code reads to the client as a launcher crash (src arch-threat-model.md I3) | doc |

### Handler types

| item | native meaning | reachable via | mechanical reason if not | evidence |
|---|---|---|---|---|
| `command` | shell | launcher element | - | doc |
| `mcp_tool` | call an MCP tool | `handler` table, `schema = 2`; status arms it and reads Codex trust | - | vendor_codex.rs:237 |
| `prompt`,`agent` | LLM handlers | - | Codex parses and skips them | doc |
| `http` | POST | - | Codex documents no such handler type | doc |

## Copilot

### Events

| item | native meaning | reachable via | mechanical reason if not | evidence |
|---|---|---|---|---|
| `SessionStart` | `additionalContext` | canonical `SessionStart` event | - | doc; P projection row |
| `sessionEnd` | none | `copilot.event = "sessionEnd"` + `vendor.copilot` response object | - | doc; src H:915 (name rule), vendor_copilot.rs KNOWN_NATIVE_EVENTS |
| `userPromptSubmitted` | `modifiedPrompt` (SDK only) | `copilot.event = "userPromptSubmitted"` + `vendor.copilot` response object | - | doc; src H:915 (name rule), vendor_copilot.rs KNOWN_NATIVE_EVENTS |
| `userPromptTransformed` | `modifiedTransformedPrompt`; no PascalCase alias | `copilot.event = "userPromptTransformed"` + `vendor.copilot` response object; camelCase-only names flip the stdin to camelCase fields | - | doc; src H:915 (name rule), vendor_copilot.rs KNOWN_NATIVE_EVENTS |
| `PreToolUse` | allow/deny/ask, modify args | canonical `PreToolUse` event | - | doc; P projection row |
| `permissionRequest` | allow/deny | `copilot.event = "permissionRequest"` + `vendor.copilot` response object | - | doc; src H:915 (name rule), vendor_copilot.rs KNOWN_NATIVE_EVENTS |
| `PostToolUse` | replace result, context | canonical `PostToolUse` event | - | doc; P projection row |
| `postToolUseFailure` | context | `copilot.event = "postToolUseFailure"` + `vendor.copilot` response object | - | doc; src H:915 (name rule), vendor_copilot.rs KNOWN_NATIVE_EVENTS |
| `Stop` | force another turn | canonical `Stop` event | - | doc; P projection row |
| `subagentStart` | context; no alias | `copilot.event = "subagentStart"` + `vendor.copilot` response object; camelCase-only names flip the stdin to camelCase fields | - | doc; src H:915 (name rule), vendor_copilot.rs KNOWN_NATIVE_EVENTS |
| `subagentStop` | block, `modifiedResponse` | `copilot.event = "subagentStop"` + `vendor.copilot` response object | - | doc; src H:915 (name rule), vendor_copilot.rs KNOWN_NATIVE_EVENTS |
| `preCompact` | none | `copilot.event = "preCompact"` + `vendor.copilot` response object | - | doc; src H:915 (name rule), vendor_copilot.rs KNOWN_NATIVE_EVENTS |
| `notification` | context; no alias | `copilot.event = "notification"` + `vendor.copilot` response object; camelCase-only names flip the stdin to camelCase fields | - | doc; src H:915 (name rule), vendor_copilot.rs KNOWN_NATIVE_EVENTS |
| `errorOccurred` | none | `copilot.event = "errorOccurred"` + `vendor.copilot` response object | - | doc; src H:915 (name rule), vendor_copilot.rs KNOWN_NATIVE_EVENTS |

### Registration fields

| item | native meaning | reachable via | mechanical reason if not | evidence |
|---|---|---|---|---|
| `matcher` | regex wrapped `^(?:P)$` | `matcher`; match-all omits the field | - | doc; vendor_copilot.rs:354 |
| `type`,`bash`,`powershell`,`command`,`exec`,`args` | handler and command shape | - | grim owns the element and writes the exec form (`exec` + `args`), the only form that carries operands on 1.0.91 | H:926; vendor_copilot.rs:354 |
| `cwd`,`env` | process settings | `[hooks.copilot] cwd` / `env` | - | doc; documented, not verified 2026-12-03: no live probe |
| `timeoutSec` (alias `timeout`) | seconds, default 30 | `[hooks.copilot] timeout` (written as `timeoutSec`) or entry `timeout` | - | vendor_copilot.rs |
| `windows`,`linux`,`osx` | per-platform override | - | Copilot reads them on agent-scoped hooks only, and grim writes the hook file | doc |
| `url`,`headers`,`allowedEnvVars` | http handler | `handler` table, `type = "http"` | - | vendor_copilot.rs:258 |
| `prompt` | prompt handler | `handler` table, `type = "prompt"` at `sessionStart` only | - | vendor_copilot.rs:262 native_handler_at |
| `once`,`statusMessage`,`async`,`if` | session/UX/filters | - | the reference page documents none of them | doc |
| any field on a mutator | registration passthrough | - | two client-merged rewrites have no defined order | V:1025 |

### Response fields

| item | native meaning | reachable via | mechanical reason if not | evidence |
|---|---|---|---|---|
| `additionalContext` (sessionStart) | context | `context`, flat | - | P:425; live copilot (earlier lane run): flat field reaches the model |
| `modifiedPrompt` | rewrite the prompt | - | documented for SDK hooks only and dropped for file hooks | doc |
| `modifiedTransformedPrompt` | rewrite the transformed prompt | `copilot.event = "userPromptTransformed"` + `vendor.copilot` response object | - | doc; documented, not verified 2026-12-03: no live probe |
| preToolUse `permissionDecision` allow/deny/ask + reason | verdict | verdict + `reason`, written nested at `hookSpecificOutput.*` | - | P:404; code cites live probe on copilot 1.0.88; the reference documents flat fields; not re-probed at 1.0.119 (no install), documented, not verified 2026-12-03 |
| preToolUse `modifiedArgs` / `updatedInput` | rewrite args | `updated_input` (nested `hookSpecificOutput.updatedInput`); `modifiedArgs` via `vendor.copilot.modifiedArgs` | - | P:404; doc; changelog 1.0.24 names `updatedInput` |
| postToolUse `modifiedResult` | replace result | `updated_result` (wrapped as `resultType`/`textResultForLlm`) | - | P:425 |
| postToolUse `additionalContext` | context | `context`, flat | - | P:425 |
| postToolUseFailure/notification/subagentStart `additionalContext` | context | `copilot.event = "postToolUseFailure"` + `vendor.copilot` response object | - | doc |
| agentStop `decision` block/allow + `reason` | force another turn | verdict `deny` (token `block`) + `reason` | - | P:436 |
| subagentStop `decision`,`reason`,`modifiedResponse` | block, rewrite | `copilot.event = "subagentStop"` + `vendor.copilot` response object | - | doc |
| permissionRequest `behavior`,`message`,`interrupt` | allow/deny (flat) | `copilot.event = "permissionRequest"` + `vendor.copilot` response object | - | doc |
| `continue`,`stopReason`,`systemMessage` | stop; user message | - | the reference documents none of them (no `stop` or `user_message` target on any Copilot row) | P:404-446; doc |
| exit code 2 as a verdict | deny via exit code | - | grim writes JSON only; a verdict in the exit code reads to the client as a launcher crash (src arch-threat-model.md I3) | doc |

### Handler types

| item | native meaning | reachable via | mechanical reason if not | evidence |
|---|---|---|---|---|
| `command` | bash/powershell/exec | launcher element, exec form | - | vendor_copilot.rs:354 |
| `http` | POST | `handler` table, `schema = 2`; https only for preToolUse/permissionRequest (client rule) | - | vendor_copilot.rs:258 |
| `prompt` | session-start prompt | `handler` table, `schema = 2`, `sessionStart` only | - | vendor_copilot.rs:262 |
| MCP tool, agent | other handlers | - | Copilot documents neither for file hooks | doc |

## Qoder

### Events

| item | native meaning | reachable via | mechanical reason if not | evidence |
|---|---|---|---|---|
| `SessionStart` | context | canonical `SessionStart` event | - | doc; P projection row |
| `SessionEnd` | none | `qoder.event = "SessionEnd"` + `vendor.qoder` response object | - | doc; src H:915 (name rule), vendor_qoder.rs KNOWN_NATIVE_EVENTS |
| `UserPromptSubmit` | exit 2 rejects; title, context | `qoder.event = "UserPromptSubmit"` + `vendor.qoder` response object | - | doc; src H:915 (name rule), vendor_qoder.rs KNOWN_NATIVE_EVENTS |
| `PreToolUse` | allow/deny/ask, rewrite, context | canonical `PreToolUse` event | - | doc; P projection row |
| `PostToolUse` | replace output, context | canonical `PostToolUse` event | - | doc; P projection row |
| `PostToolUseFailure` | context | `qoder.event = "PostToolUseFailure"` + `vendor.qoder` response object | - | doc; src H:915 (name rule), vendor_qoder.rs KNOWN_NATIVE_EVENTS |
| `PermissionRequest` | allow/deny object | `qoder.event = "PermissionRequest"` + `vendor.qoder` response object | - | doc; src H:915 (name rule), vendor_qoder.rs KNOWN_NATIVE_EVENTS |
| `PermissionDenied` | retry | `qoder.event = "PermissionDenied"` + `vendor.qoder` response object | - | doc; src H:915 (name rule), vendor_qoder.rs KNOWN_NATIVE_EVENTS |
| `Stop` | exit 2 blocks; `clearContext` | canonical `Stop` event | - | doc; P projection row |
| `StopFailure` | none | `qoder.event = "StopFailure"` + `vendor.qoder` response object | - | doc; src H:915 (name rule), vendor_qoder.rs KNOWN_NATIVE_EVENTS |
| `SubagentStart` | context | `qoder.event = "SubagentStart"` + `vendor.qoder` response object | - | doc; src H:915 (name rule), vendor_qoder.rs KNOWN_NATIVE_EVENTS |
| `SubagentStop` | blocks | `qoder.event = "SubagentStop"` + `vendor.qoder` response object | - | doc; src H:915 (name rule), vendor_qoder.rs KNOWN_NATIVE_EVENTS |
| `PreCompact` | blocks | `qoder.event = "PreCompact"` + `vendor.qoder` response object | - | doc; src H:915 (name rule), vendor_qoder.rs KNOWN_NATIVE_EVENTS |
| `PostCompact` | none | `qoder.event = "PostCompact"` + `vendor.qoder` response object | - | doc; src H:915 (name rule), vendor_qoder.rs KNOWN_NATIVE_EVENTS |
| `PreModelSwitch` | notification only | `qoder.event = "PreModelSwitch"` + `vendor.qoder` response object | - | doc; src H:915 (name rule), vendor_qoder.rs KNOWN_NATIVE_EVENTS |
| `PostModelSwitch` | context | `qoder.event = "PostModelSwitch"` + `vendor.qoder` response object | - | doc; src H:915 (name rule), vendor_qoder.rs KNOWN_NATIVE_EVENTS |
| `Notification` | context | `qoder.event = "Notification"` + `vendor.qoder` response object | - | doc; src H:915 (name rule), vendor_qoder.rs KNOWN_NATIVE_EVENTS |
| `InstructionsLoaded` | none | `qoder.event = "InstructionsLoaded"` + `vendor.qoder` response object | - | doc; src H:915 (name rule), vendor_qoder.rs KNOWN_NATIVE_EVENTS |
| `ConfigChange` | blocks | `qoder.event = "ConfigChange"` + `vendor.qoder` response object | - | doc; src H:915 (name rule), vendor_qoder.rs KNOWN_NATIVE_EVENTS |
| `CwdChanged` | context, watchPaths | `qoder.event = "CwdChanged"` + `vendor.qoder` response object | - | doc; src H:915 (name rule), vendor_qoder.rs KNOWN_NATIVE_EVENTS |
| `FileChanged` | context, watchPaths | `qoder.event = "FileChanged"` + `vendor.qoder` response object | - | doc; src H:915 (name rule), vendor_qoder.rs KNOWN_NATIVE_EVENTS |
| `WorktreeCreate` | non-zero fails | `qoder.event = "WorktreeCreate"` + `vendor.qoder` response object | - | doc; src H:915 (name rule), vendor_qoder.rs KNOWN_NATIVE_EVENTS |
| `WorktreeRemove` | none | `qoder.event = "WorktreeRemove"` + `vendor.qoder` response object | - | doc; src H:915 (name rule), vendor_qoder.rs KNOWN_NATIVE_EVENTS |
| `Elicitation` | accept/decline/cancel | `qoder.event = "Elicitation"` + `vendor.qoder` response object | - | doc; src H:915 (name rule), vendor_qoder.rs KNOWN_NATIVE_EVENTS |
| `ElicitationResult` | override | `qoder.event = "ElicitationResult"` + `vendor.qoder` response object | - | doc; src H:915 (name rule), vendor_qoder.rs KNOWN_NATIVE_EVENTS |
| `Setup`,`TaskCreated`,`TaskCompleted`,`TeammateIdle` | the page heading counts 29, 24 are tabulated; names unverified | `qoder.event = "<name>"` + `vendor.qoder` response object; an unlisted name registers as written with a warning | - | doc; H:`unknown_native_event`; documented, not verified 2026-12-03 |

### Registration fields

| item | native meaning | reachable via | mechanical reason if not | evidence |
|---|---|---|---|---|
| `matcher` | group filter | `matcher` | - | doc; vendor_qoder.rs |
| `type`,`command`,`args`,`shell`,`hooks` | handler and group shape | - | grim owns the element and its launcher call | H:926 |
| `timeout` | seconds, default 600 | `[hooks.qoder] timeout` or entry `timeout` | - | doc; V:1029 |
| `async`,`asyncRewake`,`rewakeMessage`,`rewakeSummary` | background | `[hooks.qoder]` passthrough; `async`/`asyncRewake` observer tier only | - | H:993; doc |
| `if` | tool filter | `[hooks.qoder] if` (the never-runs warning is Claude-only) | - | doc; H:1012 |
| `env`,`statusMessage`,`name` | env, spinner, label | `[hooks.qoder]` passthrough | - | doc; documented, not verified 2026-12-03: Qoder 1.1.102 not logged in |
| `once` | once per session | - | session-scoped hooks only, not file hooks | doc |
| `url`,`headers`,`allowedEnvVars` | http handler | `handler` table, `type = "http"` | - | vendor_qoder.rs:254 |
| `prompt`,`model`,`tools`,`maxTurns` | prompt/agent handler | `handler` table, `type = "prompt"` or `"agent"` | - | vendor_qoder.rs:254 |
| any field on a mutator | registration passthrough | - | two client-merged rewrites have no defined order | V:1025 |

### Response fields

| item | native meaning | reachable via | mechanical reason if not | evidence |
|---|---|---|---|---|
| `continue`,`stopReason` | stop | `stop`, `stop_reason` on Pre, Post and Stop | - | P:468-509; doc (effective only on six events) |
| `systemMessage` | user-only message | `user_message` | - | P:468-509 |
| `suppressOutput` | hide output | `vendor.qoder.suppressOutput` | - | doc; documented, not verified 2026-12-03 |
| Pre `permissionDecision` allow/deny/ask + reason | verdict | verdict + `reason` | - | P:468 |
| Pre `additionalContext` | context | `context` | - | P:468 |
| Pre `updatedInput` | rewrite | workaround: `vendor.qoder.hookSpecificOutput.updatedInput`; the canonical mutator is declined (no live run has proved it applies) | - | P:468-474; doc |
| Post `updatedToolOutput` | replace output | `updated_result` | - | P:500 |
| Post `updatedMCPToolOutput` | replace MCP output | `vendor.qoder.hookSpecificOutput.updatedMCPToolOutput` (the decided path, 2026-12-03) | - | doc |
| Post `additionalContext` | context | `context` | - | P:485 |
| Stop block (exit 2, or top-level `decision` `deny`) | keep going | workaround: observer plus `vendor.qoder.decision` (not grim-owned at Stop); the Stop row has no verdict, so a gatekeeper is declined. CLI page says `deny`, SDK page says `block`: both reachable | - | P:509; test projection.rs:757; doc; documented, not verified 2026-12-03: Qoder 1.1.102 not logged in |
| Stop `clearContext` | clear the context | `vendor.qoder.hookSpecificOutput.clearContext` | - | doc |
| SessionStart `additionalContext` | context | `context` | - | P:500 |
| UserPromptSubmit `sessionTitle`,`additionalContext` | title, context | `qoder.event = "UserPromptSubmit"` + `vendor.qoder` response object | - | doc |
| PermissionRequest `decision` object | allow/deny | `qoder.event = "PermissionRequest"` + `vendor.qoder` response object | - | doc |
| CwdChanged/FileChanged `watchPaths` | watch list | `qoder.event = "CwdChanged"` + `vendor.qoder` response object | - | doc |
| `hookSpecificOutput.hookEventName` | echo, whole output rejected without it | `event_echo` on every row | - | P:468-509; session schema 1.1.64 |
| exit code 2 as a verdict | block via exit code | - | grim writes JSON only; a verdict in the exit code reads to the client as a launcher crash (src arch-threat-model.md I3) | doc |

### Handler types

| item | native meaning | reachable via | mechanical reason if not | evidence |
|---|---|---|---|---|
| `command` | shell or exec | launcher element | - | doc |
| `http` | POST | `handler` table, `schema = 2` | - | vendor_qoder.rs:254 |
| `prompt` | `{ok,reason}` | `handler` table, `schema = 2` | - | vendor_qoder.rs:254 |
| `agent` | StructuredOutput `{ok,reason}` | `handler` table, `schema = 2` | - | vendor_qoder.rs:254 |
| MCP tool | tool call | - | Qoder documents no MCP handler | doc |

## Kiro

### Items

| item | native meaning | reachable via | mechanical reason if not | evidence |
|---|---|---|---|---|
| hook file `<kiro_root>/hooks/grimoire.json` | own file, `{version,hooks:[{name,trigger,action,timeout,enabled}]}` | grim-owned file; `name`,`trigger`,`action`,`enabled` are grim-owned keys | - | doc kiro.dev/docs/hooks; H:946 VENDOR_RESERVED; `KIRO_HOME` relocation unconfirmed, documented, not verified 2026-12-03 |
| SessionStart context | stdout added to the context | `context` (plain-text body) | - | P:704; doc |
| PreToolUse `updatedInput` | rewrite (CLI V3.4.0+, IDE 1.4.236+) | `updated_input` (nested `hookSpecificOutput.updatedInput`) | - | P:693; doc |
| PreToolUse `permissionDecision` | verdict | no verdict target on the Kiro Pre row | Kiro documents no value list for the field, and its only documented block is an exit code; the launcher's exit-code contract never exits 2, so grim has no token to write | P:693; doc |
| PostToolUse answer | stdout/JSON | - | Kiro documents no PostToolUse answer field and its pages conflict on stdout | doc |
| Stop `decision:"block"` + `reason` | keep going | verdict `deny` (token `block`) + `reason` | - | P:710; doc |
| PermissionRequest `decision` | allow/deny | `kiro.event = "PermissionRequest"` + `vendor.kiro` response object | - | doc (3.4.0+); documented, not verified 2026-12-03 |
| UserPromptSubmit stdout context | plain text on stdout | `kiro.event = "UserPromptSubmit"` + canonical `context` (printed as plain stdout) | - | doc, documented not verified 2026-12-03 (Kiro not installed); run.rs project_native; plain `context` is printed at this event only (Claude `UserPromptSubmit` documented, not verified) |
| other triggers (SubagentStop, SessionEnd, PreCompact, PostCompact, file/task) | more moments | `kiro.event = "<trigger>"`; file/task names differ between two pages, unverified | - | doc; vendor_kiro.rs KNOWN_NATIVE_EVENTS |
| `timeout` | seconds, default 60, 0 disables | `[hooks.kiro] timeout` | - | doc |
| `description`,`confirm` | label; Stop-command confirmation | `[hooks.kiro]` passthrough | - | doc; documented, not verified 2026-12-03 |
| `matcher` | tool filter | - | the vendor pages give no single grammar (ids, categories, regex, glob), so grim registers matcher-less and the launcher filters | doc; H:926 |
| `action.type` = `agent` | prompt action | no Kiro handler type | Kiro documents no `agent` action shape, so `native_handler_types` is empty for Kiro | V:1101; doc |
| exit-code blocking | non-zero blocks Pre | - | Kiro's pages conflict on whether any non-zero, a timeout or only exit 2 blocks; grim writes no exit verdict | doc; grim writes JSON only; a verdict in the exit code reads to the client as a launcher crash (src arch-threat-model.md I3) |

## Antigravity

### Items

| item | native meaning | reachable via | mechanical reason if not | evidence |
|---|---|---|---|---|
| hook file `~/.gemini/config/hooks.json` | map key `grimoire`; `enabled` | grim-owned definition `grimoire` | - | doc antigravity.google/docs/hooks.md; H:946 |
| PreToolUse `decision` allow/deny/ask + `reason` | verdict | verdict + `reason` | - | P:631 |
| PreToolUse tokens `auto_approve`,`force_ask`,`deny_unless_prior_grant` | stronger verdicts | `vendor.antigravity` verdict token written by a gatekeeper (vendor verdict passthrough) | - | doc, documented not verified 2026-12-03 (Antigravity not run); projector.rs vendor verdict; client-specific tokens outrank `allow`, yield to `deny`/`ask`, the first of two differing tokens is kept with a warning |
| PreToolUse `overwrite`,`permissionOverrides` | rewrite, overrides | workaround: `vendor.antigravity.overwrite` / `permissionOverrides`; shape undocumented | - | doc; documented, not verified 2026-12-03 |
| PostToolUse answer | stdout | - | PostToolUse stdout is an empty object | doc |
| Stop `decision` "continue" + `reason` | re-enter the loop | verdict `deny` mapped to the `continue` token + `reason` | - | P:644; doc |
| SessionStart `injectSteps` | inject steps | workaround: `antigravity.event = "SessionStart"` + `vendor.antigravity.injectSteps`; shape not given by the vendor | - | doc; vendor_antigravity.rs:178; documented, not verified 2026-12-03 |
| PreInvocation, PostInvocation | more moments | `antigravity.event = "<name>"` | - | doc; vendor_antigravity.rs:164 |
| `timeout` | integer seconds, default 30 | `[hooks.antigravity] timeout` | - | doc |
| `matcher` | regex on tool name, Pre/Post only | `matcher`; Stop takes a flat handler list | - | doc |
| exit codes | blocking | - | the page does not document them | doc |
| definition-level `enabled` | switch a definition off | - | grim owns the definition keyed `grimoire` | H:946 |

## Droid

### Items

| item | native meaning | reachable via | mechanical reason if not | evidence |
|---|---|---|---|---|
| hook file `~/.factory/settings.json` `hooks` | also `settings.local.json` | grim-owned element in the settings file | - | doc docs.factory.com/reference/hooks-reference |
| `hooks.json` file | per-directory file | - | client bug Factory-AI/factory#3 (open, last activity 2026-08-03): `hooks.json` is not read since 0.180.0 | doc; gh issue read 2026-12-02 |
| PreToolUse `permissionDecision` allow/deny/ask + reason | verdict | verdict + `reason` | - | P:519 |
| PreToolUse `updatedInput` | merge rewrite | `updated_input` (merge: omitted keys keep the original) | - | P:519; doc |
| PreToolUse `additionalContext` | context | - | Droid documents that it does not reach the model | doc |
| PostToolUse `decision:"block"` + `reason` | feedback | verdict `deny` (token `block`) + `reason` | - | P:532 |
| PostToolUse `additionalContext` | context | - | the vendor page states no PostToolUse context field | doc |
| Stop `decision:"block"` | keep going | verdict + `reason` | - | P:556 |
| SessionStart `additionalContext` | context | `context` (nested) | - | P:545 |
| UserPromptSubmit `additionalContext` | appended context | `droid.event = "UserPromptSubmit"` + `vendor.droid` response object | - | doc |
| Notification, SubagentStop, PreCompact, SessionEnd | more moments | `droid.event = "<name>"` | - | doc; vendor_droid.rs:187 |
| `timeout` | seconds, 1 to 2147483, default 60 | `[hooks.droid] timeout` | - | doc |
| exit code 2 as a verdict | block via exit code | - | grim writes JSON only; a verdict in the exit code reads to the client as a launcher crash (src arch-threat-model.md I3) | doc |

## Cursor

### Items

| item | native meaning | reachable via | mechanical reason if not | evidence |
|---|---|---|---|---|
| hook file `~/.cursor/hooks.json` | `{version:1,hooks:{event:[element]}}` | grim-owned file | - | doc docs.grok.com/build/agents-window/hooks (redirect from cursor.com) |
| preToolUse `permission` allow/deny + reasons | verdict | verdict; `reason` fills `agent_message` and `user_message` | - | P:569 |
| preToolUse `permission` ask | ask | - | the schema accepts it and the client does not enforce it at preToolUse | doc |
| preToolUse `updated_input` | rewrite | `updated_input` | - | P:569 |
| postToolUse `additional_context` | context | `context` | - | P:578 |
| postToolUse `updated_mcp_tool_output` | replace MCP output (MCP only) | `updated_result` (mutator); the Post row has a `result_rewrite` target, `updated_mcp_tool_output`, written as given; Cursor documents the field for MCP tools only; documented, not verified 2026-12-03 | - | P:578; doc |
| postToolUse verdict | block | - | the client documents no verdict on postToolUse | doc |
| sessionStart `additional_context`,`env` | context, environment | `context`; `env` via `vendor.cursor.env` | - | P:584; doc |
| stop `followup_message` | continue with a message | `vendor.cursor.followup_message` (the Stop row has no canonical target) | - | P:590; doc |
| other events (beforeShellExecution, beforeMCPExecution, beforeSubmitPrompt, afterFileEdit, ...) | more moments | `cursor.event = "<name>"` | - | doc; vendor_cursor.rs:118 |
| `failClosed` | fail closed on crash/timeout | grim sets it on a gatekeeper (reserved there); a publisher writes it on an observer | - | H:979; doc |
| `timeout`,`loop_limit`,`matcher` | seconds; loop cap; regex | `[hooks.cursor] timeout`, `loop_limit`; `matcher` | - | doc; documented, not verified 2026-12-03 |

## Junie

### Items

| item | native meaning | reachable via | mechanical reason if not | evidence |
|---|---|---|---|---|
| hook file `~/.junie/config.json` `hooks` | or `--config-location` | grim-owned element | - | doc junie.jetbrains.com/docs/junie-cli-hooks.html; project `.junie/config.json` is ignored unless passed; `JUNIE_HOME` relocation of the file unconfirmed |
| PreToolUse `decision` allow/ask/deny + `reason` | verdict | verdict + `reason` | - | P:595 |
| PreToolUse `updatedInput`, `additionalContext` | rewrite, context | `updated_input`, `context` | - | P:595 |
| PostToolUse `decision:"block"` + `reason` | feedback | verdict + `reason` | - | P:605 |
| PostToolUse `additionalContext`, `updatedToolOutput` | context; replace output | `context`; `updated_result` | - | P:605 |
| SessionStart `additionalContext` | context | - | Junie ignores it; output is only logged | doc |
| SessionStart `systemMessage` | user message | `vendor.junie.systemMessage` (no canonical target on the row) | - | P:618; doc |
| Stop `decision:"block"` + `reason` | keep going | verdict + `reason` | - | P:623 |
| Stop `continue:false` + `stopReason`, `additionalContext` | hard halt; context | `vendor.junie.continue` / `stopReason` / `additionalContext` | - | doc |
| UserPromptSubmit, PermissionRequest, ModelResolve, StopFailure, SessionEnd | more moments | `junie.event = "<name>"` | - | doc; vendor_junie.rs:98 |
| handler fields `model`,`effort`,`strictJsonOutput`,`blockOnError`,`async` | handler settings | `[hooks.junie]` passthrough | - | doc; documented, not verified 2026-12-03 |
| `timeout` | seconds; per-event defaults | `[hooks.junie] timeout` | - | doc |

## Gemini CLI

### Items

| item | native meaning | reachable via | mechanical reason if not | evidence |
|---|---|---|---|---|
| hook file `<gemini_root>/settings.json` `hooks` | group shape; `name:"grimoire"` | grim-owned element; `name` is grim-owned | - | doc geminicli.com/docs/hooks/reference/; H:946 |
| BeforeTool `decision` allow/deny + `reason` | verdict | verdict + `reason` | - | P:658 |
| BeforeTool `tool_input` | merge into the model's arguments | workaround: `vendor.gemini.hookSpecificOutput.tool_input` (merge, cannot remove a key); the canonical full-replace is declined | - | doc; P:658 (no mutation) |
| canonical full-replace `updated_input` | replace all arguments | - | Gemini's field merges and cannot remove a key | doc |
| AfterTool `decision:"deny"` + `reason`, `additionalContext` | hide output; context | verdict `deny` + `reason`; `context` (nested) | - | P:667 |
| AfterTool `tailToolCallRequest` | chain a tool call | `vendor.gemini.hookSpecificOutput.tailToolCallRequest` (the decided path, 2026-12-03; no common member) | - | doc |
| SessionStart `additionalContext` | context | `context` (nested) | - | P:677 |
| AfterAgent `decision:"deny"` + `reason` | retry the response | verdict `deny` + `reason` (Stop) | - | P:684 |
| BeforeAgent, BeforeModel, BeforeToolSelection, AfterModel, SessionEnd, Notification, PreCompress | more moments | `gemini.event = "<name>"` | - | doc; vendor_gemini.rs:185 |
| `ask` | ask the user | - | Gemini has no `ask` value | doc |
| `timeout` | milliseconds, default 60000 | `[hooks.gemini] timeout` | - | doc |
| `hookEventName` echo | echo | `event_echo` is written; the vendor documents it only as an input field | - | P:658; documented, not verified 2026-12-03 |
| plain-text stdout | non-JSON output | - | Gemini rejects plain text on stdout | doc; plain `context` at a Gemini native event is not printed, audit line `plain context is not written at this native event` |

## Disagreements between the research and the final code

- Qoder Stop: the research says exit 2 or a `deny` decision blocks; the Stop row has no verdict (`P:509`, test `projection.rs:757`) because the CLI page says `deny` and the SDK page says `block`.
- Qoder PreToolUse: `updatedInput` is documented; the row has no mutation target, so a mutator is declined (`P:468`).
- Codex PostToolUse: the research calls `updatedMCPToolOutput` native-only; the Post row has no `result_rewrite` and Codex fails the hook on that field (`P:353`).
- Codex PreToolUse: the row writes both `decision` and `permissionDecision` with both reasons, and allows only with a rewrite (`P:325`).
- Handler types: the research says command only for Claude, Codex, Copilot and Qoder; `schema = 2` handlers are now reachable (`H:67`, `V:1101`, `vendor_claude.rs:408`, `vendor_codex.rs:237`, `vendor_copilot.rs:258`, `vendor_qoder.rs:254`). Codex takes `mcp_tool` only.
- Copilot PreToolUse: the research documents flat `modifiedArgs`; the row writes nested `hookSpecificOutput` verdict and `updatedInput`, citing a live probe on Copilot 1.0.88 (`P:404`). Not re-probed on 1.0.119.
- Copilot `prompt` handler: valid at session start only (`vendor_copilot.rs:262`).
- Droid PreToolUse context: the plan assumed it; the row drops it because the vendor says it does not reach the model (`P:519`).
- Junie PostToolUse: the plan declined it; the row supports verdict, context and result rewrite (`P:605`).
- Kiro: the plan declined a JSON answer; PreToolUse `updatedInput` and Stop `decision` are JSON rows, SessionStart stays plain text (`P:693-710`).
- Antigravity Stop: `deny` maps to the `continue` token (`P:644`).
- Antigravity SessionStart: native in the research; the code keeps it a native event only (`vendor_antigravity.rs:178`).

## Uncovered rows

Entries that wait on a live client run or a vendor document are rows of the consolidation issue [#447](https://github.com/grimoire-rs/grimoire/issues/447). Entries with their own issue need a decision or a small change, not a client run. Tracker #417 is closed.

One entry per row no loop issue covers: every row with a mechanical reason a client change could lift, and every row reachable only through the `vendor` object.

Dropped as now reachable: Claude `defer` token, plain-text answer at a native event, Antigravity Pre tokens beyond allow/deny/ask.

### Claude: canonical rewrite of MCP-only tool output

Issue: [#447](https://github.com/grimoire-rs/grimoire/issues/447) (folded from #435)

`updatedMCPToolOutput` is reachable only through the vendor object, outside the mutator composition.
Grim would need a `result_rewrite` target for MCP-only output, or a statement that the vendor object is the supported path.

### Codex: write hook trust from grim

Issue: [#447](https://github.com/grimoire-rs/grimoire/issues/447) (folded from #436)

The trust record is Codex's own approval store, written by the user's approval in Codex; grim reads it and reports `client-trust-pending`.
Grim would need Codex to accept a record written by another program.

### Qoder: canonical mutator at PreToolUse

Issue: [#447](https://github.com/grimoire-rs/grimoire/issues/447) (folded from #437)

`updatedInput` is documented and reachable only through the vendor object; no live run has proved it applies.
Grim would need a live probe on a logged-in Qoder, then a `mutation` target on the Pre row.

### Qoder: canonical rewrite of MCP-only tool output

Issue: [#438](https://github.com/grimoire-rs/grimoire/issues/438)

`updatedMCPToolOutput` is reachable only through the vendor object.
Grim would need a `result_rewrite` target or a statement that the vendor object is the path.
Decided 2026-12-03: the `vendor` object is the path (`vendor.qoder.hookSpecificOutput.updatedMCPToolOutput`) and no second rewrite target is added, recorded in `hooks.md`; documented, not verified by a live run.

### Qoder: Stop gatekeeper verdict

Issue: [#447](https://github.com/grimoire-rs/grimoire/issues/447) (folded from #439)

The Stop row has no verdict, so a gatekeeper is declined; a block is reachable only from an observer through the vendor object.
Grim would need a probe of `deny` vs `block` on Qoder 1.1.102 or later, then a verdict target and token on the Stop row.

### Kiro: PreToolUse gatekeeper verdict

Issue: [#447](https://github.com/grimoire-rs/grimoire/issues/447) (folded from #440)

Kiro names `permissionDecision` for Pre and documents no value list; its only documented block is an exit code, which the launcher never uses.
Grim would need a probe on CLI V3.4+ or IDE 1.4.236+ that pins the allow and deny values.

### Kiro: `agent` hook action

Issue: [#447](https://github.com/grimoire-rs/grimoire/issues/447) (folded from #441)

Kiro supports an action of type `agent` with a prompt; Kiro documents no action shape for it, so grim has no Kiro handler type.
Grim would need the documented action shape, then a Kiro entry in the native handler list.

### Antigravity: PreToolUse `overwrite` rewrite

Issue: [#447](https://github.com/grimoire-rs/grimoire/issues/447) (folded from #442)

The field exists and its shape is not documented; only the vendor object reaches it.
Grim would need a vendor doc for `overwrite`, then a `mutation` target.

### Antigravity: SessionStart `injectSteps` context

Issue: [#447](https://github.com/grimoire-rs/grimoire/issues/447) (folded from #443)

The only context channel is `injectSteps`, with no documented shape; only the vendor object reaches it.
Grim would need the documented shape, then a canonical SessionStart row.

### Cursor: live run of the MCP tool output rewrite

Issue: [#447](https://github.com/grimoire-rs/grimoire/issues/447) (folded from #444)

The Cursor Post row carries a `result_rewrite` target, `updated_mcp_tool_output`, since 2026-12-03. Cursor documents the field for MCP tools only, and no live run has verified it.
Grim would need a live Cursor run in which a mutator's `updated_result` reaches an MCP tool result.

### Gemini: BeforeTool merge rewrite

Issue: [#445](https://github.com/grimoire-rs/grimoire/issues/445)

`tool_input` merges into the model's arguments; only the vendor object reaches it, and the canonical rewrite is full-replace.
Grim would need a merge-rewrite member, or a statement that the vendor object is the path.
Decided 2026-12-03: the `vendor` object is the path and no common member is added, recorded in `adr_hooks_support.md` and `hooks.md`.

### Gemini: AfterTool `tailToolCallRequest`

Issue: [#446](https://github.com/grimoire-rs/grimoire/issues/446)

Only the vendor object reaches the field.
Grim would need a decision on a canonical member, or the vendor object as the path.
Decided 2026-12-03: the `vendor` object is the path (`vendor.gemini.hookSpecificOutput.tailToolCallRequest`) and no common member is added, recorded in `adr_hooks_support.md` and `hooks.md`; documented, not verified by a live run.

