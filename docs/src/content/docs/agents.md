---
title: "Agent Artifacts"
description: "Skills teach an agent a capability and rules constrain it — an agent bundles both into a reusable persona Grimoire can install."
---
<!-- doc_type: reference -->

Skills teach an agent a capability and rules constrain it; an **agent
artifact** defines an agent itself — a named, delegatable assistant with
its own system prompt, model, and tool access.

## Why one canonical file {#why-canonical}

Every major AI client has grown such a definition format: [Claude Code
subagents][claude-subagents-docs], [OpenCode agents][opencode-agents-docs],
[Copilot CLI custom agents][copilot-agents-docs], and [OpenAI Codex
agents][codex-subagents-docs]. Three of the four read a Markdown file with
YAML frontmatter whose body is the system prompt — but each with its own
field names, its own directory, and its own quirks. Codex takes a different
path entirely: it reads TOML. Teams end up copy-pasting near-identical
agent files between repositories and editing four variants by hand.

Grimoire treats an agent like any other artifact: author **one canonical
file**, publish it once, and let `grim install` project it into each
client's native format — the same model that powers
[vendor-specific metadata][vendor-metadata] for skills and rules.

## The canonical format {#format}

An agent is a single `.md` file. Unlike a [rule](./concepts.md), the
frontmatter is **required** — every client needs at least a description
to route work to the agent:

```yaml
# code-reviewer.md
---
name: code-reviewer
description: Reviews diffs for correctness, security, and style.
model: sonnet
tools: Read,Grep,Bash
metadata:
  summary: Multi-pass diff reviewer
  keywords: review,quality
  claude.memory: project
  opencode.mode: subagent
  opencode.temperature: "0.2"
---
You are a code reviewer. Analyze the diff and report specific,
actionable findings.
```

The body below the frontmatter is the agent's system prompt and installs
verbatim for every client.

### Common fields {#common-fields}

