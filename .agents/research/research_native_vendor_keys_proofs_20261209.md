# Research: Native vendor keys, proofs P1, P2, P3 and rulings R4, R5

<!--
Filename: .agents/research/research_native_vendor_keys_proofs_20261209.md
Owner: hex plan `plan_native_vendor_keys.md`, pipeline P0
Handoff to: CW (contract wave), NK1, RN, DOC
Related: adr_native_vendor_keys.md (D8, D12, D13, Proofs), design_native_vendor_keys.md (C7, C11)
-->

## Metadata

**Date:** 2026-12-09
**Domain:** cli
**Triggered by:** Pipeline P0 of `plan_native_vendor_keys.md`: proofs P1, P2, P3 (Q9) and rulings R4, R5.
**Expires:** 2027-06-09 for the harness claims (P3, R5); P1, P2 and R4 hold until the render path or the install integrity gate changes.

## Direct Answer

| Item | Result |
|---|---|
| P1 | True. Top-level `hooks:` and `mcpServers:` reach `.claude/agents/` and `.qoder/agents/` verbatim, ungated, also under grim 0.17.0. CD-1 stands; gate P1-FAIL does not apply. |
| P2 | True. After a renderer change, `grim install` on an unchanged pin reports `unchanged` and leaves the file untouched. |
| R4 | True. Removing an installed file and running `grim install` re-renders that one file with the current renderer; `grim status` then reads `installed`. |
| P3 | Not run for all four harnesses: none is installed on the host. Source and docs evidence only. Per R2 all four get W11u. |
| R5 | OpenCode v1.19.6 names the 15 spec keys. Kilo 7.8.44 contains them plus five more. Kilo differs on `external_directory`. |

Host for every real run: Linux x86_64 (herdr host). Repository: branch `hex/agent-opencode-permission`, tip `e70665407f6ae427d20af3818686c9c1ff360517`. No repository file changed by any run. The scratch worktree used for P2 was removed.

## Technology Landscape

Not a landscape survey. This artifact records proof transcripts and source reads. The tables below hold the evidence.

### Binaries used (P1, P2, R4)

| Name | Origin | `--version` |
|---|---|---|
| tip | copy of `test/bin/grim`, dev build of `e7066540` | `grim 0.17.1` |
| 0.17.0 | release asset `grimoire-x86_64-unknown-linux-gnu.tar.gz`, sha256 verified against the published `.sha256` | `grim 0.17.0` |
| modified | debug build of a scratch worktree: tip plus the one-line renderer change under P2 | `grim 0.17.1` |

Registry: zot v2.1.21, started with `env -u OCX_GLOBAL ocx exec -- zot serve <scratch>/zot/config.json` on `127.0.0.1:5731`, stopped by its own PID afterwards. Every run set `GRIM_INSECURE_REGISTRIES=localhost:5731` and a scratch `GRIM_HOME` per proof.

### P1: top-level `hooks:` and `mcpServers:` reach Claude and Qoder agent files today

Source agent `src/probe-agent.md`:

```
---
name: probe-agent
description: Proof agent with top-level hooks and mcpServers keys.
hooks:
  PreToolUse:
    - matcher: Bash
      hooks:
        - type: command
          command: "echo proof"
mcpServers:
  proofsrv:
    command: echo
    args: [hi]
---
You are a proof agent.
```

Publish (tip binary):

```
grim release src/probe-agent.md localhost:5731/p0/probe-agent:1.0.0 --format json
  exit 0, WARN: 'src/probe-agent.md' looks like an agent definition; pass --kind agent to publish it as one
grim release src/probe-agent.md localhost:5731/p0/probe-agent:1.1.0 --kind agent --format json
  exit 0, manifest_digest sha256:3e5c44e94a3b1d46ebd22eb546ea41079fa8c98da4f79178d4c0064287f29099,
  tags 1.1.0 1.1 1 latest, pushed true
```

Without `--kind agent` the `.md` is not published as an agent. The proof uses 1.1.0.

Install: a fresh project (`git init`, no experimental flags) with

```
[options]
clients = ["claude", "qoder"]
```

```
grim add localhost:5731/p0/probe-agent:1.1.0 --kind agent --format json
  exit 0, status "added", no warnings, no consent prompt, no flag needed
```

Both `.claude/agents/probe-agent.md` and `.qoder/agents/probe-agent.md` were written (mode 0600, 283 bytes, byte-identical to each other). Both hold the source frontmatter verbatim, `hooks:` and `mcpServers:` included. `grep -c '^hooks:'` and `grep -c '^mcpServers:'` give 1 for both files.

Controls:

