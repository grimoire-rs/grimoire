# R-434 refresh: C-1702 cells vs current vendor docs (2026-12-02)

Verdicts: confirmed / corrected / unconfirmed. Sources are vendor docs fetched today; "doc" = the page named in the URL column.

## Kiro
| cell | plan says | source says | URL | verdict |
|---|---|---|---|---|
| file | `<kiro_root>/hooks/grimoire.json` own file | Project `.kiro/hooks/<id>.json`; global `~/.kiro/hooks/` (CLI V3 and IDE). Global and workspace run side by side | kiro.dev/docs/hooks/ ; kiro.dev/docs/cli/v3/hooks-migration/ | confirmed |
| KIRO_HOME relocates hooks | assumed (kiro_root) | No Kiro hooks page mentions KIRO_HOME | same | unconfirmed (stays an assumption, grim-side only) |
| shape | `{version:"v1", hooks:[{name,trigger,action:{type:"command",command},timeout,enabled}]}` | Identical; also optional `description`, `matcher`, `confirm` (Stop command only); action `type` is `command` or `agent` (`prompt`) | kiro.dev/docs/hooks/ | confirmed |
| trigger names | all four | CLI V3: `SessionStart`, `UserPromptSubmit`, `PreToolUse`, `PostToolUse`, `Stop`, `SubagentStop`, `SessionEnd`, `PreCompact`, `PostCompact`, `PermissionRequest` (3.4.0+), file/task triggers. `agentSpawn` is the 2.x name, alias of `SessionStart`. PascalCase | kiro.dev/docs/hooks/types/ | confirmed |
| timeout | seconds implied, never 0 | "Timeout in seconds for command actions (default: 60). `0` disables the timeout." | kiro.dev/docs/hooks/ | confirmed |
| matcher | matcher-less, launcher filters | Pre/PostToolUse: exact tool id, category (`read write shell web spec subagent`), `@mcp`/`@<server>` selectors, regex, `*`/`?` globs in JSON files. Crew page says glob. No single grammar | hooks/types ; cli/v3/hooks-migration | confirmed ambiguous, matcher-less is right |
| exit codes | exit 2 only blocks | Actions page: exit 0 stdout added to agent context; "any other exit code": stderr to agent; Pre Tool Use non-zero blocks, Prompt Submit non-zero blocks. Types page (V3): exit 2 blocks PreToolUse/UserPromptSubmit, others warn. Crew page: any non-zero, timeout or crash blocks PreToolUse (fails closed) | kiro.dev/docs/hooks/actions/ ; hooks/types/ ; crew/capabilities/hooks/ | corrected: docs conflict on whether non-2 non-zero blocks Pre; launcher failure may block Kiro Pre |
| stdout | Pre, Post, SessionStart plain context | Actions page: stdout on exit 0 added to context (no per-trigger limit). V3 types page: Agent Spawn/SessionStart exit 0 stdout to context; per-trigger stdout for Pre/Post "not described". Crew page: stdout to context only for AgentSpawn, UserPromptSubmit | same | unconfirmed for Pre and Post (SessionStart confirmed) |
| JSON answer | none ("declined") | CLI V3 3.4.0+ / IDE 1.4.236+: PreToolUse accepts `hookSpecificOutput.updatedInput` (replaces whole tool input); `permissionDecision`/`permissionDecisionReason` named for Pre, values undocumented; `Stop`/`SubagentStop` accept `{"decision":"block","reason"}`; PermissionRequest `hookSpecificOutput.decision {behavior:allow|deny,message}` | hooks/types/ | corrected: a JSON path exists for Pre mutator (version-gated) and Stop; DD-20 premise "no JSON answer" is stale |
| askAgent | question | No `askAgent`; equivalent is action `type:"agent"` with `prompt`; command actions are separate. IDE/CLI both list it | hooks/ | confirmed absent (grim uses command only) |
| stdin bug #7375 | IDE delivers `{}` | Kiro issue 7375 "IDE preToolUse runCommand hooks receive empty toolArgs, CLI passes full context, IDE passes {}": state **closed** 2026-04-15 (via gh api). Types page: IDE Prompt Submit prompt is env `USER_PROMPT`, not stdin | github.com/kirodotdev/Kiro/issues/7375 | corrected: closed, docs still state prompt-by-env for IDE |