| Field | Required | Type | Validation |
|---|---|---|---|
| `name` | yes | string | Must equal the file stem (`code-reviewer.md` ⇒ `code-reviewer`); lowercase letters, digits, hyphens, periods — see [Names](./artifacts.md#names) |
| `description` | yes | string | Free text — when a client should delegate to this agent |
| `model` | no | string | Passed through verbatim to each client; **no alias translation** |
| `tools` | no | string | Comma-separated tool list, projected into each client's native shape |
| `metadata` | no | string→string map | Catalog keys (`summary`, `keywords`) plus [vendor-namespaced keys][vendor-metadata] (`<vendor>.<field>`) |

The name-equals-stem rule exists because [OpenCode][opencode-agents-docs]
derives an agent's identity from its filename; Grimoire enforces the rule
for every client so the identity is consistent everywhere.

Everything a single vendor understands — Claude's `permissionMode`,
OpenCode's `temperature`, Copilot's tool restrictions — is authored as a
`<vendor>.<field>` string key inside `metadata`. The full key tables live
in the [vendor metadata reference][vendor-agent-registries]. A field grim does
not type, including an object such as `hooks` or `permission`, is authored as a
[native key](#native-fields).

### Override precedence {#override-precedence}

The common `model` and `tools` fields are *defaults*. When a vendor key
lifts to the same native field, the vendor key **wins for that vendor** —
silently, because the collision is the documented escape hatch:

```yaml
model: sonnet
metadata:
  claude.model: opus                       # Claude installs model: opus
  opencode.model: anthropic/claude-sonnet-4-5  # OpenCode gets this instead of "sonnet"
```

This matters most for `model`: [Claude Code][claude-subagents-docs] reads
aliases like `sonnet`, while [OpenCode][opencode-agents-docs] expects a
`provider/model-id` string. Grimoire deliberately does **not** translate
between the two — set `opencode.model` when the common value is not what
OpenCode needs.

## What each client receives {#emit-matrix}

On install, grim projects the canonical agent file into each client's native
format, or declines it — either because the client ships no ownable agent
surface at all, or because it does and grim has not built that render yet
(the table below says which). Agents are the least uniform kind — only a
minority of clients have a file format grim currently renders, and the rest
decline.

| Client | Output | What grim projects |
|---|---|---|
| [Claude Code][claude-subagents-docs] | `.md` + YAML frontmatter | the canonical format verbatim — a plain agent installs byte-identical (`generated: false`), no provenance comment; a top-level key that runs commands needs [consent](#verbatim-keys) |
| [OpenCode][opencode-agents-docs] | `.md`, no frontmatter | `name` dropped (the filename is the identity), `tools` becomes a derived [`permissions` list](#derived-permission) (the `permission` block under `format = "v1"`), `opencode.*` lifted; provenance comment |
| [Copilot CLI][copilot-agents-docs] | `.md` + YAML frontmatter | `tools` emitted as a YAML **list** (an [unverified limit](#tool-limits)), `copilot.*` lifted; provenance comment |
| [Codex][codex-subagents-docs] | **TOML** (`<name>.toml`) | body → `developer_instructions`, `tools` dropped with a [warning](#tool-limits), `codex.*` lifted; `#` provenance |
| [Cursor][cursor-subagents-docs] | `.md` + YAML frontmatter | `cursor.*` lifted (`model`, `readonly`, `is_background`), `tools` dropped with a [warning](#tool-limits); provenance comment |
| [Gemini CLI][gemini-subagents-docs] | `.md` + YAML frontmatter | `gemini.*` lifted (`model`, `temperature`, `max_turns`, `timeout_mins`, `kind`), `tools` passed as written (an [unverified limit](#tool-limits)); loaded only when `experimental.enableAgents` is on (the default) |
| [Kiro][kiro-docs] | not supported | agents declined — the Kiro CLI expects an incompatible schema in the same directory ([kiro #8040]) |
| [Junie][junie-subagents-docs] | `.md` + YAML frontmatter | `tools` emitted as a YAML **list**, `junie.*` lifted (`permissionMode`, `reasoningLevel`, `maxTurns`); an agent whose name does not match `[a-z][a-z0-9_-]*` (a leading digit or a `.`) is skipped for Junie with a warning, never renamed; provenance comment |
| [Zed][zed-docs] | not supported | agents declined — external agents run over ACP with no installable file |
| [Amp][amp-docs] | not supported | agents declined — subagents are spawned at runtime with no file format |
| [Antigravity][antigravity-subagents-docs] | `.md` + YAML frontmatter | `tools` emitted as a YAML **list** (upstream types it `string[]`, an [unverified limit](#tool-limits)); nothing lifted — no `antigravity.*` registry yet |
| [Cline][cline-docs] | not supported | agents declined — not rendered by grim yet |
| [Droid][droid-docs] | `.md` + YAML frontmatter (a custom droid) | `tools` emitted as a YAML **list** of tool ids, `model` verbatim (`inherit` included), `droid.reasoning-effort` lifted to `reasoningEffort`, tool ids an [unverified limit](#tool-limits); a name containing `.` is skipped with a warning, and a dotted frontmatter `name` under an accepted binding is written as the binding name; provenance comment |
| [Goose][goose-agents-docs] | `.md` + YAML frontmatter | `name`, `description` and `model` only, `tools` dropped with a [warning](#tool-limits); nothing lifted — no `goose.*` registry; provenance comment |
| [Warp][warp-docs] | not supported | agents declined — agent profiles are Settings-UI-only |
| [OpenClaw][openclaw-docs] | not supported | agents declined — subagents are runtime-only, nothing on disk |
| [Kilo][kilo-agents-docs] | `.md` + YAML frontmatter | OpenCode's shape: `name` dropped (the filename is the identity), `tools` becomes a derived [`permission` block](#derived-permission), `kilo.*` lifted; provenance comment |
| [Qoder][qoder-subagents-docs] | `.md` + YAML frontmatter | Claude Code's format — a plain agent installs byte-identical (`generated: false`); nothing lifted — no `qoder.*` registry yet; the same [consent rule](#verbatim-keys) for top-level keys |

The canonical format **is** Claude Code's native subagent format, so a plain
agent — one with no `<vendor>.<field>` metadata keys — installs for Claude
and [Qoder][qoder-subagents-docs], which reads the same format,
byte-identical to the published file (`generated: false`). Every other output
is a generated transform carrying a provenance comment; editing one by hand is
detected as [drift][vendor-drift], exactly like any generated file. See the
[client compatibility matrix][clients-matrix] for the full support picture and
the per-vendor [agent registries][vendor-agent-registries] for the lifted
`<vendor>.*` keys.

## Install locations {#locations}

These concrete paths are **not** part of the stability contract — vendor render
layout may change in any minor release (see [stability][stability-unstable]).

**Project scope:**

| Client | Path |
|---|---|
| [Claude Code][claude-subagents-docs] | `.claude/agents/<name>.md` |
| [OpenCode][opencode-agents-docs] | `.opencode/agents/<name>.md` |
| [Copilot CLI][copilot-agents-docs] | `.github/agents/<name>.md` |
| [Codex][codex-subagents-docs] | `.codex/agents/<name>.toml` |
| [Cursor][cursor-subagents-docs] | `.cursor/agents/<name>.md` |
| [Gemini CLI][gemini-subagents-docs] | `.gemini/agents/<name>.md` |
| [Junie][junie-subagents-docs] | `.junie/agents/<name>.md` — never the shared `.agents/` Junie also reads |
| [Antigravity][antigravity-subagents-docs] | `.agents/agents/<name>.md` |
| [Goose][goose-agents-docs] | `.goose/agents/<name>.md` — Goose's own directory, not the shared `.agents/agents/` Antigravity writes |
| [Kilo][kilo-agents-docs] | `.kilo/agents/<name>.md` |
| [Qoder][qoder-subagents-docs] | `.qoder/agents/<name>.md` |
| [Droid][droid-docs] | `.factory/droids/<name>.md` |

**Global scope** (native user-level discovery directories, honoring each
client's directory-override variable — the same resolution as
[skill discovery][vendor-discovery]):

| Client | Path | Env override |
|---|---|---|
| [Claude Code][claude-subagents-docs] | `~/.claude/agents/<name>.md` | `$CLAUDE_CONFIG_DIR/agents/` |
| [OpenCode][opencode-agents-docs] | `~/.config/opencode/agents/<name>.md` (XDG) | `$OPENCODE_CONFIG_DIR/agents/` |
| [Copilot CLI][copilot-agents-docs] | `~/.copilot/agents/<name>.md` | `$COPILOT_HOME/agents/` |
| [Codex][codex-subagents-docs] | `~/.codex/agents/<name>.toml` | `$CODEX_HOME/agents/` |
| [Cursor][cursor-subagents-docs] | `~/.cursor/agents/<name>.md` | None — `CURSOR_CONFIG_DIR` is not honored |
| [Gemini CLI][gemini-subagents-docs] | `~/.gemini/agents/<name>.md` | `$GEMINI_CLI_HOME/.gemini/agents/` — the variable replaces the home directory, so the `.gemini` segment is still appended. No `GEMINI_CONFIG_DIR` exists upstream |
| [Junie][junie-subagents-docs] | `~/.junie/agents/<name>.md` | `$JUNIE_HOME/agents/` — the variable replaces the entire `~/.junie` tree |
| [Antigravity][antigravity-subagents-docs] | `~/.gemini/config/agents/<name>.md` | None found in current docs |
| [Goose][goose-agents-docs] | `~/.goose/agents/<name>.md` | None — `$GOOSE_PATH_ROOT` does not move it |
| [Kilo][kilo-agents-docs] | `~/.config/kilo/agents/<name>.md` (XDG) — not the `~/.kilo` skills root | `$XDG_CONFIG_HOME/kilo/agents/` |
| [Qoder][qoder-subagents-docs] | `~/.qoder/agents/<name>.md` | `$QODER_CONFIG_DIR/agents/` — the variable replaces the entire `~/.qoder` tree |
| [Droid][droid-docs] | `~/.factory/droids/<name>.md` | None found in current docs |

Unlike global rules, Copilot agents have a real user-level home — no
inert-install warning applies.

## Publishing {#publishing}

`grim build` and `grim release` need `--kind agent` for an agent file:

```sh
grim build ./code-reviewer.md --kind agent
grim release ./code-reviewer.md ghcr.io/acme/code-reviewer:1.0.0 --kind agent
```

The flag is required because a bare `.md` path is indistinguishable from a
[rule](./publishing.md) by shape — and rules accept arbitrary frontmatter,
so guessing from content would silently flip kinds. When a file released
as a rule carries both `name` and `description`, grim warns that it looks
like an agent definition.

Publishing runs the same gate as skills and rules: every
`<vendor>.<field>` metadata key is validated against the vendor
registries, and an invalid literal (say `claude.permission-mode: yolo`)
fails the release with exit 65 before anything reaches the registry. The
artifact publishes with a `com.grimoire.kind` annotation of `agent`, so
[`grim add`](./commands.md#add) infers the kind with no flag.

Catalog metadata (`summary`, `keywords`) is authored in the `metadata`
map, like a skill — see [catalog metadata](./publishing.md#metadata).

## Consuming {#consuming}

Agents ride the standard lifecycle. Declarations live in an `[agents]`
table of `grimoire.toml`; the lock carries `[[agent]]` entries; and
[bundles](./concepts.md#bundles) accept agent members alongside skills
and rules:

```sh
grim add ghcr.io/acme/code-reviewer:1     # kind inferred from com.grimoire.kind
grim install                               # projects into every selected client
grim status                                # shows the agent row
grim uninstall agent code-reviewer         # removes files + declaration
```

## Tool limits per client {#tool-limits}

The common `tools` field limits what an agent may call, but only some clients
can enforce it. Grim says which, at `grim build` and again at `grim install`.
Neither warning changes an exit code.

| Clients | What grim writes | Warning |
|---|---|---|
| [Claude Code][claude-subagents-docs], [Qoder][qoder-subagents-docs], [Junie][junie-subagents-docs] | the tool list, as a limit | none |
| [OpenCode][opencode-agents-docs], [Kilo][kilo-agents-docs] | a [derived `permissions` list](#derived-permission) for OpenCode, a `permission` block for Kilo | warnings about names that do not translate |
| [Codex][codex-subagents-docs], [Cursor][cursor-subagents-docs], [Goose][goose-agents-docs] | nothing: the client has no way to limit tools | `agent '<name>' for <client>: cannot limit tools; installed with every tool` |
| [Copilot CLI][copilot-agents-docs], [Gemini CLI][gemini-subagents-docs], [Droid][droid-docs], [Antigravity][antigravity-subagents-docs] | the tool names as written | `agent '<name>' for <client>: tool names are passed as written; <client> may not limit them` |

For the last row no live run showed whether the client enforces the list, so
grim hedges instead of claiming a limit. A skill's `claude.disallowed-tools`
behaves alike. Only Claude applies it, and every other client draws
`skill '<name>' for <client>: 'claude.disallowed-tools' has no equivalent;
installed without the limit`. At build the line names the clients together; an
install prints it per installed client, a dev install included.

## Derived OpenCode and Kilo permissions {#derived-permission}

[OpenCode][opencode-agents-docs] and [Kilo][kilo-agents-docs] dropped the
`tools` field. Grim derives their replacement from the common `tools`, so a
limit you wrote for Claude holds there too. It applies at project and global
scope, and `tools` itself is still not written.

The replacement has two shapes. Kilo, and OpenCode with
`options.vendors.opencode.format` set to `v1`, read a `permission` block.
OpenCode in its V2 agent format reads a `permissions` list of rules. Grim
writes the V2 list for OpenCode unless `format` is `v1`, and it may move that
default again in a later release; an explicit value pins it. Kilo is
unaffected by the key.

An agent with `tools: Read,Grep` installs for OpenCode with this list:

```yaml
permissions:
- action: "*"
  resource: "*"
  effect: deny
- action: read
  resource: "*"
  effect: allow
- action: read
  resource: "*.env"
  effect: ask
- action: read
  resource: "*.env.*"
  effect: ask
- action: read
  resource: "*.env.example"
  effect: allow
- action: grep
  resource: "*"
  effect: allow
- action: todowrite
  resource: "*"
  effect: allow
- action: question
  resource: "*"
  effect: allow
- action: external_directory
  resource: "*"
  effect: ask
```

The catch-all `deny` comes first and the rules after it open what you listed.
Each translated tool becomes one `*` rule. `read` becomes four, because the
`.env` patterns match OpenCode's own defaults, so the list does not open a file
OpenCode would have asked about.

Under `format = "v1"`, and for Kilo, the same agent installs with this block:

```yaml
permission:
  "*": deny
  read:
    "*": allow
    "*.env": ask
    "*.env.*": ask
    "*.env.example": allow
  grep: allow
  list: allow
  todowrite: allow
  question: allow
  external_directory: ask
  doom_loop: ask
```

The catch-all `"*": deny` comes first because the last matching rule wins.

Grim always adds keys beyond your list:

- `todowrite: allow` keeps the todo tool available in sub-sessions.
- `question: allow` matches Claude, which grants its equivalent unlisted. It
  widens OpenCode's default `question: deny` for an agent run as the primary.
- `external_directory: ask` is OpenCode's default for paths outside the
  project. Without it the catch-all would deny skill files and other
  directories a Claude agent with `Read` can read.
- `doom_loop: ask` is OpenCode's default. Only the V1 block carries it.

In the V1 block, `list: allow` is added when `read`, `grep` or `glob` is
allowed. OpenCode 1.19 asks no `list` permission yet, so the key is inert and
forward-compatible. The V2 list has no `list`, `lsp` or `doom_loop` action, so
it writes none of them.

The Kilo block is the same as the V1 block without `external_directory`. Kilo drops the
catch-all when it checks that key, so a derived `ask` would only narrow Kilo's
own allow-list.

### The V2 list and OpenCode 1.x {#derived-permission-v2}

OpenCode 2.x reads the V2 list. OpenCode 1.x does not: it passes the
`permissions` key through as a model option and applies no restriction, so on
1.x the agent runs without its permissions. Grim prints one warning per run
when it writes such an agent while `format` is unset:

```text
OpenCode agents are written in the V2 format, which OpenCode 1.x ignores: on 1.x they run without their permissions. Set options.vendors.opencode.format to "v1" for a 1.x client, or to "v2" to silence this warning
```

Set `grim config set options.vendors.opencode.format v1` for a 1.x client, or
`v2` to keep the list and drop the warning. See [vendor options][config-vendors].

The same format change touches the typed `opencode.*` fields:

- `opencode.disable` is written as `disabled`.
- `opencode.temperature`, `opencode.top-p` and `opencode.prompt` are left out
  with a warning. The V2 format has no place for them, and the agent body is
  the system prompt.
- An `opencode.color` that is not `#RRGGBB` is dropped with a warning; a theme
  color name is not accepted in V2.

### How names translate {#derived-permission-names}

| Claude tool | Permission key | Note |
|---|---|---|
| `Read` | `read` | written as the `.env` guard above |
| `Edit`, `Write`, `NotebookEdit`, `MultiEdit` | `edit` | one key for all four; naming only some warns that the key allows the rest |
| `Glob`, `Grep`, `LS` | `glob`, `grep`, `list` | V2 has no `list`: `LS` is covered by `read`, and listing `LS` without `Read` warns |
| `Bash`, `PowerShell` | `bash` (V2 action `shell`) | one key for both; naming only one warns |
| `WebFetch`, `WebSearch` | `webfetch`, `websearch` | |
| `Agent`, `Task` | `task` (V2 action `subagent`) | `Agent(reviewer)` also becomes `task: allow`, since OpenCode has no type list |
| `Skill`, `LSP`, `TodoWrite`, `AskUserQuestion` | `skill`, `lsp`, `todowrite`, `question` | V2 has no `lsp` action: a listed `LSP` is left out with a warning |
| `mcp__<server>__<tool>` | `<server>_<tool>` | characters outside letters, digits, `_` and `-` become `_` |
| `mcp__<server>`, `mcp__<server>__*` | `<server>_*` | the whole server |

Four cases warn and never widen:

- A name with no OpenCode key is left out: `agent '<name>': tool '<tool>' has
  no opencode permission key; left out`.
- An entry with a specifier, such as `Bash(git *)`, is not translated. The
  tool stays denied, and the warning names the key that allows it:
  `native.opencode.permission.<key>` in V1, `native.opencode.permissions` in V2.
- An empty `tools` field derives no block: `agent '<name>': 'tools' is empty;
  no permission block is derived`.
- An `mcp__<server>__<tool>` entry whose key equals one the block sets itself
  is not translated. Examples are `*`, or `doom_loop` from `mcp__doom__loop`. The
  block keeps its own value, such as `doom_loop: ask`. The warning names the entry,
  says the key is a permission guard that is not widened, and names the key that
  allows it: `native.<client>.permission.<key>` in V1, `native.opencode.permissions`
  in V2.

### Override or turn it off {#derived-permission-override}

A [native key](#native-fields) edits the derived output. In V2 the derived
output is one list, so `native.opencode.permissions` replaces it whole and grim
derives nothing.

A V1 field is different. An agent with a native key under `permission`,
`tools`, `temperature`, `top_p`, `prompt`, `disable`, `maxSteps` or `options` is
written in the V1 format, with a warning, because OpenCode 2.x ignores those
fields in a V2 file. Then the V1 rules apply, and
`native.opencode.permission.question` set to `deny` changes that one key.
Setting `native.opencode.permission` itself replaces the whole block, and grim
derives nothing.

A native key under one of the V2 fields `permissions`, `request`, `system` or
`disabled`, set beside a V1-only native key, draws a build warning: OpenCode
2.x would read that file as V2 and ignore the V1 fields.

A consumer opts out per client with
`grim config set options.vendors.opencode.derive_permission false`, and
`options.vendors.kilo.derive_permission` does the same for Kilo. The agent then
installs without a permission list or block, as before. See [vendor options][config-vendors]. The opt-out acts at the next
materialization, like the list itself; [Upgrading](./upgrading.md#upgrade-native-keys)
says how to trigger one.

## Native fields {#native-fields}

A native key carries any harness field grim does not type, for an agent, a
skill or a rule. The key sits in `metadata` as `native.<client>.<path>`, and
the value is the YAML the harness expects. A block scalar keeps it exact:

```yaml
metadata:
  native.opencode.permission.question: deny
  native.claude.hooks: |
    PreToolUse:
      - matcher: Bash
        hooks:
          - type: command
            command: ./check.sh
```

The [vendor metadata page][native-keys] has the grammar, the merge rule, the
quoting rules and the errors. What matters for an agent author:

- A native field lands only in the file of the client it names.
- A field that makes the client run commands, or that grim cannot classify, is
  **gated**. The consumer needs `[options.experimental] native_keys` and
  [workspace consent][hooks-consent], or grim skips that client with a warning.
- A harmless field installs without either.
- `grim build` prints one line per field and lists them in `native_fields`.
  See [`grim build`](./commands.md#build).

## Top-level keys on Claude Code and Qoder {#verbatim-keys}

[Claude Code][claude-subagents-docs] and [Qoder][qoder-subagents-docs] read the
canonical frontmatter, so grim copies any top-level key it does not model into
their file as written. A `hooks:` or `mcpServers:` mapping there runs commands
on the consumer's machine, so grim now applies the native-key gate to it.

- A key that runs commands, such as `hooks`, `mcpServers`, or `permissionMode:
  bypassPermissions`, needs the flag and consent.
- A key grim has not classified needs them too.
- A known harmless key, such as `color` or `effort`, installs as before.

Without both, grim skips the agent for that client and installs it for every
other one. The warning reads, for example:

<!-- doc-norun: a warning grim prints, not a command -->
```text
agent 'reviewer' not installed for claude: top-level key 'hooks' (command-running) needs [options.experimental] native_keys and workspace consent; run 'grim consent allow', or pass --trust-workspace for this run
```
<!-- /doc-norun -->

`grim build` warns about each such key and stamps no feature token, so an older
grim still installs the agent as it always did. The skip shows in the
`clients_skipped` array of the [install report](./json-interface.md#clients-skipped).
This is a security tightening of a path that was open before. The steps a
consumer takes are in [Upgrading](./upgrading.md#upgrade-agent-keys).

## Limitations {#limitations}

- **Object-valued vendor fields have no typed key.** The `metadata` map is
  string-valued by the agentskills contract, so Claude's `mcpServers` and
  `hooks`, OpenCode's `permission` and Copilot's `mcp-servers` are not
  `<vendor>.<field>` keys. Author them as [native keys](#native-fields), whose
  value is YAML. Where a field runs commands the consumer must consent.
- **No support directory.** An agent packs to exactly one file
  (`<name>.md`, or `<name>.toml` for [Codex][codex-subagents-docs]). A
  sibling folder sharing the stem may hold only `README.md`, `logo.png` and
  `logo.svg`, and none of them is packed. Since grim 0.16.0 any other file
  refuses the build with exit `65`. See
  [Agents ship one file][ref-publishing-md-agent-companions].
- **No model translation.** The common `model` passes through verbatim;
  use `opencode.model` when the OpenCode side needs a
  `provider/model-id` value.
- **A global [Kilo][kilo-agents-docs] agent with an expansion token is skipped.**
  Kilo substitutes `{env:NAME}` and `{file:path}` in the body of a global
  agent, so such a body would read a variable or a file into the prompt. At
  global scope grim skips the agent for Kilo with a warning that names the
  token, and reports it `skipped`. Project scope writes the body as published.
- **[Codex][codex-subagents-docs], [Cursor][cursor-subagents-docs] and
  [Goose][goose-agents-docs] cannot limit tools.** They have no `tools` field.
  Grim drops it and warns that the agent installs with every tool. See
  [Tool limits per client](#tool-limits).
- **[Codex][codex-subagents-docs] agents are TOML, not Markdown.** The
  installed file at `.codex/agents/<name>.toml` (or
  `$CODEX_HOME/agents/<name>.toml` globally) is a TOML document, not a
  Markdown file. The canonical agent body lands in the
  `developer_instructions` key; `name`, `description`, and optionally
  `model` are top-level TOML keys. Vendor-namespaced `codex.*` keys in
  `metadata` (e.g., `codex.reasoning-effort`, `codex.sandbox-mode`) lift
  to their native TOML counterparts.

<!-- external -->
[claude-subagents-docs]: https://code.claude.com/docs/en/sub-agents
[opencode-agents-docs]: https://opencode.ai/docs/agents/
[copilot-agents-docs]: https://docs.github.com/en/copilot/concepts/agents/copilot-cli/about-custom-agents
[codex-subagents-docs]: https://developers.openai.com/codex/subagents
[cursor-subagents-docs]: https://cursor.com/docs/context/subagents
[gemini-subagents-docs]: https://geminicli.com/docs/core/subagents
[antigravity-subagents-docs]: https://antigravity.google/docs/subagents
[kiro-docs]: https://kiro.dev
[junie-subagents-docs]: https://junie.jetbrains.com/docs/junie-cli-subagents.html
[zed-docs]: https://zed.dev
[amp-docs]: https://ampcode.com
[kiro #8040]: https://github.com/kirodotdev/Kiro/issues/8040

<!-- internal -->
[vendor-metadata]: ./vendor-metadata.md
[vendor-agent-registries]: ./vendor-metadata.md#claude-agent-registry
[vendor-discovery]: ./vendor-metadata.md#discovery-locations
[vendor-drift]: ./vendor-metadata.md#drift
[clients-matrix]: ./clients.md
[stability-unstable]: ./stability.md#unstable

[cline-docs]: https://cline.bot
[droid-docs]: https://docs.factory.com/harness/subagents
[goose-agents-docs]: https://goose-docs.ai/docs/guides/context-engineering/custom-agents
[warp-docs]: https://warp.dev
[openclaw-docs]: https://github.com/openclaw/openclaw
[kilo-agents-docs]: https://github.com/Kilo-Org/kilocode/blob/v7.8.1/packages/kilo-docs/pages/customize/custom-subagents.md
[qoder-subagents-docs]: https://docs.qoder.com/cli/subagent

<!-- internal -->
[ref-publishing-md-agent-companions]: ./publishing.md#agent-companions
[native-keys]: ./vendor-metadata.md#native-keys
[hooks-consent]: ./hooks.md#consent
[config-vendors]: ./configuration.md#options-vendors