- A first run with `[options.experimental] hooks = true` produced the same bytes (`diff` clean). The experimental hooks flag is not involved.
- Grim 0.17.0 (`grim add ... --kind agent`) returned status "added" and wrote both keys into both files, byte-identical to the tip output. The path is shipped, not a tip artifact.

Result: P1 TRUE. CD-1 stands. Gate P1-FAIL does not apply.

### P2: a renderer change leaves `grim install` on an unchanged pin at `unchanged`

Agent `src/tools-agent.md`: `name: tools-agent`, `description: Proof agent restricting tools to Read and Grep.`, `tools: Read, Grep`. Released with 0.17.0:

```
grim release src/tools-agent.md localhost:5731/p0/tools-agent:1.0.0 --kind agent
  exit 0, digest sha256:5f194397c6551c25c0a05272e936d44a69dfa18e1082c7cd5876f8d23ad838c2
```

Project with `clients = ["opencode", "kilo"]` and its own `GRIM_HOME`.

Step 1, grim 0.17.0:

```
grim add localhost:5731/p0/tools-agent:1.0.0 --kind agent --format json
  exit 0, status "added"
  warning: agent field 'tools' has no OpenCode equivalent (deprecated upstream in favor of 'permission'); dropped for agent 'tools-agent'
  (same warning for Kilo)
```

Both installed files hold:

```
---
description: Proof agent restricting tools to Read and Grep.
---
<!-- generated by grim from localhost:5731/p0/tools-agent@sha256:5f19...38c2; edits will be overwritten -->
You are a proof agent.
```

The md5 of both files was recorded before step 2.

Step 2, tip `grim install --format json` on the same `GRIM_HOME` and project: exit 0, row `{"kind":"agent","name":"tools-agent","target":".../.opencode/agents/tools-agent.md","status":"unchanged"}`. `md5sum -c` passed for both files. `grim status --format json` read `installed` with outputs for kilo and opencode. The tip renderer equals 0.17.0's here, so this is the baseline.

Step 3, throwaway renderer change. Scratch worktree: `git worktree add --detach .agents/worktrees/p0-scratch HEAD`, then `git submodule update --init`. The only change, in `OpenCodeVendor::agent_index` of `src/install/vendor_opencode.rs`:

```
+        natives.push(("p0_marker", serde_yaml::Value::String("renderer-changed".to_string())));
```

`CARGO_TARGET_DIR=<shared target> cargo build` (debug) finished in 2m29s. On the unchanged pin:

```
grim-mod install --format json
  exit 0, row status "unchanged"
md5sum -c <md5.before>      -> OPENCODE OK, KILO OK
grep -c p0_marker .opencode/agents/tools-agent.md -> 0
grim-mod status --format json -> tools-agent installed
```

Result: P2 TRUE. An existing install does not pick up a render change on `grim install`. The scratch worktree was removed with `git worktree remove --force`.

### R4: removing the installed file, then `grim install`, forces the current renderer

With the modified binary, same `GRIM_HOME` and project:

```
rm .opencode/agents/tools-agent.md
grim-mod status --format json   -> tools-agent state "missing"
grim-mod install --format json  -> exit 0, row status "updated"
                                   (tools-drop warnings repeat for OpenCode and Kilo)
```

`.opencode/agents/tools-agent.md` after the install:

```
---
description: Proof agent restricting tools to Read and Grep.
p0_marker: renderer-changed
---
<!-- generated by grim from localhost:5731/p0/tools-agent@sha256:5f19...38c2; edits will be overwritten -->
You are a proof agent.
```

```
md5sum -c <md5.before>          -> .opencode FAILED (new content), .kilo OK (untouched, old render)
grim-mod status --format json   -> tools-agent state "installed", outputs_pending []
```

Controls:

- Appending `# hand edit` to the rewritten file made `grim status` read `modified`. Restoring it returned `installed`. The state word is a real signal.
- Grim 0.17.0's `grim status` also reads `installed` for the file the modified renderer wrote. No false drift across versions.

Findings:

- The route works per output file. The removed OpenCode file was rewritten; the intact Kilo file kept the old bytes. To refresh several outputs, remove each one, then run `grim install`.
- The install row status for a forced re-render is `updated`. The baseline row is `unchanged`.
- `grim status` state words are `installed|outdated|modified|missing|stale` (`docs/src/content/docs/commands.md` near line 1542). "Not-modified" means `installed`.
- `grim release` of an agent `.md` needs `--kind agent` (see P1).

Result: R4 TRUE.

### P3: Claude-named `tools` on Copilot CLI, Gemini CLI, Factory Droid, Antigravity