## Antigravity
| cell | plan says | source says | URL | verdict |
|---|---|---|---|---|
| file | `~/.gemini/config/hooks.json`, map key `grimoire` | CLI: `.agents/hooks.json` (project), `~/.gemini/config/hooks.json` (global), plugin `hooks.json`. `~/.gemini/antigravity-cli/settings.json` hooks NOT loaded. Top-level map hook-name -> definition; definition has `enabled` (default true) plus event keys | antigravity.google/docs/hooks.md | confirmed |
| events | Pre/Post/Stop; SessionStart unsupported | Six: `SessionStart`, `PreToolUse`, `PostToolUse`, `PreInvocation`, `PostInvocation`, `Stop`. SessionStart exists (stdout `injectSteps`, shape not given) | same | corrected: SessionStart is native; plan's `EventUnsupported` is a grim choice, the reason "schema undocumented" holds for `injectSteps` only |
| shape | `{<Event>:[group]}` | PreToolUse/PostToolUse: `[{matcher, hooks:[handler]}]`. SessionStart/PreInvocation/PostInvocation/Stop: handler list directly (no group) | same | corrected: Stop takes a flat handler list, not a group |
| handler | command | `type` (optional, only `"command"`), `command` (required), `timeout` | same | confirmed |
| timeout | none unless unit confirmed | `timeout` integer **seconds**, default **30** | same | corrected: unit confirmed, key may be emitted (seconds) |
| Pre response | `decision` allow/deny/ask + reason | `decision` (required) tokens `allow`, `auto_approve`, `deny`, `ask`, `force_ask`, `deny_unless_prior_grant`; also `reason`, `overwrite`, `permissionOverrides` | same | confirmed; `overwrite` unexplained, see mutator |
| mutator | declined (no field) | PreToolUse has `overwrite` field, semantics not in fetched text | same | unconfirmed: possible mutator, undocumented shape; decline stays safe |
| Post | declined | PostToolUse stdout is empty object `{}` | same | confirmed |
| Stop | `{deny:"continue"}`+reason | `decision` required; "continue" re-enters loop (reason injected as system message); any other value allows the stop. `continuationActive` stdin field guards loops (true when executionNum>0) | same | confirmed |
| exit codes | undocumented | not covered on the page | same | unconfirmed |
| matcher | - | regex on tool name; `""`/`"*"` all; Pre/Post only | same | confirmed |

## Droid
| cell | plan says | source says | URL | verdict |
|---|---|---|---|---|
| file | `~/.factory/settings.json` `hooks` | User `~/.factory/`; per directory precedence: `settings.local.json` (under `hooks` key) > `hooks.json` (keyed by event) > `settings.json` (`hooks` key). Also project, folder, org, `--settings` levels | docs.factory.com/reference/hooks-reference | confirmed; `settings.local.json` DOES honour `hooks` (corrects the "unproven" research note) |
| factory#3 | open bug, hooks.json never read | Still open, last activity 2026-08-03, 1 comment (gh api). `hooks.json` regression since 0.180.0; `settings.json` hooks key fires | github.com/Factory-AI/factory/issues/3 | confirmed open. Docs' precedence text means a user `hooks.json`, if honoured, may outrank grim's `settings.json` entry: unconfirmed whether levels merge |
| events | Pre/Post/SessionStart/Stop | Nine: `PreToolUse`, `PostToolUse`, `UserPromptSubmit`, `Notification`, `Stop`, `SubagentStop`, `PreCompact`, `SessionStart`, `SessionEnd` | reference page | confirmed |
| Pre verdict | `hookSpecificOutput.permissionDecision`+Reason | `permissionDecision` allow/deny/ask | same | confirmed |
| Post/Stop | `decision:block`+`reason` | Post: sends reason back after the tool ran. Stop: `decision:"block"` asks Droid to keep going | same | confirmed |
| mutator | Pre `updatedInput` | "sets the tool parameters it names before the tool runs"; omitted params keep original (a merge) | same | confirmed |
| context | Pre, Post, SessionStart `additionalContext` | Appended on `UserPromptSubmit`, added on `SessionStart`. "`additionalContext` from a `PreToolUse` hook does not reach the model." PostToolUse not stated | same | **corrected**: drop Pre; Post unconfirmed |
| exit | - | 0 success; 2 blocks (stderr reason); other non-zero with plain/empty stdout is non-blocking | same | new fact |
| timeout | - | seconds, 1 to 2147483, default 60 | same | new fact |

