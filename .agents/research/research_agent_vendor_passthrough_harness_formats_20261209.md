# Research: Harness subagent file formats vs grim's canonical agent format and vendor key registries

## Metadata

**Date:** 2026-12-09
**Domain:** cli
**Triggered by:** ADR input on a general way to keep a harness-agnostic canonical agent format while letting authors carry harness-specific configuration. Siblings: `research_agent_opencode_permission_recon_20261209.md`, `research_agent_opencode_permission_prior_art_20261209.md` (not repeated here). Discussion: `.agents/discussions/agent-opencode-permission.md`.
**Expires:** 2027-03-09 (upstream churn is high: Claude Code ships agent-field changes about monthly, OpenCode V2 and Codex role loading changed within the last four months; re-verify before any registry change). Local line numbers expire on any edit to `src/install/vendor_*.rs`, `src/install/render.rs` or `src/skill/agent_frontmatter.rs`.

No recommendation, by request. Upstream rows were fetched 2026-12-09 from raw docs, schemas or source (cloned or `raw.githubusercontent.com`); anything resting on a page summary or a changelog line only is marked `unverified`. Nothing was built or run, so every grim behaviour is read from source.

## Direct Answer

Field universe counted per harness: the documented file-level fields of one agent definition, `name` and `description` included, the prompt body excluded (it is the common body in every Markdown format).

Codes: **C** rendered from a common field (`name`, `description`, `model`, `tools`, body); **T** rendered from a typed `<vendor>.<field>` key; **D** known and deliberately dropped; **U** not representable only because no registry row exists (plain scalar or string list); **O** not representable, structured value (object, list of objects, nested map); **X** harness declined entirely.

| Harness (version read) | Upstream fields | Representable (C+T) | D | U | O | X |
|---|---|---|---|---|---|---|
| Claude Code (2.1.340) | 19 | 16 (C4, T12) | 0 | 0 | 3 | 0 |
| OpenCode V1 (1.19.6) | 16 | 10 (C2, T8) | 2 | 2 | 2 | 0 |
| OpenCode V2 (2.5.0), grim's V1-shaped output | 11 | 7 (C3, T4) + 1 via V1 translation | 1 | 0 | 2 | 0 |
| Kilo (v7.8.44) | 18 | 9 (C2, T7) | 3 | 4 | 2 | 0 |
| Copilot CLI (1.0.124) | 19 | 11 (C4, T7) | 1 | 3 | 4 | 0 |
| Codex (rust-v0.175.0) | 13 | 6 (C4, T2) | 0 | 5 | 2 | 0 |
| Cursor (docs 2026-12-07) | 5 | 5 (C3, T2) | 0 | 0 | 0 | 0 |
| Gemini CLI (v0.73.0) | 13 | 8 (C4, T4) | 0 | 3 | 2 | 0 |
| Junie CLI (page 2026-12-09) | 11 | 7 (C4, T3) | 0 | 4 | 0 | 0 |
| Factory Droid (CLI 1.30.0) | 6 | 5 (C4, T1) | 0 | 1 | 0 | 0 |
| Goose (v1.62.0) | 3 | 3 (C3) | 0 | 0 | 0 | 0 |
| Antigravity (App 2.39.0 / CLI 1.5.16) | 15 | 4 (C4) | 0 | 7 | 1 (+3 type unverified) | 0 |
| Qoder CLI (1.1.109) | 19 | 4 (C4) | 0 | 13 | 2 | 0 |
| Kiro CLI (3.10.0) | 17 (13 current, 4 legacy) | 0 | 0 | 0 | 0 | 17 (11 scalar/list, 6 structured, if enabled) |
| **Total (14 rows)** | **185** | **95** (+1 V2 via V1 translation) | **7** | **42** | **20** (+3 type unverified) | **17** |

Reading of the totals (counts, not advice): of 185 upstream fields, 95 (51%) are rendered today; 42 (23%) are plain scalars or string lists that only lack a registry row; 20 (11%) need a structured value, and 3 more Antigravity fields have no verified type; 7 are deliberate drops; 17 are Kiro, declined whole; 1 (OpenCode V2 `disabled`) is reached only through V1 translation. OpenCode appears three times (V1, V2, Kilo share most fields), so the unique-field count is lower; per-row counts are the unit the ADR should use. Two of the 42 are `*Servers`-style name lists (Junie, Droid `mcpServers`) that reference servers defined elsewhere and need no object.

The Agent Skills spec (Part 4) does not cover subagent definitions at all.

## Part 1: Upstream formats

Sources per harness. Legend R = restricts capability, G = grants, N = neither. EXEC = the harness runs or spawns something because of the field (hooks, MCP servers, commands).

### 1.1 Claude Code 2.1.340 (2026-12-08)

Source: https://code.claude.com/docs/en/sub-agents (frontmatter table) and https://code.claude.com/docs/en/plugins/components.md (plugin agents); changelog `github.com/anthropics/claude-code` `CHANGELOG.md`. No published agent-file JSON schema (SchemaStore `claude-code-settings` has none of these). Unknown key: ignored without error ("Claude Code ignores a field it doesn't recognize without reporting an error"); since 2.1.296 `claude --debug` names it.

| Field | Type | R/G/N | EXEC | Omitted means | Since / note |
|---|---|---|---|---|---|
| `name` | string, required, no `:` | N | no | file skipped | |
| `description` | string, required | N | no | file skipped | |
| `model` | `sonnet`/`opus`/`haiku`/`fable`/full id/`inherit` | N | no | inherit order | |
| `tools` | comma string or YAML list | R | no | inherits all | `Agent(x)` type list ignored in a subagent |
| `disallowedTools` | comma string or list | R | no | none denied | |
| `permissionMode` | enum `default, acceptEdits, auto, dontAsk, bypassPermissions, plan`; `manual` alias | G/R | no | session mode | ignored for plugin agents |
| `maxTurns` | int | R | no | unlimited | partial-output mark 2.1.246 |
| `autoCompactWindow` | int 100000..1000000 | N | no | main window | 2.1.296 (2026-10-09) |
| `skills` | string list | G | no (injects prompts) | none preloaded | cap 32, 2.1.295 |
| `mcpServers` | list of names or `{name: config}` | G | **yes** | inherits parent | ignored for plugin agents |
| `hooks` | object, lifecycle events | G | **yes** | none | folder trust 2.1.218; ignored for plugin agents |
| `memory` | enum `user, project, local` | G | no | off | |
| `background` | bool | N | no | custom agents already background | |
| `effort` | enum `low, medium, high, xhigh, max` | N | no | session level | |
| `isolation` | enum `worktree` | R | no (creates worktree) | shared checkout | |
| `color` | enum, 8 colours | N | no | none | |
| `initialPrompt` | string | N | **yes** (auto-submits first turn) | none | only as main-session agent; 2.1.83 |
| `omitClaudeMd` | bool | R | no | false | 2.1.271 (2026-09-14) |
| `experimental` | map; only key `cacheTtl` = `5m`\|`1h` | N | no | | 2.1.248 (2026-08-27) |

Churn since 2026-06-01: 2.1.218 hooks need trust; 2.1.246 partial mark; 2.1.248 `experimental.cacheTtl`; 2.1.267 `effort` fix; 2.1.271 `omitClaudeMd`; 2.1.281 `--agents` file; 2.1.295 `skills` cap; 2.1.296 `autoCompactWindow` and unknown-field debug line; 2.1.312, 2.1.316, 2.1.317 effort and compact-window behaviour. No rename found. Unverified: plugin-agent support version for `effort`, `maxTurns`, `disallowedTools`; `manual` alias only on the docs page.