Host check, 2026-12-09:

```
for c in copilot gemini droid antigravity agy factory gemini-cli github-copilot; do command -v $c || echo "not found"; done
```

All eight print `not found`. `~/.copilot/` exists (state directory) but holds no `copilot` binary. `~/.gemini` and `~/.factory` are absent. Installing a client was out of scope for the brief.

| Harness | Run | Evidence | Branch the evidence supports | Confidence | Shipped text (R2) |
|---|---|---|---|---|---|
| Gemini CLI | `not run: not installed, not authenticated, install forbidden by brief` | public source, pinned commit | C by source (agent rejected, never registered) | high, read not observed | W11u |
| Antigravity | `not run: not installed, closed source` | vendor docs, v2.39.0 | C-leaning (documented hang) | medium | W11u |
| Copilot CLI | `not run: binary absent, closed source` | vendor docs, cloud-agent page | A-leaning (Claude names are aliases) | medium | W11u |
| Factory Droid | `not run: not installed, closed source` | vendor docs | split per name | medium | W11u |

#### Gemini CLI (public source)

Repository `google-gemini/gemini-cli`. Pinned commit `4206d46ba172d76456a6ffa2b29e60f3615ea5f7` (main HEAD at 2026-12-09T20:01:46Z). Latest release tag `v0.73.0` is `749d4f22852febf6f7e56cc5005ec052b6faffb2`. `agentLoader.ts` and `tools/tool-names.ts` are byte-identical at both (diffed). Method: shallow clone, source reading, nothing executed.

Schema, `packages/core/src/agents/agentLoader.ts:92-116`:

```
const localAgentSchema = z
  .object({
    kind: z.literal('local').optional().default('local'),
    name: nameSchema,
    description: z.string().min(1),
    display_name: z.string().optional(),
    tools: z
      .array(
        z
          .string()
          .refine(
            (val: string) => isValidToolName(val, { allowWildcards: true }),
            {
              message: 'Invalid tool name',
            },
          ),
      )
      .optional(),
    ...
  })
  .strict();
```

`.strict()` at line 116 also rejects unknown frontmatter keys.

`isValidToolName`, `packages/core/src/tools/tool-names.ts:303-363`. It accepts built-in ids (check at `:308`), one legacy alias (`TOOL_LEGACY_ALIASES`, `:313`, only `search_file_content: GREP_TOOL_NAME` at `:209-212`), discovered tools (`DISCOVERED_TOOL_PREFIX`, `:318`), `*` (`:323`) and MCP names. `isMcpToolName` is `name.startsWith('mcp_')` (`tools/mcp-tool.ts:37,43-45`). A name starting `mcp__` is rejected explicitly (`tool-names.ts:335-337`). Everything else returns `false` (`:363`). Matching is case-sensitive.

Built-in ids (`tools/definitions/base-declarations.ts`): `glob`:30, `grep_search`:33, `list_directory`:47, `read_file`:51, `run_shell_command`:56, `write_file`:61, `replace`:65, `google_web_search`:72, `write_todos`:76, `web_fetch`:82, `read_many_files`:86, `activate_skill`:97, `ask_user`:101. None equals a Claude name (`Read`, `Edit`, `Write`, `Glob`, `Grep`, `Bash`, `WebFetch`, `WebSearch`, `Task`, `Agent`, `TodoWrite`, `mcp__s__t`).

A failed validation throws, `agentLoader.ts:384-391`:

```
const result = markdownFrontmatterSchema.safeParse(rawFrontmatter);
if (!result.success) {
  throw new AgentLoadError(
    filePath,
    `Validation failed: ${formatZodError(result.error, 'Agent Definition', rawFrontmatter)}`,
  );
}
```

`loadAgentsFromDirectory` (`agentLoader.ts:657-693`) catches per file, pushes the `AgentLoadError` into `result.errors`, and puts only parsed agents into `result.agents`. `agents/registry.ts:182-186` (project agents) and `:241-248` (user agents) surface each error with `coreEvents.emitFeedback('error', "Agent loading error: ...")` and register only `agents`. Other agent files are unaffected.

What grim writes: `src/install/vendor_gemini.rs:429-431` pushes `("tools", render::comma_list_value(tools))`. `src/install/render.rs:219-228` `comma_list_value` splits on `,`, trims, and returns a YAML sequence of strings. Claude's `tools: Read, Grep` therefore lands as

```
tools:
- Read
- Grep
```

which fails the refine (`Read` is not a Gemini id). Gemini's own docs (`docs/core/subagents.md:338-341`) show `tools: [read_file, grep_search]`. Line 367 reads "List of tool names this agent can use" and "If omitted, it inherits all tools from the parent session."

