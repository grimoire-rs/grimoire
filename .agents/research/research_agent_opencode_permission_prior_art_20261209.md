# Research: Per-agent tool and permission restriction across harnesses, and how cross-harness tools carry it

## Metadata

**Date:** 2026-12-09
**Domain:** packaging
**Triggered by:** Decision on how a canonical agent definition (Claude Code subagent format) could carry OpenCode's per-agent `permission` block, and whether the common `tools` list can or should map onto it. Options (none preferred): pass a native block through; derive from the common list; both with explicit-wins; neither.
**Expires:** 2027-03-09 (re-verify in 3 months: OpenCode 2.x ships weekly and its agent-file format changed in Oct 2026)

## Direct Answer

No recommendation by request. Evidence per option is under "Evidence by option". Facts that shape every option:

1. OpenCode now has two agent-file dialects, read per file. V1: `permission` object, `tools` boolean map (deprecated since v1.1.1, 2026-01-04). V2 (2.x, GA about Oct 2026, latest v2.5.0 on 2026-12-09): `permissions` ordered list of `{action, resource, effect}`. V2 reads a file as V2 if it has any of `permissions`, `request`, `system`, `disabled`; V1 fields in such a file are ignored with a log warning. A file with only V1 fields is read as V1 and translated.
2. The Claude format `tools: Read, Grep` (string or array) is not accepted by OpenCode V1: config validation fails with `Expected object | undefined`. Two independent tools shipped this bug in 2026.
3. No vendor documents a Claude-name to OpenCode-name correspondence. Two converters ship private mapping tables; one (compound-engineering) deliberately does not translate agent `tools`.
4. Omitting a restriction means "all tools / inherit parent" in every harness checked except Antigravity (default `[]`, meaning unclear) and Codex (no per-agent tool list at all).

## Technology Landscape

### OpenCode agent-file state (verified 2026-12-09)

| Item | V1 (1.x, last tag seen v1.19.6) | V2 (2.x, v2.0.0 to v2.5.0) |
|---|---|---|
| Frontmatter field | `permission` (object keyed by tool) | `permissions` (YAML list) |
| Value | `allow`/`ask`/`deny`; per-key either one action or a `{glob: action}` map | `effect: allow/ask/deny`; flat rule, glob in `action` and `resource` |
| Order | last matching rule wins; put `*` first | last matching rule wins; no specificity ranking; global rules apply before agent rules |
| Keys | read, edit (covers write, edit, apply_patch), glob, grep, list, bash, task, todowrite, external_directory, webfetch, websearch, lsp, skill, question, doom_loop; MCP by wildcard `mymcp_*` | read, edit, glob, grep, shell, subagent, skill, question, webfetch, websearch, generate_image, external_directory, `<server>_<tool>`, `execute`, MCP resource actions. `bash` becomes `shell`, `task` becomes `subagent`, `write`/`patch` become `edit`. No `list`, `doom_loop`, `lsp` |
| `tools` field | deprecated v1.1.1 (2026-01-04): "Agent `tools` field is deprecated - use `permission` instead"; boolean map; `true` = `{"*": "allow"}`, `false` = `{"*": "deny"}`; wildcards work (`"mymcp_*": false`) | ignored (with warning) in a file that is read as V2; docs list it as a legacy field not to use |
| Base policy | defaults per agent | `*` allow; `*.env` and `*.env.*` ask; `*.env.example` allow; no match = ask; `external_directory` allowed by default |
| Subagent inheritance | n/a | subagents do not inherit the parent's restrictions; "A custom subagent has its own permissions" (third-party, 2026-11-18) |

Schema (`https://opencode.ai/config.json`, fetched 2026-12-09): top-level `permissions` is the new `Permission.Ruleset`; `permission` and `tools` marked `deprecated: true`; `AgentConfig.tools` description "@deprecated Use 'permission' field instead".

### Other harnesses: per-agent restriction fields (fetched 2026-12-09 unless noted)