## Cursor
Note: `cursor.com/docs/hooks` and `/docs/agent/hooks` both 308-redirect to `docs.grok.com/build/agents-window/hooks` (page titled "Agents Window hooks", paths `.cursor/hooks.json`). Treated as the current Cursor spec; the redirect target is a different host than the Cursor domain, so re-check against Cursor's own site if a source repo exists.
| cell | plan says | source says | URL | verdict |
|---|---|---|---|---|
| file | `~/.cursor/hooks.json {version:1, hooks:{event:[el]}}` | User `~/.cursor/hooks.json`, project `.cursor/hooks.json`, enterprise MDM, team, plugins. `version` 1; element requires `command`, optional `type`, `timeout`, `loop_limit`, `failClosed`, `matcher` | docs.grok.com/build/agents-window/hooks | confirmed |
| events | preToolUse/postToolUse/sessionStart/stop | camelCase: `sessionStart sessionEnd preToolUse postToolUse postToolUseFailure subagentStart subagentStop beforeShellExecution afterShellExecution beforeMCPExecution afterMCPExecution beforeReadFile afterFileEdit beforeSubmitPrompt preCompact stop afterAgentResponse afterAgentThought` + tab `beforeTabFileRead afterTabFileEdit` + `workspaceOpen` | same | confirmed |
| Pre verdict | `permission` `{allow,deny,ask:None}`; reason `agent_message`,`user_message` | preToolUse fields `permission user_message agent_message updated_input`. `ask` accepted by schema "but not enforced" at preToolUse. Exit 2 = deny | same | confirmed |
| mutator | Pre `updated_input` | preToolUse only | same | confirmed |
| context | Post, SessionStart `additional_context` | postToolUse (+ `updated_mcp_tool_output`, MCP only), postToolUseFailure, sessionStart (+ `env`) | same | confirmed |
| Post, Stop verdict | declined | postToolUse has no verdict; stop has only `followup_message` | same | confirmed |
| failClosed | true on gatekeepers | default false. When true: crash, timeout, non-zero except 2, empty output all block. Permission hooks: invalid JSON blocks regardless | same | confirmed |
| matcher | in element | regex; `""`/`"*"` all; target per event (preToolUse: tool type `Shell Read Write Grep Delete Task MCP:<name>`; stop: `Stop`; sessionStart not listed) | same | confirmed |
| timeout | - | seconds, platform default | same | new fact |