Verdict: branch C by source, high confidence, not run. The whole agent file is rejected and never registered. It is not branch A (names are not understood) and not branch B (the list is not ignored). An agent with no `tools` field loads. Residual risk: the `emitFeedback('error', ...)` message is read, not observed.

#### Antigravity (closed source, vendor docs)

Docs: `https://antigravity.google/docs/subagents`, fetched 2026-12-09 (HTTP 200). The changelog at `https://antigravity.google/changelog` shows latest `2.39.0`.

Frontmatter table row, verbatim: "`tools` string[] [] Explicit list of tools permitted for this subagent (for example, `read_file`, `edit_file`, `write_file`, `run_command`)."

Known-issue paragraph, verbatim: "Known issue (tool validation): Specifying an unmapped or misspelled tool name in the tools list may cause the subagent process to hang during execution. Double-check exact tool names (such as `read_file` or `run_command`) when configuring custom subagents. Enhanced schema validation and a fix for this behavior are planned for an upcoming update."

The page example uses `tools: [read_file, run_command, send_message]`. No Claude name appears among the documented ids. Grim writes the list as a YAML sequence (`src/install/vendor_antigravity.rs`, header lines 35-37).

Verdict: C-leaning (the vendor documents a hang), medium confidence, hedged by "may". Not run.

#### Copilot CLI (closed source, vendor docs)

`github/copilot-cli` is public but holds no source (root: `.github LICENSE.md README.md changelog.md container install.sh`). Latest release `v1.0.124`, tag sha `41265c99f35b052d24c7bd66d02f1435000856f9`, published 2026-12-09T15:24:44Z.

Docs: `https://docs.github.com/api/article/body?pathname=/en/copilot/reference/custom-agents-configuration` (HTTP 200), the cloud-agent and IDE configuration page. Verbatim:

- "All unrecognized tool names are ignored, which allows product-specific tools to be specified in an agent profile without causing problems."
- "The following tool aliases are available for custom agents. All aliases are case insensitive:" with rows `execute` = `shell`, `Bash`, `powershell`; `read` = `Read`, `NotebookRead`; `edit` = `Edit`, `MultiEdit`, `Write`, `NotebookEdit`; `search` = `Grep`, `Glob`; `agent` = `custom-agent`, `Task`; `web` = `WebSearch`, `WebFetch`; `todo` = `TodoWrite`.
- "* If no tools are specified, all available tools are enabled / * An empty tools list (`tools: []`) disables all tools / * A specific list (`tools: [...]`) enables only those tools"

The CLI reference (`.../copilot-cli-reference/cli-command-reference`, "Custom agent frontmatter fields") says: "`tools` string[] No Tools available to the agent. Default: `["*"]` (all tools). Include `*` anywhere in the list to grant full tool access". It does not repeat the alias table.

Verdict: A-leaning, medium confidence. Caveat: the alias page is the cloud-agent reference, and no page states that the CLI uses the same alias table. `.agents/upstream-watchlist.md` records earlier live Copilot probes on CLI 1.0.88 (2026-09-28), with no tools-list probe. Not run.

#### Factory Droid (closed source, vendor docs)

Docs: `https://docs.factory.ai/cli/configuration/custom-droids.md` (HTTP 200, redirects to `https://docs.factory.com/harness/subagents`), fetched 2026-12-09.

- Lines 98, 146, 326, examples: `tools: ["Read", "Grep", "Glob", "WebSearch"]`, `tools: ["Read", "Grep"]`, `tools: ["Read", "LS", "Grep", "Glob"]`.
- Line 110: "`tools` | Omit to allow all tools, use a category string (for example `read-only`), or pass an array of tool IDs. Tool IDs are case-sensitive."
- Line 113: "`DroidValidator` reports errors (invalid names, unknown models, unknown or forbidden tools) and warnings ... when a file loads."
- Line 131: "Arrays must use valid IDs from this table or exact registered MCP tool IDs. Unknown IDs cause a validation error."
- Lines 123-129, categories: `edit` = `Create`, `Edit`, `ApplyPatch`; `execute` = `Execute`; `web` = `WebSearch`, `FetchUrl`.
- Lines 306-315: the Claude Code import flow "maps tool names to Factory tools, warning on any that have no equivalent". Grim does not use it. It writes the list directly (`src/install/vendor_droid.rs:440-441`, `comma_list_value`).