### 1.2 OpenCode V1 (1.19.6, 2026-11-17) and V2 (2.5.0, 2026-12-09)

Sources: raw schema https://opencode.ai/config.json (`$defs` `AgentConfig` = V1, `Config.AgentEncoded` = V2, `additionalProperties:false`); source `sst/opencode` `packages/core/src/v1/config/agent.ts` (V1), `packages/schema/src/config/agent.ts` and `packages/core/src/config/plugin/agent.ts` (V2 and the V1/V2 switch); docs https://opencode.ai/docs/agents/ , https://opencode.ai/docs/migrate-v1/ (copies read from the repo at v2.5.0).

V1 (loader `{agent,agents}/**/*.md`, `{mode,modes}/*.md`):

| Field | Type | R/G/N | EXEC | Default / note |
|---|---|---|---|---|
| `name` | string | N | no | path-derived; frontmatter value overrides |
| `description` | string | N | no | |
| `model` | `provider/model` | N | no | inherit |
| `variant` | string | N | no | in schema, not docs |
| `mode` | `subagent`\|`primary`\|`all` | N | no | `all` |
| `temperature`, `top_p` | number | N | no | |
| `steps` | int >0 | R | no | unlimited |
| `maxSteps` | int, deprecated | R | no | normalised to `steps` |
| `prompt` | string | N | no | body overwrites it in `.md` |
| `disable` | bool | R | no | false |
| `hidden` | bool | N | no | false |
| `color` | `#RRGGBB` or theme name (`primary, secondary, accent, success, warning, error, info`) | N | no | |
| `options` | object | N | no | passed to the provider |
| `tools` | map string to bool, deprecated v1.1.1 | R/G | no | merged into `permission` |
| `permission` | action or object tool to action or tool to `{pattern: action}` | R/G | no | last match wins |
| any other key | any | N | no | **passthrough into model `options`, sent to the provider** |

V2 (loader dirs unchanged; custom-agent default `mode` is `primary`):

| Field | Type | R/G/N | EXEC | Note |
|---|---|---|---|---|
| `name` | string | N | no | frontmatter since v2.4.3 (2026-11-29); not in the JSON schema |
| `description` | string | N | no | |
| `model` | `provider/model[#variant]` or `{providerID, model, variant?}` | N | no | |
| `mode` | `subagent`\|`primary`\|`all` | N | no | default `primary` (v2.0.0) |
| `hidden` | bool | N | no | |
| `color` | `#RRGGBB` only | N | no | theme name dropped silently |
| `steps` | int >0 | R | no | |
| `system` | string | N | no | in `.md` the body is `system` |
| `request` | `{headers: {str:str}, body: object}` | N | no | "preserves these values but does not yet send them" |
| `disabled` | bool | R | no | renamed from `disable` |
| `permissions` | list of `{action, resource, effect}` | R/G | no | last match wins |
| `instructions` | string or `{selected, unselected}` | N | no | runtime only, not file-settable at 2.5.0 |
| (legacy) `variant` | string | N | no | joined onto `model#variant` |

Not V2 fields: `tools`, `permission`, `temperature`, `top_p`, `prompt`, `disable`, `maxSteps`, `options`. Neither dialect has an `mcp`, `hooks`, `skills` or reasoning field (effort is a model variant). Unknown key: V1 passthrough into `options`; V2 ignored with a log warning. Invalid V1 frontmatter makes OpenCode's config load throw.

Churn since 2026-06-01: v2.0.0 (2026-09-11) `permissions`, `system`, `request`, `disabled`, default mode `primary`; v2.1.3 colour handling; v2.1.4 (2026-10-22) "any V2-only key means read as V2"; v2.4.2 `instructions`; v2.4.3 `name`. V1 agent schema unchanged since June.

### 1.3 Kilo v7.8.44 (latest release v7.8.40, 2026-11-27)

Source: `Kilo-Org/kilocode` `packages/core/src/v1/config/agent.ts`, loader `packages/opencode/src/config/agent.ts`; docs https://kilo.ai/docs/customize/custom-subagents . V1 dialect fork. Same fields as OpenCode V1 plus `displayName` (string, UI label) and `source` (string, set by the loader); `requirements` removed 2026-08-19 (key ignored); several fields accept `null` as delete sentinel; default `mode` `all`; invalid file skips the agent with a warning. **EXEC: yes** for the body: `{file:path}` and `{env:VAR}` substitution (untrusted project files: `{env:}` rejected, `{file:}` confined to the project root). V2 `permissions` list is not read from Kilo files. Unknown key: passthrough into `options`, as OpenCode V1.

### 1.4 GitHub Copilot CLI 1.0.124

Sources: github/docs `custom-agents-configuration.md`, `cli-command-reference.md`, `hooks-reference.md`, copilot-cli `changelog.md` (raw copies saved during the run). Parser is closed source. Unknown key: warn on stderr (changelog 1.0.106/107, 2026-11-05/06; wording-based, `unverified` against parser).

| Field | Type | R/G/N | EXEC | Note |
|---|---|---|---|---|
| `description` | string, required | N | no | |
| `name` | string | N | no | defaults to agent ID |
| `tools` | string list or comma string | R | no | omit = all; `[]` = none; aliases `execute, read, edit, search, agent, web, todo`; unknown ignored |
| `model` | string (changelog 1.0.83: may be a list) | N | no | |
| `models` | string list | N | no | priority order |
| `modelPolicy` (flag text and changelog: `model-policy`) | `preferred`\|`required` | R | no | spelling `unverified` |
| `reasoningEffort` | string | N | no | |
| `mcp-servers` | object | G | **yes** | not in IDE agents |
| `hooks` | event map of `{type: command\|http, ...}` | G | **yes** | CLI only, needs trust; 1.0.97 (2026-10-13) |
| `skills` | string list | G | no | 1.0.22 |
| `include-custom-instructions` | bool | G | no | 1.0.86 (2026-09-16) |
| `infer` | bool, retired | N | no | |
| `disable-model-invocation` | bool | R | no | |
| `user-invocable` | bool | R | no | |
| `target` | `vscode`\|`github-copilot` | R | no | |
| `metadata` | string-to-string map | N | no | |
| `deferred-tool-loading` | type undocumented | N | no | changelog 1.0.52 only |
| `argument-hint`, `handoffs` | VS Code fields | N | no | ignored in cloud agent |

Churn: `deferTools` on MCP servers 1.0.64 (2026-06-23); multiple models and `model-policy: required` 1.0.83 (2026-09-04); `include-custom-instructions` 1.0.86; agent-scoped `hooks` 1.0.97; ignored-key warning 1.0.106; explicit tool exposure 1.0.117 (2026-11-27).

### 1.5 OpenAI Codex rust-v0.175.0

Sources: `openai/codex` `codex-rs/agent-roles/src/agent_role_config.rs`, `codex-rs/core/src/agent/role.rs`, `codex-rs/core/config.schema.json`; https://developers.openai.com/codex/subagents . Format is TOML. Unknown key: the role struct is `deny_unknown_fields` and the schema top level is `additionalProperties:false`; the loader logs "Ignoring malformed agent role definition" and skips that role (runtime enforcement `unverified`, serde ignores `deny_unknown_fields` next to `flatten`).