## Junie
| cell | plan says | source says | URL | verdict |
|---|---|---|---|---|
| file | `<junie_root>/config.json` `hooks` | `hooks` object in user `~/.junie/config.json` or file passed with `--config-location`. Project `.junie/config.json` ignored unless passed explicitly. Junie Home: `JUNIE_HOME` "Overrides the default `~/.junie`"; page does not say config.json follows it | junie.jetbrains.com/docs/junie-cli-hooks.html ; /docs/environment-variables.html | confirmed; JUNIE_HOME-for-config unconfirmed by name |
| shape | Claude group shape | `{event:[{id?, matcher, when?, hooks:[{type,command,model,effort,timeout,strictJsonOutput,blockOnError,async}]}]}` | hooks page | confirmed |
| events | Pre/SessionStart/Stop; Post unsupported | Nine: `SessionStart ModelResolve UserPromptSubmit PreToolUse PostToolUse Stop StopFailure SessionEnd PermissionRequest`. "Junie fires `PostToolUse` right after a tool call completes successfully." | same | **corrected**: PostToolUse supported |
| Pre | `decision` allow/ask/deny + reason | `allow` (or omitted), `ask`, `block`/`deny`; `reason` shown to user; exit 2 blocks regardless | same | confirmed |
| mutator | Pre `updatedInput` | replaces the tool input with the object (full replace) | same | confirmed |
| Pre context | `additionalContext` | injects into model context for that turn | same | confirmed |
| Post (new) | - | `decision:"block"`+`reason` feedback to agent (tool not failed); `hookSpecificOutput.additionalContext` appended to result; `updatedToolOutput`/`updatedMCPToolOutput`; **plain non-JSON stdout on exit 0 = additionalContext**; exit 2 stderr to agent | same | new: Post gatekeeper (block) and context both possible |
| SessionStart | observer only | no stdout JSON fields; `additionalContext` ignored; `systemMessage` honoured; output only logged | same | confirmed (no context) |
| Stop | `decision:block`+reason | confirmed; also `continue:false`+`stopReason` hard-halts, takes precedence; `additionalContext` agent-facing; 8 consecutive block cap (`JUNIE_STOP_HOOK_BLOCK_CAP`); exit 2 stderr = reason | same | confirmed |
| timeout | - | seconds; defaults 10 (most), 600 (Stop, PostToolUse), 60 StopFailure, 2 SessionEnd | same | new fact |