Verdict: split per name. `Read`, `Grep`, `Glob`, `LS`, `Edit`, `WebSearch` are valid Droid ids. `Bash`, `Write`, `WebFetch` differ from `Execute`, `Create`, `FetchUrl` and fall under "Unknown IDs cause a validation error". The docs do not say whether the validator rejects or warns. Known grim gap: a lone category (`tools: read-only`) renders as an array (`.agents/upstream-watchlist.md`, Droid agent-kind row). Not run.

### R5: OpenCode v1.19.6 and Kilo 7.8.44 permission key sets and defaults

Method: shallow clones, source reading, nothing executed.

#### OpenCode v1.19.6

Repository `sst/opencode` (redirects to `anomalyco/opencode`). Tag `v1.19.6` is commit `f4e363c8295fa90a03dddc451882fffe8fbce357` (lightweight tag; `packages/opencode/package.json` has `"version": "1.19.6"`). Paths below are under that tree.

V1 key set, `packages/core/src/v1/config/permission.ts:17-36`:

```
const InputObject = Schema.StructWithRest(
  Schema.Struct({
    read: Schema.optional(Rule),
    edit: Schema.optional(Rule),
    glob: Schema.optional(Rule),
    grep: Schema.optional(Rule),
    list: Schema.optional(Rule),
    bash: Schema.optional(Rule),
    task: Schema.optional(Rule),
    external_directory: Schema.optional(Rule),
    todowrite: Schema.optional(Action),
    question: Schema.optional(Action),
    webfetch: Schema.optional(Action),
    websearch: Schema.optional(Action),
    lsp: Schema.optional(Rule),
    doom_loop: Schema.optional(Action),
    skill: Schema.optional(Rule),
  }),
  [Schema.Record(Schema.String, Rule)],
)
```

- 15 typed keys, equal to the spec list. Only the order differs. Order matters for emit order only.
- `Action` is `ask|allow|deny` (line 5). `Rule` is `Action | Record<string, Action>` (line 11).
- The key set is open. The rest record admits any other string key as a `Rule` (for example `plan_enter`, `plan_exit`, MCP keys `<server>_<tool>`). `OPENCODE_V1_PERMISSION_KEYS` is a grim-owned list, not an upstream-closed enum.
- `todowrite`, `question`, `webfetch`, `websearch`, `doom_loop` take an Action string only. `read`, `edit`, `glob`, `grep`, `list`, `bash`, `task`, `external_directory`, `lsp`, `skill` take a string or a map.
- `propertyOrder: "original"` keeps user key order (comment at lines 14-16). A bare string config `permission: "allow"` becomes `{"*": "allow"}` (lines 40-41).
- Agent-level `permission` uses the same `ConfigPermissionV1.Info` (`packages/core/src/v1/config/agent.ts:38`). Unknown top-level agent keys go into `options` (`agent.ts:43-66`). Legacy `tools: {name: bool}` maps to permission entries (`agent.ts:68-77`; `packages/opencode/src/config/config.ts:567-578`).

Defaults, `packages/opencode/src/agent/agent.ts:119-136`:

```
const defaults = Permission.fromConfig({
  "*": "allow",
  doom_loop: "ask",
  external_directory: {
    "*": "ask",
    ...Object.fromEntries(whitelistedDirs.map((dir) => [dir, "allow"])),
  },
  question: "deny",
  plan_enter: "deny",
  plan_exit: "deny",
  // mirrors github.com/github/gitignore Node.gitignore pattern for .env files
  read: {
    "*": "allow",
    "*.env": "ask",
    "*.env.*": "ask",
    "*.env.example": "allow",
  },
})
```

- `whitelistedDirs` (`agent.ts:108-113`): `Truncate.GLOB`, `<tmp>/*`, each skill directory `/*`, each reference directory `/*`.
- `list`, `todowrite`, `lsp`, `skill`, `bash`, `edit`, `glob`, `grep`, `webfetch`, `websearch`, `task` have no default of their own and fall under `"*": "allow"`. `question`, `plan_enter`, `plan_exit` default to `deny`. `doom_loop` and `external_directory` default to `ask`.
- Global config: `const user = Permission.fromConfig(cfg.permission ?? {})` (`agent.ts:138`). Each built-in agent is `merge(defaults, <patch>, user)`. Examples: build sets `question: allow`, `plan_enter: allow` (`agent.ts:145-152`); general sets `todowrite: deny` (`agent.ts:185-191`).
- Custom agent (`agent.ts:267-294`): starts from `merge(defaults, user)` (line 277), then `item.permission = Permission.merge(item.permission, Permission.fromConfig(value.permission ?? {}))` (line 293). Agent permission is appended after defaults and global config. The last match wins: `evaluate` uses `findLast` (`packages/opencode/src/permission/index.ts:28-38`); `merge` is plain concatenation (`:200-202`).
- After all agents are built, `external_directory: {Truncate.GLOB: allow}` is appended to every agent unless an explicit deny of that exact pattern exists (`agent.ts:296-310`).
- The `explore` agent (`agent.ts:196-218`) sets `"*": deny`, then allows `grep`, `glob`, `list`, `bash`, `webfetch`, `websearch`, `read`, with `external_directory: readonlyExternalDirectory`. It is the only built-in user of `list` and uses the same deny-first shape as the derived block.
- `OPENCODE_PERMISSION` merges into `result.permission` (`config/config.ts:559-565`).