| Field | Type | R/G/N | EXEC | Note |
|---|---|---|---|---|
| `name` | string, required | N | no | identity (file name is a hint) |
| `description` | string, required | N | no | |
| `developer_instructions` | string | N | no | the prompt |
| `nickname_candidates` | string list, unique, ASCII | N | no | |
| `model` | string | N | no | file wins over parent |
| `model_reasoning_effort` | string | N | no | |
| `model_reasoning_summary` | `auto/concise/detailed/none` | N | no | |
| `model_verbosity` | `low/medium/high` | N | no | |
| `personality` | `none/friendly/pragmatic` | N | no | friendly and pragmatic retired 2026-09 (#44946, #45809) though the schema lists them |
| `service_tier` | string | N | no | docs: root session's tier wins |
| `features.{shell_tool,apps,plugins,memories,request_permissions_tool}` | bool object | R | no | only `false` has effect |
| `skills.config`, `skills.bundled`, `skills.include_instructions`, `skills.max_context_tokens` | list/object/bool/int | R | no | only disabling entries survive |
| `sandbox_mode`, `approval_policy`, `model_provider`, `mcp_servers`, `web_search`, `hooks`, `permissions` | per schema | n/a | n/a | **parsed, not applied** |

Primary-source quote (https://developers.openai.com/codex/subagents, fetched 2026-12-09): "Other session settings, including `sandbox_mode`, `approval_policy`, `model_provider`, and `mcp_servers`, don't override the parent configuration when placed in a custom agent file." Cause: openai/codex#39299 (2026-08-18) "Restrict agent roles to bounded configuration overrides"; role loading moved to the `agent-roles` crate 2026-08-24 (#40487). Global `[agents]` keys (not per file): `enabled`, `max_concurrent_threads_per_session`, `default_subagent_model`, `default_subagent_reasoning_effort`, `interrupt_message`, `max_depth`.

### 1.6 Cursor (docs 2026-12-07)

Source: cursor.com docs now redirect to https://docs.grok.com/build/agents-window/subagents (page shows a "Cursor is now Grok Build" banner); `.cursor/agents/`, `.claude/agents/`, `.grok/agents/` are read. No release number is published. Unknown key: not documented (`unverified`).

| Field | Type | R/G/N | EXEC | Note |
|---|---|---|---|---|
| `name` | string | N | no | defaults to filename |
| `description` | string | N | no | not required |
| `model` | `inherit` or id with optional `[effort=…,context=…,fast=…]` | N | no | falls back if blocked |
| `readonly` | bool | R | no | no edits, no state-changing shell |
| `is_background` | bool | N | no | |

No `tools`, `mcp` or `hooks` field is documented.

### 1.7 Gemini CLI v0.73.0

Sources: `google-gemini/gemini-cli` `packages/core/src/agents/agentLoader.ts` and `types.ts` at v0.73.0; `docs/core/subagents.md`, `docs/core/remote-agents.md`; https://geminicli.com/docs/core/subagents . Unknown key: **error**. All schemas end `.strict()`; the agent fails with `AgentLoadError: ... Validation failed`, other agents still load (verified in source).

| Field | Type | R/G/N | EXEC | Note |
|---|---|---|---|---|
| `kind` | `local`\|`remote` | N | no | default `local` |
| `name` | slug `^[a-z0-9-_]+$` | N | no | |
| `description` | string | N | no | required for local |
| `display_name` | string | N | no | in code, not in docs table |
| `tools` | string list, wildcards `*`, `mcp_*`, `mcp_<server>_*` | R | no | omit = inherit all |
| `mcp_servers` | map of server configs | G | **yes** | docs say `mcpServers`; strict schema accepts only `mcp_servers` |
| `model` | string | N | no | default `inherit` |
| `temperature` | number | N | no | default 1 |
| `max_turns` | positive int | R | no | default 30 |
| `timeout_mins` | positive int | R | no | default 10 |
| remote: `agent_card_url` / `agent_card_json` | string | G | **yes** (network) | one required |
| remote: `auth` | apiKey/http/google-credentials/oauth objects | G | **yes** (`!command` values run a shell command) | |

No field change found since 2026-06-01 (commit search returned nothing for `agentLoader.ts`).

### 1.8 JetBrains Junie CLI (page stamped 2026-12-09)

Source: https://junie.jetbrains.com/docs/junie-cli-subagents.html (redirects to `/docs/custom-agents/`). No version stated (Early Access). Unknown key: not documented.

| Field | Type | R/G/N | EXEC | Note |
|---|---|---|---|---|
| `name` | string, normalised `[a-z0-9][a-z0-9_-]*` | N | no | defaults to filename |
| `description` | string | N | no | defaults to first body paragraph |
| `tools` | list or comma string; groups `Read, Bash, Glob, Grep, Write, Edit, WebSearch, WebFetch, AskUserQuestion`, `*` | R | no | `[]` = no built-ins, MCP still works |
| `disallowedTools` | list or comma string | R | no | applied after `tools` |
| `mcpServers` | string list of configured server names | R (allowlist) | no | references only |
| `model` | string, alias, `custom:<id>`, `small` | N | no | bad value ignored with log |
| `permissionMode` | enum `default, acceptEdits, dontAsk, bypassPermissions, plan` | G/R | no | |
| `reasoningLevel` (alias `effort`, wins) | `low/medium/high`, model-dependent | N | no | unknown level skips the whole file |
| `maxTurns` | positive int | R | no | |
| `skills` | string list | N | no | read, not applied today |
| `allowPromptArgument` | bool | N | no | exposes `$prompt` |

### 1.9 Factory Droid (CLI 1.30.0)

Source: https://docs.factory.ai/cli/configuration/custom-droids = https://docs.factory.com/harness/subagents . Unknown key: not documented; a validator errors on invalid names, unknown models and unknown or forbidden tools.

| Field | Type | R/G/N | EXEC | Note |
|---|---|---|---|---|
| `name` | `^[a-z0-9-_]+$`, required | N | no | |
| `description` | string | N | no | >500 chars warns |
| `model` | `inherit`, id, `custom:<id>` | N | no | |
| `reasoningEffort` | `low/medium/high` | N | no | ignored when model is `inherit` |
| `tools` | omitted, category string (`read-only, edit, execute, web, mcp`), or array of case-sensitive tool ids | R | no | `all` rejected |
| `mcpServers` | string list of names from `mcp.json` | R/G | indirectly | `[]` = none |

`mcpServers` for droids announced in CLI v0.138.0 (2026-06-01). Date of `reasoningEffort` unknown.

### 1.10 Goose v1.62.0 (2026-12-04)

Sources: https://goose-docs.ai/docs/guides/context-engineering/custom-agents ; `aaif-goose/goose` `crates/goose/src/sources.rs`, `agents/platform_extensions/summon.rs` at v1.62.0. Unknown key: ignored (kept in a `properties` bag; source-read).

| Field | Type | R/G/N | EXEC | Note |
|---|---|---|---|---|
| `name` | string | N | no | a missing name silently skips the file |
| `description` | string | N | no | default `Agent (<model>)` |
| `model` | string | N | no | becomes the recipe's `goose_model` on delegation |

No tool, MCP or hook field exists in the agent file. Recipes are a separate YAML format (`extensions`, `settings.{goose_provider, goose_model, temperature, max_turns}`, `sub_recipes`, ...); `extensions` can start MCP or stdio servers. Added-date of the agent feature `unverified`.

### 1.11 Google Antigravity (App 2.39.0, CLI 1.5.16)

Sources: https://antigravity.google/docs/subagents , https://antigravity.google/docs/customization-discovery , https://antigravity.google/changelog . Unknown key: not documented.

| Field | Type | R/G/N | EXEC | Note |
|---|---|---|---|---|
| `name`, `description` | string, required | N | no | |
| `tools` | string list | R/G | no | docs default `[]`; a misspelt name "may cause the subagent process to hang" |
| `mainAgent`, `subagent` | bool | N | no | default true |
| `model` | `inherit`, `flash`, `pro` | N | no | |
| `commandExecutionPolicy` | enum `off, auto, eager, sandbox` | G/R | **yes** (shell auto-execution) | default `sandbox` |
| `mcpServers` | list of objects | G | **yes** | |
| `skills`, `plugins` | string lists | G | indirectly | plugins may bundle hooks and MCP |
| `hidden`, `inheritMcp`, `inheritCustomizations`, `hooks`, `rules` | changelog only | N/G | hooks yes | types `unverified` |

Churn: markdown agents with `mainAgent`, `subagent`, `hidden`, `inheritMcp`, `commandExecutionPolicy` in CLI v1.1.6 (2026-07-24); `inheritCustomizations` in CLI v1.1.14 (2026-08-18).

### 1.12 Qoder CLI 1.1.109

Source: https://docs.qoder.com/cli/subagent . Unknown key: "Unknown fields are ignored" (quoted).

| Field | Type | R/G/N | EXEC | Note |
|---|---|---|---|---|
| `name`, `description` | string, required | N | no | |
| `tools` | string or list; `*`, `mcp__srv__*`, `Agent(a,b)` | R/G | no | |
| `disallowedTools` | string or list | R | no | |
| `mcpServers` | names, inline server objects, or a mix | G | **yes** | stripped for plugin agents |
| `model` | `inherit, auto, lite, efficient, performance` or alias | N | no | |
| `effort` | `low..max` or positive int | N | no | |
| `permissionMode` | `default, acceptEdits, bypassPermissions, dontAsk, auto, plan` (`yolo` alias) | G/R | no | stripped for plugin agents |
| `maxTurns`, `timeoutMins` | positive int | R | no | |
| `temperature` | number | N | no | |
| `color` | 8 colours | N | no | |
| `background` | bool | N | no | |
| `isolation` | `worktree` | R | no | |
| `kind` | `local` | N | no | |
| `memory` | `user, project, local` | G | no | |
| `skills` | string or list | N | no | preload only |
| `initialPrompt` | string | N | no | `--agent` only |
| `hooks` | event, matcher, hook list; types `command, http, prompt, agent` | G | **yes** | stripped for plugin agents |

No per-field release dates published.

### 1.13 Kiro CLI 3.10.0 (2026-12-08) / IDE 1.7.2

Sources: https://kiro.dev/docs/custom-agents/ and https://kiro.dev/docs/custom-agents/configuration-reference/ (updated 2026-11-12). Files are `.kiro/agents/<name>.json` **or `.md`** ("JSON and Markdown support identical fields"). Unknown key: warns ("Warnings about unknown configuration fields").

| Field | Type | R/G/N | EXEC | Note |
|---|---|---|---|---|
| `name`, `description` | string | N | no | |
| `prompt` | string or `file://` URI | N | no | Markdown body in `.md` |
| `mcpServers` | object of name to `{command, args, env, url, type, timeout, requestTimeout, oauth, oauthScopes}` | G | **yes** | |
| `tools` | string list: names, `@server`, `@server/tool`, `@mcp`, `@builtin`, `*`, categories | R/G | no | |
| `excludedTools` | string list | R | no | in examples, not the field list |
| `permissions` | `{rules:[{capability, match[], effect, exclude[]}]}` | R/G | no | replaces `allowedTools` + `toolsSettings` |
| `resources` | list of `file://`, `skill://` URIs or `{type: knowledgeBase, ...}` objects | G | no | |
| `hooks` | array of `{name, trigger, matcher, action{type, command}, timeout}` | G | **yes** | legacy object form still read |
| `includeMcpJson` | bool | G | **yes** | pulls in `mcp.json` servers |
| `includePowers` | bool | G | **yes** | examples only |
| `model` | string | N | no | |
| `welcomeMessage` | string | N | no | |
| legacy: `toolAliases` (object), `allowedTools` (list), `toolsSettings` (object), `keyboardShortcut` (string) | | | | CLI 2.x; V3 ignores or skips such profiles until `/upgrade-agent` |

Churn: the whole V3 schema (`permissions`, Markdown format, `excludedTools`, `includePowers`, `skill://`, hooks array) is within IDE 1.0 / CLI V3; per-field dates not extracted.

## Part 2: grim coverage

Mechanism, read from source. `AgentFrontmatter` models `name`, `description`, `model` (verbatim), `tools` (comma string), `metadata: BTreeMap<String,String>` and captures every other top-level key in `extra: BTreeMap<String, serde_yaml::Value>` (`src/skill/agent_frontmatter.rs:46-63`). A `<vendor>.<field>` key in `metadata` is looked up in the vendor's agent registry (`partition_metadata`, `src/install/render.rs:266`); a hit is converted per `FieldType` (`Bool, String, Enum, Integer, Float, CommaList`, `src/install/vendor.rs:52-66`), an unknown own-namespace key warns and drops (`render.rs:304`), a foreign namespace drops silently (`:312`). `validate_agent_metadata` (`render.rs:832`) nudges only *namespaced* top-level keys (`:844-853`).

**Observation not in the sibling artifacts (read from source, `unverified-by-run`):** `extra` is serialized back out by `render_agent_canonical` (`render.rs:471-499`, `to_mapping(&projection.cleaned)` over a `#[serde(flatten)]` field) and a plain agent installs byte-identical for Claude and Qoder (`vendor_claude.rs:613`, `vendor_qoder.rs:289-292`). So a non-namespaced top-level `hooks:` or `mcpServers:` authored in the canonical agent already reaches Claude Code and Qoder verbatim; every transforming vendor builds its output from named natives only and drops `extra` (e.g. `vendor_gemini.rs:405-436`). `docs/src/content/docs/agents.md:217-221` states the opposite ("cannot be authored ... not projectable") and no test or doc names this path. Gemini's `.strict()` loader (1.7) would reject unknown keys, so any wider passthrough is not safe for every harness.

Legend for "grim today": **C** from common field; **T** typed key `<vendor>.<key>` (`FieldType`); **D** dropped, reason quoted; **U** unknown to registry, scalar or list; **O** structured; **X** declined.

### 2.1 Claude (`src/install/vendor_claude.rs`, registry `:125-206`, overrides `:209`)

| Upstream | Class | grim today (line) |
|---|---|---|
| name, description | C | verbatim body |
| model | C + T | `claude.model` String `:127`, override |
| tools | C + T | `claude.tools` String `:132`, override |
| disallowedTools | T | `claude.disallowed-tools` String `:137` |
| permissionMode | T | `claude.permission-mode` Enum 7 literals `:142`; note upstream lists `manual` as alias, grim lists it as its own literal |
| maxTurns | T | `claude.max-turns` Integer `:155` |
| skills | T | `claude.skills` CommaList `:160` |
| memory | T | `claude.memory` Enum `:165` |
| background | T | `claude.background` Bool `:170` |
| effort | T | `claude.effort` Enum 5 `:175` |
| isolation | T | `claude.isolation` Enum `:180` |
| color | T | `claude.color` Enum 8 `:185` |
| initialPrompt | T | `claude.initial-prompt` String `:190` |
| autoCompactWindow | T | `claude.auto-compact-window` Integer `:196` (range 100000..1000000 not checked) |
| omitClaudeMd | T | `claude.omit-claude-md` Bool `:202` |
| mcpServers | O | list of names or objects; doc comment `:120-123` "cannot be expressed as a single string metadata value" |
| hooks | O | object; same comment; hooks kind owns hook payloads (`adr_structured_vendor_metadata.md` leaves Claude `hooks` to it) |
| experimental.cacheTtl | O (nested scalar) | `.agents/upstream-watchlist.md:30`: a registry row names one flat native key |

### 2.2 OpenCode (`src/install/vendor_opencode.rs`, registry `:48-95`, override `:97`, render `:383-436`)

| Upstream (V1 names) | Class | grim today |
|---|---|---|
| name | D | not written; "the filename carries the identity" `:384-388`; V1 would honour a frontmatter `name` |
| description | C | emitted `:411-414` |
| model | C + T | `opencode.model` String `:50`, override `:97` |
| mode | T | Enum primary/subagent/all `:55` |
| temperature | T | Float `:60` |
| top_p | T | `opencode.top-p` Float `:65` |
| steps | T | Integer `:70`; non-positive dropped with warning `:486` |
| prompt | T | String `:75` (the body overwrites it upstream) |
| disable | T | Bool `:80` |
| hidden | T | Bool `:85` |
| color | T | String `:90`; validated `#RRGGBB` or theme name, `:486` |
| tools | D | "no OpenCode equivalent (deprecated upstream in favor of 'permission')" `:394-399` |
| permission | O | object; registry comment `:45-47` |
| options | O | object, not mentioned in grim |
| variant, maxSteps | U | scalar, no row; `maxSteps` deprecated upstream |
| V2: system | C | the body (grim appends the provenance comment to it) |
| V2: disabled | T via translation | grim writes `disable`; only read through V1 translation (Part 5) |
| V2: request, permissions | O | object / list of objects |

### 2.3 Kilo (`src/install/vendor_kilo.rs`, registry `:104-141`, override `:148`, tools drop `:274-279`)

C: description, model (+`kilo.model` `:106`). T: mode `:111`, temperature `:116`, top-p `:121`, steps `:126`, disable `:131`, hidden `:136`, color `:141`. D: name (filename identity), prompt ("left out: in a markdown agent the body becomes the prompt and overrides it" `:100-103`), tools (warning). O: permission ("left out until `FieldType::Json` exists" `:102-103`), options. U: variant, maxSteps, displayName, source (`source` is loader-set, arguably not authorable).

### 2.4 Copilot (`src/install/vendor_copilot.rs`, registry `:56-102`, overrides `:106`, render `:600-640`)

| Upstream | Class | grim today |
|---|---|---|
| name, description | C | `:608-612` |
| model | C + T | `copilot.model` String `:63` |
| tools | C + T | common comma string to YAML list `:620`; `copilot.tools` CommaList `:58` |
| models | T | CommaList `:94` |
| modelPolicy | T | `copilot.model-policy` Enum preferred/required, native `modelPolicy` `:99` (docs table spelling `modelPolicy`, flag and changelog `model-policy`: parser spelling unverified) |
| reasoningEffort | T | `copilot.reasoning-effort` String `:89` |
| include-custom-instructions | T | Bool `:83` |
| disable-model-invocation | T | Bool `:68` |
| user-invocable | T | Bool `:73` |
| target | T | Enum vscode/github-copilot `:78` |
| infer | D | "retired in favor of the first two" comment `:50-51` |
| mcp-servers | O | "deliberately absent: cannot be expressed as a single string metadata value" `:53-55` |
| hooks, handoffs, metadata | O | not in registry or comments |
| skills, argument-hint, deferred-tool-loading | U | scalar/list, no row |

### 2.5 Codex (`src/install/vendor_codex.rs`, registry `:70-96`, render `:567-610`)

C: name, description, model (+`codex.model` `:72`), body to `developer_instructions`. T: `codex.reasoning-effort` Enum (9 literals incl. `ultra, max, persistent`, native `model_reasoning_effort`) `:77`; `codex.sandbox-mode` Enum read-only/workspace-write/danger-full-access `:92`. `tools`: "no Codex equivalent" dropped `:577-582` (agents.md:236-240). U: model_reasoning_summary, model_verbosity, personality, service_tier, nickname_candidates (watchlist `:27` "add array FieldType, then registry row"). O: features, skills (objects). **Drift (Part 3, finding 4):** grim writes `sandbox_mode`, which Codex parses and does not apply.

### 2.6 Cursor, Gemini, Junie, Droid

- **Cursor** (`vendor_cursor.rs:50-65`): C name, description, model (+`cursor.model` `:52`); T `cursor.readonly` Bool `:57`, `cursor.is-background` Bool `:63`. Nothing left over. `tools` dropped "no Cursor equivalent" `:385-390` (accurate: Cursor documents no tool field).
- **Gemini** (`vendor_gemini.rs:65-90`, render `:396-436`): C name, description, model (+`gemini.model` `:67`), tools to YAML list; T `gemini.temperature` Float `:72`, `gemini.max-turns` Integer `:77` (native `max_turns`), `gemini.timeout-mins` Integer `:82`, `gemini.kind` String `:87` (free String although upstream is `local|remote`). U display_name, agent_card_url, agent_card_json. O mcp_servers (watchlist `:86` names it `mcpServers`, the strict schema accepts only `mcp_servers`), auth.
- **Junie** (`vendor_junie.rs:79-93`, render `:311-360`): C name (omitted with a warning if outside `[a-z][a-z0-9_-]*`, `:326-334`), description, model, tools to list; T `junie.permission-mode` Enum 5 `:81`, `junie.reasoning-level` Enum low/medium/high `:86`, `junie.max-turns` Integer `:91` (non-positive dropped). U disallowedTools, mcpServers (name list), skills, allowPromptArgument.
- **Droid** (`vendor_droid.rs:95-99`, render `:397-445`): C name, description, model, tools to list; T `droid.reasoning-effort` Enum `:96`. U mcpServers (name list). Unverified: Droid `tools` also accepts a category string (`read-only`); grim's comma-to-list conversion would emit it as a one-element array.

### 2.7 No-registry and declined

- **Goose** (`vendor_goose.rs:145-170`): C name, description, model; `tools` dropped "no Goose equivalent"; registry empty. All 3 documented fields covered.
- **Antigravity** (`vendor_antigravity.rs:464-490`): C name, description, model, tools to list (`string[]`); registry empty ("nothing lifted"); watchlist `:101` "empty, additive registry candidates" lists `mainAgent`, `subagent`, `commandExecutionPolicy`, `mcpServers`, `skills`/`plugins`.
- **Qoder** (`vendor_qoder.rs:140-142`, `:289-292`): registry empty; `render_agent_canonical(parsed, self, &[])`. A `claude.*` key is foreign for Qoder and drops, so none of Qoder's 13 Claude-shaped scalar fields is reachable through `metadata`; reachable only through the `extra` path above.
- **Kiro** (`vendor_kiro.rs:17-20`, `:396`): agents declined, reason "the Kiro CLI expects an incompatible JSON schema in the SAME dir (open bug kirodotdev/Kiro#8040)". Contradicting evidence in Part 3.

## Part 3: The numbers

### 3.1 Per-harness counts

Table in Direct Answer. Not-representable split by reason:

| Reason | Fields (harness: names) |
|---|---|
| U: scalar or string list, registry row only | OpenCode V1: variant, maxSteps. Kilo: variant, maxSteps, displayName, source. Copilot: skills, argument-hint, deferred-tool-loading. Codex: model_reasoning_summary, model_verbosity, personality, service_tier, nickname_candidates. Gemini: display_name, agent_card_url, agent_card_json. Junie: disallowedTools, mcpServers (names), skills, allowPromptArgument. Droid: mcpServers (names). Antigravity: mainAgent, subagent, commandExecutionPolicy, skills, plugins, hidden, inheritMcp. Qoder: disallowedTools, effort, permissionMode, maxTurns, timeoutMins, temperature, color, background, isolation, kind, memory, skills, initialPrompt |
| O: object, list of objects, nested map | Claude: mcpServers, hooks, experimental. OpenCode V1: permission, options. V2: request, permissions. Kilo: permission, options. Copilot: mcp-servers, hooks, handoffs, metadata (string map). Codex: features, skills (objects). Gemini: mcp_servers, auth. Antigravity: mcpServers (+ hooks, rules, inheritCustomizations, type unverified). Qoder: mcpServers, hooks |
| D: deliberate drop | OpenCode V1: name, tools. V2: name. Kilo: name, prompt, tools. Copilot: infer |
| X: declined | Kiro, all 17 |

Fixed set with 2+ harnesses sharing the same shape and name, where one row would serve several vendors:
- `skills` string list: Claude (T), Copilot, Junie, Antigravity, Qoder (all U).
- `disallowedTools` string list: Claude (T), Junie, Qoder (U).
- `permissionMode` enum: Claude (T), Junie (T), Qoder (U).
- `maxTurns` int: Claude, Junie (T); Qoder (U).
- `color`: Claude (T), Qoder (U), OpenCode and Kilo (T, different value sets).
- `effort`/reasoning enum: see 3.2.

### 3.2 Common concepts across three or more harnesses

Shape of each concept per harness (upstream name and type), and what a harness-neutral form would lose.

| Concept | Claude | OpenCode V1 / V2 | Copilot | Codex | Cursor | Gemini | Junie | Droid | Qoder | Antigravity | Kiro |
|---|---|---|---|---|---|---|---|---|---|---|---|
| Tool restriction | `tools` comma/list; `disallowedTools` | V1 `permission` object, `tools` bool map (deprecated); V2 `permissions` list of `{action, resource, effect}` | `tools` list, aliases, `[]` = none | none (`features.*=false`) | none (`readonly` bool) | `tools` list, wildcards | `tools`, `disallowedTools` | `tools` category or ids | `tools`, `disallowedTools` | `tools` list | `tools`, `excludedTools`, `permissions.rules` |
| Permission / approval mode | `permissionMode` enum 6 (+`manual`) | via permission rules | none | `sandbox_mode`, `approval_policy` parsed, **not applied** | `readonly` bool | none | `permissionMode` enum 5 | none | `permissionMode` enum 6 (+`yolo`) | `commandExecutionPolicy` enum 4 | `permissions.rules` effect allow/ask/deny |
| Model | string, aliases + `inherit` | `provider/model`; V2 also `#variant` or object | string; `model` may be a list; `models`, `modelPolicy` | string | `inherit` or id with `[effort=…]` suffix | string, `inherit` | string, alias, `custom:<id>`, `small` | string, `inherit`, `custom:<id>` | alias set, `inherit, auto, lite` | `inherit, flash, pro` | string id |
| Reasoning effort | `effort` enum 5 | V1 `variant`; V2 `model#variant` | `reasoningEffort` string | `model_reasoning_effort` string | in model suffix | none | `reasoningLevel`/`effort` low..high | `reasoningEffort` low..high | `effort` enum or int | none | none |
| Turn limit | `maxTurns` int | `steps` int (V1 `maxSteps` deprecated) | none | none per role | none | `max_turns` int, `timeout_mins` | `maxTurns` | none | `maxTurns`, `timeoutMins` | none | none |
| Temperature | none | `temperature`, `top_p` (V2: moved to `request.body`, not sent) | none | none | none | `temperature` number | none | none | `temperature` number | none | none |
| MCP servers | `mcpServers` list of names or `{name: config}` | none | `mcp-servers` object | `mcp_servers` parsed, not applied | none | `mcp_servers` map of objects | `mcpServers` name list (reference) | `mcpServers` name list (reference) | `mcpServers` names, inline objects, or mix | `mcpServers` list of objects | `mcpServers` object map; `includeMcpJson` |
| Hooks | `hooks` object | none | `hooks` event map | `hooks` parsed, not applied | none | none | none | none | `hooks` event/matcher/list | `hooks` (changelog) | `hooks` array |
| Skills preload | `skills` list | none | `skills` list | `skills.*` object (disable only) | none | none | `skills` (not applied) | none | `skills` | `skills`, `plugins` | `resources` `skill://` |

Information a neutral form would lose, by concept (statements of fact about the shapes above):
- **Tool restriction:** Claude and Gemini are allow-lists over a default-allow base; OpenCode is an ordered last-match-wins rule list over a default-allow base (an allow-list needs a leading `*` deny); Droid addresses categories; Cursor has a single read-only switch; Codex has no per-agent tool list. Tool vocabularies differ and no vendor documents the mapping (prior-art artifact). OpenCode V1 to V2 renames keys (`bash` to `shell`, `task` to `subagent`).
- **Permission mode:** value sets differ in size and meaning (Claude 6 plus alias, Junie 5, Qoder 6 plus `yolo`, Antigravity 4 for a different axis, shell auto-execution). Codex's equivalent is not applied.
- **Model:** a value valid in one harness is invalid in another (`sonnet` vs `provider/model-id` vs `custom:<id>`); grim already declines to translate (`agents.md:228-230`).
- **Reasoning effort:** enumerations differ (`low..max`, `low..high`, free string, Codex 9 literals); Cursor carries effort inside the model string; OpenCode carries it in the model variant.
- **Turn limits:** `maxTurns`/`max_turns`/`steps` are one concept; `timeout_mins` and `timeoutMins` only two harnesses.
- **MCP servers:** three shapes in this set: reference by name (Claude partly, Junie, Droid, Qoder partly), inline object map (Claude partly, Copilot, Gemini, Kiro, Antigravity, Qoder partly), none. Inline definitions are an execution grant (EXEC yes).
- **Hooks:** four incompatible event vocabularies; all EXEC.
- **Temperature:** an agent-level `temperature` is honoured by Gemini and Qoder, accepted but not sent by OpenCode V2.

Execution surface (EXEC yes) in agent files: Claude `mcpServers`, `hooks`, `initialPrompt`; Copilot `mcp-servers`, `hooks`; Gemini `mcp_servers`, remote `agent_card_*`, `auth` (`!command` runs a shell command); Antigravity `commandExecutionPolicy`, `mcpServers`; Qoder `mcpServers`, `hooks`; Kiro `mcpServers`, `hooks`, `includeMcpJson`, `includePowers`; Kilo body `{file:}`/`{env:}` substitution. None for OpenCode fields, Cursor, Goose, Junie, Droid fields (Junie and Droid `mcpServers` only reference servers already configured).

## Part 4: Agent Skills specification (agentskills.io)

Read from `agentskills/agentskills` at commit `217be548739f21d6008915c29aefe320ea1a90af` (2026-08-04), file `docs/specification.mdx` (raw), and `skills-ref/src/skills_ref/validator.py`, `parser.py` (last `skills-ref` commit `f130f348f502d9804278a617f86929846896d2e9`, 2026-08-03). Same commit as the watchlist row `.agents/upstream-watchlist.md:11`.

- Scope: "A skill is a directory containing, at minimum, a `SKILL.md` file" and "The `SKILL.md` file must contain YAML frontmatter followed by Markdown content." The specification page defines the skill format only. A grep of `specification.mdx` for "subagent" and "agent definition" returns no hit; the only mention of subagents in the docs is the optional client pattern "Subagent delegation (optional): ... This is an advanced pattern only supported by some clients. Instead of injecting skill instructions into the main conversation, the skill is run in a **separate subagent session**" (`docs/client-implementation/adding-skills-support.mdx:331-333`). The spec does not define a subagent file, so grim's agent frontmatter is not governed by it (the recon artifact flagged this as unverified; now verified).
- `metadata` row: "`metadata` | No | Arbitrary key-value mapping for additional metadata (a map from string keys to string values)." Section text: "A map from string keys to string values"; "Clients can use this to store additional properties not defined by the Agent Skills spec"; "We recommend making your key names reasonably unique to avoid accidental conflicts".
- `allowed-tools` row: "`allowed-tools` | No | Space-separated string of pre-approved tools the skill may use. (Experimental)". Section text: "A space-separated string of tools that are pre-approved to run"; "Experimental. Support for this field may vary between agent implementations". Example `allowed-tools: Bash(git:*) Bash(jq:*) Read`.
- Unknown top-level keys: the spec text does not say what a consumer does with them. The frontmatter table lists six fields (`name`, `description`, `license`, `compatibility`, `metadata`, `allowed-tools`) and states no rule for others. The page says of `metadata`: "Clients can use this to store additional properties not defined by the Agent Skills spec", which makes `metadata` the spec's extension point.
- `skills-ref` behaviour (reference validator): `ALLOWED_FIELDS = {name, description, license, allowed-tools, metadata, compatibility}`; `_validate_metadata_fields` collects `set(metadata.keys()) - ALLOWED_FIELDS` and, if any, appends the error "Unexpected fields in frontmatter: <sorted extras>. Only [<sorted allowed>] are allowed." So an unknown top-level key is a **validation error**, not a warning. The parser loads frontmatter with `strictyaml`, requires a mapping, and coerces a dict-valued `metadata` with `{str(k): str(v) ...}`; strictyaml parses scalars as strings and a nested mapping under a `metadata` key becomes its Python `str()` form, not a rejected value.
- Consequence recorded by the repo: grim's skill, rule and agent parsers all type `metadata` as `BTreeMap<String,String>` (`src/skill/agent_frontmatter.rs:59`), and `docs/src/content/docs/agents.md:217-221` attributes the string-valued limit to "the agentskills contract". That contract covers skills; for agents it applies by analogy only.

## Part 5: OpenCode dialect interaction

grim writes (`src/install/vendor_opencode.rs:383-436`): `description` always, `model` when set, then lifted registry keys in registry order (`mode, temperature, top_p, steps, prompt, disable, hidden, color`, native `top_p`), then a provenance comment, then the body. It never writes `name`, `tools`, `permission`, `permissions`, `request`, `system` or `disabled`. Sources: V2 loader `packages/core/src/config/plugin/agent.ts` at v2.5.0, https://opencode.ai/docs/migrate-v1/ (copy in repo), prior-art artifact (live page fetched 2026-12-09, same rule).

Switch rule (source comment): "Fields only V2 understands. A file that uses any of them is read as V2, whatever else it contains." V2-only keys: `permissions`, `request`, `system`, `disabled`. Doc: "V1 fields in it, such as `tools`, `permission`, or `temperature`, are ignored with a warning in the log. Other files that use V1 fields are read as V1." Also: "Convert a file's frontmatter all at once rather than mixing the two formats."

| grim writes (V1 name) | V2 binary, file has **no** V2-only key (what grim writes today) | V2 binary, file **also** has a V2-only key |
|---|---|---|
| `description` | read | read |
| `model` | read via model selection | read |
| `mode` | read; but an absent `mode` defaults to `primary` in V2 (V1 `all`), not a field issue | read |
| `steps` | read (`steps ?? maxSteps`) | read |
| `hidden` | read | read |
| `color` | hex kept; a **theme name becomes `#aaaaaa`** (grim accepts theme names, `drop_invalid_opencode_values`, `:486`; V2 schema is hex only) | hex read; theme name silently dropped |
| `temperature` | translated into `request.body`, which V2 does not send ("kept but not sent to the model") | ignored, warning |
| `top_p` | same as `temperature` | ignored, warning |
| `prompt` | body becomes `system`; frontmatter `prompt` overwritten by body | ignored, warning; body is `system` |
| `disable` | renamed to `disabled` | ignored, warning (V2 name is `disabled`) |

Consequences, as measured: with today's output the sampling parameters and nothing else are silently ineffective on V2; adding any one V2-only field (for example a V2 `permissions` list) to the same file drops `temperature`, `top_p`, `prompt` and `disable` from effect. A file carrying both `permission` (V1) and a V2-only key loses the V1 `permission`. Default-mode flip: an installed agent with no `mode` runs as `primary` on V2 and `all` on V1. grim's output stays valid for both binaries only while it writes V1 fields alone.

## Key Findings

1. Of 185 upstream agent fields in 14 harness rows, 95 are rendered, 42 are plain scalars or string lists with no registry row, 20 need a structured value (3 more unverified), 7 are deliberate drops, 17 belong to the declined Kiro (Direct Answer).
2. Plain-scalar gap is concentrated: Qoder 13 and Antigravity 7 (both registry-empty), Codex 5, Kilo 4, Junie 4. Qoder shares Claude's field names, so Claude's registry rows would cover 10 of its 13 (`disallowedTools`, `permissionMode`, `maxTurns`, `skills`, `effort`, `isolation`, `color`, `background`, `memory`, `initialPrompt`).
3. Structured fields are recurrent: `mcpServers` appears in 8 of 14 rows in three shapes (name list, object map, list of objects or mix); `hooks` in 5; the OpenCode/Kilo `permission` family in 4 rows (permission object V1, permissions list V2).
4. `codex.sandbox-mode` is a registry row for a key Codex now ignores in a role file: "Other session settings, including `sandbox_mode`, `approval_policy`, `model_provider`, and `mcp_servers`, don't override the parent configuration when placed in a custom agent file" (https://developers.openai.com/codex/subagents, 2026-12-09; cause openai/codex#39299, 2026-08-18). Registry `src/install/vendor_codex.rs:92`; doc `docs/src/content/docs/vendor-metadata.md:321`.
5. A top-level, non-namespaced key already passes through the canonical format for Claude and Qoder (byte-identical install, `render.rs:471-499`, `agent_frontmatter.rs:62-63`) while every transforming vendor drops it; `agents.md:217-221` says it is not projectable. Unverified by run.
6. Unknown-key tolerance differs by harness: Gemini errors (strict schema), Codex skips the role (`deny_unknown_fields`, runtime unverified), OpenCode V1 and Kilo forward unknown keys into provider `options`, V2 ignores them with a warning, Claude and Qoder and Goose ignore, Kiro and Copilot warn, Cursor, Junie, Droid, Antigravity undocumented.
7. OpenCode V2 reads a file as V2 when any of `permissions`, `request`, `system`, `disabled` appears, and then ignores `temperature`, `top_p`, `prompt`, `disable`, `permission`, `tools` (v2.1.4, 2026-10-22; Part 5). Today's grim output is read as V1 and translated; `temperature` and `top_p` are not sent.
8. The Agent Skills spec governs `SKILL.md` only; its reference validator rejects unknown top-level keys and the spec offers `metadata` (string to string) as the extension point (Part 4).
9. Churn in six months: Claude 12 changes in 12 releases, OpenCode V2 5 changes, Codex 6 role-loading changes, Copilot 6 field-level changes, Antigravity 2 dated additions, Kiro an entire schema (V3). Cursor, Gemini, Goose, Junie, Droid: none dated.

## Gaps and contradictions

- Kiro: the watchlist (`.agents/upstream-watchlist.md:71`, verified 2026-09-27) and `vendor_kiro.rs:17-20` say the CLI expects `.json` and the IDE `.md`, so no single file serves both. The current Kiro docs (updated 2026-11-12) say `.json` and `.md` "support identical fields" and the CLI and IDE share one schema. Not reconciled; the decline reason may be stale.
- Gemini: docs name `mcpServers`, the strict schema accepts `mcp_servers`; watchlist `:86` uses the docs spelling.
- Copilot: `modelPolicy` (docs table) vs `model-policy` (flag text, changelog); grim emits `modelPolicy` (`vendor_copilot.rs:99`). Parser is closed source.
- Antigravity: `hooks`, `rules`, `inheritCustomizations`, `hidden`, `inheritMcp` appear only in the changelog; types unverified; unknown-key behaviour undocumented.
- Cursor: docs moved to docs.grok.com; the `cursor.com/docs/context/subagents` URL cited in `agents.md` now redirects.
- Claude: `permissionMode` `manual` is documented as an alias of `default`; grim lists it as a separate Enum literal.
- OpenCode: V2 `name` and `variant` work in files but are not in the published JSON schema; the "live docs vs repo copy" difference was not checked (repo copies read).
- Droid: category-string `tools` through grim's comma-to-list conversion unverified.
- Codex: runtime effect of `deny_unknown_fields` unverified; only `role.rs` was read for the unapplied-keys claim, plus the docs sentence quoted above.
- Qoder, Junie, Droid, Goose: no per-field release dates; churn is under-measured for them.
- Not covered: Cline, Warp, Zed, Amp, OpenClaw (declined in grim, no file format found in the existing watchlist); Copilot and Cursor IDE (VS Code) agent schemas.
- GitHub MCP and Context7 failed to connect; all fetches were `curl` on public pages and `raw.githubusercontent.com`.

## Sources

| Source | Type | Date | Relevance |
|---|---|---|---|
| https://code.claude.com/docs/en/sub-agents | Docs | 2026-12-09 | Claude field table |
| https://code.claude.com/docs/en/plugins/components.md | Docs | 2026-12-09 | plugin agents ignore `permissionMode`, `hooks`, `mcpServers`, `initialPrompt` |
| https://github.com/anthropics/claude-code/blob/main/CHANGELOG.md | Changelog | 2.1.340, 2026-12-08 | churn |
| https://opencode.ai/config.json | Raw schema | 2026-12-09 | V1 `AgentConfig`, V2 `Config.AgentEncoded` |
| `sst/opencode` v1.19.6, v2.5.0 `packages/core/src/config/plugin/agent.ts`, `packages/core/src/v1/config/agent.ts`, `packages/schema/src/config/agent.ts` | Source | 2026-11-17 / 2026-12-09 | dialect switch, fields |
| https://opencode.ai/docs/migrate-v1/ , https://opencode.ai/docs/agents/ | Docs | 2026-12-09 | V1 to V2 rules |
| `Kilo-Org/kilocode` v7.8.44 `packages/core/src/v1/config/agent.ts` | Source | 2026-12 | Kilo fields, body substitution |
| https://kilo.ai/docs/customize/custom-subagents | Docs | 2026-12 | Kilo |
| github/docs custom-agents-configuration, cli-command-reference, hooks-reference; `github/copilot-cli` changelog | Docs/changelog | 1.0.124 | Copilot |
| https://developers.openai.com/codex/subagents ; `openai/codex` rust-v0.175.0 `agent-roles`, `role.rs`, `config.schema.json` | Docs/source | 2026-12-09 | Codex roles |
| https://docs.grok.com/build/agents-window/subagents (was cursor.com/docs/context/subagents) | Docs | 2026-12-07 | Cursor |
| https://geminicli.com/docs/core/subagents ; `google-gemini/gemini-cli` v0.73.0 `agentLoader.ts`, `types.ts` | Docs/source | 2026-12 | Gemini |
| https://junie.jetbrains.com/docs/junie-cli-subagents.html | Docs | 2026-12-09 | Junie |
| https://docs.factory.ai/cli/configuration/custom-droids | Docs | 2026-12-09 | Droid |
| https://goose-docs.ai/docs/guides/context-engineering/custom-agents ; `aaif-goose/goose` v1.62.0 | Docs/source | 2026-12-04 | Goose |
| https://antigravity.google/docs/subagents , /changelog | Docs | 2026-12-08 | Antigravity |
| https://docs.qoder.com/cli/subagent | Docs | 2026-12-09 | Qoder |
| https://kiro.dev/docs/custom-agents/configuration-reference/ | Docs | 2026-11-12 | Kiro |
| `agentskills/agentskills` `docs/specification.mdx` @ `217be54`; `skills-ref/src/skills_ref/validator.py`, `parser.py` @ `f130f34` | Spec/source | 2026-08-04 / 2026-08-03 | Part 4 |
| Local: `src/install/vendor*.rs`, `src/install/render.rs`, `src/skill/agent_frontmatter.rs`, `docs/src/content/docs/agents.md`, `.agents/upstream-watchlist.md` | Code | 2026-12-09 | Part 2 |

## Durable search terms

claude code subagent frontmatter fields; claude code sub-agents `omitClaudeMd` `autoCompactWindow` `experimental cacheTtl`; claude plugin agents ignore permissionMode hooks mcpServers; opencode v2 agent `permissions` `request` `system` `disabled`; opencode migrate v1 agent files read as V2; opencode agent unknown key options passthrough; kilo custom subagents `{file:}` `{env:}` substitution; copilot cli custom agents frontmatter `mcp-servers` `hooks` `model-policy` `include-custom-instructions`; copilot cli changelog agent frontmatter warning ignored keys; codex subagents custom agent file `nickname_candidates` `model_reasoning_effort`; codex "don't override the parent configuration" custom agent; codex agent roles bounded overrides #39299; cursor subagents `readonly` `is_background` grok build; gemini cli subagents `mcp_servers` strict schema `max_turns` `timeout_mins`; gemini remote agents `agent_card_url`; junie cli subagents `reasoningLevel` `allowPromptArgument`; factory droid custom droids `reasoningEffort` `mcpServers`; goose custom agents `.agents/agents`; antigravity subagents `commandExecutionPolicy` `inheritCustomizations`; qoder cli subagent frontmatter `timeoutMins`; kiro custom agents configuration reference `permissions` `excludedTools` markdown agent; agentskills specification metadata string values; skills-ref validator unexpected fields in frontmatter; agent definition file schema comparison across coding agents.