## Gemini CLI
Page header: Gemini CLI replaced by Antigravity CLI on 2026-06-18 for unpaid-tier and Google One users; paid use continues.
| cell | plan says | source says | URL | verdict |
|---|---|---|---|---|
| file | `<gemini_root>/settings.json` `hooks`, group shape | `hooks` object in `settings.json`; per event array of `{matcher?, sequential?, hooks:[{type:"command", command, name?, timeout?, description?}]}` | geminicli.com/docs/hooks/reference/ | confirmed |
| `name` | `name:"grimoire"` | optional, "friendly name for identifying the hook in logs and CLI commands"; dedup role not stated | same | confirmed (marker use is grim's) |
| timeout | ms | "milliseconds (default: 60000)" | same | confirmed |
| events | Pre/Post/SessionStart/AfterAgent | Eleven (list below) | same | confirmed |
| Pre | `decision` allow/deny, reason | `allow` or `deny` (alias `block`); deny stops the tool, reason goes to agent as tool error; no `ask` | same | confirmed |
| Post | `decision:deny`; `additionalContext` | AfterTool: `deny` hides the real output, reason replaces the result; `hookSpecificOutput.additionalContext` appended to result; also `tailToolCallRequest` | same | confirmed |
| Stop | AfterAgent `deny`+reason | "deny to reject the response and force a retry", reason becomes new prompt. Exit 2 = retry with stderr as prompt. Loop risk | same | confirmed |
| SessionStart | additionalContext | `hookSpecificOutput.additionalContext` (interactive: first history turn; non-interactive: prepended to prompt); `systemMessage`; advisory only | same | confirmed |
| mutator | declined (merge cannot remove key) | BeforeTool `hookSpecificOutput.tool_input` "merges with and overrides the model's arguments" | same | confirmed |
| `hookEventName` echo | echo on | not in output docs; only input field `hook_event_name` | same | unconfirmed (echo is harmless but undocumented) |
| stdout | - | exit 0 stdout parsed as JSON; plain text on stdout not allowed ("Silence is Mandatory"); exit 2 blocks (stderr reason); other non-zero warn | same | new fact |

## Corrections to C-1702
1. Droid context: remove Pre `additionalContext` (docs: does not reach the model); Post unconfirmed. Keep SessionStart.
2. Droid notes: `settings.local.json` honours `hooks`; factory#3 still open (last activity 2026-08-03); `hooks.json` outranks `settings.json` in docs precedence, merge unconfirmed.
3. Junie events: PostToolUse is native; replace `EventUnsupported` with Post: gatekeeper `decision:"block"`+`reason` (alias `deny`), context `hookSpecificOutput.additionalContext`, plain stdout also becomes context.
4. Junie Pre `decision` tokens: `allow`, `ask`, `deny` all valid (`block` alias).
5. Antigravity: `timeout` confirmed integer seconds (default 30); emit it. Stop takes a flat handler list under the event key (no group wrapper); Pre/Post take group entries. SessionStart is native (`injectSteps`), keep decline with the reason "context channel is injected steps, shape unclear".
6. Antigravity exit codes still undocumented (unconfirmed, as planned).
7. Kiro stdin bug #7375 is closed (2026-04-15); drop "open bug" wording. IDE Prompt Submit still uses env `USER_PROMPT`.
8. Kiro exit semantics: docs conflict. Actions page: any non-zero blocks PreToolUse; Crew page: also timeout/crash blocks; types page: only exit 2 blocks. A launcher failure may therefore block Kiro tools. Document as unconfirmed.
9. Kiro "declined" premise: CLI V3.4.0+ / IDE 1.4.236+ accepts `hookSpecificOutput.updatedInput` at PreToolUse, and Stop accepts `{"decision":"block","reason"}`. DD-20 premise "no JSON answer" is stale for those versions; plain stdout still works for context. Version-gated, no `permissionDecision` value list, so gatekeeper stays declined.
10. Kiro stdout context: confirmed only for SessionStart (and UserPromptSubmit); Pre/Post conflict across pages. Restrict `PlainContext` to SessionStart unless the owner accepts the Pre/Post risk.
11. Kiro `KIRO_HOME` for hooks: unconfirmed in any hooks doc; keep as grim's own root convention.
12. Cursor docs now live at `docs.grok.com/build/agents-window/hooks` after 308 redirects; note the source in the watchlist.

## Known native events
- **Kiro (CLI V3):** SessionStart (alias agentSpawn), UserPromptSubmit, PreToolUse, PostToolUse, Stop, SubagentStop, SessionEnd, PreCompact, PostCompact, PermissionRequest, plus file/task triggers (FileCreate, FileSave, FileDelete, PreTaskExecution, PostTaskExecution, Manual; stored forms PostFileSave etc. per example). Types page and the Crew page differ on the file/task names.
- **Antigravity:** SessionStart, PreToolUse, PostToolUse, PreInvocation, PostInvocation, Stop.
- **Droid:** PreToolUse, PostToolUse, UserPromptSubmit, Notification, Stop, SubagentStop, PreCompact, SessionStart, SessionEnd.
- **Cursor:** sessionStart, sessionEnd, preToolUse, postToolUse, postToolUseFailure, subagentStart, subagentStop, beforeShellExecution, afterShellExecution, beforeMCPExecution, afterMCPExecution, beforeReadFile, afterFileEdit, beforeSubmitPrompt, preCompact, stop, afterAgentResponse, afterAgentThought, beforeTabFileRead, afterTabFileEdit, workspaceOpen.
- **Junie:** SessionStart, ModelResolve, UserPromptSubmit, PreToolUse, PostToolUse, Stop, StopFailure, SessionEnd, PermissionRequest.
- **Gemini CLI:** BeforeTool, AfterTool, BeforeAgent, AfterAgent, BeforeModel, BeforeToolSelection, AfterModel, SessionStart, SessionEnd, Notification, PreCompress.

## Search terms
Kiro hooks docs triggers/actions/types; Kiro V3 hooks migration; Antigravity CLI hooks.json; Junie CLI hooks; Junie environment variables JUNIE_HOME; Gemini CLI hooks reference; Cursor hooks.json (redirects); Factory droid hooks reference; GitHub issue Factory-AI/factory#3; GitHub issue kirodotdev/Kiro#7375 (matched by title, repo inferred).