Evaluation and tool hiding:

- `evaluate` (`permission/index.ts:28-38`): the last rule whose permission and pattern both wildcard-match wins. No match returns `ask`.
- `disabled` (`permission/index.ts:204-214`): a tool is hidden from the model only when the last rule matching its permission has `pattern === "*"` and `action === "deny"`. `write`, `edit`, `apply_patch` map to `edit`. MCP resource list and read tools map to `read`. The derived `read` map (last rule `*.env.example: allow`) leaves `read` visible. A flat `"*": deny` hides everything not re-allowed, including `skill`, `lsp`, `question`, `plan_*`. `session/llm/request.ts:208-213` applies it to `merge(agent.permission, session permission)`; `session/system.ts:108` uses it to hide the skills section.
- Permission names asked by tools (`ctx.ask({permission: ...})`): `read` (`tool/read.ts:256`), `edit` (`edit.ts:103,146`; `write.ts:55`; `apply_patch.ts:207`), `glob` (`glob.ts:29`), `grep` (`grep.ts:40`), `bash` (`shell/id.ts:16`; `shell.ts:284`), `task` (`task.ts:121`), `skill` (`skill.ts:28`), `lsp` (`lsp.ts:57`), `webfetch` (`webfetch.ts:40`), `websearch` (`websearch.ts:120`), `todowrite` (`todo.ts:25`), `external_directory` (`external-directory.ts:36`; `shell.ts:271`), `doom_loop` (`session/processor.ts:373`), and the `question` tool (`tool/registry.ts:223,233`).
- No tool asks `list`, and the registry has no list tool (`tool/registry.ts:209-249`). `list` is schema-only at this tag: harmless and inert.

Task-spawned subagent sessions, `packages/opencode/src/agent/subagent-permissions.ts:14-27`:

```
const canTask = input.subagent.permission.some((rule) => rule.permission === "task")
const canTodo = input.subagent.permission.some((rule) => rule.permission === "todowrite")
return [
  ...input.parentSessionPermission.filter((rule) => rule.permission === "external_directory" || rule.action === "deny"),
  ...(canTodo ? [] : [{ permission: "todowrite", pattern: "*", action: "deny" }]),
  ...(canTask ? [] : [{ permission: "task", pattern: "*", action: "deny" }]),
]
```

Used at `tool/task.ts:139-155`. The session permission is merged after the agent's (`session/llm/request.ts:208-213`). OpenCode adds no `question` deny. Without a derived block, a task-spawned subagent cannot use `todowrite`. The derived `todowrite: allow` keeps it available.

Docs drift, `packages/web/src/content/docs/permissions.mdx:168-187`: the page says `.env` reads default to `"deny"` (`"*.env": "deny"`, `"*.env.*": "deny"`). Source (`agent.ts:132-134`) has `ask`. The page lists neither `list` nor `todowrite`. Grim docs must cite the source, not the page.

#### Kilo 7.8.44

Repository `Kilo-Org/kilocode`, tag `v7.8.44` is commit `e3dedc5ab692910962d10905a4d7a8b68727d98e`. `packages/opencode/package.json`: `"name": "@kilocode/cli"`, `"version": "7.8.44"`. A fork of the OpenCode V1 code; changes carry `kilocode_change`.

`ConfigPermissionV1`, `packages/core/src/v1/config/permission.ts:18-44`. Diff against OpenCode v1.19.6 `permission.ts`:

```
< export const Action = Schema.Literals(["ask", "allow", "deny"]).annotate(...)
> export const Action = Schema.NullOr(Schema.Literals(["ask", "allow", "deny"])) // kilocode_change - nullable allows null as a delete sentinel
> markdown_source: Schema.optional(Rule), // kilocode_change - explicitly authorize external agent/command sources
> agent_manager: Schema.optional(Rule), // kilocode_change
> notebook_read: Schema.optional(Rule),
> notebook_edit: Schema.optional(Rule),
> notebook_execute: Schema.optional(Rule),
> input === null || typeof input === "string" ? { "*": input } : input // kilocode_change   (normalizeInput)
```