| Harness | Field | Type | Omitted means |
|---|---|---|---|
| Claude Code | `tools` | comma string or YAML list; `Agent(x)`, `mcp__server__*` | inherits every tool available to subagents |
| Claude Code | `disallowedTools` | same format; entry with specifier removes whole tool | nothing denied |
| Claude Code | `permissionMode` | enum `default, acceptEdits, auto, dontAsk, bypassPermissions, plan, manual` | parent mode; ignored for plugin subagents |
| Copilot custom agents | `tools` | list or comma string; aliases `execute, read, edit, search, agent, web, todo`; `server/tool`, `server/*` | all tools; `[]` disables all; unknown names ignored |
| Codex subagents (TOML) | none for tools; `features.shell_tool=false`, `skills.config` | booleans | inherits parent permissions, sandbox, MCP; `sandbox_mode`, `approval_policy`, `mcp_servers` do not override per agent |
| Cursor | `readonly` | boolean | false; no `tools` field (docs now served from docs.grok.com, see negatives) |
| Gemini CLI | `tools` | list; `*`, `mcp_*`, `mcp_server_*` | inherits all parent tools |
| JetBrains Junie CLI | `tools`, `disallowedTools`, `permissionMode` | list or string; Claude-style names `Read, Bash, Glob, Grep, Write, Edit, WebSearch, WebFetch`; `permissionMode` enum `default, acceptEdits, dontAsk, bypassPermissions, plan` | all built-in tools; `[]` disables built-ins but keeps MCP |
| Factory Droid | `tools` | omitted, a category (`read-only`, `edit`, `execute`, `web`, `mcp`) or array of case-sensitive IDs | all tools; unknown ID is a validation error; `all` rejected |
| Goose | no agent file field; recipe `extensions` block, or prompt-time subagent extension list | list of extensions | inherits all parent extensions (search-snippet level, not fully verified) |
| Kiro CLI | `tools`, `allowedTools`, `toolsSettings` (V2 legacy); V3 `permissions.rules` | array; `@builtin`, `@server`, `@server/tool`, `*` | not stated in page |
| Antigravity | `tools`; `commandExecutionPolicy` | string list; enum `off, auto, eager, sandbox` | default `[]`, semantics undocumented; misspelled name "may cause the subagent process to hang" |
| Qoder CLI | `tools`, permission mode | list e.g. `[Read, Grep, Glob]` | not verified from Qoder pages (see negatives) |
| Kilo | `permission` | V1-style object, last-match-wins, keys `read, edit, write, bash, task, external_directory, *` | page silent on `tools` and on any V2 list form |

### Tool-name vocabularies

| Claude Code | OpenCode V1 permission key | OpenCode V2 action | Note |
|---|---|---|---|
| Read | read | read | |
| Edit, Write, NotebookEdit, MultiEdit | edit (also `write`, `patch`, `apply_patch` tools) | edit | Claude rules on Write/NotebookEdit path forms are written as `Edit(...)`; OpenCode `edit` covers write and patch as well |
| Bash, PowerShell | bash | shell | rename between OpenCode V1 and V2 |
| Glob | glob | glob | Claude path rules for Glob/Grep are written as `Read(...)` |
| Grep | grep | grep | |
| (none) | list | (none) | OpenCode V1 `list` has no Claude tool; Claude has no `LS` today |
| WebFetch | webfetch | webfetch | |
| WebSearch | websearch | websearch | |
| Agent (alias Task) | task | subagent | Claude `Agent(a, b)` type list is ignored in a subagent definition |
| TodoWrite | todowrite | none documented | |
| Skill | skill | skill | |
| AskUserQuestion | question | question | |
| LSP | lsp (experimental) | not a V2 action | V2 does not run language servers |
| `mcp__server__tool` | `server_tool` (non `[A-Za-z0-9_-]` chars become `_`) | `<server>_<tool>` | Claude deny globs may be bare `mcp__*`; allow globs need a literal `mcp__<server>__` prefix |
| Monitor, Workflow, Cron*, SendMessage, etc. (about 50 names) | none | none | no OpenCode counterpart |
| none | external_directory, doom_loop | external_directory, execute, generate_image | no Claude `tools` entry; Claude equivalents are path rules and modes |

No vendor page documents this correspondence. Only converter source (below) and Copilot's alias table (Copilot maps Claude names itself: `Edit, MultiEdit, Write, NotebookEdit` to `edit`; `Grep, Glob` to `search`; `Task` to `agent`) carry one.

