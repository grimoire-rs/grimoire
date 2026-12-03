# Research: native hook capability of four AI coding clients (parity-matrix input)

## Metadata

- **Date:** 2026-12-02
- **Expires:** 2027-03-02
- **Domain:** vendors (Claude Code 2.1.x, OpenAI Codex CLI 0.173.0 stable, GitHub Copilot CLI 1.0.119, Qoder CLI docs current 2026-12-02)
- **Informs:** the parity matrix the hook-parity plan must deliver. Each row (event, registration field, response field, handler type) is reachable through grim or carries a mechanical reason. Owner rules: vendor events as written (#421), registration passthrough (#429), response passthrough (#430), non-command handlers beside the launcher (#431).
- **Method:** local research first, then vendor docs and changelogs fetched 2026-12-02. WebFetch output is summarised by a small model; Claude's page is 300 k characters and only partly covered (chars 0-300000 in four windows). Codex output parser read raw from source at tag `rust-v0.173.0`. Qoder CLI hooks page read raw (curl). "unverified" = only local research or a summariser supports it; "live probe" = no vendor text settles it.
- **Not redone:** `research_hook_parity_loop_recon.md`.

## Direct answer

1. **All four clients accept more than grim reaches today.** Grim arms four canonical events with command handlers. Native surface: Claude 34 events and 5 handler types; Codex 14 events and 2 live handler types; Copilot 14 events and 3 handler types; Qoder 29 events and 4 handler types. Every native event beyond the canonical four needs passthrough (#421); every non-command handler needs #431.
2. **Codex is the only client where grim's current projection is wrong against the current source** (Disagreements 1-3). At 0.173.0 a `deny` written as grim writes it (top-level `reason` only, nested `permissionDecision`) is a failed hook, not a block, because the nested form needs a non-empty `permissionDecisionReason` and ignores the top-level `reason` (issue #418 confirmed from source). Nested `allow` without `updatedInput`, nested `ask` and legacy `approve` are rejected as unsupported.
3. **Claude gained `updatedToolOutput` (PostToolUse, any tool), `defer`, `onFailure`, `mcp_tool` handlers and about 25 more events** since the local research. These are all reachable by passthrough in principle; none is blocked mechanically.
4. **Copilot documents flat output only** (no `hookSpecificOutput`, no `updatedInput` in the reference). The changelog says `modifiedArgs`/`updatedInput` both work since 1.0.24. Casing (#433): 3 of 14 events (`subagentStart`, `notification`, `userPromptTransformed`) have no PascalCase alias, so they can only be registered camelCase, which flips the stdin payload dialect.
5. **Qoder CLI has a separate, much larger page than the IDE page the Sept research read** (29 events, `command`/`http`/`prompt`/`agent`, exec form `args`, 600 s default timeout). Stop blocks by exit 2; JSON `decision` there is `"allow"`/`"deny"`, not `"block"` (#432). Nothing on Qoder has been observed live.

Counts (documented, this pass):

| Client | Events | Registration fields (group + handler) | Response fields | Handler types |
|---|---|---|---|---|
| Claude | 34 | 22 | 30 (+3 for prompt/agent verdict) | 5 |
| Codex | 14 | 12 (+ file-level keys) | 17 (4 reserved/unsupported) | 2 live (+2 parsed, skipped) |
| Copilot | 14 | 17 (+ file keys `version`, `disableAllHooks`) | 15 | 3 |
| Qoder | 29 | 23 | 24 (+2 for prompt/agent verdict) | 4 |

---

## 1. Claude Code (2.1.x)

### A. Events

Matcher grammar: `*`, `""`, omitted = all; only letters, digits, `_`, `-`, space, `,`, `|` = exact list; anything else = unanchored JavaScript regex. Source: [hooks](https://code.claude.com/docs/en/hooks), fetched 2026-12-02.

| Event | Matcher matches | Blocks / changes | Grim canonical today |
|---|---|---|---|
| `SessionStart` | `startup`,`resume`,`clear`,`compact`,`fork` | context only (`additionalContext`, `initialUserMessage`, `sessionTitle`, `watchPaths`, `reloadSkills`) | SessionStart |
| `Setup` | `init`,`maintenance` | none | none |
| `UserPromptSubmit` | none | blocks prompt (exit 2 / `decision:block`); context | none |
| `UserPromptExpansion` | command name | blocks expansion | none |
| `PreSkillShellCommand` | `Bash`,`PowerShell` | blocks command | none |
| `PreToolUse` | tool name | allow/deny/ask/defer, rewrite input, context | PreToolUse |
| `PermissionRequest` | tool name | allow/deny via `decision` object; exit 2 not read | none |
| `PermissionDenied` | tool name | `retry:true` | none |
| `PostToolUse` | tool name | `decision:block`+`reason`, context, replace output | PostToolUse |
| `PostToolUseFailure` | tool name | context | none |
| `PostToolBatch` | none | stop loop before next model call | none |
| `Notification` | notification type (14 values) | none | none |
| `MessageDisplay` | none | `displayContent` (display only) | none |
| `SubagentStart` | agent type | context | none |
| `SubagentStop` | agent type | keep subagent running | none |
| `TaskCreated` | none | roll back creation | none |
| `TaskCompleted` | none | keep task open | none |
| `Stop` | none | prevents stopping (`decision:block`+`reason`, exit 2); `additionalContext` | Stop |
| `StopFailure` | error type (11 values) | none (only `terminalSequence`) | none |
| `TeammateIdle` | none | keep teammate working | none |
| `InstructionsLoaded` | 5 load reasons | none | none |
| `ConfigChange` | 6 sources | blocks change (not `policy_settings`) | none |
| `CwdChanged` | none | none | none |
| `DirectoryAdded` | `slash_command`,`register_repo_root` | none | none |
| `FileChanged` | literal filenames `a\|b` | none | none |
| `WorktreeCreate` | none | non-zero exit fails; stdout path | none |
| `WorktreeRemove` | none | non-zero exit fails | none |
| `PreCompact` | `manual`,`auto` | blocks (exit 2 / `decision:block`); stdout = compaction instructions | none |
| `PostCompact` | `manual`,`auto` | none | none |
| `PreModelSwitch` | canonical model name | allow/deny/ask, `decision:block` | none |
| `PostModelSwitch` | canonical model name | context | none |
| `Elicitation` | MCP server name | accept/decline/cancel | none |
| `ElicitationResult` | MCP server name | override response | none |
| `SessionEnd` | `clear`,`resume`,`logout`,`prompt_input_exit`,`other` | none | none |

### B. Registration fields

Source: same page. Scope files: `~/.claude/settings.json` (global), `.claude/settings.json` (project tracked), `.claude/settings.local.json` (project untracked), managed policy, plugin `hooks/hooks.json`, skill and subagent frontmatter. Cloud sessions do not read the local user file. No approval hash (Codex-only column).

| Field | Applies | Default / note |
|---|---|---|
| `matcher` (group) | group | see A |
| `hooks` (group) | group | array of handlers |
| `type` | all | `command`,`http`,`mcp_tool`,`prompt`,`agent` |
| `if` | all | permission-rule syntax; only on PreToolUse, PostToolUse, PostToolUseFailure, PermissionRequest, PermissionDenied, PreSkillShellCommand; on other events a hook with `if` **never runs** |
| `timeout` | all | seconds; 600 command/http/mcp_tool, 30 prompt, 60 agent; 30 on UserPromptSubmit/PreModelSwitch/PostModelSwitch; 10 on MessageDisplay |
| `statusMessage` | all | spinner text |
| `once` | all | honoured only in skill frontmatter |
| `command` | command | shell string, or executable when `args` set |
| `args` | command | argv; exec form, no shell |
| `async` | command | background, timeout not enforced |
| `asyncRewake` | command | background; wakes on exit 2 |
| `shell` | command | `bash`/`powershell`; ignored with `args` |
| `onFailure` | command, http (v2.1.295+), mcp_tool (v2.1.328+) | `continue`/`block`; no effect on Stop, SubagentStop, TaskCompleted, TeammateIdle or background hooks |
| `url`,`headers`,`allowedEnvVars` | http | headers interpolate `$VAR` only if listed in `allowedEnvVars` |
| `server`,`tool`,`input` | mcp_tool | `input` strings take `${path}` substitution |
| `prompt`,`model` | prompt, agent | `$ARGUMENTS` replaced by hook input |
| `continueOnBlock` | prompt | default false; agent has none |

`env`, `cwd`: not documented for Claude handlers (do not assume). Marker unknown keys: dropped on a settings rewrite ([anthropics/claude-code#88113](https://github.com/anthropics/claude-code/issues/88113), local watchlist, 2026-11-30).

### C. Response fields

Universal (command and http, exit 0): `continue` (false stops everything; does not block a PreToolUse call), `stopReason`, `suppressOutput` (no effect), `systemMessage` (user warning), `terminalSequence` (OSC 0/1/2/9/99/777 and BEL only).

| Event | Fields |
|---|---|
| PreToolUse | `hookSpecificOutput`: `permissionDecision` allow/deny/ask/**defer**, `permissionDecisionReason`, `updatedInput` (full replace), `additionalContext` (ignored for defer). Precedence deny > defer > ask > allow. Deprecated top-level `decision` approve/block, `reason` |
| PermissionRequest | `hookSpecificOutput.decision`: `behavior` allow/deny, `updatedInput`, `updatedPermissions` (allow), `message`, `interrupt` (deny) |
| PostToolUse | top-level `decision:"block"`+`reason`; `hookSpecificOutput`: `additionalContext`, `classifierContext` (v2.1.236+, 2000 chars), `updatedToolOutput` (must match tool schema), `updatedMCPToolOutput` (MCP only) |
| Stop, SubagentStop | `decision:"block"`+`reason` (required), `hookSpecificOutput.additionalContext` (hookEventName `Stop`/`SubagentStop`) |
| UserPromptSubmit | `decision:"block"`, `reason`, `additionalContext`, `sessionTitle`, `suppressOriginalPrompt` |
| SessionStart / SubagentStart / PostModelSwitch | `additionalContext`; SessionStart also `initialUserMessage` (`-p` only), `sessionTitle`, `watchPaths`, `reloadSkills` |
| PreModelSwitch, PreSkillShellCommand | `permissionDecision`+reason, or top-level `decision`; no `defer`/`updatedInput` |
| PermissionDenied | `retry:true` |
| Elicitation / ElicitationResult | `action` accept/decline/cancel, `content` |
| WorktreeCreate | command prints path; http `hookSpecificOutput.worktreePath` |
| PostToolBatch | `additionalContext`, `decision:block` or `continue:false` |
| TaskCreated, TaskCompleted, TeammateIdle, PreCompact | `decision:"block"`+`reason`; `continue:false`+`stopReason` on TaskCompleted/TeammateIdle |
| MessageDisplay | `displayContent` |
| prompt / agent verdict | `{ok, reason, impossible}` (`ok:false` on Stop feeds reason back; `impossible:true` ends the turn) |

`hookSpecificOutput.hookEventName` must echo the firing event. Exit codes: 0 parse stdout; 2 blocks only where the A column says so (full per-event table in source); other non-zero = non-blocking error unless `onFailure:block`.

### D. Handler types

| Type | Declared as | Reached by grim today |
|---|---|---|
| `command` | `{type,command,args?,shell?}` | yes (launcher) |
| `http` | `{type,url,headers?,allowedEnvVars?}` | no |
| `mcp_tool` | `{type,server,tool,input?}` | no |
| `prompt` | `{type,prompt,model?}` | no |
| `agent` | `{type,prompt,model?}` ("experimental") | no |

---

## 2. OpenAI Codex CLI (0.173.0, 2026-12-02)

### A. Events

Sources: [hooks docs](https://learn.chatgpt.com/docs/hooks) (308 from developers.openai.com/codex/hooks), fetched 2026-12-02.

| Event | Matcher | Blocks / changes | Grim canonical |
|---|---|---|---|
| `SessionStart` | `startup`,`resume`,`clear`,`compact`,`fork` | context; `continue:false` only after root compaction | SessionStart |
| `SessionEnd` | `other` only | advisory | none |
| `SubagentStart` | subagent type | context | none |
| `PreToolUse` | tool name (`Bash`, `apply_patch`/`Edit`/`Write`, `mcp__s__t`, function names) | deny, rewrite input, context | PreToolUse |
| `PermissionRequest` | tool name | allow/deny; no rewrite | none (native-only, reached by `codex.event`) |
| `PostToolUse` | tool name | replace result with feedback; cannot undo | PostToolUse |
| `PreModelRequest`, `PostModelRequest` | not supported | diagnostic only | none |
| `PreCompact`, `PostCompact` | `manual`,`auto` | `continue:false` | none |
| `UserPromptSubmit` | not supported | block, context | none |
| `SubagentStop` | subagent type | force continuation | none |
| `Stop` | not supported | force continuation | Stop |
| `Interrupt` | not supported | cannot prevent | none |

Hosted tools (e.g. WebSearch) fire no tool hooks; `write_stdin` has none.

### B. Registration fields

Scope files: system `/etc/codex/hooks.json` (Windows `%ProgramData%\OpenAI\Codex\hooks.json`); user `$CODEX_HOME/hooks.json`; trusted project `.codex/hooks.json` (loaded only from trusted layers); inline `[hooks]` in `config.toml` in any of those dirs; plugin `hooks/hooks.json` or manifest `hooks`; managed `[hooks]` in `requirements.toml`. A layer with both `hooks.json` and `config.toml` hooks loads both with a startup warning. `[features] hooks=false` disables; `allow_managed_hooks_only` drops everything non-managed.

| Field | Note | In approval hash |
|---|---|---|
| `matcher` | group | yes (local research, source-verified Aug 2026; unverified at 0.173) |
| event name | key | yes (same) |
| `type` | `command` or `mcp_tool`; `prompt`/`agent` parsed and skipped | yes (normalised handler) |
| `command` | shell, run via `$SHELL -lc`, cwd = session cwd | yes |
| `commandWindows` / `command_windows` | Windows override | unverified (normalisation resolves the OS form first, per local) |
| `server`,`tool`,`input` | mcp_tool; `input` templates `${field.path}` | unverified |
| `timeout` | seconds, default 600; SessionEnd/Interrupt default 1, max 3 | yes (default filled before hash) |
| `statusMessage` | text | yes |
| `async` | command only, default false; max 8 concurrent | yes |
| `additionalContextLimit` | tokens, default 2500, `0` = full | yes |
| `onFailure` | `block` on sync command and MCP hooks; added 0.173.0 ([release](https://github.com/openai/codex/releases)); not yet on the docs page | unverified |

Hash excludes source path, sibling hooks and indices; the persisted trust record is keyed positionally `source:event:group_index:handler_index` (local, Aug 2026, unverified at 0.173). Plugin hooks re-prompt when a bundled script changes. `--dangerously-bypass-hook-trust` skips persisted trust for one invocation; `/hooks` reviews.

### C. Response fields

Parser read from source: [output_parser.rs @ rust-v0.173.0](https://github.com/openai/codex/blob/rust-v0.173.0/codex-rs/hooks/src/engine/output_parser.rs).

| Field | Events | Effect at 0.173.0 |
|---|---|---|
| `continue`, `stopReason` | SessionStart, PreCompact, PostCompact, UserPromptSubmit, SubagentStop, Stop, PostToolUse (parsed on SubagentStart) | `false` stops; **PreToolUse and PermissionRequest reject `continue:false` and `stopReason`** as unsupported |
| `systemMessage` | all but Pre/PostModelRequest | warning |
| `suppressOutput` | parsed, not implemented | **a true value fails the hook** on PreToolUse, PostToolUse, PermissionRequest |
| `decision` `"block"` | PreToolUse (legacy), PostToolUse, UserPromptSubmit, SubagentStop, Stop | `reason` must be non-empty or the hook run is invalid |
| `decision` `"approve"` | PreToolUse | unsupported, invalid |
| `reason` | with `decision` | on Stop becomes the continuation prompt; `reason` without `decision` on PostToolUse is invalid |
| `hookSpecificOutput.hookEventName` | all | must match |
| `...permissionDecision` | PreToolUse | `deny` blocks and **requires non-empty `permissionDecisionReason`**; `allow` valid **only with `updatedInput`**; `ask` unsupported; `updatedInput` without `allow` invalid; `permissionDecisionReason` without decision invalid |
| `...permissionDecisionReason` | PreToolUse | reason for deny |
| `...additionalContext` | SessionStart, SubagentStart, PreToolUse, PostToolUse, UserPromptSubmit | developer context, spills to disk over limit |
| `...updatedInput` | PreToolUse | bash/apply_patch need string `command`; MCP/function tools take an arguments object |
| `...decision.behavior`, `.message` | PermissionRequest | allow / deny |
| `updatedInput`, `updatedPermissions`, `interrupt` | PermissionRequest | reserved, fail closed |
| `updatedMCPToolOutput` | PostToolUse | parsed, unsupported, fails the hook |

When `hookSpecificOutput` carries `permissionDecision`, `permissionReason` or `updatedInput`, the nested form is used and the legacy `decision`/`reason` are not validated and not read. Exit codes: 0 plus JSON parsed; 0 plus plain text becomes context only for SessionStart, UserPromptSubmit, PreCompact/PostCompact (ignored), SubagentStart; **plain text is invalid for Stop, SubagentStop, Interrupt**; 2 blocks (reason from stderr) for PreToolUse, PostToolUse, UserPromptSubmit, SubagentStop, Stop. A hook marked Failed is non-blocking unless `onFailure:block` (source: `apply_failure_policy`).

### D. Handler types

| Type | Status | Declared as |
|---|---|---|
| `command` | live | `{type,command,timeout?,async?,statusMessage?,additionalContextLimit?}` |
| `mcp_tool` | live, existing connected servers only, synchronous, errors do not block | `{type,server,tool,input?}` |
| `prompt`, `agent` | parsed, skipped | n/a (mechanical reason: vendor skips them) |

---

## 3. GitHub Copilot CLI (1.0.119, 2026-12-02)

### A. Events

Sources: [hooks reference](https://docs.github.com/en/copilot/reference/hooks-reference), [changelog](https://github.com/github/copilot-cli/blob/main/changelog.md), both fetched 2026-12-02. Matchers are regexes wrapped `^(?:PATTERN)$`, an invalid regex skips the entry.

| Event (native / alias) | Matcher field | Blocks / changes | Grim canonical |
|---|---|---|---|
| `sessionStart` / `SessionStart` | none | `additionalContext` | SessionStart |
| `sessionEnd` / `SessionEnd` | none | none | none |
| `userPromptSubmitted` / `UserPromptSubmit` | none | `modifiedPrompt` (SDK only, dropped for file hooks) | none |
| `userPromptTransformed` (no alias) | none | `modifiedTransformedPrompt` | none |
| `preToolUse` / `PreToolUse` | `toolName` | allow/deny/ask, modify args | PreToolUse |
| `permissionRequest` / `PermissionRequest` | `toolName` | allow/deny, short-circuits | none |
| `postToolUse` / `PostToolUse` | `toolName` | replace result, context | PostToolUse |
| `postToolUseFailure` / `PostToolUseFailure` | none | context | none |
| `agentStop` / `Stop` | none | force another turn | Stop |
| `subagentStart` (no alias) | `agentName` | context | none |
| `subagentStop` / `SubagentStop` | none | block, `modifiedResponse` | none |
| `preCompact` / `PreCompact` | `trigger` | none | none |
| `notification` (no alias) | `notification_type` | context | none |
| `errorOccurred` / `ErrorOccurred` | none | none | none |

Cloud agent ignores `permissionRequest`, `notification`; `ask` becomes `deny` there and in CLI autopilot. Grim excludes the cloud agent by design (local watchlist D7). Older changelog also lists a `preMcpToolCall` hook (1.0.51, provider-level) that the 1.0.119 reference page no longer lists: unverified.

### B. Registration fields

Scope files: policy `/etc/github-copilot/policy.d/*.json` (+ Windows ProgramData and `HKLM` registry), user `~/.copilot/hooks/*.json` or `$COPILOT_HOME/hooks/`, inline `hooks` in `~/.copilot/settings.json`, project `.github/hooks/*.json` (CLI and cloud, tracked), `.github/copilot/settings.json` (tracked) and `settings.local.json` (untracked), `.claude/settings.json` and `.claude/settings.local.json` (compat read; local probe 1.0.117 says the user-level `~/.claude/settings.json` is not read), plugin `hooks.json`, agent frontmatter (CLI only). Load order policy, user, project, plugin; all matches run. File keys: `version: 1` required, `disableAllHooks` (does not disable policy hooks).

| Field | Note |
|---|---|
| `type` | `command` (default), `http`, `prompt` |
| `matcher` | see A |
| `bash`,`powershell` | OS-specific shell; powershell ignored in cloud |
| `command` | cross-platform fallback copied to the two above |
| `exec`,`args` | CLI only, no shell; do not mix with shell fields |
| `cwd` | relative to repo root or absolute |
| `env` | with expansion |
| `timeoutSec` | seconds, default 30, wins over `timeout` |
| `timeout` | alias, used only when `timeoutSec` absent |
| `windows`,`linux`,`osx` | per-platform overrides, agent-scoped hooks only |
| `url`,`headers`,`allowedEnvVars` | http; `https` required for preToolUse/permissionRequest and whenever `allowedEnvVars` is set; plain http only for localhost with `COPILOT_HOOK_ALLOW_LOCALHOST=1` |
| `prompt` | prompt handler; valid only on `sessionStart`, CLI, new interactive sessions |

No `once`, `statusMessage`, `async` or `if` on the reference page. Env: `COPILOT_HOOK_DIR` (1.0.117), `COPILOT_PLUGIN_ROOT`. Folder trust gates repository hooks; plugin hooks run in untrusted folders (1.0.118).

### C. Response fields (all flat)

| Event | Fields |
|---|---|
| `sessionStart` | `additionalContext` |
| `userPromptSubmitted` | `modifiedPrompt` |
| `userPromptTransformed` | `modifiedTransformedPrompt` |
| `preToolUse` | `permissionDecision` allow/deny/ask, `permissionDecisionReason` (required for deny), `modifiedArgs` (full replace; `null` leaves unchanged since 1.0.107); `updatedInput` also honoured since 1.0.24 per changelog (not on the reference page) |
| `postToolUse` | `modifiedResult` (`resultType:"success"`,`textResultForLlm`), `additionalContext` (combined cap 10 KB) |
| `postToolUseFailure`, `notification`, `subagentStart` | `additionalContext` |
| `agentStop` | `decision` block/allow, `reason` |
| `subagentStop` | `decision`,`reason`,`modifiedResponse` |
| `permissionRequest` | `behavior` allow/deny, `message`, `interrupt` (flat, unlike Claude's nested `decision.behavior`) |
| `sessionEnd`, `preCompact`, `errorOccurred` | none |

Docs say output names are the same for both casing dialects; only the **stdin** differs (camelCase: `sessionId`,`toolName`,`toolArgs`, epoch-ms timestamp; PascalCase: snake_case, ISO timestamp, `hook_event_name`, Claude tool names such as `Bash`). Exit codes: 0 parse; 2 = warning, but deny for preToolUse/permissionRequest (even if stdout allows); other non-zero = skipped fail-open, except preToolUse which fails closed; timeout fail-open for every event including preToolUse. CLI progress lines `{"type":"progress",...}` are stripped before parse.

### D. Handler types

| Type | Declared as |
|---|---|
| `command` | `{type,bash/powershell/command or exec+args,cwd?,env?,timeoutSec?}` |
| `http` | `{type,url,headers?,allowedEnvVars?,timeoutSec?}` |
| `prompt` | `{type,prompt}` sessionStart only |
| mcp tool, agent | not documented (agent-scoped hooks take command/http only) |

---

## 4. Qoder CLI (docs current 2026-12-02; local CLI observed 1.1.64 and 1.1.102 "Not logged in")

### A. Events

Source: [CLI hooks](https://docs.qoder.com/cli/hooks.md) (raw page, fetched 2026-12-02). This page differs from the IDE page ([extensions/hooks](https://docs.qoder.com/extensions/hooks)) that the Sept research read (12 events, command/http only). Qoder CN CLI (`~/.qoder-cn`) is a separate product, out of scope.

| Event | Matcher matches | exit 2 blocks | Grim canonical |
|---|---|---|---|
| `SessionStart` | `startup`,`resume`,`clear`,`compact`,`new` | no | SessionStart |
| `SessionEnd` | `clear`,`resume`,`logout`,`prompt_input_exit`,`bypass_permissions_disabled`,`other` | no | none |
| `UserPromptSubmit` | none | yes | none |
| `PreToolUse` | tool name (incl. `mcp__server__tool`) | yes | PreToolUse |
| `PostToolUse` | tool name | no | PostToolUse |
| `PostToolUseFailure` | tool name | no | none |
| `PermissionRequest` | tool name | no (JSON `decision`) | none |
| `PermissionDenied` | tool name | no (`retry`) | none |
| `Stop` | none | **yes** | Stop |
| `StopFailure` | `error_type` | no | none |
| `SubagentStart` | agent type | no | none |
| `SubagentStop` | agent type | yes | none |
| `PreCompact` | `trigger` | yes | none |
| `PostCompact` | `trigger` | no | none |
| `PreModelSwitch`, `PostModelSwitch` | destination model | no (pre is notification-only) | none |
| `Notification` | `notification_type` | no | none |
| `InstructionsLoaded` | `load_reason` | no | none |
| `ConfigChange` | `source` (user/project/local/policy settings, skills, agents) | yes (not policy) | none |
| `CwdChanged` | none | no | none |
| `FileChanged` | file basename | no | none |
| `WorktreeCreate` | none | non-zero fails | none |
| `WorktreeRemove` | none | no | none |
| `Elicitation`, `ElicitationResult` | MCP server name | yes | none |

Overview table lists 24 rows; the page's own heading says 29 (adds `Setup`, `TaskCreated`, `TaskCompleted`, `TeammateIdle`, `PreModelSwitch`/`PostModelSwitch` counted once each above; exact split of the 5 not in the overview table is unverified). Use 29 as the vendor-stated count.

### B. Registration fields

Scope files (all three loaded and merged): `~/.qoder/settings.json` (global, relocated by `QODER_CONFIG_DIR`, live-confirmed 1.1.64), `<project>/.qoder/settings.json` (tracked), `<project>/.qoder/settings.local.json` (untracked). Project and local apply only in a trusted cwd ([settings](https://docs.qoder.com/cli/settings.md), 2026-11-16). Plugin `hooks/hooks.json`. No approval hash.

| Field | Level | Note |
|---|---|---|
| `matcher` | group | omitted/`*` all, exact, `\|` list, regex |
| `hooks` | group | array |
| `async` | group or entry | entry overrides group |
| `type` | entry | `command`,`http`,`prompt`,`agent` |
| `command` | command | shell string, or executable with `args` |
| `args` | command | argv, exec form (documented now; never probed live) |
| `timeout` | entry | seconds; default 600 command/http, 30 prompt, 60 agent |
| `shell` | command | `bash`/`powershell`; ignored with `args` |
| `env` | command | merged env |
| `if` | entry | `"Tool"` or `"Tool(glob)"` |
| `asyncRewake`,`rewakeMessage`,`rewakeSummary` | command | background, wake on exit 2 |
| `once` | entry | session-scoped hooks only |
| `statusMessage` | entry | spinner text |
| `name` | entry | named on the overview page only |
| `url`,`headers`,`allowedEnvVars` | http | `${ENV}` interpolation; all env allowed when allow-list omitted |
| `prompt`,`model` | prompt/agent | `$ARGUMENTS` for agent |
| `tools`,`maxTurns` | agent | maxTurns default 50 |

Env exported to hooks: `QODER_PROJECT_DIR`, `QODER_PLUGIN_ROOT`, `QODER_PLUGIN_DATA`.

### C. Response fields

Common (exit 0 + JSON): `continue`, `stopReason`, `suppressOutput`, `systemMessage` (user only, not model), `decision` (`"allow"`/`"deny"`; `deny` equals exit 2; `ask` only via PreToolUse `permissionDecision`), `reason`, `hookSpecificOutput` (must carry `hookEventName` or the whole output is rejected). SDK page: `continue:false` effective only on PreToolUse, PostToolUse, PostToolUseFailure, UserPromptSubmit, Stop, SubagentStop; conflicting hook decisions: deny/block wins; Japanese SDK page also names `decision:"block"`+`reason` ([sdk hooks](https://docs.qoder.com/en/cli/sdk/hooks), search snippet only: unverified).

| Event | `hookSpecificOutput` fields |
|---|---|
| PreToolUse | `permissionDecision` allow/deny/ask (wins over top-level), `permissionDecisionReason`, `updatedInput`, `additionalContext` |
| PostToolUse | `updatedToolOutput` (any tool), `updatedMCPToolOutput` (MCP, lower priority), `additionalContext` |
| PermissionRequest | `decision` object: `behavior` allow/deny, `updatedInput`, `updatedPermissions`, `message`, `interrupt` (CLI nested form; IDE differs) |
| SessionStart, SubagentStart, PostToolUseFailure, PostModelSwitch, Notification | `additionalContext`; SessionStart also `sessionTitle` is on UserPromptSubmit instead |
| UserPromptSubmit | `additionalContext`, `sessionTitle`; exit 2 rejects |
| Stop, SubagentStop | `clearContext:true`; block by exit 2 (stderr becomes a message, agent continues) |
| PermissionDenied | `retry:true` |
| CwdChanged, FileChanged | `additionalContext`, `watchPaths` |
| Elicitation, ElicitationResult | `action`, `content` |
| prompt / agent verdict | `{ok, reason}` |

Exit codes: 0 parse; 2 block where the A column says yes, stderr to the agent; other = non-blocking, stdout ignored (fail-open).

### D. Handler types

| Type | Declared as |
|---|---|
| `command` | `{type,command,args?,shell?,env?}` |
| `http` | `{type,url,headers?,allowedEnvVars?}`; response must be a JSON hook output |
| `prompt` | `{type,prompt,model?}`; returns `{ok,reason}`, isolated session |
| `agent` | `{type,prompt,tools?,maxTurns?,model?}`; StructuredOutput `{ok,reason?}` |
| mcp tool | not documented |

---

## Disagreements with local research and `projection.rs`

| # | Where | Local says | Current vendor says | Source |
|---|---|---|---|---|
| 1 | Codex PreToolUse deny reason (#418) | `reason` column = top-level `reason`; `permissionDecisionReason` absent from the row | Nested form is selected whenever `permissionDecision` is present; deny needs non-empty `hookSpecificOutput.permissionDecisionReason`, else the hook run is invalid and **does not block**. Top-level `reason` is ignored on that branch | output_parser.rs @ 0.173.0 |
| 2 | Codex PreToolUse allow/ask tokens | `approve`/`allow`/`ask` written; "honours neither half alone" | `decision:approve` unsupported; nested `allow` valid only with `updatedInput`; nested `ask` unsupported; the nested pair alone is sufficient for deny, the legacy pair alone works for `block`+reason | same; hooks docs |
| 3 | Codex PostToolUse | `updatedMCPToolOutput` "native-only, not a mutation target" | parsed but unsupported; **fails the hook**. No passthrough can reach it: mechanical reason. `continue:false`/`suppressOutput` also rejected on PreToolUse | same |
| 4 | Codex surface | Aug research: fewer events, command only | 14 events (new `SessionEnd`,`SubagentStart`,`Pre/PostModelRequest`,`Pre/PostCompact`,`SubagentStop`,`Interrupt`), `mcp_tool` handler, `onFailure`, `additionalContextLimit`, `commandWindows`, `--dangerously-bypass-hook-trust` | hooks docs; 0.173.0 release |
| 5 | Codex untrusted hook | watchlist: skipped silently, "verified by execution" | docs: startup warning pointing to `/hooks`; Nov refresh left this half unreverified | hooks docs; `research_upstream_codex_20261116.md` |
| 6 | Claude PostToolUse mutation | `mutation: None`; `updatedMCPToolOutput` only mentioned | `hookSpecificOutput.updatedToolOutput` works for any tool (and `classifierContext`); grim's `forbidden` set and mutator tier do not cover it | Claude hooks |
| 7 | Claude PreToolUse tokens | allow/deny/ask only | also `defer`; precedence deny > defer > ask > allow | Claude hooks |
| 8 | Claude handler/registration reach | command only | 5 handler types, `onFailure` (changes whether a failed launcher blocks), `if` (hook never runs off its six events), `allowedEnvVars`, `continueOnBlock` | Claude hooks |
| 9 | Copilot output dialect | PreToolUse row uses nested `hookSpecificOutput.permissionDecision`/`updatedInput` (live 1.0.88) | Reference documents flat fields only; `modifiedArgs` is the documented rewrite, `updatedInput` appears only in changelog 1.0.24. Local live probe and docs disagree: re-probe on 1.0.119 | hooks reference; changelog |
| 10 | Copilot casing (#433) | grim registers PascalCase everywhere for the Claude-shaped payload | 3 events have no alias (`subagentStart`,`notification`,`userPromptTransformed`): only camelCase, which flips stdin to camelCase fields. Stop's native name is `agentStop` (alias `Stop`). Output names identical in both dialects | hooks reference |
| 11 | Copilot handlers | command only | `http` (https only for pre-tool/permission), `prompt` (sessionStart only); no `once`/`statusMessage`/`async`/`if` | hooks reference |
| 12 | Copilot timeout | "preToolUse fails closed" | closed only on non-zero exit; a **timeout is fail-open even for preToolUse** | hooks reference |
| 13 | Qoder Stop verdict (#432) | `verdict: &[]` for Stop; schema (1.1.64) "echo alone" | CLI page: Stop blocks by exit 2; Stop `hookSpecificOutput` has `clearContext`; top-level `decision` is `"deny"` not `"block"` (SDK snippet says `block`) | CLI hooks page |
| 14 | Qoder PostToolUse | no verdict, no mutation | `updatedToolOutput`/`updatedMCPToolOutput` documented; exit 2 does not block | CLI hooks page |
| 15 | Qoder page identity | Sept research cites the IDE page (12 events, 30 s default) | CLI page: 29 events, `command`/`http`/`prompt`/`agent`, 600 s default, `args` exec form, `QODER_PROJECT_DIR` | CLI hooks page |
| 16 | Qoder exec form | "not probed, stays shell form" | documented: `args` set means no shell | CLI hooks page |

## Sources

- https://code.claude.com/docs/en/hooks (2026-12-02) — Claude events, handler fields, output fields, exit codes (chars 0-300000 of 301514, summariser).
- https://learn.chatgpt.com/docs/hooks (2026-12-02; redirect from developers.openai.com/codex/hooks) — Codex events, fields, files, output, trust.
- https://raw.githubusercontent.com/openai/codex/rust-v0.173.0/codex-rs/hooks/src/engine/output_parser.rs (2026-12-02) — Codex PreToolUse/PostToolUse parser, deny reason, unsupported values.
- https://raw.githubusercontent.com/openai/codex/rust-v0.173.0/codex-rs/hooks/src/events/pre_tool_use.rs — failure policy (read in part).
- https://github.com/openai/codex/releases (API read, 2026-12-02) — 0.173.0 `onFailure`.
- https://docs.github.com/en/copilot/reference/hooks-reference (2026-12-02) — Copilot events, fields, output, exit codes, stdin dialects.
- https://github.com/github/copilot-cli/blob/main/changelog.md (raw, 2026-12-02) — 1.0.119 head; 1.0.24 `updatedInput`, 1.0.107 `modifiedArgs:null`.
- https://docs.qoder.com/cli/hooks.md (2026-12-02) — Qoder CLI full hooks page; https://docs.qoder.com/cli/hooks-reference — index page only.
- https://docs.qoder.com/cli/settings.md (via `research_upstream_qoder_20261116.md`) — project/local trust gating.
- Local: `research_hooks_codex_surface.md` (2026-08-14), `research_hooks_qoder_copilot_schemas.md` (2026-09-28), `research_upstream_{codex,copilot,qoder}_20261116.md`, `.agents/upstream-watchlist.md` hook rows, `crates/grimoire-hook-core/src/projection.rs`. Not re-read in full: `research_hooks_vendor_survey.md`, `research_hooks_upstream_2026-09.md`.

## Recommendation

Rows to probe live before a design choice hangs on them (docs or source cannot settle):

1. **Codex:** deny via nested `permissionDecision:"deny"`+`permissionDecisionReason` blocks at 0.173 (source says yes; execute once); `allow` without `updatedInput` reports a Failed hook but does not block; `onFailure:"block"` on a command hook, and whether it joins the approval hash; `mcp_tool` registration shape in `config.toml`; hash coverage of `statusMessage`/`timeout`/`onFailure`.
2. **Copilot (1.0.119):** nested `hookSpecificOutput.permissionDecision`/`updatedInput` versus flat fields under PascalCase and camelCase; `modifiedArgs` under camelCase; registration of `subagentStart`/`notification`/`userPromptTransformed` and the payload dialect they receive; `agentStop` versus alias `Stop`; `prompt` handler at sessionStart; `http` handler.
3. **Qoder (needs a logged-in `qodercli`):** whether any registration fires; Stop block by exit 2 and by `decision` `deny` versus `block`; `updatedInput` applies; `updatedToolOutput`; exec form `args`; `http`/`prompt`/`agent`; PascalCase event echo requirement per event.
4. **Claude:** `updatedToolOutput` on a built-in tool; `defer` in `-p`; `onFailure:"block"` against grim's launcher on a missing binary; `mcp_tool`, `prompt`, `agent` and `http` entries surviving a settings rewrite (the unknown-member strip, anthropics/claude-code#88113).
5. **Not worth a probe (mechanical reasons already clear):** Codex `prompt`/`agent` handlers (vendor skips), Codex `updatedMCPToolOutput` and PermissionRequest `updatedInput`/`updatedPermissions`/`interrupt` (vendor fails closed), Copilot MCP/agent handler (undocumented), Copilot cloud agent (D7 exclusion), Claude `once` outside skill frontmatter.