Full Kilo set (20): `read edit glob grep list bash task external_directory markdown_source todowrite question webfetch websearch lsp doom_loop skill agent_manager notebook_read notebook_edit notebook_execute`, plus the same open rest record. The value shapes of the 15 shared keys are unchanged. Kilo contains OpenCode's key set. The sets are not equal. R5's condition ("equals or contains") holds.

Defaults, `packages/opencode/src/agent/agent.ts:136-158` (`baseDefaults`): the same as OpenCode (`"*": allow`, `doom_loop: ask`, `external_directory: {"*": ask, <whitelist>: allow}`, `question: deny`, `plan_enter` and `plan_exit` `deny`, the `read` map at lines 151-157) plus `suggest: deny` (143), `repo_clone: deny` and `repo_overview: deny` (148-149). `whitelistedDirs` (122-129) also holds `Global.Path.config/*` and `KilocodePaths.globalDirs()/*`. `defaults = merge(baseDefaults, kilo.defaultsPatch)` (162). `defaultsPatch` (`kilocode/agent/index.ts:396-410`) adds a `bash` allowlist map, `recall`, `kilo_memory_recall`, `kilo_memory_save`, board entries, client-gated `notebook_*`, `browser_open`, and `edit: ask` for JetBrains. A custom agent is `merge(defaults, user)` (`agent.ts:342`), then `merge(item.permission, fromConfig(value.permission))` (`agent.ts:362`). Agent permission comes last and the last match wins (`permission/index.ts:122-137`, `findLast`). The `Truncate.GLOB` allow is appended after (`agent.ts:441-455`). `fromConfig` skips `null` values (`permission/index.ts:709-730`). `disabled` is identical to OpenCode's (`:753-761`).

Kilo rules that touch the derived block:

- `external_directory` is evaluated by `ExternalDirectoryPermission.evaluate` (`permission/index.ts:140-145`, `:166`, `:284`, `:290`). It filters out any rule with `permission === "*" && pattern === "*" && action === "deny"` (`kilocode/permission/external-directory.ts:4-14`; `kilocode/permission/rule.ts:15-17`, `mode()`). The derived `"*": deny` therefore never denies external directories in Kilo. An explicit `external_directory: ask` would only narrow Kilo's own allow-whitelist (Kilo config directories and global directories, `agent.ts:122-129`) to `ask`. The Kilo block omits `external_directory`.
- `ReadPermission.harden` (`kilocode/permission/read.ts:13-21`): a broad allow for `read` on `*.env` or `*.env.*` (not `*.env.example`) becomes `ask`. The derived guarded `read` map is redundant but harmless for Kilo.
- Subagent sessions: `kilocode/tool/task.ts:195-203`, `permissions()`, returns `[task deny (unless task), question deny, suggest deny, ...rules]`. `question: allow` has no effect in a Kilo task-spawned subagent. It still applies to an agent run as a primary agent.
- The Kilo plan guard (`kilocode/agent/index.ts:341-375`) uses the same deny-first shape with the `read` map, `list: allow` and `question: allow`. This is precedent for the derived shape.
- `doom_loop`: same call as OpenCode (`session/processor.ts:528`).

#### Comparison with spec §C7

| Spec statement | Source | Result |
|---|---|---|
| `OPENCODE_V1_PERMISSION_KEYS`: the 15 keys | `core/src/v1/config/permission.ts:19-34` | Same 15 members; upstream order differs; upstream set is open. Emit order stays the spec's const order. |
| Item 1: `"*": deny` first | `evaluate` uses `findLast` | Correct for OpenCode. Kilo identical except `external_directory`. |
| Item 3: `todowrite: allow`, `question: allow` | defaults: no `todowrite` rule, `question: deny` | `question: allow` widens, as stated; Kilo child sessions re-deny it. `todowrite: allow` keeps todo in OpenCode task-spawned children. |
| Item 3: `external_directory: ask` | default is a map with `"*": ask` | Correct for OpenCode; the `Truncate.GLOB` allow stays after it. Not applicable to Kilo. |
| Item 3: `doom_loop: ask` | `agent.ts:121` | Matches the V1 default. |
| Item 3: `list: allow` | key in schema, no tool uses it | Inert at v1.19.6. Keep. |
| Item 4: `read` map | `agent.ts:130-135` | Exact V1 default, same order. |
| Agent permission appended after defaults and global config | `agent.ts:138-152, 293` | Confirmed. |
| Kilo `ConfigPermissionV1` not read yet | Kilo `permission.ts:18-44` | Read: contains the 15 keys plus five. |