## Design Patterns Worth Considering

- **Native section passthrough, keyed by harness.** rulesync reads `frontmatter[<tool target>]` and spreads it into the OpenCode file; `permission` is a free `string | record`, `tools` a free record; unknown keys survive (`z.looseObject`). It never translates a common `tools` list. For a V2 layout it runs the section through `raiseOpencodeAgentToV2` and warns when `request` is set. Code: https://raw.githubusercontent.com/dyoshikawa/rulesync/main/src/features/subagents/opencode-subagent.ts (fetched 2026-12-09). Docs mention a separate `opencodev1:` section.
- **Per-agent translate: drop.** compound-engineering's Claude-to-OpenCode converter writes only `description, mode, model, temperature` per agent; tool permissions come from command `allowedTools` into one global `config.permission` block via an identity `TOOL_MAP` (lowercase names; unmapped names skipped). https://raw.githubusercontent.com/EveryInc/compound-engineering-plugin/main/src/converters/claude-to-opencode.ts (fetched 2026-12-09).
- **Translate only the empty case.** wshobson/agents transpiler: OpenCode agents get `mode: subagent` plus a `permission:` block; "locked agents (source `tools: []`) get deny-everything except base `skill`/`task`". Other mapping lives in files not read. Codex target drops `tools` and infers `sandbox_mode`. https://raw.githubusercontent.com/wshobson/agents/HEAD/AGENTS.md (fetched 2026-12-09).
- **Strip on install.** caveman fixed [#386](https://github.com/JuliusBrussee/caveman/issues/386) by removing `tools` from the OpenCode copy only (commit `f0dd7803`, v2.1.0, closed 2026-08-19).
- **Boolean-map emit.** eser/stack [#129](https://github.com/eser/stack/issues/129) was fixed (PR #130, closed 2026-08-02) by writing `tools: {read: true, ...}` instead of a string.
- **Re-assert a guard after a derived block.** superdev (Codeberg, archived) emitted `tools:` and then needed a narrow `permission:` block after it to restore OpenCode's `.env` ask default (issues #379/#419, PR #420; search-snippet level, pages 404 to fetch).
- **Import offer instead of load.** Junie CLI does not read `.claude/agents` live; it "detects such files and suggests importing them" into `.junie/agents/` (same for `.cursor/agents/`, `.codex/agents/`). https://junie.jetbrains.com/docs/junie-cli-subagents.html
- **Skills-only tools sidestep it.** Vercel `skills` (skills.sh), openskills and similar install SKILL.md folders; search found no subagent or per-agent restriction handling in them (search level). Ruler: subagent propagation is experimental and off by default (search level).

## Key Findings

1. OpenCode V2 per-agent field is `permissions`, a YAML list of `{action, resource, effect}`, last match wins, no specificity. https://opencode.ai/v2/docs/agents/ and https://opencode.ai/docs/permissions/ (both fetched 2026-12-09). The unversioned `opencode.ai/docs/agents/` URL now serves V2; V1 docs moved to https://opencode.ai/v1/docs/agents/.
2. Dual-read rule: "Each file is read as one format"; any of `permissions`, `request`, `system`, `disabled` makes it V2, and V1 fields such as `tools` or `permission` are "ignored with a warning in the log". https://opencode.ai/docs/migrate-v1/ (2026-12-09). So one file cannot carry both dialects.
3. V1 `permission` objects keep working in V2 (translated), docs: "V1 agent frontmatter is deprecated but still translated automatically". A V1-dialect block is therefore readable by both 1.x and 2.x binaries; a V2 list is readable by 2.x only (the V1 schema has no `permissions` agent key, inference from the schema fetch).
4. `tools` deprecated in agent files since v1.1.1, 2026-01-04. https://opencode.ai/changelog/v1.1.1.md. In V2 it is ignored when the file reads as V2. Latest release v2.5.0, published 2026-12-09T05:18:41Z. https://api.github.com/repos/sst/opencode/releases/latest
5. Claude-format `tools` (string or array) in an OpenCode agent file fails validation: `Expected object | undefined, got ["Read","Grep","Bash"]`, a startup rejection of the whole config. caveman [#386](https://github.com/JuliusBrussee/caveman/issues/386) (opened 2026-05-13) and eser/stack [#129](https://github.com/eser/stack/issues/129) (opened 2026-05-04). The workaround reported was deleting the agents directory.
6. A `tools` boolean map is not harmless in V1: OpenCode turns each entry into a permission rule appended last, and last match wins, so a derived blanket allow beat a user's `bash: {"rm *": "deny"}` and the default `.env` ask (superdev [#379](https://codeberg.org/bomret/superdev/issues/379), verified live against opencode 1.18.20 per PR #420, snippet-level). Maintainer comment on [anomalyco/opencode#17607](https://github.com/anomalyco/opencode/issues/17607) (closed 2026-06-23): the `tools` option is not recommended, `permission` achieves the same.
7. Claude `tools` allow-list semantics (default allow, list narrows) differ from OpenCode's (rules over a default-allow base, so an allow-list needs `* deny` first then allows, and order matters). Deriving a deny-by-default block from a list is expressible in both dialects: `*` deny first, then per-key allow. Wildcard `*` works as an action key in V2 (`"*"` / `"*"` base rule) and in V1 as a key.
8. OpenCode V2 base policy allows `external_directory`, and prompts only for `.env` reads. A converted agent with a derived list that names only built-in tools leaves `external_directory`, MCP tools and `skill` allowed unless the block starts with a catch-all deny. https://opencode.ai/docs/permissions/ and https://www.stephanmiller.com/opencode-2-renamed-almost-every-key-in-my-config-heres-what-changed-from-version-1/ ("silent safety change").
9. Kilo takes `permission` in agent frontmatter (V1-style pattern maps, last match wins, keys include `read, edit, write, bash, task, external_directory`); pages say nothing on `tools` or on a `permissions` list. https://kilo.ai/docs/customize/agent-permissions and https://kilo.ai/docs/customize/custom-modes (2026-12-09, no version stated).
10. Other harnesses split into three shapes: allow-list string/list (Claude, Copilot, Gemini, Junie, Droid, Antigravity, Qoder, Kiro), boolean/enum switch (Cursor `readonly`, Codex feature keys), and none/inherit (Codex tools, Goose). Junie, Copilot and Droid already accept Claude-style names; Copilot ignores unknown names, Droid errors on them, Antigravity may hang. https://docs.github.com/en/copilot/reference/custom-agents-configuration, https://docs.factory.com/cli/configuration/custom-droids, https://antigravity.google/docs/subagents.md
11. OpenCode does not document loading `.claude/agents`; its Claude fallback covers `CLAUDE.md` and `.claude` skills (`OPENCODE_DISABLE_CLAUDE_CODE`). V2 migration notes report `CLAUDE.md` fallback no longer works (conflicting: the 2026-12-09 rules page still documents it). https://opencode.ai/docs/rules/, https://www.developersdigest.tech/blog/opencode-2-upgrade-migrate-v1-config-plugins-2026
12. Silent-unrestricted precedent: OpenCode [#6396](https://github.com/anomalyco/opencode/issues/6396) (opened 2025-12-29, OpenCode 1.0.218): agent deny rules not applied when invoked via SDK without a directory; closed as "working as expected" (global server loads project config only when a directory is sent). Over 18 months: no. Related: [PR #7237](https://github.com/anomalyco/opencode/pull/7237) (closed unmerged 2026-01-08) found `task.ts` passing a `tools` parameter to `SessionPrompt.prompt()` that replaces `session.permission`. Claude Code side has its own reports of `tools:` frontmatter not restricting (claudeissues.com #25061, #27099, #42213, #56398; search snippets only).
13. A config-less agent file is the common case for an installer: V2 `mode` defaults to `primary` for a new custom agent; rulesync defaults to `subagent`. Without an explicit `permissions` an installed subagent gets the base policy (all allowed). https://opencode.ai/v2/docs/agents/

## Evidence by option

**A. Pass a harness-native block through untouched**
- For: matches rulesync (loose object, native section spread). Lossless; no vocabulary mapping; no mistranslation risk. Works for any key OpenCode adds (`external_directory`, `skill`, `question`, `<server>_*`). Cost to carrier is one opaque field. OpenCode V1 `permission` objects are read by both 1.x and 2.x binaries.
- Against: the author must know which dialect; a V2 list is ignored or invalid on 1.x; a V1 object is "deprecated" and a V2 file mixing fields drops V1 ones with a log-only warning. Opaque to validation unless the schema is pinned. Kilo takes the V1 object, OpenCode 2.x prefers the list, so one block is not portable even across the OpenCode family (Kilo's V2 status unverified). Reviewers cannot see from the canonical file what is restricted on other harnesses.

**B. Derive the block from the common `tools` list**
- For: one author-facing field; wshobson already derives the empty-list case; Copilot, Junie and Droid show harnesses will accept Claude names; the expressible form (`*` deny, then allow per mapped key) is the same in V1 and V2 apart from key renames.
- Against: no vendor mapping exists; two converters keep private tables and one (compound-engineering) chose not to map agent tools. Many-to-one (`Write`, `NotebookEdit`, `MultiEdit` all `edit`) widens the grant: listing `Write` allows patching. No counterpart for roughly 50 Claude tool names and for OpenCode `list`, `external_directory`, `lsp`, `doom_loop`. `Agent(a,b)` type lists and `Bash(cmd *)` specifiers have no list-level form. MCP names differ (`mcp__s__t` vs `s_t`; non-alnum rewritten). A wrong or missing name denies a tool the agent needs, or grants one it should not (default-allow base). Key renames differ by dialect (`bash`/`shell`, `task`/`subagent`). Claude `tools` omission means inherit all, so absence must emit no block. Silent semantics drift is the failure class in superdev #379.

**C. Both, explicit native block wins**
- For: author gets the shortcut and an escape hatch; precedent shape is rulesync section plus common fields.
- Against: inherits all of B's mapping risk for the unmodified case and A's dialect risk for the override. "Wins" must be whole-block replace or merge; OpenCode itself is order-dependent (last match wins), so a merge needs a defined order or the superdev #379 inversion recurs. Two sources of truth in one file.

**D. Neither**
- For: nothing to be wrong; matches today. compound-engineering and caveman fixes both end in "emit no agent-level `tools`".
- Against: installed OpenCode agent runs with the base policy (everything allowed, `external_directory` allowed in V2) while the same canonical file restricts it on Claude Code, Copilot, Gemini, Junie, Droid. This is the "ran unrestricted" surprise; no filed OpenCode-specific report of that exact case was found, only the SDK and `tools`-override reports above.

## Reported failures

- Ran restricted-looking but unrestricted: OpenCode #6396 (SDK, no directory); superdev #379 (derived `tools` map defeated user deny rules and `.env` guard); V2 base policy allows `external_directory` (Miller blog).
- Broke because of wrong shape or name: caveman #386 and eser/stack #129 (Claude-format `tools` rejects the config); Antigravity doc warning (misspelled name hangs); Droid (unknown ID is a validation error); Claude Code (a `tools` list where no entry resolves "usually fails to launch").
- Dual-dialect mismatch: V2 file mixing V1 fields drops them with a log warning only (migrate-v1 page); codepick 2026-11-18 guide lists "mixing V1 and V2" as a cause of rules not taking effect.
- Converted agents in other harnesses: Cursor `readonly: true` not applied to plugin-shipped subagents (forum thread, search snippet), Claude plugin subagents ignore `permissionMode`, `mcpServers` and `hooks`.

## Recommendation

None, by request. See "Evidence by option".

## Sources

| Source | Type | Date | Relevance |
|--------|------|------|-----------|
| https://opencode.ai/docs/agents/ (serves V2) | Docs | fetched 2026-12-09 | V2 agent frontmatter, `permissions` list |
| https://opencode.ai/v1/docs/agents/ | Docs | fetched 2026-12-09 | V1 `permission` keys, `tools` deprecated, boolean equivalence |
| https://opencode.ai/docs/permissions/ | Docs | fetched 2026-12-09 | V2 actions, order, defaults |
| https://opencode.ai/docs/migrate-v1/ | Docs | fetched 2026-12-09 | dual-read rule, renames, `tools` ignored |
| https://opencode.ai/config.json | Schema | fetched 2026-12-09 | `permissions`, deprecated `permission`, `tools` |
| https://opencode.ai/changelog/v1.1.1.md | Changelog | 2026-01-04 | `tools` deprecated |
| https://api.github.com/repos/sst/opencode/releases/latest | Release | 2026-12-09 | latest v2.5.0 |
| https://api.github.com/repos/anomalyco/opencode/git/matching-refs/tags/v2.0 | Tags | fetched 2026-12-09 | v2.0.0 to v2.0.32 exist |
| https://thenewstack.io/opencode-2-shared-service/ | News | 2026-10 (search snippet) | V2 announcement about 2026-10-12 |
| https://www.stephanmiller.com/opencode-2-renamed-almost-every-key-in-my-config-heres-what-changed-from-version-1/ | Blog | 2026 (after 2.1.1) | field renames, safety changes |
| https://codepick.dev/en/guides/opencode-2-permission-rules/ | Blog | 2026-11-18 | pitfalls, subagent independence; author did not run OpenCode |
| https://www.developersdigest.tech/blog/opencode-2-upgrade-migrate-v1-config-plugins-2026 | Blog | 2026 | CLAUDE.md fallback claim |
| https://opencode.ai/docs/rules/ | Docs | fetched 2026-12-09 | Claude fallback, disable env vars |
| https://opencode.ai/v1/docs/tools/ | Docs | fetched 2026-12-09 | tool to permission key table |
| https://github.com/anomalyco/opencode/issues/6396 | Issue | 2025-12-29 (about 11 months) | deny ignored via SDK |
| https://github.com/anomalyco/opencode/issues/17607 | Issue | 2026-03-15 | maintainer: `tools` not recommended |
| https://github.com/anomalyco/opencode/pull/7237 | PR | 2026-01-07 | `tools` overriding permission; closed unmerged |
| https://kilo.ai/docs/customize/agent-permissions | Docs | fetched 2026-12-09 | Kilo `permission` |
| https://kilo.ai/docs/customize/custom-modes | Docs | fetched 2026-12-09 | Kilo agent frontmatter |
| https://code.claude.com/docs/en/sub-agents | Docs | fetched 2026-12-09 | `tools`, `disallowedTools`, `permissionMode` |
| https://code.claude.com/docs/en/permissions | Docs | fetched 2026-12-09 | Edit covers Write/NotebookEdit; `mcp__` globs |
| https://code.claude.com/docs/en/tools-reference | Docs | fetched 2026-12-09 | tool name list |
| https://docs.github.com/en/copilot/reference/custom-agents-configuration | Docs | fetched 2026-12-09 | Copilot `tools` and aliases |
| https://learn.chatgpt.com/docs/agent-configuration/subagents | Docs | fetched 2026-12-09 | Codex TOML, no tool list |
| https://docs.grok.com/build/agents-window/subagents | Docs | fetched 2026-12-09 | Cursor `readonly` (cursor.com redirects here) |
| https://geminicli.com/docs/core/subagents/ | Docs | fetched 2026-12-09 | Gemini `tools` |
| https://junie.jetbrains.com/docs/junie-cli-subagents.html | Docs | fetched 2026-12-09 | Junie fields, Claude-style names |
| https://docs.factory.com/cli/configuration/custom-droids | Docs | fetched 2026-12-09 | Droid `tools` |
| https://kiro.dev/docs/custom-agents/configuration-reference/ | Docs | fetched 2026-12-09 | Kiro fields |
| https://antigravity.google/docs/subagents.md | Docs | fetched 2026-12-09 | Antigravity `tools`, hang warning |
| https://docs.qoder.com/en/cli/subagent | Docs | search snippet only | Qoder |
| https://block.github.io/goose/docs/guides/subagents | Docs | search snippet only | Goose |
| https://raw.githubusercontent.com/dyoshikawa/rulesync/main/src/features/subagents/opencode-subagent.ts | Code | fetched 2026-12-09 | rulesync passthrough |
| https://raw.githubusercontent.com/EveryInc/compound-engineering-plugin/main/src/converters/claude-to-opencode.ts | Code | fetched 2026-12-09 | TOOL_MAP, agent tools dropped |
| https://raw.githubusercontent.com/wshobson/agents/HEAD/AGENTS.md | Docs | fetched 2026-12-09 | transpile rules |
| https://github.com/JuliusBrussee/caveman/issues/386 | Issue | 2026-05-13 | Claude `tools` breaks OpenCode config |
| https://github.com/eser/stack/issues/129 | Issue | 2026-05-04 | string `tools` rejected |
| https://codeberg.org/bomret/superdev/issues/379 (and #419, PR #420) | Issue | 2026 (opencode 1.18.20) | `tools` map overrides permissions; search snippet, fetch 404 |

## Negatives and gaps

- No release note or OpenCode page names the V2 GA date. About 2026-10-08 to 2026-10-12 from third-party snippets (v2.0.26 tag 10-08; New Stack announcement 10-12). Not verified from GitHub.
- V1 line: last tag seen v1.19.6; `v1.1.1` fetched. Whether 1.x binaries still receive releases was not checked.
- Not verified: whether a 2.x binary warns or errors on a V2 `permissions` list inside a Kilo file, and whether Kilo has a V2 list form (Kilo pages are silent). Not verified: whether a 1.x binary rejects or ignores an unknown `permissions` key (inferred from schema only).
- Cursor: cursor.com/docs/subagents 308-redirects to docs.grok.com (a Grok Build page that shows `.cursor/agents` and `cursor-agent`). Treat the Cursor field list as unconfirmed on cursor.com itself.
- Qoder and Goose: only search snippets; no per-agent field list confirmed. Qoder `docs.qoder.com/en/cli/subagent.md` 404.
- Kiro: default-when-omitted not stated on the page; Kiro format is JSON or Markdown, `tools` there is an allow-list but semantics of omission unknown.
- Superdev issues 404 on direct fetch (repository archived); content from search snippets only. #379 and #419 describe slightly different rule shapes.
- rulesync, ruler, ai-rulez, Tessl, openskills, Vercel `skills`: only rulesync's agent code was read. `raiseOpencodeAgentToV2` and `claudecode-subagent` handling were not read (404 for the config file). Ruler, ai-rulez, openskills, skills.sh: search-level only; none showed per-agent tool translation. Tessl cc2oc page shows an agent wrapper with no `tools` or `permission`.
- Conflict: Stephan Miller and DevelopersDigest say the `CLAUDE.md` fallback is gone in V2; the 2026-12-09 rules page documents it. Unresolved.
- Conflict: V2 permissions page says no `list` or `task` actions; V1 docs have both. Not a contradiction (renames) but `list` has no V2 target.
- Docs fetch summaries come from a small-model pass over pages; table values should be spot-checked before they gate code.
- Sources over 18 months old: none. Oldest is OpenCode #6396 (2025-12-29, about 11 months).

## Leads

- OpenCode source (`packages/opencode` config/agent loader): read the V1/V2 file-format detector and the `tools`-to-rule conversion directly; docs are the only evidence here.
- rulesync `raiseOpencodeAgentToV2` and its `opencodev1:` target: it is the nearest working prior art for emitting both dialects.
- Claude Code plugin loading of subagents: `permissionMode`, `hooks`, `mcpServers` are ignored for plugin subagents, relevant if grim ever renders `permissionMode`.
- OpenCode `policies` (hard-deny after rules, never grants): a second control surface a package could target instead of agent frontmatter.
- Kilo source or release notes: confirm V1 versus V2 permission shape per Kilo version.
- Copilot CLI and Junie alias tables: they already normalise Claude names, a model for a documented name map.

## Durable search terms

opencode agent permission frontmatter; opencode permissions action resource effect; opencode migrate v1 agent files; opencode "tools" deprecated permission v1.1.1; opencode last matching rule wins; opencode `external_directory` default; opencode `.claude/agents`; opencode `OPENCODE_DISABLE_CLAUDE_CODE`; kilo agent permission frontmatter; claude code subagent tools disallowedTools permissionMode; copilot custom agent tools aliases; codex subagents toml sandbox_mode; cursor subagents readonly; gemini cli subagents tools wildcard; junie subagents tools disallowedTools; factory droid custom droids tools category; kiro custom agents toolsSettings; antigravity custom subagents tools; goose subagents extensions; rulesync subagents opencode; claude-to-opencode converter TOOL_MAP; "Expected object | undefined" opencode tools; superdev tools map overrides permission; agent tools frontmatter not restricting claude code.