## Design Patterns Worth Considering

- **Deny-first derived block.** OpenCode's `explore` agent (`agent.ts:196-218`) and Kilo's plan guard (`kilocode/agent/index.ts:341-375`) both use `"*": deny` first, then allows. The derived block follows the same shape.
- **Remove then install as the forcing route (R4).** A missing recorded output makes the integrity gate re-render that output (`src/install/installer.rs:2184`). The route is per file.

## Key Findings

1. P1 is true on grim 0.17.0 and on the tip: CD-1 stands, and gate P1-FAIL does not apply.
2. P2 is true: `grim install` on an unchanged pin does not re-render after a renderer change (`unchanged`, bytes intact).
3. R4 is true and works per output file: the removed OpenCode file was rewritten with status `updated`, the intact Kilo file kept its old bytes.
4. P3 did not run for any of the four harnesses. Gemini CLI source proves branch C at the parser. The other three have documentation signals only.
5. OpenCode v1.19.6 names the 15 spec keys, and the key set is open. `list` is inert at that tag.
6. Kilo 7.8.44 contains the 15 keys plus `markdown_source`, `agent_manager`, `notebook_read`, `notebook_edit`, `notebook_execute`. Kilo drops the catch-all `"*": deny` for `external_directory`, so the Kilo block omits that entry.

## Recommendation

- Ship W11u for Copilot, Gemini, Droid and Antigravity (R2). A live run is a follow-up. It may move Gemini to branch C text ("may not load"), and may move Copilot to branch A.
- Derive the Kilo block from `OPENCODE_V1_PERMISSION_KEYS`, without `external_directory`.
- Keep `list: allow` (forward-compatible), `todowrite: allow` and `question: allow` as the spec has them. Document that Kilo subagent sessions still deny `question`.
- Name the route "remove the installed file, then `grim install`" in the changelog, and say it works per output file.

## Not checked

- No live run of any P3 harness, OpenCode or Kilo. Source reading and docs only.
- Kilo's managed and MDM permission layers (`kilocode/permission/managed*.ts`, `config.mdmPermissions`). They can only add rules after the agent's.
- Copilot CLI alias behaviour on the CLI itself.
- The Droid validator outcome for an unknown id (reject or warn).
- OpenCode 2.x (V2) behaviour. Out of scope (W2).

## Sources

| Source | Type | Date | Relevance |
|--------|------|------|-----------|
| `google-gemini/gemini-cli` at `4206d46ba172d76456a6ffa2b29e60f3615ea5f7` and tag `v0.73.0` | Repo | 2026-12-09 | Agent `tools` schema, loader, registry |
| `https://antigravity.google/docs/subagents` | Docs | 2026-12-09 | `tools` field and known-issue paragraph |
| `https://docs.github.com/api/article/body?pathname=/en/copilot/reference/custom-agents-configuration` | Docs | 2026-12-09 | Copilot tool aliases, unknown names ignored |
| `https://docs.factory.ai/cli/configuration/custom-droids.md` | Docs | 2026-12-09 | Droid tool ids and validation |
| `sst/opencode` tag `v1.19.6` (`f4e363c8295fa90a03dddc451882fffe8fbce357`) | Repo | 2026-12-09 | V1 permission schema and defaults |
| `Kilo-Org/kilocode` tag `v7.8.44` (`e3dedc5ab692910962d10905a4d7a8b68727d98e`) | Repo | 2026-12-09 | `ConfigPermissionV1`, Kilo evaluation rules |
| grim 0.17.0 release asset, tip `e70665407f6ae427d20af3818686c9c1ff360517` | Binaries | 2026-12-09 | P1, P2, R4 runs |

## Search terms

Durable terms for a later search: `native vendor keys proofs`, `P1 hooks mcpServers verbatim claude qoder`, `P2 unchanged renderer change`, `R4 remove installed file grim install updated`, `W11u tool names passed as written`, `Q9 Claude-named tools`, `OPENCODE_V1_PERMISSION_KEYS`, `ConfigPermissionV1`, `StructWithRest`, `external_directory Truncate.GLOB`, `ExternalDirectoryPermission.evaluate`, `deriveSubagentSessionPermission`, `ReadPermission.harden`, `isValidToolName`, `agentLoader localAgentSchema`, `AgentLoadError`, `custom-agents-configuration tool aliases`, `DroidValidator`, `Antigravity known issue tool validation`, `opencode v1.19.6`, `kilocode 7.8.44`, `--kind agent`.
